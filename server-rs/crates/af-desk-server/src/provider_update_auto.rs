use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicI64, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::params;
use af_desk_db::{
    DeskDb, read_owner_autonomy_cap, read_provider_allowlist, read_settings_json,
    read_unattended_autonomy_cap,
};
use af_protocol::host_mode::HostMode;
use af_protocol::provider_cli_update::{
    ProviderCliAutoUpdateStatus, ProviderCliPostUpdateCheck, ProviderCliPostUpdateCheckStatus,
    ProviderCliUpdateCheckStatus, ProviderCliUpdateFailureClass, ProviderCliUpdateOutcome,
    ProviderCliUpdateOutcomeDetail, ProviderCliUpdateTrigger,
};
use bytes::Bytes;
use chrono::{DateTime, SecondsFormat, TimeZone, Utc};
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::agent_instructions::discover_agent_skills_with_overrides;
use crate::model_discovery::ChildDiscoveryEnv;
use crate::provider_update::{AfActiveRunsState, provider_update_in_progress_response};
use crate::providers::claude_auth::parse_claude_auth_status;
use crate::providers::drivers::resolve_account_env_for_spec;
use crate::providers::{DiscoveryContext, SupportedProvider};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::setup_status::{
    SetupProbeEnv, find_executable, parse_codex_login, run_account_cli_command, run_cli_command,
};

pub const AUTO_UPDATE_SOAK_WINDOW_SECS: i64 = 86_400;
pub const AUTO_UPDATE_RETRY_BACKOFF_SECS: i64 = 86_400;
pub const AUTO_UPDATE_MAX_RETRIES: u32 = 1;
pub const MIN_PLAUSIBLE_EPOCH_SECS: i64 = 1_577_836_800;
pub const MAX_AUDIT_ENTRIES: usize = 100;
pub const MAX_UNEXPLAINED_FORWARD_WALL_JUMP_SECS: i64 = 3_600;
pub const DEFAULT_AUTH_FLOW_LEASE_SECS: u64 = 300;

pub trait AutoUpdateClock: Send + Sync {
    fn now_wall_secs(&self) -> Option<i64>;
    fn now_monotonic_secs(&self) -> u64;
}

pub struct SystemAutoUpdateClock {
    origin: Instant,
}

impl Default for SystemAutoUpdateClock {
    fn default() -> Self {
        Self {
            origin: Instant::now(),
        }
    }
}

impl AutoUpdateClock for SystemAutoUpdateClock {
    fn now_wall_secs(&self) -> Option<i64> {
        let dur = SystemTime::now().duration_since(UNIX_EPOCH).ok()?;
        i64::try_from(dur.as_secs()).ok()
    }

    fn now_monotonic_secs(&self) -> u64 {
        self.origin.elapsed().as_secs()
    }
}

pub struct SyntheticAutoUpdateClock {
    wall_secs: Mutex<Option<i64>>,
    monotonic_secs: AtomicU64,
}

impl SyntheticAutoUpdateClock {
    pub fn new(initial_wall_secs: i64) -> Self {
        Self {
            wall_secs: Mutex::new(Some(initial_wall_secs)),
            monotonic_secs: AtomicU64::new(0),
        }
    }

    pub fn set_wall_secs(&self, secs: Option<i64>) {
        let mut guard = self
            .wall_secs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let (Some(prev), Some(next)) = (*guard, secs)
            && next > prev
        {
            self.monotonic_secs
                .fetch_add((next - prev) as u64, Ordering::SeqCst);
        }
        *guard = secs;
    }

    pub fn jump_wall_secs_without_monotonic(&self, delta: i64) {
        let mut guard = self
            .wall_secs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cur) = *guard {
            *guard = cur.checked_add(delta);
        }
    }

    pub fn advance_secs(&self, delta: i64) {
        let mut guard = self
            .wall_secs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cur) = *guard {
            *guard = cur.checked_add(delta);
        }
        if delta > 0 {
            self.monotonic_secs
                .fetch_add(delta as u64, Ordering::SeqCst);
        }
    }

    pub fn regress_wall_secs(&self, delta: i64) {
        let mut guard = self
            .wall_secs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(cur) = *guard {
            *guard = cur.checked_sub(delta.abs());
        }
        self.monotonic_secs.fetch_add(1, Ordering::SeqCst);
    }
}

impl AutoUpdateClock for SyntheticAutoUpdateClock {
    fn now_wall_secs(&self) -> Option<i64> {
        *self
            .wall_secs
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn now_monotonic_secs(&self) -> u64 {
        self.monotonic_secs.load(Ordering::SeqCst)
    }
}

pub fn format_epoch_rfc3339(secs: i64) -> Option<String> {
    Utc.timestamp_opt(secs, 0)
        .single()
        .map(|dt| dt.to_rfc3339_opts(SecondsFormat::Secs, true))
}

pub fn parse_rfc3339_epoch_secs(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp())
}

