pub mod lookup;
pub mod registry;
pub mod verdict;
pub mod version;

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::write::now_iso;
use af_desk_db::{
    DbError, DeskDb, ProjectionReader, is_provider_disabled, read_disabled_providers,
    read_provider_cli_auto_update_enabled, read_settings_json,
};
use af_protocol::host_mode::HostMode;
pub use af_protocol::provider_cli_update::{
    ProviderCliAutoUpdateStatus, ProviderCliPostUpdateCheck, ProviderCliPostUpdateCheckStatus,
    ProviderCliUpdateCheckStatus, ProviderCliUpdateDeferReason, ProviderCliUpdateFailureClass,
    ProviderCliUpdateOutcome as UpdateOutcome, ProviderCliUpdateOutcomeDetail,
    ProviderCliUpdateRecord as LastUpdateRecord, ProviderCliUpdateState,
    ProviderCliUpdateStatus as ProviderUpdateStatusResponse, ProviderCliUpdateSummaryDisplayState,
    ProviderCliUpdateSummaryItem, ProviderCliUpdateTrigger,
};
use af_redact::redact_sensitive_text_untruncated;
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::af_exec::invoke_af_with_options;
use crate::af_exec::{
    AfCallKind, AfInvokeError, AfInvokeOptions, default_xdg_af_state_root_if_locked_from,
    invoke_af_with_env, resolve_af_executable_with_default_xdg, resolve_af_executable_with_env,
};
use crate::cli_turn_types::pgid_reap_grace_duration;
use crate::http_primitives::run_db;
pub use crate::provider_update::lookup::{
    DEFAULT_LOOKUP_FAILURE_BACKOFF_BASE_MS, DEFAULT_LOOKUP_FAILURE_BACKOFF_MAX_MS,
    DEFAULT_LOOKUP_SUCCESS_TTL_MS, LatestVersionSnapshot, LookupCacheConfig, LookupCacheKey,
    LookupClock, ManualLookupClock, OfficialLookupCache, RemoteReleaseMetadata, SystemLookupClock,
    TestRegistryOverride, fetch_official_release_metadata, resolve_snapshot_from_remote,
};
pub use crate::provider_update::registry::{
    AGY_INSTALL_METHODS, CLAUDE_INSTALL_METHODS, CODEX_INSTALL_METHODS, CliUpdateDescriptor,
    CliUpdateRegistry, GROK_INSTALL_METHODS, InstalledCliTarget, detect_install_method,
    inspect_installed_cli_target, is_same_install_target, resolve_install_policy,
};
pub use crate::provider_update::verdict::{
    UpdateVerdict, UpdateVerdictInput, evaluate_update_verdict, verdict_for_estop,
    verdict_for_server_restarted, verdict_for_spawn_failed, verdict_for_timeout,
};
pub use crate::provider_update::version::{
    ParsedCliVersion, compare_cli_versions, is_version_compatible, normalize_cli_version,
    parse_cli_version_from_output, parse_strict_cli_version,
};
use crate::provider_update_auto::{
    AutoUpdateCandidateSnapshot, AutoUpdatePersistedState, FinishAutoUpdateTransition,
    ProviderAutoUpdateContext, ProviderUpdateAuditEntry, UnifiedUpdateDecision,
    UnifiedUpdateDecisionInput, VerificationPhase, VerificationSnapshotInput, VersionOrder,
    append_audit_entry, apply_consent_re_enabled, apply_consent_revoked,
    apply_server_restart_recovery, apply_update_finished, build_auto_update_status,
    capture_verification_snapshot, compare_stable_versions, compare_verification_snapshots,
    decide_provider_update_v2, inspect_provider_busy_state, mark_auto_attempt_starting,
    parse_rfc3339_epoch_secs, reconcile_target_version, sha256_path_hash,
    unified_decision_rejection_response,
};
#[cfg(any(test, feature = "test-support"))]
use crate::provider_update_auto::{
    AutoUpdateCandidateSource, AutoUpdateClock, PostUpdateProbeHook,
};
use crate::providers::drivers::{
    ProcessGroupGuard, apply_isolated_env_clear, isolated_bin_dir_from_env,
    reap_child_process_group,
};
use crate::providers::{CliUpdateSpec, SupportedProvider};
use crate::publish_credential::{PublishCredentialHandle, strip_publish_credential_env};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::setup_status::{SetupProbeEnv, SetupStatusCache, parse_version, run_cli_command};

pub const PROVIDER_UPDATES_FILE_NAME: &str = "provider-updates.json";
pub const DEFAULT_UPDATE_TIMEOUT: Duration = Duration::from_secs(600);
pub const MAX_DETAIL_BYTES: usize = 4096;
const MAX_RAW_TAIL_BYTES: usize = 16 * 1024;
const PIPE_CHUNK_BYTES: usize = 4096;
const STOP_WAIT_EXTRA_GRACE: Duration = Duration::from_secs(2);
const LOCAL_LOOKUP_HOST_ID: &str = "local";

pub const PROVIDER_UPDATE_IN_PROGRESS_CODE: &str = "provider_update_in_progress";
pub const PROVIDER_UPDATE_IN_PROGRESS_MESSAGE: &str = "Provider CLI update is in progress.";

static TMP_FILE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfActiveRunsState {
    Count(usize),
    Unknown,
}

