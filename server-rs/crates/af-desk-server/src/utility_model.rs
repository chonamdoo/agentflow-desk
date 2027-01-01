#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use af_desk_db::models::serialize_session_record_value;
use af_desk_db::write_usage::{RecordTurnUsageInput, record_turn_usage_on_conn};
use af_desk_db::{DeskDb, SessionRecord, UsageInitiatorKind, read_provider_allowlist};
use af_redact::redact_sensitive_text_untruncated;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub use crate::bot_chat_runner::resolve_account_runtime_env;
use crate::cli_turn_types::{CliUsageSnapshot, UsageSnapshotSink};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::providers::contract::{
    ContractFeature, ProviderContractAction, ProviderContractRejection,
    evaluate_provider_contract_action,
};
use crate::providers::{
    AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
    SupportedProvider, TurnInstructions, TurnRequest,
    display_text::{OneShotTextWatch, one_shot_text_effort},
    display_text_supported,
    drivers::{ProviderCli, TurnHandles, run_turn_with_evidence},
};
use crate::session_runner::{ToolProfile, TurnPermissionPolicy};
use crate::session_state::SessionRuntimeState;

const DEFAULT_UTILITY_TIMEOUT_MS: u64 = 10_000;
const DEFAULT_MAX_OUTPUT_CHARS: usize = 512;
const MAX_MODEL_ID_CHARS: usize = 160;
const MAX_DEDUP_KEYS: usize = 4_096;

pub fn digest_hex(input: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input.as_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .take(8)
        .map(|b| format!("{b:02x}"))
        .collect::<String>()
}

pub(crate) fn global_handoff_dedup() -> &'static UtilityDedupCache {
    static DEDUP: std::sync::OnceLock<UtilityDedupCache> = std::sync::OnceLock::new();
    DEDUP.get_or_init(UtilityDedupCache::default)
}

pub fn global_notice_dedup() -> &'static UtilityDedupCache {
    static DEDUP: std::sync::OnceLock<UtilityDedupCache> = std::sync::OnceLock::new();
    DEDUP.get_or_init(UtilityDedupCache::default)
}

struct TempUtilityCwd(PathBuf);

