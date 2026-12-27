pub mod bots_routes;
mod cdp;
mod egress;
pub mod handoff;
pub(crate) mod handoff_state;
pub mod public_read;
pub(crate) mod session_store;
pub mod workbench_routes;
pub mod workbench_ws;

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, RwLock as StdRwLock};
use std::time::{Duration, Instant};

#[cfg(any(test, feature = "test-support"))]
use af_vault::keystore::InMemoryKeyStore;
use af_vault::keystore::MasterKeyStore;
#[cfg(not(any(test, feature = "test-support")))]
use af_vault::os_keystore::OsKeyringMasterKeyStore;

use http::StatusCode;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, RwLock, broadcast, watch};
use url::{Host, Url};
use uuid::Uuid;

use crate::capability::{CAPABILITY_UNAVAILABLE_CODE, Capability, Reason, reason_status};
use crate::features::browser_core::policy::{PolicyError, validate_bot_navigation_url};
use crate::features::browser_core::public_read::SiteRateLimit;
use crate::features::browser_core::wall::WallDetection;
use crate::qa_browser::policy::PNG_MAGIC;

pub(crate) use self::cdp::LiveCdpClient;
use self::cdp::{AppliedViewport, BrowserDialogDto, BrowserTabDto, CdpEvent, ScreencastFrame};
use self::egress::{
    EgressMode, LiveChromeProcess, create_private_dir, find_browser_binary, prepare_profiles_root,
    workbench_ip_allowed,
};

const MAX_SCREENSHOT_BYTES: usize = 8 * 1024 * 1024;

pub(super) fn structured_error(
    ctx: &crate::routes_batch3::Batch3Context<'_>,
    status: StatusCode,
    code: &'static str,
    outcome: &'static str,
    message: &str,
    extra: Value,
) -> http::Response<http_body_util::Full<bytes::Bytes>> {
    let mut payload = json!({
        "ok": false,
        "outcome": outcome,
        "error": {
            "code": code,
            "message": message,
        },
        "observedAt": af_desk_db::write::now_iso(),
    });
    if let (Some(dst), Some(src)) = (payload.as_object_mut(), extra.as_object()) {
        for (k, v) in src {
            dst.insert(k.clone(), v.clone());
        }
    }
    crate::routes_wave0::json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp)
}
const DEV_SERVER_PROBE_TIMEOUT: Duration = Duration::from_millis(180);

pub type LiveBrowserResult<T> = Result<T, LiveBrowserError>;

#[derive(Debug, Clone)]
pub struct LiveBrowserError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub capability: Option<(Capability, Reason)>,
}

impl LiveBrowserError {
    pub fn bad_request(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            code,
            message: message.into(),
            capability: None,
        }
    }

    pub fn forbidden(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            code,
            message: message.into(),
            capability: None,
        }
    }

    pub fn not_found(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            code,
            message: message.into(),
            capability: None,
        }
    }

    pub fn conflict(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::CONFLICT,
            code,
            message: message.into(),
            capability: None,
        }
    }

    pub fn unprocessable(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::UNPROCESSABLE_ENTITY,
            code,
            message: message.into(),
            capability: None,
        }
    }

    pub fn too_many_requests(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code,
            message: message.into(),
            capability: None,
        }
    }

    pub fn gateway(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            code: "browser_operation_failed",
            message: message.into(),
            capability: None,
        }
    }

    pub fn timeout(message: impl Into<String>) -> Self {
        Self {
            status: StatusCode::GATEWAY_TIMEOUT,
            code: "browser_timeout",
            message: message.into(),
            capability: None,
        }
    }

    pub fn unavailable(capability: Capability, reason: Reason, message: impl Into<String>) -> Self {
        Self {
            status: reason_status(reason),
            code: CAPABILITY_UNAVAILABLE_CODE,
            message: message.into(),
            capability: Some((capability, reason)),
        }
    }

    pub fn from_policy(err: PolicyError) -> Self {
        let status = match &err {
            PolicyError::CredentialFillForbidden { .. }
            | PolicyError::BrowserCapabilityDisabled
            | PolicyError::ReadCapabilityRequired
            | PolicyError::InteractCapabilityRequired
            | PolicyError::BlockedSsrf { .. }
            | PolicyError::OriginNotAllowed { .. } => StatusCode::FORBIDDEN,
            PolicyError::UnknownBrowserTool { .. }
            | PolicyError::TooManyAllowedOrigins
            | PolicyError::InvalidAllowedOrigin { .. }
            | PolicyError::InvalidUrl { .. } => StatusCode::BAD_REQUEST,
        };
        Self {
            status,
            code: err.code(),
            message: err.to_string(),
            capability: None,
        }
    }
}

#[derive(Debug, Clone)]
pub enum WorkbenchBroadcast {
    State {
        open: bool,
        tabs: Vec<BrowserTabDto>,
    },
    Tabs(Vec<BrowserTabDto>),
    Dialogs {
        dialogs: Vec<BrowserDialogDto>,
        closed: Option<Value>,
    },
    Viewport {
        viewport: AppliedViewport,
        owner_id: Option<String>,
    },
    Frame(ScreencastFrame),
}

struct WorkbenchSessionInner {
    process: LiveChromeProcess,
    cdp: Arc<LiveCdpClient>,
    relay_task: tokio::task::JoinHandle<()>,
}

struct ViewerViewportEntry {
    width: u32,
    height: u32,
    device_scale_factor: f64,
}

pub(crate) struct WorkbenchSessionSlot {
    running: Mutex<Option<WorkbenchSessionInner>>,
    viewers: Mutex<BTreeMap<String, Option<ViewerViewportEntry>>>,
    viewport_owner: Mutex<Option<String>>,
    watchers: Mutex<BTreeSet<String>>,
    latest_frame: Mutex<Option<ScreencastFrame>>,
    broadcast: broadcast::Sender<WorkbenchBroadcast>,
}

impl WorkbenchSessionSlot {
    pub fn new() -> Self {
        let (broadcast, _) = broadcast::channel(64);
        Self {
            running: Mutex::new(None),
            viewers: Mutex::new(BTreeMap::new()),
            viewport_owner: Mutex::new(None),
            watchers: Mutex::new(BTreeSet::new()),
            latest_frame: Mutex::new(None),
            broadcast,
        }
    }

