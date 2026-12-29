use std::path::Path;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, Instant};

use af_protocol::live_surface::{
    LIVE_SURFACE_MAX_FRAME_BYTES, LiveSurfaceInputAction, LiveSurfaceKey,
};
use tokio::sync::watch;

use crate::live_surface_sessions::{LiveSurfaceSessionManager, LiveSurfaceSlot};
use crate::qa_browser::mobile::{
    AndroidAvdBootOutcome, AndroidBootMode, boot_android_avd_cancellable,
    check_android_boot_completed, clear_pending_android_avd, find_running_android_avd_serial,
    parse_android_avd_target, poll_pending_android_avd_failure,
};
#[cfg(not(any(test, feature = "test-support")))]
use crate::qa_tooling::tool_path;

use super::{
    CAPTURE_TIMEOUT, CaptureMode, DUMP_TIMEOUT, IDLE_POLL_INTERVAL, INPUT_TIMEOUT,
    MAX_DUMPSYS_BYTES, RECONNECT_BACKOFF, apply_screen_restriction, capture_mode,
    clear_forced_pause, image, publish_decoded_frame, record_capture_failure,
    run_bounded_stdout_command, run_status_command, sleep_or_cancel, validate,
};

const ANDROID_AVD_BOOT_TIMEOUT: Duration = Duration::from_secs(120);
const ANDROID_AVD_BOOT_POLL_INTERVAL: Duration = Duration::from_millis(500);

fn is_surface_stopped(slot: &LiveSurfaceSlot) -> bool {
    let hint = slot.capture_hint();
    hint.shutdown || hint.state.is_terminal()
}

fn fail_surface(
    slot: &LiveSurfaceSlot,
    live_surfaces: &Weak<LiveSurfaceSessionManager>,
    reason_code: &str,
    message: &str,
) {
    if let Some(mgr) = live_surfaces.upgrade() {
        mgr.fail_surface_and_release(&slot.surface_id, reason_code, message);
    } else {
        slot.note_capture_state(
            af_protocol::live_surface::LiveSurfaceState::Error,
            Some(reason_code),
            Some(message),
        );
    }
}

async fn wait_for_avd_ready(
    slot: &LiveSurfaceSlot,
    avd: &str,
    adb: &Path,
    timeout: Duration,
    poll_interval: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<Option<String>, (&'static str, String)> {
    let deadline = Instant::now() + timeout;
    loop {
        if *cancel_rx.borrow() || is_surface_stopped(slot) {
            return Ok(None);
        }
        if let Some(msg) = poll_pending_android_avd_failure(avd) {
            return Err(("boot_failed", msg));
        }
        let probe = find_running_android_avd_serial(avd, adb);
        let outcome = tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return Ok(None);
                }
                continue;
            }
            res = probe => res,
        };
        if let Ok(Some((serial, true))) = outcome {
            clear_pending_android_avd(avd);
            return Ok(Some(serial));
        }
        if let Some(msg) = poll_pending_android_avd_failure(avd) {
            return Err(("boot_failed", msg));
        }
        let now = Instant::now();
        if now >= deadline {
            return Err((
                "boot_timeout",
                "Android emulator did not finish booting in time.".to_owned(),
            ));
        }
        let wait = poll_interval.min(deadline.saturating_duration_since(now));
        if sleep_or_cancel(wait, cancel_rx).await {
            return Ok(None);
        }
    }
}

