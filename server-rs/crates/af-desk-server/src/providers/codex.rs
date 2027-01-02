use std::collections::HashSet;
use std::path::Path;
use std::process::Stdio;
use std::time::{Duration, Instant};

use http::StatusCode;

use serde_json::{Map, Value, json};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::chat_attachments::{append_attachments_prompt_block, collect_attachment_parent_dirs};
use crate::cli_output::{
    extract_codex_item_tool_event, extract_preformatted_activity_events, parse_generic_rate_limits,
    upsert_rate_limit_entry,
};
use crate::cli_turn_types::{
    CliRateLimitWindow, CliUsageSnapshot, ParsedCliOutput, ToolProfile, TurnPermissionPolicy,
    UsageReport,
};
use crate::mcp_http::READONLY_BRIEF_TOKEN_ENV_VAR;
use crate::model_discovery::{
    CODEX_MAX_PAGES, ChildDiscoveryEnv, DISCOVERY_TIMEOUT, DiscoveryBatch, DiscoveryFailure,
    DiscoveryReader, MAX_DISCOVERY_ITEMS, OmittedModelCollector, OmittedModelReason,
    apply_child_discovery_env, non_empty_str, read_discovery_json_line_matching,
    read_json_line_matching, resolve_discovery_binary, run_discovery_rpc, subscription_child_env,
    terminate_child, validate_discovered_model_id,
};
use crate::providers::drivers::{
    extract_codex_item_text, frame_prompt, is_safe_effort_token, is_safe_service_tier_token,
    json_f64, json_i64, json_object_has_error_signal, non_empty_trimmed, normalize_service_tier_id,
};
use crate::providers::login_dirs::{LoginDirGuard, LoginDirRule};
use crate::providers::{
    AccountEnvSpec, AccountRuntimeEnv, ApiKeyEnv, BotRouting, Capabilities, CliSyncSpec,
    CliUpdateSpec, ConfigRootSpec, DiscoveryContext, ExternalMcpAttachment, InstallHint,
    InstructionChannel, InstructionPolicy, IsolationScope, LoginVerification, ModelDiscoverer,
    ModelOrchestrationEntry, ModelOrchestrationQuery, ModelPolicy, ModelRefreshPolicy,
    OrchestrationTransport, PermissionMapping, ProcessSpec, ProfileDirEnv, ProviderAdapter,
    ProviderDescriptor, QuotaProbe, QuotaRefreshPolicy, ResolvedPermission, SetupProbe, SetupSpec,
    StartupTimeout, StreamDialect, SubscriptionGuard, SupportedProvider, TurnLauncher, TurnOutput,
    TurnRequest, TurnSpec, TurnTransport, VisualDecisionSupport,
    resolve_model_orchestration_from_table,
};
use crate::setup_status::{
    SetupCheck, SetupProbeEnv, base_provider_check, contains_ascii_ci, elapsed_ms, fix_cmd,
    format_run_detail, locate_provider_binary, parse_codex_login, parse_version, run_cli_command,
};
pub use crate::turn_files::FileEvidence;
use af_protocol::pm_delegation::OrchestrationCapability;
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};

pub const CODEX_SESSION_ISOLATION_ARGS: &[&str] = &[
    "--disable",
    "browser_use",
    "--disable",
    "browser_use_external",
    "--disable",
    "browser_use_full_cdp_access",
    "--disable",
    "in_app_browser",
    "--disable",
    "computer_use",
    "--disable",
    "plugins",
    "--disable",
    "remote_plugin",
    "--disable",
    "apps",
    "--disable",
    "skill_search",
    "--disable",
    "skill_mcp_dependency_install",
    "--enable",
    "skip_host_skill_discovery",
    "-c",
    "mcp_servers={}",
    "-c",
    "plugins={}",
    "-c",
    r#"skills.config=[{name="ego-browser",enabled=false},{name="orchestration",enabled=false},{name="herdr",enabled=false}]"#,
];

pub const CODEX_AF_WORKER_ISOLATION_ARGS: &[&str] = CODEX_SESSION_ISOLATION_ARGS;

pub const CODEX_BOT_ISOLATION_ARGS: &[&str] = &[
    "--ephemeral",
    "--ignore-user-config",
    "--ignore-rules",
    "--disable",
    "hooks",
    "-c",
    "approval_policy=\"never\"",
    "-c",
    "skills.bundled.enabled=false",
    "--",
];

const CODEX_NO_TOOLS_ARGS: &[&str] = &[
    "-c",
    "features.view_image=false",
    "-c",
    "features.image_generation=false",
    "-c",
    "agents.enabled=false",
    "-c",
    "features.multi_agent_v2=false",
];

const CODEX_NO_SHELL_ARGS: &[&str] = &[
    "-c",
    "features.shell_tool=false",
    "-c",
    "features.unified_exec=false",
];

const CODEX_NO_WEB_SEARCH_ARGS: &[&str] = &["-c", "web_search=\"disabled\""];

fn codex_no_tools_args(
    request: &TurnRequest<'_>,
    web_search_granted: bool,
) -> impl Iterator<Item = String> {
    let no_tools = request.permission.profile() == ToolProfile::NoTools;
    [
        (no_tools, CODEX_NO_TOOLS_ARGS),
        (no_tools, CODEX_NO_SHELL_ARGS),
        (no_tools && !web_search_granted, CODEX_NO_WEB_SEARCH_ARGS),
    ]
    .into_iter()
    .filter(|(applies, _)| *applies)
    .flat_map(|(_, args)| args.iter().map(|arg| (*arg).to_string()))
}

fn read_codex_flag_value<'a>(
    args: &'a [String],
    index: usize,
    names: &[&str],
) -> Option<(&'a str, usize)> {
    let token = args.get(index)?;
    for name in names {
        if token == name {
            let value = args.get(index + 1)?;
            return Some((value.as_str(), index + 1));
        }
        if let Some(rest) = token.strip_prefix(name)
            && let Some(value) = rest.strip_prefix('=')
        {
            return Some((value, index));
        }
    }
    None
}

fn unquote_codex_toml_string(raw: &str) -> &str {
    let trimmed = raw.trim();
    if trimmed.len() >= 2
        && ((trimmed.starts_with('"') && trimmed.ends_with('"'))
            || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
    {
        return &trimmed[1..trimmed.len() - 1];
    }
    trimmed
}

pub fn codex_exec_args_non_interactive(exec_args: &[String]) -> bool {
    let mut non_interactive = false;
    let mut i = 0usize;
    while i < exec_args.len() {
        let tok = exec_args[i].as_str();
        if tok == "--dangerously-bypass-approvals-and-sandbox" {
            non_interactive = true;
            i += 1;
            continue;
        }
        if let Some((val, next)) =
            read_codex_flag_value(exec_args, i, &["--ask-for-approval", "-a"])
        {
            non_interactive = val.trim() == "never";
            i = next + 1;
            continue;
        }
        if let Some((kv, next)) = read_codex_flag_value(exec_args, i, &["--config", "-c"]) {
            if let Some((key, val)) = kv.split_once('=')
                && key.trim() == "approval_policy"
            {
                non_interactive = unquote_codex_toml_string(val) == "never";
            }
            i = next + 1;
            continue;
        }
        i += 1;
    }
    non_interactive
}

/// Class B deletable string-matching fallback for Codex missing-session detection.
///
/// Unship Trigger: remove when Codex CLI emits structured machine-readable `session_not_found` error codes.
pub mod session_not_found_class_b {
    /// Environment variable that disables Class B optional harnesses when set to `"1"`.
    pub const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";

    /// Normalized substring signatures emitted when a Codex resume target thread is missing or expired.
    pub const CODEX_SESSION_NOT_FOUND_SIGNATURES: &[&str] = &[
        "no rollout found for thread id",
        "thread not found",
        "session not found",
        "rollout not found",
    ];

    /// Returns `true` when `AFDESK_B_OFF=1` disables the Class B string-matching fallback.
    pub fn is_class_b_off_value(raw: Option<&str>) -> bool {
        raw.is_some_and(|v| v.trim() == "1")
    }

    fn is_class_b_off() -> bool {
        is_class_b_off_value(std::env::var(CLASS_B_OFF_ENV).ok().as_deref())
    }

    fn normalize_ascii_ws_lower(raw: &str) -> String {
        let mut out = String::with_capacity(raw.len());
        for word in raw.split_whitespace() {
            if !out.is_empty() {
                out.push(' ');
            }
            for ch in word.chars() {
                out.push(ch.to_ascii_lowercase());
            }
        }
        out
    }

    /// Evaluates Codex missing-session string signatures with an explicit Class B disable flag.
    pub fn matches_with_class_b_flag(
        stdout: &str,
        stderr: &str,
        signatures: &[&str],
        class_b_disabled: bool,
    ) -> bool {
        if class_b_disabled {
            return false;
        }
        let stdout_norm = normalize_ascii_ws_lower(stdout);
        let stderr_norm = normalize_ascii_ws_lower(stderr);
        signatures.iter().any(|sig| {
            let needle = normalize_ascii_ws_lower(sig);
            !needle.is_empty() && (stdout_norm.contains(&needle) || stderr_norm.contains(&needle))
        })
    }

    /// Matches Codex missing-session error signatures unless `AFDESK_B_OFF=1` is set.
    pub fn matches_codex_session_not_found_signature(
        stdout: &str,
        stderr: &str,
        signatures: &[&str],
    ) -> bool {
        matches_with_class_b_flag(stdout, stderr, signatures, is_class_b_off())
    }
}

pub use session_not_found_class_b::{
    CODEX_SESSION_NOT_FOUND_SIGNATURES, matches_codex_session_not_found_signature,
};

/// Codex CLI permission plan resolved from `ResolvedPermission`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodexPermissionPlan {
    pub read_only_sandbox: bool,
    pub extra_args: Vec<String>,
}

impl CodexPermissionPlan {
    /// Materializes CLI flags for either a fresh `codex exec` or `codex exec resume` invocation.
    pub fn into_args(self, is_resume: bool) -> Vec<String> {
        let mut args = Vec::new();
        if self.read_only_sandbox {
            if is_resume {
                args.push("-c".to_string());
                args.push("sandbox_mode=\"read-only\"".to_string());
            } else {
                args.push("--sandbox".to_string());
                args.push("read-only".to_string());
            }
        }
        args.extend(self.extra_args);
        args
    }
}

/// Adapter implementation for the `codex` provider CLI.
pub struct CodexAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Codex.registration();
const CODEX_ORCHESTRATION_DESCRIPTORS: &[ModelOrchestrationEntry] = &[];

fn is_codex_orchestration_alias(raw: &str) -> bool {
    matches!(raw.to_ascii_lowercase().as_str(), "default" | "auto")
}

