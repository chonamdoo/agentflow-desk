use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};

use af_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceInputAction, LiveSurfaceKey,
};
use serde_json::Value;
use tokio::sync::watch;

use crate::live_surface_sessions::{LiveSurfaceSessionManager, LiveSurfaceSlot};
use crate::qa_tooling::{
    idb_companion_present, ios_input_tooling_present, is_remote_automation_timeout, tool_path,
};

use super::{
    CAPTURE_TIMEOUT, CaptureMode, CommandOutcome, DUMP_TIMEOUT, ERROR_THRESHOLD,
    IDLE_POLL_INTERVAL, INPUT_TIMEOUT, IOS_AXE_TAP_TIMEOUT, IOS_AXE_TEXT_TIMEOUT,
    MAX_DUMPSYS_BYTES, RECONNECT_BACKOFF, apply_screen_restriction, capture_mode,
    clear_forced_pause, image, publish_decoded_frame, record_capture_failure,
    run_bounded_stdout_command, run_bounded_stdout_command_cancellable, run_status_command,
    run_status_command_with_stdin, sleep_or_cancel, validate,
};

fn remove_dir_with_retry(path: &Path) {
    for attempt in 0..5 {
        match std::fs::remove_dir_all(path) {
            Ok(()) => return,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => return,
            Err(err) if err.kind() == std::io::ErrorKind::DirectoryNotEmpty && attempt < 4 => {
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(_) => return,
        }
    }
}

struct CaptureTempDir(Option<PathBuf>);

impl CaptureTempDir {
    async fn create() -> std::io::Result<Self> {
        let path = std::env::temp_dir().join(format!("af-live-ios-{}", uuid::Uuid::new_v4()));
        let mut builder = tokio::fs::DirBuilder::new();
        #[cfg(unix)]
        builder.mode(0o700);
        builder.create(&path).await?;
        Ok(Self(Some(path)))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().unwrap_or_else(|| Path::new(""))
    }

    async fn cleanup(mut self) {
        if let Some(path) = self.0.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                let _ = handle
                    .spawn_blocking(move || remove_dir_with_retry(&path))
                    .await;
            } else {
                remove_dir_with_retry(&path);
            }
        }
    }
}

impl Drop for CaptureTempDir {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            if let Ok(handle) = tokio::runtime::Handle::try_current() {
                drop(handle.spawn_blocking(move || remove_dir_with_retry(&path)));
            } else {
                remove_dir_with_retry(&path);
            }
        }
    }
}

async fn remove_frame_file(path: &Path) -> std::io::Result<()> {
    match tokio::fs::remove_file(path).await {
        Ok(()) => Ok(()),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(err) => Err(err),
    }
}

async fn read_bounded_frame_file(path: &Path, max_bytes: usize) -> Result<Vec<u8>, &'static str> {
    use tokio::io::AsyncReadExt;

    let mut options = tokio::fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options
        .open(path)
        .await
        .map_err(|_| "frame file missing or unreadable")?;
    let meta = file
        .metadata()
        .await
        .map_err(|_| "frame metadata unavailable")?;
    if !meta.is_file() {
        return Err("frame path is not a regular file");
    }
    if meta.len() == 0 {
        return Err("empty frame");
    }
    if meta.len() > max_bytes as u64 {
        return Err("frame exceeds maximum size");
    }
    let mut buf = Vec::with_capacity((meta.len() as usize).min(max_bytes));
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut buf)
        .await
        .map_err(|_| "frame read failed")?;
    if buf.is_empty() {
        return Err("empty frame");
    }
    if buf.len() > max_bytes {
        return Err("frame exceeds maximum size");
    }
    Ok(buf)
}

