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

use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, default_xdg_af_state_root_if_locked_from, invoke_af_with_env,
    invoke_af_with_options, resolve_af_executable_with_default_xdg, resolve_af_executable_with_env,
};
pub use crate::provider_update::lookup::{
    DEFAULT_LOOKUP_FAILURE_BACKOFF_BASE_MS, DEFAULT_LOOKUP_FAILURE_BACKOFF_MAX_MS,
    DEFAULT_LOOKUP_SUCCESS_TTL_MS, LatestVersionSnapshot, LookupCacheConfig, LookupCacheKey,
    LookupClock, ManualLookupClock, OfficialLookupCache, RemoteReleaseMetadata, SystemLookupClock,
    TestRegistryOverride, fetch_official_release_metadata, resolve_snapshot_from_remote,
};
pub use crate::provider_update::registry::{
    AGY_INSTALL_METHODS, CLAUDE_INSTALL_METHODS, CODEX_INSTALL_METHODS, CliUpdateDescriptor,
    CliUpdateRegistry, InstalledCliTarget, detect_install_method, inspect_installed_cli_target,
    is_same_install_target, resolve_install_policy,
};
pub use crate::provider_update::verdict::{
    UpdateVerdict, UpdateVerdictInput, evaluate_update_verdict, verdict_for_estop,
    verdict_for_server_restarted, verdict_for_spawn_failed, verdict_for_timeout,
};
pub use crate::provider_update::version::{
    ParsedCliVersion, compare_cli_versions, is_version_compatible, normalize_cli_version,
    parse_cli_version_from_output, parse_strict_cli_version,
};
use crate::providers::drivers::{
    ProcessGroupGuard, apply_isolated_env_clear, isolated_bin_dir_from_env,
    reap_child_process_group,
};
use crate::providers::{CliUpdateSpec, SupportedProvider};
use crate::publish_credential::{PublishCredentialHandle, strip_publish_credential_env};
use crate::routes_batch1::run_db;
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::session_runner::pgid_reap_grace_duration;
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
            "Desk emergency stop is active.",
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

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoUpdatePersistedState {
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub first_seen_published_at: Option<String>,
    #[serde(default)]
    pub scheduled_after: Option<String>,
    #[serde(default)]
    pub retry_count: u32,
    #[serde(default)]
    pub last_failure_class: Option<ProviderCliUpdateFailureClass>,
    #[serde(default)]
    pub next_retry_at: Option<String>,
    #[serde(default)]
    pub auto_paused_reason: Option<String>,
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
    done_tx: Option<oneshot::Sender<()>>,
    armed: bool,
}