pub const CODEX_INSTALL_METHODS: &[super::CliInstallMethodSpec] = &[
    super::CliInstallMethodSpec {
        method: super::CliInstallMethod::Npm,
        version_source: super::OfficialVersionSource::NpmRegistry {
            package: "@openai/codex",
            github_release_repo: Some(("openai", "codex", &["rust-v", "v"])),
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("0.1.0"),
        max_compatible_major: None,
    },
    super::CliInstallMethodSpec {
        method: super::CliInstallMethod::Native,
        version_source: super::OfficialVersionSource::GithubReleases {
            owner: "openai",
            repo: "codex",
            tag_prefixes: &["rust-v", "v"],
        },
        channel: "stable",
        self_update_supported: true,
        update_argv: &["update"],
        min_compatible_version: Some("0.1.0"),
        max_compatible_major: None,
    },
    super::CliInstallMethodSpec {
        method: super::CliInstallMethod::Homebrew,
        version_source: super::OfficialVersionSource::GithubReleases {
            owner: "openai",
            repo: "codex",
            tag_prefixes: &["rust-v", "v"],
        },
        channel: "stable",
        self_update_supported: false,
        update_argv: &[],
        min_compatible_version: Some("0.1.0"),
        max_compatible_major: None,
    },
];

impl ProviderAdapter for CodexAdapter {
    const RUNTIME_SAFE_ARGS: &'static [super::runtime_settings::AllowedArgRule] = &[
        super::runtime_settings::AllowedArgRule::Enum("--color", &["always", "never", "auto"]),
        super::runtime_settings::AllowedArgRule::Bool("--skip-git-repo-check"),
    ];
    const MCP_CALL_DEADLINE: super::McpCallDeadline =
        super::McpCallDeadline::Configured(super::mcp_call_deadline::LONG_SESSION_MCP_CALL_LIMIT);
    const REQUIRES_PM_DELEGATION_ISOLATION_RESEED: bool = true;
    const TEXT_ONLY_ONE_SHOT_EFFORT: Option<&'static str> = Some("low");
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport =
        OrchestrationTransport::AppServerJsonRpc;
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Available,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };
    const ACCOUNT_CAPABILITIES: af_protocol::ProviderAccountCapabilities =
        af_protocol::ProviderAccountCapabilities {
            official_login: true,
            identity_verification: true,
            isolated_multi_profile: true,
            individual_logout: true,
            concurrent_multi_account: true,
            per_account_usage_source: true,
            latest_version_check: true,
            opt_in_auto_update: false,
        };
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: REGISTRATION.id,
        aliases: REGISTRATION.aliases,
        binary_name: "codex",
        display_name: REGISTRATION.display_name,
        setup: SetupSpec {
            label: "Codex",
            subtitle: "OpenAI 구독 CLI",
            install: InstallHint {
                command: "npm install -g @openai/codex",
                docs_url: None,
            },
            login_command: "codex login",
            login_args: &["login"],
            local_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostBrowser,
            ),
            remote_login_args: &["login", "--device-auth"],
            remote_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::DeviceCode,
            ),
            login_verification: LoginVerification::CliStatusCommand,
            legacy_account_aliases: REGISTRATION.legacy_account_aliases,
            oauth_origins: &[super::OAuthOriginSpec {
                host: "auth.openai.com",
                path_prefix: "/oauth/authorize",
            }],
            device_verification_origins: &[
                super::OAuthOriginSpec {
                    host: "auth.openai.com",
                    path_prefix: "/codex/device",
                },
                super::OAuthOriginSpec {
                    host: "auth.openai.com",
                    path_prefix: "/device",
                },
            ],
            sdk_required: false,
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::FirstTurnPrompt,
            handoff_on_resume: false,
            reports_compaction: super::CompactionReporting::Native,
            session_self_read_root_files: &["AGENTS.override.md", "AGENTS.md"],
            bot_self_read_root_files: &["AGENTS.override.md", "AGENTS.md"],
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::BackgroundStale,
            reasoning_effort: true,
            strict_live_effort_validation: false,
            visual_decision: VisualDecisionSupport::EveryModel,
            boxing_decision: VisualDecisionSupport::Unsupported,
        },
        quota_refresh: QuotaRefreshPolicy::AutomaticProbe,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        cli_sync: Some(CliSyncSpec {
            user_dir: ".codex",
            file_name: "AGENTS.md",
            project_legacy_file: Some("AGENTS.md"),
        }),
        config_root: Some(ConfigRootSpec {
            dir: ".codex",
            write_root: ConfigWriteRoot::Codex,
            blocked_files: &["auth.json"],
            editable_files: &[],
        }),
        team: crate::providers::codex_team::TEAM,
        login_store: None,
        login_dir_rule: LoginDirRule::Argv(crate::providers::codex_login_dirs::deny_login_dirs),
        account_env: AccountEnvSpec {
            catalog_env_prefixes: &["OPENAI_", "CODEX_"],
            profile_dir: ProfileDirEnv::CodexHome,
            isolated_extra_env: &[],
            subscription_env_removals: &[
                "OPENAI_API_KEY",
                "OPENAI_BASE_URL",
                "OPENAI_API_BASE",
                "CODEX_API_KEY",
            ],
            isolated_only_subscription_removals: &[],
            subscription_guard: SubscriptionGuard::Off,
            api_key: ApiKeyEnv {
                api_key_var: "OPENAI_API_KEY",
                base_url_var: Some("OPENAI_BASE_URL"),
                clear_vars_without_endpoint: &["OPENAI_BASE_URL"],
                always_clear_vars: &["OPENAI_API_BASE"],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::CodexAppServer,
            output: TurnOutput::Stream(StreamDialect::CodexJsonl),
        },
        capabilities: Capabilities {
            room_routing: BotRouting::DeskMcpTools,
            bot_routing: BotRouting::ResponseTags,
            auto_fallback: true,
            auto_fallback_priority: Some(1),
            af_coding_delegation: true,
            text_only_one_shot: true,
            display_only_text: None,
            supports_isolated_bot_resume: REGISTRATION.supports_isolated_bot_resume,
            supports_session_continuation: true,
            read_only: crate::providers::ReadOnlySupport::Native,
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: crate::providers::StructuredProgressSupport::Supported,
            live_subagent_stream: crate::providers::StructuredProgressSupport::Supported,
            deliver_now: false,
            live_tool_approval: true,
            auto_edit_tool_approval: true,
            interactive_question: false,
            subagents: true,
            fork_handoff: true,
            images: true,
            plan_mode: true,
            subagent_stop: false,
            history_hide: true,
            hooks: true,
            mcp_transport: super::SkillTransport::Stdio,
            skills_mcp: true,
            session_work_tools_mcp: true,
            skill_switches: true,
            mcp_sse: super::McpSseSupport::ServerRelay,
            forbids_supervised_mutating_mcp: true,
            config_dir_override: true,
            cli_memory: crate::providers::CliMemory::NeverSaves,
        },
        af_worker: super::AfWorkerSpec {
            exec_args: super::WorkerExecArgs {
                workspace_auto: &[
                    "-c",
                    "sandbox_mode=\"workspace-write\"",
                    "-c",
                    "approval_policy=\"never\"",
                ],
                full_bypass: &["--dangerously-bypass-approvals-and-sandbox"],
            },
            managed_cost_unobserved: true,
            model_flag: Some("-m"),
            effort_arg: super::EffortArgFormat::TomlConfig("model_reasoning_effort"),
            non_interactive_exec_args: codex_exec_args_non_interactive,
        },
        isolation_args: super::IsolationArgs {
            session: CODEX_SESSION_ISOLATION_ARGS,
            bot_extra: CODEX_BOT_ISOLATION_ARGS,
            af_worker: CODEX_AF_WORKER_ISOLATION_ARGS,
        },
        skills: super::SkillSpec {
            user_dir: Some(".codex/skills"),
            extra_user_dirs: &[".agents/skills"],
            project_dir: Some(".agents/skills"),
            user_command_dirs: &[],
            project_command_dirs: &[],
            subagent_dir: Some(".codex/agents"),
            subagent_format: super::SubagentFormat::Toml,
            override_store: Some(super::SkillOverrideStore::ConfigToml),
        },
        hooks: super::HookSpec {
            sources: &[
                super::HookSourceSpec {
                    scope: super::HookSourceScope::User,
                    path: super::HookSourcePath::File(".codex/hooks.json"),
                    format: super::HookFormat::SettingsHooksJson,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::User,
                    path: super::HookSourcePath::File(".codex/config.toml"),
                    format: super::HookFormat::ConfigToml,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::Project,
                    path: super::HookSourcePath::File(".codex/hooks.json"),
                    format: super::HookFormat::SettingsHooksJson,
                },
            ],
        },
        unrecorded_worker: false,
        cli_update: CliUpdateSpec {
            managed_local_cli: REGISTRATION.managed_local_cli,
            latest_version_check: true,
            opt_in_auto_update: false,
            update_argv: &["update"],
            disable_auto_update_env: None,
            latest_version_source: Some("https://registry.npmjs.org/@openai/codex/latest"),
            install_methods: CODEX_INSTALL_METHODS,
        },
    };

    const MARKS_STALE_ON_PROBE_FAILURE: bool = true;

    async fn probe_subscription_account_for_route(
        &self,
        input: &super::RouteSubscriptionProbeInput<'_>,
    ) -> Option<super::RouteSubscriptionProbeOutcome> {
        let desc = &Self::DESCRIPTOR;
        let Some(bin) = crate::setup_status::find_executable(desc.binary_name, input.env) else {
            return Some(super::RouteSubscriptionProbeOutcome {
                snapshot: crate::provider_secrets_store::AccountProbeSnapshot::not_connected(Some(
                    format!("{} CLI가 설치되지 않았습니다", desc.display_name),
                )),
                should_persist: true,
            });
        };
        let out = super::codex_auth::probe_codex_account_for_route(
            super::codex_auth::CodexRouteProbeInput {
                bin: &bin,
                data_dir: input.data_dir,
                account: input.account,
                profile_dir: input.profile_dir,
                probe_env: input.env,
                previous_snapshot: input.previous_snapshot,
                quota_status: input.quota_status,
                refresh_token: input.refresh_token,
            },
        )
        .await;
        Some(super::RouteSubscriptionProbeOutcome {
            snapshot: out.snapshot,
            should_persist: out.should_persist,
        })
    }

    async fn acquire_logout_guard(
        &self,
        data_dir: &Path,
        account_id: &str,
    ) -> super::AccountLogoutGuard {
        super::AccountLogoutGuard::holding(
            super::codex_auth::global_codex_coordinator()
                .lock_account_for_logout(data_dir, account_id)
                .await,
        )
    }

    async fn logout_account_for_route(
        &self,
        req: &super::RouteAccountLogoutRequest<'_>,
    ) -> super::RouteAccountLogoutOutcome {
        let Some(bin) =
            crate::setup_status::find_executable(Self::DESCRIPTOR.binary_name, req.probe_env)
        else {
            return super::RouteAccountLogoutOutcome::Unsupported(
                "Codex CLI가 설치되지 않아 개별 로그아웃을 실행할 수 없습니다".to_string(),
            );
        };
        let codex_req = super::codex_auth::CodexProbeRequest {
            bin: &bin,
            data_dir: req.data_dir,
            account_id: req.account_id,
            isolated: req.isolated,
            profile_dir: req.profile_dir,
            probe_env: req.probe_env,
            previous_bound: None,
        };
        let Some(exclusive_guard) = req
            .guard
            .downcast_ref::<super::codex_auth::CodexAccountExclusiveGuard>()
        else {
            return super::RouteAccountLogoutOutcome::Failed {
                status: http::StatusCode::INTERNAL_SERVER_ERROR,
                code: "account_logout_failed",
                message: "Missing exclusive Codex logout guard".to_string(),
            };
        };
        match super::codex_auth::global_codex_coordinator()
            .logout_account_with_lock(&codex_req, exclusive_guard)
            .await
        {
            Ok(result) => super::RouteAccountLogoutOutcome::LoggedOut {
                auth_generation: Some(result.auth_generation),
                snapshot: Box::new(crate::provider_secrets_store::AccountProbeSnapshot {
                    auth_state: "needs_login".to_string(),
                    last_checked_at: af_desk_db::write::now_iso(),
                    error_message: Some(
                        "Codex 로그아웃이 완료되었습니다. 다시 로그인하세요".to_string(),
                    ),
                    verification_state: Some(result.verification_state.as_str().to_string()),
                    isolation_status: Some(
                        super::codex_auth::CodexIsolationStatus::IsolatedVerified
                            .as_str()
                            .to_string(),
                    ),
                    identity_source: Some(
                        super::codex_auth::CodexIdentitySource::None
                            .as_str()
                            .to_string(),
                    ),
                    auth_generation: Some(result.auth_generation),
                    failure_class: Some(
                        super::codex_auth::CodexAuthFailureClass::CliAuthExpired
                            .as_str()
                            .to_string(),
                    ),
                    ..crate::provider_secrets_store::AccountProbeSnapshot::default()
                }),
            },
            Err(super::codex_auth::CodexLogoutError::Unsupported(msg)) => {
                super::RouteAccountLogoutOutcome::Unsupported(msg)
            }
            Err(super::codex_auth::CodexLogoutError::Failed(msg)) => {
                super::RouteAccountLogoutOutcome::Failed {
                    status: http::StatusCode::BAD_GATEWAY,
                    code: "account_logout_failed",
                    message: msg,
                }
            }
        }
    }

    async fn preflight_turn_account(
        &self,
        data_dir: &Path,
        account_id: Option<&str>,
    ) -> Result<Option<i64>, (&'static str, String)> {
        super::codex_auth::preflight_codex_turn_account(data_dir, account_id)
            .await
            .map(|preflight| Some(preflight.started_generation))
    }

    fn reconcile_turn_error(
        &self,
        data_dir: &Path,
        account_id: Option<&str>,
        started_generation: i64,
        code: &'static str,
        message: &str,
    ) -> (&'static str, String) {
        let rec = super::codex_auth::reconcile_codex_turn_error(
            data_dir,
            account_id,
            started_generation,
            code,
            message,
        );
        if rec.persist_needs_login
            && let (Some(acct_id), Some(snap)) = (account_id, rec.updated_snapshot.as_ref())
        {
            crate::account_selection::persist_probe_entry(data_dir, acct_id, snap);
        }
        (rec.code, rec.message)
    }

    fn apply_pm_delegation_isolation(&self, mut transport: TurnTransport) -> TurnTransport {
        if let TurnTransport::OneShotCli { spawn, .. } = &mut transport {
            let has_agents_off = spawn
                .args
                .windows(2)
                .any(|w| w == ["-c", "agents.enabled=false"]);
            let has_v2_off = spawn
                .args
                .windows(2)
                .any(|w| w == ["--disable", "multi_agent_v2"]);
            let mut extra = Vec::new();
            if !has_agents_off {
                extra.push("-c".to_string());
                extra.push("agents.enabled=false".to_string());
            }
            if !has_v2_off {
                extra.push("--disable".to_string());
                extra.push("multi_agent_v2".to_string());
            }
            if !extra.is_empty() {
                let insert_at = CODEX_SESSION_ISOLATION_ARGS
                    .last()
                    .and_then(|last| spawn.args.iter().position(|a| a == last))
                    .map(|idx| idx + 1)
                    .or_else(|| spawn.args.iter().position(|a| a == "-" || a == "--"))
                    .unwrap_or(spawn.args.len());
                spawn.args.splice(insert_at..insert_at, extra);
            }
        }
        transport
    }

    fn format_headless_worker_args(
        &self,
        args: &mut Vec<String>,
        input: Option<String>,
        exec_args: &[String],
    ) -> Result<(), &'static str> {
        if let Some(text) = input {
            args.pop();
            args.push(text);
        }
        let exec_pos = args.iter().position(|arg| arg == "exec").unwrap_or(0);
        args.splice(exec_pos..exec_pos, exec_args.iter().cloned());
        Ok(())
    }

    fn headless_worker_session_id(&self, event: &Value) -> Option<String> {
        (event["type"] == "thread.started")
            .then(|| non_empty_trimmed(event.get("thread_id")))
            .flatten()
    }

    async fn check_post_update_account_auth(
        &self,
        input: super::PostUpdateAuthCheckInput,
    ) -> crate::provider_update_auto::AccountAuthCheckState {
        let run = crate::setup_status::run_account_cli_command(
            &input.bin,
            &["login", "status"],
            &input.probe_env,
            &input.extra_env,
            &input.env_remove,
            input.profile_env_key,
        )
        .await;
        if run.timed_out {
            return crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "codex_login_status_timeout".to_string(),
            };
        }
        let combined = format!("{}\n{}", run.stdout, run.stderr);
        let parsed = crate::setup_status::parse_codex_login(run.code, &combined);
        let lower = combined.to_ascii_lowercase();
        if parsed.logged_in {
            crate::provider_update_auto::AccountAuthCheckState::Authenticated { identity: None }
        } else if lower.contains("not logged in")
            || lower.contains("login required")
            || lower.contains("please login")
        {
            crate::provider_update_auto::AccountAuthCheckState::Unauthenticated
        } else {
            crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "codex_login_status_failed".to_string(),
            }
        }
    }

    fn resolve_model_orchestration(
        &self,
        query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        resolve_model_orchestration_from_table(
            CODEX_ORCHESTRATION_DESCRIPTORS,
            query,
            Self::ORCHESTRATION_TRANSPORT,
            is_codex_orchestration_alias,
        )
    }

    fn build_login_command_payload(
        &self,
        account_id: &str,
        data_dir: &Path,
        validated_profile_dir: Option<&Path>,
    ) -> Option<Value> {
        let mut payload = super::build_default_login_command_payload(
            &Self::DESCRIPTOR,
            account_id,
            data_dir,
            validated_profile_dir,
        )?;
        if let (Some(pdir), Some(login_command)) = (
            validated_profile_dir,
            Self::DESCRIPTOR.setup.sign_in_command(),
        ) && let Some(obj) = payload.as_object_mut()
        {
            obj.insert(
                "command".to_string(),
                Value::String(super::codex_auth::format_codex_isolated_login_command(
                    pdir,
                    login_command,
                )),
            );
        }
        Some(payload)
    }

    fn clear_account_state(&self, data_dir: &Path, account_id: &str) {
        super::codex_auth::global_codex_coordinator().clear_account_state(data_dir, account_id);
    }

    fn sync_account_auth_generation(
        &self,
        data_dir: &Path,
        account_id: &str,
        auth_generation: i64,
    ) {
        super::codex_auth::global_codex_coordinator().sync_generation(
            data_dir,
            account_id,
            auth_generation,
        );
    }

    async fn probe_account_identity(
        &self,
        ctx: &super::AccountIdentityProbeContext<'_>,
    ) -> super::AccountIdentityProbeOutcome {
        let desc = &Self::DESCRIPTOR;
        let Some(bin) = crate::setup_status::find_executable(desc.binary_name, ctx.probe_env)
        else {
            let snap = crate::provider_secrets_store::AccountProbeSnapshot::not_connected(Some(
                format!("{} CLI가 설치되지 않았습니다", desc.display_name),
            ));
            return super::AccountIdentityProbeOutcome {
                verification_state:
                    crate::account_auth_runtime::AccountVerificationState::Unverified,
                isolation_status: crate::account_auth_runtime::AccountIsolationStatus::Unverified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::None,
                identity_subject: None,
                identity_org: None,
                failure_class: snap
                    .failure_class
                    .as_deref()
                    .and_then(crate::account_auth_runtime::AccountFailureClass::parse),
                error_message: snap.error_message.clone(),
                snapshot: Some(snap),
            };
        };
        let isolated =
            ctx.account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
        if isolated && ctx.profile_dir.is_none() {
            let snap = crate::provider_secrets_store::AccountProbeSnapshot::error(
                "격리된 프로필 경로가 누락되었습니다".to_string(),
            );
            return super::AccountIdentityProbeOutcome {
                verification_state:
                    crate::account_auth_runtime::AccountVerificationState::Unverified,
                isolation_status: crate::account_auth_runtime::AccountIsolationStatus::Unverified,
                identity_source: crate::account_auth_runtime::AccountIdentitySource::None,
                identity_subject: None,
                identity_org: None,
                failure_class: snap
                    .failure_class
                    .as_deref()
                    .and_then(crate::account_auth_runtime::AccountFailureClass::parse),
                error_message: snap.error_message.clone(),
                snapshot: Some(snap),
            };
        }
        let prev_map = crate::provider_secrets_store::read_probes_map(ctx.data_dir);
        let prev_snap = prev_map.get(ctx.account_id);
        let mut snap = super::codex_auth::probe_codex_account_for_route(
            super::codex_auth::CodexRouteProbeInput {
                bin: &bin,
                data_dir: ctx.data_dir,
                account: ctx.account,
                profile_dir: ctx.profile_dir,
                probe_env: ctx.probe_env,
                previous_snapshot: prev_snap,
                quota_status: None,
                refresh_token: false,
            },
        )
        .await
        .snapshot;
        snap.auth_generation = Some(ctx.auth_generation);
        let verification_state = match snap.verification_state.as_deref() {
            Some("verified") => crate::account_auth_runtime::AccountVerificationState::Verified,
            Some("needs_login") => {
                crate::account_auth_runtime::AccountVerificationState::NeedsLogin
            }
            Some("unsupported") => {
                crate::account_auth_runtime::AccountVerificationState::Unsupported
            }
            _ => crate::account_auth_runtime::AccountVerificationState::Unverified,
        };
        let isolation_status = match snap.isolation_status.as_deref() {
            Some("isolated_verified") => {
                crate::account_auth_runtime::AccountIsolationStatus::IsolatedVerified
            }
            Some("host_shared") => crate::account_auth_runtime::AccountIsolationStatus::HostShared,
            Some("unsupported") => crate::account_auth_runtime::AccountIsolationStatus::Unsupported,
            _ => crate::account_auth_runtime::AccountIsolationStatus::Unverified,
        };
        let identity_source = match snap.identity_source.as_deref() {
            Some("official_cli") | Some("cli_status") => {
                crate::account_auth_runtime::AccountIdentitySource::CliStatus
            }
            _ => crate::account_auth_runtime::AccountIdentitySource::None,
        };
        super::AccountIdentityProbeOutcome {
            verification_state,
            isolation_status,
            identity_source,
            identity_subject: snap.identity_subject.clone(),
            identity_org: snap.identity_org.clone(),
            failure_class: snap
                .failure_class
                .as_deref()
                .and_then(crate::account_auth_runtime::AccountFailureClass::parse),
            error_message: snap.error_message.clone(),
            snapshot: Some(snap),
        }
    }
}

