pub mod android;
pub mod chrome;
pub mod image;
pub mod ios;
pub mod validate;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_protocol::live_surface::{
    LIVE_SURFACE_FRAME_VERSION, LiveSurfaceFrameHeader, LiveSurfaceInputAction, LiveSurfaceKind,
    LiveSurfaceState,
};
use tokio::sync::watch;

use crate::features::browser_live::LiveBrowserManager;
use crate::live_surface_sessions::{
    InputSinkFuture, LiveSurfaceInputSink, LiveSurfaceSessionManager, LiveSurfaceSlot,
};

const IDLE_POLL_INTERVAL: Duration = Duration::from_millis(25);
const RECONNECT_BACKOFF: Duration = Duration::from_millis(250);
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(5);
const INPUT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_FRAME_QUALITY: u8 = 75;

#[derive(Clone)]
struct BridgeEntry {
    session_id: String,
    kind: LiveSurfaceKind,
    target_id: Option<String>,
    initial_url: Option<String>,
    slot: Arc<LiveSurfaceSlot>,
    live_browser: Option<Arc<LiveBrowserManager>>,
    last_dimensions: Arc<Mutex<Option<(u32, u32)>>>,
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
    pub(super) fn resolve_tool(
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
        let Some(slot) = live_surfaces.get_slot(surface_id) else {
            return;
        };
        let last_dimensions = Arc::new(Mutex::new(None));
        let entry = BridgeEntry {
            session_id: slot.session_id.clone(),
            kind: slot.kind,
            target_id,
            initial_url,
            slot: Arc::clone(&slot),
            live_browser,
            last_dimensions: Arc::clone(&last_dimensions),
            #[cfg(any(test, feature = "test-support"))]
            tool_overrides: Arc::clone(&self.tool_overrides),
        };
        {
            let mut map = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            map.insert(surface_id.to_owned(), entry.clone());
        }
        let Ok(rt) = tokio::runtime::Handle::try_current() else {
            return;
        };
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
                    let Some(serial) = entry.target_id.as_deref() else {
                        return Err((
                            "invalid_target_id".to_owned(),
                            "Android targetId is required.".to_owned(),
                        ));
                    };
                    android::dispatch_input(
                        serial,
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
                return;
            };
            chrome::run_capture_loop(
                entry.slot,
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
                return;
            }
            ios::run_capture_loop(
                entry.slot,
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
                return;
            };
            if validate::validate_android_serial(&serial).is_err() {
                return;
            }
            android::run_capture_loop(
                entry.slot,
                serial,
                entry.last_dimensions,
                &mut cancel_rx,
                #[cfg(any(test, feature = "test-support"))]
                entry.tool_overrides,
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
        generation: 0,
        frame_seq: 0,
        timestamp_ms,
        width: frame.width,
        height: frame.height,
    };
    let _ = slot.publish_frame(header, frame.payload);
}

pub(super) fn should_capture_now(slot: &LiveSurfaceSlot) -> Option<Duration> {
    let hint = slot.capture_hint();
    if hint.shutdown || hint.state.is_terminal() {
        return None;
    }
    if hint.state == LiveSurfaceState::Paused || hint.active_viewers == 0 {
        return Some(Duration::ZERO);
    }
    let fps = u64::from(hint.max_fps.clamp(1, 30));
    Some(Duration::from_millis((1000 / fps).max(33)))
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

pub(super) async fn run_bounded_stdout_command(
    program: &std::path::Path,
    args: &[String],
    timeout: Duration,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    use tokio::io::AsyncReadExt;
    use tokio::process::Command;

    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("spawn failed: {err}"))?;

    let mut stdout = child
        .stdout
        .take()
        .ok_or_else(|| "missing stdout pipe".to_owned())?;

    let cap = max_bytes.saturating_add(1);
    let result = tokio::time::timeout(timeout, async {
        let mut buf = Vec::new();
        let mut chunk = [0u8; 64 * 1024];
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
        let status = child
            .wait()
            .await
            .map_err(|err| format!("wait failed: {err}"))?;
        if !status.success() {
            return Err(format!("command exited with {status}"));
        }
        Ok(buf)
    })
    .await;

    match result {
        Ok(Ok(bytes)) => Ok(bytes),
        Ok(Err(err)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(err)
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err("command timed out".to_owned())
        }
    }
}

pub(super) async fn run_status_command(
    program: &std::path::Path,
    args: &[String],
    timeout: Duration,
) -> Result<(), String> {
    use tokio::process::Command;

    let mut child = Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|err| format!("spawn failed: {err}"))?;

    match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) if status.success() => Ok(()),
        Ok(Ok(status)) => Err(format!("command exited with {status}")),
        Ok(Err(err)) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(format!("wait failed: {err}"))
        }
        Err(_) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err("command timed out".to_owned())
        }
    }
}
