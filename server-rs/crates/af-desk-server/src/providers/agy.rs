use std::collections::{BTreeMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{ChildStdin, Command};

use crate::agy_account::{
    AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV, AgyUsageProvenance, assess_agy_account_profile,
    canonical_agy_account_scope_key, resolve_agy_account_env,
};
use crate::agy_acp::{AGY_ACP_ARGS, AGY_ACP_STRIP_ENV_KEYS, AcpTurnPlan, MAX_ACP_LINE_BYTES};
use crate::chat_attachments::{append_attachments_prompt_block, collect_attachment_parent_dirs};
pub use crate::cli_output::extract_claude_or_agy_tool_events;
use crate::cli_turn_types::{
    CliRateLimitWindow, ToolProfile, TurnPermissionPolicy, pgid_reap_grace_duration,
};
#[cfg(any(test, feature = "test-support"))]
use crate::cli_turn_types::{CliUsageSnapshot, ParsedCliOutput, UsageSnapshotSink};
use crate::model_discovery::{
    ChildDiscoveryEnv, DiscoveryBatch, DiscoveryFailure, MAX_DISCOVERY_ITEMS, MAX_DISCOVERY_LINES,
    MAX_DISCOVERY_VALID_MODELS, OmittedModelCollector, OmittedModelReason,
    apply_child_discovery_env, resolve_discovery_binary, run_discovery_cli, run_discovery_rpc,
    validate_discovered_model_id,
};
use crate::providers::agy_model_discovery::{
    AGY_ACP_MODEL_DISCOVERY_ENABLED, AGY_MODEL_DISCOVERY_ACP_ARGS, AGY_MODELS_SUBCOMMAND_ARGS,
    AgyModelDiscoveryOptions, AgyThoughtLevelSpec, JSONRPC_METHOD_NOT_FOUND,
    MAX_ACP_DISCOVERY_LINES, MODEL_CONFIG_ID, agy_discovery_env_removals,
    build_acp_discovered_model_value, build_acp_initialize_request, build_acp_session_new_request,
    build_acp_set_model_request, extract_acp_base_models_with_omissions,
    extract_acp_config_current_value, extract_acp_thought_levels, sanitize_discovery_error,
    verify_acp_discovery_protocol_version,
};
use crate::providers::agy_usage_probe::{
    AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS, AGY_USAGE_PROBE_CACHE_TTL, AgyProbeCommand,
    AgyProvenanceCachePolicy, AgyProvenanceUsageCache, AgyQuotaCacheKey, AgyQuotaProbeCache,
    AgyUsageFailureKind, AgyUsageProbeOptions, AgyUsageProbeOutcome, AgyUsageProbeOutputInput,
    AgyUsageProbeReport, AgyUsageProvenanceCacheKey, AgyUsageUnavailableReason,
    apply_agy_usage_outcome_to_check, is_isolated_agy_account, is_parent_session_env_key,
    meets_min_usage_probe_version, outcome_from_usage_report, parse_agy_usage_probe_output,
    parse_agy_usage_probe_report,
};
#[cfg(any(test, feature = "test-support"))]
use crate::providers::drivers::{
    JsonStreamIngestor, StreamingUsageTracker, json_f64, json_i64, non_empty_trimmed,
    parse_captured_json_output,
};
use crate::providers::drivers::{
    ProcessGroupGuard, build_enriched_path, frame_prompt, reap_child_process_group,
};
use crate::providers::login_dirs::{LoginDirGuard, LoginDirRule};
use crate::providers::{
    AccountEnvSpec, ApiKeyEnv, BotRouting, Capabilities, CliSyncSpec, CliUpdateSpec,
    ConfigRootSpec, DiscoveryContext, ExternalMcpAttachment, InstallHint, InstructionChannel,
    InstructionPolicy, IsolationScope, LoginStoreSpec, LoginVerification, ModelDiscoverer,
    ModelOrchestrationEntry, ModelOrchestrationQuery, ModelPolicy, ModelRefreshPolicy,
    OrchestrationTransport, PermissionMapping, ProcessSpec, ProfileDirEnv, ProviderAdapter,
    ProviderDescriptor, QuotaProbe, QuotaRefreshPolicy, ResolvedPermission, SetupProbe, SetupSpec,
    StartupTimeout, SubscriptionGuard, SupportedProvider, TurnLauncher, TurnOutput, TurnRequest,
    TurnSpec, TurnTransport, VisualDecisionSupport, resolve_model_orchestration_from_table,
};
use crate::publish_credential::{
    is_publish_credential_isolation_active_in_env, is_stripped_publish_credential_env_key,
};
use crate::setup_status::{
    CommandRun, DEFAULT_COMMAND_TIMEOUT, SetupCheck, SetupProbeEnv, base_provider_check,
    elapsed_ms, find_executable, fix_cmd, locate_provider_binary, parse_version,
};
pub use crate::turn_files::FileEvidence;
use af_protocol::pm_delegation::{
    ModelOrchestrationMode, NativeControlSupport, OrchestrationCapability,
    OrchestrationEvidenceKind,
};
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};

const SANDBOX_ARG: &str = "--sandbox";
const MAX_PROBE_OUTPUT_BYTES: usize = 2 * 1024 * 1024;
static GLOBAL_AGY_QUOTA_CACHE: LazyLock<AgyQuotaProbeCache> =
    LazyLock::new(AgyQuotaProbeCache::default);

pub(crate) fn process_agy_auth_records() -> &'static AgyProvenanceUsageCache {
    GLOBAL_AGY_QUOTA_CACHE.provenance()
}

pub(crate) fn clear_agy_account_state_in(
    cache: &AgyProvenanceUsageCache,
    data_dir: &Path,
    account_id: &str,
) {
    let trimmed = account_id.trim();
    if crate::agy_account::has_isolated_agy_profile_dir(data_dir, trimmed) {
        cache.bump_generation(trimmed);
        return;
    }
    if !trimmed.is_empty() && trimmed != crate::agy_account::AGY_HOST_SHARED_CACHE_KEY {
        cache.bump_generation(trimmed);
    }
    cache.bump_generation(crate::agy_account::AGY_HOST_SHARED_CACHE_KEY);
}

/// ACP sandbox and policy resolution produced by `AgyAdapter::permission_plan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcpPermission {
    pub sandbox: bool,
    pub policy: TurnPermissionPolicy,
    pub profile: ToolProfile,
}

/// Adapter implementation for the `agy` (Antigravity ACP) provider.
pub struct AgyAdapter;

pub const AGY_INSTALL_METHODS: &[super::CliInstallMethodSpec] = &[super::CliInstallMethodSpec {
    method: super::CliInstallMethod::Native,
    version_source: super::OfficialVersionSource::GithubReleases {
        owner: "google-antigravity",
        repo: "antigravity-cli",
        tag_prefixes: &["v", ""],
    },
    channel: "stable",
    self_update_supported: true,
    update_argv: &["update"],
    min_compatible_version: Some("0.1.0"),
    max_compatible_major: None,
}];

const REGISTRATION: &ProviderRegistration = ProviderId::Agy.registration();

pub const AGY_CANDIDATE_ORCHESTRATOR_MODEL_IDS: [&str; 3] = [
    "gemini-pro-orchestrator-neon",
    "gemini-pro-orchestrator",
    "gemini-pro-orchestrator-argon",
];

const AGY_CANDIDATE_ORCHESTRATOR_CAPABILITY: OrchestrationCapability = OrchestrationCapability {
    mode: ModelOrchestrationMode::Unknown,
    evidence: OrchestrationEvidenceKind::Candidate,
    native_control: NativeControlSupport::ALL_DISABLED,
    host_channel_available: false,
    max_children: 0,
    max_depth: 0,
};

const AGY_ORCHESTRATION_DESCRIPTORS: [ModelOrchestrationEntry; 3] = [
    ModelOrchestrationEntry {
        model_id: AGY_CANDIDATE_ORCHESTRATOR_MODEL_IDS[0],
        transport: OrchestrationTransport::AcpStdio,
        verified_cli_version: None,
        capability: AGY_CANDIDATE_ORCHESTRATOR_CAPABILITY,
    },
    ModelOrchestrationEntry {
        model_id: AGY_CANDIDATE_ORCHESTRATOR_MODEL_IDS[1],
        transport: OrchestrationTransport::AcpStdio,
        verified_cli_version: None,
        capability: AGY_CANDIDATE_ORCHESTRATOR_CAPABILITY,
    },
    ModelOrchestrationEntry {
        model_id: AGY_CANDIDATE_ORCHESTRATOR_MODEL_IDS[2],
        transport: OrchestrationTransport::AcpStdio,
        verified_cli_version: None,
        capability: AGY_CANDIDATE_ORCHESTRATOR_CAPABILITY,
    },
];

fn is_agy_orchestration_alias(raw: &str) -> bool {
    raw.eq_ignore_ascii_case("default")
}

fn turn_off_agy_cli_memory(transport: &mut TurnTransport) -> Result<(), super::ProviderError> {
    let TurnTransport::AcpSession { plan, .. } = transport else {
        return Err(super::cli_memory_not_off());
    };
    if plan.resume_session_id.is_some() {
        return Err(super::cli_memory_not_off());
    }
    plan.private_store = true;
    Ok(())
}

impl ProviderAdapter for AgyAdapter {
    const PROJECT_SUBAGENT_DIR: Option<&'static str> = Some(".agents/agents");

    fn new_subagent_content(content: &str) -> Option<String> {
        let (header, body) = content.strip_prefix("---\n")?.split_once("\n---\n")?;
        let fields = header.strip_suffix("\ntools: Read, Grep, Glob")?;
        Some(format!(
            "---\n{fields}\ntools: [view_file, grep_search, find_by_name]\n---\n{body}"
        ))
    }