impl CodexAdapter {
    fn permission_plan_for_scope(
        &self,
        permission: ResolvedPermission,
        isolation: IsolationScope,
    ) -> CodexPermissionPlan {
        let read_only_sandbox = match permission.profile() {
            ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => true,
            ToolProfile::WriteWorker => {
                permission.policy() == TurnPermissionPolicy::Supervised
                    && isolation != IsolationScope::AfWorker
            }
        };
        let mut extra_args = Vec::new();
        match permission.policy() {
            TurnPermissionPolicy::BotWorkspaceWrite => {
                extra_args.push("-c".to_string());
                extra_args.push("sandbox_mode=\"workspace-write\"".to_string());
                extra_args.push("-c".to_string());
                extra_args.push("approval_policy=\"never\"".to_string());
                extra_args.push("-c".to_string());
                extra_args.push("sandbox_workspace_write.network_access=false".to_string());
            }
            TurnPermissionPolicy::WorkspaceAutoEdit => {
                extra_args.push("-c".to_string());
                extra_args.push("sandbox_mode=\"workspace-write\"".to_string());
                extra_args.push("-c".to_string());
                extra_args.push("approval_policy=\"never\"".to_string());
            }
            TurnPermissionPolicy::FullBypass => {
                extra_args.push("--dangerously-bypass-approvals-and-sandbox".to_string());
            }
            TurnPermissionPolicy::UnattendedReject => {
                extra_args.push("-c".to_string());
                extra_args.push("approval_policy=\"never\"".to_string());
            }
            TurnPermissionPolicy::Supervised => {
                if isolation != IsolationScope::AfWorker {
                    extra_args.push("-c".to_string());
                    extra_args.push("approval_policy=\"never\"".to_string());
                }
            }
            TurnPermissionPolicy::ReadOnly => {}
        }
        if permission.rejects_interactive_prompts()
            && permission.policy() != TurnPermissionPolicy::FullBypass
            && !extra_args
                .iter()
                .any(|arg| arg.contains("approval_policy="))
        {
            extra_args.push("-c".to_string());
            extra_args.push("approval_policy=\"never\"".to_string());
        }
        CodexPermissionPlan {
            read_only_sandbox,
            extra_args,
        }
    }
}

impl PermissionMapping for CodexAdapter {
    type Plan = CodexPermissionPlan;

    fn permission_plan(&self, permission: ResolvedPermission) -> CodexPermissionPlan {
        self.permission_plan_for_scope(permission, IsolationScope::Session)
    }
}

pub(crate) fn attach_room_routing(
    spawn: &mut ProcessSpec,
    url: &str,
    token_env: &str,
    token: &str,
    names: &[String],
) {
    let mut args = Vec::new();
    append_codex_mcp_server_args(
        &mut args,
        &mut spawn.env,
        "afdesk",
        url,
        token_env,
        token,
        names,
    );
    let index = spawn
        .args
        .iter()
        .position(|arg| arg == "--")
        .unwrap_or_else(|| spawn.args.len().saturating_sub(1));
    spawn.args.splice(index..index, args);
}

pub fn append_codex_mcp_server_args(
    args: &mut Vec<String>,
    env: &mut std::collections::BTreeMap<String, String>,
    server_name: &str,
    url: &str,
    token_env_var: &str,
    token: &str,
    allowed_tool_names: &[String],
) {
    env.insert(token_env_var.to_string(), token.to_string());
    let quoted_url = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".to_string());
    args.push("-c".to_string());
    args.push(format!("mcp_servers.{server_name}.url={quoted_url}"));
    args.push("-c".to_string());
    args.push(format!(
        "mcp_servers.{server_name}.bearer_token_env_var=\"{token_env_var}\""
    ));
    let tools_toml = serde_json::to_string(allowed_tool_names).unwrap_or_else(|_| "[]".to_string());
    args.push("-c".to_string());
    args.push(format!(
        "mcp_servers.{server_name}.enabled_tools={tools_toml}"
    ));
}

fn append_codex_mcp_call_limit_args(
    args: &mut Vec<String>,
    server_name: &str,
    call_limit: Option<std::time::Duration>,
) {
    if let Some(limit) = call_limit {
        args.push("-c".to_string());
        args.push(format!(
            "mcp_servers.{server_name}.tool_timeout_sec={}",
            limit.as_secs()
        ));
    }
}

fn append_codex_stdio_mcp_server_args(
    args: &mut Vec<String>,
    server_name: &str,
    command: &Path,
    server_args: &[String],
    allowed_tool_names: &[String],
) {
    let quoted_cmd = serde_json::to_string(&command.display().to_string())
        .unwrap_or_else(|_| "\"\"".to_string());
    args.push("-c".to_string());
    args.push(format!("mcp_servers.{server_name}.command={quoted_cmd}"));
    let args_toml = serde_json::to_string(server_args).unwrap_or_else(|_| "[]".to_string());
    args.push("-c".to_string());
    args.push(format!("mcp_servers.{server_name}.args={args_toml}"));
    let tools_toml = serde_json::to_string(allowed_tool_names).unwrap_or_else(|_| "[]".to_string());
    args.push("-c".to_string());
    args.push(format!(
        "mcp_servers.{server_name}.enabled_tools={tools_toml}"
    ));
}

fn sanitize_codex_env_suffix(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len().min(32));
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() {
            out.push((b as char).to_ascii_uppercase());
        } else {
            out.push('_');
        }
        if out.len() >= 32 {
            break;
        }
    }
    if out.is_empty() {
        "SERVER".to_string()
    } else {
        out
    }
}

fn is_safe_codex_bare_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn is_valid_env_var_name(key: &str) -> bool {
    !key.is_empty() && !key.contains('=') && !key.contains('\0')
}

fn append_codex_external_stdio_mcp_server(
    args: &mut Vec<String>,
    env: &mut std::collections::BTreeMap<String, String>,
    idx: usize,
    srv: &crate::providers::ExternalMcpServer,
) -> bool {
    let crate::providers::ExternalMcpTransport::Stdio {
        command,
        args: srv_args,
        env: srv_env,
        secret_env_keys,
        ..
    } = &srv.transport
    else {
        return false;
    };
    let server_name = &srv.server_name;
    let mut forwarded = Vec::new();
    let mut inline_env = Vec::new();
    for (k, v) in srv_env {
        let is_secret = secret_env_keys.iter().any(|sk| sk == k) || af_redact::is_sensitive_key(k);
        if is_secret || !is_safe_codex_bare_key(k) {
            if !is_valid_env_var_name(k) {
                eprintln!(
                    "MCP server {} left out of the turn: invalid environment variable name",
                    srv.install_id
                );
                return false;
            }
            forwarded.push((k.as_str(), v.as_str()));
        } else {
            inline_env.push((k.as_str(), v.as_str()));
        }
    }
    if forwarded.is_empty() {
        let quoted_cmd = serde_json::to_string(command).unwrap_or_else(|_| "\"\"".to_string());
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{server_name}.command={quoted_cmd}"));
        let args_toml = serde_json::to_string(srv_args).unwrap_or_else(|_| "[]".to_string());
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{server_name}.args={args_toml}"));
    } else {
        let Some(host_path) = crate::attachment_mcp::stdio_host_path()
            .and_then(|path| path.into_os_string().into_string().ok())
        else {
            eprintln!(
                "MCP server {} left out of the turn: helper executable path unavailable",
                srv.install_id
            );
            return false;
        };
        let mut wrapper_args = Vec::with_capacity(2 + forwarded.len() * 2 + 1 + srv_args.len());
        wrapper_args.push(crate::mcp_env_exec::SUBCOMMAND.to_string());
        let mut env_vars_to_forward = Vec::with_capacity(forwarded.len());
        for (env_idx, (k, v)) in forwarded.into_iter().enumerate() {
            let alias = format!("AFDESK_EXT_MCP_SECRET_{idx}_{env_idx}");
            wrapper_args.push(crate::mcp_env_exec::ENV_FLAG.to_string());
            wrapper_args.push(format!("{alias}={k}"));
            env.insert(alias.clone(), v.to_string());
            env_vars_to_forward.push(alias);
        }
        wrapper_args.push("--".to_string());
        wrapper_args.push(command.clone());
        wrapper_args.extend(srv_args.iter().cloned());
        let quoted_host = serde_json::to_string(&host_path).unwrap_or_else(|_| "\"\"".to_string());
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{server_name}.command={quoted_host}"));
        let args_toml = serde_json::to_string(&wrapper_args).unwrap_or_else(|_| "[]".to_string());
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{server_name}.args={args_toml}"));
        let vars_toml =
            serde_json::to_string(&env_vars_to_forward).unwrap_or_else(|_| "[]".to_string());
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{server_name}.env_vars={vars_toml}"));
    }
    for (k, v) in inline_env {
        let quoted_v = serde_json::to_string(v).unwrap_or_else(|_| "\"\"".to_string());
        args.push("-c".to_string());
        args.push(format!("mcp_servers.{server_name}.env.{k}={quoted_v}"));
    }
    true
}

