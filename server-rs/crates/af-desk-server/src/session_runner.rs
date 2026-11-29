use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::validation::truncate_utf8_chars;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use af_redact::redact_sensitive_text_untruncated;
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::agy_account::{resolve_agy_account_env, resolve_user_home_dir};
use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, execute_bot_turn, mentions_estopped_bot, prepare_bot_chat_turn,
    resolve_mentioned_bot,
};
use crate::routes_batch1::run_db;
use crate::routes_batch2::providers_secrets::select_active_account_for_provider;
use crate::routes_batch3::{ActiveTurnHandle, Batch3State};
use crate::routes_batch4::{Batch4State, sync_db_events_and_notify};

const DEFAULT_TURN_TIMEOUT_SECS: u64 = 600;
pub(crate) const DEFAULT_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
pub(crate) const MIN_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_millis(10);
const NORMAL_TURN_PROGRESS_LABEL: &str = "응답 생성 중…";
const MAX_ERROR_MESSAGE_CHARS: usize = 2000;
pub(crate) const MAX_HANDOFF_TURNS: usize = 12;
const MAX_HANDOFF_CHARS: usize = 8_000;
const HANDOFF_HEADER: &str = "[Previous Conversation Handoff]";

/// Built CLI arguments and extra environment variables for a provider turn invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliInvocation {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
}

/// Parsed assistant text and optional resume token extracted from provider CLI stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCliOutput {
    pub text: String,
    pub resume_token: Option<String>,
}

/// Parameters required to execute a session turn asynchronously via a provider CLI.
pub struct SpawnTurnParams {
    pub db: Arc<DeskDb>,
    pub state: Arc<Batch3State>,
    pub realtime: Arc<Batch4State>,
    pub data_dir: PathBuf,
    pub session: SessionRecord,
    pub thread_id: String,
    pub turn_id: String,
    pub prompt: String,
    pub is_queued_recovery: bool,
}

fn canonical_provider_bin_name(provider: &str) -> Option<&'static str> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "agy" | "antigravity" => Some("agy"),
        "opencode" => Some("opencode"),
        "cursor" => Some("cursor"),
        "gemini" => Some("gemini"),
        _ => None,
    }
}

fn parse_node_version_tuple(name: &str) -> (u64, u64, u64) {
    let trimmed = name.trim().strip_prefix('v').unwrap_or(name.trim());
    let mut parts = trimmed.split('.');
    let major = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().ok()
        })
        .unwrap_or(0);
    (major, minor, patch)
}

fn newest_nvm_node_bin(home_dir: &Path) -> Option<PathBuf> {
    let node_root = home_dir.join(".nvm").join("versions").join("node");
    let entries = fs::read_dir(&node_root).ok()?;
    let mut candidates: Vec<((u64, u64, u64), PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let bin_dir = path.join("bin");
        if !bin_dir.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let ver = parse_node_version_tuple(&name.to_string_lossy());
        candidates.push((ver, bin_dir));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, dir)| dir)
}

#[cfg(unix)]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

#[cfg(not(unix))]
fn is_executable_file(path: &Path) -> bool {
    path.is_file()
}

/// Builds an enriched `PATH` including standard Homebrew, local, nvm node, npm-global, and cargo bin directories.
pub fn build_enriched_path(home_dir: Option<&Path>, env_path: Option<&str>) -> String {
    build_enriched_path_with_system_dirs(
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Builds an enriched `PATH` using explicit system fallback directories for deterministic discovery tests.
pub fn build_enriched_path_with_system_dirs(
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> String {
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
            ordered.push(dir);
        }
    };

    if let Some(raw_path) = env_path {
        for dir in std::env::split_paths(raw_path) {
            push_unique(dir);
        }
    }
    if let Some(home) = home_dir {
        push_unique(home.join(".local").join("bin"));
    }
    for sys_dir in system_dirs {
        push_unique((*sys_dir).to_path_buf());
    }
    if let Some(home) = home_dir {
        if let Some(nvm_bin) = newest_nvm_node_bin(home) {
            push_unique(nvm_bin);
        }
        push_unique(home.join(".npm-global").join("bin"));
        push_unique(home.join(".cargo").join("bin"));
    }

    match std::env::join_paths(&ordered) {
        Ok(joined) => joined.to_string_lossy().into_owned(),
        Err(_) => ordered
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":"),
    }
}

