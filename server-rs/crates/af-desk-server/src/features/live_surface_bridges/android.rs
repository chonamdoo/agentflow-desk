use std::sync::{Arc, Mutex};

use af_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceInputAction, LiveSurfaceKey,
};
use tokio::sync::watch;

use crate::live_surface_sessions::LiveSurfaceSlot;
#[cfg(not(any(test, feature = "test-support")))]
use crate::qa_tooling::tool_path;

use super::{
    CAPTURE_TIMEOUT, IDLE_POLL_INTERVAL, INPUT_TIMEOUT, RECONNECT_BACKOFF, image,
    publish_decoded_frame, run_bounded_stdout_command, run_status_command, should_capture_now,
    sleep_or_cancel, validate,
};

pub(super) async fn run_capture_loop(
    slot: Arc<LiveSurfaceSlot>,
    serial: String,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    cancel_rx: &mut watch::Receiver<bool>,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: Arc<
        Mutex<std::collections::BTreeMap<String, std::path::PathBuf>>,
    >,
) {
    let args = vec![
        "-s".to_owned(),
        serial,
        "exec-out".to_owned(),
        "screencap".to_owned(),
        "-p".to_owned(),
    ];
    loop {
        if *cancel_rx.borrow() {
            break;
        }
        let Some(interval) = should_capture_now(&slot) else {
            break;
        };
        if interval.is_zero() {
            if sleep_or_cancel(IDLE_POLL_INTERVAL, cancel_rx).await {
                break;
            }
            continue;
        }
        #[cfg(any(test, feature = "test-support"))]
        let adb = super::LiveSurfaceBridgeManager::resolve_tool(&tool_overrides, "adb");
        #[cfg(not(any(test, feature = "test-support")))]
        let adb = tool_path("adb");
        let capture =
            run_bounded_stdout_command(&adb, &args, CAPTURE_TIMEOUT, LIVE_SURFACE_MAX_FRAME_BYTES);
        let raw = tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    break;
                }
                continue;
            }
            res = capture => res,
        };
        match raw {
            Ok(bytes) => {
                if let Ok(decoded) = image::decode_frame(bytes, true) {
                    publish_decoded_frame(&slot, &last_dimensions, decoded);
                }
                if sleep_or_cancel(interval, cancel_rx).await {
                    break;
                }
            }
            Err(_) => {
                if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                    break;
                }
            }
        }
    }
}

pub(super) async fn dispatch_input(
    serial: &str,
    dimensions: Option<(u32, u32)>,
    action: &LiveSurfaceInputAction,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: &Arc<
        Mutex<std::collections::BTreeMap<String, std::path::PathBuf>>,
    >,
) -> Result<(), (String, String)> {
    validate::validate_android_serial(serial)
        .map_err(|msg| ("invalid_target_id".to_owned(), msg.to_owned()))?;
    let args = build_adb_args(serial, dimensions, action)?;
    #[cfg(any(test, feature = "test-support"))]
    let adb = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "adb");
    #[cfg(not(any(test, feature = "test-support")))]
    let adb = tool_path("adb");
    run_status_command(&adb, &args, INPUT_TIMEOUT)
        .await
        .map_err(|err| ("dispatch_failed".to_owned(), err))
}

fn build_adb_args(
    serial: &str,
    dimensions: Option<(u32, u32)>,
    action: &LiveSurfaceInputAction,
) -> Result<Vec<String>, (String, String)> {
    let mut args = vec![
        "-s".to_owned(),
        serial.to_owned(),
        "shell".to_owned(),
        "input".to_owned(),
    ];
    match action {
        LiveSurfaceInputAction::Tap { point } => {
            let (w, h) = dimensions.ok_or_else(|| {
                (
                    "geometry_unavailable".to_owned(),
                    "Frame dimensions are not yet known.".to_owned(),
                )
            })?;
            args.push("tap".to_owned());
            args.push(validate::normalized_to_pixel(point.x, w).to_string());
            args.push(validate::normalized_to_pixel(point.y, h).to_string());
        }
        LiveSurfaceInputAction::Swipe {
            start,
            end,
            duration_ms,
        } => {
            let (w, h) = dimensions.ok_or_else(|| {
                (
                    "geometry_unavailable".to_owned(),
                    "Frame dimensions are not yet known.".to_owned(),
                )
            })?;
            args.push("swipe".to_owned());
            args.push(validate::normalized_to_pixel(start.x, w).to_string());
            args.push(validate::normalized_to_pixel(start.y, h).to_string());
            args.push(validate::normalized_to_pixel(end.x, w).to_string());
            args.push(validate::normalized_to_pixel(end.y, h).to_string());
            args.push((*duration_ms).clamp(1, 10_000).to_string());
        }
        LiveSurfaceInputAction::Scroll {
            point,
            delta_x,
            delta_y,
        } => {
            let (w, h) = dimensions.ok_or_else(|| {
                (
                    "geometry_unavailable".to_owned(),
                    "Frame dimensions are not yet known.".to_owned(),
                )
            })?;
            let sx = validate::normalized_to_pixel(point.x, w) as i64;
            let sy = validate::normalized_to_pixel(point.y, h) as i64;
            let ex = (sx - delta_x.round() as i64).clamp(0, i64::from(w.saturating_sub(1)));
            let ey = (sy - delta_y.round() as i64).clamp(0, i64::from(h.saturating_sub(1)));
            args.push("swipe".to_owned());
            args.push(sx.to_string());
            args.push(sy.to_string());
            args.push(ex.to_string());
            args.push(ey.to_string());
            args.push("250".to_owned());
        }
        LiveSurfaceInputAction::Key { key } => {
            let keycode = match key {
                LiveSurfaceKey::Back => "KEYCODE_BACK",
                LiveSurfaceKey::Home => "KEYCODE_HOME",
                LiveSurfaceKey::Enter => "KEYCODE_ENTER",
            };
            args.push("keyevent".to_owned());
            args.push(keycode.to_owned());
        }
        LiveSurfaceInputAction::Text { text, .. } => {
            let encoded = validate::encode_safe_android_text(text)
                .map_err(|(code, msg)| (code.to_owned(), msg))?;
            args.push("text".to_owned());
            args.push(encoded);
        }
    }
    Ok(args)
}
