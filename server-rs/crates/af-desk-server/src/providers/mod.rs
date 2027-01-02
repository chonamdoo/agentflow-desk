#![deny(clippy::wildcard_enum_match_arm)]

pub(crate) mod acp_todos;
pub mod acp_tool_calls;
pub mod agy;
pub mod agy_model_discovery;
pub mod agy_sandbox_profile;
pub mod agy_team;
pub mod agy_usage_probe;
pub mod claude;
pub mod claude_auth;
pub mod claude_isolation;
pub mod claude_team;
mod claude_team_stdin;
pub mod codex;
pub mod codex_auth;
mod codex_login_dirs;
pub mod codex_team;
pub mod contract;
pub mod display_text;
pub mod drivers;
pub mod feature_flags;
pub mod grok;
pub mod grok_team;
pub mod improvement_scope;
pub mod live_progress;
pub mod login_dirs;
pub mod mcp_call_deadline;
pub mod question_mcp;
pub mod runtime_settings;
mod stream_tool_calls;
#[cfg(feature = "synthetic-provider")]
pub mod synthetic;
pub mod team_records;
pub(crate) mod team_results;
pub mod team_usage;
pub mod tool_calls;

pub use feature_flags::{
    HookFormat, HookSourcePath, HookSourceScope, HookSourceSpec, HookSpec, SkillOverrideStore,
    SkillSpec, SubagentFormat,
};

use std::collections::{BTreeMap, HashSet};
use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::SessionRecord;
pub use af_protocol::ProviderAccountCapabilities;
use af_protocol::pm_delegation::{ModelOrchestrationMode, OrchestrationCapability};
use af_protocol::policy::ConfigWriteRoot;
pub use af_protocol::providers::UsageMode;
use af_protocol::providers::{LimitScope, ProviderId, UsageTokenOverlap};
use http::HeaderName;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::agent_instructions::RepoInstructionFiles;
use crate::agy_acp::AcpTurnPlan;
use crate::agy_routing::RoutingToolset;
use crate::chat_attachments::SavedChatAttachment;
use crate::cli_output::{effective_permission_policy, effective_tool_profile_for_policy};
use crate::cli_turn_types::{CliUsageSnapshot, ToolProfile, TurnPermissionPolicy};
pub use crate::provider_kinds::IsolationScope;
use crate::setup_status::{SetupCheck, SetupProbeEnv};

use self::agy::AgyAdapter;
use self::claude::ClaudeAdapter;
pub use self::codex::CodexAdapter;
use self::grok::GrokAdapter;
pub use self::live_progress::StructuredProgressSupport;
pub use self::mcp_call_deadline::McpCallDeadline;
#[cfg(feature = "synthetic-provider")]
use self::synthetic::{SyntheticAdapter, SyntheticLocalAdapter};