impl AfActiveRunsState {
    pub const fn is_blocking(self) -> bool {
        match self {
            Self::Count(0) => false,
            Self::Count(_) | Self::Unknown => true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderUpdateDecisionInput {
    pub spec: CliUpdateSpec,
    pub requested_by_human: bool,
    pub host_mode: HostMode,
    pub estop_active: bool,
    pub provider_disabled: bool,
    pub installed: bool,
    pub install_method_supported: bool,
    pub install_update_argv: &'static [&'static str],
    pub update_in_progress: bool,
    pub af_active_runs: AfActiveRunsState,
    pub running_provider_turns: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProviderUpdateDecision {
    SkipNotRequested,
    SkipBootHold,
    SkipEstopActive,
    SkipProviderDisabled,
    SkipNotInstalled,
    SkipUnsupportedInstallMethod,
    DeferUpdateInProgress,
    DeferAfRunActive,
    DeferProviderTurnRunning,
    Run { argv: &'static [&'static str] },
}

pub fn decide_provider_update(input: &ProviderUpdateDecisionInput) -> ProviderUpdateDecision {
    if !input.requested_by_human {
        return ProviderUpdateDecision::SkipNotRequested;
    }
    if input.host_mode != HostMode::Normal {
        return ProviderUpdateDecision::SkipBootHold;
    }
    if input.estop_active {
        return ProviderUpdateDecision::SkipEstopActive;
    }
    if input.provider_disabled {
        return ProviderUpdateDecision::SkipProviderDisabled;
    }
    if !input.installed {
        return ProviderUpdateDecision::SkipNotInstalled;
    }
    let effective_argv = if !input.install_update_argv.is_empty() {
        input.install_update_argv
    } else {
        input.spec.update_argv
    };
    if !input.spec.managed_local_cli || !input.install_method_supported || effective_argv.is_empty()
    {
        return ProviderUpdateDecision::SkipUnsupportedInstallMethod;
    }
    if input.update_in_progress {
        return ProviderUpdateDecision::DeferUpdateInProgress;
    }
    if input.af_active_runs.is_blocking() {
        return ProviderUpdateDecision::DeferAfRunActive;
    }
    if input.running_provider_turns > 0 {
        return ProviderUpdateDecision::DeferProviderTurnRunning;
    }
    ProviderUpdateDecision::Run {
        argv: effective_argv,
    }
}

pub fn decision_rejection_response(
    decision: ProviderUpdateDecision,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    match decision {
        ProviderUpdateDecision::SkipNotRequested | ProviderUpdateDecision::Run { .. } => None,
        ProviderUpdateDecision::SkipBootHold => Some(json_error_opts(
            StatusCode::CONFLICT,
            "host_boot_hold",
            "Host is in boot-hold mode; resume the host before starting new work.",
            csp_host,
            skip_csp,
        )),
        ProviderUpdateDecision::SkipEstopActive => Some(json_error_opts(
            StatusCode::FORBIDDEN,
            "estop_active",
            "Nara emergency stop is active.",
            csp_host,
            skip_csp,
        )),
        ProviderUpdateDecision::SkipProviderDisabled => Some(json_error_opts(
            StatusCode::CONFLICT,
            "provider_disabled",
            "Provider is disabled in settings.",
            csp_host,
            skip_csp,
        )),
        ProviderUpdateDecision::SkipNotInstalled => Some(json_error_opts(
            StatusCode::CONFLICT,
            "provider_not_installed",
            "Provider CLI is not installed or is broken.",
            csp_host,
            skip_csp,
        )),
        ProviderUpdateDecision::SkipUnsupportedInstallMethod => Some(json_error_opts(
            StatusCode::CONFLICT,
            "provider_update_unsupported",
            "Provider CLI install method does not support in-place self-update.",
            csp_host,
            skip_csp,
        )),
        ProviderUpdateDecision::DeferUpdateInProgress => {
            Some(provider_update_in_progress_response(csp_host, skip_csp))
        }
        ProviderUpdateDecision::DeferAfRunActive => Some(json_response_opts(
            StatusCode::CONFLICT,
            &json!({
                "error": {
                    "code": "provider_update_deferred",
                    "message": "Provider CLI update deferred while an af run is active or projection state is unknown.",
                    "deferReason": "af_run_active",
                }
            }),
            csp_host,
            skip_csp,
        )),
        ProviderUpdateDecision::DeferProviderTurnRunning => Some(json_response_opts(
            StatusCode::CONFLICT,
            &json!({
                "error": {
                    "code": "provider_update_deferred",
                    "message": "Provider CLI update deferred while a turn is running for this provider.",
                    "deferReason": "provider_turn_running",
                }
            }),
            csp_host,
            skip_csp,
        )),
    }
}

pub fn provider_update_in_progress_response(
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::CONFLICT,
        PROVIDER_UPDATE_IN_PROGRESS_CODE,
        PROVIDER_UPDATE_IN_PROGRESS_MESSAGE,
        csp_host,
        skip_csp,
    )
}

pub fn provider_update_in_progress_db_error() -> DbError {
    DbError::Conflict {
        code: PROVIDER_UPDATE_IN_PROGRESS_CODE,
        message: PROVIDER_UPDATE_IN_PROGRESS_MESSAGE.to_string(),
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveUpdateRecord {
    pub started_at: String,
    pub before_version: Option<String>,
    #[serde(default)]
    pub trigger: Option<ProviderCliUpdateTrigger>,
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub executable_path: Option<String>,
}

fn default_reinstall_roots() -> Option<Vec<String>> {
    Some(Vec::new())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUpdatePersistedEntry {
    #[serde(default)]
    pub active_update: Option<ActiveUpdateRecord>,
    #[serde(default)]
    pub last_update: Option<LastUpdateRecord>,
    #[serde(default = "default_reinstall_roots")]
    pub af_reinstall_roots: Option<Vec<String>>,
    #[serde(default)]
    pub completed_reinstall_roots: Vec<String>,
    #[serde(default)]
    pub auto_update_state: Option<AutoUpdatePersistedState>,
    #[serde(default)]
    pub post_update_check: Option<ProviderCliPostUpdateCheck>,
    #[serde(default)]
    pub audit_log: Vec<ProviderUpdateAuditEntry>,
}

impl Default for ProviderUpdatePersistedEntry {
    fn default() -> Self {
        Self {
            active_update: None,
            last_update: None,
            af_reinstall_roots: Some(Vec::new()),
            completed_reinstall_roots: Vec::new(),
            auto_update_state: None,
            post_update_check: None,
            audit_log: Vec::new(),
        }
    }
}

impl ProviderUpdatePersistedEntry {
    pub fn af_reinstall_needed(&self) -> bool {
        match &self.af_reinstall_roots {
            None => true,
            Some(roots) => !roots.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUpdatesStore {
    #[serde(default)]
    pub providers: BTreeMap<String, ProviderUpdatePersistedEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StopReason {
    Estop,
    Shutdown,
}

struct ActiveUpdateSlot {
    stop_tx: Option<oneshot::Sender<StopReason>>,
    done_rx: Option<oneshot::Receiver<()>>,
}

struct ActiveUpdateSlotGuard {
    manager: Arc<ProviderUpdateManager>,
    provider: SupportedProvider,
    executable_key: Option<PathBuf>,
    done_tx: Option<oneshot::Sender<()>>,
    armed: bool,
}

impl ActiveUpdateSlotGuard {
    pub fn new(
        manager: Arc<ProviderUpdateManager>,
        provider: SupportedProvider,
        executable_key: Option<PathBuf>,
        done_tx: oneshot::Sender<()>,
    ) -> Self {
        Self {
            manager,
            provider,
            executable_key,
            done_tx: Some(done_tx),
            armed: true,
        }
    }

    fn release(mut self) {
        self.clear_now();
    }

    fn clear_now(&mut self) {
        if self.armed {
            self.armed = false;
            self.manager
                .clear_active_slot(self.provider, self.executable_key.as_deref());
            if let Some(tx) = self.done_tx.take() {
                let _ = tx.send(());
            }
        }
    }
}

impl Drop for ActiveUpdateSlotGuard {
    fn drop(&mut self) {
        self.clear_now();
    }
}

#[derive(Default)]
struct RuntimeState {
    active_updates: [Option<ActiveUpdateSlot>; SupportedProvider::ALL.len()],
    active_executables: HashSet<PathBuf>,
    running_turns: [usize; SupportedProvider::ALL.len()],
    in_progress_auth_flows: [usize; SupportedProvider::ALL.len()],
    auth_flow_leases: [BTreeMap<String, u64>; SupportedProvider::ALL.len()],
}

pub struct ProviderAuthFlowGuard {
    manager: Arc<ProviderUpdateManager>,
    provider: SupportedProvider,
}

impl Drop for ProviderAuthFlowGuard {
    fn drop(&mut self) {
        let mut guard = self
            .manager
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idx = self.provider.ordinal();
        guard.in_progress_auth_flows[idx] = guard.in_progress_auth_flows[idx].saturating_sub(1);
    }
}

pub struct ProviderTurnGuard {
    manager: Arc<ProviderUpdateManager>,
    provider: SupportedProvider,
}

impl Drop for ProviderTurnGuard {
    fn drop(&mut self) {
        let mut guard = self
            .manager
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idx = self.provider.ordinal();
        guard.running_turns[idx] = guard.running_turns[idx].saturating_sub(1);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProviderUpdateInProgress;

pub struct StartUpdateRequest<'a> {
    pub provider: SupportedProvider,
    pub db: &'a Arc<DeskDb>,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub setup_cache: &'a Arc<SetupStatusCache>,
    pub publish_credential: Option<Arc<PublishCredentialHandle>>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CachedProviderCliSummary {
    current_version: Option<String>,
    latest_version: Option<String>,
    check_status: ProviderCliUpdateCheckStatus,
    checked_at: Option<String>,
}

pub struct ProviderUpdateManager {
    runtime: Mutex<RuntimeState>,
    store_lock: Mutex<()>,
    timeout_override: Mutex<Option<Duration>>,
    auto_ctx: ProviderAutoUpdateContext,
    lookup_cache: Arc<OfficialLookupCache>,
    registry_override: Mutex<Option<TestRegistryOverride>>,
    #[cfg(any(test, feature = "test-support"))]
    test_allow_cli_check: std::sync::atomic::AtomicBool,
    cached_summaries: Mutex<BTreeMap<String, CachedProviderCliSummary>>,
}

impl Default for ProviderUpdateManager {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AutoUpdateTickOutcome {
    Started {
        target_version: String,
    },
    Deferred {
        reason: String,
        next_eligible_at: Option<String>,
    },
    Skipped {
        reason: String,
    },
}

pub struct AutoUpdateTickRequest<'a> {
    pub provider: SupportedProvider,
    pub db: &'a Arc<DeskDb>,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub host_mode_handle: Option<crate::routes_wave0::HostModeHandle>,
    pub setup_cache: &'a Arc<SetupStatusCache>,
    pub publish_credential: Option<Arc<PublishCredentialHandle>>,
}

fn candidate_from_lookup_snapshot(
    opt_in_auto_update_supported: bool,
    snapshot: &LatestVersionSnapshot,
) -> AutoUpdateCandidateSnapshot {
    AutoUpdateCandidateSnapshot {
        latest_version: snapshot.latest_version.clone(),
        is_stable: snapshot.is_stable,
        compatible: snapshot.compatible,
        published_at: snapshot.latest_published_at.clone(),
        checked_at: snapshot.checked_at.clone(),
        check_status: snapshot.check_status,
        install_method: snapshot.install_method.clone(),
        install_method_supported: snapshot.install_method_supported,
        opt_in_auto_update_supported,
    }
}

impl ProviderUpdateManager {
    pub fn new() -> Self {
        Self {
            runtime: Mutex::new(RuntimeState::default()),
            store_lock: Mutex::new(()),
            timeout_override: Mutex::new(None),
            auto_ctx: ProviderAutoUpdateContext::default(),
            lookup_cache: Arc::new(OfficialLookupCache::new()),
            registry_override: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            test_allow_cli_check: std::sync::atomic::AtomicBool::new(false),
            cached_summaries: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn cached_cli_update_summary(&self) -> Vec<ProviderCliUpdateSummaryItem> {
        let summaries = self
            .cached_summaries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut items = Vec::new();
        for provider in SupportedProvider::ALL {
            let id = provider.id().to_string();
            let updating = self.is_provider_updating(provider);
            match summaries.get(&id) {
                Some(cached) => {
                    let display_state = if updating {
                        ProviderCliUpdateSummaryDisplayState::Updating
                    } else if cached.check_status
                        == ProviderCliUpdateCheckStatus::UnsupportedInstallMethod
                    {
                        ProviderCliUpdateSummaryDisplayState::UnsupportedInstallMethod
                    } else if cached.current_version.is_none() || cached.latest_version.is_none() {
                        ProviderCliUpdateSummaryDisplayState::Unavailable
                    } else {
                        match cached.check_status {
                            ProviderCliUpdateCheckStatus::UpToDate => {
                                ProviderCliUpdateSummaryDisplayState::UpToDate
                            }
                            ProviderCliUpdateCheckStatus::UpdateAvailable => {
                                ProviderCliUpdateSummaryDisplayState::UpdateAvailable
                            }
                            ProviderCliUpdateCheckStatus::Unavailable
                            | ProviderCliUpdateCheckStatus::Unknown => {
                                ProviderCliUpdateSummaryDisplayState::Unavailable
                            }
                            ProviderCliUpdateCheckStatus::UnsupportedInstallMethod => {
                                ProviderCliUpdateSummaryDisplayState::UnsupportedInstallMethod
                            }
                        }
                    };
                    items.push(ProviderCliUpdateSummaryItem {
                        provider: id,
                        current_version: cached.current_version.clone(),
                        latest_version: cached.latest_version.clone(),
                        display_state,
                        checked_at: cached.checked_at.clone(),
                    });
                }
                None if updating => {
                    items.push(ProviderCliUpdateSummaryItem {
                        provider: id,
                        current_version: None,
                        latest_version: None,
                        display_state: ProviderCliUpdateSummaryDisplayState::Updating,
                        checked_at: None,
                    });
                }
                None => {}
            }
        }
        items
    }

    pub fn observe_setup_status(&self, status: &crate::setup_status::SetupStatus) {
        let mut guard = self
            .cached_summaries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        for check in &status.checks {
            let Ok(provider) = SupportedProvider::from_id(&check.id) else {
                continue;
            };
            let key = provider.id().to_string();
            if !check.installed {
                guard.remove(&key);
                continue;
            }
            if let Some(existing) = guard.get_mut(&key) {
                if existing.current_version != check.version {
                    existing.current_version = check.version.clone();
                    existing.latest_version = None;
                    existing.check_status = ProviderCliUpdateCheckStatus::Unavailable;
                    existing.checked_at = None;
                }
            } else {
                guard.insert(
                    key,
                    CachedProviderCliSummary {
                        current_version: check.version.clone(),
                        latest_version: None,
                        check_status: ProviderCliUpdateCheckStatus::Unavailable,
                        checked_at: None,
                    },
                );
            }
        }
    }

    fn record_cached_summary(&self, snapshot: &LatestVersionSnapshot) {
        let mut guard = self
            .cached_summaries
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !snapshot.installed {
            guard.remove(&snapshot.provider_id);
            return;
        }
        guard.insert(
            snapshot.provider_id.clone(),
            CachedProviderCliSummary {
                current_version: snapshot.current_version.clone(),
                latest_version: snapshot.latest_version.clone(),
                check_status: snapshot.check_status,
                checked_at: snapshot.checked_at.clone(),
            },
        );
    }

    pub fn cli_auto_update_capability_state(&self) -> crate::capability::State {
        self.auto_ctx.capability_state()
    }

    pub fn is_cli_auto_update_capability_available(&self) -> bool {
        self.auto_ctx.capability_state() == crate::capability::State::Available
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_auto_update_clock(&self, clock: Arc<dyn AutoUpdateClock>) {
        self.auto_ctx.set_clock(clock);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_auto_update_candidate_source(&self, source: Arc<dyn AutoUpdateCandidateSource>) {
        self.auto_ctx.set_candidate_source(source);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_opt_in_auto_update_override_for_test(
        &self,
        provider: SupportedProvider,
        supported: Option<bool>,
    ) {
        self.auto_ctx
            .set_opt_in_auto_update_override(provider, supported);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_post_update_probe_hook(&self, hook: Arc<dyn PostUpdateProbeHook>) {
        self.auto_ctx.set_probe_hook(hook);
    }

    pub fn begin_auth_flow(self: &Arc<Self>, provider: SupportedProvider) -> ProviderAuthFlowGuard {
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idx = provider.ordinal();
        guard.in_progress_auth_flows[idx] = guard.in_progress_auth_flows[idx].saturating_add(1);
        ProviderAuthFlowGuard {
            manager: Arc::clone(self),
            provider,
        }
    }

    pub fn mark_auth_flow_window(
        &self,
        provider: SupportedProvider,
        scope_key: &str,
        ttl_secs: u64,
    ) {
        let now_mono = self.auto_ctx.clock().now_monotonic_secs();
        let deadline = now_mono.saturating_add(ttl_secs);
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let leases = &mut guard.auth_flow_leases[provider.ordinal()];
        leases.retain(|_, exp| *exp > now_mono);
        leases
            .entry(scope_key.to_string())
            .and_modify(|existing| *existing = (*existing).max(deadline))
            .or_insert(deadline);
    }

    pub fn clear_auth_flow_window(&self, provider: SupportedProvider, scope_key: &str) {
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.auth_flow_leases[provider.ordinal()].remove(scope_key);
    }

    pub fn active_auth_flow_count(&self, provider: SupportedProvider) -> usize {
        let now_mono = self.auto_ctx.clock().now_monotonic_secs();
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idx = provider.ordinal();
        guard.auth_flow_leases[idx].retain(|_, exp| *exp > now_mono);
        guard.in_progress_auth_flows[idx].saturating_add(guard.auth_flow_leases[idx].len())
    }

    fn ensure_epoch_seeded(&self, data_dir: &Path, provider: SupportedProvider) -> u64 {
        let persisted_gen = self
            .read_entry(data_dir, provider)
            .auto_update_state
            .map(|s| s.last_verified_generation)
            .unwrap_or(0);
        if persisted_gen > 0 {
            self.auto_ctx
                .ensure_verification_epoch_at_least(provider, persisted_gen.saturating_add(1))
        } else {
            self.auto_ctx.current_verification_epoch(provider)
        }
    }

    pub fn begin_verification_probe_epoch(&self, provider: SupportedProvider) -> u64 {
        self.auto_ctx.current_verification_epoch(provider)
    }

    pub fn is_verification_epoch_current(
        &self,
        provider: SupportedProvider,
        captured_epoch: u64,
    ) -> bool {
        self.auto_ctx
            .is_verification_epoch_current(provider, captured_epoch)
    }

    pub fn commit_post_update_check_if_current(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        captured_epoch: u64,
        check: ProviderCliPostUpdateCheck,
    ) -> bool {
        if !self
            .auto_ctx
            .is_verification_epoch_current(provider, captured_epoch)
        {
            return false;
        }
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self
            .auto_ctx
            .is_verification_epoch_current(provider, captured_epoch)
        {
            return false;
        }
        let mut store = read_store_unlocked(data_dir);
        let entry = store
            .providers
            .entry(provider.id().to_string())
            .or_default();
        let persisted_gen = entry
            .auto_update_state
            .as_ref()
            .map(|s| s.last_verified_generation)
            .unwrap_or(0);
        if captured_epoch < persisted_gen {
            return false;
        }
        entry.post_update_check = Some(check);
        entry
            .auto_update_state
            .get_or_insert_with(AutoUpdatePersistedState::default)
            .last_verified_generation = captured_epoch;
        let _ = write_store_unlocked(data_dir, &store);
        true
    }

    pub fn sync_auto_update_consent_from_settings(
        &self,
        data_dir: &Path,
        settings: &Value,
        actor_kind: &str,
    ) {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let mut changed = false;
        let now = now_iso();
        for provider in SupportedProvider::ALL {
            let is_enabled = read_provider_cli_auto_update_enabled(settings, provider.id());
            if !is_enabled && !store.providers.contains_key(provider.id()) {
                continue;
            }
            let entry = store
                .providers
                .entry(provider.id().to_string())
                .or_default();
            let state = entry
                .auto_update_state
                .get_or_insert_with(AutoUpdatePersistedState::default);
            let was_enabled = state.last_seen_consent_enabled.unwrap_or(false);
            if state.last_seen_consent_enabled == Some(is_enabled) {
                continue;
            }
            state.last_seen_consent_enabled = Some(is_enabled);
            if was_enabled != is_enabled {
                let (outcome, reason_code) = if !is_enabled {
                    apply_consent_revoked(state);
                    ("consent_revoked", Some("consent_disabled".to_string()))
                } else {
                    apply_consent_re_enabled(state);
                    ("consent_enabled", Some("consent_enabled".to_string()))
                };
                let target_version = state.target_version.clone();
                append_audit_entry(
                    &mut entry.audit_log,
                    ProviderUpdateAuditEntry {
                        audit_id: uuid::Uuid::new_v4().to_string(),
                        at: now.clone(),
                        actor_kind: actor_kind.to_string(),
                        provider: provider.id().to_string(),
                        executable_path_hash: None,
                        trigger: ProviderCliUpdateTrigger::Auto,
                        target_version,
                        before_version: None,
                        after_version: None,
                        outcome: outcome.to_string(),
                        outcome_detail: None,
                        reason_code,
                    },
                );
            }
            changed = true;
        }
        if changed {
            let _ = write_store_unlocked(data_dir, &store);
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn read_persisted_entry_for_test(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
    ) -> ProviderUpdatePersistedEntry {
        self.read_entry(data_dir, provider)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_timeout_override(&self, timeout: Option<Duration>) {
        *self
            .timeout_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = timeout;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_registry_override_for_test(&self, ov: Option<TestRegistryOverride>) {
        *self
            .registry_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = ov;
        self.lookup_cache.clear();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_lookup_cache_config_for_test(&self, config: LookupCacheConfig) {
        self.lookup_cache.set_config(config);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_lookup_clock_for_test(&self, clock: Arc<dyn LookupClock>) {
        self.lookup_cache.set_clock(clock);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_allow_cli_check_for_test(&self, allow: bool) {
        self.test_allow_cli_check
            .store(allow, std::sync::atomic::Ordering::SeqCst);
    }

    #[cfg(any(test, feature = "test-support"))]
    fn allow_cli_check_for_test(&self) -> bool {
        self.test_allow_cli_check
            .load(std::sync::atomic::Ordering::SeqCst)
    }

    #[cfg(not(any(test, feature = "test-support")))]
    fn allow_cli_check_for_test(&self) -> bool {
        false
    }

    fn current_registry_override(&self) -> Option<TestRegistryOverride> {
        self.registry_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
    }

    fn effective_timeout(&self) -> Duration {
        self.timeout_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .unwrap_or(DEFAULT_UPDATE_TIMEOUT)
    }

    pub fn is_provider_updating(&self, provider: SupportedProvider) -> bool {
        let guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.active_updates[provider.ordinal()].is_some()
    }

    pub fn is_provider_id_updating(&self, raw_provider: &str) -> bool {
        SupportedProvider::from_id(raw_provider)
            .is_ok_and(|provider| self.is_provider_updating(provider))
    }

    pub fn try_acquire_turn_guard(
        self: &Arc<Self>,
        provider: SupportedProvider,
    ) -> Result<ProviderTurnGuard, ProviderUpdateInProgress> {
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let idx = provider.ordinal();
        if guard.active_updates[idx].is_some() {
            return Err(ProviderUpdateInProgress);
        }
        guard.running_turns[idx] = guard.running_turns[idx].saturating_add(1);
        Ok(ProviderTurnGuard {
            manager: Arc::clone(self),
            provider,
        })
    }

    pub fn try_acquire_turn_guard_for_id(
        self: &Arc<Self>,
        raw_provider: &str,
    ) -> Result<Option<ProviderTurnGuard>, ProviderUpdateInProgress> {
        let Ok(provider) = SupportedProvider::from_id(raw_provider) else {
            return Ok(None);
        };
        self.try_acquire_turn_guard(provider).map(Some)
    }

    pub fn recover_stale_active_updates(&self, data_dir: &Path) {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let mut changed = false;
        let now = now_iso();
        let verdict = verdict_for_server_restarted();
        for (provider_id, entry) in store.providers.iter_mut() {
            if let Ok(provider) = SupportedProvider::from_id(provider_id)
                && let Some(auto_state) = entry.auto_update_state.as_ref()
                && auto_state.last_verified_generation > 0
            {
                self.auto_ctx.ensure_verification_epoch_at_least(
                    provider,
                    auto_state.last_verified_generation.saturating_add(1),
                );
            }
            if let Some(active) = entry.active_update.take() {
                let trigger = active.trigger.unwrap_or(ProviderCliUpdateTrigger::Manual);
                let target_version = active.target_version.clone();
                let exec_hash = active
                    .executable_path
                    .as_deref()
                    .map(|p| sha256_path_hash(Path::new(p)));
                entry.last_update = Some(LastUpdateRecord {
                    started_at: active.started_at,
                    finished_at: now.clone(),
                    trigger: active.trigger.or(Some(trigger)),
                    target_version: target_version.clone(),
                    outcome: verdict.outcome,
                    outcome_detail: Some(verdict.outcome_detail),
                    failure_class: verdict.failure_class,
                    before_version: active.before_version.clone(),
                    after_version: None,
                    exit_code: None,
                    detail: "server_restarted".to_string(),
                });
                let auto_state = entry
                    .auto_update_state
                    .get_or_insert_with(AutoUpdatePersistedState::default);
                apply_server_restart_recovery(auto_state, target_version.as_deref());
                append_audit_entry(
                    &mut entry.audit_log,
                    ProviderUpdateAuditEntry {
                        audit_id: uuid::Uuid::new_v4().to_string(),
                        at: now.clone(),
                        actor_kind: "system".to_string(),
                        provider: provider_id.clone(),
                        executable_path_hash: exec_hash,
                        trigger,
                        target_version,
                        before_version: active.before_version,
                        after_version: None,
                        outcome: "failed".to_string(),
                        outcome_detail: Some("server_restarted".to_string()),
                        reason_code: Some("server_restarted".to_string()),
                    },
                );
                changed = true;
            }
        }
        if changed {
            let _ = write_store_unlocked(data_dir, &store);
        }
    }

    pub fn record_af_install_success(&self, data_dir: &Path, root: &str) {
        let canon = canonicalize_root_path(root);
        if canon.is_empty() {
            return;
        }
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let mut changed = false;
        for entry in store.providers.values_mut() {
            let needs_update = match &entry.af_reinstall_roots {
                None => true,
                Some(roots) => !roots.is_empty(),
            };
            if !needs_update {
                continue;
            }
            if !entry
                .completed_reinstall_roots
                .iter()
                .any(|existing| canonicalize_root_path(existing) == canon)
            {
                entry.completed_reinstall_roots.push(canon.clone());
                changed = true;
            }
            if let Some(roots) = entry.af_reinstall_roots.as_mut() {
                let before_len = roots.len();
                roots.retain(|item| canonicalize_root_path(item) != canon);
                if roots.len() != before_len {
                    changed = true;
                }
            }
        }
        if changed {
            let _ = write_store_unlocked(data_dir, &store);
        }
    }

    pub async fn terminate_all_active_updates_for_estop(&self) {
        self.stop_all_active_updates(StopReason::Estop).await;
    }

    pub async fn shutdown(&self) {
        self.stop_all_active_updates(StopReason::Shutdown).await;
    }

    async fn stop_all_active_updates(&self, reason: StopReason) {
        let mut waiters = Vec::new();
        {
            let mut guard = self
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            for slot in guard.active_updates.iter_mut().flatten() {
                if let Some(tx) = slot.stop_tx.take() {
                    let _ = tx.send(reason);
                }
                if let Some(rx) = slot.done_rx.take() {
                    waiters.push(rx);
                }
            }
        }
        if waiters.is_empty() {
            return;
        }
        let budget = pgid_reap_grace_duration().saturating_add(STOP_WAIT_EXTRA_GRACE);
        let deadline = tokio::time::Instant::now() + budget;
        for rx in waiters {
            let _ = tokio::time::timeout_at(deadline, rx).await;
        }
    }

    pub async fn lookup_latest_version_for_descriptor(
        &self,
        descriptor: &CliUpdateDescriptor,
        probe_env: &SetupProbeEnv,
        allow_remote_fetch: bool,
    ) -> LatestVersionSnapshot {
        if !descriptor.spec.managed_local_cli {
            return LatestVersionSnapshot {
                provider_id: descriptor.id.clone(),
                installed: false,
                executable_path: None,
                install_method: None,
                install_method_supported: false,
                current_version: None,
                latest_version: None,
                is_stable: false,
                compatible: false,
                new_version_available: None,
                latest_published_at: None,
                checked_at: None,
                check_status: ProviderCliUpdateCheckStatus::UnsupportedInstallMethod,
                source_error: Some("not_a_managed_local_cli".to_string()),
            };
        }

        let Some(target) =
            inspect_installed_cli_target(&descriptor.binary_name, &descriptor.spec, probe_env)
        else {
            let snapshot = LatestVersionSnapshot {
                provider_id: descriptor.id.clone(),
                installed: false,
                executable_path: None,
                install_method: None,
                install_method_supported: false,
                current_version: None,
                latest_version: None,
                is_stable: false,
                compatible: false,
                new_version_available: None,
                latest_published_at: None,
                checked_at: None,
                check_status: ProviderCliUpdateCheckStatus::Unavailable,
                source_error: Some("not_installed".to_string()),
            };
            if allow_remote_fetch {
                self.record_cached_summary(&snapshot);
            }
            return snapshot;
        };

        let current_version = probe_current_version(&target.raw_path, probe_env).await;
        let key = LookupCacheKey {
            host_id: LOCAL_LOOKUP_HOST_ID.to_string(),
            executable_path: target.canonical_path_str.clone(),
            channel: target.channel.to_string(),
        };

        let remote = if allow_remote_fetch {
            let provider_id = descriptor.id.clone();
            let target_clone = target.clone();
            let probe_clone = probe_env.clone();
            let override_cfg = self.current_registry_override();
            let allow_cli_check = self.allow_cli_check_for_test();
            let cache_ref = Arc::clone(&self.lookup_cache);
            let meta = cache_ref
                .get_or_fetch(key, || {
                    let pid = provider_id.clone();
                    let tgt = target_clone.clone();
                    let penv = probe_clone.clone();
                    let ov = override_cfg.clone();
                    let clk = Arc::clone(&cache_ref);
                    async move {
                        let clock_impl = ClockAdapter(clk);
                        fetch_official_release_metadata(
                            &pid,
                            &tgt,
                            &penv,
                            ov.as_ref(),
                            allow_cli_check,
                            &clock_impl,
                        )
                        .await
                    }
                })
                .await;
            Some(meta)
        } else {
            self.lookup_cache.get_cached_only(&key)
        };

        let snapshot =
            resolve_snapshot_from_remote(&descriptor.id, &target, current_version, remote);
        if allow_remote_fetch {
            self.record_cached_summary(&snapshot);
        }
        snapshot
    }

    pub async fn get_status(
        &self,
        provider: SupportedProvider,
        data_dir: &Path,
        setup_cache: &SetupStatusCache,
        publish_credential: Option<&PublishCredentialHandle>,
    ) -> ProviderUpdateStatusResponse {
        self.get_status_inner(
            provider,
            None,
            HostMode::Normal,
            data_dir,
            setup_cache,
            publish_credential,
        )
        .await
    }

    pub async fn get_status_with_context(
        &self,
        provider: SupportedProvider,
        db: &Arc<DeskDb>,
        host_mode: HostMode,
        data_dir: &Path,
        setup_cache: &SetupStatusCache,
        publish_credential: Option<&PublishCredentialHandle>,
    ) -> ProviderUpdateStatusResponse {
        self.get_status_inner(
            provider,
            Some(db),
            host_mode,
            data_dir,
            setup_cache,
            publish_credential,
        )
        .await
    }

    async fn get_status_inner(
        &self,
        provider: SupportedProvider,
        db: Option<&Arc<DeskDb>>,
        host_mode: HostMode,
        data_dir: &Path,
        setup_cache: &SetupStatusCache,
        publish_credential: Option<&PublishCredentialHandle>,
    ) -> ProviderUpdateStatusResponse {
        let probe_env = setup_cache.probe_env(data_dir);
        let was_updating_before = self.is_provider_updating(provider);
        let desc = provider.descriptor();
        let descriptor = CliUpdateDescriptor {
            id: desc.id.to_string(),
            binary_name: desc.binary_name.to_string(),
            spec: desc.cli_update,
        };
        let snapshot = self
            .lookup_latest_version_for_descriptor(&descriptor, &probe_env, true)
            .await;
        let canonical_exec = snapshot.executable_path.as_deref().map(PathBuf::from);
        let installed = snapshot.installed;
        let current_version = snapshot.current_version.clone();

        let initial_entry = self.read_entry(data_dir, provider);
        if initial_entry.af_reinstall_roots.is_none()
            && let Some(listed) =
                list_af_project_roots(data_dir, &probe_env, publish_credential).await
        {
            let _ = self.fill_pending_reinstall_roots(data_dir, provider, &listed);
        }

        let custom_override = self.auto_ctx.candidate_source_override();
        let candidate = match custom_override.as_ref() {
            Some(src) => src.fetch_candidate(provider, data_dir, current_version.as_deref()),
            None => candidate_from_lookup_snapshot(
                self.auto_ctx.opt_in_auto_update_supported(provider),
                &snapshot,
            ),
        };
        let settings = read_settings_json(data_dir);
        let owner_enabled = read_provider_cli_auto_update_enabled(&settings, provider.id());
        let cap_available = self.is_cli_auto_update_capability_available();
        let disabled_list = read_disabled_providers(data_dir);
        let provider_disabled = is_provider_disabled(provider.id(), &disabled_list);
        let estop_active = match db {
            Some(d) => run_db(d, |db_conn| {
                Ok(crate::stop_guard::read_estop_fail_closed(db_conn))
            })
            .await
            .unwrap_or(true),
            None => false,
        };
        let af_active_runs = query_af_active_runs(data_dir, &probe_env);
        let auth_flows = self.active_auth_flow_count(provider);
        let preview_now_secs = self.auto_ctx.clock().now_wall_secs();
        let busy_defer = match (db, preview_now_secs) {
            (Some(d), Some(now_secs)) => {
                let auth_count = auth_flows;
                run_db(d, move |db_conn| {
                    Ok(inspect_provider_busy_state(
                        db_conn, provider, auth_count, now_secs,
                    ))
                })
                .await
                .unwrap_or(Some(
                    crate::provider_update_auto::BusyDeferReason::StateUnknown,
                ))
            }
            _ if auth_flows > 0 => {
                Some(crate::provider_update_auto::BusyDeferReason::AuthInProgress)
            }
            _ => None,
        };

        let (provider_updating_after, update_in_progress, running_turns) = {
            let guard = self
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let idx = provider.ordinal();
            let slot_active = guard.active_updates[idx].is_some();
            let exec_busy = canonical_exec
                .as_ref()
                .is_some_and(|c| guard.active_executables.contains(c));
            (
                slot_active,
                slot_active || exec_busy,
                guard.running_turns[idx],
            )
        };
        let entry = self.read_entry(data_dir, provider);
        let persisted_auto = entry.auto_update_state.clone().unwrap_or_default();
        let (now_wall_secs, clock_healthy) = self
            .auto_ctx
            .observe_wall_secs(persisted_auto.last_observed_wall_secs);
        let same_target = candidate
            .latest_version
            .as_deref()
            .zip(persisted_auto.target_version.as_deref())
            .is_some_and(|(a, b)| compare_stable_versions(b, a) == VersionOrder::Equal);
        let decision_input = UnifiedUpdateDecisionInput {
            trigger: ProviderCliUpdateTrigger::Auto,
            update_argv: desc.cli_update.update_argv,
            capability_auto_update_available: cap_available,
            owner_auto_update_enabled: owner_enabled,
            opt_in_auto_update_supported: candidate.opt_in_auto_update_supported,
            host_mode,
            estop_active,
            provider_disabled,
            installed,
            install_method_supported: candidate.install_method_supported,
            current_version: current_version.clone(),
            candidate: Some(candidate.clone()),
            now_wall_secs,
            clock_healthy,
            auto_paused_reason: persisted_auto.auto_paused_reason.clone(),
            same_target_last_failure_class: if same_target {
                persisted_auto.last_failure_class
            } else {
                None
            },
            same_target_retry_count: if same_target {
                persisted_auto.retry_count
            } else {
                0
            },
            same_target_last_transient_failure_secs: if same_target {
                persisted_auto
                    .last_transient_failure_at
                    .as_deref()
                    .and_then(parse_rfc3339_epoch_secs)
            } else {
                None
            },
            update_in_progress,
            af_active_runs,
            running_provider_turns: running_turns,
            busy_defer,
        };
        let auto_decision = decide_provider_update_v2(&decision_input);
        let auto_status = build_auto_update_status(
            owner_enabled,
            cap_available,
            candidate.opt_in_auto_update_supported,
            &auto_decision,
            &persisted_auto,
        );

        let state = if was_updating_before || provider_updating_after {
            ProviderCliUpdateState::Updating
        } else {
            ProviderCliUpdateState::Idle
        };

        let (
            latest_version,
            new_version_available,
            check_status,
            latest_published_at,
            checked_at,
            install_method,
        ) = if custom_override.is_some() {
            let avail = match (
                current_version.as_deref(),
                candidate.latest_version.as_deref(),
                candidate.check_status,
            ) {
                (Some(cur), Some(lat), ProviderCliUpdateCheckStatus::UpdateAvailable) => {
                    Some(compare_stable_versions(cur, lat) == VersionOrder::Upgraded)
                }
                (_, _, ProviderCliUpdateCheckStatus::UpToDate) => Some(false),
                _ => None,
            };
            (
                candidate.latest_version,
                avail,
                Some(candidate.check_status),
                candidate.published_at,
                candidate.checked_at,
                candidate.install_method.or(snapshot.install_method),
            )
        } else {
            (
                snapshot.latest_version,
                snapshot.new_version_available,
                Some(snapshot.check_status),
                snapshot.latest_published_at,
                snapshot.checked_at,
                snapshot.install_method,
            )
        };

        let af_reinstall_needed = entry.af_reinstall_needed();
        ProviderUpdateStatusResponse {
            provider: provider.id().to_string(),
            installed,
            current_version,
            latest_version,
            new_version_available,
            check_status,
            latest_published_at,
            checked_at,
            install_method,
            executable_path: snapshot.executable_path,
            state,
            last_update: entry.last_update,
            af_reinstall_needed,
            af_reinstall_roots: entry.af_reinstall_roots,
            auto_update: Some(auto_status),
            post_update_check: entry.post_update_check,
        }
    }

    pub async fn start_update(
        self: &Arc<Self>,
        req: StartUpdateRequest<'_>,
    ) -> Response<Full<Bytes>> {
        let probe_env = req.setup_cache.probe_env(req.data_dir);
        let desc = req.provider.descriptor();
        let initial_target =
            inspect_installed_cli_target(desc.binary_name, &desc.cli_update, &probe_env);
        let _exec_lock = match initial_target.as_ref() {
            Some(t) => Some(
                self.auto_ctx
                    .executable_lock_for(&t.resolved_path)
                    .lock_owned()
                    .await,
            ),
            None => None,
        };

        let estop_active = run_db(req.db, |db| {
            Ok(crate::stop_guard::read_estop_fail_closed(db))
        })
        .await
        .unwrap_or(true);
        let disabled_list = read_disabled_providers(req.data_dir);
        let provider_disabled = is_provider_disabled(req.provider.id(), &disabled_list);
        let target = inspect_installed_cli_target(desc.binary_name, &desc.cli_update, &probe_env);
        let installed = target.is_some();
        let canonical_exec = target.as_ref().map(|t| t.resolved_path.clone());
        let override_method_supported =
            self.auto_ctx.candidate_source_override().is_none_or(|src| {
                src.fetch_candidate(req.provider, req.data_dir, None)
                    .install_method_supported
            });
        let install_method_supported = target.as_ref().is_some_and(|t| t.install_method_supported)
            && override_method_supported;
        let install_update_argv = target
            .as_ref()
            .map(|t| t.update_argv)
            .unwrap_or(desc.cli_update.update_argv);
        let af_active_runs = query_af_active_runs(req.data_dir, &probe_env);
        let auth_flows = self.active_auth_flow_count(req.provider);
        let now_wall_secs = self
            .auto_ctx
            .clock()
            .now_wall_secs()
            .unwrap_or_else(|| chrono::Utc::now().timestamp());
        let busy_defer = run_db(req.db, move |db_conn| {
            Ok(inspect_provider_busy_state(
                db_conn,
                req.provider,
                auth_flows,
                now_wall_secs,
            ))
        })
        .await
        .unwrap_or(Some(
            crate::provider_update_auto::BusyDeferReason::StateUnknown,
        ));

        let (decision, reserved) = {
            let mut guard = self
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let idx = req.provider.ordinal();
            let exec_busy = canonical_exec
                .as_ref()
                .is_some_and(|c| guard.active_executables.contains(c));
            let input = UnifiedUpdateDecisionInput {
                trigger: ProviderCliUpdateTrigger::Manual,
                update_argv: install_update_argv,
                capability_auto_update_available: true,
                owner_auto_update_enabled: true,
                opt_in_auto_update_supported: true,
                host_mode: req.host_mode,
                estop_active,
                provider_disabled,
                installed,
                install_method_supported,
                current_version: None,
                candidate: None,
                now_wall_secs: Some(now_wall_secs),
                clock_healthy: true,
                auto_paused_reason: None,
                same_target_last_failure_class: None,
                same_target_retry_count: 0,
                same_target_last_transient_failure_secs: None,
                update_in_progress: guard.active_updates[idx].is_some() || exec_busy,
                af_active_runs,
                running_provider_turns: guard.running_turns[idx],
                busy_defer,
            };
            let decision = decide_provider_update_v2(&input);
            if matches!(decision, UnifiedUpdateDecision::Run { .. }) {
                let (stop_tx, stop_rx) = oneshot::channel();
                let (done_tx, done_rx) = oneshot::channel();
                guard.active_updates[idx] = Some(ActiveUpdateSlot {
                    stop_tx: Some(stop_tx),
                    done_rx: Some(done_rx),
                });
                if let Some(canon) = canonical_exec.clone() {
                    guard.active_executables.insert(canon);
                }
                (decision, Some((stop_rx, done_tx)))
            } else {
                (decision, None)
            }
        };
        let reserved = reserved.map(|(stop_rx, done_tx)| {
            (
                stop_rx,
                ActiveUpdateSlotGuard::new(
                    Arc::clone(self),
                    req.provider,
                    canonical_exec.clone(),
                    done_tx,
                ),
            )
        });

        let argv = match decision {
            UnifiedUpdateDecision::Run { argv } => argv,
            other => {
                return unified_decision_rejection_response(&other, req.csp_host, req.skip_csp)
                    .expect("human provider update rejection always produces an HTTP response");
            }
        };

        let (stop_rx, slot_guard) = reserved.expect("reserved active update slot");
        let Some(target) = target else {
            slot_guard.release();
            return decision_rejection_response(
                ProviderUpdateDecision::SkipNotInstalled,
                req.csp_host,
                req.skip_csp,
            )
            .unwrap_or_else(|| provider_update_in_progress_response(req.csp_host, req.skip_csp));
        };

        self.finalize_reserved_update(req, target, argv, probe_env, stop_rx, slot_guard)
            .await
    }

    pub async fn run_auto_update_tick_for_provider(
        self: &Arc<Self>,
        req: AutoUpdateTickRequest<'_>,
    ) -> AutoUpdateTickOutcome {
        let settings = read_settings_json(req.data_dir);
        let owner_enabled = read_provider_cli_auto_update_enabled(&settings, req.provider.id());
        let cap_available = self.is_cli_auto_update_capability_available();
        if !cap_available || !owner_enabled {
            return AutoUpdateTickOutcome::Skipped {
                reason: "skip_auto_disabled".to_string(),
            };
        }

        let probe_env = req.setup_cache.probe_env(req.data_dir);
        let desc = req.provider.descriptor();
        let Some(initial_target) =
            inspect_installed_cli_target(desc.binary_name, &desc.cli_update, &probe_env)
        else {
            return AutoUpdateTickOutcome::Deferred {
                reason: "not_installed".to_string(),
                next_eligible_at: None,
            };
        };

        let (current_version, candidate) =
            if let Some(custom) = self.auto_ctx.candidate_source_override() {
                let ver = probe_update_version(&initial_target.raw_path, &probe_env).await;
                let mut cand = custom.fetch_candidate(req.provider, req.data_dir, ver.as_deref());
                cand.install_method_supported =
                    cand.install_method_supported && initial_target.install_method_supported;
                (ver, cand)
            } else {
                let descriptor = CliUpdateDescriptor {
                    id: desc.id.to_string(),
                    binary_name: desc.binary_name.to_string(),
                    spec: desc.cli_update,
                };
                let snap = self
                    .lookup_latest_version_for_descriptor(&descriptor, &probe_env, false)
                    .await;
                let cand = candidate_from_lookup_snapshot(
                    self.auto_ctx.opt_in_auto_update_supported(req.provider),
                    &snap,
                );
                (snap.current_version, cand)
            };

        let canonical_initial = initial_target.resolved_path.clone();
        let _exec_lock = self
            .auto_ctx
            .executable_lock_for(&canonical_initial)
            .lock_owned()
            .await;

        let fresh_settings = read_settings_json(req.data_dir);
        let fresh_owner_enabled =
            read_provider_cli_auto_update_enabled(&fresh_settings, req.provider.id());
        let Some(target) =
            inspect_installed_cli_target(desc.binary_name, &desc.cli_update, &probe_env)
        else {
            return AutoUpdateTickOutcome::Deferred {
                reason: "not_installed".to_string(),
                next_eligible_at: None,
            };
        };
        let canonical_bin = target.resolved_path.clone();
        if canonical_bin != canonical_initial {
            return AutoUpdateTickOutcome::Skipped {
                reason: "binary_path_changed".to_string(),
            };
        }
        let estop_active = run_db(req.db, |db| {
            Ok(crate::stop_guard::read_estop_fail_closed(db))
        })
        .await
        .unwrap_or(true);
        let disabled_list = read_disabled_providers(req.data_dir);
        let provider_disabled = is_provider_disabled(req.provider.id(), &disabled_list);
        let af_active_runs = query_af_active_runs(req.data_dir, &probe_env);

        let (now_wall_secs, clock_healthy) = self.reconcile_auto_state_in_store(
            req.data_dir,
            req.provider,
            &candidate,
            fresh_owner_enabled,
        );

        let auth_flows = self.active_auth_flow_count(req.provider);
        let busy_defer = match now_wall_secs {
            Some(now_secs) => run_db(req.db, move |db_conn| {
                Ok(inspect_provider_busy_state(
                    db_conn,
                    req.provider,
                    auth_flows,
                    now_secs,
                ))
            })
            .await
            .unwrap_or(Some(
                crate::provider_update_auto::BusyDeferReason::StateUnknown,
            )),
            None => Some(crate::provider_update_auto::BusyDeferReason::StateUnknown),
        };

        let pre_reserve_settings = read_settings_json(req.data_dir);
        let pre_reserve_owner_enabled =
            read_provider_cli_auto_update_enabled(&pre_reserve_settings, req.provider.id());
        let pre_reserve_cap_available = self.is_cli_auto_update_capability_available();
        let auto_state = self
            .read_entry(req.data_dir, req.provider)
            .auto_update_state
            .unwrap_or_default();

        let same_target = candidate
            .latest_version
            .as_deref()
            .zip(auto_state.target_version.as_deref())
            .is_some_and(|(a, b)| compare_stable_versions(b, a) == VersionOrder::Equal);

        let (decision, reserved) = {
            let mut guard = self
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let idx = req.provider.ordinal();
            let exec_busy = guard.active_executables.contains(&canonical_bin);
            let input = UnifiedUpdateDecisionInput {
                trigger: ProviderCliUpdateTrigger::Auto,
                update_argv: target.update_argv,
                capability_auto_update_available: pre_reserve_cap_available,
                owner_auto_update_enabled: pre_reserve_owner_enabled,
                opt_in_auto_update_supported: candidate.opt_in_auto_update_supported,
                host_mode: req.host_mode,
                estop_active,
                provider_disabled,
                installed: true,
                install_method_supported: candidate.install_method_supported,
                current_version: current_version.clone(),
                candidate: Some(candidate.clone()),
                now_wall_secs,
                clock_healthy,
                auto_paused_reason: auto_state.auto_paused_reason.clone(),
                same_target_last_failure_class: if same_target {
                    auto_state.last_failure_class
                } else {
                    None
                },
                same_target_retry_count: if same_target {
                    auto_state.retry_count
                } else {
                    0
                },
                same_target_last_transient_failure_secs: if same_target {
                    auto_state
                        .last_transient_failure_at
                        .as_deref()
                        .and_then(parse_rfc3339_epoch_secs)
                } else {
                    None
                },
                update_in_progress: guard.active_updates[idx].is_some() || exec_busy,
                af_active_runs,
                running_provider_turns: guard.running_turns[idx],
                busy_defer,
            };
            let decision = decide_provider_update_v2(&input);
            if matches!(decision, UnifiedUpdateDecision::Run { .. }) {
                let (stop_tx, stop_rx) = oneshot::channel();
                let (done_tx, done_rx) = oneshot::channel();
                guard.active_updates[idx] = Some(ActiveUpdateSlot {
                    stop_tx: Some(stop_tx),
                    done_rx: Some(done_rx),
                });
                guard.active_executables.insert(canonical_bin.clone());
                (decision, Some((stop_rx, done_tx)))
            } else {
                (decision, None)
            }
        };

        let argv = match decision {
            UnifiedUpdateDecision::Run { argv } => argv,
            UnifiedUpdateDecision::DeferReleaseSoakPending { next_eligible_at } => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "release_soak_pending",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "release_soak_pending".to_string(),
                    next_eligible_at: Some(next_eligible_at),
                };
            }
            UnifiedUpdateDecision::DeferRetryBackoff { next_eligible_at } => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "retry_backoff",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "retry_backoff".to_string(),
                    next_eligible_at: Some(next_eligible_at),
                };
            }
            UnifiedUpdateDecision::SkipBootHold => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "host_boot_hold",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "host_boot_hold".to_string(),
                    next_eligible_at: None,
                };
            }
            UnifiedUpdateDecision::SkipEstopActive => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "estop_active",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "estop_active".to_string(),
                    next_eligible_at: None,
                };
            }
            UnifiedUpdateDecision::SkipProviderDisabled => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "provider_disabled",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "provider_disabled".to_string(),
                    next_eligible_at: None,
                };
            }
            UnifiedUpdateDecision::DeferUpdateInProgress => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "update_in_progress",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "update_in_progress".to_string(),
                    next_eligible_at: None,
                };
            }
            UnifiedUpdateDecision::DeferAfRunActive => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "af_run_active",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "af_run_active".to_string(),
                    next_eligible_at: None,
                };
            }
            UnifiedUpdateDecision::DeferProviderTurnRunning => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    "provider_turn_running",
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: "provider_turn_running".to_string(),
                    next_eligible_at: None,
                };
            }
            UnifiedUpdateDecision::DeferApprovalOrAuthPending(busy) => {
                self.record_deferral_audit_if_changed(
                    req.data_dir,
                    req.provider,
                    busy.wire_str(),
                    candidate.latest_version.as_deref(),
                    &canonical_bin,
                );
                return AutoUpdateTickOutcome::Deferred {
                    reason: busy.wire_str().to_string(),
                    next_eligible_at: None,
                };
            }
            other => {
                let reason = match other {
                    UnifiedUpdateDecision::SkipAutoDisabled => "skip_auto_disabled",
                    UnifiedUpdateDecision::SkipNotInstalled => "skip_not_installed",
                    UnifiedUpdateDecision::SkipUnsupportedInstallMethod => {
                        "skip_unsupported_install_method"
                    }
                    UnifiedUpdateDecision::SkipNoEligibleUpgrade => "skip_no_eligible_upgrade",
                    UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain => {
                        "skip_clock_or_publish_time_uncertain"
                    }
                    UnifiedUpdateDecision::SkipAutoPausedOrRetryExhausted => {
                        "skip_auto_paused_or_retry_exhausted"
                    }
                    _ => "skipped",
                };
                return AutoUpdateTickOutcome::Skipped {
                    reason: reason.to_string(),
                };
            }
        };

        let (mut stop_rx, done_tx) = reserved.expect("reserved active auto update slot");
        let slot_guard = ActiveUpdateSlotGuard::new(
            Arc::clone(self),
            req.provider,
            Some(canonical_bin.clone()),
            done_tx,
        );

        if Self::estop_or_stop_before_spawn(req.db, &mut stop_rx)
            .await
            .is_some()
        {
            slot_guard.release();
            return AutoUpdateTickOutcome::Deferred {
                reason: "estop_active".to_string(),
                next_eligible_at: None,
            };
        }

        let target_version = candidate.latest_version.clone().unwrap_or_default();
        let started_at = now_iso();

        let manager = Arc::clone(self);
        let db = Arc::clone(req.db);
        let provider = req.provider;
        let data_dir = req.data_dir.to_path_buf();
        let setup_cache = Arc::clone(req.setup_cache);
        let publish_credential = req.publish_credential;
        let timeout = self.effective_timeout();
        let tv_for_task = target_version.clone();

        let host_mode_handle = req.host_mode_handle.clone();
        tokio::spawn(async move {
            manager
                .execute_update_task(UpdateTaskParams {
                    db,
                    provider,
                    target,
                    argv,
                    probe_env,
                    data_dir,
                    setup_cache,
                    publish_credential,
                    host_mode_handle,
                    started_at,
                    trigger: ProviderCliUpdateTrigger::Auto,
                    target_version: Some(tv_for_task),
                    before_version: current_version,
                    timeout,
                    stop_rx,
                    slot_guard,
                })
                .await;
        });

        AutoUpdateTickOutcome::Started { target_version }
    }

    pub fn spawn_auto_update_scheduler(
        self: &Arc<Self>,
        db: Arc<DeskDb>,
        data_dir: PathBuf,
        host_mode: crate::routes_wave0::HostModeHandle,
        setup_cache: Arc<SetupStatusCache>,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        mut shutdown_rx: tokio::sync::watch::Receiver<bool>,
    ) {
        let manager = Arc::clone(self);
        tokio::spawn(async move {
            let mut interval = tokio::time::interval(Duration::from_secs(60));
            interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            interval.tick().await;
            loop {
                tokio::select! {
                    biased;
                    changed = shutdown_rx.changed() => {
                        if changed.is_err() || *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    _ = interval.tick() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                        if !manager.is_cli_auto_update_capability_available() {
                            continue;
                        }
                        let mode = host_mode.current_mode();
                        for provider in SupportedProvider::ALL {
                            if *shutdown_rx.borrow() {
                                break;
                            }
                            let _ = manager
                                .run_auto_update_tick_for_provider(AutoUpdateTickRequest {
                                    provider,
                                    db: &db,
                                    data_dir: &data_dir,
                                    host_mode: mode,
                                    host_mode_handle: Some(host_mode.clone()),
                                    setup_cache: &setup_cache,
                                    publish_credential: publish_credential.clone(),
                                })
                                .await;
                        }
                    }
                }
            }
        });
    }

    async fn estop_or_stop_before_spawn(
        db: &Arc<DeskDb>,
        stop_rx: &mut oneshot::Receiver<StopReason>,
    ) -> Option<StopReason> {
        if let Ok(reason) = stop_rx.try_recv() {
            return Some(reason);
        }
        let estop_active = run_db(db, |d| Ok(crate::stop_guard::read_estop_fail_closed(d)))
            .await
            .unwrap_or(true);
        if estop_active {
            return Some(StopReason::Estop);
        }
        None
    }

    fn stop_before_spawn_response(
        reason: StopReason,
        csp_host: Option<&str>,
        skip_csp: bool,
    ) -> Response<Full<Bytes>> {
        match reason {
            StopReason::Estop => decision_rejection_response(
                ProviderUpdateDecision::SkipEstopActive,
                csp_host,
                skip_csp,
            )
            .expect("estop rejection always produces an HTTP response"),
            StopReason::Shutdown => json_error_opts(
                StatusCode::SERVICE_UNAVAILABLE,
                "server_restarted",
                "Server is shutting down",
                csp_host,
                skip_csp,
            ),
        }
    }

    async fn finalize_reserved_update(
        self: &Arc<Self>,
        req: StartUpdateRequest<'_>,
        target: InstalledCliTarget,
        argv: &'static [&'static str],
        probe_env: SetupProbeEnv,
        mut stop_rx: oneshot::Receiver<StopReason>,
        slot_guard: ActiveUpdateSlotGuard,
    ) -> Response<Full<Bytes>> {
        if let Some(reason) = Self::estop_or_stop_before_spawn(req.db, &mut stop_rx).await {
            slot_guard.release();
            return Self::stop_before_spawn_response(reason, req.csp_host, req.skip_csp);
        }

        let started_at = now_iso();
        let before_version = probe_update_version(&target.raw_path, &probe_env).await;
        if let Some(reason) = Self::estop_or_stop_before_spawn(req.db, &mut stop_rx).await {
            slot_guard.release();
            return Self::stop_before_spawn_response(reason, req.csp_host, req.skip_csp);
        }

        let cached_remote = self.lookup_cache.get_cached_only(&LookupCacheKey {
            host_id: LOCAL_LOOKUP_HOST_ID.to_string(),
            executable_path: target.canonical_path_str.clone(),
            channel: target.channel.to_string(),
        });
        let target_version = cached_remote
            .as_ref()
            .and_then(|meta| meta.latest_version.clone());

        let entry_snapshot = self.record_active_update(
            req.data_dir,
            req.provider,
            ActiveUpdateRecord {
                started_at: started_at.clone(),
                before_version: before_version.clone(),
                trigger: Some(ProviderCliUpdateTrigger::Manual),
                target_version: target_version.clone(),
                executable_path: Some(target.canonical_path_str.clone()),
            },
        );

        let response_snapshot = resolve_snapshot_from_remote(
            req.provider.id(),
            &target,
            before_version.clone(),
            cached_remote,
        );

        let manager = Arc::clone(self);
        let db = Arc::clone(req.db);
        let provider = req.provider;
        let data_dir = req.data_dir.to_path_buf();
        let setup_cache = Arc::clone(req.setup_cache);
        let publish_credential = req.publish_credential;
        let timeout = self.effective_timeout();

        tokio::spawn(async move {
            manager
                .execute_update_task(UpdateTaskParams {
                    db,
                    provider,
                    target,
                    argv,
                    probe_env,
                    data_dir,
                    setup_cache,
                    publish_credential,
                    host_mode_handle: None,
                    started_at,
                    trigger: ProviderCliUpdateTrigger::Manual,
                    target_version,
                    before_version,
                    timeout,
                    stop_rx,
                    slot_guard,
                })
                .await;
        });

        let af_reinstall_needed = entry_snapshot.af_reinstall_needed();
        let payload = ProviderUpdateStatusResponse {
            provider: req.provider.id().to_string(),
            installed: true,
            current_version: response_snapshot.current_version,
            latest_version: response_snapshot.latest_version,
            new_version_available: response_snapshot.new_version_available,
            check_status: Some(response_snapshot.check_status),
            latest_published_at: response_snapshot.latest_published_at,
            checked_at: response_snapshot.checked_at,
            install_method: response_snapshot.install_method,
            executable_path: response_snapshot.executable_path,
            state: ProviderCliUpdateState::Updating,
            last_update: entry_snapshot.last_update,
            af_reinstall_needed,
            af_reinstall_roots: entry_snapshot.af_reinstall_roots,
            auto_update: None,
            post_update_check: entry_snapshot.post_update_check,
        };
        json_response_opts(StatusCode::ACCEPTED, &payload, req.csp_host, req.skip_csp)
    }

    async fn execute_update_task(&self, mut params: UpdateTaskParams) {
        let probe_hook = self.auto_ctx.probe_hook();
        let pre_epoch = self.ensure_epoch_seeded(&params.data_dir, params.provider);
        let pre_snapshot = capture_verification_snapshot(VerificationSnapshotInput {
            phase: VerificationPhase::PreUpdate,
            generation: pre_epoch,
            provider: params.provider,
            bin: &params.target.raw_path,
            version: params.before_version.clone(),
            db: &params.db,
            data_dir: &params.data_dir,
            probe_env: &params.probe_env,
            hook: probe_hook.as_ref(),
        })
        .await;

        let pre_spawn_stop =
            Self::estop_or_stop_before_spawn(&params.db, &mut params.stop_rx).await;
        if params.trigger == ProviderCliUpdateTrigger::Auto {
            let still_consented = self.is_cli_auto_update_capability_available()
                && read_provider_cli_auto_update_enabled(
                    &read_settings_json(&params.data_dir),
                    params.provider.id(),
                );
            let host_mode_ok = params
                .host_mode_handle
                .as_ref()
                .is_none_or(|h| h.current_mode() == HostMode::Normal);
            let af_idle = !query_af_active_runs(&params.data_dir, &params.probe_env).is_blocking();
            let auth_flows = self.active_auth_flow_count(params.provider);
            let now_for_busy = self
                .auto_ctx
                .clock()
                .now_wall_secs()
                .unwrap_or_else(|| chrono::Utc::now().timestamp());
            let provider_for_busy = params.provider;
            let busy_now = if auth_flows > 0 {
                true
            } else {
                run_db(&params.db, move |db_conn| {
                    Ok(
                        inspect_provider_busy_state(db_conn, provider_for_busy, 0, now_for_busy)
                            .is_some(),
                    )
                })
                .await
                .unwrap_or(true)
            };
            if pre_spawn_stop.is_some() || !still_consented || !host_mode_ok || !af_idle || busy_now
            {
                params.slot_guard.release();
                return;
            }
            let target_ver = params.target_version.as_deref().unwrap_or_default();
            self.record_active_auto_update(
                &params.data_dir,
                params.provider,
                ActiveUpdateRecord {
                    started_at: params.started_at.clone(),
                    before_version: params.before_version.clone(),
                    trigger: Some(ProviderCliUpdateTrigger::Auto),
                    target_version: params.target_version.clone(),
                    executable_path: Some(params.target.canonical_path_str.clone()),
                },
                target_ver,
            );
        }

        let outcome = match pre_spawn_stop {
            Some(reason) => SubprocessResult::Stopped(reason),
            None => {
                run_update_subprocess(
                    &params.target.raw_path,
                    params.argv,
                    &params.probe_env,
                    params.timeout,
                    params.stop_rx,
                )
                .await
            }
        };

        let now_wall_secs = self
            .auto_ctx
            .clock()
            .now_wall_secs()
            .unwrap_or_else(|| chrono::Utc::now().timestamp());
        let exec_hash = Some(sha256_path_hash(&params.target.resolved_path));

        match outcome {
            SubprocessResult::Stopped(StopReason::Shutdown) => {
                params.slot_guard.release();
                return;
            }
            SubprocessResult::Stopped(StopReason::Estop) => {
                let verdict = verdict_for_estop();
                let record = LastUpdateRecord {
                    started_at: params.started_at,
                    finished_at: now_iso(),
                    trigger: Some(params.trigger),
                    target_version: params.target_version,
                    outcome: verdict.outcome,
                    outcome_detail: Some(verdict.outcome_detail),
                    failure_class: verdict.failure_class,
                    before_version: params.before_version,
                    after_version: None,
                    exit_code: None,
                    detail: "estop_active".to_string(),
                };
                self.finish_persisted_update(FinishPersistedUpdateArgs {
                    data_dir: &params.data_dir,
                    provider: params.provider,
                    record,
                    reinstall_update: None,
                    post_check: None,
                    now_secs: now_wall_secs,
                    executable_path_hash: exec_hash,
                    verified_epoch: None,
                });
            }
            SubprocessResult::TimedOut { raw_tail } => {
                let verdict = verdict_for_timeout();
                let tail = format_redacted_tail_detail(&raw_tail);
                let detail = if tail.is_empty() {
                    "update_timed_out".to_string()
                } else {
                    tail
                };
                let record = LastUpdateRecord {
                    started_at: params.started_at,
                    finished_at: now_iso(),
                    trigger: Some(params.trigger),
                    target_version: params.target_version,
                    outcome: verdict.outcome,
                    outcome_detail: Some(verdict.outcome_detail),
                    failure_class: verdict.failure_class,
                    before_version: params.before_version,
                    after_version: None,
                    exit_code: None,
                    detail,
                };
                self.finish_persisted_update(FinishPersistedUpdateArgs {
                    data_dir: &params.data_dir,
                    provider: params.provider,
                    record,
                    reinstall_update: None,
                    post_check: None,
                    now_secs: now_wall_secs,
                    executable_path_hash: exec_hash,
                    verified_epoch: None,
                });
            }
            SubprocessResult::SpawnFailed { message } => {
                let verdict = verdict_for_spawn_failed(&message);
                let record = LastUpdateRecord {
                    started_at: params.started_at,
                    finished_at: now_iso(),
                    trigger: Some(params.trigger),
                    target_version: params.target_version,
                    outcome: verdict.outcome,
                    outcome_detail: Some(verdict.outcome_detail),
                    failure_class: verdict.failure_class,
                    before_version: params.before_version,
                    after_version: None,
                    exit_code: None,
                    detail: format_redacted_tail_detail(&message),
                };
                self.finish_persisted_update(FinishPersistedUpdateArgs {
                    data_dir: &params.data_dir,
                    provider: params.provider,
                    record,
                    reinstall_update: None,
                    post_check: None,
                    now_secs: now_wall_secs,
                    executable_path_hash: exec_hash,
                    verified_epoch: None,
                });
            }
            SubprocessResult::Exited {
                exit_code,
                raw_tail,
            } => {
                let desc = params.provider.descriptor();
                let after_target = inspect_installed_cli_target(
                    desc.binary_name,
                    &desc.cli_update,
                    &params.probe_env,
                );
                let after_probe_path = after_target
                    .as_ref()
                    .map(|t| t.raw_path.as_path())
                    .unwrap_or(params.target.raw_path.as_path());
                let after_probe =
                    probe_update_version_checked(after_probe_path, &params.probe_env).await;
                let after_binary_intact = after_target.is_some() && after_probe.exit_zero;
                let after_version = after_probe.version;

                let verdict = evaluate_update_verdict(&UpdateVerdictInput {
                    exit_code,
                    before_normalized_raw_path: &params.target.normalized_raw_path,
                    before_resolved_path: &params.target.resolved_path,
                    after_normalized_raw_path: after_target
                        .as_ref()
                        .map(|t| t.normalized_raw_path.as_path()),
                    after_resolved_path: after_target.as_ref().map(|t| t.resolved_path.as_path()),
                    before_version: params.before_version.as_deref(),
                    after_version: after_version.as_deref(),
                    raw_tail: &raw_tail,
                    after_binary_intact,
                });

                let post_epoch = self.auto_ctx.bump_verification_epoch(params.provider);
                let post_check = if matches!(
                    verdict.outcome,
                    UpdateOutcome::Updated | UpdateOutcome::Unchanged
                ) {
                    let post_snapshot = capture_verification_snapshot(VerificationSnapshotInput {
                        phase: VerificationPhase::PostUpdate,
                        generation: post_epoch,
                        provider: params.provider,
                        bin: after_probe_path,
                        version: after_version.clone(),
                        db: &params.db,
                        data_dir: &params.data_dir,
                        probe_env: &params.probe_env,
                        hook: probe_hook.as_ref(),
                    })
                    .await;
                    let after_startup_ok = after_binary_intact && after_version.is_some();
                    Some((
                        post_epoch,
                        compare_verification_snapshots(
                            &pre_snapshot,
                            &post_snapshot,
                            after_startup_ok,
                        ),
                    ))
                } else {
                    None
                };

                let reinstall_update = if matches!(
                    verdict.outcome,
                    UpdateOutcome::Updated | UpdateOutcome::Unknown
                ) && is_af_installed(&params.data_dir, &params.probe_env)
                {
                    let listed = list_af_project_roots(
                        &params.data_dir,
                        &params.probe_env,
                        params.publish_credential.as_deref(),
                    )
                    .await;
                    Some(listed)
                } else {
                    None
                };

                let record = LastUpdateRecord {
                    started_at: params.started_at,
                    finished_at: now_iso(),
                    trigger: Some(params.trigger),
                    target_version: params.target_version,
                    outcome: verdict.outcome,
                    outcome_detail: Some(verdict.outcome_detail),
                    failure_class: verdict.failure_class,
                    before_version: params.before_version,
                    after_version,
                    exit_code,
                    detail: format_redacted_tail_detail(&raw_tail),
                };
                if verdict.outcome == UpdateOutcome::Updated {
                    let mut guard = self
                        .cached_summaries
                        .lock()
                        .unwrap_or_else(|poisoned| poisoned.into_inner());
                    guard.insert(
                        params.provider.id().to_string(),
                        CachedProviderCliSummary {
                            current_version: record.after_version.clone(),
                            latest_version: None,
                            check_status: ProviderCliUpdateCheckStatus::Unavailable,
                            checked_at: None,
                        },
                    );
                }
                let (check_val, check_epoch) = match post_check {
                    Some((ep, chk)) => (Some(chk), Some(ep)),
                    None => (None, None),
                };
                self.finish_persisted_update(FinishPersistedUpdateArgs {
                    data_dir: &params.data_dir,
                    provider: params.provider,
                    record,
                    reinstall_update,
                    post_check: check_val,
                    now_secs: now_wall_secs,
                    executable_path_hash: exec_hash,
                    verified_epoch: check_epoch,
                });
                if let Some(after) = &after_target {
                    self.lookup_cache
                        .invalidate_executable(&after.canonical_path_str);
                }
            }
        }

        self.lookup_cache
            .invalidate_executable(&params.target.canonical_path_str);
        params.setup_cache.invalidate_provider(params.provider.id());
        params.slot_guard.release();
    }

    fn clear_active_slot(&self, provider: SupportedProvider, executable_key: Option<&Path>) {
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.active_updates[provider.ordinal()] = None;
        if let Some(key) = executable_key {
            guard.active_executables.remove(key);
        }
    }

    pub fn read_entry(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
    ) -> ProviderUpdatePersistedEntry {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let store = read_store_unlocked(data_dir);
        store
            .providers
            .get(provider.id())
            .cloned()
            .unwrap_or_default()
    }

    fn reconcile_auto_state_in_store(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        candidate: &AutoUpdateCandidateSnapshot,
        owner_enabled: bool,
    ) -> (Option<i64>, bool) {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let entry = store
            .providers
            .entry(provider.id().to_string())
            .or_default();
        let auto_state = entry
            .auto_update_state
            .get_or_insert_with(AutoUpdatePersistedState::default);
        if owner_enabled && auto_state.last_seen_consent_enabled.is_none() {
            auto_state.last_seen_consent_enabled = Some(true);
        }
        let (now_wall_secs, clock_healthy) = self
            .auto_ctx
            .observe_wall_secs(auto_state.last_observed_wall_secs);
        if clock_healthy && let Some(now_secs) = now_wall_secs {
            auto_state.last_observed_wall_secs = Some(now_secs);
        }
        if candidate.is_stable
            && candidate.compatible
            && let Some(latest_ver) = candidate.latest_version.as_deref()
        {
            reconcile_target_version(auto_state, latest_ver, candidate.published_at.as_deref());
        }
        let _ = write_store_unlocked(data_dir, &store);
        (now_wall_secs, clock_healthy)
    }

    fn record_deferral_audit_if_changed(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        reason: &str,
        target_version: Option<&str>,
        canonical_bin: &Path,
    ) {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let entry = store
            .providers
            .entry(provider.id().to_string())
            .or_default();
        if let Some(last) = entry.audit_log.last()
            && last.outcome == "deferred"
            && last.reason_code.as_deref() == Some(reason)
            && last.target_version.as_deref() == target_version
        {
            return;
        }
        append_audit_entry(
            &mut entry.audit_log,
            ProviderUpdateAuditEntry {
                audit_id: uuid::Uuid::new_v4().to_string(),
                at: now_iso(),
                actor_kind: "scheduler".to_string(),
                provider: provider.id().to_string(),
                executable_path_hash: Some(sha256_path_hash(canonical_bin)),
                trigger: ProviderCliUpdateTrigger::Auto,
                target_version: target_version.map(str::to_string),
                before_version: None,
                after_version: None,
                outcome: "deferred".to_string(),
                outcome_detail: None,
                reason_code: Some(reason.to_string()),
            },
        );
        let _ = write_store_unlocked(data_dir, &store);
    }

    fn record_active_update(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        active: ActiveUpdateRecord,
    ) -> ProviderUpdatePersistedEntry {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let entry = store
            .providers
            .entry(provider.id().to_string())
            .or_default();
        let exec_hash = active
            .executable_path
            .as_deref()
            .map(|p| sha256_path_hash(Path::new(p)));
        let trigger = active.trigger.unwrap_or(ProviderCliUpdateTrigger::Manual);
        let target_version = active.target_version.clone();
        let before_version = active.before_version.clone();
        entry.active_update = Some(active);
        append_audit_entry(
            &mut entry.audit_log,
            ProviderUpdateAuditEntry {
                audit_id: uuid::Uuid::new_v4().to_string(),
                at: now_iso(),
                actor_kind: match trigger {
                    ProviderCliUpdateTrigger::Manual => "owner".to_string(),
                    ProviderCliUpdateTrigger::Auto => "scheduler".to_string(),
                    ProviderCliUpdateTrigger::Unknown => "system".to_string(),
                },
                provider: provider.id().to_string(),
                executable_path_hash: exec_hash,
                trigger,
                target_version,
                before_version,
                after_version: None,
                outcome: "started".to_string(),
                outcome_detail: None,
                reason_code: None,
            },
        );
        let snapshot = entry.clone();
        let _ = write_store_unlocked(data_dir, &store);
        snapshot
    }

    fn record_active_auto_update(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        active: ActiveUpdateRecord,
        target_version: &str,
    ) -> ProviderUpdatePersistedEntry {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let entry = store
            .providers
            .entry(provider.id().to_string())
            .or_default();
        let auto_state = entry
            .auto_update_state
            .get_or_insert_with(AutoUpdatePersistedState::default);
        mark_auto_attempt_starting(auto_state, target_version);
        let exec_hash = active
            .executable_path
            .as_deref()
            .map(|p| sha256_path_hash(Path::new(p)));
        let before_version = active.before_version.clone();
        entry.active_update = Some(active);
        append_audit_entry(
            &mut entry.audit_log,
            ProviderUpdateAuditEntry {
                audit_id: uuid::Uuid::new_v4().to_string(),
                at: now_iso(),
                actor_kind: "scheduler".to_string(),
                provider: provider.id().to_string(),
                executable_path_hash: exec_hash,
                trigger: ProviderCliUpdateTrigger::Auto,
                target_version: Some(target_version.to_string()),
                before_version,
                after_version: None,
                outcome: "started".to_string(),
                outcome_detail: None,
                reason_code: None,
            },
        );
        let snapshot = entry.clone();
        let _ = write_store_unlocked(data_dir, &store);
        snapshot
    }

    fn finish_persisted_update(&self, args: FinishPersistedUpdateArgs<'_>) {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(args.data_dir);
        let entry = store
            .providers
            .entry(args.provider.id().to_string())
            .or_default();
        entry.active_update = None;
        let trigger = args
            .record
            .trigger
            .unwrap_or(ProviderCliUpdateTrigger::Manual);
        let outcome_detail = args
            .record
            .outcome_detail
            .unwrap_or(ProviderCliUpdateOutcomeDetail::NonzeroExit);
        let auto_state = entry
            .auto_update_state
            .get_or_insert_with(AutoUpdatePersistedState::default);
        let prev_paused_reason = auto_state.auto_paused_reason.clone();
        apply_update_finished(
            auto_state,
            &FinishAutoUpdateTransition {
                trigger,
                target_version: args.record.target_version.as_deref(),
                outcome: args.record.outcome,
                outcome_detail,
                failure_class: args.record.failure_class,
                post_check: args.post_check.as_ref(),
                now_secs: args.now_secs,
            },
        );
        let next_paused_reason = auto_state.auto_paused_reason.clone();
        if let Some(ep) = args.verified_epoch
            && ep >= auto_state.last_verified_generation
            && self
                .auto_ctx
                .is_verification_epoch_current(args.provider, ep)
        {
            auto_state.last_verified_generation = ep;
            entry.post_update_check = args.post_check;
        }
        let outcome_str = serde_json::to_value(args.record.outcome)
            .ok()
            .and_then(|v| v.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string());
        let detail_str = args
            .record
            .outcome_detail
            .and_then(|d| serde_json::to_value(d).ok())
            .and_then(|v| v.as_str().map(str::to_string));
        let reason_code = next_paused_reason.clone();
        append_audit_entry(
            &mut entry.audit_log,
            ProviderUpdateAuditEntry {
                audit_id: uuid::Uuid::new_v4().to_string(),
                at: args.record.finished_at.clone(),
                actor_kind: match trigger {
                    ProviderCliUpdateTrigger::Manual => "owner".to_string(),
                    ProviderCliUpdateTrigger::Auto => "scheduler".to_string(),
                    ProviderCliUpdateTrigger::Unknown => "system".to_string(),
                },
                provider: args.provider.id().to_string(),
                executable_path_hash: args.executable_path_hash.clone(),
                trigger,
                target_version: args.record.target_version.clone(),
                before_version: args.record.before_version.clone(),
                after_version: args.record.after_version.clone(),
                outcome: outcome_str,
                outcome_detail: detail_str,
                reason_code,
            },
        );
        if prev_paused_reason != next_paused_reason {
            let (pause_outcome, pause_reason) = match next_paused_reason {
                Some(reason) => ("auto_paused", Some(reason)),
                None => ("auto_resumed", prev_paused_reason),
            };
            append_audit_entry(
                &mut entry.audit_log,
                ProviderUpdateAuditEntry {
                    audit_id: uuid::Uuid::new_v4().to_string(),
                    at: args.record.finished_at.clone(),
                    actor_kind: match trigger {
                        ProviderCliUpdateTrigger::Manual => "owner".to_string(),
                        ProviderCliUpdateTrigger::Auto => "scheduler".to_string(),
                        ProviderCliUpdateTrigger::Unknown => "system".to_string(),
                    },
                    provider: args.provider.id().to_string(),
                    executable_path_hash: args.executable_path_hash,
                    trigger,
                    target_version: args.record.target_version.clone(),
                    before_version: args.record.before_version.clone(),
                    after_version: args.record.after_version.clone(),
                    outcome: pause_outcome.to_string(),
                    outcome_detail: None,
                    reason_code: pause_reason,
                },
            );
        }
        entry.last_update = Some(args.record);
        if let Some(roots_opt) = args.reinstall_update {
            entry.completed_reinstall_roots.clear();
            entry.af_reinstall_roots = roots_opt.map(|roots| diff_reinstall_roots(&roots, &[]));
        }
        let _ = write_store_unlocked(args.data_dir, &store);
    }

    fn fill_pending_reinstall_roots(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        listed_paths: &[String],
    ) -> ProviderUpdatePersistedEntry {
        let _lock = self
            .store_lock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut store = read_store_unlocked(data_dir);
        let entry = store
            .providers
            .entry(provider.id().to_string())
            .or_default();
        if entry.af_reinstall_roots.is_none() {
            let remaining = diff_reinstall_roots(listed_paths, &entry.completed_reinstall_roots);
            entry.af_reinstall_roots = Some(remaining);
            let snapshot = entry.clone();
            let _ = write_store_unlocked(data_dir, &store);
            return snapshot;
        }
        entry.clone()
    }
}

struct FinishPersistedUpdateArgs<'a> {
    data_dir: &'a Path,
    provider: SupportedProvider,
    record: LastUpdateRecord,
    reinstall_update: Option<Option<Vec<String>>>,
    post_check: Option<ProviderCliPostUpdateCheck>,
    now_secs: i64,
    executable_path_hash: Option<String>,
    verified_epoch: Option<u64>,
}

struct ClockAdapter(Arc<OfficialLookupCache>);

impl LookupClock for ClockAdapter {
    fn now_mono_ms(&self) -> i64 {
        self.0.clock_mono_ms()
    }

    fn now_rfc3339(&self) -> String {
        self.0.clock_rfc3339()
    }
}

struct UpdateTaskParams {
    db: Arc<DeskDb>,
    provider: SupportedProvider,
    target: InstalledCliTarget,
    argv: &'static [&'static str],
    probe_env: SetupProbeEnv,
    data_dir: PathBuf,
    setup_cache: Arc<SetupStatusCache>,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    host_mode_handle: Option<crate::routes_wave0::HostModeHandle>,
    started_at: String,
    trigger: ProviderCliUpdateTrigger,
    target_version: Option<String>,
    before_version: Option<String>,
    timeout: Duration,
    stop_rx: oneshot::Receiver<StopReason>,
    slot_guard: ActiveUpdateSlotGuard,
}

enum SubprocessResult {
    Exited {
        exit_code: Option<i32>,
        raw_tail: String,
    },
    TimedOut {
        raw_tail: String,
    },
    Stopped(StopReason),
    SpawnFailed {
        message: String,
    },
}

struct ProbedVersion {
    exit_zero: bool,
    version: Option<String>,
}
async fn run_update_subprocess(
    program: &Path,
    argv: &[&str],
    probe_env: &SetupProbeEnv,
    timeout: Duration,
    mut stop_rx: oneshot::Receiver<StopReason>,
) -> SubprocessResult {
    if let Ok(reason) = stop_rx.try_recv() {
        return SubprocessResult::Stopped(reason);
    }

    let mut cmd = Command::new(program);
    if !probe_env.use_enriched_home_dirs || isolated_bin_dir_from_env().is_some() {
        apply_isolated_env_clear(&mut cmd);
    }
    strip_publish_credential_env(&mut cmd);
    af_vault::scrub_vault_env_std(cmd.as_std_mut());
    cmd.args(argv)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", probe_env.effective_search_path())
        .env("HOME", &probe_env.home);
    #[cfg(unix)]
    {
        cmd.process_group(0);
    }

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return SubprocessResult::SpawnFailed {
                message: err.to_string(),
            };
        }
    };

    let child_pgid = child.id();
    let reap_grace = pgid_reap_grace_duration();
    let mut pgid_guard = ProcessGroupGuard::new(child_pgid, reap_grace);

    let tail_buf = Arc::new(Mutex::new(Vec::<u8>::new()));
    let stdout_task = child.stdout.take().map(|pipe| {
        let sink = Arc::clone(&tail_buf);
        tokio::spawn(async move {
            drain_pipe_into_tail(pipe, sink, MAX_RAW_TAIL_BYTES).await;
        })
    });
    let stderr_task = child.stderr.take().map(|pipe| {
        let sink = Arc::clone(&tail_buf);
        tokio::spawn(async move {
            drain_pipe_into_tail(pipe, sink, MAX_RAW_TAIL_BYTES).await;
        })
    });

    let sleep = tokio::time::sleep(timeout);
    tokio::pin!(sleep);

    let outcome = tokio::select! {
        biased;
        reason = &mut stop_rx => {
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            SubprocessResult::Stopped(reason.unwrap_or(StopReason::Shutdown))
        }
        _ = &mut sleep => {
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            if let Some(t) = stdout_task {
                let _ = tokio::time::timeout(Duration::from_millis(200), t).await;
            }
            if let Some(t) = stderr_task {
                let _ = tokio::time::timeout(Duration::from_millis(200), t).await;
            }
            let raw_tail = snapshot_tail_string(&tail_buf);
            SubprocessResult::TimedOut { raw_tail }
        }
        status_res = child.wait() => {
            reap_child_process_group(child_pgid, reap_grace).await;
            pgid_guard.disarm();
            if let Some(t) = stdout_task {
                let _ = tokio::time::timeout(Duration::from_millis(500), t).await;
            }
            if let Some(t) = stderr_task {
                let _ = tokio::time::timeout(Duration::from_millis(500), t).await;
            }
            let raw_tail = snapshot_tail_string(&tail_buf);
            match status_res {
                Ok(status) => SubprocessResult::Exited {
                    exit_code: status.code(),
                    raw_tail,
                },
                Err(err) => SubprocessResult::SpawnFailed {
                    message: err.to_string(),
                },
            }
        }
    };

    outcome
}

async fn drain_pipe_into_tail<R: tokio::io::AsyncRead + Unpin>(
    mut pipe: R,
    sink: Arc<Mutex<Vec<u8>>>,
    max_bytes: usize,
) {
    let mut chunk = [0u8; PIPE_CHUNK_BYTES];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut buf = sink.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > max_bytes {
                    let drop_len = buf.len() - max_bytes;
                    buf.drain(..drop_len);
                }
            }
        }
    }
}