fn append_codex_external_mcp_servers(
    args: &mut Vec<String>,
    env: &mut std::collections::BTreeMap<String, String>,
    ext: &crate::providers::ExternalMcpAttachment,
) {
    for (idx, srv) in ext.servers.iter().enumerate() {
        let server_name = &srv.server_name;
        if !is_safe_codex_bare_key(server_name) {
            continue;
        }
        match &srv.transport {
            crate::providers::ExternalMcpTransport::Stdio { .. } => {
                if !append_codex_external_stdio_mcp_server(args, env, idx, srv) {
                    continue;
                }
            }
            crate::providers::ExternalMcpTransport::Http {
                transport_kind,
                url,
                headers,
                secret_header_keys,
            } => {
                if *transport_kind != crate::providers::ExternalMcpHttpKind::StreamableHttp {
                    continue;
                }
                if let Err(reason) = crate::providers::check_mcp_user_header_names(headers.keys()) {
                    eprintln!(
                        "MCP server {} left out of the turn: {reason}",
                        srv.install_id
                    );
                    continue;
                }
                let quoted_url = serde_json::to_string(url).unwrap_or_else(|_| "\"\"".to_string());
                args.push("-c".to_string());
                args.push(format!("mcp_servers.{server_name}.url={quoted_url}"));
                let mut hdr_idx = 0usize;
                for (hk, hv) in headers {
                    let is_auth = hk.eq_ignore_ascii_case("authorization");
                    if is_auth
                        && let Some((scheme, token)) = hv.trim().split_once(' ')
                        && scheme.eq_ignore_ascii_case("bearer")
                    {
                        let env_var = format!(
                            "AFDESK_EXT_MCP_TOKEN_{idx}_{}",
                            sanitize_codex_env_suffix(server_name)
                        );
                        env.insert(env_var.clone(), token.trim().to_string());
                        args.push("-c".to_string());
                        args.push(format!(
                            "mcp_servers.{server_name}.bearer_token_env_var=\"{env_var}\""
                        ));
                        continue;
                    }
                    let is_secret = is_auth
                        || secret_header_keys.iter().any(|sk| sk == hk)
                        || af_redact::is_sensitive_key(hk);
                    let quoted_hk =
                        serde_json::to_string(hk).unwrap_or_else(|_| "\"\"".to_string());
                    if is_secret {
                        let env_var = format!(
                            "AFDESK_EXT_MCP_HDR_{idx}_{hdr_idx}_{}",
                            sanitize_codex_env_suffix(hk)
                        );
                        hdr_idx += 1;
                        env.insert(env_var.clone(), hv.clone());
                        args.push("-c".to_string());
                        args.push(format!(
                            "mcp_servers.{server_name}.env_http_headers.{quoted_hk}=\"{env_var}\""
                        ));
                    } else {
                        let quoted_hv =
                            serde_json::to_string(hv).unwrap_or_else(|_| "\"\"".to_string());
                        args.push("-c".to_string());
                        args.push(format!(
                            "mcp_servers.{server_name}.http_headers.{quoted_hk}={quoted_hv}"
                        ));
                    }
                }
            }
        }
        if !srv.discovered_tool_names.is_empty() {
            let tools_toml = serde_json::to_string(&srv.discovered_tool_names)
                .unwrap_or_else(|_| "[]".to_string());
            args.push("-c".to_string());
            args.push(format!(
                "mcp_servers.{server_name}.enabled_tools={tools_toml}"
            ));
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppServerPlan {
    pub(super) thread: Value,
    pub(super) images: Vec<String>,
}

impl TurnLauncher for CodexAdapter {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        let mut args = Vec::new();
        let clean_resume = request
            .resume_token
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let clean_model = request
            .model
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));
        let clean_effort = request.effort.map(str::trim).filter(|s| !s.is_empty());
        let available_handoff = request
            .handoff_context
            .map(str::trim)
            .filter(|context| !context.is_empty());
        let handoff_context = available_handoff.filter(|_| request.resume_token.is_none());
        let prefixed_role_prompt = if Self::DESCRIPTOR
            .instructions
            .channel
            .needs_role_prompt(clean_resume.is_some())
        {
            request.instructions.as_deref()
        } else {
            None
        };

        let enable_web_search = request.permission.allows_read_only_web_search()
            || (request.permission.policy() != TurnPermissionPolicy::UnattendedReject
                && request.permission.grants_web_url(request.prompt));
        let app_server = request.isolation == IsolationScope::Session
            && request.permission.has_team_control()
            && matches!(
                request.permission.policy(),
                TurnPermissionPolicy::ReadOnly
                    | TurnPermissionPolicy::Supervised
                    | TurnPermissionPolicy::WorkspaceAutoEdit
            );
        let mut dir_args = Vec::new();
        if clean_resume.is_none() && request.permission.profile() != ToolProfile::NoTools {
            let mut readable_dirs = collect_attachment_parent_dirs(request.attachments);
            for extra_dir in request.extra_readable_dirs {
                if !extra_dir.as_os_str().is_empty()
                    && !readable_dirs.iter().any(|existing| existing == extra_dir)
                {
                    readable_dirs.push(extra_dir.clone());
                }
            }
            for dir in &readable_dirs {
                dir_args.push("--add-dir".to_string());
                dir_args.push(dir.display().to_string());
            }
        }
        let mut plan = None;
        if app_server {
            args.extend(dir_args);
            let sandbox = if request.permission.policy() == TurnPermissionPolicy::WorkspaceAutoEdit
            {
                "workspace-write"
            } else {
                "read-only"
            };
            let approval = if request.permission.rejects_interactive_prompts()
                || request.permission.policy() != TurnPermissionPolicy::WorkspaceAutoEdit
            {
                "never"
            } else {
                "on-request"
            };
            let mut thread =
                serde_json::json!({"approvalPolicy":approval, "approvalsReviewer":"user"});
            if let Some(token) = clean_resume {
                thread["threadId"] = token.into();
            }
            if let Some(model) = clean_model {
                thread["model"] = model.into();
            }
            if let Some(cwd) = request.cwd {
                thread["cwd"] = cwd.display().to_string().into();
            }
            let images = crate::chat_attachments::ordered_images_for_provider(request.attachments)
                .into_iter()
                .map(|a| a.path.display().to_string())
                .collect();
            plan = Some(AppServerPlan { thread, images });
            args.extend([
                "app-server".into(),
                "-c".into(),
                format!("sandbox_mode={sandbox:?}"),
                "-c".into(),
                format!("approval_policy={approval:?}"),
            ]);
            if enable_web_search {
                args.extend(["-c".into(), "web_search=\"live\"".into()]);
            }
        } else {
            if enable_web_search {
                args.push("--search".to_string());
            }
            args.push("exec".to_string());
            if let Some(tok) = clean_resume {
                args.push("resume".to_string());
                args.push(tok.to_string());
            }
            args.push("--json".to_string());
            args.push("--skip-git-repo-check".to_string());
            for att in crate::chat_attachments::ordered_images_for_provider(request.attachments) {
                args.push("-i".to_string());
                args.push(att.path.display().to_string());
            }
            args.extend(dir_args);
        }
        let isolation_args = match request.isolation {
            IsolationScope::AfWorker => CODEX_AF_WORKER_ISOLATION_ARGS,
            IsolationScope::Session | IsolationScope::Bot => CODEX_SESSION_ISOLATION_ARGS,
        };
        args.extend(isolation_args.iter().map(|arg| (*arg).to_string()));
        if let Some(m) = clean_model
            && !app_server
        {
            args.push("-m".to_string());
            args.push(m.to_string());
        }
        if let Some(e) = clean_effort {
            let norm_effort = e.to_ascii_lowercase();
            if is_safe_effort_token(&norm_effort) {
                args.push("-c".to_string());
                args.push(format!("model_reasoning_effort={norm_effort}"));
            }
        }
        if let Some(tier) = request
            .service_tier
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase)
            .filter(|t| is_safe_service_tier_token(t))
        {
            if clean_resume.is_some() || app_server {
                args.push("-c".to_string());
                args.push(format!("service_tier=\"{tier}\""));
            } else {
                args.push("--service-tier".to_string());
                args.push(tier);
            }
        }
        if !app_server {
            args.extend(
                self.permission_plan_for_scope(request.permission, request.isolation)
                    .into_args(clean_resume.is_some()),
            );
        }
        args.extend(codex_no_tools_args(request, enable_web_search));
        let mut env = request.account_env.env.clone();
        match request.isolation {
            IsolationScope::AfWorker => {}
            IsolationScope::Session => {
                if let Some(wi) = &request.session_work_items_mcp
                    && (wi.allowed_when_read_only()
                        || request.permission.allows_session_work_items_mcp())
                {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &wi.server_name,
                        &wi.url,
                        &wi.token_env_var,
                        &wi.token,
                        &wi.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_lsp_bridge(IsolationScope::Session)
                    && let Some(lsp) = &request.lsp_bridge_mcp
                {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &lsp.server_name,
                        &lsp.url,
                        &lsp.token_env_var,
                        &lsp.token,
                        &lsp.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_inline_report_mcp(IsolationScope::Session)
                    && let Some(ir) = &request.inline_report_mcp
                {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &ir.server_name,
                        &ir.url,
                        &ir.token_env_var,
                        &ir.token,
                        &ir.allowed_tool_names,
                    );
                }
                if !crate::mcp_schema_compat::is_class_b_off()
                    && request
                        .permission
                        .allows_fallback_todo_mcp(IsolationScope::Session)
                    && let Some(fb) = &request.fallback_todo_mcp
                {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &fb.server_name,
                        &fb.url,
                        &fb.token_env_var,
                        &fb.token,
                        &fb.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_secret_request_mcp(IsolationScope::Session)
                    && let Some(sr) = &request.secret_request_mcp
                {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &sr.server_name,
                        &sr.url,
                        &sr.token_env_var,
                        &sr.token,
                        &sr.allowed_tool_names,
                    );
                    append_codex_mcp_call_limit_args(
                        &mut args,
                        &sr.server_name,
                        super::mcp_call_deadline::configured_mcp_call_limit(
                            SupportedProvider::Codex,
                        ),
                    );
                }
                if let Some(ro) = &request.readonly_mcp {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &ro.server_name,
                        &ro.url,
                        READONLY_BRIEF_TOKEN_ENV_VAR,
                        &ro.token,
                        &ro.allowed_tool_names,
                    );
                    crate::pm_swarm_argv::codex::append_pm_swarm_mcp_args(
                        &mut args,
                        &mut env,
                        ro.pm_swarm.as_ref(),
                    );
                }
                if request.permission.profile() == ToolProfile::NoTools
                    && request.permission.policy() != TurnPermissionPolicy::UnattendedReject
                    && let Some(spec) = crate::attachment_mcp::codex_mcp_spec(request.attachments)
                {
                    append_codex_stdio_mcp_server_args(
                        &mut args,
                        &spec.server_name,
                        &spec.command,
                        &spec.args,
                        &spec.allowed_tool_names,
                    );
                }
                if request.permission.allows_skill_mcp(IsolationScope::Session)
                    && let Some(sm) = &request.skill_mcp
                {
                    append_codex_stdio_mcp_server_args(
                        &mut args,
                        &sm.server_name,
                        &sm.command,
                        &sm.args,
                        &sm.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_external_mcp_installs(IsolationScope::Session)
                    && let Some(ext) = &request.external_mcp
                {
                    let filtered = ExternalMcpAttachment {
                        servers: ext
                            .servers
                            .iter()
                            .filter(|srv| {
                                request.permission.allows_external_mcp_server(
                                    SupportedProvider::Codex,
                                    IsolationScope::Session,
                                    &srv.risk_tier,
                                )
                            })
                            .cloned()
                            .collect(),
                        mcp_config_path: ext.mcp_config_path.clone(),
                    };
                    if !filtered.servers.is_empty() {
                        append_codex_external_mcp_servers(&mut args, &mut env, &filtered);
                    }
                }
            }
            IsolationScope::Bot => {
                let mut trailing_separator = false;
                for arg in CODEX_BOT_ISOLATION_ARGS {
                    if *arg == "--" {
                        trailing_separator = true;
                    } else {
                        args.push((*arg).to_string());
                    }
                }
                if let Some(ro) = &request.readonly_mcp {
                    append_codex_mcp_server_args(
                        &mut args,
                        &mut env,
                        &ro.server_name,
                        &ro.url,
                        READONLY_BRIEF_TOKEN_ENV_VAR,
                        &ro.token,
                        &ro.allowed_tool_names,
                    );
                }
                if request.permission.profile() == ToolProfile::NoTools
                    && request.permission.policy() != TurnPermissionPolicy::UnattendedReject
                    && let Some(spec) = crate::attachment_mcp::codex_mcp_spec(request.attachments)
                {
                    append_codex_stdio_mcp_server_args(
                        &mut args,
                        &spec.server_name,
                        &spec.command,
                        &spec.args,
                        &spec.allowed_tool_names,
                    );
                }
                if request.permission.allows_skill_mcp(IsolationScope::Bot)
                    && let Some(sm) = &request.skill_mcp
                {
                    append_codex_stdio_mcp_server_args(
                        &mut args,
                        &sm.server_name,
                        &sm.command,
                        &sm.args,
                        &sm.allowed_tool_names,
                    );
                }
                if request
                    .permission
                    .allows_external_mcp_installs(IsolationScope::Bot)
                    && let Some(ext) = &request.external_mcp
                {
                    let filtered = ExternalMcpAttachment {
                        servers: ext
                            .servers
                            .iter()
                            .filter(|srv| {
                                request.permission.allows_external_mcp_server(
                                    SupportedProvider::Codex,
                                    IsolationScope::Bot,
                                    &srv.risk_tier,
                                )
                            })
                            .cloned()
                            .collect(),
                        mcp_config_path: ext.mcp_config_path.clone(),
                    };
                    if !filtered.servers.is_empty() {
                        append_codex_external_mcp_servers(&mut args, &mut env, &filtered);
                    }
                }
                if trailing_separator {
                    args.push("--".to_string());
                }
            }
        }
        let effective_prompt =
            append_attachments_prompt_block(request.prompt, handoff_context, request.attachments);
        if !app_server {
            args.push("-".to_string());
        }
        let input = frame_prompt(&effective_prompt, prefixed_role_prompt, handoff_context);
        if let Some((key, value)) = Self::DESCRIPTOR.cli_update.disable_auto_update_env {
            env.insert(key.to_string(), value.to_string());
        }

        let mut input = Some(input);
        let interactive_control = plan.map(|plan| super::StdioControlSpec {
            app_server: Some(plan),
            initial_user_message: input.take().unwrap_or_default(),
        });
        TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input,
                args,
                env,
                env_remove: request.account_env.env_remove.clone(),
                login_guard: LoginDirGuard::for_turn(
                    SupportedProvider::Codex,
                    request.isolation,
                    request.permission.policy() != TurnPermissionPolicy::FullBypass,
                ),
                settings_at: None,
                write_boundary: Default::default(),
            },
            dialect: StreamDialect::CodexJsonl,
            startup_timeout: Self::DESCRIPTOR.turn.startup_timeout,
            interactive_control,
        }
    }
}

impl SetupProbe for CodexAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        let started = Instant::now();
        let desc = &Self::DESCRIPTOR;
        let mut check = base_provider_check(desc);
        let Some(bin) = locate_provider_binary(desc, env, &mut check, started) else {
            return check;
        };

        check.installed = true;
        check.executable_path = Some(bin.display().to_string());
        let (ver_run, auth_run) = tokio::join!(
            run_cli_command(&bin, &["--version"], env),
            run_cli_command(&bin, &["login", "status"], env),
        );
        if ver_run.code == Some(0) {
            check.version = parse_version(&ver_run.stdout);
        }

        let login = fix_cmd("login", desc.setup.login_command, None);
        if auth_run.timed_out {
            check.state = "warning".to_string();
            check.message = format!(
                "{} 로그인 상태 확인 시간이 초과되었습니다",
                desc.setup.label
            );
            check.detail = Some(format_run_detail("codex login status", &auth_run));
            check.fix = Some(login);
            check.duration_ms = elapsed_ms(started);
            return check;
        }

        let combined = format!("{}\n{}", auth_run.stdout, auth_run.stderr);
        let parsed = parse_codex_login(auth_run.code, &combined);
        if !parsed.logged_in {
            check.state = "missing".to_string();
            check.logged_in = Some(false);
            check.message = format!("{} 로그인이 필요합니다", desc.setup.label);
            if auth_run.code != Some(0) && !contains_ascii_ci(&combined, "not logged in") {
                check.detail = Some(format_run_detail("codex login status", &auth_run));
            }
            check.fix = Some(login);
        } else {
            check.state = "ok".to_string();
            check.logged_in = Some(true);
            check.auth_method = parsed.auth_method;
            check.message = "로그인됨".to_string();
        }
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for CodexAdapter {
    async fn discover(
        &self,
        ctx: &DiscoveryContext<'_>,
    ) -> Result<DiscoveryBatch, DiscoveryFailure> {
        discover_codex_models(ctx.bin_path, ctx.child_env).await
    }
}

impl QuotaProbe for CodexAdapter {
    async fn probe_quota(
        &self,
        data_dir: &Path,
        home: &Path,
        env_path: Option<&str>,
        account: Option<&Value>,
    ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
        let bin = resolve_discovery_binary(SupportedProvider::Codex, Some(home), env_path)?;
        let env = subscription_child_env(
            data_dir,
            home,
            env_path,
            SupportedProvider::Codex.id(),
            account,
        )?;
        probe_codex_quota_with(bin, env, data_dir, account).await
    }

    #[cfg(any(test, feature = "test-support"))]
    async fn probe_quota_isolated(
        &self,
        data_dir: &Path,
        home: &Path,
        bin_dir: &Path,
        account: Option<&Value>,
    ) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
        let bin = crate::model_discovery::resolve_binary_in_dir(SupportedProvider::Codex, bin_dir)?;
        let env = crate::model_discovery::isolated_subscription_child_env(
            data_dir,
            home,
            bin_dir,
            SupportedProvider::Codex.id(),
            account,
        )?;
        probe_codex_quota_with(bin, env, data_dir, account).await
    }
}