fn format_point(value: f64) -> String {
    let rounded = if value.is_finite() {
        value.round().max(0.0) as u32
    } else {
        0
    };
    rounded.to_string()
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

fn ios_scale_cache() -> &'static Mutex<HashMap<(PathBuf, String), f64>> {
    static CACHE: OnceLock<Mutex<HashMap<(PathBuf, String), f64>>> = OnceLock::new();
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
) -> Result<f64, String> {
    #[cfg(any(test, feature = "test-support"))]
    let xcrun = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "xcrun");
    #[cfg(not(any(test, feature = "test-support")))]
    let xcrun = tool_path("xcrun");
    let cache_key = (xcrun.clone(), udid.to_ascii_lowercase());
    if let Ok(guard) = ios_scale_cache().lock()
        && let Some(&cached) = guard.get(&cache_key)
    {
        return Ok(cached);
    }
    let raw_devices = run_bounded_stdout_command(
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
    .map_err(|err| format!("failed to list iOS devices: {}", err.message))?;
    let (_, Some(device_type_id)) = parse_simctl_device_entry(&raw_devices, udid)
        .ok_or_else(|| "iOS simulator device type unavailable.".to_owned())?
    else {
        return Err("iOS simulator device type missing.".to_owned());
    };
    let raw_types = run_bounded_stdout_command(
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
    .map_err(|err| format!("failed to list iOS device types: {}", err.message))?;
    let bundle_path = parse_devicetype_bundle_path(&raw_types, &device_type_id)
        .ok_or_else(|| "iOS simulator bundle path unavailable.".to_owned())?;
    let plist_path = bundle_path.join("Contents/Resources/capabilities.plist");
    let plist_arg = plist_path
        .to_str()
        .ok_or_else(|| "iOS simulator capabilities plist path is invalid.".to_owned())?;
    #[cfg(any(test, feature = "test-support"))]
    let plutil = super::LiveSurfaceBridgeManager::resolve_tool(tool_overrides, "plutil");
    #[cfg(not(any(test, feature = "test-support")))]
    let plutil = tool_path("plutil");
    let json_bytes = run_bounded_stdout_command(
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
    .map_err(|err| format!("failed to parse iOS capabilities plist: {}", err.message))?;
    let scale = parse_capabilities_scale(&json_bytes)
        .ok_or_else(|| "iOS simulator display scale unavailable.".to_owned())?;
    if let Ok(mut guard) = ios_scale_cache().lock() {
        guard.insert(cache_key, scale);
    }
    Ok(scale)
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
    if *cancel_rx.borrow() {
        return;
    }
    let temp_dir = match CaptureTempDir::create().await {
        Ok(dir) => dir,
        Err(_) => {
            let mut failures = ERROR_THRESHOLD;
            record_capture_failure(
                &slot,
                &live_surfaces,
                &mut failures,
                "capture_failed",
                "iOS simulator frame buffer unavailable.",
            );
            return;
        }
    };
    let frame_path = temp_dir.path().join("frame.jpg");
    let Some(frame_arg) = frame_path.to_str() else {
        let mut failures = ERROR_THRESHOLD;
        record_capture_failure(
            &slot,
            &live_surfaces,
            &mut failures,
            "capture_failed",
            "iOS simulator frame path is invalid.",
        );
        temp_dir.cleanup().await;
        return;
    };
    let args = vec![
        "simctl".to_owned(),
        "io".to_owned(),
        udid,
        "screenshot".to_owned(),
        "--type=jpeg".to_owned(),
        frame_arg.to_owned(),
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
        if remove_frame_file(&frame_path).await.is_err() {
            if !forced_check_only {
                record_capture_failure(
                    &slot,
                    &live_surfaces,
                    &mut consecutive_failures,
                    "capture_failed",
                    "iOS simulator frame buffer reset failed.",
                );
            }
            if sleep_or_cancel(RECONNECT_BACKOFF, cancel_rx).await {
                break;
            }
            continue;
        }
        #[cfg(any(test, feature = "test-support"))]
        let xcrun = super::LiveSurfaceBridgeManager::resolve_tool(&tool_overrides, "xcrun");
        #[cfg(not(any(test, feature = "test-support")))]
        let xcrun = tool_path("xcrun");
        let raw = run_bounded_stdout_command_cancellable(
            &xcrun,
            &args,
            CAPTURE_TIMEOUT,
            MAX_DUMPSYS_BYTES,
            cancel_rx,
        )
        .await;
        match raw {
            Ok(CommandOutcome::Cancelled) => break,
            Ok(CommandOutcome::Output(_)) => {
                let frame_res =
                    read_bounded_frame_file(&frame_path, LIVE_SURFACE_MAX_FRAME_BYTES).await;
                let _ = remove_frame_file(&frame_path).await;
                let frame_valid = match frame_res {
                    Ok(bytes) => image::decode_frame(bytes, true),
                    Err(err) => Err(err),
                };
                if let Ok(decoded) = frame_valid {
                    consecutive_failures = 0;
                    if forced_check_only {
                        clear_forced_pause(&slot, &live_surfaces);
                    }
                    publish_decoded_frame(&slot, &last_dimensions, decoded);
                } else if !forced_check_only {
                    record_capture_failure(
                        &slot,
                        &live_surfaces,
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
                let _ = remove_frame_file(&frame_path).await;
                let combined = format!("{}\n{}", err.message, err.stderr);
                if let Some((code, msg)) = validate::detect_ios_screen_restriction(&combined) {
                    apply_screen_restriction(&slot, &live_surfaces, code, msg);
                } else if !forced_check_only {
                    record_capture_failure(
                        &slot,
                        &live_surfaces,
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
    temp_dir.cleanup().await;
}

pub(super) enum IosInputBackend {
    Idb(PathBuf),
    Axe(PathBuf),
}

struct IosInputCommand<'a> {
    args: Vec<String>,
    stdin: Option<&'a [u8]>,
}

pub(super) fn select_ios_input_backend(
    #[cfg(any(test, feature = "test-support"))] tool_overrides: &Arc<
        Mutex<std::collections::BTreeMap<String, PathBuf>>,
    >,
) -> Option<IosInputBackend> {
    #[cfg(any(test, feature = "test-support"))]
    {
        let (idb_override, axe_override) = {
            let map = tool_overrides.lock().unwrap_or_else(|e| e.into_inner());
            (map.get("idb").cloned(), map.get("axe").cloned())
        };
        let idb = match idb_override {
            Some(path) => crate::qa_tooling::is_executable_file(&path).then_some(path),
            None => idb_companion_present().then(|| tool_path("idb")),
        };
        if let Some(path) = idb {
            return Some(IosInputBackend::Idb(path));
        }
        let axe = match axe_override {
            Some(path) => crate::qa_tooling::is_executable_file(&path).then_some(path),
            None => ios_input_tooling_present().then(|| tool_path("axe")),
        };
        axe.map(IosInputBackend::Axe)
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        if idb_companion_present() {
            Some(IosInputBackend::Idb(tool_path("idb")))
        } else if ios_input_tooling_present() {
            Some(IosInputBackend::Axe(tool_path("axe")))
        } else {
            None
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
    if matches!(action, LiveSurfaceInputAction::Scroll { .. }) {
        return Err((
            "unsupported_action".to_owned(),
            "Scroll wheel input is not supported on iOS simulator.".to_owned(),
        ));
    }
    let Some(backend) = select_ios_input_backend(
        #[cfg(any(test, feature = "test-support"))]
        tool_overrides,
    ) else {
        return Err((
            "unsupported_action".to_owned(),
            "iOS simulator input helper (idb or axe) is not installed.".to_owned(),
        ));
    };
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
        .map_err(|msg| ("geometry_unavailable".to_owned(), msg))?
    } else {
        1.0
    };
    match backend {
        IosInputBackend::Idb(idb) => {
            let args = build_idb_args(udid, dimensions, scale, action)?;
            run_status_command(&idb, &args, INPUT_TIMEOUT)
                .await
                .map_err(|err| ("dispatch_failed".to_owned(), err))
        }
        IosInputBackend::Axe(axe) => {
            let cmd = build_axe_command(udid, dimensions, scale, action)?;
            let timeout = match action {
                LiveSurfaceInputAction::Tap { .. } => IOS_AXE_TAP_TIMEOUT,
                LiveSurfaceInputAction::Text { .. } => IOS_AXE_TEXT_TIMEOUT,
                _ => INPUT_TIMEOUT,
            };
            match run_status_command_with_stdin(&axe, &cmd.args, cmd.stdin, timeout).await {
                Ok(()) => Ok(()),
                Err(err)
                    if matches!(action, LiveSurfaceInputAction::Tap { .. })
                        && is_remote_automation_timeout(&err.stderr) =>
                {
                    let LiveSurfaceInputAction::Tap { point } = action else {
                        return Err(("dispatch_failed".to_owned(), err.message));
                    };
                    let touch_args = build_axe_touch_args(udid, dimensions, scale, point)?;
                    run_status_command_with_stdin(&axe, &touch_args, None, IOS_AXE_TAP_TIMEOUT)
                        .await
                        .map_err(|touch_err| ("dispatch_failed".to_owned(), touch_err.message))
                }
                Err(err) => Err(("dispatch_failed".to_owned(), err.message)),
            }
        }
    }
}

fn build_axe_command<'a>(
    udid: &str,
    dimensions: Option<(u32, u32)>,
    scale: f64,
    action: &'a LiveSurfaceInputAction,
) -> Result<IosInputCommand<'a>, (String, String)> {
    let eff_scale = if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        return Err((
            "geometry_unavailable".to_owned(),
            "Invalid iOS display scale.".to_owned(),
        ));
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
            Ok(IosInputCommand {
                args: vec![
                    "tap".to_owned(),
                    "-x".to_owned(),
                    format_point(px / eff_scale),
                    "-y".to_owned(),
                    format_point(py / eff_scale),
                    "--udid".to_owned(),
                    udid.to_owned(),
                ],
                stdin: None,
            })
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
            Ok(IosInputCommand {
                args: vec![
                    "swipe".to_owned(),
                    "--start-x".to_owned(),
                    format_point(sx / eff_scale),
                    "--start-y".to_owned(),
                    format_point(sy / eff_scale),
                    "--end-x".to_owned(),
                    format_point(ex / eff_scale),
                    "--end-y".to_owned(),
                    format_point(ey / eff_scale),
                    "--duration".to_owned(),
                    format!("{secs:.3}"),
                    "--udid".to_owned(),
                    udid.to_owned(),
                ],
                stdin: None,
            })
        }
        LiveSurfaceInputAction::Key { key } => match key {
            LiveSurfaceKey::Home => Ok(IosInputCommand {
                args: vec![
                    "button".to_owned(),
                    "home".to_owned(),
                    "--udid".to_owned(),
                    udid.to_owned(),
                ],
                stdin: None,
            }),
            LiveSurfaceKey::Enter => Ok(IosInputCommand {
                args: vec![
                    "key".to_owned(),
                    "40".to_owned(),
                    "--udid".to_owned(),
                    udid.to_owned(),
                ],
                stdin: None,
            }),
            LiveSurfaceKey::Back => Err((
                "unsupported_action".to_owned(),
                "Back navigation is not supported on iOS simulator.".to_owned(),
            )),
        },
        LiveSurfaceInputAction::Text { text, .. } => {
            validate::validate_ios_axe_text(text).map_err(|(code, msg)| (code.to_owned(), msg))?;
            Ok(IosInputCommand {
                args: vec![
                    "type".to_owned(),
                    "--stdin".to_owned(),
                    "--udid".to_owned(),
                    udid.to_owned(),
                ],
                stdin: Some(text.as_bytes()),
            })
        }
        LiveSurfaceInputAction::Scroll { .. } => Err((
            "unsupported_action".to_owned(),
            "Scroll wheel input is not supported on iOS simulator.".to_owned(),
        )),
    }
}

fn build_axe_touch_args(
    udid: &str,
    dimensions: Option<(u32, u32)>,
    scale: f64,
    point: &af_protocol::live_surface::LiveSurfaceNormalizedPoint,
) -> Result<Vec<String>, (String, String)> {
    let eff_scale = if scale.is_finite() && scale >= 1.0 {
        scale
    } else {
        return Err((
            "geometry_unavailable".to_owned(),
            "Invalid iOS display scale.".to_owned(),
        ));
    };
    let (w, h) = dimensions.ok_or_else(|| {
        (
            "geometry_unavailable".to_owned(),
            "Frame dimensions are not yet known.".to_owned(),
        )
    })?;
    let px = f64::from(validate::normalized_to_pixel(point.x, w));
    let py = f64::from(validate::normalized_to_pixel(point.y, h));
    Ok(vec![
        "touch".to_owned(),
        "-x".to_owned(),
        format_point(px / eff_scale),
        "-y".to_owned(),
        format_point(py / eff_scale),
        "--down".to_owned(),
        "--up".to_owned(),
        "--udid".to_owned(),
        udid.to_owned(),
    ])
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
        return Err((
            "geometry_unavailable".to_owned(),
            "Invalid iOS display scale.".to_owned(),
        ));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn capture_temp_dir_is_private_and_cleaned_up_on_drop() {
        let dir = CaptureTempDir::create()
            .await
            .expect("create capture temp dir");
        let dir_path = dir.path().to_path_buf();
        let frame_path = dir_path.join("frame.jpg");
        assert!(dir_path.starts_with(std::env::temp_dir()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = tokio::fs::metadata(&dir_path)
                .await
                .expect("metadata")
                .permissions()
                .mode()
                & 0o777;
            assert_eq!(mode, 0o700);
        }
        tokio::fs::write(&frame_path, b"abc").await.expect("write");
        remove_frame_file(&frame_path).await.expect("remove");
        remove_frame_file(&frame_path)
            .await
            .expect("remove missing ok");
        assert!(!frame_path.exists());
        tokio::fs::write(&frame_path, b"def").await.expect("write");
        drop(dir);
        for _ in 0..50 {
            if !dir_path.exists() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert!(!dir_path.exists());
    }

    #[tokio::test]
    async fn read_bounded_frame_file_enforces_bounds_and_regular_file() {
        let dir = CaptureTempDir::create()
            .await
            .expect("create capture temp dir");
        let dir_path = dir.path().to_path_buf();
        let frame_path = dir_path.join("frame.jpg");
        assert!(read_bounded_frame_file(&frame_path, 16).await.is_err());

        tokio::fs::write(&frame_path, b"").await.expect("empty");
        assert!(read_bounded_frame_file(&frame_path, 16).await.is_err());

        tokio::fs::write(&frame_path, vec![1u8; 17])
            .await
            .expect("oversized");
        assert!(read_bounded_frame_file(&frame_path, 16).await.is_err());

        tokio::fs::write(&frame_path, vec![2u8; 16])
            .await
            .expect("exact");
        let data = read_bounded_frame_file(&frame_path, 16)
            .await
            .expect("exact size allowed");
        assert_eq!(data, vec![2u8; 16]);

        #[cfg(unix)]
        {
            let target = dir.path().join("real.jpg");
            let link = dir.path().join("link.jpg");
            tokio::fs::write(&target, b"ok").await.expect("target");
            std::os::unix::fs::symlink(&target, &link).expect("symlink");
            assert!(read_bounded_frame_file(&link, 16).await.is_err());
        }

        dir.cleanup().await;
        assert!(!dir_path.exists());
    }
}