impl TempUtilityCwd {
    pub fn create() -> Self {
        let path = std::env::temp_dir().join(format!(
            "af-utility-cwd-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        let _ = std::fs::create_dir_all(&path);
        Self(path)
    }

    fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for TempUtilityCwd {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UtilityJob {
    Followups,
    ReadAloudSummary,
    SessionTitles,
    NoticeSummaries,
    HandoffSummaries,
}

impl UtilityJob {
    #[cfg(test)]
    pub(crate) const ALL: [Self; 5] = [
        Self::Followups,
        Self::ReadAloudSummary,
        Self::SessionTitles,
        Self::NoticeSummaries,
        Self::HandoffSummaries,
    ];

    pub(crate) const fn as_key(self) -> &'static str {
        match self {
            Self::Followups => "followups",
            Self::ReadAloudSummary => "readAloudSummary",
            Self::SessionTitles => "sessionTitles",
            Self::NoticeSummaries => "noticeSummaries",
            Self::HandoffSummaries => "handoffSummaries",
        }
    }

    pub(crate) const fn ledger_turn_kind(self) -> &'static str {
        match self {
            Self::Followups => "utility:followups",
            Self::ReadAloudSummary => "utility:read_aloud_summary",
            Self::SessionTitles => "utility:session_title",
            Self::NoticeSummaries => "utility:notice_summary",
            Self::HandoffSummaries => "utility:handoff_summary",
        }
    }

    const fn required_feature(self) -> ContractFeature {
        match self {
            Self::SessionTitles | Self::NoticeSummaries => ContractFeature::DisplayText,
            Self::Followups | Self::ReadAloudSummary | Self::HandoffSummaries => {
                ContractFeature::TextOnlyOneShot
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn from_key(raw: &str) -> Option<Self> {
        match raw.trim() {
            "followups" => Some(Self::Followups),
            "readAloudSummary" => Some(Self::ReadAloudSummary),
            "sessionTitles" => Some(Self::SessionTitles),
            "noticeSummaries" => Some(Self::NoticeSummaries),
            "handoffSummaries" => Some(Self::HandoffSummaries),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UtilityModelJobs {
    pub followups: bool,
    pub read_aloud_summary: bool,
    pub session_titles: bool,
    pub notice_summaries: bool,
    pub handoff_summaries: bool,
}

impl Default for UtilityModelJobs {
    fn default() -> Self {
        Self {
            followups: true,
            read_aloud_summary: true,
            session_titles: true,
            notice_summaries: true,
            handoff_summaries: true,
        }
    }
}

impl UtilityModelJobs {
    pub(crate) fn is_enabled(&self, job: UtilityJob) -> bool {
        match job {
            UtilityJob::Followups => self.followups,
            UtilityJob::ReadAloudSummary => self.read_aloud_summary,
            UtilityJob::SessionTitles => self.session_titles,
            UtilityJob::NoticeSummaries => self.notice_summaries,
            UtilityJob::HandoffSummaries => self.handoff_summaries,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UtilityModelSettings {
    pub provider: String,
    pub model: Option<String>,
    pub jobs: UtilityModelJobs,
}

impl Default for UtilityModelSettings {
    fn default() -> Self {
        Self {
            provider: "auto".to_string(),
            model: None,
            jobs: UtilityModelJobs::default(),
        }
    }
}

pub(crate) fn read_utility_model_settings(settings: &Value) -> UtilityModelSettings {
    let section = settings.get("utilityModel").and_then(Value::as_object);
    let provider = section
        .and_then(|o| o.get("provider"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_else(|| "auto".to_string());
    let model = section
        .and_then(|o| o.get("model"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let jobs_obj = section
        .and_then(|o| o.get("jobs"))
        .and_then(Value::as_object);
    let job_flag = |key: &str| {
        jobs_obj
            .and_then(|o| o.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(true)
    };
    UtilityModelSettings {
        provider,
        model,
        jobs: UtilityModelJobs {
            followups: job_flag("followups"),
            read_aloud_summary: job_flag("readAloudSummary"),
            session_titles: job_flag("sessionTitles"),
            notice_summaries: job_flag("noticeSummaries"),
            handoff_summaries: job_flag("handoffSummaries"),
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UtilityOrigin {
    TurnCompletion,
    InboxNotice,
    HandoffBrief,
    #[cfg(test)]
    VoiceReadAloud,
}

#[derive(Debug, Clone)]
pub(crate) struct UtilityCaller {
    pub session_id: Option<String>,
    pub project_id: Option<String>,
    pub origin: UtilityOrigin,
    pub dedup_key: String,
}

#[derive(Debug, Clone)]
pub(crate) struct UtilityPolicy {
    pub allow_configured_provider: bool,
    pub allowed_providers: Option<BTreeSet<String>>,
    pub disabled_providers: BTreeSet<String>,
    pub timeout_ms: u64,
    pub max_output_chars: usize,
}

impl Default for UtilityPolicy {
    fn default() -> Self {
        Self {
            allow_configured_provider: true,
            allowed_providers: None,
            disabled_providers: BTreeSet::new(),
            timeout_ms: DEFAULT_UTILITY_TIMEOUT_MS,
            max_output_chars: DEFAULT_MAX_OUTPUT_CHARS,
        }
    }
}

impl UtilityPolicy {
    pub(crate) fn from_settings(settings: &Value) -> Self {
        let mut disabled_providers = BTreeSet::new();
        if let Some(arr) = settings
            .pointer("/providers/disabled")
            .and_then(Value::as_array)
        {
            for item in arr {
                if let Some(name) = item
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && !s.contains(':'))
                {
                    disabled_providers.insert(name.to_ascii_lowercase());
                }
            }
        }
        let allowed_providers = read_provider_allowlist(settings).map(|entries| {
            entries
                .into_iter()
                .map(|entry| entry.provider.to_ascii_lowercase())
                .collect::<BTreeSet<_>>()
        });
        Self {
            allow_configured_provider: true,
            allowed_providers,
            disabled_providers,
            timeout_ms: DEFAULT_UTILITY_TIMEOUT_MS,
            max_output_chars: DEFAULT_MAX_OUTPUT_CHARS,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum UtilityRoute {
    ConfiguredProvider {
        provider: String,
        model: Option<String>,
        timeout_ms: u64,
        max_output_chars: usize,
    },
    ExistingLocalFallback {
        reason: &'static str,
    },
    Disabled {
        reason: &'static str,
    },
    Denied {
        reason: &'static str,
    },
}

fn is_valid_model_id(model: &str) -> bool {
    !model.is_empty()
        && model.chars().count() <= MAX_MODEL_ID_CHARS
        && !model
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || c == '\\')
}

pub(crate) fn is_valid_provider_token(provider: &str) -> bool {
    !provider.is_empty()
        && provider.len() <= 64
        && provider
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '_'))
}

fn sanitize_title_single_line(raw: &str) -> Option<String> {
    let first = raw.lines().map(str::trim).find(|l| !l.is_empty())?;
    let stripped = first.trim_start_matches(['#', '-', '*', '>', ' ']).trim();
    sanitize_utility_output(stripped, 64)
}

fn is_utility_provider_off(provider: &str) -> bool {
    matches!(provider, "none" | "off" | "disabled")
}

pub fn ensure_utility_provider_capable(
    settings: &Value,
    provider: &str,
) -> Result<(), ProviderContractRejection> {
    if provider == "auto" || is_utility_provider_off(provider) {
        return Ok(());
    }
    ensure_provider_feature(settings, provider, ContractFeature::DisplayText)
}

pub fn utility_text_is_display_only(settings: &Value) -> bool {
    SupportedProvider::from_id(&read_utility_model_settings(settings).provider)
        .is_ok_and(|provider| !provider.descriptor().capabilities.text_only_one_shot)
}

fn ensure_provider_feature(
    settings: &Value,
    provider: &str,
    feature: ContractFeature,
) -> Result<(), ProviderContractRejection> {
    let spec = evaluate_provider_contract_action(
        None,
        &[],
        &ProviderContractAction {
            provider_id: provider,
            feature,
            requested_owner_id: None,
            actual_parent_owner_id: None,
            forwards_credentials: false,
            claims_coding_done_from_provider_signal: false,
        },
    )?;
    if feature == ContractFeature::DisplayText
        && !SupportedProvider::from_id(spec.id)
            .is_ok_and(|official| display_text_supported(official, settings))
    {
        return Err(ProviderContractRejection::UnsupportedFeature {
            provider: spec.id.to_string(),
            feature: feature.as_str(),
        });
    }
    Ok(())
}

pub(crate) fn resolve_utility_route(
    settings: &Value,
    job: UtilityJob,
    caller: &UtilityCaller,
    policy: &UtilityPolicy,
) -> UtilityRoute {
    let cfg = read_utility_model_settings(settings);
    if job == UtilityJob::ReadAloudSummary {
        return UtilityRoute::Disabled {
            reason: "contract_plain_only",
        };
    }
    if !cfg.jobs.is_enabled(job) {
        return UtilityRoute::Disabled {
            reason: "job_disabled",
        };
    }

    if let Some(ref model) = cfg.model
        && !is_valid_model_id(model)
    {
        return UtilityRoute::Denied {
            reason: "invalid_model",
        };
    }

    if caller.dedup_key.trim().is_empty() {
        return UtilityRoute::Denied {
            reason: "missing_dedup_key",
        };
    }

    let _caller_ctx = (&caller.origin, &caller.session_id, &caller.project_id);

    if is_utility_provider_off(&cfg.provider) {
        return UtilityRoute::Disabled {
            reason: "provider_off",
        };
    }

    if cfg.provider == "auto" {
        return UtilityRoute::ExistingLocalFallback {
            reason: "auto_local_only",
        };
    }

    if !is_valid_provider_token(&cfg.provider) {
        return UtilityRoute::Denied {
            reason: "invalid_provider",
        };
    }
    if policy.disabled_providers.contains(&cfg.provider) {
        return UtilityRoute::Denied {
            reason: "provider_disabled",
        };
    }
    if let Some(ref allowlist) = policy.allowed_providers
        && !allowlist.contains(&cfg.provider)
    {
        return UtilityRoute::Denied {
            reason: "provider_not_allowed",
        };
    }
    if let Err(rejection) = ensure_provider_feature(settings, &cfg.provider, job.required_feature())
    {
        return UtilityRoute::Denied {
            reason: match rejection {
                ProviderContractRejection::UnsupportedFeature { feature, .. } => feature,
                other => other.code(),
            },
        };
    }
    if !policy.allow_configured_provider {
        return UtilityRoute::Denied {
            reason: "cost_policy_denied",
        };
    }

    UtilityRoute::ConfiguredProvider {
        provider: cfg.provider,
        model: cfg.model,
        timeout_ms: policy.timeout_ms.max(100),
        max_output_chars: policy.max_output_chars.max(16),
    }
}

#[derive(Debug, Clone, Default)]
pub struct UtilityUsageContext {
    pub session_id: Option<String>,
    pub project_id: Option<String>,
    pub dedup_key: Option<String>,
}

#[derive(Debug, Clone)]
pub struct UtilityModelRequest {
    pub job: UtilityJob,
    pub prompt: String,
    pub allow_tools: bool,
    pub max_output_chars: usize,
    pub timeout_ms: u64,
    pub usage_context: Option<UtilityUsageContext>,
}

pub enum AuxiliaryUsageOutcome<'a> {
    Completed(Option<&'a CliUsageSnapshot>),
    Failed {
        usage: Option<&'a CliUsageSnapshot>,
        error_text: Option<&'a str>,
    },
    TimedOut {
        usage: Option<&'a CliUsageSnapshot>,
        error_text: Option<&'a str>,
    },
    Cancelled {
        usage: Option<&'a CliUsageSnapshot>,
        error_text: Option<&'a str>,
    },
}

impl<'a> AuxiliaryUsageOutcome<'a> {
    fn snapshot(&self) -> Option<&'a CliUsageSnapshot> {
        match self {
            Self::Completed(s) => *s,
            Self::Failed { usage, .. }
            | Self::TimedOut { usage, .. }
            | Self::Cancelled { usage, .. } => *usage,
        }
    }

    fn error_text(&self) -> Option<&'a str> {
        match self {
            Self::Completed(_) => None,
            Self::Failed { error_text, .. }
            | Self::TimedOut { error_text, .. }
            | Self::Cancelled { error_text, .. } => *error_text,
        }
    }

    fn as_log_label(&self) -> &'static str {
        match self {
            Self::Completed(_) => "completed",
            Self::Failed { .. } => "failed",
            Self::TimedOut { .. } => "timed_out",
            Self::Cancelled { .. } => "cancelled",
        }
    }
}

pub struct AuxiliaryUsageRecord<'a> {
    pub session_id: Option<&'a str>,
    pub thread_id: &'a str,
    pub turn_id: String,
    pub project_id: Option<&'a str>,
    pub provider: &'a str,
    pub account_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub turn_kind: &'static str,
    pub initiator_kind: Option<UsageInitiatorKind>,
    pub started_at: i64,
    pub outcome: AuxiliaryUsageOutcome<'a>,
}

pub async fn record_auxiliary_usage_best_effort(
    db: &Arc<DeskDb>,
    record: AuxiliaryUsageRecord<'_>,
) {
    if let Some(raw_err) = record.outcome.error_text() {
        let redacted = redact_sensitive_text_untruncated(raw_err);
        eprintln!(
            "Auxiliary model call {} ended with {}: {redacted}",
            record.turn_kind,
            record.outcome.as_log_label()
        );
    }
    let snapshot = record.outcome.snapshot();
    let provider = af_desk_db::write_usage::normalize_ledger_provider(record.provider);
    let account_id = record
        .account_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("default:{provider}"));
    let model = snapshot
        .and_then(|s| s.model.as_deref())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| record.model.map(str::trim).filter(|s| !s.is_empty()))
        .unwrap_or("default")
        .to_string();
    let real_session_id = record
        .session_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let ledger_session_id = real_session_id
        .clone()
        .unwrap_or_else(|| record.turn_kind.to_string());
    let thread_id = record.thread_id.to_string();
    let turn_id = record.turn_id;
    let project_id_hint = record
        .project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let initiator_hint = record.initiator_kind;
    let turn_kind = record.turn_kind;
    let started_at = record.started_at;
    let (input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens) =
        match snapshot {
            Some(s) => (
                s.input_tokens,
                s.output_tokens,
                s.cache_read_tokens,
                s.cache_write_tokens,
                s.reasoning_tokens,
            ),
            None => (0, 0, 0, 0, 0),
        };
    let reported_cost_usd = snapshot.and_then(|s| s.reported_cost_usd);
    let api_request_count = snapshot.and_then(CliUsageSnapshot::api_request_count);
    let cache_write_5m_tokens = snapshot.and_then(CliUsageSnapshot::cache_write_5m_tokens);
    let cache_write_1h_tokens = snapshot.and_then(CliUsageSnapshot::cache_write_1h_tokens);
    let usage_observed = snapshot.is_some_and(|s| s.usage_observed);
    let res = run_db(db, move |d| {
        let attr = match real_session_id.as_deref() {
            Some(sid) => d.session_usage_attribution(sid).ok().flatten(),
            None => None,
        };
        let project_id =
            project_id_hint.or_else(|| attr.as_ref().and_then(|a| a.project_id.clone()));
        let initiator_kind = initiator_hint
            .or_else(|| attr.as_ref().map(|a| a.initiator_kind))
            .unwrap_or(UsageInitiatorKind::Unknown);
        let input = RecordTurnUsageInput {
            session_id: ledger_session_id,
            turn_id,
            thread_id,
            project_id,
            provider,
            account_id: Some(account_id),
            model,
            role: "agent".to_string(),
            source: "utility".to_string(),
            automation_id: None,
            input_tokens,
            output_tokens,
            cache_read_tokens,
            cache_write_tokens,
            reasoning_tokens,
            reported_cost_usd,
            ts: None,
            turn_kind: Some(turn_kind.to_string()),
            api_request_count,
            last_context_tokens: None,
            cache_write_5m_tokens,
            cache_write_1h_tokens,
            idle_gap_ms: None,
            prefix_sha256: None,
            peak_context_tokens: None,
            started_at: Some(started_at),
            usage_observed,
            initiator_kind,
        };
        d.with_write_tx(|tx| record_turn_usage_on_conn(tx, &input))
    })
    .await;
    if let Err(err) = res {
        let redacted = redact_sensitive_text_untruncated(&err.to_string());
        eprintln!("Failed to persist auxiliary usage ({turn_kind}): {redacted}");
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UtilityModelError {
    Timeout,
    Failed(String),
}

pub type UtilityModelFuture<'a> =
    Pin<Box<dyn Future<Output = Result<String, UtilityModelError>> + Send + 'a>>;

pub trait UtilityModelExecutor: Send + Sync {
    fn enforces_own_timeout(&self) -> bool {
        false
    }

    fn execute<'a>(
        &'a self,
        provider: &'a str,
        model: Option<&'a str>,
        request: &'a UtilityModelRequest,
    ) -> UtilityModelFuture<'a>;
}

pub(crate) struct HostUtilityModelExecutor {
    db: Arc<DeskDb>,
    state: Weak<SessionRuntimeState>,
    data_dir: PathBuf,
}

impl HostUtilityModelExecutor {
    pub fn new(db: Arc<DeskDb>, state: Arc<SessionRuntimeState>, data_dir: PathBuf) -> Self {
        Self {
            db,
            state: Arc::downgrade(&state),
            data_dir,
        }
    }
}

pub fn make_utility_executor(
    db: Arc<DeskDb>,
    state: Arc<SessionRuntimeState>,
    data_dir: PathBuf,
) -> Arc<dyn UtilityModelExecutor> {
    #[cfg(any(test, feature = "test-support"))]
    if let Ok(guard) = state.test_utility_executor.lock()
        && let Some(exec) = guard.as_ref()
    {
        return Arc::clone(exec);
    }
    Arc::new(HostUtilityModelExecutor::new(db, state, data_dir))
}

impl UtilityModelExecutor for HostUtilityModelExecutor {
    fn enforces_own_timeout(&self) -> bool {
        true
    }

    fn execute<'a>(
        &'a self,
        provider_id: &'a str,
        model: Option<&'a str>,
        request: &'a UtilityModelRequest,
    ) -> UtilityModelFuture<'a> {
        Box::pin(async move {
            let outer_budget = request.timeout_ms.clamp(100, DEFAULT_UTILITY_TIMEOUT_MS);
            let deadline = tokio::time::Instant::now() + Duration::from_millis(outer_budget);
            if request.allow_tools {
                return Err(UtilityModelError::Failed(
                    "utility_tools_forbidden".to_string(),
                ));
            }
            let provider = SupportedProvider::from_id(provider_id)
                .map_err(|_| UtilityModelError::Failed("unsupported_provider".to_string()))?;
            let state = self
                .state
                .upgrade()
                .ok_or_else(|| UtilityModelError::Failed("server_stopping".to_string()))?;
            let mut estop_rx = state.subscribe_estop_sweep();
            let host_mode = state.current_host_mode();
            crate::policy_shadow::enforce_stop_policy(&self.db, host_mode, false, false)
                .map_err(|_| UtilityModelError::Failed("estop_active".to_string()))?;
            let settings = af_desk_db::read_settings_json(&self.data_dir);
            let autonomy = crate::policy_shadow::autonomy_input_for_kind(
                crate::policy_shadow::ExecutionAutonomyKind::BotOneShot,
                &settings,
                af_protocol::policy::ElevationGrant::Absent,
                false,
            );
            let policy_resolved = crate::policy_shadow::enforce_provider_policy(
                crate::policy_shadow::ProviderPolicyParams {
                    db: &self.db,
                    data_dir: &self.data_dir,
                    host_mode,
                    scope_paused: false,
                    project_paused: false,
                    requested_provider: provider.id(),
                    requested_model: model,
                    requested_account: None,
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                    autonomy,
                },
            )
            .map_err(|reason| UtilityModelError::Failed(reason.as_str().to_string()))?;
            let resolved_model =
                crate::policy_shadow::resolved_model_for_cli(&policy_resolved.resolved_model);
            let _turn_guard = state
                .env
                .provider_update
                .try_acquire_turn_guard(provider)
                .map_err(|_| {
                    UtilityModelError::Failed(
                        crate::provider_update::PROVIDER_UPDATE_IN_PROGRESS_CODE.to_string(),
                    )
                })?;
            let cwd_guard = TempUtilityCwd::create();
            let cli = ProviderCli::resolve(&state.env, provider, &self.data_dir, cwd_guard.path())
                .map_err(|_| UtilityModelError::Failed("provider_cli_unavailable".to_string()))?;
            let env_res = resolve_account_runtime_env(
                &self.db,
                &self.data_dir,
                provider.id(),
                None,
                None,
                true,
            )
            .await
            .map_err(|_| UtilityModelError::Failed("provider_env_unavailable".to_string()))?;
            let acc_env = AccountRuntimeEnv {
                env: env_res.env,
                env_remove: env_res.env_remove,
            };
            let system_prompt = format!(
                "Perform single utility job '{}' with no tools and return plain text <= {} chars.",
                request.job.as_key(),
                request.max_output_chars
            );
            let instructions = TurnInstructions::with_bot_identity(
                system_prompt,
                EffectiveInstructions::empty_for_compat(),
            );
            let permission = ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                true,
            );
            let mut transport = provider
                .try_launch_in(
                    Some(&self.data_dir),
                    &TurnRequest {
                        prompt: &request.prompt,
                        resume_token: None,
                        model: resolved_model.as_deref(),
                        effort: one_shot_text_effort(provider),
                        service_tier: None,
                        instructions: &instructions,
                        handoff_context: None,
                        permission,
                        isolation: IsolationScope::Bot,
                        account_env: &acc_env,
                        routing: None,
                        readonly_mcp: None,
                        session_work_items_mcp: None,
                        lsp_bridge_mcp: None,
                        inline_report_mcp: None,
                        fallback_todo_mcp: None,
                        secret_request_mcp: None,
                        skill_mcp: None,
                        external_mcp: None,
                        attachments: &[],
                        extra_readable_dirs: &[],
                        cwd: Some(&cli.cwd),
                    },
                )
                .map_err(|_| UtilityModelError::Failed("provider_launch_failed".to_string()))?;
            if estop_rx.has_changed().unwrap_or(false) {
                return Err(UtilityModelError::Failed("estop_active".to_string()));
            }
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
            let usage_sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
            let disabled_providers =
                af_desk_db::settings::disabled_providers_from_settings(&settings);
            let mut handles = TurnHandles {
                provider_label: provider.id(),
                disabled_providers: &disabled_providers,
                heartbeat_interval: state.progress_heartbeat_interval(),
                usage_sink: Some(Arc::clone(&usage_sink)),
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
            };
            let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
            let inner_timeout = remaining.saturating_sub(Duration::from_millis(500));
            if inner_timeout.is_zero() {
                return Err(UtilityModelError::Timeout);
            }
            let watch = OneShotTextWatch::attach(provider, &mut transport, &mut handles);
            let evidence = watch.evidence();
            let started_at = chrono::Utc::now().timestamp_millis();
            let usage_ctx = request.usage_context.as_ref();
            let turn_kind = request.job.ledger_turn_kind();
            let thread_id = format!("utility:{}", request.job.as_key());
            let turn_id = match usage_ctx.and_then(|c| c.dedup_key.as_deref()) {
                Some(key) if !key.trim().is_empty() => format!(
                    "{turn_kind}:{}:{}",
                    digest_hex(key),
                    af_desk_db::write::new_uuid()
                ),
                _ => format!("{turn_kind}:{}", af_desk_db::write::new_uuid()),
            };
            let mut turn_fut = std::pin::pin!(watch.run(run_turn_with_evidence(
                &cli,
                &transport,
                handles,
                evidence,
                |_| {},
            )));
            let out = tokio::select! {
                biased;
                _ = estop_rx.changed() => {
                    let _ = cancel_tx.send(());
                    let _ = tokio::time::timeout(Duration::from_millis(300), &mut turn_fut).await;
                    let snap = usage_sink.lock().ok().and_then(|g| g.clone());
                    record_auxiliary_usage_best_effort(
                        &self.db,
                        AuxiliaryUsageRecord {
                            session_id: usage_ctx.and_then(|c| c.session_id.as_deref()),
                            thread_id: &thread_id,
                            turn_id,
                            project_id: usage_ctx.and_then(|c| c.project_id.as_deref()),
                            provider: provider.id(),
                            account_id: None,
                            model: resolved_model.as_deref(),
                            turn_kind,
                            initiator_kind: None,
                            started_at,
                            outcome: AuxiliaryUsageOutcome::Cancelled {
                                usage: snap.as_ref(),
                                error_text: Some("estop_active"),
                            },
                        },
                    )
                    .await;
                    return Err(UtilityModelError::Failed("estop_active".to_string()));
                }
                res = tokio::time::timeout(inner_timeout, &mut turn_fut) => {
                    match res {
                        Err(_) => {
                            let _ = cancel_tx.send(());
                            let _ = tokio::time::timeout(Duration::from_millis(300), &mut turn_fut).await;
                            let snap = usage_sink.lock().ok().and_then(|g| g.clone());
                            record_auxiliary_usage_best_effort(
                                &self.db,
                                AuxiliaryUsageRecord {
                                    session_id: usage_ctx.and_then(|c| c.session_id.as_deref()),
                                    thread_id: &thread_id,
                                    turn_id,
                                    project_id: usage_ctx.and_then(|c| c.project_id.as_deref()),
                                    provider: provider.id(),
                                    account_id: None,
                                    model: resolved_model.as_deref(),
                                    turn_kind,
                                    initiator_kind: None,
                                    started_at,
                                    outcome: AuxiliaryUsageOutcome::TimedOut {
                                        usage: snap.as_ref(),
                                        error_text: Some("timeout"),
                                    },
                                },
                            )
                            .await;
                            return Err(UtilityModelError::Timeout);
                        }
                        Ok(Ok(ok_out)) => ok_out,
                        Ok(Err(err)) => {
                            let snap = err
                                .usage
                                .as_deref()
                                .cloned()
                                .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
                            record_auxiliary_usage_best_effort(
                                &self.db,
                                AuxiliaryUsageRecord {
                                    session_id: usage_ctx.and_then(|c| c.session_id.as_deref()),
                                    thread_id: &thread_id,
                                    turn_id,
                                    project_id: usage_ctx.and_then(|c| c.project_id.as_deref()),
                                    provider: provider.id(),
                                    account_id: None,
                                    model: resolved_model.as_deref(),
                                    turn_kind,
                                    initiator_kind: None,
                                    started_at,
                                    outcome: AuxiliaryUsageOutcome::Failed {
                                        usage: snap.as_ref(),
                                        error_text: Some(&err.message),
                                    },
                                },
                            )
                            .await;
                            return Err(UtilityModelError::Failed(
                                "provider_turn_failed".to_string(),
                            ));
                        }
                    }
                }
            };
            let snap = out
                .usage
                .clone()
                .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
            record_auxiliary_usage_best_effort(
                &self.db,
                AuxiliaryUsageRecord {
                    session_id: usage_ctx.and_then(|c| c.session_id.as_deref()),
                    thread_id: &thread_id,
                    turn_id,
                    project_id: usage_ctx.and_then(|c| c.project_id.as_deref()),
                    provider: provider.id(),
                    account_id: None,
                    model: resolved_model.as_deref(),
                    turn_kind,
                    initiator_kind: None,
                    started_at,
                    outcome: AuxiliaryUsageOutcome::Completed(snap.as_ref()),
                },
            )
            .await;
            Ok(out.parsed.text)
        })
    }
}

#[derive(Default)]
pub struct UtilityDedupCache {
    inner: Mutex<(HashSet<String>, VecDeque<String>)>,
}

impl UtilityDedupCache {
    pub(crate) fn claim(&self, key: &str) -> bool {
        let Ok(mut guard) = self.inner.lock() else {
            return false;
        };
        if guard.0.contains(key) {
            return false;
        }
        if guard.1.len() >= MAX_DEDUP_KEYS
            && let Some(evicted) = guard.1.pop_front()
        {
            guard.0.remove(&evicted);
        }
        let owned = key.to_string();
        guard.0.insert(owned.clone());
        guard.1.push_back(owned);
        true
    }
}

pub(crate) fn sanitize_utility_output(raw: &str, max_chars: usize) -> Option<String> {
    let redacted = redact_sensitive_text_untruncated(raw);
    let cleaned: String = redacted
        .chars()
        .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        return None;
    }
    let truncated: String = trimmed.chars().take(max_chars).collect();
    Some(truncated.trim().to_string()).filter(|s| !s.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct UtilityJobResult {
    pub text: Option<String>,
    pub source: &'static str,
    pub route_reason: &'static str,
    pub dedup_skipped: bool,
}

pub(crate) struct UtilityExecution<'a> {
    pub dedup: Option<&'a UtilityDedupCache>,
    pub executor: Option<&'a Arc<dyn UtilityModelExecutor>>,
}

pub(crate) async fn execute_utility_job(
    settings: &Value,
    job: UtilityJob,
    caller: &UtilityCaller,
    policy: &UtilityPolicy,
    prompt: &str,
    local_fallback: Option<&str>,
    UtilityExecution { dedup, executor }: UtilityExecution<'_>,
) -> UtilityJobResult {
    let route = resolve_utility_route(settings, job, caller, policy);
    let fallback_text =
        local_fallback.and_then(|s| sanitize_utility_output(s, policy.max_output_chars));
    match route {
        UtilityRoute::Disabled { reason } => UtilityJobResult {
            text: None,
            source: "disabled",
            route_reason: reason,
            dedup_skipped: false,
        },
        UtilityRoute::Denied { reason } => UtilityJobResult {
            text: fallback_text,
            source: "local_fallback",
            route_reason: reason,
            dedup_skipped: false,
        },
        UtilityRoute::ExistingLocalFallback { reason } => UtilityJobResult {
            text: fallback_text,
            source: "local_fallback",
            route_reason: reason,
            dedup_skipped: false,
        },
        UtilityRoute::ConfiguredProvider {
            provider,
            model,
            timeout_ms,
            max_output_chars,
        } => {
            if let Some(cache) = dedup
                && !cache.claim(&caller.dedup_key)
            {
                return UtilityJobResult {
                    text: None,
                    source: "dedup",
                    route_reason: "already_processed",
                    dedup_skipped: true,
                };
            }
            let Some(exec) = executor else {
                return UtilityJobResult {
                    text: fallback_text,
                    source: "local_fallback",
                    route_reason: "no_executor_configured",
                    dedup_skipped: false,
                };
            };
            let req = UtilityModelRequest {
                job,
                prompt: prompt.to_string(),
                allow_tools: false,
                max_output_chars,
                timeout_ms,
                usage_context: Some(UtilityUsageContext {
                    session_id: caller.session_id.clone(),
                    project_id: caller.project_id.clone(),
                    dedup_key: Some(caller.dedup_key.clone()),
                }),
            };
            let outer_timeout = if exec.enforces_own_timeout() {
                Duration::from_millis(timeout_ms.saturating_add(1_500))
            } else {
                Duration::from_millis(timeout_ms)
            };
            let outcome = tokio::time::timeout(
                outer_timeout,
                exec.execute(&provider, model.as_deref(), &req),
            )
            .await;
            match outcome {
                Ok(Ok(raw)) => match sanitize_utility_output(&raw, max_output_chars) {
                    Some(sanitized) => UtilityJobResult {
                        text: Some(sanitized),
                        source: "utility_model",
                        route_reason: "configured_provider",
                        dedup_skipped: false,
                    },
                    None => UtilityJobResult {
                        text: fallback_text,
                        source: "local_fallback",
                        route_reason: "empty_provider_output",
                        dedup_skipped: false,
                    },
                },
                Ok(Err(UtilityModelError::Timeout)) | Err(_) => UtilityJobResult {
                    text: fallback_text,
                    source: "local_fallback",
                    route_reason: "timeout",
                    dedup_skipped: false,
                },
                Ok(Err(UtilityModelError::Failed(_))) => UtilityJobResult {
                    text: fallback_text,
                    source: "local_fallback",
                    route_reason: "provider_error",
                    dedup_skipped: false,
                },
            }
        }
    }
}

pub(crate) fn is_default_session_title(title: &str) -> bool {
    let trimmed = title.trim();
    trimmed.is_empty()
        || matches!(
            trimmed.to_ascii_lowercase().as_str(),
            "new session" | "untitled" | "untitled session"
        )
        || trimmed == "새 세션"
        || trimmed == "제목 없음"
}

pub(crate) fn local_session_title_from_reply(reply: &str) -> Option<String> {
    let first_line = reply.lines().map(str::trim).find(|line| !line.is_empty())?;
    let stripped = first_line
        .trim_start_matches(['#', '-', '*', '>', ' '])
        .trim();
    sanitize_utility_output(stripped, 64)
}

fn first_line_title_after_first_turn(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<String>, af_desk_db::DbError> {
    let Some(title) = db.get_session(session_id)?.title else {
        return Ok(None);
    };
    let has_earlier_reply = db
        .list_turns(session_id)?
        .iter()
        .any(|turn| turn.id != turn_id && turn.status == "completed");
    if has_earlier_reply {
        return Ok(None);
    }
    let first_line = db
        .list_items(session_id)?
        .iter()
        .find(|record| record.item["kind"] == "user_message")
        .and_then(|record| record.item["input"]["text"].as_str())
        .and_then(af_desk_db::write_sessions::derive_first_line_title);
    Ok(first_line.filter(|line| *line == title))
}

fn update_automatic_session_title(
    db: &DeskDb,
    session_id: &str,
    first_line_title: Option<&str>,
    candidate: &str,
) -> Result<bool, af_desk_db::DbError> {
    let updated = db.with_write_tx(|tx| {
        let rows = match first_line_title {
            Some(current) => tx.execute(
                "UPDATE sessions SET title = ?1 WHERE id = ?2 AND title = ?3 AND deleted_at IS NULL",
                [candidate, session_id, current],
            )?,
            None => tx.execute(
                "UPDATE sessions
                 SET title = ?1
                 WHERE id = ?2 AND deleted_at IS NULL
                   AND (title IS NULL OR TRIM(title) = '' OR LOWER(TRIM(title)) IN ('new session', 'untitled', 'untitled session') OR TRIM(title) IN ('새 세션', '제목 없음'))",
                [candidate, session_id],
            )?,
        };
        Ok(rows > 0)
    })?;
    if updated {
        let session = db.get_session(session_id)?;
        let updated_val = serialize_session_record_value(&session)?;
        db.with_write_tx(|tx| {
            af_desk_db::write::append_event_on_conn(
                tx,
                Some(session_id),
                "session.updated",
                &json!({ "session": updated_val }),
            )
        })?;
    }
    Ok(updated)
}

pub(crate) struct PostTurnRuntime {
    pub db: Arc<DeskDb>,
    pub state: Arc<SessionRuntimeState>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
}

pub(crate) fn spawn_post_turn_utility_jobs(
    runtime: PostTurnRuntime,
    session: &SessionRecord,
    turn_id: &str,
    assistant_text: &str,
    settings: Value,
) {
    let PostTurnRuntime {
        db,
        state,
        realtime,
        data_dir,
    } = runtime;
    let session_id = session.id.clone();
    let project_id = session.project_id.clone();
    let turn_id_owned = turn_id.to_string();
    let reply_owned = assistant_text.to_string();
    let initial_title = session.title.clone();
    tokio::spawn(async move {
        let exec = make_utility_executor(Arc::clone(&db), Arc::clone(&state), data_dir);
        let mut policy = UtilityPolicy::from_settings(&settings);
        policy.timeout_ms = DEFAULT_UTILITY_TIMEOUT_MS;
        static DEDUP: std::sync::OnceLock<UtilityDedupCache> = std::sync::OnceLock::new();
        let dedup = DEDUP.get_or_init(UtilityDedupCache::default);

        let first_line_title = {
            let db_t = Arc::clone(&db);
            let sid_t = session_id.clone();
            let tid_t = turn_id_owned.clone();
            tokio::task::spawn_blocking(move || {
                first_line_title_after_first_turn(&db_t, &sid_t, &tid_t)
            })
            .await
            .ok()
            .and_then(Result::ok)
            .flatten()
        };
        if first_line_title.is_some()
            || is_default_session_title(initial_title.as_deref().unwrap_or(""))
        {
            let title_key = format!(
                "turn:{turn_id_owned}:{}",
                UtilityJob::SessionTitles.as_key()
            );
            let title_caller = UtilityCaller {
                session_id: Some(session_id.clone()),
                project_id: project_id.clone(),
                origin: UtilityOrigin::TurnCompletion,
                dedup_key: title_key,
            };
            let local_title = if first_line_title.is_some() {
                None
            } else {
                local_session_title_from_reply(&reply_owned)
            };
            let title_res = execute_utility_job(
                &settings,
                UtilityJob::SessionTitles,
                &title_caller,
                &policy,
                &reply_owned,
                local_title.as_deref(),
                UtilityExecution {
                    dedup: Some(dedup),
                    executor: Some(&exec),
                },
            )
            .await;
            if let Some(candidate) = title_res
                .text
                .as_deref()
                .and_then(sanitize_title_single_line)
            {
                let db_t = Arc::clone(&db);
                let sid_t = session_id.clone();
                if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                    update_automatic_session_title(
                        &db_t,
                        &sid_t,
                        first_line_title.as_deref(),
                        &candidate,
                    )
                })
                .await
                {
                    sync_db_events_and_notify(&db, &realtime).await;
                }
            }
        }

        let followups_enabled = settings
            .pointer("/followups/enabled")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        if followups_enabled {
            let followup_key = format!("turn:{turn_id_owned}:{}", UtilityJob::Followups.as_key());
            let followup_caller = UtilityCaller {
                session_id: Some(session_id.clone()),
                project_id: project_id.clone(),
                origin: UtilityOrigin::TurnCompletion,
                dedup_key: followup_key,
            };
            let followup_res = execute_utility_job(
                &settings,
                UtilityJob::Followups,
                &followup_caller,
                &policy,
                &reply_owned,
                None,
                UtilityExecution {
                    dedup: Some(dedup),
                    executor: Some(&exec),
                },
            )
            .await;
            if let Some(raw_followups) = followup_res.text {
                let suggestions: Vec<Value> = raw_followups
                    .lines()
                    .map(|l| l.trim().trim_start_matches(['-', '*', ' ']).trim())
                    .filter(|l| !l.is_empty())
                    .take(4)
                    .map(|p| json!({ "prompt": p }))
                    .collect();
                if !suggestions.is_empty() {
                    let db_f = Arc::clone(&db);
                    let sid_f = session_id.clone();
                    let tid_f = turn_id_owned.clone();
                    if let Ok(Ok(true)) = tokio::task::spawn_blocking(move || {
                        persist_followups_item(&db_f, &sid_f, &tid_f, &suggestions)
                    })
                    .await
                    {
                        sync_db_events_and_notify(&db, &realtime).await;
                    }
                }
            }
        }
    });
}

pub fn normalize_legacy_utility_followups(items: &mut [Value]) {
    for item in items {
        let Some(obj) = item.as_object_mut() else {
            continue;
        };
        if obj.get("kind").and_then(Value::as_str) == Some("followups")
            && obj.get("source").and_then(Value::as_str) == Some("utility")
            && obj.get("status").is_none()
        {
            obj.insert("status".to_string(), Value::String("completed".to_string()));
        }
    }
}

fn sanitize_followup_suggestions(suggestions: &[Value]) -> Vec<Value> {
    let mut out = Vec::new();
    for entry in suggestions {
        let Some(obj) = entry.as_object() else {
            continue;
        };
        let Some(prompt) = obj
            .get("prompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let mut item = json!({ "prompt": prompt });
        if let Some(label) = obj
            .get("label")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            && let Some(m) = item.as_object_mut()
        {
            m.insert("label".to_string(), Value::String(label.to_string()));
        }
        out.push(item);
        if out.len() >= 4 {
            break;
        }
    }
    out
}

pub(crate) fn persist_followups_item(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    suggestions: &[Value],
) -> Result<bool, af_desk_db::DbError> {
    let validated = sanitize_followup_suggestions(suggestions);
    if validated.is_empty() {
        return Ok(false);
    }
    let item_id = af_desk_db::write::new_uuid();
    let now = af_desk_db::write::now_iso();
    db.with_write_tx(|tx| {
        let turn_row: Option<(String, String)> = {
            let mut stmt = tx.prepare(
                "SELECT thread_id, status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            )?;
            let mut rows = stmt.query([session_id, turn_id])?;
            if let Some(row) = rows.next()? {
                Some((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            } else {
                None
            }
        };
        let Some((thread_id, turn_status)) = turn_row else {
            return Ok(false);
        };
        if turn_status != "completed" {
            return Ok(false);
        }
        let already_exists: Option<i64> = {
            let mut stmt = tx.prepare(
                "SELECT 1 FROM items WHERE session_id = ?1 AND turn_id = ?2 AND kind = 'followups' LIMIT 1",
            )?;
            let mut rows = stmt.query([session_id, turn_id])?;
            rows.next()?.map(|r| r.get(0)).transpose()?
        };
        if already_exists.is_some() {
            return Ok(false);
        }
        let item_json = json!({
            "id": item_id,
            "kind": "followups",
            "status": "completed",
            "source": "utility",
            "suggestions": validated,
        });
        let data_str = serde_json::to_string(&item_json)?;
        tx.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, COALESCE((SELECT MAX(position) FROM items WHERE session_id = ?1), 0) + 1, 'followups', 'completed', ?5, ?6, ?6)",
            [
                session_id,
                item_id.as_str(),
                thread_id.as_str(),
                turn_id,
                data_str.as_str(),
                now.as_str(),
            ],
        )?;
        let event_payload = json!({
            "type": "item.completed",
            "sessionId": session_id,
            "threadId": thread_id,
            "turnId": turn_id,
            "item": item_json,
        });
        af_desk_db::write::append_event_on_conn(
            tx,
            Some(session_id),
            "agent.item.completed",
            &event_payload,
        )?;
        Ok(true)
    })
}

pub async fn resolve_notice_summary_with_executor(
    settings: &Value,
    notice_id: &str,
    raw_text: &str,
    dedup: Option<&UtilityDedupCache>,
    executor: Option<&Arc<dyn UtilityModelExecutor>>,
) -> Option<String> {
    let policy = UtilityPolicy::from_settings(settings);
    let dedup_key = format!(
        "notice:{notice_id}:{}:{}",
        digest_hex(raw_text),
        UtilityJob::NoticeSummaries.as_key()
    );
    let caller = UtilityCaller {
        session_id: None,
        project_id: None,
        origin: UtilityOrigin::InboxNotice,
        dedup_key,
    };
    let res = execute_utility_job(
        settings,
        UtilityJob::NoticeSummaries,
        &caller,
        &policy,
        raw_text,
        None,
        UtilityExecution { dedup, executor },
    )
    .await;
    res.text.and_then(|s| sanitize_utility_output(&s, 200))
}

pub async fn resolve_handoff_summary_with_executor(
    settings: &Value,
    dedup_key: &str,
    source_text: &str,
    dedup: Option<&UtilityDedupCache>,
    executor: Option<&Arc<dyn UtilityModelExecutor>>,
) -> Option<String> {
    let policy = UtilityPolicy::from_settings(settings);
    let caller = UtilityCaller {
        session_id: None,
        project_id: None,
        origin: UtilityOrigin::HandoffBrief,
        dedup_key: dedup_key.to_string(),
    };
    execute_utility_job(
        settings,
        UtilityJob::HandoffSummaries,
        &caller,
        &policy,
        source_text,
        None,
        UtilityExecution { dedup, executor },
    )
    .await
    .text
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;
    use crate::agy_sandbox_support::probe_agy_pm_sandbox_support;

    struct FakeUtilityExecutor {
        calls: AtomicUsize,
        last_allow_tools: Mutex<Option<bool>>,
        last_provider: Mutex<Option<String>>,
        response: Result<String, UtilityModelError>,
        delay_ms: u64,
    }

    impl FakeUtilityExecutor {
        fn ok(text: &str) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                last_allow_tools: Mutex::new(None),
                last_provider: Mutex::new(None),
                response: Ok(text.to_string()),
                delay_ms: 0,
            })
        }

        pub fn timeout(delay_ms: u64) -> Arc<Self> {
            Arc::new(Self {
                calls: AtomicUsize::new(0),
                last_allow_tools: Mutex::new(None),
                last_provider: Mutex::new(None),
                response: Ok("late".to_string()),
                delay_ms,
            })
        }
    }

    impl UtilityModelExecutor for FakeUtilityExecutor {
        fn execute<'a>(
            &'a self,
            provider: &'a str,
            _model: Option<&'a str>,
            request: &'a UtilityModelRequest,
        ) -> UtilityModelFuture<'a> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            assert!(request.max_output_chars > 0);
            assert!(!request.prompt.is_empty());
            let _ = request.job;
            *self.last_allow_tools.lock().expect("lock") = Some(request.allow_tools);
            *self.last_provider.lock().expect("lock") = Some(provider.to_string());
            let delay = self.delay_ms;
            let resp = self.response.clone();
            Box::pin(async move {
                if delay > 0 {
                    tokio::time::sleep(Duration::from_millis(delay)).await;
                }
                resp
            })
        }
    }

    #[tokio::test]
    async fn capabilities_utility_model_routes_all_job_keys() {
        assert_eq!(UtilityJob::ALL.len(), 5);
        for key in [
            "followups",
            "readAloudSummary",
            "sessionTitles",
            "noticeSummaries",
            "handoffSummaries",
        ] {
            assert_eq!(UtilityJob::from_key(key).map(UtilityJob::as_key), Some(key));
        }
        assert!(UtilityJob::from_key("triage").is_none());
        assert!(UtilityJob::from_key("compaction").is_none());
        assert!(UtilityJob::from_key("title").is_none());
        assert!(UtilityJob::from_key("summary").is_none());

        let settings = json!({
            "providers": {
                "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }]
            },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": {
                    "followups": true,
                    "readAloudSummary": true,
                    "sessionTitles": true,
                    "noticeSummaries": false,
                    "handoffSummaries": false
                }
            },
            "voice": {
                "readAloud": {
                    "content": "full"
                }
            }
        });
        let policy = UtilityPolicy::from_settings(&settings);
        let fake = FakeUtilityExecutor::ok("Summary ok");
        let exec: Arc<dyn UtilityModelExecutor> = fake.clone();

        for job in [UtilityJob::Followups, UtilityJob::SessionTitles] {
            let caller = UtilityCaller {
                session_id: Some("s-1".to_string()),
                project_id: Some("p-1".to_string()),
                origin: UtilityOrigin::TurnCompletion,
                dedup_key: format!("job-{}", job.as_key()),
            };
            let res = execute_utility_job(
                &settings,
                job,
                &caller,
                &policy,
                "prompt",
                Some("local"),
                UtilityExecution {
                    dedup: None,
                    executor: Some(&exec),
                },
            )
            .await;
            assert_eq!(res.source, "utility_model", "job={}", job.as_key());
            assert_eq!(res.text.as_deref(), Some("Summary ok"));
            assert_eq!(*fake.last_allow_tools.lock().expect("lock"), Some(false));
        }

        let handoff_fallback = resolve_handoff_summary_with_executor(
            &settings,
            "handoff:1",
            "Last reply quote",
            None,
            Some(&exec),
        )
        .await;
        assert_eq!(handoff_fallback, None);

        let auto_settings = json!({
            "providers": {
                "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }]
            },
            "utilityModel": {
                "provider": "auto",
                "model": null,
                "jobs": { "followups": true, "sessionTitles": true, "handoffSummaries": true, "noticeSummaries": true }
            }
        });
        let auto_policy = UtilityPolicy::from_settings(&auto_settings);
        let auto_caller = UtilityCaller {
            session_id: Some("s-auto".to_string()),
            project_id: None,
            origin: UtilityOrigin::TurnCompletion,
            dedup_key: "auto:1".to_string(),
        };
        let auto_calls_before = fake.calls.load(Ordering::SeqCst);
        let auto_res = execute_utility_job(
            &auto_settings,
            UtilityJob::Followups,
            &auto_caller,
            &auto_policy,
            "prompt",
            Some("local"),
            UtilityExecution {
                dedup: None,
                executor: Some(&exec),
            },
        )
        .await;
        assert_eq!(auto_res.source, "local_fallback");
        assert_eq!(auto_res.route_reason, "auto_local_only");
        assert_eq!(
            resolve_handoff_summary_with_executor(
                &auto_settings,
                "handoff:auto",
                "Last reply quote",
                None,
                Some(&exec),
            )
            .await,
            None
        );
        assert_eq!(
            resolve_notice_summary_with_executor(
                &auto_settings,
                "n-auto",
                "Long raw notice body",
                None,
                Some(&exec),
            )
            .await,
            None
        );
        assert_eq!(fake.calls.load(Ordering::SeqCst), auto_calls_before);

        let long_title = format!("Line one {}\nLine two ignored", "a".repeat(120));
        let clamped = sanitize_title_single_line(&long_title).expect("title");
        assert!(!clamped.contains('\n'));
        assert!(clamped.chars().count() <= 64);

        let handoff_routed = resolve_handoff_summary_with_executor(
            &settings,
            "handoff:2",
            "Fallback quote",
            None,
            Some(&exec),
        )
        .await;
        assert_eq!(handoff_routed, None);
        let handoff_enabled_settings = json!({
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": { "provider": "claude", "model": "haiku-4.5", "jobs": { "handoffSummaries": true } }
        });
        let handoff_enabled = resolve_handoff_summary_with_executor(
            &handoff_enabled_settings,
            "handoff:3",
            "Fallback quote",
            None,
            Some(&exec),
        )
        .await;
        assert_eq!(handoff_enabled.as_deref(), Some("Summary ok"));
        let notice_settings = json!({
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": { "provider": "claude", "model": "haiku-4.5", "jobs": { "noticeSummaries": true } }
        });
        let notice_summary = resolve_notice_summary_with_executor(
            &notice_settings,
            "n-exec-1",
            "Long raw notice body",
            None,
            Some(&exec),
        )
        .await;
        assert_eq!(notice_summary.as_deref(), Some("Summary ok"));

        let notice_caller = UtilityCaller {
            session_id: None,
            project_id: None,
            origin: UtilityOrigin::InboxNotice,
            dedup_key: "notice-1".to_string(),
        };
        let notice_res = execute_utility_job(
            &settings,
            UtilityJob::NoticeSummaries,
            &notice_caller,
            &policy,
            "prompt",
            Some("raw notice"),
            UtilityExecution {
                dedup: None,
                executor: Some(&exec),
            },
        )
        .await;
        assert_eq!(notice_res.source, "disabled");
        assert_eq!(notice_res.text, None);

        let voice_caller = UtilityCaller {
            session_id: None,
            project_id: None,
            origin: UtilityOrigin::VoiceReadAloud,
            dedup_key: "voice-1".to_string(),
        };
        assert_eq!(
            resolve_utility_route(
                &settings,
                UtilityJob::ReadAloudSummary,
                &voice_caller,
                &policy
            ),
            UtilityRoute::Disabled {
                reason: "contract_plain_only"
            }
        );
        let voice_summary_mode = json!({
            "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
            "utilityModel": { "provider": "claude", "model": "haiku-4.5", "jobs": { "readAloudSummary": true } },
            "voice": { "readAloud": { "content": "summary" } }
        });
        let voice_summary_policy = UtilityPolicy::from_settings(&voice_summary_mode);
        assert_eq!(
            resolve_utility_route(
                &voice_summary_mode,
                UtilityJob::ReadAloudSummary,
                &voice_caller,
                &voice_summary_policy
            ),
            UtilityRoute::Disabled {
                reason: "contract_plain_only"
            }
        );

        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("mem db");
        let (sess, _) = db
            .create_session(
                &json!({ "title": "New session", "provider": "claude", "startedBy": { "kind": "user" } }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create sess");
        db.update_session(&sess.id, &json!({ "title": "User Custom Title" }))
            .expect("user rename");
        assert!(!update_automatic_session_title(&db, &sess.id, None, "Auto Title").unwrap());
        assert_eq!(
            db.get_session(&sess.id).unwrap().title.as_deref(),
            Some("User Custom Title")
        );

        let turn = db
            .append_session_turn_with_model(
                &sess.id,
                "message",
                &json!({ "text": "hello", "clientMessageId": "cm-1" }),
                None,
                &af_desk_db::write_sessions::TurnEffortPatch::default(),
                af_desk_db::write_sessions::TurnOrigin::Host,
            )
            .expect("append turn");
        let turn_id = turn["turnId"].as_str().expect("turnId");
        assert!(
            !persist_followups_item(&db, &sess.id, turn_id, &[json!({ "prompt": "Too early" })])
                .expect("reject incomplete turn")
        );
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1 AND id = ?2",
                [sess.id.as_str(), turn_id],
            )?;
            Ok(())
        })
        .expect("complete turn");
        assert!(
            persist_followups_item(
                &db,
                &sess.id,
                turn_id,
                &[json!({ "prompt": "Next step?", "label": "Next" })]
            )
            .expect("persist followups")
        );
        assert!(
            !persist_followups_item(&db, &sess.id, turn_id, &[json!({ "prompt": "Duplicate?" })])
                .expect("dedup followups")
        );
        let items = db.list_items(&sess.id).expect("list items");
        let followup = items
            .iter()
            .find(|r| r.item["kind"] == "followups")
            .expect("followup item");
        assert_eq!(followup.item["status"], "completed");
        assert_eq!(followup.item["source"], "utility");
        assert_eq!(followup.item["suggestions"][0]["prompt"], "Next step?");
        assert_eq!(followup.item["suggestions"][0]["label"], "Next");
        assert!(followup.item.get("id").and_then(Value::as_str).is_some());
        let events = db.list_events_after(0, 500).expect("events");
        let completed_evt = events
            .iter()
            .find(|e| {
                e.event_type == "agent.item.completed" && e.payload["item"]["kind"] == "followups"
            })
            .expect("agent.item.completed followup event");
        assert_eq!(completed_evt.payload["type"], "item.completed");
        assert_eq!(completed_evt.payload["sessionId"], sess.id);
        assert!(
            completed_evt.payload["threadId"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        assert_eq!(completed_evt.payload["turnId"], turn_id);
        assert_eq!(completed_evt.payload["item"], followup.item);
        let title_evt = events
            .iter()
            .find(|e| e.event_type == "session.updated")
            .expect("session.updated");
        assert!(title_evt.payload.get("session").is_some());
        let mut legacy = vec![json!({
            "id": "legacy-1",
            "kind": "followups",
            "source": "utility",
            "suggestions": [{ "prompt": "Keep me" }]
        })];
        normalize_legacy_utility_followups(&mut legacy);
        assert_eq!(legacy[0]["status"], "completed");
        let cwd_path = {
            let guard = TempUtilityCwd::create();
            let p = guard.path().to_path_buf();
            assert!(p.exists());
            p
        };
        assert!(!cwd_path.exists());
    }

    #[test]
    fn late_automatic_title_is_not_written_to_a_deleted_session() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("mem db");
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "startedBy": { "kind": "user" } }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create sess");
        assert_eq!(sess.title, None);
        db.delete_session(&sess.id, |_| None).expect("delete sess");

        assert!(!update_automatic_session_title(&db, &sess.id, None, "Late Title").unwrap());
        let title: Option<String> = db
            .with_write_tx(|tx| {
                Ok(tx.query_row(
                    "SELECT title FROM sessions WHERE id = ?1",
                    [sess.id.as_str()],
                    |row| row.get(0),
                )?)
            })
            .expect("read title");
        assert_eq!(title, None);
    }

    #[tokio::test]
    async fn utility_jobs_call_a_model_only_on_providers_with_the_one_shot_capability() {
        let jobs = [
            UtilityJob::SessionTitles,
            UtilityJob::NoticeSummaries,
            UtilityJob::Followups,
            UtilityJob::HandoffSummaries,
        ];
        for (provider, job, sandbox) in SupportedProvider::ALL.into_iter().flat_map(|provider| {
            jobs.into_iter()
                .flat_map(move |job| [false, true].map(|sandbox| (provider, job, sandbox)))
        }) {
            let settings = json!({
                "providers": { "agyReadOnlySandbox": sandbox },
                "utilityModel": { "provider": provider.id() }
            });
            let fake = FakeUtilityExecutor::ok("Summary ok");
            let exec: Arc<dyn UtilityModelExecutor> = fake.clone();
            let caller = UtilityCaller {
                session_id: None,
                project_id: None,
                origin: UtilityOrigin::InboxNotice,
                dedup_key: format!("one-shot-{}-{}", provider.id(), job.as_key()),
            };
            let policy = UtilityPolicy::from_settings(&settings);
            let result = execute_utility_job(
                &settings,
                job,
                &caller,
                &policy,
                "prompt",
                None,
                UtilityExecution {
                    dedup: None,
                    executor: Some(&exec),
                },
            )
            .await;
            let caps = provider.descriptor().capabilities;
            let (allowed, reason) = match job {
                UtilityJob::SessionTitles | UtilityJob::NoticeSummaries => {
                    let sandboxed = sandbox && probe_agy_pm_sandbox_support().is_supported();
                    (
                        caps.text_only_one_shot || (caps.display_only_text.is_some() && sandboxed),
                        "display_text",
                    )
                }
                _ => (caps.text_only_one_shot, "text_only_one_shot"),
            };
            if allowed {
                assert_eq!(result.text.as_deref(), Some("Summary ok"));
                assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
            } else {
                assert_eq!(result.text, None);
                assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
                assert_eq!(
                    resolve_utility_route(&settings, job, &caller, &policy),
                    UtilityRoute::Denied { reason }
                );
            }
        }
    }

    #[tokio::test]
    async fn capabilities_utility_model_denied_and_fallback() {
        let caller = UtilityCaller {
            session_id: Some("s-1".to_string()),
            project_id: None,
            origin: UtilityOrigin::TurnCompletion,
            dedup_key: "turn-1:title".to_string(),
        };
        let fake = FakeUtilityExecutor::ok("should-not-run");
        let exec: Arc<dyn UtilityModelExecutor> = fake.clone();

        let disabled_settings = json!({
            "providers": {
                "disabled": ["claude"],
                "allowlist": [{ "provider": "codex", "model": "default" }]
            },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": { "sessionTitles": true }
            }
        });
        let disabled_policy = UtilityPolicy::from_settings(&disabled_settings);
        let res = execute_utility_job(
            &disabled_settings,
            UtilityJob::SessionTitles,
            &caller,
            &disabled_policy,
            "prompt",
            Some("Local fallback title"),
            UtilityExecution {
                dedup: None,
                executor: Some(&exec),
            },
        )
        .await;
        assert_eq!(res.source, "local_fallback");
        assert_eq!(res.route_reason, "provider_disabled");
        assert_eq!(res.text.as_deref(), Some("Local fallback title"));
        assert_eq!(fake.calls.load(Ordering::SeqCst), 0);

        let bad_model_settings = json!({
            "providers": {
                "allowlist": [{ "provider": "claude", "model": "default" }]
            },
            "utilityModel": {
                "provider": "claude",
                "model": "bad model\nwith newline",
                "jobs": { "sessionTitles": true }
            }
        });
        let allow_policy = UtilityPolicy::from_settings(&bad_model_settings);
        let bad_model_res = execute_utility_job(
            &bad_model_settings,
            UtilityJob::SessionTitles,
            &caller,
            &allow_policy,
            "prompt",
            Some("Fallback"),
            UtilityExecution {
                dedup: None,
                executor: Some(&exec),
            },
        )
        .await;
        assert_eq!(bad_model_res.source, "local_fallback");
        assert_eq!(bad_model_res.route_reason, "invalid_model");
        assert_eq!(fake.calls.load(Ordering::SeqCst), 0);

        let valid_settings = json!({
            "providers": {
                "allowlist": [{ "provider": "claude", "model": "default" }]
            },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": { "sessionTitles": true }
            }
        });
        let mut short_policy = UtilityPolicy::from_settings(&valid_settings);
        short_policy.timeout_ms = 100;
        let slow = FakeUtilityExecutor::timeout(500);
        let slow_exec: Arc<dyn UtilityModelExecutor> = slow.clone();
        let timeout_res = execute_utility_job(
            &valid_settings,
            UtilityJob::SessionTitles,
            &caller,
            &short_policy,
            "prompt",
            Some("Fallback after timeout"),
            UtilityExecution {
                dedup: None,
                executor: Some(&slow_exec),
            },
        )
        .await;
        assert_eq!(timeout_res.source, "local_fallback");
        assert_eq!(timeout_res.route_reason, "timeout");
        assert_eq!(timeout_res.text.as_deref(), Some("Fallback after timeout"));
        assert_eq!(slow.calls.load(Ordering::SeqCst), 1);

        let err_exec: Arc<dyn UtilityModelExecutor> = Arc::new(FakeUtilityExecutor {
            calls: AtomicUsize::new(0),
            last_allow_tools: Mutex::new(None),
            last_provider: Mutex::new(None),
            response: Err(UtilityModelError::Failed("boom".to_string())),
            delay_ms: 0,
        });
        let err_res = execute_utility_job(
            &valid_settings,
            UtilityJob::SessionTitles,
            &caller,
            &allow_policy,
            "prompt",
            Some("Fallback after error"),
            UtilityExecution {
                dedup: None,
                executor: Some(&err_exec),
            },
        )
        .await;
        assert_eq!(err_res.source, "local_fallback");
        assert_eq!(err_res.route_reason, "provider_error");

        let explicit_timeout: Arc<dyn UtilityModelExecutor> = Arc::new(FakeUtilityExecutor {
            calls: AtomicUsize::new(0),
            last_allow_tools: Mutex::new(None),
            last_provider: Mutex::new(None),
            response: Err(UtilityModelError::Timeout),
            delay_ms: 0,
        });
        let explicit_timeout_res = execute_utility_job(
            &valid_settings,
            UtilityJob::SessionTitles,
            &caller,
            &allow_policy,
            "prompt",
            Some("Fallback after explicit timeout"),
            UtilityExecution {
                dedup: None,
                executor: Some(&explicit_timeout),
            },
        )
        .await;
        assert_eq!(explicit_timeout_res.route_reason, "timeout");

        let dedup = UtilityDedupCache::default();
        let first = execute_utility_job(
            &valid_settings,
            UtilityJob::SessionTitles,
            &caller,
            &allow_policy,
            "prompt",
            Some("Fallback"),
            UtilityExecution {
                dedup: Some(&dedup),
                executor: Some(&exec),
            },
        )
        .await;
        let second = execute_utility_job(
            &valid_settings,
            UtilityJob::SessionTitles,
            &caller,
            &allow_policy,
            "prompt",
            Some("Fallback"),
            UtilityExecution {
                dedup: Some(&dedup),
                executor: Some(&exec),
            },
        )
        .await;
        assert_eq!(first.source, "utility_model");
        assert!(second.dedup_skipped);
        assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn spawn_post_turn_utility_jobs_notifies_automatic_title_before_followups_finish() {
        struct BlockingFollowupsExecutor {
            release_followups: Arc<tokio::sync::Notify>,
        }

        impl UtilityModelExecutor for BlockingFollowupsExecutor {
            fn execute<'a>(
                &'a self,
                _provider: &'a str,
                _model: Option<&'a str>,
                request: &'a UtilityModelRequest,
            ) -> UtilityModelFuture<'a> {
                match request.job {
                    UtilityJob::SessionTitles => {
                        Box::pin(async move { Ok("Instant Auto Title".to_string()) })
                    }
                    UtilityJob::Followups => {
                        let gate = Arc::clone(&self.release_followups);
                        Box::pin(async move {
                            gate.notified().await;
                            Ok("- Follow up".to_string())
                        })
                    }
                    _ => Box::pin(async move { Ok("ok".to_string()) }),
                }
            }
        }

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("mem db"),
        );
        let (sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "startedBy": { "kind": "user" } }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("create sess");
        let state = Arc::new(SessionRuntimeState::new(Arc::new(
            crate::runtime_state::BotRuntimeState::new(Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        )));
        let release_followups = Arc::new(tokio::sync::Notify::new());
        *state.test_utility_executor.lock().expect("lock") =
            Some(Arc::new(BlockingFollowupsExecutor {
                release_followups: Arc::clone(&release_followups),
            }));
        let realtime = Arc::new(crate::event_hub::Batch4State::default());
        sync_db_events_and_notify(&db, &realtime).await;
        let mut rx = realtime.subscribe();

        let data_dir =
            std::env::temp_dir().join(format!("af-auto-title-notify-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&data_dir).expect("mkdir data_dir");
        let settings = json!({
            "providers": {
                "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }]
            },
            "utilityModel": {
                "provider": "claude",
                "model": "haiku-4.5",
                "jobs": {
                    "sessionTitles": true,
                    "followups": true
                }
            },
            "followups": { "enabled": true }
        });
        let turn_id = format!("t-auto-title-{}", uuid::Uuid::new_v4());
        spawn_post_turn_utility_jobs(
            PostTurnRuntime {
                db: Arc::clone(&db),
                state: Arc::clone(&state),
                realtime: Arc::clone(&realtime),
                data_dir: data_dir.clone(),
            },
            &sess,
            &turn_id,
            "Assistant response body",
            settings,
        );

        let ev = tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let item = rx.recv().await.expect("realtime event");
                if item.event_type == "session.updated"
                    && item.session_id.as_deref() == Some(sess.id.as_str())
                {
                    break item;
                }
            }
        })
        .await
        .expect("session.updated must arrive before followups finish");
        assert_eq!(ev.payload["session"]["title"], "Instant Auto Title");

