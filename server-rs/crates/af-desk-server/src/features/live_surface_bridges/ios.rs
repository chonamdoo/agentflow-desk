use std::sync::{Arc, Mutex};

use af_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceInputAction, LiveSurfaceKey,
};
use tokio::sync::watch;

use crate::live_surface_sessions::LiveSurfaceSlot;
use crate::qa_tooling::idb_companion_present;
#[cfg(not(any(test, feature = "test-support")))]
use crate::qa_tooling::tool_path;

use super::{
    CAPTURE_TIMEOUT, IDLE_POLL_INTERVAL, INPUT_TIMEOUT, RECONNECT_BACKOFF, image,
    publish_decoded_frame, run_bounded_stdout_command, run_status_command, should_capture_now,
    sleep_or_cancel, validate,
};

pub(super) async fn run_capture_loop(
    slot: Arc<LiveSurfaceSlot>,
    udid: String,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    cancel_rx: &mut watch::Receiver<bool>,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: Arc<
        Mutex<std::collections::BTreeMap<String, std::path::PathBuf>>,
    >,
) {
    let args = vec![
        "simctl".to_owned(),
        "io".to_owned(),
        udid,
        "screenshot".to_owned(),
        "--type=jpeg".to_owned(),
        "-".to_owned(),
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
        let xcrun = super::LiveSurfaceBridgeManager::resolve_tool(&tool_overrides, "xcrun");
        #[cfg(not(any(test, feature = "test-support")))]
        let xcrun = tool_path("xcrun");
        let capture = run_bounded_stdout_command(
            &xcrun,
            &args,
            CAPTURE_TIMEOUT,
            LIVE_SURFACE_MAX_FRAME_BYTES,
        );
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
    udid: &str,
    dimensions: Option<(u32, u32)>,
    action: &LiveSurfaceInputAction,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: &Arc<
        Mutex<std::collections::BTreeMap<String, std::path::PathBuf>>,
    >,
) -> Result<(), (String, String)> {
    validate::validate_ios_udid(udid)
        .map_err(|msg| ("invalid_target_id".to_owned(), msg.to_owned()))?;
    if matches!(
        action,
        LiveSurfaceInputAction::Key {
            key: LiveSurfaceKey::Back
        }
    ) {
        return Err((
            "unsupported_action".to_owned(),
            "Back navigation is not supported on iOS simulator.".to_owned(),
        ));
    }
    #[cfg(any(test, feature = "test-support"))]
    let has_idb = super::LiveSurfaceBridgeManager::has_tool_override(tool_overrides, "idb")
        || idb_companion_present();
    #[cfg(not(any(test, feature = "test-support")))]
    let has_idb = idb_companion_present();
    if !has_idb {
        return Err((
            "unsupported_action".to_owned(),
            "iOS simulator input helper (idb) is not installed.".to_owned(),
        ));
    }
    #[cfg(any(test, feature = "test-support"))]
    let idb = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "idb");
    #[cfg(not(any(test, feature = "test-support")))]
    let idb = tool_path("idb");
    let args = build_idb_args(udid, dimensions, action)?;
    run_status_command(&idb, &args, INPUT_TIMEOUT)
        .await
        .map_err(|err| ("dispatch_failed".to_owned(), err))
}

fn build_idb_args(
    udid: &str,
    dimensions: Option<(u32, u32)>,
    action: &LiveSurfaceInputAction,
) -> Result<Vec<String>, (String, String)> {
    match action {
        LiveSurfaceInputAction::Tap { point } => {
            let (w, h) = dimensions.ok_or_else(|| {
                (
                    "geometry_unavailable".to_owned(),
                    "Frame dimensions are not yet known.".to_owned(),
                )
            })?;
            Ok(vec![
                "ui".to_owned(),
                "tap".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                validate::normalized_to_pixel(point.x, w).to_string(),
                validate::normalized_to_pixel(point.y, h).to_string(),
            ])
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
            let secs = (f64::from(*duration_ms) / 1000.0).max(0.05);
            Ok(vec![
                "ui".to_owned(),
                "swipe".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                "--duration".to_owned(),
                format!("{secs:.3}"),
                validate::normalized_to_pixel(start.x, w).to_string(),
                validate::normalized_to_pixel(start.y, h).to_string(),
                validate::normalized_to_pixel(end.x, w).to_string(),
                validate::normalized_to_pixel(end.y, h).to_string(),
            ])
        }
        LiveSurfaceInputAction::Key { key } => match key {
            LiveSurfaceKey::Home => Ok(vec![
                "ui".to_owned(),
                "button".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                "HOME".to_owned(),
            ]),
            LiveSurfaceKey::Enter => Ok(vec![
                "ui".to_owned(),
                "key".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                "40".to_owned(),
            ]),
            LiveSurfaceKey::Back => Err((
                "unsupported_action".to_owned(),
                "Back navigation is not supported on iOS simulator.".to_owned(),
            )),
        },
        LiveSurfaceInputAction::Text { text, .. } => Ok(vec![
            "ui".to_owned(),
            "text".to_owned(),
            "--udid".to_owned(),
            udid.to_owned(),
            text.clone(),
        ]),
        LiveSurfaceInputAction::Scroll { .. } => Err((
            "unsupported_action".to_owned(),
            "Scroll wheel input is not supported on iOS simulator.".to_owned(),
        )),
    }
}