fn snapshot_tail_string(sink: &Mutex<Vec<u8>>) -> String {
    let bytes = sink
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    String::from_utf8_lossy(&bytes).into_owned()
}

pub fn format_redacted_tail_detail(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let redacted = redact_sensitive_text_untruncated(trimmed);
    tail_utf8_bytes(&redacted, MAX_DETAIL_BYTES)
}

fn tail_utf8_bytes(text: &str, max_bytes: usize) -> String {
    if text.len() <= max_bytes {
        return text.to_string();
    }
    let mut start = text.len() - max_bytes;
    while start < text.len() && !text.is_char_boundary(start) {
        start += 1;
    }
    let lookback = start.saturating_sub(30);
    let mut adjusted = start;
    for pos in lookback..start {
        if !text.is_char_boundary(pos) {
            continue;
        }
        let rest = &text[pos..];
        let marker_len = if rest.starts_with("[REDACTED]") {
            Some(10)
        } else if rest
            .get(..30)
            .is_some_and(af_redact::is_exact_redacted_marker)
        {
            Some(30)
        } else {
            None
        };
        if let Some(mlen) = marker_len
            && pos + mlen > start
        {
            adjusted = pos + mlen;
            break;
        }
    }
    let mut safe = adjusted.min(text.len());
    while safe < text.len() && !text.is_char_boundary(safe) {
        safe += 1;
    }
    text[safe..].to_string()
}