    const QUESTION_MCP: Option<super::question_mcp::Channel> =
        Some(super::question_mcp::Channel::Acp);
    const TEAMMATE_APPROVAL_LIMIT: Option<Duration> = Some(Duration::from_secs(60));
    const MCP_CALL_DEADLINE: super::McpCallDeadline =
        super::McpCallDeadline::Fixed(Duration::from_secs(180));
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport = OrchestrationTransport::AcpStdio;
    const SUPERVISED_SHELL_NOTICE: Option<&'static str> = Some(
        "이 명령이 작업 폴더에 파일을 쓰면 허용해도 실패해요. 지금 agy의 셸은 작업 폴더에 쓸 수 없어요.",
    );
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Available,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: true,
        };
    const ACCOUNT_CAPABILITIES: af_protocol::ProviderAccountCapabilities =
        af_protocol::ProviderAccountCapabilities {
            official_login: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES.official_login,
            identity_verification: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .identity_verification,
            isolated_multi_profile: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .isolated_multi_profile,
            individual_logout: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES.individual_logout,
            concurrent_multi_account: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .concurrent_multi_account,
            per_account_usage_source: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .per_account_usage_source,
            latest_version_check: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .latest_version_check,
            opt_in_auto_update: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .opt_in_auto_update,
        };
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: REGISTRATION.id,
        aliases: REGISTRATION.aliases,
        binary_name: "agy",
        display_name: REGISTRATION.display_name,
        setup: SetupSpec {
            label: "Antigravity (agy)",
            subtitle: "Antigravity 구독 CLI",
            install: InstallHint {
                command: "curl -fsSL https://antigravity.google/install.sh | sh",
                docs_url: Some("https://antigravity.google/docs/getting-started"),
            },
            login_command: "agy acp --login",
            login_args: &["acp", "--login"],
            local_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostBrowser,
            ),
            remote_login_args: &[],
            remote_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostTerminal,
            ),
            login_verification: LoginVerification::DeferredToSession,
            legacy_account_aliases: REGISTRATION.legacy_account_aliases,
            oauth_origins: &[super::OAuthOriginSpec {
                host: "accounts.google.com",
                path_prefix: "/o/oauth2/",
            }],
            device_verification_origins: &[],
            sdk_required: false,
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::FirstTurnPromptWithResumeFallback,
            handoff_on_resume: true,
            reports_compaction: false,
            session_self_read_root_files: &["AGENTS.md", "GEMINI.md"],
            bot_self_read_root_files: &["AGENTS.md", "GEMINI.md"],
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::ManualOnly,
            reasoning_effort: AGY_ACP_MODEL_DISCOVERY_ENABLED,
            strict_live_effort_validation: true,
            visual_decision: VisualDecisionSupport::EveryModel,
            boxing_decision: VisualDecisionSupport::ListedModels,
        },
        quota_refresh: QuotaRefreshPolicy::ManualOnly,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::AGY_USAGE_MIN_INTERVAL_SECS,
        cli_sync: Some(CliSyncSpec {
            user_dir: ".gemini",
            file_name: "GEMINI.md",
            project_legacy_file: None,
        }),
        config_root: Some(ConfigRootSpec {
            dir: ".gemini/antigravity-cli",
            blocked_files: &[
                "oauth_creds.json",
                "google_accounts.json",
                "installation_id",
                "jetski_state.pbtxt",
                "antigravity_state.pbtxt",
                "antigravity-unified-session",
                "antigravity-oauth-token",
                "antigravity-oauth-token-unified",
                "mcp_oauth_tokens.json",
                "mcp-oauth-tokens.json",
                "gemini-credentials.json",
                "byok-secrets.json",
                "plugin-secrets.json",
            ],
            editable_files: &["settings.json"],
            write_root: ConfigWriteRoot::Agy,
        }),
        team: crate::providers::agy_team::TEAM,
        login_store: Some(LoginStoreSpec {
            home_dirs: &[".gemini", ".gemini/antigravity-cli", ".config/agy", ".agy"],
            files: &[
                "oauth_creds.json",
                "google_accounts.json",
                "antigravity-oauth-token",
                "antigravity-oauth-token-unified",
                "mcp_oauth_tokens.json",
                "mcp-oauth-tokens.json",
                "gemini-credentials.json",
                "byok-secrets.json",
                "plugin-secrets.json",
            ],
            data_dirs: &[crate::agy_account::REVIEW_HOME_DIR],
        }),
        login_dir_rule: LoginDirRule::AcpSettings,
        account_env: AccountEnvSpec {
            catalog_env_prefixes: &["GEMINI_", "AGY_"],
            profile_dir: ProfileDirEnv::AgyHome,
            isolated_extra_env: &[(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV, "1")],
            subscription_env_removals: &[
                "GOOGLE_APPLICATION_CREDENTIALS",
                "GEMINI_API_KEY",
                "GOOGLE_API_KEY",
                "GOOGLE_CLOUD_PROJECT",
                "GOOGLE_CLOUD_LOCATION",
            ],
            isolated_only_subscription_removals: &[],
            subscription_guard: SubscriptionGuard::Off,
            api_key: ApiKeyEnv {
                api_key_var: "GEMINI_API_KEY",
                base_url_var: None,
                clear_vars_without_endpoint: &["GOOGLE_GEMINI_BASE_URL", "GEMINI_API_BASE"],
                always_clear_vars: &[],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::Standard,
            output: TurnOutput::AcpEvents,
        },
        capabilities: Capabilities {
            room_routing: BotRouting::DeskMcpTools,
            bot_routing: BotRouting::DeskMcpTools,
            auto_fallback: false,
            auto_fallback_priority: None,
            af_coding_delegation: false,
            text_only_one_shot: false,
            display_only_text: Some(crate::providers::display_text::DisplayOnlyText {
                effort: "low",
            }),
            supports_isolated_bot_resume: REGISTRATION.supports_isolated_bot_resume,
            supports_session_continuation: true,
            read_only: crate::providers::ReadOnlySupport::Locked(
                crate::providers::ReadOnlyLockSpec {
                    capability: af_protocol::capabilities::CapabilityId::ProvidersAgyReadOnly,
                    unavailable_message: crate::providers::AGY_READ_ONLY_UNAVAILABLE_MESSAGE,
                },
            ),
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: crate::providers::StructuredProgressSupport::Supported,
            live_subagent_stream: crate::providers::StructuredProgressSupport::Supported,
            deliver_now: true,
            live_tool_approval: true,
            auto_edit_tool_approval: true,
            interactive_question: true,
            subagents: false,
            fork_handoff: true,
            images: true,
            plan_mode: true,
            subagent_stop: false,
            history_hide: false,
            hooks: true,
            mcp_transport: super::SkillTransport::SandboxedStdio,
            skills_mcp: true,
            session_work_tools_mcp: true,
            skill_switches: false,
            mcp_sse: super::McpSseSupport::ServerRelay,
            forbids_supervised_mutating_mcp: false,
            config_dir_override: false,
            cli_memory: crate::providers::CliMemory::AutoSaves {
                turn_off: turn_off_agy_cli_memory,
                drops_resume: true,
            },
        },
        af_worker: super::AfWorkerSpec {
            exec_args: super::WorkerExecArgs::NONE,
            managed_cost_unobserved: false,
            model_flag: None,
            effort_arg: super::EffortArgFormat::None,
            non_interactive_exec_args: super::never_non_interactive_exec_args,
        },
        isolation_args: super::IsolationArgs {
            session: &AGY_ACP_ARGS,
            bot_extra: &[],
            af_worker: &AGY_ACP_ARGS,
        },
        skills: super::SkillSpec {
            user_dir: Some(".gemini/config/skills"),
            extra_user_dirs: &[".gemini/antigravity-cli/skills", ".agents/skills"],
            project_dir: Some(".agents/skills"),
            user_command_dirs: &[],
            project_command_dirs: &[],
            subagent_dir: Some(".gemini/config/agents"),
            subagent_format: super::SubagentFormat::MarkdownFrontmatter,
            override_store: None,
        },
        hooks: super::HookSpec {
            sources: &[
                super::HookSourceSpec {
                    scope: super::HookSourceScope::User,
                    path: super::HookSourcePath::File(".gemini/config/hooks.json"),
                    format: super::HookFormat::NamedEventGroupsJson,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::Project,
                    path: super::HookSourcePath::File(".agents/hooks.json"),
                    format: super::HookFormat::NamedEventGroupsJson,
                },
            ],
        },
        unrecorded_worker: false,
        cli_update: CliUpdateSpec {
            managed_local_cli: REGISTRATION.managed_local_cli,
            latest_version_check: crate::agy_account::AGY_MULTI_ACCOUNT_CAPABILITIES
                .latest_version_check,
            opt_in_auto_update: false,
            update_argv: &["update"],
            disable_auto_update_env: Some(("AGY_CLI_DISABLE_AUTO_UPDATE", "true")),
            latest_version_source: Some(
                "https://api.github.com/repos/google-antigravity/antigravity-cli/releases/latest",
            ),
            install_methods: AGY_INSTALL_METHODS,
        },
    };

    const SUPPORTS_MANUAL_HOME_ENV: bool = true;
    const TRACKS_HOST_USAGE_IN_SETUP_CACHE: bool = true;
    const EFFORT_GATED_BY_CLASS_B: bool = true;
    const REQUIRES_EXACT_PROFILE_DIR: bool = true;

    fn resolve_manual_home_env(
        &self,
        data_dir: &Path,
        home_dir: &Path,
        account: Option<&Value>,
    ) -> Option<super::ManualHomeEnv> {
        let env_agy_home = std::env::var("AGY_HOME").ok();
        let resolved =
            resolve_agy_account_env(data_dir, home_dir, env_agy_home.as_deref(), account);
        Some(super::ManualHomeEnv {
            home_dir: resolved.agy_home,
            env: resolved.env,
            legacy_fallback_used: resolved.legacy_fallback_used,
        })
    }

    async fn probe_subscription_account_for_route(
        &self,
        input: &super::RouteSubscriptionProbeInput<'_>,
    ) -> Option<super::RouteSubscriptionProbeOutcome> {
        let desc = &Self::DESCRIPTOR;
        if find_executable(desc.binary_name, input.env).is_none() {
            return Some(super::RouteSubscriptionProbeOutcome {
                snapshot: crate::provider_secrets_store::AccountProbeSnapshot::not_connected(Some(
                    format!("{} CLI가 설치되지 않았습니다", desc.display_name),
                )),
                should_persist: true,
            });
        }
        let env_agy_home = if super::drivers::isolated_bin_dir_from_env().is_some()
            || !input.env.use_enriched_home_dirs
        {
            None
        } else {
            std::env::var("AGY_HOME").ok()
        };
        let resolved = resolve_agy_account_env(
            input.data_dir,
            &input.env.home,
            env_agy_home.as_deref(),
            Some(input.account),
        );
        let assessment = assess_agy_account_profile(
            input.data_dir,
            &input.env.home,
            env_agy_home.as_deref(),
            Some(input.account),
        );
        let agy_path = PathBuf::from(&resolved.agy_home);
        let isolated = resolved
            .env
            .contains_key(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV);
        let initialized = if isolated {
            agy_path.parent() == Some(input.data_dir.join("profiles").as_path())
                && crate::agy_account::is_agy_dir_initialized(
                    &agy_path,
                    crate::agy_account::AgyDir::IsolatedCli,
                )
        } else {
            crate::agy_account::is_agy_dir_initialized(&agy_path, crate::agy_account::AgyDir::Host)
        };
        let isolation_status = Some(assessment.isolation_status.as_str().to_string());
        let identity_source = Some(assessment.identity_source.as_str().to_string());
        let snapshot = if !initialized {
            crate::provider_secrets_store::AccountProbeSnapshot {
                auth_state: "needs_login".to_string(),
                last_checked_at: af_desk_db::write::now_iso(),
                error_message: Some(if isolated {
                    "격리 프로필 다중 로그인 검증이 완료되지 않았습니다. 이 컴퓨터에서 연결을 확인하거나 격리 로그인 명령을 복사해 다시 로그인해 주세요."
                        .to_string()
                } else {
                    "Antigravity 로그인이 필요합니다".to_string()
                }),
                quota_status: Some("manual_only".to_string()),
                verification_state: Some(assessment.verification_state.as_str().to_string()),
                isolation_status,
                identity_source,
                failure_class: Some("cli_auth_expired".to_string()),
                ..crate::provider_secrets_store::AccountProbeSnapshot::default()
            }
        } else {
            crate::provider_secrets_store::AccountProbeSnapshot {
                auth_state: "unknown".to_string(),
                last_checked_at: af_desk_db::write::now_iso(),
                error_message: Some(if isolated {
                    "격리 프로필 신원 확인 및 계정별 사용량 조회가 아직 검증되지 않았습니다"
                        .to_string()
                } else {
                    "세션 시작 시 인증 확인 (자동 사용량 조회 미지원)".to_string()
                }),
                quota_status: Some("manual_only".to_string()),
                verification_state: Some(assessment.verification_state.as_str().to_string()),
                isolation_status,
                identity_source,
                ..crate::provider_secrets_store::AccountProbeSnapshot::default()
            }
        };
        Some(super::RouteSubscriptionProbeOutcome {
            snapshot,
            should_persist: true,
        })
    }

    async fn check_post_update_account_auth(
        &self,
        input: super::PostUpdateAuthCheckInput,
    ) -> crate::provider_update_auto::AccountAuthCheckState {
        let run =
            crate::setup_status::run_cli_command(&input.bin, &["--version"], &input.probe_env)
                .await;
        if run.timed_out || run.code != Some(0) {
            crate::provider_update_auto::AccountAuthCheckState::CheckFailed {
                reason_code: "agy_version_probe_failed".to_string(),
            }
        } else {
            let initialized = if input.isolated {
                input.resolved_profile_dir.as_deref().is_some_and(|p| {
                    crate::agy_account::is_agy_dir_initialized(
                        p,
                        crate::agy_account::AgyDir::IsolatedCli,
                    )
                })
            } else {
                crate::agy_account::is_agy_dir_initialized(
                    &input.probe_env.home,
                    crate::agy_account::AgyDir::Host,
                )
            };
            if initialized {
                crate::provider_update_auto::AccountAuthCheckState::Authenticated { identity: None }
            } else {
                crate::provider_update_auto::AccountAuthCheckState::Unauthenticated
            }
        }
    }

    fn resolve_model_orchestration(
        &self,
        query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        resolve_model_orchestration_from_table(
            &AGY_ORCHESTRATION_DESCRIPTORS,
            query,
            Self::ORCHESTRATION_TRANSPORT,
            is_agy_orchestration_alias,
        )
    }

    fn clear_account_state(&self, data_dir: &Path, account_id: &str) {
        clear_agy_account_state_in(GLOBAL_AGY_QUOTA_CACHE.provenance(), data_dir, account_id);
    }

    fn build_login_command_payload(
        &self,
        account_id: &str,
        data_dir: &Path,
        validated_profile_dir: Option<&Path>,
    ) -> Option<Value> {
        let desc = &Self::DESCRIPTOR;
        let login_command = desc.setup.sign_in_command()?;
        let mut argv = Vec::with_capacity(1 + desc.setup.login_args.len());
        argv.push(desc.binary_name);
        argv.extend_from_slice(desc.setup.login_args);
        if let Some(pdir) = validated_profile_dir {
            let dir = pdir.display().to_string();
            let env = crate::agy_account::isolated_profile_env(pdir);
            let env_keys: Vec<&str> = env.keys().map(String::as_str).collect();
            let args = crate::agy_account::isolated_acp_args(pdir)?;
            argv.extend(args.iter().map(String::as_str));
            let quote = |value: &str| format!("'{}'", value.replace('\'', "'\\''"));
            let assignments = env
                .iter()
                .map(|(key, value)| format!("{key}={}", quote(value)))
                .collect::<Vec<_>>()
                .join(" ");
            let command = format!(
                "{} {} {} {} {} {}",
                assignments,
                login_command,
                args[0],
                quote(&args[1]),
                args[2],
                args[3]
            );
            return Some(json!({
                "accountId": account_id,
                "command": command,
                "argv": argv,
                "envKeys": env_keys,
                "env": env,
                "cwd": dir,
                "profileDir": dir,
            }));
        }
        let home_dir = crate::agy_account::resolve_user_home_dir(data_dir);
        let env_agy_home = std::env::var("AGY_HOME").ok();
        let resolved = crate::agy_account::resolve_agy_account_env(
            data_dir,
            &home_dir,
            env_agy_home.as_deref(),
            None,
        );
        let env_keys: Vec<&str> = resolved.env.keys().map(String::as_str).collect();
        Some(json!({
            "accountId": account_id,
            "command": login_command,
            "argv": argv,
            "envKeys": env_keys,
            "env": resolved.env,
            "cwd": resolved.agy_home,
            "profileDir": resolved.agy_home,
        }))
    }
}

