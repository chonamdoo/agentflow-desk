#![forbid(unsafe_code)]

use std::collections::{BTreeSet, HashSet, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

use af_desk_db::models::serialize_session_record_value;
use af_desk_db::{DeskDb, SessionRecord, read_provider_allowlist};
use af_redact::redact_sensitive_text_untruncated;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub use crate::bot_chat_runner::resolve_account_runtime_env;
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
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

#[derive(Debug, Clone)]
pub struct UtilityModelRequest {
    pub job: UtilityJob,
    pub prompt: String,
    pub allow_tools: bool,
    pub max_output_chars: usize,
    pub timeout_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UtilityModelError {
    Timeout,
    Failed(String),
}

pub type UtilityModelFuture<'a> =
    Pin<Box<dyn Future<Output = Result<String, UtilityModelError>> + Send + 'a>>;

pub trait UtilityModelExecutor: Send + Sync {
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
    fn execute<'a>(
        &'a self,
        provider_id: &'a str,
        model: Option<&'a str>,
        request: &'a UtilityModelRequest,
    ) -> UtilityModelFuture<'a> {
        Box::pin(async move {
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
            let disabled_providers =
                af_desk_db::settings::disabled_providers_from_settings(&settings);
            let mut handles = TurnHandles {
                provider_label: provider.id(),
                disabled_providers: &disabled_providers,
                heartbeat_interval: state.progress_heartbeat_interval(),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
            };
            let outer_budget = request.timeout_ms.clamp(100, DEFAULT_UTILITY_TIMEOUT_MS);
            let inner_timeout_ms = outer_budget.saturating_sub(500).max(50);
            let watch = OneShotTextWatch::attach(provider, &mut transport, &mut handles);
            let evidence = watch.evidence();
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
                    return Err(UtilityModelError::Failed("estop_active".to_string()));
                }
                res = tokio::time::timeout(Duration::from_millis(inner_timeout_ms), &mut turn_fut) => {
                    match res {
                        Err(_) => {
                            let _ = cancel_tx.send(());
                            let _ = tokio::time::timeout(Duration::from_millis(300), &mut turn_fut).await;
                            return Err(UtilityModelError::Timeout);
                        }
                        Ok(inner) => inner.map_err(|_| {
                            UtilityModelError::Failed("provider_turn_failed".to_string())
                        })?,
                    }
                }
            };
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
            };
            let outcome = tokio::time::timeout(
                Duration::from_millis(timeout_ms),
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
}