async fn probe_current_version(bin: &Path, probe_env: &SetupProbeEnv) -> Option<String> {
    let run = run_cli_command(bin, &["--version"], probe_env).await;
    if run.timed_out || run.code != Some(0) {
        return None;
    }
    parse_version(&run.stdout)
}

async fn probe_update_version(bin: &Path, probe_env: &SetupProbeEnv) -> Option<String> {
    probe_update_version_checked(bin, probe_env).await.version
}

async fn probe_update_version_checked(bin: &Path, probe_env: &SetupProbeEnv) -> ProbedVersion {
    let run = run_cli_command(bin, &["--version"], probe_env).await;
    if run.timed_out || run.code != Some(0) {
        return ProbedVersion {
            exit_zero: false,
            version: None,
        };
    }
    let version = parse_version(&run.stdout).or_else(|| {
        let first_line = run
            .stdout
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())?;
        if crate::setup_status::is_update_notice_line(first_line) {
            return None;
        }
        parse_cli_version_from_output(first_line)
            .map(|v| v.canonical())
            .or_else(|| Some(first_line.to_string()))
    });
    ProbedVersion {
        exit_zero: true,
        version,
    }
}

fn resolve_af_installed_state(
    data_dir: &Path,
    probe_env: &SetupProbeEnv,
) -> Result<PathBuf, AfInvokeError> {
    if !probe_env.use_enriched_home_dirs {
        let home_str = probe_env.home.to_string_lossy();
        let fallback_sr = if fs::symlink_metadata(data_dir.join("tools.lock.json")).is_err() {
            default_xdg_af_state_root_if_locked_from(None, Some(&home_str))
        } else {
            None
        };
        return resolve_af_executable_with_env(data_dir, None, None, fallback_sr.as_deref());
    }
    resolve_af_executable_with_default_xdg(data_dir, None)
}

