#![forbid(unsafe_code)]

mod cdp;
mod diagnostics;
pub mod mobile;
mod network;
pub mod png_diff;
pub mod policy;
mod process;
pub mod routes;
mod session;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use hyper::StatusCode;
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, watch};
use tokio::time::Instant;
use url::Url;
use uuid::Uuid;

use af_desk_core::capability_status::{
    CAPABILITY_UNAVAILABLE_CODE, Capability, Reason, reason_status,
};
pub use policy::Viewport;
use process::{BrowserProcess, PrivateDirectory, find_browser, prepare_profiles};
use session::Session;

const IDLE_TIMEOUT: Duration = Duration::from_secs(15 * 60);
const REAPER_INTERVAL: Duration = Duration::from_secs(60);

type SessionHandle = Arc<Mutex<Option<Session>>>;
pub(crate) type AllowedProjects<'a> = Option<&'a [String]>;

struct SessionEntry {
    project_id: String,
    handle: SessionHandle,
}

impl SessionEntry {
    fn is_visible(&self, allowed: AllowedProjects<'_>) -> bool {
        allowed.is_none_or(|ids| ids.contains(&self.project_id))
    }
}
pub(crate) type QaResult<T> = Result<T, QaError>;

pub struct QaBrowserManager {
    profiles: PathBuf,
    browser: RwLock<Option<PathBuf>>,
    sessions: Mutex<BTreeMap<Uuid, SessionEntry>>,
    mobile_baselines: Mutex<mobile::BaselineStore>,
    protected_ports: Arc<std::sync::RwLock<BTreeSet<u16>>>,
    lifecycle: RwLock<()>,
    shutdown: watch::Receiver<bool>,
}

impl QaBrowserManager {
    pub fn start(data_dir: &Path, shutdown: watch::Receiver<bool>) -> std::io::Result<Arc<Self>> {
        let manager = Arc::new(Self {
            profiles: prepare_profiles(data_dir)?,
            browser: RwLock::new(find_browser()),
            sessions: Mutex::new(BTreeMap::new()),
            mobile_baselines: Mutex::new(mobile::BaselineStore::default()),
            protected_ports: Arc::new(std::sync::RwLock::new(BTreeSet::new())),
            lifecycle: RwLock::new(()),
            shutdown: shutdown.clone(),
        });
        manager.spawn_reaper(shutdown);
        Ok(manager)
    }

    pub fn protect_port(&self, port: u16) {
        network::insert_protected_port(&self.protected_ports, port);
    }

    pub fn has_browser_binary(&self) -> bool {
        self.browser.try_read().is_ok_and(|binary| binary.is_some())
    }

    pub(crate) fn mobile_baselines(&self) -> &Mutex<mobile::BaselineStore> {
        &self.mobile_baselines
    }

    #[cfg(any(test, feature = "test-support"))]
    pub async fn set_test_binary(&self, binary: PathBuf) {
        *self.browser.write().await = Some(binary);
    }

    async fn list(&self, allowed: AllowedProjects<'_>) -> Value {
        let handles: Vec<_> = self
            .sessions
            .lock()
            .await
            .values()
            .filter(|entry| entry.is_visible(allowed))
            .map(|entry| Arc::clone(&entry.handle))
            .collect();
        let mut summaries = Vec::with_capacity(handles.len());
        for handle in handles {
            if let Some(session) = handle.lock().await.as_ref() {
                summaries.push(session.summary().await);
            }
        }
        let browser = self.browser.read().await;
        json!({"browserAvailable": browser.is_some(), "browserPath": *browser, "sessions": summaries})
    }

    pub async fn create(
        self: &Arc<Self>,
        viewport: Viewport,
        url: Option<Url>,
        project_id: String,
    ) -> QaResult<Value> {
        let manager = Arc::clone(self);
        tokio::spawn(async move { manager.create_session(viewport, url, project_id).await })
            .await
            .map_err(|_| QaError::browser("Browser session task failed"))?
    }

    async fn create_session(
        &self,
        viewport: Viewport,
        url: Option<Url>,
        project_id: String,
    ) -> QaResult<Value> {
        let _lifecycle = self.lifecycle.read().await;
        if *self.shutdown.borrow() {
            return Err(QaError::shutting_down());
        }
        let binary = self.browser.read().await.clone().ok_or_else(|| {
            QaError::unavailable(
                Capability::QaHeadlessBrowser,
                Reason::MissingDependency,
                "Headless browser is unavailable",
            )
        })?;
        let id = Uuid::new_v4();
        let profile = PrivateDirectory::create(self.profiles.join(id.to_string()))
            .map_err(|_| QaError::browser("Could not create browser profile"))?;
        let process =
            BrowserProcess::launch(&binary, profile, Arc::clone(&self.protected_ports)).await?;
        let session =
            Session::initialize(id, process, viewport, url, self.shutdown.clone()).await?;
        if *self.shutdown.borrow() {
            session.close().await?;
            return Err(QaError::shutting_down());
        }
        let summary = session.summary().await;
        self.sessions.lock().await.insert(
            id,
            SessionEntry {
                project_id,
                handle: Arc::new(Mutex::new(Some(session))),
            },
        );
        Ok(summary)
    }