    pub(crate) fn subscribe(&self) -> broadcast::Receiver<WorkbenchBroadcast> {
        self.broadcast.subscribe()
    }

    pub(crate) async fn register_viewer(&self, viewer_id: &str) {
        self.viewers
            .lock()
            .await
            .insert(viewer_id.to_string(), None);
    }

    pub(crate) async fn unregister_viewer(&self, viewer_id: &str) {
        self.viewers.lock().await.remove(viewer_id);
        let was_watcher = self.watchers.lock().await.remove(viewer_id);
        if was_watcher
            && self.watchers.lock().await.is_empty()
            && let Some(cdp) = self.active_cdp().await
        {
            cdp.stop_screencast().await;
        }
        let next_owner = {
            let mut owner = self.viewport_owner.lock().await;
            if owner.as_deref() == Some(viewer_id) {
                let viewers = self.viewers.lock().await;
                let replacement = viewers
                    .iter()
                    .find_map(|(id, vp)| vp.as_ref().map(|_| id.clone()));
                *owner = replacement.clone();
                replacement
            } else {
                return;
            }
        };
        if let Some(next_id) = next_owner {
            let next_vp = self.viewers.lock().await.get(&next_id).and_then(|v| {
                v.as_ref().map(|e| AppliedViewport {
                    width: e.width,
                    height: e.height,
                    device_scale_factor: e.device_scale_factor,
                })
            });
            if let Some(vp) = next_vp
                && let Some(cdp) = self.active_cdp().await
                && let Ok(applied) = cdp
                    .set_viewport(vp.width, vp.height, vp.device_scale_factor)
                    .await
            {
                let _ = self.broadcast.send(WorkbenchBroadcast::Viewport {
                    viewport: applied,
                    owner_id: Some(next_id),
                });
            }
        }
    }

    pub(crate) async fn set_watching(
        &self,
        viewer_id: &str,
        watching: bool,
        quality: u32,
        max_width: u32,
        max_height: u32,
        max_fps: u32,
    ) -> LiveBrowserResult<Option<ScreencastFrame>> {
        let should_start = {
            let mut watchers = self.watchers.lock().await;
            if watching {
                watchers.insert(viewer_id.to_string());
                true
            } else {
                watchers.remove(viewer_id);
                false
            }
        };
        let Some(cdp) = self.active_cdp().await else {
            return Ok(None);
        };
        if should_start {
            let nth = if max_fps <= 5 { 2 } else { 1 };
            let _ = cdp
                .start_screencast(quality, max_width, max_height, nth)
                .await;
            let frame = cdp.capture_frame_png().await.ok();
            if let Some(ref f) = frame {
                self.set_latest_frame(f.clone()).await;
            }
            return Ok(frame);
        }
        if self.watchers.lock().await.is_empty() {
            cdp.stop_screencast().await;
        }
        Ok(None)
    }

    pub(crate) async fn report_viewport(
        &self,
        viewer_id: &str,
        width: u32,
        height: u32,
        dpr: f64,
        claim: bool,
    ) -> LiveBrowserResult<()> {
        self.viewers.lock().await.insert(
            viewer_id.to_string(),
            Some(ViewerViewportEntry {
                width,
                height,
                device_scale_factor: dpr,
            }),
        );
        let owner_id = {
            let mut owner = self.viewport_owner.lock().await;
            if owner.is_none() || claim {
                *owner = Some(viewer_id.to_string());
            }
            owner.clone()
        };
        if owner_id.as_deref() != Some(viewer_id) {
            return Ok(());
        }
        if let Some(cdp) = self.active_cdp().await {
            let applied = cdp.set_viewport(width, height, dpr).await?;
            let _ = self.broadcast.send(WorkbenchBroadcast::Viewport {
                viewport: applied,
                owner_id,
            });
        }
        Ok(())
    }

    async fn active_cdp(&self) -> Option<Arc<LiveCdpClient>> {
        self.running
            .lock()
            .await
            .as_ref()
            .map(|inner| Arc::clone(&inner.cdp))
    }

    pub(crate) async fn current_owner(&self) -> Option<String> {
        self.viewport_owner.lock().await.clone()
    }

    pub(crate) async fn publish_viewport(&self, viewport: AppliedViewport) {
        let owner_id = self.current_owner().await;
        let _ = self
            .broadcast
            .send(WorkbenchBroadcast::Viewport { viewport, owner_id });
    }

    pub(crate) async fn publish_frame(&self, frame: ScreencastFrame) {
        self.set_latest_frame(frame.clone()).await;
        let _ = self.broadcast.send(WorkbenchBroadcast::Frame(frame));
    }

    pub(crate) async fn set_latest_frame(&self, frame: ScreencastFrame) {
        *self.latest_frame.lock().await = Some(frame);
    }

    pub(crate) async fn latest_frame(&self) -> Option<ScreencastFrame> {
        self.latest_frame.lock().await.clone()
    }

    pub(crate) async fn clear_latest_frame(&self) {
        *self.latest_frame.lock().await = None;
    }

    pub(crate) async fn has_watchers(&self) -> bool {
        !self.watchers.lock().await.is_empty()
    }

    async fn recovery_frame(&self, cdp: &LiveCdpClient) -> Option<ScreencastFrame> {
        if let Ok(frame) = cdp.capture_frame_png().await {
            self.set_latest_frame(frame.clone()).await;
            return Some(frame);
        }
        self.latest_frame().await
    }
}

pub(crate) struct BotBrowserSession {
    process: LiveChromeProcess,
    cdp: Arc<LiveCdpClient>,
    pub(crate) last_url: String,
    pub(crate) last_origin: String,
    pub(crate) active_wall: Option<WallDetection>,
    pub(crate) active_wall_run_id: Option<String>,
    pub(crate) latest_artifact_id: Option<String>,
}

