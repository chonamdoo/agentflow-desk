//! Test-only fourth provider. It proves that one registration row and one adapter are enough to
//! reach a first answer, and it is compiled only with the `synthetic-provider` feature.

use std::path::Path;
use std::time::Instant;

use af_protocol::pm_delegation::{
    ModelOrchestrationMode, NativeControlSupport, OrchestrationCapability,
    OrchestrationEvidenceKind,
};
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};
use serde_json::{Value, json};

use crate::cli_turn_types::CliRateLimitWindow;
use crate::providers::drivers::frame_prompt;
use crate::providers::login_dirs::{LoginDirGuard, LoginDirRule};
use crate::providers::{
    AccountEnvSpec, ApiKeyEnv, BotRouting, Capabilities, CliUpdateSpec, ConfigRootSpec,
    DiscoveryContext, InstallHint, InstructionChannel, InstructionPolicy, LoginStoreSpec,
    LoginVerification, ModelDiscoverer, ModelOrchestrationEntry, ModelOrchestrationQuery,
    ModelPolicy, ModelRefreshPolicy, OrchestrationTransport, PermissionMapping, ProcessSpec,
    ProfileDirEnv, ProviderAdapter, ProviderDescriptor, QuotaProbe, QuotaRefreshPolicy,
    ReadOnlySupport, ResolvedPermission, SetupProbe, SetupSpec, SkillSpec, StartupTimeout,
    StreamDialect, StructuredProgressSupport, SubscriptionGuard, SupportedProvider, TurnLauncher,
    TurnOutput, TurnRequest, TurnSpec, TurnTransport, VisualDecisionSupport,
    resolve_model_orchestration_from_table,
};
use crate::setup_status::{
    SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms, locate_provider_binary,
};

pub const SYNTHETIC_MODEL_ID: &str = "synthetic-1";
pub const SYNTHETIC_SINGLE_MODEL_ID: &str = "synthetic-single-1";
pub const SYNTHETIC_SWARM_MODEL_ID: &str = "synthetic-swarm-1";
pub const SYNTHETIC_SUBAGENT_MODEL_ID: &str = "synthetic-sub-1";
pub const SYNTHETIC_VERIFIED_CLI_VERSION: &str = "1.0.0";
pub const SYNTHETIC_ISOLATION_ARGS: &[&str] = &["--no-tools"];

pub const SYNTHETIC_LOCAL_MODEL_ID: &str = "synthetic-local-1";

const SYNTHETIC_ORCHESTRATION_DESCRIPTORS: [ModelOrchestrationEntry; 3] = [
    ModelOrchestrationEntry {
        model_id: SYNTHETIC_SINGLE_MODEL_ID,
        transport: OrchestrationTransport::StreamJson,
        verified_cli_version: Some(SYNTHETIC_VERIFIED_CLI_VERSION),
        capability: OrchestrationCapability {
            mode: ModelOrchestrationMode::SingleAgentHarnessEligible,
            evidence: OrchestrationEvidenceKind::VerifiedDescriptor,
            native_control: NativeControlSupport::ALL_DISABLED,
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        },
    },
    ModelOrchestrationEntry {
        model_id: SYNTHETIC_SWARM_MODEL_ID,
        transport: OrchestrationTransport::StreamJson,
        verified_cli_version: Some(SYNTHETIC_VERIFIED_CLI_VERSION),
        capability: OrchestrationCapability {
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
        },
    },
    ModelOrchestrationEntry {
        model_id: SYNTHETIC_SUBAGENT_MODEL_ID,
        transport: OrchestrationTransport::StreamJson,
        verified_cli_version: Some(SYNTHETIC_VERIFIED_CLI_VERSION),
        capability: OrchestrationCapability {
            mode: ModelOrchestrationMode::NativeSubagents,
            evidence: OrchestrationEvidenceKind::VerifiedDescriptor,
            native_control: NativeControlSupport {
                can_block_native_spawn: true,
                inherits_parent_permissions: false,
                enforces_budget_cap: false,
                observable_progress: false,
                cancels_with_parent: false,
                supports_individual_cancel: false,
            },
            host_channel_available: true,
            max_children: 2,
            max_depth: 1,
        },
    },
];

fn is_synthetic_orchestration_alias(raw: &str) -> bool {
    raw.eq_ignore_ascii_case("default")
}

/// Adapter for a provider that exists only in tests.
pub struct SyntheticAdapter;

