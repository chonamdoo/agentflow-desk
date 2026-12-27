use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use af_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceInputAction, LiveSurfaceKey,
};
use serde_json::Value;
use tokio::sync::watch;

use crate::live_surface_sessions::{LiveSurfaceSessionManager, LiveSurfaceSlot};
use crate::qa_tooling::idb_companion_present;
#[cfg(not(any(test, feature = "test-support")))]
use crate::qa_tooling::tool_path;

use super::{
    CAPTURE_TIMEOUT, DUMP_TIMEOUT, IDLE_POLL_INTERVAL, INPUT_TIMEOUT, MAX_DUMPSYS_BYTES,
    RECONNECT_BACKOFF, apply_screen_restriction, image, publish_decoded_frame,
    record_capture_failure, run_bounded_stdout_command, run_status_command, should_capture_now,
    sleep_or_cancel, validate,
};

fn format_point(value: f64) -> String {
    let rounded = (value * 100.0).round() / 100.0;
    if rounded.fract().abs() < 1e-6 {
        format!("{rounded:.0}")
    } else {
        let s = format!("{rounded:.2}");
        s.trim_end_matches('0').trim_end_matches('.').to_owned()
    }
}

fn parse_booted_ios_udid(raw: &[u8]) -> Option<String> {
    let runtimes = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devices"].as_object().cloned())?;
    runtimes
        .iter()
        .filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
        .filter_map(|(_, devices)| devices.as_array())
        .flatten()
        .find_map(|device| {
            if device["isAvailable"].as_bool() == Some(false) {
                return None;
            }
            if !device["state"]
                .as_str()
                .is_some_and(|s| s.eq_ignore_ascii_case("booted"))
            {
                return None;
            }
            let udid = device["udid"].as_str()?;
            validate::validate_ios_udid(udid).ok()?;
            Some(udid.to_owned())
        })
}

fn parse_simctl_device_entry(raw: &[u8], udid: &str) -> Option<(String, Option<String>)> {
    let runtimes = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devices"].as_object().cloned())?;
    runtimes
        .iter()
        .filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
        .filter_map(|(_, devices)| devices.as_array())
        .flatten()
        .find_map(|device| {
            let entry_udid = device["udid"].as_str()?;
            if !entry_udid.eq_ignore_ascii_case(udid) {
                return None;
            }
            if device["isAvailable"].as_bool() == Some(false) {
                return None;
            }
            let state = device["state"].as_str()?.to_owned();
            let device_type = device["deviceTypeIdentifier"].as_str().map(str::to_owned);
            Some((state, device_type))
        })
}

fn parse_devicetype_bundle_path(raw: &[u8], device_type_id: &str) -> Option<PathBuf> {
    let list = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devicetypes"].as_array().cloned())?;
    list.into_iter().find_map(|entry| {
        (entry["identifier"].as_str() == Some(device_type_id))
            .then(|| entry["bundlePath"].as_str().map(PathBuf::from))
            .flatten()
    })
}

fn parse_capabilities_scale(raw: &[u8]) -> Option<f64> {
    let parsed = serde_json::from_slice::<Value>(raw).ok()?;
    let caps = &parsed["capabilities"];
    let display_scale = caps["displays"]
        .as_array()
        .and_then(|displays| displays.first())
        .and_then(|display| display["scale"].as_f64());
    let artwork_scale = caps["ArtworkTraits"]["ArtworkDeviceScaleFactor"].as_f64();
    display_scale
        .or(artwork_scale)
        .filter(|scale| scale.is_finite() && *scale >= 1.0)
}

fn ios_scale_cache() -> &'static Mutex<HashMap<PathBuf, f64>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, f64>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

pub(crate) async fn resolve_booted_ios_udid(
    #[cfg(any(test, feature = "test-support"))] tool_overrides: &Arc<
        Mutex<std::collections::BTreeMap<String, PathBuf>>,
    >,
) -> Result<String, String> {
    #[cfg(any(test, feature = "test-support"))]
    let xcrun = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "xcrun");
    #[cfg(not(any(test, feature = "test-support")))]
    let xcrun = tool_path("xcrun");
    let args = vec![
        "simctl".to_owned(),
        "list".to_owned(),
        "devices".to_owned(),
        "booted".to_owned(),
        "-j".to_owned(),
    ];
    let raw = run_bounded_stdout_command(&xcrun, &args, DUMP_TIMEOUT, MAX_DUMPSYS_BYTES)
        .await
        .map_err(|err| err.message)?;
    parse_booted_ios_udid(&raw).ok_or_else(|| "No booted iOS simulator found.".to_owned())
}