pub struct LiveBrowserManager {
    data_dir: PathBuf,
    server_boot_id: String,
    profiles_root: PathBuf,
    artifacts_root: PathBuf,
    browser_binary: RwLock<Option<PathBuf>>,
    protected_ports: Arc<StdRwLock<BTreeSet<u16>>>,
    #[cfg(feature = "test-support")]
    allowed_test_bot_ports: Arc<StdRwLock<BTreeSet<u16>>>,
    web_session_keystore: StdMutex<Option<Arc<dyn MasterKeyStore>>>,
    workbench_sessions: Mutex<BTreeMap<String, Arc<WorkbenchSessionSlot>>>,
    bot_sessions: Mutex<BTreeMap<String, Arc<Mutex<Option<BotBrowserSession>>>>>,
    active_handoffs: Mutex<BTreeMap<String, Arc<Mutex<handoff_state::ActiveHandoff>>>>,
    handoff_bot_locks: StdMutex<BTreeMap<String, (String, Arc<AtomicU64>)>>,
    handoff_account_locks: StdMutex<BTreeMap<String, String>>,
    personal_web_sessions:
        Mutex<BTreeMap<String, Arc<Mutex<Option<handoff_state::IsolatedChromeSession>>>>>,
    personal_session_deadlines: StdMutex<BTreeMap<String, Instant>>,
    public_read_calls: StdMutex<BTreeMap<(String, String), Vec<Instant>>>,
    lifecycle: RwLock<()>,
    shutdown: watch::Receiver<bool>,
}

fn default_web_session_keystore() -> Arc<dyn MasterKeyStore> {
    #[cfg(any(test, feature = "test-support"))]
    {
        Arc::new(InMemoryKeyStore::new())
    }
    #[cfg(not(any(test, feature = "test-support")))]
    {
        Arc::new(OsKeyringMasterKeyStore::new())
    }
}

impl LiveBrowserManager {
    pub fn start(data_dir: &Path, shutdown: watch::Receiver<bool>) -> std::io::Result<Arc<Self>> {
        let profiles_root = prepare_profiles_root(data_dir)?;
        let artifacts_root = data_dir.join("bot-browser-artifacts");
        create_private_dir(&artifacts_root)?;
        Ok(Arc::new(Self {
            data_dir: data_dir.to_path_buf(),
            server_boot_id: Uuid::new_v4().to_string(),
            profiles_root,
            artifacts_root,
            browser_binary: RwLock::new(find_browser_binary()),
            protected_ports: Arc::new(StdRwLock::new(BTreeSet::new())),
            #[cfg(feature = "test-support")]
            allowed_test_bot_ports: Arc::new(StdRwLock::new(BTreeSet::new())),
            web_session_keystore: StdMutex::new(None),
            workbench_sessions: Mutex::new(BTreeMap::new()),
            bot_sessions: Mutex::new(BTreeMap::new()),
            active_handoffs: Mutex::new(BTreeMap::new()),
            handoff_bot_locks: StdMutex::new(BTreeMap::new()),
            handoff_account_locks: StdMutex::new(BTreeMap::new()),
            personal_web_sessions: Mutex::new(BTreeMap::new()),
            personal_session_deadlines: StdMutex::new(BTreeMap::new()),
            public_read_calls: StdMutex::new(BTreeMap::new()),
            lifecycle: RwLock::new(()),
            shutdown,
        }))
    }