impl PermissionMapping for AgyAdapter {
    type Plan = AcpPermission;

    fn permission_plan(&self, permission: ResolvedPermission) -> AcpPermission {
        let sandbox = match permission.policy() {
            TurnPermissionPolicy::ReadOnly
            | TurnPermissionPolicy::Supervised
            | TurnPermissionPolicy::UnattendedReject
            | TurnPermissionPolicy::BotWorkspaceWrite => true,
            TurnPermissionPolicy::WorkspaceAutoEdit | TurnPermissionPolicy::FullBypass => {
                match permission.profile() {
                    ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => true,
                    ToolProfile::WriteWorker => false,
                }
            }
        };
        AcpPermission {
            sandbox,
            policy: permission.policy(),
            profile: permission.profile(),
        }
    }
}

impl TurnLauncher for AgyAdapter {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        let clean_resume = request
            .resume_token
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let clean_model = request
            .model
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));
        let clean_effort = request.effort.map(str::trim).filter(|s| !s.is_empty());
        let clean_role_prompt = request.instructions.as_deref();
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
            clean_role_prompt
        } else {
            None
        };

        let perm = self.permission_plan(request.permission);
        let prompt_with_attachments =
            append_attachments_prompt_block(request.prompt, handoff_context, request.attachments);
        let fallback_prompt_with_attachments =
            append_attachments_prompt_block(request.prompt, available_handoff, request.attachments);
        let plan = AcpTurnPlan {
            dialect: crate::agy_acp::AcpDialect::Antigravity {
                asks_user: matches!(request.isolation, IsolationScope::Session)
                    && !request.permission.rejects_interactive_prompts()
                    && !matches!(perm.profile, ToolProfile::NoTools),
            },
            provider: SupportedProvider::Agy,
            private_store: false,
            prompt: frame_prompt(
                &prompt_with_attachments,
                prefixed_role_prompt,
                handoff_context,
            ),
            fallback_prompt: clean_resume.map(|_| {
                frame_prompt(
                    &fallback_prompt_with_attachments,
                    clean_role_prompt,
                    available_handoff,
                )
            }),
            resume_session_id: clean_resume.map(str::to_string),
            surface_session_not_found: matches!(request.isolation, IsolationScope::Bot),
            model: clean_model.map(str::to_string),
            effort: clean_effort.map(str::to_string),
            tool_profile: perm.profile,
            permission_policy: perm.policy,
            web_url: request.permission.grants_web_url(request.prompt),
            routing: request.routing.clone(),
            readonly_mcp: (matches!(request.isolation, IsolationScope::Bot)
                || matches!(request.isolation, IsolationScope::Session)
                    && perm.profile == ToolProfile::ReadOnlyExplorer)
                .then(|| request.readonly_mcp.clone().map(Box::new))
                .flatten(),
            session_work_items_mcp: (matches!(request.isolation, IsolationScope::Session)
                && request.session_work_items_mcp.as_ref().is_some_and(|wi| {
                    wi.allowed_when_read_only()
                        || request.permission.allows_session_work_items_mcp()
                }))
            .then(|| request.session_work_items_mcp.clone().map(Box::new))
            .flatten(),
            lsp_bridge_mcp: (matches!(request.isolation, IsolationScope::Session)
                && request.permission.allows_lsp_bridge(request.isolation))
            .then(|| request.lsp_bridge_mcp.clone().map(Box::new))
            .flatten(),
            inline_report_mcp: (matches!(request.isolation, IsolationScope::Session)
                && request
                    .permission
                    .allows_inline_report_mcp(request.isolation))
            .then(|| request.inline_report_mcp.clone().map(Box::new))
            .flatten(),
            fallback_todo_mcp: (!crate::mcp_schema_compat::is_class_b_off()
                && matches!(request.isolation, IsolationScope::Session)
                && request
                    .permission
                    .allows_fallback_todo_mcp(request.isolation))
            .then(|| request.fallback_todo_mcp.clone().map(Box::new))
            .flatten(),
            question_mcp: None,
            secret_request_mcp: (matches!(request.isolation, IsolationScope::Session)
                && request
                    .permission
                    .allows_secret_request_mcp(request.isolation))
            .then(|| request.secret_request_mcp.clone().map(Box::new))
            .flatten(),
            skill_mcp: (matches!(
                request.isolation,
                IsolationScope::Session | IsolationScope::Bot
            ) && request.permission.allows_skill_mcp(request.isolation))
            .then(|| request.skill_mcp.clone().map(Box::new))
            .flatten(),
            external_mcp: (matches!(
                request.isolation,
                IsolationScope::Session | IsolationScope::Bot
            ) && request
                .permission
                .allows_external_mcp_installs(request.isolation))
            .then(|| {
                request.external_mcp.as_ref().and_then(|ext| {
                    let servers: Vec<_> = ext
                        .servers
                        .iter()
                        .filter(|srv| {
                            request.permission.allows_external_mcp_server(
                                SupportedProvider::Agy,
                                request.isolation,
                                &srv.risk_tier,
                            )
                        })
                        .cloned()
                        .collect();
                    (!servers.is_empty()).then(|| {
                        Box::new(ExternalMcpAttachment {
                            servers,
                            mcp_config_path: ext.mcp_config_path.clone(),
                        })
                    })
                })
            })
            .flatten(),
            attachments: request.attachments.to_vec(),
            extra_readable_dirs: request.allowed_extra_readable_dirs().to_vec(),
            extra_attachment_roots: Vec::new(),
            require_inline_image: false,
        };

        let mut env = request.account_env.env.clone();
        if let Some((key, value)) = Self::DESCRIPTOR.cli_update.disable_auto_update_env {
            env.insert(key.to_string(), value.to_string());
        }
        let mut args: Vec<String> = AGY_ACP_ARGS.iter().map(ToString::to_string).collect();
        if perm.sandbox {
            args.push(SANDBOX_ARG.to_string());
        }
        let mut readable_dirs = collect_attachment_parent_dirs(request.attachments);
        for extra_dir in request.allowed_extra_readable_dirs() {
            if !extra_dir.as_os_str().is_empty()
                && !readable_dirs.iter().any(|existing| existing == extra_dir)
            {
                readable_dirs.push(extra_dir.clone());
            }
        }
        for dir in &readable_dirs {
            args.push("--add-dir".to_string());
            args.push(dir.display().to_string());
        }
        let mut env_remove = request.account_env.env_remove.clone();
        env_remove.extend(
            AGY_ACP_STRIP_ENV_KEYS
                .iter()
                .filter(|key| !env.contains_key(**key))
                .map(ToString::to_string),
        );

        TurnTransport::AcpSession {
            spawn: ProcessSpec {
                input: None,
                args,
                env,
                env_remove,
                login_guard: LoginDirGuard::for_turn(
                    SupportedProvider::Agy,
                    request.isolation,
                    perm.sandbox,
                ),
                settings_at: None,
                write_boundary: Default::default(),
            },
            plan: Box::new(plan),
        }
    }
}

impl SetupProbe for AgyAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        probe_agy_setup_for_account(env, &env.home, None).await
    }
}

pub async fn probe_agy_setup_for_account(
    env: &SetupProbeEnv,
    data_dir: &Path,
    account: Option<&Value>,
) -> SetupCheck {
    let started = Instant::now();
    let desc = &AgyAdapter::DESCRIPTOR;
    let mut check = base_provider_check(desc);
    let Some(bin) = locate_provider_binary(desc, env, &mut check, started) else {
        return check;
    };

    check.installed = true;
    check.executable_path = Some(bin.display().to_string());
    check.state = "unknown".to_string();
    check.logged_in = None;
    check.message = "세션 시작 시 확인".to_string();
    check.fix = Some(fix_cmd("login", desc.setup.login_command, None));

    let options = AgyUsageProbeOptions {
        enabled: env.agy_usage_probe_enabled,
        allow_isolated_accounts: AGY_USAGE_PROBE_ALLOW_ISOLATED_ACCOUNTS,
        class_b_off: env.class_b_off_override,
        allow_system_dirs: env.use_enriched_home_dirs,
        timeout: env.agy_usage_probe_timeout,
        cache_ttl: AGY_USAGE_PROBE_CACHE_TTL,
    };
    if !options.is_active() {
        check.duration_ms = elapsed_ms(started);
        return check;
    }
    if account
        .and_then(|acc| acc.get("authMode").and_then(Value::as_str))
        .is_some_and(|mode| mode.eq_ignore_ascii_case("api_key"))
    {
        check.duration_ms = elapsed_ms(started);
        return check;
    }
    if !options.allow_isolated_accounts && is_isolated_agy_account(account) {
        check.duration_ms = elapsed_ms(started);
        return check;
    }

    let env_agy_home = env
        .agy_home_override
        .as_ref()
        .map(|p| p.display().to_string())
        .or_else(|| {
            env.use_enriched_home_dirs
                .then(|| std::env::var("AGY_HOME").ok())
                .flatten()
        });
    let resolved = resolve_agy_account_env(data_dir, &env.home, env_agy_home.as_deref(), account);
    let key = AgyQuotaCacheKey::from_probe_env(&bin, &env.home, &resolved.agy_home, false);
    if account.is_none()
        && let Some(observation) = &env.previous_agy_usage
        && observation.key == key
    {
        check.version = observation.version.clone();
        apply_agy_usage_outcome_to_check(&mut check, observation.outcome.clone(), desc);
        let _ = env.host_agy_usage.set(observation.clone());
        check.duration_ms = elapsed_ms(started);
        return check;
    }
    let search_path = env.effective_search_path();

    if env.use_enriched_home_dirs {
        let assessment =
            assess_agy_account_profile(data_dir, &env.home, env_agy_home.as_deref(), account);
        let scope_key =
            canonical_agy_account_scope_key(assessment.profile_kind, &assessment.account_id);
        let generation = GLOBAL_AGY_QUOTA_CACHE
            .provenance()
            .current_generation(&scope_key);
        let req = AgyUsageProvenanceRequest {
            data_dir,
            home: &env.home,
            env_path: Some(&search_path),
            account,
            auth_generation: generation,
            options,
            cache_policy: AgyProvenanceCachePolicy::production(),
        };
        let (parsed_version, report) =
            probe_agy_usage_with_provenance_and_version(GLOBAL_AGY_QUOTA_CACHE.provenance(), &req)
                .await;
        check.version = parsed_version.clone();
        let outcome = outcome_from_usage_report(&report);
        if account.is_none() && matches!(outcome, AgyUsageProbeOutcome::LoggedIn { .. }) {
            let _ = env
                .host_agy_usage
                .set(super::agy_usage_probe::HostAgyObservation {
                    key,
                    checked: Instant::now(),
                    observed_at: af_desk_db::write::now_iso(),
                    version: parsed_version,
                    outcome: outcome.clone(),
                });
        }
        apply_agy_usage_outcome_to_check(&mut check, outcome, desc);
        check.duration_ms = elapsed_ms(started);
        return check;
    }

    let ver_run = run_agy_probe_command(
        &bin,
        AgyProbeCommand::Version,
        &search_path,
        &env.home,
        &resolved.env,
        env.command_timeout,
    )
    .await;
    let parsed_version = if !ver_run.timed_out && ver_run.code == Some(0) {
        parse_version(&ver_run.stdout)
    } else {
        None
    };
    check.version = parsed_version.clone();
    if !parsed_version
        .as_deref()
        .is_some_and(meets_min_usage_probe_version)
    {
        check.duration_ms = elapsed_ms(started);
        return check;
    }

    let usage_run = run_agy_probe_command(
        &bin,
        AgyProbeCommand::UsageJson,
        &search_path,
        &env.home,
        &resolved.env,
        options.timeout,
    )
    .await;
    let report = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: account
            .and_then(|acc| acc.get("id").and_then(Value::as_str))
            .unwrap_or("default:agy"),
        auth_generation: 0,
        exit_code: usage_run.code,
        timed_out: usage_run.timed_out,
        spawn_error: usage_run.spawn_error.as_deref(),
        stdout: &usage_run.stdout,
        stderr: &usage_run.stderr,
        min_interval: options.cache_ttl,
    });
    let outcome = outcome_from_usage_report(&report);
    if account.is_none() && matches!(outcome, AgyUsageProbeOutcome::LoggedIn { .. }) {
        let _ = env
            .host_agy_usage
            .set(super::agy_usage_probe::HostAgyObservation {
                key,
                checked: Instant::now(),
                observed_at: af_desk_db::write::now_iso(),
                version: parsed_version,
                outcome: outcome.clone(),
            });
    }
    apply_agy_usage_outcome_to_check(&mut check, outcome, desc);
    check.duration_ms = elapsed_ms(started);
    check
}

