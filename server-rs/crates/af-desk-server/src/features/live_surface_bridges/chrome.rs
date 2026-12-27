use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use af_protocol::live_surface::{
    LIVE_SURFACE_ERROR_SENSITIVE_SCREEN, LiveSurfaceInputAction, LiveSurfaceKey,
};
use serde_json::json;
use tokio::sync::watch;

use crate::features::browser_live::{LiveBrowserManager, LiveCdpClient};
use crate::live_surface_sessions::{LiveSurfaceSessionManager, LiveSurfaceSlot};

use super::{
    CaptureMode, DEFAULT_FRAME_QUALITY, IDLE_POLL_INTERVAL, RECONNECT_BACKOFF,
    apply_screen_restriction, capture_mode, clear_forced_pause, image, publish_decoded_frame,
    record_capture_failure, sleep_or_cancel, validate,
};

pub(super) async fn run_capture_loop(
    slot: Arc<LiveSurfaceSlot>,
    live_surfaces: Weak<LiveSurfaceSessionManager>,
    browser: Arc<LiveBrowserManager>,
    session_id: String,
    initial_url: Option<String>,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    cancel_rx: &mut watch::Receiver<bool>,
) {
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
        let cdp = match browser.active_workbench_cdp(&session_id).await {
            Some(client) => client,
            None => {
                if forced_check_only {
                    if sleep_or_cancel(interval, cancel_rx).await {
                        break;
                    }
                    continue;
                }
                if browser.has_browser_binary() {
                    let safe_url = initial_url
                        .as_deref()
                        .and_then(|u| browser.validate_workbench_url(u).ok());
                    let open_res = browser
                        .open_workbench_session(&session_id, safe_url.as_deref())
                        .await;
                    if open_res.is_ok()
                        && let Some(client) = browser.active_workbench_cdp(&session_id).await
                    {
                        client
                    } else {
                        record_capture_failure(
                            &slot,
                            &live_surfaces,
                            &mut consecutive_failures,
                            "browser_open_failed",
                            "Failed to open Chrome live surface.",
                        );
                        if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                            break;
                        }
                        continue;
                    }
                } else {
                    record_capture_failure(
                        &slot,
                        &live_surfaces,
                        &mut consecutive_failures,
                        "browser_unavailable",
                        "Headless browser binary is unavailable.",
                    );
                    if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                        break;
                    }
                    continue;
                }
            }
        };
        match cdp.inspect_page().await {
            Ok(info) => {
                if validate::is_sensitive_browser_page(
                    &info.url,
                    &info.title,
                    !info.live_boxes.is_empty(),
                ) {
                    apply_screen_restriction(
                        &slot,
                        &live_surfaces,
                        LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
                        "Sensitive authentication screen redacted.",
                    );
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
                        "inspect_failed",
                        "Chrome sensitive-screen check failed.",
                    );
                }
                if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                    break;
                }
                continue;
            }
        }
        let raw_bytes = match capture_cdp_frame(&cdp).await {
            Ok(bytes) => bytes,
            Err(_) => {
                record_capture_failure(
                    &slot,
                    &live_surfaces,
                    &mut consecutive_failures,
                    "capture_failed",
                    "Chrome frame capture failed.",
                );
                if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                    break;
                }
                continue;
            }
        };
        if let Ok(decoded) = image::decode_frame(raw_bytes, false) {
            consecutive_failures = 0;
            publish_decoded_frame(&slot, &last_dimensions, decoded);
        } else {
            record_capture_failure(
                &slot,
                &live_surfaces,
                &mut consecutive_failures,
                "invalid_frame",
                "Chrome returned an invalid image frame.",
            );
        }
        if sleep_or_cancel(interval, cancel_rx).await {
            break;
        }
    }
}

async fn capture_cdp_frame(cdp: &LiveCdpClient) -> Result<Vec<u8>, ()> {
    if let Ok(jpeg) = cdp.capture_frame_jpeg(DEFAULT_FRAME_QUALITY).await {
        return Ok(jpeg);
    }
    cdp.capture_raw_png_bytes().await.map_err(|_| ())
}