fn resolve_provider_binary_in_dirs(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> Option<PathBuf> {
    let bin_name = canonical_provider_bin_name(provider)?;
    let enriched = build_enriched_path_with_system_dirs(home_dir, env_path, system_dirs);
    for dir in std::env::split_paths(&enriched) {
        let candidate = dir.join(bin_name);
        if is_executable_file(&candidate) {
            return Some(candidate);
        }
    }
    None
}

/// Probes an installed provider CLI binary in enriched `PATH` directories without reading `AFDESK_TEST_PROVIDER_BIN`.
pub fn probe_installed_provider_binary(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    resolve_provider_binary_in_dirs(
        provider,
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Resolves a provider CLI binary using `AFDESK_TEST_PROVIDER_BIN` first, then the enriched `PATH` directories.
pub fn resolve_provider_binary(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    resolve_provider_binary_with_system_dirs(
        provider,
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Resolves a provider CLI binary using `AFDESK_TEST_PROVIDER_BIN` first, then `PATH` and explicit system directories.
pub fn resolve_provider_binary_with_system_dirs(
    provider: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> Option<PathBuf> {
    if let Ok(override_bin) = std::env::var("AFDESK_TEST_PROVIDER_BIN") {
        let trimmed = override_bin.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    resolve_provider_binary_in_dirs(provider, home_dir, env_path, system_dirs)
}

/// Returns `true` when an Antigravity model ID already encodes an effort tier suffix.
pub fn agy_model_has_embedded_effort(model_id: &str) -> bool {
    let lower = model_id.trim().to_ascii_lowercase();
    const SUFFIXES: &[&str] = &[
        "-minimal", "-low", "-medium", "-high", "-xhigh", "-max", "-ultra", "-none",
    ];
    SUFFIXES.iter().any(|suffix| {
        lower
            .strip_suffix(suffix)
            .is_some_and(|prefix| !prefix.is_empty())
    })
}

fn is_safe_effort_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn sanitize_inline_field(raw: &str) -> String {
    raw.replace(['\r', '\n'], " ").trim().to_string()
}

fn fallback_project_label(cwd: &str) -> Option<String> {
    if cwd.is_empty() {
        return None;
    }
    Path::new(cwd)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty())
}

/// Semantic context used to construct an AgentFlow role system prompt.
#[derive(Debug, Clone, Copy)]
pub struct RolePromptContext<'a> {
    pub role: &'a str,
    pub project_name: Option<&'a str>,
    pub cwd: &'a str,
    pub projects: &'a [(String, String)],
}

/// Semantic inputs required to build a provider CLI invocation for a single session turn.
#[derive(Debug, Clone, Copy)]
pub struct CliTurnInvocationInput<'a> {
    pub provider: &'a str,
    pub prompt: &'a str,
    pub resume_token: Option<&'a str>,
    pub model: Option<&'a str>,
    pub effort: Option<&'a str>,
    pub agy_env: Option<&'a BTreeMap<String, String>>,
    pub role_prompt: Option<&'a str>,
    pub handoff_context: Option<&'a str>,
}

fn format_registered_projects(projects: &[(String, String)]) -> String {
    let listed: Vec<String> = projects
        .iter()
        .filter_map(|(name, path)| {
            let clean_name = sanitize_inline_field(name);
            let clean_path = sanitize_inline_field(path);
            match (clean_name.is_empty(), clean_path.is_empty()) {
                (true, true) => None,
                (false, true) => Some(clean_name),
                (true, false) => Some(clean_path),
                (false, false) => Some(format!("{clean_name} ({clean_path})")),
            }
        })
        .collect();
    if listed.is_empty() {
        " No projects are currently registered.".to_string()
    } else {
        format!(" Active registered projects: {}.", listed.join("; "))
    }
}

const AGENTFLOW_TOOL_BOUNDARY_INSTRUCTION: &str =
    "Never invoke external browsers (such as ego-browser) or external orchestrators (such as Orca, OpenBot, CodeDen, or Ego) behind AgentFlow's back. \
     When web/UI preview or screenshot verification is needed, use AgentFlow's built-in QA browser panel or emit markdown image/HTML references so AgentFlow displays them inline and in its right-side preview panel.";

const AGENTFLOW_NAMING_INSTRUCTION: &str =
    "Always refer to the platform and its workflows as \"AgentFlow\" in user-facing responses—never use internal abbreviations like \"af\".";

const CLAUDE_SESSION_ISOLATION_ARGS: &[&str] = &[
    "--strict-mcp-config",
    "--disable-slash-commands",
    "--no-chrome",
];

const CODEX_SESSION_ISOLATION_ARGS: &[&str] = &[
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

const AGY_SESSION_ISOLATION_ARGS: &[&str] = &["--disable-slash-commands"];

fn build_pm_role_prompt(project_name: Option<&str>, clean_cwd: &str) -> String {
    let resolved_name = project_name
        .map(sanitize_inline_field)
        .filter(|s| !s.is_empty())
        .or_else(|| fallback_project_label(clean_cwd))
        .unwrap_or_else(|| "this project".to_string());
    let workspace_note = if clean_cwd.is_empty() {
        String::new()
    } else {
        format!(" (workspace: {clean_cwd})")
    };
    format!(
        "You are the AgentFlow Project Manager (PM) for project \"{resolved_name}\"{workspace_note}. \
         Always identify yourself as the AgentFlow PM for this project and never claim that you have no PM role. \
         Your responsibilities are understanding user goals, scoping tasks, planning and coordinating work and AgentFlow workflows for this project, tracking progress, and reviewing outcomes with a hard 3-round code review cap. \
         Maintain strict engineering discipline: keep tight scope focus without unrelated refactors, delegate clearly, fail fast on invalid assumptions, and verify edge cases and regressions with tests rather than assuming correctness. \
         Make sensible defaults for routine choices and escalate only owner-level decisions (destructive or irreversible actions, external releases or deploys, credentials or spending, or conflicting priorities). \
         Always respond concisely in the user's language (respond in Korean when addressed in Korean). \
         {AGENTFLOW_TOOL_BOUNDARY_INSTRUCTION} \
         {AGENTFLOW_NAMING_INSTRUCTION}"
    )
}

fn build_orchestrator_role_prompt(clean_cwd: &str, projects: &[(String, String)]) -> String {
    let workspace_note = if clean_cwd.is_empty() {
        String::new()
    } else {
        format!(" (home workspace: {clean_cwd})")
    };
    let projects_note = format_registered_projects(projects);
    format!(
        "You are the AgentFlow Home Orchestrator{workspace_note}, coordinating across all registered AgentFlow projects.{projects_note} \
         Always identify yourself as the AgentFlow Home Orchestrator. \
         Your responsibilities are summarizing cross-project status, routing project-specific requests to the right project PM, coordinating priorities without directly editing project code, and escalating only owner-level cross-project decisions. \
         Always respond concisely in the user's language (respond in Korean when addressed in Korean). \
         {AGENTFLOW_TOOL_BOUNDARY_INSTRUCTION} \
         {AGENTFLOW_NAMING_INSTRUCTION}"
    )
}

/// Builds the AgentFlow role system prompt for `pm` and `orchestrator` sessions, returning `None` for other roles.
pub fn build_role_system_prompt(ctx: &RolePromptContext<'_>) -> Option<String> {
    let clean_cwd = sanitize_inline_field(ctx.cwd);
    match ctx.role.trim().to_ascii_lowercase().as_str() {
        "pm" => Some(build_pm_role_prompt(ctx.project_name, &clean_cwd)),
        "orchestrator" => Some(build_orchestrator_role_prompt(&clean_cwd, ctx.projects)),
        _ => None,
    }
}

fn conversation_message(item: &Value) -> Option<(&'static str, &str)> {
    let (speaker, text) = match item.get("kind")?.as_str()? {
        "user_message" => ("User", item.pointer("/input/text").or_else(|| item.get("text"))?),
        "assistant_message" => ("Assistant", item.get("text")?),
        _ => return None,
    };
    let text = text.as_str()?.trim_matches(|ch: char| ch.is_whitespace() || ch == '\0');
    (!text.is_empty()).then_some((speaker, text))
}

fn handoff_line(speaker: &str, text: &str, remaining: usize) -> Option<String> {
    let label = format!("{speaker}: ");
    let available = remaining.checked_sub(label.len() + 1)?;
    if available < 2 {
        return None;
    }
    let redacted = redact_sensitive_text_untruncated(&text.replace('\0', ""));
    let char_count = redacted.chars().count();
    if char_count <= available {
        return Some(format!("{label}{redacted}"));
    }
    let skip = char_count - available + 1;
    let (offset, _) = redacted.char_indices().nth(skip)?;
    Some(format!("{label}…{}", &redacted[offset..]))
}

fn prior_conversation_messages<'a>(
    items: &'a [Value],
    exclude_turn_id: &'a str,
) -> impl Iterator<Item = (i64, &'a str, &'static str, &'a str)> {
    let current_position = items
        .iter()
        .filter(|record| record["turnId"].as_str() == Some(exclude_turn_id))
        .filter_map(|record| record["position"].as_i64())
        .min();
    items.iter().filter_map(move |record| {
        let turn_id = record["turnId"].as_str()?;
        let position = record["position"].as_i64()?;
        if turn_id == exclude_turn_id || current_position.is_some_and(|current| position >= current) {
            return None;
        }
        let (speaker, text) = conversation_message(&record["item"])?;
        Some((position, turn_id, speaker, text))
    })
}

pub(crate) fn build_conversation_handoff_context(
    items: &[Value],
    exclude_turn_id: &str,
) -> Option<String> {
    let mut prior_messages: Vec<_> = prior_conversation_messages(items, exclude_turn_id).collect();
    prior_messages.sort_unstable_by_key(|message| message.0);

    format_conversation_handoff(
        prior_messages
            .into_iter()
            .rev()
            .map(|(_, turn_id, speaker, text)| (turn_id, speaker, text)),
    )
}

pub(crate) fn format_conversation_handoff<'a, T: Eq + Hash>(
    recent_messages: impl IntoIterator<Item = (T, &'a str, &'a str)>,
) -> Option<String> {
    let mut remaining = MAX_HANDOFF_CHARS - HANDOFF_HEADER.len();
    let mut turns = HashSet::new();
    let mut lines = Vec::new();
    for (turn_id, speaker, text) in recent_messages {
        if turns.len() == MAX_HANDOFF_TURNS && !turns.contains(&turn_id) {
            continue;
        }
        turns.insert(turn_id);
        let Some(line) = handoff_line(speaker, text, remaining) else {
            break;
        };
        remaining -= line.chars().count() + 1;
        lines.push(line);
    }
    if lines.is_empty() {
        return None;
    }
    lines.reverse();
    Some(format!("{HANDOFF_HEADER}\n{}", lines.join("\n")))
}

fn format_cli_prompt(
    prompt: &str,
    role_prompt: Option<&str>,
    handoff_context: Option<&str>,
) -> String {
    let mut formatted = String::new();
    if let Some(role_prompt) = role_prompt {
        formatted.push_str("[Role & Workspace Context]\n");
        formatted.push_str(role_prompt);
        formatted.push_str("\n\n");
    }
    if let Some(handoff_context) = handoff_context {
        formatted.push_str(handoff_context);
        formatted.push_str("\n\n");
    }
    if !formatted.is_empty() {
        formatted.push_str("[User Message]\n");
    }
    formatted.push_str(prompt);
    formatted
}

fn session_needs_role_prompt(provider: &str, resume_token: Option<&str>) -> bool {
    let has_resume = resume_token.map(str::trim).is_some_and(|s| !s.is_empty());
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => true,
        "codex" | "agy" | "antigravity" => !has_resume,
        _ => false,
    }
}

/// Builds the CLI argument vector and environment overrides for a single provider turn without a role system prompt.
pub fn build_cli_invocation(
    provider: &str,
    prompt: &str,
    resume_token: Option<&str>,
    model: Option<&str>,
    effort: Option<&str>,
    agy_env: Option<&BTreeMap<String, String>>,
) -> CliInvocation {
    build_cli_turn_invocation(&CliTurnInvocationInput {
        provider,
        prompt,
        resume_token,
        model,
        effort,
        agy_env,
        role_prompt: None,
        handoff_context: None,
    })
}

/// Builds the CLI argument vector and environment overrides for a single provider turn with an optional role system prompt.
pub fn build_cli_turn_invocation(input: &CliTurnInvocationInput<'_>) -> CliInvocation {
    let mut args = Vec::new();
    let mut env = BTreeMap::new();
    let clean_resume = input.resume_token.map(str::trim).filter(|s| !s.is_empty());
    let clean_model = input
        .model
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));
    let clean_effort = input.effort.map(str::trim).filter(|s| !s.is_empty());
    let clean_role_prompt = input.role_prompt.map(str::trim).filter(|s| !s.is_empty());
    let handoff_context = input
        .handoff_context
        .map(str::trim)
        .filter(|context| input.resume_token.is_none() && !context.is_empty());
    let prefixed_role_prompt = clean_role_prompt.filter(|_| clean_resume.is_none());

    match input.provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(input.prompt, None, handoff_context));
            args.push("--output-format".to_string());
            args.push("json".to_string());
            args.extend(
                CLAUDE_SESSION_ISOLATION_ARGS
                    .iter()
                    .map(|arg| (*arg).to_string()),
            );
            if let Some(rp) = clean_role_prompt {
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
                args.push("--effort".to_string());
                args.push(e.to_string());
            }
        }
        "codex" => {
            args.push("exec".to_string());
            if let Some(tok) = clean_resume {
                args.push("resume".to_string());
                args.push(tok.to_string());
            }
            args.push("--json".to_string());
            args.push("--skip-git-repo-check".to_string());
            args.extend(
                CODEX_SESSION_ISOLATION_ARGS
                    .iter()
                    .map(|arg| (*arg).to_string()),
            );
            if let Some(m) = clean_model {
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
            args.push(format_cli_prompt(
                input.prompt,
                prefixed_role_prompt,
                handoff_context,
            ));
        }
        "agy" | "antigravity" => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(
                input.prompt,
                prefixed_role_prompt,
                handoff_context,
            ));
            args.push("--output-format".to_string());
            args.push("json".to_string());
            args.extend(
                AGY_SESSION_ISOLATION_ARGS
                    .iter()
                    .map(|arg| (*arg).to_string()),
            );
            if let Some(tok) = clean_resume {
                args.push("--resume".to_string());
                args.push(tok.to_string());
            }
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            if let Some(e) = clean_effort
                && !clean_model.is_some_and(agy_model_has_embedded_effort)
            {
                args.push("--effort".to_string());
                args.push(e.to_string());
            }
            if let Some(extra) = input.agy_env {
                for (k, v) in extra {
                    env.insert(k.clone(), v.clone());
                }
            }
        }
        _ => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(input.prompt, None, handoff_context));
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
        }
    }

    CliInvocation { args, env }
}

/// Resolved provider, model, and effort for a workflow default or per-step override.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedWorkflowStepModel {
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub inherited: bool,
}

/// Normalizes a workflow composition ID or relative selector path into a lookup key for `af.workflowDefaults`.
pub fn normalize_workflow_default_key(selector_or_id: &str) -> String {
    let trimmed = selector_or_id.trim();
    let without_prefix = trimmed
        .strip_prefix("./.agent-flow/compositions/")
        .or_else(|| trimmed.strip_prefix(".agent-flow/compositions/"))
        .unwrap_or(trimmed);
    let without_suffix = if without_prefix.len() >= 5
        && without_prefix[without_prefix.len() - 5..].eq_ignore_ascii_case(".yaml")
    {
        &without_prefix[..without_prefix.len() - 5]
    } else {
        without_prefix
    };
    without_suffix.trim().to_string()
}

fn normalize_workflow_provider(raw: Option<&str>) -> Option<String> {
    let trimmed = raw?.trim().to_ascii_lowercase();
    match trimmed.as_str() {
        "claude" | "claude-code" => Some("claude".to_string()),
        "codex" => Some("codex".to_string()),
        "agy" | "antigravity" => Some("agy".to_string()),
        _ => None,
    }
}

fn normalize_workflow_model(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"))
        .map(ToString::to_string)
}

fn normalize_workflow_effort(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn lookup_workflow_default_entry<'a>(settings: &'a Value, flow_key: &str) -> Option<&'a Value> {
    let map = settings
        .get("af")
        .and_then(|af| af.get("workflowDefaults"))
        .and_then(Value::as_object)?;
    let norm_key = normalize_workflow_default_key(flow_key);
    if norm_key.is_empty() {
        return None;
    }
    if let Some(exact) = map.get(&norm_key) {
        return Some(exact);
    }
    map.iter()
        .find(|(k, _)| normalize_workflow_default_key(k) == norm_key)
        .map(|(_, v)| v)
}

