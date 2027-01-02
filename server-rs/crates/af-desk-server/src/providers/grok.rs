use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, Instant};

use af_protocol::pm_delegation::OrchestrationCapability;
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};
use af_redact::redact_sensitive_text;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::account_auth_runtime::{
    AccountFailureClass, AccountIdentitySource, AccountIsolationStatus, AccountVerificationState,
};
use crate::agy_account::resolve_user_home_dir;
use crate::agy_acp::{AcpDialect, AcpTurnPlan};
use crate::cli_turn_types::{CliRateLimitWindow, ToolProfile, TurnPermissionPolicy};
use crate::model_discovery::{
    DISCOVERY_TIMEOUT, DiscoveryBatch, DiscoveryFailure, DiscoveryReader, MAX_DISCOVERY_ITEMS,
    MAX_DISCOVERY_LINES, OmittedModelCollector, OmittedModelReason, apply_child_discovery_env,
    run_discovery_cli, run_discovery_rpc, validate_discovered_model_id,
};
use crate::provider_secrets_store::AccountProbeSnapshot;
use crate::providers::claude_auth::shell_single_quote;
use crate::providers::codex_auth::canonical_paths_match;
use crate::providers::drivers::{
    apply_isolated_env_clear, frame_prompt, is_safe_effort_token, isolated_bin_dir_from_env,
    resolve_account_env_for_spec,
};
use crate::providers::login_dirs::{LoginDenyRun, LoginDirGuard, LoginDirRule, WriteBoundary};
use crate::providers::{
    AccountEnvSpec, AccountIdentityProbeContext, AccountIdentityProbeOutcome, AccountLogoutContext,
    AccountLogoutError, AccountLogoutResult, ApiKeyEnv, BotRouting, Capabilities, CliSyncSpec,
    CliUpdateSpec, ConfigRootSpec, DiscoveryContext, ExternalMcpAttachment, InstallHint,
    InstructionChannel, InstructionPolicy, IsolationScope, LoginVerification, ModelDiscoverer,
    ModelOrchestrationQuery, ModelPolicy, ModelRefreshPolicy, OrchestrationTransport,
    PermissionMapping, ProcessSpec, ProfileDirEnv, ProviderAdapter, ProviderDescriptor,
    ProviderError, QuotaProbe, QuotaRefreshPolicy, ReadOnlySupport, ResolvedPermission,
    RouteAccountLogoutOutcome, RouteAccountLogoutRequest, SetupProbe, SetupSpec, SkillSpec,
    StartupTimeout, StructuredProgressSupport, SubscriptionGuard, SupportedProvider, TurnLauncher,
    TurnOutput, TurnRequest, TurnSpec, TurnTransport, VisualDecisionSupport,
};
use crate::setup_status::{
    CommandRun, SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms, find_executable,
    fix_cmd, format_run_detail, locate_provider_binary, run_cli_command,
};

pub struct GrokAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Grok.registration();
const PERMISSION_MODE: &str = "default";
const SANDBOX_PROFILE: &str = "workspace";
const SANDBOX_PROFILE_INSIDE_WRAPPER: &str = "off";
const DENY_EVERY_TOOL: &[&str] = &["*"];
const DENY_CHANGES: &[&str] = &["Bash", "Edit", "MCPTool", "WebFetch"];
const DENY_READ_ONLY: &[&str] = &["Bash", "Edit", "MCPTool"];
const DENY_SHELL_AND_MCP: &[&str] = &["Bash", "MCPTool"];
const AGENT_COMMAND: &str = "agent";
const WORKFLOWS_ENV: &str = "GROK_WORKFLOWS";
const OTHER_TOOLS_MCP_ENVS: [&str; 2] = ["GROK_CLAUDE_MCPS_ENABLED", "GROK_CURSOR_MCPS_ENABLED"];
const LOGIN_DIR_DENY_TOOLS: [&str; 5] = ["Read", "Glob", "Grep", "Edit", "Write"];
const PROTECTED_PATH_DENY_TOOLS: [&str; 3] = ["Edit", "Write", "Delete"];
const GROK_HOME_ENV: &str = "GROK_HOME";
const GROK_API_KEY_ENV_REMOVALS: &[&str] =
    &["XAI_API_KEY", "GROK_API_KEY", "GROK_CODE_XAI_API_KEY"];
const GROK_LEADER_SOCKET_FILE: &str = "leader.sock";
const GROK_MAX_UNIX_SOCKET_LEN: usize = 100;
const GROK_ACCOUNT_CMD_TIMEOUT: Duration = Duration::from_secs(10);
const GROK_ACP_DISCOVERY_MAX_LINES: usize = 2048;
const GROK_ACP_MODEL_ID_MAX_CHARS: usize = 128;
const GROK_ACP_MODEL_LABEL_MAX_CHARS: usize = 160;
const GROK_ACP_MODEL_DESC_MAX_CHARS: usize = 512;
const GROK_ACP_EFFORTS_PER_MODEL_MAX: usize = 16;
const GROK_ACP_EFFORT_TOKEN_MAX_CHARS: usize = 32;
const GROK_ACP_PROTOCOL_VERSION: u64 = 1;
const GROK_ACP_DISCOVERY_TIMEOUT: Duration = Duration::from_secs(8);

pub const GROK_ACP_MODEL_DISCOVERY_ENABLED: bool = true;

fn grok_acp_discovery_active() -> bool {
    GROK_ACP_MODEL_DISCOVERY_ENABLED && !crate::mcp_schema_compat::is_class_b_disabled()
}

struct GrokTempDirGuard(PathBuf);

impl Drop for GrokTempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
pub const UNSHIP_TRIGGER: &str = "remove when `grok models` natively emits structured per-model reasoningEfforts and defaultEffort";

pub const GROK_INSTALL_METHODS: &[super::CliInstallMethodSpec] = &[super::CliInstallMethodSpec {
    method: super::CliInstallMethod::Native,
    version_source: super::OfficialVersionSource::CliCheckJson {
        argv: &["update", "--check", "--json"],
    },
    channel: "stable",
    self_update_supported: true,
    update_argv: &["update"],
    min_compatible_version: Some("0.1.0"),
    max_compatible_major: None,
}];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokWhoamiStatus {
    pub authenticated: bool,
    pub api_key_auth: bool,
    pub account_id: Option<String>,
    pub email: Option<String>,
    pub org_id: Option<String>,
    pub message: Option<String>,
}

#[cfg(unix)]
fn grok_short_socket_dir(canonical_profile: &Path) -> Result<std::path::PathBuf, String> {
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    let profile_meta = std::fs::symlink_metadata(canonical_profile)
        .map_err(|err| format!("Grok 프로필 디렉터리를 확인할 수 없습니다: {err}"))?;
    let uid = profile_meta.uid();
    let dir = Path::new("/tmp").join(format!("af-gl-{uid}"));
    match std::fs::symlink_metadata(&dir) {
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            let mut builder = std::fs::DirBuilder::new();
            builder.recursive(false).mode(0o700);
            match builder.create(&dir) {
                Ok(()) => {}
                Err(create_err) if create_err.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(create_err) => {
                    return Err(format!(
                        "Grok 리더 소켓 디렉터리를 생성할 수 없습니다: {create_err}"
                    ));
                }
            }
        }
        Err(err) => {
            return Err(format!(
                "Grok 리더 소켓 디렉터리를 확인할 수 없습니다: {err}"
            ));
        }
    }
    let meta = std::fs::symlink_metadata(&dir)
        .map_err(|err| format!("Grok 리더 소켓 디렉터리를 확인할 수 없습니다: {err}"))?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return Err("Grok 리더 소켓 디렉터리가 일반 디렉터리가 아닙니다".to_string());
    }
    if meta.uid() != uid {
        return Err("Grok 리더 소켓 디렉터리 소유자가 일치하지 않습니다".to_string());
    }
    if meta.permissions().mode() & 0o077 != 0 {
        return Err("Grok 리더 소켓 디렉터리 권한이 안전하지 않습니다".to_string());
    }
    Ok(dir)
}

pub(crate) fn grok_leader_socket_arg(profile_dir: &Path) -> Result<String, String> {
    let raw = profile_dir.to_string_lossy();
    if raw.trim().is_empty() || raw.contains('\0') {
        return Err("Grok 격리 프로필 경로가 비어 있거나 잘못되었습니다".to_string());
    }
    let sock = profile_dir.join(GROK_LEADER_SOCKET_FILE);
    let sock_str = sock.to_string_lossy().into_owned();
    if sock_str.len() <= GROK_MAX_UNIX_SOCKET_LEN {
        return Ok(sock_str);
    }
    #[cfg(unix)]
    {
        let canonical =
            std::fs::canonicalize(profile_dir).unwrap_or_else(|_| profile_dir.to_path_buf());
        let dir = grok_short_socket_dir(&canonical)?;
        let hash = grok_sha256_prefixed("leader", &canonical.to_string_lossy());
        let short_sock = dir.join(format!("{}.sock", &hash[..16]));
        let short_str = short_sock.to_string_lossy().into_owned();
        if short_str.len() <= GROK_MAX_UNIX_SOCKET_LEN {
            return Ok(short_str);
        }
        Err("Grok 리더 소켓 경로가 Unix 소켓 길이 한도를 초과합니다".to_string())
    }
    #[cfg(not(unix))]
    {
        Err("Grok 리더 소켓 경로가 길이 한도를 초과합니다".to_string())
    }
}

fn append_leader_socket(args: &mut Vec<String>, profile_dir: Option<&Path>) -> Result<(), String> {
    if let Some(dir) = profile_dir {
        let sock = grok_leader_socket_arg(dir)?;
        args.push("--leader-socket".to_string());
        args.push(sock);
    }
    Ok(())
}

fn is_host_grok_dir(home_dir: &Path, profile_dir: &Path) -> bool {
    let host_grok = home_dir.join(".grok");
    canonical_paths_match(profile_dir, &host_grok)
}

fn grok_sha256_prefixed(prefix: &str, value: &str) -> String {
    let canonical = format!("{prefix}:{}", value.trim().to_ascii_lowercase());
    let mut hasher = Sha256::new();
    hasher.update(canonical.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        hex.push_str(&format!("{byte:02x}"));
    }
    hex
}

fn non_empty_str_field(raw: &Value, keys: &[&str]) -> Option<String> {
    keys.iter().find_map(|key| {
        raw.get(*key)
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToOwned::to_owned)
    })
}

pub fn parse_grok_whoami_json(stdout: &str) -> Option<GrokWhoamiStatus> {
    let raw: Value = serde_json::from_str(stdout.trim()).ok()?;
    let obj = raw.as_object()?;
    let status_str = obj
        .get("status")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase());
    let authenticated = match obj.get("isAuthenticated").and_then(Value::as_bool) {
        Some(flag) => flag,
        None => match status_str.as_deref() {
            Some("authenticated" | "logged_in") => true,
            Some("unauthenticated" | "not_logged_in" | "logged_out") => false,
            _ => return None,
        },
    };
    let auth_method = non_empty_str_field(&raw, &["authMethod", "auth_method"]);
    let api_key_auth = auth_method
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("api_key") || m.eq_ignore_ascii_case("apiKey"));
    let user = raw
        .get("userInfo")
        .filter(|v| v.is_object())
        .unwrap_or(&raw);
    let account_id = non_empty_str_field(
        user,
        &[
            "userId",
            "user_id",
            "accountId",
            "account_id",
            "sub",
            "subject",
        ],
    );
    let email = non_empty_str_field(user, &["email", "accountEmail", "account_email"]);
    let org_id = non_empty_str_field(
        &raw,
        &[
            "orgId",
            "org_id",
            "teamId",
            "team_id",
            "organizationId",
            "organization_id",
        ],
    )
    .or_else(|| non_empty_str_field(user, &["orgId", "organizationId", "teamId"]))
    .map(|v| v.to_ascii_lowercase());
    let message = non_empty_str_field(&raw, &["message", "error"]);
    Some(GrokWhoamiStatus {
        authenticated,
        api_key_auth,
        account_id,
        email,
        org_id,
        message,
    })
}

fn grok_account_cmd_env(
    data_dir: &Path,
    profile_dir: Option<&Path>,
) -> (BTreeMap<String, String>, Vec<String>) {
    let isolated = profile_dir.is_some();
    let profile_str = profile_dir.map(|p| p.display().to_string());
    let extra = resolve_account_env_for_spec(
        GrokAdapter::DESCRIPTOR.account_env,
        data_dir,
        profile_str.as_deref(),
    );
    let remove = GrokAdapter::DESCRIPTOR
        .account_env
        .subscription_removals(isolated);
    (extra, remove)
}

async fn run_grok_account_command(
    bin: &Path,
    args: &[String],
    env: &SetupProbeEnv,
    extra_env: &BTreeMap<String, String>,
    env_remove: &[String],
) -> CommandRun {
    let mut cmd = crate::git_env::command_tokio_without_git_env(bin);
    if isolated_bin_dir_from_env().is_some() {
        apply_isolated_env_clear(&mut cmd);
    }
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .env("PATH", env.effective_search_path())
        .env("HOME", &env.home);
    for key in env_remove {
        cmd.env_remove(key);
    }
    for (key, value) in extra_env {
        cmd.env(key, value);
    }
    let child = match cmd.spawn() {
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
    let timeout = env.command_timeout.min(GROK_ACCOUNT_CMD_TIMEOUT);
    match tokio::time::timeout(timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => CommandRun {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
            timed_out: false,
            spawn_error: None,
        },
        Ok(Err(err)) => CommandRun {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: false,
            spawn_error: Some(err.to_string()),
        },
        Err(_) => CommandRun {
            code: None,
            stdout: String::new(),
            stderr: String::new(),
            timed_out: true,
            spawn_error: None,
        },
    }
}

fn unverified_grok_outcome(
    isolation_status: AccountIsolationStatus,
    failure_class: Option<AccountFailureClass>,
    error_message: String,
    auth_generation: i64,
) -> AccountIdentityProbeOutcome {
    let mut snap = AccountProbeSnapshot::error(error_message.clone());
    snap.isolation_status = Some(isolation_status.as_str().to_string());
    snap.identity_source = Some(AccountIdentitySource::None.as_str().to_string());
    snap.failure_class = failure_class.map(|c| c.as_str().to_string());
    snap.auth_generation = Some(auth_generation);
    AccountIdentityProbeOutcome {
        verification_state: AccountVerificationState::Unverified,
        isolation_status,
        identity_source: AccountIdentitySource::None,
        identity_subject: None,
        identity_org: None,
        failure_class,
        error_message: Some(error_message),
        snapshot: Some(snap),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokPermissionPlan {
    pub denied_tools: &'static [&'static str],
    pub disable_web_search: bool,
    pub no_subagents: bool,
}

pub(crate) fn escape_grok_deny_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for ch in path.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            ')' => out.push_str("\\)"),
            '*' => out.push_str("[*]"),
            '?' => out.push_str("[?]"),
            '[' => out.push_str("[[]"),
            ']' => out.push_str("[]]"),
            '{' => out.push_str("[{]"),
            '}' => out.push_str("[}]"),
            _ => out.push(ch),
        }
    }
    out
}

