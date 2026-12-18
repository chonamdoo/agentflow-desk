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
mod tests;

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use http::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::{Mutex, RwLock, mpsc, watch};

use evidence::{AdvertisedLspCapabilities, LSP_EVIDENCE_SOURCE, LspCapabilityOp};
use impact::{PreEditImpact, PreEditImpactInput, summarize_pre_edit_impact};
use install::{
    BinaryOrigin, CompatibilityState, InstallArtifactSource, InstallBinding, InstallLifecycleState,
    LspInstallCoordinator, LspLanguage, ManualInstallGuide, VerifiedHttpsArtifactSource,
    verify_managed_binary_integrity,
};
use jsonrpc::{
    DocumentPositionQuery, LspConnection, NormalizedDiagnostic, NormalizedLocation,
    NormalizedSymbol, PositionEncoding, ReadQueryKind, validate_readonly_method,
};
use path_guard::CanonicalWorktreeRoot;
use process::{
    EnforcementGrade, LspChildProcess, MemoryEnforcementPolicy, RssSampler, SystemRssSampler,
};

use crate::routes_batch3::sessions_inbox_orch::WorktreeRemovalOutcome;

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
const DEFAULT_GLOBAL_RSS_LIMIT_BYTES: u64 = 2048 * 1024 * 1024;
const DEFAULT_SOFT_EVICTION_RATIO_PCT: u8 = 80;
const DEFAULT_CIRCUIT_BREAKER_THRESHOLD: u32 = 2;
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
pub struct LspManagerConfig {
    pub idle_timeout: Duration,
    pub reaper_interval: Duration,
    pub init_timeout: Duration,
    pub request_timeout: Duration,
    pub max_concurrent_instances: usize,
    pub per_instance_rss_limit_bytes: u64,
    pub global_rss_limit_bytes: u64,
    pub soft_eviction_ratio_pct: u8,
    pub memory_policy: MemoryEnforcementPolicy,
    pub circuit_breaker_threshold: u32,
    pub push_diagnostics_wait: Duration,
    pub disabled_override: Option<bool>,
    pub enforcement_grade_override: Option<EnforcementGrade>,
    pub path_override: Option<OsString>,
    pub binary_overrides: BTreeMap<LspLanguage, BinarySpec>,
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
            global_rss_limit_bytes: DEFAULT_GLOBAL_RSS_LIMIT_BYTES,
            soft_eviction_ratio_pct: DEFAULT_SOFT_EVICTION_RATIO_PCT,
            memory_policy: MemoryEnforcementPolicy::BestEffort,
            circuit_breaker_threshold: DEFAULT_CIRCUIT_BREAKER_THRESHOLD,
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
    pub manual_guide: ManualInstallGuide,
    pub install_state: InstallLifecycleState,
    pub last_install_error: Option<String>,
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

type SpawnOutcome = Option<Result<Arc<ManagedInstance>, LspError>>;

struct InFlightSpawn {
    callers: mpsc::WeakSender<()>,
    worktree_removed: watch::Sender<bool>,
    outcome: watch::Receiver<SpawnOutcome>,
}

struct SpawnCancellation {
    worktree_removed: watch::Receiver<bool>,
    callers: mpsc::Receiver<()>,
}

impl SpawnCancellation {
    async fn cancelled(&mut self) -> LspError {
        tokio::select! {
            biased;
            _ = async { let _ = self.worktree_removed.wait_for(|removed| *removed).await; } => {
                worktree_removed_error()
            }
            _ = self.callers.recv() => LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_spawn_abandoned",
                "Every caller left during LSP spawn; child reaped",
            ),
        }
    }
}

enum SpawnAttempt {
    Ready(Arc<ManagedInstance>, ActiveRequestGuard),
    RemovalPending(PendingRemoval),
    Retry,
}

type PendingRemoval = watch::Receiver<Option<WorktreeRemovalOutcome>>;

pub(crate) struct WorktreeRemoval {
    manager: Arc<LspManager>,
    root: PathBuf,
    outcome: Option<WorktreeRemovalOutcome>,
    released: watch::Sender<Option<WorktreeRemovalOutcome>>,
}

