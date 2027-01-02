pub mod android;
pub mod chrome;
pub mod image;
pub mod ios;
pub mod validate;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, Weak};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_protocol::live_surface::{
    LIVE_SURFACE_ERROR_DEVICE_LOCKED, LIVE_SURFACE_FRAME_VERSION, LiveSurfaceFrameHeader,
    LiveSurfaceInputAction, LiveSurfaceKind, LiveSurfacePauseReason, LiveSurfaceState,
};
use tokio::sync::watch;

use crate::features::browser_live::LiveBrowserManager;
use crate::live_surface_sessions::{
    InputSinkFuture, LiveSurfaceInputSink, LiveSurfaceSessionManager, LiveSurfaceSlot,
};

const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(25);
const RECONNECT_BACKOFF: Duration = Duration::from_millis(250);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const DUMP_TIMEOUT: Duration = Duration::from_secs(2);
const INPUT_TIMEOUT: Duration = Duration::from_secs(5);
const IOS_AXE_TAP_TIMEOUT: Duration = Duration::from_secs(15);
const IOS_AXE_TEXT_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_FRAME_QUALITY: u8 = 75;
const RECONNECTING_THRESHOLD: u32 = 2;
const ERROR_THRESHOLD: u32 = 10;
const CHILD_REAP_TIMEOUT: Duration = Duration::from_secs(1);
const MAX_STDERR_BYTES: usize = 8 * 1024;
const MAX_DUMPSYS_BYTES: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CaptureMode {
    Stop,
    IdleWait,
    ForcedPauseCheck,
    Capture(Duration),
}

#[derive(Clone)]
struct BridgeEntry {
    session_id: String,
    kind: LiveSurfaceKind,
    target_id: Option<String>,
    initial_url: Option<String>,
    slot: Arc<LiveSurfaceSlot>,
    live_surfaces: Weak<LiveSurfaceSessionManager>,
    live_browser: Option<Arc<LiveBrowserManager>>,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
    resolved_android_serial: Arc<Mutex<Option<String>>>,
    wait_for_android_boot: bool,
    #[cfg(any(test, feature = "test-support"))]
    tool_overrides: Arc<Mutex<BTreeMap<String, std::path::PathBuf>>>,
}

#[derive(Default)]
pub struct LiveSurfaceBridgeManager {
    entries: Mutex<BTreeMap<String, BridgeEntry>>,
    #[cfg(any(test, feature = "test-support"))]
    tool_overrides: Arc<Mutex<BTreeMap<String, std::path::PathBuf>>>,
}

struct BridgeEntryDropGuard {
    manager: Arc<LiveSurfaceBridgeManager>,
    surface_id: String,
}

impl Drop for BridgeEntryDropGuard {
    fn drop(&mut self) {
        self.manager.detach_surface(&self.surface_id);
    }
}