async fn probe_codex_quota_with(
    bin: std::path::PathBuf,
    env: ChildDiscoveryEnv,
    data_dir: &Path,
    account: Option<&Value>,
) -> Option<Vec<crate::cli_turn_types::CliRateLimitWindow>> {
    tokio::time::timeout(DISCOVERY_TIMEOUT, async {
        let mut cmd = crate::git_env::command_tokio_without_git_env(bin);
        cmd.arg("app-server")
            .args(["-c", "mcp_servers={}", "-c", "check_for_update_on_startup=false"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        apply_child_discovery_env(&mut cmd, &env);
        let mut child = cmd.spawn().ok()?;
        let mut stdin = child.stdin.take()?;
        let mut lines = BufReader::new(child.stdout.take()?).lines();
        let expected_codex_home = env
            .extra
            .get(crate::providers::ProfileDirEnv::CodexHome.env_var_name())
            .map(Path::new);
        let result = async {
            let current = initialize_codex_metadata_with_home(&mut stdin, &mut lines, true, expected_codex_home).await.ok()??;
            if let Some(row) = account {
                let id = row["id"].as_str()?;
                let snapshot = crate::provider_secrets_store::read_probes_map(data_dir).remove(id)?;
                if !crate::quota_summary::quota_identity_matches(Some(&snapshot),
                    row["authGeneration"].as_i64()?, row["profileIsolation"] == "isolated_dir", chrono::Utc::now())
                    || current.subject() != snapshot.bound_subject || current.org() != snapshot.bound_org {
                    return None;
                }
            }
            stdin
                .write_all(
                    b"{\"jsonrpc\":\"2.0\",\"id\":43,\"method\":\"account/rateLimits/read\",\"params\":{\"excludeResetCreditDetails\":true}}\n",
                )
                .await
                .ok()?;
            stdin.flush().await.ok()?;
            let reply = read_json_line_matching(&mut lines, |v| v["id"] == 43)
                .await
                .ok()?;
            codex_account_quota_response(reply.get("result")?)
        }
        .await;
        drop(stdin);
        terminate_child(&mut child).await;
        result
    })
    .await
    .ok()
    .flatten()
}

pub fn codex_account_quota_response(result: &Value) -> Option<Vec<CliRateLimitWindow>> {
    let mut windows = Vec::new();
    if let Some(view) = result
        .pointer("/rateLimitsByLimitId/codex")
        .or_else(|| result.get("rateLimits"))
        .filter(|v| v.is_object() && v["limitId"].as_str().is_none_or(|id| id == "codex"))
    {
        parse_generic_rate_limits(view, &mut windows);
    }
    windows.retain(|w| {
        w.used_percent.is_some()
            || matches!(w.status.as_str(), "restricted" | "limited" | "warning")
    });
    if windows.is_empty() && result["ordinaryUsageAllowed"].as_bool().is_none() {
        return None;
    }
    if let Some(allowed) = result["ordinaryUsageAllowed"].as_bool()
        && (!allowed || !windows.iter().any(|w| w.window_id == "account"))
    {
        upsert_rate_limit_entry(
            &mut windows,
            CliRateLimitWindow {
                window_id: "account".into(),
                status: if allowed { "ok" } else { "restricted" }.into(),
                used_percent: None,
                resets_at: None,
                window_minutes: None,
            },
        );
    }
    Some(windows)
}

pub(crate) fn collect_codex_rate_limits(container: &Value, out: &mut Vec<CliRateLimitWindow>) {
    if container.get("rate_limits_available") == Some(&Value::Bool(false)) {
        return;
    }
    if let Some(limits) = container
        .get("rate_limits")
        .or_else(|| container.get("rateLimits"))
        && limits
            .get("limitId")
            .or_else(|| limits.get("limit_id"))
            .and_then(Value::as_str)
            .is_none_or(|id| id == "codex")
    {
        parse_generic_rate_limits(limits, out);
    }
}

pub(crate) fn parse_codex_output(
    stdout: &str,
    truncated: bool,
    streamed_files: Option<bool>,
) -> ParsedCliOutput {
    let trimmed = stdout.trim();
    let mut evidence = streamed_files.is_none().then(FileEvidence::default);
    let mut resume_token: Option<String> = None;
    let mut last_text: Option<String> = None;
    let mut tool_events = Vec::new();
    let mut completed_item_ids: std::collections::HashSet<String> =
        std::collections::HashSet::new();
    let mut started_fallback_items: Vec<Value> = Vec::new();
    for line in stdout.lines() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(candidate) else {
            continue;
        };
        extract_preformatted_activity_events(&val, &mut tool_events);
        if let Some(e) = &mut evidence {
            e.codex(&val);
        }
        if let Some(tid) = non_empty_trimmed(val.get("thread_id"))
            .or_else(|| non_empty_trimmed(val.get("session_id")))
        {
            resume_token = Some(tid);
        }
        if val.get("type").and_then(Value::as_str) == Some("item.started")
            && let Some(item) = val.get("item")
        {
            started_fallback_items.push(item.clone());
            continue;
        }
        if val.get("type").and_then(Value::as_str) == Some("item.completed")
            && let Some(item) = val.get("item")
        {
            if let Some(id) = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                completed_item_ids.insert(id.to_string());
            }
            if matches!(
                item.get("type").and_then(Value::as_str),
                Some("agent_message" | "assistant_message")
            ) && let Some(txt) = extract_codex_item_text(item)
            {
                last_text = Some(txt);
                continue;
            }
            extract_codex_item_tool_event(item, &mut tool_events);
            continue;
        }
        if let Some(txt) = non_empty_trimmed(val.get("last_agent_message"))
            .or_else(|| {
                val.get("msg")
                    .and_then(|m| non_empty_trimmed(m.get("last_agent_message")))
            })
            .or_else(|| non_empty_trimmed(val.get("result")))
        {
            last_text = Some(txt);
        }
    }
    for item in started_fallback_items {
        let already_completed = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .is_some_and(|id| completed_item_ids.contains(id));
        if !already_completed {
            extract_codex_item_tool_event(&item, &mut tool_events);
        }
    }
    let fallback_text = if streamed_files
        .unwrap_or_else(|| evidence.as_ref().is_some_and(FileEvidence::has_records))
        || (truncated && trimmed.starts_with(['{', '[']))
    {
        String::new()
    } else {
        trimmed.to_owned()
    };
    ParsedCliOutput {
        text: last_text.unwrap_or(fallback_text),
        resume_token,
        tool_events,
    }
}

pub(crate) fn codex_object_has_assistant_message(val: &Value) -> bool {
    codex_assistant_message_text(val).is_some()
}