pub struct SyntheticLocalAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Synthetic.registration();
const LOCAL_REGISTRATION: &ProviderRegistration = ProviderId::SyntheticLocal.registration();
const WITH_LOGIN: ProviderDescriptor = <SyntheticAdapter as ProviderAdapter>::DESCRIPTOR;

impl ProviderAdapter for SyntheticAdapter {
    const RUNTIME_SAFE_ARGS: &'static [super::runtime_settings::AllowedArgRule] =
        &[super::runtime_settings::AllowedArgRule::Bool("--verbose")];
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport = OrchestrationTransport::StreamJson;
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Unavailable,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: false,
        };
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: REGISTRATION.id,
        aliases: REGISTRATION.aliases,
        binary_name: "synthetic-cli",
        display_name: REGISTRATION.display_name,
        setup: SetupSpec {
            label: REGISTRATION.display_name,
            subtitle: "시험용 CLI",
            install: InstallHint {
                command: "synthetic-cli install",
                docs_url: None,
            },
            login_command: "synthetic-cli login",
            login_args: &["login"],
            local_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostBrowser,
            ),
            remote_login_args: &[],
            remote_login_interaction: None,
            login_verification: LoginVerification::DeferredToSession,
            legacy_account_aliases: REGISTRATION.legacy_account_aliases,
            oauth_origins: &[],
            device_verification_origins: &[],
            sdk_required: false,
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::FirstTurnPrompt,
            handoff_on_resume: false,
            reports_compaction: false,
            session_self_read_root_files: &[],
            bot_self_read_root_files: &[],
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::BackgroundStale,
            reasoning_effort: false,
            strict_live_effort_validation: false,
            visual_decision: VisualDecisionSupport::Unsupported,
            boxing_decision: VisualDecisionSupport::Unsupported,
        },
        quota_refresh: QuotaRefreshPolicy::NotTracked,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        cli_sync: None,
        config_root: Some(ConfigRootSpec {
            dir: ".synthetic",
            blocked_files: &["synthetic-login.json"],
            editable_files: &[],
            write_root: ConfigWriteRoot::Home,
        }),
        team: crate::providers::team_records::TeamSpec::NONE,
        login_store: Some(LoginStoreSpec {
            home_dirs: &[".synthetic-store", ".config/synthetic"],
            files: &["synthetic-store.json"],
            data_dirs: &[],
        }),
        login_dir_rule: LoginDirRule::NoFileTools,
        account_env: AccountEnvSpec {
            catalog_env_prefixes: &["SYNTHETIC_"],
            profile_dir: ProfileDirEnv::Custom("SYNTHETIC_HOME"),
            isolated_extra_env: &[],
            subscription_env_removals: &[],
            isolated_only_subscription_removals: &[],
            subscription_guard: SubscriptionGuard::Off,
            api_key: ApiKeyEnv {
                api_key_var: "SYNTHETIC_API_KEY",
                base_url_var: None,
                clear_vars_without_endpoint: &[],
                always_clear_vars: &[],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::Standard,
            output: TurnOutput::Stream(StreamDialect::ClaudeStreamJson),
        },
        capabilities: Capabilities {
            room_routing: BotRouting::ResponseTags,
            bot_routing: BotRouting::ResponseTags,
            auto_fallback: false,
            auto_fallback_priority: None,
            af_coding_delegation: true,
            text_only_one_shot: false,
            display_only_text: None,
            supports_isolated_bot_resume: REGISTRATION.supports_isolated_bot_resume,
            supports_session_continuation: true,
            read_only: ReadOnlySupport::Native,
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: StructuredProgressSupport::Unsupported,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            deliver_now: false,
            live_tool_approval: false,
            auto_edit_tool_approval: false,
            interactive_question: false,
            subagents: false,
            fork_handoff: true,
            images: false,
            plan_mode: false,
            subagent_stop: false,
            history_hide: false,
            isolated_history: false,
            hooks: false,
            mcp_transport: super::SkillTransport::Host,
            skills_mcp: false,
            session_work_tools_mcp: false,
            skill_switches: false,
            mcp_sse: super::McpSseSupport::Unsupported,
            forbids_supervised_mutating_mcp: false,
            config_dir_override: false,
            cli_memory: crate::providers::CliMemory::NeverSaves,
        },
        af_worker: super::AfWorkerSpec {
            exec_args: super::WorkerExecArgs::NONE,
            managed_cost_unobserved: false,
            model_flag: Some("--model"),
            effort_arg: super::EffortArgFormat::None,
            non_interactive_exec_args: super::never_non_interactive_exec_args,
        },
        isolation_args: super::IsolationArgs {
            session: SYNTHETIC_ISOLATION_ARGS,
            bot_extra: &[],
            af_worker: SYNTHETIC_ISOLATION_ARGS,
        },
        skills: SkillSpec {
            user_dir: None,
            extra_user_dirs: &[],
            project_dir: None,
            user_command_dirs: &[],
            project_command_dirs: &[],
            subagent_dir: None,
            subagent_format: super::SubagentFormat::None,
            override_store: None,
        },
        hooks: super::HookSpec::NONE,
        unrecorded_worker: false,
        cli_update: CliUpdateSpec {
            managed_local_cli: REGISTRATION.managed_local_cli,
            latest_version_check: false,
            opt_in_auto_update: false,
            update_argv: &[],
            disable_auto_update_env: None,
            latest_version_source: None,
            install_methods: &[],
        },
    };

    async fn check_post_update_account_auth(
        &self,
        _input: super::PostUpdateAuthCheckInput,
    ) -> crate::provider_update_auto::AccountAuthCheckState {
        crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
            reason_code: "account_auth_check_unavailable".to_string(),
        }
    }

    fn resolve_model_orchestration(
        &self,
        query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        resolve_model_orchestration_from_table(
            &SYNTHETIC_ORCHESTRATION_DESCRIPTORS,
            query,
            Self::ORCHESTRATION_TRANSPORT,
            is_synthetic_orchestration_alias,
        )
    }
}