pub(super) async fn dispatch_input(
    browser: &LiveBrowserManager,
    session_id: &str,
    initial_url: Option<&str>,
    action: &LiveSurfaceInputAction,
) -> Result<(), (String, String)> {
    let cdp = browser
        .workbench_cdp(session_id)
        .await
        .map_err(|err| ("browser_not_open".to_owned(), err.message))?;
    let vp = cdp.current_viewport().await;
    let width = f64::from(vp.width.max(1));
    let height = f64::from(vp.height.max(1));
    match action {
        LiveSurfaceInputAction::Tap { point } => {
            let x = point.x * width;
            let y = point.y * height;
            cdp.dispatch_input(&json!({
                "type": "mouse.down",
                "x": x,
                "y": y,
                "frameWidth": width,
                "frameHeight": height,
                "viewportWidth": width,
                "viewportHeight": height,
                "button": "left",
                "clickCount": 1,
            }))
            .await
            .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
            cdp.dispatch_input(&json!({
                "type": "mouse.up",
                "x": x,
                "y": y,
                "frameWidth": width,
                "frameHeight": height,
                "viewportWidth": width,
                "viewportHeight": height,
                "button": "left",
                "clickCount": 1,
            }))
            .await
            .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
            Ok(())
        }
        LiveSurfaceInputAction::Swipe {
            start,
            end,
            duration_ms,
        } => {
            let sx = start.x * width;
            let sy = start.y * height;
            let ex = end.x * width;
            let ey = end.y * height;
            cdp.dispatch_input(&json!({
                "type": "mouse.down",
                "x": sx,
                "y": sy,
                "frameWidth": width,
                "frameHeight": height,
                "viewportWidth": width,
                "viewportHeight": height,
                "button": "left",
                "clickCount": 1,
            }))
            .await
            .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
            let steps = 4u32;
            let clamped = validate::clamp_swipe_duration_ms(*duration_ms);
            let step_delay =
                Duration::from_millis((u64::from(clamped) / u64::from(steps)).clamp(1, 50));
            for i in 1..steps {
                let t = f64::from(i) / f64::from(steps);
                let mx = sx + (ex - sx) * t;
                let my = sy + (ey - sy) * t;
                let _ = cdp
                    .dispatch_input(&json!({
                        "type": "mouse.move",
                        "x": mx,
                        "y": my,
                        "frameWidth": width,
                        "frameHeight": height,
                        "viewportWidth": width,
                        "viewportHeight": height,
                        "button": "left",
                    }))
                    .await;
                tokio::time::sleep(step_delay).await;
            }
            cdp.dispatch_input(&json!({
                "type": "mouse.up",
                "x": ex,
                "y": ey,
                "frameWidth": width,
                "frameHeight": height,
                "viewportWidth": width,
                "viewportHeight": height,
                "button": "left",
                "clickCount": 1,
            }))
            .await
            .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
            Ok(())
        }
        LiveSurfaceInputAction::Scroll {
            point,
            delta_x,
            delta_y,
        } => {
            cdp.dispatch_input(&json!({
                "type": "mouse.wheel",
                "x": point.x * width,
                "y": point.y * height,
                "frameWidth": width,
                "frameHeight": height,
                "viewportWidth": width,
                "viewportHeight": height,
                "deltaX": delta_x,
                "deltaY": delta_y,
            }))
            .await
            .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
            Ok(())
        }
        LiveSurfaceInputAction::Text { text, .. } => {
            cdp.dispatch_input(&json!({
                "type": "text.insert",
                "text": text,
            }))
            .await
            .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
            Ok(())
        }
        LiveSurfaceInputAction::Key { key } => match key {
            LiveSurfaceKey::Back => {
                cdp.history(None, "back")
                    .await
                    .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
                Ok(())
            }
            LiveSurfaceKey::Home => {
                let Some(url) = initial_url else {
                    return Err((
                        "unsupported_action".to_owned(),
                        "No initial URL configured for Chrome home navigation.".to_owned(),
                    ));
                };
                let validated = browser
                    .validate_workbench_url(url)
                    .map_err(|err| ("invalid_browser_url".to_owned(), err.message))?;
                cdp.navigate(None, &validated)
                    .await
                    .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
                Ok(())
            }
            LiveSurfaceKey::Enter => {
                cdp.dispatch_input(&json!({
                    "type": "key.down",
                    "key": "Enter",
                    "code": "Enter",
                    "text": "\r",
                }))
                .await
                .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
                cdp.dispatch_input(&json!({
                    "type": "key.up",
                    "key": "Enter",
                    "code": "Enter",
                }))
                .await
                .map_err(|err| ("dispatch_failed".to_owned(), err.message))?;
                Ok(())
            }
        },
    }
}