        release_followups.notify_one();
        let _ = std::fs::remove_dir_all(&data_dir);
    }

    fn write_fake_cli(dir: &std::path::Path, name: &str, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let path = dir.join(name);
        std::fs::write(&path, script).expect("write fake cli");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        path
    }

    #[tokio::test]
    async fn host_utility_executor_records_usage_for_four_providers_and_preserves_context() {
        let root = std::env::temp_dir().join(format!("af-util-usage-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).expect("mkdir");
        std::fs::write(
            data_dir.join("settings.json"),
            serde_json::to_string(&json!({
                "providers": {
                    "agyReadOnlySandbox": true,
                    "allowlist": [
                        { "provider": "claude", "model": "test-model" },
                        { "provider": "codex", "model": "test-model" },
                        { "provider": "agy", "model": "test-model" },
                        { "provider": "grok", "model": "test-model" }
                    ]
                }
            }))
            .expect("serialize settings"),
        )
        .expect("settings");

        let claude_script = r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"c-t1"}'
printf '%s\n' '{"type":"assistant","message":{"id":"m1","model":"claude-haiku-4-5","content":[{"type":"text","text":"Title Claude"}],"usage":{"input_tokens":11,"output_tokens":7,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}}'
printf '%s\n' '{"type":"result","subtype":"success","session_id":"c-t1","result":"Title Claude","usage":{"input_tokens":11,"output_tokens":7,"cache_read_input_tokens":3,"cache_creation_input_tokens":2}}'
"#;
        let codex_script = r#"#!/bin/sh
cat >/dev/null
printf '%s\n' '{"type":"thread.started","thread_id":"x-t1"}'
printf '%s\n' '{"type":"item.completed","item":{"id":"i1","type":"agent_message","text":"Title Codex"}}'
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":25,"cached_input_tokens":5,"output_tokens":9}}'
"#;
        let agy_script = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) result='{"protocolVersion":1}' ;;
    *'"method":"session/new"'*) result='{"sessionId":"a1","modes":{"currentModeId":"default","availableModes":[{"id":"default"},{"id":"plan"}]},"configOptions":[{"id":"thought_level","type":"select","currentValue":"high","options":[{"value":"low"},{"value":"high"}]}]}' ;;
    *'"method":"session/set_config_option"'*) result='{"configOptions":[]}' ;;
    *'"method":"session/set_mode"'*) result='{"modeId":"plan"}' ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"a1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Title Agy"}}}}'
      result='{"stopReason":"end_turn","usage":{"inputTokens":31,"outputTokens":13,"thoughtTokens":4,"cachedReadTokens":6,"cachedWriteTokens":2}}' ;;
    *'"method"'*) result='{}' ;;
    *) continue ;;
  esac
  [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
        let grok_script = r#"#!/bin/sh
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/.*"id":\([0-9][0-9]*\).*/\1/p')
  case "$line" in
    *'"method":"initialize"'*) result='{"protocolVersion":1}' ;;
    *'"method":"session/new"'*) result='{"sessionId":"g1"}' ;;
    *'"method":"_x.ai/hooks/list"'*) result='{"result":{"hooks":[{"name":"plugin/desk-ask-first/hooks:pre_tool_use[0].hooks[0]","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/hooks:pre_tool_use[1].hooks[0]","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}' ;;
    *'"method":"session/prompt"'*)
      printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"g1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"Title Grok"}}}}'
      result='{"stopReason":"end_turn","_meta":{"promptId":"p1","totalTokens":56,"usage":{"inputTokens":45,"outputTokens":11,"cachedReadTokens":5,"cacheCreationTokens":3,"reasoningTokens":2}}}' ;;
    *'"method"'*) result='{}' ;;
    *) continue ;;
  esac
  [ -n "$id" ] && printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$id" "$result"