impl LiveSurfaceBridgeManager {
    pub fn new() -> Self {
        Self::default()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_tool_path(&self, name: &str, path: Option<std::path::PathBuf>) {
        let mut map = self
            .tool_overrides
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        match path {
            Some(p) => {
                map.insert(name.to_owned(), p);
            }
            None => {
                map.remove(name);
            }
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn has_test_tool_override(&self, name: &str) -> bool {
        Self::has_tool_override(&self.tool_overrides, name)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn ios_live_input_available(&self) -> bool {
        Self::has_ios_live_input(&self.tool_overrides)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn has_ios_live_input(
        overrides: &Arc<Mutex<BTreeMap<String, std::path::PathBuf>>>,
    ) -> bool {
        ios::select_ios_input_backend(overrides).is_some()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn test_tool_overrides(&self) -> Arc<Mutex<BTreeMap<String, std::path::PathBuf>>> {
        Arc::clone(&self.tool_overrides)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn resolve_tool(
        overrides: &Arc<Mutex<BTreeMap<String, std::path::PathBuf>>>,
        name: &str,
    ) -> std::path::PathBuf {
        if let Some(p) = overrides
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
        {
            return p;
        }
        crate::qa_tooling::tool_path(name)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn has_tool_override(
        overrides: &Arc<Mutex<BTreeMap<String, std::path::PathBuf>>>,
        name: &str,
    ) -> bool {
        overrides
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(name)
    }

    pub fn attach_surface(
        self: &Arc<Self>,
        live_surfaces: &Arc<LiveSurfaceSessionManager>,
        surface_id: &str,
        live_browser: Option<Arc<LiveBrowserManager>>,
        target_id: Option<String>,
        initial_url: Option<String>,
    ) {
        self.attach_surface_with_boot_wait(
            live_surfaces,
            surface_id,
            live_browser,
            target_id,
            initial_url,
            false,
        );
    }

    pub fn attach_surface_with_boot_wait(
        self: &Arc<Self>,
        live_surfaces: &Arc<LiveSurfaceSessionManager>,
        surface_id: &str,
        live_browser: Option<Arc<LiveBrowserManager>>,
        target_id: Option<String>,
        initial_url: Option<String>,
        wait_for_android_boot: bool,
    ) {
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let Some(slot) = live_surfaces.get_slot(surface_id) else {
            return;
        };
        let last_dimensions = Arc::new(Mutex::new(None));
        let initial_resolved_android_serial = target_id
            .as_deref()
            .filter(|t| {
                slot.kind == LiveSurfaceKind::Android
                    && !wait_for_android_boot
                    && !t.starts_with("avd:")
            })
            .map(ToOwned::to_owned);
        let resolved_android_serial = Arc::new(Mutex::new(initial_resolved_android_serial));
        let entry = BridgeEntry {
            session_id: slot.session_id.clone(),
            kind: slot.kind,
            target_id,
            initial_url,
            slot: Arc::clone(&slot),
            live_surfaces: Arc::downgrade(live_surfaces),
            live_browser,
            last_dimensions: Arc::clone(&last_dimensions),
            resolved_android_serial,
            wait_for_android_boot,
            #[cfg(any(test, feature = "test-support"))]
            tool_overrides: Arc::clone(&self.tool_overrides),
        };
        {
            let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(surface_id.to_owned(), entry.clone());
        }
        let (cancel_tx, cancel_rx) = watch::channel(false);
        let guard = BridgeEntryDropGuard {
            manager: Arc::clone(self),
            surface_id: surface_id.to_owned(),
        };
        let task = rt.spawn(async move {
            let _guard = guard;
            run_bridge_loop(entry, cancel_rx).await;
        });
        slot.attach_bridge(cancel_tx, task);
    }

    pub fn detach_surface(&self, surface_id: &str) {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(surface_id);
    }

    fn entry(&self, surface_id: &str) -> Option<BridgeEntry> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(surface_id)
            .cloned()
    }
}

impl LiveSurfaceInputSink for LiveSurfaceBridgeManager {
    fn dispatch_input<'a>(
        &'a self,
        surface_id: &'a str,
        kind: LiveSurfaceKind,
        action: &'a LiveSurfaceInputAction,
    ) -> InputSinkFuture<'a> {
        Box::pin(async move {
            let Some(entry) = self.entry(surface_id) else {
                return Err((
                    "bridge_unavailable".to_owned(),
                    "Live surface bridge is not attached.".to_owned(),
                ));
            };
            let dims = entry
                .last_dimensions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .or_else(|| entry.slot.latest_geometry().map(|g| (g.width, g.height)));
            match kind {
                LiveSurfaceKind::Chrome => {
                    let Some(browser) = entry.live_browser.as_ref() else {
                        return Err((
                            "browser_unavailable".to_owned(),
                            "Live browser manager is unavailable.".to_owned(),
                        ));
                    };
                    chrome::dispatch_input(
                        browser,
                        &entry.session_id,
                        entry.initial_url.as_deref(),
                        action,
                    )
                    .await
                }
                LiveSurfaceKind::Ios => {
                    let udid = entry.target_id.as_deref().unwrap_or("booted");
                    ios::dispatch_input(
                        udid,
                        dims,
                        action,
                        #[cfg(any(test, feature = "test-support"))]
                        &entry.tool_overrides,
                    )
                    .await
                }
                LiveSurfaceKind::Android => {
                    let Some(target) = entry.target_id.as_deref() else {
                        return Err((
                            "invalid_target_id".to_owned(),
                            "Android targetId is required.".to_owned(),
                        ));
                    };
                    let resolved = entry
                        .resolved_android_serial
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .clone();
                    let serial = match resolved {
                        Some(s) => s,
                        None if target.starts_with("avd:") || entry.wait_for_android_boot => {
                            return Err((
                                "device_booting".to_owned(),
                                "Android emulator is still booting.".to_owned(),
                            ));
                        }
                        None => target.to_owned(),
                    };
                    android::dispatch_input(
                        &serial,
                        dims,
                        action,
                        #[cfg(any(test, feature = "test-support"))]
                        &entry.tool_overrides,
                    )
                    .await
                }
                LiveSurfaceKind::Unknown => Err((
                    "unsupported_action".to_owned(),
                    "Unsupported live surface kind.".to_owned(),
                )),
            }
        })
    }
}

async fn run_bridge_loop(entry: BridgeEntry, mut cancel_rx: watch::Receiver<bool>) {
    match entry.kind {
        LiveSurfaceKind::Chrome => {
            let Some(browser) = entry.live_browser.clone() else {
                let mut failures = ERROR_THRESHOLD;
                record_capture_failure(
                    &entry.slot,
                    &entry.live_surfaces,
                    &mut failures,
                    "browser_unavailable",
                    "Live browser manager is unavailable.",
                );
                return;
            };
            chrome::run_capture_loop(
                entry.slot,
                entry.live_surfaces,
                browser,
                entry.session_id,
                entry.initial_url,
                entry.last_dimensions,
                &mut cancel_rx,
            )
            .await;
        }
        LiveSurfaceKind::Ios => {
            let udid = entry.target_id.unwrap_or_else(|| "booted".to_owned());
            if validate::validate_ios_udid(&udid).is_err() {
                let mut failures = ERROR_THRESHOLD;
                record_capture_failure(
                    &entry.slot,
                    &entry.live_surfaces,
                    &mut failures,
                    "invalid_target_id",
                    "Invalid iOS simulator UDID.",
                );
                return;
            }
            ios::run_capture_loop(
                entry.slot,
                entry.live_surfaces,
                udid,
                entry.last_dimensions,
                &mut cancel_rx,
                #[cfg(any(test, feature = "test-support"))]
                entry.tool_overrides,
            )
            .await;
        }
        LiveSurfaceKind::Android => {
            let Some(serial) = entry.target_id else {
                let mut failures = ERROR_THRESHOLD;
                record_capture_failure(
                    &entry.slot,
                    &entry.live_surfaces,
                    &mut failures,
                    "invalid_target_id",
                    "Android targetId is required.",
                );
                return;
            };
            let is_avd = serial.starts_with("avd:");
            if is_avd {
                if crate::qa_browser::mobile::parse_android_avd_target(&serial).is_none() {
                    let mut failures = ERROR_THRESHOLD;
                    record_capture_failure(
                        &entry.slot,
                        &entry.live_surfaces,
                        &mut failures,
                        "invalid_target_id",
                        "Invalid Android AVD device ID.",
                    );
                    return;
                }
            } else if validate::validate_android_serial(&serial).is_err() {
                let mut failures = ERROR_THRESHOLD;
                record_capture_failure(
                    &entry.slot,
                    &entry.live_surfaces,
                    &mut failures,
                    "invalid_target_id",
                    "Invalid Android serial.",
                );
                return;
            }
            android::run_capture_loop(
                android::AndroidCaptureConfig {
                    slot: entry.slot,
                    live_surfaces: entry.live_surfaces,
                    target: serial,
                    wait_for_boot: entry.wait_for_android_boot,
                    resolved_serial: entry.resolved_android_serial,
                    last_dimensions: entry.last_dimensions,
                    #[cfg(any(test, feature = "test-support"))]
                    tool_overrides: entry.tool_overrides,
                },
                &mut cancel_rx,
            )
            .await;
        }
        LiveSurfaceKind::Unknown => {}
    }
}

pub(super) fn publish_decoded_frame(
    slot: &LiveSurfaceSlot,
    last_dimensions: &Mutex<Option<(u32, u32)>>,
    frame: image::DecodedFrame,
) {
    *last_dimensions.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((u32::from(frame.width), u32::from(frame.height)));
    let timestamp_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);
    let header = LiveSurfaceFrameHeader {
        version: LIVE_SURFACE_FRAME_VERSION,
        codec: frame.codec,
        rotation_deg: 0,
        generation: slot.current_generation(),
        frame_seq: 0,
        timestamp_ms,
        width: frame.width,
        height: frame.height,
    };
    let _ = slot.publish_frame(header, frame.payload);
}

pub(super) fn record_capture_failure(
    slot: &LiveSurfaceSlot,
    live_surfaces: &Weak<LiveSurfaceSessionManager>,
    consecutive_failures: &mut u32,
    reason_code: &str,
    message: &str,
) {
    *consecutive_failures = consecutive_failures.saturating_add(1);
    if *consecutive_failures >= ERROR_THRESHOLD {
        if let Some(mgr) = live_surfaces.upgrade() {
            mgr.fail_surface_and_release(&slot.surface_id, reason_code, message);
        } else {
            slot.note_capture_state(LiveSurfaceState::Error, Some(reason_code), Some(message));
        }
    } else if *consecutive_failures >= RECONNECTING_THRESHOLD {
        slot.note_capture_state(
            LiveSurfaceState::Reconnecting,
            Some(reason_code),
            Some(message),
        );
    }
}

pub(super) fn apply_screen_restriction(
    slot: &LiveSurfaceSlot,
    live_surfaces: &Weak<LiveSurfaceSessionManager>,
    code: &str,
    message: &str,
) {
    let target_reason = if code == LIVE_SURFACE_ERROR_DEVICE_LOCKED {
        LiveSurfacePauseReason::DeviceLocked
    } else {
        LiveSurfacePauseReason::SensitiveScreen
    };
    if slot.current_forced_pause_reason() == Some(target_reason) {
        return;
    }
    let Some(mgr) = live_surfaces.upgrade() else {
        return;
    };
    if target_reason == LiveSurfacePauseReason::DeviceLocked {
        let _ = mgr.pause_for_device_lock(&slot.surface_id, message);
    } else {
        let _ = mgr.redact_sensitive_screen(&slot.surface_id, message);
    }
}

pub(super) fn clear_forced_pause(
    slot: &LiveSurfaceSlot,
    live_surfaces: &Weak<LiveSurfaceSessionManager>,
) {
    if slot.current_forced_pause_reason().is_none() {
        return;
    }
    if let Some(mgr) = live_surfaces.upgrade() {
        let _ = mgr.clear_server_forced_pause(&slot.surface_id);
    }
}

pub(super) fn capture_mode(slot: &LiveSurfaceSlot) -> CaptureMode {
    let hint = slot.capture_hint();
    if hint.shutdown || hint.state.is_terminal() {
        return CaptureMode::Stop;
    }
    if hint.connected_viewers == 0 {
        return CaptureMode::IdleWait;
    }
    if hint.server_forced_pause {
        return CaptureMode::ForcedPauseCheck;
    }
    if hint.active_viewers == 0 || hint.state == LiveSurfaceState::Paused {
        return CaptureMode::IdleWait;
    }
    let fps = u64::from(hint.max_fps.clamp(1, 30));
    CaptureMode::Capture(Duration::from_millis((1000 / fps).max(33)))
}

pub(super) async fn sleep_or_cancel(
    duration: Duration,
    cancel_rx: &mut watch::Receiver<bool>,
) -> bool {
    if *cancel_rx.borrow() {
        return true;
    }
    tokio::select! {
        biased;
        changed = cancel_rx.changed() => changed.is_err() || *cancel_rx.borrow(),
        () = tokio::time::sleep(duration) => false,
    }
}

pub(super) struct CommandError {
    pub(super) message: String,
    pub(super) stderr: String,
}

pub(super) enum CommandOutcome {
    Output(Vec<u8>),
    Cancelled,
}

async fn reap_child(child: &mut tokio::process::Child) {
    let _ = child.start_kill();
    let _ = tokio::time::timeout(CHILD_REAP_TIMEOUT, child.wait()).await;
}

async fn wait_for_cancel(cancel_rx: Option<&mut watch::Receiver<bool>>) {
    let Some(rx) = cancel_rx else {
        std::future::pending::<()>().await;
        return;
    };
    loop {
        if *rx.borrow() || rx.changed().await.is_err() {
            return;
        }
    }
}

pub(super) async fn run_bounded_stdout_command(
    program: &std::path::Path,
    args: &[String],
    timeout: Duration,
    max_bytes: usize,
) -> Result<Vec<u8>, CommandError> {
    match run_bounded_stdout_command_inner(program, args, timeout, max_bytes, None).await {
        Ok(CommandOutcome::Output(bytes)) => Ok(bytes),
        Ok(CommandOutcome::Cancelled) => Err(CommandError {
            message: "command cancelled".to_owned(),
            stderr: String::new(),
        }),
        Err(err) => Err(err),
    }
}

pub(super) async fn run_bounded_stdout_command_cancellable(
    program: &std::path::Path,
    args: &[String],
    timeout: Duration,
    max_bytes: usize,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<CommandOutcome, CommandError> {
    run_bounded_stdout_command_inner(program, args, timeout, max_bytes, Some(cancel_rx)).await
}

fn new_external_tool_command(
    program: &std::path::Path,
    args: &[String],
) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(program);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    cmd.args(args).kill_on_drop(true);
    cmd
}

async fn run_bounded_stdout_command_inner(
    program: &std::path::Path,
    args: &[String],
    timeout: Duration,
    max_bytes: usize,
    cancel_rx: Option<&mut watch::Receiver<bool>>,
) -> Result<CommandOutcome, CommandError> {
    use tokio::io::AsyncReadExt;

    if cancel_rx.as_ref().is_some_and(|rx| *rx.borrow()) {
        return Ok(CommandOutcome::Cancelled);
    }

    let mut child = new_external_tool_command(program, args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|err| CommandError {
            message: format!("spawn failed: {err}"),
            stderr: String::new(),
        })?;

    let Some(mut stdout) = child.stdout.take() else {
        reap_child(&mut child).await;
        return Err(CommandError {
            message: "missing stdout pipe".to_owned(),
            stderr: String::new(),
        });
    };
    let mut stderr = child.stderr.take();

    let cap = max_bytes.saturating_add(1);
    let result = tokio::select! {
        biased;
        () = wait_for_cancel(cancel_rx) => Ok(CommandOutcome::Cancelled),
        res = tokio::time::timeout(timeout, async {
            let read_stdout = async {
                let mut buf = Vec::new();
                let mut chunk = vec![0u8; 16 * 1024];
                loop {
                    let n = stdout
                        .read(&mut chunk)
                        .await
                        .map_err(|err| format!("read failed: {err}"))?;
                    if n == 0 {
                        break;
                    }
                    if buf.len().saturating_add(n) > cap {
                        return Err("frame exceeds maximum size".to_owned());
                    }
                    buf.extend_from_slice(&chunk[..n]);
                }
                Ok(buf)
            };
            let read_stderr = async {
                let mut err_buf = Vec::new();
                if let Some(ref mut err_pipe) = stderr {
                    let mut tmp = vec![0u8; 2048];
                    while let Ok(n) = err_pipe.read(&mut tmp).await {
                        if n == 0 {
                            break;
                        }
                        if err_buf.len() < MAX_STDERR_BYTES {
                            let take = (MAX_STDERR_BYTES - err_buf.len()).min(n);
                            err_buf.extend_from_slice(&tmp[..take]);
                        }
                    }
                }
                String::from_utf8_lossy(&err_buf).into_owned()
            };
            let (stdout_res, stderr_text) = tokio::join!(read_stdout, read_stderr);
            let buf = stdout_res.map_err(|message| CommandError {
                message,
                stderr: stderr_text.clone(),
            })?;
            let status = child.wait().await.map_err(|err| CommandError {
                message: format!("wait failed: {err}"),
                stderr: stderr_text.clone(),
            })?;
            if !status.success() {
                return Err(CommandError {
                    message: format!("command exited with {status}"),
                    stderr: stderr_text,
                });
            }
            Ok(buf)
        }) => match res {
            Ok(Ok(bytes)) => Ok(CommandOutcome::Output(bytes)),
            Ok(Err(err)) => Err(err),
            Err(_) => Err(CommandError {
                message: "command timed out".to_owned(),
                stderr: String::new(),
            }),
        },
    };

    if !matches!(result, Ok(CommandOutcome::Output(_))) {
        reap_child(&mut child).await;
    }
    result
}

pub(super) async fn run_status_command(
    program: &std::path::Path,
    args: &[String],
    timeout: Duration,
) -> Result<(), String> {
    run_status_command_with_stdin(program, args, None, timeout)
        .await
        .map_err(|err| err.message)
}

pub(super) async fn run_status_command_with_stdin(
    program: &std::path::Path,
    args: &[String],
    stdin_bytes: Option<&[u8]>,
    timeout: Duration,
) -> Result<(), CommandError> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut cmd = new_external_tool_command(program, args);
    cmd.stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped());
    if stdin_bytes.is_some() {
        cmd.stdin(std::process::Stdio::piped());
    } else {
        cmd.stdin(std::process::Stdio::null());
    }
    let mut child = cmd.spawn().map_err(|err| CommandError {
        message: format!("spawn failed: {err}"),
        stderr: String::new(),
    })?;
    let mut stdin = child.stdin.take();
    let mut stderr = child.stderr.take();

    let result = tokio::time::timeout(timeout, async {
        let write_stdin = async {
            if let Some(bytes) = stdin_bytes {
                let Some(mut pipe) = stdin.take() else {
                    return Err("missing stdin pipe".to_owned());
                };
                let res = pipe
                    .write_all(bytes)
                    .await
                    .map_err(|err| format!("stdin write failed: {err}"));
                drop(pipe);
                res
            } else {
                Ok(())
            }
        };
        let read_stderr = async {
            let mut err_buf = Vec::new();
            if let Some(ref mut err_pipe) = stderr {
                let mut tmp = vec![0u8; 2048];
                while let Ok(n) = err_pipe.read(&mut tmp).await {
                    if n == 0 {
                        break;
                    }
                    if err_buf.len() < MAX_STDERR_BYTES {
                        let take = (MAX_STDERR_BYTES - err_buf.len()).min(n);
                        err_buf.extend_from_slice(&tmp[..take]);
                    }
                }
            }
            String::from_utf8_lossy(&err_buf).into_owned()
        };
        let (stdin_res, stderr_text) = tokio::join!(write_stdin, read_stderr);
        let status = child.wait().await.map_err(|err| CommandError {
            message: format!("wait failed: {err}"),
            stderr: stderr_text.clone(),
        })?;
        if !status.success() {
            return Err(CommandError {
                message: format!("command exited with {status}"),
                stderr: stderr_text,
            });
        }
        stdin_res.map_err(|message| CommandError {
            message,
            stderr: stderr_text,
        })
    })
    .await;

    match result {
        Ok(Ok(())) => Ok(()),
        Ok(Err(err)) => {
            reap_child(&mut child).await;
            Err(err)
        }
        Err(_) => {
            reap_child(&mut child).await;
            Err(CommandError {
                message: "command timed out".to_owned(),
                stderr: String::new(),
            })
        }
    }
}