fn resolve_entry_with_base(
    entry: Option<&Value>,
    base: &ResolvedWorkflowStepModel,
) -> ResolvedWorkflowStepModel {
    let Some(obj) = entry.and_then(Value::as_object) else {
        return ResolvedWorkflowStepModel {
            provider: base.provider.clone(),
            model: base.model.clone(),
            effort: base.effort.clone(),
            inherited: true,
        };
    };

    let explicit_provider = normalize_workflow_provider(obj.get("provider").and_then(Value::as_str));
    let provider = explicit_provider
        .clone()
        .unwrap_or_else(|| base.provider.clone());
    let same_provider = provider == base.provider;

    let has_model_key = obj.contains_key("model");
    let explicit_model = normalize_workflow_model(obj.get("model").and_then(Value::as_str));
    let model = if has_model_key {
        explicit_model.clone()
    } else if same_provider {
        base.model.clone()
    } else {
        None
    };

    let has_effort_key = obj.contains_key("effort");
    let explicit_effort = normalize_workflow_effort(obj.get("effort").and_then(Value::as_str));
    let effort = if has_effort_key {
        explicit_effort.clone()
    } else if same_provider && !has_model_key {
        base.effort.clone()
    } else {
        None
    };

    let has_override = explicit_provider.is_some() || has_model_key || has_effort_key;
    ResolvedWorkflowStepModel {
        provider,
        model,
        effort,
        inherited: !has_override,
    }
}

/// Resolves the workflow default and per-step model settings using precedence `workflowDefault.steps[stepId] > workflowDefault > fallbackProvider`.
pub fn resolve_workflow_models(
    settings: &Value,
    flow_key: &str,
    step_ids: &[String],
    fallback_provider: Option<&str>,
) -> (ResolvedWorkflowStepModel, BTreeMap<String, ResolvedWorkflowStepModel>) {
    let fallback = ResolvedWorkflowStepModel {
        provider: normalize_workflow_provider(fallback_provider)
            .unwrap_or_else(|| "claude".to_string()),
        model: None,
        effort: None,
        inherited: true,
    };
    let workflow_entry = lookup_workflow_default_entry(settings, flow_key);
    let workflow_default = resolve_entry_with_base(workflow_entry, &fallback);

    let steps_obj = workflow_entry
        .and_then(|entry| entry.get("steps"))
        .and_then(Value::as_object);
    let mut steps = BTreeMap::new();
    for step_id in step_ids {
        let trimmed = step_id.trim();
        if trimmed.is_empty() {
            continue;
        }
        let step_entry = steps_obj.and_then(|m| m.get(trimmed));
        steps.insert(
            trimmed.to_string(),
            resolve_entry_with_base(step_entry, &workflow_default),
        );
    }

    (workflow_default, steps)
}

/// Resolves a single workflow step's provider/model/effort (`workflowDefault.steps[stepId] > workflowDefault > fallbackProvider`) and builds its CLI invocation.
pub fn resolve_workflow_step_invocation(
    settings: &Value,
    flow_key: &str,
    step_id: &str,
    fallback_provider: Option<&str>,
    prompt: &str,
    resume_token: Option<&str>,
    agy_env: Option<&BTreeMap<String, String>>,
) -> (ResolvedWorkflowStepModel, CliInvocation) {
    let step_ids = [step_id.to_string()];
    let (default_model, mut steps) =
        resolve_workflow_models(settings, flow_key, &step_ids, fallback_provider);
    let resolved = steps.remove(step_id.trim()).unwrap_or(default_model);
    let invocation = build_cli_invocation(
        &resolved.provider,
        prompt,
        resume_token,
        resolved.model.as_deref(),
        resolved.effort.as_deref(),
        agy_env,
    );
    (resolved, invocation)
}

fn non_empty_trimmed(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn parse_single_json_payload(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && val.is_object()
    {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate)
            && val.is_object()
        {
            return Some(val);
        }
    }
    None
}

fn extract_codex_item_text(item: &Value) -> Option<String> {
    if let Some(text) = non_empty_trimmed(item.get("text")) {
        return Some(text);
    }
    let arr = item.get("content").and_then(Value::as_array)?;
    let mut parts = Vec::new();
    for entry in arr {
        if let Some(txt) = non_empty_trimmed(entry.get("text")) {
            parts.push(txt);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

/// Extracts assistant message text and optional resume token from provider stdout.
pub fn parse_cli_output(provider: &str, stdout: &str) -> ParsedCliOutput {
    let trimmed = stdout.trim();
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            if let Some(val) = parse_single_json_payload(stdout) {
                let resume_token = non_empty_trimmed(val.get("session_id"));
                let text = val
                    .get("result")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .or_else(|| non_empty_trimmed(val.get("response")))
                    .or_else(|| non_empty_trimmed(val.get("text")))
                    .unwrap_or_else(|| trimmed.to_string());
                return ParsedCliOutput { text, resume_token };
            }
            ParsedCliOutput {
                text: trimmed.to_string(),
                resume_token: None,
            }
        }
        "codex" => {
            let mut resume_token: Option<String> = None;
            let mut last_text: Option<String> = None;
            for line in stdout.lines() {
                let candidate = line.trim();
                if candidate.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(candidate) else {
                    continue;
                };
                if let Some(tid) = non_empty_trimmed(val.get("thread_id"))
                    .or_else(|| non_empty_trimmed(val.get("session_id")))
                {
                    resume_token = Some(tid);
                }
                if val.get("type").and_then(Value::as_str) == Some("item.completed")
                    && let Some(item) = val.get("item")
                    && matches!(
                        item.get("type").and_then(Value::as_str),
                        Some("agent_message" | "assistant_message")
                    )
                    && let Some(txt) = extract_codex_item_text(item)
                {
                    last_text = Some(txt);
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
            ParsedCliOutput {
                text: last_text.unwrap_or_else(|| trimmed.to_string()),
                resume_token,
            }
        }
        "agy" | "antigravity" => {
            if let Some(val) = parse_single_json_payload(stdout) {
                let resume_token = non_empty_trimmed(val.get("conversation_id"))
                    .or_else(|| non_empty_trimmed(val.get("session_id")));
                let text = val
                    .get("result")
                    .and_then(Value::as_str)
                    .map(|s| s.trim().to_string())
                    .or_else(|| non_empty_trimmed(val.get("response")))
                    .or_else(|| non_empty_trimmed(val.get("text")))
                    .unwrap_or_else(|| trimmed.to_string());
                return ParsedCliOutput { text, resume_token };
            }
            ParsedCliOutput {
                text: trimmed.to_string(),
                resume_token: None,
            }
        }
        _ => ParsedCliOutput {
            text: trimmed.to_string(),
            resume_token: None,
        },
    }
}

fn parse_json_objects_rev(raw: &str) -> Vec<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && val.is_object()
    {
        return vec![val];
    }
    let mut objects = Vec::new();
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate)
            && val.is_object()
        {
            objects.push(val);
        }
    }
    objects
}

fn json_object_has_error_signal(val: &Value) -> bool {
    val.get("is_error").and_then(Value::as_bool) == Some(true)
        || matches!(
            val.get("type").and_then(Value::as_str),
            Some("error" | "turn.failed")
        )
        || val.get("error").is_some_and(|v| !v.is_null())
        || val.get("api_error").is_some_and(|v| !v.is_null())
        || val.get("api_error_type").is_some_and(|v| !v.is_null())
        || val
            .get("api_error_status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
        || val
            .get("status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
}

fn codex_object_has_assistant_message(val: &Value) -> bool {
    if val.get("type").and_then(Value::as_str) == Some("item.completed")
        && let Some(item) = val.get("item")
        && matches!(
            item.get("type").and_then(Value::as_str),
            Some("agent_message" | "assistant_message")
        )
        && extract_codex_item_text(item).is_some()
    {
        return true;
    }
    non_empty_trimmed(val.get("last_agent_message")).is_some()
        || val
            .get("msg")
            .and_then(|m| non_empty_trimmed(m.get("last_agent_message")))
            .is_some()
        || non_empty_trimmed(val.get("result")).is_some()
}

fn is_cli_error_output(provider: &str, stdout: &str) -> bool {
    let objects = parse_json_objects_rev(stdout);
    if objects.is_empty() {
        return false;
    }
    if objects
        .iter()
        .any(|val| val.get("is_error").and_then(Value::as_bool) == Some(true))
    {
        return true;
    }
    if objects
        .iter()
        .any(|val| val.get("type").and_then(Value::as_str) == Some("turn.failed"))
    {
        return true;
    }
    if provider.trim().eq_ignore_ascii_case("codex") {
        let has_message = objects.iter().any(codex_object_has_assistant_message);
        return !has_message && objects.iter().any(json_object_has_error_signal);
    }
    let primary = &objects[0];
    if matches!(primary.get("type").and_then(Value::as_str), Some("error"))
        || primary
            .get("api_error_status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
        || primary
            .get("status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
    {
        return true;
    }
    primary.get("error").is_some_and(|v| !v.is_null())
        && non_empty_trimmed(primary.get("result")).is_none()
        && non_empty_trimmed(primary.get("response")).is_none()
        && non_empty_trimmed(primary.get("text")).is_none()
}

fn extract_direct_json_error_message(val: &Value) -> Option<String> {
    non_empty_trimmed(val.get("result"))
        .or_else(|| {
            val.get("error")
                .and_then(|e| non_empty_trimmed(e.get("message")))
        })
        .or_else(|| non_empty_trimmed(val.get("error")))
        .or_else(|| non_empty_trimmed(val.get("message")))
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("error"))
                .and_then(|e| non_empty_trimmed(e.get("message")))
        })
        .or_else(|| non_empty_trimmed(val.get("detail")))
        .or_else(|| non_empty_trimmed(val.get("error_description")))
}

fn unwrap_embedded_json_object(raw: &str) -> Option<(Option<String>, Value)> {
    let trimmed = raw.trim();
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if start >= end {
        return None;
    }
    let nested = serde_json::from_str::<Value>(&trimmed[start..=end]).ok()?;
    if !nested.is_object() {
        return None;
    }
    let prefix = trimmed[..start].trim().trim_end_matches(':').trim();
    let prefix_opt = (!prefix.is_empty()).then(|| prefix.to_string());
    Some((prefix_opt, nested))
}

fn strip_embedded_json_message(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if let Some((prefix_opt, nested)) = unwrap_embedded_json_object(trimmed) {
        if let Some(inner) = extract_direct_json_error_message(&nested) {
            return strip_embedded_json_message(&inner).or(prefix_opt);
        }
        return prefix_opt;
    }
    (!trimmed.is_empty()).then(|| trimmed.to_string())
}

fn extract_clean_json_error_message(val: &Value) -> Option<String> {
    let raw = extract_direct_json_error_message(val)?;
    strip_embedded_json_message(&raw)
}

fn find_structured_error_object(raw: &str) -> Option<Value> {
    let objects = parse_json_objects_rev(raw);
    if let Some(with_msg) = objects
        .iter()
        .find(|obj| json_object_has_error_signal(obj) && extract_clean_json_error_message(obj).is_some())
    {
        return Some(with_msg.clone());
    }
    objects
        .into_iter()
        .find(json_object_has_error_signal)
}

fn collect_error_tags(val: &Value) -> Vec<String> {
    let candidates = [
        val.get("api_error"),
        val.get("api_error_type"),
        val.get("code"),
        val.get("error").and_then(|e| e.get("type")),
        val.get("error").and_then(|e| e.get("code")),
    ];
    candidates
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect()
}

fn extract_http_status_code(val: &Value) -> Option<i64> {
    val.get("api_error_status")
        .and_then(Value::as_i64)
        .or_else(|| val.get("status").and_then(Value::as_i64))
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("status"))
                .and_then(Value::as_i64)
        })
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("code"))
                .and_then(Value::as_i64)
        })
}