done
"#;
        let cases: [(&str, &str, [i64; 5]); 4] = [
            ("claude", claude_script, [11, 7, 3, 2, 0]),
            ("codex", codex_script, [20, 9, 5, 0, 0]),
            ("agy", agy_script, [31, 13, 6, 2, 4]),
            ("grok", grok_script, [40, 11, 5, 3, 2]),
        ];
        let secret_marker = "SECRET_PROMPT_BODY_SHOULD_NOT_PERSIST";
        let migrations = af_desk_db::test_support::migrations_dir();
        for (provider, script, [exp_in, exp_out, exp_cr, exp_cw, exp_reas]) in cases {
            let db = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("mem db"));
            let (sess, _) = db
                .create_session(
                    &json!({ "provider": provider, "startedBy": { "kind": "user" } }),
                    UsageInitiatorKind::Owner,
                )
                .expect("create sess");
            db.with_write_tx(|tx| {
                record_turn_usage_on_conn(
                    tx,
                    &RecordTurnUsageInput {
                        session_id: sess.id.clone(),
                        turn_id: "conv-1".to_string(),
                        thread_id: "thread-conv".to_string(),
                        project_id: None,
                        provider: provider.to_string(),
                        account_id: None,
                        model: "conv-model".to_string(),
                        role: "agent".to_string(),
                        source: "user".to_string(),
                        input_tokens: 100,
                        output_tokens: 50,
                        last_context_tokens: Some(42_000),
                        peak_context_tokens: Some(50_000),
                        usage_observed: true,
                        initiator_kind: UsageInitiatorKind::Owner,
                        ..Default::default()
                    },
                )
            })
            .expect("seed conv usage");
            let state = Arc::new(SessionRuntimeState::new(Arc::new(
                crate::runtime_state::BotRuntimeState::new(Arc::new(
                    crate::runtime_state::ExecEnvState::default(),
                )),
            )));
            let fake_bin = write_fake_cli(&root, &format!("fake-{provider}"), script);
            *state.env.test_provider_bin.lock().expect("lock") = Some(fake_bin);
            let exec = HostUtilityModelExecutor::new(
                Arc::clone(&db),
                Arc::clone(&state),
                data_dir.clone(),
            );
            let req = UtilityModelRequest {
                job: UtilityJob::SessionTitles,
                prompt: format!("{secret_marker} for {provider}"),
                allow_tools: false,
                max_output_chars: 120,
                timeout_ms: 8_000,
                usage_context: Some(UtilityUsageContext {
                    session_id: Some(sess.id.clone()),
                    project_id: None,
                    dedup_key: Some(format!("dedup-{provider}")),
                }),
            };
            let title = exec
                .execute(provider, Some("test-model"), &req)
                .await
                .unwrap_or_else(|e| panic!("{provider} failed: {e:?}"));
            assert!(title.contains("Title"), "{provider} title={title}");

            let (src, tk, inp, outp, cr, cw, reas, lctx, pctx, obs, turn_id): (
                String,
                String,
                i64,
                i64,
                i64,
                i64,
                i64,
                i64,
                Option<i64>,
                i64,
                String,
            ) = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT source, turn_kind, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, last_context_tokens, peak_context_tokens, tokens_observed, turn_id
                         FROM usage_ledger WHERE session_id = ?1 AND turn_id != 'conv-1'",
                        [sess.id.as_str()],
                        |r| {
                            Ok((
                                r.get(0)?,
                                r.get(1)?,
                                r.get(2)?,
                                r.get(3)?,
                                r.get(4)?,
                                r.get(5)?,
                                r.get(6)?,
                                r.get(7)?,
                                r.get(8)?,
                                r.get(9)?,
                                r.get(10)?,
                            ))
                        },
                    )?)
                })
                .expect("utility row");
            assert_eq!(src, "utility", "{provider}");
            assert_eq!(tk, "utility:session_title", "{provider}");
            assert_eq!(
                [inp, outp, cr, cw, reas],
                [exp_in, exp_out, exp_cr, exp_cw, exp_reas],
                "{provider}"
            );
            assert_eq!(lctx, 0, "{provider}");
            assert_eq!(pctx, None, "{provider}");
            assert_eq!(obs, 1, "{provider}");
            assert!(!turn_id.contains(secret_marker), "{provider}");

            let latest = db
                .latest_session_usage_metrics(&sess.id, None)
                .expect("latest metrics")
                .expect("present");
            assert_eq!(latest.last_context_tokens, 42_000, "{provider}");
            assert_eq!(latest.peak_context_tokens, 50_000, "{provider}");
            assert_eq!(latest.input_tokens, 100, "{provider}");
            assert_eq!(
                db.latest_session_usage_model(&sess.id, None)
                    .expect("latest model")
                    .as_deref(),
                Some("conv-model"),
                "{provider}"
            );
            let summary = db
                .usage_session_in_range_for_conversation(&sess.id, None, None, None, 0)
                .expect("session summary");
            assert_eq!(summary.totals.turns, 2, "{provider}");
            assert_eq!(summary.totals.input_tokens, 100 + exp_in, "{provider}");
            assert_eq!(summary.totals.output_tokens, 50 + exp_out, "{provider}");
            assert_eq!(
                summary.latest_turn_context_tokens,
                Some(42_000),
                "{provider}"
            );
            assert_eq!(
                summary.context_usage.as_ref().and_then(|c| c.used_tokens),
                Some(42_000),
                "{provider}"
            );
        }

        let db_fail = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("mem db"));
        let state_fail = Arc::new(SessionRuntimeState::new(Arc::new(
            crate::runtime_state::BotRuntimeState::new(Arc::new(
                crate::runtime_state::ExecEnvState::default(),
            )),
        )));
        let fail_partial = r#"#!/bin/sh