    pub fn server_boot_id(&self) -> &str {
        &self.server_boot_id
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_web_session_keystore(&self, keystore: Arc<dyn MasterKeyStore>) {
        if let Ok(mut guard) = self.web_session_keystore.lock() {
            *guard = Some(keystore);
        }
    }

    pub(crate) fn web_session_store(&self) -> session_store::ProtectedWebSessionStore {
        let ks = {
            let mut guard = self
                .web_session_keystore
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            Arc::clone(guard.get_or_insert_with(default_web_session_keystore))
        };
        session_store::ProtectedWebSessionStore::new(&self.data_dir, ks)
    }

    pub(crate) fn fresh_profile_dir(&self) -> PathBuf {
        self.profiles_root.join(Uuid::new_v4().to_string())
    }

    #[cfg(feature = "test-support")]
    pub(crate) fn allowed_test_bot_ports_arc(&self) -> Arc<StdRwLock<BTreeSet<u16>>> {
        Arc::clone(&self.allowed_test_bot_ports)
    }

    pub(crate) async fn resolve_binary_for(&self, cap: Capability) -> LiveBrowserResult<PathBuf> {
        let _lifecycle = self.lifecycle.read().await;
        if *self.shutdown.borrow() {
            return Err(LiveBrowserError::unavailable(
                cap,
                Reason::Disabled,
                "Server is shutting down",
            ));
        }
        self.resolve_binary(cap).await
    }

    pub(crate) fn has_active_handoff_for_bot(&self, bot_id: &str) -> bool {
        self.handoff_bot_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .contains_key(bot_id)
    }

    pub(crate) fn record_blocked_non_owner_input_if_handoff(&self, bot_id: &str) -> bool {
        let guard = self
            .handoff_bot_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some((_, counter)) = guard.get(bot_id) {
            counter.fetch_add(1, Ordering::SeqCst);
            true
        } else {
            false
        }
    }

    pub(crate) fn try_acquire_handoff_locks(
        &self,
        bot_id: &str,
        owner: &str,
        origin: &str,
        account_id: &str,
        handoff_id: &str,
        blocked_counter: Arc<AtomicU64>,
    ) -> bool {
        let account_key = handoff_state::handoff_lock_account_key(owner, origin, account_id);
        let mut bots = self
            .handoff_bot_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let mut accounts = self
            .handoff_account_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if bots.contains_key(bot_id) || accounts.contains_key(&account_key) {
            return false;
        }
        bots.insert(
            bot_id.to_string(),
            (handoff_id.to_string(), blocked_counter),
        );
        accounts.insert(account_key, handoff_id.to_string());
        true
    }

    pub(crate) fn release_handoff_locks(
        &self,
        bot_id: &str,
        owner: &str,
        origin: &str,
        account_id: &str,
        handoff_id: &str,
    ) {
        let account_key = handoff_state::handoff_lock_account_key(owner, origin, account_id);
        let mut bots = self
            .handoff_bot_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if bots
            .get(bot_id)
            .is_some_and(|(id, _)| id.as_str() == handoff_id)
        {
            bots.remove(bot_id);
        }
        let mut accounts = self
            .handoff_account_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if accounts
            .get(&account_key)
            .is_some_and(|id| id.as_str() == handoff_id)
        {
            accounts.remove(&account_key);
        }
    }

    pub(crate) async fn insert_active_handoff(
        self: &Arc<Self>,
        mut active: handoff_state::ActiveHandoff,
    ) {
        let id = active.handoff_id.clone();
        let deadline = active.deadline;
        let manager = Arc::clone(self);
        let id_bg = id.clone();
        let mut shutdown_rx = self.shutdown.clone();
        let watchdog = tokio::spawn(async move {
            tokio::select! {
                _ = tokio::time::sleep_until(tokio::time::Instant::from_std(deadline)) => {
                    manager.expire_active_handoff_if_due(&id_bg).await;
                }
                _ = shutdown_rx.changed() => {}
            }
        });
        active.watchdog = Some(watchdog);
        self.active_handoffs
            .lock()
            .await
            .insert(id, Arc::new(Mutex::new(active)));
    }

    pub(crate) async fn remove_active_handoff(&self, handoff_id: &str) {
        self.active_handoffs.lock().await.remove(handoff_id);
    }

    async fn expire_active_handoff_if_due(&self, handoff_id: &str) {
        let Some(slot) = self.get_active_handoff(handoff_id).await else {
            return;
        };
        let mut h = slot.lock().await;
        if !h.state_machine.state().is_terminal() && h.is_expired() {
            h.control_lease_token = None;
            h.close_browser().await;
            h.state_machine.timeout();
            self.release_handoff_locks(
                &h.bot_id,
                &h.owner,
                &h.canonical_origin,
                &h.account_id,
                &h.handoff_id,
            );
            drop(h);
            self.remove_active_handoff(handoff_id).await;
        }
    }

    pub(crate) async fn get_active_handoff(
        &self,
        handoff_id: &str,
    ) -> Option<Arc<Mutex<handoff_state::ActiveHandoff>>> {
        self.active_handoffs.lock().await.get(handoff_id).cloned()
    }

    pub(crate) async fn invalidate_active_handoffs_for_account(
        &self,
        owner: &str,
        origin: &str,
        account_id: &str,
    ) {
        let account_key = handoff_state::handoff_lock_account_key(owner, origin, account_id);
        let target_ids: Vec<String> = {
            let accounts = self
                .handoff_account_locks
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            accounts.get(&account_key).cloned().into_iter().collect()
        };
        for hid in target_ids {
            if let Some(slot) = self.get_active_handoff(&hid).await {
                let mut h = slot.lock().await;
                if let Some(wd) = h.watchdog.take() {
                    wd.abort();
                }
                h.control_lease_token = None;
                h.close_browser().await;
                h.state_machine.cancel();
                self.release_handoff_locks(
                    &h.bot_id,
                    &h.owner,
                    &h.canonical_origin,
                    &h.account_id,
                    &h.handoff_id,
                );
                drop(h);
                self.remove_active_handoff(&hid).await;
            }
        }
    }

    pub fn cleanup_stale_web_sessions_on_boot(&self, active_ids: &BTreeSet<String>) {
        let sessions_dir = self.data_dir.join("personal-web-sessions");
        if let Ok(entries) = fs::read_dir(&sessions_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if let Ok(meta) = fs::symlink_metadata(&path)
                    && meta.file_type().is_symlink()
                {
                    continue;
                }
                let keep = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .and_then(|n| n.strip_suffix(".vault"))
                    .is_some_and(|sid| active_ids.contains(sid));
                if !keep {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        let shots_dir = self.artifacts_root.join("web-sessions");
        if let Ok(entries) = fs::read_dir(&shots_dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if let Ok(meta) = fs::symlink_metadata(&path)
                    && meta.file_type().is_symlink()
                {
                    continue;
                }
                let keep = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|sid| active_ids.contains(sid));
                if !keep {
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }

    async fn web_session_slot(
        &self,
        session_id: &str,
    ) -> Arc<Mutex<Option<handoff_state::IsolatedChromeSession>>> {
        let mut map = self.personal_web_sessions.lock().await;
        Arc::clone(
            map.entry(session_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(None))),
        )
    }

    async fn store_ephemeral_web_session(
        &self,
        session_id: &str,
        browser: handoff_state::IsolatedChromeSession,
    ) {
        let slot = self.web_session_slot(session_id).await;
        let prev = slot.lock().await.replace(browser);
        if let Some(old) = prev {
            old.close_and_wipe().await;
        }
    }

    pub(crate) async fn close_ephemeral_web_session(&self, session_id: &str) {
        let slot = self.web_session_slot(session_id).await;
        let existing = slot.lock().await.take();
        if let Some(browser) = existing {
            browser.close_and_wipe().await;
        }
    }

    pub(crate) fn record_session_monotonic_deadline(&self, session_id: &str, deadline: Instant) {
        self.personal_session_deadlines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(session_id.to_string(), deadline);
    }

    pub(crate) fn is_session_monotonically_expired(&self, session_id: &str) -> bool {
        self.personal_session_deadlines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(session_id)
            .is_some_and(|dl| Instant::now() >= *dl)
    }

    pub(crate) async fn wipe_web_session_runtime(&self, session_id: &str) {
        self.close_ephemeral_web_session(session_id).await;
        self.personal_session_deadlines
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(session_id);
        let _ = self.web_session_store().delete_session_blob(session_id);
        if is_safe_browser_id(session_id) {
            let shot_dir = self.artifacts_root.join("web-sessions").join(session_id);
            let _ = fs::remove_dir_all(shot_dir);
        }
    }

    pub(crate) fn save_web_session_screenshot_png(
        &self,
        session_id: &str,
        png_bytes: &[u8],
    ) -> LiveBrowserResult<String> {
        if !is_safe_browser_id(session_id) {
            return Err(LiveBrowserError::bad_request(
                "invalid_identifier",
                "Invalid web session identifier",
            ));
        }
        if png_bytes.is_empty()
            || png_bytes.len() > MAX_SCREENSHOT_BYTES
            || !png_bytes.starts_with(PNG_MAGIC)
        {
            return Err(LiveBrowserError::gateway(
                "Screenshot artifact failed PNG validation",
            ));
        }
        let sess_dir = self.artifacts_root.join("web-sessions").join(session_id);
        create_private_dir(&sess_dir).map_err(|_| {
            LiveBrowserError::gateway("Could not create session artifact directory")
        })?;
        let artifact_id = format!("ws-shot-{}", Uuid::new_v4().simple());
        let file_path = sess_dir.join(format!("{artifact_id}.png"));
        fs::write(&file_path, png_bytes)
            .map_err(|_| LiveBrowserError::gateway("Could not write screenshot artifact"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&file_path, fs::Permissions::from_mode(0o600));
        }
        Ok(artifact_id)
    }

    pub fn protect_port(&self, port: u16) {
        if port == 0 {
            return;
        }
        if let Ok(mut guard) = self.protected_ports.write() {
            guard.insert(port);
        }
    }

    pub fn is_protected_port(&self, port: u16) -> bool {
        if port == 0 {
            return true;
        }
        self.protected_ports
            .read()
            .map(|guard| guard.contains(&port))
            .unwrap_or(true)
    }

    pub fn has_browser_binary(&self) -> bool {
        self.browser_binary
            .try_read()
            .is_ok_and(|binary| binary.is_some())
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_test_binary(&self, binary: Option<PathBuf>) {
        *self.browser_binary.write().await = binary;
    }

    #[cfg(feature = "test-support")]
    pub fn allow_fixture_port(&self, port: u16) {
        if port != 0
            && let Ok(mut guard) = self.allowed_test_bot_ports.write()
        {
            guard.insert(port);
        }
    }

    pub(crate) fn is_synthetic_test_origin(&self, origin: &str) -> bool {
        #[cfg(feature = "test-support")]
        {
            let Ok(parsed) = Url::parse(origin) else {
                return false;
            };
            let Some(port) = parsed.port() else {
                return false;
            };
            let is_local = matches!(parsed.host(), Some(Host::Ipv4(ip)) if ip == Ipv4Addr::LOCALHOST)
                || matches!(parsed.host(), Some(Host::Domain(d)) if d.eq_ignore_ascii_case("localhost"));
            is_local
                && self
                    .allowed_test_bot_ports
                    .read()
                    .map(|g| g.contains(&port))
                    .unwrap_or(false)
        }
        #[cfg(not(feature = "test-support"))]
        {
            let _ = origin;
            false
        }
    }

    pub(crate) fn check_and_record_public_read_call(
        &self,
        bot_id: &str,
        site_id: &str,
        limit: &SiteRateLimit,
    ) -> LiveBrowserResult<()> {
        let now = Instant::now();
        let window = Duration::from_secs(limit.window_secs);
        let mut map = self
            .public_read_calls
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let entry = map
            .entry((bot_id.to_string(), site_id.to_string()))
            .or_default();
        entry.retain(|ts| now.duration_since(*ts) < window);
        if entry.len() >= usize::try_from(limit.max_calls).unwrap_or(usize::MAX) {
            return Err(LiveBrowserError::too_many_requests(
                "rate_limit_exceeded",
                "Site public read rate limit exceeded",
            ));
        }
        entry.push(now);
        Ok(())
    }

    async fn resolve_binary(&self, cap: Capability) -> LiveBrowserResult<PathBuf> {
        self.browser_binary.read().await.clone().ok_or_else(|| {
            LiveBrowserError::unavailable(
                cap,
                Reason::MissingDependency,
                "Headless browser binary is unavailable",
            )
        })
    }

    pub(crate) fn validate_workbench_url(&self, raw: &str) -> LiveBrowserResult<String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.len() > 8_000 {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_url",
                "URL must be 1..=8000 characters",
            ));
        }
        if trimmed.bytes().any(|b| b.is_ascii_control()) {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_url",
                "URL contains control characters",
            ));
        }
        let candidate = if has_url_scheme(trimmed) {
            trimmed.to_string()
        } else {
            format!("http://{trimmed}")
        };
        let (scheme, rest) = candidate.split_once("://").ok_or_else(|| {
            LiveBrowserError::bad_request("invalid_browser_url", "Expected an HTTP or HTTPS URL")
        })?;
        if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
            return Err(LiveBrowserError::bad_request(
                "unsupported_scheme",
                "Only http and https URLs are allowed",
            ));
        }
        let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
        if authority.is_empty() || authority.contains(['@', '\\']) {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_url",
                "Invalid URL authority or embedded credentials",
            ));
        }
        let parsed = Url::parse(&candidate).map_err(|_| {
            LiveBrowserError::bad_request("invalid_browser_url", "URL could not be parsed")
        })?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_url",
                "URL credentials are not allowed",
            ));
        }
        let port = parsed.port_or_known_default().unwrap_or(0);
        match parsed.host() {
            Some(Host::Domain(domain)) => {
                let norm = domain.trim_end_matches('.').to_ascii_lowercase();
                if matches!(
                    norm.as_str(),
                    "metadata"
                        | "instance-data"
                        | "metadata.google.internal"
                        | "metadata.goog"
                        | "metadata.azure.com"
                        | "metadata.tencentyun.com"
                        | "metadata.aliyuncs.com"
                ) {
                    return Err(LiveBrowserError::forbidden(
                        "ssrf_blocked",
                        "Browser destination is blocked",
                    ));
                }
                if matches!(
                    norm.as_str(),
                    "localhost" | "localhost.localdomain" | "ip6-localhost" | "ip6-loopback"
                ) && self.is_protected_port(port)
                {
                    return Err(LiveBrowserError::forbidden(
                        "ssrf_blocked",
                        "Reserved local port is blocked",
                    ));
                }
            }
            Some(Host::Ipv4(ip)) => {
                if !workbench_ip_allowed(IpAddr::V4(ip))
                    || (ip.is_loopback() && self.is_protected_port(port))
                {
                    return Err(LiveBrowserError::forbidden(
                        "ssrf_blocked",
                        "Browser destination is blocked",
                    ));
                }
            }
            Some(Host::Ipv6(ip)) => {
                let canonical = IpAddr::V6(ip).to_canonical();
                if !workbench_ip_allowed(canonical)
                    || (canonical.is_loopback() && self.is_protected_port(port))
                {
                    return Err(LiveBrowserError::forbidden(
                        "ssrf_blocked",
                        "Browser destination is blocked",
                    ));
                }
            }
            None => {
                return Err(LiveBrowserError::bad_request(
                    "invalid_browser_url",
                    "URL is missing host",
                ));
            }
        }
        Ok(parsed.into())
    }

    pub(crate) fn validate_bot_url(
        &self,
        raw: &str,
        allowed_origins: &[String],
    ) -> LiveBrowserResult<(String, String)> {
        #[cfg(feature = "test-support")]
        if let Ok(parsed) = Url::parse(raw.trim())
            && matches!(parsed.scheme(), "http" | "https")
            && matches!(parsed.host(), Some(Host::Ipv4(ip)) if ip == Ipv4Addr::LOCALHOST)
            && let Some(port) = parsed.port()
            && self
                .allowed_test_bot_ports
                .read()
                .map(|g| g.contains(&port))
                .unwrap_or(false)
        {
            let origin = format!("{}://127.0.0.1:{port}", parsed.scheme());
            if allowed_origins
                .iter()
                .any(|o| o.trim().eq_ignore_ascii_case(&origin))
            {
                return Ok((parsed.into(), origin));
            }
            return Err(LiveBrowserError::forbidden(
                "origin_not_allowed",
                format!("origin_not_allowed: {origin}"),
            ));
        }
        let validated = validate_bot_navigation_url(raw, allowed_origins)
            .map_err(LiveBrowserError::from_policy)?;
        Ok((validated.url, validated.origin))
    }

    pub(crate) async fn workbench_slot(&self, session_id: &str) -> Arc<WorkbenchSessionSlot> {
        let mut map = self.workbench_sessions.lock().await;
        Arc::clone(
            map.entry(session_id.to_string())
                .or_insert_with(|| Arc::new(WorkbenchSessionSlot::new())),
        )
    }

    pub(crate) async fn open_workbench_session(
        &self,
        session_id: &str,
        url: Option<&str>,
    ) -> LiveBrowserResult<Vec<BrowserTabDto>> {
        let _lifecycle = self.lifecycle.read().await;
        if *self.shutdown.borrow() {
            return Err(LiveBrowserError::unavailable(
                Capability::WorkbenchBrowser,
                Reason::Disabled,
                "Server is shutting down",
            ));
        }
        let validated_url = url.map(|u| self.validate_workbench_url(u)).transpose()?;
        let slot = self.workbench_slot(session_id).await;
        let existing = slot.active_cdp().await;
        if let Some(cdp) = existing {
            if let Some(target_url) = validated_url.as_deref() {
                let _ = cdp.navigate(None, target_url).await?;
            }
            return Ok(cdp.list_tabs().await);
        }

        let binary = self.resolve_binary(Capability::WorkbenchBrowser).await?;
        let profile_dir = self.profiles_root.join(Uuid::new_v4().to_string());
        let mut process = LiveChromeProcess::launch(
            &binary,
            profile_dir,
            EgressMode::Workbench {
                protected_ports: Arc::clone(&self.protected_ports),
            },
        )
        .await?;
        let (port, path) = match process.wait_debugging_endpoint().await {
            Ok(ep) => ep,
            Err(err) => {
                process.stop().await;
                return Err(err);
            }
        };
        let cdp = match LiveCdpClient::connect(port, &path).await {
            Ok(client) => Arc::new(client),
            Err(err) => {
                process.stop().await;
                return Err(err);
            }
        };
        if let Some(target_url) = validated_url.as_deref()
            && let Err(err) = cdp.navigate(None, target_url).await
        {
            cdp.close().await;
            process.stop().await;
            return Err(err);
        }
        let mut rx = cdp.subscribe();
        let tx = slot.broadcast.clone();
        let relay_cdp = Arc::downgrade(&cdp);
        let relay_slot = Arc::downgrade(&slot);
        let relay_task = tokio::spawn(async move {
            loop {
                match rx.recv().await {
                    Ok(CdpEvent::Frame(frame)) => {
                        if let Some(slot) = relay_slot.upgrade() {
                            slot.publish_frame(frame).await;
                        } else {
                            let _ = tx.send(WorkbenchBroadcast::Frame(frame));
                        }
                    }
                    Ok(CdpEvent::Tabs(tabs)) => {
                        if tabs.is_empty()
                            && let Some(slot) = relay_slot.upgrade()
                        {
                            slot.clear_latest_frame().await;
                        }
                        let _ = tx.send(WorkbenchBroadcast::Tabs(tabs));
                    }
                    Ok(CdpEvent::Dialogs { dialogs, closed }) => {
                        let _ = tx.send(WorkbenchBroadcast::Dialogs { dialogs, closed });
                    }
                    Err(broadcast::error::RecvError::Lagged(_)) => {
                        if !drain_lagged_cdp(&mut rx) {
                            break;
                        }
                        if let Some(cdp) = relay_cdp.upgrade() {
                            let tabs = cdp.list_tabs().await;
                            let dialogs = cdp.list_dialogs().await;
                            let tabs_empty = tabs.is_empty();
                            let _ = tx.send(WorkbenchBroadcast::Tabs(tabs));
                            let _ = tx.send(WorkbenchBroadcast::Dialogs {
                                dialogs,
                                closed: None,
                            });
                            if let Some(slot) = relay_slot.upgrade() {
                                if tabs_empty {
                                    slot.clear_latest_frame().await;
                                } else if slot.has_watchers().await
                                    && let Ok(frame) = cdp.capture_frame_png().await
                                {
                                    slot.publish_frame(frame).await;
                                }
                            }
                        }
                    }
                    Err(broadcast::error::RecvError::Closed) => break,
                }
            }
        });
        let tabs = cdp.list_tabs().await;
        {
            let mut running = slot.running.lock().await;
            if let Some(active) = running.as_ref() {
                let existing_tabs = active.cdp.list_tabs().await;
                drop(running);
                relay_task.abort();
                cdp.close().await;
                process.stop().await;
                return Ok(existing_tabs);
            }
            slot.clear_latest_frame().await;
            *running = Some(WorkbenchSessionInner {
                process,
                cdp,
                relay_task,
            });
        }
        let _ = slot.broadcast.send(WorkbenchBroadcast::State {
            open: true,
            tabs: tabs.clone(),
        });
        Ok(tabs)
    }

    pub(crate) async fn close_workbench_session(&self, session_id: &str) -> LiveBrowserResult<()> {
        let slot = self.workbench_slot(session_id).await;
        close_workbench_slot(&slot).await;
        Ok(())
    }

    pub async fn close_workbench_session_if_open(&self, session_id: &str) {
        let slot = self
            .workbench_sessions
            .lock()
            .await
            .get(session_id)
            .cloned();
        if let Some(slot) = slot {
            close_workbench_slot(&slot).await;
        }
    }

    pub(crate) async fn active_workbench_cdp(
        &self,
        session_id: &str,
    ) -> Option<Arc<LiveCdpClient>> {
        let slot = self
            .workbench_sessions
            .lock()
            .await
            .get(session_id)
            .cloned()?;
        slot.active_cdp().await
    }

    pub(crate) async fn workbench_cdp(
        &self,
        session_id: &str,
    ) -> LiveBrowserResult<Arc<LiveCdpClient>> {
        let slot = self.workbench_slot(session_id).await;
        slot.active_cdp().await.ok_or_else(|| {
            LiveBrowserError::conflict("browser_not_open", "Session browser is not open")
        })
    }

    pub(crate) async fn probe_dev_servers(&self, ports: &[u16]) -> Vec<Value> {
        let mut results = Vec::new();
        let mut seen = BTreeSet::new();
        for &port in ports {
            if port == 0 || !seen.insert(port) || self.is_protected_port(port) {
                continue;
            }
            let addr = (Ipv4Addr::LOCALHOST, port);
            if tokio::time::timeout(DEV_SERVER_PROBE_TIMEOUT, TcpStream::connect(addr))
                .await
                .is_ok_and(|r| r.is_ok())
            {
                results.push(json!({
                    "port": port,
                    "pid": null,
                    "url": format!("http://localhost:{port}"),
                }));
            }
        }
        results
    }

    pub(crate) async fn bot_slot(&self, bot_id: &str) -> Arc<Mutex<Option<BotBrowserSession>>> {
        let mut map = self.bot_sessions.lock().await;
        Arc::clone(
            map.entry(bot_id.to_string())
                .or_insert_with(|| Arc::new(Mutex::new(None))),
        )
    }

    pub(crate) async fn ensure_bot_session<'a>(
        &self,
        guard: &'a mut Option<BotBrowserSession>,
    ) -> LiveBrowserResult<&'a mut BotBrowserSession> {
        if guard.is_none() {
            let _lifecycle = self.lifecycle.read().await;
            if *self.shutdown.borrow() {
                return Err(LiveBrowserError::unavailable(
                    Capability::BotsBrowser,
                    Reason::Disabled,
                    "Server is shutting down",
                ));
            }
            let binary = self.resolve_binary(Capability::BotsBrowser).await?;
            let profile_dir = self.profiles_root.join(Uuid::new_v4().to_string());
            let mut process = LiveChromeProcess::launch(
                &binary,
                profile_dir,
                EgressMode::Bot {
                    #[cfg(feature = "test-support")]
                    allowed_test_ports: Arc::clone(&self.allowed_test_bot_ports),
                },
            )
            .await?;
            let (port, path) = match process.wait_debugging_endpoint().await {
                Ok(ep) => ep,
                Err(err) => {
                    process.stop().await;
                    return Err(err);
                }
            };
            let cdp = match LiveCdpClient::connect(port, &path).await {
                Ok(client) => Arc::new(client),
                Err(err) => {
                    process.stop().await;
                    return Err(err);
                }
            };
            *guard = Some(BotBrowserSession {
                process,
                cdp,
                last_url: "about:blank".to_string(),
                last_origin: String::new(),
                active_wall: None,
                active_wall_run_id: None,
                latest_artifact_id: None,
            });
        }
        guard
            .as_mut()
            .ok_or_else(|| LiveBrowserError::gateway("Bot browser session failed to initialize"))
    }

    pub(crate) async fn close_bot_session(&self, bot_id: &str) {
        let slot = self.bot_slot(bot_id).await;
        let existing = slot.lock().await.take();
        if let Some(sess) = existing {
            sess.cdp.close().await;
            sess.process.stop().await;
        }
    }

    pub(crate) fn save_bot_screenshot_png(
        &self,
        bot_id: &str,
        png_bytes: &[u8],
    ) -> LiveBrowserResult<String> {
        if !is_safe_browser_id(bot_id) {
            return Err(LiveBrowserError::bad_request(
                "invalid_identifier",
                "Invalid bot identifier",
            ));
        }
        if png_bytes.is_empty()
            || png_bytes.len() > MAX_SCREENSHOT_BYTES
            || !png_bytes.starts_with(PNG_MAGIC)
        {
            return Err(LiveBrowserError::gateway(
                "Screenshot artifact failed PNG validation",
            ));
        }
        let bot_dir = self.artifacts_root.join(bot_id);
        create_private_dir(&bot_dir)
            .map_err(|_| LiveBrowserError::gateway("Could not create bot artifact directory"))?;
        let artifact_id = format!("shot-{}", Uuid::new_v4().simple());
        let file_path = bot_dir.join(format!("{artifact_id}.png"));
        fs::write(&file_path, png_bytes)
            .map_err(|_| LiveBrowserError::gateway("Could not write screenshot artifact"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&file_path, fs::Permissions::from_mode(0o600));
        }
        Ok(artifact_id)
    }

    pub(crate) fn read_bot_screenshot_png(
        &self,
        bot_id: &str,
        artifact_id: &str,
    ) -> LiveBrowserResult<Vec<u8>> {
        if !is_safe_browser_id(bot_id) || !is_safe_browser_id(artifact_id) {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_artifact",
                "Invalid bot or artifact identifier",
            ));
        }
        let root_real = fs::canonicalize(&self.artifacts_root).map_err(|_| {
            LiveBrowserError::not_found("artifact_not_found", "Screenshot artifact not found")
        })?;
        let candidate = self
            .artifacts_root
            .join(bot_id)
            .join(format!("{artifact_id}.png"));
        let target_real = fs::canonicalize(&candidate).map_err(|_| {
            LiveBrowserError::not_found("artifact_not_found", "Screenshot artifact not found")
        })?;
        let expected_bot_dir = root_real.join(bot_id);
        if !target_real.starts_with(&expected_bot_dir) {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_artifact",
                "Screenshot path escapes bot artifact root",
            ));
        }
        let bytes = fs::read(&target_real).map_err(|_| {
            LiveBrowserError::not_found("artifact_not_found", "Screenshot artifact not found")
        })?;
        if bytes.len() > MAX_SCREENSHOT_BYTES || !bytes.starts_with(PNG_MAGIC) {
            return Err(LiveBrowserError::bad_request(
                "invalid_browser_artifact",
                "Artifact is not a valid PNG image",
            ));
        }
        Ok(bytes)
    }

    pub async fn shutdown(&self) {
        let _lifecycle = self.lifecycle.write().await;
        let wb_slots = std::mem::take(&mut *self.workbench_sessions.lock().await);
        for (_, slot) in wb_slots {
            if let Some(inner) = slot.running.lock().await.take() {
                inner.relay_task.abort();
                inner.cdp.close().await;
                inner.process.stop().await;
            }
            slot.clear_latest_frame().await;
        }
        let bot_slots = std::mem::take(&mut *self.bot_sessions.lock().await);
        for (_, slot) in bot_slots {
            if let Some(sess) = slot.lock().await.take() {
                sess.cdp.close().await;
                sess.process.stop().await;
            }
        }
        let handoff_slots = std::mem::take(&mut *self.active_handoffs.lock().await);
        for (_, slot) in handoff_slots {
            let mut h = slot.lock().await;
            if let Some(wd) = h.watchdog.take() {
                wd.abort();
            }
            h.control_lease_token = None;
            h.close_browser().await;
            let keys = handoff_state::collect_handoff_map_ids(
                &self
                    .handoff_account_locks
                    .lock()
                    .unwrap_or_else(|e| e.into_inner()),
                &h.handoff_id,
            );
            let mut accounts = self
                .handoff_account_locks
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            for k in keys {
                accounts.remove(&k);
            }
        }
        self.handoff_bot_locks
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        let web_slots = std::mem::take(&mut *self.personal_web_sessions.lock().await);
        for (_, slot) in web_slots {
            if let Some(browser) = slot.lock().await.take() {
                browser.close_and_wipe().await;
            }
        }
    }
}

