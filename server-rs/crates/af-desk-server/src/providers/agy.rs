use std::collections::BTreeMap;
use std::path::Path;
use std::process::Stdio;
use std::time::Instant;

use serde_json::{Value, json};
use tokio::process::Command;

use crate::agy_acp::{AGY_ACP_ARGS, AGY_ACP_ENV_DEFAULTS, AGY_ACP_STRIP_ENV_KEYS, AcpTurnPlan};
use crate::chat_attachments::{append_attachments_prompt_block, collect_attachment_parent_dirs};
use crate::model_discovery::{ChildDiscoveryEnv, DISCOVERY_TIMEOUT, apply_child_discovery_env};
use crate::providers::drivers::{
    JsonStreamIngestor, StreamingUsageTracker, frame_prompt, json_f64, json_i64, non_empty_trimmed,
    parse_json_values_fwd, parse_single_json_payload,
};
use crate::providers::{
    AccountEnvSpec, ApiKeyEnv, BotRouting, Capabilities, CliSyncSpec, DiscoveryContext,
    InstallHint, InstructionChannel, InstructionPolicy, IsolationScope, LoginVerification,
    ModelDiscoverer, ModelPolicy, ModelRefreshPolicy, PermissionMapping, ProcessSpec,
    ProfileDirEnv, ProviderAdapter, ProviderDescriptor, QuotaProbe, QuotaRefreshPolicy,
    ResolvedPermission, SetupProbe, SetupSpec, StartupTimeout, TurnLauncher, TurnRequest, TurnSpec,
    TurnTransport, UsageMode,
};
use crate::session_runner::{
    CliUsageSnapshot, ParsedCliOutput, ToolProfile, TurnPermissionPolicy, UsageSnapshotSink,
    extract_claude_or_agy_tool_events,
};
use crate::setup_status::{
    SetupCheck, SetupProbeEnv, base_provider_check, elapsed_ms, find_executable, fix_cmd,
};
use crate::turn_files::FileEvidence;

const SANDBOX_ARG: &str = "--sandbox";

/// ACP sandbox and policy resolution produced by `AgyAdapter::permission_plan`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcpPermission {
    pub sandbox: bool,
    pub policy: TurnPermissionPolicy,
    pub profile: ToolProfile,
}

/// Adapter implementation for the `agy` (Antigravity ACP) provider.
pub struct AgyAdapter;

impl ProviderAdapter for AgyAdapter {
    const DESCRIPTOR: ProviderDescriptor = ProviderDescriptor {
        id: "agy",
        aliases: &["antigravity"],
        binary_name: "agy",
        display_name: "Antigravity",
        setup: SetupSpec {
            label: "Antigravity (agy)",
            subtitle: "Antigravity 구독 CLI",
            install: InstallHint {
                command: "curl -fsSL https://antigravity.google/install.sh | sh",
                docs_url: Some("https://antigravity.google/docs/getting-started"),
            },
            login_command: "agy acp --login",
            login_args: &["acp", "--login"],
            login_verification: LoginVerification::DeferredToSession,
            legacy_account_aliases: &["default:agy", "legacy:agy"],
        },
        instructions: InstructionPolicy {
            channel: InstructionChannel::FirstTurnPromptWithResumeFallback,
            handoff_on_resume: true,
        },
        models: ModelPolicy {
            refresh: ModelRefreshPolicy::ManualOnly,
            reasoning_effort: false,
        },
        quota_refresh: QuotaRefreshPolicy::ManualOnly,
        cli_sync: Some(CliSyncSpec {
            user_dir: ".gemini",
            file_name: "GEMINI.md",
            project_legacy_file: None,
        }),
        config_root: None,
        account_env: AccountEnvSpec {
            profile_dir: ProfileDirEnv::AgyHome,
            subscription_env_removals: &[
                "GOOGLE_APPLICATION_CREDENTIALS",
                "GEMINI_API_KEY",
                "GOOGLE_API_KEY",
                "GOOGLE_CLOUD_PROJECT",
                "GOOGLE_CLOUD_LOCATION",
            ],
            isolated_only_subscription_removals: &[],
            api_key: ApiKeyEnv {
                api_key_var: "GEMINI_API_KEY",
                base_url_var: None,
                clear_vars_without_endpoint: &["GOOGLE_GEMINI_BASE_URL", "GEMINI_API_BASE"],
                always_clear_vars: &[],
            },
        },
        turn: TurnSpec {
            startup_timeout: StartupTimeout::Standard,
        },
        capabilities: Capabilities {
            bot_routing: BotRouting::DeskMcpTools,
            auto_fallback: false,
            auto_fallback_priority: None,
            af_coding_delegation: false,
            text_only_one_shot: false,
            supports_isolated_bot_resume: true,
            usage_mode: UsageMode::DeduplicatedAcpSession,
        },
    };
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
            routing: request.routing.clone(),
            readonly_mcp: matches!(request.isolation, IsolationScope::Bot)
                .then(|| request.readonly_mcp.clone().map(Box::new))
                .flatten(),
            session_work_items_mcp: (matches!(request.isolation, IsolationScope::Session)
                && request.permission.allows_session_work_items_mcp())
            .then(|| request.session_work_items_mcp.clone().map(Box::new))
            .flatten(),
            attachments: request.attachments.to_vec(),
            extra_readable_dirs: request.extra_readable_dirs.to_vec(),
        };

        let mut env = request.account_env.env.clone();
        for (key, value) in AGY_ACP_ENV_DEFAULTS {
            env.insert(key.to_string(), value.to_string());
        }
        let mut args: Vec<String> = AGY_ACP_ARGS.iter().map(ToString::to_string).collect();
        if perm.sandbox {
            args.push(SANDBOX_ARG.to_string());
        }
        let mut readable_dirs = collect_attachment_parent_dirs(request.attachments);
        for extra_dir in request.extra_readable_dirs {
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
                args,
                env,
                env_remove,
            },
            plan: Box::new(plan),
        }
    }
}

