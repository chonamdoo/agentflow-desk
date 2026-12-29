use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use af_protocol::pm_delegation::OrchestrationCapability;
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};
use serde_json::{Value, json};

use crate::cli_turn_types::{CliRateLimitWindow, ToolProfile, TurnPermissionPolicy};
use crate::model_discovery::{
    DISCOVERY_TIMEOUT, apply_child_discovery_env, resolve_discovery_binary,
};
use crate::providers::drivers::{frame_prompt, is_safe_effort_token};
use crate::providers::login_dirs::{LoginDenyRun, LoginDirGuard, LoginDirRule};
use crate::providers::{
    AccountEnvSpec, ApiKeyEnv, BotRouting, Capabilities, CliUpdateSpec, ConfigRootSpec,
    DiscoveryContext, InstallHint, InstructionChannel, InstructionPolicy, LoginVerification,
    ModelDiscoverer, ModelOrchestrationQuery, ModelPolicy, ModelRefreshPolicy,
    OrchestrationTransport, PermissionMapping, ProcessSpec, ProfileDirEnv, ProviderAdapter,
    ProviderDescriptor, QuotaProbe, QuotaRefreshPolicy, ReadOnlySupport, ResolvedPermission,
    SetupProbe, SetupSpec, SkillSpec, StartupTimeout, StreamDialect, StructuredProgressSupport,
    SubscriptionGuard, SupportedProvider, TurnLauncher, TurnOutput, TurnRequest, TurnSpec,
    TurnTransport, VisualDecisionSupport,
};
use crate::setup_status::{
    SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms, fix_cmd, format_run_detail,
    locate_provider_binary, run_cli_command,
};

pub struct GrokAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Grok.registration();
const NO_TOOLS_ALLOWLIST: &str = "";
const READ_ONLY_ALLOWLIST: &str = "read_file,grep,list_dir";
const MCP_DISALLOWED_TOOLS: &str = "CallMcpTool,GetMcpTools,FetchMcpResource,ListMcpResources";
const LOGIN_DIR_DENY_TOOLS: [&str; 5] = ["Read", "Glob", "Grep", "Edit", "Write"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokPermissionPlan {
    pub permission_mode: &'static str,
    pub sandbox_enabled: bool,
    pub allowed_tools: Option<&'static str>,
    pub disable_web_search: bool,
    pub no_subagents: bool,
    pub disable_mcp: bool,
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

pub(crate) fn deny_login_dirs(args: &mut Vec<String>, run: &LoginDenyRun<'_>) -> bool {
    let insert_at = args
        .iter()
        .rposition(|arg| arg == "-p")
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
    const RUNTIME_SAFE_ARGS: &'static [super::runtime_settings::AllowedArgRule] = &[
        super::runtime_settings::AllowedArgRule::Bool("--verbose"),
        super::runtime_settings::AllowedArgRule::Bool("--disable-web-search"),
        super::runtime_settings::AllowedArgRule::Bool("--no-subagents"),
    ];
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
            reports_compaction: false,
            session_self_read_root_files: &[],
            bot_self_read_root_files: &[],
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::BackgroundStale,
            reasoning_effort: true,
            strict_live_effort_validation: false,
            visual_decision: VisualDecisionSupport::Unsupported,
        },
        quota_refresh: QuotaRefreshPolicy::AutomaticProbe,
        limit_scope: REGISTRATION.limit_scope,
        min_usage_interval_secs: crate::account_auth_runtime::DEFAULT_USAGE_MIN_INTERVAL_SECS,
        cli_sync: None,
        config_root: Some(ConfigRootSpec {
            dir: ".grok",
            blocked_files: &["auth.json", "credentials.json", "mcp_credentials.json"],
            write_root: ConfigWriteRoot::Home,
        }),
        login_store: None,
        login_dir_rule: LoginDirRule::ArgvWithWrapper(deny_login_dirs),
        account_env: AccountEnvSpec {
            profile_dir: ProfileDirEnv::Custom("GROK_HOME"),
            isolated_extra_env: &[],
            subscription_env_removals: &["XAI_API_KEY", "GROK_API_KEY"],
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
            output: TurnOutput::Stream(StreamDialect::ClaudeStreamJson),
        },
        capabilities: Capabilities {
            room_routing: BotRouting::ResponseTags,
            bot_routing: BotRouting::ResponseTags,
            auto_fallback: false,
            auto_fallback_priority: None,
            af_coding_delegation: false,
            text_only_one_shot: false,
            supports_isolated_bot_resume: REGISTRATION.supports_isolated_bot_resume,
            supports_session_continuation: true,
            read_only: ReadOnlySupport::Native,
            usage_mode: REGISTRATION.usage_mode,
            usage_tokens: REGISTRATION.usage_tokens,
            live_todo_stream: StructuredProgressSupport::Unsupported,
            live_subagent_stream: StructuredProgressSupport::Unsupported,
            live_tool_approval: false,
            interactive_question: false,
            subagents: false,
            fork_handoff: true,
            images: false,
            plan_mode: false,
            subagent_stop: false,
            history_hide: false,
            hooks: false,
            skill_switches: false,
            mcp_sse: false,
            forbids_supervised_mutating_mcp: false,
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
        _query: &ModelOrchestrationQuery<'_>,
    ) -> OrchestrationCapability {
        OrchestrationCapability::UNKNOWN_FAIL_CLOSED
    }
}