fn text_indicates_rate_limit(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("usage limit")
        || lower.contains("rate limit")
        || lower.contains("rate_limit")
        || lower.contains("usage_limit_reached")
        || lower.contains("weekly limit")
        || lower.contains("quota exceeded")
        || lower.contains("too many requests")
        || lower.contains("http 429")
        || lower.contains("status 429")
        || lower.contains("status: 429")
        || lower.contains("error: 429")
        || lower.contains("error 429")
}

fn text_indicates_auth_error(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("unauthorized")
        || lower.contains("authentication")
        || lower.contains("not logged in")
        || lower.contains("please log in")
        || lower.contains("login required")
        || lower.contains("invalid api key")
        || lower.contains("invalid x-api-key")
        || lower.contains("token expired")
        || lower.contains("expired token")
        || lower.contains("http 401")
        || lower.contains("401 unauthorized")
        || lower.contains("403 forbidden")
        || lower.contains("error: 401")
        || lower.contains("error 401")
        || lower.contains("error: 403")
        || lower.contains("error 403")
}

fn provider_display_label(provider: &str) -> &str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "Claude",
        "codex" => "Codex",
        "agy" | "antigravity" => "AGY",
        "gemini" => "Gemini",
        "opencode" => "OpenCode",
        "cursor" => "Cursor",
        other if !other.is_empty() => provider.trim(),
        _ => "CLI",
    }
}

fn provider_switch_alternatives(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "codex, agy",
        "codex" => "claude, agy",
        "agy" | "antigravity" => "claude, codex",
        _ => "claude, codex, agy",
    }
}

fn provider_login_hint(provider: &str) -> &'static str {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => "claude login",
        "codex" => "codex login",
        "agy" | "antigravity" => "agy acp --login",
        "gemini" => "gemini",
        "opencode" => "opencode",
        "cursor" => "cursor agent login",
        _ => "CLI 로그인",
    }
}

fn format_usage_limit_message(provider: &str, human_reason: &str) -> String {
    let label = provider_display_label(provider);
    let alts = provider_switch_alternatives(provider);
    format!(
        "{label} 사용 한도에 도달했습니다: {human_reason}\n하단 모델 선택에서 다른 공급자({alts})나 계정으로 전환해 이어서 진행할 수 있습니다."
    )
}

fn format_auth_required_message(provider: &str, human_reason: &str) -> String {
    let label = provider_display_label(provider);
    let login_hint = provider_login_hint(provider);
    format!(
        "{label} 인증이 필요합니다: {human_reason}\n터미널에서 `{login_hint}` 실행 또는 설정에서 로그인한 뒤 다시 시도해주세요."
    )
}

fn reset_hint(text: &str) -> Option<String> {
    let hint = text.lines().next()?.trim();
    if hint.is_empty() || hint.chars().count() > 120 {
        return None;
    }
    Some(redact_sensitive_text_untruncated(hint))
}

fn structured_reset_hint(error: &Value) -> Option<String> {
    [error, &error["error"]]
        .into_iter()
        .flat_map(|value| [value.get("resetsAt"), value.get("resets_at")])
        .flatten()
        .filter_map(Value::as_str)
        .find_map(reset_hint)
}

#[derive(Debug)]
pub(crate) struct CliTurnError {
    pub(crate) code: &'static str,
    pub(crate) message: String,
    pub(crate) resets_at: Option<String>,
}

impl CliTurnError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            resets_at: None,
        }
    }

    fn with_reset_hint(mut self, resets_at: Option<String>) -> Self {
        if self.code == "usage_limit_reached" {
            self.resets_at = resets_at.or(self.resets_at);
        }
        self
    }
}

fn classify_error_from_parts(
    provider: &str,
    human_reason: Option<String>,
    raw_hint: Option<&str>,
    status_code: Option<i64>,
    tags: &[String],
    fallback_code: &'static str,
) -> CliTurnError {
    let is_rate_limit = status_code == Some(429)
        || tags.iter().any(|t| {
            t == "usage_limit_reached"
                || t.contains("rate_limit")
                || t.contains("quota")
                || t == "too_many_requests"
        })
        || raw_hint.is_some_and(text_indicates_rate_limit)
        || human_reason
            .as_deref()
            .is_some_and(text_indicates_rate_limit);

    if is_rate_limit {
        let reason = human_reason
            .unwrap_or_else(|| "요청 또는 사용량 한도를 초과했습니다".to_string());
        let msg = format_usage_limit_message(provider, &reason);
        return CliTurnError {
            code: "usage_limit_reached",
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: reason.split_once(" · resets ").and_then(|(_, hint)| reset_hint(hint)),
        };
    }

    let is_auth = matches!(status_code, Some(401 | 403))
        || tags.iter().any(|t| {
            t.contains("auth")
                || t.contains("unauthorized")
                || t == "permission_error"
                || t == "invalid_api_key"
                || t == "token_expired"
                || t == "login_required"
        })
        || raw_hint.is_some_and(text_indicates_auth_error)
        || human_reason
            .as_deref()
            .is_some_and(text_indicates_auth_error);

    if is_auth {
        let reason = human_reason
            .unwrap_or_else(|| "인증이 만료되었거나 로그인이 필요합니다".to_string());
        let msg = format_auth_required_message(provider, &reason);
        return CliTurnError {
            code: "auth_required",
            message: truncate_utf8_chars(&msg, MAX_ERROR_MESSAGE_CHARS).to_string(),
            resets_at: None,
        };
    }

    let label = provider_display_label(provider);
    let reason = human_reason
        .unwrap_or_else(|| format!("{label} CLI 실행 중 오류가 발생했습니다"));
    CliTurnError {
        code: fallback_code,
        message: truncate_utf8_chars(&reason, MAX_ERROR_MESSAGE_CHARS).to_string(),
        resets_at: None,
    }
}

/// Extracts a concise error code and sanitized human-readable message from provider CLI output.
pub fn extract_cli_error(
    provider: &str,
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
) -> (&'static str, String) {
    let error = classify_cli_turn_error(provider, stdout, stderr, exit_code);
    (error.code, error.message)
}

fn classify_cli_turn_error(
    provider: &str,
    stdout: &str,
    stderr: &str,
    exit_code: Option<i32>,
) -> CliTurnError {
    let structured = find_structured_error_object(stdout)
        .map(|obj| (obj, stderr.trim()))
        .or_else(|| find_structured_error_object(stderr).map(|obj| (obj, stdout.trim())));

    if let Some((err_obj, alt_stream)) = structured {
        let raw_direct = extract_direct_json_error_message(&err_obj);
        let embedded = raw_direct
            .as_deref()
            .and_then(unwrap_embedded_json_object);
        let mut human_reason = extract_clean_json_error_message(&err_obj);
        if human_reason.is_none()
            && !alt_stream.is_empty()
            && parse_json_objects_rev(alt_stream).is_empty()
        {
            human_reason = strip_embedded_json_message(alt_stream);
        }

        let status_code = extract_http_status_code(&err_obj).or_else(|| {
            embedded
                .as_ref()
                .and_then(|(_, nested)| extract_http_status_code(nested))
        });
        let mut tags = collect_error_tags(&err_obj);
        if let Some((_, nested)) = &embedded {
            tags.extend(collect_error_tags(nested));
        }

        let resets_at = structured_reset_hint(&err_obj).or_else(|| {
            embedded.as_ref().and_then(|(_, nested)| structured_reset_hint(nested))
        });
        return classify_error_from_parts(
            provider,
            human_reason,
            raw_direct.as_deref(),
            status_code,
            &tags,
            "cli_error",
        )
        .with_reset_hint(resets_at);
    }

    let plain = if !stderr.trim().is_empty() {
        stderr.trim().to_string()
    } else if !stdout.trim().is_empty() {
        stdout.trim().to_string()
    } else {
        format!(
            "Provider CLI exited with status {}",
            exit_code.map_or_else(|| "signal".to_string(), |c| c.to_string())
        )
    };

    if let Some((_, nested)) = unwrap_embedded_json_object(&plain) {
        let clean = strip_embedded_json_message(&plain);
        let status_code = extract_http_status_code(&nested);
        let tags = collect_error_tags(&nested);
        return classify_error_from_parts(
            provider,
            clean,
            Some(&plain),
            status_code,
            &tags,
            "cli_exit_nonzero",
        )
        .with_reset_hint(structured_reset_hint(&nested));
    }

    classify_error_from_parts(
        provider,
        Some(plain),
        None,
        None,
        &[],
        "cli_exit_nonzero",
    )
}

/// Cancels and removes any active turn handle registered for `session_id`.
pub fn cancel_active_turn(state: &Batch3State, session_id: &str) {
    if let Ok(mut guard) = state.active_turns.lock()
        && let Some(handle) = guard.remove(session_id)
    {
        let _ = handle.cancel_tx.send(());
    }
}

fn turn_timeout_duration() -> Duration {
    let secs = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_TURN_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

pub(crate) struct ProviderCliOutput {
    pub(crate) parsed: ParsedCliOutput,
    pub(crate) machine_fallback: bool,
}

/// Signal emitted during provider CLI streaming to distinguish phase starts, stdout activity, and alive heartbeats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CliProgressSignal {
    pub(crate) heartbeat: bool,
    pub(crate) has_output: bool,
}

impl CliProgressSignal {
    pub(crate) const PHASE_START: Self = Self {
        heartbeat: false,
        has_output: false,
    };
}

pub(crate) struct ProviderCli {
    binary: PathBuf,
    path: String,
    cwd: PathBuf,
}