macro_rules! supported_providers {
    ($($(#[$meta:meta])* $variant:ident => $adapter:ident),+ $(,)?) => {
        /// Closed set of official runtime conversation providers supported by AgentFlow Desk.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
        #[repr(usize)]
        pub enum SupportedProvider { $($(#[$meta])* $variant),+ }

        impl SupportedProvider {
            /// Canonical ordered list of all supported providers.
            pub const ALL: [SupportedProvider; ProviderId::ALL.len()] =
                [$($(#[$meta])* SupportedProvider::$variant),+];

            /// Returns the shared registration this provider was built from.
            pub const fn provider_id(self) -> ProviderId {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => ProviderId::$variant),+
                }
            }

            /// Returns the adapter side of a shared registration.
            pub const fn from_provider_id(id: ProviderId) -> Self {
                match id {
                    $($(#[$meta])* ProviderId::$variant => SupportedProvider::$variant),+
                }
            }

            /// Zero-based index into `SupportedProvider::ALL` for fixed-size per-provider arrays.
            pub const fn ordinal(self) -> usize {
                self as usize
            }

            /// Returns the static descriptor for this provider.
            pub const fn descriptor(self) -> &'static ProviderDescriptor {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => &<$adapter as ProviderAdapter>::DESCRIPTOR),+
                }
            }

            pub const fn skill_transport(self) -> SkillTransport {
                if self.supports_skills_mcp() {
                    self.descriptor().capabilities.mcp_transport
                } else {
                    SkillTransport::Host
                }
            }

            pub const fn supports_skills_mcp(self) -> bool {
                self.descriptor().capabilities.supports_skills_mcp()
            }

            pub const fn teammate_approval_limit(self) -> Option<Duration> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::TEAMMATE_APPROVAL_LIMIT),+
                }
            }

            pub const fn mcp_call_deadline(self) -> McpCallDeadline {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::MCP_CALL_DEADLINE),+
                }
            }

            pub const fn supports_session_work_tools_mcp(self) -> bool {
                self.descriptor().capabilities.session_work_tools_mcp
            }

            pub const fn supervised_shell_notice(self) -> Option<&'static str> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::SUPERVISED_SHELL_NOTICE),+
                }
            }

            pub const fn room_mcp_requires_tools(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::ROOM_MCP_REQUIRES_TOOLS),+
                }
            }

            pub const fn question_mcp(self) -> Option<question_mcp::Channel> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::QUESTION_MCP),+
                }
            }

            pub const fn orchestration_transport(self) -> OrchestrationTransport {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::ORCHESTRATION_TRANSPORT),+
                }
            }

            pub fn resolve_model_orchestration(
                self,
                query: &ModelOrchestrationQuery<'_>,
            ) -> OrchestrationCapability {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.resolve_model_orchestration(query)),+
                }
            }

            pub const fn account_capabilities(self) -> ProviderAccountCapabilities {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::ACCOUNT_CAPABILITIES),+
                }
            }

            pub const fn todo_tracking_capability(
                self,
            ) -> af_protocol::session_todos::TodoTrackingCapability {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::TODO_TRACKING_CAPABILITY),+
                }
            }

            pub const fn runtime_safe_args(self) -> &'static [runtime_settings::AllowedArgRule] {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::RUNTIME_SAFE_ARGS),+
                }
            }

            pub const fn multi_account_capabilities(self) -> ProviderAccountCapabilities {
                self.account_capabilities()
            }

            pub const fn supports_individual_logout(self) -> bool {
                self.account_capabilities().supports_individual_logout()
            }

            pub const fn resets_bound_identity_on_rebind(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::RESET_BOUND_IDENTITY_ON_REBIND),+
                }
            }

            pub const fn supports_manual_home_env(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::SUPPORTS_MANUAL_HOME_ENV),+
                }
            }

            pub const fn tracks_host_usage_in_setup_cache(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::TRACKS_HOST_USAGE_IN_SETUP_CACHE),+
                }
            }

            pub const fn effort_gated_by_class_b(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::EFFORT_GATED_BY_CLASS_B),+
                }
            }

            pub const fn requires_exact_profile_dir(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::REQUIRES_EXACT_PROFILE_DIR),+
                }
            }

            pub const fn uses_legacy_token_reseed(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::USES_LEGACY_TOKEN_RESEED),+
                }
            }

            pub const fn requires_pm_delegation_isolation_reseed(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::REQUIRES_PM_DELEGATION_ISOLATION_RESEED),+
                }
            }

            pub const fn text_only_one_shot_effort(self) -> Option<&'static str> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::TEXT_ONLY_ONE_SHOT_EFFORT),+
                }
            }

            pub const fn marks_stale_on_probe_failure(self) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => <$adapter as ProviderAdapter>::MARKS_STALE_ON_PROBE_FAILURE),+
                }
            }

            pub fn apply_pm_delegation_isolation(self, transport: TurnTransport) -> TurnTransport {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.apply_pm_delegation_isolation(transport)
                    }),+
                }
            }

            pub fn resolve_manual_home_env(
                self,
                data_dir: &Path,
                home_dir: &Path,
                account: Option<&Value>,
            ) -> Option<ManualHomeEnv> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.resolve_manual_home_env(data_dir, home_dir, account)
                    }),+
                }
            }

            pub async fn probe_subscription_account_for_route(
                self,
                input: &RouteSubscriptionProbeInput<'_>,
            ) -> Option<RouteSubscriptionProbeOutcome> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.probe_subscription_account_for_route(input).await
                    }),+
                }
            }

            pub async fn acquire_logout_guard(
                self,
                data_dir: &Path,
                account_id: &str,
            ) -> AccountLogoutGuard {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.acquire_logout_guard(data_dir, account_id).await
                    }),+
                }
            }

            pub async fn logout_account_for_route(
                self,
                req: &RouteAccountLogoutRequest<'_>,
            ) -> RouteAccountLogoutOutcome {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.logout_account_for_route(req).await
                    }),+
                }
            }

            pub async fn preflight_turn_account(
                self,
                data_dir: &Path,
                account_id: Option<&str>,
            ) -> Result<Option<i64>, (&'static str, String)> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.preflight_turn_account(data_dir, account_id).await
                    }),+
                }
            }

            pub fn reconcile_turn_error(
                self,
                data_dir: &Path,
                account_id: Option<&str>,
                started_generation: i64,
                code: &'static str,
                message: &str,
            ) -> (&'static str, String) {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.reconcile_turn_error(data_dir, account_id, started_generation, code, message)
                    }),+
                }
            }

            pub fn should_preflight_subscription_turn(
                self,
                data_dir: &Path,
                account_id: &str,
                env: &BTreeMap<String, String>,
            ) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.should_preflight_subscription_turn(data_dir, account_id, env)
                    }),+
                }
            }

            pub fn allows_subscription_turn_auth(
                self,
                env: &BTreeMap<String, String>,
            ) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.allows_subscription_turn_auth(env)
                    }),+
                }
            }

            pub fn default_host_account_value(self) -> Option<Value> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.default_host_account_value()),+
                }
            }

            pub async fn preflight_subscription_turn(
                self,
                account: &Value,
                data_dir: &Path,
                probe_env: &SetupProbeEnv,
            ) -> Result<Option<u64>, SubscriptionTurnPreflightError> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.preflight_subscription_turn(account, data_dir, probe_env).await
                    }),+
                }
            }

            pub fn reconcile_subscription_turn_failure(
                self,
                data_dir: &Path,
                account_id: &str,
                started_gen: u64,
                code: &'static str,
                message: &str,
            ) -> bool {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.reconcile_subscription_turn_failure(
                            data_dir,
                            account_id,
                            started_gen,
                            code,
                            message,
                        )
                    }),+
                }
            }

            pub fn format_headless_worker_args(
                self,
                args: &mut Vec<String>,
                input: Option<String>,
                exec_args: &[String],
            ) -> Result<(), &'static str> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.format_headless_worker_args(args, input, exec_args)),+
                }
            }

            pub fn headless_worker_session_id(self, event: &serde_json::Value) -> Option<String> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.headless_worker_session_id(event)),+
                }
            }

            pub async fn check_post_update_account_auth(
                self,
                input: PostUpdateAuthCheckInput,
            ) -> crate::provider_update_auto::AccountAuthCheckState {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => {
                        $adapter.check_post_update_account_auth(input).await
                    }),+
                }
            }

            pub fn reset_bound_identity_for_rebind(
                self,
                data_dir: &Path,
                account_id: &str,
                auth_generation: i64,
            ) {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.reset_bound_identity_for_rebind(data_dir, account_id, auth_generation)),+
                }
            }

            pub fn clear_account_state(
                self,
                data_dir: &Path,
                account_id: &str,
            ) {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.clear_account_state(data_dir, account_id)),+
                }
            }

            pub fn sync_account_auth_generation(
                self,
                data_dir: &Path,
                account_id: &str,
                auth_generation: i64,
            ) {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.sync_account_auth_generation(data_dir, account_id, auth_generation)),+
                }
            }

            pub fn login_command_payload(
                self,
                account_id: &str,
                data_dir: &Path,
                validated_profile_dir: Option<&Path>,
            ) -> Option<Value> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.build_login_command_payload(account_id, data_dir, validated_profile_dir)),+
                }
            }

            pub const fn min_usage_fetch_interval_secs(self) -> u64 {
                self.descriptor().min_usage_interval_secs
            }

            pub async fn probe_account_identity(
                self,
                ctx: &AccountIdentityProbeContext<'_>,
            ) -> AccountIdentityProbeOutcome {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.probe_account_identity(ctx).await),+
                }
            }

            pub async fn logout_isolated_account(
                self,
                ctx: &AccountLogoutContext<'_>,
            ) -> Result<AccountLogoutResult, AccountLogoutError> {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.logout_isolated_account(ctx).await),+
                }
            }

            /// Builds a `TurnTransport` for the given normalized `TurnRequest`.
            pub fn launch(self, request: &TurnRequest<'_>) -> TurnTransport {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.launch(request)),+
                }
            }

            pub fn try_launch(self, request: &TurnRequest<'_>) -> Result<TurnTransport, ProviderError> {
                self.try_launch_in(None, request)
            }

            pub fn try_launch_in(self, data_dir: Option<&Path>, request: &TurnRequest<'_>) -> Result<TurnTransport, ProviderError> {
                ensure_provider_supports_permission(data_dir, self, request.permission)?;
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.checked_launch(request)),+
                }
            }

            /// Probes installation and authentication status for this provider.
            pub async fn probe_setup(self, env: &SetupProbeEnv) -> SetupCheck {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.probe(env).await),+
                }
            }

            /// Runs zero-turn live model discovery for this provider.
            pub async fn discover_models(
                self,
                ctx: &DiscoveryContext<'_>,
            ) -> Result<
                crate::model_discovery::DiscoveryBatch,
                crate::model_discovery::DiscoveryFailure,
            > {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.discover(ctx).await),+
                }
            }

            #[cfg(any(test, feature = "test-support"))]
            pub async fn capability_wiring_problems(self, data_dir: &Path) -> Vec<String> {
                match self {
                    $(
                        $(#[$meta])*
                        SupportedProvider::$variant => {
                            capability_gaps::capability_wiring_problems_for_adapter(
                                &$adapter, data_dir,
                            )
                            .await
                        }
                    ),+
                }
            }

            pub fn manual_account_quota(self) -> bool {
                self.descriptor().quota_refresh == QuotaRefreshPolicy::ManualOnly
                    && self.account_capabilities().per_account_usage_source
            }

            pub async fn probe_manual_quota(self, ctx: &AccountIdentityProbeContext<'_>, subject: &str, org: Option<&str>) -> ManualQuotaResult {
                match self {
                    $($(#[$meta])* SupportedProvider::$variant => $adapter.probe_manual_quota(ctx, subject, org).await),+
                }
            }

            /// Probes live quota / rate-limit windows for an account when supported by this provider.
            pub async fn probe_quota(
                self,
                data_dir: &Path,
                home: &Path,
                env_path: Option<&str>,
                account: Option<&Value>,
            ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
                match self {
                    $(
                        $(#[$meta])*
                        SupportedProvider::$variant => {
                            $adapter.probe_quota(data_dir, home, env_path, account).await
                        }
                    ),+
                }
            }

            #[cfg(any(test, feature = "test-support"))]
            pub async fn probe_quota_isolated(
                self,
                data_dir: &Path,
                home: &Path,
                bin_dir: &Path,
                account: Option<&Value>,
            ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
                match self {
                    $(
                        $(#[$meta])*
                        SupportedProvider::$variant => {
                            $adapter
                                .probe_quota_isolated(data_dir, home, bin_dir, account)
                                .await
                        }
                    ),+
                }
            }
        }
    };
}

supported_providers! {
    Claude => ClaudeAdapter,
    Codex => CodexAdapter,
    Agy => AgyAdapter,
    Grok => GrokAdapter,
    #[cfg(feature = "synthetic-provider")]
    Synthetic => SyntheticAdapter,
    #[cfg(feature = "synthetic-provider")]
    SyntheticLocal => SyntheticLocalAdapter,
}

pub const CAPABILITY_UNAVAILABLE_CODE: &str = "capability_unavailable";

pub const AGY_READ_ONLY_UNAVAILABLE_MESSAGE: &str = "Antigravity (agy) does not enforce read-only or unattended ACP permission locks yet (providers.agy_read_only).";

pub const fn is_read_only_or_unattended_permission(
    profile: ToolProfile,
    policy: TurnPermissionPolicy,
) -> bool {
    matches!(
        profile,
        ToolProfile::ReadOnlyExplorer | ToolProfile::NoTools
    ) || matches!(
        policy,
        TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::UnattendedReject
    )
}

pub fn agy_read_only_unavailable_message() -> String {
    feature_flags::read_only_refusal(AGY_READ_ONLY_UNAVAILABLE_MESSAGE)
}

pub fn agy_read_only_lock_reason(data_dir: Option<&Path>) -> crate::capability::Reason {
    let target = af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly;
    SupportedProvider::ALL
        .into_iter()
        .find_map(|provider| match read_only_lock_state(provider, data_dir) {
            Some((spec, crate::capability::State::Unavailable(reason)))
                if spec.capability == target =>
            {
                Some(reason)
            }
            _ => None,
        })
        .unwrap_or(crate::capability::Reason::Disabled)
}

pub fn read_only_capability_error(
    provider: SupportedProvider,
    data_dir: Option<&Path>,
) -> ProviderError {
    if let Some((spec, state)) = read_only_lock_state(provider, data_dir) {
        let reason = match state {
            crate::capability::State::Unavailable(reason) => reason,
            crate::capability::State::Available => crate::capability::Reason::Disabled,
        };
        return ProviderError::CapabilityUnavailable {
            capability: spec.capability,
            reason,
            message: feature_flags::read_only_refusal(spec.unavailable_message),
        };
    }
    ProviderError::Unsupported {
        raw: provider.id().to_string(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReadOnlyLockSpec {
    pub capability: af_protocol::capabilities::CapabilityId,
    pub unavailable_message: &'static str,
}

pub type ReadOnlyLockState = (ReadOnlyLockSpec, crate::capability::State);

pub fn read_only_lock_state(
    provider: SupportedProvider,
    data_dir: Option<&Path>,
) -> Option<ReadOnlyLockState> {
    lock_state_for_support(provider.descriptor().capabilities.read_only, data_dir)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadOnlySupport {
    Native,
    Locked(ReadOnlyLockSpec),
}

fn lock_state_for_support(
    support: ReadOnlySupport,
    data_dir: Option<&Path>,
) -> Option<ReadOnlyLockState> {
    lock_state_for_probe(
        support,
        &crate::capability::ProbeCtx::default().with_data_dir(data_dir),
    )
}

pub fn lock_state_for_probe(
    support: ReadOnlySupport,
    probe: &crate::capability::ProbeCtx<'_>,
) -> Option<ReadOnlyLockState> {
    let ReadOnlySupport::Locked(spec) = support else {
        return None;
    };
    let row_state = crate::capability::rows()
        .find(|row| row.capability == spec.capability)
        .map(|row| (row.state)(probe));
    Some((spec, lock_state_for_row(row_state)))
}

pub fn read_only_supported_for_lock(lock: Option<ReadOnlyLockState>) -> bool {
    !matches!(lock, Some((_, crate::capability::State::Unavailable(_))))
}

pub fn read_only_supported(data_dir: Option<&Path>, provider: SupportedProvider) -> bool {
    read_only_supported_for_lock(lock_state_for_support(
        provider.descriptor().capabilities.read_only,
        data_dir,
    ))
}

pub fn display_text_supported(provider: SupportedProvider, settings: &Value) -> bool {
    let capabilities = &provider.descriptor().capabilities;
    let read_only = read_only_supported_for_lock(lock_state_for_probe(
        capabilities.read_only,
        &crate::capability::ProbeCtx::default().with_settings(settings),
    ));
    capabilities.supports_display_text(read_only)
}

pub fn lock_state_for_row(row_state: Option<crate::capability::State>) -> crate::capability::State {
    row_state.unwrap_or(crate::capability::State::Unavailable(
        crate::capability::Reason::Disabled,
    ))
}

pub fn capability_error_response(
    data_dir: Option<&Path>,
    err: &ProviderError,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> hyper::Response<http_body_util::Full<bytes::Bytes>> {
    match err {
        ProviderError::CapabilityUnavailable {
            capability,
            reason,
            message,
        } => crate::capability::unavailable_response_with_message(
            *capability,
            *reason,
            message,
            csp_host,
            skip_csp,
        ),
        ProviderError::Unsupported { .. }
        | ProviderError::SessionNotFound { .. }
        | ProviderError::IsolationRejected { .. } => {
            agy_read_only_unavailable_response_with_message(
                data_dir,
                &err.message(),
                csp_host,
                skip_csp,
            )
        }
    }
}

pub fn read_only_lock_rejection(
    lock: Option<ReadOnlyLockState>,
    permission: ResolvedPermission,
) -> Option<ProviderError> {
    let (spec, state) = lock?;
    let crate::capability::State::Unavailable(reason) = state else {
        return None;
    };
    is_read_only_or_unattended_permission(permission.profile(), permission.policy()).then(|| {
        ProviderError::CapabilityUnavailable {
            capability: spec.capability,
            reason,
            message: feature_flags::read_only_refusal(spec.unavailable_message),
        }
    })
}

pub fn ensure_provider_supports_permission(
    data_dir: Option<&Path>,
    provider: SupportedProvider,
    permission: ResolvedPermission,
) -> Result<(), ProviderError> {
    match read_only_lock_rejection(
        lock_state_for_support(provider.descriptor().capabilities.read_only, data_dir),
        permission,
    ) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

pub fn repo_tree_read_only_unsupported_message(
    provider_display: &str,
    capability_id: &str,
) -> String {
    format!(
        "Bot turns inside a project repository run read-only, and {provider_display} does not enforce read-only permission locks yet ({capability_id}). Select a provider that supports read-only, or delegate the change as a coding task."
    )
}

pub fn bot_turn_rejection_with_lock(
    provider: SupportedProvider,
    lock: Option<ReadOnlyLockState>,
    turn: &BotTurnPermission,
) -> Option<ProviderError> {
    let err = read_only_lock_rejection(lock, turn.permission)?;
    let demoted = match &turn.write_scope {
        af_protocol::bots::BotDirectWriteScope::ReadOnly { reason }
        | af_protocol::bots::BotDirectWriteScope::Unavailable { reason, .. } => matches!(
            reason,
            af_protocol::bots::BotWriteScopeReason::RepoTree
                | af_protocol::bots::BotWriteScopeReason::WorkspaceUnverified
        ),
        af_protocol::bots::BotDirectWriteScope::WorkspaceWrite => false,
    };
    match err {
        ProviderError::CapabilityUnavailable {
            capability, reason, ..
        } if demoted => Some(ProviderError::CapabilityUnavailable {
            capability,
            reason,
            message: repo_tree_read_only_unsupported_message(
                provider.descriptor().display_name,
                capability.id(),
            ),
        }),
        ProviderError::Unsupported { .. }
        | ProviderError::SessionNotFound { .. }
        | ProviderError::CapabilityUnavailable { .. }
        | ProviderError::IsolationRejected { .. } => Some(err),
    }
}

pub fn bot_turn_rejection(
    data_dir: Option<&Path>,
    provider: SupportedProvider,
    turn: &BotTurnPermission,
) -> Option<ProviderError> {
    bot_turn_rejection_with_lock(
        provider,
        lock_state_for_support(provider.descriptor().capabilities.read_only, data_dir),
        turn,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BotTurnPermissionInput {
    pub profile: ToolProfile,
    pub write_mode: BotWriteMode,
    pub context: BotTurnContext,
    pub cwd_kind: crate::workspace_isolation::BotCwdKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotTurnPermission {
    pub permission: ResolvedPermission,
    pub write_scope: af_protocol::bots::BotDirectWriteScope,
}

pub fn resolve_bot_turn_permission(input: BotTurnPermissionInput) -> BotTurnPermission {
    use crate::workspace_isolation::BotCwdKind;
    use af_protocol::bots::{BotDirectWriteScope, BotWriteScopeReason};
    let permission =
        ResolvedPermission::for_bot_turn(input.profile, input.write_mode, input.context);
    if permission.policy() != TurnPermissionPolicy::BotWorkspaceWrite {
        return BotTurnPermission {
            permission,
            write_scope: BotDirectWriteScope::ReadOnly {
                reason: BotWriteScopeReason::AsConfigured,
            },
        };
    }
    let demotion = match input.cwd_kind {
        BotCwdKind::Isolated => None,
        BotCwdKind::RepoTree => Some(BotWriteScopeReason::RepoTree),
        BotCwdKind::Unverified => Some(BotWriteScopeReason::WorkspaceUnverified),
    };
    match demotion {
        Some(reason) => BotTurnPermission {
            permission: ResolvedPermission::for_bot(input.profile),
            write_scope: BotDirectWriteScope::ReadOnly { reason },
        },
        None => BotTurnPermission {
            permission,
            write_scope: BotDirectWriteScope::WorkspaceWrite,
        },
    }
}

pub fn ensure_provider_supports_bot_turn(
    data_dir: Option<&Path>,
    provider: SupportedProvider,
    turn: &BotTurnPermission,
) -> Result<(), ProviderError> {
    match bot_turn_rejection(data_dir, provider, turn) {
        Some(err) => Err(err),
        None => Ok(()),
    }
}

fn is_agy_provider_str(raw: &str) -> bool {
    SupportedProvider::from_id(raw).ok().is_some_and(|provider| {
        matches!(
            provider.descriptor().capabilities.read_only,
            ReadOnlySupport::Locked(spec)
                if spec.capability == af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly
        )
    })
}

pub fn host_usage_provider() -> Option<SupportedProvider> {
    SupportedProvider::ALL
        .into_iter()
        .find(|p| p.tracks_host_usage_in_setup_cache())
}

pub fn is_read_only_or_pm_session_role(role: &str) -> bool {
    let key = role.trim();
    key.eq_ignore_ascii_case("pm")
        || matches!(
            crate::cli_output::tool_profile_for_session_role(key),
            ToolProfile::ReadOnlyExplorer | ToolProfile::NoTools
        )
}

pub fn is_agy_read_only_session_input(
    data_dir: &Path,
    provider: &str,
    role: &str,
    autonomy: Option<&str>,
    plan_mode: bool,
) -> bool {
    let Ok(resolved) = SupportedProvider::from_id(provider) else {
        return false;
    };
    if read_only_supported(Some(data_dir), resolved) {
        return false;
    }
    if is_read_only_or_pm_session_role(role) || plan_mode {
        return true;
    }
    af_desk_db::normalize_autonomy_level(autonomy) == Some("read_only")
}

pub fn is_agy_read_only_session_record(
    data_dir: &Path,
    session: &SessionRecord,
    effective_autonomy: &str,
) -> bool {
    is_agy_read_only_session_input(
        data_dir,
        &session.provider,
        &session.role,
        Some(effective_autonomy),
        session.plan_mode,
    )
}

pub fn is_unattended_session_body(input: &Value) -> bool {
    let has_automation_run = input
        .get("automationRunId")
        .or_else(|| input.get("automation_run_id"))
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty());
    if has_automation_run {
        return true;
    }
    input.get("startedBy").is_some_and(|started_by| {
        let kind = match started_by {
            Value::String(s) => s.trim(),
            Value::Object(obj) => obj
                .get("kind")
                .or_else(|| obj.get("type"))
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or_default(),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::Array(_) => "",
        };
        !kind.is_empty()
            && !kind.eq_ignore_ascii_case("human")
            && !kind.eq_ignore_ascii_case("user")
    })
}

pub fn is_agy_read_only_resolved_session_body_with_default_role(
    data_dir: &Path,
    resolved: &Value,
    default_role: &str,
) -> bool {
    let provider = resolved
        .get("provider")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("");
    let role = resolved
        .get("role")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_role);
    let autonomy = resolved.get("autonomy").and_then(Value::as_str);
    let plan_mode = resolved
        .get("planMode")
        .or_else(|| resolved.get("plan_mode"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    is_agy_read_only_session_input(data_dir, provider, role, autonomy, plan_mode)
}

pub fn is_agy_read_only_resolved_session_body(data_dir: &Path, resolved: &Value) -> bool {
    is_agy_read_only_resolved_session_body_with_default_role(data_dir, resolved, "worker")
}

pub fn is_agy_read_only_patch_settings(data_dir: &Path, body: &Value) -> bool {
    let current = af_desk_db::read_settings_json(data_dir);
    let opted_in = match body.get("providers") {
        Some(p) if p.is_null() => None,
        Some(p) if p.get("agyReadOnlySandbox").is_some() => p["agyReadOnlySandbox"].as_bool(),
        _ => current
            .pointer("/providers/agyReadOnlySandbox")
            .and_then(Value::as_bool),
    };
    if agy_sandbox_profile::agy_pm_sandbox_support_for_opt_in(opted_in).is_supported() {
        return false;
    }
    if let Some(providers) = body.get("providers").and_then(Value::as_object) {
        let entry_is_ro_agy = |(role, entry): (&String, &Value)| {
            is_read_only_or_pm_session_role(role)
                && entry
                    .get("provider")
                    .and_then(Value::as_str)
                    .is_some_and(is_agy_provider_str)
        };
        if providers
            .get("roles")
            .and_then(Value::as_object)
            .is_some_and(|roles| roles.iter().any(entry_is_ro_agy))
            || providers.iter().any(entry_is_ro_agy)
        {
            return true;
        }
    }
    let eff_default = body
        .get("providers")
        .and_then(|p| p.get("default"))
        .and_then(Value::as_str)
        .or_else(|| {
            current
                .get("providers")
                .and_then(|p| p.get("default"))
                .and_then(Value::as_str)
        });
    let eff_autonomy = body
        .get("autonomy")
        .and_then(|a| a.get("default"))
        .and_then(Value::as_str)
        .or_else(|| {
            current
                .get("autonomy")
                .and_then(|a| a.get("default"))
                .and_then(Value::as_str)
        });
    eff_default.is_some_and(is_agy_provider_str)
        && af_desk_db::normalize_autonomy_level(eff_autonomy) == Some("read_only")
}

pub fn agy_read_only_unavailable_response(
    data_dir: Option<&Path>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> hyper::Response<http_body_util::Full<bytes::Bytes>> {
    agy_read_only_unavailable_response_with_message(
        data_dir,
        &agy_read_only_unavailable_message(),
        csp_host,
        skip_csp,
    )
}

pub fn agy_read_only_unavailable_response_with_message(
    data_dir: Option<&Path>,
    message: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> hyper::Response<http_body_util::Full<bytes::Bytes>> {
    crate::capability::unavailable_response_with_message(
        crate::capability::Capability::ProvidersAgyReadOnly,
        agy_read_only_lock_reason(data_dir),
        message,
        csp_host,
        skip_csp,
    )
}

/// Fail-fast error returned when a provider identifier is not in `SupportedProvider`.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ProviderError {
    #[error("지원하지 않는 프로바이더입니다: {raw}")]
    Unsupported { raw: String },
    #[error("이어갈 세션을 찾지 못했습니다: {provider}")]
    SessionNotFound {
        provider: &'static str,
        detail: String,
    },
    #[error("기능을 사용할 수 없습니다 ({}): {message}", .capability.id())]
    CapabilityUnavailable {
        capability: af_protocol::capabilities::CapabilityId,
        reason: af_protocol::capabilities::CapabilityUnavailableReason,
        message: String,
    },
    #[error("격리 정책 위반으로 실행을 차단했습니다 ({code}): {message}")]
    IsolationRejected { code: &'static str, message: String },
}

impl ProviderError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unsupported { .. } => "unsupported_provider",
            Self::SessionNotFound { .. } => "session_not_found",
            Self::CapabilityUnavailable { .. } => CAPABILITY_UNAVAILABLE_CODE,
            Self::IsolationRejected { code, .. } => code,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::CapabilityUnavailable { message, .. }
            | Self::IsolationRejected { message, .. } => message.clone(),
            Self::Unsupported { .. } | Self::SessionNotFound { .. } => self.to_string(),
        }
    }

    pub fn capability(&self) -> Option<af_protocol::capabilities::CapabilityId> {
        match self {
            Self::CapabilityUnavailable { capability, .. } => Some(*capability),
            Self::Unsupported { .. }
            | Self::SessionNotFound { .. }
            | Self::IsolationRejected { .. } => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderSession {
    pub id: String,
    pub record_root: Option<PathBuf>,
}

impl ProviderSession {
    pub fn named(id: Option<&Value>) -> Option<Self> {
        let id = id?.as_str()?.trim();
        (!id.is_empty()).then(|| Self {
            id: id.to_string(),
            record_root: None,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct TurnExecutionEvidence {
    pub resume_requested: bool,
    pub prompt_dispatched: bool,
    pub tool_use_count: u64,
    pub unknown_tool_or_block_count: u64,
    pub permission_requests: u64,
    pub output_text_bytes: u64,
    pub usage: CliUsageSnapshot,
    pub provider_session: Option<ProviderSession>,
    pub readonly_mcp_calls: Vec<crate::mcp_http::ReadOnlyMcpCallRecord>,
    pub claude_permission: crate::providers::claude::ClaudePermissionObservation,
}

impl TurnExecutionEvidence {
    pub fn for_turn(resume_requested: bool) -> Self {
        Self {
            resume_requested,
            ..Self::default()
        }
    }

    pub fn produced_nothing(&self) -> bool {
        self.tool_use_count == 0 && self.output_text_bytes == 0
    }

    pub fn is_side_effect_free(&self) -> bool {
        self.tool_use_count == 0
            && self.unknown_tool_or_block_count == 0
            && self.permission_requests == 0
            && self.output_text_bytes == 0
            && self.usage.input_tokens == 0
            && self.usage.output_tokens == 0
            && self.usage.cache_read_tokens == 0
            && self.usage.cache_write_tokens == 0
            && self.usage.reasoning_tokens == 0
    }

    pub fn absorb_readonly_mcp_audit(
        &mut self,
        records: &[crate::mcp_http::ReadOnlyMcpCallRecord],
    ) {
        self.readonly_mcp_calls.extend(records.iter().cloned());
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn subtool_calls_server(&self) -> usize {
        self.readonly_mcp_calls.len()
    }

    pub fn absorb_usage(&mut self, snapshot: &CliUsageSnapshot) {
        if snapshot.input_tokens > self.usage.input_tokens {
            self.usage.input_tokens = snapshot.input_tokens;
        }
        if snapshot.output_tokens > self.usage.output_tokens {
            self.usage.output_tokens = snapshot.output_tokens;
        }
        if snapshot.cache_read_tokens > self.usage.cache_read_tokens {
            self.usage.cache_read_tokens = snapshot.cache_read_tokens;
        }
        if snapshot.cache_write_tokens > self.usage.cache_write_tokens {
            self.usage.cache_write_tokens = snapshot.cache_write_tokens;
        }
        if snapshot.reasoning_tokens > self.usage.reasoning_tokens {
            self.usage.reasoning_tokens = snapshot.reasoning_tokens;
        }
    }
}

pub type TurnExecutionEvidenceSink = Arc<Mutex<TurnExecutionEvidence>>;

/// Static metadata describing a supported provider across setup, instructions, models, accounts, and capabilities.
#[derive(Debug)]
pub struct ProviderDescriptor {
    pub id: &'static str,
    pub aliases: &'static [&'static str],
    pub binary_name: &'static str,
    pub display_name: &'static str,
    pub setup: SetupSpec,
    pub instructions: InstructionPolicy,
    pub models: ModelPolicy,
    pub quota_refresh: QuotaRefreshPolicy,
    pub limit_scope: LimitScope,
    pub min_usage_interval_secs: u64,
    pub cli_sync: Option<CliSyncSpec>,
    pub config_root: Option<ConfigRootSpec>,
    pub team: team_records::TeamSpec,
    pub login_store: Option<LoginStoreSpec>,
    pub login_dir_rule: login_dirs::LoginDirRule,
    pub account_env: AccountEnvSpec,
    pub turn: TurnSpec,
    pub capabilities: Capabilities,
    pub af_worker: AfWorkerSpec,
    pub isolation_args: IsolationArgs,
    pub unrecorded_worker: bool,
    pub cli_update: CliUpdateSpec,
    pub skills: SkillSpec,
    pub hooks: HookSpec,
}

impl ProviderDescriptor {
    /// Returns the settings directories this provider keeps under a home or project root.
    pub fn settings_dirs(&self) -> impl Iterator<Item = &'static str> + use<> {
        let config_dir = self.config_root.map(|spec| spec.dir);
        let sync_dir = self
            .cli_sync
            .map(|spec| spec.user_dir)
            .filter(|dir| Some(*dir) != config_dir);
        config_dir.into_iter().chain(sync_dir)
    }

    pub fn allows_config_root_rel_path(&self, normalized_rel: &str) -> bool {
        let Some(spec) = self.config_root else {
            return false;
        };
        let clean = normalized_rel.trim_start_matches('/');
        if clean.is_empty()
            || Path::new(clean).components().any(|comp| {
                matches!(
                    comp,
                    std::path::Component::ParentDir
                        | std::path::Component::RootDir
                        | std::path::Component::Prefix(_)
                )
            })
        {
            return false;
        }
        if af_protocol::policy::is_forbidden_provider_history_rel_path(clean) {
            return false;
        }
        if spec.editable_files.is_empty() {
            return true;
        }
        if spec.editable_files.contains(&clean) {
            return true;
        }
        self.skills
            .user_dir
            .and_then(|dir| dir.strip_prefix(spec.dir))
            .and_then(|rest| rest.strip_prefix('/'))
            .is_some_and(|skills_sub| {
                clean.starts_with(&format!("{skills_sub}/")) && clean.len() > skills_sub.len() + 1
            })
    }

    /// Returns home-relative directories that hold this provider's settings or login.
    pub fn private_home_dirs(&self) -> impl Iterator<Item = &'static str> + use<> {
        let settings_dirs: Vec<&str> = self.settings_dirs().collect();
        let login_dirs = self.login_store.map_or(&[][..], |spec| spec.home_dirs);
        self.settings_dirs()
            .chain(login_dirs.iter().copied().filter(move |dir| {
                !settings_dirs
                    .iter()
                    .any(|root| Path::new(dir).starts_with(root))
            }))
    }

    /// Returns credential files as home-relative `<dir>/<file>` paths.
    pub fn credential_files(&self) -> impl Iterator<Item = String> + use<> {
        let in_config_root = self.config_root.into_iter().flat_map(|spec| {
            spec.blocked_files
                .iter()
                .map(move |file| format!("{}/{file}", spec.dir))
        });
        let in_login_store = self.login_store.into_iter().flat_map(|spec| {
            spec.home_dirs
                .iter()
                .flat_map(move |dir| spec.files.iter().map(move |file| format!("{dir}/{file}")))
        });
        in_config_root.chain(in_login_store)
    }

    /// Returns the bare names of this provider's credential files.
    pub fn credential_file_names(&self) -> impl Iterator<Item = &'static str> + use<> {
        let blocked_files = self.config_root.map_or(&[][..], |spec| spec.blocked_files);
        let login_files = self.login_store.map_or(&[][..], |spec| spec.files);
        blocked_files.iter().chain(login_files).copied()
    }

    /// Returns environment variables that can carry this provider's credentials or billing route.
    pub fn credential_env_vars(&self) -> impl Iterator<Item = &'static str> + use<> {
        self.account_env
            .subscription_env_removals
            .iter()
            .copied()
            .chain(
                self.account_env
                    .isolated_only_subscription_removals
                    .iter()
                    .copied(),
            )
            .chain([self.account_env.api_key.api_key_var])
            .chain(self.account_env.api_key.base_url_var)
            .chain(
                self.account_env
                    .api_key
                    .clear_vars_without_endpoint
                    .iter()
                    .copied(),
            )
            .chain(self.account_env.api_key.always_clear_vars.iter().copied())
            .filter(|key| !key.is_empty())
    }

    /// Converts this static descriptor and live enabled flag into the `/api/snapshot` wire DTO.
    pub fn to_dto(&self, enabled: bool) -> ProviderDescriptorDto {
        self.to_dto_with_lock(
            enabled,
            lock_state_for_support(self.capabilities.read_only, None),
        )
    }

    fn to_dto_with_lock(
        &self,
        enabled: bool,
        lock: Option<ReadOnlyLockState>,
    ) -> ProviderDescriptorDto {
        let multi = account_capabilities_for_provider_id(self.id);
        ProviderDescriptorDto {
            id: self.id.to_string(),
            bot_binding_harness: ProviderId::resolve(self.id)
                .map(|provider| provider.registration().bot_binding_harness)
                .unwrap_or(self.id)
                .to_string(),
            display_name: self.display_name.to_string(),
            aliases: self.aliases.iter().map(|s| (*s).to_string()).collect(),
            enabled,
            setup_label: self.setup.label.to_string(),
            setup_subtitle: self.setup.subtitle.to_string(),
            login_command: self.setup.sign_in_command().map(ToString::to_string),
            login_deferred_to_session: match self.setup.login_verification {
                LoginVerification::CliStatusCommand | LoginVerification::NotRequired => false,
                LoginVerification::DeferredToSession => true,
            },
            manual_refresh_only: match self.quota_refresh {
                QuotaRefreshPolicy::NotTracked
                | QuotaRefreshPolicy::LastTurnObserved
                | QuotaRefreshPolicy::AutomaticProbe => false,
                QuotaRefreshPolicy::ManualOnly => true,
            },
            model_refresh: match self.models.refresh {
                ModelRefreshPolicy::BackgroundStale => ModelRefreshDto::Background,
                ModelRefreshPolicy::ManualOnly => ModelRefreshDto::Manual,
            },
            capabilities: ProviderCapabilitiesDto {
                compaction_reporting: self.instructions.reports_compaction.effective(),
                reasoning_effort: self.models.reasoning_effort,
                routing_tools: match self.capabilities.bot_routing {
                    BotRouting::ResponseTags => false,
                    BotRouting::DeskMcpTools => true,
                },
                auto_fallback: self.capabilities.auto_fallback,
                af_coding_delegation: self.capabilities.af_coding_delegation,
                read_only: read_only_supported_for_lock(lock),
                live_todo_stream: self.capabilities.live_todo_stream.is_supported(),
                live_subagent_stream: self.capabilities.live_subagent_stream.is_supported()
                    && !crate::mcp_schema_compat::is_class_b_off(),
                official_login: multi.official_login,
                identity_verification: multi.identity_verification,
                isolated_multi_profile: multi.isolated_multi_profile,
                individual_logout: multi.individual_logout,
                concurrent_multi_account: multi.concurrent_multi_account,
                per_account_usage_source: multi.per_account_usage_source,
                latest_version_check: multi.latest_version_check,
                opt_in_auto_update: multi.opt_in_auto_update,
                interactive_question: self.capabilities.interactive_question
                    && question_mcp::available(self.id),
                subagent_stop: self.capabilities.subagent_stop
                    && !crate::mcp_schema_compat::is_class_b_disabled(),
                history_hide: self.capabilities.history_hide,
                hooks: self.capabilities.hooks,
                skills_mcp: self.capabilities.supports_skills_mcp(),
                session_work_tools_mcp: self.capabilities.session_work_tools_mcp,
                skill_switches: self.capabilities.skill_switches,
                mcp_sse: self.capabilities.mcp_sse.is_native(),
                mcp_sse_installs: self
                    .capabilities
                    .mcp_sse
                    .attaches_installs(crate::mcp_schema_compat::is_class_b_off()),
                visual_decision: self.models.visual_decision,
            },
            skills_dir: self.skills.user_dir.map(ToString::to_string),
            project_skills_dir: self.skills.project_dir.map(ToString::to_string),
            subagent_dir: self.skills.subagent_dir.map(ToString::to_string),
            subagent_format: self.skills.subagent_format,
            limit_scope: self.limit_scope.as_str().to_string(),
            usage_mode: self.capabilities.usage_mode.as_str().to_string(),
            usage_tokens: UsageTokensDto {
                input_includes_cache_writes: self
                    .capabilities
                    .usage_tokens
                    .input_includes_cache_writes,
                reasoning_outside_output: self.capabilities.usage_tokens.reasoning_outside_output,
            },
            min_usage_interval_secs: self.min_usage_interval_secs,
            cli_sync_supported: self.cli_sync.is_some(),
            cli_sync_path: self
                .cli_sync
                .map(|spec| format!("{}/{}", spec.user_dir, spec.file_name)),
            config_root: self.config_root.map(|_| self.id.to_string()),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OAuthOriginSpec {
    pub host: &'static str,
    pub path_prefix: &'static str,
}

/// Setup probe and login command metadata for a provider.
#[derive(Debug, Clone, Copy)]
pub struct SetupSpec {
    pub label: &'static str,
    pub subtitle: &'static str,
    pub install: InstallHint,
    pub login_command: &'static str,
    pub login_args: &'static [&'static str],
    pub local_login_interaction: Option<af_protocol::provider_login::ProviderLoginInteraction>,
    pub remote_login_args: &'static [&'static str],
    pub remote_login_interaction: Option<af_protocol::provider_login::ProviderLoginInteraction>,
    pub login_verification: LoginVerification,
    pub legacy_account_aliases: &'static [&'static str],
    pub oauth_origins: &'static [OAuthOriginSpec],
    pub device_verification_origins: &'static [OAuthOriginSpec],
    pub sdk_required: bool,
}

impl SetupSpec {
    pub const fn sign_in_command(&self) -> Option<&'static str> {
        match self.login_verification {
            LoginVerification::CliStatusCommand | LoginVerification::DeferredToSession => {
                Some(self.login_command)
            }
            LoginVerification::NotRequired => None,
        }
    }

    /// Returns `true` when `raw` matches a legacy synthetic account alias for this provider.
    pub fn matches_legacy_account_alias(&self, raw: &str) -> bool {
        let key = raw.trim();
        self.legacy_account_aliases.contains(&key)
    }
}

/// Install command and optional documentation link shown when a provider CLI is missing.
#[derive(Debug, Clone, Copy)]
pub struct InstallHint {
    pub command: &'static str,
    pub docs_url: Option<&'static str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CliInstallMethod {
    Native,
    Npm,
    Homebrew,
    Nix,
    Snap,
    SystemPackage,
    Unknown,
}

impl CliInstallMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Native => "native",
            Self::Npm => "npm",
            Self::Homebrew => "homebrew",
            Self::Nix => "nix",
            Self::Snap => "snap",
            Self::SystemPackage => "system_package",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfficialVersionSource {
    NpmRegistry {
        package: &'static str,
        github_release_repo: Option<(&'static str, &'static str, &'static [&'static str])>,
    },
    GithubReleases {
        owner: &'static str,
        repo: &'static str,
        tag_prefixes: &'static [&'static str],
    },
    CliCheckJson {
        argv: &'static [&'static str],
    },
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliInstallMethodSpec {
    pub method: CliInstallMethod,
    pub version_source: OfficialVersionSource,
    pub channel: &'static str,
    pub self_update_supported: bool,
    pub update_argv: &'static [&'static str],
    pub min_compatible_version: Option<&'static str>,
    pub max_compatible_major: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CliUpdateSpec {
    pub managed_local_cli: bool,
    pub latest_version_check: bool,
    pub opt_in_auto_update: bool,
    pub update_argv: &'static [&'static str],
    pub disable_auto_update_env: Option<(&'static str, &'static str)>,
    pub latest_version_source: Option<&'static str>,
    pub install_methods: &'static [CliInstallMethodSpec],
}

/// How setup probes verify login status for a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginVerification {
    CliStatusCommand,
    DeferredToSession,
    NotRequired,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompactionReporting {
    Native,
    Estimated,
    #[default]
    Unsupported,
}

impl CompactionReporting {
    pub fn effective(self) -> Self {
        if self == Self::Estimated && crate::mcp_schema_compat::is_class_b_off() {
            Self::Unsupported
        } else {
            self
        }
    }
}

/// How role and shared `INSTRUCTIONS.md` prompts are injected across initial and resumed turns.
#[derive(Debug, Clone, Copy)]
pub struct InstructionPolicy {
    pub channel: InstructionChannel,
    pub handoff_on_resume: bool,
    pub reports_compaction: CompactionReporting,
    pub session_self_read_root_files: &'static [&'static str],
    pub bot_self_read_root_files: &'static [&'static str],
}

/// What Desk last delivered as the response style for a resumed conversation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeliveredResponseStyle<'a> {
    Unknown,
    Absent,
    Sha256(&'a str),
}

/// Inputs that decide how the response style reaches one turn.
#[derive(Debug, Clone, Copy)]
pub struct ResponseStyleTurnInput<'a> {
    pub has_resume: bool,
    pub compacted: bool,
    pub delivered: DeliveredResponseStyle<'a>,
    pub current_sha256: Option<&'a str>,
}

/// How the response style reaches one turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResponseStyleDelivery {
    CarriedByInstructions,
    Omit,
    Repeat,
    Supersede,
    Clear,
}

impl InstructionPolicy {
    /// Decides the response style delivery for one turn from provider data and delivery state only.
    pub fn response_style_delivery(
        self,
        input: ResponseStyleTurnInput<'_>,
    ) -> ResponseStyleDelivery {
        if self.channel.needs_role_prompt(input.has_resume) {
            return ResponseStyleDelivery::CarriedByInstructions;
        }
        match (input.delivered, input.current_sha256) {
            (DeliveredResponseStyle::Absent, None) if !input.compacted => {
                ResponseStyleDelivery::Omit
            }
            (_, None) => ResponseStyleDelivery::Clear,
            (DeliveredResponseStyle::Sha256(prev), Some(current)) if prev == current => {
                if self.reports_compaction == CompactionReporting::Native && !input.compacted {
                    ResponseStyleDelivery::Omit
                } else {
                    ResponseStyleDelivery::Repeat
                }
            }
            _ => ResponseStyleDelivery::Supersede,
        }
    }
}

/// Transport channel used to pass instructions to the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstructionChannel {
    SystemPromptEveryTurn,
    FirstTurnPrompt,
    FirstTurnPromptWithResumeFallback,
}

impl InstructionChannel {
    /// Returns `true` when role/shared instructions are directly included in this turn's primary prompt or system prompt.
    pub const fn needs_role_prompt(self, has_resume: bool) -> bool {
        match self {
            Self::SystemPromptEveryTurn => true,
            Self::FirstTurnPrompt => !has_resume,
            Self::FirstTurnPromptWithResumeFallback => !has_resume,
        }
    }

    /// Returns `true` when session execution should resolve role/shared context (including ACP resume fallback).
    pub const fn resolves_role_context(self, has_resume: bool) -> bool {
        match self {
            Self::SystemPromptEveryTurn => true,
            Self::FirstTurnPrompt => !has_resume,
            Self::FirstTurnPromptWithResumeFallback => true,
        }
    }
}

/// Live model discovery refresh cadence and reasoning effort support.
#[derive(Debug, Clone, Copy)]
pub struct ModelPolicy {
    pub refresh: ModelRefreshPolicy,
    pub reasoning_effort: bool,
    pub strict_live_effort_validation: bool,
    pub visual_decision: VisualDecisionSupport,
    pub boxing_decision: VisualDecisionSupport,
}

/// Which of a provider's models may choose the next action from a screenshot.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisualDecisionSupport {
    EveryModel,
    ListedModels,
    Unsupported,
}

impl VisualDecisionSupport {
    pub fn supports(self, model: &str) -> bool {
        match self {
            Self::EveryModel => true,
            Self::ListedModels => af_protocol::providers::model_traits(model).visual_decision,
            Self::Unsupported => false,
        }
    }
}

/// Whether live model discovery refreshes automatically in the background or only on manual trigger.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelRefreshPolicy {
    BackgroundStale,
    ManualOnly,
}

/// Account quota probe policy for a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuotaRefreshPolicy {
    NotTracked,
    LastTurnObserved,
    AutomaticProbe,
    ManualOnly,
}

/// Target path specification for explicit manual CLI `INSTRUCTIONS.md` synchronization.
#[derive(Debug, Clone, Copy)]
pub struct CliSyncSpec {
    pub user_dir: &'static str,
    pub file_name: &'static str,
    pub project_legacy_file: Option<&'static str>,
}

/// Host directory and sensitive blocked files for `/api/agent-config` file browsing and editing.
#[derive(Debug, Clone, Copy)]
pub struct ConfigRootSpec {
    pub dir: &'static str,
    pub blocked_files: &'static [&'static str],
    pub editable_files: &'static [&'static str],
    pub write_root: ConfigWriteRoot,
}