impl PermissionMapping for SyntheticAdapter {
    type Plan = ();

    fn permission_plan(&self, _permission: ResolvedPermission) {}
}

impl TurnLauncher for SyntheticAdapter {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        launch_without_tools(SupportedProvider::Synthetic, request)
    }
}

fn launch_without_tools(provider: SupportedProvider, request: &TurnRequest<'_>) -> TurnTransport {
    let clean_resume = request
        .resume_token
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let prefixed_role_prompt = if provider
        .descriptor()
        .instructions
        .channel
        .needs_role_prompt(clean_resume.is_some())
    {
        request.instructions.as_deref()
    } else {
        None
    };
    let input = frame_prompt(
        request.prompt,
        prefixed_role_prompt,
        request.handoff_context,
    );
    let mut args = vec!["-p".to_string()];
    args.extend(SYNTHETIC_ISOLATION_ARGS.iter().map(ToString::to_string));
    if let Some(token) = clean_resume {
        args.extend(["--resume".to_string(), token.to_string()]);
    }
    if let Some(model) = request.model {
        args.extend(["--model".to_string(), model.to_string()]);
    }
    TurnTransport::OneShotCli {
        spawn: ProcessSpec {
            input: Some(input),
            args,
            env: request.account_env.env.clone(),
            env_remove: request.account_env.env_remove.clone(),
            login_guard: LoginDirGuard::for_turn(provider, request.isolation, true),
            settings_at: None,
            write_boundary: Default::default(),
        },
        dialect: StreamDialect::ClaudeStreamJson,
        startup_timeout: StartupTimeout::Standard,
        interactive_control: None,
    }
}

impl SetupProbe for SyntheticAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        probe_installed(&Self::DESCRIPTOR, env, "unknown", "세션 시작 시 확인")
    }
}

impl ModelDiscoverer for SyntheticAdapter {
    async fn discover(
        &self,
        _ctx: &DiscoveryContext<'_>,
    ) -> Result<crate::model_discovery::DiscoveryBatch, crate::model_discovery::DiscoveryFailure>
    {
        Ok(crate::model_discovery::DiscoveryBatch::from_models(vec![
            only_model(SYNTHETIC_MODEL_ID, "Synthetic 1"),
        ]))
    }
}

impl QuotaProbe for SyntheticAdapter {
    async fn probe_quota(
        &self,
        _data_dir: &Path,
        _home: &Path,
        _env_path: Option<&str>,
        _account: Option<&Value>,
    ) -> Option<Vec<CliRateLimitWindow>> {
        None
    }
}

fn probe_installed(
    desc: &'static ProviderDescriptor,
    env: &SetupProbeEnv,
    state: &str,
    message: &str,
) -> SetupCheck {
    let started = Instant::now();
    let mut check = base_provider_check(desc);
    let Some(bin) = locate_provider_binary(desc, env, &mut check, started) else {
        return check;
    };
    check.installed = true;
    check.executable_path = Some(bin.display().to_string());
    check.state = state.to_string();
    check.message = message.to_string();
    check.duration_ms = elapsed_ms(started);
    check
}

