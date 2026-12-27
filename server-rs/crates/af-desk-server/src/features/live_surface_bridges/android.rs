use std::sync::{Arc, Mutex, Weak};

use af_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceInputAction, LiveSurfaceKey,
};
use tokio::sync::watch;

use crate::live_surface_sessions::{LiveSurfaceSessionManager, LiveSurfaceSlot};
#[cfg(not(any(test, feature = "test-support")))]
use crate::qa_tooling::tool_path;

use super::{
    CAPTURE_TIMEOUT, CaptureMode, DUMP_TIMEOUT, IDLE_POLL_INTERVAL, INPUT_TIMEOUT,
    MAX_DUMPSYS_BYTES, RECONNECT_BACKOFF, apply_screen_restriction, capture_mode,
    clear_forced_pause, image, publish_decoded_frame, record_capture_failure,
    run_bounded_stdout_command, run_status_command, sleep_or_cancel, validate,
};

pub(super) async fn run_capture_loop(
    slot: Arc<LiveSurfaceSlot>,
    live_surfaces: Weak<LiveSurfaceSessionManager>,
    serial: String,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    cancel_rx: &mut watch::Receiver<bool>,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: Arc<
        Mutex<std::collections::BTreeMap<String, std::path::PathBuf>>,
    >,
) {
    let dump_args = vec![
        "-s".to_owned(),
        serial.clone(),
        "shell".to_owned(),
        "dumpsys".to_owned(),
        "window".to_owned(),
    ];
    let args = vec![
        "-s".to_owned(),
        serial,
        "exec-out".to_owned(),
        "screencap".to_owned(),
        "-p".to_owned(),
    ];
    let mut consecutive_failures = 0u32;
    loop {
        if *cancel_rx.borrow() {
            break;
        }
        let (interval, forced_check_only) = match capture_mode(&slot) {
            CaptureMode::Stop => break,
            CaptureMode::IdleWait => {
                if sleep_or_cancel(IDLE_POLL_INTERVAL, cancel_rx).await {
                    break;
                }
                continue;
            }
            CaptureMode::ForcedPauseCheck => (RECONNECT_BACKOFF, true),
            CaptureMode::Capture(interval) => (interval, false),
        };
        #[cfg(any(test, feature = "test-support"))]
        let adb = super::LiveSurfaceBridgeManager::resolve_tool(&tool_overrides, "adb");
        #[cfg(not(any(test, feature = "test-support")))]
        let adb = tool_path("adb");
        match run_bounded_stdout_command(&adb, &dump_args, DUMP_TIMEOUT, MAX_DUMPSYS_BYTES).await {
            Ok(dump_bytes) => {
                let dump_text = String::from_utf8_lossy(&dump_bytes);
                if let Some((code, msg)) = validate::detect_android_window_restriction(&dump_text) {
                    apply_screen_restriction(&slot, &live_surfaces, code, msg);
                    if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                        break;
                    }
                    continue;
                }
                if forced_check_only {
                    consecutive_failures = 0;
                    clear_forced_pause(&slot, &live_surfaces);
                    continue;
                }
            }
            Err(_) => {
                if !forced_check_only {
                    record_capture_failure(
                        &slot,
                        &live_surfaces,
                        &mut consecutive_failures,
                        "dumpsys_failed",
                        "Android window restriction check failed.",
                    );
                }
                if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                    break;
                }
                continue;
            }
        }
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
                    consecutive_failures = 0;
                    publish_decoded_frame(&slot, &last_dimensions, decoded);
                } else {
                    record_capture_failure(
                        &slot,
                        &live_surfaces,
                        &mut consecutive_failures,
                        "invalid_frame",
                        "Android returned an invalid image frame.",
                    );
                }
                if sleep_or_cancel(interval, cancel_rx).await {
                    break;
                }
            }
            Err(_) => {
                record_capture_failure(
                    &slot,
                    &live_surfaces,
                    &mut consecutive_failures,
                    "capture_failed",
                    "Android frame capture failed.",
                );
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
            args.push(validate::clamp_swipe_duration_ms(*duration_ms).to_string());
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
            let dx = if delta_x.is_finite() {
                delta_x.clamp(-100_000.0, 100_000.0).round() as i64
            } else {
                0
            };
            let dy = if delta_y.is_finite() {
                delta_y.clamp(-100_000.0, 100_000.0).round() as i64
            } else {
                0
            };
            let ex = sx
                .saturating_sub(dx)
                .clamp(0, i64::from(w.saturating_sub(1)));
            let ey = sy
                .saturating_sub(dy)
                .clamp(0, i64::from(h.saturating_sub(1)));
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