/// Login locations of a CLI whose credentials are not covered by `config_root`.
#[derive(Debug, Clone, Copy)]
pub struct LoginStoreSpec {
    pub home_dirs: &'static [&'static str],
    pub files: &'static [&'static str],
    pub data_dirs: &'static [&'static str],
}

/// Environment variable bindings for isolated profiles, subscription auth, and API keys.
#[derive(Debug, Clone, Copy)]
pub struct AccountEnvSpec {
    pub catalog_env_prefixes: &'static [&'static str],
    pub profile_dir: ProfileDirEnv,
    pub isolated_extra_env: &'static [(&'static str, &'static str)],
    pub subscription_env_removals: &'static [&'static str],
    pub isolated_only_subscription_removals: &'static [&'static str],
    pub api_key: ApiKeyEnv,
    pub subscription_guard: SubscriptionGuard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SubscriptionGuard {
    #[default]
    Off,
    StripEnvAndPreflight,
}

impl AccountEnvSpec {
    pub(crate) fn is_catalog_env(self, key: &str) -> bool {
        self.subscription_env_removals.contains(&key)
            || key == self.profile_dir.env_var_name()
            || key == self.api_key.api_key_var
            || Some(key) == self.api_key.base_url_var
            || self.api_key.clear_vars_without_endpoint.contains(&key)
            || self.api_key.always_clear_vars.contains(&key)
            || (self
                .catalog_env_prefixes
                .iter()
                .any(|prefix| key.starts_with(prefix))
                && [
                    "_API_KEY",
                    "_AUTH_TOKEN",
                    "_ACCESS_TOKEN",
                    "_BASE_URL",
                    "_ENDPOINT",
                ]
                .iter()
                .any(|suffix| key.ends_with(suffix)))
    }

    /// Returns subscription-auth environment keys to strip for host-default or isolated runs.
    pub fn subscription_removals(self, isolated: bool) -> Vec<String> {
        self.subscription_env_removals
            .iter()
            .filter(|&&key| isolated || !self.isolated_only_subscription_removals.contains(&key))
            .map(|&key| key.to_string())
            .collect()
    }
}

/// Environment variable storing an isolated account profile directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileDirEnv {
    ClaudeConfigDir,
    CodexHome,
    AgyHome,
    Custom(&'static str),
}

impl ProfileDirEnv {
    /// Returns the environment variable name for this profile directory kind.
    pub const fn env_var_name(self) -> &'static str {
        match self {
            Self::ClaudeConfigDir => "CLAUDE_CONFIG_DIR",
            Self::CodexHome => "CODEX_HOME",
            Self::AgyHome => "AGY_HOME",
            Self::Custom(name) => name,
        }
    }
}

/// Environment variable mapping for API-key authenticated provider accounts.
#[derive(Debug, Clone, Copy)]
pub struct ApiKeyEnv {
    pub api_key_var: &'static str,
    pub base_url_var: Option<&'static str>,
    pub clear_vars_without_endpoint: &'static [&'static str],
    pub always_clear_vars: &'static [&'static str],
}

/// Turn startup timeout policy.
#[derive(Debug, Clone, Copy)]
pub struct TurnSpec {
    pub startup_timeout: StartupTimeout,
    pub output: TurnOutput,
}

/// Format of the text a provider process writes during a turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnOutput {
    Stream(StreamDialect),
    AcpEvents,
}

/// Whether a provider uses standard turn timeout or an initial output startup guard.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StartupTimeout {
    Standard,
    CodexAppServer,
}

/// Behavioral feature flags advertised to callers and the GPUI client.
#[derive(Debug, Clone, Copy)]
pub struct Capabilities {
    pub bot_routing: BotRouting,
    pub room_routing: BotRouting,
    pub auto_fallback: bool,
    pub auto_fallback_priority: Option<u8>,
    pub af_coding_delegation: bool,
    pub text_only_one_shot: bool,
    pub display_only_text: Option<display_text::DisplayOnlyText>,
    pub supports_isolated_bot_resume: bool,
    pub supports_session_continuation: bool,
    pub read_only: ReadOnlySupport,
    pub usage_mode: UsageMode,
    pub usage_tokens: UsageTokenOverlap,
    pub live_todo_stream: StructuredProgressSupport,
    pub live_subagent_stream: StructuredProgressSupport,
    pub deliver_now: bool,
    pub live_tool_approval: bool,
    pub auto_edit_tool_approval: bool,
    pub interactive_question: bool,
    pub subagents: bool,
    pub fork_handoff: bool,
    pub images: bool,
    pub plan_mode: bool,
    pub subagent_stop: bool,
    pub history_hide: bool,
    pub hooks: bool,
    pub mcp_transport: SkillTransport,
    pub skills_mcp: bool,
    pub session_work_tools_mcp: bool,
    pub skill_switches: bool,
    pub mcp_sse: McpSseSupport,
    pub forbids_supervised_mutating_mcp: bool,
    pub config_dir_override: bool,
    pub cli_memory: CliMemory,
}

impl Capabilities {
    pub const fn supports_skills_mcp(self) -> bool {
        self.skills_mcp && !matches!(self.mcp_transport, SkillTransport::Host)
    }

    pub const fn supports_display_text(&self, read_only: bool) -> bool {
        self.text_only_one_shot || (self.display_only_text.is_some() && read_only)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkerExecArgs {
    pub workspace_auto: &'static [&'static str],
    pub full_bypass: &'static [&'static str],
}

impl WorkerExecArgs {
    pub const NONE: Self = Self {
        workspace_auto: &[],
        full_bypass: &[],
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EffortArgFormat {
    None,
    Flag(&'static str),
    TomlConfig(&'static str),
}

pub fn never_non_interactive_exec_args(_exec_args: &[String]) -> bool {
    false
}

#[derive(Debug, Clone, Copy)]
pub struct AfWorkerSpec {
    pub exec_args: WorkerExecArgs,
    pub managed_cost_unobserved: bool,
    pub model_flag: Option<&'static str>,
    pub effort_arg: EffortArgFormat,
    pub non_interactive_exec_args: fn(&[String]) -> bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IsolationArgs {
    pub session: &'static [&'static str],
    pub bot_extra: &'static [&'static str],
    pub af_worker: &'static [&'static str],
}

#[derive(Debug, Clone, Copy)]
pub enum CliMemory {
    NeverSaves,
    AutoSaves {
        turn_off: fn(&mut TurnTransport) -> Result<(), ProviderError>,
        drops_resume: bool,
    },
    Unknown,
}

impl CliMemory {
    pub fn turn_off(self, transport: &mut TurnTransport) -> Result<(), ProviderError> {
        match self {
            Self::NeverSaves => Ok(()),
            Self::AutoSaves { turn_off, .. } => turn_off(transport),
            Self::Unknown => Err(cli_memory_not_off()),
        }
    }

    pub const fn drops_resume(self) -> bool {
        matches!(
            self,
            Self::AutoSaves {
                drops_resume: true,
                ..
            }
        )
    }
}

pub fn cli_memory_not_off() -> ProviderError {
    ProviderError::CapabilityUnavailable {
        capability: af_protocol::capabilities::CapabilityId::PersonalDeviceQuery,
        reason: crate::capability::Reason::MissingDependency,
        message: "휴대폰에서 받은 글을 이 AI에 보내지 않았습니다. 이 AI가 대화를 따로 기억하지 않게 막을 수 있는지 확인되지 않았습니다. 다른 AI를 고르거나 새 대화를 시작하세요.".to_string(),
    }
}

/// Bot/room routing communication mechanism used by a provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotRouting {
    ResponseTags,
    DeskMcpTools,
}

/// Wire DTO emitted in `/api/snapshot` `providers[]` in `SupportedProvider::ALL` order.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDescriptorDto {
    pub id: String,
    pub bot_binding_harness: String,
    pub display_name: String,
    pub aliases: Vec<String>,
    pub enabled: bool,
    pub setup_label: String,
    pub setup_subtitle: String,
    pub login_command: Option<String>,
    pub login_deferred_to_session: bool,
    pub manual_refresh_only: bool,
    pub model_refresh: ModelRefreshDto,
    pub capabilities: ProviderCapabilitiesDto,
    pub skills_dir: Option<String>,
    pub project_skills_dir: Option<String>,
    pub subagent_dir: Option<String>,
    pub subagent_format: SubagentFormat,
    pub cli_sync_supported: bool,
    pub cli_sync_path: Option<String>,
    pub config_root: Option<String>,
    pub limit_scope: String,
    pub usage_mode: String,
    pub usage_tokens: UsageTokensDto,
    pub min_usage_interval_secs: u64,
}

/// Wire form of `UsageTokenOverlap`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageTokensDto {
    pub input_includes_cache_writes: bool,
    pub reasoning_outside_output: bool,
}

/// Wire enum for `ProviderDescriptorDto.modelRefresh`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelRefreshDto {
    Background,
    Manual,
}

pub fn account_capabilities_for_provider_id(raw_id: &str) -> ProviderAccountCapabilities {
    SupportedProvider::from_id(raw_id)
        .map(SupportedProvider::account_capabilities)
        .unwrap_or(ProviderAccountCapabilities::DEFAULT_DISABLED)
}

/// Verifies descriptor invariants shared by current and future multi-account adapters.
pub fn validate_account_descriptor_invariants(
    desc: &ProviderDescriptor,
    caps: ProviderAccountCapabilities,
) -> Result<(), &'static str> {
    if desc.setup.login_verification == LoginVerification::NotRequired {
        if !desc.setup.login_command.is_empty() || !desc.setup.login_args.is_empty() {
            return Err("login_not_required_must_have_empty_login_command");
        }
        if desc.setup.local_login_interaction.is_some()
            || desc.setup.remote_login_interaction.is_some()
        {
            return Err("login_not_required_must_not_define_interaction");
        }
        if caps.official_login {
            return Err("login_not_required_cannot_enable_official_login");
        }
    }
    if caps.official_login && desc.setup.local_login_interaction.is_none() {
        return Err("official_login_requires_local_interaction");
    }
    if caps.supports_multi_account() {
        if desc.setup.login_verification == LoginVerification::NotRequired {
            return Err("multi_account_requires_login_verification");
        }
        if desc.setup.login_command.is_empty() || desc.setup.login_args.is_empty() {
            return Err("multi_account_requires_login_command");
        }
        if desc.account_env.profile_dir.env_var_name().is_empty() {
            return Err("multi_account_requires_profile_dir_env");
        }
    }
    if caps.individual_logout && !caps.isolated_multi_profile {
        return Err("individual_logout_requires_isolated_multi_profile");
    }
    if caps.concurrent_multi_account && !caps.supports_multi_account() {
        return Err("concurrent_multi_account_requires_multi_account_caps");
    }
    Ok(())
}

pub fn build_default_login_command_payload(
    desc: &ProviderDescriptor,
    account_id: &str,
    data_dir: &Path,
    validated_profile_dir: Option<&Path>,
) -> Option<Value> {
    let login_command = desc.setup.sign_in_command()?;
    let mut argv = Vec::with_capacity(1 + desc.setup.login_args.len());
    argv.push(desc.binary_name);
    argv.extend_from_slice(desc.setup.login_args);
    let env_key = desc.account_env.profile_dir.env_var_name();
    let mut env = BTreeMap::new();
    let mut env_keys = Vec::new();
    let dir = if let Some(pdir) = validated_profile_dir {
        let s = pdir.display().to_string();
        if !env_key.is_empty() {
            env.insert(env_key.to_string(), s.clone());
            env_keys.push(env_key.to_string());
        }
        s
    } else {
        crate::agy_account::resolve_user_home_dir(data_dir)
            .display()
            .to_string()
    };
    Some(json!({
        "accountId": account_id,
        "command": login_command,
        "argv": argv,
        "envKeys": env_keys,
        "env": env,
        "cwd": dir,
        "profileDir": dir,
    }))
}

pub struct AccountIdentityProbeContext<'a> {
    pub data_dir: &'a Path,
    pub account_id: &'a str,
    pub account: &'a Value,
    pub profile_dir: Option<&'a Path>,
    pub auth_generation: i64,
    pub probe_env: &'a SetupProbeEnv,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountIdentityProbeOutcome {
    pub verification_state: crate::account_auth_runtime::AccountVerificationState,
    pub isolation_status: crate::account_auth_runtime::AccountIsolationStatus,
    pub identity_source: crate::account_auth_runtime::AccountIdentitySource,
    pub identity_subject: Option<String>,
    pub identity_org: Option<String>,
    pub failure_class: Option<crate::account_auth_runtime::AccountFailureClass>,
    pub error_message: Option<String>,
    pub snapshot: Option<crate::provider_secrets_store::AccountProbeSnapshot>,
}

pub struct AccountLogoutContext<'a> {
    pub data_dir: &'a Path,
    pub account_id: &'a str,
    pub account: &'a Value,
    pub profile_dir: Option<&'a Path>,
    pub probe_env: &'a SetupProbeEnv,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccountLogoutResult {
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AccountLogoutError {
    Unsupported,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCapabilitiesDto {
    #[serde(default)]
    pub compaction_reporting: CompactionReporting,
    pub reasoning_effort: bool,
    pub routing_tools: bool,
    pub auto_fallback: bool,
    pub af_coding_delegation: bool,
    pub read_only: bool,
    pub live_todo_stream: bool,
    pub live_subagent_stream: bool,
    #[serde(default)]
    pub official_login: bool,
    #[serde(default)]
    pub identity_verification: bool,
    #[serde(default)]
    pub isolated_multi_profile: bool,
    #[serde(default)]
    pub individual_logout: bool,
    #[serde(default)]
    pub concurrent_multi_account: bool,
    #[serde(default)]
    pub per_account_usage_source: bool,
    #[serde(default)]
    pub latest_version_check: bool,
    #[serde(default)]
    pub opt_in_auto_update: bool,
    pub interactive_question: bool,
    pub subagent_stop: bool,
    pub history_hide: bool,
    pub hooks: bool,
    #[serde(default)]
    pub skills_mcp: bool,
    #[serde(default)]
    pub session_work_tools_mcp: bool,
    pub skill_switches: bool,
    #[serde(default)]
    pub mcp_sse: bool,
    pub mcp_sse_installs: bool,
    pub visual_decision: VisualDecisionSupport,
}

const fn is_guardable_login_dir(dir: &str) -> bool {
    let bytes = dir.as_bytes();
    if bytes.is_empty() || bytes[0] != b'.' {
        return false;
    }
    let mut segment_start = 0;
    let mut index = 0;
    while index <= bytes.len() {
        if index == bytes.len() || bytes[index] == b'/' {
            let is_relative_segment = match index - segment_start {
                0 => true,
                1 => bytes[segment_start] == b'.',
                2 => bytes[segment_start] == b'.' && bytes[segment_start + 1] == b'.',
                _ => false,
            };
            if is_relative_segment {
                return false;
            }
            segment_start = index + 1;
        } else if matches!(
            bytes[index],
            0..=b' ' | 0x7f | b'\\' | b'A'..=b'Z' | b'*' | b'?'
        ) {
            return false;
        }
        index += 1;
    }
    true
}

const fn is_guardable_settings_dir(dir: &str) -> bool {
    let bytes = dir.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'/' {
            return false;
        }
        index += 1;
    }
    is_guardable_login_dir(dir)
}

const fn has_guardable_config_root(descriptor: &ProviderDescriptor) -> bool {
    match descriptor.config_root {
        Some(spec) => is_guardable_login_dir(spec.dir),
        None => true,
    }
}

const fn has_guardable_cli_sync(descriptor: &ProviderDescriptor) -> bool {
    match descriptor.cli_sync {
        Some(spec) => is_guardable_settings_dir(spec.user_dir),
        None => true,
    }
}

const fn has_guardable_settings_dirs(descriptor: &ProviderDescriptor) -> bool {
    has_guardable_config_root(descriptor) && has_guardable_cli_sync(descriptor)
}

const fn is_guardable_data_dir(name: &str) -> bool {
    let bytes = name.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !matches!(bytes[index], b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_') {
            return false;
        }
        index += 1;
    }
    !bytes.is_empty()
}

const fn has_guardable_login_dirs(descriptor: &ProviderDescriptor) -> bool {
    let Some(spec) = descriptor.login_store else {
        return true;
    };
    let mut index = 0;
    while index < spec.home_dirs.len() {
        if !is_guardable_login_dir(spec.home_dirs[index]) {
            return false;
        }
        index += 1;
    }
    let mut index = 0;
    while index < spec.data_dirs.len() {
        if !is_guardable_data_dir(spec.data_dirs[index]) {
            return false;
        }
        index += 1;
    }
    true
}

const fn declares_one_login_rule(setup: &SetupSpec) -> bool {
    match setup.login_verification {
        LoginVerification::CliStatusCommand | LoginVerification::DeferredToSession => {
            !setup.login_command.is_empty()
        }
        LoginVerification::NotRequired => {
            setup.login_command.is_empty()
                && setup.login_args.is_empty()
                && setup.remote_login_args.is_empty()
        }
    }
}

const fn has_guardable_hook_sources(descriptor: &ProviderDescriptor) -> bool {
    let sources = descriptor.hooks.sources;
    let mut index = 0;
    while index < sources.len() {
        if !is_guardable_login_dir(sources[index].path.rel_path()) {
            return false;
        }
        index += 1;
    }
    true
}

const _: () = {
    let mut index = 0;
    while index < SupportedProvider::ALL.len() {
        assert!(
            declares_one_login_rule(&SupportedProvider::ALL[index].descriptor().setup),
            "a provider without a sign-in uses LoginVerification::NotRequired and no login command"
        );
        assert!(
            has_guardable_settings_dirs(SupportedProvider::ALL[index].descriptor()),
            "config_root must use a lowercase dot path without empty, `.` or `..` segments, and cli_sync must use a lowercase single-segment dot directory"
        );
        assert!(
            has_guardable_login_dirs(SupportedProvider::ALL[index].descriptor()),
            "login_store home_dirs must be lowercase dot paths without empty, `.` or `..` segments, and data_dirs must be single lowercase names"
        );
        assert!(
            has_guardable_hook_sources(SupportedProvider::ALL[index].descriptor()),
            "hook source paths must be lowercase dot paths without empty, `.` or `..` segments"
        );
        assert!(
            SupportedProvider::ALL[index]
                .descriptor()
                .capabilities
                .hooks
                == !SupportedProvider::ALL[index]
                    .descriptor()
                    .hooks
                    .sources
                    .is_empty(),
            "capabilities.hooks must match whether hooks.sources is non-empty"
        );
        index += 1;
    }
};