fn only_model(id: &str, display_name: &str) -> Value {
    json!({
        "id": id,
        "resolvedId": id,
        "displayName": display_name,
        "isDefault": true,
        "efforts": [],
    })
}

impl ProviderAdapter for SyntheticLocalAdapter {
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport = OrchestrationTransport::StreamJson;
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Unavailable,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::None,
            can_disable_native: false,
            scoped_mcp: false,
        };
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: LOCAL_REGISTRATION.id,
        aliases: LOCAL_REGISTRATION.aliases,
        binary_name: "synthetic-local-cli",
        display_name: LOCAL_REGISTRATION.display_name,
        setup: SetupSpec {
            label: LOCAL_REGISTRATION.display_name,
            subtitle: "시험용 로컬 모델",
            install: InstallHint {
                command: "synthetic-local-cli install",
                docs_url: None,
            },
            login_command: "",
            login_args: &[],
            local_login_interaction: None,
            remote_login_args: &[],
            remote_login_interaction: None,
            login_verification: LoginVerification::NotRequired,
            legacy_account_aliases: LOCAL_REGISTRATION.legacy_account_aliases,
            oauth_origins: &[],
            device_verification_origins: &[],
            sdk_required: false,
        },
        limit_scope: LOCAL_REGISTRATION.limit_scope,
        config_root: None,
        team: crate::providers::team_records::TeamSpec::NONE,
        login_store: None,
        account_env: AccountEnvSpec {
            catalog_env_prefixes: &[],
            profile_dir: ProfileDirEnv::Custom(""),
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
        capabilities: Capabilities {
            af_coding_delegation: false,
            usage_mode: LOCAL_REGISTRATION.usage_mode,
            usage_tokens: LOCAL_REGISTRATION.usage_tokens,
            ..WITH_LOGIN.capabilities
        },
        cli_update: CliUpdateSpec {
            managed_local_cli: LOCAL_REGISTRATION.managed_local_cli,
            ..WITH_LOGIN.cli_update
        },
        ..WITH_LOGIN
    };

    async fn check_post_update_account_auth(
        &self,
        _input: super::PostUpdateAuthCheckInput,
    ) -> crate::provider_update_auto::AccountAuthCheckState {
        crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
            reason_code: "account_auth_check_unavailable".to_string(),
        }
    }

    fn resolve_model_orchestration(
        &self,
        query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        resolve_model_orchestration_from_table(
            &[],
            query,
            Self::ORCHESTRATION_TRANSPORT,
            is_synthetic_orchestration_alias,
        )
    }
}

impl PermissionMapping for SyntheticLocalAdapter {
    type Plan = ();

    fn permission_plan(&self, _permission: ResolvedPermission) {}
}

impl TurnLauncher for SyntheticLocalAdapter {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        launch_without_tools(SupportedProvider::SyntheticLocal, request)
    }
}

impl SetupProbe for SyntheticLocalAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        probe_installed(&Self::DESCRIPTOR, env, "ok", "로그인 없이 사용")
    }
}

impl ModelDiscoverer for SyntheticLocalAdapter {
    async fn discover(
        &self,
        _ctx: &DiscoveryContext<'_>,
    ) -> Result<crate::model_discovery::DiscoveryBatch, crate::model_discovery::DiscoveryFailure>
    {
        Ok(crate::model_discovery::DiscoveryBatch::from_models(vec![
            only_model(SYNTHETIC_LOCAL_MODEL_ID, "Synthetic Local 1"),
        ]))
    }
}

impl QuotaProbe for SyntheticLocalAdapter {
    async fn probe_quota(
        &self,
        _data_dir: &Path,
        _home: &Path,
        _env_path: Option<&str>,
        _account: Option<&Value>,
    ) -> Option<Vec<CliRateLimitWindow>> {
        None
    }
}

#[cfg(feature = "test-support")]
pub(crate) async fn discover_models_for_test(
    provider: SupportedProvider,
    ctx: &DiscoveryContext<'_>,
) -> Result<crate::model_discovery::DiscoveryBatch, crate::model_discovery::DiscoveryFailure> {
    if provider == SupportedProvider::Synthetic {
        SyntheticAdapter.discover(ctx).await
    } else if provider == SupportedProvider::SyntheticLocal {
        SyntheticLocalAdapter.discover(ctx).await
    } else {
        Err(crate::model_discovery::DiscoveryFailure::classify(format!(
            "discover_models_for_test only supports synthetic providers, got {}",
            provider.id()
        )))
    }
}