impl ModelDiscoverer for AgyAdapter {
    async fn discover(
        &self,
        ctx: &DiscoveryContext<'_>,
    ) -> Result<DiscoveryBatch, DiscoveryFailure> {
        discover_agy_models(ctx.bin_path, ctx.child_env, ctx.extra_env).await
    }
}

impl QuotaProbe for AgyAdapter {
    async fn probe_quota(
        &self,
        data_dir: &Path,
        home: &Path,
        env_path: Option<&str>,
        account: Option<&Value>,
    ) -> Option<Vec<CliRateLimitWindow>> {
        let options = AgyUsageProbeOptions::production();
        probe_agy_quota_with_options(
            &GLOBAL_AGY_QUOTA_CACHE,
            data_dir,
            home,
            env_path,
            account,
            &options,
            false,
        )
        .await
    }
}

pub async fn probe_agy_quota_with_options(
    cache: &AgyQuotaProbeCache,
    data_dir: &Path,
    home: &Path,
    env_path: Option<&str>,
    account: Option<&Value>,
    options: &AgyUsageProbeOptions,
    refresh: bool,
) -> Option<Vec<CliRateLimitWindow>> {
    if !refresh && !options.allow_isolated_accounts {
        let env_agy_home = options
            .allow_system_dirs
            .then(|| std::env::var("AGY_HOME").ok())
            .flatten();
        let assessment =
            assess_agy_account_profile(data_dir, home, env_agy_home.as_deref(), account);
        let scope_key =
            canonical_agy_account_scope_key(assessment.profile_kind, &assessment.account_id);
        let generation = cache.provenance().current_generation(&scope_key);
        let request = AgyUsageProvenanceRequest {
            data_dir,
            home,
            env_path,
            account,
            auth_generation: generation,
            options: *options,
            cache_policy: if options.allow_system_dirs {
                AgyProvenanceCachePolicy::production()
            } else {
                AgyProvenanceCachePolicy::for_test(options.cache_ttl)
            },
        };
        let report = probe_agy_usage_with_provenance(cache.provenance(), &request).await;
        return (!report.windows.is_empty()).then_some(report.windows);
    }
    if !options.is_active() {
        return None;
    }
    if account
        .and_then(|acc| acc.get("authMode").and_then(Value::as_str))
        .is_some_and(|mode| mode.eq_ignore_ascii_case("api_key"))
    {
        return None;
    }
    if !options.allow_isolated_accounts && is_isolated_agy_account(account) {
        return None;
    }
    let bin = if options.allow_system_dirs {
        resolve_discovery_binary(SupportedProvider::Agy, Some(home), env_path)?
    } else {
        let isolated_env = SetupProbeEnv::for_isolated_path(
            env_path.map(Path::new)?.to_path_buf(),
            home.to_path_buf(),
            options.timeout,
        );
        find_executable(AgyAdapter::DESCRIPTOR.binary_name, &isolated_env)?
    };
    let env_agy_home = options
        .allow_system_dirs
        .then(|| std::env::var("AGY_HOME").ok())
        .flatten();
    let resolved = resolve_agy_account_env(data_dir, home, env_agy_home.as_deref(), account);
    let force_file_token_storage = resolved
        .env
        .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
        .is_some_and(|v| v == "1");
    let cache_key =
        AgyQuotaCacheKey::from_probe_env(&bin, home, &resolved.agy_home, force_file_token_storage);

    if !refresh && let Some(cached) = cache.read_fresh_cached(&cache_key, options.cache_ttl) {
        return cached;
    }
    let _refresh_guard = cache.lock_refresh().await;
    if !refresh && let Some(cached) = cache.read_fresh_cached(&cache_key, options.cache_ttl) {
        return cached;
    }

    let search_path = if options.allow_system_dirs {
        build_enriched_path(Some(home), env_path)
    } else {
        env_path.unwrap_or_default().to_string()
    };
    let ver_timeout = DEFAULT_COMMAND_TIMEOUT.min(options.timeout);
    let ver_run = run_agy_probe_command(
        &bin,
        AgyProbeCommand::Version,
        &search_path,
        home,
        &resolved.env,
        ver_timeout,
    )
    .await;
    let version_ok = !ver_run.timed_out
        && ver_run.code == Some(0)
        && parse_version(&ver_run.stdout)
            .as_deref()
            .is_some_and(meets_min_usage_probe_version);
    if !version_ok {
        cache.store(cache_key, None);
        return None;
    }

    let usage_run = run_agy_probe_command(
        &bin,
        AgyProbeCommand::UsageJson,
        &search_path,
        home,
        &resolved.env,
        options.timeout,
    )
    .await;
    let windows = match parse_agy_usage_probe_output(
        usage_run.code,
        usage_run.timed_out,
        usage_run.spawn_error.as_deref(),
        &usage_run.stdout,
        &usage_run.stderr,
    ) {
        AgyUsageProbeOutcome::LoggedIn { windows } => (!windows.is_empty()).then_some(windows),
        AgyUsageProbeOutcome::LoggedOut
        | AgyUsageProbeOutcome::TimedOut
        | AgyUsageProbeOutcome::SpawnError
        | AgyUsageProbeOutcome::Unknown => None,
    };
    cache.store(cache_key, windows.clone());
    windows
}

#[derive(Debug, Clone, Copy)]
pub struct AgyUsageProvenanceRequest<'a> {
    pub data_dir: &'a Path,
    pub home: &'a Path,
    pub env_path: Option<&'a str>,
    pub account: Option<&'a Value>,
    pub auth_generation: u64,
    pub options: AgyUsageProbeOptions,
    pub cache_policy: AgyProvenanceCachePolicy,
}

pub async fn probe_agy_usage_with_provenance(
    cache: &AgyProvenanceUsageCache,
    request: &AgyUsageProvenanceRequest<'_>,
) -> AgyUsageProbeReport {
    probe_agy_usage_with_provenance_and_version(cache, request)
        .await
        .1
}