impl PermissionMapping for GrokAdapter {
    type Plan = GrokPermissionPlan;

    fn permission_plan(&self, permission: ResolvedPermission) -> Self::Plan {
        let allowed_tools = if permission.profile() == ToolProfile::NoTools
            || permission.policy() == TurnPermissionPolicy::UnattendedReject
        {
            Some(NO_TOOLS_ALLOWLIST)
        } else if permission.profile() == ToolProfile::ReadOnlyExplorer
            || permission.policy() == TurnPermissionPolicy::ReadOnly
        {
            Some(READ_ONLY_ALLOWLIST)
        } else {
            None
        };
        let restricts_tools = allowed_tools.is_some();
        let rejects = permission.rejects_interactive_prompts();
        let permission_mode = match permission.policy() {
            TurnPermissionPolicy::ReadOnly => {
                if rejects {
                    "dontAsk"
                } else {
                    "plan"
                }
            }
            TurnPermissionPolicy::UnattendedReject => "dontAsk",
            TurnPermissionPolicy::Supervised => {
                if rejects {
                    "dontAsk"
                } else {
                    "default"
                }
            }
            TurnPermissionPolicy::WorkspaceAutoEdit | TurnPermissionPolicy::BotWorkspaceWrite => {
                if rejects {
                    "dontAsk"
                } else {
                    "acceptEdits"
                }
            }
            TurnPermissionPolicy::FullBypass => "bypassPermissions",
        };
        GrokPermissionPlan {
            permission_mode,
            sandbox_enabled: !cfg!(target_os = "macos"),
            allowed_tools,
            disable_web_search: restricts_tools,
            no_subagents: restricts_tools,
            disable_mcp: restricts_tools,
        }
    }
}