pub(crate) fn codex_assistant_message_text(val: &Value) -> Option<String> {
    if json_object_has_error_signal(val) {
        return None;
    }
    if val.get("type").and_then(Value::as_str) == Some("item.completed")
        && let Some(item) = val.get("item")
        && matches!(
            item.get("type").and_then(Value::as_str),
            Some("agent_message" | "assistant_message")
        )
        && let Some(text) = extract_codex_item_text(item)
    {
        return Some(text);
    }
    non_empty_trimmed(val.get("last_agent_message"))
        .or_else(|| {
            val.get("msg")
                .and_then(|m| non_empty_trimmed(m.get("last_agent_message")))
        })
        .or_else(|| non_empty_trimmed(val.get("result")))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CodexUsageApply {
    Missing,
    RetainedExisting,
    Applied,
}

fn apply_codex_usage_object(usage: &Value, snapshot: &mut CliUsageSnapshot) -> CodexUsageApply {
    let raw_input_opt = json_i64(
        usage,
        &[
            "input_tokens",
            "inputTokens",
            "prompt_tokens",
            "promptTokens",
        ],
    );
    let cached_opt = json_i64(
        usage,
        &[
            "cached_input_tokens",
            "cachedInputTokens",
            "cache_read_input_tokens",
            "cache_read_tokens",
        ],
    );
    let output_opt = json_i64(
        usage,
        &[
            "output_tokens",
            "outputTokens",
            "completion_tokens",
            "completionTokens",
        ],
    );
    let reasoning_opt = json_i64(
        usage,
        &[
            "reasoning_output_tokens",
            "reasoningOutputTokens",
            "reasoning_tokens",
            "reasoningTokens",
        ],
    );
    let cache_write_opt = json_i64(
        usage,
        &[
            "cache_write_input_tokens",
            "cacheWriteInputTokens",
            "cache_write_tokens",
        ],
    );
    let any_present = raw_input_opt.is_some()
        || cached_opt.is_some()
        || output_opt.is_some()
        || reasoning_opt.is_some()
        || cache_write_opt.is_some();
    if !any_present {
        return CodexUsageApply::Missing;
    }
    let raw_input = raw_input_opt.unwrap_or(0);
    let cached = cached_opt.unwrap_or(0);
    let output = output_opt.unwrap_or(0);
    let reasoning = reasoning_opt.unwrap_or(0);
    let cache_write = cache_write_opt.unwrap_or(0);
    let next_input = raw_input.saturating_sub(cached);
    let next_has_tokens =
        next_input > 0 || output > 0 || cached > 0 || cache_write > 0 || reasoning > 0;
    snapshot.usage_observed = true;
    if next_has_tokens || !snapshot.has_tokens() {
        snapshot.input_tokens = next_input;
        snapshot.output_tokens = output;
        snapshot.cache_read_tokens = cached;
        snapshot.cache_write_tokens = cache_write;
        snapshot.reasoning_tokens = reasoning;
        CodexUsageApply::Applied
    } else {
        CodexUsageApply::RetainedExisting
    }
}

fn is_codex_token_count_event(val: &Value) -> bool {
    val.get("type").and_then(Value::as_str) == Some("token_count")
        || val.pointer("/payload/type").and_then(Value::as_str) == Some("token_count")
        || val.pointer("/msg/type").and_then(Value::as_str) == Some("token_count")
}

fn extract_codex_last_token_usage(val: &Value) -> Option<&Value> {
    if !is_codex_token_count_event(val) {
        return None;
    }
    val.pointer("/payload/info/last_token_usage")
        .or_else(|| val.pointer("/info/last_token_usage"))
        .or_else(|| val.pointer("/msg/info/last_token_usage"))
        .filter(|u| u.is_object())
}

fn codex_context_tokens_from_last_usage(usage: &Value) -> Option<i64> {
    let raw_input = json_i64(usage, &["input_tokens", "inputTokens"])
        .unwrap_or(0)
        .max(0);
    let cached = json_i64(
        usage,
        &[
            "cached_input_tokens",
            "cachedInputTokens",
            "cache_read_input_tokens",
            "cache_read_tokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let cache_write = json_i64(
        usage,
        &[
            "cache_write_input_tokens",
            "cacheWriteInputTokens",
            "cache_write_tokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let step_context = raw_input.max(cached.saturating_add(cache_write));
    (step_context > 0).then_some(step_context)
}

fn apply_codex_last_context_usage(usage: &Value, snapshot: &mut CliUsageSnapshot) {
    let Some(step_context) = codex_context_tokens_from_last_usage(usage) else {
        return;
    };
    let metrics = snapshot.cache_metrics_mut();
    metrics.last_context_tokens = Some(step_context);
    metrics.peak_context_tokens = Some(
        metrics
            .peak_context_tokens
            .map_or(step_context, |prev| prev.max(step_context)),
    );
}

fn extract_codex_token_count_usage(val: &Value) -> Option<(&Value, bool)> {
    if !is_codex_token_count_event(val) {
        return None;
    }
    if let Some(u) = val
        .pointer("/payload/info/total_token_usage")
        .or_else(|| val.pointer("/info/total_token_usage"))
        .or_else(|| val.pointer("/msg/info/total_token_usage"))
        .filter(|u| u.is_object())
    {
        return Some((u, true));
    }
    if let Some(u) = extract_codex_last_token_usage(val) {
        return Some((u, false));
    }
    val.get("usage")
        .filter(|u| u.is_object())
        .map(|u| (u, false))
}

pub fn ingest_codex_value(
    val: &Value,
    snapshot: &mut CliUsageSnapshot,
    saw_turn_completed: &mut bool,
) {
    if snapshot.codex_thread_id.is_none() {
        snapshot.codex_thread_id = non_empty_trimmed(val.get("thread_id"))
            .or_else(|| non_empty_trimmed(val.pointer("/payload/thread_id")));
    }
    if snapshot.model.is_none() {
        snapshot.model = non_empty_trimmed(val.get("model")).or_else(|| {
            val.get("info")
                .and_then(|info| non_empty_trimmed(info.get("model")))
        });
    }
    let ev_type = val.get("type").and_then(Value::as_str);
    let payload_type = val.pointer("/payload/type").and_then(Value::as_str);
    let msg_type = val.pointer("/msg/type").and_then(Value::as_str);
    if matches!(
        ev_type,
        Some("compact_boundary" | "context_compacted" | "turn.compacted")
    ) || matches!(
        payload_type,
        Some("compact_boundary" | "context_compacted" | "turn.compacted")
    ) || matches!(
        msg_type,
        Some("compact_boundary" | "context_compacted" | "turn.compacted")
    ) {
        snapshot.cache_metrics_mut().compact_boundary_seen = true;
    }
    let is_completed_event = matches!(
        ev_type,
        Some("turn.completed" | "response.completed" | "turn.finished")
    ) || matches!(
        payload_type,
        Some("turn.completed" | "response.completed" | "turn.finished")
    ) || matches!(
        msg_type,
        Some("turn.completed" | "response.completed" | "turn.finished")
    );
    if is_completed_event {
        let completed_usage = val
            .get("usage")
            .or_else(|| val.pointer("/turn/usage"))
            .or_else(|| val.pointer("/payload/usage"))
            .or_else(|| val.pointer("/response/usage"))
            .or_else(|| val.pointer("/msg/usage"))
            .filter(|u| u.is_object());
        if let Some(m) = non_empty_trimmed(val.get("model"))
            .or_else(|| non_empty_trimmed(val.pointer("/turn/model")))
            .or_else(|| non_empty_trimmed(val.pointer("/payload/model")))
            .or_else(|| non_empty_trimmed(val.pointer("/response/model")))
        {
            snapshot.model = Some(m);
        }
        if let Some(cost) = json_f64(val, &["total_cost_usd", "cost_usd", "costUsd"])
            .or_else(|| {
                val.get("turn")
                    .and_then(|v| json_f64(v, &["total_cost_usd", "cost_usd", "costUsd"]))
            })
            .or_else(|| {
                val.get("payload")
                    .and_then(|v| json_f64(v, &["total_cost_usd", "cost_usd", "costUsd"]))
            })
            .or_else(|| {
                val.get("response")
                    .and_then(|v| json_f64(v, &["total_cost_usd", "cost_usd", "costUsd"]))
            })
            && cost >= 0.0
        {
            snapshot.reported_cost_usd = Some(cost);
        }
        if let Some(usage) = completed_usage {
            match apply_codex_usage_object(usage, snapshot) {
                CodexUsageApply::Applied => {
                    *saw_turn_completed = true;
                    snapshot.is_cumulative = true;
                    snapshot.report = UsageReport::Final;
                }
                CodexUsageApply::RetainedExisting => {
                    *saw_turn_completed = true;
                }
                CodexUsageApply::Missing => {}
            }
            return;
        }
    }
    if let Some(last_usage) = extract_codex_last_token_usage(val) {
        apply_codex_last_context_usage(last_usage, snapshot);
    }
    if (!*saw_turn_completed || !snapshot.has_tokens())
        && let Some((usage, is_cum)) = extract_codex_token_count_usage(val)
    {
        if apply_codex_usage_object(usage, snapshot) == CodexUsageApply::Applied {
            snapshot.is_cumulative = is_cum;
        }
        return;
    }
    if !*saw_turn_completed
        && !snapshot.has_tokens()
        && ev_type == Some("result")
        && let Some(usage) = val
            .get("usage")
            .or_else(|| val.pointer("/result/usage"))
            .filter(|u| u.is_object())
        && apply_codex_usage_object(usage, snapshot) == CodexUsageApply::Applied
    {
        snapshot.is_cumulative = false;
    }
}

/// Parses one Codex `model/list` JSON-RPC result page into picker model JSON objects and optional `nextCursor`.
pub fn parse_codex_model_list_page(result: &Value) -> Result<(Vec<Value>, Option<String>), String> {
    let mut seen = HashSet::new();
    let (batch, next_cursor) = parse_codex_model_list_page_with_omissions(result, &mut seen)?;
    Ok((batch.models, next_cursor))
}

pub fn parse_codex_model_list_page_with_omissions(
    result: &Value,
    seen: &mut HashSet<String>,
) -> Result<(DiscoveryBatch, Option<String>), String> {
    let items = result
        .get("data")
        .or_else(|| result.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing data array in codex model/list response".to_string())?;

    let mut out = Vec::new();
    let mut omitted = OmittedModelCollector::default();
    if items.len() > MAX_DISCOVERY_ITEMS {
        omitted.record_many(
            OmittedModelReason::PolicyBlocked,
            items.len() - MAX_DISCOVERY_ITEMS,
        );
    }
    for raw in items.iter().take(MAX_DISCOVERY_ITEMS) {
        if !raw.is_object() {
            omitted.record(OmittedModelReason::InvalidEntry, None);
            continue;
        }
        if raw.get("hidden").and_then(Value::as_bool) == Some(true) {
            let sample = raw.get("model").and_then(Value::as_str);
            omitted.record(OmittedModelReason::UnsupportedModel, sample);
            continue;
        }
        let Some(model_id) = validate_discovered_model_id(
            raw.get("model").and_then(Value::as_str),
            seen,
            &mut omitted,
        ) else {
            continue;
        };
        let label = non_empty_str(raw.get("displayName")).unwrap_or(&model_id);
        let efforts: Vec<String> = raw
            .get("supportedReasoningEfforts")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        non_empty_str(entry.get("reasoningEffort"))
                            .or_else(|| non_empty_str(Some(entry)))
                            .map(ToString::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let default_effort = non_empty_str(raw.get("defaultReasoningEffort"))
            .map(ToString::to_string)
            .or_else(|| efforts.first().cloned());
        let is_default = raw
            .get("isDefault")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut seen_tiers = std::collections::HashSet::new();
        let service_tiers: Vec<Value> = raw
            .get("serviceTiers")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|entry| {
                        let raw_id = non_empty_str(entry.get("id"))
                            .or_else(|| non_empty_str(Some(entry)))?;
                        let id = normalize_service_tier_id(raw_id)?;
                        if !seen_tiers.insert(id.clone()) {
                            return None;
                        }
                        let label = non_empty_str(entry.get("name"))
                            .or_else(|| non_empty_str(entry.get("label")))
                            .map(ToString::to_string)
                            .unwrap_or_else(|| match id.as_str() {
                                "fast" => "Fast".to_string(),
                                "ultrafast" => "Ultrafast".to_string(),
                                other => {
                                    let mut chars = other.chars();
                                    match chars.next() {
                                        Some(first) => {
                                            format!(
                                                "{}{}",
                                                first.to_ascii_uppercase(),
                                                chars.as_str()
                                            )
                                        }
                                        None => other.to_string(),
                                    }
                                }
                            });
                        let mut tier_obj = Map::new();
                        tier_obj.insert("id".to_string(), Value::String(id));
                        tier_obj.insert("label".to_string(), Value::String(label));
                        if let Some(desc) = non_empty_str(entry.get("description")) {
                            tier_obj
                                .insert("description".to_string(), Value::String(desc.to_string()));
                        }
                        Some(Value::Object(tier_obj))
                    })
                    .collect()
            })
            .unwrap_or_default();

        let mut obj = Map::new();
        obj.insert("id".to_string(), Value::String(model_id.clone()));
        obj.insert("label".to_string(), Value::String(label.to_string()));
        if let Some(desc) = non_empty_str(raw.get("description")) {
            obj.insert("description".to_string(), Value::String(desc.to_string()));
        }
        obj.insert(
            "efforts".to_string(),
            Value::Array(efforts.into_iter().map(Value::String).collect()),
        );
        obj.insert(
            "defaultEffort".to_string(),
            default_effort.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert("serviceTiers".to_string(), Value::Array(service_tiers));
        obj.insert("isDefault".to_string(), Value::Bool(is_default));
        out.push(Value::Object(obj));
    }

    let next_cursor = non_empty_str(result.get("nextCursor")).map(ToString::to_string);
    Ok((
        DiscoveryBatch {
            models: out,
            omitted,
        },
        next_cursor,
    ))
}

pub async fn initialize_codex_metadata(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    subscription_only: bool,
) -> Result<(), String> {
    initialize_codex_metadata_with_home(stdin, lines, subscription_only, None)
        .await
        .map(|_| ())
}

pub(crate) async fn initialize_codex_metadata_with_home(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut tokio::io::Lines<BufReader<tokio::process::ChildStdout>>,
    subscription_only: bool,
    expected_codex_home: Option<&Path>,
) -> Result<Option<super::codex_auth::CodexAccountIdentity>, String> {
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"af-desk\",\"version\":\"0.1\"}}}\n")
        .await
        .map_err(|e| e.to_string())?;
    stdin.flush().await.map_err(|e| e.to_string())?;
    let init = read_json_line_matching(lines, |v| v["id"] == 1).await?;
    if let Some(error) = init.get("error") {
        return Err(non_empty_str(error.get("message"))
            .unwrap_or("Codex initialize failed")
            .to_owned());
    }
    if let Some(expected) = expected_codex_home {
        let Some(reported) = init
            .pointer("/result/codexHome")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err(
                "Codex CLI did not report codexHome for isolated profile verification".to_owned(),
            );
        };
        if !crate::providers::codex_auth::canonical_paths_match(expected, Path::new(reported)) {
            return Err(
                "Codex CLI resolved a different CODEX_HOME than the isolated profile".to_owned(),
            );
        }
    }
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n")
        .await
        .map_err(|e| e.to_string())?;
    if subscription_only {
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"account/read\",\"params\":{\"refreshToken\":false}}\n")
            .await
            .map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        let response = read_json_line_matching(lines, |v| v["id"] == 42).await?;
        let a = &response["result"]["account"];
        if a["type"] != "chatgpt"
            || non_empty_str(a.get("planType")).is_none_or(|p| matches!(p, "free" | "unknown"))
        {
            return Err("No active ChatGPT subscription login".to_owned());
        }
        return Ok(super::codex_auth::parse_codex_account_read_result(&response["result"]).0);
    }
    Ok(None)
}

async fn initialize_codex_discovery(
    stdin: &mut tokio::process::ChildStdin,
    lines: &mut DiscoveryReader,
    subscription_only: bool,
    expected_codex_home: Option<&Path>,
) -> Result<(), String> {
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"initialize\",\"params\":{\"clientInfo\":{\"name\":\"af-desk\",\"version\":\"0.1\"}}}\n")
        .await
        .map_err(|e| e.to_string())?;
    stdin.flush().await.map_err(|e| e.to_string())?;
    let init = read_discovery_json_line_matching(lines, |v| v["id"] == 1).await?;
    if let Some(error) = init.get("error") {
        return Err(non_empty_str(error.get("message"))
            .unwrap_or("Codex initialize failed")
            .to_owned());
    }
    if let Some(expected) = expected_codex_home {
        let Some(reported) = init
            .pointer("/result/codexHome")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            return Err(
                "Codex CLI did not report codexHome for isolated profile verification".to_owned(),
            );
        };
        if !crate::providers::codex_auth::canonical_paths_match(expected, Path::new(reported)) {
            return Err(
                "Codex CLI resolved a different CODEX_HOME than the isolated profile".to_owned(),
            );
        }
    }
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"method\":\"initialized\"}\n")
        .await
        .map_err(|e| e.to_string())?;
    if subscription_only {
        stdin
            .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":42,\"method\":\"account/read\",\"params\":{\"refreshToken\":false}}\n")
            .await
            .map_err(|e| e.to_string())?;
        stdin.flush().await.map_err(|e| e.to_string())?;
        let response = read_discovery_json_line_matching(lines, |v| v["id"] == 42).await?;
        let a = &response["result"]["account"];
        if a["type"] != "chatgpt"
            || non_empty_str(a.get("planType")).is_none_or(|p| matches!(p, "free" | "unknown"))
        {
            return Err("Authentication required".to_owned());
        }
    }
    Ok(())
}

async fn discover_codex_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let mut cmd = crate::git_env::command_tokio_without_git_env(bin_path);
    cmd.arg("app-server");
    apply_child_discovery_env(&mut cmd, child_env);

    let expected_codex_home = child_env
        .extra
        .get(crate::providers::ProfileDirEnv::CodexHome.env_var_name())
        .map(Path::new);
    run_discovery_rpc(&mut cmd, DISCOVERY_TIMEOUT, async |mut stdin, lines| {
        initialize_codex_discovery(
            &mut stdin,
            lines,
            child_env.subscription_only,
            expected_codex_home,
        )
        .await?;
        let mut all_models = Vec::new();
        let mut all_omitted = OmittedModelCollector::default();
        let mut seen = HashSet::new();
        let mut cursor: Option<String> = None;
        let mut has_more = false;
        for page in 0..CODEX_MAX_PAGES {
            let req_id = (page as i64) + 2;
            let params = match &cursor {
                Some(c) => json!({ "cursor": c }),
                None => json!({}),
            };
            let list_req = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": "model/list",
                "params": params,
            });
            stdin
                .write_all(format!("{list_req}\n").as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            stdin.flush().await.map_err(|e| e.to_string())?;
            let resp = read_discovery_json_line_matching(lines, |val| val["id"] == req_id).await?;
            if let Some(err_obj) = resp.get("error") {
                let msg =
                    non_empty_str(err_obj.get("message")).unwrap_or("Codex model/list failed");
                return Err(msg.to_string());
            }
            let result = resp
                .get("result")
                .ok_or_else(|| "Missing result in codex model/list response".to_string())?;
            let (page_batch, next_cursor) =
                parse_codex_model_list_page_with_omissions(result, &mut seen)?;
            all_models.extend(page_batch.models);
            all_omitted.merge(page_batch.omitted);
            match next_cursor {
                Some(next) => {
                    cursor = Some(next);
                    has_more = true;
                }
                None => {
                    has_more = false;
                    break;
                }
            }
        }
        if has_more {
            all_omitted.record(OmittedModelReason::PolicyBlocked, None);
        }

        Ok(DiscoveryBatch {
            models: all_models,
            omitted: all_omitted,
        })
    })
    .await
}

const CODEX_ARCHIVE_RPC_TIMEOUT: Duration = Duration::from_secs(5);

pub struct CodexThreadArchiveOutcome {
    pub hidden: Vec<String>,
    pub missing: Vec<String>,
    pub failed: Vec<Value>,
}

pub(crate) fn is_codex_archived_thread_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    lower.contains("is archived")
        && (lower.contains("unarchive")
            || lower.contains("thread/resume")
            || lower.contains("-32600"))
}

pub async fn set_codex_threads_archived(
    mut cmd: Command,
    thread_ids: &[String],
    archived: bool,
    timeout: Duration,
) -> Result<CodexThreadArchiveOutcome, (StatusCode, &'static str, String)> {
    let mut seen = HashSet::new();
    let unique_ids: Vec<String> = thread_ids
        .iter()
        .filter(|id| seen.insert((*id).clone()))
        .cloned()
        .collect();
    if unique_ids.is_empty() {
        return Ok(CodexThreadArchiveOutcome {
            hidden: Vec::new(),
            missing: Vec::new(),
            failed: Vec::new(),
        });
    }

    cmd.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let mut child = cmd.spawn().map_err(|e| {
        (
            StatusCode::BAD_GATEWAY,
            "provider_history_failed",
            format!("Failed to spawn codex app-server: {e}"),
        )
    })?;
    let mut stdin = child.stdin.take().ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "provider_history_failed",
            "Failed to open codex stdin".to_string(),
        )
    })?;
    let stdout = child.stdout.take().ok_or_else(|| {
        (
            StatusCode::BAD_GATEWAY,
            "provider_history_failed",
            "Failed to open codex stdout".to_string(),
        )
    })?;
    let mut lines = BufReader::new(stdout).lines();

    let method = if archived {
        "thread/archive"
    } else {
        "thread/unarchive"
    };
    let timeout_msg = if archived {
        "Timed out hiding Codex history"
    } else {
        "Timed out unarchiving Codex thread"
    };
    let outcome = tokio::time::timeout(timeout, async {
        initialize_codex_metadata(&mut stdin, &mut lines, false)
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, "provider_history_failed", e))?;
        let mut hidden = Vec::new();
        let mut missing = Vec::new();
        let mut failed = Vec::new();
        for (idx, thread_id) in unique_ids.iter().enumerate() {
            let req_id = (idx as i64) + 2;
            let req = json!({
                "jsonrpc": "2.0",
                "id": req_id,
                "method": method,
                "params": { "threadId": thread_id },
            });
            let line = serde_json::to_string(&req).map_err(|e| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "provider_history_failed",
                    e.to_string(),
                )
            })?;
            stdin.write_all(line.as_bytes()).await.map_err(|e| {
                (
                    StatusCode::BAD_GATEWAY,
                    "provider_history_failed",
                    e.to_string(),
                )
            })?;
            stdin.write_all(b"\n").await.map_err(|e| {
                (
                    StatusCode::BAD_GATEWAY,
                    "provider_history_failed",
                    e.to_string(),
                )
            })?;
            stdin.flush().await.map_err(|e| {
                (
                    StatusCode::BAD_GATEWAY,
                    "provider_history_failed",
                    e.to_string(),
                )
            })?;
            let resp = read_json_line_matching(&mut lines, |v| {
                v.get("id").and_then(Value::as_i64) == Some(req_id)
            })
            .await
            .map_err(|e| (StatusCode::BAD_GATEWAY, "provider_history_failed", e))?;
            if let Some(err_obj) = resp.get("error") {
                let message = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("Failed to update thread archive state");
                let lower = message.to_ascii_lowercase();
                if lower.contains("no rollout found")
                    || lower.contains("no archived rollout found")
                    || lower.contains("thread not found")
                {
                    missing.push(thread_id.clone());
                } else {
                    let bounded: String = message.chars().take(300).collect();
                    failed.push(json!({
                        "resumeToken": thread_id,
                        "message": bounded,
                    }));
                }
            } else {
                hidden.push(thread_id.clone());
            }
        }
        Ok(CodexThreadArchiveOutcome {
            hidden,
            missing,
            failed,
        })
    })
    .await;

    drop(stdin);
    terminate_child(&mut child).await;
    match outcome {
        Ok(res) => res,
        Err(_) => Err((
            StatusCode::GATEWAY_TIMEOUT,
            "provider_history_timeout",
            timeout_msg.to_string(),
        )),
    }
}