pub fn registered_descriptors() -> impl Iterator<Item = &'static ProviderDescriptor> {
    let registered = SupportedProvider::ALL
        .into_iter()
        .map(SupportedProvider::descriptor);
    #[cfg(any(test, feature = "test-support"))]
    let registered = registered.chain([
        &test_descriptors::SYNTHETIC_DESCRIPTOR,
        &test_descriptors::LOCAL_DESCRIPTOR,
    ]);
    registered
}

pub(crate) fn private_home_dirs_of_other_providers(
    owner: SupportedProvider,
) -> impl Iterator<Item = &'static str> {
    registered_descriptors()
        .filter(move |descriptor| descriptor.id != owner.descriptor().id)
        .flat_map(ProviderDescriptor::private_home_dirs)
}

/// Returns the ordered wire DTO list for all supported providers using the current disabled list.
pub fn all_provider_dtos(
    data_dir: Option<&Path>,
    disabled: &[String],
) -> Vec<ProviderDescriptorDto> {
    SupportedProvider::ALL
        .into_iter()
        .map(|provider| {
            let desc = provider.descriptor();
            let enabled = !af_desk_db::is_provider_disabled(desc.id, disabled);
            desc.to_dto_with_lock(
                enabled,
                lock_state_for_support(desc.capabilities.read_only, data_dir),
            )
        })
        .collect()
}

/// Maps a resolved turn permission into provider-specific CLI arguments or ACP permission plans.
pub trait PermissionMapping {
    type Plan;
    fn permission_plan(&self, permission: ResolvedPermission) -> Self::Plan;
}

/// Builds the concrete process or ACP session launch plan for a turn request.
pub trait TurnLauncher {
    fn checked_launch(&self, request: &TurnRequest<'_>) -> Result<TurnTransport, ProviderError> {
        Ok(self.launch(request))
    }

    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport;
}

/// Probes local installation and authentication status for `/api/setup/status`.
pub trait SetupProbe {
    fn probe(&self, env: &SetupProbeEnv) -> impl Future<Output = SetupCheck> + Send;
}

/// Performs zero-turn live model discovery for a provider.
pub trait ModelDiscoverer {
    fn discover(
        &self,
        ctx: &DiscoveryContext<'_>,
    ) -> impl Future<
        Output = Result<
            crate::model_discovery::DiscoveryBatch,
            crate::model_discovery::DiscoveryFailure,
        >,
    > + Send;
}

#[derive(Debug)]
pub struct DiscardQuota;

pub type ManualQuotaResult =
    Result<Option<Vec<crate::cli_turn_types::CliRateLimitWindow>>, DiscardQuota>;

/// Probes live quota / rate-limit windows for a provider account when supported.
pub trait QuotaProbe {
    fn probe_manual_quota(
        &self,
        _ctx: &AccountIdentityProbeContext<'_>,
        _subject: &str,
        _org: Option<&str>,
    ) -> impl Future<Output = ManualQuotaResult> + Send {
        async { Ok(None) }
    }

    fn probe_quota(
        &self,
        data_dir: &Path,
        home: &Path,
        env_path: Option<&str>,
        account: Option<&Value>,
    ) -> impl Future<Output = Option<Vec<crate::cli_turn_types::CliRateLimitWindow>>> + Send;

    #[cfg(any(test, feature = "test-support"))]
    fn probe_quota_isolated(
        &self,
        _data_dir: &Path,
        _home: &Path,
        _bin_dir: &Path,
        _account: Option<&Value>,
    ) -> impl Future<Output = Option<Vec<crate::cli_turn_types::CliRateLimitWindow>>> + Send {
        async { None }
    }
}

pub struct PostUpdateAuthCheckInput {
    pub bin: PathBuf,
    pub probe_env: SetupProbeEnv,
    pub extra_env: BTreeMap<String, String>,
    pub env_remove: Vec<String>,
    pub profile_env_key: &'static str,
    pub isolated: bool,
    pub resolved_profile_dir: Option<PathBuf>,
}

pub struct ManualHomeEnv {
    pub home_dir: String,
    pub env: BTreeMap<String, String>,
    pub legacy_fallback_used: bool,
}

pub struct AccountLogoutGuard {
    inner: Option<Box<dyn std::any::Any + Send + Sync>>,
}

impl AccountLogoutGuard {
    pub fn none() -> Self {
        Self { inner: None }
    }

    pub fn holding<T: Send + Sync + 'static>(guard: T) -> Self {
        Self {
            inner: Some(Box::new(guard)),
        }
    }

    pub fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.inner.as_deref()?.downcast_ref::<T>()
    }
}

pub const DEFAULT_LOGOUT_UNSUPPORTED_MESSAGE: &str =
    "Individual official CLI logout is not supported for this provider account";

pub struct RouteAccountLogoutRequest<'a> {
    pub data_dir: &'a Path,
    pub account_id: &'a str,
    pub account: &'a Value,
    pub isolated: bool,
    pub profile_dir: Option<&'a Path>,
    pub probe_env: &'a SetupProbeEnv,
    pub guard: &'a AccountLogoutGuard,
}

pub enum RouteAccountLogoutOutcome {
    LoggedOut {
        auth_generation: Option<i64>,
        snapshot: Box<crate::provider_secrets_store::AccountProbeSnapshot>,
    },
    Unsupported(String),
    Failed {
        status: http::StatusCode,
        code: &'static str,
        message: String,
    },
}

pub struct RouteSubscriptionProbeInput<'a> {
    pub account: &'a Value,
    pub data_dir: &'a Path,
    pub env: &'a SetupProbeEnv,
    pub profile_dir: Option<&'a Path>,
    pub previous_snapshot: Option<&'a crate::provider_secrets_store::AccountProbeSnapshot>,
    pub quota_status: Option<&'a str>,
    pub refresh_token: bool,
}

pub struct SubscriptionTurnPreflightError {
    pub identity_mismatch: bool,
    pub code: &'static str,
    pub message: String,
    pub clears_existing_login: bool,
}

pub struct RouteSubscriptionProbeOutcome {
    pub snapshot: crate::provider_secrets_store::AccountProbeSnapshot,
    pub should_persist: bool,
}

