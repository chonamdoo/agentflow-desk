use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use af_protocol::pm_delegation::OrchestrationCapability;
use af_protocol::policy::ConfigWriteRoot;
use af_protocol::providers::{ProviderId, ProviderRegistration};
use serde_json::{Value, json};
use tokio::process::Command;

use crate::cli_turn_types::{CliRateLimitWindow, ToolProfile, TurnPermissionPolicy};
use crate::model_discovery::{DISCOVERY_TIMEOUT, apply_child_discovery_env};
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
    SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms, locate_provider_binary,
    run_cli_command,
};

pub struct GrokAdapter;

const REGISTRATION: &ProviderRegistration = ProviderId::Grok.registration();
const WRITE_DISALLOWED_TOOLS: &str = "Write,Edit,Bash";
const ALL_DISALLOWED_TOOLS: &str = "Read,Write,Edit,Bash,Glob,Grep";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrokPermissionPlan {
    pub permission_mode: &'static str,
    pub sandbox_enabled: bool,
    pub disallowed_tools: Option<&'static str>,
}

pub(crate) fn deny_login_dirs(args: &mut Vec<String>, run: &LoginDenyRun<'_>) -> bool {
    let insert_at = args
        .iter()
        .position(|arg| arg == "-p")
        .unwrap_or(args.len());
    let mut deny_args = Vec::new();
    for root in run.dirs.roots() {
        deny_args.push("--deny".to_string());
        deny_args.push(root.display().to_string());
    }
    if deny_args.is_empty() {
        return false;
    }
    args.splice(insert_at..insert_at, deny_args);
    true
}

