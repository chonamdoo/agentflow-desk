pub mod bridge;
pub mod evidence;
pub mod impact;
pub mod install;
pub mod jsonrpc;
pub mod path_guard;
pub mod process;
pub mod proposal_card;
pub mod routes;
pub mod swarm_advisory;

#[cfg(test)]
mod retire_tests;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Weak};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_protocol::lsp_document::LspDocumentIdentity;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, OnceCell, RwLock, watch};
use tokio::task::JoinHandle;

use crate::worktree_identity::{DirectoryId, PathBinding, WorktreeIdentity, WorktreeProbe};
use evidence::{AdvertisedLspCapabilities, LSP_EVIDENCE_SOURCE, LspCapabilityOp};
use impact::{PreEditImpact, PreEditImpactInput, summarize_pre_edit_impact};
use install::{
    BinaryOrigin, CompatibilityState, InstallArtifactSource, InstallBinding, InstallLifecycleState,
    LspInstallCoordinator, LspLanguage, ManualInstallGuide, PendingProposalSnapshot,
    VerifiedHttpsArtifactSource, verify_managed_binary_integrity,
};
use jsonrpc::{
    DiagnosticsState, DocumentPositionQuery, LspConnection, NormalizedDiagnostic,
    NormalizedLocation, NormalizedSymbol, PositionEncoding, ReadQueryKind,
    validate_readonly_method,
};
use path_guard::CanonicalWorktreeRoot;
use process::{
    EnforcementGrade, LspChildProcess, MemoryEnforcementPolicy, RssSampler, SystemRssSampler,
};

pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
pub const LSP_OFF_ENV: &str = "AFDESK_LSP_OFF";
pub const UNSHIP_TRIGGER: &str = "Remove server-rs/crates/af-desk-server/src/lsp_manager/ and its wiring in lib.rs, auth.rs, server.rs, and af-desk-db/src/lsp_install_intents.rs once all three providers expose host-bounded read-only LSP inside Class A isolation or 3-6 month / 200-turn measurements show negligible utility. Behavior after removal must equal AFDESK_B_OFF=1 or AFDESK_LSP_OFF=1.";

const DEFAULT_IDLE_TIMEOUT: Duration = Duration::from_secs(5 * 60);
const DEFAULT_REAPER_INTERVAL: Duration = Duration::from_secs(15);
const DEFAULT_INIT_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(1);
const DEFAULT_MAX_CONCURRENT_INSTANCES: usize = 4;
const DEFAULT_PER_INSTANCE_RSS_LIMIT_BYTES: u64 = 1024 * 1024 * 1024;
const DEFAULT_KOTLIN_PER_INSTANCE_RSS_LIMIT_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const DEFAULT_GLOBAL_RSS_LIMIT_BYTES: u64 = 2048 * 1024 * 1024;
const DEFAULT_KOTLIN_GLOBAL_RSS_LIMIT_BYTES: u64 = 5 * 1024 * 1024 * 1024;
const DEFAULT_SOFT_EVICTION_RATIO_PCT: u8 = 80;
const DEFAULT_CIRCUIT_BREAKER_THRESHOLD: u32 = 2;
const DEFAULT_CIRCUIT_BREAKER_COOLDOWN: Duration = Duration::from_secs(60);
const DEFAULT_PUSH_DIAGNOSTICS_WAIT: Duration = Duration::from_millis(2000);

fn remaining_budget(deadline: Instant) -> Duration {
    deadline
        .saturating_duration_since(Instant::now())
        .max(Duration::from_millis(1))
}

fn relative_worktree_path(root: &CanonicalWorktreeRoot, doc: &std::path::Path) -> String {
    doc.strip_prefix(root.path())
        .map(|rel| {
            rel.components()
                .filter_map(|c| c.as_os_str().to_str())
                .collect::<Vec<_>>()
                .join("/")
        })
        .unwrap_or_default()
}

pub fn is_lsp_disabled() -> bool {
    parse_off_flag(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
        || parse_off_flag(std::env::var(LSP_OFF_ENV).ok().as_deref())
}

pub fn parse_off_flag(raw: Option<&str>) -> bool {
    raw.map(str::trim) == Some("1")
}

#[derive(Debug, Clone)]
pub struct LspError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub fallback: Option<&'static str>,
}