async fn probe_agy_usage_with_provenance_and_version(
    cache: &AgyProvenanceUsageCache,
    request: &AgyUsageProvenanceRequest<'_>,
) -> (Option<String>, AgyUsageProbeReport) {
    let data_dir = request.data_dir;
    let home = request.home;
    let env_path = request.env_path;
    let account = request.account;
    let auth_generation = request.auth_generation;
    let options = &request.options;
    let cache_policy = request.cache_policy;
    let env_agy_home = options
        .allow_system_dirs
        .then(|| std::env::var("AGY_HOME").ok())
        .flatten();
    let assessment = assess_agy_account_profile(data_dir, home, env_agy_home.as_deref(), account);
    let account_id = assessment.account_id.clone();
    let scope_key = canonical_agy_account_scope_key(assessment.profile_kind, &account_id);

    if !options.is_active() {
        return (
            None,
            AgyUsageProbeReport::unavailable(
                account_id,
                auth_generation,
                AgyUsageUnavailableReason::NotSupported,
                None,
            ),
        );
    }

    match assessment.usage_provenance {
        AgyUsageProvenance::UnavailableApiKey | AgyUsageProvenance::UnavailableDisabled => {
            return (
                None,
                AgyUsageProbeReport::unavailable(
                    account_id,
                    auth_generation,
                    AgyUsageUnavailableReason::NotSupported,
                    None,
                ),
            );
        }
        AgyUsageProvenance::UnavailableUnverifiedIdentity => {
            return (
                None,
                AgyUsageProbeReport::unavailable(
                    account_id,
                    auth_generation,
                    AgyUsageUnavailableReason::IdentityUnverified,
                    None,
                ),
            );
        }
        AgyUsageProvenance::HostSingleLogin => {}
    }

    let Some(bin) = (if options.allow_system_dirs {
        resolve_discovery_binary(SupportedProvider::Agy, Some(home), env_path)
    } else {
        env_path.and_then(|raw_path| {
            let isolated_env = SetupProbeEnv::for_isolated_path(
                Path::new(raw_path).to_path_buf(),
                home.to_path_buf(),
                options.timeout,
            );
            find_executable(AgyAdapter::DESCRIPTOR.binary_name, &isolated_env)
        })
    }) else {
        return (
            None,
            AgyUsageProbeReport::unavailable(
                account_id,
                auth_generation,
                AgyUsageUnavailableReason::NotSupported,
                None,
            ),
        );
    };

    let resolved = resolve_agy_account_env(data_dir, home, env_agy_home.as_deref(), account);
    let force_file_token_storage = resolved
        .env
        .get(AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
        .is_some_and(|v| v == "1");
    let probe_key =
        AgyQuotaCacheKey::from_probe_env(&bin, home, &resolved.agy_home, force_file_token_storage);
    let cache_key = AgyUsageProvenanceCacheKey {
        account_id: scope_key.clone(),
        auth_generation,
        probe_key: probe_key.clone(),
    };
    let effective_floor =
        cache_policy.effective_min_interval(options.cache_ttl, options.allow_system_dirs);

    if let Some((cached_version, mut cached)) = cache.read_within_floor_with_version(&cache_key) {
        cached.account_id = account_id;
        return (cached_version, cached);
    }

    let key_lock = cache.lock_for_key(&cache_key);
    let _guard = key_lock.lock().await;
    if let Some((cached_version, mut cached)) = cache.read_within_floor_with_version(&cache_key) {
        cached.account_id = account_id;
        return (cached_version, cached);
    }

    let search_path = if options.allow_system_dirs {
        build_enriched_path(Some(home), env_path)
    } else {
        env_path.unwrap_or_default().to_string()
    };
    let ver_timeout = DEFAULT_COMMAND_TIMEOUT.min(options.timeout);
    let ver_run = run_agy_probe_command(
        &bin,
        AgyProbeCommand::Version,
        &search_path,
        home,
        &resolved.env,
        ver_timeout,
    )
    .await;
    let parsed_version = if !ver_run.timed_out && ver_run.code == Some(0) {
        parse_version(&ver_run.stdout)
    } else {
        None
    };
    let version_ok = parsed_version
        .as_deref()
        .is_some_and(meets_min_usage_probe_version);
    if !version_ok {
        let report = AgyUsageProbeReport::unavailable(
            account_id,
            auth_generation,
            AgyUsageUnavailableReason::NotSupported,
            None,
        );
        cache.store_if_current_generation_with_version(
            cache_key,
            parsed_version.clone(),
            report.clone(),
            effective_floor,
        );
        return (parsed_version, report);
    }

    let usage_run = run_agy_probe_command(
        &bin,
        AgyProbeCommand::UsageJson,
        &search_path,
        home,
        &resolved.env,
        options.timeout,
    )
    .await;
    let mut report = parse_agy_usage_probe_report(&AgyUsageProbeOutputInput {
        account_id: &account_id,
        auth_generation,
        exit_code: usage_run.code,
        timed_out: usage_run.timed_out,
        spawn_error: usage_run.spawn_error.as_deref(),
        stdout: &usage_run.stdout,
        stderr: &usage_run.stderr,
        min_interval: effective_floor,
    });
    if options.allow_system_dirs && report.failure_kind == Some(AgyUsageFailureKind::AuthExpired) {
        let bumped_gen = cache.bump_generation(&scope_key);
        report.auth_generation = bumped_gen;
        let bumped_key = AgyUsageProvenanceCacheKey {
            account_id: scope_key,
            auth_generation: bumped_gen,
            probe_key,
        };
        cache.store_if_current_generation_with_version(
            bumped_key,
            parsed_version.clone(),
            report.clone(),
            effective_floor,
        );
    } else {
        cache.store_if_current_generation_with_version(
            cache_key,
            parsed_version.clone(),
            report.clone(),
            effective_floor,
        );
    }
    (parsed_version, report)
}

pub fn build_agy_probe_child_env(
    parent_env: &[(String, String)],
    search_path: &str,
    home: &Path,
    account_env: &BTreeMap<String, String>,
) -> BTreeMap<String, String> {
    let publish_isolation_active = is_publish_credential_isolation_active_in_env(parent_env);
    let mut child_env = BTreeMap::new();
    for (key, value) in parent_env {
        if is_stripped_publish_credential_env_key(key, publish_isolation_active)
            || af_vault::is_scrubbed_vault_env_key(key)
            || crate::git_env::GIT_ENV_STRIP_KEYS.contains(&key.as_str())
        {
            continue;
        }
        if !account_env.contains_key(key)
            && (AGY_ACP_STRIP_ENV_KEYS.contains(&key.as_str())
                || AgyAdapter::DESCRIPTOR
                    .account_env
                    .subscription_env_removals
                    .contains(&key.as_str())
                || is_parent_session_env_key(key))
        {
            continue;
        }
        child_env.insert(key.clone(), value.clone());
    }
    child_env.insert("PATH".to_string(), search_path.to_string());
    child_env.insert("HOME".to_string(), home.display().to_string());
    if let Some((key, value)) = AgyAdapter::DESCRIPTOR.cli_update.disable_auto_update_env {
        child_env.insert(key.to_string(), value.to_string());
    }
    for (key, value) in crate::setup_status::VERSION_MANAGER_OFFLINE_ENV {
        child_env.insert(key.to_string(), value.to_string());
    }
    for (key, value) in account_env {
        child_env.insert(key.clone(), value.clone());
    }
    af_vault::scrub_vault_env_map(&mut child_env);
    for key in crate::git_env::GIT_ENV_STRIP_KEYS {
        child_env.remove(key);
    }
    child_env
}

async fn read_capped_stream<R: tokio::io::AsyncRead + Unpin>(
    stream: Option<R>,
    limit: usize,
) -> String {
    let Some(reader) = stream else {
        return String::new();
    };
    let mut buf = Vec::new();
    let mut limited = reader.take(limit as u64);
    let _ = limited.read_to_end(&mut buf).await;
    String::from_utf8_lossy(&buf).into_owned()
}

async fn run_agy_probe_command(
    bin: &Path,
    subcommand: AgyProbeCommand,
    search_path: &str,
    home: &Path,
    account_env: &BTreeMap<String, String>,
    timeout: Duration,
) -> CommandRun {
    let parent_env: Vec<(String, String)> = std::env::vars().collect();
    let child_env = build_agy_probe_child_env(&parent_env, search_path, home, account_env);

    let mut cmd = crate::git_env::command_tokio_without_git_env(bin);
    cmd.env_clear().envs(&child_env);
    if let Err(message) = crate::agy_account::bind_isolated_home(&mut cmd) {
        return CommandRun {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            spawn_error: Some(message.to_string()),
        };
    }
    cmd.args(subcommand.args())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    crate::git_env::strip_git_env_tokio(&mut cmd);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => {
            return CommandRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_error: Some(err.to_string()),
            };
        }
    };

    let child_pgid = child.id();
    let reap_grace = pgid_reap_grace_duration();
    let mut pgid_guard = ProcessGroupGuard::new(child_pgid, reap_grace);
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let wait_result = tokio::time::timeout(timeout, async {
        let out_fut = read_capped_stream(stdout, MAX_PROBE_OUTPUT_BYTES);
        let err_fut = read_capped_stream(stderr, MAX_PROBE_OUTPUT_BYTES);
        let (status_res, out_text, err_text) = tokio::join!(child.wait(), out_fut, err_fut);
        status_res.map(|status| (status, out_text, err_text))
    })
    .await;

    match wait_result {
        Ok(Ok((status, out_text, err_text))) => {
            reap_child_process_group(child_pgid, reap_grace).await;
            pgid_guard.disarm();
            CommandRun {
                code: status.code(),
                stdout: out_text,
                stderr: err_text,
                timed_out: false,
                spawn_error: None,
            }
        }
        Ok(Err(err)) => {
            reap_child_process_group(child_pgid, reap_grace).await;
            pgid_guard.disarm();
            CommandRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: false,
                spawn_error: Some(err.to_string()),
            }
        }
        Err(_) => {
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            CommandRun {
                code: None,
                stdout: String::new(),
                stderr: String::new(),
                timed_out: true,
                spawn_error: None,
            }
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn apply_agy_usage_object(meta: &Value, snapshot: &mut CliUsageSnapshot) {
    let prompt_tokens = json_i64(meta, &["promptTokenCount", "prompt_token_count"]);
    let raw_input_opt = prompt_tokens.or_else(|| json_i64(meta, &["input_tokens", "inputTokens"]));
    let cached_opt = json_i64(
        meta,
        &[
            "cachedContentTokenCount",
            "cached_content_token_count",
            "cache_read_input_tokens",
            "cacheReadInputTokens",
            "cache_read_tokens",
            "cached_input_tokens",
            "cacheReadTokens",
        ],
    );
    let output_opt = json_i64(
        meta,
        &[
            "candidatesTokenCount",
            "candidates_token_count",
            "output_tokens",
            "outputTokens",
        ],
    );
    let thoughts_opt = json_i64(
        meta,
        &[
            "thoughtsTokenCount",
            "thoughts_token_count",
            "reasoning_tokens",
            "thinking_tokens",
            "thinkingTokens",
            "reasoningTokens",
        ],
    );
    let cache_write_opt = json_i64(
        meta,
        &[
            "cache_creation_input_tokens",
            "cache_write_tokens",
            "cacheWriteTokens",
        ],
    );
    if raw_input_opt.is_some()
        || cached_opt.is_some()
        || output_opt.is_some()
        || thoughts_opt.is_some()
        || cache_write_opt.is_some()
    {
        snapshot.usage_observed = true;
    }
    let raw_input = raw_input_opt.unwrap_or(0);
    let cached = cached_opt.unwrap_or(0);
    let output = output_opt.unwrap_or(0);
    let thoughts = thoughts_opt.unwrap_or(0);
    let cache_write = cache_write_opt.unwrap_or(0);
    snapshot.input_tokens = if prompt_tokens.is_some() {
        raw_input.saturating_sub(cached)
    } else {
        raw_input
    };
    snapshot.output_tokens = output;
    snapshot.cache_read_tokens = cached;
    snapshot.cache_write_tokens = cache_write;
    snapshot.reasoning_tokens = thoughts;
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn ingest_agy_json_value(val: &Value, snapshot: &mut CliUsageSnapshot) {
    if let Some(m) = non_empty_trimmed(val.get("model"))
        .or_else(|| non_empty_trimmed(val.get("modelVersion")))
        .or_else(|| non_empty_trimmed(val.pointer("/response/modelVersion")))
        .or_else(|| non_empty_trimmed(val.pointer("/result/model")))
        .or_else(|| non_empty_trimmed(val.pointer("/step_update/model")))
        .or_else(|| non_empty_trimmed(val.pointer("/stepUpdate/model")))
    {
        snapshot.model = Some(m);
    }
    if let Some(cost) = json_f64(val, &["total_cost_usd", "cost_usd", "costUsd"])
        .or_else(|| {
            val.get("result")
                .and_then(|r| json_f64(r, &["total_cost_usd", "cost_usd", "costUsd"]))
        })
        .filter(|c| *c >= 0.0)
    {
        snapshot.reported_cost_usd = Some(cost);
    }
    let meta = val
        .get("usageMetadata")
        .or_else(|| val.pointer("/response/usageMetadata"))
        .or_else(|| val.pointer("/result/usageMetadata"))
        .or_else(|| val.pointer("/result/usage"))
        .or_else(|| val.pointer("/step_update/usage"))
        .or_else(|| val.pointer("/stepUpdate/usage"))
        .or_else(|| val.get("usage"))
        .filter(|v| v.is_object());
    if let Some(m) = meta {
        let mut candidate = CliUsageSnapshot::default();
        apply_agy_usage_object(m, &mut candidate);
        if candidate.has_tokens() || (candidate.usage_observed && !snapshot.has_tokens()) {
            snapshot.input_tokens = candidate.input_tokens;
            snapshot.output_tokens = candidate.output_tokens;
            snapshot.cache_read_tokens = candidate.cache_read_tokens;
            snapshot.cache_write_tokens = candidate.cache_write_tokens;
            snapshot.reasoning_tokens = candidate.reasoning_tokens;
            snapshot.usage_observed |= candidate.usage_observed;
            return;
        }
    }
    if let Some(models) = val.pointer("/stats/models").and_then(Value::as_object) {
        let mut inp = 0i64;
        let mut outp = 0i64;
        let mut cached = 0i64;
        let mut thoughts = 0i64;
        let mut any_tokens_field = false;
        for (model_name, entry) in models {
            if snapshot.model.is_none() && !model_name.trim().is_empty() {
                snapshot.model = Some(model_name.trim().to_string());
            }
            if let Some(tokens) = entry.get("tokens") {
                let p_opt = json_i64(tokens, &["prompt", "input"]);
                let c_opt = json_i64(tokens, &["cached"]);
                let o_opt = json_i64(tokens, &["candidates", "output"]);
                let t_opt = json_i64(tokens, &["thoughts", "reasoning"]);
                if p_opt.is_some() || c_opt.is_some() || o_opt.is_some() || t_opt.is_some() {
                    any_tokens_field = true;
                }
                let p = p_opt.unwrap_or(0);
                let c = c_opt.unwrap_or(0);
                inp += p.saturating_sub(c);
                cached += c;
                outp += o_opt.unwrap_or(0);
                thoughts += t_opt.unwrap_or(0);
            }
        }
        if inp + outp + cached + thoughts > 0 {
            snapshot.input_tokens = inp;
            snapshot.output_tokens = outp;
            snapshot.cache_read_tokens = cached;
            snapshot.reasoning_tokens = thoughts;
            snapshot.usage_observed = true;
        } else if any_tokens_field {
            snapshot.usage_observed = true;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) struct AgyStreamIngestor;

#[cfg(any(test, feature = "test-support"))]
impl JsonStreamIngestor for AgyStreamIngestor {
    fn observe_file_record(&mut self, files: &mut FileEvidence, val: &Value) {
        files.cli_message(val);
    }

    fn ingest_value(&mut self, val: &Value, snapshot: &mut CliUsageSnapshot) {
        ingest_agy_json_value(val, snapshot);
    }
}

#[cfg(any(test, feature = "test-support"))]
pub fn new_agy_usage_tracker(sink: Option<UsageSnapshotSink>) -> StreamingUsageTracker {
    StreamingUsageTracker::with_ingestor(Box::new(AgyStreamIngestor), sink)
}

#[cfg(any(test, feature = "test-support"))]
pub fn extract_agy_usage_snapshot(stdout: &str) -> Option<CliUsageSnapshot> {
    if stdout.trim().is_empty() {
        return None;
    }
    let mut tracker = new_agy_usage_tracker(None);
    tracker.feed_bytes(stdout.as_bytes());
    tracker.finish()
}

#[cfg(any(test, feature = "test-support"))]
pub fn parse_agy_captured_output(
    stdout: &str,
    truncated: bool,
    streamed_files: Option<bool>,
) -> ParsedCliOutput {
    parse_captured_json_output(stdout, truncated, streamed_files)
}

/// Parses `agy models` stdout tab-separated lines into picker model JSON objects.
pub fn parse_agy_models_output(stdout: &str) -> Result<Vec<Value>, String> {
    let batch =
        parse_agy_models_output_with_omissions(stdout).map_err(|err| err.message().to_owned())?;
    if batch.models.is_empty() {
        return Err("agy models returned zero usable models".to_string());
    }
    Ok(batch.models)
}

fn is_agy_banner_line(trimmed: &str) -> bool {
    let lower = trimmed.to_ascii_lowercase();
    lower.ends_with("...")
        || lower.starts_with("fetching ")
        || lower.starts_with("available ")
        || lower == "models:"
        || lower.ends_with(':')
        || trimmed.chars().all(|c| c == '-' || c == '=')
}

pub fn parse_agy_models_output_with_omissions(
    stdout: &str,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let bounded_lines: Vec<&str> = stdout
        .lines()
        .take(MAX_DISCOVERY_LINES)
        .map(|raw| raw.trim_end_matches(['\r', '\n']))
        .filter(|line| !line.trim().is_empty())
        .collect();
    let has_tab_line = bounded_lines.iter().any(|line| line.contains('\t'));
    if !has_tab_line {
        let joined = bounded_lines.join("\n");
        return Err(DiscoveryFailure::classify(if joined.is_empty() {
            "agy models returned zero usable models"
        } else {
            &joined
        }));
    }
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut omitted = OmittedModelCollector::default();
    let mut processed = 0usize;
    for line in bounded_lines {
        let Some((raw_id, raw_label)) = line.split_once('\t') else {
            let trimmed = line.trim();
            if !is_agy_banner_line(trimmed) && !trimmed.chars().any(char::is_whitespace) {
                omitted.record(OmittedModelReason::InvalidEntry, None);
            }
            continue;
        };
        if processed >= MAX_DISCOVERY_ITEMS {
            omitted.record(OmittedModelReason::PolicyBlocked, None);
            continue;
        }
        processed += 1;
        let Some(id) = validate_discovered_model_id(Some(raw_id), &mut seen, &mut omitted) else {
            continue;
        };
        let label = {
            let candidate = raw_label.trim();
            if candidate.is_empty() {
                id.as_str()
            } else {
                candidate
            }
        };
        let is_default = out.is_empty();
        out.push(json!({
            "id": id,
            "label": label,
            "efforts": [],
            "defaultEffort": Value::Null,
            "serviceTiers": [],
            "isDefault": is_default,
            "reasoningEffort": false,
        }));
    }
    Ok(DiscoveryBatch {
        models: out,
        omitted,
    })
}

async fn discover_agy_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&BTreeMap<String, String>>,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let options = AgyModelDiscoveryOptions::production();
    discover_agy_models_with_options(bin_path, child_env, extra_env, &options).await
}

#[cfg(any(test, feature = "test-support"))]
pub async fn discover_agy_models_for_isolated_path(
    bin_path: &Path,
    path: &str,
    home: std::path::PathBuf,
    extra_env: Option<&BTreeMap<String, String>>,
    options: &AgyModelDiscoveryOptions,
) -> Result<Vec<Value>, String> {
    let child_env = ChildDiscoveryEnv {
        path: path.to_string(),
        home,
        user: None,
        extra: BTreeMap::new(),
        remove: Vec::new(),
        subscription_only: false,
        #[cfg(any(test, feature = "test-support"))]
        clear_env: false,
    };
    let batch = discover_agy_models_with_options(bin_path, &child_env, extra_env, options)
        .await
        .map_err(|err| err.message().to_owned())?;
    if batch.models.is_empty() {
        return Err("agy models returned zero usable models".to_string());
    }
    Ok(batch.models)
}

pub async fn discover_agy_models_with_options(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&BTreeMap<String, String>>,
    options: &AgyModelDiscoveryOptions,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let deadline = Instant::now() + options.timeout;
    if options.is_acp_active() {
        let acp_budget = (options.timeout * 2) / 3;
        let acp_timeout = if acp_budget.is_zero() {
            options.timeout
        } else {
            acp_budget
        };
        let acp =
            discover_agy_models_via_promptless_acp(bin_path, child_env, extra_env, acp_timeout)
                .await;
        if acp.as_ref().is_ok_and(|batch| !batch.models.is_empty()) {
            return acp;
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let cli = discover_agy_models_cli(bin_path, child_env, extra_env, remaining).await;
        return crate::model_discovery::resolve_discovery_fallback(acp, cli);
    }
    discover_agy_models_cli(bin_path, child_env, extra_env, options.timeout).await
}

static AGY_DISCOVERY_SCRATCH_SEQ: AtomicU64 = AtomicU64::new(1);

struct ScratchDiscoveryDir {
    path: PathBuf,
    owned: bool,
}

impl ScratchDiscoveryDir {
    pub fn create() -> Self {
        let seq = AGY_DISCOVERY_SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let candidate = std::env::temp_dir().join(format!(
            "af-agy-disc-cwd-{}-{seq}-{nanos}",
            std::process::id()
        ));
        if std::fs::create_dir_all(&candidate).is_ok() {
            Self {
                path: candidate,
                owned: true,
            }
        } else {
            Self {
                path: std::env::temp_dir(),
                owned: false,
            }
        }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for ScratchDiscoveryDir {
    fn drop(&mut self) {
        if self.owned {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

#[derive(Debug)]
enum AcpRoundtripError {
    RpcError(String),
    Fatal(String),
}

impl AcpRoundtripError {
    fn into_message(self) -> String {
        match self {
            Self::RpcError(msg) | Self::Fatal(msg) => msg,
        }
    }
}

fn apply_agy_discovery_env(
    cmd: &mut Command,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&BTreeMap<String, String>>,
) {
    apply_child_discovery_env(cmd, child_env);
    let inherited_keys: Vec<String> = std::env::vars_os()
        .filter_map(|(key, _)| key.into_string().ok())
        .chain(child_env.extra.keys().cloned())
        .collect();
    for key in agy_discovery_env_removals(inherited_keys.iter().map(String::as_str), extra_env) {
        cmd.env_remove(&key);
    }
    if let Some((key, value)) = AgyAdapter::DESCRIPTOR.cli_update.disable_auto_update_env {
        cmd.env(key, value);
    }
    if let Some(env_map) = extra_env {
        for (k, v) in env_map {
            cmd.env(k, v);
        }
    }
    crate::publish_credential::strip_publish_credential_env(cmd);
}

async fn discover_agy_models_cli(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&BTreeMap<String, String>>,
    timeout: Duration,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let mut cmd = crate::git_env::command_tokio_without_git_env(bin_path);
    cmd.args(AGY_MODELS_SUBCOMMAND_ARGS);
    apply_agy_discovery_env(&mut cmd, child_env, extra_env);
    crate::agy_account::bind_isolated_home(&mut cmd).map_err(DiscoveryFailure::classify)?;

    let output = run_discovery_cli(&mut cmd, timeout).await?;
    parse_agy_models_output_with_omissions(&output)
}

async fn write_acp_json_line(stdin: &mut ChildStdin, payload: &Value) -> Result<(), String> {
    let mut encoded = serde_json::to_string(payload).map_err(|err| {
        sanitize_discovery_error(&format!("Failed serializing ACP discovery request: {err}"))
    })?;
    encoded.push('\n');
    stdin.write_all(encoded.as_bytes()).await.map_err(|err| {
        sanitize_discovery_error(&format!("Failed writing ACP discovery request: {err}"))
    })?;
    stdin.flush().await.map_err(|err| {
        sanitize_discovery_error(&format!("Failed flushing ACP discovery request: {err}"))
    })
}

async fn read_bounded_acp_discovery_line<R: AsyncRead + Unpin>(
    reader: &mut BufReader<R>,
    partial: &mut Vec<u8>,
    max_bytes: usize,
) -> Result<Option<String>, AcpRoundtripError> {
    loop {
        let available = reader.fill_buf().await.map_err(|err| {
            AcpRoundtripError::Fatal(sanitize_discovery_error(&format!(
                "Failed reading ACP discovery output: {err}"
            )))
        })?;
        if available.is_empty() {
            if partial.is_empty() {
                return Ok(None);
            }
            let mut line = std::mem::take(partial);
            while line
                .last()
                .is_some_and(|byte| *byte == b'\n' || *byte == b'\r')
            {
                line.pop();
            }
            return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let payload_len = partial.len() + newline.unwrap_or(available.len());
        let take = newline.map_or(available.len(), |index| index + 1);
        if payload_len > max_bytes {
            reader.consume(take);
            partial.clear();
            return Err(AcpRoundtripError::Fatal(format!(
                "agy ACP discovery output exceeded {max_bytes} byte line limit"
            )));
        }
        partial.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            let mut line = std::mem::take(partial);
            while line
                .last()
                .is_some_and(|byte| *byte == b'\n' || *byte == b'\r')
            {
                line.pop();
            }
            return Ok(Some(String::from_utf8_lossy(&line).into_owned()));
        }
    }
}

async fn acp_discovery_roundtrip<R: AsyncRead + Unpin>(
    stdin: &mut ChildStdin,
    reader: &mut BufReader<R>,
    partial: &mut Vec<u8>,
    request_id: u64,
    payload: &Value,
    expected_session_id: Option<&str>,
) -> Result<(Value, Vec<(Option<String>, Value)>), AcpRoundtripError> {
    write_acp_json_line(stdin, payload)
        .await
        .map_err(AcpRoundtripError::Fatal)?;
    let mut update_setups: Vec<(Option<String>, Value)> = Vec::new();

    for _ in 0..MAX_ACP_DISCOVERY_LINES {
        let Some(line) =
            read_bounded_acp_discovery_line(reader, partial, MAX_ACP_LINE_BYTES).await?
        else {
            return Err(AcpRoundtripError::Fatal(
                "Unexpected EOF during agy ACP discovery".to_string(),
            ));
        };
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if let Some(method) = msg.get("method").and_then(Value::as_str) {
            if let Some(incoming_id) = msg.get("id").filter(|id| !id.is_null()) {
                if method == "authenticate" {
                    return Err(AcpRoundtripError::Fatal(
                        "agy ACP discovery refused authentication request".to_string(),
                    ));
                }
                let refusal = json!({
                    "jsonrpc": "2.0",
                    "id": incoming_id,
                    "error": {
                        "code": JSONRPC_METHOD_NOT_FOUND,
                        "message": "Method not found",
                    },
                });
                write_acp_json_line(stdin, &refusal)
                    .await
                    .map_err(AcpRoundtripError::Fatal)?;
                continue;
            }
            if method == "session/update" {
                let notif_sid = msg.pointer("/params/sessionId").and_then(Value::as_str);
                if let Some(expected_sid) = expected_session_id
                    && notif_sid != Some(expected_sid)
                {
                    continue;
                }
                if let Some(update) = msg.pointer("/params/update")
                    && (update.get("configOptions").is_some()
                        || update
                            .get("id")
                            .or_else(|| update.get("configId"))
                            .is_some())
                {
                    update_setups.push((notif_sid.map(ToString::to_string), update.clone()));
                }
            }
            continue;
        }
        if msg.get("id").and_then(Value::as_u64) == Some(request_id) {
            if let Some(err) = msg.get("error") {
                let err_msg = err
                    .get("message")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("agy ACP discovery RPC failed");
                return Err(AcpRoundtripError::RpcError(err_msg.to_string()));
            }
            let result = msg.get("result").cloned().unwrap_or(Value::Null);
            return Ok((result, update_setups));
        }
    }
    Err(AcpRoundtripError::Fatal(
        "Exceeded maximum ACP discovery response lines".to_string(),
    ))
}

pub async fn discover_agy_models_via_promptless_acp(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&BTreeMap<String, String>>,
    timeout: Duration,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let scratch_dir = ScratchDiscoveryDir::create();
    let mut cmd = crate::git_env::command_tokio_without_git_env(bin_path);
    cmd.args(AGY_MODEL_DISCOVERY_ACP_ARGS)
        .current_dir(scratch_dir.path());
    apply_agy_discovery_env(&mut cmd, child_env, extra_env);
    if let Some(profile) =
        crate::agy_account::bind_isolated_home(&mut cmd).map_err(DiscoveryFailure::classify)?
    {
        cmd.args(
            crate::agy_account::isolated_acp_args(&profile).ok_or_else(|| {
                DiscoveryFailure::classify("격리 계정의 실행 경로를 확인할 수 없습니다")
            })?,
        );
    }

    let cwd_str = scratch_dir.path().display().to_string();
    run_discovery_rpc(&mut cmd, timeout, async |mut stdin, reader| {
        let mut partial = Vec::new();
        let init_req = build_acp_initialize_request(1);
        let (init_resp, _) =
            acp_discovery_roundtrip(&mut stdin, reader, &mut partial, 1, &init_req, None)
                .await
                .map_err(AcpRoundtripError::into_message)?;
        verify_acp_discovery_protocol_version(&init_resp)?;

        let new_req = build_acp_session_new_request(2, &cwd_str);
        let (opened, raw_open_updates) =
            acp_discovery_roundtrip(&mut stdin, reader, &mut partial, 2, &new_req, None)
                .await
                .map_err(AcpRoundtripError::into_message)?;
        let session_id = opened
            .get("sessionId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or_else(|| "agy ACP session/new omitted sessionId".to_string())?
            .to_string();
        let open_updates: Vec<Value> = raw_open_updates
            .into_iter()
            .filter_map(|(sid, update)| {
                (sid.as_deref() == Some(session_id.as_str())).then_some(update)
            })
            .collect();

        let (base_models, omitted) = {
            let (direct, direct_omitted) = extract_acp_base_models_with_omissions(&opened);
            if !direct.is_empty() || direct_omitted.total_omitted() > 0 {
                (direct, direct_omitted)
            } else {
                open_updates
                    .iter()
                    .rev()
                    .map(extract_acp_base_models_with_omissions)
                    .find(|(models, om)| !models.is_empty() || om.total_omitted() > 0)
                    .unwrap_or_default()
            }
        };
        if base_models.is_empty() {
            if omitted.total_omitted() > 0 {
                return Ok(DiscoveryBatch {
                    models: Vec::new(),
                    omitted,
                });
            }
            return Err("agy ACP configOptions returned zero base models".to_string());
        }
        let current_model =
            extract_acp_config_current_value(&opened, MODEL_CONFIG_ID).or_else(|| {
                open_updates
                    .iter()
                    .rev()
                    .find_map(|u| extract_acp_config_current_value(u, MODEL_CONFIG_ID))
            });
        let initial_thoughts = {
            let direct = extract_acp_thought_levels(&opened);
            if !direct.efforts.is_empty() {
                direct
            } else {
                open_updates
                    .iter()
                    .rev()
                    .map(extract_acp_thought_levels)
                    .find(|spec| !spec.efforts.is_empty())
                    .unwrap_or_default()
            }
        };
        let default_idx = current_model
            .as_deref()
            .and_then(|cur| base_models.iter().position(|m| m.id == cur))
            .unwrap_or(0);

        let mut next_id = 3u64;
        let mut omitted = omitted;
        let mut models = Vec::with_capacity(base_models.len().min(MAX_DISCOVERY_VALID_MODELS));
        for (idx, base) in base_models.iter().enumerate() {
            if idx >= MAX_DISCOVERY_VALID_MODELS {
                omitted.record(OmittedModelReason::PolicyBlocked, None);
                continue;
            }
            let thought_levels = if current_model.as_deref() == Some(base.id.as_str()) {
                initial_thoughts.clone()
            } else {
                let req_id = next_id;
                next_id += 1;
                let set_req = build_acp_set_model_request(req_id, &session_id, &base.id);
                match acp_discovery_roundtrip(
                    &mut stdin,
                    reader,
                    &mut partial,
                    req_id,
                    &set_req,
                    Some(&session_id),
                )
                .await
                {
                    Ok((resp, raw_updates)) => {
                        let update_setups: Vec<Value> =
                            raw_updates.into_iter().map(|(_, u)| u).collect();
                        let observed = extract_acp_config_current_value(&resp, MODEL_CONFIG_ID)
                            .or_else(|| {
                                update_setups.iter().rev().find_map(|u| {
                                    extract_acp_config_current_value(u, MODEL_CONFIG_ID)
                                })
                            });
                        if observed.as_deref() != Some(base.id.as_str()) {
                            AgyThoughtLevelSpec::default()
                        } else {
                            let direct = extract_acp_thought_levels(&resp);
                            if !direct.efforts.is_empty() {
                                direct
                            } else {
                                update_setups
                                    .iter()
                                    .rev()
                                    .map(extract_acp_thought_levels)
                                    .find(|spec| !spec.efforts.is_empty())
                                    .unwrap_or_default()
                            }
                        }
                    }
                    Err(AcpRoundtripError::RpcError(_)) => AgyThoughtLevelSpec::default(),
                    Err(AcpRoundtripError::Fatal(msg)) => return Err(msg),
                }
            };
            models.push(build_acp_discovered_model_value(
                base,
                &thought_levels,
                idx == default_idx,
            ));
        }
        Ok(DiscoveryBatch { models, omitted })
    })
    .await
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use tokio::io::BufReader;

    use super::{
        ChildDiscoveryEnv, discover_agy_models_via_promptless_acp,
        discover_agy_models_with_options, read_bounded_acp_discovery_line,
    };
    use crate::agy_acp::MAX_ACP_ERROR_CHARS;
    use crate::providers::agy_model_discovery::{
        AgyModelDiscoveryOptions, agy_discovery_env_removals, sanitize_discovery_error,
    };
    use crate::publish_credential::PUBLISH_GIT_PASSWORD_ENV;

    #[test]
    fn agy_discovery_env_removals_strips_parent_session_and_antigravity_vars() {
        let parent = [
            "PATH",
            "HOME",
            "CLAUDECODE",
            "CODEX_THREAD_ID",
            "AF_HOST_SESSION",
            "ANTIGRAVITY_CONVERSATION_ID",
            "ANTIGRAVITY_CSRF_TOKEN",
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
            "AGY_HOME",
        ];
        let mut extra = BTreeMap::new();
        extra.insert("AGY_HOME".to_string(), "/tmp/custom-agy".to_string());
        extra.insert("ANTIGRAVITY_EXPLICIT_ALLOW".to_string(), "1".to_string());

        let removals = agy_discovery_env_removals(parent, Some(&extra));
        for expected in [
            "CLAUDECODE",
            "CODEX_THREAD_ID",
            "AF_HOST_SESSION",
            "ANTIGRAVITY_CONVERSATION_ID",
            "ANTIGRAVITY_CSRF_TOKEN",
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE",
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
        ] {
            assert!(
                removals.iter().any(|k| k == expected),
                "expected {expected} to be stripped; removals={removals:?}"
            );
        }
        for kept in ["PATH", "HOME", "AGY_HOME", "ANTIGRAVITY_EXPLICIT_ALLOW"] {
            assert!(
                !removals.iter().any(|k| k == kept),
                "expected {kept} NOT to be stripped; removals={removals:?}"
            );
        }
    }

    #[tokio::test]
    async fn agy_discovery_subprocess_actively_strips_injected_parent_session_env_vars() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-agy-disc-env-strip-{}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&home_dir).expect("home dir");
        let env_log = root.join("env.log");
        let fake_agy = bin_dir.join("agy");
        fs::write(
            &fake_agy,
            format!(
                "#!/bin/sh\n\
printf 'CLAUDECODE=%s\\nCODEX_THREAD_ID=%s\\nAF_HOST_SESSION=%s\\nANTIGRAVITY_CONVERSATION_ID=%s\\nAGY_CLI_FORCE_FILE_TOKEN_STORAGE=%s\\nGEMINI_API_KEY=%s\\nGOOGLE_APPLICATION_CREDENTIALS=%s\\nGOOGLE_API_KEY=%s\\nGOOGLE_CLOUD_PROJECT=%s\\nGOOGLE_CLOUD_LOCATION=%s\\nAF_PUBLISH_GIT_PASSWORD=%s\\nAUTO_UPDATE=%s\\n' \
\"$CLAUDECODE\" \"$CODEX_THREAD_ID\" \"$AF_HOST_SESSION\" \"$ANTIGRAVITY_CONVERSATION_ID\" \"$AGY_CLI_FORCE_FILE_TOKEN_STORAGE\" \"$GEMINI_API_KEY\" \"$GOOGLE_APPLICATION_CREDENTIALS\" \"$GOOGLE_API_KEY\" \"$GOOGLE_CLOUD_PROJECT\" \"$GOOGLE_CLOUD_LOCATION\" \"$AF_PUBLISH_GIT_PASSWORD\" \"$AGY_CLI_DISABLE_AUTO_UPDATE\" > '{}'\n\
while IFS= read -r line; do\n\
  case \"$line\" in\n\
    *'\"method\":\"initialize\"'*)\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}'\n\
      ;;\n\
    *'\"method\":\"session/new\"'*)\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"env-1\",\"configOptions\":[{{\"id\":\"model\",\"currentValue\":\"gemini-4-neon\",\"options\":[{{\"value\":\"gemini-4-neon\",\"name\":\"Gemini 4 Neon\"}}]}},{{\"id\":\"thought_level\",\"currentValue\":\"high\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"high\"}}]}}]}}}}'\n\
      ;;\n\
  esac\n\
done\n",
                env_log.display()
            ),
        )
        .expect("write fake agy");
        fs::set_permissions(&fake_agy, fs::Permissions::from_mode(0o755)).expect("chmod");

        let mut polluted = BTreeMap::new();
        polluted.insert("CLAUDECODE".to_string(), "leaked-claude".to_string());
        polluted.insert("CODEX_THREAD_ID".to_string(), "leaked-codex".to_string());
        polluted.insert("AF_HOST_SESSION".to_string(), "leaked-host".to_string());
        polluted.insert(
            "ANTIGRAVITY_CONVERSATION_ID".to_string(),
            "leaked-conv".to_string(),
        );
        polluted.insert(
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE".to_string(),
            "1".to_string(),
        );
        polluted.insert(
            "GEMINI_API_KEY".to_string(),
            "leaked-gemini-key".to_string(),
        );
        polluted.insert(
            "GOOGLE_APPLICATION_CREDENTIALS".to_string(),
            "/tmp/leaked-sa.json".to_string(),
        );
        polluted.insert(
            "GOOGLE_API_KEY".to_string(),
            "leaked-google-key".to_string(),
        );
        polluted.insert(
            "GOOGLE_CLOUD_PROJECT".to_string(),
            "leaked-project".to_string(),
        );
        polluted.insert(
            "GOOGLE_CLOUD_LOCATION".to_string(),
            "us-central1".to_string(),
        );

        let mut extra_with_publish = BTreeMap::new();
        extra_with_publish.insert(
            PUBLISH_GIT_PASSWORD_ENV.to_string(),
            "leaked-publish-pass".to_string(),
        );

        let child_env = ChildDiscoveryEnv {
            path: format!("{}:/bin:/usr/bin", bin_dir.display()),
            home: home_dir,
            user: None,
            extra: polluted,
            remove: Vec::new(),
            subscription_only: false,
            clear_env: false,
        };
        let opts = AgyModelDiscoveryOptions::for_test(true, Duration::from_secs(5));
        let models = discover_agy_models_with_options(
            &fake_agy,
            &child_env,
            Some(&extra_with_publish),
            &opts,
        )
        .await
        .expect("acp discovery with polluted parent env")
        .models;
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["id"], "gemini-4-neon");
        assert_eq!(models[0]["reasoningEffort"], true);

        let recorded = fs::read_to_string(&env_log).expect("env log");
        for expected in [
            "CLAUDECODE=\n",
            "CODEX_THREAD_ID=\n",
            "AF_HOST_SESSION=\n",
            "ANTIGRAVITY_CONVERSATION_ID=\n",
            "AGY_CLI_FORCE_FILE_TOKEN_STORAGE=\n",
            "GEMINI_API_KEY=\n",
            "GOOGLE_APPLICATION_CREDENTIALS=\n",
            "GOOGLE_API_KEY=\n",
            "GOOGLE_CLOUD_PROJECT=\n",
            "GOOGLE_CLOUD_LOCATION=\n",
            "AF_PUBLISH_GIT_PASSWORD=\n",
            "AUTO_UPDATE=true\n",
        ] {
            assert!(
                recorded.contains(expected),
                "missing expected '{expected}' in recorded={recorded}"
            );
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn read_bounded_acp_discovery_line_rejects_oversized_line() {
        let mut reader =
            BufReader::new(std::io::Cursor::new(b"short\n0123456789abcdef\n".to_vec()));
        let mut partial = Vec::new();
        let first = read_bounded_acp_discovery_line(&mut reader, &mut partial, 8)
            .await
            .expect("first line fits");
        assert_eq!(first.as_deref(), Some("short"));

        let err = read_bounded_acp_discovery_line(&mut reader, &mut partial, 8)
            .await
            .expect_err("oversized line must fail closed");
        assert!(err.into_message().contains("byte line limit"));
    }

    #[tokio::test]
    async fn acp_discovery_redacts_secrets_in_rpc_error_and_truncates() {
        let fake_secret = "sk-ant-api03-secretTokenValue0123456789abcdefghijklmnopqrstuvwxyz";
        let sanitized = sanitize_discovery_error(&format!(
            "Authorization: Bearer {fake_secret} {}",
            "x".repeat(MAX_ACP_ERROR_CHARS + 500)
        ));
        assert!(!sanitized.contains(fake_secret), "sanitized={sanitized}");
        assert!(sanitized.chars().count() <= MAX_ACP_ERROR_CHARS);

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-agy-disc-rpc-redact-{}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&home_dir).expect("home dir");
        let fake_agy = bin_dir.join("agy");
        fs::write(
            &fake_agy,
            format!(
                "#!/bin/sh\n\
while IFS= read -r line; do\n\
  case \"$line\" in\n\
    *'\"method\":\"initialize\"'*)\n\
      echo '{{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{{\"code\":-32000,\"message\":\"auth failed Authorization: Bearer {fake_secret}\"}}}}'\n\
      ;;\n\
  esac\n\
done\n"
            ),
        )
        .expect("write fake agy");
        fs::set_permissions(&fake_agy, fs::Permissions::from_mode(0o755)).expect("chmod");

        let child_env = ChildDiscoveryEnv {
            path: format!("{}:/bin:/usr/bin", bin_dir.display()),
            home: home_dir,
            user: None,
            extra: BTreeMap::new(),
            remove: Vec::new(),
            subscription_only: false,
            clear_env: false,
        };
        let err = discover_agy_models_via_promptless_acp(
            &fake_agy,
            &child_env,
            None,
            Duration::from_secs(5),
        )
        .await
        .expect_err("rpc error must return Err")
        .message();
        assert!(
            !err.contains(fake_secret),
            "ACP JSON-RPC error leaked secret: {err}"
        );
        assert_eq!(err, "Authentication required");
        assert!(err.chars().count() <= MAX_ACP_ERROR_CHARS);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn agy_orchestration_protects_exact_candidate_ids_without_substring_guessing() {
        use super::{
            AGY_CANDIDATE_ORCHESTRATOR_MODEL_IDS, AgyAdapter, ModelOrchestrationMode,
            ModelOrchestrationQuery, OrchestrationCapability, OrchestrationEvidenceKind,
            OrchestrationTransport, ProviderAdapter,
        };
        use crate::providers::ObservedNativeOrchestrationSignal;

        for id in AGY_CANDIDATE_ORCHESTRATOR_MODEL_IDS {
            let cap = AgyAdapter.resolve_model_orchestration(&ModelOrchestrationQuery {
                model_id: Some(id),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: true,
                transport: OrchestrationTransport::AcpStdio,
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            });
            assert_eq!(cap.mode, ModelOrchestrationMode::Unknown, "{id}");
            assert_eq!(cap.evidence, OrchestrationEvidenceKind::Candidate, "{id}");
            assert!(!cap.allows_native_exclusive(), "{id}");
            assert!(!cap.allows_host_exclusive(), "{id}");

            let conflict_cap = AgyAdapter.resolve_model_orchestration(&ModelOrchestrationQuery {
                model_id: Some(id),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: true,
                transport: OrchestrationTransport::AcpStdio,
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::SingleAgentObserved,
            });
            assert_eq!(
                conflict_cap,
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED,
                "{id}"
            );

            let native_unverified =
                AgyAdapter.resolve_model_orchestration(&ModelOrchestrationQuery {
                    model_id: Some(id),
                    resolved_model_id: None,
                    cli_version: None,
                    fingerprint_matched: true,
                    transport: OrchestrationTransport::AcpStdio,
                    probe_ok: true,
                    observed_signal: ObservedNativeOrchestrationSignal::NativeSwarmObserved,
                });
            assert_eq!(
                native_unverified,
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED,
                "{id}"
            );
        }

        for non_candidate in [
            "gemini-pro-orchestrator-carbon",
            "gemini-pro-orchestrator-neon-high",
            "gemini-4-neon",
            "default",
            "",
        ] {
            let cap = AgyAdapter.resolve_model_orchestration(&ModelOrchestrationQuery {
                model_id: Some(non_candidate),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: true,
                transport: OrchestrationTransport::AcpStdio,
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            });
            assert_eq!(
                cap,
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED,
                "{non_candidate}"
            );
        }

        for failing in [
            ModelOrchestrationQuery {
                model_id: Some("gemini-pro-orchestrator-neon"),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: false,
                transport: OrchestrationTransport::AcpStdio,
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            },
            ModelOrchestrationQuery {
                model_id: Some("gemini-pro-orchestrator-neon"),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: true,
                transport: OrchestrationTransport::AcpStdio,
                probe_ok: false,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            },
            ModelOrchestrationQuery {
                model_id: Some("gemini-pro-orchestrator-neon"),
                resolved_model_id: None,
                cli_version: None,
                fingerprint_matched: true,
                transport: OrchestrationTransport::StreamJson,
                probe_ok: true,
                observed_signal: ObservedNativeOrchestrationSignal::None,
            },
        ] {
            assert_eq!(
                AgyAdapter.resolve_model_orchestration(&failing),
                OrchestrationCapability::UNKNOWN_FAIL_CLOSED,
                "{failing:?}"
            );
        }
    }

    #[tokio::test]
    async fn agy_route_probe_never_claims_isolated_verified_and_uses_assessment_truth() {
        use std::os::unix::fs::PermissionsExt;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-agy-probe-truth-{nanos}"));
        let data_dir = root.join("data");
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&home_dir).unwrap();
        let fake_agy = bin_dir.join("agy");
        fs::write(&fake_agy, "#!/bin/sh\nexit 1\n").unwrap();
        fs::set_permissions(&fake_agy, fs::Permissions::from_mode(0o755)).unwrap();

        let env = super::SetupProbeEnv::for_isolated_path(
            bin_dir,
            home_dir.clone(),
            Duration::from_secs(2),
        );
        let iso_acc = serde_json::json!({
            "id": "agy-iso-a",
            "providerKind": "agy",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/agy-iso-a",
            "enabled": true,
        });
        let uninit = super::SupportedProvider::Agy
            .probe_subscription_account_for_route(&crate::providers::RouteSubscriptionProbeInput {
                account: &iso_acc,
                data_dir: &data_dir,
                env: &env,
                profile_dir: None,
                previous_snapshot: None,
                quota_status: None,
                refresh_token: false,
            })
            .await
            .expect("agy route probe outcome")
            .snapshot;
        assert_eq!(uninit.auth_state, "needs_login");
        assert_eq!(uninit.verification_state.as_deref(), Some("unsupported"));
        assert_eq!(uninit.isolation_status.as_deref(), Some("unsupported"));
        assert_eq!(uninit.identity_source.as_deref(), Some("none"));
        assert_eq!(uninit.quota_status.as_deref(), Some("manual_only"));
        assert!(
            uninit
                .error_message
                .as_deref()
                .is_some_and(|msg| msg.contains("격리 로그인 명령"))
        );

        let profile = data_dir.join("profiles/agy-iso-a");
        let state = crate::agy_account::isolated_acp_home(&profile)
            .unwrap()
            .join(crate::agy_account::REVIEW_APP_DATA_DIR);
        fs::create_dir_all(&state).unwrap();
        fs::write(state.join("installation_id"), "fixture-id").unwrap();
        let missing_profile = super::SupportedProvider::Agy
            .probe_subscription_account_for_route(&crate::providers::RouteSubscriptionProbeInput {
                account: &iso_acc,
                data_dir: &data_dir,
                env: &env,
                profile_dir: Some(&profile),
                previous_snapshot: None,
                quota_status: None,
                refresh_token: false,
            })
            .await
            .expect("agy route probe outcome")
            .snapshot;
        assert_eq!(missing_profile.auth_state, "needs_login");
        assert_eq!(
            missing_profile.isolation_status.as_deref(),
            Some("unsupported")
        );
        fs::create_dir_all(&profile).unwrap();
        let init = super::SupportedProvider::Agy
            .probe_subscription_account_for_route(&crate::providers::RouteSubscriptionProbeInput {
                account: &iso_acc,
                data_dir: &data_dir,
                env: &env,
                profile_dir: Some(&profile),
                previous_snapshot: None,
                quota_status: None,
                refresh_token: false,
            })
            .await
            .expect("agy route probe outcome")
            .snapshot;
        assert_eq!(init.auth_state, "unknown");
        assert_eq!(init.verification_state.as_deref(), Some("unsupported"));
        assert_eq!(init.isolation_status.as_deref(), Some("unsupported"));
        assert_eq!(init.identity_source.as_deref(), Some("none"));
        assert_eq!(init.quota_status.as_deref(), Some("manual_only"));

        let host_acc = serde_json::json!({
            "id": "default:agy",
            "providerKind": "agy",
            "source": af_protocol::providers::AccountSource::HostLogin.as_str(),
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
            "enabled": true,
        });
        let host_dir = home_dir.join(".gemini/antigravity-cli");
        fs::create_dir_all(&host_dir).unwrap();
        fs::write(host_dir.join("settings.json"), "{}").unwrap();
        let host_snap = super::SupportedProvider::Agy
            .probe_subscription_account_for_route(&crate::providers::RouteSubscriptionProbeInput {
                account: &host_acc,
                data_dir: &data_dir,
                env: &env,
                profile_dir: None,
                previous_snapshot: None,
                quota_status: None,
                refresh_token: false,
            })
            .await
            .expect("agy host probe outcome")
            .snapshot;
        assert_eq!(host_snap.auth_state, "unknown");
        assert_eq!(host_snap.verification_state.as_deref(), Some("unverified"));
        assert_eq!(host_snap.isolation_status.as_deref(), Some("host_shared"));
        assert_eq!(host_snap.identity_source.as_deref(), Some("none"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn agy_login_payload_env_keys_match_env_and_clear_account_state_isolates_accounts() {
        use crate::providers::ProviderAdapter;

        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!("af-agy-login-clear-{nanos}"));
        let data_dir = root.join("data");
        let profile = data_dir.join("profiles/agy-iso-1");
        fs::create_dir_all(&profile).unwrap();

        let payload = super::AgyAdapter
            .build_login_command_payload("agy-iso-1", &data_dir, Some(&profile))
            .expect("isolated agy login payload");
        assert_eq!(
            payload["envKeys"],
            serde_json::json!([
                crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV,
                "AGY_HOME",
                "HOME",
            ])
        );
        let args = payload["argv"].as_array().expect("argv array");
        assert!(args.iter().any(|v| v == "--gemini-dir"));
        assert!(args.iter().any(|v| v == "--app-data-dir"));

        let cache = super::AgyProvenanceUsageCache::default();
        let id_a = "agy-iso-1".to_string();
        let id_b = "agy-iso-2".to_string();
        let profile_b = data_dir.join("profiles/agy-iso-2");
        fs::create_dir_all(&profile_b).unwrap();
        let host_key = crate::agy_account::AGY_HOST_SHARED_CACHE_KEY;
        cache.acp_sessions().record_connected(
            "sess-a",
            crate::agy_account::AgyAcpConnectionBinding {
                account_id: id_a.clone(),
                auth_generation: 0,
                profile_fingerprint: "fp-a".to_string(),
                identity: None,
            },
            Some("resume-a".to_string()),
        );
        cache.acp_sessions().record_connected(
            "sess-b",
            crate::agy_account::AgyAcpConnectionBinding {
                account_id: id_b.clone(),
                auth_generation: 0,
                profile_fingerprint: "fp-b".to_string(),
                identity: None,
            },
            Some("resume-b".to_string()),
        );
        cache.acp_sessions().record_connected(
            "sess-host",
            crate::agy_account::AgyAcpConnectionBinding {
                account_id: host_key.to_string(),
                auth_generation: 0,
                profile_fingerprint: "fp-host".to_string(),
                identity: None,
            },
            Some("resume-host".to_string()),
        );

        super::clear_agy_account_state_in(&cache, &data_dir, &id_a);
        assert_eq!(cache.current_generation(&id_a), 1);
        assert_eq!(cache.current_generation(&id_b), 0);
        assert_eq!(cache.current_generation(host_key), 0);
        assert!(cache.acp_sessions().is_session_invalidated("sess-a", &id_a));
        assert!(!cache.acp_sessions().is_session_invalidated("sess-b", &id_b));
        assert!(
            !cache
                .acp_sessions()
                .is_session_invalidated("sess-host", host_key)
        );

        let colliding_dir = data_dir.join("profiles/default:agy");
        fs::create_dir_all(&colliding_dir).unwrap();
        super::clear_agy_account_state_in(&cache, &data_dir, "default:agy");
        assert_eq!(cache.current_generation("default:agy"), 1);
        assert_eq!(cache.current_generation(host_key), 0);
        fs::remove_dir_all(&colliding_dir).unwrap();

        super::clear_agy_account_state_in(&cache, &data_dir, "default:agy");
        assert_eq!(cache.current_generation("default:agy"), 2);
        assert_eq!(cache.current_generation(host_key), 1);
        assert!(
            cache
                .acp_sessions()
                .is_session_invalidated("sess-host", host_key)
        );

        super::clear_agy_account_state_in(&cache, &data_dir, "legacy:agy");
        assert_eq!(cache.current_generation("legacy:agy"), 1);
        assert_eq!(cache.current_generation(host_key), 2);

        super::clear_agy_account_state_in(&cache, &data_dir, "my-agy-host");
        assert_eq!(cache.current_generation("my-agy-host"), 1);
        assert_eq!(cache.current_generation(host_key), 3);

        super::clear_agy_account_state_in(&cache, &data_dir, "..");
        assert_eq!(cache.current_generation(host_key), 4);

        let nested_profile = data_dir.join("profiles/sub/agy-nested");
        fs::create_dir_all(&nested_profile).unwrap();
        let before_nested = cache.current_generation(host_key);
        super::clear_agy_account_state_in(&cache, &data_dir, "sub/agy-nested");
        assert_eq!(cache.current_generation("sub/agy-nested"), 1);
        assert_eq!(cache.current_generation(host_key), before_nested + 1);

        for normalized_id in [format!("{id_a}/"), format!("{id_a}/.")] {
            let before_norm = cache.current_generation(host_key);
            super::clear_agy_account_state_in(&cache, &data_dir, &normalized_id);
            assert_eq!(cache.current_generation(&normalized_id), 1);
            assert_eq!(cache.current_generation(host_key), before_norm + 1);
        }
        for invalid_dir in [
            root.clone(),
            data_dir.join("profiles/sub/../agy-iso-1"),
            data_dir.join("profiles/./agy-iso-1"),
            std::path::PathBuf::from(format!("{}/", profile.display())),
            std::path::PathBuf::from(format!("{}/.", profile.display())),
        ] {
            assert!(!crate::agy_account::is_agy_dir_initialized(
                &invalid_dir,
                crate::agy_account::AgyDir::IsolatedProfileDir,
            ));
        }

        let file_profile = data_dir.join("profiles/agy-file");
        fs::write(&file_profile, "").unwrap();
        let before_file = cache.current_generation(host_key);
        super::clear_agy_account_state_in(&cache, &data_dir, "agy-file");
        assert_eq!(cache.current_generation("agy-file"), 1);
        assert_eq!(cache.current_generation(host_key), before_file + 1);

        let gated_blocker = data_dir.join(crate::agy_account::REVIEW_HOME_DIR);
        fs::write(&gated_blocker, "").unwrap();
        let before_gated = cache.current_generation(host_key);
        assert!(!crate::agy_account::is_agy_dir_initialized(
            &profile,
            crate::agy_account::AgyDir::IsolatedProfile,
        ));
        super::clear_agy_account_state_in(&cache, &data_dir, &id_a);
        assert_eq!(cache.current_generation(&id_a), 2);
        assert_eq!(cache.current_generation(host_key), before_gated);
        fs::remove_file(&gated_blocker).unwrap();

        let _ = fs::remove_dir_all(&root);
    }
}