/// Combined adapter contract implemented by every variant of `SupportedProvider`.
pub trait ProviderAdapter:
    PermissionMapping + TurnLauncher + SetupProbe + ModelDiscoverer + QuotaProbe
{
    const ROOM_MCP_REQUIRES_TOOLS: bool = false;
    const QUESTION_MCP: Option<question_mcp::Channel> = None;
    const TEAMMATE_APPROVAL_LIMIT: Option<Duration> = None;
    const MCP_CALL_DEADLINE: McpCallDeadline = McpCallDeadline::Unverified;
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport;
    const SUPERVISED_SHELL_NOTICE: Option<&'static str> = None;
    const ACCOUNT_CAPABILITIES: ProviderAccountCapabilities =
        ProviderAccountCapabilities::DEFAULT_DISABLED;
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability::UNKNOWN_FAIL_CLOSED;
    const RESET_BOUND_IDENTITY_ON_REBIND: bool = false;
    const SUPPORTS_MANUAL_HOME_ENV: bool = false;
    const TRACKS_HOST_USAGE_IN_SETUP_CACHE: bool = false;
    const EFFORT_GATED_BY_CLASS_B: bool = false;
    const REQUIRES_EXACT_PROFILE_DIR: bool = false;
    const USES_LEGACY_TOKEN_RESEED: bool = false;
    const REQUIRES_PM_DELEGATION_ISOLATION_RESEED: bool = false;
    const TEXT_ONLY_ONE_SHOT_EFFORT: Option<&'static str> = None;
    const MARKS_STALE_ON_PROBE_FAILURE: bool = false;
    const RUNTIME_SAFE_ARGS: &'static [runtime_settings::AllowedArgRule] = &[];
    const DESCRIPTOR: ProviderDescriptor;

    fn apply_pm_delegation_isolation(&self, transport: TurnTransport) -> TurnTransport {
        transport
    }

    fn format_headless_worker_args(
        &self,
        _args: &mut Vec<String>,
        _input: Option<String>,
        _exec_args: &[String],
    ) -> Result<(), &'static str> {
        Err("unsupported")
    }

    fn headless_worker_session_id(&self, _event: &serde_json::Value) -> Option<String> {
        None
    }

    fn check_post_update_account_auth(
        &self,
        input: PostUpdateAuthCheckInput,
    ) -> impl Future<Output = crate::provider_update_auto::AccountAuthCheckState> + Send;

    fn resolve_manual_home_env(
        &self,
        _data_dir: &Path,
        _home_dir: &Path,
        _account: Option<&Value>,
    ) -> Option<ManualHomeEnv> {
        None
    }

    fn probe_subscription_account_for_route(
        &self,
        _input: &RouteSubscriptionProbeInput<'_>,
    ) -> impl Future<Output = Option<RouteSubscriptionProbeOutcome>> + Send {
        async { None }
    }

    fn acquire_logout_guard(
        &self,
        _data_dir: &Path,
        _account_id: &str,
    ) -> impl Future<Output = AccountLogoutGuard> + Send {
        async { AccountLogoutGuard::none() }
    }

    fn logout_account_for_route(
        &self,
        req: &RouteAccountLogoutRequest<'_>,
    ) -> impl Future<Output = RouteAccountLogoutOutcome> + Send
    where
        Self: Sync,
    {
        let logout_ctx = AccountLogoutContext {
            data_dir: req.data_dir,
            account_id: req.account_id,
            account: req.account,
            profile_dir: req.profile_dir,
            probe_env: req.probe_env,
        };
        async move {
            match self.logout_isolated_account(&logout_ctx).await {
                Ok(_) => RouteAccountLogoutOutcome::LoggedOut {
                    auth_generation: None,
                    snapshot: Box::new(
                        crate::provider_secrets_store::AccountProbeSnapshot::needs_login(
                            None,
                            None,
                            "Account logged out".to_string(),
                        ),
                    ),
                },
                Err(AccountLogoutError::Unsupported) => RouteAccountLogoutOutcome::Unsupported(
                    DEFAULT_LOGOUT_UNSUPPORTED_MESSAGE.to_string(),
                ),
                Err(AccountLogoutError::Failed(msg)) => RouteAccountLogoutOutcome::Failed {
                    status: http::StatusCode::INTERNAL_SERVER_ERROR,
                    code: "account_logout_failed",
                    message: msg,
                },
            }
        }
    }

    fn preflight_turn_account(
        &self,
        _data_dir: &Path,
        _account_id: Option<&str>,
    ) -> impl Future<Output = Result<Option<i64>, (&'static str, String)>> + Send {
        async { Ok(None) }
    }

    fn reconcile_turn_error(
        &self,
        _data_dir: &Path,
        _account_id: Option<&str>,
        _started_generation: i64,
        code: &'static str,
        message: &str,
    ) -> (&'static str, String) {
        (code, message.to_string())
    }

    fn should_preflight_subscription_turn(
        &self,
        _data_dir: &Path,
        _account_id: &str,
        _env: &BTreeMap<String, String>,
    ) -> bool {
        false
    }

    fn allows_subscription_turn_auth(&self, _env: &BTreeMap<String, String>) -> bool {
        false
    }

    fn default_host_account_value(&self) -> Option<Value> {
        None
    }

    fn preflight_subscription_turn(
        &self,
        _account: &Value,
        _data_dir: &Path,
        _probe_env: &SetupProbeEnv,
    ) -> impl Future<Output = Result<Option<u64>, SubscriptionTurnPreflightError>> + Send {
        async { Ok(None) }
    }

    fn reconcile_subscription_turn_failure(
        &self,
        _data_dir: &Path,
        _account_id: &str,
        _started_gen: u64,
        _code: &'static str,
        _message: &str,
    ) -> bool {
        false
    }

    fn resolve_model_orchestration(
        &self,
        query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability;

    fn reset_bound_identity_for_rebind(
        &self,
        _data_dir: &Path,
        _account_id: &str,
        _auth_generation: i64,
    ) {
    }

    fn clear_account_state(&self, _data_dir: &Path, _account_id: &str) {}

    fn sync_account_auth_generation(
        &self,
        _data_dir: &Path,
        _account_id: &str,
        _auth_generation: i64,
    ) {
    }

    fn build_login_command_payload(
        &self,
        account_id: &str,
        data_dir: &Path,
        validated_profile_dir: Option<&Path>,
    ) -> Option<Value> {
        build_default_login_command_payload(
            &Self::DESCRIPTOR,
            account_id,
            data_dir,
            validated_profile_dir,
        )
    }

    fn probe_account_identity(
        &self,
        _ctx: &AccountIdentityProbeContext<'_>,
    ) -> impl Future<Output = AccountIdentityProbeOutcome> + Send {
        async {
            AccountIdentityProbeOutcome {
                verification_state:
                    crate::account_auth_runtime::AccountVerificationState::Unverified,
                isolation_status: crate::account_auth_runtime::AccountIsolationStatus::Unverified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::None,
                identity_subject: None,
                identity_org: None,
                failure_class: None,
                error_message: None,
                snapshot: None,
            }
        }
    }

    fn logout_isolated_account(
        &self,
        _ctx: &AccountLogoutContext<'_>,
    ) -> impl Future<Output = Result<AccountLogoutResult, AccountLogoutError>> + Send {
        async { Err(AccountLogoutError::Unsupported) }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SkillTransport {
    Host,
    Stdio,
    StdioConfig,
    SandboxedStdio,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum OrchestrationTransport {
    StreamJson,
    AppServerJsonRpc,
    AcpStdio,
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ObservedNativeOrchestrationSignal {
    None,
    NativeSwarmObserved,
    NativeSubagentsObserved,
    SingleAgentObserved,
    ProbeFailed,
    Conflicting,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModelOrchestrationQuery<'a> {
    pub model_id: Option<&'a str>,
    pub resolved_model_id: Option<&'a str>,
    pub cli_version: Option<&'a str>,
    pub fingerprint_matched: bool,
    pub transport: OrchestrationTransport,
    pub probe_ok: bool,
    pub observed_signal: ObservedNativeOrchestrationSignal,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModelOrchestrationEntry {
    pub model_id: &'static str,
    pub transport: OrchestrationTransport,
    pub verified_cli_version: Option<&'static str>,
    pub capability: OrchestrationCapability,
}

fn is_unresolved_model_token(raw: &str, is_alias: fn(&str) -> bool) -> bool {
    let trimmed = raw.trim();
    trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.chars().any(|c| c.is_whitespace() || c.is_control())
        || is_alias(trimmed)
}

fn effective_concrete_model_id<'a>(
    model_id: Option<&'a str>,
    resolved_model_id: Option<&'a str>,
    is_alias: fn(&str) -> bool,
) -> Option<&'a str> {
    if let Some(resolved) = resolved_model_id
        .map(str::trim)
        .filter(|value| !value.is_empty())
    {
        return (!is_unresolved_model_token(resolved, is_alias)).then_some(resolved);
    }
    let raw = model_id.map(str::trim).filter(|value| !value.is_empty())?;
    (!is_unresolved_model_token(raw, is_alias)).then_some(raw)
}

fn orchestration_signal_conflicts(
    signal: ObservedNativeOrchestrationSignal,
    mode: ModelOrchestrationMode,
) -> bool {
    match (signal, mode) {
        (ObservedNativeOrchestrationSignal::None, _) => false,
        (
            ObservedNativeOrchestrationSignal::ProbeFailed
            | ObservedNativeOrchestrationSignal::Conflicting,
            _,
        ) => true,
        (
            ObservedNativeOrchestrationSignal::NativeSwarmObserved,
            ModelOrchestrationMode::NativeSwarm,
        ) => false,
        (
            ObservedNativeOrchestrationSignal::NativeSwarmObserved,
            ModelOrchestrationMode::NativeSubagents
            | ModelOrchestrationMode::SingleAgentHarnessEligible
            | ModelOrchestrationMode::Unknown,
        ) => true,
        (
            ObservedNativeOrchestrationSignal::NativeSubagentsObserved,
            ModelOrchestrationMode::NativeSubagents,
        ) => false,
        (
            ObservedNativeOrchestrationSignal::NativeSubagentsObserved,
            ModelOrchestrationMode::NativeSwarm
            | ModelOrchestrationMode::SingleAgentHarnessEligible
            | ModelOrchestrationMode::Unknown,
        ) => true,
        (
            ObservedNativeOrchestrationSignal::SingleAgentObserved,
            ModelOrchestrationMode::SingleAgentHarnessEligible,
        ) => false,
        (
            ObservedNativeOrchestrationSignal::SingleAgentObserved,
            ModelOrchestrationMode::NativeSwarm
            | ModelOrchestrationMode::NativeSubagents
            | ModelOrchestrationMode::Unknown,
        ) => true,
    }
}

pub fn resolve_model_orchestration_from_table(
    table: &[ModelOrchestrationEntry],
    query: &ModelOrchestrationQuery<'_>,
    expected_transport: OrchestrationTransport,
    is_alias: fn(&str) -> bool,
) -> OrchestrationCapability {
    if !query.fingerprint_matched
        || !query.probe_ok
        || query.transport == OrchestrationTransport::Unknown
        || query.transport != expected_transport
        || matches!(
            query.observed_signal,
            ObservedNativeOrchestrationSignal::ProbeFailed
                | ObservedNativeOrchestrationSignal::Conflicting
        )
    {
        return OrchestrationCapability::UNKNOWN_FAIL_CLOSED;
    }
    let Some(concrete_model) =
        effective_concrete_model_id(query.model_id, query.resolved_model_id, is_alias)
    else {
        return OrchestrationCapability::UNKNOWN_FAIL_CLOSED;
    };
    let Some(entry) = table.iter().find(|candidate| {
        candidate.model_id == concrete_model && candidate.transport == query.transport
    }) else {
        return OrchestrationCapability::UNKNOWN_FAIL_CLOSED;
    };
    if let Some(expected_version) = entry.verified_cli_version
        && query.cli_version.map(str::trim) != Some(expected_version)
    {
        return OrchestrationCapability::UNKNOWN_FAIL_CLOSED;
    }
    if orchestration_signal_conflicts(query.observed_signal, entry.capability.mode) {
        return OrchestrationCapability::UNKNOWN_FAIL_CLOSED;
    }
    entry.capability
}

/// Clamped, non-bypassable permission state resolved for a single turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolvedPermission {
    policy: TurnPermissionPolicy,
    profile: ToolProfile,
    unattended_non_full: bool,
    pm_work_task: bool,
    resumed_team: bool,
    allows_mutating_external_mcp: bool,
    request_web_url: Option<bool>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BotWriteMode {
    #[default]
    ReadOnly,
    WorkspaceWrite,
}

impl BotWriteMode {
    pub fn from_bot(bot: &Value) -> Self {
        match bot.get("writeMode").and_then(Value::as_str).map(str::trim) {
            Some("workspace_write") => Self::WorkspaceWrite,
            _ => Self::ReadOnly,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ReadOnly => "read_only",
            Self::WorkspaceWrite => "workspace_write",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BotTurnContext {
    Direct,
    Session {
        session_permission: ResolvedPermission,
        plan_mode: bool,
    },
    Room {
        targeted_single: bool,
        is_deep_drill: bool,
    },
    Routine,
    DeepDrillPass1,
    DeepDrillPass2,
    Subagent,
}

impl ResolvedPermission {
    /// Resolves permission for a session directly from `effective_policy` autonomy and ask outputs.
    pub fn from_session_policy(
        session: &SessionRecord,
        autonomy: af_protocol::policy::AutonomyLevel,
        ask: af_protocol::policy::ApprovalAskPolicy,
    ) -> Self {
        Self::from_session_policy_inner(session, autonomy, ask, None)
    }

    /// Resolves permission for a session using both the policy input and `effective_policy` outputs.
    pub fn from_session_policy_with_input(
        session: &SessionRecord,
        input: &af_protocol::policy::AutonomyInput,
        autonomy: af_protocol::policy::AutonomyLevel,
        ask: af_protocol::policy::ApprovalAskPolicy,
    ) -> Self {
        Self::from_session_policy_inner(session, autonomy, ask, Some(input))
    }

    fn from_session_policy_inner(
        session: &SessionRecord,
        autonomy: af_protocol::policy::AutonomyLevel,
        ask: af_protocol::policy::ApprovalAskPolicy,
        input: Option<&af_protocol::policy::AutonomyInput>,
    ) -> Self {
        use af_protocol::policy::{ApprovalAskPolicy, AutonomyLevel, ElevationGrant};
        let base_profile = crate::cli_output::tool_profile_for_session_role(&session.role);
        let rejects_asks = ask == ApprovalAskPolicy::Reject;
        let mut perm = match base_profile {
            ToolProfile::ReadOnlyExplorer => Self::from_parts(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                rejects_asks,
            ),
            ToolProfile::NoTools => Self::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                true,
            ),
            ToolProfile::WriteWorker => {
                if session.plan_mode {
                    return Self::from_parts(
                        ToolProfile::ReadOnlyExplorer,
                        TurnPermissionPolicy::ReadOnly,
                        rejects_asks,
                    );
                }
                match autonomy {
                    AutonomyLevel::ReadOnly => Self::from_parts(
                        ToolProfile::ReadOnlyExplorer,
                        TurnPermissionPolicy::ReadOnly,
                        rejects_asks,
                    ),
                    AutonomyLevel::Supervised => Self::from_parts(
                        ToolProfile::WriteWorker,
                        TurnPermissionPolicy::Supervised,
                        rejects_asks,
                    ),
                    AutonomyLevel::WorkspaceAuto => Self::from_parts(
                        ToolProfile::WriteWorker,
                        TurnPermissionPolicy::WorkspaceAutoEdit,
                        rejects_asks,
                    ),
                    AutonomyLevel::Full => Self::from_parts(
                        ToolProfile::WriteWorker,
                        TurnPermissionPolicy::FullBypass,
                        false,
                    ),
                }
            }
        };
        if perm.policy == TurnPermissionPolicy::Supervised
            && let Some(policy_input) = input
        {
            perm.allows_mutating_external_mcp = !rejects_asks
                && policy_input.grant == ElevationGrant::Owner
                && autonomy == policy_input.requested;
        }
        perm
    }

    /// Narrows a bot turn permission according to `effective_policy` autonomy and ask outputs.
    pub fn clamp_bot_turn_with_policy(
        self,
        autonomy: af_protocol::policy::AutonomyLevel,
        ask: af_protocol::policy::ApprovalAskPolicy,
    ) -> Self {
        use af_protocol::policy::{ApprovalAskPolicy, AutonomyLevel};
        let rejects_asks = self.unattended_non_full || ask == ApprovalAskPolicy::Reject;
        if self.policy == TurnPermissionPolicy::BotWorkspaceWrite
            && autonomy < AutonomyLevel::WorkspaceAuto
        {
            Self {
                policy: TurnPermissionPolicy::ReadOnly,
                profile: ToolProfile::ReadOnlyExplorer,
                unattended_non_full: rejects_asks,
                pm_work_task: false,
                resumed_team: false,
                allows_mutating_external_mcp: false,
                request_web_url: self.request_web_url,
            }
        } else {
            Self {
                unattended_non_full: rejects_asks,
                pm_work_task: false,
                resumed_team: false,
                ..self
            }
        }
    }

    /// Resolves read-only permission for bot and room passes, clamping `WriteWorker` to `NoTools`.
    pub fn for_bot(profile: ToolProfile) -> Self {
        let clamped_profile = match profile {
            ToolProfile::ReadOnlyExplorer => ToolProfile::ReadOnlyExplorer,
            ToolProfile::NoTools | ToolProfile::WriteWorker => ToolProfile::NoTools,
        };
        Self {
            policy: TurnPermissionPolicy::ReadOnly,
            profile: clamped_profile,
            unattended_non_full: false,
            pm_work_task: false,
            resumed_team: false,
            allows_mutating_external_mcp: false,
            request_web_url: None,
        }
    }

    fn for_bot_turn(
        profile: ToolProfile,
        write_mode: BotWriteMode,
        context: BotTurnContext,
    ) -> Self {
        match context {
            BotTurnContext::Routine
            | BotTurnContext::DeepDrillPass1
            | BotTurnContext::DeepDrillPass2
            | BotTurnContext::Subagent => Self::for_bot(profile),
            BotTurnContext::Direct => match write_mode {
                BotWriteMode::WorkspaceWrite => Self {
                    policy: TurnPermissionPolicy::BotWorkspaceWrite,
                    profile: ToolProfile::WriteWorker,
                    unattended_non_full: false,
                    pm_work_task: false,
                    resumed_team: false,
                    allows_mutating_external_mcp: true,
                    request_web_url: None,
                },
                BotWriteMode::ReadOnly => Self::for_bot(profile),
            },
            BotTurnContext::Session {
                session_permission,
                plan_mode,
            } => {
                let session_writable = !plan_mode
                    && session_permission.profile() == ToolProfile::WriteWorker
                    && !matches!(
                        session_permission.policy(),
                        TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::UnattendedReject
                    );
                if write_mode == BotWriteMode::WorkspaceWrite && session_writable {
                    Self {
                        policy: TurnPermissionPolicy::BotWorkspaceWrite,
                        profile: ToolProfile::WriteWorker,
                        unattended_non_full: false,
                        pm_work_task: false,
                        resumed_team: false,
                        allows_mutating_external_mcp: true,
                        request_web_url: None,
                    }
                } else {
                    Self::for_bot(profile)
                }
            }
            BotTurnContext::Room {
                targeted_single,
                is_deep_drill,
            } => {
                if targeted_single && !is_deep_drill && write_mode == BotWriteMode::WorkspaceWrite {
                    Self {
                        policy: TurnPermissionPolicy::BotWorkspaceWrite,
                        profile: ToolProfile::WriteWorker,
                        unattended_non_full: false,
                        pm_work_task: false,
                        resumed_team: false,
                        allows_mutating_external_mcp: true,
                        request_web_url: None,
                    }
                } else {
                    Self::for_bot(profile)
                }
            }
        }
    }

    pub const fn is_workspace_writable(self) -> bool {
        matches!(self.profile, ToolProfile::WriteWorker)
            && matches!(
                self.policy,
                TurnPermissionPolicy::BotWorkspaceWrite
                    | TurnPermissionPolicy::Supervised
                    | TurnPermissionPolicy::WorkspaceAutoEdit
                    | TurnPermissionPolicy::FullBypass
            )
    }

    /// Constructs a validated permission state from explicit profile, requested policy, and unattended flag.
    pub fn from_parts(
        tool_profile: ToolProfile,
        requested_policy: TurnPermissionPolicy,
        unattended_non_full: bool,
    ) -> Self {
        let policy = effective_permission_policy(tool_profile, requested_policy);
        let profile = effective_tool_profile_for_policy(tool_profile, policy);
        let allows_mutating_external_mcp = matches!(
            policy,
            TurnPermissionPolicy::WorkspaceAutoEdit
                | TurnPermissionPolicy::FullBypass
                | TurnPermissionPolicy::BotWorkspaceWrite
        ) || (policy == TurnPermissionPolicy::Supervised
            && !unattended_non_full);
        Self {
            policy,
            profile,
            unattended_non_full,
            pm_work_task: false,
            resumed_team: false,
            allows_mutating_external_mcp,
            request_web_url: None,
        }
    }

    pub const fn has_team_control(self) -> bool {
        self.pm_work_task || self.resumed_team
    }

    pub const fn with_resumed_team(self, resumed_team: bool) -> Self {
        Self {
            resumed_team,
            ..self
        }
    }

    pub const fn with_pm_work_task(self, pm_work_task: bool) -> Self {
        Self {
            pm_work_task,
            ..self
        }
    }

    pub const fn with_request_web_url(self, request_prompt_has_web_url: bool) -> Self {
        Self {
            request_web_url: Some(request_prompt_has_web_url),
            ..self
        }
    }

    pub fn grants_web_url(self, prompt: &str) -> bool {
        self.request_web_url
            .unwrap_or_else(|| crate::chat_attachments::prompt_contains_http_url(prompt))
    }

    /// Returns `true` when read-only web search and fetch are permitted without enabling writes or shell access.
    pub const fn allows_read_only_web_search(self) -> bool {
        !matches!(self.profile, ToolProfile::NoTools)
            && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
            && (matches!(self.profile, ToolProfile::ReadOnlyExplorer)
                || matches!(
                    self.policy,
                    TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::BotWorkspaceWrite
                ))
    }

    pub const fn policy(self) -> TurnPermissionPolicy {
        self.policy
    }

    pub const fn profile(self) -> ToolProfile {
        self.profile
    }

    pub const fn rejects_interactive_prompts(self) -> bool {
        self.unattended_non_full
    }

    /// Returns `true` when this permission allows attaching the session-scoped work-items MCP ledger.
    pub const fn allows_session_work_items_mcp(self) -> bool {
        !matches!(self.profile, ToolProfile::NoTools)
            && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
            && !self.unattended_non_full
    }

    pub const fn allows_lsp_bridge(self, isolation: IsolationScope) -> bool {
        match isolation {
            IsolationScope::AfWorker | IsolationScope::Bot => false,
            IsolationScope::Session => {
                !matches!(self.profile, ToolProfile::NoTools)
                    && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
                    && !self.unattended_non_full
            }
        }
    }

    pub const fn allows_inline_report_mcp(self, isolation: IsolationScope) -> bool {
        match isolation {
            IsolationScope::AfWorker | IsolationScope::Bot => false,
            IsolationScope::Session => {
                !matches!(self.profile, ToolProfile::NoTools)
                    && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
                    && !self.unattended_non_full
            }
        }
    }

    pub const fn allows_fallback_todo_mcp(self, isolation: IsolationScope) -> bool {
        match isolation {
            IsolationScope::AfWorker | IsolationScope::Bot => false,
            IsolationScope::Session => {
                matches!(self.profile, ToolProfile::WriteWorker)
                    && !matches!(
                        self.policy,
                        TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::ReadOnly
                    )
                    && !self.unattended_non_full
            }
        }
    }

    pub const fn allows_secret_request_mcp(self, isolation: IsolationScope) -> bool {
        match isolation {
            IsolationScope::AfWorker | IsolationScope::Bot => false,
            IsolationScope::Session => {
                !matches!(self.profile, ToolProfile::NoTools)
                    && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
                    && !self.unattended_non_full
            }
        }
    }

    /// Returns `true` when this permission and isolation scope allow attaching read-only `af skill mcp`.
    pub const fn allows_skill_mcp(self, isolation: IsolationScope) -> bool {
        match isolation {
            IsolationScope::AfWorker => false,
            IsolationScope::Session => {
                !matches!(self.profile, ToolProfile::NoTools)
                    && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
                    && (!self.unattended_non_full || self.pm_work_task)
            }
            IsolationScope::Bot => {
                !matches!(self.profile, ToolProfile::NoTools)
                    && !matches!(self.policy, TurnPermissionPolicy::UnattendedReject)
            }
        }
    }

    /// Returns `true` when this permission and isolation scope allow attaching enabled, tested external `mcp_installs`.
    pub const fn allows_external_mcp_installs(self, isolation: IsolationScope) -> bool {
        match isolation {
            IsolationScope::AfWorker => false,
            IsolationScope::Session | IsolationScope::Bot => {
                !matches!(self.profile, ToolProfile::NoTools)
                    && !matches!(
                        self.policy,
                        TurnPermissionPolicy::UnattendedReject | TurnPermissionPolicy::ReadOnly
                    )
                    && (!self.unattended_non_full
                        || matches!(
                            self.policy,
                            TurnPermissionPolicy::WorkspaceAutoEdit
                                | TurnPermissionPolicy::FullBypass
                                | TurnPermissionPolicy::BotWorkspaceWrite
                        ))
            }
        }
    }

    pub const fn allows_mutating_external_mcp(self) -> bool {
        self.allows_mutating_external_mcp
    }

    pub const fn allows_mutating_external_mcp_for_provider(
        self,
        provider: SupportedProvider,
    ) -> bool {
        if !self.allows_mutating_external_mcp {
            return false;
        }
        !(provider
            .descriptor()
            .capabilities
            .forbids_supervised_mutating_mcp
            && matches!(self.policy, TurnPermissionPolicy::Supervised))
    }

    pub fn allows_external_mcp_server(
        self,
        provider: SupportedProvider,
        isolation: IsolationScope,
        risk_tier: &str,
    ) -> bool {
        if !self.allows_external_mcp_installs(isolation) {
            return false;
        }
        if risk_tier.trim().eq_ignore_ascii_case("read_only") {
            return true;
        }
        self.allows_mutating_external_mcp_for_provider(provider)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectiveInstructions {
    rendered: Option<String>,
    prior_units: Vec<af_desk_db::memory_scope::PriorInstructionUnit>,
}

impl EffectiveInstructions {
    pub fn load(data_dir: &Path, project_dir: Option<&Path>) -> Self {
        Self::load_for_project(data_dir, project_dir, false)
    }

    pub fn load_for_project(
        data_dir: &Path,
        project_dir: Option<&Path>,
        no_comment_policy: bool,
    ) -> Self {
        let loaded = crate::agent_instructions::load_effective_instructions_structured_with_options(
            data_dir,
            project_dir,
            None,
            no_comment_policy,
            false,
        );
        Self {
            rendered: loaded.rendered,
            prior_units: loaded.prior_units,
        }
    }

    pub fn load_for_bot(
        data_dir: &Path,
        project_dir: Option<&Path>,
        outside_checkout: bool,
        include_response_style: bool,
    ) -> Self {
        Self::load_for_bot_project(
            data_dir,
            project_dir,
            None,
            &RepoInstructionFiles::outside_checkout(outside_checkout),
            include_response_style,
        )
    }

    pub fn load_for_bot_project(
        data_dir: &Path,
        project_dir: Option<&Path>,
        project_id: Option<&str>,
        repo_instruction_files: &RepoInstructionFiles,
        include_response_style: bool,
    ) -> Self {
        let loaded = crate::agent_instructions::load_effective_instructions_structured_for_bot(
            data_dir,
            project_dir,
            project_id,
            repo_instruction_files,
            include_response_style,
        );
        Self {
            rendered: loaded.rendered,
            prior_units: loaded.prior_units,
        }
    }

    pub fn load_for_session(
        data_dir: &Path,
        project_dir: Option<&Path>,
        no_comment_policy: bool,
        repo_instruction_files: &RepoInstructionFiles,
        role: &str,
        project_id: Option<&str>,
    ) -> Self {
        let loaded = crate::agent_instructions::load_effective_instructions_structured_for_session(
            data_dir,
            project_dir,
            no_comment_policy,
            repo_instruction_files,
            role,
            project_id,
        );
        Self {
            rendered: loaded.rendered,
            prior_units: loaded.prior_units,
        }
    }

    pub fn empty_for_compat() -> Self {
        Self {
            rendered: None,
            prior_units: Vec::new(),
        }
    }

    pub fn as_deref(&self) -> Option<&str> {
        self.rendered.as_deref()
    }

    pub fn prior_units(&self) -> &[af_desk_db::memory_scope::PriorInstructionUnit] {
        &self.prior_units
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TurnInstructions {
    role_and_shared: Option<String>,
}

impl TurnInstructions {
    pub fn compose(role_prompt: Option<String>, shared: EffectiveInstructions) -> Self {
        let role = role_prompt.filter(|s| !s.trim().is_empty());
        let inst = shared.rendered.filter(|s| !s.trim().is_empty());
        let combined = match (role, inst) {
            (Some(r), Some(i)) => Some(format!("{r}\n\n{i}")),
            (Some(r), None) => Some(r),
            (None, Some(i)) => Some(i),
            (None, None) => None,
        };
        Self {
            role_and_shared: combined,
        }
    }

    /// Combines a bot identity/boundary prompt with loaded shared instructions.
    pub fn with_bot_identity(identity: String, shared: EffectiveInstructions) -> Self {
        Self::compose(Some(identity), shared)
    }

    /// Appends an additional prompt section (such as a bot subagent roster) while preserving loaded instructions.
    pub fn with_section(&self, section: &str) -> Self {
        let extra = section.trim();
        if extra.is_empty() {
            return self.clone();
        }
        let combined = match self.as_deref() {
            Some(base) => format!("{base}\n\n{extra}"),
            None => extra.to_string(),
        };
        Self {
            role_and_shared: Some(combined),
        }
    }

    /// Returns an empty `TurnInstructions` with no role or shared instructions.
    pub fn empty() -> Self {
        Self {
            role_and_shared: None,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn for_test(role_prompt: Option<&str>) -> Self {
        Self::compose(
            role_prompt.map(ToOwned::to_owned),
            EffectiveInstructions::empty_for_compat(),
        )
    }

    pub fn as_deref(&self) -> Option<&str> {
        self.role_and_shared
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
    }
}

/// Resolved environment additions and removals for a provider account.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AccountRuntimeEnv {
    pub env: BTreeMap<String, String>,
    pub env_remove: Vec<String>,
}

/// Per-turn read-only loopback MCP server attachment (`afdesk_ro`) for bot turns.
#[derive(Clone, PartialEq, Eq)]
pub struct ReadOnlyMcpAttachment {
    pub url: String,
    pub token: String,
    pub server_name: String,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
    pub pm_swarm: Option<PmSwarmMcpAttachment>,
}

/// Per-turn loopback MCP attachment (`afdesk_pm`) carried next to `afdesk_ro` for PM role turns.
#[derive(Clone, PartialEq, Eq)]
pub struct PmSwarmMcpAttachment {
    pub url: String,
    pub token: String,
    pub server_name: String,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
}

impl std::fmt::Debug for PmSwarmMcpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PmSwarmMcpAttachment")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("server_name", &self.server_name)
            .field("allowed_tool_names", &self.allowed_tool_names)
            .field("mcp_config_path", &self.mcp_config_path)
            .finish()
    }
}

impl std::fmt::Debug for ReadOnlyMcpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadOnlyMcpAttachment")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("server_name", &self.server_name)
            .field("allowed_tool_names", &self.allowed_tool_names)
            .field("mcp_config_path", &self.mcp_config_path)
            .field("pm_swarm", &self.pm_swarm)
            .finish()
    }
}

fn http_acp_server_entry(server_name: &str, url: &str, token: &str) -> Value {
    json!({
        "type": "http",
        "name": server_name,
        "url": url,
        "headers": [
            { "name": "Authorization", "value": format!("Bearer {}", token) }
        ],
    })
}

impl PmSwarmMcpAttachment {
    pub fn acp_server_entry(&self) -> Value {
        http_acp_server_entry(&self.server_name, &self.url, &self.token)
    }
}

impl ReadOnlyMcpAttachment {
    /// Returns the ACP `mcpServers` entry object for AGY sessions.
    pub fn acp_server_entry(&self) -> Value {
        http_acp_server_entry(&self.server_name, &self.url, &self.token)
    }
}

/// Per-turn session-scoped loopback MCP attachment exposing only `desk_session_work_items_*`.
#[derive(Clone, PartialEq, Eq)]
pub struct SessionWorkItemsMcpAttachment {
    pub url: String,
    pub token: String,
    pub server_name: String,
    pub token_env_var: String,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
}

impl std::fmt::Debug for SessionWorkItemsMcpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SessionWorkItemsMcpAttachment")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("server_name", &self.server_name)
            .field("token_env_var", &self.token_env_var)
            .field("allowed_tool_names", &self.allowed_tool_names)
            .field("mcp_config_path", &self.mcp_config_path)
            .finish()
    }
}

impl SessionWorkItemsMcpAttachment {
    pub fn is_report_only(&self) -> bool {
        self.allowed_tool_names == [crate::harness_issue_tool::REPORT_HARNESS_ISSUE]
            && !crate::mcp_schema_compat::is_class_b_off()
    }

    pub fn allowed_when_read_only(&self) -> bool {
        self.is_report_only()
            || self
                .allowed_tool_names
                .iter()
                .any(|name| name == crate::harness_issue_tool::SUBMIT_RESULT)
    }

    /// Returns the ACP `mcpServers` HTTP entry object for AGY sessions.
    pub fn acp_server_entry(&self) -> Value {
        json!({
            "type": "http",
            "name": self.server_name,
            "url": self.url,
            "headers": [
                { "name": "Authorization", "value": format!("Bearer {}", self.token) }
            ],
        })
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct FallbackTodoMcpAttachment {
    pub url: String,
    pub token: String,
    pub server_name: String,
    pub token_env_var: String,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
}

impl std::fmt::Debug for FallbackTodoMcpAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FallbackTodoMcpAttachment")
            .field("url", &self.url)
            .field("token", &"[REDACTED]")
            .field("server_name", &self.server_name)
            .field("token_env_var", &self.token_env_var)
            .field("allowed_tool_names", &self.allowed_tool_names)
            .field("mcp_config_path", &self.mcp_config_path)
            .finish()
    }
}

impl FallbackTodoMcpAttachment {
    pub fn acp_server_entry(&self) -> Value {
        http_acp_server_entry(&self.server_name, &self.url, &self.token)
    }
}

/// Per-turn read-only stdio MCP attachment spawning `af skill mcp --pin-manifest <path>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillMcpAttachment {
    pub server_name: String,
    pub command: PathBuf,
    pub args: Vec<String>,
    pub allowed_tool_names: Vec<String>,
    pub mcp_config_path: Option<PathBuf>,
}

impl SkillMcpAttachment {
    /// Returns the ACP `mcpServers` stdio entry object for AGY sessions.
    pub fn acp_server_entry(&self) -> Value {
        json!({
            "name": self.server_name,
            "command": self.command.display().to_string(),
            "args": self.args,
            "env": [],
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpSseSupport {
    Native,
    ServerRelay,
    Unsupported,
}

impl McpSseSupport {
    pub const fn is_native(self) -> bool {
        matches!(self, Self::Native)
    }

    pub const fn attaches_installs(self, class_b_off: bool) -> bool {
        match self {
            Self::Native => true,
            Self::ServerRelay => !class_b_off,
            Self::Unsupported => false,
        }
    }
}

/// HTTP transport flavor for an allowlisted external MCP marketplace install.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExternalMcpHttpKind {
    StreamableHttp,
    Sse,
}

/// Transport configuration and redacted secret metadata for one allowlisted external MCP server.
#[derive(Clone, PartialEq, Eq)]
pub enum ExternalMcpTransport {
    Stdio {
        command: String,
        args: Vec<String>,
        env: BTreeMap<String, String>,
        secret_env_keys: Vec<String>,
        cwd: Option<String>,
    },
    Http {
        transport_kind: ExternalMcpHttpKind,
        url: String,
        headers: BTreeMap<String, String>,
        secret_header_keys: Vec<String>,
    },
}

const MCP_TRANSPORT_HEADERS: [HeaderName; 15] = [
    http::header::HOST,
    http::header::CONTENT_LENGTH,
    http::header::TRANSFER_ENCODING,
    http::header::CONTENT_TYPE,
    http::header::ACCEPT,
    http::header::CONNECTION,
    http::header::UPGRADE,
    http::header::TE,
    http::header::TRAILER,
    http::header::EXPECT,
    HeaderName::from_static("keep-alive"),
    HeaderName::from_static("proxy-connection"),
    HeaderName::from_static("last-event-id"),
    HeaderName::from_static("mcp-session-id"),
    HeaderName::from_static("mcp-protocol-version"),
];

pub fn check_mcp_user_header_names<'a>(
    names: impl IntoIterator<Item = &'a String>,
) -> Result<(), String> {
    let mut seen = HashSet::new();
    for name in names {
        let header = HeaderName::from_bytes(name.as_bytes())
            .map_err(|_| "Invalid HTTP header name".to_string())?;
        if MCP_TRANSPORT_HEADERS.contains(&header) {
            return Err(format!(
                "HTTP header '{header}' is reserved for the MCP transport"
            ));
        }
        if let Some(repeated) = seen.replace(header) {
            return Err(format!("HTTP header '{repeated}' is set more than once"));
        }
    }
    Ok(())
}

fn redacted_kv_debug_map<'a>(
    entries: &'a BTreeMap<String, String>,
    secret_keys: &[String],
    redact_auth_header: bool,
) -> BTreeMap<&'a str, &'static str> {
    entries
        .keys()
        .map(|k| {
            let is_secret = secret_keys.iter().any(|sk| sk == k)
                || af_redact::is_sensitive_key(k)
                || (redact_auth_header && k.eq_ignore_ascii_case("authorization"));
            (k.as_str(), if is_secret { "[REDACTED]" } else { "[VALUE]" })
        })
        .collect()
}

impl std::fmt::Debug for ExternalMcpTransport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Stdio {
                command,
                args,
                env,
                secret_env_keys,
                cwd,
            } => f
                .debug_struct("Stdio")
                .field("command", command)
                .field("args", args)
                .field("env", &redacted_kv_debug_map(env, secret_env_keys, false))
                .field("cwd", cwd)
                .finish(),
            Self::Http {
                transport_kind,
                url,
                headers,
                secret_header_keys,
            } => f
                .debug_struct("Http")
                .field("transport_kind", transport_kind)
                .field("url", url)
                .field(
                    "headers",
                    &redacted_kv_debug_map(headers, secret_header_keys, true),
                )
                .finish(),
        }
    }
}

/// One allowlisted external MCP install attached to a provider turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMcpServer {
    pub install_id: String,
    pub server_name: String,
    pub display_name: String,
    pub risk_tier: String,
    pub discovered_tool_names: Vec<String>,
    pub transport: ExternalMcpTransport,
}

impl ExternalMcpServer {
    /// Returns `true` when this server is marked `read_only`.
    pub fn is_read_only(&self) -> bool {
        self.risk_tier == "read_only"
    }

    /// Returns the Claude `--mcp-config` server JSON entry.
    pub fn claude_config_entry(&self) -> Value {
        match &self.transport {
            ExternalMcpTransport::Stdio {
                command, args, env, ..
            } => {
                let mut obj = serde_json::Map::new();
                obj.insert("type".to_string(), Value::String("stdio".to_string()));
                obj.insert("command".to_string(), Value::String(command.clone()));
                obj.insert("args".to_string(), json!(args));
                if !env.is_empty() {
                    obj.insert("env".to_string(), json!(env));
                }
                Value::Object(obj)
            }
            ExternalMcpTransport::Http {
                transport_kind,
                url,
                headers,
                ..
            } => {
                let kind = match transport_kind {
                    ExternalMcpHttpKind::StreamableHttp => "http",
                    ExternalMcpHttpKind::Sse => "sse",
                };
                let mut obj = serde_json::Map::new();
                obj.insert("type".to_string(), Value::String(kind.to_string()));
                obj.insert("url".to_string(), Value::String(url.clone()));
                if !headers.is_empty() {
                    obj.insert("headers".to_string(), json!(headers));
                }
                Value::Object(obj)
            }
        }
    }