fn is_af_installed(data_dir: &Path, probe_env: &SetupProbeEnv) -> bool {
    resolve_af_installed_state(data_dir, probe_env).is_ok()
}

pub fn query_af_active_runs(data_dir: &Path, probe_env: &SetupProbeEnv) -> AfActiveRunsState {
    match resolve_af_installed_state(data_dir, probe_env) {
        Ok(_) => {}
        Err(err) if err.code == "tools_lock_missing" => return AfActiveRunsState::Count(0),
        Err(_) => return AfActiveRunsState::Unknown,
    }
    read_projection_active_run_count(data_dir)
}

pub fn read_projection_active_run_count(data_dir: &Path) -> AfActiveRunsState {
    let reader = ProjectionReader::for_data_dir(data_dir);
    let Some(conn) = reader.open_readonly() else {
        return AfActiveRunsState::Unknown;
    };
    if !reader.is_initialized() {
        return AfActiveRunsState::Unknown;
    }
    let Ok(mut stmt) = conn.prepare("SELECT desired, card_state, row_json FROM runs") else {
        return AfActiveRunsState::Unknown;
    };
    let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, Option<String>>(0)?.unwrap_or_default(),
            r.get::<_, Option<String>>(1)?.unwrap_or_default(),
            r.get::<_, Option<String>>(2)?.unwrap_or_default(),
        ))
    }) else {
        return AfActiveRunsState::Unknown;
    };
    let mut active = 0usize;
    for row_res in rows {
        let Ok((desired, card_state, row_json)) = row_res else {
            return AfActiveRunsState::Unknown;
        };
        if is_live_projection_run(&desired, &card_state, &row_json) {
            active = active.saturating_add(1);
        }
    }
    AfActiveRunsState::Count(active)
}