fn grok_protected_name_deny_rules(dir: &Path) -> Vec<String> {
    let mut roots = vec![dir.to_path_buf()];
    if let Ok(canonical) = std::fs::canonicalize(dir)
        && canonical != dir
    {
        roots.push(canonical);
    }
    let mut rules = Vec::new();
    for root in roots {
        let raw = root.display().to_string();
        let trimmed = raw.trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let escaped = escape_grok_deny_path(trimmed);
        for name in crate::workspace_isolation::BOT_PROTECTED_PATH_NAMES {
            let class_name: String = name
                .chars()
                .map(|c| {
                    if c.is_ascii_alphabetic() {
                        format!("[{}{}]", c.to_ascii_lowercase(), c.to_ascii_uppercase())
                    } else {
                        c.to_string()
                    }
                })
                .collect();
            for tool in PROTECTED_PATH_DENY_TOOLS {
                for spelling in [name, class_name.as_str()] {
                    for pattern in [
                        format!("{tool}({escaped}/{spelling})"),
                        format!("{tool}({escaped}/{spelling}/**)"),
                        format!("{tool}({escaped}/**/{spelling})"),
                        format!("{tool}({escaped}/**/{spelling}/**)"),
                    ] {
                        if !rules.contains(&pattern) {
                            rules.push(pattern);
                        }
                    }
                }
            }
        }
    }
    rules
}

fn write_dirs(run: &LoginDenyRun<'_>) -> Vec<PathBuf> {
    let config_dir = run.env_value(GROK_HOME_ENV).map(PathBuf::from).or_else(|| {
        run.env_value("HOME")
            .map(|home| Path::new(&home).join(".grok"))
    });
    run.workspace_write_dirs(config_dir)
}

pub(crate) fn deny_login_dirs(args: &mut Vec<String>, run: &LoginDenyRun<'_>) -> bool {
    if cfg!(target_os = "macos")
        && let Some(at) = args.iter().position(|arg| arg == "--sandbox")
        && let Some(profile) = args.get_mut(at + 1)
    {
        *profile = SANDBOX_PROFILE_INSIDE_WRAPPER.to_string();
    }
    let insert_at = args
        .iter()
        .rposition(|arg| arg == AGENT_COMMAND)
        .unwrap_or(args.len());
    let mut deny_args = Vec::new();
    for dir in run.dirs.closed() {
        let raw = dir.display().to_string();
        let trimmed = raw.trim_end_matches('/');
        if trimmed.is_empty() {
            continue;
        }
        let escaped = escape_grok_deny_path(trimmed);
        for tool in LOGIN_DIR_DENY_TOOLS {
            deny_args.push("--deny".to_string());
            deny_args.push(format!("{tool}({escaped}/**)"));
            deny_args.push("--deny".to_string());
            deny_args.push(format!("{tool}({escaped})"));
        }
        deny_args.push("--deny".to_string());
        deny_args.push(format!("Bash(*{escaped}*)"));
    }
    if deny_args.is_empty() {
        return false;
    }
    args.splice(insert_at..insert_at, deny_args);
    true
}