pub(crate) async fn unarchive_codex_thread(
    cli: &crate::providers::drivers::ProviderCli,
    account_env: &AccountRuntimeEnv,
    thread_id: &str,
) -> Result<(), String> {
    let rpc_cmd = cli.command_from_spec(&ProcessSpec {
        input: None,
        args: vec!["app-server".to_string()],
        env: account_env.env.clone(),
        env_remove: account_env.env_remove.clone(),
        login_guard: LoginDirGuard::Unguarded,
        settings_at: None,
        write_boundary: Default::default(),
    });
    let ids = vec![thread_id.to_string()];
    if let Ok(outcome) =
        set_codex_threads_archived(rpc_cmd, &ids, false, CODEX_ARCHIVE_RPC_TIMEOUT).await
        && outcome.hidden.iter().any(|id| id == thread_id)
    {
        return Ok(());
    }

    let mut unarchive_cmd = cli.command_from_spec(&ProcessSpec {
        input: None,
        args: vec!["unarchive".to_string(), thread_id.to_string()],
        env: account_env.env.clone(),
        env_remove: account_env.env_remove.clone(),
        login_guard: LoginDirGuard::Unguarded,
        settings_at: None,
        write_boundary: Default::default(),
    });
    let out = tokio::time::timeout(Duration::from_secs(10), unarchive_cmd.output())
        .await
        .map_err(|_| "Timed out running codex unarchive".to_string())?
        .map_err(|e| format!("Failed to run codex unarchive: {e}"))?;
    if out.status.success() {
        Ok(())
    } else {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let stdout = String::from_utf8_lossy(&out.stdout);
        let detail = if !stderr.trim().is_empty() {
            stderr.trim()
        } else {
            stdout.trim()
        };
        Err(format!("codex unarchive failed: {detail}"))
    }
}