impl ProviderAdapter for GrokAdapter {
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
                command: "grok update",
                docs_url: None,
            },
            login_command: "grok login",
            login_args: &["login"],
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
            blocked_files: &["auth.json", "credentials.json", "config.json"],
            write_root: ConfigWriteRoot::Home,
        }),
        login_store: None,
        login_dir_rule: LoginDirRule::Argv(deny_login_dirs),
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
        let disallowed_tools = match permission.profile() {
            ToolProfile::NoTools => Some(ALL_DISALLOWED_TOOLS),
            ToolProfile::ReadOnlyExplorer => Some(WRITE_DISALLOWED_TOOLS),
            ToolProfile::WriteWorker => None,
        };
        let rejects = permission.rejects_interactive_prompts();
        let (permission_mode, disallowed_tools) = match permission.policy() {
            TurnPermissionPolicy::ReadOnly => (
                if rejects { "dontAsk" } else { "plan" },
                Some(disallowed_tools.unwrap_or(WRITE_DISALLOWED_TOOLS)),
            ),
            TurnPermissionPolicy::UnattendedReject => (
                "dontAsk",
                Some(disallowed_tools.unwrap_or(WRITE_DISALLOWED_TOOLS)),
            ),
            TurnPermissionPolicy::Supervised => (
                if rejects { "dontAsk" } else { "default" },
                disallowed_tools,
            ),
            TurnPermissionPolicy::WorkspaceAutoEdit | TurnPermissionPolicy::BotWorkspaceWrite => (
                if rejects { "dontAsk" } else { "acceptEdits" },
                disallowed_tools,
            ),
            TurnPermissionPolicy::FullBypass => ("bypassPermissions", disallowed_tools),
        };
        GrokPermissionPlan {
            permission_mode,
            sandbox_enabled: true,
            disallowed_tools,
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
        if plan.sandbox_enabled {
            args.extend(["--sandbox".to_string(), "enabled".to_string()]);
        }
        if let Some(tools) = plan.disallowed_tools {
            args.extend(["--disallowed-tools".to_string(), tools.to_string()]);
        }
        if let Some(model) = request
            .model
            .map(str::trim)
            .filter(|m| !m.is_empty() && *m != "default")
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
        let prompt = frame_prompt(request.prompt, None, request.handoff_context);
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
) -> (&'static str, String) {
    let trimmed_out = stdout.trim();
    let lower_out = trimmed_out.to_ascii_lowercase();
    let lower_err = stderr.trim().to_ascii_lowercase();
    if code == Some(0) && lower_out.contains("logged in") {
        return ("ok", trimmed_out.to_string());
    }
    let combined = format!("{lower_out}\n{lower_err}");
    if combined.contains("not logged in")
        || combined.contains("login required")
        || combined.contains("grok login")
        || combined.contains("unauthenticated")
    {
        return ("needs_login", "Grok Build 로그인이 필요합니다".to_string());
    }
    if code == Some(0) && !trimmed_out.is_empty() {
        return ("unknown", trimmed_out.to_string());
    }
    ("unknown", "로그인 상태를 확인할 수 없습니다".to_string())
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
        let run = run_cli_command(&bin, &["whoami"], env).await;
        if run.timed_out {
            check.state = "unknown".to_string();
            check.message = "로그인 상태 확인 시간 초과".to_string();
        } else {
            let (state, message) = parse_grok_whoami_status(run.code, &run.stdout, &run.stderr);
            check.state = state.to_string();
            check.message = message;
        }
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for GrokAdapter {
    async fn discover(&self, ctx: &DiscoveryContext<'_>) -> Result<Vec<Value>, String> {
        let mut cmd = Command::new(ctx.bin_path);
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
            .map_err(|err| format!("Failed to run grok models: {err}"))?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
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
        let mut env = SetupProbeEnv::for_production(data_dir);
        env.home = home.to_path_buf();
        if let Some(path) = env_path {
            env.path = path.to_string();
        }
        let bin = crate::setup_status::find_executable(Self::DESCRIPTOR.binary_name, &env)?;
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
                Some(WRITE_DISALLOWED_TOOLS),
            ),
            (
                ToolProfile::ReadOnlyExplorer,
                TurnPermissionPolicy::ReadOnly,
                false,
                "plan",
                Some(WRITE_DISALLOWED_TOOLS),
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::UnattendedReject,
                true,
                "dontAsk",
                Some(ALL_DISALLOWED_TOOLS),
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                false,
                "default",
                None,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::Supervised,
                true,
                "dontAsk",
                None,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                false,
                "acceptEdits",
                None,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::WorkspaceAutoEdit,
                true,
                "dontAsk",
                None,
            ),
            (
                ToolProfile::WriteWorker,
                TurnPermissionPolicy::FullBypass,
                false,
                "bypassPermissions",
                None,
            ),
            (
                ToolProfile::NoTools,
                TurnPermissionPolicy::ReadOnly,
                false,
                "plan",
                Some(ALL_DISALLOWED_TOOLS),
            ),
        ];
        for (profile, policy, unattended, mode, disallowed) in cases {
            let plan = adapter
                .permission_plan(ResolvedPermission::from_parts(profile, policy, unattended));
            assert_eq!(plan.permission_mode, mode);
            assert!(plan.sandbox_enabled);
            assert_eq!(
                plan.disallowed_tools, disallowed,
                "{profile:?} {policy:?} unattended={unattended}"
            );
        }
    }

    #[test]
    fn grok_launcher_builds_expected_argv_and_denies_login_dirs() {
        let instructions = TurnInstructions::for_test(Some("system rules"));
        let env = AccountRuntimeEnv::default();
        let perm = ResolvedPermission::from_parts(
            ToolProfile::WriteWorker,
            TurnPermissionPolicy::Supervised,
            true,
        );
        let transport = GrokAdapter.launch(&make_req(&instructions, &env, perm));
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
        assert!(spec.args.windows(2).any(|w| w == ["--sandbox", "enabled"]));
        assert!(spec.args.windows(2).any(|w| w == ["--model", "grok-4.7"]));
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--reasoning-effort", "high"])
        );
        assert!(
            spec.args
                .windows(2)
                .any(|w| w == ["--system-prompt", "system rules"])
        );
        assert!(spec.args.iter().any(|a| a == "-p"));

        let data_dir = std::env::temp_dir().join(format!("af-grok-deny-{}", uuid::Uuid::new_v4()));
        let dirs = crate::providers::login_dirs::LoginDirs::for_data_dir(&data_dir);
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
        for root in dirs.roots() {
            assert!(
                args.windows(2)
                    .any(|w| w == ["--deny", &root.display().to_string()])
            );
        }
    }

    #[test]
    fn grok_parsers_handle_whoami_models_usage_and_stream_json() {
        assert_eq!(
            parse_grok_whoami_status(Some(0), "Logged in as dev@example.com\n", "").0,
            "ok"
        );
        assert_eq!(
            parse_grok_whoami_status(Some(1), "", "Not logged in").0,
            "needs_login"
        );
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
        let _ = fs::remove_dir_all(&dir);
    }
}