impl ProviderAdapter for GrokAdapter {
    const ROOM_MCP_REQUIRES_TOOLS: bool = true;
    const QUESTION_MCP: Option<super::question_mcp::Channel> =
        Some(super::question_mcp::Channel::Acp);
    const TEXT_ONLY_ONE_SHOT_EFFORT: Option<&'static str> = Some("low");
    const RUNTIME_SAFE_ARGS: &'static [super::runtime_settings::AllowedArgRule] = &[
        super::runtime_settings::AllowedArgRule::Bool("--verbose"),
        super::runtime_settings::AllowedArgRule::Bool("--disable-web-search"),
        super::runtime_settings::AllowedArgRule::Bool("--no-subagents"),
    ];
    const ORCHESTRATION_TRANSPORT: OrchestrationTransport = OrchestrationTransport::AcpStdio;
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
    const TODO_TRACKING_CAPABILITY: af_protocol::session_todos::TodoTrackingCapability =
        af_protocol::session_todos::TodoTrackingCapability {
            native_availability: af_protocol::session_todos::TodoNativeAvailability::Available,
            capture_kind: af_protocol::session_todos::TodoCaptureKind::Snapshot,
            can_disable_native: false,
            scoped_mcp: false,
        };
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: REGISTRATION.id,
        aliases: REGISTRATION.aliases,
        binary_name: "grok",
        display_name: REGISTRATION.display_name,
        setup: SetupSpec {
            label: "Grok Build",
            subtitle: "xAI Grok CLI",
            install: InstallHint {
                command: "curl -fsSL https://x.ai/cli/install.sh | bash",
                docs_url: None,
            },
            login_command: "grok login",
            login_args: &["login"],
            local_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostTerminal,
            ),
            remote_login_args: &[],
            remote_login_interaction: Some(
                af_protocol::provider_login::ProviderLoginInteraction::HostTerminal,
            ),
            login_verification: LoginVerification::CliStatusCommand,
            legacy_account_aliases: REGISTRATION.legacy_account_aliases,
            oauth_origins: &[],
            device_verification_origins: &[],
            sdk_required: false,
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::SystemPromptEveryTurn,
            handoff_on_resume: false,
            reports_compaction: super::CompactionReporting::Native,
            session_self_read_root_files: &[],
            bot_self_read_root_files: &[],
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::ManualOnly,
            reasoning_effort: true,
            strict_live_effort_validation: false,
            visual_decision: VisualDecisionSupport::EveryModel,
            boxing_decision: VisualDecisionSupport::Unsupported,
        },
        quota_refresh: QuotaRefreshPolicy::ManualOnly,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        cli_sync: Some(CliSyncSpec {
            user_dir: ".grok",
            file_name: "AGENTS.md",
            project_legacy_file: None,
        }),
        config_root: Some(ConfigRootSpec {
            dir: ".grok",
            blocked_files: &[
                "auth.json",
                "credentials.json",
                "mcp_credentials.json",
                "auth-xai-subscription-token.json",
            ],
            editable_files: &[],
            write_root: ConfigWriteRoot::Home,
        }),
        team: crate::providers::grok_team::TEAM,
        login_store: None,
        login_dir_rule: LoginDirRule::ArgvWithWrapper(deny_login_dirs, write_dirs),
        account_env: AccountEnvSpec {
            catalog_env_prefixes: &["GROK_", "XAI_"],
            profile_dir: ProfileDirEnv::Custom(GROK_HOME_ENV),
            isolated_extra_env: &[],
            subscription_env_removals: GROK_API_KEY_ENV_REMOVALS,
            isolated_only_subscription_removals: &[],
            subscription_guard: SubscriptionGuard::Off,
            api_key: ApiKeyEnv {
                api_key_var: "XAI_API_KEY",
                base_url_var: None,
                clear_vars_without_endpoint: &[],
                always_clear_vars: &[],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::Standard,
            output: TurnOutput::AcpEvents,
        },
        capabilities: Capabilities {
            room_routing: BotRouting::DeskMcpTools,
            bot_routing: BotRouting::ResponseTags,
            auto_fallback: true,
            auto_fallback_priority: Some(4),
            af_coding_delegation: false,
            text_only_one_shot: true,
            display_only_text: None,
            supports_isolated_bot_resume: REGISTRATION.supports_isolated_bot_resume,
            supports_session_continuation: true,
            read_only: ReadOnlySupport::Native,
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: StructuredProgressSupport::Supported,
            live_subagent_stream: StructuredProgressSupport::Supported,
            deliver_now: false,
            live_tool_approval: true,
            auto_edit_tool_approval: true,
            interactive_question: true,
            subagents: true,
            fork_handoff: true,
            images: true,
            plan_mode: true,
            subagent_stop: true,
            history_hide: false,
            hooks: true,
            mcp_transport: super::SkillTransport::Host,
            skills_mcp: false,
            session_work_tools_mcp: false,
            skill_switches: false,
            mcp_sse: super::McpSseSupport::Native,
            forbids_supervised_mutating_mcp: false,
            config_dir_override: true,
            cli_memory: crate::providers::CliMemory::NeverSaves,
        },
        af_worker: super::AfWorkerSpec {
            exec_args: super::WorkerExecArgs::NONE,
            managed_cost_unobserved: false,
            model_flag: Some("--model"),
            effort_arg: super::EffortArgFormat::Flag("--reasoning-effort"),
            non_interactive_exec_args: super::never_non_interactive_exec_args,
        },
        isolation_args: super::IsolationArgs {
            session: &["--no-memory"],
            bot_extra: &[],
            af_worker: &["--no-memory"],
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
        hooks: super::HookSpec {
            sources: &[
                super::HookSourceSpec {
                    scope: super::HookSourceScope::User,
                    path: super::HookSourcePath::JsonDir(".grok/hooks"),
                    format: super::HookFormat::SettingsHooksJson,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::User,
                    path: super::HookSourcePath::File(".grok/config.toml"),
                    format: super::HookFormat::ConfigToml,
                },
                super::HookSourceSpec {
                    scope: super::HookSourceScope::Project,
                    path: super::HookSourcePath::JsonDir(".grok/hooks"),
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
            latest_version_source: None,
            install_methods: GROK_INSTALL_METHODS,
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
        _query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        OrchestrationCapability::UNKNOWN_FAIL_CLOSED
    }

    fn build_login_command_payload(
        &self,
        account_id: &str,
        data_dir: &Path,
        validated_profile_dir: Option<&Path>,
    ) -> Option<Value> {
        let desc = &Self::DESCRIPTOR;
        let login_command = desc.setup.sign_in_command()?;
        let mut argv = vec![desc.binary_name.to_string()];
        for arg in desc.setup.login_args {
            argv.push((*arg).to_string());
        }
        let isolated = validated_profile_dir.is_some();
        let mut env = BTreeMap::new();
        let mut env_keys = Vec::new();
        let mut sock_path: Option<String> = None;
        let dir = if let Some(pdir) = validated_profile_dir {
            let s = pdir.display().to_string();
            let home_dir = resolve_user_home_dir(data_dir);
            if s.trim().is_empty() || s.contains('\0') || is_host_grok_dir(&home_dir, pdir) {
                return None;
            }
            let sock = grok_leader_socket_arg(pdir).ok()?;
            let env_key = desc.account_env.profile_dir.env_var_name();
            env.insert(env_key.to_string(), s.clone());
            env_keys.push(env_key.to_string());
            argv.push("--leader-socket".to_string());
            argv.push(sock.clone());
            sock_path = Some(sock);
            s
        } else {
            resolve_user_home_dir(data_dir).display().to_string()
        };
        let env_remove = desc.account_env.subscription_removals(isolated);
        let unset_flags = env_remove
            .iter()
            .map(|key| format!("-u {key}"))
            .collect::<Vec<_>>()
            .join(" ");
        let sock_suffix = sock_path
            .as_deref()
            .map(|sock| format!(" --leader-socket {}", shell_single_quote(sock)))
            .unwrap_or_default();
        let command = if isolated {
            let env_key = desc.account_env.profile_dir.env_var_name();
            format!(
                "env {unset_flags} {env_key}={} {login_command}{sock_suffix}",
                shell_single_quote(&dir)
            )
        } else {
            format!("env {unset_flags} {login_command}")
        };
        Some(json!({
            "accountId": account_id,
            "command": command,
            "argv": argv,
            "envKeys": env_keys,
            "env": env,
            "envRemove": env_remove,
            "cwd": dir,
            "profileDir": dir,
        }))
    }

    async fn probe_account_identity(
        &self,
        ctx: &AccountIdentityProbeContext<'_>,
    ) -> AccountIdentityProbeOutcome {
        let desc = &Self::DESCRIPTOR;
        let isolated =
            ctx.account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
        let Some(bin) = find_executable(desc.binary_name, ctx.probe_env) else {
            let mut snap = AccountProbeSnapshot::not_connected(Some(format!(
                "{} CLI가 설치되지 않았습니다",
                desc.display_name
            )));
            snap.isolation_status = Some(AccountIsolationStatus::Unverified.as_str().to_string());
            snap.identity_source = Some(AccountIdentitySource::None.as_str().to_string());
            snap.auth_generation = Some(ctx.auth_generation);
            return AccountIdentityProbeOutcome {
                verification_state: AccountVerificationState::Unverified,
                isolation_status: AccountIsolationStatus::Unverified,
                identity_source: AccountIdentitySource::None,
                identity_subject: None,
                identity_org: None,
                failure_class: snap
                    .failure_class
                    .as_deref()
                    .and_then(AccountFailureClass::parse),
                error_message: snap.error_message.clone(),
                snapshot: Some(snap),
            };
        };
        if isolated && ctx.profile_dir.is_none() {
            return unverified_grok_outcome(
                AccountIsolationStatus::Unverified,
                None,
                "격리된 프로필 경로가 누락되었습니다".to_string(),
                ctx.auth_generation,
            );
        }
        if isolated
            && let Some(pdir) = ctx.profile_dir
            && (is_host_grok_dir(&ctx.probe_env.home, pdir)
                || is_host_grok_dir(&resolve_user_home_dir(ctx.data_dir), pdir))
        {
            return unverified_grok_outcome(
                AccountIsolationStatus::HostShared,
                None,
                "격리 프로필 경로가 호스트 기본 Grok 디렉터리와 같습니다".to_string(),
                ctx.auth_generation,
            );
        }
        let target_profile = if isolated { ctx.profile_dir } else { None };
        let (extra_env, env_remove) = grok_account_cmd_env(ctx.data_dir, target_profile);
        let mut args = vec![
            "whoami".to_string(),
            "--format".to_string(),
            "json".to_string(),
        ];
        if let Err(msg) = append_leader_socket(&mut args, target_profile) {
            return unverified_grok_outcome(
                AccountIsolationStatus::Unverified,
                None,
                msg,
                ctx.auth_generation,
            );
        }
        let run =
            run_grok_account_command(&bin, &args, ctx.probe_env, &extra_env, &env_remove).await;
        let expected_isolation = if isolated {
            AccountIsolationStatus::IsolatedVerified
        } else {
            AccountIsolationStatus::HostShared
        };
        if run.timed_out {
            return unverified_grok_outcome(
                AccountIsolationStatus::Unverified,
                Some(AccountFailureClass::AuthCheckDelayed),
                format!(
                    "{} 로그인 상태 확인 시간이 초과되었습니다",
                    desc.setup.label
                ),
                ctx.auth_generation,
            );
        }
        if run.spawn_error.is_some() {
            return unverified_grok_outcome(
                AccountIsolationStatus::Unverified,
                None,
                "Grok Build 로그인 상태 확인 명령을 실행할 수 없습니다".to_string(),
                ctx.auth_generation,
            );
        }
        if let Some(status) = parse_grok_whoami_json(&run.stdout) {
            if !status.authenticated {
                let mut snap = AccountProbeSnapshot::needs_login(
                    None,
                    None,
                    "Grok Build 로그인이 필요합니다".to_string(),
                );
                snap.isolation_status = Some(expected_isolation.as_str().to_string());
                snap.identity_source = Some(AccountIdentitySource::CliStatus.as_str().to_string());
                snap.auth_generation = Some(ctx.auth_generation);
                return AccountIdentityProbeOutcome {
                    verification_state: AccountVerificationState::NeedsLogin,
                    isolation_status: expected_isolation,
                    identity_source: AccountIdentitySource::CliStatus,
                    identity_subject: None,
                    identity_org: None,
                    failure_class: Some(AccountFailureClass::CliAuthExpired),
                    error_message: snap.error_message.clone(),
                    snapshot: Some(snap),
                };
            }
            if status.api_key_auth {
                return unverified_grok_outcome(
                    AccountIsolationStatus::Unverified,
                    None,
                    "API 키 인증 대신 공식 CLI 구독 로그인이 필요합니다".to_string(),
                    ctx.auth_generation,
                );
            }
            let subject_hash = status
                .account_id
                .as_deref()
                .map(|id| grok_sha256_prefixed("acct", id));
            let Some(identity_subject) = subject_hash else {
                return unverified_grok_outcome(
                    AccountIsolationStatus::Unverified,
                    None,
                    "Grok Build 계정 식별자를 확인할 수 없습니다".to_string(),
                    ctx.auth_generation,
                );
            };
            let mut snap = AccountProbeSnapshot::ready(None);
            snap.account_email = status.email.clone();
            snap.verification_state = Some(AccountVerificationState::Verified.as_str().to_string());
            snap.isolation_status = Some(expected_isolation.as_str().to_string());
            snap.identity_source = Some(AccountIdentitySource::CliStatus.as_str().to_string());
            snap.identity_subject = Some(identity_subject.clone());
            snap.identity_org = status.org_id.clone();
            snap.auth_generation = Some(ctx.auth_generation);
            return AccountIdentityProbeOutcome {
                verification_state: AccountVerificationState::Verified,
                isolation_status: expected_isolation,
                identity_source: AccountIdentitySource::CliStatus,
                identity_subject: Some(identity_subject),
                identity_org: status.org_id,
                failure_class: None,
                error_message: None,
                snapshot: Some(snap),
            };
        }
        let (state, _, _) = parse_grok_whoami_status(run.code, &run.stdout, &run.stderr);
        if state == "missing" {
            let mut snap = AccountProbeSnapshot::needs_login(
                None,
                None,
                "Grok Build 로그인이 필요합니다".to_string(),
            );
            snap.isolation_status = Some(expected_isolation.as_str().to_string());
            snap.identity_source = Some(AccountIdentitySource::CliStatus.as_str().to_string());
            snap.auth_generation = Some(ctx.auth_generation);
            return AccountIdentityProbeOutcome {
                verification_state: AccountVerificationState::NeedsLogin,
                isolation_status: expected_isolation,
                identity_source: AccountIdentitySource::CliStatus,
                identity_subject: None,
                identity_org: None,
                failure_class: Some(AccountFailureClass::CliAuthExpired),
                error_message: snap.error_message.clone(),
                snapshot: Some(snap),
            };
        }
        let detail = if run.code != Some(0) {
            redact_sensitive_text(&format_run_detail("grok whoami --format json", &run))
        } else {
            "Grok Build 로그인 상태를 확인할 수 없습니다".to_string()
        };
        unverified_grok_outcome(
            AccountIsolationStatus::Unverified,
            None,
            detail,
            ctx.auth_generation,
        )
    }

    async fn logout_isolated_account(
        &self,
        ctx: &AccountLogoutContext<'_>,
    ) -> Result<AccountLogoutResult, AccountLogoutError> {
        let isolated =
            ctx.account.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
        let Some(pdir) = ctx.profile_dir.filter(|_| isolated) else {
            return Err(AccountLogoutError::Unsupported);
        };
        if is_host_grok_dir(&ctx.probe_env.home, pdir)
            || is_host_grok_dir(&resolve_user_home_dir(ctx.data_dir), pdir)
        {
            return Err(AccountLogoutError::Unsupported);
        }
        let desc = &Self::DESCRIPTOR;
        let Some(bin) = find_executable(desc.binary_name, ctx.probe_env) else {
            return Err(AccountLogoutError::Failed(format!(
                "{} CLI가 설치되지 않았습니다",
                desc.display_name
            )));
        };
        let (extra_env, env_remove) = grok_account_cmd_env(ctx.data_dir, Some(pdir));
        let mut args = vec!["logout".to_string()];
        if let Err(msg) = append_leader_socket(&mut args, Some(pdir)) {
            return Err(AccountLogoutError::Failed(msg));
        }
        let run =
            run_grok_account_command(&bin, &args, ctx.probe_env, &extra_env, &env_remove).await;
        if run.timed_out || run.spawn_error.is_some() || run.code != Some(0) {
            return Err(AccountLogoutError::Failed(redact_sensitive_text(&format!(
                "Grok Build 개별 로그아웃 명령이 실패했습니다: {}",
                format_run_detail("grok logout", &run)
            ))));
        }
        let mut verify_args = vec![
            "whoami".to_string(),
            "--format".to_string(),
            "json".to_string(),
        ];
        if let Err(msg) = append_leader_socket(&mut verify_args, Some(pdir)) {
            return Err(AccountLogoutError::Failed(msg));
        }
        let verify_run =
            run_grok_account_command(&bin, &verify_args, ctx.probe_env, &extra_env, &env_remove)
                .await;
        if verify_run.timed_out {
            return Err(AccountLogoutError::Failed(
                "grok logout 후 로그인 상태 확인 시간이 초과되었습니다".to_string(),
            ));
        }
        if verify_run.spawn_error.is_some() {
            return Err(AccountLogoutError::Failed(redact_sensitive_text(&format!(
                "grok logout 후 로그인 상태 확인 명령을 실행할 수 없습니다: {}",
                format_run_detail("grok whoami --format json", &verify_run)
            ))));
        }
        if let Some(status) = parse_grok_whoami_json(&verify_run.stdout) {
            if status.authenticated {
                return Err(AccountLogoutError::Failed(
                    "grok logout 후에도 이 프로필의 로그인이 유지되고 있습니다".to_string(),
                ));
            }
            return Ok(AccountLogoutResult { detail: None });
        }
        let (state, _, _) =
            parse_grok_whoami_status(verify_run.code, &verify_run.stdout, &verify_run.stderr);
        if state == "missing" {
            return Ok(AccountLogoutResult { detail: None });
        }
        Err(AccountLogoutError::Failed(redact_sensitive_text(&format!(
            "grok logout 후 로그아웃 상태를 확인할 수 없습니다: {}",
            format_run_detail("grok whoami --format json", &verify_run)
        ))))
    }

    async fn logout_account_for_route(
        &self,
        req: &RouteAccountLogoutRequest<'_>,
    ) -> RouteAccountLogoutOutcome {
        let logout_ctx = AccountLogoutContext {
            data_dir: req.data_dir,
            account_id: req.account_id,
            account: req.account,
            profile_dir: req.profile_dir,
            probe_env: req.probe_env,
        };
        match self.logout_isolated_account(&logout_ctx).await {
            Ok(_) => {
                let mut snap = AccountProbeSnapshot::needs_login(
                    None,
                    None,
                    "Grok Build 로그인이 필요합니다".to_string(),
                );
                snap.isolation_status = Some(
                    AccountIsolationStatus::IsolatedVerified
                        .as_str()
                        .to_string(),
                );
                snap.identity_source = Some(AccountIdentitySource::CliStatus.as_str().to_string());
                RouteAccountLogoutOutcome::LoggedOut {
                    auth_generation: None,
                    snapshot: Box::new(snap),
                }
            }
            Err(AccountLogoutError::Unsupported) => RouteAccountLogoutOutcome::Unsupported(
                "격리된 프로필이 아닌 Grok Build 계정은 개별 로그아웃을 지원하지 않습니다"
                    .to_string(),
            ),
            Err(AccountLogoutError::Failed(msg)) => RouteAccountLogoutOutcome::Failed {
                status: http::StatusCode::INTERNAL_SERVER_ERROR,
                code: "account_logout_failed",
                message: msg,
            },
        }
    }
}

impl PermissionMapping for GrokAdapter {
    type Plan = GrokPermissionPlan;

    fn permission_plan(&self, permission: ResolvedPermission) -> Self::Plan {
        let policy = permission.policy();
        let no_tools = permission.profile() == ToolProfile::NoTools
            || policy == TurnPermissionPolicy::UnattendedReject;
        let read_only = permission.profile() == ToolProfile::ReadOnlyExplorer
            || policy == TurnPermissionPolicy::ReadOnly;
        let denied_tools = if no_tools {
            DENY_EVERY_TOOL
        } else if read_only {
            DENY_READ_ONLY
        } else if policy == TurnPermissionPolicy::BotWorkspaceWrite {
            DENY_SHELL_AND_MCP
        } else if policy != TurnPermissionPolicy::FullBypass
            && permission.rejects_interactive_prompts()
        {
            DENY_CHANGES
        } else {
            &[]
        };
        GrokPermissionPlan {
            denied_tools,
            disable_web_search: no_tools
                || (read_only && !permission.allows_read_only_web_search()),
            no_subagents: !denied_tools.is_empty(),
        }
    }
}

impl TurnLauncher for GrokAdapter {
    fn checked_launch(&self, request: &TurnRequest<'_>) -> Result<TurnTransport, ProviderError> {
        let grok_home = request.account_env.env.get(GROK_HOME_ENV);
        if grok_home.is_some_and(|dir| dir.contains('\0')) {
            return Err(ProviderError::IsolationRejected {
                code: "grok_home_invalid",
                message: "Grok 계정 폴더 경로가 잘못되었습니다".to_string(),
            });
        }
        Ok(self.launch(request))
    }

    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        let plan = self.permission_plan(request.permission);
        let no_tools = request.permission.profile() == ToolProfile::NoTools
            || request.permission.policy() == TurnPermissionPolicy::UnattendedReject;
        let routing = request.routing.as_ref().filter(|tools| {
            !no_tools
                && request.isolation == IsolationScope::Bot
                && matches!(tools, crate::agy_routing::RoutingToolset::Room(_))
        });
        let clean_resume = (!no_tools)
            .then_some(request.resume_token)
            .flatten()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut args = [
            "--no-memory",
            "--permission-mode",
            PERMISSION_MODE,
            "--sandbox",
            SANDBOX_PROFILE,
        ]
        .map(str::to_string)
        .to_vec();
        let mut env = request.account_env.env.clone();
        for key in OTHER_TOOLS_MCP_ENVS {
            env.insert(key.to_string(), "false".to_string());
        }
        for tool in plan.denied_tools {
            if routing.is_some() && *tool == "MCPTool" {
                continue;
            }
            args.extend(["--deny".to_string(), (*tool).to_string()]);
        }
        let is_bot_write = request.permission.policy() == TurnPermissionPolicy::BotWorkspaceWrite;
        if is_bot_write && let Some(cwd) = request.cwd {
            for rule in grok_protected_name_deny_rules(cwd) {
                args.extend(["--deny".to_string(), rule]);
            }
        }
        if plan.disable_web_search {
            args.push("--disable-web-search".to_string());
        }
        if plan.no_subagents {
            args.push("--no-subagents".to_string());
            env.insert(WORKFLOWS_ENV.to_string(), "0".to_string());
        }
        args.extend([AGENT_COMMAND, "--no-leader", "stdio"].map(str::to_string));
        let handoff_context = request
            .handoff_context
            .map(str::trim)
            .filter(|context| !context.is_empty())
            .filter(|_| clean_resume.is_none());
        let effective_prompt = crate::chat_attachments::append_attachments_prompt_block(
            request.prompt,
            handoff_context,
            request.attachments,
        );
        let has_external_mcp = request
            .external_mcp
            .as_ref()
            .is_some_and(|ext| !ext.servers.is_empty());
        let mcp_tool_denied =
            plan.denied_tools.contains(&"MCPTool") || plan.denied_tools.contains(&"*");
        if is_bot_write
            && has_external_mcp
            && mcp_tool_denied
            && request
                .permission
                .allows_external_mcp_installs(request.isolation)
        {
            eprintln!(
                "MCP servers left out of the {} turn: MCPTool is denied for this permission policy",
                SupportedProvider::Grok.id()
            );
        }
        TurnTransport::AcpSession {
            spawn: ProcessSpec {
                input: None,
                args,
                env,
                env_remove: request.account_env.env_remove.clone(),
                login_guard: LoginDirGuard::for_turn(
                    SupportedProvider::Grok,
                    request.isolation,
                    true,
                ),
                settings_at: None,
                write_boundary: if is_bot_write {
                    WriteBoundary::BotWorkspace
                } else {
                    WriteBoundary::Standard
                },
            },
            plan: Box::new(AcpTurnPlan {
                dialect: AcpDialect::Grok {
                    subagent_control: !plan.no_subagents,
                    system_prompt: request.instructions.as_deref().map(str::to_string),
                    asks_user: plan.denied_tools.is_empty()
                        && !request.permission.rejects_interactive_prompts()
                        && request.permission.policy() != TurnPermissionPolicy::FullBypass,
                },
                provider: SupportedProvider::Grok,
                private_store: false,
                prompt: frame_prompt(&effective_prompt, None, handoff_context),
                fallback_prompt: None,
                resume_session_id: clean_resume.map(str::to_string),
                surface_session_not_found: true,
                model: request
                    .model
                    .map(str::trim)
                    .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"))
                    .map(str::to_string),
                effort: request
                    .effort
                    .map(str::trim)
                    .filter(|e| !e.is_empty() && is_safe_effort_token(e))
                    .map(str::to_string),
                tool_profile: request.permission.profile(),
                permission_policy: request.permission.policy(),
                web_url: false,
                routing: routing.cloned(),
                readonly_mcp: None,
                session_work_items_mcp: None,
                lsp_bridge_mcp: None,
                inline_report_mcp: None,
                fallback_todo_mcp: None,
                question_mcp: None,
                secret_request_mcp: None,
                skill_mcp: None,
                external_mcp: (matches!(
                    request.isolation,
                    IsolationScope::Session | IsolationScope::Bot
                ) && !mcp_tool_denied
                    && request
                        .permission
                        .allows_external_mcp_installs(request.isolation))
                .then(|| {
                    request.external_mcp.as_ref().and_then(|ext| {
                        let servers: Vec<_> = ext
                            .servers
                            .iter()
                            .filter(|srv| {
                                request.permission.allows_external_mcp_server(
                                    SupportedProvider::Grok,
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
            }),
        }
    }
}

pub fn parse_grok_whoami_status(
    code: Option<i32>,
    stdout: &str,
    stderr: &str,
) -> (&'static str, Option<bool>, String) {
    let lower_out = stdout.trim().to_ascii_lowercase();
    let lower_err = stderr.trim().to_ascii_lowercase();
    let combined = format!("{lower_out}\n{lower_err}");
    if combined.contains("not logged in")
        || combined.contains("login required")
        || combined.contains("grok login")
        || combined.contains("unauthenticated")
    {
        return (
            "missing",
            Some(false),
            "Grok Build 로그인이 필요합니다".to_string(),
        );
    }
    if code == Some(0) && lower_out.contains("logged in") {
        return ("ok", Some(true), "로그인됨".to_string());
    }
    (
        "warning",
        None,
        "Grok Build 로그인 상태를 확인할 수 없습니다".to_string(),
    )
}

pub fn parse_grok_models_output(stdout: &str) -> Vec<Value> {
    parse_grok_models_output_with_omissions(stdout)
        .map(|batch| batch.models)
        .unwrap_or_default()
}

pub fn parse_grok_models_output_with_omissions(
    stdout: &str,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let lines: Vec<&str> = stdout
        .lines()
        .take(MAX_DISCOVERY_LINES)
        .map(str::trim)
        .collect();
    let Some(header_idx) = lines.iter().position(|line| *line == "Available models:") else {
        let joined = lines
            .iter()
            .copied()
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join("\n");
        return Err(DiscoveryFailure::classify(if joined.is_empty() {
            "grok models output missing header"
        } else {
            &joined
        }));
    };
    let mut out = Vec::new();
    let mut seen = std::collections::HashSet::new();
    let mut omitted = OmittedModelCollector::default();
    let mut processed = 0usize;
    for trimmed in lines
        .into_iter()
        .skip(header_idx + 1)
        .take_while(|line| !line.is_empty())
    {
        if processed >= MAX_DISCOVERY_ITEMS {
            omitted.record(OmittedModelReason::PolicyBlocked, None);
            continue;
        }
        processed += 1;
        let (is_marker_default, rest) = if let Some(after) = trimmed.strip_prefix('*') {
            (true, after.trim())
        } else if let Some(after) = trimmed.strip_prefix('-') {
            (false, after.trim())
        } else {
            omitted.record(OmittedModelReason::InvalidEntry, None);
            continue;
        };
        if rest.is_empty() {
            omitted.record(OmittedModelReason::EmptyId, None);
            continue;
        }
        let is_default = is_marker_default || rest.contains("(default)");
        let Some(raw_id) = rest.split_whitespace().next() else {
            omitted.record(OmittedModelReason::EmptyId, None);
            continue;
        };
        if raw_id.eq_ignore_ascii_case("default") {
            omitted.record(OmittedModelReason::UnsupportedModel, Some(raw_id));
            continue;
        }
        if !raw_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
        {
            omitted.record(OmittedModelReason::InvalidId, Some(raw_id));
            continue;
        }
        let Some(id) = validate_discovered_model_id(Some(raw_id), &mut seen, &mut omitted) else {
            continue;
        };
        out.push(json!({
            "id": id,
            "resolvedId": id,
            "displayName": id,
            "isDefault": is_default,
            "efforts": [],
            "defaultEffort": Value::Null,
        }));
    }
    Ok(DiscoveryBatch {
        models: out,
        omitted,
    })
}

fn is_safe_grok_model_id(id: &str) -> bool {
    id.chars().count() <= GROK_ACP_MODEL_ID_MAX_CHARS
        && af_protocol::policy::is_valid_model_id(id)
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
}

fn sanitize_grok_model_text(raw: &str, max_chars: usize) -> String {
    let cleaned = af_redact::strip_untrusted_control_and_bidi_chars(raw, false);
    af_desk_db::validation::truncate_utf8_chars(cleaned.trim(), max_chars).to_string()
}

pub fn parse_grok_acp_models_response(session_new_result: &Value) -> Vec<Value> {
    parse_grok_acp_models_response_with_omissions(session_new_result).models
}

pub fn parse_grok_acp_models_response_with_omissions(session_new_result: &Value) -> DiscoveryBatch {
    let mut omitted = OmittedModelCollector::default();
    let Some(available) = session_new_result
        .pointer("/models/availableModels")
        .and_then(Value::as_array)
    else {
        return DiscoveryBatch {
            models: Vec::new(),
            omitted,
        };
    };
    let current_model_id = session_new_result
        .pointer("/models/currentModelId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let mut seen_models = std::collections::HashSet::new();
    let mut out = Vec::new();
    if available.len() > MAX_DISCOVERY_ITEMS {
        omitted.record_many(
            OmittedModelReason::PolicyBlocked,
            available.len() - MAX_DISCOVERY_ITEMS,
        );
    }
    for entry in available.iter().take(MAX_DISCOVERY_ITEMS) {
        if !entry.is_object() {
            omitted.record(OmittedModelReason::InvalidEntry, None);
            continue;
        }
        let raw_id = entry.get("modelId").and_then(Value::as_str);
        let Some(trimmed_id) = raw_id.map(str::trim).filter(|s| !s.is_empty()) else {
            omitted.record(OmittedModelReason::EmptyId, None);
            continue;
        };
        if trimmed_id.eq_ignore_ascii_case("default") {
            omitted.record(OmittedModelReason::UnsupportedModel, Some(trimmed_id));
            continue;
        }
        if !is_safe_grok_model_id(trimmed_id) {
            omitted.record(OmittedModelReason::InvalidId, Some(trimmed_id));
            continue;
        }
        let Some(id) =
            validate_discovered_model_id(Some(trimmed_id), &mut seen_models, &mut omitted)
        else {
            continue;
        };
        let label = entry
            .get("name")
            .and_then(Value::as_str)
            .map(|s| sanitize_grok_model_text(s, GROK_ACP_MODEL_LABEL_MAX_CHARS))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.clone());
        let description = entry
            .get("description")
            .and_then(Value::as_str)
            .map(|s| sanitize_grok_model_text(s, GROK_ACP_MODEL_DESC_MAX_CHARS))
            .filter(|s| !s.is_empty());
        let meta = entry.get("_meta");
        let supports_effort = meta
            .and_then(|m| m.get("supportsReasoningEffort"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut efforts: Vec<String> = Vec::new();
        let mut seen_efforts = std::collections::HashSet::new();
        let mut flagged_default: Option<String> = None;
        if let Some(items) = meta
            .and_then(|m| m.get("reasoningEfforts"))
            .and_then(Value::as_array)
            && (supports_effort
                || meta
                    .and_then(|m| m.get("supportsReasoningEffort"))
                    .is_none())
        {
            for item in items {
                if efforts.len() >= GROK_ACP_EFFORTS_PER_MODEL_MAX {
                    break;
                }
                let Some(token) = item
                    .get("value")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| {
                        !s.is_empty()
                            && s.chars().count() <= GROK_ACP_EFFORT_TOKEN_MAX_CHARS
                            && is_safe_effort_token(s)
                    })
                else {
                    continue;
                };
                if seen_efforts.insert(token.to_string()) {
                    efforts.push(token.to_string());
                }
                if flagged_default.is_none()
                    && item.get("default").and_then(Value::as_bool) == Some(true)
                {
                    flagged_default = Some(token.to_string());
                }
            }
        }
        let meta_default = meta
            .and_then(|m| m.get("reasoningEffort"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| {
                !s.is_empty()
                    && s.chars().count() <= GROK_ACP_EFFORT_TOKEN_MAX_CHARS
                    && is_safe_effort_token(s)
            })
            .map(str::to_string);
        let default_effort = flagged_default
            .or(meta_default)
            .filter(|cand| efforts.iter().any(|e| e == cand));
        let mut obj = serde_json::Map::new();
        obj.insert("id".to_string(), Value::String(id.clone()));
        obj.insert("resolvedId".to_string(), Value::String(id.clone()));
        obj.insert("label".to_string(), Value::String(label.clone()));
        obj.insert("displayName".to_string(), Value::String(label));
        if let Some(desc) = description {
            obj.insert("description".to_string(), Value::String(desc));
        }
        obj.insert(
            "isDefault".to_string(),
            Value::Bool(current_model_id.is_some_and(|cur| cur == id)),
        );
        obj.insert(
            "efforts".to_string(),
            Value::Array(efforts.into_iter().map(Value::String).collect()),
        );
        obj.insert(
            "defaultEffort".to_string(),
            default_effort.map(Value::String).unwrap_or(Value::Null),
        );
        obj.insert("serviceTiers".to_string(), Value::Array(Vec::new()));
        out.push(Value::Object(obj));
    }
    DiscoveryBatch {
        models: out,
        omitted,
    }
}

async fn read_grok_acp_bounded_line(
    reader: &mut DiscoveryReader,
    partial: &mut Vec<u8>,
) -> Result<Option<Vec<u8>>, String> {
    use tokio::io::AsyncBufReadExt;
    loop {
        let available = reader
            .fill_buf()
            .await
            .map_err(|_| "grok ACP discovery read failed".to_string())?;
        if available.is_empty() {
            if partial.is_empty() {
                return Ok(None);
            }
            return Ok(Some(std::mem::take(partial)));
        }
        let newline = available.iter().position(|byte| *byte == b'\n');
        let take = newline.map_or(available.len(), |idx| idx + 1);
        if partial.len().saturating_add(take) > crate::agy_acp::MAX_ACP_LINE_BYTES + 1 {
            reader.consume(take);
            partial.clear();
            return Err("grok ACP discovery line exceeded limit".to_string());
        }
        partial.extend_from_slice(&available[..take]);
        reader.consume(take);
        if newline.is_some() {
            return Ok(Some(std::mem::take(partial)));
        }
    }
}

async fn read_grok_acp_response_by_id(
    reader: &mut DiscoveryReader,
    partial: &mut Vec<u8>,
    wanted_id: u64,
) -> Result<Value, String> {
    for _ in 0..GROK_ACP_DISCOVERY_MAX_LINES {
        let Some(bytes) = read_grok_acp_bounded_line(reader, partial).await? else {
            return Err("grok ACP discovery closed stdout early".to_string());
        };
        let Ok(line) = std::str::from_utf8(&bytes) else {
            continue;
        };
        let Ok(msg) = serde_json::from_str::<Value>(line.trim()) else {
            continue;
        };
        if msg.get("id").and_then(Value::as_u64) != Some(wanted_id) {
            continue;
        }
        if let Some(err_val) = msg.get("error") {
            let err_msg = err_val
                .get("message")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("grok ACP discovery RPC failed")
                .to_string();
            return Err(err_msg);
        }
        return msg
            .get("result")
            .cloned()
            .ok_or_else(|| "grok ACP discovery missing result".to_string());
    }
    Err("grok ACP discovery exceeded line limit".to_string())
}

async fn discover_grok_acp_models(
    ctx: &DiscoveryContext<'_>,
    timeout: Duration,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    use tokio::io::AsyncWriteExt;
    let scratch_dir = std::env::temp_dir().join(format!("af-grok-disc-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&scratch_dir).map_err(|_| {
        DiscoveryFailure::classify("failed to create grok ACP discovery scratch dir")
    })?;
    let _scratch_guard = GrokTempDirGuard(scratch_dir.clone());
    let mut cmd = crate::git_env::command_tokio_without_git_env(ctx.bin_path);
    cmd.args([
        "--no-memory",
        "--sandbox",
        SANDBOX_PROFILE,
        AGENT_COMMAND,
        "--no-leader",
        "stdio",
    ]);
    cmd.current_dir(&scratch_dir);
    apply_child_discovery_env(&mut cmd, ctx.child_env);
    if let Some(extra) = ctx.extra_env {
        for (k, v) in extra {
            cmd.env(k, v);
        }
    }
    isolate_grok_discovery(&mut cmd);
    let cwd = scratch_dir.display().to_string();
    run_discovery_rpc(&mut cmd, timeout, async |mut stdin, reader| {
        let mut partial = Vec::new();
        let init_req = json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": GROK_ACP_PROTOCOL_VERSION,
                "clientInfo": { "name": "agentflow-desk", "version": "0.1.0" }
            }
        });
        let mut init_line = serde_json::to_string(&init_req).map_err(|e| e.to_string())?;
        init_line.push('\n');
        stdin
            .write_all(init_line.as_bytes())
            .await
            .map_err(|_| "grok ACP discovery init write failed".to_string())?;
        stdin
            .flush()
            .await
            .map_err(|_| "grok ACP discovery init flush failed".to_string())?;
        let init_res = read_grok_acp_response_by_id(reader, &mut partial, 1).await?;
        if init_res.get("protocolVersion").and_then(Value::as_u64)
            != Some(GROK_ACP_PROTOCOL_VERSION)
        {
            return Err("grok ACP discovery protocolVersion mismatch".to_string());
        }
        let session_req = json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/new",
            "params": { "cwd": cwd, "mcpServers": [] }
        });
        let mut session_line = serde_json::to_string(&session_req).map_err(|e| e.to_string())?;
        session_line.push('\n');
        stdin
            .write_all(session_line.as_bytes())
            .await
            .map_err(|_| "grok ACP discovery session/new write failed".to_string())?;
        stdin
            .flush()
            .await
            .map_err(|_| "grok ACP discovery session/new flush failed".to_string())?;
        let session_res = read_grok_acp_response_by_id(reader, &mut partial, 2).await?;
        let batch = parse_grok_acp_models_response_with_omissions(&session_res);
        if batch.models.is_empty() && batch.omitted.total_omitted() == 0 {
            return Err("grok ACP discovery returned no usable models".to_string());
        }
        Ok(batch)
    })
    .await
}

fn contains_payment_status(text: &str) -> bool {
    text.split(|c: char| !c.is_ascii_digit())
        .any(|s| s == "402")
}

fn payment_required(value: &Value) -> bool {
    value["error"].as_str().is_some_and(contains_payment_status)
        || value["error"]["message"]
            .as_str()
            .is_some_and(contains_payment_status)
        || [value, &value["error"]].into_iter().any(|part| {
            ["status", "statusCode", "code"]
                .into_iter()
                .any(|key| part[key] == 402 || part[key] == "402")
        })
}

pub fn parse_grok_usage_output(stdout: &str) -> Option<Vec<CliRateLimitWindow>> {
    if stdout.trim_start().starts_with('{') {
        let value: Value = serde_json::from_str(stdout).ok()?;
        if !value["error"].is_null()
            || !value["partialFailure"].is_null()
            || payment_required(&value)
            || matches!(value["status"].as_str(), Some("error" | "failed"))
        {
            return None;
        }
        let used = value["usedPercent"]
            .as_f64()
            .filter(|v| (0.0..=100.0).contains(v))?;
        let resets_at = match &value["resetsAt"] {
            Value::Null => None,
            Value::String(iso) => {
                chrono::DateTime::parse_from_rfc3339(iso).ok()?;
                Some(iso.to_owned())
            }
            Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => return None,
        };
        return Some(vec![CliRateLimitWindow {
            window_id: "plan".to_owned(),
            used_percent: Some(used),
            resets_at,
            status: if used >= 100.0 {
                "limited"
            } else if used >= 80.0 {
                "warning"
            } else {
                "ok"
            }
            .to_owned(),
            window_minutes: None,
        }]);
    }
    let mut percent: Option<f64> = None;
    let mut resets_at: Option<String> = None;
    let mut plan: Option<String> = None;
    for raw in stdout.lines() {
        let line = raw.trim();
        if let Some(rest) = line.strip_prefix("Plan:") {
            let value = rest.trim();
            if !value.is_empty() {
                plan = Some(value.to_string());
            }
        } else if let Some(rest) = line.strip_prefix("Weekly limit:") {
            let num_raw = rest.trim().trim_end_matches('%').trim();
            if let Ok(parsed) = num_raw.parse::<f64>()
                && parsed.is_finite()
                && (0.0..=100.0).contains(&parsed)
            {
                percent = Some(parsed);
            }
        } else if let Some(rest) = line.strip_prefix("Next reset:") {
            let value = rest.trim();
            if !value.is_empty() {
                resets_at = Some(value.to_string());
            }
        }
    }
    let used_percent = percent?;
    let status = if used_percent >= 100.0 {
        "limited"
    } else if used_percent >= 80.0 {
        "warning"
    } else {
        "ok"
    };
    let window_id = match plan {
        Some(name) => format!(
            "weekly_{}",
            name.to_ascii_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
        ),
        None => "weekly".to_string(),
    };
    Some(vec![CliRateLimitWindow {
        window_id,
        status: status.to_string(),
        used_percent: Some(used_percent),
        resets_at,
        window_minutes: Some(10_080),
    }])
}

impl SetupProbe for GrokAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        let started = Instant::now();
        let desc = &Self::DESCRIPTOR;
        let mut check = base_provider_check(desc);
        let Some(bin) = locate_provider_binary(desc, env, &mut check, started) else {
            return check;
        };
        check.installed = true;
        check.executable_path = Some(bin.display().to_string());
        let login = fix_cmd("login", desc.setup.login_command, None);
        let (ver_run, run) = tokio::join!(
            run_cli_command(&bin, &["--version"], env),
            run_cli_command(&bin, &["whoami", "--format", "json"], env),
        );
        if !ver_run.timed_out && ver_run.code == Some(0) {
            check.version = crate::setup_status::parse_version(&ver_run.stdout);
        }
        if run.timed_out {
            check.state = "warning".to_string();
            check.logged_in = None;
            check.message = format!(
                "{} 로그인 상태 확인 시간이 초과되었습니다",
                desc.setup.label
            );
            check.detail = Some(format_run_detail("grok whoami --format json", &run));
            check.fix = Some(login);
        } else if let Some(status) = parse_grok_whoami_json(&run.stdout) {
            check.account = status.email.clone();
            if !status.authenticated {
                check.state = "missing".to_string();
                check.logged_in = Some(false);
                check.message = "Grok Build 로그인이 필요합니다".to_string();
                check.fix = Some(login);
            } else if status.api_key_auth {
                check.state = "warning".to_string();
                check.logged_in = Some(false);
                check.auth_method = Some("api_key".to_string());
                check.message = format!(
                    "{} 구독 로그인 대신 API 키 또는 다른 인증 경로가 감지되었습니다",
                    desc.setup.label
                );
                check.fix = Some(login);
            } else {
                check.state = "ok".to_string();
                check.logged_in = Some(true);
                check.message = "로그인됨".to_string();
            }
        } else {
            let (state, logged_in, message) =
                parse_grok_whoami_status(run.code, &run.stdout, &run.stderr);
            check.state = state.to_string();
            check.logged_in = logged_in;
            check.message = message;
            if state != "ok" {
                check.fix = Some(login);
            }
            if state == "warning" {
                check.detail = Some(format_run_detail("grok whoami --format json", &run));
            }
        }
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for GrokAdapter {
    async fn discover(
        &self,
        ctx: &DiscoveryContext<'_>,
    ) -> Result<DiscoveryBatch, DiscoveryFailure> {
        if !grok_acp_discovery_active() {
            return discover_grok_cli_models(ctx, DISCOVERY_TIMEOUT).await;
        }
        let deadline = tokio::time::Instant::now() + DISCOVERY_TIMEOUT;
        let acp =
            discover_grok_acp_models(ctx, DISCOVERY_TIMEOUT.min(GROK_ACP_DISCOVERY_TIMEOUT)).await;
        if acp.as_ref().is_ok_and(|batch| !batch.models.is_empty()) {
            return acp;
        }
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let cli = discover_grok_cli_models(ctx, remaining).await;
        crate::model_discovery::resolve_discovery_fallback(acp, cli)
    }
}

fn isolate_grok_discovery(cmd: &mut tokio::process::Command) {
    for key in OTHER_TOOLS_MCP_ENVS {
        cmd.env(key, "false");
    }
    cmd.env("GROK_DISABLE_AUTO_UPDATE", "1");
}

async fn discover_grok_cli_models(
    ctx: &DiscoveryContext<'_>,
    remaining: Duration,
) -> Result<DiscoveryBatch, DiscoveryFailure> {
    let mut cmd = crate::git_env::command_tokio_without_git_env(ctx.bin_path);
    cmd.arg("models");
    let grok_home = ctx
        .extra_env
        .and_then(|extra| extra.get(GROK_HOME_ENV))
        .or_else(|| ctx.child_env.extra.get(GROK_HOME_ENV))
        .map(String::as_str)
        .map(str::trim)
        .filter(|v| !v.is_empty());
    if let Some(dir) = grok_home {
        let sock = grok_leader_socket_arg(Path::new(dir)).map_err(DiscoveryFailure::classify)?;
        cmd.arg("--leader-socket").arg(sock);
    }
    apply_child_discovery_env(&mut cmd, ctx.child_env);
    if let Some(extra) = ctx.extra_env {
        for (k, v) in extra {
            cmd.env(k, v);
        }
    }
    isolate_grok_discovery(&mut cmd);
    let stdout = run_discovery_cli(&mut cmd, remaining).await?;
    let batch = parse_grok_models_output_with_omissions(&stdout)?;
    if batch.models.is_empty() && batch.omitted.total_omitted() == 0 {
        return Err(DiscoveryFailure::classify(stdout));
    }
    Ok(batch)
}

impl QuotaProbe for GrokAdapter {
    async fn probe_manual_quota(
        &self,
        ctx: &AccountIdentityProbeContext<'_>,
        subject: &str,
        org: Option<&str>,
    ) -> super::ManualQuotaResult {
        use super::DiscardQuota;

        if crate::mcp_schema_compat::is_class_b_off() {
            return Ok(None);
        }
        let bin =
            find_executable(Self::DESCRIPTOR.binary_name, ctx.probe_env).ok_or(DiscardQuota)?;
        let (mut extra, remove) = grok_account_cmd_env(ctx.data_dir, ctx.profile_dir);
        for key in OTHER_TOOLS_MCP_ENVS {
            extra.insert(key.to_owned(), "false".to_owned());
        }
        extra.insert("GROK_DISABLE_AUTO_UPDATE".to_owned(), "1".to_owned());
        let mut identity_args = vec![
            "whoami".to_owned(),
            "--format".to_owned(),
            "json".to_owned(),
        ];
        let mut usage_args = vec!["usage".to_owned(), "--json".to_owned()];
        append_leader_socket(&mut identity_args, ctx.profile_dir).map_err(|_| DiscardQuota)?;
        append_leader_socket(&mut usage_args, ctx.profile_dir).map_err(|_| DiscardQuota)?;
        let verify = || async {
            let run =
                run_grok_account_command(&bin, &identity_args, ctx.probe_env, &extra, &remove)
                    .await;
            let status = parse_grok_whoami_json(&run.stdout).ok_or(DiscardQuota)?;
            if run.code != Some(0)
                || !status.authenticated
                || status.api_key_auth
                || status.org_id.as_deref() != org
                || grok_sha256_prefixed("acct", status.account_id.as_deref().ok_or(DiscardQuota)?)
                    != subject
            {
                return Err(DiscardQuota);
            }
            Ok(())
        };
        verify().await?;
        let run = run_grok_account_command(&bin, &usage_args, ctx.probe_env, &extra, &remove).await;
        verify().await?;
        if serde_json::from_str::<Value>(&run.stdout).map_or_else(
            |_| {
                run.stdout.lines().any(|line| {
                    line.trim_start().starts_with("HTTP ") && contains_payment_status(line)
                })
            },
            |v| payment_required(&v),
        ) || (run.code != Some(0) && contains_payment_status(&run.stderr))
        {
            return Err(DiscardQuota);
        }
        if run.code != Some(0) || !run.stdout.trim_start().starts_with('{') {
            return Ok(None);
        }
        Ok(parse_grok_usage_output(&run.stdout))
    }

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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::claude::{ingest_claude_value, parse_claude_output};
    use crate::providers::{AccountRuntimeEnv, IsolationScope, TurnInstructions};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;

    fn make_req<'a>(
        instructions: &'a TurnInstructions,
        account_env: &'a AccountRuntimeEnv,
        permission: ResolvedPermission,
    ) -> TurnRequest<'a> {
        TurnRequest {
            prompt: "hello",
            resume_token: None,
            model: Some("grok-4.7"),
            effort: Some("high"),
            service_tier: None,
            instructions,
            handoff_context: None,
            permission,
            isolation: IsolationScope::Session,
            account_env,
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
        }
    }

    #[test]
    fn grok_permission_mapping_covers_all_policies_and_unattended_guard() {
        use TurnPermissionPolicy as Policy;
        let none: &[&str] = &[];
        for (profile, policy, rejects, denied, closes_web) in [
            (
                ToolProfile::WriteWorker,
                Policy::ReadOnly,
                false,
                DENY_READ_ONLY,
                false,
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                Policy::ReadOnly,
                false,
                DENY_READ_ONLY,
                false,
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                Policy::ReadOnly,
                true,
                DENY_READ_ONLY,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::UnattendedReject,
                true,
                DENY_EVERY_TOOL,
                true,
            ),
            (
                ToolProfile::NoTools,
                Policy::ReadOnly,
                false,
                DENY_EVERY_TOOL,
                true,
            ),
            (
                ToolProfile::NoTools,
                Policy::FullBypass,
                false,
                DENY_EVERY_TOOL,
                true,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::BotWorkspaceWrite,
                true,
                DENY_SHELL_AND_MCP,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::Supervised,
                false,
                none,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::Supervised,
                true,
                DENY_CHANGES,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::WorkspaceAutoEdit,
                false,
                none,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::WorkspaceAutoEdit,
                true,
                DENY_CHANGES,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                Policy::FullBypass,
                false,
                none,
                false,
            ),
        ] {
            let plan = GrokAdapter
                .permission_plan(ResolvedPermission::from_parts(profile, policy, rejects));
            let case = format!("{profile:?} {policy:?} rejects={rejects}");
            assert_eq!(plan.denied_tools, denied, "{case}");
            assert_eq!(plan.disable_web_search, closes_web, "{case}");
            assert_eq!(plan.no_subagents, !denied.is_empty(), "{case}");
        }
    }

    #[test]
    fn grok_launcher_builds_expected_argv_and_denies_login_dirs() {
        let instructions = TurnInstructions::for_test(Some("-p"));
        let env = AccountRuntimeEnv::default();
        let perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::BotWorkspaceWrite,
            true,
        );
        let mut req = make_req(&instructions, &env, perm);
        req.model = Some("DEFAULT");
        req.resume_token = Some("sid-resume");
        req.handoff_context = Some("stale handoff");
        let TurnTransport::AcpSession { spawn: spec, plan } = GrokAdapter.launch(&req) else {
            panic!("Grok must run over ACP");
        };
        assert_eq!(
            spec.args,
            [
                "--no-memory",
                "--permission-mode",
                "default",
                "--sandbox",
                "workspace",
                "--deny",
                "Bash",
                "--deny",
                "MCPTool",
                "--no-subagents",
                "agent",
                "--no-leader",
                "stdio",
            ]
        );
        assert_eq!(
            spec.env.get("GROK_WORKFLOWS").map(String::as_str),
            Some("0")
        );
        assert_eq!(plan.prompt, "hello");
        assert_eq!(plan.model, None);
        assert_eq!(plan.effort.as_deref(), Some("high"));
        assert_eq!(plan.resume_session_id.as_deref(), Some("sid-resume"));
        let sample_att = crate::chat_attachments::SavedChatAttachment {
            id: "att-1".to_string(),
            name: "probe.png".to_string(),
            mime_type: "image/png".to_string(),
            size_bytes: 12,
            path: PathBuf::from("/tmp/probe.png"),
            is_image: true,
            image_number: Some(1),
        };
        let mut img_req = make_req(&instructions, &env, perm);
        img_req.attachments = std::slice::from_ref(&sample_att);
        let TurnTransport::AcpSession { plan: img_plan, .. } = GrokAdapter.launch(&img_req) else {
            panic!("Grok must run over ACP");
        };
        assert_eq!(img_plan.attachments, vec![sample_att]);
        let AcpDialect::Grok {
            system_prompt,
            asks_user,
            ..
        } = &plan.dialect
        else {
            panic!("Grok must use its own ACP dialect");
        };
        assert_eq!(system_prompt.as_deref(), Some("-p"));
        assert!(!asks_user);

        let data_dir = std::env::temp_dir().join(format!("af-grok-deny-{}", uuid::Uuid::new_v4()));
        let own_dir = data_dir.join("profiles/acc-a");
        let other_dir = data_dir.join("profiles/acc-b");
        fs::create_dir_all(&own_dir).expect("mkdir own");
        fs::create_dir_all(&other_dir).expect("mkdir other");
        let dirs =
            crate::providers::login_dirs::LoginDirs::for_data_dir(&data_dir).with_own(&own_dir);
        let mut args = spec.args.clone();
        let run = LoginDenyRun {
            dirs: &dirs,
            settings_at: None,
            env: &spec.env,
            env_remove: &spec.env_remove,
            inherits_env: false,
            cwd: Path::new("/tmp"),
            write_boundary: WriteBoundary::default(),
        };
        assert!(deny_login_dirs(&mut args, &run));
        assert!(args.ends_with(&["agent", "--no-leader", "stdio"].map(str::to_string)));
        let canonical_own = fs::canonicalize(&own_dir)
            .unwrap_or_else(|_| own_dir.clone())
            .display()
            .to_string();
        assert!(
            !args
                .windows(2)
                .any(|w| w[0] == "--deny" && w[1].contains(&canonical_own))
        );
        let canonical_other = fs::canonicalize(&other_dir)
            .unwrap_or_else(|_| other_dir.clone())
            .display()
            .to_string();
        assert!(
            !args
                .windows(2)
                .any(|w| w[0] == "--deny" && w[1].starts_with("ListDir("))
        );
        for tool in LOGIN_DIR_DENY_TOOLS {
            assert!(
                args.windows(2)
                    .any(|w| w == ["--deny", &format!("{tool}({canonical_other}/**)")]),
                "{tool}"
            );
            assert!(
                args.windows(2)
                    .any(|w| w == ["--deny", &format!("{tool}({canonical_other})")]),
                "{tool}"
            );
        }
        assert!(
            args.windows(2)
                .any(|w| w == ["--deny", &format!("Bash(*{canonical_other}*)")])
        );
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn grok_deny_path_escaping_handles_paren_and_glob_metacharacters() {
        assert_eq!(
            escape_grok_deny_path("/tmp/a(b)c\\*?[]{d}"),
            "/tmp/a(b\\)c\\\\[*][?][[][]][{]d[}]"
        );
        let data_dir = std::env::temp_dir().join(format!("af-grok-esc-{})", uuid::Uuid::new_v4()));
        let own_dir = data_dir.join("profiles/own");
        let special_dir = data_dir.join("profiles/acc-(x)*?[y]{z}");
        fs::create_dir_all(&own_dir).expect("mkdir own");
        fs::create_dir_all(&special_dir).expect("mkdir special");
        let dirs =
            crate::providers::login_dirs::LoginDirs::for_data_dir(&data_dir).with_own(&own_dir);
        let mut args = vec![AGENT_COMMAND.to_string()];
        let run = LoginDenyRun {
            dirs: &dirs,
            settings_at: None,
            env: &std::collections::BTreeMap::new(),
            env_remove: &[],
            inherits_env: false,
            cwd: Path::new("/tmp"),
            write_boundary: WriteBoundary::default(),
        };
        assert!(deny_login_dirs(&mut args, &run));
        let escaped_special = escape_grok_deny_path(
            fs::canonicalize(&special_dir)
                .unwrap_or_else(|_| special_dir.clone())
                .display()
                .to_string()
                .trim_end_matches('/'),
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--deny", &format!("Read({escaped_special}/**)")])
        );
        assert!(
            args.windows(2)
                .any(|w| w == ["--deny", &format!("Bash(*{escaped_special}*)")])
        );
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn grok_parsers_handle_whoami_models_usage_and_stream_json() {
        let ok = parse_grok_whoami_status(Some(0), "Logged in as dev@example.com\n", "");
        assert_eq!((ok.0, ok.1, ok.2.as_str()), ("ok", Some(true), "로그인됨"));
        let neg_zero = parse_grok_whoami_status(Some(0), "Not logged in\n", "");
        assert_eq!((neg_zero.0, neg_zero.1), ("missing", Some(false)));
        let neg_one = parse_grok_whoami_status(Some(1), "", "Not logged in");
        assert_eq!((neg_one.0, neg_one.1), ("missing", Some(false)));
        let unknown = parse_grok_whoami_status(Some(2), "", "boom token=sk-secret1234567890");
        assert_eq!((unknown.0, unknown.1), ("warning", None));
        let models = parse_grok_models_output(
            "- notice\n\nAvailable models:\n  * grok-4.7 (default)\n  - grok-4.6\n\nTips:\n  - later\n",
        );
        assert_eq!(models.len(), 2);
        assert_eq!(models[0]["id"], "grok-4.7");
        assert_eq!(models[0]["isDefault"], true);
        assert_eq!(models[1]["id"], "grok-4.6");
        assert_eq!(models[1]["isDefault"], false);

        let usage = parse_grok_usage_output(
            "Plan: Pro\nWeekly limit: 42%\nNext reset: 2027-01-01T00:00:00Z\n",
        )
        .expect("usage windows");
        assert_eq!(usage.len(), 1);
        assert_eq!(usage[0].window_id, "weekly_pro");
        assert_eq!(usage[0].status, "ok");
        assert_eq!(usage[0].used_percent, Some(42.0));
        assert_eq!(usage[0].resets_at.as_deref(), Some("2027-01-01T00:00:00Z"));
        assert!(parse_grok_usage_output("unavailable").is_none());

        let init =
            json!({"type":"system","subtype":"init","session_id":"sid-g1","model":"grok-4.7"});
        let result = json!({
            "type":"result",
            "subtype":"success",
            "is_error":false,
            "result":"done",
            "session_id":"sid-g1",
            "usage":{
                "inputTokens":120,
                "outputTokens":45,
                "cacheReadTokens":30,
                "cacheWriteTokens":10,
                "reasoningTokens":15
            }
        });
        let mut snap = crate::cli_turn_types::CliUsageSnapshot::default();
        let mut saw_result = false;
        ingest_claude_value(&init, &mut snap, &mut saw_result);
        ingest_claude_value(&result, &mut snap, &mut saw_result);
        assert!(saw_result);
        assert_eq!(snap.model.as_deref(), Some("grok-4.7"));
        assert_eq!(snap.input_tokens, 120);
        assert_eq!(snap.output_tokens, 45);
        assert_eq!(snap.cache_read_tokens, 30);
        assert_eq!(snap.cache_write_tokens, 10);
        assert_eq!(snap.reasoning_tokens, 15);
        let parsed = parse_claude_output(&format!("{init}\n{result}\n"), Some(&result));
        assert_eq!(parsed.text, "done");
        assert_eq!(parsed.resume_token.as_deref(), Some("sid-g1"));
    }

    #[tokio::test]
    async fn grok_setup_probe_and_discovery_run_against_fake_cli() {
        let dir = std::env::temp_dir().join(format!("af-grok-fake-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("mkdir");
        let bin = dir.join("grok");
        fs::write(
            &bin,
            "#!/bin/sh\ncase \"$1\" in\n  --version) echo 'grok 2.0.31 (demo, public 1.0.122) [unified]' ;;\n  whoami) echo 'Logged in as fake@example.com' ;;\n  models) printf 'Available models:\\n* grok-4.7 (default)\\n- grok-4.6\\n' ;;\n  usage) printf 'Plan: Pro\\nWeekly limit: 25%%\\nNext reset: 2027-01-01T00:00:00Z\\n' ;;\n  *) exit 1 ;;\nesac\n",
        )
        .expect("write fake grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        let env = SetupProbeEnv::for_isolated_path(
            dir.clone(),
            dir.clone(),
            std::time::Duration::from_secs(5),
        );
        let check = GrokAdapter.probe(&env).await;
        assert!(check.installed);
        assert_eq!(check.state, "ok");
        assert_eq!(check.logged_in, Some(true));
        assert_eq!(check.message, "로그인됨");
        assert_eq!(check.version.as_deref(), Some("2.0.31"));

        let child_env = crate::model_discovery::ChildDiscoveryEnv {
            path: dir.display().to_string(),
            home: dir.clone(),
            user: None,
            extra: std::collections::BTreeMap::new(),
            remove: Vec::new(),
            subscription_only: false,
            clear_env: false,
        };
        let models = GrokAdapter
            .discover(&DiscoveryContext {
                bin_path: &bin,
                child_env: &child_env,
                extra_env: None,
            })
            .await
            .expect("models")
            .models;
        assert_eq!(models.len(), 2);

        let quota = GrokAdapter
            .probe_quota(&dir, &dir, Some(&dir.display().to_string()), None)
            .await;
        assert!(quota.is_none());

        let long_pad = "x".repeat(400);
        fs::write(
            &bin,
            format!("#!/bin/sh\necho 'token=sk-secret1234567890 {long_pad}' >&2\nexit 2\n"),
        )
        .expect("write warning fake grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        let warn_check = GrokAdapter.probe(&env).await;
        assert_eq!(warn_check.state, "warning");
        assert_eq!(warn_check.version, None);
        let detail = warn_check.detail.expect("detail");
        assert!(detail.contains("`grok whoami --format json` 종료 코드: 2"));
        assert!(!detail.contains("sk-secret1234567890"));
        let stderr_line = detail.lines().nth(1).expect("stderr line");
        assert!(stderr_line.len() <= 320);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn grok_external_mcp_respects_permission_boundaries_and_keeps_secrets_out_of_spawn() {
        let instructions = TurnInstructions::empty();
        let account_env = AccountRuntimeEnv::default();
        let mut headers = BTreeMap::new();
        headers.insert(
            "Authorization".to_string(),
            "Bearer grok-secret-token-xyz".to_string(),
        );
        let attachment = ExternalMcpAttachment {
            servers: vec![
                super::super::ExternalMcpServer {
                    install_id: "grok-ro".to_string(),
                    server_name: "grok-ro".to_string(),
                    display_name: "Grok RO".to_string(),
                    risk_tier: "read_only".to_string(),
                    discovered_tool_names: vec!["lucky_word".to_string()],
                    transport: super::super::ExternalMcpTransport::Http {
                        transport_kind: super::super::ExternalMcpHttpKind::Sse,
                        url: "http://127.0.0.1:9999/sse".to_string(),
                        headers: headers.clone(),
                        secret_header_keys: vec!["Authorization".to_string()],
                    },
                },
                super::super::ExternalMcpServer {
                    install_id: "grok-rw".to_string(),
                    server_name: "grok-rw".to_string(),
                    display_name: "Grok RW".to_string(),
                    risk_tier: "mutating_requires_approval".to_string(),
                    discovered_tool_names: vec!["write_note".to_string()],
                    transport: super::super::ExternalMcpTransport::Http {
                        transport_kind: super::super::ExternalMcpHttpKind::Sse,
                        url: "http://127.0.0.1:9998/sse".to_string(),
                        headers,
                        secret_header_keys: vec!["Authorization".to_string()],
                    },
                },
            ],
            mcp_config_path: None,
        };
        let launch_with = |isolation, permission| {
            let mut req = make_req(&instructions, &account_env, permission);
            req.isolation = isolation;
            req.external_mcp = Some(attachment.clone());
            match GrokAdapter.launch(&req) {
                TurnTransport::AcpSession { spawn, plan } => (spawn, plan),
                _ => panic!("expected AcpSession"),
            }
        };
        let (spawn, full) = launch_with(
            IsolationScope::Session,
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                false,
            ),
        );
        assert_eq!(full.external_mcp.as_ref().map(|e| e.servers.len()), Some(2));
        assert!(!format!("{:?}", spawn.args).contains("grok-secret-token-xyz"));
        assert!(!format!("{:?}", spawn.env).contains("grok-secret-token-xyz"));

        let (_, supervised) = launch_with(
            IsolationScope::Session,
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                false,
            ),
        );
        assert_eq!(
            supervised.external_mcp.as_ref().map(|e| e.servers.len()),
            Some(2)
        );

        let (_, unattended_sup) = launch_with(
            IsolationScope::Session,
            ResolvedPermission::from_parts(
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                true,
            ),
        );
        assert!(unattended_sup.external_mcp.is_none());

        for (isolation, permission) in [
            (
                IsolationScope::Session,
                ResolvedPermission::from_parts(
                    ToolProfile::ReadOnlyExplorer,
                    TurnPermissionPolicy::ReadOnly,
                    false,
                ),
            ),
            (
                IsolationScope::Session,
                ResolvedPermission::from_parts(
                    ToolProfile::NoTools,
                    TurnPermissionPolicy::FullBypass,
                    false,
                ),
            ),
            (
                IsolationScope::Session,
                ResolvedPermission::from_parts(
                    ToolProfile::WriteWorker,
                    TurnPermissionPolicy::UnattendedReject,
                    true,
                ),
            ),
            (
                IsolationScope::Bot,
                ResolvedPermission::from_parts(
                    ToolProfile::WriteWorker,
                    TurnPermissionPolicy::BotWorkspaceWrite,
                    false,
                ),
            ),
            (
                IsolationScope::AfWorker,
                ResolvedPermission::from_parts(
                    ToolProfile::WriteWorker,
                    TurnPermissionPolicy::FullBypass,
                    false,
                ),
            ),
        ] {
            let (_, blocked) = launch_with(isolation, permission);
            assert!(
                blocked.external_mcp.is_none(),
                "expected no external_mcp for {isolation:?} {permission:?}"
            );
        }
        assert_eq!(
            GrokAdapter::DESCRIPTOR.capabilities.mcp_sse,
            super::super::McpSseSupport::Native
        );
    }

    #[test]
    fn grok_descriptor_capabilities_and_login_payload_enforce_isolation() {
        let desc = &GrokAdapter::DESCRIPTOR;
        let caps = GrokAdapter::ACCOUNT_CAPABILITIES;
        assert!(caps.official_login);
        assert!(caps.identity_verification);
        assert!(caps.isolated_multi_profile);
        assert!(caps.individual_logout);
        assert!(caps.concurrent_multi_account);
        assert!(caps.per_account_usage_source);
        assert!(caps.latest_version_check);
        assert!(!caps.opt_in_auto_update);
        assert_eq!(
            crate::providers::validate_account_descriptor_invariants(desc, caps),
            Ok(())
        );
        assert_eq!(desc.quota_refresh, QuotaRefreshPolicy::ManualOnly);
        assert!(desc.setup.remote_login_args.is_empty());
        assert_eq!(
            desc.setup.remote_login_interaction,
            Some(af_protocol::provider_login::ProviderLoginInteraction::HostTerminal)
        );
        let blocked = desc.config_root.expect("config root").blocked_files;
        assert!(blocked.contains(&"auth.json"));
        assert!(blocked.contains(&"mcp_credentials.json"));
        assert!(blocked.contains(&"auth-xai-subscription-token.json"));
        assert!(
            desc.account_env
                .subscription_env_removals
                .contains(&"GROK_CODE_XAI_API_KEY")
        );

        let data_dir = Path::new("/tmp").join(format!(
            "af-g-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        let profile_a = data_dir.join("profiles/a");
        fs::create_dir_all(&profile_a).expect("mkdir profile_a");
        let payload = GrokAdapter
            .build_login_command_payload("acc-a", &data_dir, Some(&profile_a))
            .expect("isolated login payload");
        assert_eq!(payload["env"]["GROK_HOME"], profile_a.display().to_string());
        let env_remove = payload["envRemove"].as_array().expect("envRemove");
        assert!(env_remove.iter().any(|v| v == "XAI_API_KEY"));
        assert!(env_remove.iter().any(|v| v == "GROK_API_KEY"));
        assert!(env_remove.iter().any(|v| v == "GROK_CODE_XAI_API_KEY"));
        let expected_sock = profile_a.join("leader.sock").display().to_string();
        let argv = payload["argv"].as_array().expect("argv");
        assert!(
            argv.windows(2)
                .any(|w| w[0] == "--leader-socket" && w[1] == expected_sock)
        );
        let cmd = payload["command"].as_str().expect("command");
        assert!(cmd.contains("GROK_HOME="));
        assert!(cmd.contains("--leader-socket"));
        assert!(cmd.contains("-u GROK_CODE_XAI_API_KEY"));

        let host_payload = GrokAdapter
            .build_login_command_payload("host:grok", &data_dir, None)
            .expect("host login payload");
        assert_eq!(host_payload["env"], json!({}));
        assert!(
            !host_payload["command"]
                .as_str()
                .expect("command")
                .contains("GROK_HOME=")
        );

        let host_grok = resolve_user_home_dir(&data_dir).join(".grok");
        assert!(
            GrokAdapter
                .build_login_command_payload("acc-bad", &data_dir, Some(&host_grok))
                .is_none()
        );

        let long_a = data_dir.join(format!("nested/{}/a", "segment-".repeat(14)));
        let long_b = data_dir.join(format!("nested/{}/b", "segment-".repeat(14)));
        fs::create_dir_all(&long_a).expect("mkdir long_a");
        fs::create_dir_all(&long_b).expect("mkdir long_b");
        assert!(long_a.join("leader.sock").to_string_lossy().len() > GROK_MAX_UNIX_SOCKET_LEN);
        let sock_a = grok_leader_socket_arg(&long_a).expect("short sock_a");
        let sock_b = grok_leader_socket_arg(&long_b).expect("short sock_b");
        assert!(sock_a.len() <= GROK_MAX_UNIX_SOCKET_LEN);
        assert!(sock_b.len() <= GROK_MAX_UNIX_SOCKET_LEN);
        assert_ne!(sock_a, sock_b);
        assert_eq!(grok_leader_socket_arg(&long_a).expect("stable"), sock_a);
        let long_payload = GrokAdapter
            .build_login_command_payload("acc-long", &data_dir, Some(&long_a))
            .expect("long login payload");
        let long_argv = long_payload["argv"].as_array().expect("long argv");
        assert!(
            long_argv
                .windows(2)
                .any(|w| w[0] == "--leader-socket" && w[1] == sock_a)
        );
        let _ = fs::remove_dir_all(&data_dir);
    }

    #[test]
    fn grok_whoami_json_parser_handles_verified_unauthenticated_api_key_and_missing_identity() {
        let unauth = r#"{"status":"unauthenticated","isAuthenticated":false,"hasAccessToken":false,"hasRefreshToken":false,"message":"Not logged in"}"#;
        let parsed_unauth = parse_grok_whoami_json(unauth).expect("unauth json");
        assert!(!parsed_unauth.authenticated);
        assert!(!parsed_unauth.api_key_auth);

        let authed = r#"{"status":"authenticated","isAuthenticated":true,"userId":"usr-1","email":"Dev@Example.com","orgId":"ORG-1"}"#;
        let parsed_authed = parse_grok_whoami_json(authed).expect("authed json");
        assert!(parsed_authed.authenticated);
        assert_eq!(parsed_authed.account_id.as_deref(), Some("usr-1"));
        assert_eq!(parsed_authed.email.as_deref(), Some("Dev@Example.com"));
        assert_eq!(parsed_authed.org_id.as_deref(), Some("org-1"));

        let api_key = r#"{"status":"authenticated","isAuthenticated":true,"authMethod":"api_key","email":"dev@example.com"}"#;
        let parsed_api_key = parse_grok_whoami_json(api_key).expect("api_key json");
        assert!(parsed_api_key.authenticated);
        assert!(parsed_api_key.api_key_auth);

        let no_id = r#"{"status":"authenticated","isAuthenticated":true}"#;
        let parsed_no_id = parse_grok_whoami_json(no_id).expect("no_id json");
        assert!(parsed_no_id.authenticated);
        assert!(parsed_no_id.account_id.is_none());
        assert!(parsed_no_id.email.is_none());

        assert!(parse_grok_whoami_json("Not logged in").is_none());
    }

    #[tokio::test]
    async fn grok_isolated_accounts_support_concurrent_launch_dedup_logout_and_models_socket() {
        let root = Path::new("/tmp").join(format!(
            "af-g-{}",
            &uuid::Uuid::new_v4().simple().to_string()[..8]
        ));
        let bin_dir = root.join("bin");
        let prof_a = root.join("profiles/a");
        let prof_b = root.join("profiles/b");
        let prof_no_id = root.join("profiles/noid");
        let prof_api = root.join("profiles/api");
        let prof_dup = root.join("profiles/dup");
        let prof_sticky = root.join("profiles/sticky");
        let prof_long = root.join(format!("profiles/{}/long", "segment-".repeat(14)));
        for dir in [
            &bin_dir,
            &prof_a,
            &prof_b,
            &prof_no_id,
            &prof_api,
            &prof_dup,
            &prof_sticky,
            &prof_long,
        ] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::write(
            prof_a.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true,"userId":"u-a","email":"a@example.com","orgId":"org-a"}"#,
        )
        .expect("write a");
        fs::write(
            prof_b.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true,"userId":"u-b","email":"b@example.com","orgId":"org-b"}"#,
        )
        .expect("write b");
        fs::write(
            prof_dup.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true,"userId":"u-a","email":"a@example.com","orgId":"org-a"}"#,
        )
        .expect("write dup");
        fs::write(
            prof_no_id.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true}"#,
        )
        .expect("write noid");
        fs::write(
            prof_api.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true,"authMethod":"api_key","email":"api@example.com"}"#,
        )
        .expect("write api");
        fs::write(
            prof_sticky.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true,"userId":"u-s","email":"s@example.com","orgId":"org-s"}"#,
        )
        .expect("write sticky");
        fs::write(prof_sticky.join("sticky-logout"), "keep").expect("write sticky marker");
        fs::write(
            prof_long.join("auth.json"),
            r#"{"status":"authenticated","isAuthenticated":true,"userId":"u-l","email":"l@example.com","orgId":"org-l"}"#,
        )
        .expect("write long");

        let bin = bin_dir.join("grok");
        let script = r#"#!/bin/sh
PATH="/usr/bin:/bin:$PATH"
if [ -n "$XAI_API_KEY" ] || [ -n "$GROK_API_KEY" ] || [ -n "$GROK_CODE_XAI_API_KEY" ]; then
  echo 'leaked api key env' >&2
  exit 9
fi
AUTH_FILE="$GROK_HOME/auth.json"
case "$1" in
  whoami)
    if [ ! -f "$AUTH_FILE" ]; then
      printf '{"status":"unauthenticated","isAuthenticated":false,"hasAccessToken":false,"hasRefreshToken":false,"message":"Not logged in"}\n'
      exit 0
    fi
    cat "$AUTH_FILE"
    printf '\n'
    ;;
  logout)
    if [ -f "$GROK_HOME/sticky-logout" ]; then
      exit 0
    fi
    rm -f "$AUTH_FILE"
    ;;
  models)
    if [ "$2" != "--leader-socket" ] || [ -z "$3" ]; then
      echo 'missing leader-socket' >&2
      exit 4
    fi
    printf 'Available models:\n* grok-4.7 (default)\n'
    ;;
  usage)
    exit 1
    ;;
  *)
    exit 1
    ;;
esac
"#;
        fs::write(&bin, script).expect("write fake grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");

        let probe_env = SetupProbeEnv::for_isolated_path(
            bin_dir.clone(),
            root.clone(),
            std::time::Duration::from_secs(5),
        );
        let acc_a = json!({"id":"acc-a","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_a.display().to_string(),"enabled":true});
        let acc_b = json!({"id":"acc-b","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_b.display().to_string(),"enabled":true});
        let acc_dup = json!({"id":"acc-dup","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_dup.display().to_string(),"enabled":true});
        let acc_no_id = json!({"id":"acc-noid","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_no_id.display().to_string(),"enabled":true});
        let acc_api = json!({"id":"acc-api","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_api.display().to_string(),"enabled":true});
        let acc_sticky = json!({"id":"acc-sticky","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_sticky.display().to_string(),"enabled":true});
        let acc_long = json!({"id":"acc-long","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"isolated_dir","profileDir":prof_long.display().to_string(),"enabled":true});
        let acc_host = json!({"id":"acc-host","providerKind":"grok","authMode":"subscription_cli","profileIsolation":"host_default","enabled":true});

        let out_a = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-a",
                account: &acc_a,
                profile_dir: Some(&prof_a),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        let out_b = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-b",
                account: &acc_b,
                profile_dir: Some(&prof_b),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        let out_dup = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-dup",
                account: &acc_dup,
                profile_dir: Some(&prof_dup),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(out_a.verification_state, AccountVerificationState::Verified);
        assert_eq!(
            out_a.isolation_status,
            AccountIsolationStatus::IsolatedVerified
        );
        assert_eq!(out_b.verification_state, AccountVerificationState::Verified);
        assert_ne!(out_a.identity_subject, out_b.identity_subject);
        assert_eq!(out_a.identity_subject, out_dup.identity_subject);

        let snap_a = out_a.snapshot.as_ref().expect("snap_a");
        assert_eq!(snap_a.quota_status, None);

        let out_long = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-long",
                account: &acc_long,
                profile_dir: Some(&prof_long),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(
            out_long.verification_state,
            AccountVerificationState::Verified
        );
        assert_eq!(
            out_long.isolation_status,
            AccountIsolationStatus::IsolatedVerified
        );

        let existing = [
            crate::account_auth_runtime::AccountIdentityClaim {
                account_id: "acc-a",
                provider_kind: "grok",
                subject: out_a.identity_subject.as_deref(),
                org: out_a.identity_org.as_deref(),
            },
            crate::account_auth_runtime::AccountIdentityClaim {
                account_id: "acc-b",
                provider_kind: "grok",
                subject: out_b.identity_subject.as_deref(),
                org: out_b.identity_org.as_deref(),
            },
        ];
        let dup = crate::account_auth_runtime::find_duplicate_account_identity(
            &existing,
            "acc-dup",
            "grok",
            out_dup.identity_subject.as_deref(),
            out_dup.identity_org.as_deref(),
        )
        .expect("duplicate identity must be detected");
        assert_eq!(dup.existing_account_id, "acc-a");

        let out_no_id = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-noid",
                account: &acc_no_id,
                profile_dir: Some(&prof_no_id),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(
            out_no_id.verification_state,
            AccountVerificationState::Unverified
        );
        assert!(out_no_id.identity_subject.is_none());

        let out_api = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-api",
                account: &acc_api,
                profile_dir: Some(&prof_api),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(
            out_api.verification_state,
            AccountVerificationState::Unverified
        );

        let host_grok = root.join(".grok");
        let out_host_path = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-bad",
                account: &acc_a,
                profile_dir: Some(&host_grok),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(
            out_host_path.verification_state,
            AccountVerificationState::Unverified
        );
        assert_eq!(
            out_host_path.isolation_status,
            AccountIsolationStatus::HostShared
        );

        let (env_a, remove_a) = grok_account_cmd_env(&root, Some(&prof_a));
        let (env_b, remove_b) = grok_account_cmd_env(&root, Some(&prof_b));
        let rt_a = AccountRuntimeEnv {
            env: env_a,
            env_remove: remove_a,
            ..AccountRuntimeEnv::default()
        };
        let rt_b = AccountRuntimeEnv {
            env: env_b,
            env_remove: remove_b,
            ..AccountRuntimeEnv::default()
        };
        let instructions = TurnInstructions::for_test(None);
        let perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            false,
        );
        let transport_a = GrokAdapter.launch(&make_req(&instructions, &rt_a, perm));
        let spec_a = transport_a.spawn_spec();
        let transport_b = GrokAdapter.launch(&make_req(&instructions, &rt_b, perm));
        let spec_b = transport_b.spawn_spec();
        assert_eq!(
            spec_a.env.get(GROK_HOME_ENV),
            Some(&prof_a.display().to_string())
        );
        assert_eq!(
            spec_b.env.get(GROK_HOME_ENV),
            Some(&prof_b.display().to_string())
        );
        assert!(
            spec_a
                .env_remove
                .iter()
                .any(|k| k == "GROK_CODE_XAI_API_KEY")
        );
        for spec in [spec_a, spec_b] {
            assert!(spec.args.iter().any(|a| a == "--no-leader"));
        }

        let bad_rt = AccountRuntimeEnv {
            env: BTreeMap::from([(GROK_HOME_ENV.to_string(), "/tmp/bad\0dir".to_string())]),
            env_remove: Vec::new(),
            ..AccountRuntimeEnv::default()
        };
        assert!(matches!(
            GrokAdapter.checked_launch(&make_req(&instructions, &bad_rt, perm)),
            Err(ProviderError::IsolationRejected {
                code: "grok_home_invalid",
                ..
            })
        ));

        let (env_long, remove_long) = grok_account_cmd_env(&root, Some(&prof_long));
        let rt_long = AccountRuntimeEnv {
            env: env_long.clone(),
            env_remove: remove_long,
            ..AccountRuntimeEnv::default()
        };
        GrokAdapter
            .checked_launch(&make_req(&instructions, &rt_long, perm))
            .expect("long checked launch");

        let child_env_a = crate::model_discovery::ChildDiscoveryEnv {
            path: bin_dir.display().to_string(),
            home: root.clone(),
            user: None,
            extra: env_long,
            remove: Vec::new(),
            subscription_only: true,
            clear_env: false,
        };
        let models_long = GrokAdapter
            .discover(&DiscoveryContext {
                bin_path: &bin,
                child_env: &child_env_a,
                extra_env: None,
            })
            .await
            .expect("models with leader socket")
            .models;
        assert_eq!(models_long.len(), 1);

        assert!(
            GrokAdapter
                .probe_quota(
                    &root,
                    &root,
                    Some(&bin_dir.display().to_string()),
                    Some(&acc_a),
                )
                .await
                .is_none()
        );
        assert!(
            GrokAdapter
                .probe_quota(
                    &root,
                    &root,
                    Some(&bin_dir.display().to_string()),
                    Some(&acc_b),
                )
                .await
                .is_none()
        );

        let selected = crate::account_selection::select_active_account_for_provider_with_fallback(
            &[acc_a.clone(), acc_b.clone()],
            "grok",
            Some("acc-b"),
            false,
            GrokAdapter::ACCOUNT_CAPABILITIES,
        )
        .expect("selected acc-b");
        assert_eq!(selected["id"], "acc-b");

        let dummy_guard = crate::providers::AccountLogoutGuard::none();
        let host_logout = GrokAdapter
            .logout_account_for_route(&RouteAccountLogoutRequest {
                data_dir: &root,
                account_id: "acc-host",
                account: &acc_host,
                isolated: false,
                profile_dir: None,
                probe_env: &probe_env,
                guard: &dummy_guard,
            })
            .await;
        assert!(matches!(
            host_logout,
            RouteAccountLogoutOutcome::Unsupported(_)
        ));

        let sticky_logout = GrokAdapter
            .logout_account_for_route(&RouteAccountLogoutRequest {
                data_dir: &root,
                account_id: "acc-sticky",
                account: &acc_sticky,
                isolated: true,
                profile_dir: Some(&prof_sticky),
                probe_env: &probe_env,
                guard: &dummy_guard,
            })
            .await;
        assert!(matches!(
            sticky_logout,
            RouteAccountLogoutOutcome::Failed {
                code: "account_logout_failed",
                ..
            }
        ));
        assert!(prof_sticky.join("auth.json").exists());

        let logout_a = GrokAdapter
            .logout_account_for_route(&RouteAccountLogoutRequest {
                data_dir: &root,
                account_id: "acc-a",
                account: &acc_a,
                isolated: true,
                profile_dir: Some(&prof_a),
                probe_env: &probe_env,
                guard: &dummy_guard,
            })
            .await;
        assert!(matches!(
            logout_a,
            RouteAccountLogoutOutcome::LoggedOut { .. }
        ));
        assert!(!prof_a.join("auth.json").exists());
        assert!(prof_b.join("auth.json").exists());

        let after_logout_a = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-a",
                account: &acc_a,
                profile_dir: Some(&prof_a),
                auth_generation: 2,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(
            after_logout_a.verification_state,
            AccountVerificationState::NeedsLogin
        );

        let after_logout_b = GrokAdapter
            .probe_account_identity(&AccountIdentityProbeContext {
                data_dir: &root,
                account_id: "acc-b",
                account: &acc_b,
                profile_dir: Some(&prof_b),
                auth_generation: 1,
                probe_env: &probe_env,
            })
            .await;
        assert_eq!(
            after_logout_b.verification_state,
            AccountVerificationState::Verified
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn grok_no_tools_one_shot_strips_resume_and_external_mcp() {
        let caps = GrokAdapter::DESCRIPTOR.capabilities;
        assert!(caps.text_only_one_shot);
        assert!(caps.display_only_text.is_none());
        assert_eq!(
            SupportedProvider::Grok.text_only_one_shot_effort(),
            Some("low")
        );

        let instructions = TurnInstructions::for_test(Some("title"));
        let env = AccountRuntimeEnv::default();
        let attachment = ExternalMcpAttachment {
            servers: vec![crate::providers::ExternalMcpServer {
                install_id: "ext-1".to_string(),
                server_name: "ext-1".to_string(),
                display_name: "External".to_string(),
                risk_tier: "read_only".to_string(),
                discovered_tool_names: vec!["lookup".to_string()],
                transport: crate::providers::ExternalMcpTransport::Http {
                    transport_kind: crate::providers::ExternalMcpHttpKind::StreamableHttp,
                    url: "http://127.0.0.1:9999/mcp".to_string(),
                    headers: BTreeMap::new(),
                    secret_header_keys: Vec::new(),
                },
            }],
            mcp_config_path: Some(PathBuf::from("/tmp/ext.json")),
        };
        for policy in [
            TurnPermissionPolicy::UnattendedReject,
            TurnPermissionPolicy::ReadOnly,
        ] {
            let mut req = make_req(
                &instructions,
                &env,
                ResolvedPermission::from_parts(ToolProfile::NoTools, policy, true),
            );
            req.resume_token = Some("sid-should-drop");
            req.external_mcp = Some(attachment.clone());
            let TurnTransport::AcpSession { spawn, plan } = GrokAdapter.launch(&req) else {
                panic!("Grok must run over ACP");
            };
            assert!(plan.resume_session_id.is_none(), "{policy:?}");
            assert!(plan.external_mcp.is_none(), "{policy:?}");
            assert!(
                spawn.args.windows(2).any(|w| w == ["--deny", "*"]),
                "{policy:?}"
            );
            assert!(
                spawn.args.iter().any(|a| a == "--disable-web-search"),
                "{policy:?}"
            );
            assert!(
                spawn.args.iter().any(|a| a == "--no-subagents"),
                "{policy:?}"
            );
            assert_eq!(
                spawn.env.get("GROK_WORKFLOWS").map(String::as_str),
                Some("0")
            );
            assert_eq!(
                spawn
                    .env
                    .get("GROK_CLAUDE_MCPS_ENABLED")
                    .map(String::as_str),
                Some("false")
            );
            assert_eq!(
                spawn
                    .env
                    .get("GROK_CURSOR_MCPS_ENABLED")
                    .map(String::as_str),
                Some("false")
            );
            let AcpDialect::Grok { asks_user, .. } = plan.dialect else {
                panic!("expected Grok dialect");
            };
            assert!(!asks_user, "{policy:?}");
        }
    }

    #[tokio::test]
    async fn grok_discover_uses_acp_when_available_and_falls_back_to_models() {
        let dir = std::env::temp_dir().join(format!("af-grok-acp-disc-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("mkdir");
        let bin = dir.join("grok");
        let prompt_log = dir.join("prompt-called.log");
        let script = format!(
            concat!(
                "#!/bin/sh\n",
                "[ \"$GROK_DISABLE_AUTO_UPDATE:$GROK_CLAUDE_MCPS_ENABLED:$GROK_CURSOR_MCPS_ENABLED\" = 1:false:false ] || exit 3\n",
                "if [ \"$4\" = agent ] && [ \"$6\" = stdio ]; then\n",
                "  while IFS= read -r line; do\n",
                "    case \"$line\" in\n",
                "      *'\"method\":\"initialize\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}' ;;\n",
                "      *'\"method\":\"session/new\"'*) printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"models\":{{\"currentModelId\":\"grok-4.7\",\"availableModels\":[{{\"modelId\":\"grok-4.7\",\"name\":\"Grok 4.7\",\"description\":null,\"_meta\":{{\"supportsReasoningEffort\":true,\"reasoningEfforts\":[{{\"id\":\"low\",\"value\":\"low\",\"description\":null,\"default\":false}},{{\"id\":\"high\",\"value\":\"high\",\"description\":null,\"default\":true}}],\"reasoningEffort\":\"high\"}}}}]}}}}}}' ;;\n",
                "      *'\"method\":\"session/prompt\"'*) echo called > '{}' ;;\n",
                "    esac\n",
                "  done\n",
                "  exit 0\n",
                "fi\n",
                "exit 1\n"
            ),
            prompt_log.display()
        );
        fs::write(&bin, script).expect("write acp fake grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        let child_env = crate::model_discovery::ChildDiscoveryEnv {
            path: dir.display().to_string(),
            home: dir.clone(),
            user: None,
            extra: std::collections::BTreeMap::new(),
            remove: Vec::new(),
            subscription_only: false,
            clear_env: false,
        };
        let models = GrokAdapter
            .discover(&DiscoveryContext {
                bin_path: &bin,
                child_env: &child_env,
                extra_env: None,
            })
            .await
            .expect("acp models")
            .models;
        assert!(!prompt_log.exists());
        assert_eq!(models.len(), 1);
        assert_eq!(models[0]["id"], "grok-4.7");
        assert_eq!(models[0]["efforts"], json!(["low", "high"]));
        assert_eq!(models[0]["defaultEffort"], "high");

        let fallback_script = "#!/bin/sh\n[ \"$GROK_DISABLE_AUTO_UPDATE:$GROK_CLAUDE_MCPS_ENABLED:$GROK_CURSOR_MCPS_ENABLED\" = 1:false:false ] || exit 3\nif [ \"$1\" = models ]; then\n  printf 'Available models:\\n* grok-4.7 (default)\\n- grok-4.6\\n'\n  exit 0\nfi\nexit 1\n";
        fs::write(&bin, fallback_script).expect("write fallback fake grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        let fallback_models = GrokAdapter
            .discover(&DiscoveryContext {
                bin_path: &bin,
                child_env: &child_env,
                extra_env: None,
            })
            .await
            .expect("fallback models")
            .models;
        assert_eq!(fallback_models.len(), 2);
        assert_eq!(fallback_models[0]["efforts"], json!([]));
        assert_eq!(fallback_models[0]["defaultEffort"], Value::Null);
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn setup_probe_parses_json_whoami_and_rejects_api_key_auth() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("af-grok-setup-probe-{}", uuid::Uuid::new_v4()));
        let bin_dir = dir.join("bin");
        let home_dir = dir.join("home");
        fs::create_dir_all(&bin_dir).expect("mkdir bin");
        fs::create_dir_all(&home_dir).expect("mkdir home");
        let bin = bin_dir.join("grok");
        let env = SetupProbeEnv::for_isolated_path(bin_dir, home_dir, Duration::from_secs(5));

        fs::write(
            &bin,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'grok 0.5.0'; exit 0; fi\nif [ \"$1\" = \"whoami\" ] && [ \"$2\" = \"--format\" ] && [ \"$3\" = \"json\" ]; then echo '{\"isAuthenticated\":true,\"authMethod\":\"oauth\",\"email\":\"user@example.com\"}'; exit 0; fi\nexit 1\n",
        )
        .expect("write ok grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod ok grok");
        let ok = GrokAdapter.probe(&env).await;
        assert!(ok.installed);
        assert_eq!(ok.state, "ok");
        assert_eq!(ok.logged_in, Some(true));
        assert_eq!(ok.account.as_deref(), Some("user@example.com"));
        assert_eq!(ok.version.as_deref(), Some("0.5.0"));

        fs::write(
            &bin,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'grok 0.5.0'; exit 0; fi\necho '{\"isAuthenticated\":true,\"authMethod\":\"api_key\"}'\n",
        )
        .expect("write api_key grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod api_key grok");
        let api_key = GrokAdapter.probe(&env).await;
        assert!(api_key.installed);
        assert_eq!(api_key.state, "warning");
        assert_eq!(api_key.logged_in, Some(false));
        assert_eq!(api_key.auth_method.as_deref(), Some("api_key"));

        fs::write(
            &bin,
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo 'grok 0.5.0'; exit 0; fi\necho '{\"isAuthenticated\":false}'\n",
        )
        .expect("write unauth grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod unauth grok");
        let unauth = GrokAdapter.probe(&env).await;
        assert!(unauth.installed);
        assert_eq!(unauth.state, "missing");
        assert_eq!(unauth.logged_in, Some(false));

        let _ = fs::remove_dir_all(&dir);
    }
}