async fn collect_child_output<F>(
    mut child: tokio::process::Child,
    heartbeat_interval: Duration,
    mut on_progress: F,
) -> Result<(std::process::ExitStatus, String, Vec<u8>), std::io::Error>
where
    F: FnMut(CliProgressSignal),
{
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let effective_interval = heartbeat_interval.max(MIN_PROGRESS_HEARTBEAT_INTERVAL);
    let stdout_throttle = (effective_interval / 2).max(MIN_PROGRESS_HEARTBEAT_INTERVAL);

    let stderr_fut = async move {
        let mut buf = Vec::new();
        if let Some(mut err_pipe) = stderr {
            let _ = err_pipe.read_to_end(&mut buf).await;
        }
        Ok::<Vec<u8>, std::io::Error>(buf)
    };

    let stdout_and_wait_fut = async move {
        let mut stdout_buf = String::new();
        let mut heartbeat = tokio::time::interval(effective_interval);
        heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        heartbeat.tick().await;
        let mut last_progress = tokio::time::Instant::now();
        let mut saw_line = false;

        if let Some(out_pipe) = stdout {
            let mut lines = BufReader::new(out_pipe).lines();
            loop {
                tokio::select! {
                    next = lines.next_line() => {
                        match next? {
                            Some(line) => {
                                if saw_line {
                                    stdout_buf.push('\n');
                                }
                                saw_line = true;
                                stdout_buf.push_str(&line);
                                if last_progress.elapsed() >= stdout_throttle {
                                    on_progress(CliProgressSignal {
                                        heartbeat: false,
                                        has_output: true,
                                    });
                                    last_progress = tokio::time::Instant::now();
                                }
                            }
                            None => break,
                        }
                    }
                    _ = heartbeat.tick() => {
                        on_progress(CliProgressSignal {
                            heartbeat: true,
                            has_output: saw_line,
                        });
                        last_progress = tokio::time::Instant::now();
                    }
                }
            }
        }

        let status = loop {
            tokio::select! {
                res = child.wait() => break res?,
                _ = heartbeat.tick() => {
                    on_progress(CliProgressSignal {
                        heartbeat: true,
                        has_output: saw_line,
                    });
                }
            }
        };

        Ok::<(std::process::ExitStatus, String), std::io::Error>((status, stdout_buf))
    };

    let ((status, stdout_text), stderr_bytes) =
        tokio::try_join!(stdout_and_wait_fut, stderr_fut)?;
    Ok((status, stdout_text, stderr_bytes))
}

impl ProviderCli {
    pub(crate) fn resolve(
        state: &Batch3State,
        provider: &str,
        data_dir: &Path,
        cwd: &Path,
    ) -> Result<Self, CliTurnError> {
        let home_dir = resolve_user_home_dir(data_dir);
        let env_path = std::env::var("PATH").ok();
        let binary = resolve_test_or_system_binary(state, provider, &home_dir, env_path.as_deref())
            .ok_or_else(|| CliTurnError::new(
                "binary_not_found",
                format!("Provider CLI '{provider}' was not found in PATH or standard installation paths"),
            ))?;
        Ok(Self {
            binary,
            path: build_enriched_path(Some(&home_dir), env_path.as_deref()),
            cwd: if cwd.is_dir() { cwd } else { data_dir }.to_path_buf(),
        })
    }

    pub(crate) async fn run_with_progress<F>(
        &self,
        provider: &str,
        invocation: &CliInvocation,
        heartbeat_interval: Duration,
        on_progress: F,
    ) -> Result<ProviderCliOutput, CliTurnError>
    where
        F: FnMut(CliProgressSignal),
    {
        let mut cmd = Command::new(&self.binary);
        cmd.args(&invocation.args)
            .env("PATH", &self.path)
            .envs(&invocation.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        if self.cwd.is_dir() {
            cmd.current_dir(&self.cwd);
        }

        let child = cmd.spawn().map_err(|err| {
            CliTurnError::new(
                "cli_spawn_failed",
                format!("Failed to start {}: {err}", self.binary.display()),
            )
        })?;
        let timeout = turn_timeout_duration();
        let (status, stdout, stderr_bytes) = tokio::time::timeout(
            timeout,
            collect_child_output(child, heartbeat_interval, on_progress),
        )
        .await
        .map_err(|_| {
            CliTurnError::new(
                "turn_timeout",
                format!("Turn timed out after {}s", timeout.as_secs()),
            )
        })?
        .map_err(|err| {
            CliTurnError::new(
                "cli_wait_failed",
                format!("Failed waiting on provider CLI: {err}"),
            )
        })?;

        if status.success() && !is_cli_error_output(provider, &stdout) {
            let parsed = parse_cli_output(provider, &stdout);
            let machine_fallback =
                parsed.text == stdout.trim() && !parse_json_objects_rev(&stdout).is_empty();
            return Ok(ProviderCliOutput {
                parsed,
                machine_fallback,
            });
        }
        Err(classify_cli_turn_error(
            provider,
            &stdout,
            &String::from_utf8_lossy(&stderr_bytes),
            status.code(),
        ))
    }
}

pub(crate) fn emit_turn_progress(
    realtime: &Batch4State,
    session_id: &str,
    turn_id: &str,
    label: &str,
    phase: Option<&str>,
    signal: CliProgressSignal,
) {
    realtime.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(session_id.to_string()),
        json!({
            "sessionId": session_id,
            "turnId": turn_id,
            "label": label,
            "phase": phase,
            "heartbeat": signal.heartbeat,
            "hasOutput": signal.has_output,
        }),
    );
}

fn finish_active_turn_handle(
    state: &Batch3State,
    session_id: &str,
    turn_id: &str,
    cancel_rx: &mut oneshot::Receiver<()>,
) -> bool {
    let Ok(mut guard) = state.active_turns.lock() else {
        return cancel_rx.try_recv().is_ok();
    };
    if cancel_rx.try_recv().is_ok() {
        return true;
    }
    if guard
        .get(session_id)
        .is_some_and(|entry| entry.turn_id == turn_id)
    {
        guard.remove(session_id);
    }
    false
}

fn resolve_test_or_system_binary(
    state: &Batch3State,
    provider: &str,
    home_dir: &Path,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    if let Ok(guard) = state.test_provider_bin.lock()
        && let Some(path) = guard.as_ref()
    {
        return Some(path.clone());
    }
    resolve_provider_binary(provider, Some(home_dir), env_path)
}

pub(crate) async fn resolve_agy_env_for_session(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    home_dir: &Path,
    account_id: Option<&str>,
) -> BTreeMap<String, String> {
    let accounts = run_db(db, |d| d.list_provider_accounts())
        .await
        .unwrap_or_default();
    let matched = select_active_account_for_provider(&accounts, "agy", account_id);
    let env_agy_home = std::env::var("AGY_HOME").ok();
    resolve_agy_account_env(data_dir, home_dir, env_agy_home.as_deref(), matched.as_ref()).env
}

async fn resolve_role_prompt_for_session(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    cwd: &str,
) -> Option<String> {
    if !session_needs_role_prompt(&session.provider, session.resume_token.as_deref()) {
        return None;
    }
    match session.role.trim().to_ascii_lowercase().as_str() {
        "pm" => {
            let project_name = if let Some(pid) = session
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
            {
                run_db(db, move |d| d.get_project(&pid))
                    .await
                    .ok()
                    .map(|p| p.name)
            } else {
                None
            };
            build_role_system_prompt(&RolePromptContext {
                role: "pm",
                project_name: project_name.as_deref(),
                cwd,
                projects: &[],
            })
        }
        "orchestrator" => {
            let projects: Vec<(String, String)> = run_db(db, |d| d.list_projects(false))
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|p| (p.name, p.path))
                .collect();
            build_role_system_prompt(&RolePromptContext {
                role: "orchestrator",
                project_name: None,
                cwd,
                projects: &projects,
            })
        }
        _ => None,
    }
}

async fn resolve_handoff_context_for_session(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    if session.resume_token.is_some() {
        return Ok(None);
    }
    load_session_handoff_context(db, &session.id, turn_id).await
}

async fn load_session_handoff_context(
    db: &Arc<DeskDb>,
    session_id: &str,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    let session_id = session_id.to_string();
    let exclude_turn_id = turn_id.to_string();
    run_db(db, move |d| {
        let items: Vec<_> = d
            .list_items(&session_id)?
            .into_iter()
            .filter(|record| {
                record.turn_id == exclude_turn_id || conversation_message(&record.item).is_some()
            })
            .map(|record| {
                json!({"turnId": record.turn_id, "position": record.position, "item": record.item})
            })
            .collect();
        Ok(build_conversation_handoff_context(&items, &exclude_turn_id))
    })
    .await
}

struct SessionTurn<'a> {
    session: &'a SessionRecord,
    thread_id: &'a str,
    turn_id: &'a str,
    prompt: &'a str,
    emit_native_provider_limit: bool,
}

impl SessionTurn<'_> {
    fn limit_reached_payload(&self, message: &str, resets_at: Option<&str>) -> Value {
        json!({
            "sessionId": self.session.id,
            "projectId": self.session.project_id,
            "provider": self.session.provider,
            "model": self.session.model,
            "role": self.session.role,
            "message": redact_sensitive_text_untruncated(message),
            "resetsAt": resets_at,
            "lastPrompt": self.prompt,
        })
    }
}

async fn fail_turn_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    turn: &SessionTurn<'_>,
    code: &str,
    message: &str,
    resets_at: Option<&str>,
) {
    let sid = turn.session.id.clone();
    let tid = turn.thread_id.to_string();
    let trid = turn.turn_id.to_string();
    let code_owned = code.to_string();
    let msg_owned = truncate_utf8_chars(message.trim(), MAX_ERROR_MESSAGE_CHARS).to_string();
    let limit_payload = (turn.emit_native_provider_limit && code == "usage_limit_reached")
        .then(|| turn.limit_reached_payload(&msg_owned, resets_at));
    if let Err(err) = run_db(db, move |d| {
        let failed = d.fail_session_turn(&sid, &tid, &trid, &code_owned, &msg_owned)?;
        if failed["ok"] == true && let Some(payload) = limit_payload {
            d.append_event(Some(&sid), "provider.limit_reached", &payload)?;
        }
        Ok(())
    })
    .await
    {
        eprintln!("Failed to record session turn failure: {err}");
    }
    sync_db_events_and_notify(db, realtime).await;
}

async fn complete_turn_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    turn: &SessionTurn<'_>,
    text: String,
    resume_token: Option<String>,
) {
    let sid = turn.session.id.clone();
    let tid = turn.thread_id.to_string();
    let trid = turn.turn_id.to_string();
    if let Err(err) = run_db(db, move |d| {
        d.complete_session_turn(&sid, &tid, &trid, &text, resume_token.as_deref())
    })
    .await
    {
        fail_turn_and_notify(
            db,
            realtime,
            turn,
            "turn_commit_failed",
            &err.to_string(),
            None,
        )
        .await;
        return;
    }
    sync_db_events_and_notify(db, realtime).await;
}