async fn wait_for_serial_boot_completed(
    slot: &LiveSurfaceSlot,
    serial: &str,
    adb: &Path,
    timeout: Duration,
    poll_interval: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<bool, (&'static str, &'static str)> {
    let deadline = Instant::now() + timeout;
    loop {
        if *cancel_rx.borrow() || is_surface_stopped(slot) {
            return Ok(false);
        }
        let probe = check_android_boot_completed(serial, adb);
        let outcome = tokio::select! {
            biased;
            changed = cancel_rx.changed() => {
                if changed.is_err() || *cancel_rx.borrow() {
                    return Ok(false);
                }
                continue;
            }
            res = probe => res,
        };
        if matches!(outcome, Ok(true)) {
            return Ok(true);
        }
        let now = Instant::now();
        if now >= deadline {
            return Err((
                "boot_timeout",
                "Android emulator did not finish booting in time.",
            ));
        }
        let wait = poll_interval.min(deadline.saturating_duration_since(now));
        if sleep_or_cancel(wait, cancel_rx).await {
            return Ok(false);
        }
    }
}

pub(super) struct AndroidCaptureConfig {
    pub(super) slot: Arc<LiveSurfaceSlot>,
    pub(super) live_surfaces: Weak<LiveSurfaceSessionManager>,
    pub(super) target: String,
    pub(super) wait_for_boot: bool,
    pub(super) resolved_serial: Arc<Mutex<Option<String>>>,
    pub(super) last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    #[cfg(any(test, feature = "test-support"))]
    pub(super) tool_overrides: Arc<Mutex<std::collections::BTreeMap<String, std::path::PathBuf>>>,
}

async fn resolve_ready_serial(
    config: &AndroidCaptureConfig,
    timeout: Duration,
    poll_interval: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Option<String> {
    if !config.wait_for_boot && !config.target.starts_with("avd:") {
        return Some(config.target.clone());
    }
    #[cfg(any(test, feature = "test-support"))]
    let adb = super::LiveSurfaceBridgeManager::resolve_tool(&config.tool_overrides, "adb");
    #[cfg(not(any(test, feature = "test-support")))]
    let adb = tool_path("adb");
    if let Some(avd) = parse_android_avd_target(&config.target) {
        #[cfg(any(test, feature = "test-support"))]
        let emulator =
            super::LiveSurfaceBridgeManager::resolve_tool(&config.tool_overrides, "emulator");
        #[cfg(not(any(test, feature = "test-support")))]
        let emulator = tool_path("emulator");
        if *cancel_rx.borrow() || is_surface_stopped(&config.slot) {
            return None;
        }
        let outcome = boot_android_avd_cancellable(
            avd,
            AndroidBootMode::MirrorWindowless,
            &adb,
            &emulator,
            Some(cancel_rx),
        )
        .await;
        let serial = match outcome {
            Ok(AndroidAvdBootOutcome::Cancelled) => return None,
            Ok(AndroidAvdBootOutcome::AlreadyRunning { serial }) => serial,
            Ok(AndroidAvdBootOutcome::AlreadyBooting { .. } | AndroidAvdBootOutcome::Launched) => {
                match wait_for_avd_ready(&config.slot, avd, &adb, timeout, poll_interval, cancel_rx)
                    .await
                {
                    Ok(Some(serial)) => serial,
                    Ok(None) => return None,
                    Err((code, msg)) => {
                        fail_surface(&config.slot, &config.live_surfaces, code, &msg);
                        return None;
                    }
                }
            }
            Err(err) => {
                fail_surface(&config.slot, &config.live_surfaces, err.code, &err.message);
                return None;
            }
        };
        if let Some(mgr) = config.live_surfaces.upgrade()
            && let Err(err) = mgr.upgrade_device_claim(&config.slot.surface_id, &serial)
        {
            mgr.fail_surface_and_release(&config.slot.surface_id, err.code, &err.message);
            return None;
        }
        return Some(serial);
    }
    if config.target.starts_with("avd:") {
        fail_surface(
            &config.slot,
            &config.live_surfaces,
            "invalid_target_id",
            "Invalid Android AVD device ID.",
        );
        return None;
    }
    match wait_for_serial_boot_completed(
        &config.slot,
        &config.target,
        &adb,
        timeout,
        poll_interval,
        cancel_rx,
    )
    .await
    {
        Ok(true) => Some(config.target.clone()),
        Ok(false) => None,
        Err((code, msg)) => {
            fail_surface(&config.slot, &config.live_surfaces, code, msg);
            None
        }
    }
}

pub(super) async fn run_capture_loop(
    config: AndroidCaptureConfig,
    cancel_rx: &mut watch::Receiver<bool>,
) {
    let Some(serial) = resolve_ready_serial(
        &config,
        ANDROID_AVD_BOOT_TIMEOUT,
        ANDROID_AVD_BOOT_POLL_INTERVAL,
        cancel_rx,
    )
    .await
    else {
        return;
    };
    *config
        .resolved_serial
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(serial.clone());
    let AndroidCaptureConfig {
        slot,
        live_surfaces,
        last_dimensions,
        #[cfg(any(test, feature = "test-support"))]
        tool_overrides,
        ..
    } = config;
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

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use af_protocol::live_surface::{
        CreateLiveSurfaceRequest, LiveSurfaceKind, LiveSurfaceState, LiveSurfaceViewerMode,
    };
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;

    fn write_exec(path: &Path, body: &str) {
        std::fs::write(path, body).unwrap();
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
    }

    fn make_overrides(
        adb: &Path,
        emulator: &Path,
    ) -> Arc<Mutex<BTreeMap<String, std::path::PathBuf>>> {
        let mut map = BTreeMap::new();
        map.insert("adb".to_owned(), adb.to_path_buf());
        map.insert("emulator".to_owned(), emulator.to_path_buf());
        Arc::new(Mutex::new(map))
    }

    #[tokio::test]
    async fn resolve_ready_serial_cancels_cleanly_and_fails_on_timeout_without_killing_emulator() {
        let dir = std::env::temp_dir().join(format!("af-android-bridge-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let emu_log = dir.join("emu.log");
        let adb_log = dir.join("adb.log");
        let fake_emu = dir.join("emulator");
        let fake_adb = dir.join("adb");
        write_exec(
            &fake_emu,
            &format!(
                "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_Boot\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
                emu_log.display()
            ),
        );
        write_exec(
            &fake_adb,
            &format!(
                "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\nemulator-5554 device model:Pixel_Boot\\n'\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ]; then\n  printf 'Pixel_Boot\\nOK\\n'\n  exit 0\nfi\nif [ \"$3\" = \"shell\" ] && [ \"$4\" = \"getprop\" ]; then\n  printf '0\\n'\n  exit 0\nfi\nexit 0\n",
                adb_log.display()
            ),
        );

        let mgr = Arc::new(LiveSurfaceSessionManager::new());
        let summary_timeout = mgr
            .create_surface_starting(
                "sess-timeout",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("avd:Pixel_Boot".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(10),
                    url: None,
                },
                true,
            )
            .unwrap();
        let slot_timeout = mgr.get_slot(&summary_timeout.surface_id).unwrap();
        let (_tx1, mut rx1) = watch::channel(false);
        let config_timeout = AndroidCaptureConfig {
            slot: Arc::clone(&slot_timeout),
            live_surfaces: Arc::downgrade(&mgr),
            target: "avd:Pixel_Boot".to_owned(),
            wait_for_boot: true,
            resolved_serial: Arc::new(Mutex::new(None)),
            last_dimensions: Arc::new(Mutex::new(None)),
            tool_overrides: make_overrides(&fake_adb, &fake_emu),
        };
        let resolved_timeout = resolve_ready_serial(
            &config_timeout,
            Duration::from_millis(80),
            Duration::from_millis(20),
            &mut rx1,
        )
        .await;
        assert!(resolved_timeout.is_none());
        assert_eq!(slot_timeout.current_state(), LiveSurfaceState::Error);
        assert!(!mgr.has_any_android_avd_claim());
        assert!(!emu_log.exists());
        let adb_calls = std::fs::read_to_string(&adb_log).unwrap_or_default();
        assert!(!adb_calls.contains("emu kill"));

        let summary_cancel = mgr
            .create_surface_starting(
                "sess-cancel",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("avd:Pixel_Boot".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(10),
                    url: None,
                },
                true,
            )
            .unwrap();
        let slot_cancel = mgr.get_slot(&summary_cancel.surface_id).unwrap();
        let (tx2, mut rx2) = watch::channel(false);
        let config_cancel = AndroidCaptureConfig {
            slot: Arc::clone(&slot_cancel),
            live_surfaces: Arc::downgrade(&mgr),
            target: "avd:Pixel_Boot".to_owned(),
            wait_for_boot: true,
            resolved_serial: Arc::new(Mutex::new(None)),
            last_dimensions: Arc::new(Mutex::new(None)),
            tool_overrides: make_overrides(&fake_adb, &fake_emu),
        };
        let cancel_task = tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(40)).await;
            let _ = tx2.send(true);
        });
        let resolved_cancel = resolve_ready_serial(
            &config_cancel,
            Duration::from_secs(5),
            Duration::from_millis(20),
            &mut rx2,
        )
        .await;
        cancel_task.await.unwrap();
        assert!(resolved_cancel.is_none());
        assert_ne!(slot_cancel.current_state(), LiveSurfaceState::Error);
        mgr.delete_surface_async(&summary_cancel.surface_id)
            .await
            .unwrap();
        let adb_calls_after = std::fs::read_to_string(&adb_log).unwrap_or_default();
        assert!(!adb_calls_after.contains("emu kill"));
        mgr.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resolve_ready_serial_fails_fast_when_emulator_exits_nonzero() {
        let dir =
            std::env::temp_dir().join(format!("af-android-bridge-exit-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake_emu = dir.join("emulator");
        let fake_adb = dir.join("adb");
        write_exec(
            &fake_emu,
            "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_Crash\\n'\n  exit 0\nfi\nexit 9\n",
        );
        write_exec(
            &fake_adb,
            "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\n'\n  exit 0\nfi\nexit 0\n",
        );

        let mgr = Arc::new(LiveSurfaceSessionManager::new());
        let summary = mgr
            .create_surface_starting(
                "sess-crash",
                CreateLiveSurfaceRequest {
                    kind: LiveSurfaceKind::Android,
                    target_id: Some("avd:Pixel_Crash".to_owned()),
                    viewer_mode: Some(LiveSurfaceViewerMode::Docked),
                    max_fps: Some(10),
                    url: None,
                },
                true,
            )
            .unwrap();
        let slot = mgr.get_slot(&summary.surface_id).unwrap();
        let (_tx, mut rx) = watch::channel(false);
        let config = AndroidCaptureConfig {
            slot: Arc::clone(&slot),
            live_surfaces: Arc::downgrade(&mgr),
            target: "avd:Pixel_Crash".to_owned(),
            wait_for_boot: true,
            resolved_serial: Arc::new(Mutex::new(None)),
            last_dimensions: Arc::new(Mutex::new(None)),
            tool_overrides: make_overrides(&fake_adb, &fake_emu),
        };
        let started = Instant::now();
        let resolved = resolve_ready_serial(
            &config,
            Duration::from_secs(30),
            Duration::from_millis(20),
            &mut rx,
        )
        .await;
        assert!(resolved.is_none());
        assert!(started.elapsed() < Duration::from_secs(3));
        assert_eq!(slot.current_state(), LiveSurfaceState::Error);
        assert!(!mgr.has_any_android_avd_claim());
        mgr.shutdown().await;
        let _ = std::fs::remove_dir_all(&dir);
    }
}