impl ActiveUpdateSlotGuard {
    fn new(
        manager: Arc<ProviderUpdateManager>,
        provider: SupportedProvider,
        done_tx: oneshot::Sender<()>,
    ) -> Self {
        Self {
            manager,
            provider,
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
            self.manager.clear_active_slot(self.provider);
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
    running_turns: [usize; SupportedProvider::ALL.len()],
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
    lookup_cache: Arc<OfficialLookupCache>,
    registry_override: Mutex<Option<TestRegistryOverride>>,
    cached_summaries: Mutex<BTreeMap<String, CachedProviderCliSummary>>,
}

impl Default for ProviderUpdateManager {
    fn default() -> Self {
        Self::new()
    }
}

impl ProviderUpdateManager {
    pub fn new() -> Self {
        Self {
            runtime: Mutex::new(RuntimeState::default()),
            store_lock: Mutex::new(()),
            timeout_override: Mutex::new(None),
            lookup_cache: Arc::new(OfficialLookupCache::new()),
            registry_override: Mutex::new(None),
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
                            ProviderCliUpdateCheckStatus::Unavailable => {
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

    pub fn lookup_cache(&self) -> &Arc<OfficialLookupCache> {
        &self.lookup_cache
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_timeout_override(&self, timeout: Option<Duration>) {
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
    pub(crate) fn set_lookup_cache_config_for_test(&self, config: LookupCacheConfig) {
        self.lookup_cache.set_config(config);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn set_lookup_clock_for_test(&self, clock: Arc<dyn LookupClock>) {
        self.lookup_cache.set_clock(clock);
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
        for entry in store.providers.values_mut() {
            if let Some(active) = entry.active_update.take() {
                entry.last_update = Some(LastUpdateRecord {
                    started_at: active.started_at,
                    finished_at: now.clone(),
                    trigger: active.trigger,
                    target_version: active.target_version,
                    outcome: verdict.outcome,
                    outcome_detail: Some(verdict.outcome_detail),
                    failure_class: verdict.failure_class,
                    before_version: active.before_version,
                    after_version: None,
                    exit_code: None,
                    detail: "server_restarted".to_string(),
                });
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
                        fetch_official_release_metadata(&pid, &tgt, &penv, ov.as_ref(), &clock_impl)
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

    pub async fn lookup_latest_version(
        &self,
        provider: SupportedProvider,
        data_dir: &Path,
        setup_cache: &SetupStatusCache,
    ) -> LatestVersionSnapshot {
        let probe_env = setup_cache.probe_env(data_dir);
        let desc = provider.descriptor();
        let descriptor = CliUpdateDescriptor {
            id: desc.id.to_string(),
            binary_name: desc.binary_name.to_string(),
            spec: desc.cli_update,
        };
        self.lookup_latest_version_for_descriptor(&descriptor, &probe_env, true)
            .await
    }

    pub async fn get_status(
        &self,
        provider: SupportedProvider,
        data_dir: &Path,
        setup_cache: &SetupStatusCache,
        publish_credential: Option<&PublishCredentialHandle>,
    ) -> ProviderUpdateStatusResponse {
        let probe_env = setup_cache.probe_env(data_dir);
        let desc = provider.descriptor();
        let descriptor = CliUpdateDescriptor {
            id: desc.id.to_string(),
            binary_name: desc.binary_name.to_string(),
            spec: desc.cli_update,
        };
        let snapshot = self
            .lookup_latest_version_for_descriptor(&descriptor, &probe_env, true)
            .await;

        let mut entry = self.read_entry(data_dir, provider);
        if entry.af_reinstall_roots.is_none()
            && let Some(listed) =
                list_af_project_roots(data_dir, &probe_env, publish_credential).await
        {
            entry = self.fill_pending_reinstall_roots(data_dir, provider, &listed);
        }

        let state = if self.is_provider_updating(provider) {
            ProviderCliUpdateState::Updating
        } else {
            ProviderCliUpdateState::Idle
        };

        let af_reinstall_needed = entry.af_reinstall_needed();
        ProviderUpdateStatusResponse {
            provider: provider.id().to_string(),
            installed: snapshot.installed,
            current_version: snapshot.current_version,
            latest_version: snapshot.latest_version,
            new_version_available: snapshot.new_version_available,
            check_status: Some(snapshot.check_status),
            latest_published_at: snapshot.latest_published_at,
            checked_at: snapshot.checked_at,
            install_method: snapshot.install_method,
            executable_path: snapshot.executable_path,
            state,
            last_update: entry.last_update,
            af_reinstall_needed,
            af_reinstall_roots: entry.af_reinstall_roots,
            auto_update: None,
            post_update_check: entry.post_update_check,
        }
    }

    pub async fn start_update(
        self: &Arc<Self>,
        req: StartUpdateRequest<'_>,
    ) -> Response<Full<Bytes>> {
        let probe_env = req.setup_cache.probe_env(req.data_dir);
        let estop_active = run_db(req.db, |db| {
            Ok(crate::policy_shadow::read_estop_fail_closed(db))
        })
        .await
        .unwrap_or(true);
        let disabled_list = read_disabled_providers(req.data_dir);
        let provider_disabled = is_provider_disabled(req.provider.id(), &disabled_list);
        let desc = req.provider.descriptor();
        let target = inspect_installed_cli_target(desc.binary_name, &desc.cli_update, &probe_env);
        let installed = target.is_some();
        let install_method_supported = target.as_ref().is_some_and(|t| t.install_method_supported);
        let install_update_argv = target.as_ref().map(|t| t.update_argv).unwrap_or(&[]);
        let af_active_runs = query_af_active_runs(req.data_dir, &probe_env);

        let (decision, reserved) = {
            let mut guard = self
                .runtime
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let idx = req.provider.ordinal();
            let input = ProviderUpdateDecisionInput {
                spec: desc.cli_update,
                requested_by_human: true,
                host_mode: req.host_mode,
                estop_active,
                provider_disabled,
                installed,
                install_method_supported,
                install_update_argv,
                update_in_progress: guard.active_updates[idx].is_some(),
                af_active_runs,
                running_provider_turns: guard.running_turns[idx],
            };
            let decision = decide_provider_update(&input);
            if matches!(decision, ProviderUpdateDecision::Run { .. }) {
                let (stop_tx, stop_rx) = oneshot::channel();
                let (done_tx, done_rx) = oneshot::channel();
                guard.active_updates[idx] = Some(ActiveUpdateSlot {
                    stop_tx: Some(stop_tx),
                    done_rx: Some(done_rx),
                });
                (decision, Some((stop_rx, done_tx)))
            } else {
                (decision, None)
            }
        };
        let reserved = reserved.map(|(stop_rx, done_tx)| {
            (
                stop_rx,
                ActiveUpdateSlotGuard::new(Arc::clone(self), req.provider, done_tx),
            )
        });

        let argv = match decision {
            ProviderUpdateDecision::Run { argv } => argv,
            other => {
                return decision_rejection_response(other, req.csp_host, req.skip_csp)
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

    async fn estop_or_stop_before_spawn(
        db: &Arc<DeskDb>,
        stop_rx: &mut oneshot::Receiver<StopReason>,
    ) -> Option<StopReason> {
        if let Ok(reason) = stop_rx.try_recv() {
            return Some(reason);
        }
        let estop_active = run_db(db, |d| Ok(crate::policy_shadow::read_estop_fail_closed(d)))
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
        let outcome = match Self::estop_or_stop_before_spawn(&params.db, &mut params.stop_rx).await
        {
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
                self.finish_persisted_update(&params.data_dir, params.provider, record, None, None);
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
                self.finish_persisted_update(&params.data_dir, params.provider, record, None, None);
            }
            SubprocessResult::SpawnFailed { message } => {
                let verdict = verdict_for_spawn_failed(&message);
                let pause_reason = (verdict.failure_class
                    == Some(ProviderCliUpdateFailureClass::Permanent))
                .then(|| verdict.outcome_detail.as_str().to_string());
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
                self.finish_persisted_update(
                    &params.data_dir,
                    params.provider,
                    record,
                    None,
                    pause_reason,
                );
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

                let pause_reason = (verdict.failure_class
                    == Some(ProviderCliUpdateFailureClass::Permanent))
                .then(|| verdict.outcome_detail.as_str().to_string());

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
                            checked_at: Some(record.finished_at.clone()),
                        },
                    );
                }
                self.finish_persisted_update(
                    &params.data_dir,
                    params.provider,
                    record,
                    reinstall_update,
                    pause_reason,
                );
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

    fn clear_active_slot(&self, provider: SupportedProvider) {
        let mut guard = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.active_updates[provider.ordinal()] = None;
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
        entry.active_update = Some(active);
        let snapshot = entry.clone();
        let _ = write_store_unlocked(data_dir, &store);
        snapshot
    }

    fn finish_persisted_update(
        &self,
        data_dir: &Path,
        provider: SupportedProvider,
        record: LastUpdateRecord,
        reinstall_update: Option<Option<Vec<String>>>,
        permanent_pause_reason: Option<String>,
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
        entry.active_update = None;
        entry.last_update = Some(record);
        if let Some(reason) = permanent_pause_reason {
            let state = entry
                .auto_update_state
                .get_or_insert_with(AutoUpdatePersistedState::default);
            state.auto_paused_reason = Some(reason);
        }
        if let Some(roots_opt) = reinstall_update {
            entry.completed_reinstall_roots.clear();
            entry.af_reinstall_roots = roots_opt.map(|roots| diff_reinstall_roots(&roots, &[]));
        }
        let _ = write_store_unlocked(data_dir, &store);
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

struct ClockAdapter(Arc<OfficialLookupCache>);

impl LookupClock for ClockAdapter {
    fn now_ms(&self) -> i64 {
        self.0.get_clock_now_ms()
    }
}

impl OfficialLookupCache {
    pub(crate) fn get_clock_now_ms(&self) -> i64 {
        self.clock_now_ms()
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
    let first_line = run
        .stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty());
    let version = first_line.and_then(|line| {
        parse_version(line)
            .or_else(|| parse_cli_version_from_output(line).map(|v| v.canonical()))
            .or_else(|| Some(line.to_string()))
    });
    ProbedVersion {
        exit_zero: true,
        version,
    }
}

fn resolve_af_installed_state(
    data_dir: &Path,
    probe_env: &SetupProbeEnv,
) -> Result<PathBuf, crate::features::af_cli::cli::AfInvokeError> {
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
        let slot_guard =
            ActiveUpdateSlotGuard::new(Arc::clone(&manager), SupportedProvider::Claude, done_tx);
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
        let slot_guard =
            ActiveUpdateSlotGuard::new(Arc::clone(&manager), SupportedProvider::Claude, done_tx);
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
        let slot_guard =
            ActiveUpdateSlotGuard::new(Arc::clone(&manager), SupportedProvider::Claude, done_tx);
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
                    bin_dir,
                    root.clone(),
                    Duration::from_secs(5),
                ),
                data_dir: root.clone(),
                setup_cache,
                publish_credential: None,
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
        let _ = fs::remove_dir_all(&root);
    }
}