impl TurnLauncher for GrokAdapter {
    fn launch(&self, request: &TurnRequest<'_>) -> TurnTransport {
        let plan = self.permission_plan(request.permission);
        let clean_resume = request
            .resume_token
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let mut args = vec![
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--no-memory".to_string(),
            "--permission-mode".to_string(),
            plan.permission_mode.to_string(),
        ];
        let sandbox_value = if plan.sandbox_enabled {
            "enabled"
        } else {
            "disabled"
        };
        args.extend(["--sandbox".to_string(), sandbox_value.to_string()]);
        if let Some(tools) = plan.allowed_tools {
            args.extend(["--tools".to_string(), tools.to_string()]);
        }
        if plan.disable_mcp {
            args.extend([
                "--disallowed-tools".to_string(),
                MCP_DISALLOWED_TOOLS.to_string(),
                "--deny".to_string(),
                "MCPTool".to_string(),
            ]);
        }
        if plan.disable_web_search {
            args.push("--disable-web-search".to_string());
        }
        if plan.no_subagents {
            args.push("--no-subagents".to_string());
        }
        if let Some(model) = request
            .model
            .map(str::trim)
            .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"))
        {
            args.extend(["--model".to_string(), model.to_string()]);
        }
        if let Some(effort) = request
            .effort
            .map(str::trim)
            .filter(|e| !e.is_empty() && is_safe_effort_token(e))
        {
            args.extend(["--reasoning-effort".to_string(), effort.to_string()]);
        }
        if let Some(token) = clean_resume {
            args.extend(["--resume".to_string(), token.to_string()]);
        }
        if let Some(instructions) = request.instructions.as_deref() {
            args.extend(["--system-prompt".to_string(), instructions.to_string()]);
        }
        let handoff_context = request
            .handoff_context
            .map(str::trim)
            .filter(|context| !context.is_empty())
            .filter(|_| clean_resume.is_none());
        let prompt = frame_prompt(request.prompt, None, handoff_context);
        args.push("-p".to_string());
        TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                input: Some(prompt),
                args,
                env: request.account_env.env.clone(),
                env_remove: request.account_env.env_remove.clone(),
                login_guard: LoginDirGuard::for_turn(
                    SupportedProvider::Grok,
                    request.isolation,
                    true,
                ),
                settings_at: None,
            },
            dialect: StreamDialect::ClaudeStreamJson,
            startup_timeout: StartupTimeout::Standard,
            interactive_control: None,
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
    let mut out = Vec::new();
    for raw in stdout.lines() {
        let trimmed = raw.trim();
        let (is_marker_default, rest) = if let Some(after) = trimmed.strip_prefix('*') {
            (true, after.trim())
        } else if let Some(after) = trimmed.strip_prefix('-') {
            (false, after.trim())
        } else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let is_default = is_marker_default || rest.contains("(default)");
        let Some(id) = rest.split_whitespace().next() else {
            continue;
        };
        if id.is_empty()
            || !id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'/'))
        {
            continue;
        }
        out.push(json!({
            "id": id,
            "resolvedId": id,
            "displayName": id,
            "isDefault": is_default,
            "efforts": [],
        }));
    }
    out
}