    async fn get(&self, id: Uuid, allowed: AllowedProjects<'_>) -> QaResult<SessionHandle> {
        self.sessions
            .lock()
            .await
            .get(&id)
            .filter(|entry| entry.is_visible(allowed))
            .map(|entry| Arc::clone(&entry.handle))
            .ok_or_else(QaError::not_found)
    }

    async fn close(self: &Arc<Self>, id: Uuid, allowed: AllowedProjects<'_>) -> QaResult<()> {
        self.get(id, allowed).await?;
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let _lifecycle = manager.lifecycle.read().await;
            let entry = manager
                .sessions
                .lock()
                .await
                .remove(&id)
                .ok_or_else(QaError::not_found)?;
            let session = entry
                .handle
                .lock()
                .await
                .take()
                .ok_or_else(QaError::not_found)?;
            session.close().await
        })
        .await
        .map_err(|_| QaError::browser("Browser session task failed"))?
    }

    fn spawn_reaper(self: &Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let weak = Arc::downgrade(self);
        tokio::spawn(async move {
            let mut ticker =
                tokio::time::interval_at(Instant::now() + REAPER_INTERVAL, REAPER_INTERVAL);
            loop {
                tokio::select! {
                    _ = async { let _ = shutdown.wait_for(|stopping| *stopping).await; } => return,
                    _ = ticker.tick() => {
                        let Some(manager) = weak.upgrade() else { return };
                        manager.reap_idle().await;
                    }
                }
            }
        });
    }

    async fn reap_idle(&self) {
        let _lifecycle = self.lifecycle.read().await;
        let mut expired = Vec::new();
        self.sessions.lock().await.retain(|_, entry| {
            let Ok(mut guard) = entry.handle.try_lock() else {
                return true;
            };
            let Some(session) = guard.as_ref() else {
                return false;
            };
            if session.last_activity.elapsed() < IDLE_TIMEOUT {
                return true;
            }
            expired.extend(guard.take());
            false
        });
        futures_util::future::join_all(expired.into_iter().map(Session::close)).await;
    }

    pub async fn shutdown(&self) {
        let _lifecycle = self.lifecycle.write().await;
        self.mobile_baselines.lock().await.clear();
        let handles = std::mem::take(&mut *self.sessions.lock().await);
        futures_util::future::join_all(handles.into_values().map(|entry| async move {
            let session = entry.handle.lock().await.take();
            if let Some(session) = session {
                let _ = session.close().await;
            }
        }))
        .await;
    }
}

impl af_desk_core::capability::QaBrowserProbe for QaBrowserManager {
    fn has_browser_binary(&self) -> bool {
        self.has_browser_binary()
    }
}

#[derive(Debug)]
pub struct QaError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub capability: Option<(Capability, Reason)>,
}

impl QaError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            capability: None,
        }
    }

    fn invalid(message: &str) -> Self {
        Self::new(StatusCode::BAD_REQUEST, "invalid_request", message)
    }

    fn blocked() -> Self {
        Self::new(
            StatusCode::FORBIDDEN,
            "ssrf_blocked",
            "Browser destination is blocked",
        )
    }

    fn unavailable(capability: Capability, reason: Reason, message: &str) -> Self {
        Self {
            capability: Some((capability, reason)),
            ..Self::new(reason_status(reason), CAPABILITY_UNAVAILABLE_CODE, message)
        }
    }

    fn shutting_down() -> Self {
        Self::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "shutting_down",
            "Nara server is shutting down",
        )
    }

    fn browser(message: &str) -> Self {
        Self::new(StatusCode::BAD_GATEWAY, "qa_operation_failed", message)
    }

    pub fn timeout(message: &str) -> Self {
        Self::new(StatusCode::GATEWAY_TIMEOUT, "qa_timeout", message)
    }

    fn not_found() -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "qa_session_not_found",
            "Browser session does not exist",
        )
    }

    fn project_not_found(project_id: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "project_not_found",
            format!("No project {project_id}"),
        )
    }

    pub(crate) fn element_not_found(message: impl Into<String>) -> Self {
        Self::new(StatusCode::NOT_FOUND, "element_not_found", message)
    }

    pub(crate) fn ambiguous_selector(match_count: usize) -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "ambiguous_selector",
            format!(
                "Selector matched {match_count} elements; narrow the selector to exactly one node"
            ),
        )
    }

    pub(crate) fn element_disabled() -> Self {
        Self::new(
            StatusCode::CONFLICT,
            "element_disabled",
            "Matched UI node is disabled and cannot receive input",
        )
    }

    pub(crate) fn baseline_not_found(device_id: &str) -> Self {
        Self::new(
            StatusCode::NOT_FOUND,
            "baseline_not_found",
            format!("No in-memory baseline captured for device {device_id}"),
        )
    }

    fn command(method: &str) -> Self {
        Self::new(
            StatusCode::BAD_GATEWAY,
            "qa_operation_failed",
            format!("Browser command failed: {method}"),
        )
    }

    fn navigation(error: &str) -> Self {
        Self::new(
            StatusCode::BAD_GATEWAY,
            "qa_operation_failed",
            format!("Browser navigation failed: {}", diagnostics::redact(error)),
        )
    }
}