fn is_live_projection_run(desired: &str, card_state: &str, row_json: &str) -> bool {
    let desired_trimmed = desired.trim();
    if !desired_trimmed.is_empty() {
        return desired_trimmed != "done" && desired_trimmed != "aborted";
    }
    if let Ok(val) = serde_json::from_str::<Value>(row_json) {
        if let Some(d) = val.get("desired").and_then(Value::as_str) {
            return d != "done" && d != "aborted";
        }
        if let Some(cs) = val.get("card_state").and_then(Value::as_str) {
            return !matches!(cs, "DONE" | "MERGED" | "CANCELLED");
        }
    }
    let card_trimmed = card_state.trim();
    if !card_trimmed.is_empty() {
        return !matches!(card_trimmed, "DONE" | "MERGED" | "CANCELLED");
    }
    true
}

async fn list_af_project_roots(
    data_dir: &Path,
    probe_env: &SetupProbeEnv,
    publish_credential: Option<&PublishCredentialHandle>,
) -> Option<Vec<String>> {
    let argv = vec!["project".to_string(), "list".to_string()];
    let opts = AfInvokeOptions {
        home_dir: data_dir,
        cwd: data_dir,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: None,
        kill_grace_override: None,
        state_root_override: None,
        publish_credential,
    };
    let res = if !probe_env.use_enriched_home_dirs {
        let home_str = probe_env.home.to_string_lossy();
        let fallback_sr = if fs::symlink_metadata(data_dir.join("tools.lock.json")).is_err() {
            default_xdg_af_state_root_if_locked_from(None, Some(&home_str))
        } else {
            None
        };
        invoke_af_with_env(opts, None, fallback_sr.as_deref()).await
    } else {
        invoke_af_with_options(opts).await
    };
    let out = res.ok()?;
    if out.timed_out || out.code != Some(0) {
        return None;
    }
    parse_af_project_list_roots(&out.stdout)
}