impl SetupProbe for AgyAdapter {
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
        check.state = "unknown".to_string();
        check.logged_in = None;
        check.message = "세션 시작 시 확인".to_string();
        check.fix = Some(fix_cmd("login", desc.setup.login_command, None));
        check.duration_ms = elapsed_ms(started);
        check
    }
}

impl ModelDiscoverer for AgyAdapter {
    async fn discover(&self, ctx: &DiscoveryContext<'_>) -> Result<Vec<Value>, String> {
        discover_agy_models(ctx.bin_path, ctx.child_env, ctx.extra_env).await
    }
}

impl QuotaProbe for AgyAdapter {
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

pub(crate) fn apply_agy_usage_object(meta: &Value, snapshot: &mut CliUsageSnapshot) {
    let prompt_tokens = json_i64(meta, &["promptTokenCount", "prompt_token_count"]);
    let raw_input = prompt_tokens
        .or_else(|| json_i64(meta, &["input_tokens", "inputTokens"]))
        .unwrap_or(0);
    let cached = json_i64(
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
    )
    .unwrap_or(0);
    let output = json_i64(
        meta,
        &[
            "candidatesTokenCount",
            "candidates_token_count",
            "output_tokens",
            "outputTokens",
        ],
    )
    .unwrap_or(0);
    let thoughts = json_i64(
        meta,
        &[
            "thoughtsTokenCount",
            "thoughts_token_count",
            "reasoning_tokens",
            "thinking_tokens",
            "thinkingTokens",
            "reasoningTokens",
        ],
    )
    .unwrap_or(0);
    let cache_write = json_i64(
        meta,
        &[
            "cache_creation_input_tokens",
            "cache_write_tokens",
            "cacheWriteTokens",
        ],
    )
    .unwrap_or(0);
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
        if candidate.has_tokens() {
            snapshot.input_tokens = candidate.input_tokens;
            snapshot.output_tokens = candidate.output_tokens;
            snapshot.cache_read_tokens = candidate.cache_read_tokens;
            snapshot.cache_write_tokens = candidate.cache_write_tokens;
            snapshot.reasoning_tokens = candidate.reasoning_tokens;
            return;
        }
    }
    if let Some(models) = val.pointer("/stats/models").and_then(Value::as_object) {
        let mut inp = 0i64;
        let mut outp = 0i64;
        let mut cached = 0i64;
        let mut thoughts = 0i64;
        for (model_name, entry) in models {
            if snapshot.model.is_none() && !model_name.trim().is_empty() {
                snapshot.model = Some(model_name.trim().to_string());
            }
            if let Some(tokens) = entry.get("tokens") {
                let p = json_i64(tokens, &["prompt", "input"]).unwrap_or(0);
                let c = json_i64(tokens, &["cached"]).unwrap_or(0);
                inp += p.saturating_sub(c);
                cached += c;
                outp += json_i64(tokens, &["candidates", "output"]).unwrap_or(0);
                thoughts += json_i64(tokens, &["thoughts", "reasoning"]).unwrap_or(0);
            }
        }
        if inp + outp + cached + thoughts > 0 {
            snapshot.input_tokens = inp;
            snapshot.output_tokens = outp;
            snapshot.cache_read_tokens = cached;
            snapshot.reasoning_tokens = thoughts;
        }
    }
}