pub(crate) fn is_safe_browser_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub type SessionLocker = Arc<dyn Fn(&str) -> Arc<tokio::sync::Mutex<()>> + Send + Sync>;

pub(crate) async fn session_allows_browser_open(
    db: &Arc<af_desk_db::DeskDb>,
    session_id: &str,
    project_scope: &crate::approved_recall::RecallProjectScope,
) -> Result<(), (&'static str, &'static str)> {
    let sid = session_id.to_owned();
    let scope = project_scope.clone();
    let check = crate::http_primitives::run_db(db, move |d| {
        let session = match d.get_session(&sid) {
            Ok(session) => session,
            Err(af_desk_db::DbError::NotFound { .. }) => {
                return Ok(Err(("session_not_found", "Session not found")));
            }
            Err(err) => return Err(err),
        };
        let aliases = crate::features::read_api::registry::Registry::aliases(d)?;
        if !crate::mobile_project_scope::session_in_scope(d, &aliases, &scope, &sid)? {
            return Ok(Err(("session_not_found", "Session not found")));
        }
        if d.is_session_or_project_archived(&sid)? {
            if session.archived_at.is_some() || session.status.eq_ignore_ascii_case("archived") {
                return Ok(Err(("session_archived", "Session is archived")));
            }
            return Ok(Err(("project_archived", "Project is archived")));
        }
        Ok(Ok(()))
    })
    .await;
    match check {
        Ok(inner) => inner,
        Err(_) => Err(("db_unavailable", "Database unavailable")),
    }
}