impl WorktreeRemoval {
    pub(crate) async fn retire(&self) -> usize {
        self.manager.retire_worktree(&self.root).await
    }

    pub(crate) fn finish(mut self, outcome: WorktreeRemovalOutcome) {
        self.outcome = Some(outcome);
    }
}

impl Drop for WorktreeRemoval {
    fn drop(&mut self) {
        self.manager
            .worktree_removals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&self.root);
        if let Some(outcome) = self.outcome.take() {
            self.released.send_replace(Some(outcome));
        }
    }
}

fn worktree_removed_error() -> LspError {
    LspError::new(
        StatusCode::CONFLICT,
        "worktree_removed",
        "Worktree was removed during LSP spawn; child reaped",
    )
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
    worktree_removals: std::sync::Mutex<HashMap<PathBuf, PendingRemoval>>,
    spawn_budget_lock: Mutex<()>,
    oom_trips: std::sync::Mutex<HashMap<InstanceKey, u32>>,
    lifecycle: Arc<RwLock<()>>,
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
        Self::start_with_options(
            data_dir,
            host_id,
            LspManagerConfig::default(),
            Arc::new(SystemRssSampler),
            VerifiedHttpsArtifactSource::default_transport(),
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
            worktree_removals: std::sync::Mutex::new(HashMap::new()),
            spawn_budget_lock: Mutex::new(()),
            oom_trips: std::sync::Mutex::new(HashMap::new()),
            lifecycle: Arc::new(RwLock::new(())),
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
        self.config
            .disabled_override
            .unwrap_or_else(is_lsp_disabled)
    }

    pub fn is_policy_disabled(&self) -> bool {
        self.config.memory_policy == MemoryEnforcementPolicy::RequireHardCap
            && !self.enforcement_grade.supports_hard_memory_cap()
    }

    pub fn check_estop_active(&self) -> bool {
        self.db
            .as_deref()
            .is_some_and(crate::policy_shadow::read_estop_fail_closed)
    }

    pub async fn status(&self) -> LspManagerStatus {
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

        let degraded_keys: Vec<Value> = self
            .oom_trips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .filter(|(_, trips)| **trips >= self.config.circuit_breaker_threshold)
            .map(|(k, trips)| {
                json!({
                    "language": k.language,
                    "worktreeRoot": k.worktree_root.display().to_string(),
                    "oomTrips": trips,
                    "fallback": "Read/Grep/Glob",
                })
            })
            .collect();

        let disabled = self.is_disabled();
        let policy_disabled = self.is_policy_disabled();
        let estop_active = self.check_estop_active();
        let servers = LspLanguage::all()
            .iter()
            .map(|&lang| {
                if disabled || policy_disabled || estop_active {
                    return ServerDiscoverySnapshot {
                        language: lang,
                        server_name: lang.server_name().to_string(),
                        installed: false,
                        binary_path: None,
                        origin: None,
                        compatibility: CompatibilityState::NotInstalled,
                        compatibility_reason: None,
                        detected_version: None,
                        required_runtime: lang.required_runtime().map(ToString::to_string),
                        runtime_available: false,
                        direct_install_supported: false,
                        manual_guide: lang.manual_install_guide(),
                        install_state: InstallLifecycleState::NotInstalled,
                        last_install_error: self.installs.last_error_for(lang),
                    };
                }
                let override_bin = self
                    .config
                    .binary_overrides
                    .get(&lang)
                    .map(|spec| spec.binary.as_path());
                let report = self.installs.discovery_report_for(lang, override_bin);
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
                    manual_guide: report.manual_guide,
                    install_state: self.installs.state_for(lang),
                    last_install_error: self.installs.last_error_for(lang),
                }
            })
            .collect();

        let disabled_reason = if disabled {
            Some("Disabled by AFDESK_B_OFF=1 or AFDESK_LSP_OFF=1".to_string())
        } else if policy_disabled {
            Some("Hard memory enforcement requested but unsupported on this host".to_string())
        } else if estop_active {
            Some("Emergency stop is active".to_string())
        } else {
            None
        };

        LspManagerStatus {
            enabled: !disabled && !policy_disabled && !estop_active,
            disabled_reason,
            policy_disabled,
            enforcement_grade: self.enforcement_grade,
            memory_policy: self.config.memory_policy,
            af_worker_connected: false,
            max_concurrent_instances: self.config.max_concurrent_instances,
            per_instance_rss_limit_bytes: self.config.per_instance_rss_limit_bytes,
            global_rss_limit_bytes: self.config.global_rss_limit_bytes,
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
        self.ensure_operational().await?;
        self.installs.rediscover_all().await;
        Ok(self.status().await)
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
        let target_root = canonical.path();
        let active: Vec<Arc<ManagedInstance>> = {
            let guard = self.instances.lock().await;
            guard
                .values()
                .filter(|inst| inst.key.worktree_root == target_root)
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
        let key = InstanceKey {
            language: req.language,
            worktree_root: root.path().to_path_buf(),
        };
        let timeout = req
            .timeout_ms
            .map(|ms| Duration::from_millis(ms.clamp(10, 60_000)))
            .unwrap_or(self.config.request_timeout);

        let (instance, _guard) = self.get_or_spawn_with_guard(&key, &root).await?;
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
                    let (generation, doc_version, diagnostics) = instance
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
                        diagnostics,
                        hover: None,
                        diagnostics_generation: Some(generation),
                        document_version: doc_version,
                        impact: None,
                    })
                }
            }
        }
        .await;

        drop(_guard);
        if instance.connection.is_unhealthy() {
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
        result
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

    pub(crate) fn begin_worktree_removal(
        self: &Arc<Self>,
        canonical_root: &std::path::Path,
    ) -> Result<WorktreeRemoval, PendingRemoval> {
        let mut removals = self
            .worktree_removals
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(pending) = removals.get(canonical_root) {
            return Err(pending.clone());
        }
        let (released, pending) = watch::channel(None);
        removals.insert(canonical_root.to_path_buf(), pending);
        Ok(WorktreeRemoval {
            manager: Arc::clone(self),
            root: canonical_root.to_path_buf(),
            outcome: None,
            released,
        })
    }

    fn pending_worktree_removal(&self, root: &std::path::Path) -> Option<PendingRemoval> {
        self.worktree_removals
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(root)
            .cloned()
    }

    async fn retire_worktree(&self, canonical_root: &std::path::Path) -> usize {
        let settling: Vec<watch::Receiver<SpawnOutcome>> = self
            .in_flight_spawns
            .lock()
            .await
            .iter()
            .filter(|(key, _)| key.worktree_root == canonical_root)
            .map(|(_, spawn)| {
                spawn.worktree_removed.send_replace(true);
                spawn.outcome.clone()
            })
            .collect();
        for mut outcome in settling {
            let _ = outcome.wait_for(Option::is_some).await;
        }
        let retired: Vec<Arc<ManagedInstance>> = {
            let mut instances = self.instances.lock().await;
            let keys: Vec<InstanceKey> = instances
                .keys()
                .filter(|key| key.worktree_root == canonical_root)
                .cloned()
                .collect();
            keys.iter()
                .filter_map(|key| instances.remove(key))
                .collect()
        };
        let count = retired.len();
        futures_util::future::join_all(retired.into_iter().map(|inst| async move {
            self.record_retired_metrics(&inst);
            inst.close_gracefully().await;
        }))
        .await;
        count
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
        if self.check_estop_active() {
            self.shutdown_all_for_estop().await;
            return;
        }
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
                "Desk server is shutting down",
            ));
        }
        if self.is_disabled() {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_disabled",
                "LSP manager is disabled via AFDESK_B_OFF or AFDESK_LSP_OFF",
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

    async fn shutdown_all_for_estop(&self) {
        let _budget_guard = self.spawn_budget_lock.lock().await;
        self.installs.cancel_all_active();
        let all = std::mem::take(&mut *self.instances.lock().await);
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
    ) -> Result<(Arc<ManagedInstance>, ActiveRequestGuard), LspError> {
        loop {
            match self.try_get_or_spawn(key, root).await? {
                SpawnAttempt::Ready(instance, guard) => return Ok((instance, guard)),
                SpawnAttempt::RemovalPending(mut pending) => {
                    let _ = pending.changed().await;
                    root.ensure_present()?;
                }
                SpawnAttempt::Retry => root.ensure_present()?,
            }
        }
    }

    async fn try_get_or_spawn(
        self: &Arc<Self>,
        key: &InstanceKey,
        root: &CanonicalWorktreeRoot,
    ) -> Result<SpawnAttempt, LspError> {
        let lifecycle = Arc::new(Arc::clone(&self.lifecycle).read_owned().await);
        {
            let mut map = self.instances.lock().await;
            if let Some(pending) = self.pending_worktree_removal(&key.worktree_root) {
                return Ok(SpawnAttempt::RemovalPending(pending));
            }
            if let Some(existing) = map.get(key).cloned() {
                if !existing.is_exited().await {
                    let guard = existing.acquire_request_guard();
                    return Ok(SpawnAttempt::Ready(existing, guard));
                }
                map.remove(key);
                self.record_retired_metrics(&existing);
            }
        }

        self.check_circuit_breaker(key)?;

        let (caller, spawn) = {
            let mut in_flight = self.in_flight_spawns.lock().await;
            if let Some(pending) = self.pending_worktree_removal(&key.worktree_root) {
                return Ok(SpawnAttempt::RemovalPending(pending));
            }
            match in_flight.get(key).cloned() {
                Some(spawn) => (spawn.callers.upgrade(), spawn),
                None => {
                    let (caller, callers) = mpsc::channel(1);
                    let (settled, outcome) = watch::channel(None);
                    let spawn = Arc::new(InFlightSpawn {
                        callers: caller.downgrade(),
                        worktree_removed: watch::Sender::new(false),
                        outcome,
                    });
                    in_flight.insert(key.clone(), Arc::clone(&spawn));
                    let cancellation = SpawnCancellation {
                        worktree_removed: spawn.worktree_removed.subscribe(),
                        callers,
                    };
                    let manager = Arc::clone(self);
                    let key = key.clone();
                    let root = root.clone();
                    let owned = Arc::clone(&spawn);
                    let lifecycle = Arc::clone(&lifecycle);
                    tokio::spawn(async move {
                        let result = manager
                            .spawn_instance_with_budget(&key, &root, cancellation)
                            .await;
                        manager.forget_spawn(&key, &owned).await;
                        settled.send_replace(Some(result));
                        drop(lifecycle);
                    });
                    (Some(caller), spawn)
                }
            }
        };

        let mut outcome = spawn.outcome.clone();
        let settled = outcome
            .wait_for(Option::is_some)
            .await
            .ok()
            .and_then(|result| result.clone());
        if settled.is_none() {
            self.forget_spawn(key, &spawn).await;
        }
        if caller.is_none() {
            return Ok(SpawnAttempt::Retry);
        }
        let instance = settled.unwrap_or_else(|| {
            Err(LspError::new(
                StatusCode::BAD_GATEWAY,
                "lsp_spawn_aborted",
                "LSP spawn ended without a result",
            ))
        })?;
        let guard = instance.acquire_request_guard();
        Ok(SpawnAttempt::Ready(instance, guard))
    }

    async fn forget_spawn(&self, key: &InstanceKey, spawn: &Arc<InFlightSpawn>) {
        let mut in_flight = self.in_flight_spawns.lock().await;
        if in_flight
            .get(key)
            .is_some_and(|current| Arc::ptr_eq(current, spawn))
        {
            in_flight.remove(key);
        }
    }

    async fn spawn_instance_with_budget(
        &self,
        key: &InstanceKey,
        root: &CanonicalWorktreeRoot,
        mut cancellation: SpawnCancellation,
    ) -> Result<Arc<ManagedInstance>, LspError> {
        let _budget_guard = tokio::select! {
            biased;
            err = cancellation.cancelled() => return Err(err),
            guard = self.spawn_budget_lock.lock() => guard,
        };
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
                "Desk server is shutting down",
            ));
        }
        if let Some(existing) = self.instances.lock().await.get(key).cloned()
            && !existing.is_exited().await
        {
            return Ok(existing);
        }
        self.check_circuit_breaker(key)?;
        self.prepare_budget_for_new_instance().await?;

        let (binary, args) = self.resolve_launch_command(key.language)?;
        let (child, stdin, stdout) =
            LspChildProcess::spawn(&binary, &args, root, &self.data_dir, key.language.as_str())?;
        let pid = child.pid();
        let pgid = child.pgid();
        let cache_dir = child.cache_dir().to_path_buf();

        let handshake = tokio::select! {
            biased;
            err = cancellation.cancelled() => Err(err),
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
                return Err(err);
            }
        };

        let instance = Arc::new(ManagedInstance {
            key: key.clone(),
            connection,
            process: Mutex::new(Some(child)),
            pid,
            pgid,
            cache_dir,
            active_requests: Arc::new(AtomicUsize::new(0)),
            last_activity: std::sync::Mutex::new(Instant::now()),
            last_rss_bytes: AtomicU64::new(0),
        });

        if let Some(rss) = self.rss_sampler.sample_rss_bytes_async(pid, pgid).await {
            instance.last_rss_bytes.store(rss, Ordering::Relaxed);
        }

        let mut map = self.instances.lock().await;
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
                "Desk server shutting down during LSP spawn; child reaped",
            ));
        }
        if *cancellation.worktree_removed.borrow() {
            drop(map);
            instance.close_forcefully().await;
            return Err(worktree_removed_error());
        }

        self.total_spawns.fetch_add(1, Ordering::Relaxed);
        map.insert(key.clone(), Arc::clone(&instance));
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

    async fn prepare_budget_for_new_instance(&self) -> Result<(), LspError> {
        self.enforce_rss_limits().await;
        let samples = self.sample_all_rss_unlocked().await;
        let mut to_evict = Vec::new();
        let remaining_rss;
        let remaining_count;
        {
            let mut guard = self.instances.lock().await;
            for (k, inst) in guard.iter() {
                if let Some(&rss) = samples.get(k) {
                    inst.last_rss_bytes.store(rss, Ordering::Relaxed);
                }
            }
            let soft_limit = self
                .config
                .global_rss_limit_bytes
                .saturating_mul(u64::from(self.config.soft_eviction_ratio_pct))
                / 100;

            loop {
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

        if remaining_rss >= self.config.global_rss_limit_bytes {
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
                    if rss > self.config.per_instance_rss_limit_bytes
                        && let Some(removed) = guard.remove(&key)
                    {
                        self.record_oom_trip(&key);
                        hard_evicted.push(removed);
                    }
                }
            }

            let soft_limit = self
                .config
                .global_rss_limit_bytes
                .saturating_mul(u64::from(self.config.soft_eviction_ratio_pct))
                / 100;
            while sum_cached_rss_locked(&guard) > soft_limit {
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

            while sum_cached_rss_locked(&guard) > self.config.global_rss_limit_bytes {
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
                    self.record_oom_trip(&evict_key);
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

    fn record_oom_trip(&self, key: &InstanceKey) {
        let mut guard = self.oom_trips.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.entry(key.clone()).or_insert(0);
        *entry = entry.saturating_add(1);
    }

    fn check_circuit_breaker(&self, key: &InstanceKey) -> Result<(), LspError> {
        let trips = self
            .oom_trips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .copied()
            .unwrap_or(0);
        if trips >= self.config.circuit_breaker_threshold {
            return Err(LspError::new(
                StatusCode::SERVICE_UNAVAILABLE,
                "lsp_degraded_oom",
                "LSP instance repeatedly exceeded RSS limit and is degraded",
            )
            .with_fallback("Read/Grep/Glob"));
        }
        Ok(())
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

    fn resolve_launch_command(
        &self,
        language: LspLanguage,
    ) -> Result<(PathBuf, Vec<String>), LspError> {
        if let Some(spec) = self.config.binary_overrides.get(&language) {
            return Ok((spec.binary.clone(), spec.args.clone()));
        }
        if let Some(found) = self.installs.resolve_launch_binary(language) {
            if found.origin == BinaryOrigin::ManagedToolDir {
                verify_managed_binary_integrity(&found.path)?;
            }
            return Ok((found.path, language.default_args()));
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

fn sum_cached_rss_locked(guard: &BTreeMap<InstanceKey, Arc<ManagedInstance>>) -> u64 {
    let mut total = 0u64;
    for inst in guard.values() {
        total = total.saturating_add(inst.last_rss_bytes.load(Ordering::Relaxed));
    }
    total
}