impl LspError {
    pub fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            fallback: None,
        }
    }

    pub fn with_fallback(mut self, fallback: &'static str) -> Self {
        self.fallback = Some(fallback);
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct InstanceKey {
    pub language: LspLanguage,
    pub worktree_root: PathBuf,
}

#[derive(Debug, Clone)]
pub struct BinarySpec {
    pub binary: PathBuf,
    pub args: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ManualClock {
    base: Instant,
    offset_nanos: Arc<AtomicU64>,
}

impl ManualClock {
    pub fn new() -> Self {
        Self {
            base: Instant::now(),
            offset_nanos: Arc::new(AtomicU64::new(0)),
        }
    }

    pub fn now(&self) -> Instant {
        self.base + Duration::from_nanos(self.offset_nanos.load(Ordering::Acquire))
    }

    pub fn advance(&self, delta: Duration) {
        let nanos = u64::try_from(delta.as_nanos()).unwrap_or(u64::MAX);
        self.offset_nanos.fetch_add(nanos, Ordering::AcqRel);
    }
}

impl Default for ManualClock {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct LspManagerConfig {
    pub idle_timeout: Duration,
    pub reaper_interval: Duration,
    pub init_timeout: Duration,
    pub request_timeout: Duration,
    pub max_concurrent_instances: usize,
    pub per_instance_rss_limit_bytes: u64,
    pub per_language_rss_limits: BTreeMap<LspLanguage, u64>,
    pub global_rss_limit_bytes: u64,
    pub kotlin_global_rss_limit_bytes: u64,
    pub soft_eviction_ratio_pct: u8,
    pub memory_policy: MemoryEnforcementPolicy,
    pub circuit_breaker_threshold: u32,
    pub circuit_breaker_cooldown: Duration,
    pub clock: Option<ManualClock>,
    pub push_diagnostics_wait: Duration,
    pub disabled_override: Option<bool>,
    pub enforcement_grade_override: Option<EnforcementGrade>,
    pub path_override: Option<OsString>,
    pub binary_overrides: BTreeMap<LspLanguage, BinarySpec>,
}

impl LspManagerConfig {
    pub fn per_instance_rss_limit_for(&self, language: LspLanguage) -> u64 {
        self.per_language_rss_limits
            .get(&language)
            .copied()
            .unwrap_or(self.per_instance_rss_limit_bytes)
    }

    pub fn global_rss_limit_for(&self, kotlin_active: bool) -> u64 {
        if kotlin_active {
            self.global_rss_limit_bytes
                .max(self.kotlin_global_rss_limit_bytes)
        } else {
            self.global_rss_limit_bytes
        }
    }
}

impl Default for LspManagerConfig {
    fn default() -> Self {
        Self {
            idle_timeout: DEFAULT_IDLE_TIMEOUT,
            reaper_interval: DEFAULT_REAPER_INTERVAL,
            init_timeout: DEFAULT_INIT_TIMEOUT,
            request_timeout: DEFAULT_REQUEST_TIMEOUT,
            max_concurrent_instances: DEFAULT_MAX_CONCURRENT_INSTANCES,
            per_instance_rss_limit_bytes: DEFAULT_PER_INSTANCE_RSS_LIMIT_BYTES,
            per_language_rss_limits: BTreeMap::from([(
                LspLanguage::Kotlin,
                DEFAULT_KOTLIN_PER_INSTANCE_RSS_LIMIT_BYTES,
            )]),
            global_rss_limit_bytes: DEFAULT_GLOBAL_RSS_LIMIT_BYTES,
            kotlin_global_rss_limit_bytes: DEFAULT_KOTLIN_GLOBAL_RSS_LIMIT_BYTES,
            soft_eviction_ratio_pct: DEFAULT_SOFT_EVICTION_RATIO_PCT,
            memory_policy: MemoryEnforcementPolicy::BestEffort,
            circuit_breaker_threshold: DEFAULT_CIRCUIT_BREAKER_THRESHOLD,
            circuit_breaker_cooldown: DEFAULT_CIRCUIT_BREAKER_COOLDOWN,
            clock: None,
            push_diagnostics_wait: DEFAULT_PUSH_DIAGNOSTICS_WAIT,
            disabled_override: None,
            enforcement_grade_override: None,
            path_override: None,
            binary_overrides: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LspReadRequest {
    pub language: LspLanguage,
    pub worktree_root: String,
    pub operation: ReadQueryKind,
    pub raw_method: Option<String>,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub character: Option<u32>,
    pub include_declaration: Option<bool>,
    pub query: Option<String>,
    pub buffer_text: Option<String>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LspReadResponse {
    pub source: &'static str,
    pub language: LspLanguage,
    pub worktree_root: String,
    pub operation: ReadQueryKind,
    pub supported: bool,
    pub advertised_capabilities: AdvertisedLspCapabilities,
    pub position_encoding: PositionEncoding,
    pub pid: u32,
    pub locations: Vec<NormalizedLocation>,
    pub symbols: Vec<NormalizedSymbol>,
    pub diagnostics: Vec<NormalizedDiagnostic>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hover: Option<String>,
    pub diagnostics_generation: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostics_state: Option<DiagnosticsState>,
    pub document_version: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub impact: Option<PreEditImpact>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct InstanceSnapshot {
    pub language: LspLanguage,
    pub worktree_root: String,
    pub pid: u32,
    pub pgid: Option<u32>,
    pub rss_bytes: Option<u64>,
    pub active_requests: usize,
    pub idle_ms: u64,
    pub position_encoding: PositionEncoding,
    pub advertised_capabilities: AdvertisedLspCapabilities,
    pub open_documents: usize,
    pub cache_dir: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerDiscoverySnapshot {
    pub language: LspLanguage,
    pub server_name: String,
    pub installed: bool,
    pub binary_path: Option<String>,
    pub origin: Option<BinaryOrigin>,
    pub compatibility: CompatibilityState,
    pub compatibility_reason: Option<String>,
    pub detected_version: Option<String>,
    pub required_runtime: Option<String>,
    pub runtime_available: bool,
    pub direct_install_supported: bool,
    #[serde(flatten)]
    pub availability: af_protocol::feature_discovery::LspServerAvailability,
    pub manual_guide: ManualInstallGuide,
    pub install_state: InstallLifecycleState,
    pub last_install_error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending_proposal: Option<PendingProposalSnapshot>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LspManagerStatus {
    pub enabled: bool,
    pub disabled_reason: Option<String>,
    pub policy_disabled: bool,
    pub enforcement_grade: EnforcementGrade,
    pub memory_policy: MemoryEnforcementPolicy,
    pub af_worker_connected: bool,
    pub max_concurrent_instances: usize,
    pub per_instance_rss_limit_bytes: u64,
    pub per_language_rss_limits: BTreeMap<LspLanguage, u64>,
    pub global_rss_limit_bytes: u64,
    pub idle_timeout_ms: u64,
    pub active_instances: usize,
    pub total_rss_bytes: u64,
    pub total_spawns: u64,
    pub idle_reaps: u64,
    pub memory_evictions: u64,
    pub concurrency_rejections: u64,
    pub discarded_late_responses: u64,
    pub discarded_stale_diagnostics: u64,
    pub blocked_server_edits: u64,
    pub degraded_keys: Vec<Value>,
    pub instances: Vec<InstanceSnapshot>,
    pub servers: Vec<ServerDiscoverySnapshot>,
}

struct ManagedInstance {
    key: InstanceKey,
    identity: Arc<WorktreeIdentity>,
    connection: LspConnection,
    process: Mutex<Option<LspChildProcess>>,
    pid: u32,
    pgid: Option<u32>,
    cache_dir: PathBuf,
    active_requests: Arc<AtomicUsize>,
    last_activity: std::sync::Mutex<Instant>,
    last_rss_bytes: AtomicU64,
}

impl ManagedInstance {
    fn touch(&self) {
        if let Ok(mut guard) = self.last_activity.lock() {
            *guard = Instant::now();
        }
    }

    fn idle_duration(&self) -> Duration {
        self.last_activity
            .lock()
            .map(|t| t.elapsed())
            .unwrap_or_default()
    }

    fn acquire_request_guard(self: &Arc<Self>) -> ActiveRequestGuard {
        self.active_requests.fetch_add(1, Ordering::AcqRel);
        self.touch();
        ActiveRequestGuard {
            instance: Arc::clone(self),
        }
    }

    async fn close_gracefully(&self) {
        let graceful_ok = self
            .connection
            .shutdown_gracefully(DEFAULT_SHUTDOWN_TIMEOUT)
            .await;
        if let Some(child) = self.process.lock().await.take() {
            if graceful_ok {
                child.wait_or_reap().await;
            } else {
                child.force_reap().await;
            }
        }
    }

    async fn ensure_closed(&self) {
        let running = self.process.lock().await.is_some();
        if running {
            self.close_gracefully().await;
        }
    }

    async fn close_forcefully(&self) {
        if let Some(child) = self.process.lock().await.take() {
            child.force_reap().await;
        }
    }

    async fn is_exited(&self) -> bool {
        if self.connection.is_unhealthy() {
            return true;
        }
        let mut guard = self.process.lock().await;
        match guard.as_mut() {
            Some(child) => child.is_exited(),
            None => true,
        }
    }
}

struct ActiveRequestGuard {
    instance: Arc<ManagedInstance>,
}

impl Drop for ActiveRequestGuard {
    fn drop(&mut self) {
        self.instance.touch();
        self.instance.active_requests.fetch_sub(1, Ordering::AcqRel);
    }
}

struct InFlightSpawn {
    identity: Arc<WorktreeIdentity>,
    retired: watch::Sender<bool>,
    running: Mutex<()>,
    cell: OnceCell<Result<Arc<ManagedInstance>, LspError>>,
}

impl InFlightSpawn {
    pub fn new(identity: Arc<WorktreeIdentity>) -> Self {
        Self {
            identity,
            retired: watch::Sender::new(false),
            running: Mutex::new(()),
            cell: OnceCell::new(),
        }
    }

    fn retire(&self) {
        self.retired.send_replace(true);
    }

    async fn wait_retired(&self) {
        let _ = self.retired.subscribe().wait_for(|retired| *retired).await;
    }

    fn ensure_live(&self) -> Result<(), LspError> {
        if *self.retired.borrow() {
            return Err(worktree_replaced_error());
        }
        ensure_current_worktree(&self.identity)
    }
}

pub struct WorktreeRetirementFence {
    manager: Arc<LspManager>,
    identity: Arc<WorktreeIdentity>,
}

impl Drop for WorktreeRetirementFence {
    fn drop(&mut self) {
        let mut retiring = lock_registry(&self.manager.retiring);
        if let Some(index) = retiring.iter().position(|id| *id == self.identity.id()) {
            retiring.swap_remove(index);
        }
    }
}

fn lock_registry<T>(registry: &std::sync::Mutex<Vec<T>>) -> std::sync::MutexGuard<'_, Vec<T>> {
    registry
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

fn track<T>(registry: &std::sync::Mutex<Vec<Weak<T>>>, item: &Arc<T>) {
    let mut tracked = lock_registry(registry);
    tracked.retain(|known| known.strong_count() > 0);
    tracked.push(Arc::downgrade(item));
}

fn tracked<T>(registry: &std::sync::Mutex<Vec<Weak<T>>>) -> Vec<Arc<T>> {
    lock_registry(registry)
        .iter()
        .filter_map(Weak::upgrade)
        .collect()
}

fn worktree_replaced_error() -> LspError {
    LspError::new(
        StatusCode::CONFLICT,
        "worktree_replaced",
        "The worktree was retired or replaced while the language server was being prepared",
    )
    .with_fallback("Read/Grep/Glob")
}

fn ensure_current_worktree(identity: &WorktreeIdentity) -> Result<(), LspError> {
    if identity.binding() == PathBinding::Same {
        Ok(())
    } else {
        Err(worktree_replaced_error())
    }
}

fn capture_worktree_identity(
    root: &CanonicalWorktreeRoot,
) -> Result<Arc<WorktreeIdentity>, LspError> {
    match WorktreeIdentity::capture(root.path()) {
        WorktreeProbe::Present(identity) if identity.path() == root.path() => Ok(identity),
        WorktreeProbe::Present(_) | WorktreeProbe::Missing => Err(worktree_replaced_error()),
        WorktreeProbe::Inaccessible(_) => Err(LspError::new(
            StatusCode::FORBIDDEN,
            "invalid_worktree_root",
            "Worktree root directory could not be accessed",
        )),
    }
}

#[derive(Debug, Clone)]
struct CircuitBreakerState {
    oom_trips: u32,
    opened_at: Option<Instant>,
    probe_in_flight: bool,
}

struct CircuitBreakerProbeGuard {
    manager: Arc<LspManager>,
    key: InstanceKey,
    start_trips: u32,
    settled: bool,
}

impl CircuitBreakerProbeGuard {
    fn finish_cleanly(mut self) {
        self.settled = true;
        let now = self.manager.circuit_breaker_now();
        let mut guard = self
            .manager
            .oom_trips
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(&self.key) {
            if entry.oom_trips == self.start_trips && entry.probe_in_flight {
                guard.remove(&self.key);
            } else {
                entry.probe_in_flight = false;
                if entry.oom_trips >= self.manager.config.circuit_breaker_threshold {
                    entry.opened_at = Some(now);
                }
            }
        }
    }

    fn re_trip(mut self) {
        self.settled = true;
        self.re_trip_inner();
    }

    fn re_trip_inner(&self) {
        let now = self.manager.circuit_breaker_now();
        let mut guard = self
            .manager
            .oom_trips
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(entry) = guard.get_mut(&self.key) {
            entry.probe_in_flight = false;
            if entry.oom_trips >= self.manager.config.circuit_breaker_threshold {
                entry.opened_at = Some(now);
            }
        }
    }
}

impl Drop for CircuitBreakerProbeGuard {
    fn drop(&mut self) {
        if !self.settled {
            self.re_trip_inner();
        }
    }
}

pub struct LspManager {
    data_dir: PathBuf,
    host_id: String,
    policy_generation: AtomicU64,
    config: LspManagerConfig,
    enforcement_grade: EnforcementGrade,
    rss_sampler: Arc<dyn RssSampler>,
    installs: Arc<LspInstallCoordinator>,
    db: Option<Arc<DeskDb>>,
    instances: Mutex<BTreeMap<InstanceKey, Arc<ManagedInstance>>>,
    in_flight_spawns: Mutex<HashMap<InstanceKey, Arc<InFlightSpawn>>>,
    retiring: std::sync::Mutex<Vec<DirectoryId>>,
    tracked_spawns: std::sync::Mutex<Vec<Weak<InFlightSpawn>>>,
    tracked_instances: std::sync::Mutex<Vec<Weak<ManagedInstance>>>,
    spawn_budget_lock: Mutex<()>,
    oom_trips: std::sync::Mutex<HashMap<InstanceKey, CircuitBreakerState>>,
    lifecycle: RwLock<()>,
    shutdown: watch::Receiver<bool>,
    total_spawns: AtomicU64,
    idle_reaps: AtomicU64,
    memory_evictions: AtomicU64,
    concurrency_rejections: AtomicU64,
    retired_late_responses: AtomicU64,
    retired_stale_diagnostics: AtomicU64,
    retired_blocked_edits: AtomicU64,
}

impl LspManager {
    pub fn start(
        data_dir: PathBuf,
        host_id: String,
        shutdown: watch::Receiver<bool>,
        db: Option<Arc<DeskDb>>,
    ) -> Arc<Self> {
        let config = LspManagerConfig::default();
        let enforcement_grade = config
            .enforcement_grade_override
            .unwrap_or_else(EnforcementGrade::detect);
        let policy_disabled = config.memory_policy == MemoryEnforcementPolicy::RequireHardCap
            && !enforcement_grade.supports_hard_memory_cap();
        let artifact_source = VerifiedHttpsArtifactSource::for_manager(
            data_dir.clone(),
            config.disabled_override,
            policy_disabled,
        );
        Self::start_with_options(
            data_dir,
            host_id,
            config,
            Arc::new(SystemRssSampler),
            artifact_source,
            shutdown,
            db,
        )
    }

    pub fn start_with_options(
        data_dir: PathBuf,
        host_id: String,
        config: LspManagerConfig,
        rss_sampler: Arc<dyn RssSampler>,
        artifact_source: Arc<dyn InstallArtifactSource>,
        shutdown: watch::Receiver<bool>,
        db: Option<Arc<DeskDb>>,
    ) -> Arc<Self> {
        process::sweep_stale_lsp_cache_dir(&data_dir);
        let enforcement_grade = config
            .enforcement_grade_override
            .unwrap_or_else(EnforcementGrade::detect);
        let installs = Arc::new(LspInstallCoordinator::new(
            data_dir.clone(),
            db.clone(),
            config.path_override.clone(),
            artifact_source,
        ));
        let manager = Arc::new(Self {
            data_dir,
            host_id,
            policy_generation: AtomicU64::new(1),
            config,
            enforcement_grade,
            rss_sampler,
            installs,
            db,
            instances: Mutex::new(BTreeMap::new()),
            in_flight_spawns: Mutex::new(HashMap::new()),
            retiring: std::sync::Mutex::new(Vec::new()),
            tracked_spawns: std::sync::Mutex::new(Vec::new()),
            tracked_instances: std::sync::Mutex::new(Vec::new()),
            spawn_budget_lock: Mutex::new(()),
            oom_trips: std::sync::Mutex::new(HashMap::new()),
            lifecycle: RwLock::new(()),
            shutdown: shutdown.clone(),
            total_spawns: AtomicU64::new(0),
            idle_reaps: AtomicU64::new(0),
            memory_evictions: AtomicU64::new(0),
            concurrency_rejections: AtomicU64::new(0),
            retired_late_responses: AtomicU64::new(0),
            retired_stale_diagnostics: AtomicU64::new(0),
            retired_blocked_edits: AtomicU64::new(0),
        });
        manager.spawn_reaper(shutdown);
        manager
    }

    pub fn installs(&self) -> &Arc<LspInstallCoordinator> {
        &self.installs
    }

    pub fn policy_generation(&self) -> u64 {
        self.policy_generation.load(Ordering::Acquire)
    }

    pub fn install_binding_for(&self, owner: &str) -> InstallBinding {
        let canonical_root = std::fs::canonicalize(&self.data_dir)
            .unwrap_or_else(|_| self.data_dir.clone())
            .display()
            .to_string();
        InstallBinding {
            owner: owner.to_string(),
            host: self.host_id.clone(),
            root: canonical_root,
            policy_generation: self.policy_generation(),
        }
    }

    pub fn is_disabled(&self) -> bool {
        match self.config.disabled_override {
            Some(forced) => forced,
            None => {
                is_lsp_disabled()
                    || !crate::capability::misc::lsp_opt_in_enabled(Some(&self.data_dir), None)
            }
        }
    }

    pub fn is_bridge_disabled(&self) -> bool {
        if self.is_disabled() || self.is_policy_disabled() {
            return true;
        }
        crate::capability::misc::resolve_explicit_bool_setting(
            Some(&self.data_dir),
            None,
            "/lsp/bridgeEnabled",
        ) == Some(false)
    }

    pub fn is_direct_download_enabled(&self) -> bool {
        let runtime_disabled = self
            .config
            .disabled_override
            .unwrap_or_else(is_lsp_disabled);
        crate::capability::misc::lsp_direct_download_status(
            Some(&self.data_dir),
            None,
            runtime_disabled,
            self.is_policy_disabled(),
        )
        .effective
    }

    pub async fn on_settings_patched(&self, lsp_patch: Option<&Value>) {
        let Some(patch) = lsp_patch.and_then(Value::as_object) else {
            return;
        };
        let disables_manager = patch.get("enabled").and_then(Value::as_bool) == Some(false)
            || self.is_disabled()
            || self.is_policy_disabled();
        let disables_direct_download = patch.get("directDownload").and_then(Value::as_bool)
            == Some(false)
            || !self.is_direct_download_enabled();
        if disables_manager {
            self.policy_generation.fetch_add(1, Ordering::AcqRel);
            self.shutdown_all_for_estop().await;
        } else if disables_direct_download {
            self.policy_generation.fetch_add(1, Ordering::AcqRel);
            self.installs.cancel_all_active();
        }
    }

    pub fn is_policy_disabled(&self) -> bool {
        self.config.memory_policy == MemoryEnforcementPolicy::RequireHardCap
            && !self.enforcement_grade.supports_hard_memory_cap()
    }

    pub fn check_estop_active(&self) -> bool {
        self.db
            .as_deref()
            .is_some_and(crate::stop_guard::read_estop_fail_closed)
    }

    pub async fn status(&self) -> LspManagerStatus {
        self.status_for_worktree(None).await
    }

    pub async fn status_for_worktree(&self, worktree_root: Option<&Path>) -> LspManagerStatus {
        self.status_for_worktree_with_binding(worktree_root, None)
            .await
    }

    pub async fn status_for_worktree_with_binding(
        &self,
        worktree_root: Option<&Path>,
        binding: Option<&InstallBinding>,
    ) -> LspManagerStatus {
        let kotlin_starting = self.has_in_flight_kotlin().await;
        let instances_list: Vec<Arc<ManagedInstance>> =
            self.instances.lock().await.values().cloned().collect();
        let mut snapshots = Vec::with_capacity(instances_list.len());
        let mut total_rss = 0u64;
        let mut late_responses = self.retired_late_responses.load(Ordering::Relaxed);
        let mut stale_diagnostics = self.retired_stale_diagnostics.load(Ordering::Relaxed);
        let mut blocked_edits = self.retired_blocked_edits.load(Ordering::Relaxed);

        for inst in instances_list {
            let sampled = self
                .rss_sampler
                .sample_rss_bytes_async(inst.pid, inst.pgid)
                .await
                .or_else(|| {
                    let cached = inst.last_rss_bytes.load(Ordering::Relaxed);
                    (cached > 0).then_some(cached)
                });
            if let Some(rss) = sampled {
                inst.last_rss_bytes.store(rss, Ordering::Relaxed);
                total_rss = total_rss.saturating_add(rss);
            }
            late_responses =
                late_responses.saturating_add(inst.connection.discarded_late_responses());
            stale_diagnostics =
                stale_diagnostics.saturating_add(inst.connection.discarded_stale_diagnostics());
            blocked_edits = blocked_edits.saturating_add(inst.connection.blocked_server_edits());

            snapshots.push(InstanceSnapshot {
                language: inst.key.language,
                worktree_root: inst.key.worktree_root.display().to_string(),
                pid: inst.pid,
                pgid: inst.pgid,
                rss_bytes: sampled,
                active_requests: inst.active_requests.load(Ordering::Acquire),
                idle_ms: inst.idle_duration().as_millis() as u64,
                position_encoding: inst.connection.position_encoding(),
                advertised_capabilities: inst.connection.effective_capabilities(),
                open_documents: inst.connection.open_document_count().await,
                cache_dir: inst.cache_dir.display().to_string(),
            });
        }

        let now = self.circuit_breaker_now();
        let degraded_keys: Vec<Value> = self
            .oom_trips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, state)| state.oom_trips >= self.config.circuit_breaker_threshold)
            .map(|(k, state)| {
                let remaining_ms = state.opened_at.map_or(0, |opened| {
                    self.config
                        .circuit_breaker_cooldown
                        .saturating_sub(now.saturating_duration_since(opened))
                        .as_millis() as u64
                });
                json!({
                    "language": k.language,
                    "worktreeRoot": k.worktree_root.display().to_string(),
                    "oomTrips": state.oom_trips,
                    "cooldownRemainingMs": remaining_ms,
                    "probeInFlight": state.probe_in_flight,
                    "fallback": "Read/Grep/Glob",
                })
            })
            .collect();

        let kotlin_active =
            kotlin_starting || snapshots.iter().any(|s| s.language == LspLanguage::Kotlin);
        let effective_global_rss_limit_bytes = self.config.global_rss_limit_for(kotlin_active);
        let per_language_rss_limits = LspLanguage::all()
            .iter()
            .map(|&lang| (lang, self.config.per_instance_rss_limit_for(lang)))
            .collect();

        let disabled = self.is_disabled();
        let policy_disabled = self.is_policy_disabled();
        let estop_active = self.check_estop_active();
        let manager_enabled = !disabled && !policy_disabled && !estop_active;
        let class_b_off = crate::mcp_schema_compat::is_class_b_off();
        let lsp_off = crate::capability::misc::is_lsp_off_flag();
        let direct_download_enabled = manager_enabled && self.is_direct_download_enabled();
        let servers = if !manager_enabled {
            LspLanguage::all()
                .iter()
                .map(|&lang| {
                    let platform_supported = install::is_platform_supported(lang);
                    let required_runtime = lang.required_runtime().map(ToString::to_string);
                    let availability =
                        install::resolve_server_availability(install::ServerAvailabilityInput {
                            platform_supported,
                            manager_enabled: false,
                            class_b_off,
                            lsp_off,
                            required_runtime_present: required_runtime.is_some(),
                            runtime_available: false,
                            direct_install_supported: false,
                            direct_download_enabled: false,
                            installed: false,
                            compatibility: if platform_supported {
                                CompatibilityState::NotInstalled
                            } else {
                                CompatibilityState::UnsupportedPlatform
                            },
                        });
                    ServerDiscoverySnapshot {
                        language: lang,
                        server_name: lang.server_name().to_string(),
                        installed: false,
                        binary_path: None,
                        origin: None,
                        compatibility: if platform_supported {
                            CompatibilityState::NotInstalled
                        } else {
                            CompatibilityState::UnsupportedPlatform
                        },
                        compatibility_reason: if platform_supported {
                            None
                        } else {
                            Some("unsupported_platform:sourcekit_macos_only".to_string())
                        },
                        detected_version: None,
                        required_runtime,
                        runtime_available: false,
                        direct_install_supported: false,
                        availability,
                        manual_guide: lang.manual_install_guide(),
                        install_state: InstallLifecycleState::NotInstalled,
                        last_install_error: self.installs.last_error_for(lang),
                        pending_proposal: None,
                    }
                })
                .collect()
        } else {
            let installs = Arc::clone(&self.installs);
            let overrides: Vec<(LspLanguage, Option<PathBuf>)> = LspLanguage::all()
                .iter()
                .map(|&lang| {
                    (
                        lang,
                        self.config
                            .binary_overrides
                            .get(&lang)
                            .map(|spec| spec.binary.clone()),
                    )
                })
                .collect();
            let worktree_owned = worktree_root.map(Path::to_path_buf);
            let reports = tokio::task::spawn_blocking(move || {
                overrides
                    .into_iter()
                    .map(|(lang, override_bin)| {
                        let report = installs.discovery_report_for_worktree(
                            lang,
                            override_bin.as_deref(),
                            worktree_owned.as_deref(),
                        );
                        (lang, report)
                    })
                    .collect::<Vec<_>>()
            })
            .await
            .unwrap_or_else(|_| {
                LspLanguage::all()
                    .iter()
                    .map(|&lang| {
                        let override_bin = self
                            .config
                            .binary_overrides
                            .get(&lang)
                            .map(|spec| spec.binary.as_path());
                        (
                            lang,
                            self.installs.discovery_report_for_worktree(
                                lang,
                                override_bin,
                                worktree_root,
                            ),
                        )
                    })
                    .collect()
            });
            reports
                .into_iter()
                .map(|(lang, report)| {
                    let install_state = match self.installs.state_for(lang) {
                        InstallLifecycleState::PendingApproval
                        | InstallLifecycleState::Installing
                        | InstallLifecycleState::Cancelled => self.installs.state_for(lang),
                        InstallLifecycleState::Installed | InstallLifecycleState::NotInstalled => {
                            if report.installed {
                                InstallLifecycleState::Installed
                            } else {
                                InstallLifecycleState::NotInstalled
                            }
                        }
                    };
                    let platform_supported = install::is_platform_supported(lang);
                    let availability =
                        install::resolve_server_availability(install::ServerAvailabilityInput {
                            platform_supported,
                            manager_enabled: true,
                            class_b_off,
                            lsp_off,
                            required_runtime_present: report.required_runtime.is_some(),
                            runtime_available: report.runtime_available,
                            direct_install_supported: report.direct_install_supported,
                            direct_download_enabled,
                            installed: report.installed,
                            compatibility: report.compatibility,
                        });
                    ServerDiscoverySnapshot {
                        language: lang,
                        server_name: lang.server_name().to_string(),
                        installed: report.installed,
                        binary_path: report.binary_path,
                        origin: report.origin,
                        compatibility: report.compatibility,
                        compatibility_reason: report.compatibility_reason,
                        detected_version: report.detected_version,
                        required_runtime: report.required_runtime,
                        runtime_available: report.runtime_available,
                        direct_install_supported: report.direct_install_supported,
                        availability,
                        manual_guide: report.manual_guide,
                        install_state,
                        last_install_error: self.installs.last_error_for(lang),
                        pending_proposal: binding
                            .filter(|b| b.policy_generation == self.policy_generation())
                            .and_then(|b| self.installs.pending_proposal_for(lang, b)),
                    }
                })
                .collect()
        };

        let disabled_reason = if disabled {
            if class_b_off {
                Some("Disabled by AFDESK_B_OFF=1".to_string())
            } else if lsp_off {
                Some("Disabled by AFDESK_LSP_OFF=1".to_string())
            } else {
                Some("Disabled by lsp.enabled setting (opt-in required)".to_string())
            }
        } else if policy_disabled {
            Some("Hard memory enforcement requested but unsupported on this host".to_string())
        } else if estop_active {
            Some("Emergency stop is active".to_string())
        } else {
            None
        };

        LspManagerStatus {
            enabled: manager_enabled,
            disabled_reason,
            policy_disabled,
            enforcement_grade: self.enforcement_grade,
            memory_policy: self.config.memory_policy,
            af_worker_connected: false,
            max_concurrent_instances: self.config.max_concurrent_instances,
            per_instance_rss_limit_bytes: self.config.per_instance_rss_limit_bytes,
            per_language_rss_limits,
            global_rss_limit_bytes: effective_global_rss_limit_bytes,
            idle_timeout_ms: self.config.idle_timeout.as_millis() as u64,
            active_instances: snapshots.len(),
            total_rss_bytes: total_rss,
            total_spawns: self.total_spawns.load(Ordering::Relaxed),
            idle_reaps: self.idle_reaps.load(Ordering::Relaxed),
            memory_evictions: self.memory_evictions.load(Ordering::Relaxed),
            concurrency_rejections: self.concurrency_rejections.load(Ordering::Relaxed),
            discarded_late_responses: late_responses,
            discarded_stale_diagnostics: stale_diagnostics,
            blocked_server_edits: blocked_edits,
            degraded_keys,
            instances: snapshots,
            servers,
        }
    }

    pub async fn rediscover(&self) -> Result<LspManagerStatus, LspError> {
        self.rediscover_for_worktree(None).await
    }

    pub async fn rediscover_for_worktree(
        &self,
        worktree_root: Option<&Path>,
    ) -> Result<LspManagerStatus, LspError> {
        self.rediscover_for_worktree_with_binding(worktree_root, None)
            .await
    }

    pub async fn rediscover_for_worktree_with_binding(
        &self,
        worktree_root: Option<&Path>,
        binding: Option<&InstallBinding>,
    ) -> Result<LspManagerStatus, LspError> {
        self.ensure_operational().await?;
        self.installs.rediscover_all().await;
        Ok(self
            .status_for_worktree_with_binding(worktree_root, binding)
            .await)
    }

    pub(crate) async fn ensure_operational_for_route(&self) -> Result<(), LspError> {
        self.ensure_operational().await
    }

    pub async fn worktree_advertised_capabilities_by_language(
        &self,
        worktree_root: &str,
    ) -> BTreeMap<LspLanguage, AdvertisedLspCapabilities> {
        let mut by_lang = BTreeMap::new();
        let Ok(canonical) = CanonicalWorktreeRoot::parse(worktree_root) else {
            return by_lang;
        };
        let Ok(identity) = capture_worktree_identity(&canonical) else {
            return by_lang;
        };
        let active: Vec<Arc<ManagedInstance>> = {
            let guard = self.instances.lock().await;
            guard
                .values()
                .filter(|inst| inst.identity.same_directory(&identity))
                .cloned()
                .collect()
        };
        for inst in active {
            if inst.is_exited().await {
                continue;
            }
            by_lang.insert(inst.key.language, inst.connection.effective_capabilities());
        }
        by_lang
    }

    pub async fn query(self: &Arc<Self>, req: LspReadRequest) -> Result<LspReadResponse, LspError> {
        if let Some(raw_method) = req.raw_method.as_deref() {
            validate_readonly_method(raw_method)?;
        }
        self.ensure_operational().await?;
        let root = CanonicalWorktreeRoot::parse(&req.worktree_root)?;
        let identity = capture_worktree_identity(&root)?;
        if let Some(raw_path) = req.path.as_deref()
            && !matches!(req.operation, ReadQueryKind::WorkspaceSymbols)
        {
            let _ = root.resolve_document(raw_path)?;
        }
        let key = InstanceKey {
            language: req.language,
            worktree_root: root.path().to_path_buf(),
        };
        let timeout = req
            .timeout_ms
            .map(|ms| Duration::from_millis(ms.clamp(10, 60_000)))
            .unwrap_or(self.config.request_timeout);

        let probe_guard = self.acquire_circuit_breaker_admission(&key)?;
        let probe_start_trips = probe_guard.as_ref().map(|probe| probe.start_trips);
        let (instance, _guard) = self
            .get_or_spawn_with_guard(&key, &root, &identity, probe_start_trips)
            .await?;
        let lang_id = req.language.as_str();
        let initial_caps = instance.connection.effective_capabilities();
        let cap_op = LspCapabilityOp::from_read_query_kind(req.operation);

        let result: Result<LspReadResponse, LspError> = async {
            if !matches!(req.operation, ReadQueryKind::Diagnostics)
                && !initial_caps.supports(cap_op)
            {
                if let Some(raw_path) = req.path.as_deref() {
                    let _ = root.resolve_document(raw_path)?;
                }
                return Ok(LspReadResponse {
                    source: LSP_EVIDENCE_SOURCE,
                    language: req.language,
                    worktree_root: root.path().display().to_string(),
                    operation: req.operation,
                    supported: false,
                    advertised_capabilities: initial_caps,
                    position_encoding: instance.connection.position_encoding(),
                    pid: instance.pid,
                    locations: Vec::new(),
                    symbols: Vec::new(),
                    diagnostics: Vec::new(),
                    hover: None,
                    diagnostics_generation: None,
                    diagnostics_state: None,
                    document_version: None,
                    impact: None,
                });
            }
            match req.operation {
                ReadQueryKind::Definition => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for definition query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let locations = instance
                        .connection
                        .definition(DocumentPositionQuery {
                            canonical_doc: &doc,
                            language_id: lang_id,
                            line: req.line.unwrap_or(0),
                            utf8_character: req.character.unwrap_or(0),
                            override_text: req.buffer_text.as_deref(),
                            timeout,
                        })
                        .await?;
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations,
                        symbols: Vec::new(),
                        diagnostics: Vec::new(),
                        hover: None,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: None,
                    })
                }
                ReadQueryKind::References => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for references query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let locations = instance
                        .connection
                        .references(
                            DocumentPositionQuery {
                                canonical_doc: &doc,
                                language_id: lang_id,
                                line: req.line.unwrap_or(0),
                                utf8_character: req.character.unwrap_or(0),
                                override_text: req.buffer_text.as_deref(),
                                timeout,
                            },
                            req.include_declaration.unwrap_or(true),
                        )
                        .await?;
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations,
                        symbols: Vec::new(),
                        diagnostics: Vec::new(),
                        hover: None,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: None,
                    })
                }
                ReadQueryKind::TypeDefinition => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for type_definition query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let locations = instance
                        .connection
                        .type_definition(DocumentPositionQuery {
                            canonical_doc: &doc,
                            language_id: lang_id,
                            line: req.line.unwrap_or(0),
                            utf8_character: req.character.unwrap_or(0),
                            override_text: req.buffer_text.as_deref(),
                            timeout,
                        })
                        .await?;
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations,
                        symbols: Vec::new(),
                        diagnostics: Vec::new(),
                        hover: None,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: None,
                    })
                }
                ReadQueryKind::Impact => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for impact query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let origin_path = relative_worktree_path(&root, &doc);
                    let deadline = Instant::now() + timeout;
                    let doc_ref = &doc;
                    let override_text = req.buffer_text.as_deref();
                    let line = req.line.unwrap_or(0);
                    let utf8_character = req.character.unwrap_or(0);
                    let position = move |budget: Duration| DocumentPositionQuery {
                        canonical_doc: doc_ref,
                        language_id: lang_id,
                        line,
                        utf8_character,
                        override_text,
                        timeout: budget,
                    };
                    let definitions = instance
                        .connection
                        .definition(position(remaining_budget(deadline)))
                        .await?;
                    let references = instance
                        .connection
                        .references(
                            position(remaining_budget(deadline)),
                            req.include_declaration.unwrap_or(false),
                        )
                        .await?;
                    let type_definitions = if initial_caps.supports(LspCapabilityOp::TypeDefinition)
                    {
                        Some(
                            instance
                                .connection
                                .type_definition(position(remaining_budget(deadline)))
                                .await?,
                        )
                    } else {
                        None
                    };
                    let impact = summarize_pre_edit_impact(PreEditImpactInput {
                        origin_path: &origin_path,
                        definitions: &definitions,
                        type_definitions: type_definitions.as_deref(),
                        references: &references,
                    });
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations: references,
                        symbols: Vec::new(),
                        diagnostics: Vec::new(),
                        hover: None,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: Some(impact),
                    })
                }
                ReadQueryKind::Hover => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for hover query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let hover = instance
                        .connection
                        .hover(DocumentPositionQuery {
                            canonical_doc: &doc,
                            language_id: lang_id,
                            line: req.line.unwrap_or(0),
                            utf8_character: req.character.unwrap_or(0),
                            override_text: req.buffer_text.as_deref(),
                            timeout,
                        })
                        .await?;
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations: Vec::new(),
                        symbols: Vec::new(),
                        diagnostics: Vec::new(),
                        hover,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: None,
                    })
                }
                ReadQueryKind::DocumentSymbols => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for document_symbols query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let symbols = instance
                        .connection
                        .document_symbols(&doc, lang_id, req.buffer_text.as_deref(), timeout)
                        .await?;
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations: Vec::new(),
                        symbols,
                        diagnostics: Vec::new(),
                        hover: None,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: None,
                    })
                }
                ReadQueryKind::WorkspaceSymbols => {
                    let query = req.query.as_deref().unwrap_or("");
                    let symbols = instance
                        .connection
                        .workspace_symbols(query, timeout)
                        .await?;
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: true,
                        advertised_capabilities: instance.connection.effective_capabilities(),
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations: Vec::new(),
                        symbols,
                        diagnostics: Vec::new(),
                        hover: None,
                        diagnostics_generation: None,
                        diagnostics_state: None,
                        document_version: None,
                        impact: None,
                    })
                }
                ReadQueryKind::Diagnostics => {
                    let raw_path = req.path.as_deref().ok_or_else(|| {
                        LspError::new(
                            StatusCode::BAD_REQUEST,
                            "missing_document_path",
                            "Document path is required for diagnostics query",
                        )
                    })?;
                    let doc = root.resolve_document(raw_path)?;
                    let report = instance
                        .connection
                        .diagnostics_for_document(
                            &doc,
                            lang_id,
                            req.buffer_text.as_deref(),
                            timeout,
                        )
                        .await?;
                    let eff_caps = instance.connection.effective_capabilities();
                    Ok(LspReadResponse {
                        source: LSP_EVIDENCE_SOURCE,
                        language: req.language,
                        worktree_root: root.path().display().to_string(),
                        operation: req.operation,
                        supported: eff_caps.diagnostics,
                        advertised_capabilities: eff_caps,
                        position_encoding: instance.connection.position_encoding(),
                        pid: instance.pid,
                        locations: Vec::new(),
                        symbols: Vec::new(),
                        diagnostics: report.items,
                        hover: None,
                        diagnostics_generation: report.generation,
                        diagnostics_state: Some(report.state),
                        document_version: report.document_version,
                        impact: None,
                    })
                }
            }
        }
        .await;

        drop(_guard);
        let instance_dead = instance.is_exited().await;
        if instance_dead {
            let removed = {
                let mut guard = self.instances.lock().await;
                if guard
                    .get(&key)
                    .is_some_and(|current| Arc::ptr_eq(current, &instance))
                {
                    guard.remove(&key)
                } else {
                    None
                }
            };
            if let Some(dead) = removed {
                self.record_retired_metrics(&dead);
                dead.close_forcefully().await;
            }
        }
        self.enforce_rss_limits().await;
        if let Some(probe) = probe_guard {
            let rss = instance.last_rss_bytes.load(Ordering::Relaxed);
            let within_limit = rss <= self.config.per_instance_rss_limit_for(key.language);
            if result.is_ok() && !instance_dead && within_limit {
                probe.finish_cleanly();
            } else {
                probe.re_trip();
            }
        }
        result
    }

    pub async fn verify_document(
        &self,
        expected: &LspDocumentIdentity,
    ) -> Result<LspDocumentIdentity, LspError> {
        self.ensure_operational().await?;
        let language = serde_json::from_value::<LspLanguage>(json!(expected.language)).ok();
        let (Some(language), true) = (language, expected.is_well_formed()) else {
            return Err(LspError::new(
                StatusCode::BAD_REQUEST,
                "invalid_lsp_request",
                "Invalid LSP document identity payload",
            ));
        };
        let root = CanonicalWorktreeRoot::parse(&expected.worktree_root)?;
        let doc = root.resolve_document(&expected.path)?;
        let key = InstanceKey {
            language,
            worktree_root: root.path().to_path_buf(),
        };
        let instances = self.instances.lock().await;
        let held = if let Some(instance) = instances.get(&key) {
            instance.pid == expected.pid
                && !instance.is_exited().await
                && instance
                    .connection
                    .holds_document(&doc, expected.document_version, &expected.content_sha256)
                    .await
        } else {
            false
        };
        if !held {
            return Err(LspError::new(
                StatusCode::CONFLICT,
                "lsp_document_unverified",
                "The running language server does not hold the expected document",
            ));
        }
        Ok(LspDocumentIdentity {
            worktree_root: root.path().display().to_string(),
            path: relative_worktree_path(&root, &doc),
            ..expected.clone()
        })
    }

    pub async fn shutdown_instance(
        &self,
        language: LspLanguage,
        worktree_root: &str,
    ) -> Result<bool, LspError> {
        let root = CanonicalWorktreeRoot::parse(worktree_root)?;
        let key = InstanceKey {
            language,
            worktree_root: root.path().to_path_buf(),
        };
        let removed = self.instances.lock().await.remove(&key);
        if let Some(inst) = removed {
            self.record_retired_metrics(&inst);
            inst.close_gracefully().await;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn fence_worktree(
        self: &Arc<Self>,
        identity: &Arc<WorktreeIdentity>,
    ) -> WorktreeRetirementFence {
        lock_registry(&self.retiring).push(identity.id());
        WorktreeRetirementFence {
            manager: Arc::clone(self),
            identity: Arc::clone(identity),
        }
    }

    fn ensure_not_retiring(&self, identity: &WorktreeIdentity) -> Result<(), LspError> {
        if lock_registry(&self.retiring).contains(&identity.id()) {
            return Err(worktree_replaced_error());
        }
        Ok(())
    }

    pub fn begin_retire_worktree(
        self: &Arc<Self>,
        identity: Arc<WorktreeIdentity>,
    ) -> JoinHandle<usize> {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let _lifecycle = manager.lifecycle.read().await;
            manager
                .retire_matching(|candidate| candidate.same_directory(&identity))
                .await
        })
    }

    pub fn begin_retire_displaced(self: &Arc<Self>) -> JoinHandle<usize> {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let _lifecycle = manager.lifecycle.read().await;
            manager
                .retire_matching(WorktreeIdentity::is_displaced)
                .await
        })
    }

    async fn retire_matching(
        &self,
        matches: impl Fn(&WorktreeIdentity) -> bool + Send + Sync,
    ) -> usize {
        self.in_flight_spawns.lock().await.retain(|_, flight| {
            let retired = matches(&flight.identity);
            if retired {
                flight.retire();
            }
            !retired
        });
        for flight in tracked(&self.tracked_spawns) {
            if matches(&flight.identity) {
                flight.retire();
                drop(flight.running.lock().await);
            }
        }
        let retired: Vec<Arc<ManagedInstance>> = {
            let mut guard = self.instances.lock().await;
            let keys: Vec<InstanceKey> = guard
                .iter()
                .filter(|(_, inst)| matches(&inst.identity))
                .map(|(key, _)| key.clone())
                .collect();
            keys.iter().filter_map(|key| guard.remove(key)).collect()
        };
        let count = retired.len();
        futures_util::future::join_all(retired.into_iter().map(|inst| async move {
            self.record_retired_metrics(&inst);
            inst.close_gracefully().await;
        }))
        .await;
        let closing: Vec<Arc<ManagedInstance>> = tracked(&self.tracked_instances)
            .into_iter()
            .filter(|inst| matches(&inst.identity))
            .collect();
        futures_util::future::join_all(closing.iter().map(|inst| inst.ensure_closed())).await;
        count
    }

    fn close_displaced(&self, displaced: Arc<ManagedInstance>) {
        self.record_retired_metrics(&displaced);
        tokio::spawn(async move { displaced.close_gracefully().await });
    }

    pub async fn shutdown(&self) {
        let _lifecycle = self.lifecycle.write().await;
        self.installs.cancel_all_active();
        let all = std::mem::take(&mut *self.instances.lock().await);
        self.in_flight_spawns.lock().await.clear();
        futures_util::future::join_all(all.into_values().map(|inst| async move {
            self.record_retired_metrics(&inst);
            inst.close_gracefully().await;
        }))
        .await;
    }

    pub async fn reap_once(&self) {
        let _lifecycle = self.lifecycle.read().await;
        if self.check_estop_active() || self.is_disabled() || self.is_policy_disabled() {
            self.shutdown_all_for_estop().await;
            return;
        }
        self.in_flight_spawns
            .lock()
            .await
            .retain(|_, flight| Arc::strong_count(flight) > 1);
        self.retire_matching(WorktreeIdentity::is_displaced).await;
        self.enforce_rss_limits().await;
        let mut expired = Vec::new();
        {
            let mut guard = self.instances.lock().await;
            let keys: Vec<InstanceKey> = guard.keys().cloned().collect();
            for key in keys {
                let Some(inst) = guard.get(&key).cloned() else {
                    continue;
                };
                if inst.active_requests.load(Ordering::Acquire) > 0
                    && !inst.connection.is_unhealthy()
                {
                    continue;
                }
                if (inst.idle_duration() >= self.config.idle_timeout || inst.is_exited().await)
                    && let Some(removed) = guard.remove(&key)
                {
                    expired.push(removed);
                }
            }
        }
        if !expired.is_empty() {
            let count = expired.len() as u64;
            futures_util::future::join_all(expired.into_iter().map(|inst| async move {
                self.record_retired_metrics(&inst);
                inst.close_gracefully().await;
            }))
            .await;
            self.idle_reaps.fetch_add(count, Ordering::Relaxed);
        }
    }

    async fn ensure_operational(&self) -> Result<(), LspError> {
        if *self.shutdown.borrow() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "Nara server is shutting down",
            ));
        }
        if self.is_disabled() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_disabled",
                "LSP manager is disabled via lsp.enabled, AFDESK_B_OFF, or AFDESK_LSP_OFF",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        if self.is_policy_disabled() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_policy_disabled",
                "Hard memory enforcement is required by policy but unavailable on this host",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        if self.check_estop_active() {
            self.shutdown_all_for_estop().await;
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "estop_active",
                "Emergency stop is active; LSP queries and spawns are blocked",
            ));
        }
        Ok(())
    }

    fn ensure_enabled_for_spawn(&self) -> Result<(), LspError> {
        if self.is_disabled() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_disabled",
                "LSP manager is disabled via lsp.enabled, AFDESK_B_OFF, or AFDESK_LSP_OFF",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        if self.is_policy_disabled() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_policy_disabled",
                "Hard memory enforcement is required by policy but unavailable on this host",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        Ok(())
    }

    async fn shutdown_all_for_estop(&self) {
        let _budget_guard = self.spawn_budget_lock.lock().await;
        self.installs.cancel_all_active();
        let all = std::mem::take(&mut *self.instances.lock().await);
        let flights: Vec<Arc<InFlightSpawn>> = self
            .in_flight_spawns
            .lock()
            .await
            .drain()
            .map(|(_, flight)| flight)
            .collect();
        for flight in flights {
            flight.retire();
        }
        futures_util::future::join_all(all.into_values().map(|inst| async move {
            self.record_retired_metrics(&inst);
            inst.close_forcefully().await;
        }))
        .await;
    }

    async fn get_or_spawn_with_guard(
        self: &Arc<Self>,
        key: &InstanceKey,
        root: &CanonicalWorktreeRoot,
        identity: &Arc<WorktreeIdentity>,
        probe_start_trips: Option<u32>,
    ) -> Result<(Arc<ManagedInstance>, ActiveRequestGuard), LspError> {
        let _lifecycle = self.lifecycle.read().await;
        {
            let mut map = self.instances.lock().await;
            self.ensure_not_retiring(identity)?;
            if let Some(existing) = map.get(key).cloned() {
                if !existing.identity.same_directory(identity) {
                    ensure_current_worktree(identity)?;
                    map.remove(key);
                    self.close_displaced(existing);
                } else if !existing.is_exited().await {
                    let guard = existing.acquire_request_guard();
                    return Ok((existing, guard));
                } else {
                    map.remove(key);
                    self.close_displaced(existing);
                }
            }
        }

        self.check_circuit_breaker_for_spawn(key, probe_start_trips)?;

        let flight = {
            let mut in_flight = self.in_flight_spawns.lock().await;
            self.ensure_not_retiring(identity)?;
            match in_flight.get(key) {
                Some(current) if current.identity.same_directory(identity) => Arc::clone(current),
                _ => {
                    ensure_current_worktree(identity)?;
                    let fresh = Arc::new(InFlightSpawn::new(Arc::clone(identity)));
                    track(&self.tracked_spawns, &fresh);
                    if let Some(displaced) = in_flight.insert(key.clone(), Arc::clone(&fresh)) {
                        displaced.retire();
                    }
                    fresh
                }
            }
        };

        let result = flight
            .cell
            .get_or_init(|| async {
                let _running = flight.running.lock().await;
                self.spawn_instance_with_budget(key, root, &flight, probe_start_trips)
                    .await
            })
            .await
            .clone();

        {
            let mut in_flight = self.in_flight_spawns.lock().await;
            if in_flight
                .get(key)
                .is_some_and(|current| Arc::ptr_eq(current, &flight))
            {
                in_flight.remove(key);
            }
        }

        let instance = result?;
        let guard = instance.acquire_request_guard();
        Ok((instance, guard))
    }

    async fn spawn_instance_with_budget(
        &self,
        key: &InstanceKey,
        root: &CanonicalWorktreeRoot,
        flight: &InFlightSpawn,
        probe_start_trips: Option<u32>,
    ) -> Result<Arc<ManagedInstance>, LspError> {
        flight.ensure_live()?;
        self.ensure_enabled_for_spawn()?;
        if self.check_estop_active() {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "estop_active",
                "Emergency stop is active; LSP spawn is blocked",
            ));
        }
        if *self.shutdown.borrow() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "Nara server is shutting down",
            ));
        }
        let (binary, args) = self
            .resolve_launch_command(key.language, root.path())
            .await?;

        let _budget_guard = self.spawn_budget_lock.lock().await;
        flight.ensure_live()?;
        self.ensure_enabled_for_spawn()?;
        if self.check_estop_active() {
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "estop_active",
                "Emergency stop is active; LSP spawn is blocked",
            ));
        }
        if *self.shutdown.borrow() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "Nara server is shutting down",
            ));
        }
        if let Some(existing) = self.instances.lock().await.get(key).cloned()
            && existing.identity.same_directory(&flight.identity)
            && !existing.is_exited().await
        {
            return Ok(existing);
        }
        self.check_circuit_breaker_for_spawn(key, probe_start_trips)?;
        self.prepare_budget_for_new_instance(key.language).await?;

        flight.ensure_live()?;
        self.ensure_enabled_for_spawn()?;
        let (child, stdin, stdout) =
            LspChildProcess::spawn(&binary, &args, root, &self.data_dir, key.language.as_str())?;
        let pid = child.pid();
        let pgid = child.pgid();
        let cache_dir = child.cache_dir().to_path_buf();
        if let Err(err) = flight.ensure_live() {
            child.force_reap().await;
            return Err(err);
        }

        let handshake = tokio::select! {
            biased;
            _ = flight.wait_retired() => Err(worktree_replaced_error()),
            connected = LspConnection::handshake(
                root.clone(),
                key.language,
                stdin,
                stdout,
                self.config.init_timeout,
                self.config.push_diagnostics_wait,
            ) => connected,
        };
        let connection = match handshake {
            Ok(conn) => conn,
            Err(err) => {
                child.force_reap().await;
                if key.language == LspLanguage::TypeScript
                    && (err
                        .message
                        .contains("Could not find a valid TypeScript installation")
                        || err.message.contains("provides no tsserver.js"))
                {
                    let root_owned = root.path().to_path_buf();
                    let detected = tokio::task::spawn_blocking(move || {
                        match install::probe_workspace_typescript_tsserver(&root_owned) {
                            install::TsServerProbe::Missing {
                                detected_ts_version,
                            } => detected_ts_version,
                            _ => None,
                        }
                    })
                    .await
                    .ok()
                    .flatten();
                    return Err(install::typescript_incompatible_error(detected.as_deref()));
                }
                return Err(err);
            }
        };

        let instance = Arc::new(ManagedInstance {
            key: key.clone(),
            identity: Arc::clone(&flight.identity),
            connection,
            process: Mutex::new(Some(child)),
            pid,
            pgid,
            cache_dir,
            active_requests: Arc::new(AtomicUsize::new(0)),
            last_activity: std::sync::Mutex::new(Instant::now()),
            last_rss_bytes: AtomicU64::new(0),
        });
        track(&self.tracked_instances, &instance);

        if let Some(rss) = self.rss_sampler.sample_rss_bytes_async(pid, pgid).await {
            instance.last_rss_bytes.store(rss, Ordering::Relaxed);
        }

        let mut map = self.instances.lock().await;
        if let Err(err) = self.ensure_enabled_for_spawn() {
            drop(map);
            instance.close_forcefully().await;
            return Err(err);
        }
        if self.check_estop_active() {
            drop(map);
            instance.close_forcefully().await;
            return Err(LspError::new(
                StatusCode::FORBIDDEN,
                "estop_active",
                "Emergency stop engaged during LSP spawn; child reaped",
            ));
        }
        if *self.shutdown.borrow() {
            drop(map);
            instance.close_forcefully().await;
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "shutting_down",
                "Nara server shutting down during LSP spawn; child reaped",
            ));
        }

        if let Err(err) = flight.ensure_live() {
            drop(map);
            instance.close_forcefully().await;
            return Err(err);
        }

        self.total_spawns.fetch_add(1, Ordering::Relaxed);
        if let Some(displaced) = map.insert(key.clone(), Arc::clone(&instance)) {
            self.close_displaced(displaced);
        }
        Ok(instance)
    }

    async fn sample_all_rss_unlocked(&self) -> HashMap<InstanceKey, u64> {
        let targets: Vec<(InstanceKey, u32, Option<u32>, u64)> = {
            let guard = self.instances.lock().await;
            guard
                .iter()
                .map(|(k, inst)| {
                    (
                        k.clone(),
                        inst.pid,
                        inst.pgid,
                        inst.last_rss_bytes.load(Ordering::Relaxed),
                    )
                })
                .collect()
        };
        let mut samples = HashMap::with_capacity(targets.len());
        for (key, pid, pgid, fallback) in targets {
            let rss = self
                .rss_sampler
                .sample_rss_bytes_async(pid, pgid)
                .await
                .unwrap_or(fallback);
            samples.insert(key, rss);
        }
        samples
    }

    async fn has_in_flight_kotlin(&self) -> bool {
        self.in_flight_spawns
            .lock()
            .await
            .keys()
            .any(|key| key.language == LspLanguage::Kotlin)
    }

    async fn prepare_budget_for_new_instance(
        &self,
        spawning_language: LspLanguage,
    ) -> Result<(), LspError> {
        self.enforce_rss_limits_with_pending(Some(spawning_language))
            .await;
        let kotlin_starting =
            spawning_language == LspLanguage::Kotlin || self.has_in_flight_kotlin().await;
        let samples = self.sample_all_rss_unlocked().await;
        let mut to_evict = Vec::new();
        let remaining_rss;
        let remaining_count;
        let effective_global_limit;
        {
            let mut guard = self.instances.lock().await;
            for (k, inst) in guard.iter() {
                if let Some(&rss) = samples.get(k) {
                    inst.last_rss_bytes.store(rss, Ordering::Relaxed);
                }
            }

            loop {
                let global_limit = self
                    .config
                    .global_rss_limit_for(kotlin_starting || instances_has_kotlin(&guard));
                let soft_limit = global_limit
                    .saturating_mul(u64::from(self.config.soft_eviction_ratio_pct))
                    / 100;
                let total_rss = sum_cached_rss_locked(&guard);
                let over_concurrency = guard.len() >= self.config.max_concurrent_instances;
                let over_soft_rss = total_rss > soft_limit && !guard.is_empty();
                if !over_concurrency && !over_soft_rss {
                    break;
                }
                let lru_idle_key = guard
                    .iter()
                    .filter(|(_, inst)| inst.active_requests.load(Ordering::Acquire) == 0)
                    .max_by_key(|(_, inst)| inst.idle_duration())
                    .map(|(k, _)| k.clone());
                let Some(evict_key) = lru_idle_key else {
                    break;
                };
                if let Some(inst) = guard.remove(&evict_key) {
                    to_evict.push(inst);
                }
            }

            remaining_rss = sum_cached_rss_locked(&guard);
            remaining_count = guard.len();
            effective_global_limit = self
                .config
                .global_rss_limit_for(kotlin_starting || instances_has_kotlin(&guard));
        }

        if !to_evict.is_empty() {
            let evicted_count = to_evict.len() as u64;
            futures_util::future::join_all(to_evict.into_iter().map(|inst| async move {
                self.record_retired_metrics(&inst);
                inst.close_gracefully().await;
            }))
            .await;
            self.memory_evictions
                .fetch_add(evicted_count, Ordering::Relaxed);
        }

        if remaining_rss >= effective_global_limit {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_memory_limit_exceeded",
                "Global LSP memory budget exceeded; falling back to direct file tools",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        if remaining_count >= self.config.max_concurrent_instances {
            self.concurrency_rejections.fetch_add(1, Ordering::Relaxed);
            return Err(LspError::new(
                StatusCode::TOO_MANY_REQUESTS,
                "lsp_concurrency_limit_reached",
                "Maximum concurrent active LSP instances reached",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        Ok(())
    }

    pub async fn enforce_rss_limits(&self) {
        self.enforce_rss_limits_with_pending(None).await;
    }

    async fn enforce_rss_limits_with_pending(&self, pending_language: Option<LspLanguage>) {
        let kotlin_starting =
            pending_language == Some(LspLanguage::Kotlin) || self.has_in_flight_kotlin().await;
        let samples = self.sample_all_rss_unlocked().await;
        let mut hard_evicted = Vec::new();
        let mut soft_evicted = Vec::new();
        {
            let mut guard = self.instances.lock().await;
            let keys: Vec<InstanceKey> = guard.keys().cloned().collect();
            for key in keys {
                let Some(inst) = guard.get(&key).cloned() else {
                    continue;
                };
                if let Some(&rss) = samples.get(&key) {
                    inst.last_rss_bytes.store(rss, Ordering::Relaxed);
                    let per_instance_limit = self.config.per_instance_rss_limit_for(key.language);
                    if rss > per_instance_limit
                        && let Some(removed) = guard.remove(&key)
                    {
                        self.record_oom_trip(&key);
                        hard_evicted.push(removed);
                    }
                }
            }

            loop {
                let global_limit = self
                    .config
                    .global_rss_limit_for(kotlin_starting || instances_has_kotlin(&guard));
                let soft_limit = global_limit
                    .saturating_mul(u64::from(self.config.soft_eviction_ratio_pct))
                    / 100;
                if sum_cached_rss_locked(&guard) <= soft_limit {
                    break;
                }
                let lru_idle_key = guard
                    .iter()
                    .filter(|(_, inst)| inst.active_requests.load(Ordering::Acquire) == 0)
                    .max_by_key(|(_, inst)| inst.idle_duration())
                    .map(|(k, _)| k.clone());
                let Some(evict_key) = lru_idle_key else {
                    break;
                };
                if let Some(removed) = guard.remove(&evict_key) {
                    soft_evicted.push(removed);
                }
            }

            loop {
                let global_limit = self
                    .config
                    .global_rss_limit_for(kotlin_starting || instances_has_kotlin(&guard));
                if sum_cached_rss_locked(&guard) <= global_limit {
                    break;
                }
                let heaviest_key = guard
                    .iter()
                    .max_by_key(|(_, inst)| {
                        (
                            inst.last_rss_bytes.load(Ordering::Relaxed),
                            inst.idle_duration(),
                        )
                    })
                    .map(|(k, _)| k.clone());
                let Some(evict_key) = heaviest_key else {
                    break;
                };
                if let Some(removed) = guard.remove(&evict_key) {
                    hard_evicted.push(removed);
                }
            }
        }
        let total_evicted = hard_evicted.len() + soft_evicted.len();
        futures_util::future::join_all(hard_evicted.into_iter().map(|inst| async move {
            self.record_retired_metrics(&inst);
            inst.close_forcefully().await;
        }))
        .await;
        futures_util::future::join_all(soft_evicted.into_iter().map(|inst| async move {
            self.record_retired_metrics(&inst);
            inst.close_gracefully().await;
        }))
        .await;
        if total_evicted > 0 {
            self.memory_evictions
                .fetch_add(total_evicted as u64, Ordering::Relaxed);
        }
    }

    fn circuit_breaker_now(&self) -> Instant {
        self.config
            .clock
            .as_ref()
            .map_or_else(Instant::now, ManualClock::now)
    }

    fn degraded_oom_error() -> LspError {
        LspError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "lsp_degraded_oom",
            "LSP instance repeatedly exceeded RSS limit and is degraded",
        )
        .with_fallback("Read/Grep/Glob")
    }

    fn record_oom_trip(&self, key: &InstanceKey) {
        let now = self.circuit_breaker_now();
        let mut guard = self.oom_trips.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entry(key.clone()).or_insert(CircuitBreakerState {
            oom_trips: 0,
            opened_at: None,
            probe_in_flight: false,
        });
        entry.oom_trips = entry.oom_trips.saturating_add(1);
        if entry.oom_trips >= self.config.circuit_breaker_threshold {
            entry.opened_at = Some(now);
            entry.probe_in_flight = false;
        }
    }

    fn acquire_circuit_breaker_admission(
        self: &Arc<Self>,
        key: &InstanceKey,
    ) -> Result<Option<CircuitBreakerProbeGuard>, LspError> {
        if self.config.circuit_breaker_threshold == 0 {
            return Err(Self::degraded_oom_error());
        }
        let now = self.circuit_breaker_now();
        let mut guard = self.oom_trips.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = guard.get_mut(key) else {
            return Ok(None);
        };
        if entry.oom_trips < self.config.circuit_breaker_threshold {
            return Ok(None);
        }
        if entry.probe_in_flight {
            return Err(Self::degraded_oom_error());
        }
        let opened = entry.opened_at.unwrap_or(now);
        if now.saturating_duration_since(opened) < self.config.circuit_breaker_cooldown {
            return Err(Self::degraded_oom_error());
        }
        entry.probe_in_flight = true;
        Ok(Some(CircuitBreakerProbeGuard {
            manager: Arc::clone(self),
            key: key.clone(),
            start_trips: entry.oom_trips,
            settled: false,
        }))
    }

    fn check_circuit_breaker_for_spawn(
        &self,
        key: &InstanceKey,
        probe_start_trips: Option<u32>,
    ) -> Result<(), LspError> {
        if self.config.circuit_breaker_threshold == 0 {
            return Err(Self::degraded_oom_error());
        }
        let guard = self.oom_trips.lock().unwrap_or_else(|e| e.into_inner());
        let Some(entry) = guard.get(key) else {
            return Ok(());
        };
        if entry.oom_trips < self.config.circuit_breaker_threshold {
            return Ok(());
        }
        if let Some(start_trips) = probe_start_trips
            && entry.probe_in_flight
            && entry.oom_trips == start_trips
        {
            return Ok(());
        }
        Err(Self::degraded_oom_error())
    }

    fn record_retired_metrics(&self, inst: &ManagedInstance) {
        self.retired_late_responses.fetch_add(
            inst.connection.discarded_late_responses(),
            Ordering::Relaxed,
        );
        self.retired_stale_diagnostics.fetch_add(
            inst.connection.discarded_stale_diagnostics(),
            Ordering::Relaxed,
        );
        self.retired_blocked_edits
            .fetch_add(inst.connection.blocked_server_edits(), Ordering::Relaxed);
    }

    async fn resolve_launch_command(
        &self,
        language: LspLanguage,
        worktree_root: &Path,
    ) -> Result<(PathBuf, Vec<String>), LspError> {
        if let Some(spec) = self.config.binary_overrides.get(&language) {
            return Ok((spec.binary.clone(), spec.args.clone()));
        }
        let installs = Arc::clone(&self.installs);
        let root_owned = worktree_root.to_path_buf();
        let resolved = tokio::task::spawn_blocking(move || {
            let found = installs.resolve_launch_binary_for_worktree(language, &root_owned)?;
            if let Some(found) = found {
                if found.origin == BinaryOrigin::ManagedToolDir {
                    verify_managed_binary_integrity(&found.path)?;
                }
                return Ok(Some((found.path, language.default_args())));
            }
            Ok(None)
        })
        .await
        .map_err(|err| {
            LspError::new(
                StatusCode::INTERNAL_SERVER_ERROR,
                "lsp_probe_join_failed",
                format!("LSP launch resolution task failed: {err}"),
            )
        })??;
        if let Some(cmd) = resolved {
            return Ok(cmd);
        }
        Err(LspError::new(
            StatusCode::SERVICE_UNAVAILABLE,
            "lsp_not_installed",
            format!(
                "Language server `{}` is not installed; unattended auto-install is disabled and requires explicit owner approval",
                language.server_name()
            ),
        )
        .with_fallback("Read/Grep/Glob"))
    }

    fn spawn_reaper(self: &Arc<Self>, mut shutdown: watch::Receiver<bool>) {
        let weak = Arc::downgrade(self);
        let interval = self.config.reaper_interval.max(Duration::from_millis(10));
        tokio::spawn(async move {
            let mut ticker =
                tokio::time::interval_at(tokio::time::Instant::now() + interval, interval);
            loop {
                tokio::select! {
                    _ = async { let _ = shutdown.wait_for(|stopping| *stopping).await; } => return,
                    _ = ticker.tick() => {
                        let Some(manager) = weak.upgrade() else { return };
                        manager.reap_once().await;
                    }
                }
            }
        });
    }
}

fn instances_has_kotlin(guard: &BTreeMap<InstanceKey, Arc<ManagedInstance>>) -> bool {
    guard.keys().any(|key| key.language == LspLanguage::Kotlin)
}

fn sum_cached_rss_locked(guard: &BTreeMap<InstanceKey, Arc<ManagedInstance>>) -> u64 {
    let mut total = 0u64;
    for inst in guard.values() {
        total = total.saturating_add(inst.last_rss_bytes.load(Ordering::Relaxed));
    }
    total
}