async fn resolve_ios_scale(
    udid: &str,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: &Arc<
        Mutex<std::collections::BTreeMap<String, PathBuf>>,
    >,
) -> f64 {
    #[cfg(any(test, feature = "test-support"))]
    let xcrun = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "xcrun");
    #[cfg(not(any(test, feature = "test-support")))]
    let xcrun = tool_path("xcrun");
    let Ok(raw_devices) = run_bounded_stdout_command(
        &xcrun,
        &[
            "simctl".to_owned(),
            "list".to_owned(),
            "devices".to_owned(),
            "-j".to_owned(),
        ],
        DUMP_TIMEOUT,
        MAX_DUMPSYS_BYTES,
    )
    .await
    else {
        return 1.0;
    };
    let Some((_, Some(device_type_id))) = parse_simctl_device_entry(&raw_devices, udid) else {
        return 1.0;
    };
    let Ok(raw_types) = run_bounded_stdout_command(
        &xcrun,
        &[
            "simctl".to_owned(),
            "list".to_owned(),
            "devicetypes".to_owned(),
            "-j".to_owned(),
        ],
        DUMP_TIMEOUT,
        MAX_DUMPSYS_BYTES,
    )
    .await
    else {
        return 1.0;
    };
    let Some(bundle_path) = parse_devicetype_bundle_path(&raw_types, &device_type_id) else {
        return 1.0;
    };
    let plist_path = bundle_path.join("Contents/Resources/capabilities.plist");
    if let Ok(guard) = ios_scale_cache().lock()
        && let Some(&cached) = guard.get(&plist_path)
    {
        return cached;
    }
    let Some(plist_arg) = plist_path.to_str() else {
        return 1.0;
    };
    #[cfg(any(test, feature = "test-support"))]
    let plutil = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "plutil");
    #[cfg(not(any(test, feature = "test-support")))]
    let plutil = tool_path("plutil");
    let Ok(json_bytes) = run_bounded_stdout_command(
        &plutil,
        &[
            "-convert".to_owned(),
            "json".to_owned(),
            "-o".to_owned(),
            "-".to_owned(),
            plist_arg.to_owned(),
        ],
        DUMP_TIMEOUT,
        MAX_DUMPSYS_BYTES,
    )
    .await
    else {
        return 1.0;
    };
    let scale = parse_capabilities_scale(&json_bytes).unwrap_or(1.0);
    if let Ok(mut guard) = ios_scale_cache().lock() {
        guard.insert(plist_path, scale);
    }
    scale
}

pub(super) async fn run_capture_loop(
    slot: Arc<LiveSurfaceSlot>,
    live_surfaces: Weak<LiveSurfaceSessionManager>,
    udid: String,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    cancel_rx: &mut watch::Receiver<bool>,
    #[cfg(any(test, feature = "test-support"))] tool_overrides: Arc<
        Mutex<std::collections::BTreeMap<String, PathBuf>>,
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
    let mut consecutive_failures = 0u32;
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
                    consecutive_failures = 0;
                    publish_decoded_frame(&slot, &last_dimensions, decoded);
                } else {
                    record_capture_failure(
                        &slot,
                        &mut consecutive_failures,
                        "invalid_frame",
                        "iOS simulator returned an invalid image frame.",
                    );
                }
                if sleep_or_cancel(interval, cancel_rx).await {
                    break;
                }
            }
            Err(err) => {
                let combined = format!("{}\n{}", err.message, err.stderr);
                if let Some((code, msg)) = validate::detect_ios_screen_restriction(&combined) {
                    apply_screen_restriction(&live_surfaces, &slot.surface_id, code, msg);
                } else {
                    record_capture_failure(
                        &slot,
                        &mut consecutive_failures,
                        "capture_failed",
                        "iOS simulator frame capture failed.",
                    );
                }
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
        Mutex<std::collections::BTreeMap<String, PathBuf>>,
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
    let scale = if matches!(
        action,
        LiveSurfaceInputAction::Tap { .. } | LiveSurfaceInputAction::Swipe { .. }
    ) {
        resolve_ios_scale(
            udid,
            #[cfg(any(test, feature = "test-support"))]
            tool_overrides,
        )
        .await
    } else {
        1.0
    };
    #[cfg(any(test, feature = "test-support"))]
    let idb = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "idb");
    #[cfg(not(any(test, feature = "test-support")))]
    let idb = tool_path("idb");
    let args = build_idb_args(udid, dimensions, scale, action)?;
    run_status_command(&idb, &args, INPUT_TIMEOUT)
        .await
        .map_err(|err| ("dispatch_failed".to_owned(), err))
}

fn build_idb_args(
    udid: &str,
    dimensions: Option<(u32, u32)>,
    scale: f64,
    action: &LiveSurfaceInputAction,
) -> Result<Vec<String>, (String, String)> {
    let eff_scale = if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        1.0
    };
    match action {
        LiveSurfaceInputAction::Tap { point } => {
            let (w, h) = dimensions.ok_or_else(|| {
                (
                    "geometry_unavailable".to_owned(),
                    "Frame dimensions are not yet known.".to_owned(),
                )
            })?;
            let px = f64::from(validate::normalized_to_pixel(point.x, w));
            let py = f64::from(validate::normalized_to_pixel(point.y, h));
            Ok(vec![
                "ui".to_owned(),
                "tap".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                format_point(px / eff_scale),
                format_point(py / eff_scale),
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
            let clamped = validate::clamp_swipe_duration_ms(*duration_ms);
            let secs = (f64::from(clamped) / 1000.0).max(0.05);
            let sx = f64::from(validate::normalized_to_pixel(start.x, w));
            let sy = f64::from(validate::normalized_to_pixel(start.y, h));
            let ex = f64::from(validate::normalized_to_pixel(end.x, w));
            let ey = f64::from(validate::normalized_to_pixel(end.y, h));
            Ok(vec![
                "ui".to_owned(),
                "swipe".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                "--duration".to_owned(),
                format!("{secs:.3}"),
                format_point(sx / eff_scale),
                format_point(sy / eff_scale),
                format_point(ex / eff_scale),
                format_point(ey / eff_scale),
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
        LiveSurfaceInputAction::Text { text, .. } => {
            validate::validate_ios_text(text).map_err(|(code, msg)| (code.to_owned(), msg))?;
            Ok(vec![
                "ui".to_owned(),
                "text".to_owned(),
                "--udid".to_owned(),
                udid.to_owned(),
                "--".to_owned(),
                text.clone(),
            ])
        }
        LiveSurfaceInputAction::Scroll { .. } => Err((
            "unsupported_action".to_owned(),
            "Scroll wheel input is not supported on iOS simulator.".to_owned(),
        )),
    }
}