printf '%s\n' '{"type":"assistant","message":{"id":"m1","model":"claude-haiku-4-5","content":[{"type":"text","text":"half"}],"usage":{"input_tokens":17,"output_tokens":3}}}'
echo "boom sk-proj-SECRET_KEY_1234567890" >&2
exit 1
"#;
        *state_fail.env.test_provider_bin.lock().expect("lock") =
            Some(write_fake_cli(&root, "fake-fail-partial", fail_partial));
        let exec_fail = HostUtilityModelExecutor::new(
            Arc::clone(&db_fail),
            Arc::clone(&state_fail),
            data_dir.clone(),
        );
        let err = exec_fail
            .execute(
                "claude",
                Some("test-model"),
                &UtilityModelRequest {
                    job: UtilityJob::NoticeSummaries,
                    prompt: "summarize".to_string(),
                    allow_tools: false,
                    max_output_chars: 120,
                    timeout_ms: 8_000,
                    usage_context: Some(UtilityUsageContext {
                        session_id: None,
                        project_id: None,
                        dedup_key: Some("fail-partial".to_string()),
                    }),
                },
            )
            .await;
        assert!(matches!(err, Err(UtilityModelError::Failed(_))));
        let (f_in, f_out, f_obs): (i64, i64, i64) = db_fail
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT input_tokens, output_tokens, tokens_observed FROM usage_ledger WHERE turn_kind = 'utility:notice_summary'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("partial fail row");
        assert_eq!((f_in, f_out, f_obs), (17, 3, 1));

        let fail_unknown = r#"#!/bin/sh