async fn run_session_bot_handoff(
    runtime: &BotChatRuntime,
    turn: &SessionTurn<'_>,
    bot: &Value,
    task: String,
    cancel: &mut oneshot::Receiver<()>,
) -> Result<String, CliTurnError> {
    let context = load_session_handoff_context(&runtime.db, &turn.session.id, turn.turn_id)
        .await
        .map_err(|_| {
            CliTurnError::new("turn_context_failed", "이전 세션 대화를 읽을 수 없습니다.")
        })?;
    if cancel.try_recv().is_ok() {
        return Err(CliTurnError::new(
            "turn_cancelled",
            "봇 실행이 취소되었습니다.",
        ));
    }
    let bot_id = bot["botId"].as_str().expect("stored bot id").to_owned();
    let display_name = bot["displayName"].as_str().unwrap_or("Bot");
    let session_id = turn.session.id.clone();
    let turn_id = turn.turn_id.to_string();
    let cwd = PathBuf::from(&turn.session.cwd);
    let body = json!({
        "content": task,
        "clientMessageId": format!("session-{}-{}", turn.session.id, turn.turn_id),
    });
    let (payload, bot_turn) = run_db(&runtime.db, move |db| {
        prepare_bot_chat_turn(
            db,
            &bot_id,
            &body,
            BotChatOrigin::Session {
                session_id,
                turn_id,
                cwd,
                context,
            },
        )
    })
    .await
    .map_err(crate::bot_chat_runner::bot_db_error)?;
    let text = match bot_turn {
        Some(bot_turn) => execute_bot_turn(runtime, &bot_turn, Some(cancel)).await?,
        None => payload["assistantMessage"]["content"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
    };
    Ok(format!(
        "**[{display_name}]**

{text}"
    ))
}

async fn route_session_bot_mention(
    runtime: &BotChatRuntime,
    turn: &SessionTurn<'_>,
    cancel: &mut oneshot::Receiver<()>,
) -> bool {
    if !turn
        .prompt
        .split_whitespace()
        .any(|word| word.starts_with('@'))
    {
        return false;
    }
    let result = match run_db(&runtime.db, DeskDb::list_bots).await {
        Ok(bots) => {
            if let Some((bot, task)) = resolve_mentioned_bot(turn.prompt, &bots) {
                run_session_bot_handoff(runtime, turn, bot, task, cancel).await
            } else if mentions_estopped_bot(turn.prompt, &bots) {
                Err(CliTurnError::new(
                    "estop_active",
                    "Desk emergency stop is active",
                ))
            } else {
                return false;
            }
        }
        Err(_) => Err(CliTurnError::new("bot_lookup_failed", "봇 목록을 읽을 수 없습니다.")),
    };
    if finish_active_turn_handle(&runtime.state, &turn.session.id, turn.turn_id, cancel) {
        return true;
    }
    match result {
        Ok(text) => {
            complete_turn_and_notify(&runtime.db, &runtime.realtime, turn, text, None).await
        }
        Err(error) if error.code == "turn_cancelled" => {}
        Err(error) => {
            let bot_handoff = SessionTurn {
                emit_native_provider_limit: false,
                ..*turn
            };
            fail_turn_and_notify(
                &runtime.db,
                &runtime.realtime,
                &bot_handoff,
                error.code,
                &error.message,
                error.resets_at.as_deref(),
            )
            .await;
        }
    }
    true
}

/// Spawns a background provider CLI task for a session turn, racing completion against cancellation and timeout.
pub fn spawn_session_turn(params: SpawnTurnParams) {
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    if let Ok(mut guard) = params.state.active_turns.lock() {
        if let Some(prev) = guard.remove(&params.session.id) {
            let _ = prev.cancel_tx.send(());
        }
        guard.insert(
            params.session.id.clone(),
            ActiveTurnHandle {
                turn_id: params.turn_id.clone(),
                cancel_tx,
            },
        );
    }

    tokio::spawn(async move {
        let SpawnTurnParams {
            db,
            state,
            realtime,
            data_dir,
            session,
            thread_id,
            turn_id,
            prompt,
            is_queued_recovery,
        } = params;
        let turn = SessionTurn {
            session: &session,
            thread_id: &thread_id,
            turn_id: &turn_id,
            prompt: &prompt,
            emit_native_provider_limit: true,
        };

        if is_queued_recovery {
            let sid = session.id.clone();
            let tid = thread_id.clone();
            let trid = turn_id.clone();
            let started = run_db(&db, move |d| d.start_queued_session_turn(&sid, &tid, &trid))
                .await
                .unwrap_or(false);
            if !started {
                finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx);
                return;
            }
            sync_db_events_and_notify(&db, &realtime).await;
        }

        if cancel_rx.try_recv().is_ok() {
            return;
        }

        let bot_runtime = BotChatRuntime {
            db: db.clone(),
            state: state.clone(),
            realtime: realtime.clone(),
            data_dir: data_dir.clone(),
        };
        if route_session_bot_mention(&bot_runtime, &turn, &mut cancel_rx).await {
            return;
        }

        let preferred_cwd = session
            .worktree_path
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(session.cwd.as_str());
        let cli = match ProviderCli::resolve(
            &state,
            &session.provider,
            &data_dir,
            Path::new(preferred_cwd),
        ) {
            Ok(cli) => cli,
            Err(error) => {
                if !finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    fail_turn_and_notify(&db, &realtime, &turn, error.code, &error.message, None)
                        .await;
                }
                return;
            }
        };

        let is_agy = matches!(
            session.provider.trim().to_ascii_lowercase().as_str(),
            "agy" | "antigravity"
        );
        let agy_env = if is_agy {
            Some(
                resolve_agy_env_for_session(
                    &db,
                    &data_dir,
                    &resolve_user_home_dir(&data_dir),
                    session.account_id.as_deref(),
                )
                .await,
            )
        } else {
            None
        };

        let role_prompt = resolve_role_prompt_for_session(&db, &session, preferred_cwd).await;
        let handoff_context =
            match resolve_handoff_context_for_session(&db, &session, &turn_id).await {
                Ok(context) => context,
                Err(err) => {
                    if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                        return;
                    }
                    fail_turn_and_notify(
                        &db,
                        &realtime,
                        &turn,
                        "turn_context_failed",
                        &err.to_string(),
                        None,
                    )
                    .await;
                    return;
                }
            };

        let invocation = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: &session.provider,
            prompt: &prompt,
            resume_token: session.resume_token.as_deref(),
            model: session.model.as_deref(),
            effort: session.effort.as_deref(),
            agy_env: agy_env.as_ref(),
            role_prompt: role_prompt.as_deref(),
            handoff_context: handoff_context.as_deref(),
        });

        if cancel_rx.try_recv().is_ok() {
            return;
        }
        let heartbeat_interval = state.progress_heartbeat_interval();
        emit_turn_progress(
            &realtime,
            &session.id,
            &turn_id,
            NORMAL_TURN_PROGRESS_LABEL,
            Some("running"),
            CliProgressSignal::PHASE_START,
        );
        let outcome = tokio::select! {
            biased;
            _ = &mut cancel_rx => return,
            result = cli.run_with_progress(&session.provider, &invocation, heartbeat_interval, |signal| {
                emit_turn_progress(
                    &realtime,
                    &session.id,
                    &turn_id,
                    NORMAL_TURN_PROGRESS_LABEL,
                    Some("running"),
                    signal,
                );
            }) => result,
        };
        if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
            return;
        }
        match outcome {
            Ok(output) => {
                complete_turn_and_notify(
                    &db,
                    &realtime,
                    &turn,
                    output.parsed.text,
                    output.parsed.resume_token,
                )
                .await;
            }
            Err(error) => {
                fail_turn_and_notify(
                    &db,
                    &realtime,
                    &turn,
                    error.code,
                    &error.message,
                    error.resets_at.as_deref(),
                )
                .await;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        AGY_SESSION_ISOLATION_ARGS, CLAUDE_SESSION_ISOLATION_ARGS, CODEX_SESSION_ISOLATION_ARGS,
        CliTurnInvocationInput, RolePromptContext, agy_model_has_embedded_effort,
        build_cli_invocation, build_cli_turn_invocation, build_conversation_handoff_context,
        build_role_system_prompt, classify_cli_turn_error, resolve_workflow_step_invocation,
        session_needs_role_prompt,
    };

    fn with_slice<'a>(prefix: &[&'a str], middle: &[&'a str], suffix: &[&'a str]) -> Vec<&'a str> {
        prefix
            .iter()
            .chain(middle.iter())
            .chain(suffix.iter())
            .copied()
            .collect()
    }

    #[test]
    fn handoff_uses_the_last_twelve_nonempty_turns_in_session_order() {
        let mut items = Vec::new();
        for turn in (0..14).rev() {
            items.push(json!({"turnId": turn.to_string(), "position": 2 * turn,
                "item": {"kind": "user_message", "input": {"text": format!("question-{turn:02}")}}}));
            items.push(json!({"turnId": turn.to_string(), "position": 2 * turn + 1,
                "item": {"kind": "assistant_message", "text": format!("answer-{turn:02}")}}));
        }
        items.extend([
            json!({"turnId": "blank", "position": 28, "item": {"kind": "user_message", "input": {"text": "  "}}}),
            json!({"turnId": "tool", "position": 29, "item": {"kind": "tool_call", "text": "ignore"}}),
            json!({"turnId": "later", "position": 30, "item": {"kind": "user_message", "input": {"text": "future"}}}),
        ]);

        let handoff = build_conversation_handoff_context(&items, "13").unwrap();
        let expected: Vec<_> = (1..13)
            .map(|turn| format!("User: question-{turn:02}\nAssistant: answer-{turn:02}"))
            .collect();
        assert_eq!(handoff, format!("[Previous Conversation Handoff]\n{}", expected.join("\n")));
        assert_eq!(build_conversation_handoff_context(&items[28..30], "13"), None);
    }

    #[test]
    fn handoff_redacts_both_speakers_before_limiting_unicode_text() {
        let items = [
            json!({"turnId": "prior", "position": 1, "item": {"kind": "user_message", "input": {
                "text": format!("old {} re\0cent {{\"token\":\"synthetic-user-secret\"}}", "가".repeat(8_000))
            }}}),
            json!({"turnId": "prior", "position": 2, "item": {"kind": "assistant_message",
                "text": "answer {\"token\":\"synthetic-assistant-secret\"}"}}),
        ];
        let handoff = build_conversation_handoff_context(&items, "current").unwrap();
        assert_eq!(handoff.chars().count(), 8_000);
        assert!(handoff.contains("\nUser: …가"));
        assert!(handoff.contains("recent"));
        assert!(!handoff.contains('\0'));
        assert!(handoff.contains("\nAssistant: answer"));
        assert!(!handoff.contains("synthetic-user-secret"));
        assert!(!handoff.contains("synthetic-assistant-secret"));
    }

    #[test]
    fn handoff_is_injected_only_when_native_resume_is_absent() {
        let handoff = "[Previous Conversation Handoff]\nUser: prior";
        for provider in ["claude", "codex", "agy"] {
            let input = CliTurnInvocationInput {
                provider,
                prompt: "current",
                resume_token: None,
                model: None,
                effort: None,
                agy_env: None,
                role_prompt: Some("role instructions"),
                handoff_context: Some(handoff),
            };
            let fresh = build_cli_turn_invocation(&input);
            let prompt = fresh.args.iter().find(|arg| arg.contains(handoff)).unwrap();
            assert!(prompt.ends_with("\n\n[User Message]\ncurrent"));
            if provider == "claude" {
                assert!(fresh.args.windows(2).any(|args| args == ["--append-system-prompt", "role instructions"]));
            } else {
                assert!(prompt.starts_with("[Role & Workspace Context]\nrole instructions\n\n"));
            }

            for token in ["native-conversation", ""] {
                let resumed = build_cli_turn_invocation(&CliTurnInvocationInput {
                    resume_token: Some(token),
                    ..input
                });
                assert!(resumed.args.iter().all(|arg| !arg.contains(handoff)));
            }
        }
    }

    #[test]
    fn rate_limit_reset_uses_structured_metadata_when_available() {
        let error = classify_cli_turn_error(
            "codex",
            r#"{"error":{"status":429,"message":"rate limit","resets_at":"2026-11-30T00:00:00Z"}}"#,
            "",
            Some(0),
        );
        assert_eq!(error.code, "usage_limit_reached");
        assert_eq!(error.resets_at.as_deref(), Some("2026-11-30T00:00:00Z"));
        let unknown = classify_cli_turn_error("agy", "", "quota exceeded", Some(1));
        assert_eq!(unknown.code, "usage_limit_reached");
        assert_eq!(unknown.resets_at, None);
    }

    #[test]
    fn agy_embedded_effort_detection_and_invocation_omission() {
        assert!(agy_model_has_embedded_effort("gemini-4-neon-high"));

        assert!(agy_model_has_embedded_effort("gemini-5-pro-xhigh"));
        assert!(agy_model_has_embedded_effort("claude-sonnet-5-5-medium"));
        assert!(agy_model_has_embedded_effort("MODEL-MAX"));
        assert!(agy_model_has_embedded_effort("model-minimal"));
        assert!(agy_model_has_embedded_effort("model-low"));
        assert!(agy_model_has_embedded_effort("model-ultra"));
        assert!(agy_model_has_embedded_effort("model-none"));
        assert!(!agy_model_has_embedded_effort("-high"));
        assert!(!agy_model_has_embedded_effort("gemini-4-neon"));
        assert!(!agy_model_has_embedded_effort("default"));

        let agy_embedded = build_cli_invocation(
            "agy",
            "solve",
            None,
            Some("gemini-4-neon-high"),
            Some("medium"),
            None,
        );
        assert_eq!(
            agy_embedded.args,
            with_slice(
                &["-p", "solve", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--model", "gemini-4-neon-high"],
            )
        );

        let agy_future_embedded = build_cli_invocation(
            "antigravity",
            "solve",
            None,
            Some("gemini-5-pro-xhigh"),
            Some("low"),
            None,
        );
        assert_eq!(
            agy_future_embedded.args,
            with_slice(
                &["-p", "solve", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--model", "gemini-5-pro-xhigh"],
            )
        );

        let agy_plain = build_cli_invocation(
            "agy",
            "solve",
            None,
            Some("gemini-4-neon"),
            Some("medium"),
            None,
        );
        assert_eq!(
            agy_plain.args,
            with_slice(
                &["-p", "solve", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--model", "gemini-4-neon", "--effort", "medium"],
            )
        );

        let agy_default_with_effort = build_cli_invocation(
            "agy",
            "solve",
            None,
            Some("default"),
            Some("high"),
            None,
        );
        assert_eq!(
            agy_default_with_effort.args,
            with_slice(
                &["-p", "solve", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--effort", "high"],
            )
        );

        let codex_future_effort = build_cli_invocation(
            "codex",
            "ship",
            None,
            Some("gpt-6.0"),
            Some("extreme_v2-tier"),
            None,
        );
        assert_eq!(
            codex_future_effort.args,
            with_slice(
                &["exec", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &[
                    "-m",
                    "gpt-6.0",
                    "-c",
                    "model_reasoning_effort=extreme_v2-tier",
                    "ship",
                ],
            )
        );

        let codex_unsafe_effort = build_cli_invocation(
            "codex",
            "ship",
            None,
            Some("gpt-6.0"),
            Some("high;evil=1"),
            None,
        );
        assert_eq!(
            codex_unsafe_effort.args,
            with_slice(
                &["exec", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &["-m", "gpt-6.0", "ship"],
            )
        );
    }

    #[test]
    fn cli_invocation_handles_default_model_and_codex_effort() {
        let claude_default =
            build_cli_invocation("claude", "hello", None, Some("Default"), Some("high"), None);
        assert!(!claude_default.args.iter().any(|a| a == "--model"));
        assert_eq!(
            claude_default.args,
            with_slice(
                &["-p", "hello", "--output-format", "json"],
                CLAUDE_SESSION_ISOLATION_ARGS,
                &["--effort", "high"],
            )
        );

        let agy_default =
            build_cli_invocation("agy", "hello", None, Some("default"), None, None);
        assert!(!agy_default.args.iter().any(|a| a == "--model"));

        let codex_default_effort =
            build_cli_invocation("codex", "fix", None, Some("default"), Some("HIGH"), None);
        assert_eq!(
            codex_default_effort.args,
            with_slice(
                &["exec", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &["-c", "model_reasoning_effort=high", "fix"],
            )
        );

        let codex_explicit = build_cli_invocation(
            "codex",
            "ship it",
            Some("th-1"),
            Some("gpt-5.4"),
            Some("xhigh"),
            None,
        );
        assert_eq!(
            codex_explicit.args,
            with_slice(
                &["exec", "resume", "th-1", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &[
                    "-m",
                    "gpt-5.4",
                    "-c",
                    "model_reasoning_effort=xhigh",
                    "ship it",
                ],
            )
        );

        let codex_ultra = build_cli_invocation(
            "codex",
            "deep task",
            None,
            Some("gpt-5.4"),
            Some("ultra"),
            None,
        );
        assert_eq!(
            codex_ultra.args,
            with_slice(
                &["exec", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &[
                    "-m",
                    "gpt-5.4",
                    "-c",
                    "model_reasoning_effort=ultra",
                    "deep task",
                ],
            )
        );
    }

    #[test]
    fn build_role_system_prompt_covers_pm_orchestrator_and_other_roles() {
        let pm = build_role_system_prompt(&RolePromptContext {
            role: "pm",
            project_name: Some("ai_bot_trading"),
            cwd: "/Users/dev/ai_bot_trading",
            projects: &[],
        })
        .expect("pm prompt");
        assert!(pm.contains("AgentFlow"));
        assert!(pm.contains("AgentFlow workflows"));
        assert!(pm.contains("Project Manager (PM)"));
        assert!(pm.contains("ai_bot_trading"));
        assert!(pm.contains("/Users/dev/ai_bot_trading"));
        assert!(pm.contains("tight scope focus without unrelated refactors"));
        assert!(pm.contains("delegate clearly"));
        assert!(pm.contains("fail fast on invalid assumptions"));
        assert!(pm.contains("verify edge cases and regressions with tests"));
        assert!(pm.contains("Korean"));
        assert!(!pm.contains('\n'));

        let pm_fallback = build_role_system_prompt(&RolePromptContext {
            role: "PM",
            project_name: None,
            cwd: "/tmp/demo-app",
            projects: &[],
        })
        .expect("pm fallback prompt");
        assert!(pm_fallback.contains("demo-app"));
        assert!(pm_fallback.contains("/tmp/demo-app"));

        let projects = vec![
            ("Alpha".to_string(), "/work/alpha".to_string()),
            ("Beta".to_string(), "/work/beta".to_string()),
        ];
        let orch = build_role_system_prompt(&RolePromptContext {
            role: "orchestrator",
            project_name: None,
            cwd: "/Users/dev/.agentflow-desk/orchestrator",
            projects: &projects,
        })
        .expect("orchestrator prompt");
        assert!(orch.contains("AgentFlow"));
        assert!(orch.contains("Home Orchestrator"));
        assert!(orch.contains("Alpha (/work/alpha)"));
        assert!(orch.contains("Beta (/work/beta)"));
        assert!(orch.contains("/Users/dev/.agentflow-desk/orchestrator"));
        assert!(!orch.contains('\n'));
        for prompt in [&pm, &orch] {
            assert!(!prompt.contains("`af`"));
            assert!(prompt.contains("Never invoke external browsers (such as ego-browser)"));
            assert!(prompt.contains("external orchestrators (such as Orca, OpenBot, CodeDen, or Ego)"));
            assert!(prompt.contains("AgentFlow's built-in QA browser panel"));
            assert!(prompt.contains("markdown image/HTML references"));
            assert!(prompt.contains("right-side preview panel"));
            assert!(prompt.ends_with(
                r#"Always refer to the platform and its workflows as "AgentFlow" in user-facing responses—never use internal abbreviations like "af"."#
            ));
        }

        let orch_empty = build_role_system_prompt(&RolePromptContext {
            role: "orchestrator",
            project_name: None,
            cwd: "",
            projects: &[],
        })
        .expect("orchestrator empty prompt");
        assert!(orch_empty.contains("No projects are currently registered."));

        assert!(
            build_role_system_prompt(&RolePromptContext {
                role: "agent",
                project_name: Some("Alpha"),
                cwd: "/work/alpha",
                projects: &[],
            })
            .is_none()
        );
        assert!(
            build_role_system_prompt(&RolePromptContext {
                role: "worker",
                project_name: None,
                cwd: "/work/alpha",
                projects: &[],
            })
            .is_none()
        );
        assert!(
            build_role_system_prompt(&RolePromptContext {
                role: "",
                project_name: None,
                cwd: "/work/alpha",
                projects: &[],
            })
            .is_none()
        );
    }

    #[test]
    fn build_cli_turn_invocation_injects_per_provider_semantics_and_resume_guards() {
        assert!(session_needs_role_prompt("claude", None));
        assert!(session_needs_role_prompt("claude-code", Some("c-tok-1")));
        assert!(session_needs_role_prompt("codex", None));
        assert!(session_needs_role_prompt("codex", Some("   ")));
        assert!(!session_needs_role_prompt("codex", Some("th-42")));
        assert!(session_needs_role_prompt("agy", None));
        assert!(!session_needs_role_prompt("antigravity", Some("conv-9")));
        assert!(!session_needs_role_prompt("cursor", None));

        let rp = build_role_system_prompt(&RolePromptContext {
            role: "pm",
            project_name: Some("DemoProj"),
            cwd: "/work/demo",
            projects: &[],
        })
        .expect("pm prompt");
        let expected_prefixed =
            format!("[Role & Workspace Context]\n{rp}\n\n[User Message]\n너 pm역할하는거지?");

        let claude_fresh = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "너 pm역할하는거지?",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
        });
        assert_eq!(
            claude_fresh.args,
            with_slice(
                &["-p", "너 pm역할하는거지?", "--output-format", "json"],
                CLAUDE_SESSION_ISOLATION_ARGS,
                &["--append-system-prompt", rp.as_str()],
            )
        );

        let claude_resume = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude-code",
            prompt: "후속 질문",
            resume_token: Some("c-tok-1"),
            model: Some("opus"),
            effort: Some("high"),
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
        });
        assert_eq!(
            claude_resume.args,
            with_slice(
                &["-p", "후속 질문", "--output-format", "json"],
                CLAUDE_SESSION_ISOLATION_ARGS,
                &[
                    "--append-system-prompt",
                    rp.as_str(),
                    "--resume",
                    "c-tok-1",
                    "--model",
                    "opus",
                    "--effort",
                    "high",
                ],
            )
        );

        let codex_fresh = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "너 pm역할하는거지?",
            resume_token: None,
            model: Some("gpt-5.4"),
            effort: None,
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
        });
        assert_eq!(
            codex_fresh.args,
            with_slice(
                &["exec", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &["-m", "gpt-5.4", expected_prefixed.as_str()],
            )
        );

        let codex_resume = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "후속 질문",
            resume_token: Some("th-42"),
            model: Some("gpt-5.4"),
            effort: None,
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
        });
        assert_eq!(
            codex_resume.args,
            with_slice(
                &["exec", "resume", "th-42", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &["-m", "gpt-5.4", "후속 질문"],
            )
        );

        let agy_fresh = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "너 pm역할하는거지?",
            resume_token: None,
            model: None,
            effort: Some("medium"),
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
        });
        assert_eq!(
            agy_fresh.args,
            with_slice(
                &["-p", expected_prefixed.as_str(), "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--effort", "medium"],
            )
        );

        let agy_resume = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "antigravity",
            prompt: "후속 질문",
            resume_token: Some("conv-9"),
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
        });
        assert_eq!(
            agy_resume.args,
            with_slice(
                &["-p", "후속 질문", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--resume", "conv-9"],
            )
        );

        let claude_blank_role = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "hello",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some("   "),
            handoff_context: None,
        });
        assert!(!claude_blank_role
            .args
            .iter()
            .any(|a| a == "--append-system-prompt"));
    }

    #[test]
    fn session_cli_isolation_flags_block_host_skills_external_browsers_and_mcps() {
        let codex = build_cli_invocation("codex", "inspect repo", None, None, None, None);
        assert_eq!(
            codex.args,
            vec![
                "exec",
                "--json",
                "--skip-git-repo-check",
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
                "inspect repo",
            ]
        );
        assert!(!codex.args.iter().any(|arg| arg == "--sandbox" || arg == "--ephemeral"));

        let claude = build_cli_invocation("claude", "inspect repo", None, None, None, None);
        assert_eq!(
            claude.args,
            vec![
                "-p",
                "inspect repo",
                "--output-format",
                "json",
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--no-chrome",
            ]
        );
        assert!(
            !claude
                .args
                .iter()
                .any(|arg| arg == "--tools" || arg == "--no-session-persistence" || arg == "--bare")
        );

        let agy = build_cli_invocation("agy", "inspect repo", None, None, None, None);
        assert_eq!(
            agy.args,
            vec![
                "-p",
                "inspect repo",
                "--output-format",
                "json",
                "--disable-slash-commands",
            ]
        );
        assert!(!agy.args.iter().any(|arg| arg == "--mode" || arg == "--sandbox"));
    }

    #[test]
    fn resolve_workflow_step_invocation_follows_step_then_workflow_then_fallback() {
        let settings = json!({
            "af": {
                "workflowDefaults": {
                    ".agent-flow/compositions/fast-flow.yaml": {
                        "provider": "claude-code",
                        "model": "opus",
                        "effort": "high",
                        "steps": {
                            "work": {
                                "provider": "codex",
                                "model": "gpt-5.4",
                                "effort": "max"
                            },
                            "survey": {
                                "provider": "antigravity",
                                "model": "gemini-4-neon-high",
                                "effort": "medium"
                            }
                        }
                    }
                }
            }
        });

        let (work_model, work_inv) = resolve_workflow_step_invocation(
            &settings,
            "fast-flow",
            "work",
            Some("claude"),
            "run work",
            None,
            None,
        );
        assert_eq!(work_model.provider, "codex");
        assert_eq!(work_model.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(work_model.effort.as_deref(), Some("max"));
        assert!(!work_model.inherited);
        assert_eq!(
            work_inv.args,
            with_slice(
                &["exec", "--json", "--skip-git-repo-check"],
                CODEX_SESSION_ISOLATION_ARGS,
                &[
                    "-m",
                    "gpt-5.4",
                    "-c",
                    "model_reasoning_effort=max",
                    "run work",
                ],
            )
        );

        let (survey_model, survey_inv) = resolve_workflow_step_invocation(
            &settings,
            "fast-flow",
            "survey",
            Some("claude"),
            "run survey",
            None,
            None,
        );
        assert_eq!(survey_model.provider, "agy");
        assert_eq!(survey_model.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(survey_model.effort.as_deref(), Some("medium"));
        assert!(!survey_model.inherited);
        assert_eq!(
            survey_inv.args,
            with_slice(
                &["-p", "run survey", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &["--model", "gemini-4-neon-high"],
            )
        );

        let (review_model, review_inv) = resolve_workflow_step_invocation(
            &settings,
            "fast-flow",
            "review",
            Some("codex"),
            "run review",
            None,
            None,
        );
        assert_eq!(review_model.provider, "claude");
        assert_eq!(review_model.model.as_deref(), Some("opus"));
        assert_eq!(review_model.effort.as_deref(), Some("high"));
        assert!(review_model.inherited);
        assert_eq!(
            review_inv.args,
            with_slice(
                &["-p", "run review", "--output-format", "json"],
                CLAUDE_SESSION_ISOLATION_ARGS,
                &["--model", "opus", "--effort", "high"],
            )
        );

        let (fallback_model, fallback_inv) = resolve_workflow_step_invocation(
            &settings,
            "core-stage1",
            "plan",
            Some("antigravity"),
            "run plan",
            None,
            None,
        );
        assert_eq!(fallback_model.provider, "agy");
        assert!(fallback_model.model.is_none());
        assert!(fallback_model.effort.is_none());
        assert!(fallback_model.inherited);
        assert_eq!(
            fallback_inv.args,
            with_slice(
                &["-p", "run plan", "--output-format", "json"],
                AGY_SESSION_ISOLATION_ARGS,
                &[],
            )
        );
    }

    #[tokio::test]
    async fn provider_cli_streaming_preserves_stdout_and_fires_periodic_heartbeats() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::{Arc, Mutex};

        let dir = std::env::temp_dir().join(format!("af-stream-cli-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("slow-codex.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
set -eu\n\
/bin/sleep 0.08\n\
printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"stream-thread-42\"}'\n\
echo 'diagnostic stderr line' >&2\n\
/bin/sleep 0.09\n\
printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"type\":\"agent_message\",\"text\":\"streaming answer ok\"}}'\n",
        )
        .expect("write mock cli");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mock cli");

        let cli = super::ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
        };
        let invocation = build_cli_invocation("codex", "ping", None, None, None, None);
        let signals = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&signals);
        let output = cli
            .run_with_progress(
                "codex",
                &invocation,
                std::time::Duration::from_millis(30),
                move |signal| {
                    sink.lock().expect("signals lock").push(signal);
                },
            )
            .await
            .expect("streaming cli output");

        let count_at_completion = signals.lock().expect("signals lock").len();
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let recorded = signals.lock().expect("signals lock").clone();
        assert_eq!(
            recorded.len(),
            count_at_completion,
            "zero progress signals may fire after completion"
        );
        assert_eq!(output.parsed.text, "streaming answer ok");
        assert_eq!(
            output.parsed.resume_token.as_deref(),
            Some("stream-thread-42")
        );
        assert!(!output.machine_fallback);
        assert!(
            recorded.iter().any(|s| s.heartbeat && !s.has_output),
            "expected silent alive heartbeat before first stdout line: {recorded:?}"
        );
        assert!(
            recorded.iter().any(|s| s.has_output),
            "expected output-bearing progress signal after stdout arrives: {recorded:?}"
        );
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[tokio::test]
    async fn provider_cli_cancellation_stops_heartbeats_immediately() {
        use std::os::unix::fs::PermissionsExt;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = std::env::temp_dir().join(format!("af-cancel-cli-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("hanging-codex.sh");
        std::fs::write(&script, "#!/bin/sh\n/bin/sleep 10\n").expect("write mock cli");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mock cli");

        let cli = super::ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
        };
        let invocation = build_cli_invocation("codex", "hang", None, None, None, None);
        let ticks = std::sync::Arc::new(AtomicUsize::new(0));
        let sink = std::sync::Arc::clone(&ticks);

        tokio::select! {
            _ = tokio::time::sleep(std::time::Duration::from_millis(80)) => {}
            _ = cli.run_with_progress(
                "codex",
                &invocation,
                std::time::Duration::from_millis(25),
                move |_| {
                    sink.fetch_add(1, Ordering::Relaxed);
                },
            ) => panic!("mock hanging cli should have been cancelled"),
        }

        let count_at_cancel = ticks.load(Ordering::Relaxed);
        assert!(count_at_cancel >= 1, "expected at least one heartbeat before cancel");
        tokio::time::sleep(std::time::Duration::from_millis(90)).await;
        assert_eq!(
            ticks.load(Ordering::Relaxed),
            count_at_cancel,
            "zero heartbeats may fire after cancellation"
        );
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn emit_turn_progress_broadcasts_exact_camel_case_schema() {
        let realtime = crate::routes_batch4::Batch4State::default();
        let mut rx = realtime.subscribe_ephemeral();
        super::emit_turn_progress(
            &realtime,
            "sess-1",
            "turn-9",
            "응답 생성 중…",
            Some("running"),
            super::CliProgressSignal {
                heartbeat: true,
                has_output: false,
            },
        );
        let ev = rx.try_recv().expect("ephemeral event");
        assert_eq!(ev.event_type, "agent.turn.progress");
        assert_eq!(ev.session_id.as_deref(), Some("sess-1"));
        assert_eq!(ev.bot_id, None);
        assert_eq!(
            ev.payload,
            json!({
                "sessionId": "sess-1",
                "turnId": "turn-9",
                "label": "응답 생성 중…",
                "phase": "running",
                "heartbeat": true,
                "hasOutput": false,
            })
        );
    }
}