pub fn parse_grok_usage_output(stdout: &str) -> Option<Vec<CliRateLimitWindow>> {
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
        let run = run_cli_command(&bin, &["whoami"], env).await;
        if run.timed_out {
            check.state = "warning".to_string();
            check.logged_in = None;
            check.message = format!(
                "{} 로그인 상태 확인 시간이 초과되었습니다",
                desc.setup.label
            );
            check.detail = Some(format_run_detail("grok whoami", &run));
            check.fix = Some(login);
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
                check.detail = Some(format_run_detail("grok whoami", &run));
            }
        }
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for GrokAdapter {
    async fn discover(&self, ctx: &DiscoveryContext<'_>) -> Result<Vec<Value>, String> {
        let mut cmd = crate::git_env::command_tokio_without_git_env(ctx.bin_path);
        cmd.arg("models")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        apply_child_discovery_env(&mut cmd, ctx.child_env);
        if let Some(extra) = ctx.extra_env {
            for (k, v) in extra {
                cmd.env(k, v);
            }
        }
        let output = tokio::time::timeout(DISCOVERY_TIMEOUT, cmd.output())
            .await
            .map_err(|_| "Grok model discovery timed out".to_string())?
            .map_err(|err| {
                format!(
                    "Failed to run grok models: {}",
                    af_redact::redact_sensitive_text(&err.to_string())
                )
            })?;
        if !output.status.success() {
            let stderr =
                af_redact::redact_sensitive_text(String::from_utf8_lossy(&output.stderr).trim());
            return Err(if stderr.is_empty() {
                "grok models failed".to_string()
            } else {
                stderr
            });
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        let models = parse_grok_models_output(&stdout);
        if models.is_empty() {
            return Err("grok models returned no usable models".to_string());
        }
        Ok(models)
    }
}

impl QuotaProbe for GrokAdapter {
    async fn probe_quota(
        &self,
        data_dir: &Path,
        home: &Path,
        env_path: Option<&str>,
        _account: Option<&Value>,
    ) -> Option<Vec<CliRateLimitWindow>> {
        let bin = resolve_discovery_binary(SupportedProvider::Grok, Some(home), env_path)?;
        let mut env = SetupProbeEnv::for_production(data_dir);
        env.home = home.to_path_buf();
        if let Some(path) = env_path {
            env.path = path.to_string();
        }
        let run = run_cli_command(&bin, &["usage"], &env).await;
        if run.timed_out || run.code != Some(0) {
            return None;
        }
        parse_grok_usage_output(&run.stdout)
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
        let adapter = GrokAdapter;
        let cases = [
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::ReadOnly,
                false,
                "plan",
                Some(READ_ONLY_ALLOWLIST),
                true,
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                false,
                "plan",
                Some(READ_ONLY_ALLOWLIST),
                true,
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                true,
                "dontAsk",
                Some(READ_ONLY_ALLOWLIST),
                true,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                true,
                "dontAsk",
                Some(NO_TOOLS_ALLOWLIST),
                true,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                false,
                "default",
                None,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                true,
                "dontAsk",
                None,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
                "acceptEdits",
                None,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                true,
                "dontAsk",
                None,
                false,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                false,
                "bypassPermissions",
                None,
                false,
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                false,
                "plan",
                Some(NO_TOOLS_ALLOWLIST),
                true,
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::FullBypass,
                false,
                "dontAsk",
                Some(NO_TOOLS_ALLOWLIST),
                true,
            ),
        ];
        for (profile, policy, unattended, mode, allowed_tools, restricts) in cases {
            let plan = adapter
                .permission_plan(ResolvedPermission::from_parts(profile, policy, unattended));
            assert_eq!(plan.permission_mode, mode);
            assert_eq!(plan.sandbox_enabled, !cfg!(target_os = "macos"));
            assert_eq!(
                plan.allowed_tools, allowed_tools,
                "{profile:?} {policy:?} unattended={unattended}"
            );
            assert_eq!(plan.disable_web_search, restricts);
            assert_eq!(plan.no_subagents, restricts);
            assert_eq!(plan.disable_mcp, restricts);
        }
    }

    #[test]
    fn grok_launcher_builds_expected_argv_and_denies_login_dirs() {
        let instructions = TurnInstructions::for_test(Some("-p"));
        let env = AccountRuntimeEnv::default();
        let perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            true,
        );
        let mut req = make_req(&instructions, &env, perm);
        req.model = Some("DEFAULT");
        req.resume_token = Some("sid-resume");
        req.handoff_context = Some("stale handoff");
        let transport = GrokAdapter.launch(&req);
        let spec = transport.spawn_spec();
        assert_eq!(spec.input.as_deref(), Some("hello"));
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--output-format", "stream-json"])
        );
        assert!(spec.args.iter().any(|a| a == "--no-memory"));
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--permission-mode", "dontAsk"])
        );
        let expected_sandbox = if cfg!(target_os = "macos") {
            "disabled"
        } else {
            "enabled"
        };
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--sandbox", expected_sandbox])
        );
        assert!(!spec.args.iter().any(|a| a == "--disallowed-tools"));
        assert!(!spec.args.windows(2).any(|w| w == ["--deny", "MCPTool"]));
        assert!(!spec.args.iter().any(|a| a == "--model"));
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--reasoning-effort", "high"])
        );
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--resume", "sid-resume"])
        );
        assert!(spec.args.windows(2).any(|w| w == ["--system-prompt", "-p"]));
        assert_eq!(spec.args.last().map(String::as_str), Some("-p"));

        for (profile, policy, expected_tools) in [
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                READ_ONLY_ALLOWLIST,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::ReadOnly,
                READ_ONLY_ALLOWLIST,
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::Supervised,
                NO_TOOLS_ALLOWLIST,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                NO_TOOLS_ALLOWLIST,
            ),
        ] {
            let restricted_transport = GrokAdapter.launch(&make_req(
                &instructions,
                &env,
                ResolvedPermission::from_parts(profile, policy, true),
            ));
            let restricted_spec = restricted_transport.spawn_spec();
            assert!(
                restricted_spec
                    .args
                    .windows(2)
                    .any(|w| w == ["--tools", expected_tools]),
                "{profile:?} {policy:?}"
            );
            assert!(
                restricted_spec
                    .args
                    .windows(2)
                    .any(|w| w == ["--disallowed-tools", MCP_DISALLOWED_TOOLS]),
                "{profile:?} {policy:?}"
            );
            assert!(
                restricted_spec
                    .args
                    .windows(2)
                    .any(|w| w == ["--deny", "MCPTool"]),
                "{profile:?} {policy:?}"
            );
            assert!(
                restricted_spec
                    .args
                    .iter()
                    .any(|a| a == "--disable-web-search"),
                "{profile:?} {policy:?}"
            );
            assert!(
                restricted_spec.args.iter().any(|a| a == "--no-subagents"),
                "{profile:?} {policy:?}"
            );
        }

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
        };
        assert!(deny_login_dirs(&mut args, &run));
        let sys_idx = args
            .iter()
            .position(|a| a == "--system-prompt")
            .expect("system prompt flag");
        assert_eq!(args.get(sys_idx + 1).map(String::as_str), Some("-p"));
        assert_eq!(args.last().map(String::as_str), Some("-p"));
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
        let mut args = vec!["-p".to_string()];
        let run = LoginDenyRun {
            dirs: &dirs,
            settings_at: None,
            env: &std::collections::BTreeMap::new(),
            env_remove: &[],
            inherits_env: false,
            cwd: Path::new("/tmp"),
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
        let models = parse_grok_models_output("* grok-4.7 (default)\n- grok-4.6\n");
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
            "#!/bin/sh\ncase \"$1\" in\n  whoami) echo 'Logged in as fake@example.com' ;;\n  models) printf '* grok-4.7 (default)\\n- grok-4.6\\n' ;;\n  usage) printf 'Plan: Pro\\nWeekly limit: 25%%\\nNext reset: 2027-01-01T00:00:00Z\\n' ;;\n  *) exit 1 ;;\nesac\n",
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

        let child_env = crate::model_discovery::ChildDiscoveryEnv {
            path: dir.display().to_string(),
            home: dir.clone(),
            user: None,
            extra: std::collections::BTreeMap::new(),
            remove: Vec::new(),
            subscription_only: false,
        };
        let models = GrokAdapter
            .discover(&DiscoveryContext {
                bin_path: &bin,
                child_env: &child_env,
                extra_env: None,
            })
            .await
            .expect("models");
        assert_eq!(models.len(), 2);

        let quota = GrokAdapter
            .probe_quota(&dir, &dir, Some(&dir.display().to_string()), None)
            .await
            .expect("quota");
        assert_eq!(quota[0].used_percent, Some(25.0));

        let long_pad = "x".repeat(400);
        fs::write(
            &bin,
            format!("#!/bin/sh\necho 'token=sk-secret1234567890 {long_pad}' >&2\nexit 2\n"),
        )
        .expect("write warning fake grok");
        fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod");
        let warn_check = GrokAdapter.probe(&env).await;
        assert_eq!(warn_check.state, "warning");
        let detail = warn_check.detail.expect("detail");
        assert!(detail.contains("`grok whoami` 종료 코드: 2"));
        assert!(!detail.contains("sk-secret1234567890"));
        let stderr_line = detail.lines().nth(1).expect("stderr line");
        assert!(stderr_line.len() <= 320);
        let _ = fs::remove_dir_all(&dir);
    }
}