async fn close_workbench_slot(slot: &WorkbenchSessionSlot) {
    let inner = slot.running.lock().await.take();
    if let Some(inner) = inner {
        inner.relay_task.abort();
        inner.cdp.close().await;
        inner.process.stop().await;
    }
    slot.clear_latest_frame().await;
    let _ = slot.broadcast.send(WorkbenchBroadcast::Tabs(Vec::new()));
    let _ = slot.broadcast.send(WorkbenchBroadcast::State {
        open: false,
        tabs: Vec::new(),
    });
}

fn drain_lagged_cdp(rx: &mut broadcast::Receiver<CdpEvent>) -> bool {
    loop {
        match rx.try_recv() {
            Ok(_) | Err(broadcast::error::TryRecvError::Lagged(_)) => continue,
            Err(broadcast::error::TryRecvError::Empty) => return true,
            Err(broadcast::error::TryRecvError::Closed) => return false,
        }
    }
}

fn has_url_scheme(raw: &str) -> bool {
    let Some((scheme, _)) = raw.split_once(':') else {
        return false;
    };
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_alphabetic()
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn publish_viewport_broadcasts_applied_size_with_current_owner() {
        let slot = WorkbenchSessionSlot::new();
        let mut rx = slot.subscribe();
        *slot.viewport_owner.lock().await = Some("ui-owner".to_string());
        let applied = AppliedViewport {
            width: 1440,
            height: 900,
            device_scale_factor: 2.0,
        };
        slot.publish_viewport(applied).await;
        match rx.recv().await.expect("viewport broadcast") {
            WorkbenchBroadcast::Viewport { viewport, owner_id } => {
                assert_eq!(viewport.width, 1440);
                assert_eq!(viewport.height, 900);
                assert_eq!(viewport.device_scale_factor, 2.0);
                assert_eq!(owner_id.as_deref(), Some("ui-owner"));
            }
            _ => panic!("expected WorkbenchBroadcast::Viewport"),
        }
    }
}
