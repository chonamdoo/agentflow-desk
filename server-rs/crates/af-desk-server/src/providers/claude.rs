use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use serde_json::{Map, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::model_discovery::{
    ChildDiscoveryEnv, DISCOVERY_TIMEOUT, apply_child_discovery_env, non_empty_str,
    read_json_line_matching, read_stderr_string, terminate_child,
};
use crate::providers::drivers::{
    frame_prompt, is_safe_effort_token, json_f64, json_i64, json_object_has_error_signal,
    non_empty_trimmed, parse_json_values_fwd,
};
use crate::providers::{
    AccountEnvSpec, ApiKeyEnv, BotRouting, Capabilities, CliSyncSpec, ConfigRootSpec,
    DiscoveryContext, InstallHint, InstructionChannel, InstructionPolicy, IsolationScope,
    LoginVerification, ModelDiscoverer, ModelPolicy, ModelRefreshPolicy, PermissionMapping,
    ProcessSpec, ProfileDirEnv, ProviderAdapter, ProviderDescriptor, QuotaProbe,
    QuotaRefreshPolicy, ResolvedPermission, SetupProbe, SetupSpec, StartupTimeout, StreamDialect,
    TurnLauncher, TurnRequest, TurnSpec, TurnTransport, UsageMode,
};
use crate::session_runner::{
    CliUsageSnapshot, ParsedCliOutput, ToolProfile, TurnPermissionPolicy,
    extract_claude_or_agy_tool_events,
};
use crate::setup_status::{
    LOGIN_EXPIRY_WARNING_DAYS, SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms,
    expires_within, find_executable, fix_cmd, format_run_detail, parse_claude_auth, parse_version,
    run_cli_command,
};

pub const CLAUDE_SESSION_ISOLATION_ARGS: &[&str] = &[
    "--strict-mcp-config",
    "--disable-slash-commands",
    "--no-chrome",
];

pub const CLAUDE_BOT_ISOLATION_ARGS: &[&str] =
    &["--setting-sources", "", "--no-session-persistence"];

pub const CLAUDE_SESSION_NOT_FOUND_SIGNATURES: &[&str] = &[];

pub fn matches_claude_session_not_found_signature(
    stdout: &str,
    stderr: &str,
    signatures: &[&str],
) -> bool {
    let stdout_trimmed = stdout.trim();
    let stderr_trimmed = stderr.trim();
    signatures.iter().any(|sig| {
        let needle = sig.trim();
        !needle.is_empty() && (stdout_trimmed == needle || stderr_trimmed == needle)
    })
}

/// Returns `true` when Claude CLI output indicates `--permission-mode auto` is unsupported or blocked by CLI version, plan, model, or org policy.
pub fn claude_rejected_auto_permission_mode(stdout: &str, stderr: &str) -> bool {
    let combined = format!("{stdout}\n{stderr}").to_ascii_lowercase();
    let mentions_auto_mode = (combined.contains("permission-mode")
        || combined.contains("permission mode")
        || combined.contains("auto mode")
        || combined.contains("auto-mode"))
        && combined.contains("auto");
    if !mentions_auto_mode {
        return false;
    }
    [
        "invalid choice",
        "allowed choices",
        "not supported",
        "unsupported",
        "not available",
        "unavailable",
        "cannot use auto",
        "disabled by",
        "not enabled",
        "requires ",
        "unknown option",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

/// Rewrites a one-shot Claude `TurnTransport` from `--permission-mode auto` to `--permission-mode acceptEdits` for single-retry fallback.
pub fn transport_with_claude_accept_edits_fallback(
    transport: &TurnTransport,
) -> Option<TurnTransport> {
    let TurnTransport::OneShotCli {
        spawn,
        dialect,
        startup_timeout,
    } = transport
    else {
        return None;
    };
    let mut args = spawn.args.clone();
    let mut replaced = false;
    let mut idx = 0;
    while idx < args.len() {
        if args[idx] == "--permission-mode" && idx + 1 < args.len() && args[idx + 1] == "auto" {
            args[idx + 1] = "acceptEdits".to_string();
            replaced = true;
            idx += 2;
        } else if args[idx] == "--permission-mode=auto" {
            args[idx] = "--permission-mode=acceptEdits".to_string();
            replaced = true;
            idx += 1;
        } else {
            idx += 1;
        }
    }
    replaced.then(|| TurnTransport::OneShotCli {
        spawn: ProcessSpec {
            args,
            env: spawn.env.clone(),
            env_remove: spawn.env_remove.clone(),
        },
        dialect: *dialect,
        startup_timeout: *startup_timeout,
    })
}

/// Adapter implementation for the `claude` (Claude Code) provider CLI.
pub struct ClaudeAdapter;

impl ProviderAdapter for ClaudeAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "claude",
        aliases: &["claude-code"],
        binary_name: "claude",
        display_name: "Claude",
        setup: SetupSpec {
            label: "Claude Code",
            subtitle: "Anthropic 구독 CLI",
            install: InstallHint {
                command: "npm install -g @anthropic-ai/claude-code",
                docs_url: None,
            },
            login_command: "claude login",
            login_args: &["login"],
            login_verification: LoginVerification::CliStatusCommand,
            legacy_account_aliases: &[],
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::SystemPromptEveryTurn,
            handoff_on_resume: false,
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::BackgroundStale,
            reasoning_effort: true,
        },
        quota_refresh: QuotaRefreshPolicy::NotTracked,
        cli_sync: Some(CliSyncSpec {
            user_dir: ".claude",
            file_name: "CLAUDE.md",
            project_legacy_file: Some("CLAUDE.md"),
        }),
        config_root: Some(ConfigRootSpec {
            dir: ".claude",
            blocked_files: &[".credentials.json"],
        }),
        account_env: AccountEnvSpec {
            profile_dir: ProfileDirEnv::ClaudeConfigDir,
            subscription_env_removals: &[
                "ANTHROPIC_API_KEY",
                "ANTHROPIC_BASE_URL",
                "ANTHROPIC_AUTH_TOKEN",
                "CLAUDE_CODE_OAUTH_TOKEN",
            ],
            isolated_only_subscription_removals: &["CLAUDE_CODE_OAUTH_TOKEN"],
            api_key: ApiKeyEnv {
                api_key_var: "ANTHROPIC_API_KEY",
                base_url_var: Some("ANTHROPIC_BASE_URL"),
                clear_vars_without_endpoint: &["ANTHROPIC_BASE_URL"],
                always_clear_vars: &[],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::Standard,
        },
        capabilities: Capabilities {
            bot_routing: BotRouting::ResponseTags,
            auto_fallback: true,
            auto_fallback_priority: Some(2),
            af_coding_delegation: true,
            text_only_one_shot: true,
            supports_isolated_bot_resume: false,
            usage_mode: UsageMode::PerTurnDelta,
        },
    };
}

const CLAUDE_READ_ONLY_SESSION_TOOLS: &str = "Read,Grep,Glob";
const CLAUDE_READ_ONLY_BOT_TOOLS: &str = "Read,Grep,Glob,WebSearch,WebFetch";

fn claude_tool_profile_args(profile: ToolProfile, isolation: IsolationScope) -> Vec<String> {
    match profile {
        ToolProfile::NoTools => vec!["--tools".to_string(), String::new()],
        ToolProfile::ReadOnlyExplorer => match isolation {
            IsolationScope::Session => vec![
                "--tools".to_string(),
                CLAUDE_READ_ONLY_SESSION_TOOLS.to_string(),
            ],
            IsolationScope::Bot => vec![
                "--tools".to_string(),
                CLAUDE_READ_ONLY_BOT_TOOLS.to_string(),
                "--allowedTools".to_string(),
                CLAUDE_READ_ONLY_BOT_TOOLS.to_string(),
            ],
        },
        ToolProfile::WriteWorker => Vec::new(),
    }
}

impl ClaudeAdapter {
    fn permission_plan_for_scope(
        &self,
        permission: ResolvedPermission,
        isolation: IsolationScope,
    ) -> Vec<String> {
        let mut args = claude_tool_profile_args(permission.profile(), isolation);
        match permission.policy() {
            TurnPermissionPolicy::WorkspaceAutoEdit => {
                args.push("--permission-mode".to_string());
                args.push("auto".to_string());
            }
            TurnPermissionPolicy::FullBypass => {
                args.push("--dangerously-skip-permissions".to_string());
            }
            TurnPermissionPolicy::UnattendedReject => {
                args.push("--permission-mode".to_string());
                args.push("dontAsk".to_string());
            }
            TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::Supervised => {}
        }
        let has_mode = args
            .iter()
            .any(|arg| arg == "--permission-mode" || arg.starts_with("--permission-mode="));
        if permission.rejects_interactive_prompts() && !has_mode {
            args.push("--permission-mode".to_string());
            args.push("dontAsk".to_string());
        }
        args
    }
}

impl PermissionMapping for ClaudeAdapter {
    type Plan = Vec<String>;

    fn permission_plan(&self, permission: ResolvedPermission) -> Vec<String> {
        self.permission_plan_for_scope(permission, IsolationScope::Session)
    }
}

impl TurnLauncher for ClaudeAdapter {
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

        args.push("-p".to_string());
        args.push(frame_prompt(request.prompt, None, handoff_context));
        args.push("--output-format".to_string());
        args.push("stream-json".to_string());
        args.push("--verbose".to_string());
        args.extend(
            CLAUDE_SESSION_ISOLATION_ARGS
                .iter()
                .map(|arg| (*arg).to_string()),
        );
        if let Some(rp) = request.instructions.as_deref() {
            args.push("--append-system-prompt".to_string());
            args.push(rp.to_string());
        }
        if let Some(tok) = clean_resume {
            args.push("--resume".to_string());
            args.push(tok.to_string());
        }
        if let Some(m) = clean_model {
            args.push("--model".to_string());
            args.push(m.to_string());
        }
        if let Some(e) = clean_effort {
            let norm_effort = e.to_ascii_lowercase();
            if is_safe_effort_token(&norm_effort) {
                args.push("--effort".to_string());
                args.push(norm_effort);
            }
        }
        args.extend(self.permission_plan_for_scope(request.permission, request.isolation));
        match request.isolation {
            IsolationScope::Session => {}
            IsolationScope::Bot => {
                args.extend(
                    CLAUDE_BOT_ISOLATION_ARGS
                        .iter()
                        .map(|arg| (*arg).to_string()),
                );
                if let Some(ro) = &request.readonly_mcp
                    && let Some(config_path) = &ro.mcp_config_path
                {
                    args.push("--mcp-config".to_string());
                    args.push(config_path.display().to_string());
                    let mcp_tools: Vec<String> = ro
                        .allowed_tool_names
                        .iter()
                        .map(|tool| format!("mcp__{}__{tool}", ro.server_name))
                        .collect();
                    if !mcp_tools.is_empty() {
                        let joined = mcp_tools.join(",");
                        if let Some(idx) = args.iter().position(|arg| arg == "--allowedTools")
                            && idx + 1 < args.len()
                        {
                            if args[idx + 1].is_empty() {
                                args[idx + 1] = joined;
                            } else {
                                args[idx + 1].push(',');
                                args[idx + 1].push_str(&joined);
                            }
                        } else {
                            args.push("--allowedTools".to_string());
                            args.push(joined);
                        }
                    }
                    let has_mode = args.iter().any(|arg| {
                        arg == "--permission-mode" || arg.starts_with("--permission-mode=")
                    });
                    if !has_mode {
                        args.push("--permission-mode".to_string());
                        args.push("dontAsk".to_string());
                    }
                }
            }
        }

        TurnTransport::OneShotCli {
            spawn: ProcessSpec {
                args,
                env: request.account_env.env.clone(),
                env_remove: request.account_env.env_remove.clone(),
            },
            dialect: StreamDialect::ClaudeStreamJson,
            startup_timeout: Self::DESCRIPTOR.turn.startup_timeout,
        }
    }
}

impl SetupProbe for ClaudeAdapter {
    async fn probe(&self, env: &SetupProbeEnv) -> SetupCheck {
        let started = Instant::now();
        let desc = &Self::DESCRIPTOR;
        let mut check = base_provider_check(desc);
        let Some(bin) = find_executable(desc.binary_name, env) else {
            check.message = format!("{}가 설치되지 않았습니다", desc.setup.label);
            check.fix = Some(fix_cmd(
                "install",
                desc.setup.install.command,
                desc.setup.install.docs_url,
            ));
            check.duration_ms = elapsed_ms(started);
            return check;
        };

        check.installed = true;
        check.executable_path = Some(bin.display().to_string());
        let (ver_run, auth_run) = tokio::join!(
            run_cli_command(&bin, &["--version"], env),
            run_cli_command(&bin, &["auth", "status"], env),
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
            check.detail = Some(format_run_detail("claude auth status", &auth_run));
            check.fix = Some(login);
            check.duration_ms = elapsed_ms(started);
            return check;
        }

        let Some(auth) = parse_claude_auth(&auth_run.stdout) else {
            check.state = "warning".to_string();
            check.message = format!("{} 로그인 상태를 확인할 수 없습니다", desc.setup.label);
            check.detail = Some(format_run_detail("claude auth status", &auth_run));
            check.fix = Some(login);
            check.duration_ms = elapsed_ms(started);
            return check;
        };

        check.logged_in = Some(auth.logged_in);
        check.auth_method = auth.auth_method;
        check.account = auth.account;
        check.login_expires_at = auth.login_expires_at.clone();

        if !auth.logged_in {
            check.state = "missing".to_string();
            check.message = format!("{} 로그인이 필요합니다", desc.setup.label);
            check.fix = Some(login);
        } else if expires_within(auth.login_expires_at.as_deref(), LOGIN_EXPIRY_WARNING_DAYS) {
            check.state = "warning".to_string();
            check.message = format!(
                "{} 로그인이 곧 만료됩니다. 다시 로그인하세요",
                desc.setup.label
            );
            check.fix = Some(login);
        } else {
            check.state = "ok".to_string();
            check.message = "로그인됨".to_string();
        }
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for ClaudeAdapter {
    async fn discover(&self, ctx: &DiscoveryContext<'_>) -> Result<Vec<Value>, String> {
        discover_claude_models(ctx.bin_path, ctx.child_env).await
    }
}

pub(crate) fn is_claude_terminal_record(value: &Value) -> bool {
    matches!(value["type"].as_str(), Some("result" | "error"))
        || (value.get("type").is_none()
            && (value["result"].is_string() || json_object_has_error_signal(value)))
}

impl QuotaProbe for ClaudeAdapter {
    async fn probe_quota(
        &self,
        _data_dir: &Path,
        _home: &Path,
        _env_path: Option<&str>,
        _account: Option<&Value>,
    ) -> Option<Vec<crate::session_runner::CliRateLimitWindow>> {
        None
    }
}

pub(crate) fn parse_claude_output(stdout: &str, result: Option<&Value>) -> ParsedCliOutput {
    let values = parse_json_values_fwd(stdout);
    let mut tool_events = Vec::new();
    for val in &values {
        extract_claude_or_agy_tool_events(val, &mut tool_events, 0);
    }
    ParsedCliOutput {
        text: result
            .filter(|v| !json_object_has_error_signal(v))
            .and_then(|v| {
                let keys: &[&str] = if v["type"] == "result" {
                    &["result", "response", "text"]
                } else {
                    &["result"]
                };
                keys.iter().find_map(|key| non_empty_trimmed(v.get(*key)))
            })
            .unwrap_or_default(),
        resume_token: result
            .and_then(|v| non_empty_trimmed(v.get("session_id")))
            .or_else(|| {
                values
                    .iter()
                    .rev()
                    .find_map(|v| non_empty_trimmed(v.get("session_id")))
            }),
        tool_events,
    }
}

fn apply_claude_model_usage(model_usage: &Value, snapshot: &mut CliUsageSnapshot) {
    let Some(map) = model_usage.as_object() else {
        return;
    };
    let mut best_model: Option<(i64, String)> = None;
    let mut input = 0i64;
    let mut output = 0i64;
    let mut cache_read = 0i64;
    let mut cache_write = 0i64;
    let mut reasoning = 0i64;
    let mut sum_cost = 0.0f64;
    let mut any_cost = false;

    for (model_name, entry) in map {
        let e_in = json_i64(entry, &["inputTokens", "input_tokens"]).unwrap_or(0);
        let e_out = json_i64(entry, &["outputTokens", "output_tokens"]).unwrap_or(0);
        let e_cr = json_i64(
            entry,
            &[
                "cacheReadInputTokens",
                "cache_read_input_tokens",
                "cacheReadTokens",
            ],
        )
        .unwrap_or(0);
        let e_cw = json_i64(
            entry,
            &[
                "cacheCreationInputTokens",
                "cache_creation_input_tokens",
                "cacheWriteTokens",
            ],
        )
        .unwrap_or(0);
        let e_reas = json_i64(
            entry,
            &["thinkingTokens", "thinking_tokens", "reasoningTokens"],
        )
        .unwrap_or(0);
        input += e_in;
        output += e_out;
        cache_read += e_cr;
        cache_write += e_cw;
        reasoning += e_reas;
        if let Some(cost) = json_f64(entry, &["costUSD", "cost_usd", "total_cost_usd"])
            && cost >= 0.0
        {
            sum_cost += cost;
            any_cost = true;
        }
        let trimmed_name = model_name.trim();
        if !trimmed_name.is_empty() {
            let weight = e_in + e_out + e_cr + e_cw + e_reas;
            if best_model
                .as_ref()
                .is_none_or(|(best_w, _)| weight > *best_w)
            {
                best_model = Some((weight, trimmed_name.to_string()));
            }
        }
    }

    if snapshot.model.is_none() {
        snapshot.model = best_model.map(|(_, name)| name);
    }
    if !snapshot.has_tokens() && (input + output + cache_read + cache_write + reasoning) > 0 {
        snapshot.input_tokens = input;
        snapshot.output_tokens = output;
        snapshot.cache_read_tokens = cache_read;
        snapshot.cache_write_tokens = cache_write;
        snapshot.reasoning_tokens = reasoning;
    }
    if snapshot.reported_cost_usd.is_none() && any_cost {
        snapshot.reported_cost_usd = Some(sum_cost);
    }
}

fn extract_claude_cache_creation_split(usage: &Value, flat_cache_write: i64) -> (i64, i64, bool) {
    let Some(cc) = usage
        .get("cache_creation")
        .or_else(|| usage.get("cacheCreation"))
        .filter(|v| v.is_object())
    else {
        return (flat_cache_write.max(0), 0, false);
    };
    let w5m = json_i64(cc, &["ephemeral_5m_input_tokens", "ephemeral5mInputTokens"])
        .unwrap_or(0)
        .max(0);
    let w1h = json_i64(cc, &["ephemeral_1h_input_tokens", "ephemeral1hInputTokens"])
        .unwrap_or(0)
        .max(0);
    if w5m == 0 && w1h == 0 && flat_cache_write > 0 {
        return (flat_cache_write.max(0), 0, false);
    }
    (w5m, w1h, true)
}

fn is_claude_sidechain_event(val: &Value) -> bool {
    if val.get("isSidechain").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    val.get("parent_tool_use_id")
        .or_else(|| val.get("parentToolUseId"))
        .is_some_and(|v| match v {
            Value::Null => false,
            Value::String(s) => !s.trim().is_empty(),
            Value::Bool(_) | Value::Number(_) | Value::Array(_) | Value::Object(_) => true,
        })
}

fn apply_claude_assistant_usage(val: &Value, snapshot: &mut CliUsageSnapshot) {
    if val.get("type").and_then(Value::as_str) != Some("assistant") {
        return;
    }
    let Some(message) = val.get("message").and_then(Value::as_object) else {
        return;
    };
    if snapshot.model.is_none() {
        snapshot.model = non_empty_trimmed(message.get("model"));
    }
    let Some(usage) = message.get("usage").filter(|u| u.is_object()) else {
        return;
    };
    let inp = json_i64(usage, &["input_tokens", "inputTokens"])
        .unwrap_or(0)
        .max(0);
    let out = json_i64(usage, &["output_tokens", "outputTokens"])
        .unwrap_or(0)
        .max(0);
    let cr = json_i64(
        usage,
        &[
            "cache_read_input_tokens",
            "cacheReadInputTokens",
            "cache_read_tokens",
            "cached_input_tokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let cw = json_i64(
        usage,
        &[
            "cache_creation_input_tokens",
            "cacheCreationInputTokens",
            "cache_write_tokens",
        ],
    )
    .unwrap_or(0)
    .max(0);
    let (w5m, w1h, has_granular) = extract_claude_cache_creation_split(usage, cw);
    let effective_cw = cw.max(w5m + w1h);
    if inp + out + cr + effective_cw == 0 {
        return;
    }
    let is_sidechain = is_claude_sidechain_event(val);
    let msg_id = non_empty_trimmed(message.get("id"));
    let metrics = snapshot.cache_metrics_mut();
    let is_new_message = match msg_id {
        Some(id) => metrics.seen_message_ids.insert(id),
        None => true,
    };
    let step_context = inp + cr + effective_cw;
    if !is_sidechain && step_context > 0 {
        metrics.last_context_tokens = Some(step_context);
        metrics.peak_context_tokens = Some(
            metrics
                .peak_context_tokens
                .map_or(step_context, |prev| prev.max(step_context)),
        );
    }
    if is_new_message {
        metrics.api_request_count = Some(metrics.api_request_count.unwrap_or(0) + 1);
        if has_granular || effective_cw > 0 {
            metrics.cache_write_5m_tokens = Some(metrics.cache_write_5m_tokens.unwrap_or(0) + w5m);
            metrics.cache_write_1h_tokens = Some(metrics.cache_write_1h_tokens.unwrap_or(0) + w1h);
        }
    }
}

fn apply_claude_result_object(res: &Value, snapshot: &mut CliUsageSnapshot) {
    snapshot.input_tokens = 0;
    snapshot.output_tokens = 0;
    snapshot.cache_read_tokens = 0;
    snapshot.cache_write_tokens = 0;
    snapshot.reasoning_tokens = 0;
    snapshot.reported_cost_usd = None;

    if let Some(m) = non_empty_trimmed(res.get("model")) {
        snapshot.model = Some(m);
    }
    if let Some(cost) = json_f64(res, &["total_cost_usd", "cost_usd", "costUsd"])
        && cost >= 0.0
    {
        snapshot.reported_cost_usd = Some(cost);
    }
    if let Some(usage) = res.get("usage").filter(|u| u.is_object()) {
        snapshot.input_tokens = json_i64(usage, &["input_tokens", "inputTokens"]).unwrap_or(0);
        snapshot.output_tokens = json_i64(usage, &["output_tokens", "outputTokens"]).unwrap_or(0);
        snapshot.cache_read_tokens = json_i64(
            usage,
            &[
                "cache_read_input_tokens",
                "cacheReadInputTokens",
                "cache_read_tokens",
                "cached_input_tokens",
            ],
        )
        .unwrap_or(0);
        snapshot.cache_write_tokens = json_i64(
            usage,
            &[
                "cache_creation_input_tokens",
                "cacheCreationInputTokens",
                "cache_write_tokens",
            ],
        )
        .unwrap_or(0);
        snapshot.reasoning_tokens = json_i64(
            usage,
            &[
                "thinking_tokens",
                "thinkingTokens",
                "reasoning_tokens",
                "reasoningTokens",
            ],
        )
        .unwrap_or(0);
        let (w5m, w1h, has_granular) =
            extract_claude_cache_creation_split(usage, snapshot.cache_write_tokens);
        if has_granular {
            let metrics = snapshot.cache_metrics_mut();
            metrics.cache_write_5m_tokens = Some(w5m);
            metrics.cache_write_1h_tokens = Some(w1h);
            if snapshot.cache_write_tokens == 0 {
                snapshot.cache_write_tokens = w5m + w1h;
            }
        } else if snapshot.cache_write_1h_tokens().unwrap_or(0) == 0 {
            let cw = snapshot.cache_write_tokens.max(0);
            let metrics = snapshot.cache_metrics_mut();
            metrics.cache_write_5m_tokens = Some(cw);
            metrics.cache_write_1h_tokens = Some(0);
        }
    }
    if let Some(model_usage) = res.get("modelUsage") {
        apply_claude_model_usage(model_usage, snapshot);
    }
    if snapshot.cache_write_tokens > 0
        && snapshot.cache_write_5m_tokens().is_none()
        && snapshot.cache_write_1h_tokens().is_none()
    {
        let cw = snapshot.cache_write_tokens;
        let metrics = snapshot.cache_metrics_mut();
        metrics.cache_write_5m_tokens = Some(cw);
        metrics.cache_write_1h_tokens = Some(0);
    }
}

pub(crate) fn ingest_claude_value(
    val: &Value,
    snapshot: &mut CliUsageSnapshot,
    saw_result: &mut bool,
) {
    if val.get("type").and_then(Value::as_str) == Some("system") && snapshot.model.is_none() {
        snapshot.model = non_empty_trimmed(val.get("model"));
    }
    apply_claude_assistant_usage(val, snapshot);
    let is_result = val.get("type").and_then(Value::as_str) == Some("result");
    let has_usage_fields = val.get("usage").is_some()
        || val.get("modelUsage").is_some()
        || val.get("total_cost_usd").is_some()
        || val.get("cost_usd").is_some();
    if is_result {
        *saw_result = true;
        apply_claude_result_object(val, snapshot);
    } else if !*saw_result && has_usage_fields {
        apply_claude_result_object(val, snapshot);
    }
}

/// Parses Claude `control_response` initialize payload into picker model JSON objects.
pub fn parse_claude_control_models(payload: &Value) -> Result<Vec<Value>, String> {
    let response_outer = payload
        .get("response")
        .ok_or_else(|| "Missing response object in claude control_response".to_string())?;
    if response_outer.get("subtype").and_then(Value::as_str) == Some("error") {
        let msg = non_empty_str(response_outer.get("error"))
            .unwrap_or("Claude initialize control request returned an error");
        return Err(msg.to_string());
    }
    let models_arr = response_outer
        .get("response")
        .and_then(|r| r.get("models"))
        .or_else(|| response_outer.get("models"))
        .and_then(Value::as_array)
        .ok_or_else(|| "Missing models array in claude control_response".to_string())?;

    let mut out = Vec::new();
    for (idx, raw) in models_arr.iter().enumerate() {
        let Some(id) = non_empty_str(raw.get("value")) else {
            continue;
        };
        let label = non_empty_str(raw.get("displayName")).unwrap_or(id);
        let efforts: Vec<String> = raw
            .get("supportedEffortLevels")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| non_empty_str(Some(v)).map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default();
        let default_effort = if efforts.iter().any(|e| e == "medium") {
            Some("medium".to_string())
        } else {
            efforts.first().cloned()
        };
        let is_default = idx == 0 || id == "default";

        let mut obj = Map::new();
        obj.insert("id".to_string(), Value::String(id.to_string()));
        if let Some(resolved) = non_empty_str(raw.get("resolvedModel"))
            && resolved != id
        {
            obj.insert(
                "resolvedId".to_string(),
                Value::String(resolved.to_string()),
            );
        }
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
        obj.insert("isDefault".to_string(), Value::Bool(is_default));
        out.push(Value::Object(obj));
    }

    if out.is_empty() {
        return Err("Claude initialize returned zero usable models".to_string());
    }
    Ok(out)
}

async fn discover_claude_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
) -> Result<Vec<Value>, String> {
    if child_env.subscription_only {
        let mut status = Command::new(bin_path);
        status
            .args(["auth", "status"])
            .stdin(Stdio::null())
            .kill_on_drop(true);
        apply_child_discovery_env(&mut status, child_env);
        let output = tokio::time::timeout(DISCOVERY_TIMEOUT, status.output())
            .await
            .map_err(|_| "Subscription status timed out".to_string())?
            .map_err(|error| error.to_string())?;
        let auth: Value = serde_json::from_slice(&output.stdout).unwrap_or_default();
        if !output.status.success()
            || auth["loggedIn"] != true
            || auth["authMethod"] != "claude.ai"
            || !matches!(
                auth["subscriptionType"].as_str(),
                Some("pro" | "max" | "team" | "enterprise")
            )
        {
            return Err("No active Claude subscription login".to_string());
        }
    }
    let mut cmd = Command::new(bin_path);
    cmd.args([
        "--print",
        "--verbose",
        "--input-format",
        "stream-json",
        "--output-format",
        "stream-json",
        "--setting-sources",
        "",
        "--no-session-persistence",
        "--tools",
        "",
        "--strict-mcp-config",
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    apply_child_discovery_env(&mut cmd, child_env);

    let mut child = cmd
        .spawn()
        .map_err(|err| format!("Failed to spawn {}: {err}", bin_path.display()))?;
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "Failed to open stdin for claude discovery".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "Failed to open stdout for claude discovery".to_string())?;
    let stderr_task = tokio::spawn(read_stderr_string(child.stderr.take()));

    let outcome = tokio::time::timeout(DISCOVERY_TIMEOUT, async {
        let init_req =
            r#"{"type":"control_request","request_id":"req_1","request":{"subtype":"initialize"}}"#;
        stdin
            .write_all(format!("{init_req}\n").as_bytes())
            .await
            .map_err(|err| format!("Failed writing claude initialize request: {err}"))?;
        stdin
            .flush()
            .await
            .map_err(|err| format!("Failed flushing claude initialize request: {err}"))?;

        let mut lines = BufReader::new(stdout).lines();
        let response = read_json_line_matching(&mut lines, |val| {
            val.get("type").and_then(Value::as_str) == Some("control_response")
        })
        .await?;
        parse_claude_control_models(&response)
    })
    .await;

    drop(stdin);
    terminate_child(&mut child).await;
    let stderr = stderr_task.await.unwrap_or_default();

    match outcome {
        Ok(Ok(models)) => Ok(models),
        Ok(Err(err)) => Err(if stderr.is_empty() {
            err
        } else {
            format!("{err}: {stderr}")
        }),
        Err(_) => Err("Timed out discovering claude models".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use crate::session_runner::CliUsageSnapshot;

    use super::ingest_claude_value;

    #[test]
    fn assistant_usage_tracks_peak_and_last_context_across_deduped_steps_excluding_sidechains() {
        let mut snap = CliUsageSnapshot::default();
        let events = [
            json!({
                "type": "assistant",
                "parent_tool_use_id": null,
                "message": {
                    "id": "msg_main_1",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 2_000,
                        "output_tokens": 300,
                        "cache_read_input_tokens": 40_000,
                        "cache_creation_input_tokens": 3_000
                    }
                }
            }),
            json!({
                "type": "assistant",
                "parent_tool_use_id": null,
                "message": {
                    "id": "msg_main_1",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 2_000,
                        "output_tokens": 300,
                        "cache_read_input_tokens": 40_000,
                        "cache_creation_input_tokens": 3_000
                    }
                }
            }),
            json!({
                "type": "assistant",
                "parent_tool_use_id": "toolu_sub_1",
                "message": {
                    "id": "msg_sidechain_huge",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 1_000,
                        "output_tokens": 100,
                        "cache_read_input_tokens": 90_000,
                        "cache_creation_input_tokens": 8_000
                    }
                }
            }),
            json!({
                "type": "assistant",
                "parent_tool_use_id": null,
                "message": {
                    "id": "msg_main_2",
                    "model": "claude-sonnet-5-5",
                    "usage": {
                        "input_tokens": 1_000,
                        "output_tokens": 250,
                        "cache_read_input_tokens": 15_000,
                        "cache_creation_input_tokens": 2_000
                    }
                }
            }),
            json!({
                "type": "result",
                "result": "done",
                "usage": {
                    "input_tokens": 4_000,
                    "output_tokens": 650,
                    "cache_read_input_tokens": 145_000,
                    "cache_creation_input_tokens": 13_000
                }
            }),
        ];
        let mut saw_result = false;
        for ev in &events {
            ingest_claude_value(ev, &mut snap, &mut saw_result);
        }
        assert!(saw_result);
        assert_eq!(snap.api_request_count(), Some(3));
        assert_eq!(snap.last_context_tokens(), Some(18_000));
        assert_eq!(snap.peak_context_tokens(), Some(45_000));
    }
}