pub(crate) struct AgyStreamIngestor;

impl JsonStreamIngestor for AgyStreamIngestor {
    fn observe_file_record(&mut self, files: &mut FileEvidence, val: &Value) {
        files.cli_message(val);
    }

    fn ingest_value(&mut self, val: &Value, snapshot: &mut CliUsageSnapshot) {
        ingest_agy_json_value(val, snapshot);
    }
}

pub(crate) fn new_agy_usage_tracker(sink: Option<UsageSnapshotSink>) -> StreamingUsageTracker {
    StreamingUsageTracker::with_ingestor(Box::new(AgyStreamIngestor), sink)
}

pub(crate) fn extract_agy_usage_snapshot(stdout: &str) -> Option<CliUsageSnapshot> {
    if stdout.trim().is_empty() {
        return None;
    }
    let mut tracker = new_agy_usage_tracker(None);
    tracker.feed_bytes(stdout.as_bytes());
    tracker.finish()
}

pub(crate) fn parse_agy_captured_output(
    stdout: &str,
    truncated: bool,
    streamed_files: Option<bool>,
) -> ParsedCliOutput {
    let trimmed = stdout.trim();
    let mut evidence = streamed_files.is_none().then(FileEvidence::default);
    let values = parse_json_values_fwd(stdout);
    let mut tool_events = Vec::new();
    for val in &values {
        if let Some(e) = &mut evidence {
            e.cli_message(val);
        }
        extract_claude_or_agy_tool_events(val, &mut tool_events, 0);
    }
    let fallback_text = if streamed_files
        .unwrap_or_else(|| evidence.as_ref().is_some_and(FileEvidence::has_records))
        || (truncated && trimmed.starts_with(['{', '[']))
    {
        String::new()
    } else {
        trimmed.to_owned()
    };
    if let Some(val) = parse_single_json_payload(stdout)
        .or_else(|| values.iter().rev().find(|v| v.is_object()).cloned())
    {
        let resume_token = non_empty_trimmed(val.get("conversation_id"))
            .or_else(|| non_empty_trimmed(val.get("session_id")));
        let text = val
            .get("result")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .or_else(|| non_empty_trimmed(val.get("response")))
            .or_else(|| non_empty_trimmed(val.get("text")))
            .unwrap_or(fallback_text);
        return ParsedCliOutput {
            text,
            resume_token,
            tool_events,
        };
    }
    ParsedCliOutput {
        text: fallback_text,
        resume_token: None,
        tool_events,
    }
}

/// Parses `agy models` stdout tab-separated lines into picker model JSON objects.
pub fn parse_agy_models_output(stdout: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for raw_line in stdout.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some((raw_id, raw_label)) = trimmed.split_once('\t') else {
            continue;
        };
        let id = raw_id.trim();
        if id.is_empty() {
            continue;
        }
        let label = {
            let candidate = raw_label.trim();
            if candidate.is_empty() { id } else { candidate }
        };
        let is_default = out.is_empty();
        out.push(json!({
            "id": id,
            "label": label,
            "efforts": [],
            "defaultEffort": Value::Null,
            "isDefault": is_default,
        }));
    }
    if out.is_empty() {
        return Err("agy models returned zero usable models".to_string());
    }
    Ok(out)
}

async fn discover_agy_models(
    bin_path: &Path,
    child_env: &ChildDiscoveryEnv,
    extra_env: Option<&BTreeMap<String, String>>,
) -> Result<Vec<Value>, String> {
    let mut cmd = Command::new(bin_path);
    cmd.arg("models")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    apply_child_discovery_env(&mut cmd, child_env);
    if let Some(env_map) = extra_env {
        for (k, v) in env_map {
            cmd.env(k, v);
        }
    }

    let child = cmd
        .spawn()
        .map_err(|err| format!("Failed to spawn {}: {err}", bin_path.display()))?;
    let output = tokio::time::timeout(DISCOVERY_TIMEOUT, child.wait_with_output())
        .await
        .map_err(|_| "Timed out discovering agy models".to_string())?
        .map_err(|err| format!("Failed waiting for agy models: {err}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        let detail = stderr.trim();
        return Err(if detail.is_empty() {
            format!("agy models exited with status {:?}", output.status.code())
        } else {
            detail.to_string()
        });
    }
    parse_agy_models_output(&stdout)
}