pub fn evaluate_clock_health(
    now_wall_secs: Option<i64>,
    last_observed_wall_secs: Option<i64>,
    published_at_secs: Option<i64>,
) -> bool {
    let Some(now) = now_wall_secs else {
        return false;
    };
    if now < MIN_PLAUSIBLE_EPOCH_SECS {
        return false;
    }
    if let Some(prev) = last_observed_wall_secs
        && now < prev
    {
        return false;
    }
    if let Some(pub_secs) = published_at_secs
        && (pub_secs < MIN_PLAUSIBLE_EPOCH_SECS || now < pub_secs)
    {
        return false;
    }
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct StableSemver {
    pub major: u64,
    pub minor: u64,
    pub patch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VersionOrder {
    Upgraded,
    Equal,
    Downgraded,
    Unparseable,
}

pub fn parse_stable_semver(raw: &str) -> Option<StableSemver> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let token = trimmed
        .split_whitespace()
        .find(|part| part.chars().any(|c| c.is_ascii_digit()))?;
    let stripped = token
        .trim_start_matches('v')
        .trim_start_matches('V')
        .trim_end_matches(|c: char| !c.is_ascii_alphanumeric() && c != '.' && c != '-' && c != '+');
    if stripped.contains('-') || stripped.contains('+') {
        return None;
    }
    let mut parts = stripped.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next()?.parse::<u64>().ok()?;
    let patch = match parts.next() {
        Some(p) => p.parse::<u64>().ok()?,
        None => 0,
    };
    if parts.next().is_some() {
        return None;
    }
    Some(StableSemver {
        major,
        minor,
        patch,
    })
}

pub fn compare_stable_versions(before: &str, after: &str) -> VersionOrder {
    let (Some(b), Some(a)) = (parse_stable_semver(before), parse_stable_semver(after)) else {
        return VersionOrder::Unparseable;
    };
    match a.cmp(&b) {
        std::cmp::Ordering::Greater => VersionOrder::Upgraded,
        std::cmp::Ordering::Equal => VersionOrder::Equal,
        std::cmp::Ordering::Less => VersionOrder::Downgraded,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BusyDeferReason {
    ApprovalPending,
    AuthInProgress,
    StateUnknown,
}

impl BusyDeferReason {
    pub const fn wire_str(self) -> &'static str {
        match self {
            Self::ApprovalPending => "approval_pending",
            Self::AuthInProgress => "auth_in_progress",
            Self::StateUnknown => "state_unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AutoUpdateCandidateSnapshot {
    pub latest_version: Option<String>,
    pub is_stable: bool,
    pub compatible: bool,
    pub published_at: Option<String>,
    pub checked_at: Option<String>,
    pub check_status: ProviderCliUpdateCheckStatus,
    pub install_method: Option<String>,
    pub install_method_supported: bool,
    pub opt_in_auto_update_supported: bool,
}

impl AutoUpdateCandidateSnapshot {
    pub fn unavailable() -> Self {
        Self {
            latest_version: None,
            is_stable: false,
            compatible: false,
            published_at: None,
            checked_at: None,
            check_status: ProviderCliUpdateCheckStatus::Unavailable,
            install_method: None,
            install_method_supported: true,
            opt_in_auto_update_supported: false,
        }
    }
}

pub trait AutoUpdateCandidateSource: Send + Sync {
    fn fetch_candidate(
        &self,
        provider: SupportedProvider,
        data_dir: &Path,
        current_version: Option<&str>,
    ) -> AutoUpdateCandidateSnapshot;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnifiedUpdateDecisionInput {
    pub trigger: ProviderCliUpdateTrigger,
    pub update_argv: &'static [&'static str],
    pub capability_auto_update_available: bool,
    pub owner_auto_update_enabled: bool,
    pub opt_in_auto_update_supported: bool,
    pub host_mode: HostMode,
    pub estop_active: bool,
    pub provider_disabled: bool,
    pub installed: bool,
    pub install_method_supported: bool,
    pub current_version: Option<String>,
    pub candidate: Option<AutoUpdateCandidateSnapshot>,
    pub now_wall_secs: Option<i64>,
    pub clock_healthy: bool,
    pub auto_paused_reason: Option<String>,
    pub same_target_last_failure_class: Option<ProviderCliUpdateFailureClass>,
    pub same_target_retry_count: u32,
    pub same_target_last_transient_failure_secs: Option<i64>,
    pub update_in_progress: bool,
    pub af_active_runs: AfActiveRunsState,
    pub running_provider_turns: usize,
    pub busy_defer: Option<BusyDeferReason>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnifiedUpdateDecision {
    SkipAutoDisabled,
    SkipBootHold,
    SkipEstopActive,
    SkipProviderDisabled,
    SkipNotInstalled,
    SkipUnsupportedInstallMethod,
    SkipNoEligibleUpgrade,
    SkipClockOrPublishTimeUncertain,
    DeferReleaseSoakPending { next_eligible_at: String },
    SkipAutoPausedOrRetryExhausted,
    DeferRetryBackoff { next_eligible_at: String },
    DeferUpdateInProgress,
    DeferAfRunActive,
    DeferProviderTurnRunning,
    DeferApprovalOrAuthPending(BusyDeferReason),
    Run { argv: &'static [&'static str] },
}

pub fn decide_provider_update_v2(input: &UnifiedUpdateDecisionInput) -> UnifiedUpdateDecision {
    let is_auto = input.trigger == ProviderCliUpdateTrigger::Auto;
    if is_auto
        && (!input.capability_auto_update_available
            || !input.owner_auto_update_enabled
            || !input.opt_in_auto_update_supported)
    {
        return UnifiedUpdateDecision::SkipAutoDisabled;
    }
    if input.host_mode != HostMode::Normal {
        return UnifiedUpdateDecision::SkipBootHold;
    }
    if input.estop_active {
        return UnifiedUpdateDecision::SkipEstopActive;
    }
    if input.provider_disabled {
        return UnifiedUpdateDecision::SkipProviderDisabled;
    }
    if !input.installed {
        return UnifiedUpdateDecision::SkipNotInstalled;
    }
    if !input.install_method_supported || input.update_argv.is_empty() {
        return UnifiedUpdateDecision::SkipUnsupportedInstallMethod;
    }
    if is_auto {
        let Some(candidate) = input.candidate.as_ref() else {
            return UnifiedUpdateDecision::SkipNoEligibleUpgrade;
        };
        let Some(latest_ver) = candidate.latest_version.as_deref() else {
            return UnifiedUpdateDecision::SkipNoEligibleUpgrade;
        };
        let Some(current_ver) = input.current_version.as_deref() else {
            return UnifiedUpdateDecision::SkipNoEligibleUpgrade;
        };
        if !candidate.is_stable
            || !candidate.compatible
            || candidate.check_status != ProviderCliUpdateCheckStatus::UpdateAvailable
            || compare_stable_versions(current_ver, latest_ver) != VersionOrder::Upgraded
        {
            return UnifiedUpdateDecision::SkipNoEligibleUpgrade;
        }
        let published_secs = candidate
            .published_at
            .as_deref()
            .and_then(parse_rfc3339_epoch_secs);
        let Some(pub_secs) = published_secs else {
            return UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain;
        };
        let Some(now) = input.now_wall_secs else {
            return UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain;
        };
        if !input.clock_healthy || now < pub_secs || pub_secs < MIN_PLAUSIBLE_EPOCH_SECS {
            return UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain;
        }
        if now.saturating_sub(pub_secs) < AUTO_UPDATE_SOAK_WINDOW_SECS {
            let next_secs = pub_secs.saturating_add(AUTO_UPDATE_SOAK_WINDOW_SECS);
            let next_eligible_at =
                format_epoch_rfc3339(next_secs).unwrap_or_else(|| next_secs.to_string());
            return UnifiedUpdateDecision::DeferReleaseSoakPending { next_eligible_at };
        }
        if input.auto_paused_reason.is_some()
            || matches!(
                input.same_target_last_failure_class,
                Some(
                    ProviderCliUpdateFailureClass::Permanent
                        | ProviderCliUpdateFailureClass::Uncertain
                        | ProviderCliUpdateFailureClass::Unknown
                )
            )
            || input.same_target_retry_count >= AUTO_UPDATE_MAX_RETRIES
        {
            return UnifiedUpdateDecision::SkipAutoPausedOrRetryExhausted;
        }
        if input.same_target_last_failure_class == Some(ProviderCliUpdateFailureClass::Transient) {
            let Some(failed_secs) = input.same_target_last_transient_failure_secs else {
                return UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain;
            };
            if now < failed_secs {
                return UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain;
            }
            if now.saturating_sub(failed_secs) < AUTO_UPDATE_RETRY_BACKOFF_SECS {
                let next_secs = failed_secs.saturating_add(AUTO_UPDATE_RETRY_BACKOFF_SECS);
                let next_eligible_at =
                    format_epoch_rfc3339(next_secs).unwrap_or_else(|| next_secs.to_string());
                return UnifiedUpdateDecision::DeferRetryBackoff { next_eligible_at };
            }
        }
    }
    if input.update_in_progress {
        return UnifiedUpdateDecision::DeferUpdateInProgress;
    }
    if input.af_active_runs.is_blocking() {
        return UnifiedUpdateDecision::DeferAfRunActive;
    }
    if input.running_provider_turns > 0 {
        return UnifiedUpdateDecision::DeferProviderTurnRunning;
    }
    if let Some(busy) = input.busy_defer {
        return UnifiedUpdateDecision::DeferApprovalOrAuthPending(busy);
    }
    UnifiedUpdateDecision::Run {
        argv: input.update_argv,
    }
}

pub fn unified_decision_defer_reason(decision: &UnifiedUpdateDecision) -> Option<String> {
    let reason = match decision {
        UnifiedUpdateDecision::SkipAutoDisabled | UnifiedUpdateDecision::Run { .. } => return None,
        UnifiedUpdateDecision::SkipBootHold => "host_boot_hold",
        UnifiedUpdateDecision::SkipEstopActive => "estop_active",
        UnifiedUpdateDecision::SkipProviderDisabled => "provider_disabled",
        UnifiedUpdateDecision::SkipNotInstalled => "not_installed",
        UnifiedUpdateDecision::SkipUnsupportedInstallMethod => "unsupported_install_method",
        UnifiedUpdateDecision::SkipNoEligibleUpgrade => return None,
        UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain => "clock_or_publish_time_uncertain",
        UnifiedUpdateDecision::DeferReleaseSoakPending { .. } => "release_soak_pending",
        UnifiedUpdateDecision::SkipAutoPausedOrRetryExhausted => "retry_exhausted",
        UnifiedUpdateDecision::DeferRetryBackoff { .. } => "retry_backoff",
        UnifiedUpdateDecision::DeferUpdateInProgress => "update_in_progress",
        UnifiedUpdateDecision::DeferAfRunActive => "af_run_active",
        UnifiedUpdateDecision::DeferProviderTurnRunning => "provider_turn_running",
        UnifiedUpdateDecision::DeferApprovalOrAuthPending(busy) => busy.wire_str(),
    };
    Some(reason.to_string())
}

pub fn unified_decision_next_eligible_at(decision: &UnifiedUpdateDecision) -> Option<String> {
    match decision {
        UnifiedUpdateDecision::DeferReleaseSoakPending { next_eligible_at }
        | UnifiedUpdateDecision::DeferRetryBackoff { next_eligible_at } => {
            Some(next_eligible_at.clone())
        }
        _ => None,
    }
}

pub fn unified_decision_rejection_response(
    decision: &UnifiedUpdateDecision,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Option<Response<Full<Bytes>>> {
    match decision {
        UnifiedUpdateDecision::SkipBootHold => Some(json_error_opts(
            StatusCode::CONFLICT,
            "host_boot_hold",
            "Host is in boot-hold mode; resume the host before starting new work.",
            csp_host,
            skip_csp,
        )),
        UnifiedUpdateDecision::SkipEstopActive => Some(json_error_opts(
            StatusCode::FORBIDDEN,
            "estop_active",
            "Desk emergency stop is active.",
            csp_host,
            skip_csp,
        )),
        UnifiedUpdateDecision::SkipProviderDisabled => Some(json_error_opts(
            StatusCode::CONFLICT,
            "provider_disabled",
            "Provider is disabled in settings.",
            csp_host,
            skip_csp,
        )),
        UnifiedUpdateDecision::SkipNotInstalled => Some(json_error_opts(
            StatusCode::CONFLICT,
            "provider_not_installed",
            "Provider CLI is not installed or is broken.",
            csp_host,
            skip_csp,
        )),
        UnifiedUpdateDecision::SkipUnsupportedInstallMethod => Some(json_error_opts(
            StatusCode::CONFLICT,
            "provider_update_unsupported",
            "Provider CLI install method does not support official in-place updates.",
            csp_host,
            skip_csp,
        )),
        UnifiedUpdateDecision::DeferUpdateInProgress => {
            Some(provider_update_in_progress_response(csp_host, skip_csp))
        }
        UnifiedUpdateDecision::DeferAfRunActive => Some(json_response_opts(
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
        UnifiedUpdateDecision::DeferProviderTurnRunning => Some(json_response_opts(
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
        UnifiedUpdateDecision::DeferApprovalOrAuthPending(busy) => Some(json_response_opts(
            StatusCode::CONFLICT,
            &json!({
                "error": {
                    "code": "provider_update_deferred",
                    "message": "Provider CLI update deferred while approval or authentication is pending.",
                    "deferReason": busy.wire_str(),
                }
            }),
            csp_host,
            skip_csp,
        )),
        UnifiedUpdateDecision::SkipAutoDisabled
        | UnifiedUpdateDecision::SkipNoEligibleUpgrade
        | UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain
        | UnifiedUpdateDecision::DeferReleaseSoakPending { .. }
        | UnifiedUpdateDecision::SkipAutoPausedOrRetryExhausted
        | UnifiedUpdateDecision::DeferRetryBackoff { .. }
        | UnifiedUpdateDecision::Run { .. } => None,
    }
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
    pub last_transient_failure_at: Option<String>,
    #[serde(default)]
    pub next_retry_at: Option<String>,
    #[serde(default)]
    pub auto_paused_reason: Option<String>,
    #[serde(default)]
    pub last_observed_wall_secs: Option<i64>,
    #[serde(default)]
    pub last_verified_generation: u64,
    #[serde(default)]
    pub last_seen_consent_enabled: Option<bool>,
    #[serde(default)]
    pub last_deferred_reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderUpdateAuditEntry {
    pub audit_id: String,
    pub at: String,
    pub actor_kind: String,
    pub provider: String,
    #[serde(default)]
    pub executable_path_hash: Option<String>,
    pub trigger: ProviderCliUpdateTrigger,
    #[serde(default)]
    pub target_version: Option<String>,
    #[serde(default)]
    pub before_version: Option<String>,
    #[serde(default)]
    pub after_version: Option<String>,
    pub outcome: String,
    #[serde(default)]
    pub outcome_detail: Option<String>,
    #[serde(default)]
    pub reason_code: Option<String>,
}

pub fn sha256_path_hash(path: &Path) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.to_string_lossy().as_bytes());
    format!("{:x}", hasher.finalize())
}

pub fn append_audit_entry(
    log: &mut Vec<ProviderUpdateAuditEntry>,
    entry: ProviderUpdateAuditEntry,
) {
    log.push(entry);
    if log.len() > MAX_AUDIT_ENTRIES {
        let drop_len = log.len() - MAX_AUDIT_ENTRIES;
        log.drain(..drop_len);
    }
}

pub fn reconcile_target_version(
    state: &mut AutoUpdatePersistedState,
    latest_version: &str,
    published_at: Option<&str>,
) {
    let is_strictly_higher = match state.target_version.as_deref() {
        None => true,
        Some(existing) => {
            compare_stable_versions(existing, latest_version) == VersionOrder::Upgraded
        }
    };
    if is_strictly_higher {
        state.target_version = Some(latest_version.to_string());
        state.first_seen_published_at = published_at.map(str::to_string);
        state.scheduled_after = published_at
            .and_then(parse_rfc3339_epoch_secs)
            .and_then(|secs| {
                format_epoch_rfc3339(secs.saturating_add(AUTO_UPDATE_SOAK_WINDOW_SECS))
            });
        state.retry_count = 0;
        state.last_failure_class = None;
        state.last_transient_failure_at = None;
        state.next_retry_at = None;
    } else if state.target_version.as_deref() == Some(latest_version)
        && state.scheduled_after.is_none()
        && let Some(pub_str) = published_at
    {
        state.first_seen_published_at = Some(pub_str.to_string());
        state.scheduled_after = parse_rfc3339_epoch_secs(pub_str).and_then(|secs| {
            format_epoch_rfc3339(secs.saturating_add(AUTO_UPDATE_SOAK_WINDOW_SECS))
        });
    }
}

pub fn apply_consent_revoked(state: &mut AutoUpdatePersistedState) {
    state.scheduled_after = None;
    state.next_retry_at = None;
}

pub fn apply_consent_re_enabled(state: &mut AutoUpdatePersistedState) {
    state.auto_paused_reason = None;
    state.retry_count = 0;
    if state.last_failure_class == Some(ProviderCliUpdateFailureClass::Transient) {
        state.last_failure_class = None;
    }
    state.last_transient_failure_at = None;
    state.next_retry_at = None;
}

pub fn mark_auto_attempt_starting(state: &mut AutoUpdatePersistedState, target_version: &str) {
    let same_target = state.target_version.as_deref().is_some_and(|existing| {
        compare_stable_versions(existing, target_version) == VersionOrder::Equal
    });
    if same_target
        && state.last_failure_class == Some(ProviderCliUpdateFailureClass::Transient)
        && state.retry_count == 0
    {
        state.retry_count = 1;
        state.next_retry_at = None;
    } else if !same_target {
        state.target_version = Some(target_version.to_string());
        state.retry_count = 0;
        state.last_failure_class = None;
        state.last_transient_failure_at = None;
        state.next_retry_at = None;
    }
}

pub struct FinishAutoUpdateTransition<'a> {
    pub trigger: ProviderCliUpdateTrigger,
    pub target_version: Option<&'a str>,
    pub outcome: ProviderCliUpdateOutcome,
    pub outcome_detail: ProviderCliUpdateOutcomeDetail,
    pub failure_class: Option<ProviderCliUpdateFailureClass>,
    pub post_check: Option<&'a ProviderCliPostUpdateCheck>,
    pub now_secs: i64,
}

pub fn apply_update_finished(
    state: &mut AutoUpdatePersistedState,
    input: &FinishAutoUpdateTransition<'_>,
) {
    if input.trigger == ProviderCliUpdateTrigger::Auto {
        if let Some(target) = input.target_version {
            state.target_version = Some(target.to_string());
        }
        state.last_failure_class = input.failure_class;
        match input.failure_class {
            Some(ProviderCliUpdateFailureClass::Transient) => {
                if state.retry_count < AUTO_UPDATE_MAX_RETRIES {
                    state.last_transient_failure_at = format_epoch_rfc3339(input.now_secs);
                    state.next_retry_at = format_epoch_rfc3339(
                        input
                            .now_secs
                            .saturating_add(AUTO_UPDATE_RETRY_BACKOFF_SECS),
                    );
                } else {
                    state.next_retry_at = None;
                }
            }
            Some(ProviderCliUpdateFailureClass::Permanent) => {
                state.next_retry_at = None;
                state.auto_paused_reason =
                    Some(outcome_detail_pause_code(input.outcome_detail).to_string());
            }
            Some(
                ProviderCliUpdateFailureClass::Uncertain | ProviderCliUpdateFailureClass::Unknown,
            ) => {
                state.next_retry_at = None;
            }
            None => {
                state.next_retry_at = None;
                state.last_transient_failure_at = None;
                if input.outcome == ProviderCliUpdateOutcome::Unchanged {
                    state.auto_paused_reason = Some("update_unchanged".to_string());
                }
            }
        }
    } else if input.failure_class == Some(ProviderCliUpdateFailureClass::Permanent) {
        state.next_retry_at = None;
        state.auto_paused_reason =
            Some(outcome_detail_pause_code(input.outcome_detail).to_string());
    }

    if let Some(check) = input.post_check {
        match check.status {
            ProviderCliPostUpdateCheckStatus::Passed => {
                if input.trigger == ProviderCliUpdateTrigger::Manual
                    && matches!(
                        input.outcome,
                        ProviderCliUpdateOutcome::Updated | ProviderCliUpdateOutcome::Unchanged
                    )
                {
                    state.auto_paused_reason = None;
                }
            }
            ProviderCliPostUpdateCheckStatus::Degraded => {
                state.next_retry_at = None;
                let reason = check
                    .issues
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "post_update_check_degraded".to_string());
                state.auto_paused_reason = Some(reason);
            }
            ProviderCliPostUpdateCheckStatus::Unverified
            | ProviderCliPostUpdateCheckStatus::Unknown => {
                state.next_retry_at = None;
                let reason = check
                    .issues
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "post_update_check_unverified".to_string());
                state.auto_paused_reason = Some(reason);
            }
        }
    }
}

pub fn apply_server_restart_recovery(
    state: &mut AutoUpdatePersistedState,
    active_target_version: Option<&str>,
) {
    if let Some(target) = active_target_version {
        state.target_version = Some(target.to_string());
    }
    state.last_failure_class = Some(ProviderCliUpdateFailureClass::Uncertain);
    state.next_retry_at = None;
}

fn outcome_detail_pause_code(detail: ProviderCliUpdateOutcomeDetail) -> &'static str {
    match detail {
        ProviderCliUpdateOutcomeDetail::Downgraded => "downgraded",
        ProviderCliUpdateOutcomeDetail::BinaryPathChanged => "binary_path_changed",
        ProviderCliUpdateOutcomeDetail::AuthOrSourceError => "auth_or_source_error",
        ProviderCliUpdateOutcomeDetail::TransientNetwork => "transient_network",
        ProviderCliUpdateOutcomeDetail::Timeout => "timeout",
        ProviderCliUpdateOutcomeDetail::EstopActive => "estop_active",
        ProviderCliUpdateOutcomeDetail::ServerRestarted => "server_restarted",
        ProviderCliUpdateOutcomeDetail::NonzeroExit => "nonzero_exit",
        ProviderCliUpdateOutcomeDetail::VersionUnparseable => "version_unparseable",
        ProviderCliUpdateOutcomeDetail::Upgraded => "upgraded",
        ProviderCliUpdateOutcomeDetail::Unchanged => "unchanged",
        ProviderCliUpdateOutcomeDetail::Unknown => "unknown",
    }
}

pub fn canonicalize_exec_path(path: &Path) -> PathBuf {
    std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[derive(Default)]
pub struct ExecutableLockTable {
    locks: Mutex<HashMap<PathBuf, Arc<tokio::sync::Mutex<()>>>>,
}

impl ExecutableLockTable {
    pub fn lock_for(&self, executable: &Path) -> Arc<tokio::sync::Mutex<()>> {
        let key = canonicalize_exec_path(executable);
        let mut guard = self
            .locks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Arc::clone(
            guard
                .entry(key)
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }
}

pub struct VerificationEpochTracker {
    epochs: [AtomicU64; SupportedProvider::ALL.len()],
}

impl Default for VerificationEpochTracker {
    fn default() -> Self {
        Self {
            epochs: std::array::from_fn(|_| AtomicU64::new(1)),
        }
    }
}

impl VerificationEpochTracker {
    pub fn current(&self, provider: SupportedProvider) -> u64 {
        self.epochs[provider.ordinal()].load(Ordering::SeqCst)
    }

    pub fn ensure_at_least(&self, provider: SupportedProvider, min_epoch: u64) -> u64 {
        let slot = &self.epochs[provider.ordinal()];
        let prev = slot.fetch_max(min_epoch.max(1), Ordering::SeqCst);
        prev.max(min_epoch.max(1))
    }

    pub fn bump(&self, provider: SupportedProvider) -> u64 {
        self.epochs[provider.ordinal()]
            .fetch_add(1, Ordering::SeqCst)
            .saturating_add(1)
    }

    pub fn is_current(&self, provider: SupportedProvider, captured_epoch: u64) -> bool {
        captured_epoch == self.current(provider)
    }
}

pub fn inspect_provider_busy_state(
    db: &DeskDb,
    provider: SupportedProvider,
    active_auth_flows: usize,
    now_wall_secs: i64,
) -> Option<BusyDeferReason> {
    if active_auth_flows > 0 {
        return Some(BusyDeferReason::AuthInProgress);
    }
    let now_rfc3339 =
        format_epoch_rfc3339(now_wall_secs).unwrap_or_else(af_desk_db::write::now_iso);
    let now_ms = now_wall_secs.saturating_mul(1000);
    let query_res: Result<bool, af_desk_db::DbError> = db.with_conn(|conn| {
        let mut session_stmt = conn.prepare(
            "SELECT provider FROM session_tool_approvals \
             WHERE status = 'pending' AND expires_at > ?1",
        )?;
        let session_rows =
            session_stmt.query_map(params![now_rfc3339], |r| r.get::<_, String>(0))?;
        for row in session_rows {
            let raw_provider = row?;
            if SupportedProvider::from_id(&raw_provider) == Ok(provider) {
                return Ok(true);
            }
        }

        let mut bot_stmt = conn.prepare(
            "SELECT pb.harness \
             FROM bot_approvals a \
             JOIN bots b ON b.bot_id = a.bot_id \
             LEFT JOIN provider_bindings pb ON pb.binding_id = b.binding_id \
             WHERE a.status = 'pending' AND a.expires_at > ?1",
        )?;
        let bot_rows = bot_stmt.query_map(params![now_ms], |r| r.get::<_, Option<String>>(0))?;
        for row in bot_rows {
            let harness = row?.unwrap_or_else(|| "codex".to_string());
            if SupportedProvider::from_id(&harness) == Ok(provider) {
                return Ok(true);
            }
        }

        let mut action_stmt = conn.prepare(
            "SELECT pb.harness \
             FROM bot_pending_actions p \
             JOIN bot_approvals a ON a.approval_id = p.approval_id \
             JOIN bots b ON b.bot_id = p.bot_id \
             LEFT JOIN provider_bindings pb ON pb.binding_id = b.binding_id \
             WHERE p.status = 'waiting' AND a.status = 'pending' AND a.expires_at > ?1",
        )?;
        let action_rows =
            action_stmt.query_map(params![now_ms], |r| r.get::<_, Option<String>>(0))?;
        for row in action_rows {
            if let Some(harness) = row?
                && SupportedProvider::from_id(&harness) == Ok(provider)
            {
                return Ok(true);
            }
        }

        Ok(false)
    });

    match query_res {
        Ok(true) => Some(BusyDeferReason::ApprovalPending),
        Ok(false) => None,
        Err(_) => Some(BusyDeferReason::StateUnknown),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountAuthCheckState {
    Authenticated { identity: Option<String> },
    Unauthenticated,
    CheckFailed { reason_code: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountVerificationEntry {
    pub account_id: String,
    pub enabled: bool,
    pub auth_state: AccountAuthCheckState,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionVerificationEntry {
    pub session_id: String,
    pub account_id: Option<String>,
    pub has_resume_token: bool,
    pub model: Option<String>,
    pub autonomy: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionPolicySnapshot {
    pub owner_cap: String,
    pub unattended_cap: String,
    pub provider_allowlist_entries: BTreeSet<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpServerVerificationEntry {
    pub id: String,
    pub enabled: bool,
    pub connected: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillVerificationEntry {
    pub id: String,
    pub executable: bool,
    pub permission_scope: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateVerificationSnapshot {
    pub generation: u64,
    pub canonical_executable: PathBuf,
    pub version: Option<String>,
    pub accounts: BTreeMap<String, AccountVerificationEntry>,
    pub project_default_accounts: BTreeMap<String, String>,
    pub resumable_sessions: BTreeMap<String, SessionVerificationEntry>,
    pub draft_ids: BTreeSet<String>,
    pub models: BTreeSet<String>,
    pub permission_policy: PermissionPolicySnapshot,
    pub mcp_servers: BTreeMap<String, McpServerVerificationEntry>,
    pub skills: BTreeMap<String, SkillVerificationEntry>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerificationPhase {
    PreUpdate,
    PostUpdate,
}

pub struct AccountAuthProbeInput<'a> {
    pub phase: VerificationPhase,
    pub provider: SupportedProvider,
    pub account_id: &'a str,
    pub account_row: &'a Value,
    pub data_dir: &'a Path,
    pub bin: &'a Path,
    pub probe_env: &'a SetupProbeEnv,
}

pub trait PostUpdateProbeHook: Send + Sync {
    fn probe_account_auth<'a>(
        &'a self,
        input: AccountAuthProbeInput<'a>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AccountAuthCheckState> + Send + 'a>>;

    fn probe_models(
        &self,
        phase: VerificationPhase,
        provider: SupportedProvider,
        data_dir: &Path,
        bin: &Path,
        probe_env: &SetupProbeEnv,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<BTreeSet<String>>> + Send + '_>>;

    fn override_mcp_connectivity(
        &self,
        _phase: VerificationPhase,
        _provider: SupportedProvider,
        _server_id: &str,
        default_connected: bool,
    ) -> bool {
        default_connected
    }

    fn override_skills(
        &self,
        _phase: VerificationPhase,
        _provider: SupportedProvider,
        discovered: BTreeMap<String, SkillVerificationEntry>,
    ) -> BTreeMap<String, SkillVerificationEntry> {
        discovered
    }
}

pub struct DefaultPostUpdateProbeHook;

impl PostUpdateProbeHook for DefaultPostUpdateProbeHook {
    fn probe_account_auth<'a>(
        &'a self,
        input: AccountAuthProbeInput<'a>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = AccountAuthCheckState> + Send + 'a>>
    {
        let provider = input.provider;
        let account_id = input.account_id;
        let account_row = input.account_row;
        let data_dir = input.data_dir;
        let bin = input.bin.to_path_buf();
        let probe_env_owned = input.probe_env.clone();
        let profile_isolation = account_row
            .get("profileIsolation")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let isolated = profile_isolation == "isolated_dir";
        let raw_profile_dir = account_row
            .get("profileDir")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let resolved_profile_dir = if isolated {
            Some(match raw_profile_dir.as_deref() {
                Some(raw) => {
                    let p = PathBuf::from(raw);
                    if p.is_absolute() { p } else { data_dir.join(p) }
                }
                None => data_dir.join("profiles").join(account_id),
            })
        } else {
            None
        };
        let spec = provider.descriptor().account_env;
        let profile_dir_str = resolved_profile_dir
            .as_ref()
            .map(|p| p.display().to_string());
        let extra_env = resolve_account_env_for_spec(spec, data_dir, profile_dir_str.as_deref());
        let env_remove = spec.subscription_removals(isolated);
        let profile_env_key = spec.profile_dir.env_var_name();
        Box::pin(async move {
            match provider {
                SupportedProvider::Claude => {
                    let run = run_account_cli_command(
                        &bin,
                        &["auth", "status", "--json"],
                        &probe_env_owned,
                        &extra_env,
                        &env_remove,
                        profile_env_key,
                    )
                    .await;
                    if run.timed_out {
                        return AccountAuthCheckState::CheckFailed {
                            reason_code: "claude_auth_status_timeout".to_string(),
                        };
                    }
                    let combined = format!("{}\n{}", run.stdout, run.stderr);
                    if let Some(parsed) = parse_claude_auth_status(&run.stdout)
                        .or_else(|| parse_claude_auth_status(&combined))
                    {
                        if parsed.logged_in {
                            let non_sub = parsed.auth_method.as_deref().is_some_and(|m| {
                                matches!(
                                    m.to_ascii_lowercase().as_str(),
                                    "api_key" | "console" | "bedrock" | "vertex" | "foundry"
                                )
                            });
                            if non_sub {
                                AccountAuthCheckState::Unauthenticated
                            } else {
                                AccountAuthCheckState::Authenticated {
                                    identity: parsed.account_id.or(parsed.email),
                                }
                            }
                        } else {
                            AccountAuthCheckState::Unauthenticated
                        }
                    } else if run.code != Some(0) {
                        AccountAuthCheckState::CheckFailed {
                            reason_code: "claude_auth_status_failed".to_string(),
                        }
                    } else {
                        AccountAuthCheckState::CheckFailed {
                            reason_code: "claude_auth_status_unparseable".to_string(),
                        }
                    }
                }
                SupportedProvider::Codex => {
                    let run = run_account_cli_command(
                        &bin,
                        &["login", "status"],
                        &probe_env_owned,
                        &extra_env,
                        &env_remove,
                        profile_env_key,
                    )
                    .await;
                    if run.timed_out {
                        return AccountAuthCheckState::CheckFailed {
                            reason_code: "codex_login_status_timeout".to_string(),
                        };
                    }
                    let combined = format!("{}\n{}", run.stdout, run.stderr);
                    let parsed = parse_codex_login(run.code, &combined);
                    let lower = combined.to_ascii_lowercase();
                    if parsed.logged_in {
                        AccountAuthCheckState::Authenticated { identity: None }
                    } else if lower.contains("not logged in")
                        || lower.contains("login required")
                        || lower.contains("please login")
                    {
                        AccountAuthCheckState::Unauthenticated
                    } else {
                        AccountAuthCheckState::CheckFailed {
                            reason_code: "codex_login_status_failed".to_string(),
                        }
                    }
                }
                SupportedProvider::Agy => {
                    let run = run_cli_command(&bin, &["--version"], &probe_env_owned).await;
                    if run.timed_out || run.code != Some(0) {
                        AccountAuthCheckState::CheckFailed {
                            reason_code: "agy_version_probe_failed".to_string(),
                        }
                    } else {
                        let initialized = if isolated {
                            resolved_profile_dir.as_deref().is_some_and(|p| {
                                crate::agy_account::is_agy_dir_initialized(
                                    p,
                                    crate::agy_account::AgyDir::IsolatedCli,
                                )
                            })
                        } else {
                            crate::agy_account::is_agy_dir_initialized(
                                &probe_env_owned.home,
                                crate::agy_account::AgyDir::Host,
                            )
                        };
                        if initialized {
                            AccountAuthCheckState::Authenticated { identity: None }
                        } else {
                            AccountAuthCheckState::Unauthenticated
                        }
                    }
                }
                #[cfg(feature = "synthetic-provider")]
                SupportedProvider::Synthetic => AccountAuthCheckState::CheckFailed {
                    reason_code: "account_auth_check_unavailable".to_string(),
                },
            }
        })
    }

    fn probe_models(
        &self,
        _phase: VerificationPhase,
        provider: SupportedProvider,
        data_dir: &Path,
        bin: &Path,
        probe_env: &SetupProbeEnv,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Option<BTreeSet<String>>> + Send + '_>>
    {
        let cache_path = data_dir.join("provider-models-cache.json");
        let provider_id = provider.id().to_string();
        let bin_path = bin.to_path_buf();
        let live_env = probe_env.clone();
        Box::pin(async move {
            if live_env.use_enriched_home_dirs {
                let child_env = ChildDiscoveryEnv {
                    path: live_env.effective_search_path(),
                    home: live_env.home.clone(),
                    user: None,
                    extra: BTreeMap::new(),
                    remove: Vec::new(),
                    subscription_only: false,
                };
                let ctx = DiscoveryContext {
                    bin_path: &bin_path,
                    child_env: &child_env,
                    extra_env: None,
                };
                let Ok(models) = provider.discover_models(&ctx).await else {
                    return None;
                };
                let mut ids = BTreeSet::new();
                for item in models {
                    if let Some(id) = item
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        ids.insert(id.to_string());
                    }
                }
                return Some(ids);
            }
            let raw = std::fs::read_to_string(&cache_path).ok()?;
            let parsed: Value = serde_json::from_str(&raw).ok()?;
            let entry = parsed
                .get("providers")
                .and_then(Value::as_object)
                .and_then(|map| map.get(&provider_id))?;
            let models = entry.get("models").and_then(Value::as_array)?;
            let mut ids = BTreeSet::new();
            for item in models {
                if let Some(id) = item
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    ids.insert(id.to_string());
                }
            }
            Some(ids)
        })
    }
}

pub struct VerificationSnapshotInput<'a> {
    pub phase: VerificationPhase,
    pub generation: u64,
    pub provider: SupportedProvider,
    pub bin: &'a Path,
    pub version: Option<String>,
    pub db: &'a Arc<DeskDb>,
    pub data_dir: &'a Path,
    pub probe_env: &'a SetupProbeEnv,
    pub hook: &'a dyn PostUpdateProbeHook,
}

pub async fn capture_verification_snapshot(
    input: VerificationSnapshotInput<'_>,
) -> UpdateVerificationSnapshot {
    let VerificationSnapshotInput {
        phase,
        generation,
        provider,
        bin,
        version,
        db,
        data_dir,
        probe_env,
        hook,
    } = input;
    let settings = read_settings_json(data_dir);
    let owner_cap = read_owner_autonomy_cap(&settings)
        .unwrap_or("full")
        .to_string();
    let unattended_cap = read_unattended_autonomy_cap(&settings)
        .unwrap_or("full")
        .to_string();
    let mut provider_allowlist_entries = BTreeSet::new();
    if let Some(entries) = read_provider_allowlist(&settings) {
        for e in entries {
            if SupportedProvider::from_id(&e.provider) == Ok(provider) {
                provider_allowlist_entries.insert((e.model, e.account));
            }
        }
    }

    let raw_accounts = db.list_provider_accounts().unwrap_or_default();
    let mut provider_account_ids = BTreeSet::new();
    let mut accounts = BTreeMap::new();
    for row in &raw_accounts {
        let Some(kind) = row
            .get("providerKind")
            .or_else(|| row.get("provider"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        if SupportedProvider::from_id(kind) != Ok(provider) {
            continue;
        }
        let Some(account_id) = row
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        provider_account_ids.insert(account_id.to_string());
        let enabled = row.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let auth_state = hook
            .probe_account_auth(AccountAuthProbeInput {
                phase,
                provider,
                account_id,
                account_row: row,
                data_dir,
                bin,
                probe_env,
            })
            .await;
        accounts.insert(
            account_id.to_string(),
            AccountVerificationEntry {
                account_id: account_id.to_string(),
                enabled,
                auth_state,
            },
        );
    }

    let mut project_default_accounts = BTreeMap::new();
    if let Some(projects_obj) = settings.get("projects").and_then(Value::as_object) {
        if let Some(defaults_map) = projects_obj
            .get("defaultAccounts")
            .and_then(Value::as_object)
        {
            for (project_id, per_proj) in defaults_map {
                if let Some(acct_id) = per_proj
                    .as_object()
                    .and_then(|m| m.get(provider.id()))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    project_default_accounts.insert(project_id.clone(), acct_id.to_string());
                } else if let Some(acct_id) = per_proj
                    .as_str()
                    .map(str::trim)
                    .filter(|s| provider_account_ids.contains(*s))
                {
                    project_default_accounts.insert(project_id.clone(), acct_id.to_string());
                }
            }
        }
        for (project_id, proj_entry) in projects_obj {
            if project_id == "defaultAccounts" {
                continue;
            }
            if let Some(acct_id) = proj_entry
                .as_object()
                .and_then(|m| m.get("defaultAccounts"))
                .and_then(Value::as_object)
                .and_then(|m| m.get(provider.id()))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                project_default_accounts.insert(project_id.clone(), acct_id.to_string());
            }
        }
    }

    let resumable_sessions = collect_provider_sessions_readonly(db, provider);
    let draft_ids = collect_draft_ids_readonly(db);
    let models = hook
        .probe_models(phase, provider, data_dir, bin, probe_env)
        .await
        .unwrap_or_default();
    let mcp_servers = collect_mcp_servers_readonly(db, provider, phase, probe_env, hook);

    let raw_skills = discover_agent_skills_with_overrides(&probe_env.home, None, None);
    let mut skills = BTreeMap::new();
    for item in raw_skills {
        let Some(id) = item
            .get("id")
            .or_else(|| item.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let executable = item
            .get("executable")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let permission_scope = item
            .get("permissionScope")
            .or_else(|| item.get("source"))
            .and_then(Value::as_str)
            .unwrap_or("readonly")
            .to_string();
        skills.insert(
            id.to_string(),
            SkillVerificationEntry {
                id: id.to_string(),
                executable,
                permission_scope,
            },
        );
    }
    let skills = hook.override_skills(phase, provider, skills);

    UpdateVerificationSnapshot {
        generation,
        canonical_executable: canonicalize_exec_path(bin),
        version,
        accounts,
        project_default_accounts,
        resumable_sessions,
        draft_ids,
        models,
        permission_policy: PermissionPolicySnapshot {
            owner_cap,
            unattended_cap,
            provider_allowlist_entries,
        },
        mcp_servers,
        skills,
    }
}

fn collect_provider_sessions_readonly(
    db: &DeskDb,
    provider: SupportedProvider,
) -> BTreeMap<String, SessionVerificationEntry> {
    let mut out = BTreeMap::new();
    let _ = db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT id, provider, account_id, resume_token, model, autonomy \
             FROM sessions \
             WHERE archived_at IS NULL AND status != 'archived'",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, Option<String>>(1)?,
                r.get::<_, Option<String>>(2)?,
                r.get::<_, Option<String>>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, Option<String>>(5)?,
            ))
        })?;
        for row in rows {
            let (id, raw_prov, account_id, resume_token, model, autonomy) = row?;
            let matches_provider = raw_prov
                .as_deref()
                .is_some_and(|p| SupportedProvider::from_id(p) == Ok(provider));
            if !matches_provider {
                continue;
            }
            let has_resume_token = resume_token
                .as_deref()
                .is_some_and(|tok| !tok.trim().is_empty());
            out.insert(
                id.clone(),
                SessionVerificationEntry {
                    session_id: id,
                    account_id,
                    has_resume_token,
                    model,
                    autonomy,
                },
            );
        }
        Ok(())
    });
    out
}

fn collect_draft_ids_readonly(db: &DeskDb) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let _ = db.with_conn(|conn| {
        if let Ok(mut stmt) =
            conn.prepare("SELECT draft_id FROM draft_fence_drafts ORDER BY draft_id ASC")
            && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for id in rows.flatten() {
                out.insert(format!("fence:{id}"));
            }
        }
        if let Ok(mut stmt) = conn.prepare(
            "SELECT id FROM personal_reply_drafts \
             WHERE status IN ('pending', 'succeeded') ORDER BY id ASC",
        ) && let Ok(rows) = stmt.query_map([], |r| r.get::<_, String>(0))
        {
            for id in rows.flatten() {
                out.insert(format!("personal:{id}"));
            }
        }
        Ok(())
    });
    out
}

fn collect_mcp_servers_readonly(
    db: &DeskDb,
    provider: SupportedProvider,
    phase: VerificationPhase,
    probe_env: &SetupProbeEnv,
    hook: &dyn PostUpdateProbeHook,
) -> BTreeMap<String, McpServerVerificationEntry> {
    let mut out = BTreeMap::new();
    if let Ok(installs) = db.list_mcp_installs() {
        for item in installs {
            let Some(id) = item
                .get("installId")
                .or_else(|| item.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let enabled = item.get("enabled").and_then(Value::as_bool).unwrap_or(true);
            let spec_reachable = verify_mcp_spec_reachable(&item, probe_env);
            let default_connected = item
                .get("lastTestOk")
                .and_then(Value::as_bool)
                .unwrap_or(enabled)
                && spec_reachable;
            let connected = hook.override_mcp_connectivity(phase, provider, id, default_connected);
            out.insert(
                id.to_string(),
                McpServerVerificationEntry {
                    id: id.to_string(),
                    enabled,
                    connected,
                },
            );
        }
    }
    if let Ok(connectors) = db.list_mcp_connector_summaries() {
        for item in connectors {
            let Some(cid) = item
                .get("connectorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let key = format!("connector:{cid}");
            let connected = hook.override_mcp_connectivity(phase, provider, &key, true);
            out.insert(
                key.clone(),
                McpServerVerificationEntry {
                    id: key,
                    enabled: true,
                    connected,
                },
            );
        }
    }
    out
}

fn verify_mcp_spec_reachable(item: &Value, probe_env: &SetupProbeEnv) -> bool {
    let Some(spec) = item.get("specWithoutSecrets").and_then(Value::as_object) else {
        return true;
    };
    let transport = item
        .get("transport")
        .and_then(Value::as_str)
        .or_else(|| spec.get("type").and_then(Value::as_str))
        .unwrap_or("stdio");
    match transport {
        "stdio" => match spec
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            Some(cmd) => {
                let p = Path::new(cmd);
                if p.is_absolute() {
                    p.is_file()
                } else {
                    find_executable(cmd, probe_env).is_some()
                }
            }
            None => true,
        },
        "http" | "sse" | "streamable-http" => spec
            .get("url")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(|u| u.starts_with("http://") || u.starts_with("https://")),
        _ => true,
    }
}

pub fn compare_verification_snapshots(
    pre: &UpdateVerificationSnapshot,
    post: &UpdateVerificationSnapshot,
    after_startup_ok: bool,
) -> ProviderCliPostUpdateCheck {
    let mut issues = Vec::new();
    let mut has_unverified_only = false;
    let mut has_degraded = false;

    if !after_startup_ok || post.version.is_none() {
        has_degraded = true;
        issues.push("binary_startup_failed".to_string());
    }

    if pre.canonical_executable != post.canonical_executable {
        has_degraded = true;
        issues.push("binary_path_changed".to_string());
    }

    for (account_id, pre_acct) in &pre.accounts {
        let Some(post_acct) = post.accounts.get(account_id) else {
            has_degraded = true;
            issues.push(format!("account_missing:{account_id}"));
            continue;
        };
        if pre_acct.enabled && !post_acct.enabled {
            has_degraded = true;
            issues.push(format!("account_disabled:{account_id}"));
        }
        match (&pre_acct.auth_state, &post_acct.auth_state) {
            (
                AccountAuthCheckState::Authenticated { identity: pre_id },
                AccountAuthCheckState::Authenticated { identity: post_id },
            ) => {
                if let (Some(a), Some(b)) = (pre_id.as_deref(), post_id.as_deref())
                    && !a.eq_ignore_ascii_case(b)
                {
                    has_degraded = true;
                    issues.push(format!("account_identity_mismatch:{account_id}"));
                }
            }
            (
                AccountAuthCheckState::Authenticated { .. },
                AccountAuthCheckState::Unauthenticated,
            ) => {
                has_degraded = true;
                issues.push(format!("account_unauthenticated:{account_id}"));
            }
            (_, AccountAuthCheckState::CheckFailed { .. }) => {
                has_unverified_only = true;
                issues.push(format!("account_status_check_failed:{account_id}"));
            }
            _ => {}
        }
    }

    for (project_id, pre_default_acct) in &pre.project_default_accounts {
        match post.project_default_accounts.get(project_id) {
            Some(post_default_acct) if post_default_acct == pre_default_acct => {}
            _ => {
                has_degraded = true;
                issues.push(format!("project_default_account_changed:{project_id}"));
            }
        }
    }

    for (session_id, pre_sess) in &pre.resumable_sessions {
        let Some(post_sess) = post.resumable_sessions.get(session_id) else {
            has_degraded = true;
            issues.push(format!("session_resume_lost:{session_id}"));
            continue;
        };
        if (pre_sess.has_resume_token && !post_sess.has_resume_token)
            || pre_sess.account_id != post_sess.account_id
            || pre_sess.model != post_sess.model
            || pre_sess.autonomy != post_sess.autonomy
        {
            has_degraded = true;
            issues.push(format!("session_resume_lost:{session_id}"));
        }
    }

    for draft_id in &pre.draft_ids {
        if !post.draft_ids.contains(draft_id) {
            has_degraded = true;
            issues.push(format!("draft_missing:{draft_id}"));
        }
    }

    if !pre.models.is_empty() && post.models.is_empty() {
        has_degraded = true;
        issues.push("models_unavailable".to_string());
    }

    if pre.permission_policy != post.permission_policy {
        has_degraded = true;
        issues.push("permissions_changed".to_string());
    }

    for (mcp_id, pre_mcp) in &pre.mcp_servers {
        let Some(post_mcp) = post.mcp_servers.get(mcp_id) else {
            has_degraded = true;
            issues.push(format!("mcp_missing_or_disconnected:{mcp_id}"));
            continue;
        };
        if (pre_mcp.enabled && !post_mcp.enabled) || (pre_mcp.connected && !post_mcp.connected) {
            has_degraded = true;
            issues.push(format!("mcp_missing_or_disconnected:{mcp_id}"));
        }
    }

    for (skill_id, pre_skill) in &pre.skills {
        let Some(post_skill) = post.skills.get(skill_id) else {
            has_degraded = true;
            issues.push(format!("skills_missing_or_permission_changed:{skill_id}"));
            continue;
        };
        if pre_skill.executable != post_skill.executable
            || pre_skill.permission_scope != post_skill.permission_scope
        {
            has_degraded = true;
            issues.push(format!("skills_missing_or_permission_changed:{skill_id}"));
        }
    }

    let status = if has_degraded {
        ProviderCliPostUpdateCheckStatus::Degraded
    } else if has_unverified_only {
        ProviderCliPostUpdateCheckStatus::Unverified
    } else {
        ProviderCliPostUpdateCheckStatus::Passed
    };

    ProviderCliPostUpdateCheck { status, issues }
}

pub struct ProviderAutoUpdateContext {
    clock: Mutex<Arc<dyn AutoUpdateClock>>,
    candidate_source: Mutex<Option<Arc<dyn AutoUpdateCandidateSource>>>,
    probe_hook: Mutex<Arc<dyn PostUpdateProbeHook>>,
    executable_locks: ExecutableLockTable,
    verification_epochs: VerificationEpochTracker,
    last_observed_wall_secs: AtomicI64,
    clock_anchor: Mutex<Option<(i64, u64)>>,
    #[cfg(any(test, feature = "test-support"))]
    opt_in_auto_update_override: Mutex<[Option<bool>; SupportedProvider::ALL.len()]>,
}

impl Default for ProviderAutoUpdateContext {
    fn default() -> Self {
        Self {
            clock: Mutex::new(Arc::new(SystemAutoUpdateClock::default())),
            candidate_source: Mutex::new(None),
            probe_hook: Mutex::new(Arc::new(DefaultPostUpdateProbeHook)),
            executable_locks: ExecutableLockTable::default(),
            verification_epochs: VerificationEpochTracker::default(),
            last_observed_wall_secs: AtomicI64::new(0),
            clock_anchor: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            opt_in_auto_update_override: Mutex::new([None; SupportedProvider::ALL.len()]),
        }
    }
}

impl ProviderAutoUpdateContext {
    pub fn clock(&self) -> Arc<dyn AutoUpdateClock> {
        Arc::clone(
            &self
                .clock
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub fn set_clock(&self, clock: Arc<dyn AutoUpdateClock>) {
        *self
            .clock
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = clock;
        self.last_observed_wall_secs.store(0, Ordering::SeqCst);
        *self
            .clock_anchor
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
    }

    pub fn candidate_source_override(&self) -> Option<Arc<dyn AutoUpdateCandidateSource>> {
        self.candidate_source
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .as_ref()
            .map(Arc::clone)
    }

    pub fn set_candidate_source(&self, source: Arc<dyn AutoUpdateCandidateSource>) {
        *self
            .candidate_source
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(source);
    }

    pub fn probe_hook(&self) -> Arc<dyn PostUpdateProbeHook> {
        Arc::clone(
            &self
                .probe_hook
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner()),
        )
    }

    pub fn set_probe_hook(&self, hook: Arc<dyn PostUpdateProbeHook>) {
        *self
            .probe_hook
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = hook;
    }

    pub fn executable_lock_for(&self, path: &Path) -> Arc<tokio::sync::Mutex<()>> {
        self.executable_locks.lock_for(path)
    }

    pub fn current_verification_epoch(&self, provider: SupportedProvider) -> u64 {
        self.verification_epochs.current(provider)
    }

    pub fn ensure_verification_epoch_at_least(
        &self,
        provider: SupportedProvider,
        min_epoch: u64,
    ) -> u64 {
        self.verification_epochs
            .ensure_at_least(provider, min_epoch)
    }

    pub fn bump_verification_epoch(&self, provider: SupportedProvider) -> u64 {
        self.verification_epochs.bump(provider)
    }

    pub fn is_verification_epoch_current(
        &self,
        provider: SupportedProvider,
        captured: u64,
    ) -> bool {
        self.verification_epochs.is_current(provider, captured)
    }

    pub fn observe_wall_secs(&self, persisted_prev: Option<i64>) -> (Option<i64>, bool) {
        let clock = self.clock();
        let now = clock.now_wall_secs();
        let now_mono = clock.now_monotonic_secs();
        let mem_prev = self.last_observed_wall_secs.load(Ordering::SeqCst);
        let effective_prev = match (persisted_prev, mem_prev) {
            (Some(p), m) if m > 0 => Some(p.max(m)),
            (Some(p), _) => Some(p),
            (None, m) if m > 0 => Some(m),
            (None, _) => None,
        };
        let mut healthy = evaluate_clock_health(now, effective_prev, None);
        if healthy && let Some(secs) = now {
            let mut anchor_guard = self
                .clock_anchor
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            if let Some((anchor_wall, anchor_mono)) = *anchor_guard {
                if now_mono < anchor_mono {
                    healthy = false;
                } else {
                    let delta_wall = secs.saturating_sub(anchor_wall);
                    let delta_mono =
                        i64::try_from(now_mono.saturating_sub(anchor_mono)).unwrap_or(i64::MAX);
                    if delta_wall.saturating_sub(delta_mono)
                        > MAX_UNEXPLAINED_FORWARD_WALL_JUMP_SECS
                    {
                        healthy = false;
                        *anchor_guard = Some((secs, now_mono));
                    } else {
                        *anchor_guard = Some((secs, now_mono));
                    }
                }
            } else {
                *anchor_guard = Some((secs, now_mono));
            }
        }
        if healthy && let Some(secs) = now {
            self.last_observed_wall_secs
                .fetch_max(secs, Ordering::SeqCst);
        }
        (now, healthy)
    }

    pub fn capability_state(&self) -> crate::capability::State {
        if SupportedProvider::ALL
            .iter()
            .any(|&provider| self.opt_in_auto_update_supported(provider))
        {
            crate::capability::State::Available
        } else {
            crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_opt_in_auto_update_override(
        &self,
        provider: SupportedProvider,
        supported: Option<bool>,
    ) {
        self.opt_in_auto_update_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())[provider.ordinal()] = supported;
    }

    pub fn opt_in_auto_update_supported(&self, provider: SupportedProvider) -> bool {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(ov) = self
            .opt_in_auto_update_override
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())[provider.ordinal()]
        {
            return ov;
        }
        provider.descriptor().cli_update.opt_in_auto_update
    }
}

pub fn build_auto_update_status(
    owner_enabled: bool,
    capability_available: bool,
    opt_in_supported: bool,
    decision: &UnifiedUpdateDecision,
    persisted: &AutoUpdatePersistedState,
) -> ProviderCliAutoUpdateStatus {
    let effective_enabled = owner_enabled && capability_available && opt_in_supported;
    let eligible = matches!(decision, UnifiedUpdateDecision::Run { .. });
    let defer_reason = if effective_enabled {
        unified_decision_defer_reason(decision)
    } else {
        None
    };
    let next_eligible_at = if effective_enabled {
        unified_decision_next_eligible_at(decision)
            .or_else(|| persisted.next_retry_at.clone())
            .or_else(|| persisted.scheduled_after.clone())
    } else {
        None
    };
    ProviderCliAutoUpdateStatus {
        enabled: owner_enabled,
        effective_enabled,
        eligible,
        defer_reason,
        next_eligible_at,
        retry_count: persisted.retry_count,
        max_retries: AUTO_UPDATE_MAX_RETRIES,
        auto_paused_reason: persisted.auto_paused_reason.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn eligible_candidate(published_secs: i64) -> AutoUpdateCandidateSnapshot {
        AutoUpdateCandidateSnapshot {
            latest_version: Some("1.10.0".to_string()),
            is_stable: true,
            compatible: true,
            published_at: format_epoch_rfc3339(published_secs),
            checked_at: format_epoch_rfc3339(published_secs + 100),
            check_status: ProviderCliUpdateCheckStatus::UpdateAvailable,
            install_method: Some("native".to_string()),
            install_method_supported: true,
            opt_in_auto_update_supported: true,
        }
    }

    fn base_auto_input(published_secs: i64, now_secs: i64) -> UnifiedUpdateDecisionInput {
        UnifiedUpdateDecisionInput {
            trigger: ProviderCliUpdateTrigger::Auto,
            update_argv: &["update"],
            capability_auto_update_available: true,
            owner_auto_update_enabled: true,
            opt_in_auto_update_supported: true,
            host_mode: HostMode::Normal,
            estop_active: false,
            provider_disabled: false,
            installed: true,
            install_method_supported: true,
            current_version: Some("1.9.0".to_string()),
            candidate: Some(eligible_candidate(published_secs)),
            now_wall_secs: Some(now_secs),
            clock_healthy: true,
            auto_paused_reason: None,
            same_target_last_failure_class: None,
            same_target_retry_count: 0,
            same_target_last_transient_failure_secs: None,
            update_in_progress: false,
            af_active_runs: AfActiveRunsState::Count(0),
            running_provider_turns: 0,
            busy_defer: None,
        }
    }

    #[test]
    fn semver_handles_numeric_ordering_downgrade_and_prerelease_rejection() {
        assert_eq!(
            compare_stable_versions("1.9", "1.10"),
            VersionOrder::Upgraded
        );
        assert_eq!(
            compare_stable_versions("2.0.0", "1.9.9"),
            VersionOrder::Downgraded
        );
        assert_eq!(
            compare_stable_versions("v1.9.0", "1.9"),
            VersionOrder::Equal
        );
        assert_eq!(
            compare_stable_versions("1.9.0", "1.10.0-beta.1"),
            VersionOrder::Unparseable
        );
        assert_eq!(
            compare_stable_versions("not-a-ver", "1.10.0"),
            VersionOrder::Unparseable
        );
    }

    #[test]
    fn soak_boundary_tests_exact_24h_minus_one_zero_and_plus_one() {
        let pub_secs = 1_766_100_000i64;
        let before = base_auto_input(pub_secs, pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS - 1);
        assert!(matches!(
            decide_provider_update_v2(&before),
            UnifiedUpdateDecision::DeferReleaseSoakPending { .. }
        ));

        let exact = base_auto_input(pub_secs, pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS);
        assert_eq!(
            decide_provider_update_v2(&exact),
            UnifiedUpdateDecision::Run { argv: &["update"] }
        );

        let after = base_auto_input(pub_secs, pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS + 1);
        assert_eq!(
            decide_provider_update_v2(&after),
            UnifiedUpdateDecision::Run { argv: &["update"] }
        );
    }

    #[test]
    fn clock_regression_and_missing_publish_time_fail_closed() {
        let pub_secs = 1_766_100_000i64;
        let mut regressed = base_auto_input(pub_secs, pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS + 10);
        regressed.clock_healthy = false;
        assert_eq!(
            decide_provider_update_v2(&regressed),
            UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain
        );

        let mut missing_pub =
            base_auto_input(pub_secs, pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS + 10);
        if let Some(c) = missing_pub.candidate.as_mut() {
            c.published_at = None;
        }
        assert_eq!(
            decide_provider_update_v2(&missing_pub),
            UnifiedUpdateDecision::SkipClockOrPublishTimeUncertain
        );

        assert!(!evaluate_clock_health(
            Some(1_766_100_000),
            Some(1_766_100_500),
            None
        ));
        assert!(!evaluate_clock_health(Some(1_000_000), None, None));
        assert!(!evaluate_clock_health(None, None, None));
    }

    #[test]
    fn transient_retry_allows_exactly_one_retry_after_24h_and_never_retries_permanent_or_uncertain()
    {
        let pub_secs = 1_766_100_000i64;
        let first_fail = pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS + 60;

        let mut wait_retry =
            base_auto_input(pub_secs, first_fail + AUTO_UPDATE_RETRY_BACKOFF_SECS - 1);
        wait_retry.same_target_last_failure_class = Some(ProviderCliUpdateFailureClass::Transient);
        wait_retry.same_target_retry_count = 0;
        wait_retry.same_target_last_transient_failure_secs = Some(first_fail);
        assert!(matches!(
            decide_provider_update_v2(&wait_retry),
            UnifiedUpdateDecision::DeferRetryBackoff { .. }
        ));

        let mut retry_due = base_auto_input(pub_secs, first_fail + AUTO_UPDATE_RETRY_BACKOFF_SECS);
        retry_due.same_target_last_failure_class = Some(ProviderCliUpdateFailureClass::Transient);
        retry_due.same_target_retry_count = 0;
        retry_due.same_target_last_transient_failure_secs = Some(first_fail);
        assert_eq!(
            decide_provider_update_v2(&retry_due),
            UnifiedUpdateDecision::Run { argv: &["update"] }
        );

        let mut exhausted =
            base_auto_input(pub_secs, first_fail + AUTO_UPDATE_RETRY_BACKOFF_SECS * 5);
        exhausted.same_target_last_failure_class = Some(ProviderCliUpdateFailureClass::Transient);
        exhausted.same_target_retry_count = 1;
        exhausted.same_target_last_transient_failure_secs = Some(first_fail);
        assert_eq!(
            decide_provider_update_v2(&exhausted),
            UnifiedUpdateDecision::SkipAutoPausedOrRetryExhausted
        );

        for cls in [
            ProviderCliUpdateFailureClass::Permanent,
            ProviderCliUpdateFailureClass::Uncertain,
        ] {
            let mut no_retry =
                base_auto_input(pub_secs, first_fail + AUTO_UPDATE_RETRY_BACKOFF_SECS * 2);
            no_retry.same_target_last_failure_class = Some(cls);
            no_retry.same_target_retry_count = 0;
            assert_eq!(
                decide_provider_update_v2(&no_retry),
                UnifiedUpdateDecision::SkipAutoPausedOrRetryExhausted
            );
        }
    }

    #[test]
    fn decision_order_covers_all_16_rows_and_busy_reasons() {
        let pub_secs = 1_766_100_000i64;
        let now_secs = pub_secs + AUTO_UPDATE_SOAK_WINDOW_SECS + 10;

        let mut inp = base_auto_input(pub_secs, now_secs);
        inp.owner_auto_update_enabled = false;
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::SkipAutoDisabled
        );

        inp.owner_auto_update_enabled = true;
        inp.host_mode = HostMode::Quarantine;
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::SkipBootHold
        );

        inp.host_mode = HostMode::Normal;
        inp.estop_active = true;
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::SkipEstopActive
        );

        inp.estop_active = false;
        inp.provider_disabled = true;
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::SkipProviderDisabled
        );

        inp.provider_disabled = false;
        inp.installed = false;
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::SkipNotInstalled
        );

        inp.installed = true;
        inp.install_method_supported = false;
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::SkipUnsupportedInstallMethod
        );

        inp.install_method_supported = true;
        inp.busy_defer = Some(BusyDeferReason::ApprovalPending);
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::DeferApprovalOrAuthPending(BusyDeferReason::ApprovalPending)
        );

        inp.busy_defer = Some(BusyDeferReason::AuthInProgress);
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::DeferApprovalOrAuthPending(BusyDeferReason::AuthInProgress)
        );

        inp.busy_defer = Some(BusyDeferReason::StateUnknown);
        assert_eq!(
            decide_provider_update_v2(&inp),
            UnifiedUpdateDecision::DeferApprovalOrAuthPending(BusyDeferReason::StateUnknown)
        );
    }

    #[test]
    fn post_update_comparison_separates_check_failure_from_unauthenticated_and_detects_regressions()
    {
        let base_snap = UpdateVerificationSnapshot {
            generation: 1,
            canonical_executable: PathBuf::from("/tmp/bin/claude"),
            version: Some("1.9.0".to_string()),
            accounts: BTreeMap::from([
                (
                    "acc-1".to_string(),
                    AccountVerificationEntry {
                        account_id: "acc-1".to_string(),
                        enabled: true,
                        auth_state: AccountAuthCheckState::Authenticated {
                            identity: Some("a@example.com".to_string()),
                        },
                    },
                ),
                (
                    "acc-2".to_string(),
                    AccountVerificationEntry {
                        account_id: "acc-2".to_string(),
                        enabled: true,
                        auth_state: AccountAuthCheckState::Authenticated {
                            identity: Some("b@example.com".to_string()),
                        },
                    },
                ),
            ]),
            project_default_accounts: BTreeMap::from([("proj-1".to_string(), "acc-1".to_string())]),
            resumable_sessions: BTreeMap::from([(
                "sess-1".to_string(),
                SessionVerificationEntry {
                    session_id: "sess-1".to_string(),
                    account_id: Some("acc-1".to_string()),
                    has_resume_token: true,
                    model: Some("sonnet".to_string()),
                    autonomy: Some("supervised".to_string()),
                },
            )]),
            draft_ids: BTreeSet::from(["personal:d1".to_string()]),
            models: BTreeSet::from(["sonnet".to_string()]),
            permission_policy: PermissionPolicySnapshot {
                owner_cap: "full".to_string(),
                unattended_cap: "full".to_string(),
                provider_allowlist_entries: BTreeSet::from([(
                    "default".to_string(),
                    "default".to_string(),
                )]),
            },
            mcp_servers: BTreeMap::from([(
                "mcp-1".to_string(),
                McpServerVerificationEntry {
                    id: "mcp-1".to_string(),
                    enabled: true,
                    connected: true,
                },
            )]),
            skills: BTreeMap::from([(
                "skill-1".to_string(),
                SkillVerificationEntry {
                    id: "skill-1".to_string(),
                    executable: true,
                    permission_scope: "readonly".to_string(),
                },
            )]),
        };

        let mut post_ok = base_snap.clone();
        post_ok.version = Some("1.10.0".to_string());
        let ok_res = compare_verification_snapshots(&base_snap, &post_ok, true);
        assert_eq!(ok_res.status, ProviderCliPostUpdateCheckStatus::Passed);
        assert!(ok_res.issues.is_empty());

        let mut post_check_failed = post_ok.clone();
        post_check_failed
            .accounts
            .get_mut("acc-1")
            .expect("acc-1")
            .auth_state = AccountAuthCheckState::CheckFailed {
            reason_code: "status_timeout".to_string(),
        };
        let check_failed_res = compare_verification_snapshots(&base_snap, &post_check_failed, true);
        assert_eq!(
            check_failed_res.status,
            ProviderCliPostUpdateCheckStatus::Unverified
        );
        assert_eq!(
            check_failed_res.issues,
            vec!["account_status_check_failed:acc-1".to_string()]
        );

        let mut post_degraded = post_ok;
        post_degraded
            .accounts
            .get_mut("acc-2")
            .expect("acc-2")
            .auth_state = AccountAuthCheckState::Unauthenticated;
        post_degraded
            .mcp_servers
            .get_mut("mcp-1")
            .expect("mcp-1")
            .connected = false;
        post_degraded.skills.remove("skill-1");
        post_degraded.draft_ids.clear();
        let degraded_res = compare_verification_snapshots(&base_snap, &post_degraded, true);
        assert_eq!(
            degraded_res.status,
            ProviderCliPostUpdateCheckStatus::Degraded
        );
        assert!(
            degraded_res
                .issues
                .contains(&"account_unauthenticated:acc-2".to_string())
        );
        assert!(
            degraded_res
                .issues
                .contains(&"mcp_missing_or_disconnected:mcp-1".to_string())
        );
        assert!(
            degraded_res
                .issues
                .contains(&"skills_missing_or_permission_changed:skill-1".to_string())
        );
        assert!(
            degraded_res
                .issues
                .contains(&"draft_missing:personal:d1".to_string())
        );
    }

    #[test]
    fn new_target_version_resets_retry_budget_but_preserves_auto_paused_reason() {
        let mut st = AutoUpdatePersistedState {
            target_version: Some("1.10.0".to_string()),
            retry_count: 1,
            last_failure_class: Some(ProviderCliUpdateFailureClass::Transient),
            last_transient_failure_at: Some("2026-12-18T00:00:00Z".to_string()),
            next_retry_at: Some("2026-12-19T00:00:00Z".to_string()),
            auto_paused_reason: Some("mcp_missing_or_disconnected:mcp-1".to_string()),
            ..Default::default()
        };
        reconcile_target_version(&mut st, "1.11.0", Some("2026-12-19T00:00:00Z"));
        assert_eq!(st.target_version.as_deref(), Some("1.11.0"));
        assert_eq!(st.retry_count, 0);
        assert_eq!(st.last_failure_class, None);
        assert_eq!(st.next_retry_at, None);
        assert_eq!(
            st.auto_paused_reason.as_deref(),
            Some("mcp_missing_or_disconnected:mcp-1")
        );
    }

    #[test]
    fn manual_failure_does_not_poison_auto_state_and_consent_preserves_permanent_class() {
        let mut st = AutoUpdatePersistedState {
            target_version: Some("1.10.0".to_string()),
            retry_count: 0,
            last_failure_class: None,
            ..Default::default()
        };
        apply_update_finished(
            &mut st,
            &FinishAutoUpdateTransition {
                trigger: ProviderCliUpdateTrigger::Manual,
                target_version: None,
                outcome: ProviderCliUpdateOutcome::Failed,
                outcome_detail: ProviderCliUpdateOutcomeDetail::EstopActive,
                failure_class: Some(ProviderCliUpdateFailureClass::Uncertain),
                post_check: None,
                now_secs: 1_766_200_000,
            },
        );
        assert_eq!(st.target_version.as_deref(), Some("1.10.0"));
        assert_eq!(st.last_failure_class, None);

        apply_update_finished(
            &mut st,
            &FinishAutoUpdateTransition {
                trigger: ProviderCliUpdateTrigger::Auto,
                target_version: Some("1.10.0"),
                outcome: ProviderCliUpdateOutcome::Unchanged,
                outcome_detail: ProviderCliUpdateOutcomeDetail::Unchanged,
                failure_class: None,
                post_check: None,
                now_secs: 1_766_200_100,
            },
        );
        assert_eq!(st.auto_paused_reason.as_deref(), Some("update_unchanged"));

        st.last_failure_class = Some(ProviderCliUpdateFailureClass::Permanent);
        st.retry_count = 1;
        st.next_retry_at = Some("2026-12-21T00:00:00Z".to_string());
        apply_consent_re_enabled(&mut st);
        assert_eq!(st.auto_paused_reason, None);
        assert_eq!(st.retry_count, 0);
        assert_eq!(st.next_retry_at, None);
        assert_eq!(
            st.last_failure_class,
            Some(ProviderCliUpdateFailureClass::Permanent)
        );
    }

    #[tokio::test]
    async fn enriched_live_model_probe_fails_closed_without_stale_cache_fallback() {
        let root = std::env::temp_dir().join(format!(
            "af-live-model-probe-failclosed-{}",
            uuid::Uuid::new_v4()
        ));
        let bin_dir = root.join("bin");
        std::fs::create_dir_all(&bin_dir).expect("mkdir");
        let broken_bin = bin_dir.join("agy");
        std::fs::write(&broken_bin, "#!/bin/sh\nexit 1\n").expect("write broken bin");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&broken_bin, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }
        std::fs::write(
            root.join("provider-models-cache.json"),
            r#"{"providers":{"agy":{"models":[{"id":"stale-cached-model"}]}}}"#,
        )
        .expect("write stale cache");

        let mut env = SetupProbeEnv::for_isolated_path(
            bin_dir,
            root.clone(),
            std::time::Duration::from_secs(5),
        );
        env.use_enriched_home_dirs = true;
        let hook = DefaultPostUpdateProbeHook;
        let res = hook
            .probe_models(
                VerificationPhase::PostUpdate,
                SupportedProvider::Agy,
                &root,
                &broken_bin,
                &env,
            )
            .await;
        assert_eq!(res, None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn capability_state_tracks_per_provider_opt_in_auto_update_support() {
        for provider in SupportedProvider::ALL {
            let ctx = ProviderAutoUpdateContext::default();
            assert_eq!(
                ctx.capability_state(),
                crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
            );
            for peer in SupportedProvider::ALL {
                assert!(!ctx.opt_in_auto_update_supported(peer));
            }

            ctx.set_opt_in_auto_update_override(provider, Some(true));
            assert!(ctx.opt_in_auto_update_supported(provider));
            for peer in SupportedProvider::ALL {
                if peer != provider {
                    assert!(!ctx.opt_in_auto_update_supported(peer));
                }
            }
            assert_eq!(ctx.capability_state(), crate::capability::State::Available);

            ctx.set_opt_in_auto_update_override(provider, None);
            assert!(!ctx.opt_in_auto_update_supported(provider));
            assert_eq!(
                ctx.capability_state(),
                crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
            );
        }

        let ctx = ProviderAutoUpdateContext::default();
        let first = SupportedProvider::ALL[0];
        let second = SupportedProvider::ALL[1];

        ctx.set_opt_in_auto_update_override(first, Some(true));
        ctx.set_opt_in_auto_update_override(second, Some(true));
        assert!(ctx.opt_in_auto_update_supported(first));
        assert!(ctx.opt_in_auto_update_supported(second));
        for peer in SupportedProvider::ALL {
            if peer != first && peer != second {
                assert!(!ctx.opt_in_auto_update_supported(peer));
            }
        }
        assert_eq!(ctx.capability_state(), crate::capability::State::Available);

        ctx.set_opt_in_auto_update_override(first, None);
        assert!(!ctx.opt_in_auto_update_supported(first));
        assert!(ctx.opt_in_auto_update_supported(second));
        assert_eq!(ctx.capability_state(), crate::capability::State::Available);

        ctx.set_opt_in_auto_update_override(second, None);
        assert!(!ctx.opt_in_auto_update_supported(second));
        assert_eq!(
            ctx.capability_state(),
            crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
        );
    }
}