    /// Returns the ACP `mcpServers` entry JSON object when supported by agent capabilities.
    pub fn acp_server_entry(&self, http_supported: bool, sse_supported: bool) -> Option<Value> {
        match &self.transport {
            ExternalMcpTransport::Stdio {
                command, args, env, ..
            } => {
                let env_list: Vec<Value> = env
                    .iter()
                    .map(|(k, v)| json!({ "name": k, "value": v }))
                    .collect();
                Some(json!({
                    "name": self.server_name,
                    "command": command,
                    "args": args,
                    "env": env_list,
                }))
            }
            ExternalMcpTransport::Http {
                transport_kind,
                url,
                headers,
                ..
            } => {
                let (supported, kind) = match transport_kind {
                    ExternalMcpHttpKind::StreamableHttp => (http_supported, "http"),
                    ExternalMcpHttpKind::Sse => (sse_supported, "sse"),
                };
                if !supported {
                    return None;
                }
                let header_list: Vec<Value> = headers
                    .iter()
                    .map(|(k, v)| json!({ "name": k, "value": v }))
                    .collect();
                Some(json!({
                    "type": kind,
                    "name": self.server_name,
                    "url": url,
                    "headers": header_list,
                }))
            }
        }
    }

    /// Returns attribution metadata used by Class B AGY `INVALID_ARGUMENT` reporting.
    pub fn attribution_hint(&self) -> crate::mcp_schema_compat::ExternalMcpAttributionHint {
        crate::mcp_schema_compat::ExternalMcpAttributionHint {
            server_name: self.server_name.clone(),
            install_id: self.install_id.clone(),
            display_name: self.display_name.clone(),
            discovered_tool_names: self.discovered_tool_names.clone(),
        }
    }
}

/// Per-turn allowlisted external MCP marketplace servers loaded from `mcp_installs`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMcpAttachment {
    pub servers: Vec<ExternalMcpServer>,
    pub mcp_config_path: Option<PathBuf>,
}

impl ExternalMcpAttachment {
    /// Returns ACP `(server_name, entry)` pairs permitted by agent `mcpCapabilities`.
    pub fn acp_server_entries(
        &self,
        http_supported: bool,
        sse_supported: bool,
    ) -> Vec<(String, Value)> {
        self.servers
            .iter()
            .filter_map(|srv| {
                srv.acp_server_entry(http_supported, sse_supported)
                    .map(|entry| (srv.server_name.clone(), entry))
            })
            .collect()
    }

    /// Returns Claude `--allowedTools` entries only for `read_only` external servers under `BotWorkspaceWrite`.
    pub fn claude_bot_allowed_tools(&self) -> Vec<String> {
        let mut out = Vec::new();
        for srv in &self.servers {
            if !srv.is_read_only() {
                continue;
            }
            if srv.discovered_tool_names.is_empty() {
                out.push(format!("mcp__{}", srv.server_name));
            } else {
                out.extend(claude::claude_mcp_allowed_tools(
                    &srv.server_name,
                    &srv.discovered_tool_names,
                ));
            }
        }
        out
    }

    /// Returns true when `(server_name, tool_name)` belongs to an attached `read_only` external server.
    pub fn matches_readonly_tool(&self, server_name: &str, tool_name: &str) -> bool {
        self.servers.iter().any(|srv| {
            srv.is_read_only()
                && srv.server_name == server_name
                && (srv.discovered_tool_names.is_empty()
                    || srv.discovered_tool_names.iter().any(|t| t == tool_name))
        })
    }

    /// Returns attribution hints for every attached external server.
    pub fn attribution_hints(&self) -> Vec<crate::mcp_schema_compat::ExternalMcpAttributionHint> {
        self.servers
            .iter()
            .map(ExternalMcpServer::attribution_hint)
            .collect()
    }
}

/// Normalized turn launch request accepted by `TurnLauncher`.
pub struct TurnRequest<'a> {
    pub prompt: &'a str,
    pub resume_token: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub service_tier: Option<&'a str>,
    pub instructions: &'a TurnInstructions,
    pub handoff_context: Option<&'a str>,
    pub permission: ResolvedPermission,
    pub isolation: IsolationScope,
    pub account_env: &'a AccountRuntimeEnv,
    pub routing: Option<RoutingToolset>,
    pub readonly_mcp: Option<ReadOnlyMcpAttachment>,
    pub session_work_items_mcp: Option<SessionWorkItemsMcpAttachment>,
    pub lsp_bridge_mcp: Option<crate::lsp_manager::bridge::LspBridgeMcpAttachment>,
    pub inline_report_mcp: Option<crate::inline_report_mcp::InlineReportMcpAttachment>,
    pub fallback_todo_mcp: Option<FallbackTodoMcpAttachment>,
    pub secret_request_mcp: Option<SessionWorkItemsMcpAttachment>,
    pub skill_mcp: Option<SkillMcpAttachment>,
    pub external_mcp: Option<ExternalMcpAttachment>,
    pub attachments: &'a [SavedChatAttachment],
    pub extra_readable_dirs: &'a [PathBuf],
    pub cwd: Option<&'a Path>,
}

impl TurnRequest<'_> {
    fn allowed_extra_readable_dirs(&self) -> &[PathBuf] {
        match self.permission.profile() {
            ToolProfile::NoTools => &[],
            ToolProfile::ReadOnlyExplorer | ToolProfile::WriteWorker => self.extra_readable_dirs,
        }
    }
}

/// Concrete arguments and environment overrides for spawning a provider child process.
#[derive(Clone, PartialEq, Eq)]
pub struct ProcessSpec {
    pub input: Option<String>,
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub env_remove: Vec<String>,
    pub login_guard: login_dirs::LoginDirGuard,
    pub settings_at: Option<usize>,
    pub write_boundary: login_dirs::WriteBoundary,
}

fn is_redacted_process_env_key(key: &str) -> bool {
    if af_redact::is_sensitive_key(key) {
        return true;
    }
    let upper = key.to_ascii_uppercase();
    upper.starts_with("AFDESK_EXT_MCP_")
        || upper.starts_with("AF_MCP_SECRET_")
        || upper.contains("AUTHORIZATION")
        || upper.contains("TOKEN")
        || upper.contains("SECRET")
        || upper.contains("PASSWORD")
        || upper.contains("CREDENTIAL")
        || upper.contains("API_KEY")
        || upper.contains("APIKEY")
}

fn sensitive_process_arg_option(arg: &str) -> bool {
    matches!(
        arg,
        "--append-system-prompt"
            | "--system-prompt"
            | "--resume"
            | "--token"
            | "--password"
            | "--api-key"
            | "--secret"
            | "-H"
            | "--header"
    )
}

fn redact_process_args(args: &[String]) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len());
    let mut redact_next = false;
    for arg in args {
        if redact_next {
            out.push("[REDACTED]".to_string());
            redact_next = false;
            continue;
        }
        if sensitive_process_arg_option(arg) {
            out.push(arg.clone());
            redact_next = true;
            continue;
        }
        if let Some((opt, _)) = arg.split_once('=')
            && sensitive_process_arg_option(opt)
        {
            out.push(format!("{opt}=[REDACTED]"));
            continue;
        }
        out.push(af_redact::redact_sensitive_text(arg));
    }
    out
}

impl std::fmt::Debug for ProcessSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let redacted_env: BTreeMap<&str, std::borrow::Cow<'_, str>> = self
            .env
            .iter()
            .map(|(k, v)| {
                let display = if is_redacted_process_env_key(k) {
                    std::borrow::Cow::Borrowed("[REDACTED]")
                } else {
                    std::borrow::Cow::Owned(af_redact::redact_sensitive_text(v))
                };
                (k.as_str(), display)
            })
            .collect();
        let redacted_args = redact_process_args(&self.args);
        f.debug_struct("ProcessSpec")
            .field("input", &self.input.as_ref().map(|_| "[REDACTED]"))
            .field("args", &redacted_args)
            .field("env", &redacted_env)
            .field("env_remove", &self.env_remove)
            .field("login_guard", &self.login_guard)
            .field("settings_at", &self.settings_at)
            .field("write_boundary", &self.write_boundary)
            .finish()
    }
}

/// Output stream dialect parsed by `drivers::run_one_shot`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamDialect {
    ClaudeStreamJson,
    CodexJsonl,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StdioControlSpec {
    pub app_server: Option<codex::AppServerPlan>,
    pub initial_user_message: String,
}

/// Transport produced by `TurnLauncher` and executed by `drivers::run_turn`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TurnTransport {
    OneShotCli {
        spawn: ProcessSpec,
        dialect: StreamDialect,
        startup_timeout: StartupTimeout,
        interactive_control: Option<StdioControlSpec>,
    },
    AcpSession {
        spawn: ProcessSpec,
        plan: Box<AcpTurnPlan>,
    },
}

impl TurnTransport {
    pub fn has_subagent_control(&self) -> bool {
        match self {
            Self::OneShotCli {
                interactive_control,
                dialect,
                ..
            } => interactive_control.is_some() && *dialect == StreamDialect::ClaudeStreamJson,
            Self::AcpSession { plan, .. } => plan.dialect.has_subagent_control(),
        }
    }

    pub fn account_runtime_env(&self) -> AccountRuntimeEnv {
        let (Self::OneShotCli { spawn, .. } | Self::AcpSession { spawn, .. }) = self;
        AccountRuntimeEnv {
            env: spawn.env.clone(),
            env_remove: spawn.env_remove.clone(),
        }
    }

    /// Returns `true` when this turn runs over a persistent ACP stdio connection.
    #[cfg(any(test, feature = "test-support"))]
    pub const fn is_acp(&self) -> bool {
        match self {
            Self::OneShotCli { .. } => false,
            Self::AcpSession { .. } => true,
        }
    }

    /// Attaches invocation trace environment variables to the spawned process specification.
    pub fn with_trace(mut self, trace: &crate::cli_output::InvocationTrace) -> Self {
        let env = match &mut self {
            Self::OneShotCli { spawn, .. } => &mut spawn.env,
            Self::AcpSession { spawn, .. } => &mut spawn.env,
        };
        env.insert(
            "AFDESK_INVOCATION_ID".to_string(),
            trace.invocation_id.clone(),
        );
        if let Some(parent_id) = trace.parent_invocation_id.as_deref() {
            env.insert(
                "AFDESK_PARENT_INVOCATION_ID".to_string(),
                parent_id.to_string(),
            );
        }
        self
    }

    pub fn with_runtime_launch(mut self, launch: &runtime_settings::ResolvedRuntimeLaunch) -> Self {
        let spawn = match &mut self {
            Self::OneShotCli { spawn, .. } => {
                if launch.args_supported && !launch.args.is_empty() {
                    runtime_settings::insert_runtime_args(&mut spawn.args, &launch.args);
                }
                spawn
            }
            Self::AcpSession { spawn, .. } => {
                if launch.args_supported {
                    spawn.args.splice(0..0, launch.args.iter().cloned());
                }
                spawn
            }
        };
        if launch.config_dir_supported
            && !launch.profile_dir_env.is_empty()
            && !spawn.env.contains_key(launch.profile_dir_env)
            && let Some(ref config_dir) = launch.config_dir
        {
            spawn.env.insert(
                launch.profile_dir_env.to_string(),
                config_dir.display().to_string(),
            );
        }
        for (key, value) in &launch.env {
            spawn
                .env
                .entry(key.clone())
                .or_insert_with(|| value.clone());
        }
        self
    }

    /// Extracts the underlying `ProcessSpec` regardless of transport variant.
    #[cfg(any(test, feature = "test-support"))]
    pub const fn spawn_spec(&self) -> &ProcessSpec {
        match self {
            Self::OneShotCli { spawn, .. } => spawn,
            Self::AcpSession { spawn, .. } => spawn,
        }
    }
}

/// Context passed to `ModelDiscoverer::discover`.
pub struct DiscoveryContext<'a> {
    pub bin_path: &'a Path,
    pub child_env: &'a crate::model_discovery::ChildDiscoveryEnv,
    pub extra_env: Option<&'a BTreeMap<String, String>>,
}

impl SupportedProvider {
    /// Returns the canonical provider identifier (`"claude"`, `"codex"`, `"agy"`).
    pub const fn id(self) -> &'static str {
        self.descriptor().id
    }

    pub const fn supports_isolated_bot_resume(self) -> bool {
        self.descriptor().capabilities.supports_isolated_bot_resume
    }

    /// Returns the CLI output dialect, or `None` when turns run over ACP.
    pub const fn stream_dialect(self) -> Option<StreamDialect> {
        match self.descriptor().turn.output {
            TurnOutput::Stream(dialect) => Some(dialect),
            TurnOutput::AcpEvents => None,
        }
    }

    /// Returns `true` when `model` may choose the next action from a screenshot.
    pub fn supports_visual_decision(self, model: &str) -> bool {
        feature_flags::supports_horizontal_visual_decision(self, model)
            || self.supports_boxing_decision(model)
    }

    /// Returns `true` when `model` may submit boxing moves over a routing tool.
    pub fn supports_boxing_decision(self, model: &str) -> bool {
        self.descriptor().capabilities.images
            && self.descriptor().models.boxing_decision.supports(model)
    }

    pub const fn supports_session_continuation(self) -> bool {
        self.descriptor().capabilities.supports_session_continuation
    }

    pub const fn live_todo_stream_support(self) -> StructuredProgressSupport {
        self.descriptor().capabilities.live_todo_stream
    }

    pub const fn live_subagent_stream_support(self) -> StructuredProgressSupport {
        self.descriptor().capabilities.live_subagent_stream
    }

    /// Resolves a provider id or official alias, failing fast for unsupported or legacy identifiers.
    pub fn from_id(raw: &str) -> Result<Self, ProviderError> {
        ProviderId::resolve(raw)
            .map(Self::from_provider_id)
            .ok_or_else(|| ProviderError::Unsupported {
                raw: raw.trim().to_owned(),
            })
    }

    pub fn unrecorded_worker() -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|provider| provider.descriptor().unrecorded_worker)
    }

    /// Finds a provider and its config root specification by root identifier (`"claude"`, `"codex"`).
    pub fn by_config_root(root_id: &str) -> Option<(Self, ConfigRootSpec)> {
        Self::from_id(root_id).ok().and_then(|provider| {
            provider
                .descriptor()
                .config_root
                .map(|spec| (provider, spec))
        })
    }

    pub fn isolation_binding_args(self, isolation: IsolationScope) -> Vec<&'static str> {
        let spec = self.descriptor().isolation_args;
        match isolation {
            IsolationScope::Session => spec.session.to_vec(),
            IsolationScope::Bot => {
                let mut args = spec.session.to_vec();
                args.extend_from_slice(spec.bot_extra);
                args
            }
            IsolationScope::AfWorker => spec.af_worker.to_vec(),
        }
    }
}

pub fn should_retry_bot_session_not_found(
    evidence: &TurnExecutionEvidence,
    error: &ProviderError,
    cancelled: bool,
    estop_active: bool,
    attempt: u8,
) -> bool {
    evidence.resume_requested
        && matches!(error, ProviderError::SessionNotFound { .. })
        && evidence.is_side_effect_free()
        && !cancelled
        && !estop_active
        && attempt == 0
}

#[cfg(any(test, feature = "test-support"))]
pub mod capability_gaps;