exit 1
"#;
        *state_fail.env.test_provider_bin.lock().expect("lock") =
            Some(write_fake_cli(&root, "fake-fail-unknown", fail_unknown));
        let _ = exec_fail
            .execute(
                "claude",
                Some("test-model"),
                &UtilityModelRequest {
                    job: UtilityJob::HandoffSummaries,
                    prompt: "handoff".to_string(),
                    allow_tools: false,
                    max_output_chars: 120,
                    timeout_ms: 8_000,
                    usage_context: Some(UtilityUsageContext {
                        session_id: None,
                        project_id: None,
                        dedup_key: Some("fail-unknown".to_string()),
                    }),
                },
            )
            .await;
        let (u_in, u_out, u_obs): (i64, i64, i64) = db_fail
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT input_tokens, output_tokens, tokens_observed FROM usage_ledger WHERE turn_kind = 'utility:handoff_summary'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("unknown fail row");
        assert_eq!((u_in, u_out, u_obs), (0, 0, 0));

        let timeout_partial = r#"#!/bin/sh
printf '%s\n' '{"type":"assistant","message":{"id":"m1","model":"claude-haiku-4-5","content":[{"type":"text","text":"slow"}],"usage":{"input_tokens":19,"output_tokens":4}}}'
sleep 5
"#;
        *state_fail.env.test_provider_bin.lock().expect("lock") = Some(write_fake_cli(
            &root,
            "fake-timeout-partial",
            timeout_partial,
        ));
        let timeout_err = exec_fail
            .execute(
                "claude",
                Some("test-model"),
                &UtilityModelRequest {
                    job: UtilityJob::Followups,
                    prompt: "followups".to_string(),
                    allow_tools: false,
                    max_output_chars: 120,
                    timeout_ms: 900,
                    usage_context: Some(UtilityUsageContext {
                        session_id: None,
                        project_id: None,
                        dedup_key: Some("timeout-partial".to_string()),
                    }),
                },
            )
            .await;
        assert_eq!(timeout_err, Err(UtilityModelError::Timeout));
        let (t_in, t_out, t_obs): (i64, i64, i64) = db_fail
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT input_tokens, output_tokens, tokens_observed FROM usage_ledger WHERE turn_kind = 'utility:followups'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("timeout partial row");
        assert_eq!((t_in, t_out, t_obs), (19, 4, 1));

        let db_broken = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("mem db"));
        db_broken
            .with_write_tx(|tx| {
                tx.execute_batch("DROP TABLE usage_ledger")?;
                Ok(())
            })
            .expect("drop ledger");
        *state_fail.env.test_provider_bin.lock().expect("lock") =
            Some(write_fake_cli(&root, "fake-best-effort", claude_script));
        let exec_broken = HostUtilityModelExecutor::new(
            Arc::clone(&db_broken),
            Arc::clone(&state_fail),
            data_dir.clone(),
        );
        let ok_title = exec_broken
            .execute(
                "claude",
                Some("test-model"),
                &UtilityModelRequest {
                    job: UtilityJob::SessionTitles,
                    prompt: "title".to_string(),
                    allow_tools: false,
                    max_output_chars: 120,
                    timeout_ms: 8_000,
                    usage_context: None,
                },
            )
            .await
            .expect("best effort ledger failure must not break utility job");
        assert!(ok_title.contains("Title Claude"));

        let db_outer = Arc::new(DeskDb::open_in_memory(Some(&migrations)).expect("mem db"));
        *state_fail.env.test_provider_bin.lock().expect("lock") = Some(write_fake_cli(
            &root,
            "fake-exec-job-timeout",
            timeout_partial,
        ));
        let exec_outer: Arc<dyn UtilityModelExecutor> = Arc::new(HostUtilityModelExecutor::new(
            Arc::clone(&db_outer),
            Arc::clone(&state_fail),
            data_dir.clone(),
        ));
        let job_settings = json!({
            "providers": {
                "allowlist": [{ "provider": "claude", "model": "test-model" }]
            },
            "utilityModel": {
                "provider": "claude",
                "model": "test-model",
                "jobs": { "followups": true }
            }
        });
        let job_policy = UtilityPolicy {
            timeout_ms: 1_000,
            ..UtilityPolicy::from_settings(&job_settings)
        };
        let job_res = execute_utility_job(
            &job_settings,
            UtilityJob::Followups,
            &UtilityCaller {
                session_id: None,
                project_id: None,
                origin: UtilityOrigin::TurnCompletion,
                dedup_key: "outer-timeout-shared-deadline".to_string(),
            },
            &job_policy,
            "followups",
            None,
            UtilityExecution {
                dedup: None,
                executor: Some(&exec_outer),
            },
        )
        .await;
        assert_eq!(job_res.route_reason, "timeout");
        let (o_in, o_out, o_obs): (i64, i64, i64) = db_outer
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT input_tokens, output_tokens, tokens_observed FROM usage_ledger WHERE turn_kind = 'utility:followups'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?)
            })
            .expect("outer timeout must still record partial usage");
        assert_eq!((o_in, o_out, o_obs), (19, 4, 1));
        let _ = std::fs::remove_dir_all(&root);
    }
}
