//! Test-only fourth provider. It proves that one registration row and one adapter are enough to
//! reach a first answer, and it is compiled only with the `synthetic-provider` feature.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Instant;

use af_protocol::providers::{ProviderId, ProviderRegistration};
use serde_json::{Value, json};

use crate::providers::drivers::frame_prompt;
use crate::providers::{
    AccountEnvSpec, ApiKeyEnv, BotRouting, Capabilities, CliUpdateSpec, DiscoveryContext,
    InstallHint, InstructionChannel, InstructionPolicy, LoginVerification, ModelDiscoverer,
    ModelPolicy, ModelRefreshPolicy, PermissionMapping, ProcessSpec, ProfileDirEnv,
    ProviderAdapter, ProviderDescriptor, QuotaProbe, QuotaRefreshPolicy, ReadOnlySupport,
    ResolvedPermission, SetupProbe, SetupSpec, StartupTimeout, StreamDialect,
    StructuredProgressSupport, TurnLauncher, TurnOutput, TurnRequest, TurnSpec, TurnTransport,
    VisualDecisionSupport,
};
use crate::session_runner::CliRateLimitWindow;
use crate::setup_status::{
    SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms, locate_provider_binary,
};

pub const SYNTHETIC_MODEL_ID: &str = "synthetic-1";
pub const SYNTHETIC_ISOLATION_ARGS: &[&str] = &["--no-tools"];

/// Adapter for a provider that exists only in tests.
pub struct SyntheticAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Synthetic.registration();

impl ProviderAdapter for SyntheticAdapter {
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
            login_verification: LoginVerification::DeferredToSession,
            legacy_account_aliases: &[],
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::FirstTurnPrompt,
            handoff_on_resume: false,
            reports_compaction: false,
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::BackgroundStale,
            reasoning_effort: false,
            visual_decision: VisualDecisionSupport::Unsupported,
        },
        quota_refresh: QuotaRefreshPolicy::NotTracked,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        cli_sync: None,
        config_root: None,
        login_store: None,
        account_env: AccountEnvSpec {
            profile_dir: ProfileDirEnv::Custom("SYNTHETIC_HOME"),
            subscription_env_removals: &[],
            isolated_only_subscription_removals: &[],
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
            af_coding_delegation: false,
            text_only_one_shot: false,
            supports_isolated_bot_resume: false,
            read_only: ReadOnlySupport::Native,
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: StructuredProgressSupport::Unsupported,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            live_tool_approval: false,
            interactive_question: false,
            subagent_stop: false,
            history_hide: false,
            hooks: false,
            skill_switches: false,
        },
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
}

impl PermissionMapping for SyntheticAdapter {
    type Plan = ();

    fn permission_plan(&self, _permission: ResolvedPermission) {}
}

impl TurnLauncher for SyntheticAdapter {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        let mut args = vec![
            "-p".to_string(),
            frame_prompt(
                request.prompt,
                request.instructions.as_deref(),
                request.handoff_context,
            ),
        ];
        args.extend(SYNTHETIC_ISOLATION_ARGS.iter().map(ToString::to_string));
        if let Some(token) = request.resume_token {
            args.extend(["--resume".to_string(), token.to_string()]);
        }
        if let Some(model) = request.model {
            args.extend(["--model".to_string(), model.to_string()]);
        }
        TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                args,
                env: BTreeMap::new(),
                env_remove: Vec::new(),
            },
            dialect: StreamDialect::ClaudeStreamJson,
            startup_timeout: StartupTimeout::Standard,
            interactive_control: None,
        }
    }
}

impl SetupProbe for SyntheticAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        let started = Instant::now();
        let desc = &Self::DESCRIPTOR;
        let mut check = base_provider_check(desc);
        let Some(bin) = locate_provider_binary(desc, env, &mut check, started) else {
            return check;
        };
        check.installed = true;
        check.executable_path = Some(bin.display().to_string());
        check.state = "unknown".to_string();
        check.message = "세션 시작 시 확인".to_string();
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for SyntheticAdapter {
    async fn discover(&self, _ctx: &DiscoveryContext<'_>) -> Result<Vec<Value>, String> {
        Ok(vec![json!({
            "id": SYNTHETIC_MODEL_ID,
            "resolvedId": SYNTHETIC_MODEL_ID,
            "displayName": "Synthetic 1",
            "isDefault": true,
            "efforts": [],
        })])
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