#[cfg(any(test, feature = "test-support"))]
#[path = "test_descriptors_tests.rs"]
pub mod test_descriptors;

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[cfg(unix)]
    mod chat_text;
    use super::test_descriptors::LOCAL_DESCRIPTOR;

    #[test]
    fn every_registered_provider_declares_guardable_dirs_and_credential_env_vars() {
        for descriptor in registered_descriptors() {
            assert!(has_guardable_settings_dirs(descriptor), "{}", descriptor.id);
            assert!(has_guardable_login_dirs(descriptor), "{}", descriptor.id);
            let is_local = descriptor.id == LOCAL_DESCRIPTOR.id;
            assert_eq!(
                descriptor.settings_dirs().count() == 0,
                is_local,
                "{}",
                descriptor.id
            );
            assert_eq!(
                descriptor.credential_files().count() == 0,
                is_local,
                "{}",
                descriptor.id
            );
            let env_vars: Vec<&str> = descriptor.credential_env_vars().collect();
            assert_eq!(
                env_vars.contains(&descriptor.account_env.api_key.api_key_var),
                !is_local,
                "{}",
                descriptor.id
            );
            assert!(!env_vars.contains(&""), "{}", descriptor.id);
            for key in descriptor.account_env.isolated_only_subscription_removals {
                assert!(env_vars.contains(key), "{} {key}", descriptor.id);
            }
            if let Some(base_url_var) = descriptor.account_env.api_key.base_url_var {
                assert!(
                    env_vars.contains(&base_url_var),
                    "{} {base_url_var}",
                    descriptor.id
                );
            }
            for key in descriptor.account_env.api_key.clear_vars_without_endpoint {
                assert!(env_vars.contains(key), "{} {key}", descriptor.id);
            }
            for key in descriptor.account_env.api_key.always_clear_vars {
                assert!(env_vars.contains(key), "{} {key}", descriptor.id);
            }
        }
        assert_eq!(
            registered_descriptors().count(),
            SupportedProvider::ALL.len() + 2
        );
        let unguardable = ProviderDescriptor {
            config_root: Some(ConfigRootSpec {
                dir: "plain",
                blocked_files: &[],
                editable_files: &[],
                write_root: ConfigWriteRoot::Home,
            }),
            ..<CodexAdapter as ProviderAdapter>::DESCRIPTOR
        };
        assert!(!has_guardable_settings_dirs(&unguardable));
        for rejected in [
            "",
            ".",
            "..",
            "plain",
            ".config/nested",
            ".config\\nested",
            ".Mixed",
            ".glob*",
            ".wild?",
            ".with space",
            ".tab\tname",
        ] {
            assert!(!is_guardable_settings_dir(rejected), "{rejected}");
        }
        assert!(is_guardable_settings_dir(".synthetic-cli"));
        for rejected in [
            "",
            "synthetic/login",
            "/.synthetic",
            ".synthetic/",
            ".synthetic//login",
            ".synthetic/./login",
            ".synthetic/../login",
            ".synthetic/Login",
            ".Synthetic/login",
            ".synthetic\\login",
            ".synthetic/*",
        ] {
            assert!(!is_guardable_login_dir(rejected), "{rejected}");
        }
        for rejected in [
            "",
            ".",
            "..",
            "../synthetic",
            "a/b",
            "/a",
            "Synthetic",
            "a b",
            "*",
        ] {
            assert!(!is_guardable_data_dir(rejected), "{rejected}");
        }
        assert!(is_guardable_data_dir("synthetic-gated"));
        for accepted in [".synthetic", ".synthetic/login", ".config/synthetic"] {
            assert!(is_guardable_login_dir(accepted), "{accepted}");
        }
    }

    #[test]
    fn every_descriptor_repeats_its_shared_registration() {
        let registered: Vec<SupportedProvider> = ProviderId::ALL
            .iter()
            .copied()
            .map(SupportedProvider::from_provider_id)
            .collect();
        assert_eq!(registered, SupportedProvider::ALL);
        for provider in SupportedProvider::ALL {
            let registration = provider.provider_id().registration();
            let descriptor = provider.descriptor();
            assert_eq!(descriptor.id, registration.id);
            assert_eq!(descriptor.aliases, registration.aliases);
            assert_eq!(descriptor.display_name, registration.display_name);
            assert_eq!(descriptor.limit_scope, registration.limit_scope);
            assert_eq!(descriptor.capabilities.usage_mode, registration.usage_mode);
            assert_eq!(
                descriptor.capabilities.usage_tokens,
                registration.usage_tokens
            );
            assert_eq!(
                descriptor.cli_update.managed_local_cli,
                registration.managed_local_cli
            );
        }
    }

    #[cfg(not(feature = "synthetic-provider"))]
    #[test]
    fn default_server_build_excludes_synthetic_provider() {
        assert!(SupportedProvider::from_id("synthetic").is_err());
        assert!(SupportedProvider::from_id("synthetic-cli").is_err());
        assert!(
            all_provider_dtos(None, &[])
                .iter()
                .all(|dto| dto.id != "synthetic")
        );
    }

    #[test]
    fn response_style_delivery_table_covers_every_provider_resume_and_style_state() {
        use DeliveredResponseStyle::{Absent, Sha256, Unknown};
        use ResponseStyleDelivery::{CarriedByInstructions, Clear, Omit, Repeat, Supersede};
        let states: [(DeliveredResponseStyle<'_>, Option<&str>, bool); 10] = [
            (Unknown, Some("a"), false),
            (Unknown, None, false),
            (Absent, None, false),
            (Absent, None, true),
            (Absent, Some("a"), false),
            (Sha256("a"), Some("a"), false),
            (Sha256("a"), Some("a"), true),
            (Sha256("a"), Some("b"), false),
            (Sha256("a"), Some("b"), true),
            (Sha256("a"), None, false),
        ];
        let resumed_without_compaction_report = [
            Supersede, Clear, Omit, Clear, Supersede, Repeat, Repeat, Supersede, Supersede, Clear,
        ];
        let resumed_with_compaction_report = [
            Supersede, Clear, Omit, Clear, Supersede, Omit, Repeat, Supersede, Supersede, Clear,
        ];
        for provider in SupportedProvider::ALL {
            let policy = provider.descriptor().instructions;
            for (index, (delivered, current_sha256, compacted)) in states.into_iter().enumerate() {
                for has_resume in [false, true] {
                    let got = policy.response_style_delivery(ResponseStyleTurnInput {
                        has_resume,
                        compacted,
                        delivered,
                        current_sha256,
                    });
                    let want = match (provider, has_resume) {
                        (SupportedProvider::Claude | SupportedProvider::Grok, _) | (_, false) => {
                            CarriedByInstructions
                        }
                        (SupportedProvider::Codex, true) => resumed_with_compaction_report[index],
                        (SupportedProvider::Agy, true) => resumed_without_compaction_report[index],
                        #[cfg(feature = "synthetic-provider")]
                        (_, true) => resumed_without_compaction_report[index],
                    };
                    assert_eq!(
                        got, want,
                        "{provider:?} resume={has_resume} state={:?}",
                        states[index]
                    );
                }
            }
        }
        let reporting = InstructionPolicy {
            channel: InstructionChannel::FirstTurnPrompt,
            handoff_on_resume: false,
            reports_compaction: CompactionReporting::Native,
            session_self_read_root_files: &[],
            bot_self_read_root_files: &[],
        };
        for (index, (delivered, current_sha256, compacted)) in states.into_iter().enumerate() {
            let got = reporting.response_style_delivery(ResponseStyleTurnInput {
                has_resume: true,
                compacted,
                delivered,
                current_sha256,
            });
            assert_eq!(
                got, resumed_with_compaction_report[index],
                "state={:?}",
                states[index]
            );
        }
    }

    #[test]
    fn account_capabilities_match_fixture_and_synthetic_adapters_fail_closed() {
        let fixture_raw = include_str!(
            "../../../../../design/fixtures/provider-login/v1/05-capabilities-n-account.json"
        );
        let fixture: Value = serde_json::from_str(fixture_raw).expect("fixture json");
        let profiles = fixture["profiles"].as_array().expect("profiles");
        let expected_keys: std::collections::BTreeSet<&str> = profiles[0]["capabilities"]
            .as_object()
            .expect("caps obj")
            .keys()
            .map(String::as_str)
            .collect();

        for provider in SupportedProvider::ALL {
            let caps = provider.account_capabilities();
            let encoded = serde_json::to_value(caps).expect("encode caps");
            let actual_keys: std::collections::BTreeSet<&str> = encoded
                .as_object()
                .expect("encoded obj")
                .keys()
                .map(String::as_str)
                .collect();
            assert_eq!(actual_keys, expected_keys, "keys for {}", provider.id());
            assert_eq!(
                account_capabilities_for_provider_id(provider.id()),
                caps,
                "lookup for {}",
                provider.id()
            );
            assert_eq!(
                provider.supports_individual_logout(),
                caps.supports_individual_logout(),
                "logout for {}",
                provider.id()
            );
        }

        assert_eq!(
            account_capabilities_for_provider_id("provider-unconfigured"),
            ProviderAccountCapabilities::DEFAULT_DISABLED
        );
        assert_eq!(
            account_capabilities_for_provider_id("ollama"),
            ProviderAccountCapabilities::DEFAULT_DISABLED
        );

        let claude = SupportedProvider::Claude.account_capabilities();
        assert!(claude.supports_multi_account());
        assert!(claude.supports_individual_logout());
        assert!(claude.supports_concurrent_multi_account());
        assert!(claude.per_account_usage_source);
        assert!(claude.latest_version_check);
        assert!(!claude.opt_in_auto_update);

        let codex = SupportedProvider::Codex.account_capabilities();
        assert!(codex.supports_multi_account());
        assert!(codex.supports_individual_logout());
        assert!(codex.supports_concurrent_multi_account());
        assert!(codex.per_account_usage_source);
        assert!(codex.latest_version_check);
        assert!(!codex.opt_in_auto_update);

        let agy = SupportedProvider::Agy.account_capabilities();
        assert!(agy.official_login);
        assert!(!agy.identity_verification);
        assert!(!agy.isolated_multi_profile);
        assert!(!agy.supports_multi_account());
        assert!(!agy.supports_individual_logout());
        assert!(!agy.supports_concurrent_multi_account());
        assert!(!agy.per_account_usage_source);
        assert!(agy.latest_version_check);
        assert!(!agy.opt_in_auto_update);
        assert_eq!(
            agy.official_login,
            crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES.official_login
        );
        assert_eq!(
            agy.identity_verification,
            crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES.identity_verification
        );
        assert_eq!(
            agy.isolated_multi_profile,
            crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES.isolated_multi_profile
        );

        struct FourthDisabledAdapter;
        impl PermissionMapping for FourthDisabledAdapter {
            type Plan = ();
            fn permission_plan(&self, _permission: ResolvedPermission) {}
        }
        impl TurnLauncher for FourthDisabledAdapter {
            fn launch(&self, _request: &TurnRequest<'_>) -> TurnTransport {
                unreachable!("not launched")
            }
        }
        impl SetupProbe for FourthDisabledAdapter {
            async fn probe(&self, _env: &SetupProbeEnv) -> SetupCheck {
                unreachable!("not probed")
            }
        }
        impl ModelDiscoverer for FourthDisabledAdapter {
            async fn discover(
                &self,
                _ctx: &DiscoveryContext<'_>,
            ) -> Result<
                crate::model_discovery::DiscoveryBatch,
                crate::model_discovery::DiscoveryFailure,
            > {
                Ok(crate::model_discovery::DiscoveryBatch::default())
            }
        }
        impl QuotaProbe for FourthDisabledAdapter {
            async fn probe_quota(
                &self,
                _data_dir: &Path,
                _home: &Path,
                _env_path: Option<&str>,
                _account: Option<&Value>,
            ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
                None
            }
        }
        impl ProviderAdapter for FourthDisabledAdapter {
            const ORCHESTRATION_TRANSPORT: OrchestrationTransport =
                OrchestrationTransport::StreamJson;
            const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
                id: "provider-next-disabled",
                aliases: &[],
                binary_name: "next-cli",
                display_name: "Next Disabled",
                setup: SetupSpec {
                    label: "Next Disabled",
                    subtitle: "Synthetic",
                    install: InstallHint {
                        command: "next-cli install",
                        docs_url: None,
                    },
                    login_command: "next-cli login",
                    login_args: &["login"],
                    local_login_interaction: None,
                    remote_login_args: &[],
                    remote_login_interaction: None,
                    login_verification: LoginVerification::DeferredToSession,
                    legacy_account_aliases: &[],
                    oauth_origins: &[],
                    device_verification_origins: &[],
                    sdk_required: false,
                },
                ..<CodexAdapter as ProviderAdapter>::DESCRIPTOR
            };

            fn resolve_model_orchestration(
                &self,
                _query: &ModelOrchestrationQuery<'_>,
            ) -> OrchestrationCapability {
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED
            }

            async fn check_post_update_account_auth(
                &self,
                _input: PostUpdateAuthCheckInput,
            ) -> crate::provider_update_auto::AccountAuthCheckState {
                crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                    reason_code: "account_auth_check_unavailable".to_string(),
                }
            }
        }

        struct FourthMultiAdapter;
        impl PermissionMapping for FourthMultiAdapter {
            type Plan = ();
            fn permission_plan(&self, _permission: ResolvedPermission) {}
        }
        impl TurnLauncher for FourthMultiAdapter {
            fn launch(&self, _request: &TurnRequest<'_>) -> TurnTransport {
                unreachable!("not launched")
            }
        }
        impl SetupProbe for FourthMultiAdapter {
            async fn probe(&self, _env: &SetupProbeEnv) -> SetupCheck {
                unreachable!("not probed")
            }
        }
        impl ModelDiscoverer for FourthMultiAdapter {
            async fn discover(
                &self,
                _ctx: &DiscoveryContext<'_>,
            ) -> Result<
                crate::model_discovery::DiscoveryBatch,
                crate::model_discovery::DiscoveryFailure,
            > {
                Ok(crate::model_discovery::DiscoveryBatch::default())
            }
        }
        impl QuotaProbe for FourthMultiAdapter {
            async fn probe_quota(
                &self,
                _data_dir: &Path,
                _home: &Path,
                _env_path: Option<&str>,
                _account: Option<&Value>,
            ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
                None
            }
        }
        impl ProviderAdapter for FourthMultiAdapter {
            const ORCHESTRATION_TRANSPORT: OrchestrationTransport =
                OrchestrationTransport::StreamJson;
            const ACCOUNT_CAPABILITIES: ProviderAccountCapabilities = ProviderAccountCapabilities {
                official_login: true,
                identity_verification: true,
                isolated_multi_profile: true,
                individual_logout: false,
                concurrent_multi_account: true,
                per_account_usage_source: false,
                latest_version_check: false,
                opt_in_auto_update: false,
            };
            const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
                id: "provider-next",
                aliases: &[],
                binary_name: "next-cli",
                display_name: "Next Multi",
                setup: SetupSpec {
                    label: "Next Multi",
                    subtitle: "Synthetic",
                    install: InstallHint {
                        command: "next-cli install",
                        docs_url: None,
                    },
                    login_command: "next-cli login",
                    login_args: &["login"],
                    local_login_interaction: Some(
                        af_protocol::provider_login::ProviderLoginInteraction::HostBrowser,
                    ),
                    remote_login_args: &[],
                    remote_login_interaction: None,
                    login_verification: LoginVerification::DeferredToSession,
                    legacy_account_aliases: &[],
                    oauth_origins: &[],
                    device_verification_origins: &[],
                    sdk_required: false,
                },
                account_env: AccountEnvSpec {
                    catalog_env_prefixes: &["NEXT_"],
                    profile_dir: ProfileDirEnv::Custom("NEXT_HOME"),
                    isolated_extra_env: &[],
                    subscription_env_removals: &[],
                    isolated_only_subscription_removals: &[],
                    subscription_guard: SubscriptionGuard::Off,
                    api_key: ApiKeyEnv {
                        api_key_var: "",
                        base_url_var: None,
                        clear_vars_without_endpoint: &[],
                        always_clear_vars: &[],
                    },
                },
                ..<CodexAdapter as ProviderAdapter>::DESCRIPTOR
            };

            fn resolve_model_orchestration(
                &self,
                _query: &ModelOrchestrationQuery<'_>,
            ) -> OrchestrationCapability {
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED
            }

            async fn check_post_update_account_auth(
                &self,
                _input: PostUpdateAuthCheckInput,
            ) -> crate::provider_update_auto::AccountAuthCheckState {
                crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                    reason_code: "account_auth_check_unavailable".to_string(),
                }
            }
        }

        let disabled_caps = <FourthDisabledAdapter as ProviderAdapter>::ACCOUNT_CAPABILITIES;
        assert_eq!(disabled_caps, ProviderAccountCapabilities::DEFAULT_DISABLED);
        assert!(!disabled_caps.official_login);
        assert!(!disabled_caps.supports_multi_account());

        let future_profile = profiles
            .iter()
            .find(|p| p["name"] == "future_custom_provider")
            .expect("future_custom_provider fixture");
        let fixture_caps: ProviderAccountCapabilities =
            serde_json::from_value(future_profile["capabilities"].clone()).expect("fixture caps");
        let multi_caps = <FourthMultiAdapter as ProviderAdapter>::ACCOUNT_CAPABILITIES;
        assert_eq!(multi_caps, fixture_caps);
        assert!(multi_caps.supports_multi_account());
        assert!(multi_caps.supports_concurrent_multi_account());
        assert!(!multi_caps.supports_individual_logout());
        assert!(
            future_profile["sampleAccounts"]
                .as_array()
                .expect("sampleAccounts")
                .len()
                >= 3
        );

        let fake_data = std::env::temp_dir().join("af-d20-s2-fourth-login-test");
        let profile_dir = fake_data.join("profiles/next-03");
        let payload = FourthMultiAdapter
            .build_login_command_payload("next-03", &fake_data, Some(&profile_dir))
            .expect("default login command payload");
        assert_eq!(payload["accountId"], "next-03");
        assert_eq!(payload["command"], "next-cli login");
        assert_eq!(payload["argv"], json!(["next-cli", "login"]));
        assert_eq!(payload["envKeys"], json!(["NEXT_HOME"]));
        assert_eq!(
            payload["env"]["NEXT_HOME"],
            profile_dir.display().to_string()
        );

        assert_eq!(
            crate::account_auth_runtime::AccountFailureClass::parse("cli_auth_expired"),
            Some(crate::account_auth_runtime::AccountFailureClass::CliAuthExpired)
        );
        assert_eq!(
            crate::account_auth_runtime::AccountFailureClass::parse("unknown_class"),
            None
        );

        for provider in SupportedProvider::ALL {
            assert_eq!(
                validate_account_descriptor_invariants(
                    provider.descriptor(),
                    provider.account_capabilities()
                ),
                Ok(()),
                "descriptor invariants for {}",
                provider.id()
            );
        }
        assert_eq!(
            validate_account_descriptor_invariants(
                &<FourthMultiAdapter as ProviderAdapter>::DESCRIPTOR,
                <FourthMultiAdapter as ProviderAdapter>::ACCOUNT_CAPABILITIES
            ),
            Ok(())
        );
        assert_eq!(
            validate_account_descriptor_invariants(
                &<FourthDisabledAdapter as ProviderAdapter>::DESCRIPTOR,
                ProviderAccountCapabilities {
                    isolated_multi_profile: false,
                    individual_logout: true,
                    ..ProviderAccountCapabilities::DEFAULT_DISABLED
                }
            ),
            Err("individual_logout_requires_isolated_multi_profile")
        );
        assert_eq!(
            validate_account_descriptor_invariants(
                &<FourthDisabledAdapter as ProviderAdapter>::DESCRIPTOR,
                ProviderAccountCapabilities {
                    concurrent_multi_account: true,
                    ..ProviderAccountCapabilities::DEFAULT_DISABLED
                }
            ),
            Err("concurrent_multi_account_requires_multi_account_caps")
        );
        assert_eq!(
            validate_account_descriptor_invariants(
                &<FourthDisabledAdapter as ProviderAdapter>::DESCRIPTOR,
                ProviderAccountCapabilities {
                    official_login: true,
                    ..ProviderAccountCapabilities::DEFAULT_DISABLED
                }
            ),
            Err("official_login_requires_local_interaction")
        );
    }

    #[test]
    fn mcp_attachment_debug_redacts_bearer_token() {
        let secret = "super-secret-bearer-token-9f8e7d6c";
        let wi = SessionWorkItemsMcpAttachment {
            url: "http://127.0.0.1:45123/mcp".to_string(),
            token: secret.to_string(),
            server_name: "afdesk_work_items".to_string(),
            token_env_var: "AFDESK_WORK_ITEMS_TOKEN".to_string(),
            allowed_tool_names: vec!["desk_session_work_items_list".to_string()],
            mcp_config_path: None,
        };
        let wi_dbg = format!("{wi:?}");
        assert!(wi_dbg.contains("[REDACTED]"));
        assert!(!wi_dbg.contains(secret));

        let ro = ReadOnlyMcpAttachment {
            url: "http://127.0.0.1:45123/mcp".to_string(),
            token: secret.to_string(),
            server_name: "afdesk_ro".to_string(),
            allowed_tool_names: vec!["desk.projects.brief".to_string()],
            mcp_config_path: None,
            pm_swarm: None,
        };
        let ro_dbg = format!("{ro:?}");
        assert!(ro_dbg.contains("[REDACTED]"));
        assert!(!ro_dbg.contains(secret));
    }

    #[test]
    fn a_read_only_turn_keeps_only_work_task_and_report_tools() {
        for (tool, allowed) in [
            (crate::harness_issue_tool::SUBMIT_RESULT, true),
            (crate::harness_issue_tool::REPORT_HARNESS_ISSUE, true),
            ("desk_session_work_items_list", false),
        ] {
            let attachment = SessionWorkItemsMcpAttachment {
                url: "http://127.0.0.1:45123/mcp".to_string(),
                token: "token".to_string(),
                server_name: "afdesk_work_items".to_string(),
                token_env_var: "AFDESK_WORK_ITEMS_TOKEN".to_string(),
                allowed_tool_names: vec![tool.to_string()],
                mcp_config_path: None,
            };
            assert_eq!(attachment.allowed_when_read_only(), allowed, "{tool}");
        }
    }

    #[test]
    fn resolved_permission_gates_session_work_items_mcp_strictly() {
        assert!(
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
            )
            .allows_session_work_items_mcp()
        );
        assert!(
            ResolvedPermission::from_parts(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                false,
            )
            .allows_session_work_items_mcp()
        );
        assert!(
            !ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                false,
            )
            .allows_session_work_items_mcp()
        );
        assert!(
            !ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                false,
            )
            .allows_session_work_items_mcp()
        );
        assert!(
            !ResolvedPermission::from_parts(
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                true,
            )
            .allows_session_work_items_mcp()
        );
    }

    #[test]
    fn resolved_permission_gates_lsp_bridge_strictly_to_allowed_sessions() {
        let writable = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let readonly = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let no_tools = ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let unattended_reject = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::UnattendedReject,
            false,
        );
        let unattended_non_full = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            true,
        );

        assert!(writable.allows_lsp_bridge(IsolationScope::Session));
        assert!(readonly.allows_lsp_bridge(IsolationScope::Session));
        assert!(!writable.allows_lsp_bridge(IsolationScope::AfWorker));
        assert!(!writable.allows_lsp_bridge(IsolationScope::Bot));
        assert!(!no_tools.allows_lsp_bridge(IsolationScope::Session));
        assert!(!unattended_reject.allows_lsp_bridge(IsolationScope::Session));
        assert!(!unattended_non_full.allows_lsp_bridge(IsolationScope::Session));
    }

    #[test]
    fn resolved_permission_gates_inline_report_mcp_strictly_to_allowed_sessions() {
        let writable = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let readonly = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let no_tools = ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let unattended_reject = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::UnattendedReject,
            false,
        );
        let unattended_non_full = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            true,
        );

        assert!(writable.allows_inline_report_mcp(IsolationScope::Session));
        assert!(readonly.allows_inline_report_mcp(IsolationScope::Session));
        assert!(!writable.allows_inline_report_mcp(IsolationScope::AfWorker));
        assert!(!writable.allows_inline_report_mcp(IsolationScope::Bot));
        assert!(!no_tools.allows_inline_report_mcp(IsolationScope::Session));
        assert!(!unattended_reject.allows_inline_report_mcp(IsolationScope::Session));
        assert!(!unattended_non_full.allows_inline_report_mcp(IsolationScope::Session));

        let catalog_only = unattended_non_full.with_pm_work_task(true);
        assert!(catalog_only.allows_skill_mcp(IsolationScope::Session));
        assert!(!catalog_only.allows_skill_mcp(IsolationScope::AfWorker));
        assert!(!catalog_only.allows_external_mcp_installs(IsolationScope::Session));
        assert!(!catalog_only.allows_session_work_items_mcp());
        assert!(!catalog_only.allows_inline_report_mcp(IsolationScope::Session));
        assert!(!catalog_only.allows_secret_request_mcp(IsolationScope::Session));
        assert!(!catalog_only.allows_fallback_todo_mcp(IsolationScope::Session));

        let no_tools_unattended = ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            true,
        )
        .with_pm_work_task(true);
        let reject_unattended = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::UnattendedReject,
            true,
        )
        .with_pm_work_task(true);
        assert!(
            !no_tools
                .with_pm_work_task(true)
                .allows_skill_mcp(IsolationScope::Session)
        );
        assert!(
            !unattended_reject
                .with_pm_work_task(true)
                .allows_skill_mcp(IsolationScope::Session)
        );
        assert!(!no_tools_unattended.allows_skill_mcp(IsolationScope::Session));
        assert!(!reject_unattended.allows_skill_mcp(IsolationScope::Session));
    }

    #[test]
    fn resolved_permission_gates_fallback_todo_mcp_strictly_to_write_worker_sessions() {
        let writable = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let write_worker_readonly = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let readonly = ResolvedPermission::from_parts(
            ToolProfile::ReadOnlyExplorer,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let no_tools = ResolvedPermission::from_parts(
            ToolProfile::NoTools,
            TurnPermissionPolicy::ReadOnly,
            false,
        );
        let unattended_reject = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::UnattendedReject,
            false,
        );
        let unattended_non_full = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            true,
        );

        assert!(writable.allows_fallback_todo_mcp(IsolationScope::Session));
        assert!(!writable.allows_fallback_todo_mcp(IsolationScope::AfWorker));
        assert!(!writable.allows_fallback_todo_mcp(IsolationScope::Bot));
        assert!(!write_worker_readonly.allows_fallback_todo_mcp(IsolationScope::Session));
        assert!(!readonly.allows_fallback_todo_mcp(IsolationScope::Session));
        assert!(!no_tools.allows_fallback_todo_mcp(IsolationScope::Session));
        assert!(!unattended_reject.allows_fallback_todo_mcp(IsolationScope::Session));
        assert!(!unattended_non_full.allows_fallback_todo_mcp(IsolationScope::Session));
    }

    #[test]
    fn resolved_permission_for_bot_turn_enforces_fail_closed_b_plus_matrix() {
        let writable_session = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let readonly_session = ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer);

        let direct_write = resolve_bot_turn_permission(BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::WorkspaceWrite,
            cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
            context: BotTurnContext::Direct,
        })
        .permission;
        assert_eq!(
            direct_write.policy(),
            TurnPermissionPolicy::BotWorkspaceWrite
        );
        assert!(direct_write.is_workspace_writable());

        let direct_ro = resolve_bot_turn_permission(BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::ReadOnly,
            cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
            context: BotTurnContext::Direct,
        })
        .permission;
        assert_eq!(direct_ro.policy(), TurnPermissionPolicy::ReadOnly);
        assert!(!direct_ro.is_workspace_writable());

        let session_write = resolve_bot_turn_permission(BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::WorkspaceWrite,
            cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
            context: BotTurnContext::Session {
                session_permission: writable_session,
                plan_mode: false,
            },
        })
        .permission;
        assert_eq!(
            session_write.policy(),
            TurnPermissionPolicy::BotWorkspaceWrite
        );

        let room_targeted_write = resolve_bot_turn_permission(BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::WorkspaceWrite,
            cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
            context: BotTurnContext::Room {
                targeted_single: true,
                is_deep_drill: false,
            },
        })
        .permission;
        assert_eq!(
            room_targeted_write.policy(),
            TurnPermissionPolicy::BotWorkspaceWrite
        );

        let always_readonly_contexts = [
            BotTurnContext::Routine,
            BotTurnContext::DeepDrillPass1,
            BotTurnContext::DeepDrillPass2,
            BotTurnContext::Subagent,
            BotTurnContext::Session {
                session_permission: writable_session,
                plan_mode: true,
            },
            BotTurnContext::Session {
                session_permission: readonly_session,
                plan_mode: false,
            },
            BotTurnContext::Room {
                targeted_single: false,
                is_deep_drill: false,
            },
            BotTurnContext::Room {
                targeted_single: true,
                is_deep_drill: true,
            },
        ];
        for ctx in always_readonly_contexts {
            let perm = resolve_bot_turn_permission(BotTurnPermissionInput {
                profile: ToolProfile::ReadOnlyExplorer,
                write_mode: BotWriteMode::WorkspaceWrite,
                cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
                context: ctx,
            })
            .permission;
            assert_eq!(
                perm.policy(),
                TurnPermissionPolicy::ReadOnly,
                "context {ctx:?} must always fail closed to ReadOnly"
            );
            assert!(!perm.is_workspace_writable());
        }
    }

    #[test]
    fn resolve_bot_turn_permission_direct_context_scope_table() {
        use af_protocol::bots::{BotDirectWriteScope, BotWriteScopeReason};
        let read_only = BotDirectWriteScope::ReadOnly {
            reason: BotWriteScopeReason::AsConfigured,
        };
        for profile in [
            ToolProfile::NoTools,
            ToolProfile::ReadOnlyExplorer,
            ToolProfile::WriteWorker,
        ] {
            let ro = resolve_bot_turn_permission(BotTurnPermissionInput {
                profile,
                write_mode: BotWriteMode::ReadOnly,
                cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
                context: BotTurnContext::Direct,
            });
            assert_eq!(ro.permission.policy(), TurnPermissionPolicy::ReadOnly);
            assert_eq!(ro.write_scope, read_only, "{profile:?}");

            let ww = resolve_bot_turn_permission(BotTurnPermissionInput {
                profile,
                write_mode: BotWriteMode::WorkspaceWrite,
                cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
                context: BotTurnContext::Direct,
            });
            assert_eq!(
                ww.permission.policy(),
                TurnPermissionPolicy::BotWorkspaceWrite
            );
            assert_eq!(ww.permission.profile(), ToolProfile::WriteWorker);
            assert_eq!(ww.write_scope, BotDirectWriteScope::WorkspaceWrite);
        }
    }

    #[test]
    fn resolve_bot_turn_permission_keeps_non_direct_contexts_fail_closed() {
        let writable_session = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        let writable = |context| {
            resolve_bot_turn_permission(BotTurnPermissionInput {
                profile: ToolProfile::ReadOnlyExplorer,
                write_mode: BotWriteMode::WorkspaceWrite,
                cwd_kind: crate::workspace_isolation::BotCwdKind::Isolated,
                context,
            })
            .permission
            .policy()
        };
        assert_eq!(
            writable(BotTurnContext::Session {
                session_permission: writable_session,
                plan_mode: false
            }),
            TurnPermissionPolicy::BotWorkspaceWrite
        );
        assert_eq!(
            writable(BotTurnContext::Room {
                targeted_single: true,
                is_deep_drill: false
            }),
            TurnPermissionPolicy::BotWorkspaceWrite
        );
        for context in [
            BotTurnContext::Routine,
            BotTurnContext::DeepDrillPass1,
            BotTurnContext::DeepDrillPass2,
            BotTurnContext::Subagent,
            BotTurnContext::Session {
                session_permission: writable_session,
                plan_mode: true,
            },
            BotTurnContext::Room {
                targeted_single: true,
                is_deep_drill: true,
            },
        ] {
            assert_eq!(
                writable(context),
                TurnPermissionPolicy::ReadOnly,
                "{context:?}"
            );
        }
    }

    fn writable_bot_contexts() -> [BotTurnContext; 3] {
        let writable_session = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::WorkspaceAutoEdit,
            false,
        );
        [
            BotTurnContext::Direct,
            BotTurnContext::Session {
                session_permission: writable_session,
                plan_mode: false,
            },
            BotTurnContext::Room {
                targeted_single: true,
                is_deep_drill: false,
            },
        ]
    }

    #[test]
    fn resolved_permission_for_bot_turn_repo_tree_demotes_every_write_context_and_provider() {
        use crate::workspace_isolation::BotCwdKind;
        use af_protocol::bots::{BotDirectWriteScope, BotWriteScopeReason};
        let resolve = |context, cwd_kind| {
            resolve_bot_turn_permission(BotTurnPermissionInput {
                profile: ToolProfile::ReadOnlyExplorer,
                write_mode: BotWriteMode::WorkspaceWrite,
                context,
                cwd_kind,
            })
        };
        for context in writable_bot_contexts() {
            for provider in SupportedProvider::ALL {
                let isolated = resolve(context, BotCwdKind::Isolated);
                assert_eq!(
                    isolated.permission.policy(),
                    TurnPermissionPolicy::BotWorkspaceWrite,
                    "{context:?} {provider:?}"
                );
                assert_eq!(isolated.write_scope, BotDirectWriteScope::WorkspaceWrite);
                assert!(ensure_provider_supports_bot_turn(None, provider, &isolated).is_ok());

                for (kind, reason) in [
                    (BotCwdKind::RepoTree, BotWriteScopeReason::RepoTree),
                    (
                        BotCwdKind::Unverified,
                        BotWriteScopeReason::WorkspaceUnverified,
                    ),
                ] {
                    let turn = resolve(context, kind);
                    let cell = format!("{context:?} {provider:?} {kind:?}");
                    assert_eq!(
                        turn.permission.policy(),
                        TurnPermissionPolicy::ReadOnly,
                        "{cell}"
                    );
                    assert!(!turn.permission.is_workspace_writable(), "{cell}");
                    assert_eq!(turn.write_scope, BotDirectWriteScope::ReadOnly { reason });
                    let verdict = ensure_provider_supports_bot_turn(None, provider, &turn);
                    if provider == SupportedProvider::Agy {
                        let err = verdict.expect_err(&cell);
                        assert_eq!(err.code(), CAPABILITY_UNAVAILABLE_CODE, "{cell}");
                        assert_eq!(
                            err.capability(),
                            Some(af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly)
                        );
                        assert_eq!(
                            err.message(),
                            repo_tree_read_only_unsupported_message(
                                "Antigravity",
                                "providers.agy_read_only"
                            ),
                            "{cell}"
                        );
                        assert_ne!(err.message(), agy_read_only_unavailable_message());
                    } else {
                        assert!(verdict.is_ok(), "{cell}");
                    }
                }
            }
        }
    }

    #[test]
    fn non_git_project_cwd_demotes_write_mode_across_contexts_and_keeps_isolated_writes() {
        use crate::workspace_isolation::{
            BotCwdKind, BotCwdProvenance, classify_executed_cwd, ensure_bot_workspace_dir,
            sibling_workspace_root,
        };
        use af_protocol::bots::{BotDirectWriteScope, BotWriteScopeReason};

        let root = std::env::temp_dir().join(format!(
            "af-non-git-prov-test-{}",
            af_desk_db::write::new_uuid()
        ));
        let data_dir = root.join("data");
        let non_git_project = root.join("notes-project");
        let non_git_sub = non_git_project.join("sub");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::create_dir_all(&non_git_sub).expect("non git project sub");
        let isolated_dir = ensure_bot_workspace_dir(&data_dir, "bot-iso").expect("isolated dir");

        for (label, path, provenance, expected_kind) in [
            (
                "project_root",
                non_git_project.as_path(),
                BotCwdProvenance::ProjectBound,
                BotCwdKind::Unverified,
            ),
            (
                "project_sub",
                non_git_sub.as_path(),
                BotCwdProvenance::ProjectBound,
                BotCwdKind::Unverified,
            ),
            (
                "isolated_bot",
                isolated_dir.as_path(),
                BotCwdProvenance::isolated_bot(&data_dir, "bot-iso"),
                BotCwdKind::Isolated,
            ),
        ] {
            let cwd_kind = classify_executed_cwd(path, &provenance);
            assert_eq!(cwd_kind, expected_kind, "{label}");
            for context in writable_bot_contexts() {
                let turn = resolve_bot_turn_permission(BotTurnPermissionInput {
                    profile: ToolProfile::ReadOnlyExplorer,
                    write_mode: BotWriteMode::WorkspaceWrite,
                    context,
                    cwd_kind,
                });
                let empty_instructions = TurnInstructions::compose(
                    Some("role".to_string()),
                    EffectiveInstructions::empty_for_compat(),
                );
                let empty_env = AccountRuntimeEnv::default();
                if expected_kind == BotCwdKind::Isolated {
                    assert_eq!(
                        turn.permission.policy(),
                        TurnPermissionPolicy::BotWorkspaceWrite,
                        "{label} {context:?}"
                    );
                    assert_eq!(turn.write_scope, BotDirectWriteScope::WorkspaceWrite);
                } else {
                    assert_eq!(
                        turn.permission.policy(),
                        TurnPermissionPolicy::ReadOnly,
                        "{label} {context:?}"
                    );
                    assert_eq!(
                        turn.write_scope,
                        BotDirectWriteScope::ReadOnly {
                            reason: BotWriteScopeReason::WorkspaceUnverified,
                        },
                        "{label} {context:?}"
                    );
                    let agy_err = ensure_provider_supports_bot_turn(
                        Some(&data_dir),
                        SupportedProvider::Agy,
                        &turn,
                    )
                    .expect_err("agy must reject demoted non-git project turn");
                    assert_eq!(agy_err.code(), CAPABILITY_UNAVAILABLE_CODE);
                }
                for provider in [SupportedProvider::Claude, SupportedProvider::Codex] {
                    let transport = provider
                        .try_launch_in(
                            Some(&data_dir),
                            &TurnRequest {
                                prompt: "check",
                                resume_token: None,
                                model: None,
                                effort: None,
                                service_tier: None,
                                instructions: &empty_instructions,
                                handoff_context: None,
                                permission: turn.permission,
                                isolation: IsolationScope::Bot,
                                account_env: &empty_env,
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
                                cwd: Some(path),
                            },
                        )
                        .expect("launch args");
                    let args = match transport {
                        TurnTransport::OneShotCli { spawn, .. }
                        | TurnTransport::AcpSession { spawn, .. } => spawn.args.join(" "),
                    };
                    let writable = expected_kind == BotCwdKind::Isolated;
                    match provider {
                        SupportedProvider::Claude => {
                            assert_eq!(args.contains("Edit"), writable, "{label} {args}");
                            assert_eq!(args.contains("Write"), writable, "{label} {args}");
                        }
                        SupportedProvider::Codex => {
                            assert_eq!(
                                args.contains("sandbox_mode=\"workspace-write\""),
                                writable,
                                "{label} {args}"
                            );
                        }
                        SupportedProvider::Agy | SupportedProvider::Grok => unreachable!(),
                        #[cfg(feature = "synthetic-provider")]
                        SupportedProvider::Synthetic | SupportedProvider::SyntheticLocal => {
                            unreachable!()
                        }
                    }
                }
            }
        }

        let _ = std::fs::remove_dir_all(sibling_workspace_root(&data_dir));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn ensure_provider_supports_permission_follows_capability_row_state() {
        use crate::capability::{Reason, State};
        use crate::workspace_isolation::BotCwdKind;
        let ReadOnlySupport::Locked(spec) =
            SupportedProvider::Agy.descriptor().capabilities.read_only
        else {
            panic!("agy declares a read-only lock row");
        };
        let disabled = Some((spec, State::Unavailable(Reason::Disabled)));
        let available = Some((spec, State::Available));
        let read_only = ResolvedPermission::for_bot(ToolProfile::ReadOnlyExplorer);
        let write = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::BotWorkspaceWrite,
            false,
        );

        assert!(read_only_lock_rejection(disabled, read_only).is_some());
        assert!(read_only_lock_rejection(available, read_only).is_none());
        assert!(read_only_lock_rejection(disabled, write).is_none());
        assert!(read_only_lock_rejection(None, read_only).is_none());

        let demoted = resolve_bot_turn_permission(BotTurnPermissionInput {
            profile: ToolProfile::ReadOnlyExplorer,
            write_mode: BotWriteMode::WorkspaceWrite,
            context: BotTurnContext::Direct,
            cwd_kind: BotCwdKind::RepoTree,
        });
        assert!(bot_turn_rejection_with_lock(SupportedProvider::Agy, disabled, &demoted).is_some());
        assert!(
            bot_turn_rejection_with_lock(SupportedProvider::Agy, available, &demoted).is_none()
        );

        assert_eq!(
            read_only_lock_state(SupportedProvider::Agy, None),
            Some((spec, State::Unavailable(Reason::Disabled)))
        );
        assert_eq!(read_only_lock_state(SupportedProvider::Claude, None), None);
        assert_eq!(
            lock_state_for_row(None),
            State::Unavailable(Reason::Disabled),
            "a declared lock whose capability row is missing must reject"
        );
        assert_eq!(lock_state_for_row(Some(State::Available)), State::Available);
        assert_eq!(read_only_lock_state(SupportedProvider::Codex, None), None);
        assert!(
            ensure_provider_supports_permission(None, SupportedProvider::Agy, read_only).is_err()
        );
        assert!(
            ensure_provider_supports_permission(None, SupportedProvider::Claude, read_only).is_ok()
        );
        assert!(
            ensure_provider_supports_permission(None, SupportedProvider::Codex, read_only).is_ok()
        );

        let dir = std::env::temp_dir();
        for provider in SupportedProvider::ALL {
            let expected_available = !matches!(
                read_only_lock_state(provider, Some(&dir)),
                Some((_, State::Unavailable(_)))
            );
            let flagged = is_agy_read_only_session_input(
                &dir,
                provider.id(),
                "agent",
                Some("read_only"),
                false,
            );
            assert_eq!(flagged, !expected_available, "{}", provider.id());
            if expected_available {
                assert!(
                    ensure_provider_supports_permission(Some(&dir), provider, read_only).is_ok(),
                    "{}",
                    provider.id()
                );
            } else {
                let err = read_only_capability_error(provider, Some(&dir));
                assert_eq!(err.code(), CAPABILITY_UNAVAILABLE_CODE, "{}", provider.id());
                let perm_err = ensure_provider_supports_permission(Some(&dir), provider, read_only)
                    .expect_err("locked provider must fail closed");
                assert_eq!(perm_err, err, "{}", provider.id());
            }
        }
    }

    #[test]
    fn provider_dto_read_only_follows_lock_row_state() {
        use crate::capability::{Reason, State};
        let agy = SupportedProvider::Agy.descriptor();
        let ReadOnlySupport::Locked(spec) = agy.capabilities.read_only else {
            panic!("agy lock");
        };
        let disabled = Some((spec, State::Unavailable(Reason::Disabled)));
        let available = Some((spec, State::Available));
        assert!(!agy.to_dto_with_lock(true, disabled).capabilities.read_only);
        assert!(agy.to_dto_with_lock(true, available).capabilities.read_only);
        let claude = SupportedProvider::Claude.descriptor();
        assert!(claude.to_dto_with_lock(true, None).capabilities.read_only);
    }

    #[test]
    fn provider_dtos_expose_read_only_capability() {
        let dtos = all_provider_dtos(None, &[]);
        let claude = dtos.iter().find(|d| d.id == "claude").expect("claude");
        let codex = dtos.iter().find(|d| d.id == "codex").expect("codex");
        let agy = dtos.iter().find(|d| d.id == "agy").expect("agy");
        assert!(claude.capabilities.read_only);
        assert!(codex.capabilities.read_only);
        assert!(!agy.capabilities.read_only);
        assert!(read_only_supported(None, SupportedProvider::Claude));
        assert!(!read_only_supported(None, SupportedProvider::Agy));
        let agy_json = serde_json::to_value(agy).expect("serialize agy dto");
        assert_eq!(agy_json["capabilities"]["readOnly"], false);
        let claude_json = serde_json::to_value(claude).expect("serialize claude dto");
        assert_eq!(claude_json["capabilities"]["readOnly"], true);
    }

    #[test]
    fn resolve_model_orchestration_distinguishes_models_and_fails_closed() {
        use af_protocol::pm_delegation::{NativeControlSupport, OrchestrationEvidenceKind};

        fn test_alias(raw: &str) -> bool {
            raw.eq_ignore_ascii_case("latest")
        }

        let swarm_cap = OrchestrationCapability {
            mode: ModelOrchestrationMode::NativeSwarm,
            evidence: OrchestrationEvidenceKind::VerifiedDescriptor,
            native_control: NativeControlSupport {
                can_block_native_spawn: true,
                inherits_parent_permissions: true,
                enforces_budget_cap: true,
                observable_progress: true,
                cancels_with_parent: true,
                supports_individual_cancel: true,
            },
            host_channel_available: false,
            max_children: 2,
            max_depth: 1,
        };
        let single_cap = OrchestrationCapability {
            mode: ModelOrchestrationMode::SingleAgentHarnessEligible,
            evidence: OrchestrationEvidenceKind::VerifiedDescriptor,
            native_control: NativeControlSupport::ALL_DISABLED,
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        };
        let candidate_cap = OrchestrationCapability {
            mode: ModelOrchestrationMode::Unknown,
            evidence: OrchestrationEvidenceKind::Candidate,
            native_control: NativeControlSupport::ALL_DISABLED,
            host_channel_available: false,
            max_children: 0,
            max_depth: 0,
        };
        let table = [
            ModelOrchestrationEntry {
                model_id: "model-swarm-v1",
                transport: OrchestrationTransport::StreamJson,
                verified_cli_version: Some("2.0.0"),
                capability: swarm_cap,
            },
            ModelOrchestrationEntry {
                model_id: "model-single-v1",
                transport: OrchestrationTransport::StreamJson,
                verified_cli_version: Some("2.0.0"),
                capability: single_cap,
            },
            ModelOrchestrationEntry {
                model_id: "model-candidate-v1",
                transport: OrchestrationTransport::StreamJson,
                verified_cli_version: None,
                capability: candidate_cap,
            },
        ];
        fn base(model_id: Option<&str>) -> ModelOrchestrationQuery<'_> {
            ModelOrchestrationQuery {
                model_id,
                resolved_model_id: None,
                cli_version: Some("2.0.0"),
                fingerprint_matched: true,
                transport: OrchestrationTransport::StreamJson,
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            }
        }

        assert_eq!(
            resolve_model_orchestration_from_table(
                &table,
                &base(Some("model-swarm-v1")),
                OrchestrationTransport::StreamJson,
                test_alias,
            ),
            swarm_cap
        );
        assert_eq!(
            resolve_model_orchestration_from_table(
                &table,
                &base(Some("model-single-v1")),
                OrchestrationTransport::StreamJson,
                test_alias,
            ),
            single_cap
        );
        assert_eq!(
            resolve_model_orchestration_from_table(
                &table,
                &ModelOrchestrationQuery {
                    model_id: Some("default"),
                    resolved_model_id: Some("model-single-v1"),
                    ..base(None)
                },
                OrchestrationTransport::StreamJson,
                test_alias,
            ),
            single_cap
        );
        assert_eq!(
            resolve_model_orchestration_from_table(
                &table,
                &ModelOrchestrationQuery {
                    model_id: Some("default"),
                    resolved_model_id: Some("latest"),
                    ..base(None)
                },
                OrchestrationTransport::StreamJson,
                test_alias,
            ),
            OrchestrationCapability::UNKNOWN_FAIL_CLOSED
        );

        for failing in [
            base(None),
            base(Some("")),
            base(Some("default")),
            base(Some("latest")),
            base(Some("model-swarm-v1-extra")),
            base(Some("model-unknown")),
            ModelOrchestrationQuery {
                fingerprint_matched: false,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                probe_ok: false,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                cli_version: Some("2.0.1"),
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                cli_version: None,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                transport: OrchestrationTransport::AcpStdio,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                transport: OrchestrationTransport::Unknown,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                observed_signal: ObservedNativeOrchestrationSignal::ProbeFailed,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                observed_signal: ObservedNativeOrchestrationSignal::Conflicting,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                observed_signal: ObservedNativeOrchestrationSignal::NativeSwarmObserved,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                observed_signal: ObservedNativeOrchestrationSignal::NativeSubagentsObserved,
                ..base(Some("model-single-v1"))
            },
            ModelOrchestrationQuery {
                observed_signal: ObservedNativeOrchestrationSignal::SingleAgentObserved,
                ..base(Some("model-swarm-v1"))
            },
            ModelOrchestrationQuery {
                observed_signal: ObservedNativeOrchestrationSignal::NativeSwarmObserved,
                ..base(Some("model-candidate-v1"))
            },
        ] {
            assert_eq!(
                resolve_model_orchestration_from_table(
                    &table,
                    &failing,
                    OrchestrationTransport::StreamJson,
                    test_alias,
                ),
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED,
                "{failing:?}"
            );
        }

        for provider in SupportedProvider::ALL {
            let cap = provider.resolve_model_orchestration(&ModelOrchestrationQuery {
                model_id: Some("unverified-model"),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: true,
                transport: provider.orchestration_transport(),
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            });
            assert_eq!(cap, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);
            assert!(!cap.allows_native_exclusive());
            assert!(!cap.allows_host_exclusive());
        }
    }

    #[test]
    fn process_spec_debug_redacts_mcp_oauth_tokens_and_sensitive_env() {
        let mut env = BTreeMap::new();
        env.insert(
            "AFDESK_EXT_MCP_TOKEN_0_REMOTE".to_string(),
            "oauth-access-token-secret-xyz".to_string(),
        );
        env.insert(
            "AFDESK_EXT_MCP_HDR_0_0_X_KEY".to_string(),
            "custom-header-secret-xyz".to_string(),
        );
        env.insert(
            "AF_MCP_SECRET_OAUTH".to_string(),
            "af-mcp-secret-xyz".to_string(),
        );
        env.insert(
            "Authorization".to_string(),
            "Bearer auth-header-secret-xyz".to_string(),
        );
        env.insert("SAFE_VAR".to_string(), "visible-value".to_string());
        let spec = ProcessSpec {
            input: Some("prompt-secret-input-xyz".to_string()),
            args: vec![
                "-c".to_string(),
                "mcp_servers.remote.bearer_token_env_var=\"AFDESK_EXT_MCP_TOKEN_0_REMOTE\""
                    .to_string(),
                "--append-system-prompt".to_string(),
                "secret-append-prompt-xyz".to_string(),
                "--system-prompt".to_string(),
                "secret-system-prompt-xyz".to_string(),
                "--resume".to_string(),
                "secret-resume-token-xyz".to_string(),
                "--token".to_string(),
                "secret-cli-token-xyz".to_string(),
                "--password".to_string(),
                "secret-cli-password-xyz".to_string(),
                "--api-key".to_string(),
                "secret-cli-apikey-xyz".to_string(),
                "--secret".to_string(),
                "secret-cli-val-xyz".to_string(),
                "-H".to_string(),
                "X-Custom: secret-short-hdr-xyz".to_string(),
                "--header".to_string(),
                "Authorization: Bearer secret-long-hdr-xyz".to_string(),
                "--token=secret-inline-eq-xyz".to_string(),
            ],
            env,
            env_remove: Vec::new(),
            login_guard: login_dirs::LoginDirGuard::default(),
            settings_at: None,
            write_boundary: login_dirs::WriteBoundary::default(),
        };
        let dbg = format!("{spec:?}");
        for secret in [
            "oauth-access-token-secret-xyz",
            "custom-header-secret-xyz",
            "af-mcp-secret-xyz",
            "auth-header-secret-xyz",
            "prompt-secret-input-xyz",
            "secret-append-prompt-xyz",
            "secret-system-prompt-xyz",
            "secret-resume-token-xyz",
            "secret-cli-token-xyz",
            "secret-cli-password-xyz",
            "secret-cli-apikey-xyz",
            "secret-cli-val-xyz",
            "secret-short-hdr-xyz",
            "secret-long-hdr-xyz",
            "secret-inline-eq-xyz",
        ] {
            assert!(!dbg.contains(secret), "leaked {secret} in {dbg}");
        }
        assert!(dbg.contains("[REDACTED]"));
        assert!(dbg.contains("--token=[REDACTED]"));
        assert!(dbg.contains("visible-value"));
    }

    #[test]
    fn provider_descriptor_helpers_resolve_without_name_branching_and_ignore_unknown_ids() {
        assert_eq!(host_usage_provider(), Some(SupportedProvider::Agy));
        assert!(SupportedProvider::Agy.supports_manual_home_env());
        assert!(!SupportedProvider::Claude.supports_manual_home_env());
        assert!(!SupportedProvider::Codex.supports_manual_home_env());
        assert!(SupportedProvider::Codex.marks_stale_on_probe_failure());
        assert!(!SupportedProvider::Claude.marks_stale_on_probe_failure());
        assert!(!SupportedProvider::Agy.marks_stale_on_probe_failure());
        assert!(is_agy_provider_str("agy"));
        assert!(is_agy_provider_str("antigravity"));
        assert!(!is_agy_provider_str("claude"));
        assert!(!is_agy_provider_str("codex"));
        assert!(!is_agy_provider_str("kimi"));
        assert!(!is_agy_provider_str("custom-cli"));
        assert_eq!(
            SupportedProvider::ALL
                .into_iter()
                .filter(|p| p.provider_id().registration().in_default_review_pool)
                .map(SupportedProvider::id)
                .collect::<Vec<_>>(),
            vec!["claude", "codex"]
        );
        assert_eq!(
            SupportedProvider::ALL
                .into_iter()
                .filter(|p| p.provider_id().registration().requires_review_opt_in)
                .map(SupportedProvider::id)
                .collect::<Vec<_>>(),
            vec!["agy", "grok"]
        );
        assert_eq!(
            SupportedProvider::Agy.format_headless_worker_args(&mut Vec::new(), None, &[]),
            Err("unsupported")
        );
        assert!(
            SupportedProvider::Claude
                .resolve_manual_home_env(Path::new("/tmp"), Path::new("/tmp"), None)
                .is_none()
        );
        assert!(
            SupportedProvider::Codex
                .resolve_manual_home_env(Path::new("/tmp"), Path::new("/tmp"), None)
                .is_none()
        );
        assert!(
            SupportedProvider::Agy
                .resolve_manual_home_env(Path::new("/tmp"), Path::new("/tmp"), None)
                .is_some()
        );
        assert!(
            !SupportedProvider::Codex.reconcile_subscription_turn_failure(
                Path::new("/tmp"),
                "acc-1",
                1,
                "auth_required",
                "expired",
            )
        );
        assert!(!SupportedProvider::Agy.reconcile_subscription_turn_failure(
            Path::new("/tmp"),
            "acc-1",
            1,
            "auth_required",
            "expired",
        ));
    }
}