pub(crate) async fn archive_codex_thread(
    cli: &crate::providers::drivers::ProviderCli,
    account_env: &AccountRuntimeEnv,
    thread_id: &str,
) -> Result<(), String> {
    let rpc_cmd = cli.command_from_spec(&ProcessSpec {
        input: None,
        args: vec!["app-server".to_string()],
        env: account_env.env.clone(),
        env_remove: account_env.env_remove.clone(),
        login_guard: LoginDirGuard::Unguarded,
        settings_at: None,
        write_boundary: Default::default(),
    });
    let ids = vec![thread_id.to_string()];
    match set_codex_threads_archived(rpc_cmd, &ids, true, CODEX_ARCHIVE_RPC_TIMEOUT).await {
        Ok(outcome) if outcome.failed.is_empty() => Ok(()),
        Ok(outcome) => Err(format!("Failed to archive thread: {:?}", outcome.failed)),
        Err((_, _, msg)) => Err(msg),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn codex_assistant_message_text_ignores_records_with_error_signals() {
        assert_eq!(
            codex_assistant_message_text(&json!({
                "type": "item.completed",
                "item": { "type": "agent_message", "text": "final answer" }
            }))
            .as_deref(),
            Some("final answer")
        );
        assert_eq!(
            codex_assistant_message_text(&json!({
                "type": "result",
                "is_error": true,
                "result": "usage limit reached"
            })),
            None
        );
        assert_eq!(
            codex_assistant_message_text(&json!({
                "type": "turn.failed",
                "last_agent_message": "partial"
            })),
            None
        );
    }

    #[test]
    fn ingest_codex_extracts_last_context_alongside_total_token_usage() {
        let mut snap = CliUsageSnapshot::default();
        let mut saw_completed = false;

        let step1 = json!({
            "type": "token_count",
            "info": {
                "total_token_usage": {
                    "input_tokens": 120_000,
                    "cached_input_tokens": 80_000,
                    "output_tokens": 1_200,
                    "reasoning_output_tokens": 200
                },
                "last_token_usage": {
                    "input_tokens": 64_000,
                    "cached_input_tokens": 40_000,
                    "output_tokens": 700
                }
            }
        });
        ingest_codex_value(&step1, &mut snap, &mut saw_completed);
        assert!(snap.is_cumulative);
        assert_eq!(snap.input_tokens, 40_000);
        assert_eq!(snap.cache_read_tokens, 80_000);
        assert_eq!(snap.output_tokens, 1_200);
        assert_eq!(snap.reasoning_tokens, 200);
        assert_eq!(snap.last_context_tokens(), Some(64_000));
        assert_eq!(snap.peak_context_tokens(), Some(64_000));

        let step2 = json!({
            "payload": {
                "type": "token_count",
                "info": {
                    "total_token_usage": {
                        "input_tokens": 310_000,
                        "cached_input_tokens": 240_000,
                        "output_tokens": 2_500
                    },
                    "last_token_usage": {
                        "input_tokens": 190_000,
                        "cached_input_tokens": 160_000,
                        "output_tokens": 1_300
                    }
                }
            }
        });
        ingest_codex_value(&step2, &mut snap, &mut saw_completed);
        assert_eq!(snap.input_tokens, 70_000);
        assert_eq!(snap.cache_read_tokens, 240_000);
        assert_eq!(snap.last_context_tokens(), Some(190_000));
        assert_eq!(snap.peak_context_tokens(), Some(190_000));

        let step3 = json!({
            "msg": {
                "type": "token_count",
                "info": {
                    "total_token_usage": {
                        "input_tokens": 365_000,
                        "cached_input_tokens": 280_000,
                        "output_tokens": 3_000
                    },
                    "last_token_usage": {
                        "input_tokens": 55_000,
                        "cached_input_tokens": 40_000,
                        "output_tokens": 500
                    }
                }
            }
        });
        ingest_codex_value(&step3, &mut snap, &mut saw_completed);
        assert_eq!(snap.last_context_tokens(), Some(55_000));
        assert_eq!(snap.peak_context_tokens(), Some(190_000));

        let completed = json!({
            "type": "turn.completed",
            "usage": {
                "input_tokens": 370_000,
                "cached_input_tokens": 282_000,
                "output_tokens": 3_100
            }
        });
        ingest_codex_value(&completed, &mut snap, &mut saw_completed);
        assert!(saw_completed);
        assert!(snap.is_cumulative);
        assert_eq!(snap.input_tokens, 88_000);
        assert_eq!(snap.cache_read_tokens, 282_000);
        assert_eq!(snap.output_tokens, 3_100);
        assert_eq!(snap.last_context_tokens(), Some(55_000));
        assert_eq!(snap.peak_context_tokens(), Some(190_000));
    }

    #[test]
    fn ingest_codex_does_not_treat_total_token_usage_as_last_context() {
        let mut snap = CliUsageSnapshot::default();
        let mut saw_completed = false;

        let total_only = json!({
            "type": "token_count",
            "info": {
                "total_token_usage": {
                    "input_tokens": 450_000,
                    "cached_input_tokens": 350_000,
                    "output_tokens": 4_000
                }
            }
        });
        ingest_codex_value(&total_only, &mut snap, &mut saw_completed);
        assert!(snap.is_cumulative);
        assert_eq!(snap.input_tokens, 100_000);
        assert_eq!(snap.cache_read_tokens, 350_000);
        assert_eq!(snap.last_context_tokens(), None);
        assert_eq!(snap.peak_context_tokens(), None);

        let last_only = json!({
            "type": "token_count",
            "info": {
                "last_token_usage": {
                    "input_tokens": 42_000,
                    "cached_input_tokens": 30_000,
                    "output_tokens": 600
                }
            }
        });
        let mut last_only_snap = CliUsageSnapshot::default();
        let mut last_only_done = false;
        ingest_codex_value(&last_only, &mut last_only_snap, &mut last_only_done);
        assert!(!last_only_snap.is_cumulative);
        assert_eq!(last_only_snap.input_tokens, 12_000);
        assert_eq!(last_only_snap.cache_read_tokens, 30_000);
        assert_eq!(last_only_snap.last_context_tokens(), Some(42_000));
        assert_eq!(last_only_snap.peak_context_tokens(), Some(42_000));
    }

    #[test]
    fn codex_passes_fixed_skills_readonly_add_dir_on_turn1_and_preserves_resume_contract() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
            SupportedProvider, TurnInstructions, TurnRequest,
        };

        let root = std::env::temp_dir().join(format!(
            "af-codex-staged-dir-{}",
            af_desk_db::write::new_uuid()
        ));
        let skills_dir = root.join("data/skills-readonly");
        let ws_dir = root.join("workspace");
        std::fs::create_dir_all(&skills_dir).expect("skills dir");
        std::fs::create_dir_all(&ws_dir).expect("ws dir");

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();
        let perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        );

        let mut request = TurnRequest {
            prompt: "implement helper",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &account_env,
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
            extra_readable_dirs: std::slice::from_ref(&skills_dir),
            cwd: Some(ws_dir.as_path()),
        };
        let turn1 = SupportedProvider::Codex.launch(&request);
        request.permission = perm.with_pm_work_task(true);
        let app = SupportedProvider::Codex.launch(&request);
        let app_args = &app.spawn_spec().args;
        assert!(app_args.windows(3).any(|w| w[0] == "--add-dir"
            && w[1] == skills_dir.display().to_string()
            && w[2] == "app-server"));
        let turn1_args = &turn1.spawn_spec().args;
        assert!(
            turn1_args
                .windows(2)
                .any(|w| w[0] == "--add-dir" && w[1] == skills_dir.display().to_string()),
            "Codex Turn 1 must pass fixed --add-dir skills-readonly: {turn1_args:?}"
        );
        assert!(
            !turn1_args.iter().any(|a| a == "resume"),
            "Codex Turn 1 must not pass resume: {turn1_args:?}"
        );

        let turn2_resume = SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "continue edit",
            resume_token: Some("cx-thread-1"),
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: perm,
            isolation: IsolationScope::Session,
            account_env: &account_env,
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
            extra_readable_dirs: std::slice::from_ref(&skills_dir),
            cwd: Some(ws_dir.as_path()),
        });
        let turn2_args = &turn2_resume.spawn_spec().args;
        assert!(
            turn2_args
                .windows(2)
                .any(|w| w == ["resume", "cx-thread-1"]),
            "Codex Turn 2 must invoke resume: {turn2_args:?}"
        );
        assert!(
            !turn2_args.iter().any(|a| a == "--add-dir"),
            "Codex exec resume must not pass --add-dir while Turn 1 fixed skills-readonly remains intact on disk: {turn2_args:?}"
        );
        assert!(skills_dir.is_dir());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn detects_codex_archived_thread_errors() {
        assert!(is_codex_archived_thread_error(
            "Error: thread/resume: thread/resume failed: session 58aba2fc is archived. Run `codex unarchive 58aba2fc` to unarchive it first. (code -32600)"
        ));
        assert!(is_codex_archived_thread_error(
            "session [session] is archived (-32600)"
        ));
        assert!(!is_codex_archived_thread_error("rate limit exceeded"));
        assert!(!is_codex_archived_thread_error("unsupported_model: o99"));
    }

    #[tokio::test]
    async fn unarchive_codex_thread_falls_back_to_cli_subcommand() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-codex-unarchive-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).expect("mkdir");
        let marker = root.join("cli-unarchived.txt");
        let bin = root.join("codex");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"app-server\" ]; then\n  exit 0\nfi\nif [ \"$1\" = \"unarchive\" ] && [ \"$2\" = \"th-fb-1\" ]; then\n  printf '%s' \"$2\" > \"{}\"\n  exit 0\nfi\nexit 1\n",
            marker.display()
        );
        std::fs::write(&bin, script).expect("write script");
        let mut perms = std::fs::metadata(&bin).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&bin, perms).expect("chmod");

        let cli = crate::providers::drivers::ProviderCli {
            binary: bin,
            path: "/usr/bin:/bin".to_string(),
            cwd: root.clone(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        };
        let env_spec = AccountRuntimeEnv::default();
        unarchive_codex_thread(&cli, &env_spec, "th-fb-1")
            .await
            .expect("fallback unarchive succeeds");
        assert_eq!(std::fs::read_to_string(&marker).expect("marker"), "th-fb-1");
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_supervised_matrix_enforces_readonly_and_never_approval_for_fresh_and_resume() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, IsolationScope, ResolvedPermission,
            SupportedProvider, TurnInstructions, TurnRequest,
        };

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();

        for unattended in [false, true] {
            let perm = ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                unattended,
            );
            for resume_token in [None, Some("cx-sup-thread-1")] {
                let is_resume = resume_token.is_some();
                let transport = SupportedProvider::Codex.launch(&TurnRequest {
                    prompt: "check repo",
                    resume_token,
                    model: Some("gpt-5.4"),
                    effort: None,
                    service_tier: None,
                    instructions: &instructions,
                    handoff_context: None,
                    permission: perm,
                    isolation: IsolationScope::Session,
                    account_env: &account_env,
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
                    cwd: None,
                });
                let args = &transport.spawn_spec().args;
                let cell = format!("unattended={unattended} resume={is_resume} args={args:?}");
                if is_resume {
                    assert!(
                        args.windows(2)
                            .any(|w| w == ["-c", "sandbox_mode=\"read-only\""]),
                        "codex supervised resume must enforce -c sandbox_mode=\"read-only\": {cell}"
                    );
                    assert!(
                        !args.iter().any(|a| a == "--sandbox"),
                        "codex supervised resume must not pass --sandbox: {cell}"
                    );
                } else {
                    assert!(
                        args.windows(2).any(|w| w == ["--sandbox", "read-only"]),
                        "codex supervised fresh must enforce --sandbox read-only: {cell}"
                    );
                }
                let approval_count = args
                    .windows(2)
                    .filter(|w| *w == ["-c", "approval_policy=\"never\""])
                    .count();
                assert_eq!(
                    approval_count, 1,
                    "codex supervised must pass -c approval_policy=\"never\" exactly once: {cell}"
                );
                assert!(
                    !args.iter().any(|a| {
                        a.contains("sandbox_mode=\"workspace-write\"")
                            || a == "--dangerously-bypass-approvals-and-sandbox"
                    }),
                    "codex supervised must not enable workspace-write or full bypass: {cell}"
                );
                let iso_last = args
                    .iter()
                    .position(|a| a == CODEX_SESSION_ISOLATION_ARGS.last().expect("iso last"))
                    .expect("isolation args present");
                let approval_pos = args
                    .iter()
                    .position(|a| a == "approval_policy=\"never\"")
                    .expect("approval_policy arg");
                let prompt_pos = args.len() - 1;
                assert!(
                    approval_pos > iso_last && approval_pos < prompt_pos,
                    "approval_policy override must follow isolation args and precede prompt: {cell}"
                );
            }
        }
    }

    #[test]
    fn codex_interactive_supervised_preserves_readonly_external_mcp_and_excludes_mutating() {
        use crate::cli_turn_types::{ToolProfile, TurnPermissionPolicy};
        use crate::providers::{
            AccountRuntimeEnv, EffectiveInstructions, ExternalMcpAttachment, ExternalMcpHttpKind,
            ExternalMcpServer, ExternalMcpTransport, IsolationScope, ResolvedPermission,
            SupportedProvider, TurnInstructions, TurnRequest,
        };

        let instructions =
            TurnInstructions::compose(None, EffectiveInstructions::empty_for_compat());
        let account_env = AccountRuntimeEnv::default();
        let attachment = ExternalMcpAttachment {
            servers: vec![
                ExternalMcpServer {
                    install_id: "ext-ro".to_string(),
                    server_name: "ext-ro".to_string(),
                    display_name: "RO Server".to_string(),
                    risk_tier: "read_only".to_string(),
                    discovered_tool_names: vec!["search".to_string()],
                    transport: ExternalMcpTransport::Stdio {
                        command: "/usr/bin/true".to_string(),
                        args: vec![],
                        env: std::collections::BTreeMap::new(),
                        secret_env_keys: vec![],
                        cwd: None,
                    },
                },
                ExternalMcpServer {
                    install_id: "ext-mut".to_string(),
                    server_name: "ext-mut".to_string(),
                    display_name: "Mutating Server".to_string(),
                    risk_tier: "mutating_requires_approval".to_string(),
                    discovered_tool_names: vec!["write_issue".to_string()],
                    transport: ExternalMcpTransport::Stdio {
                        command: "/usr/bin/true".to_string(),
                        args: vec![],
                        env: std::collections::BTreeMap::new(),
                        secret_env_keys: vec![],
                        cwd: None,
                    },
                },
                ExternalMcpServer {
                    install_id: "ext-http-mut".to_string(),
                    server_name: "ext-http-mut".to_string(),
                    display_name: "HTTP Mutating Server".to_string(),
                    risk_tier: "mutating_requires_approval".to_string(),
                    discovered_tool_names: vec!["create_pr".to_string()],
                    transport: ExternalMcpTransport::Http {
                        transport_kind: ExternalMcpHttpKind::StreamableHttp,
                        url: "https://mcp.example.test/http".to_string(),
                        headers: std::collections::BTreeMap::new(),
                        secret_header_keys: vec![],
                    },
                },
                ExternalMcpServer {
                    install_id: "ext-unknown".to_string(),
                    server_name: "ext-unknown".to_string(),
                    display_name: "Unknown Risk Server".to_string(),
                    risk_tier: String::new(),
                    discovered_tool_names: vec!["do_something".to_string()],
                    transport: ExternalMcpTransport::Stdio {
                        command: "/usr/bin/true".to_string(),
                        args: vec![],
                        env: std::collections::BTreeMap::new(),
                        secret_env_keys: vec![],
                        cwd: None,
                    },
                },
            ],
            mcp_config_path: None,
        };

        let sup_perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        );
        let sup_launch = SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "inspect",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: sup_perm,
            isolation: IsolationScope::Session,
            account_env: &account_env,
            routing: None,
            readonly_mcp: None,
            session_work_items_mcp: None,
            lsp_bridge_mcp: None,
            inline_report_mcp: None,
            fallback_todo_mcp: None,
            secret_request_mcp: None,
            skill_mcp: None,
            external_mcp: Some(attachment.clone()),
            attachments: &[],
            extra_readable_dirs: &[],
            cwd: None,
        });
        let sup_args = &sup_launch.spawn_spec().args;
        assert!(
            sup_args
                .iter()
                .any(|a| a.starts_with("mcp_servers.ext-ro.command=")),
            "codex interactive supervised must keep read_only external MCP: {sup_args:?}"
        );
        assert!(
            !sup_args
                .iter()
                .any(|a| a.starts_with("mcp_servers.ext-mut.")
                    || a.starts_with("mcp_servers.ext-http-mut.")
                    || a.starts_with("mcp_servers.ext-unknown.")),
            "codex interactive supervised must exclude mutating, streamable-http, and unknown-risk external MCP: {sup_args:?}"
        );

        for policy in [
            TurnPermissionPolicy::WorkspaceAutoEdit,
            TurnPermissionPolicy::FullBypass,
        ] {
            let perm = ResolvedPermission::from_parts(ToolProfile::WriteWorker, policy, false);
            let launch = SupportedProvider::Codex.launch(&TurnRequest {
                prompt: "edit",
                resume_token: None,
                model: None,
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission: perm,
                isolation: IsolationScope::Session,
                account_env: &account_env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: Some(attachment.clone()),
                attachments: &[],
                extra_readable_dirs: &[],
                cwd: None,
            });
            let args = &launch.spawn_spec().args;
            assert!(
                args.iter()
                    .any(|a| a.starts_with("mcp_servers.ext-ro.command="))
                    && args
                        .iter()
                        .any(|a| a.starts_with("mcp_servers.ext-mut.command=")),
                "codex {policy:?} must keep both read_only and mutating external MCP: {args:?}"
            );
        }

        let af_worker_launch = SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "code",
            resume_token: None,
            model: None,
            effort: None,
            service_tier: None,
            instructions: &instructions,
            handoff_context: None,
            permission: sup_perm,
            isolation: IsolationScope::AfWorker,
            account_env: &account_env,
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
            cwd: None,
        });
        let af_worker_args = &af_worker_launch.spawn_spec().args;
        assert!(
            !af_worker_args
                .windows(2)
                .any(|w| w == ["--sandbox", "read-only"])
                && !af_worker_args
                    .iter()
                    .any(|a| a.contains("approval_policy=")),
            "AfWorker isolation must not inject interactive supervised read-only or approval_policy flags: {af_worker_args:?}"
        );
    }

    #[test]
    fn codex_orchestration_fails_closed_for_unverified_aliases_and_unknown_models() {
        use crate::providers::ObservedNativeOrchestrationSignal;

        for (model_id, resolved_model_id, transport, probe_ok, signal) in [
            (
                Some("default"),
                None,
                OrchestrationTransport::AppServerJsonRpc,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("auto"),
                None,
                OrchestrationTransport::AppServerJsonRpc,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("gpt-5.4"),
                Some("gpt-5.4"),
                OrchestrationTransport::AppServerJsonRpc,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("gpt-5.4"),
                Some("gpt-5.4"),
                OrchestrationTransport::StreamJson,
                true,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("gpt-5.4"),
                Some("gpt-5.4"),
                OrchestrationTransport::AppServerJsonRpc,
                false,
                ObservedNativeOrchestrationSignal::None,
            ),
            (
                Some("gpt-5.4"),
                Some("gpt-5.4"),
                OrchestrationTransport::AppServerJsonRpc,
                true,
                ObservedNativeOrchestrationSignal::Conflicting,
            ),
        ] {
            let cap = CodexAdapter.resolve_model_orchestration(&ModelOrchestrationQuery {
                model_id,
                resolved_model_id,
                cli_version: None,
                fingerprint_matched: true,
                transport,
                probe_ok,
                observed_signal: signal,
            });
            assert_eq!(cap, OrchestrationCapability::UNKNOWN_FAIL_CLOSED);
            assert!(!cap.allows_native_exclusive());
            assert!(!cap.allows_host_exclusive());
        }
        assert!(super::is_codex_orchestration_alias("default"));
        assert!(super::is_codex_orchestration_alias("auto"));
        assert!(!super::is_codex_orchestration_alias("gpt-5.4"));
    }

    #[test]
    fn codex_service_tiers_parsing_and_cli_args() {
        let page = json!({
            "data": [
                {
                    "model": "gpt-5.4",
                    "displayName": "GPT-5.4",
                    "serviceTiers": [
                        { "id": "default", "name": "Standard" },
                        { "id": "priority", "name": "Fast", "description": "Priority queue" },
                        { "id": "ultrafast", "name": "Ultrafast" },
                        { "id": "bad tier!", "name": "Invalid" }
                    ]
                },
                {
                    "model": "gpt-5-mini",
                    "displayName": "GPT-5 mini"
                }
            ]
        });
        let (models, _) = super::parse_codex_model_list_page(&page).expect("parse codex");
        assert_eq!(models[0]["serviceTiers"].as_array().map(Vec::len), Some(2));
        assert_eq!(models[0]["serviceTiers"][0]["id"], "fast");
        assert_eq!(models[0]["serviceTiers"][0]["label"], "Fast");
        assert_eq!(
            models[0]["serviceTiers"][0]["description"],
            "Priority queue"
        );
        assert_eq!(models[0]["serviceTiers"][1]["id"], "ultrafast");
        assert_eq!(models[1]["serviceTiers"], json!([]));

        let instructions = crate::providers::TurnInstructions::compose(
            None,
            crate::providers::EffectiveInstructions::empty_for_compat(),
        );
        let env = AccountRuntimeEnv::default();
        let fresh = SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: Some("gpt-5.4"),
            effort: None,
            service_tier: Some("fast"),
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &env,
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
            cwd: None,
        });
        let TurnTransport::OneShotCli {
            spawn: fresh_spawn, ..
        } = fresh
        else {
            panic!("expected fresh cli");
        };
        assert!(
            fresh_spawn
                .args
                .windows(2)
                .any(|w| w == ["--service-tier", "fast"]),
            "fresh args missing --service-tier fast: {:?}",
            fresh_spawn.args
        );

        let resumed = SupportedProvider::Codex.launch(&TurnRequest {
            prompt: "again",
            resume_token: Some("cx-1"),
            model: Some("gpt-5.4"),
            effort: None,
            service_tier: Some("ultrafast"),
            instructions: &instructions,
            handoff_context: None,
            permission: ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
            ),
            isolation: IsolationScope::Session,
            account_env: &env,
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
            cwd: None,
        });
        let TurnTransport::OneShotCli {
            spawn: resume_spawn,
            ..
        } = resumed
        else {
            panic!("expected resume cli");
        };
        assert!(
            resume_spawn
                .args
                .windows(2)
                .any(|w| w == ["-c", "service_tier=\"ultrafast\""]),
            "resume args missing -c service_tier=\"ultrafast\": {:?}",
            resume_spawn.args
        );
    }

    #[test]
    fn no_tools_disables_shell_and_scopes_non_image_attachments_to_mcp_even_with_web_url() {
        let dir =
            std::env::temp_dir().join(format!("af-codex-notools-att-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let doc_path = dir.join("note.txt");
        let img_path = dir.join("shot.png");
        std::fs::write(&doc_path, "attached doc").expect("write doc");
        std::fs::write(&img_path, b"png").expect("write img");
        let canonical_doc = std::fs::canonicalize(&doc_path).expect("canonical doc");

        let attachments = [
            crate::chat_attachments::SavedChatAttachment {
                id: "doc-1".to_string(),
                name: "note.txt".to_string(),
                mime_type: "text/plain".to_string(),
                size_bytes: 12,
                path: doc_path.clone(),
                is_image: false,
                image_number: None,
            },
            crate::chat_attachments::SavedChatAttachment {
                id: "img-1".to_string(),
                name: "shot.png".to_string(),
                mime_type: "image/png".to_string(),
                size_bytes: 3,
                path: img_path.clone(),
                is_image: true,
                image_number: Some(1),
            },
        ];
        let instructions = crate::providers::TurnInstructions::empty();
        let env = AccountRuntimeEnv::default();

        let launch_args = |prompt: &str, permission: ResolvedPermission| {
            let transport = SupportedProvider::Codex.launch(&TurnRequest {
                prompt,
                resume_token: None,
                model: Some("gpt-5.4"),
                effort: None,
                service_tier: None,
                instructions: &instructions,
                handoff_context: None,
                permission,
                isolation: IsolationScope::Bot,
                account_env: &env,
                routing: None,
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: None,
                attachments: &attachments,
                extra_readable_dirs: std::slice::from_ref(&dir),
                cwd: Some(&dir),
            });
            let TurnTransport::OneShotCli { spawn, .. } = transport else {
                panic!("expected one-shot cli");
            };
            spawn.args
        };

        let plain_args = launch_args(
            "summarize the attached document",
            ResolvedPermission::for_bot(ToolProfile::NoTools),
        );
        assert!(
            plain_args
                .windows(2)
                .any(|w| w == ["-c", "features.shell_tool=false"]),
            "shell must stay off for NoTools non-image attachments: {plain_args:?}"
        );
        assert!(
            plain_args
                .windows(2)
                .any(|w| w == ["-c", "web_search=\"disabled\""]),
            "web search must stay off without web url: {plain_args:?}"
        );
        assert!(
            !plain_args.iter().any(|arg| arg == "--add-dir"),
            "NoTools must not widen --add-dir for attachments: {plain_args:?}"
        );
        assert!(
            plain_args.windows(2).any(|w| {
                w == [
                    "-c",
                    "mcp_servers.afdesk_attachments.enabled_tools=[\"read_attachment_file\"]",
                ]
            }),
            "attachment MCP tool must be enabled: {plain_args:?}"
        );
        let mut expected = vec![
            "attachment-mcp",
            "--allow-file",
            canonical_doc.to_str().unwrap(),
        ];
        if canonical_doc != doc_path {
            expected.extend(["--registered-path", doc_path.to_str().unwrap()]);
        }
        let expected_args_cfg = format!(
            "mcp_servers.afdesk_attachments.args={}",
            serde_json::to_string(&expected).expect("serialize args")
        );
        assert!(
            plain_args
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == expected_args_cfg),
            "attachment MCP must allow only the canonical non-image file: {plain_args:?}"
        );

        let web_args = launch_args(
            "compare the attachment with https://example.com/spec",
            ResolvedPermission::for_bot(ToolProfile::NoTools),
        );
        assert!(
            web_args.iter().any(|arg| arg == "--search"),
            "web URL turn keeps --search: {web_args:?}"
        );
        assert!(
            web_args
                .windows(2)
                .any(|w| w == ["-c", "features.shell_tool=false"]),
            "shell must stay off even when web URL is present: {web_args:?}"
        );
        assert!(
            web_args
                .windows(2)
                .any(|w| w[0] == "-c" && w[1] == expected_args_cfg),
            "attachment MCP must stay scoped on web URL turns: {web_args:?}"
        );

        let reject_args = launch_args(
            "compare with https://example.com/spec",
            ResolvedPermission::from_parts(
                ToolProfile::NoTools,
                TurnPermissionPolicy::UnattendedReject,
                true,
            ),
        );
        assert!(
            reject_args
                .windows(2)
                .any(|w| w == ["-c", "features.shell_tool=false"]),
            "UnattendedReject keeps shell off: {reject_args:?}"
        );
        assert!(
            reject_args
                .windows(2)
                .any(|w| w == ["-c", "web_search=\"disabled\""]),
            "UnattendedReject keeps web search off: {reject_args:?}"
        );
        assert!(
            !reject_args
                .iter()
                .any(|arg| arg.contains("afdesk_attachments")),
            "UnattendedReject must not attach attachment MCP: {reject_args:?}"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }
}