pub fn parse_af_project_list_roots(stdout: &str) -> Option<Vec<String>> {
    let parsed: Value = serde_json::from_str(stdout.trim()).ok()?;
    let arr = parsed.get("projects")?.as_array()?;
    let mut roots = Vec::with_capacity(arr.len());
    for item in arr {
        if let Some(raw_path) = item
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            roots.push(raw_path.to_string());
        }
    }
    Some(roots)
}

pub fn canonicalize_root_path(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    if let Ok(canon) = fs::canonicalize(trimmed) {
        return strip_trailing_separators(&canon.to_string_lossy());
    }
    strip_trailing_separators(trimmed)
}

fn strip_trailing_separators(path: &str) -> String {
    let mut s = path;
    while s.len() > 1 && (s.ends_with('/') || s.ends_with('\\')) {
        s = &s[..s.len() - 1];
    }
    s.to_string()
}

pub fn diff_reinstall_roots(listed_paths: &[String], completed_roots: &[String]) -> Vec<String> {
    let completed: HashSet<String> = completed_roots
        .iter()
        .map(|p| canonicalize_root_path(p))
        .filter(|p| !p.is_empty())
        .collect();
    let mut seen = HashSet::new();
    let mut remaining = Vec::new();
    for raw in listed_paths {
        let canon = canonicalize_root_path(raw);
        if canon.is_empty() || completed.contains(&canon) {
            continue;
        }
        if seen.insert(canon.clone()) {
            remaining.push(canon);
        }
    }
    remaining
}

fn store_path(data_dir: &Path) -> PathBuf {
    data_dir.join(PROVIDER_UPDATES_FILE_NAME)
}

fn read_store_unlocked(data_dir: &Path) -> ProviderUpdatesStore {
    let path = store_path(data_dir);
    let Ok(raw) = fs::read_to_string(path) else {
        return ProviderUpdatesStore::default();
    };
    serde_json::from_str(&raw).unwrap_or_default()
}

fn write_store_unlocked(data_dir: &Path, store: &ProviderUpdatesStore) -> std::io::Result<()> {
    fs::create_dir_all(data_dir)?;
    let encoded = serde_json::to_vec_pretty(store).map_err(std::io::Error::other)?;
    let seq = TMP_FILE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = data_dir.join(format!(
        ".{PROVIDER_UPDATES_FILE_NAME}.{}.{seq}.tmp",
        std::process::id()
    ));
    fs::write(&tmp, &encoded)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600));
    }
    fs::rename(&tmp, store_path(data_dir))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{CliInstallMethod, OfficialVersionSource};
    use http_body_util::BodyExt;

    fn base_input() -> ProviderUpdateDecisionInput {
        ProviderUpdateDecisionInput {
            spec: SupportedProvider::Claude.descriptor().cli_update,
            requested_by_human: true,
            host_mode: HostMode::Normal,
            estop_active: false,
            provider_disabled: false,
            installed: true,
            install_method_supported: true,
            install_update_argv: &["update"],
            update_in_progress: false,
            af_active_runs: AfActiveRunsState::Count(0),
            running_provider_turns: 0,
        }
    }

    fn fake_target(bin: &Path) -> InstalledCliTarget {
        InstalledCliTarget {
            raw_path: bin.to_path_buf(),
            normalized_raw_path: bin.to_path_buf(),
            resolved_path: bin.to_path_buf(),
            canonical_path_str: bin.display().to_string(),
            install_method: CliInstallMethod::Native,
            install_method_supported: true,
            channel: "stable",
            update_argv: &["update"],
            version_source: OfficialVersionSource::None,
            min_compatible_version: Some("1.0.0"),
            max_compatible_major: None,
        }
    }

    #[test]
    fn decision_follows_exact_priority_order_including_unsupported_install_method() {
        let mut inp = ProviderUpdateDecisionInput {
            spec: SupportedProvider::Claude.descriptor().cli_update,
            requested_by_human: false,
            host_mode: HostMode::BootHold,
            estop_active: true,
            provider_disabled: true,
            installed: false,
            install_method_supported: false,
            install_update_argv: &[],
            update_in_progress: true,
            af_active_runs: AfActiveRunsState::Unknown,
            running_provider_turns: 3,
        };
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::SkipNotRequested
        );

        inp.requested_by_human = true;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::SkipBootHold
        );

        inp.host_mode = HostMode::Normal;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::SkipEstopActive
        );

        inp.estop_active = false;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::SkipProviderDisabled
        );

        inp.provider_disabled = false;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::SkipNotInstalled
        );

        inp.installed = true;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::SkipUnsupportedInstallMethod
        );

        inp.install_method_supported = true;
        inp.install_update_argv = &["update"];
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::DeferUpdateInProgress
        );

        inp.update_in_progress = false;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::DeferAfRunActive
        );

        inp.af_active_runs = AfActiveRunsState::Count(2);
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::DeferAfRunActive
        );

        inp.af_active_runs = AfActiveRunsState::Count(0);
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::DeferProviderTurnRunning
        );

        inp.running_provider_turns = 0;
        assert_eq!(
            decide_provider_update(&inp),
            ProviderUpdateDecision::Run { argv: &["update"] }
        );
    }

    #[test]
    fn decision_table_applies_uniformly_to_all_three_providers() {
        for provider in SupportedProvider::ALL {
            let mut inp = base_input();
            inp.spec = provider.descriptor().cli_update;
            assert_eq!(
                decide_provider_update(&inp),
                ProviderUpdateDecision::Run { argv: &["update"] }
            );
        }
    }

    #[tokio::test]
    async fn rejection_envelopes_use_defer_reason_and_never_reason() {
        let cases = [
            (
                ProviderUpdateDecision::SkipBootHold,
                StatusCode::CONFLICT,
                "host_boot_hold",
                None,
            ),
            (
                ProviderUpdateDecision::SkipEstopActive,
                StatusCode::FORBIDDEN,
                "estop_active",
                None,
            ),
            (
                ProviderUpdateDecision::SkipProviderDisabled,
                StatusCode::CONFLICT,
                "provider_disabled",
                None,
            ),
            (
                ProviderUpdateDecision::SkipNotInstalled,
                StatusCode::CONFLICT,
                "provider_not_installed",
                None,
            ),
            (
                ProviderUpdateDecision::SkipUnsupportedInstallMethod,
                StatusCode::CONFLICT,
                "provider_update_unsupported",
                None,
            ),
            (
                ProviderUpdateDecision::DeferUpdateInProgress,
                StatusCode::CONFLICT,
                "provider_update_in_progress",
                None,
            ),
            (
                ProviderUpdateDecision::DeferAfRunActive,
                StatusCode::CONFLICT,
                "provider_update_deferred",
                Some("af_run_active"),
            ),
            (
                ProviderUpdateDecision::DeferProviderTurnRunning,
                StatusCode::CONFLICT,
                "provider_update_deferred",
                Some("provider_turn_running"),
            ),
        ];

        for (decision, expected_status, expected_code, expected_defer) in cases {
            let resp = decision_rejection_response(decision, None, true).expect("response");
            assert_eq!(resp.status(), expected_status);
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let val: Value = serde_json::from_slice(&bytes).expect("json");
            let err_obj = val["error"].as_object().expect("error object");
            assert_eq!(
                err_obj.get("code").and_then(Value::as_str),
                Some(expected_code)
            );
            assert!(err_obj.get("reason").is_none());
            assert_eq!(
                err_obj.get("deferReason").and_then(Value::as_str),
                expected_defer
            );
        }
    }

    #[test]
    fn tail_detail_redacts_secrets_and_caps_at_4kib() {
        let prefix = "a".repeat(6000);
        let raw = format!("{prefix}\ntoken=sk-ant-api03-secretvalue1234567890abcdef\ndone");
        let detail = format_redacted_tail_detail(&raw);
        assert!(detail.len() <= MAX_DETAIL_BYTES);
        assert!(!detail.contains("sk-ant-api03-secretvalue"));
        assert!(detail.contains("REDACTED"));
        assert!(detail.ends_with("done"));
    }

    #[test]
    fn persisted_entry_distinguishes_null_and_empty_reinstall_roots() {
        let absent: ProviderUpdatePersistedEntry = serde_json::from_str("{}").expect("absent");
        assert_eq!(absent.af_reinstall_roots, Some(Vec::new()));
        assert!(!absent.af_reinstall_needed());

        let null_roots: ProviderUpdatePersistedEntry =
            serde_json::from_str(r#"{"afReinstallRoots":null}"#).expect("null");
        assert_eq!(null_roots.af_reinstall_roots, None);
        assert!(null_roots.af_reinstall_needed());

        let non_empty: ProviderUpdatePersistedEntry =
            serde_json::from_str(r#"{"afReinstallRoots":["/repoA"]}"#).expect("non-empty");
        assert_eq!(non_empty.af_reinstall_roots, Some(vec!["/repoA".into()]));
        assert!(non_empty.af_reinstall_needed());
    }

    #[test]
    fn stale_active_update_recovers_once_and_not_overwritten_on_second_restart() {
        let dir = std::env::temp_dir().join(format!(
            "af-provider-update-recover-{}",
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let mgr = ProviderUpdateManager::new();
        mgr.record_active_update(
            &dir,
            SupportedProvider::Claude,
            ActiveUpdateRecord {
                started_at: "2026-12-12T00:00:00Z".to_string(),
                before_version: Some("1.0.0".to_string()),
                trigger: Some(ProviderCliUpdateTrigger::Manual),
                target_version: Some("1.1.0".to_string()),
                executable_path: Some("/tmp/bin/claude".to_string()),
            },
        );
        mgr.recover_stale_active_updates(&dir);
        let after_first = mgr.read_entry(&dir, SupportedProvider::Claude);
        assert!(after_first.active_update.is_none());
        let first_last = after_first.last_update.clone().expect("recovered last");
        assert_eq!(first_last.outcome, UpdateOutcome::Failed);
        assert_eq!(
            first_last.outcome_detail,
            Some(ProviderCliUpdateOutcomeDetail::ServerRestarted)
        );
        assert_eq!(
            first_last.failure_class,
            Some(ProviderCliUpdateFailureClass::Uncertain)
        );
        assert_eq!(first_last.before_version.as_deref(), Some("1.0.0"));
        assert_eq!(first_last.after_version, None);
        assert_eq!(first_last.exit_code, None);
        assert_eq!(first_last.detail, "server_restarted");
        assert!(!first_last.finished_at.is_empty());

        std::thread::sleep(Duration::from_millis(10));
        mgr.recover_stale_active_updates(&dir);
        let after_second = mgr.read_entry(&dir, SupportedProvider::Claude);
        assert_eq!(after_second.last_update, Some(first_last));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canonicalize_and_diff_handles_symlinks_and_trailing_slashes() {
        let root =
            std::env::temp_dir().join(format!("af-provider-update-canon-{}", uuid::Uuid::new_v4()));
        let real_a = root.join("real-a");
        let real_b = root.join("real-b");
        fs::create_dir_all(&real_a).expect("mkdir a");
        fs::create_dir_all(&real_b).expect("mkdir b");
        #[cfg(unix)]
        {
            let link_a = root.join("link-a");
            std::os::unix::fs::symlink(&real_a, &link_a).expect("symlink");
            let listed = vec![
                format!("{}/", link_a.display()),
                format!("{}/", real_b.display()),
            ];
            let completed = vec![format!("{}///", real_a.display())];
            let remaining = diff_reinstall_roots(&listed, &completed);
            assert_eq!(
                remaining,
                vec![canonicalize_root_path(&real_b.display().to_string())]
            );
        }
        assert_eq!(
            canonicalize_root_path("/nonexistent/repo///"),
            "/nonexistent/repo"
        );
        assert_eq!(canonicalize_root_path("/"), "/");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn tail_utf8_bytes_handles_multibyte_utf8_in_lookback_window() {
        for pad in 0..48usize {
            let mut raw = String::new();
            raw.push_str(&"x".repeat(pad));
            raw.push_str(&"한글진행상태⠋━✔".repeat(120));
            raw.push_str("sk-ant-api03-secretvalue1234567890abcdef");
            raw.push_str(&"⠋-[OK]한글로그".repeat(300));
            assert!(raw.len() > MAX_DETAIL_BYTES);
            let out = format_redacted_tail_detail(&raw);
            assert!(out.len() <= MAX_DETAIL_BYTES);
            assert!(out.is_char_boundary(0));
            assert!(!out.contains("secretvalue1234567890abcdef"));
        }
    }

    #[test]
    fn active_update_slot_guard_clears_slot_and_notifies_on_drop() {
        let manager = Arc::new(ProviderUpdateManager::new());
        let (stop_tx, _stop_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        {
            let mut guard = manager
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.active_updates[SupportedProvider::Claude.ordinal()] = Some(ActiveUpdateSlot {
                stop_tx: Some(stop_tx),
                done_rx: Some(done_rx),
            });
        }
        let slot_guard = ActiveUpdateSlotGuard::new(
            Arc::clone(&manager),
            SupportedProvider::Claude,
            None,
            done_tx,
        );
        assert!(manager.is_provider_updating(SupportedProvider::Claude));
        let mut waiter = {
            let mut guard = manager
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.active_updates[SupportedProvider::Claude.ordinal()]
                .as_mut()
                .expect("slot")
                .done_rx
                .take()
                .expect("waiter")
        };
        drop(slot_guard);
        assert!(!manager.is_provider_updating(SupportedProvider::Claude));
        assert!(waiter.try_recv().is_ok());
    }

    #[tokio::test]
    async fn post_reserve_estop_recheck_returns_403_and_clears_slot() {
        let root = std::env::temp_dir().join(format!(
            "af-provider-update-estop-recheck-{}",
            uuid::Uuid::new_v4()
        ));
        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let log_file = root.join("invocations.log");
        let bin = bin_dir.join("claude");
        fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
                log_file.display()
            ),
        )
        .expect("write fake cli");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        let db = Arc::new(DeskDb::open(&root.join("desk.sqlite"), None).expect("open db"));
        let setup_cache = Arc::new(SetupStatusCache::default());
        let manager = Arc::new(ProviderUpdateManager::new());

        let (stop_tx, stop_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        {
            let mut guard = manager
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.active_updates[SupportedProvider::Claude.ordinal()] = Some(ActiveUpdateSlot {
                stop_tx: Some(stop_tx),
                done_rx: Some(done_rx),
            });
        }
        let slot_guard = ActiveUpdateSlotGuard::new(
            Arc::clone(&manager),
            SupportedProvider::Claude,
            None,
            done_tx,
        );
        assert!(manager.is_provider_updating(SupportedProvider::Claude));

        db.set_estop(true).expect("enable estop");

        let probe_env =
            SetupProbeEnv::for_isolated_path(bin_dir, root.clone(), Duration::from_secs(5));
        let resp = manager
            .finalize_reserved_update(
                StartUpdateRequest {
                    provider: SupportedProvider::Claude,
                    db: &db,
                    data_dir: &root,
                    host_mode: HostMode::Normal,
                    setup_cache: &setup_cache,
                    publish_credential: None,
                    csp_host: None,
                    skip_csp: true,
                },
                fake_target(&bin),
                SupportedProvider::Claude
                    .descriptor()
                    .cli_update
                    .update_argv,
                probe_env,
                stop_rx,
                slot_guard,
            )
            .await;

        assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        let body = resp.into_body().collect().await.expect("body").to_bytes();
        let json: serde_json::Value = serde_json::from_slice(&body).expect("json");
        assert_eq!(json["error"]["code"], "estop_active");
        assert!(!manager.is_provider_updating(SupportedProvider::Claude));
        assert!(!store_path(&root).exists());
        assert!(!log_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn execute_update_task_rechecks_estop_before_spawn() {
        let root = std::env::temp_dir().join(format!(
            "af-provider-update-task-estop-{}",
            uuid::Uuid::new_v4()
        ));
        let bin_dir = root.join("bin");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        let log_file = root.join("invocations.log");
        let bin = bin_dir.join("claude");
        fs::write(
            &bin,
            format!(
                "#!/bin/sh\necho \"$@\" >> \"{}\"\nexit 0\n",
                log_file.display()
            ),
        )
        .expect("write fake cli");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        }

        let db = Arc::new(DeskDb::open(&root.join("desk.sqlite"), None).expect("open db"));
        let setup_cache = Arc::new(SetupStatusCache::default());
        let manager = Arc::new(ProviderUpdateManager::new());
        let (stop_tx, stop_rx) = oneshot::channel();
        let (done_tx, done_rx) = oneshot::channel();
        {
            let mut guard = manager
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard.active_updates[SupportedProvider::Claude.ordinal()] = Some(ActiveUpdateSlot {
                stop_tx: Some(stop_tx),
                done_rx: Some(done_rx),
            });
        }
        let slot_guard = ActiveUpdateSlotGuard::new(
            Arc::clone(&manager),
            SupportedProvider::Claude,
            None,
            done_tx,
        );
        manager.record_active_update(
            &root,
            SupportedProvider::Claude,
            ActiveUpdateRecord {
                started_at: "2026-12-12T00:00:00Z".to_string(),
                before_version: Some("1.0.0".to_string()),
                trigger: Some(ProviderCliUpdateTrigger::Manual),
                target_version: None,
                executable_path: Some(bin.display().to_string()),
            },
        );
        db.set_estop(true).expect("enable estop");

        manager
            .execute_update_task(UpdateTaskParams {
                db: Arc::clone(&db),
                provider: SupportedProvider::Claude,
                target: fake_target(&bin),
                argv: SupportedProvider::Claude
                    .descriptor()
                    .cli_update
                    .update_argv,
                probe_env: SetupProbeEnv::for_isolated_path(
                    bin_dir.clone(),
                    root.clone(),
                    Duration::from_secs(5),
                ),
                data_dir: root.clone(),
                setup_cache,
                publish_credential: None,
                host_mode_handle: None,
                started_at: "2026-12-12T00:00:00Z".to_string(),
                trigger: ProviderCliUpdateTrigger::Manual,
                target_version: None,
                before_version: Some("1.0.0".to_string()),
                timeout: Duration::from_secs(10),
                stop_rx,
                slot_guard,
            })
            .await;

        assert!(!manager.is_provider_updating(SupportedProvider::Claude));
        assert!(!log_file.exists());
        let entry = manager.read_entry(&root, SupportedProvider::Claude);
        assert!(entry.active_update.is_none());
        let last = entry.last_update.expect("last update");
        assert_eq!(last.outcome, UpdateOutcome::Failed);
        assert_eq!(
            last.outcome_detail,
            Some(ProviderCliUpdateOutcomeDetail::EstopActive)
        );
        assert_eq!(
            last.failure_class,
            Some(ProviderCliUpdateFailureClass::Uncertain)
        );
        assert_eq!(last.detail, "estop_active");

        let probe_env =
            SetupProbeEnv::for_isolated_path(bin_dir.clone(), root.clone(), Duration::from_secs(5));
        for (body, expected) in [
            (
                "#!/bin/sh\necho 'Update available: 1.7.0 (current: 1.6.7)'\necho 'agy 1.6.7'\n",
                Some("1.6.7"),
            ),
            (
                "#!/bin/sh\necho 'mise WARN 2026.1.0 is outdated'\necho 'agy 1.6.7'\n",
                Some("1.6.7"),
            ),
            (
                "#!/bin/sh\necho 'A new version 1.7.0 is available.'\n",
                None,
            ),
            ("#!/bin/sh\necho 'mise WARN 2026.1.0 is outdated'\n", None),
        ] {
            let ver_bin = bin_dir.join("noisy-cli");
            fs::write(&ver_bin, body).expect("write noisy cli");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&ver_bin, fs::Permissions::from_mode(0o755))
                    .expect("chmod noisy cli");
            }
            let probed = probe_update_version_checked(&ver_bin, &probe_env).await;
            assert!(probed.exit_zero);
            assert_eq!(probed.version.as_deref(), expected, "body={body:?}");
        }
        let _ = fs::remove_dir_all(&root);
    }
}
