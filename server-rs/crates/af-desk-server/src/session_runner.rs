use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::validation::truncate_utf8_chars;
use af_desk_db::write_usage::CodexCumulativeContext;
use af_desk_db::{
    DbError, DeskDb, RecordRateLimitWindowInput, RecordTurnUsageInput, SessionRecord,
    normalize_autonomy_level, normalize_provider_id, read_settings_json,
};
use af_redact::redact_sensitive_text_untruncated;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::agent_instructions::{load_effective_instructions, project_instructions_path};
use crate::agy_account::{resolve_agy_account_env, resolve_user_home_dir};
use crate::agy_acp::{AcpTurnPlan, AcpTurnRequest, build_agy_acp_invocation, run_agy_acp_turn};
use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, execute_bot_turn, mentions_estopped_bot, prepare_bot_chat_turn,
    resolve_mentioned_bot,
};
use crate::routes_batch1::run_db;
use crate::routes_batch2::providers_secrets::select_active_account_for_provider;
use crate::routes_batch3::{ActiveTurnHandle, Batch3State};
use crate::routes_batch4::{Batch4State, sync_db_events_and_notify};
use crate::turn_files::FileEvidence;

const DEFAULT_TURN_TIMEOUT_SECS: u64 = 600;
const DEFAULT_CANCEL_TIMEOUT_MS: u64 = 600;
/// Codex server-side startup budget before client startup timeout expires.
pub const CODEX_SERVER_STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
/// Codex client startup wait timeout; strictly greater than `CODEX_SERVER_STARTUP_TIMEOUT`.
pub const CODEX_CLIENT_STARTUP_TIMEOUT: Duration = Duration::from_secs(30);
pub(crate) const DEFAULT_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5);
pub(crate) const MIN_PROGRESS_HEARTBEAT_INTERVAL: Duration = Duration::from_millis(10);
const NORMAL_TURN_PROGRESS_LABEL: &str = "응답 생성 중…";
const MAX_ERROR_MESSAGE_CHARS: usize = 2000;
pub(crate) const MAX_HANDOFF_TURNS: usize = 12;
const MAX_HANDOFF_CHARS: usize = 8_000;
const HANDOFF_HEADER: &str = "[Previous Conversation Handoff]";
/// Hard byte cap for buffered provider CLI stdout (1 MiB).
pub const MAX_CLI_STDOUT_BYTES: usize = 1_048_576;
/// Hard byte cap for buffered provider CLI stderr (64 KiB).
pub const MAX_CLI_STDERR_BYTES: usize = 65_536;
const PIPE_READ_CHUNK_BYTES: usize = 8_192;
const DEFAULT_PGID_REAP_GRACE: Duration = Duration::from_secs(2);
const PGID_POLL_INTERVAL: Duration = Duration::from_millis(20);
const POST_EXIT_PIPE_DRAIN_GRACE: Duration = Duration::from_millis(100);

/// Structural tool-access tier enforced via provider CLI flags.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ToolProfile {
    NoTools,
    ReadOnlyExplorer,
    #[default]
    WriteWorker,
}

/// Explicit per-turn permission policy enforced across provider CLIs and AGY ACP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnPermissionPolicy {
    ReadOnly,
    UnattendedReject,
    Supervised,
    #[default]
    WorkspaceAutoEdit,
    FullBypass,
}

/// Resolves the effective workspace autonomy level following `session explicit -> project.autonomy -> project.autonomy_mode -> settings.autonomy.default -> "auto"`, protecting unattended sessions from inheriting elevated autonomy.
pub fn resolve_effective_session_autonomy(
    session: &SessionRecord,
    project_autonomy: Option<&str>,
    project_autonomy_mode: Option<&str>,
    settings_autonomy_default: Option<&str>,
) -> String {
    if is_unattended_session(session) {
        return session.autonomy.clone();
    }
    if session
        .start_meta
        .as_ref()
        .and_then(|meta| meta.get("autonomyExplicit"))
        .and_then(Value::as_bool)
        == Some(true)
    {
        return session.autonomy.clone();
    }
    normalize_autonomy_level(project_autonomy)
        .or_else(|| normalize_autonomy_level(project_autonomy_mode))
        .or_else(|| normalize_autonomy_level(settings_autonomy_default))
        .or_else(|| normalize_autonomy_level(Some(&session.autonomy)))
        .unwrap_or("auto")
        .to_string()
}

/// Resolves the effective per-turn permission policy from session role, unattended status, and an explicit effective autonomy level.
pub fn resolve_turn_permission_policy_with_effective(
    session: &SessionRecord,
    tool_profile: ToolProfile,
    effective_autonomy: &str,
) -> TurnPermissionPolicy {
    match tool_profile {
        ToolProfile::ReadOnlyExplorer => TurnPermissionPolicy::ReadOnly,
        ToolProfile::NoTools => TurnPermissionPolicy::UnattendedReject,
        ToolProfile::WriteWorker => {
            if is_unattended_session(session) && !effective_autonomy.eq_ignore_ascii_case("full") {
                return TurnPermissionPolicy::UnattendedReject;
            }
            if session.plan_mode {
                return TurnPermissionPolicy::ReadOnly;
            }
            match effective_autonomy.trim().to_ascii_lowercase().as_str() {
                "full" => TurnPermissionPolicy::FullBypass,
                "supervised" => TurnPermissionPolicy::Supervised,
                "read_only" | "readonly" | "read-only" => TurnPermissionPolicy::ReadOnly,
                _ => TurnPermissionPolicy::WorkspaceAutoEdit,
            }
        }
    }
}

/// Resolves the effective per-turn permission policy from session role, unattended status, and stored session autonomy.
pub fn resolve_turn_permission_policy(
    session: &SessionRecord,
    tool_profile: ToolProfile,
) -> TurnPermissionPolicy {
    resolve_turn_permission_policy_with_effective(session, tool_profile, &session.autonomy)
}

fn effective_permission_policy(
    tool_profile: ToolProfile,
    requested: TurnPermissionPolicy,
) -> TurnPermissionPolicy {
    match tool_profile {
        ToolProfile::ReadOnlyExplorer => TurnPermissionPolicy::ReadOnly,
        ToolProfile::NoTools => {
            if requested == TurnPermissionPolicy::ReadOnly {
                TurnPermissionPolicy::ReadOnly
            } else {
                TurnPermissionPolicy::UnattendedReject
            }
        }
        ToolProfile::WriteWorker => requested,
    }
}

fn effective_tool_profile_for_policy(
    tool_profile: ToolProfile,
    policy: TurnPermissionPolicy,
) -> ToolProfile {
    match policy {
        TurnPermissionPolicy::UnattendedReject => ToolProfile::NoTools,
        TurnPermissionPolicy::ReadOnly => match tool_profile {
            ToolProfile::NoTools => ToolProfile::NoTools,
            ToolProfile::ReadOnlyExplorer | ToolProfile::WriteWorker => {
                ToolProfile::ReadOnlyExplorer
            }
        },
        TurnPermissionPolicy::Supervised
        | TurnPermissionPolicy::WorkspaceAutoEdit
        | TurnPermissionPolicy::FullBypass => tool_profile,
    }
}

/// Resolves the structural tool profile for a session role.
pub fn tool_profile_for_session_role(role: &str) -> ToolProfile {
    match role.trim().to_ascii_lowercase().as_str() {
        "orchestrator" | "explorer" | "researcher" | "readonly" | "read-only" => {
            ToolProfile::ReadOnlyExplorer
        }
        _ => ToolProfile::WriteWorker,
    }
}

/// Returns `true` when `session` was initiated by an unattended background trigger rather than a human user.
pub(crate) fn is_unattended_session(session: &SessionRecord) -> bool {
    if session.automation_run_id.is_some() {
        return true;
    }
    let kind = match &session.started_by {
        Value::String(s) => s.trim(),
        Value::Object(obj) => obj
            .get("kind")
            .or_else(|| obj.get("type"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default(),
        _ => "",
    };
    !kind.is_empty()
        && !kind.eq_ignore_ascii_case("human")
        && !kind.eq_ignore_ascii_case("user")
}

/// Resolves the effective tool profile using an explicitly resolved effective autonomy level.
pub fn effective_session_tool_profile_with_autonomy(
    session: &SessionRecord,
    effective_autonomy: &str,
) -> ToolProfile {
    let base = tool_profile_for_session_role(&session.role);
    if is_unattended_session(session) && !effective_autonomy.eq_ignore_ascii_case("full") {
        match base {
            ToolProfile::WriteWorker => ToolProfile::NoTools,
            other => other,
        }
    } else {
        base
    }
}

/// Resolves the effective tool profile for a session, clamping unattended non-`full` sessions so unexpected permissions are rejected immediately.
pub fn effective_session_tool_profile(session: &SessionRecord) -> ToolProfile {
    effective_session_tool_profile_with_autonomy(session, &session.autonomy)
}

pub(crate) fn apply_unattended_cli_guards(
    provider: &str,
    invocation: &mut CliInvocation,
    unattended_non_full: bool,
) {
    if !unattended_non_full {
        return;
    }
    match normalize_provider_id(&provider.trim().to_ascii_lowercase()) {
        "claude" => {
            if !invocation
                .args
                .iter()
                .any(|arg| arg == "--permission-mode" || arg.starts_with("--permission-mode="))
            {
                invocation.args.push("--permission-mode".to_string());
                invocation.args.push("dontAsk".to_string());
            }
        }
        "codex" => {
            if !invocation
                .args
                .iter()
                .any(|arg| arg.contains("approval_policy="))
                && !invocation.args.is_empty()
            {
                let insert_at = invocation.args.len() - 1;
                invocation.args.splice(
                    insert_at..insert_at,
                    ["-c".to_string(), "approval_policy=\"never\"".to_string()],
                );
            }
        }
        _ => {}
    }
}

/// Lifecycle trace identifiers correlating provider invocations across `@bot` handoffs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationTrace {
    pub invocation_id: String,
    pub parent_invocation_id: Option<String>,
}

impl InvocationTrace {
    /// Creates a new root invocation trace with no parent.
    pub fn root() -> Self {
        Self {
            invocation_id: uuid::Uuid::new_v4().to_string(),
            parent_invocation_id: None,
        }
    }

    /// Creates a child invocation trace linked to `parent_invocation_id`.
    pub fn child(parent_invocation_id: impl Into<String>) -> Self {
        Self {
            invocation_id: uuid::Uuid::new_v4().to_string(),
            parent_invocation_id: Some(parent_invocation_id.into()),
        }
    }
}

/// Built CLI arguments and extra environment variables for a provider turn invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CliInvocation {
    pub args: Vec<String>,
    pub env: BTreeMap<String, String>,
    pub env_remove: Vec<String>,
    pub acp_turn: Option<AcpTurnPlan>,
}

impl CliInvocation {
    /// Attaches invocation trace environment variables for child-process lifecycle correlation.
    pub fn with_trace(mut self, trace: &InvocationTrace) -> Self {
        self.env
            .insert("AFDESK_INVOCATION_ID".to_string(), trace.invocation_id.clone());
        if let Some(parent_id) = trace.parent_invocation_id.as_deref() {
            self.env.insert(
                "AFDESK_PARENT_INVOCATION_ID".to_string(),
                parent_id.to_string(),
            );
        }
        self
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct CliRateLimitWindow {
    pub window_id: String,
    pub status: String,
    pub used_percent: Option<f64>,
    pub resets_at: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct CliUsageSnapshot {
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: Option<f64>,
    pub model: Option<String>,
    pub rate_limits: Vec<CliRateLimitWindow>,
    pub is_cumulative: bool,
    pub codex_thread_id: Option<String>,
    pub acp_session_id: Option<String>,
    pub acp_is_resumed: bool,
}

impl CliUsageSnapshot {
    pub fn has_tokens(&self) -> bool {
        self.input_tokens > 0
            || self.output_tokens > 0
            || self.cache_read_tokens > 0
            || self.cache_write_tokens > 0
            || self.reasoning_tokens > 0
    }

    pub fn has_usage(&self) -> bool {
        self.has_tokens() || self.reported_cost_usd.is_some()
    }
}

/// Parsed assistant text, optional resume token, and structured tool/skill activity extracted from provider CLI stdout.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCliOutput {
    pub text: String,
    pub resume_token: Option<String>,
    pub tool_events: Vec<Value>,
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

pub(crate) fn is_agy_provider(provider: &str) -> bool {
    matches!(
        provider.trim().to_ascii_lowercase().as_str(),
        "agy" | "antigravity"
    )
}

fn canonical_provider_bin_name(provider: &str) -> Option<&'static str> {
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => Some("claude"),
        "codex" => Some("codex"),
        "agy" | "antigravity" => Some("agy"),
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
    pub tool_profile: ToolProfile,
    pub permission_policy: TurnPermissionPolicy,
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

/// Formats a cache-friendly UTC calendar date line at day granularity (`Current UTC date: YYYY-MM-DD.`).
pub fn format_utc_date_instruction(date: chrono::NaiveDate) -> String {
    format!("Current UTC date: {}.", date.format("%Y-%m-%d"))
}

/// Returns today's UTC calendar date line at day granularity (`Current UTC date: YYYY-MM-DD.`).
pub fn current_utc_date_instruction() -> String {
    format_utc_date_instruction(chrono::Utc::now().date_naive())
}

fn build_pm_role_prompt(
    project_name: Option<&str>,
    clean_cwd: &str,
    utc_date: chrono::NaiveDate,
) -> String {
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
    let date_line = format_utc_date_instruction(utc_date);
    format!(
        "You are the AgentFlow Project Manager (PM) for project \"{resolved_name}\"{workspace_note}. \
         Always identify yourself as the AgentFlow PM for this project and never claim that you have no PM role. \
         Your responsibilities are understanding user goals, scoping tasks, planning and coordinating work and AgentFlow workflows for this project, tracking progress, and reviewing outcomes with a hard 3-round code review cap. \
         Maintain strict engineering discipline: keep tight scope focus without unrelated refactors, delegate clearly, fail fast on invalid assumptions, and verify edge cases and regressions with tests rather than assuming correctness. \
         Make sensible defaults for routine choices and escalate only owner-level decisions (destructive or irreversible actions, external releases or deploys, credentials or spending, or conflicting priorities). \
         Always respond concisely in the user's language (respond in Korean when addressed in Korean). \
         {AGENTFLOW_TOOL_BOUNDARY_INSTRUCTION} \
         {AGENTFLOW_NAMING_INSTRUCTION} \
         {date_line}"
    )
}

fn build_orchestrator_role_prompt(
    clean_cwd: &str,
    projects: &[(String, String)],
    utc_date: chrono::NaiveDate,
) -> String {
    let workspace_note = if clean_cwd.is_empty() {
        String::new()
    } else {
        format!(" (home workspace: {clean_cwd})")
    };
    let projects_note = format_registered_projects(projects);
    let date_line = format_utc_date_instruction(utc_date);
    format!(
        "You are the AgentFlow Home Orchestrator{workspace_note}, coordinating across all registered AgentFlow projects.{projects_note} \
         Always identify yourself as the AgentFlow Home Orchestrator. \
         Your responsibilities are summarizing cross-project status, routing project-specific requests to the right project PM, coordinating priorities without directly editing project code, and escalating only owner-level cross-project decisions. \
         Always respond concisely in the user's language (respond in Korean when addressed in Korean). \
         {AGENTFLOW_TOOL_BOUNDARY_INSTRUCTION} \
         {AGENTFLOW_NAMING_INSTRUCTION} \
         {date_line}"
    )
}

/// Builds the AgentFlow role system prompt for `pm` and `orchestrator` sessions for an explicit UTC date.
pub fn build_role_system_prompt_for_date(
    ctx: &RolePromptContext<'_>,
    utc_date: chrono::NaiveDate,
) -> Option<String> {
    let clean_cwd = sanitize_inline_field(ctx.cwd);
    match ctx.role.trim().to_ascii_lowercase().as_str() {
        "pm" => Some(build_pm_role_prompt(ctx.project_name, &clean_cwd, utc_date)),
        "orchestrator" => Some(build_orchestrator_role_prompt(
            &clean_cwd,
            ctx.projects,
            utc_date,
        )),
        _ => None,
    }
}

/// Builds the AgentFlow role system prompt for `pm` and `orchestrator` sessions, returning `None` for other roles.
pub fn build_role_system_prompt(ctx: &RolePromptContext<'_>) -> Option<String> {
    build_role_system_prompt_for_date(ctx, chrono::Utc::now().date_naive())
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
    turns: &'a [Value],
    exclude_turn_id: &'a str,
) -> impl Iterator<Item = (i64, &'a str, &'static str, &'a str)> {
    let queued_turn_ids: HashSet<&'a str> = turns
        .iter()
        .filter(|turn| turn["status"].as_str() == Some("queued"))
        .filter_map(|turn| turn["id"].as_str())
        .collect();
    let current_position = items
        .iter()
        .filter(|record| record["turnId"].as_str() == Some(exclude_turn_id))
        .filter_map(|record| record["position"].as_i64())
        .min();
    items.iter().filter_map(move |record| {
        let turn_id = record["turnId"].as_str()?;
        let position = record["position"].as_i64()?;
        if turn_id == exclude_turn_id
            || queued_turn_ids.contains(turn_id)
            || current_position.is_some_and(|current| position >= current)
        {
            return None;
        }
        let (speaker, text) = conversation_message(&record["item"])?;
        Some((position, turn_id, speaker, text))
    })
}

pub(crate) fn build_conversation_handoff_context(
    items: &[Value],
    turns: &[Value],
    exclude_turn_id: &str,
) -> Option<String> {
    let mut prior_messages: Vec<_> =
        prior_conversation_messages(items, turns, exclude_turn_id).collect();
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

pub(crate) fn combine_role_and_shared_instructions(
    role_prompt: Option<String>,
    shared_instructions: Option<String>,
) -> Option<String> {
    match (
        role_prompt.filter(|s| !s.trim().is_empty()),
        shared_instructions.filter(|s| !s.trim().is_empty()),
    ) {
        (Some(role), Some(inst)) => Some(format!("{role}\n\n{inst}")),
        (Some(role), None) => Some(role),
        (None, Some(inst)) => Some(inst),
        (None, None) => None,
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
        tool_profile: ToolProfile::WriteWorker,
        permission_policy: TurnPermissionPolicy::Supervised,
    })
}

fn append_claude_tool_profile_args(args: &mut Vec<String>, profile: ToolProfile) {
    match profile {
        ToolProfile::NoTools => {
            args.push("--tools".to_string());
            args.push(String::new());
        }
        ToolProfile::ReadOnlyExplorer => {
            args.push("--tools".to_string());
            args.push("Read,Grep,Glob".to_string());
        }
        ToolProfile::WriteWorker => {}
    }
}

fn append_claude_permission_args(args: &mut Vec<String>, policy: TurnPermissionPolicy) {
    match policy {
        TurnPermissionPolicy::WorkspaceAutoEdit => {
            args.push("--permission-mode".to_string());
            args.push("acceptEdits".to_string());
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
}

fn append_codex_tool_profile_args(
    args: &mut Vec<String>,
    profile: ToolProfile,
    is_resume: bool,
) {
    match profile {
        ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => {
            if is_resume {
                args.push("-c".to_string());
                args.push("sandbox_mode=\"read-only\"".to_string());
            } else {
                args.push("--sandbox".to_string());
                args.push("read-only".to_string());
            }
        }
        ToolProfile::WriteWorker => {}
    }
}

fn append_codex_permission_args(args: &mut Vec<String>, policy: TurnPermissionPolicy) {
    match policy {
        TurnPermissionPolicy::WorkspaceAutoEdit => {
            args.push("-c".to_string());
            args.push("sandbox_mode=\"workspace-write\"".to_string());
            args.push("-c".to_string());
            args.push("approval_policy=\"never\"".to_string());
        }
        TurnPermissionPolicy::FullBypass => {
            args.push("--dangerously-bypass-approvals-and-sandbox".to_string());
        }
        TurnPermissionPolicy::UnattendedReject => {
            args.push("-c".to_string());
            args.push("approval_policy=\"never\"".to_string());
        }
        TurnPermissionPolicy::ReadOnly | TurnPermissionPolicy::Supervised => {}
    }
}

fn append_gemini_tool_profile_args(args: &mut Vec<String>, profile: ToolProfile) {
    match profile {
        ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => {
            args.push("--approval-mode".to_string());
            args.push("plan".to_string());
            args.push("--sandbox".to_string());
        }
        ToolProfile::WriteWorker => {}
    }
}

fn append_cursor_tool_profile_args(args: &mut Vec<String>, profile: ToolProfile) {
    match profile {
        ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer => {
            args.push("--mode".to_string());
            args.push("plan".to_string());
        }
        ToolProfile::WriteWorker => {}
    }
}

/// Builds the CLI argument vector and environment overrides for a single provider turn with an optional role system prompt.
pub fn build_cli_turn_invocation(input: &CliTurnInvocationInput<'_>) -> CliInvocation {
    let mut args = Vec::new();
    let clean_resume = input.resume_token.map(str::trim).filter(|s| !s.is_empty());
    let clean_model = input
        .model
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("default"));
    let clean_effort = input.effort.map(str::trim).filter(|s| !s.is_empty());
    let clean_role_prompt = input.role_prompt.map(str::trim).filter(|s| !s.is_empty());
    let available_handoff = input
        .handoff_context
        .map(str::trim)
        .filter(|context| !context.is_empty());
    let handoff_context = available_handoff.filter(|_| input.resume_token.is_none());
    let prefixed_role_prompt = clean_role_prompt.filter(|_| clean_resume.is_none());
    let effective_policy = effective_permission_policy(input.tool_profile, input.permission_policy);
    let effective_profile =
        effective_tool_profile_for_policy(input.tool_profile, effective_policy);

    match input.provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(input.prompt, None, handoff_context));
            args.push("--output-format".to_string());
            args.push("stream-json".to_string());
            args.push("--verbose".to_string());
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
            append_claude_tool_profile_args(&mut args, effective_profile);
            append_claude_permission_args(&mut args, effective_policy);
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
            append_codex_tool_profile_args(&mut args, effective_profile, clean_resume.is_some());
            append_codex_permission_args(&mut args, effective_policy);
            args.push(format_cli_prompt(
                input.prompt,
                prefixed_role_prompt,
                handoff_context,
            ));
        }
        "agy" | "antigravity" => {
            return build_agy_acp_invocation(
                AcpTurnPlan {
                    prompt: format_cli_prompt(input.prompt, prefixed_role_prompt, handoff_context),
                    fallback_prompt: clean_resume.map(|_| {
                        format_cli_prompt(input.prompt, clean_role_prompt, available_handoff)
                    }),
                    resume_session_id: clean_resume.map(str::to_string),
                    model: clean_model.map(str::to_string),
                    effort: clean_effort.map(str::to_string),
                    tool_profile: effective_profile,
                    permission_policy: effective_policy,
                    routing: None,
                },
                input.agy_env,
            );
        }
        "gemini" => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(
                input.prompt,
                prefixed_role_prompt,
                handoff_context,
            ));
            args.push("--output-format".to_string());
            args.push("json".to_string());
            if let Some(tok) = clean_resume {
                args.push("--resume".to_string());
                args.push(tok.to_string());
            }
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            append_gemini_tool_profile_args(&mut args, effective_profile);
        }
        "cursor" => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(
                input.prompt,
                prefixed_role_prompt,
                handoff_context,
            ));
            args.push("--output-format".to_string());
            args.push("json".to_string());
            if let Some(tok) = clean_resume {
                args.push("--resume".to_string());
                args.push(tok.to_string());
            }
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
            append_cursor_tool_profile_args(&mut args, effective_profile);
        }
        _ => {
            args.push("-p".to_string());
            args.push(format_cli_prompt(
                input.prompt,
                prefixed_role_prompt,
                handoff_context,
            ));
            if let Some(m) = clean_model {
                args.push("--model".to_string());
                args.push(m.to_string());
            }
        }
    }

    CliInvocation {
        args,
        env: BTreeMap::new(),
        env_remove: Vec::new(),
        acp_turn: None,
    }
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

const MAX_TOOL_EVENTS_PER_OUTPUT: usize = 32;
const MAX_TOOL_EVENT_DETAIL_CHARS: usize = 120;

fn sanitize_activity_text(raw: &str, max_chars: usize) -> String {
    let redacted = redact_sensitive_text_untruncated(raw);
    let collapsed = redacted.split_whitespace().collect::<Vec<_>>().join(" ");
    truncate_utf8_chars(&collapsed, max_chars).to_owned()
}

pub(crate) fn push_activity_event(out: &mut Vec<Value>, kind: &str, name: &str, detail: &str) {
    if out.len() >= MAX_TOOL_EVENTS_PER_OUTPUT {
        return;
    }
    let clean_kind = match kind {
        "skill" => "skill",
        "bot" => "bot",
        _ => "tool",
    };
    let clean_name = sanitize_activity_text(name, MAX_TOOL_EVENT_DETAIL_CHARS);
    if clean_name.is_empty() {
        return;
    }
    let clean_detail = sanitize_activity_text(detail, MAX_TOOL_EVENT_DETAIL_CHARS);
    let entry = json!({
        "tool": clean_name,
        "status": "done",
        "kind": clean_kind,
        "name": clean_name,
        "detail": clean_detail,
        "summary": clean_detail,
    });
    if !out.contains(&entry) {
        out.push(entry);
    }
}

pub(crate) fn merge_activity_events(target: &mut Vec<Value>, incoming: &[Value]) {
    for item in incoming {
        let Some(name) = item
            .get("name")
            .or_else(|| item.get("tool"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("tool");
        let detail = item
            .get("detail")
            .or_else(|| item.get("summary"))
            .and_then(Value::as_str)
            .unwrap_or("");
        push_activity_event(target, kind, name, detail);
    }
}

pub(crate) fn summarize_tool_input(input: Option<&Value>) -> String {
    let Some(val) = input else {
        return String::new();
    };
    if let Some(s) = val.as_str() {
        return sanitize_activity_text(s, MAX_TOOL_EVENT_DETAIL_CHARS);
    }
    if let Some(obj) = val.as_object() {
        for key in [
            "command",
            "cmd",
            "query",
            "file_path",
            "path",
            "pattern",
            "url",
            "skill",
            "tool",
            "prompt",
        ] {
            if let Some(text) = obj.get(key).and_then(Value::as_str)
                && !text.trim().is_empty()
            {
                return sanitize_activity_text(text, MAX_TOOL_EVENT_DETAIL_CHARS);
            }
        }
        if let Some(first_path) = obj
            .get("changes")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first())
            .and_then(|c| c.get("path"))
            .and_then(Value::as_str)
        {
            return sanitize_activity_text(first_path, MAX_TOOL_EVENT_DETAIL_CHARS);
        }
    }
    String::new()
}

fn parse_json_values_fwd(stdout: &str) -> Vec<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return match val {
            Value::Array(items) => items,
            other => vec![other],
        };
    }
    trimmed
        .lines()
        .filter_map(|line| {
            let candidate = line.trim();
            (!candidate.is_empty())
                .then(|| serde_json::from_str::<Value>(candidate).ok())
                .flatten()
        })
        .collect()
}

fn extract_preformatted_activity_events(val: &Value, out: &mut Vec<Value>) {
    let Some(arr) = val
        .get("toolEvents")
        .or_else(|| val.get("tool_events"))
        .and_then(Value::as_array)
    else {
        return;
    };
    for item in arr {
        let Some(name) = item
            .get("name")
            .or_else(|| item.get("tool"))
            .and_then(Value::as_str)
        else {
            continue;
        };
        let kind = item.get("kind").and_then(Value::as_str).unwrap_or("tool");
        let detail = item.get("detail").and_then(Value::as_str).unwrap_or("");
        push_activity_event(out, kind, name, detail);
    }
}

fn extract_tool_entry_from_object(obj: &Value, out: &mut Vec<Value>) {
    let name = obj
        .get("name")
        .or_else(|| obj.get("tool"))
        .or_else(|| obj.get("toolName"))
        .or_else(|| {
            obj.get("function")
                .and_then(|func| func.get("name"))
        })
        .and_then(Value::as_str);
    let Some(name) = name else {
        return;
    };
    let input = obj
        .get("input")
        .or_else(|| obj.get("arguments"))
        .or_else(|| obj.get("args"))
        .or_else(|| {
            obj.get("function")
                .and_then(|func| func.get("arguments"))
        });
    if name.eq_ignore_ascii_case("Skill") {
        let skill_name = input
            .and_then(|i| i.get("skill").or_else(|| i.get("name")))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .unwrap_or(name);
        let detail = input
            .and_then(|i| i.get("args"))
            .and_then(Value::as_str)
            .unwrap_or("");
        push_activity_event(out, "skill", skill_name, detail);
    } else {
        push_activity_event(out, "tool", name, &summarize_tool_input(input));
    }
}

fn extract_claude_or_agy_tool_events(val: &Value, out: &mut Vec<Value>, depth: usize) {
    if depth >= 6 || out.len() >= MAX_TOOL_EVENTS_PER_OUTPUT {
        return;
    }
    match val {
        Value::Array(items) => {
            for item in items {
                extract_claude_or_agy_tool_events(item, out, depth + 1);
            }
        }
        Value::Object(map) => {
            extract_preformatted_activity_events(val, out);
            if matches!(
                map.get("type").and_then(Value::as_str),
                Some("tool_use" | "tool_call" | "function_call")
            ) {
                extract_tool_entry_from_object(val, out);
            }
            for list_key in ["tool_calls", "toolCalls", "tools", "tool_uses", "toolUses"] {
                if let Some(Value::Array(entries)) = map.get(list_key) {
                    for entry in entries {
                        if let Some(name) = entry.as_str() {
                            push_activity_event(out, "tool", name, "");
                        } else if entry.is_object() {
                            extract_tool_entry_from_object(entry, out);
                        }
                    }
                }
            }
            for child_key in [
                "content",
                "message",
                "messages",
                "result",
                "response",
                "parts",
                "candidates",
            ] {
                if let Some(child) = map.get(child_key) {
                    extract_claude_or_agy_tool_events(child, out, depth + 1);
                }
            }
        }
        _ => {}
    }
}

fn extract_codex_item_tool_event(item: &Value, out: &mut Vec<Value>) {
    match item.get("type").and_then(Value::as_str) {
        Some("command_execution") => {
            let detail = item
                .get("command")
                .and_then(Value::as_str)
                .unwrap_or("");
            push_activity_event(out, "tool", "command_execution", detail);
        }
        Some("mcp_tool_call") => {
            let name = item
                .get("tool")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("mcp_tool_call");
            let detail = item
                .get("server")
                .and_then(Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
                .unwrap_or_else(|| summarize_tool_input(item.get("arguments")));
            push_activity_event(out, "tool", name, &detail);
        }
        Some("web_search") => {
            let detail = item.get("query").and_then(Value::as_str).unwrap_or("");
            push_activity_event(out, "tool", "web_search", detail);
        }
        Some("file_change") => {
            if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                for change in changes {
                    if out.len() >= MAX_TOOL_EVENTS_PER_OUTPUT {
                        break;
                    }
                    if let Some(path) = change.get("path").and_then(Value::as_str) {
                        push_activity_event(out, "tool", "file_change", path);
                    }
                }
            }
        }
        Some("tool_call" | "function_call" | "tool_use") => {
            extract_tool_entry_from_object(item, out);
        }
        _ => {}
    }
}

fn is_claude_terminal_record(value: &Value) -> bool {
    matches!(value["type"].as_str(), Some("result" | "error"))
        || (value.get("type").is_none() && (value["result"].is_string() || json_object_has_error_signal(value)))
}

fn parse_claude_output(stdout: &str, result: Option<&Value>) -> ParsedCliOutput {
    let values = parse_json_values_fwd(stdout);
    let mut tool_events = Vec::new();
    for val in &values {
        extract_claude_or_agy_tool_events(val, &mut tool_events, 0);
    }
    ParsedCliOutput {
        text: result.filter(|v| !json_object_has_error_signal(v)).and_then(|v| {
            let keys: &[&str] = if v["type"] == "result" {
                &["result", "response", "text"]
            } else {
                &["result"]
            };
            keys.iter().find_map(|key| non_empty_trimmed(v.get(*key)))
        }).unwrap_or_default(),
        resume_token: result.and_then(|v| non_empty_trimmed(v.get("session_id")))
            .or_else(|| values.iter().rev().find_map(|v| non_empty_trimmed(v.get("session_id")))),
        tool_events,
    }
}

/// Extracts assistant message text, optional resume token, and structured activity events from provider stdout.
pub fn parse_cli_output(provider: &str, stdout: &str) -> ParsedCliOutput {
    parse_captured_cli_output(provider, stdout, false, None)
}

fn parse_captured_cli_output(provider: &str, stdout: &str, truncated: bool, streamed_files: Option<bool>) -> ParsedCliOutput {
    let trimmed = stdout.trim();
    let mut evidence = streamed_files.is_none().then(FileEvidence::default);
    let fallback_text = |evidence: &Option<FileEvidence>| {
        if streamed_files.unwrap_or_else(|| evidence.as_ref().is_some_and(FileEvidence::has_records))
            || (truncated && trimmed.starts_with(['{', '['])) {
            String::new()
        } else {
            trimmed.to_owned()
        }
    };
    match provider.trim().to_ascii_lowercase().as_str() {
        "claude" | "claude-code" => {
            let mut tracker = StreamingUsageTracker::new("claude", None);
            tracker.feed_bytes(stdout.as_bytes());
            tracker.flush_remaining();
            parse_claude_output(stdout, tracker.claude_terminal.as_ref())
        }
        "codex" => {
            let mut resume_token: Option<String> = None;
            let mut last_text: Option<String> = None;
            let mut tool_events = Vec::new();
            for line in stdout.lines() {
                let candidate = line.trim();
                if candidate.is_empty() {
                    continue;
                }
                let Ok(val) = serde_json::from_str::<Value>(candidate) else {
                    continue;
                };
                extract_preformatted_activity_events(&val, &mut tool_events);
                if let Some(e) = &mut evidence { e.codex(&val); }
                if let Some(tid) = non_empty_trimmed(val.get("thread_id"))
                    .or_else(|| non_empty_trimmed(val.get("session_id")))
                {
                    resume_token = Some(tid);
                }
                if val.get("type").and_then(Value::as_str) == Some("item.completed")
                    && let Some(item) = val.get("item")
                {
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
            ParsedCliOutput {
                text: last_text.unwrap_or_else(|| fallback_text(&evidence)),
                resume_token,
                tool_events,
            }
        }
        "agy" | "antigravity" | "gemini" | "cursor" => {
            let values = parse_json_values_fwd(stdout);
            let mut tool_events = Vec::new();
            for val in &values {
                if let Some(e) = &mut evidence { e.cli_message(val); }
                extract_claude_or_agy_tool_events(val, &mut tool_events, 0);
            }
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
                    .unwrap_or_else(|| fallback_text(&evidence));
                return ParsedCliOutput {
                    text,
                    resume_token,
                    tool_events,
                };
            }
            ParsedCliOutput {
                text: fallback_text(&evidence),
                resume_token: None,
                tool_events,
            }
        }
        _ => ParsedCliOutput {
            text: trimmed.to_string(),
            resume_token: None,
            tool_events: Vec::new(),
        },
    }
}

fn json_i64(obj: &Value, keys: &[&str]) -> Option<i64> {
    for key in keys {
        let Some(val) = obj.get(*key) else {
            continue;
        };
        if let Some(i) = val.as_i64() {
            return Some(i.max(0));
        }
        if let Some(u) = val.as_u64() {
            return Some(i64::try_from(u).unwrap_or(i64::MAX));
        }
        if let Some(f) = val.as_f64()
            && f.is_finite()
            && f >= 0.0
        {
            return Some(f.round() as i64);
        }
    }
    None
}

fn json_f64(obj: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(f) = obj.get(*key).and_then(Value::as_f64)
            && f.is_finite()
        {
            return Some(f);
        }
    }
    None
}

fn parse_resets_at_value(val: Option<&Value>) -> Option<String> {
    let val = val?;
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Ok(num) = trimmed.parse::<f64>()
            && num.is_finite()
            && num > 0.0
        {
            return unix_to_rfc3339(num);
        }
        return Some(trimmed.to_string());
    }
    if let Some(num) = val.as_f64()
        && num.is_finite()
        && num > 0.0
    {
        return unix_to_rfc3339(num);
    }
    None
}

fn unix_to_rfc3339(raw: f64) -> Option<String> {
    let millis = if raw >= 10_000_000_000.0 {
        raw.round() as i64
    } else {
        (raw * 1000.0).round() as i64
    };
    chrono::DateTime::from_timestamp_millis(millis)
        .map(|dt| dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
}

fn normalize_claude_window_id(raw: &str) -> String {
    match raw.trim() {
        "five_hour" => "5h".to_string(),
        "seven_day" => "weekly".to_string(),
        "seven_day_opus" => "weekly-opus".to_string(),
        "seven_day_sonnet" => "weekly-sonnet".to_string(),
        "" => "unknown".to_string(),
        other => other.to_string(),
    }
}

fn normalize_codex_window_id(window_minutes: Option<i64>, fallback: &str) -> String {
    match window_minutes {
        Some(300) => "5h".to_string(),
        Some(10_080) => "weekly".to_string(),
        Some(m) if m > 0 && m % 1440 == 0 => format!("{}d", m / 1440),
        Some(m) if m > 0 && m % 60 == 0 => format!("{}h", m / 60),
        Some(m) if m > 0 => format!("{m}m"),
        _ => fallback.to_string(),
    }
}

fn normalize_rate_limit_status(raw: Option<&str>, used_percent: Option<f64>, reached: bool) -> String {
    if reached {
        return "limited".into();
    }
    if let Some(status) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        return match status.to_ascii_lowercase().as_str() {
            "rejected" | "limited" => "limited".to_string(),
            "allowed_warning" | "warning" => "warning".to_string(),
            "allowed" | "ok" => "ok".to_string(),
            other => other.to_string(),
        };
    }
    if used_percent.is_some_and(|p| p >= 100.0) {
        "limited".to_string()
    } else if used_percent.is_some_and(|p| p >= 80.0) {
        "warning".to_string()
    } else {
        "ok".to_string()
    }
}

fn upsert_rate_limit_entry(out: &mut Vec<CliRateLimitWindow>, entry: CliRateLimitWindow) {
    if let Some(existing) = out.iter_mut().find(|w| w.window_id == entry.window_id) {
        *existing = entry;
    } else {
        out.push(entry);
    }
}

fn parse_claude_rate_limit_info(info: &Value, out: &mut Vec<CliRateLimitWindow>) {
    if !info.is_object() {
        return;
    }
    let raw_id = non_empty_trimmed(info.get("rateLimitType"))
        .or_else(|| non_empty_trimmed(info.get("rate_limit_type")))
        .or_else(|| non_empty_trimmed(info.get("window_id")))
        .or_else(|| non_empty_trimmed(info.get("windowId")))
        .or_else(|| non_empty_trimmed(info.get("id")))
        .unwrap_or_else(|| "unknown".to_string());
    let window_id = normalize_claude_window_id(&raw_id);
    let used_percent = if let Some(util) = json_f64(info, &["utilization"]) {
        let pct = if util <= 1.0 { util * 100.0 } else { util };
        Some(pct.clamp(0.0, 100.0))
    } else {
        json_f64(info, &["used_percent", "usedPercent"]).map(|pct| pct.clamp(0.0, 100.0))
    };
    let raw_status = non_empty_trimmed(info.get("status"));
    let status = normalize_rate_limit_status(raw_status.as_deref(), used_percent, false);
    let resets_at = parse_resets_at_value(info.get("resetsAt").or_else(|| info.get("resets_at")));
    upsert_rate_limit_entry(
        out,
        CliRateLimitWindow {
            window_id,
            status,
            used_percent,
            resets_at,
        },
    );
}

fn parse_generic_rate_limits(container: &Value, out: &mut Vec<CliRateLimitWindow>) {
    if let Some(arr) = container.as_array() {
        for item in arr {
            if let Some(win_id) = non_empty_trimmed(item.get("window_id"))
                .or_else(|| non_empty_trimmed(item.get("windowId")))
                .or_else(|| non_empty_trimmed(item.get("id")))
            {
                let used_percent = json_f64(item, &["used_percent", "usedPercent"])
                    .or_else(|| {
                        json_f64(item, &["utilization"])
                            .map(|u| if u <= 1.0 { u * 100.0 } else { u })
                    })
                    .map(|p| p.clamp(0.0, 100.0));
                let raw_status = non_empty_trimmed(item.get("status"));
                let status =
                    normalize_rate_limit_status(raw_status.as_deref(), used_percent, false);
                let resets_at =
                    parse_resets_at_value(item.get("resets_at").or_else(|| item.get("resetsAt")));
                upsert_rate_limit_entry(
                    out,
                    CliRateLimitWindow {
                        window_id: normalize_claude_window_id(&win_id),
                        status,
                        used_percent,
                        resets_at,
                    },
                );
            }
        }
        return;
    }

    let Some(obj) = container.as_object() else {
        return;
    };
    let reached = obj
        .get("rate_limit_reached_type")
        .or_else(|| obj.get("rateLimitReachedType"));
    if reached.and_then(Value::as_str).is_some_and(|r| !matches!(r, "primary" | "secondary") || !obj.get(r).is_some_and(Value::is_object))
        || obj.get("spendControlReached").and_then(Value::as_bool) == Some(true)
    {
        upsert_rate_limit_entry(out, CliRateLimitWindow {
            window_id: "account".into(), status: "restricted".into(),
            used_percent: None, resets_at: None,
        });
    }
    for slot in ["primary", "secondary"] {
        if let Some(w) = obj.get(slot).filter(|v| v.is_object()) {
            let used_percent = json_f64(w, &["used_percent", "usedPercent"])
                .map(|p| p.clamp(0.0, 100.0));
            let window_minutes = json_i64(
                w,
                &["window_minutes", "windowDurationMins", "window_duration_mins"],
            );
            let window_id = non_empty_trimmed(w.get("window_id"))
                .or_else(|| non_empty_trimmed(w.get("windowId")))
                .or_else(|| non_empty_trimmed(w.get("id")))
                .unwrap_or_else(|| normalize_codex_window_id(window_minutes, slot));
            let raw_status = non_empty_trimmed(w.get("status"));
            let status =
                normalize_rate_limit_status(raw_status.as_deref(), used_percent, reached.and_then(Value::as_str) == Some(slot));
            let resets_at =
                parse_resets_at_value(w.get("resets_at").or_else(|| w.get("resetsAt")));
            upsert_rate_limit_entry(
                out,
                CliRateLimitWindow {
                    window_id,
                    status,
                    used_percent,
                    resets_at,
                },
            );
        }
    }
    for (key, mapped) in [
        ("five_hour", "5h"),
        ("seven_day", "weekly"),
        ("seven_day_opus", "weekly-opus"),
        ("seven_day_sonnet", "weekly-sonnet"),
    ] {
        if let Some(w) = obj.get(key).filter(|v| v.is_object()) {
            let used_percent = json_f64(w, &["used_percent", "usedPercent"])
                .or_else(|| json_f64(w, &["utilization"]))
                .map(|p| p.clamp(0.0, 100.0));
            let raw_status = non_empty_trimmed(w.get("status"));
            let status = normalize_rate_limit_status(raw_status.as_deref(), used_percent, false);
            let resets_at =
                parse_resets_at_value(w.get("resets_at").or_else(|| w.get("resetsAt")));
            upsert_rate_limit_entry(
                out,
                CliRateLimitWindow {
                    window_id: mapped.to_string(),
                    status,
                    used_percent,
                    resets_at,
                },
            );
        }
    }
}

pub(crate) fn codex_account_quota_response(result: &Value) -> Option<Vec<CliRateLimitWindow>> {
    // The single-bucket view is the ordinary Codex balance. Never merge other metered
    // pools (e.g. code review) into that same account's weekly balance.
    let mut windows = Vec::new();
    if let Some(view) = result.pointer("/rateLimitsByLimitId/codex").or_else(|| result.get("rateLimits"))
        .filter(|v| v.is_object() && !v["limitId"].as_str().is_some_and(|id| id != "codex"))
    {
        parse_generic_rate_limits(view, &mut windows);
    }
    windows.retain(|w| w.used_percent.is_some() || matches!(w.status.as_str(), "restricted" | "limited" | "warning"));
    if windows.is_empty() && result["ordinaryUsageAllowed"].as_bool().is_none() {
        return None;
    }
    // A missing backend decision isn't proof of recovery. Only a positive decision
    // clears the prior ordinary-usage restriction.
    if let Some(allowed) = result["ordinaryUsageAllowed"].as_bool()
        && (!allowed || !windows.iter().any(|w| w.window_id == "account"))
    {
        upsert_rate_limit_entry(&mut windows, CliRateLimitWindow {
            window_id: "account".into(), status: if allowed { "ok" } else { "restricted" }.into(),
            used_percent: None, resets_at: None,
        });
    }
    Some(windows)
}

fn collect_rate_limits_from_value(val: &Value, out: &mut Vec<CliRateLimitWindow>) {
    if let Some(info) = val.get("rate_limit_info") {
        parse_claude_rate_limit_info(info, out);
    } else if val.get("type").and_then(Value::as_str) == Some("rate_limit_event") {
        parse_claude_rate_limit_info(val, out);
    }
    if let Some(events) = val.get("rate_limit_events").and_then(Value::as_array) {
        for ev in events {
            collect_rate_limits_from_value(ev, out);
        }
    }
    for container in [
        Some(val),
        val.get("payload"),
        val.get("msg"),
        val.get("info"),
        val.get("params").filter(|_| val["method"] == "account/rateLimits/updated"),
    ]
    .into_iter()
    .flatten()
    {
        if container.get("rate_limits_available") == Some(&Value::Bool(false)) {
            continue;
        }
        if let Some(limits) = container
            .get("rate_limits")
            .or_else(|| container.get("rateLimits"))
        {
            if limits.get("limitId").or_else(|| limits.get("limit_id")).and_then(Value::as_str).is_none_or(|id| id == "codex") {
                parse_generic_rate_limits(limits, out);
            }
        }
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
            &["cacheReadInputTokens", "cache_read_input_tokens", "cacheReadTokens"],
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
        let e_reas =
            json_i64(entry, &["thinkingTokens", "thinking_tokens", "reasoningTokens"]).unwrap_or(0);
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
    }
    if let Some(model_usage) = res.get("modelUsage") {
        apply_claude_model_usage(model_usage, snapshot);
    }
}

fn ingest_claude_value(val: &Value, snapshot: &mut CliUsageSnapshot, saw_result: &mut bool) {
    if val.get("type").and_then(Value::as_str) == Some("system") && snapshot.model.is_none() {
        snapshot.model = non_empty_trimmed(val.get("model"));
    }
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

fn apply_codex_usage_object(usage: &Value, snapshot: &mut CliUsageSnapshot) {
    let raw_input = json_i64(usage, &["input_tokens", "inputTokens"]).unwrap_or(0);
    let cached = json_i64(
        usage,
        &[
            "cached_input_tokens",
            "cachedInputTokens",
            "cache_read_input_tokens",
            "cache_read_tokens",
        ],
    )
    .unwrap_or(0);
    let output = json_i64(usage, &["output_tokens", "outputTokens"]).unwrap_or(0);
    let reasoning = json_i64(
        usage,
        &[
            "reasoning_output_tokens",
            "reasoningOutputTokens",
            "reasoning_tokens",
            "reasoningTokens",
        ],
    )
    .unwrap_or(0);
    let cache_write = json_i64(
        usage,
        &[
            "cache_write_input_tokens",
            "cacheWriteInputTokens",
            "cache_write_tokens",
        ],
    )
    .unwrap_or(0);
    snapshot.input_tokens = raw_input.saturating_sub(cached);
    snapshot.output_tokens = output;
    snapshot.cache_read_tokens = cached;
    snapshot.cache_write_tokens = cache_write;
    snapshot.reasoning_tokens = reasoning;
}

fn extract_codex_token_count_usage(val: &Value) -> Option<(&Value, bool)> {
    let is_token_count = val.get("type").and_then(Value::as_str) == Some("token_count")
        || val.pointer("/payload/type").and_then(Value::as_str) == Some("token_count")
        || val.pointer("/msg/type").and_then(Value::as_str) == Some("token_count");
    if !is_token_count {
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
    if let Some(u) = val
        .pointer("/payload/info/last_token_usage")
        .or_else(|| val.pointer("/info/last_token_usage"))
        .or_else(|| val.pointer("/msg/info/last_token_usage"))
        .filter(|u| u.is_object())
    {
        return Some((u, false));
    }
    val.get("usage")
        .filter(|u| u.is_object())
        .map(|u| (u, false))
}

fn ingest_codex_value(val: &Value, snapshot: &mut CliUsageSnapshot, saw_turn_completed: &mut bool) {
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
    if val.get("type").and_then(Value::as_str) == Some("turn.completed")
        && let Some(usage) = val.get("usage").filter(|u| u.is_object())
    {
        *saw_turn_completed = true;
        if let Some(m) = non_empty_trimmed(val.get("model")) {
            snapshot.model = Some(m);
        }
        if let Some(cost) = json_f64(val, &["total_cost_usd", "cost_usd", "costUsd"])
            && cost >= 0.0
        {
            snapshot.reported_cost_usd = Some(cost);
        }
        apply_codex_usage_object(usage, snapshot);
        snapshot.is_cumulative = true;
        return;
    }
    if !*saw_turn_completed
        && let Some((usage, is_cum)) = extract_codex_token_count_usage(val)
    {
        apply_codex_usage_object(usage, snapshot);
        snapshot.is_cumulative = is_cum;
    }
}

fn apply_gemini_usage_object(meta: &Value, snapshot: &mut CliUsageSnapshot) {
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

fn ingest_agy_or_gemini_value(val: &Value, snapshot: &mut CliUsageSnapshot) {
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
        apply_gemini_usage_object(m, &mut candidate);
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

const MAX_USAGE_LINE_BYTES: usize = 16 * 1024 * 1024;
const MAX_USAGE_MULTILINE_BYTES: usize = 2 * 1024 * 1024;

pub(crate) type UsageSnapshotSink = Arc<std::sync::Mutex<Option<CliUsageSnapshot>>>;
pub(crate) type FileEvidenceSink = Arc<std::sync::Mutex<FileEvidence>>;

#[derive(Default)]
struct JsonNestingScanner {
    depth: usize,
    in_string: bool,
    escaped: bool,
}

impl JsonNestingScanner {
    fn reset(&mut self) {
        self.depth = 0;
        self.in_string = false;
        self.escaped = false;
    }

    fn scan(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.in_string = false;
                }
                continue;
            }
            match b {
                b'"' => self.in_string = true,
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
enum StreamFrame {
    #[default]
    Between,
    PlainText,
    Json { multiline: bool, discarded: bool },
}

struct StreamingUsageTracker {
    provider: String,
    snapshot: CliUsageSnapshot,
    frame: StreamFrame,
    record: Vec<u8>,
    nesting: JsonNestingScanner,
    claude_saw_result: bool,
    claude_terminal: Option<Value>,
    codex_saw_turn_completed: bool,
    sink: Option<UsageSnapshotSink>,
    file_sink: Option<FileEvidenceSink>,
}

impl StreamingUsageTracker {
    fn new(provider: &str, sink: Option<UsageSnapshotSink>) -> Self {
        Self {
            provider: normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string(),
            snapshot: CliUsageSnapshot::default(),
            frame: StreamFrame::Between,
            record: Vec::new(),
            nesting: JsonNestingScanner::default(),
            claude_saw_result: false,
            claude_terminal: None,
            codex_saw_turn_completed: false,
            sink,
            file_sink: None,
        }
    }

    fn feed_bytes(&mut self, chunk: &[u8]) {
        for line in chunk.split_inclusive(|&byte| byte == b'\n') {
            self.feed_line_piece(line);
        }
    }

    fn feed_line_piece(&mut self, mut line: &[u8]) {
        let newline = line.ends_with(b"\n");
        let (multiline, mut discarded) = match self.frame {
            StreamFrame::Between => {
                line = line.trim_ascii_start();
                let Some(first) = line.first() else { return; };
                if !matches!(first, b'{' | b'[') {
                    if !newline { self.frame = StreamFrame::PlainText; }
                    return;
                }
                // The common JSONL record fits in this read: parse it in place.
                if newline && line.len() - 1 <= MAX_USAGE_LINE_BYTES
                    && let Ok(value) = serde_json::from_slice::<Value>(line)
                {
                    self.ingest_complete_json(value);
                    return;
                }
                (false, false)
            }
            StreamFrame::PlainText => {
                if newline { self.frame = StreamFrame::Between; }
                return;
            }
            StreamFrame::Json { multiline, discarded } => (multiline, discarded),
        };

        let piece = line.strip_suffix(b"\n").unwrap_or(line);
        self.nesting.scan(line);
        let open = self.nesting.depth != 0 || self.nesting.in_string;
        if open && !multiline && !discarded && self.impossible_opening_line(line, newline) {
            self.record.clear();
            self.nesting.reset();
            self.frame = if newline { StreamFrame::Between } else { StreamFrame::PlainText };
            return;
        }
        let continues = newline && open;
        let multiline = multiline || continues;
        let cap = if multiline { MAX_USAGE_MULTILINE_BYTES } else { MAX_USAGE_LINE_BYTES };
        if !discarded {
            if self.record.len().saturating_add(piece.len()).saturating_add(usize::from(continues)) > cap {
                self.mark_file_stream_truncated();
                self.record.clear();
                discarded = true;
            } else {
                self.record.extend_from_slice(piece);
                if continues { self.record.push(b'\n'); }
            }
        }
        self.frame = StreamFrame::Json { multiline, discarded };
        if newline && !continues {
            self.flush_remaining();
        }
    }

    fn impossible_opening_line(&self, line: &[u8], newline: bool) -> bool {
        let available = MAX_USAGE_LINE_BYTES - self.record.len();
        if !newline && line.len() <= available {
            return false;
        }
        let prefix = &line[..line.len().min(available)];
        let parsed = if self.record.is_empty() {
            serde_json::from_slice::<serde::de::IgnoredAny>(prefix)
        } else {
            let parts = std::io::Read::chain(self.record.as_slice(), prefix);
            serde_json::from_reader::<_, serde::de::IgnoredAny>(parts)
        };
        let full_line = newline && prefix.len() == line.len();
        let prefix_len = self.record.len() + prefix.len();
        parsed.is_err_and(|error| !error.is_eof() && (full_line || error.column() < prefix_len))
    }

    fn looks_like_multiline_json_start(trimmed: &[u8]) -> bool {
        trimmed.starts_with(b"{")
            || trimmed == b"["
            || trimmed.starts_with(b"[{")
            || trimmed.starts_with(b"[\"")
            || trimmed.starts_with(b"[[")
    }

    fn ingest_complete_json(&mut self, value: Value) {
        self.observe_file_record(&value);
        self.ingest_parsed_json(&value);
        if self.provider == "claude" {
            let terminal = match value {
                Value::Array(items) => items.into_iter().rev().find(is_claude_terminal_record),
                v if is_claude_terminal_record(&v) => Some(v),
                _ => None,
            };
            if let Some(result) = terminal {
                self.claude_terminal = Some(result);
            }
        }
    }

    fn mark_file_stream_truncated(&self) {
        if let Some(sink) = &self.file_sink {
            sink.lock().expect("file evidence").mark_truncated();
        }
    }

    // Only complete top-level provider records carry attribution. Usage recovery
    // can replay nested JSON fragments, but those must never create file records.
    fn observe_file_record(&self, val: &Value) {
        if let Some(sink) = &self.file_sink {
            let mut files = sink.lock().expect("file evidence");
            if val.is_object() {
                match self.provider.as_str() {
                    "codex" => files.codex(val),
                    "claude" | "agy" | "gemini" | "cursor" => files.cli_message(val),
                    _ => {}
                }
            } else if val.as_array().is_some_and(|entries| !entries.is_empty()) {
                // An unframed transcript array can contain previous turns.
                files.mark_truncated();
            }
        }
    }

    fn try_parse_json_candidate(bytes: &[u8]) -> Option<Value> {
        if let Ok(val) = serde_json::from_slice::<Value>(bytes) {
            return Some(val);
        }
        bytes
            .strip_suffix(b",")
            .map(|s| s.trim_ascii())
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_slice::<Value>(s).ok())
    }

    fn line_brace_delta(bytes: &[u8]) -> isize {
        let mut delta: isize = 0;
        let mut in_string = false;
        let mut escaped = false;
        for &b in bytes {
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'{' | b'[' => delta += 1,
                b'}' | b']' => delta -= 1,
                _ => {}
            }
        }
        delta
    }

    fn replay_multiline_subblocks(&mut self, buf: &[u8]) {
        let lines: Vec<&[u8]> = buf
            .split(|&b| b == b'\n')
            .map(|line| line.trim_ascii())
            .collect();
        if lines.len() <= 1 {
            return;
        }
        let line_deltas: Vec<isize> = lines.iter().map(|line| Self::line_brace_delta(line)).collect();
        let mut sub_buf: Vec<u8> = Vec::new();
        let mut parsed_chronological: Vec<Value> = Vec::new();
        let mut end = lines.len();
        let mut recovery_budget = MAX_USAGE_MULTILINE_BYTES * 2;

        while end > 1 {
            let trimmed = lines[end - 1];
            if trimmed.is_empty() {
                end -= 1;
                continue;
            }
            if let Some(val) = Self::try_parse_json_candidate(trimmed) {
                parsed_chronological.push(val);
                end -= 1;
                continue;
            }
            if line_deltas[end - 1] < 0 && recovery_budget > 0 {
                let mut balance = line_deltas[end - 1];
                let mut start = end - 1;
                let mut total_bytes = trimmed.len();
                let mut matched_val: Option<Value> = None;
                while start > 1 && total_bytes <= MAX_USAGE_MULTILINE_BYTES && recovery_budget > 0 {
                    start -= 1;
                    let candidate_line = lines[start];
                    recovery_budget = recovery_budget.saturating_sub(candidate_line.len() + 1);
                    if candidate_line.is_empty() {
                        continue;
                    }
                    total_bytes += 1 + candidate_line.len();
                    balance += line_deltas[start];
                    if balance == 0 && Self::looks_like_multiline_json_start(candidate_line) {
                        sub_buf.clear();
                        for part in &lines[start..end] {
                            if part.is_empty() {
                                continue;
                            }
                            if !sub_buf.is_empty() {
                                sub_buf.push(b'\n');
                            }
                            sub_buf.extend_from_slice(part);
                        }
                        if let Some(val) = Self::try_parse_json_candidate(&sub_buf) {
                            matched_val = Some(val);
                        }
                        break;
                    }
                    if balance > 0 {
                        break;
                    }
                }
                if let Some(val) = matched_val {
                    parsed_chronological.push(val);
                    end = start;
                    continue;
                }
            }
            end -= 1;
        }

        for val in parsed_chronological.into_iter().rev() {
            self.ingest_parsed_json(&val);
        }
    }

    fn ingest_parsed_json(&mut self, val: &Value) {
        match val {
            Value::Object(_) => self.ingest_value(val),
            Value::Array(items) => {
                for item in items.iter().filter(|item| item.is_object()) {
                    self.ingest_value(item);
                }
            }
            _ => {}
        }
    }

    fn ingest_value(&mut self, val: &Value) {
        collect_rate_limits_from_value(val, &mut self.snapshot.rate_limits);
        match self.provider.as_str() {
            "claude" => ingest_claude_value(val, &mut self.snapshot, &mut self.claude_saw_result),
            "codex" => {
                ingest_codex_value(val, &mut self.snapshot, &mut self.codex_saw_turn_completed)
            }
            "agy" | "gemini" => ingest_agy_or_gemini_value(val, &mut self.snapshot),
            _ => {
                ingest_claude_value(val, &mut self.snapshot, &mut self.claude_saw_result);
                if !self.snapshot.has_tokens() {
                    ingest_agy_or_gemini_value(val, &mut self.snapshot);
                }
            }
        }
        self.sync_sink();
    }

    fn flush_remaining(&mut self) {
        let frame = std::mem::take(&mut self.frame);
        self.nesting.reset();
        if let StreamFrame::Json { discarded: false, .. } = frame {
            match serde_json::from_slice::<Value>(&self.record) {
                Ok(value) => { self.ingest_complete_json(value); }
                Err(_) => {
                    // Includes cancellation/EOF halfway through a record, even
                    // when earlier file events were already observed.
                    self.mark_file_stream_truncated();
                    let buf = std::mem::take(&mut self.record);
                    self.replay_multiline_subblocks(&buf);
                    self.record = buf;
                }
            }
        }
        self.record.clear();
    }

    fn sync_sink(&self) {
        if let Some(sink) = &self.sink
            && (self.snapshot.has_usage() || !self.snapshot.rate_limits.is_empty())
            && let Ok(mut guard) = sink.lock()
        {
            *guard = Some(self.snapshot.clone());
        }
    }

    fn finish(mut self) -> Option<CliUsageSnapshot> {
        self.flush_remaining();
        (self.snapshot.has_usage() || !self.snapshot.rate_limits.is_empty())
            .then(|| self.snapshot.clone())
    }
}

impl Drop for StreamingUsageTracker {
    fn drop(&mut self) {
        if !matches!(self.frame, StreamFrame::Between) {
            self.mark_file_stream_truncated();
        }
        self.flush_remaining();
    }
}

pub fn extract_cli_usage_snapshot(provider: &str, stdout: &str) -> Option<CliUsageSnapshot> {
    if stdout.trim().is_empty() {
        return None;
    }
    let mut tracker = StreamingUsageTracker::new(provider, None);
    tracker.feed_bytes(stdout.as_bytes());
    tracker.finish()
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
        || (val["type"] == "result" && (
            val["subtype"].as_str().is_some_and(|s| s.starts_with("error_"))
            || matches!(val["status"].as_str(), Some("failed" | "error"))
        ))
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

pub(crate) fn text_indicates_rate_limit(text: &str) -> bool {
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

pub(crate) fn text_indicates_auth_error(text: &str) -> bool {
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
        "cursor" => "cursor agent login",
        _ => "CLI 로그인",
    }
}

pub(crate) fn format_usage_limit_message(provider: &str, human_reason: &str) -> String {
    let label = provider_display_label(provider);
    let alts = provider_switch_alternatives(provider);
    format!(
        "{label} 사용 한도에 도달했습니다: {human_reason}\n하단 모델 선택에서 다른 공급자({alts})나 계정으로 전환해 이어서 진행할 수 있습니다."
    )
}

pub(crate) fn format_auth_required_message(provider: &str, human_reason: &str) -> String {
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
    pub(crate) usage: Option<Box<CliUsageSnapshot>>,
}

impl CliTurnError {
    pub(crate) fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            resets_at: None,
            usage: None,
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
            usage: None,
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
            usage: None,
        };
    }

    let label = provider_display_label(provider);
    let reason = human_reason
        .unwrap_or_else(|| format!("{label} CLI 실행 중 오류가 발생했습니다"));
    CliTurnError {
        code: fallback_code,
        message: truncate_utf8_chars(&reason, MAX_ERROR_MESSAGE_CHARS).to_string(),
        resets_at: None,
        usage: None,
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

async fn drain_next_queued_turn(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    realtime: &Arc<Batch4State>,
    data_dir: &Path,
    session_id: &str,
) {
    let sid_q = session_id.to_string();
    let Ok(Some((thread_id, turn_id, prompt))) =
        run_db(db, move |d| d.next_queued_session_turn(&sid_q)).await
    else {
        return;
    };
    let sid_s = session_id.to_string();
    let Ok(session) = run_db(db, move |d| d.get_session(&sid_s)).await else {
        return;
    };
    spawn_session_turn(SpawnTurnParams {
        db: Arc::clone(db),
        state: Arc::clone(state),
        realtime: Arc::clone(realtime),
        data_dir: data_dir.to_path_buf(),
        session,
        thread_id,
        turn_id,
        prompt,
        is_queued_recovery: true,
    });
}

/// Cancels and removes any active turn handle registered for `session_id`.
pub fn cancel_active_turn(state: &Batch3State, session_id: &str) {
    if let Ok(mut guard) = state.active_turns.lock()
        && let Some(handle) = guard.remove(session_id)
    {
        let _ = handle.cancel_tx.send(());
    }
}

pub(crate) fn turn_timeout_duration() -> Duration {
    let secs = std::env::var("AFDESK_TURN_TIMEOUT_SECS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&s| s > 0)
        .unwrap_or(DEFAULT_TURN_TIMEOUT_SECS);
    Duration::from_secs(secs)
}

pub(crate) fn cancel_timeout_duration() -> Duration {
    let millis = std::env::var("AFDESK_CANCEL_TIMEOUT_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0)
        .unwrap_or(DEFAULT_CANCEL_TIMEOUT_MS);
    Duration::from_millis(millis)
}

pub(crate) fn codex_startup_timeout_duration() -> Duration {
    if let Ok(raw) = std::env::var("AFDESK_CODEX_STARTUP_TIMEOUT_MS")
        && let Ok(ms) = raw.trim().parse::<u64>()
        && ms > 0
    {
        return Duration::from_millis(ms);
    }
    validate_codex_startup_timeouts(CODEX_CLIENT_STARTUP_TIMEOUT, CODEX_SERVER_STARTUP_TIMEOUT)
        .expect("codex client startup timeout must exceed server startup timeout");
    CODEX_CLIENT_STARTUP_TIMEOUT
}

pub(crate) fn validate_codex_startup_timeouts(
    client: Duration,
    server: Duration,
) -> Result<(), &'static str> {
    if client.is_zero() || server.is_zero() {
        return Err("codex startup timeouts must be positive");
    }
    if client <= server {
        return Err("codex client startup timeout must exceed server startup timeout");
    }
    Ok(())
}

pub(crate) fn pgid_reap_grace_duration() -> Duration {
    let millis = std::env::var("AFDESK_PGID_REAP_GRACE_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0);
    millis.map_or(DEFAULT_PGID_REAP_GRACE, Duration::from_millis)
}

/// Returns `true` only when `pgid` can safely be targeted for `-pgid` process-group signaling.
pub fn is_safe_child_pgid(pgid: u32) -> bool {
    pgid > 1 && pgid <= i32::MAX as u32 && pgid != std::process::id()
}

#[cfg(unix)]
fn signal_process_group(pgid: u32, signal: &str) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let sig_arg = format!("-{signal}");
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args([sig_arg.as_str(), "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) => return status.success(),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return false,
        }
    }
    false
}

#[cfg(unix)]
fn is_process_group_alive(pgid: u32) -> bool {
    if !is_safe_child_pgid(pgid) {
        return false;
    }
    let target = format!("-{pgid}");
    for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
        match std::process::Command::new(kill_bin)
            .args(["-0", "--", target.as_str()])
            .env("LC_ALL", "C")
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
        {
            Ok(out) => {
                let stderr = String::from_utf8_lossy(&out.stderr);
                return crate::lock::interpret_kill_probe(out.status.success(), &stderr);
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => continue,
            Err(_) => return false,
        }
    }
    false
}

#[cfg(unix)]
async fn finish_reap_process_group_async(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) {
        return;
    }
    let deadline = tokio::time::Instant::now() + grace;
    while is_process_group_alive(pgid) {
        let now = tokio::time::Instant::now();
        if now >= deadline {
            let _ = signal_process_group(pgid, "KILL");
            return;
        }
        tokio::time::sleep(PGID_POLL_INTERVAL.min(deadline - now)).await;
    }
}

#[cfg(unix)]
fn finish_reap_process_group_blocking(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) {
        return;
    }
    let deadline = std::time::Instant::now() + grace;
    while is_process_group_alive(pgid) {
        let now = std::time::Instant::now();
        if now >= deadline {
            let _ = signal_process_group(pgid, "KILL");
            return;
        }
        std::thread::sleep(PGID_POLL_INTERVAL.min(deadline - now));
    }
}

#[cfg(unix)]
async fn reap_process_group_async(pgid: u32, grace: Duration) {
    if !is_safe_child_pgid(pgid) || !is_process_group_alive(pgid) {
        return;
    }
    let _ = signal_process_group(pgid, "TERM");
    finish_reap_process_group_async(pgid, grace).await;
}

pub(crate) async fn reap_child_process_group(pgid: Option<u32>, grace: Duration) {
    #[cfg(unix)]
    if let Some(pgid) = pgid {
        reap_process_group_async(pgid, grace).await;
    }
    #[cfg(not(unix))]
    let _ = (pgid, grace);
}

pub(crate) struct ProcessGroupGuard {
    pgid: Option<u32>,
    grace: Duration,
}

impl ProcessGroupGuard {
    pub(crate) fn new(pgid: Option<u32>, grace: Duration) -> Self {
        Self {
            pgid: pgid.filter(|&id| is_safe_child_pgid(id)),
            grace,
        }
    }

    pub(crate) fn disarm(&mut self) {
        self.pgid = None;
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        if let Some(pgid) = self.pgid.take() {
            let grace = self.grace;
            let _ = signal_process_group(pgid, "TERM");
            if is_process_group_alive(pgid) {
                if let Ok(handle) = tokio::runtime::Handle::try_current() {
                    handle.spawn(async move {
                        finish_reap_process_group_async(pgid, grace).await;
                    });
                } else {
                    let _ = std::thread::Builder::new()
                        .name("af-pgid-reap".to_string())
                        .spawn(move || finish_reap_process_group_blocking(pgid, grace));
                }
            }
        }
    }
}

fn trim_incomplete_utf8_tail(bytes: &[u8]) -> &[u8] {
    let start = bytes.len().saturating_sub(4);
    let tail = &bytes[start..];
    let mut idx = tail.len();
    while idx > 0 {
        let byte = tail[idx - 1];
        if byte < 0x80 {
            return bytes;
        }
        if (byte & 0b1100_0000) == 0b1100_0000 {
            let expected_len = if (byte & 0b1110_0000) == 0b1100_0000 {
                2
            } else if (byte & 0b1111_0000) == 0b1110_0000 {
                3
            } else if (byte & 0b1111_1000) == 0b1111_0000 {
                4
            } else {
                return bytes;
            };
            let actual_len = tail.len() - (idx - 1);
            if actual_len < expected_len {
                return &bytes[..start + idx - 1];
            }
            return bytes;
        }
        idx -= 1;
    }
    bytes
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut boundary = max_bytes;
    while boundary > 0 && !s.is_char_boundary(boundary) {
        boundary -= 1;
    }
    boundary
}

/// Converts a bounded pipe buffer into valid UTF-8, appending a truncation marker when capped.
pub fn finalize_capped_stream_bytes(
    bytes: &[u8],
    cap: usize,
    truncated: bool,
    stream_name: &str,
) -> String {
    if !truncated {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let marker = format!("\n[{stream_name} truncated at {cap} bytes]");
    if cap <= marker.len() {
        let end = floor_char_boundary(&marker, cap);
        return marker[..end].to_string();
    }
    let prefix_budget = cap - marker.len();
    let prefix_raw = &bytes[..bytes.len().min(prefix_budget)];
    let clean_prefix = trim_incomplete_utf8_tail(prefix_raw);
    let mut text = String::from_utf8_lossy(clean_prefix).into_owned();
    if text.len() > prefix_budget {
        let end = floor_char_boundary(&text, prefix_budget);
        text.truncate(end);
    }
    text.push_str(&marker);
    text
}

pub(crate) fn append_capped_chunk(kept: &mut Vec<u8>, truncated: &mut bool, cap: usize, chunk: &[u8]) {
    if kept.len() < cap {
        let take = (cap - kept.len()).min(chunk.len());
        kept.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            *truncated = true;
        }
    } else if !chunk.is_empty() {
        *truncated = true;
    }
}

async fn read_opt_pipe<R>(pipe: &mut Option<R>, buf: &mut [u8]) -> std::io::Result<usize>
where
    R: tokio::io::AsyncRead + Unpin,
{
    match pipe.as_mut() {
        Some(reader) => reader.read(buf).await,
        None => std::future::pending().await,
    }
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

pub(crate) struct ProviderCliOutput {
    pub(crate) parsed: ParsedCliOutput,
    pub(crate) machine_fallback: bool,
    pub(crate) usage: Option<CliUsageSnapshot>,
    pub(crate) routing_call: Option<Box<crate::agy_routing::RoutingCall>>,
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

struct ChildCollectConfig {
    child_pgid: Option<u32>,
    reap_grace: Duration,
    stdout_cap: usize,
    stderr_cap: usize,
    heartbeat_interval: Duration,
    startup_timeout: Option<Duration>,
}

struct CollectedChildOutput {
    status: std::process::ExitStatus,
    stdout: String,
    stdout_truncated: bool,
    stderr: Vec<u8>,
    usage: Option<CliUsageSnapshot>,
    claude_terminal: Option<Value>,
}

async fn wait_cancel_opt(cancel_rx: Option<oneshot::Receiver<()>>) {
    match cancel_rx {
        Some(rx) => {
            let _ = rx.await;
        }
        None => std::future::pending().await,
    }
}

async fn collect_child_output_with_limits<F>(
    mut child: tokio::process::Child,
    cfg: ChildCollectConfig,
    mut tracker: StreamingUsageTracker,
    mut on_progress: F,
) -> Result<CollectedChildOutput, std::io::Error>
where
    F: FnMut(CliProgressSignal),
{
    let ChildCollectConfig {
        child_pgid,
        reap_grace,
        stdout_cap,
        stderr_cap,
        heartbeat_interval,
        startup_timeout,
    } = cfg;
    #[cfg(not(unix))]
    let _ = (child_pgid, reap_grace);

    let mut stdout_reader = child.stdout.take();
    let mut stderr_reader = child.stderr.take();
    let effective_interval = heartbeat_interval.max(MIN_PROGRESS_HEARTBEAT_INTERVAL);
    let stdout_throttle = (effective_interval / 2).max(MIN_PROGRESS_HEARTBEAT_INTERVAL);

    let mut stdout_kept = Vec::new();
    let mut stdout_truncated = false;
    let mut stderr_kept = Vec::new();
    let mut stderr_truncated = false;
    let mut stdout_chunk = [0u8; PIPE_READ_CHUNK_BYTES];
    let mut stderr_chunk = [0u8; PIPE_READ_CHUNK_BYTES];

    let mut heartbeat = tokio::time::interval(effective_interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let mut last_progress = tokio::time::Instant::now();
    let mut saw_output = false;
    let mut startup_deadline = startup_timeout.map(|d| tokio::time::Instant::now() + d);

    let mut wait_fut = std::pin::pin!(child.wait());
    let mut exit_status: Option<std::process::ExitStatus> = None;
    let mut post_exit_deadline: Option<tokio::time::Instant> = None;
    let mut reaped_after_exit = false;

    while exit_status.is_none() || stdout_reader.is_some() || stderr_reader.is_some() {
        tokio::select! {
            res = &mut wait_fut, if exit_status.is_none() => {
                exit_status = Some(res?);
                startup_deadline = None;
                post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
            }
            res = read_opt_pipe(&mut stdout_reader, &mut stdout_chunk), if stdout_reader.is_some() => {
                match res? {
                    0 => stdout_reader = None,
                    n => {
                        tracker.feed_bytes(&stdout_chunk[..n]);
                        append_capped_chunk(
                            &mut stdout_kept,
                            &mut stdout_truncated,
                            stdout_cap,
                            &stdout_chunk[..n],
                        );
                        saw_output = true;
                        startup_deadline = None;
                        if exit_status.is_some() {
                            post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                        } else if last_progress.elapsed() >= stdout_throttle {
                            on_progress(CliProgressSignal {
                                heartbeat: false,
                                has_output: true,
                            });
                            last_progress = tokio::time::Instant::now();
                        }
                    }
                }
            }
            res = read_opt_pipe(&mut stderr_reader, &mut stderr_chunk), if stderr_reader.is_some() => {
                match res? {
                    0 => stderr_reader = None,
                    n => {
                        append_capped_chunk(
                            &mut stderr_kept,
                            &mut stderr_truncated,
                            stderr_cap,
                            &stderr_chunk[..n],
                        );
                        if exit_status.is_some() {
                            post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                        }
                    }
                }
            }
            _ = heartbeat.tick(), if exit_status.is_none() => {
                on_progress(CliProgressSignal {
                    heartbeat: true,
                    has_output: saw_output,
                });
                last_progress = tokio::time::Instant::now();
            }
            _ = sleep_until_opt(startup_deadline), if startup_deadline.is_some() && !saw_output && exit_status.is_none() => {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "cli_startup_timeout"));
            }
            _ = sleep_until_opt(post_exit_deadline), if post_exit_deadline.is_some() && (stdout_reader.is_some() || stderr_reader.is_some()) => {
                if !reaped_after_exit {
                    reaped_after_exit = true;
                    #[cfg(unix)]
                    if let Some(pgid) = child_pgid {
                        reap_process_group_async(pgid, reap_grace).await;
                    }
                    post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                } else {
                    if stdout_reader.is_some() { tracker.mark_file_stream_truncated(); }
                    stdout_reader = None;
                    stderr_reader = None;
                    post_exit_deadline = None;
                }
            }
        }
    }

    #[cfg(unix)]
    if !reaped_after_exit
        && let Some(pgid) = child_pgid
    {
        reap_process_group_async(pgid, reap_grace).await;
    }

    tracker.flush_remaining();
    let claude_terminal = tracker.claude_terminal.take();
    let usage = tracker.finish();
    let stdout_text =
        finalize_capped_stream_bytes(&stdout_kept, stdout_cap, stdout_truncated, "stdout");
    let stderr_bytes =
        finalize_capped_stream_bytes(&stderr_kept, stderr_cap, stderr_truncated, "stderr")
            .into_bytes();
    Ok(CollectedChildOutput {
        status: exit_status.expect("child process exited before collection finished"),
        stdout: stdout_text,
        stdout_truncated,
        stderr: stderr_bytes,
        usage,
        claude_terminal,
    })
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

    fn command(&self, invocation: &CliInvocation) -> Command {
        let mut cmd = Command::new(&self.binary);
        cmd.args(&invocation.args).env("PATH", &self.path);
        for key in &invocation.env_remove {
            cmd.env_remove(key);
        }
        cmd.envs(&invocation.env)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }
        if self.cwd.is_dir() {
            cmd.current_dir(&self.cwd);
        }
        cmd
    }

    #[cfg(test)]
    pub(crate) async fn run_with_progress_and_usage_sink<F>(
        &self,
        provider: &str,
        invocation: &CliInvocation,
        heartbeat_interval: Duration,
        external_sink: Option<UsageSnapshotSink>,
        on_progress: F,
    ) -> Result<ProviderCliOutput, CliTurnError>
    where
        F: FnMut(CliProgressSignal),
    {
        self.run_with_progress_and_usage_sink_with_cancel(
            provider,
            invocation,
            heartbeat_interval,
            external_sink,
            None,
            None,
            on_progress,
        )
        .await
    }

    pub(crate) async fn run_with_progress_and_usage_sink_with_cancel<F>(
        &self,
        provider: &str,
        invocation: &CliInvocation,
        heartbeat_interval: Duration,
        external_sink: Option<UsageSnapshotSink>,
        file_sink: Option<FileEvidenceSink>,
        cancel_rx: Option<oneshot::Receiver<()>>,
        on_progress: F,
    ) -> Result<ProviderCliOutput, CliTurnError>
    where
        F: FnMut(CliProgressSignal),
    {
        if let Some(plan) = invocation.acp_turn.as_ref() {
            return run_agy_acp_turn(
                self.command(invocation),
                AcpTurnRequest {
                    plan,
                    cwd: &self.cwd,
                    heartbeat_interval,
                    usage_sink: external_sink,
                    file_sink,
                    cancel_rx,
                },
                on_progress,
            )
            .await;
        }
        if is_agy_provider(provider) {
            return Err(CliTurnError::new(
                "agy_acp_required",
                "AGY는 `agy acp --stdio` 연결로만 실행할 수 있습니다.",
            ));
        }
        let mut cmd = self.command(invocation);
        let child = cmd.spawn().map_err(|err| {
            CliTurnError::new(
                "cli_spawn_failed",
                format!("Failed to start {}: {err}", self.binary.display()),
            )
        })?;
        let child_pgid = child.id();
        let reap_grace = pgid_reap_grace_duration();
        let mut pgid_guard = ProcessGroupGuard::new(child_pgid, reap_grace);
        let timeout = turn_timeout_duration();
        let startup_timeout = normalize_provider_id(provider)
            .eq_ignore_ascii_case("codex")
            .then(codex_startup_timeout_duration);
        let usage_sink = external_sink.unwrap_or_else(|| Arc::new(std::sync::Mutex::new(None)));
        let mut tracker = StreamingUsageTracker::new(provider, Some(Arc::clone(&usage_sink)));
        tracker.file_sink = file_sink.clone();
        let collected = tokio::select! {
            biased;
            _ = wait_cancel_opt(cancel_rx) => {
                reap_child_process_group(child_pgid, reap_grace).await;
                pgid_guard.disarm();
                let mut cli_err = CliTurnError::new("turn_cancelled", "Turn was cancelled");
                cli_err.usage = usage_sink
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .map(Box::new);
                return Err(cli_err);
            }
            outcome = tokio::time::timeout(
                timeout,
                collect_child_output_with_limits(
                    child,
                    ChildCollectConfig {
                        child_pgid,
                        reap_grace,
                        stdout_cap: MAX_CLI_STDOUT_BYTES,
                        stderr_cap: MAX_CLI_STDERR_BYTES,
                        heartbeat_interval,
                        startup_timeout,
                    },
                    tracker,
                    on_progress,
                ),
            ) => outcome,
        };
        let CollectedChildOutput {
            status, stdout, stdout_truncated: truncated, stderr: stderr_bytes,
            usage: streamed_usage, claude_terminal,
        } = match collected {
            Ok(Ok(output)) => {
                pgid_guard.disarm();
                output
            }
            Ok(Err(err)) => {
                reap_child_process_group(child_pgid, reap_grace).await;
                pgid_guard.disarm();
                let mut cli_err = if err.kind() == std::io::ErrorKind::TimedOut
                    && err.to_string() == "cli_startup_timeout"
                {
                    CliTurnError::new(
                        "cli_startup_timeout",
                        "Codex CLI startup timed out before emitting output",
                    )
                } else {
                    CliTurnError::new(
                        "cli_wait_failed",
                        format!("Failed waiting on provider CLI: {err}"),
                    )
                };
                cli_err.usage = usage_sink
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .map(Box::new);
                return Err(cli_err);
            }
            Err(_) => {
                reap_child_process_group(child_pgid, reap_grace).await;
                pgid_guard.disarm();
                let mut cli_err = CliTurnError::new(
                    "turn_timeout",
                    format!("Turn timed out after {}s", timeout.as_secs()),
                );
                cli_err.usage = usage_sink
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                    .map(Box::new);
                return Err(cli_err);
            }
        };

        let usage = streamed_usage.or_else(|| extract_cli_usage_snapshot(provider, &stdout));
        if normalize_provider_id(provider).eq_ignore_ascii_case("claude") {
            if status.success() && !claude_terminal.as_ref().is_some_and(json_object_has_error_signal) {
                if let Some(terminal) = claude_terminal.as_ref() {
                    let parsed = parse_claude_output(&stdout, Some(terminal));
                    if !parsed.text.is_empty() {
                        return Ok(ProviderCliOutput { parsed, machine_fallback: false, usage, routing_call: None });
                    }
                }
                let mut err = CliTurnError::new("cli_missing_result", "Claude did not return a final answer.");
                err.usage = usage.map(Box::new);
                return Err(err);
            }
            // Never classify the raw stream: it can contain tool arguments and private output.
            let safe_result = claude_terminal.map(|v| v.to_string()).unwrap_or_default();
            let mut err = classify_cli_turn_error(provider, &safe_result, &String::from_utf8_lossy(&stderr_bytes), status.code());
            err.usage = usage.map(Box::new);
            return Err(err);
        }
        if status.success() && !is_cli_error_output(provider, &stdout) {
            let streamed_files = file_sink.as_ref().map(|s| s.lock().expect("file evidence").has_records());
            let parsed = parse_captured_cli_output(provider, &stdout, truncated, streamed_files);
            let machine_fallback =
                parsed.text == stdout.trim() && !parse_json_objects_rev(&stdout).is_empty();
            return Ok(ProviderCliOutput {
                parsed,
                machine_fallback,
                usage,
                routing_call: None,
            });
        }
        let mut err = classify_cli_turn_error(
            provider,
            &stdout,
            &String::from_utf8_lossy(&stderr_bytes),
            status.code(),
        );
        err.usage = usage.map(Box::new);
        Err(err)
    }
}

pub(crate) fn emit_turn_progress(
    realtime: &Batch4State,
    session_id: &str,
    turn_id: &str,
    label: &str,
    phase: Option<&str>,
    signal: CliProgressSignal,
    trace: Option<&InvocationTrace>,
) {
    let mut payload = json!({
        "sessionId": session_id,
        "turnId": turn_id,
        "label": label,
        "phase": phase,
        "heartbeat": signal.heartbeat,
        "hasOutput": signal.has_output,
    });
    if let Some(trace) = trace
        && let Some(obj) = payload.as_object_mut()
    {
        obj.insert("invocationId".to_string(), json!(trace.invocation_id));
        obj.insert(
            "parentInvocationId".to_string(),
            json!(trace.parent_invocation_id),
        );
    }
    realtime.publish_ephemeral_event(
        "agent.turn.progress",
        None,
        Some(session_id.to_string()),
        payload,
    );
}

struct ActiveTurnSlotGuard {
    state: Arc<Batch3State>,
    session_id: String,
    turn_id: String,
}

impl Drop for ActiveTurnSlotGuard {
    fn drop(&mut self) {
        release_active_turn_slot(&self.state, &self.session_id, &self.turn_id);
    }
}

fn release_active_turn_slot(state: &Batch3State, session_id: &str, turn_id: &str) {
    let mut guard = state
        .active_turns
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard
        .get(session_id)
        .is_some_and(|entry| entry.turn_id == turn_id)
    {
        guard.remove(session_id);
    }
}

fn finish_active_turn_handle(
    state: &Batch3State,
    session_id: &str,
    turn_id: &str,
    cancel_rx: &mut oneshot::Receiver<()>,
) -> bool {
    let cancelled = cancel_rx.try_recv().is_ok();
    release_active_turn_slot(state, session_id, turn_id);
    cancelled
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

pub(crate) fn isolated_subscription_env_removals(norm_provider: &str) -> Vec<String> {
    let vars: &[&str] = match normalize_provider_id(&norm_provider.trim().to_ascii_lowercase()) {
        "claude" => &[
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ],
        "codex" => &[
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "OPENAI_API_BASE",
            "CODEX_API_KEY",
        ],
        "gemini" | "agy" => &[
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
        ],
        _ => &[],
    };
    vars.iter().map(|v| (*v).to_string()).collect()
}

pub(crate) fn resolve_isolated_profile_env(
    data_dir: &Path,
    provider: &str,
    profile_dir: Option<&str>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let Some(raw) = profile_dir.map(str::trim).filter(|s| !s.is_empty()) else {
        return env;
    };
    let p = PathBuf::from(raw);
    let resolved = if p.is_absolute() { p } else { data_dir.join(p) };
    let val = resolved.display().to_string();
    match normalize_provider_id(&provider.to_ascii_lowercase()) {
        "codex" => {
            env.insert("CODEX_HOME".to_string(), val);
        }
        "claude" => {
            env.insert("CLAUDE_CONFIG_DIR".to_string(), val);
        }
        "gemini" => {
            env.insert("GEMINI_CLI_HOME".to_string(), val);
            env.insert(
                "XDG_CONFIG_HOME".to_string(),
                resolved.join("config").display().to_string(),
            );
            env.insert(
                "XDG_DATA_HOME".to_string(),
                resolved.join("data").display().to_string(),
            );
        }
        "cursor" => {
            env.insert("CURSOR_CONFIG_DIR".to_string(), val);
            env.insert(
                "XDG_CONFIG_HOME".to_string(),
                resolved.join("config").display().to_string(),
            );
        }
        _ => {}
    }
    env
}

fn is_default_host_account_alias(req_id: &str) -> bool {
    let trimmed = req_id.trim();
    trimmed.is_empty() || trimmed.starts_with("default:")
}

pub(crate) async fn resolve_session_account_isolation(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    provider: &str,
    account_id: Option<&str>,
    turn: Option<(&str, &str)>,
) -> Result<(BTreeMap<String, String>, Vec<String>, Option<String>), CliTurnError> {
    let norm_provider = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string();
    let turn = turn.map(|(sid, tid)| (sid.to_owned(), tid.to_owned()));
    let (accounts, selected) = run_db(db, move |d| {
        let selected = match turn {
            Some((sid, tid)) => d.turn_subscription_model(&sid, &tid)?,
            None => None,
        };
        Ok((d.list_provider_accounts()?, selected))
    })
        .await
        .map_err(|err| {
            CliTurnError::new(
                "account_lookup_failed",
                format!("Failed to load provider accounts: {err}"),
            )
        })?;
    let subscription_only = selected.is_some();
    if let Some(selected) = &selected
        && (selected.provider != norm_provider || selected.account_id.as_deref() != account_id)
    {
        return Err(CliTurnError::new(
            "model_unavailable",
            "선택한 모델의 계정이 바뀌었습니다.",
        ));
    }
    let explicit_id = account_id
        .map(str::trim)
        .filter(|s| subscription_only || !is_default_host_account_alias(s));
    let matched = if let Some(req_id) = explicit_id {
        if !subscription_only
            && norm_provider == "agy"
            && crate::agy_account::is_legacy_agy_alias(req_id)
        {
            None
        } else {
            let Some(found) = accounts
                .iter()
                .find(|a| a.get("id").and_then(Value::as_str) == Some(req_id))
            else {
                return Err(CliTurnError::new(
                    "account_unavailable",
                    format!("선택한 계정({req_id})을 찾을 수 없습니다."),
                ));
            };
            let enabled = found.get("enabled").and_then(Value::as_bool) == Some(true);
            let archived = found.get("archivedAt").is_some_and(|v| !v.is_null());
            let kind = found
                .get("providerKind")
                .and_then(Value::as_str)
                .map(|k| normalize_provider_id(&k.trim().to_ascii_lowercase()).to_string())
                .unwrap_or_default();
            if !enabled
                || archived
                || kind != norm_provider
                || (subscription_only && found["authMode"] != "subscription_cli")
            {
                return Err(CliTurnError::new(
                    "account_unavailable",
                    format!("선택한 계정({req_id})을 사용할 수 없습니다."),
                ));
            }
            Some(found.clone())
        }
    } else if subscription_only {
        None
    } else {
        select_active_account_for_provider(&accounts, &norm_provider, account_id)
    };
    let env = if norm_provider == "agy" {
        let home_dir = resolve_user_home_dir(data_dir);
        let env_agy_home = std::env::var("AGY_HOME").ok();
        resolve_agy_account_env(data_dir, &home_dir, env_agy_home.as_deref(), matched.as_ref()).env
    } else if let Some(ref acc) = matched
        && acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir")
    {
        let profile_dir = acc.get("profileDir").and_then(Value::as_str);
        resolve_isolated_profile_env(data_dir, &norm_provider, profile_dir)
    } else {
        BTreeMap::new()
    };
    let env_remove = if subscription_only {
        let isolated = matched
            .as_ref()
            .is_some_and(|a| a["profileIsolation"] == "isolated_dir");
        crate::model_discovery::subscription_env_removals(&norm_provider, isolated)
    } else if let Some(ref acc) = matched
        && acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir")
        && acc.get("authMode").and_then(Value::as_str) == Some("subscription_cli")
    {
        isolated_subscription_env_removals(&norm_provider)
    } else {
        Vec::new()
    };
    let resolved_id = matched.and_then(|mut a| match a.get_mut("id")?.take() {
        Value::String(id) => Some(id),
        _ => None,
    });
    Ok((env, env_remove, resolved_id))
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

async fn resolve_session_project_metadata(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: Option<&str>,
    cwd: &str,
) -> (Option<String>, Option<PathBuf>) {
    let trimmed_cwd = cwd.trim();
    let cwd_fallback = (!trimmed_cwd.is_empty() && Path::new(trimmed_cwd) != data_dir)
        .then(|| PathBuf::from(trimmed_cwd));
    let Some(pid) = project_id
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return (None, cwd_fallback);
    };
    let Ok(project) = run_db(db, move |d| d.get_project(&pid)).await else {
        return (None, cwd_fallback);
    };
    let proj_path = PathBuf::from(&project.path);
    let effective_dir = if project_instructions_path(&proj_path).is_file() {
        Some(proj_path)
    } else if let Some(ref cwd_dir) = cwd_fallback
        && project_instructions_path(cwd_dir).is_file()
    {
        Some(cwd_dir.clone())
    } else {
        Some(proj_path)
    };
    (Some(project.name), effective_dir)
}

async fn load_effective_session_autonomy(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session: &SessionRecord,
) -> String {
    let project = match session.project_id.as_deref() {
        Some(pid) => {
            let pid = pid.to_string();
            run_db(db, move |db| db.get_project(&pid)).await.ok()
        }
        None => None,
    };
    let settings = read_settings_json(data_dir);
    let settings_autonomy = settings
        .get("autonomy")
        .and_then(|a| a.get("default"))
        .and_then(Value::as_str);
    resolve_effective_session_autonomy(
        session,
        project.as_ref().and_then(|p| p.autonomy.as_deref()),
        project.as_ref().map(|p| p.autonomy_mode.as_str()),
        settings_autonomy,
    )
}

async fn resolve_role_prompt_for_session(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    session: &SessionRecord,
    cwd: &str,
) -> Option<String> {
    if !session_needs_role_prompt(&session.provider, session.resume_token.as_deref())
        && !is_agy_provider(&session.provider)
    {
        return None;
    }
    let (role_prompt, project_dir) = match session.role.trim().to_ascii_lowercase().as_str() {
        "pm" => {
            let (project_name, project_dir) = resolve_session_project_metadata(
                db,
                data_dir,
                session.project_id.as_deref(),
                cwd,
            )
            .await;
            let prompt = build_role_system_prompt(&RolePromptContext {
                role: "pm",
                project_name: project_name.as_deref(),
                cwd,
                projects: &[],
            });
            (prompt, project_dir)
        }
        "orchestrator" => {
            let projects: Vec<(String, String)> = run_db(db, |d| d.list_projects(false))
                .await
                .unwrap_or_default()
                .into_iter()
                .map(|p| (p.name, p.path))
                .collect();
            let prompt = build_role_system_prompt(&RolePromptContext {
                role: "orchestrator",
                project_name: None,
                cwd,
                projects: &projects,
            });
            (prompt, None)
        }
        _ => {
            let (_, project_dir) = resolve_session_project_metadata(
                db,
                data_dir,
                session.project_id.as_deref(),
                cwd,
            )
            .await;
            (None, project_dir)
        }
    };
    let shared_instructions = load_effective_instructions(data_dir, project_dir.as_deref());
    combine_role_and_shared_instructions(role_prompt, shared_instructions)
}

async fn resolve_handoff_context_for_session(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    turn_id: &str,
) -> Result<Option<String>, DbError> {
    if session.resume_token.is_some() && !is_agy_provider(&session.provider) {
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
        let turns: Vec<_> = d
            .list_turns(&session_id)?
            .into_iter()
            .map(|turn| json!({ "id": turn.id, "status": turn.status }))
            .collect();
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
        Ok(build_conversation_handoff_context(
            &items,
            &turns,
            &exclude_turn_id,
        ))
    })
    .await
}

struct SessionTurn<'a> {
    session: &'a SessionRecord,
    thread_id: &'a str,
    turn_id: &'a str,
    prompt: &'a str,
    invocation_id: &'a str,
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

#[cfg(test)]
pub(crate) fn capture_test_cli_stream(provider: &str, stdout: &str) -> (ParsedCliOutput, Option<Value>) {
    let sink = FileEvidenceSink::default();
    let mut tracker = StreamingUsageTracker::new(provider, None);
    tracker.file_sink = Some(sink.clone());
    for chunk in stdout.as_bytes().chunks(8192) {
        tracker.feed_bytes(chunk);
    }
    tracker.finish();
    let files = std::mem::take(&mut *sink.lock().unwrap()).finish(false);
    (parse_captured_cli_output(provider, stdout, false, Some(files.is_some())), files)
}

#[cfg(test)]
mod file_stream_tests {
    use super::{FileEvidenceSink, StreamingUsageTracker, MAX_USAGE_MULTILINE_BYTES};

    #[test]
    fn turn_diff_unframed_recovery_never_attributes_a_nested_file_event() {
        let sink = FileEvidenceSink::default();
        let mut tracker = StreamingUsageTracker::new("codex", None);
        tracker.file_sink = Some(sink.clone());
        tracker.feed_bytes(b"{\"envelope\":[\n");
        let mut fragment = vec![b'x'; MAX_USAGE_MULTILINE_BYTES];
        fragment.push(b'\n');
        tracker.feed_bytes(&fragment);
        tracker.feed_bytes(br#"{"type":"item.completed","item":{"type":"file_change","status":"completed","changes":[{"path":"not-attributable","kind":"add"}]}}"#);
        drop(tracker);
        let evidence = std::mem::take(&mut *sink.lock().unwrap()).finish(false).unwrap();
        assert_eq!(evidence, serde_json::json!({"files":[],"truncated":true}));
    }

    fn file_event(path: &str) -> String {
        serde_json::json!({
            "type":"item.completed","item":{"id":path,"type":"file_change","status":"completed",
            "changes":[{"path":path,"kind":"add"}]}
        }).to_string()
    }

    #[test]
    fn turn_diff_recovers_exactly_at_the_end_of_an_oversized_json_envelope() {
        for (prefix, cap) in [
            (b"{\"padding\":\"".as_slice(), super::MAX_USAGE_LINE_BYTES),
            (b"{\n  \"padding\":\"".as_slice(), MAX_USAGE_MULTILINE_BYTES),
        ] {
            let sink = FileEvidenceSink::default();
            let mut tracker = StreamingUsageTracker::new("codex", None);
            tracker.file_sink = Some(sink.clone());
            tracker.feed_bytes(format!("{}\n", file_event("before.rs")).as_bytes());
            tracker.feed_bytes(prefix);
            let fill = [b'x'; 8192];
            for _ in 0..=cap / fill.len() { tracker.feed_bytes(&fill); }
            // Split an escaped quote across reads; braces following it are string data.
            tracker.feed_bytes(b"\\");
            tracker.feed_bytes(b"\"}]\", \"nested\": [\n");
            tracker.feed_bytes(file_event("not-top-level.rs").as_bytes());
            tracker.feed_bytes(b"\n]}\n");
            tracker.feed_bytes(file_event("after.rs").as_bytes());
            tracker.finish();
            let evidence = std::mem::take(&mut *sink.lock().unwrap()).finish(false).unwrap();
            assert_eq!(evidence["truncated"], true);
            let files = evidence["files"].as_array().unwrap();
            assert_eq!(files.len(), 2);
            assert_eq!(files[0]["path"], "before.rs");
            assert_eq!(files[1]["path"], "after.rs");
        }
    }

    #[test]
    fn turn_diff_dropped_partial_record_marks_prior_evidence_incomplete() {
        for partial in [b"{\"type\":\"item.".as_slice(), b"[  {\"type\":\"item.".as_slice()] {
            let sink = FileEvidenceSink::default();
            let mut tracker = StreamingUsageTracker::new("codex", None);
            tracker.file_sink = Some(sink.clone());
            tracker.feed_bytes(format!("{}\n", file_event("applied.rs")).as_bytes());
            tracker.feed_bytes(partial);
            drop(tracker); // cancellation drops the active pipe reader before EOF
            let evidence = std::mem::take(&mut *sink.lock().unwrap()).finish(false).unwrap();
            assert_eq!(evidence["truncated"], true);
            assert_eq!(evidence["files"].as_array().unwrap().len(), 1);
            assert_eq!(evidence["files"][0]["state"], "applied");
        }
    }

    #[test]
    fn claude_stream_recovers_the_terminal_record_after_impossible_json_openers() {
        let answer = br#"{"type":"result","result":"final answer","session_id":"current"}"#;
        for diagnostic in [
            "[INFO", "[2026-11-30", "[true false", "[tru", "[\"unterminated", "{bad",
        ] {
            let stream = [diagnostic.as_bytes(), b"\n", answer].concat();
            for split in 0..=stream.len() {
                let mut tracker = StreamingUsageTracker::new("claude", None);
                tracker.feed_bytes(&stream[..split]);
                tracker.feed_bytes(&stream[split..]);
                tracker.flush_remaining();
                let result = tracker.claude_terminal.as_ref().expect("terminal record at EOF");
                assert_eq!(result["result"], "final answer", "{diagnostic}, split {split}");
                assert_eq!(result["session_id"], "current");
            }
        }
    }

    #[test]
    fn claude_stream_only_accepts_a_pretty_array_result_after_its_envelope_closes() {
        let mut tracker = StreamingUsageTracker::new("claude", None);
        for byte in br#"[ true, 1.5e-2, null,
            {"nested": [
                {"type":"result","result":"not top level"}
            ]},
            {"type":"result","result":"array answer"}
        "#.chunks(1) {
            tracker.feed_bytes(byte);
        }
        assert!(tracker.claude_terminal.is_none());
        tracker.feed_bytes(b"]\n");
        assert_eq!(tracker.claude_terminal.as_ref().unwrap()["result"], "array answer");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_terminal_answer_fields_require_a_successful_result_record() {
        let cli = super::ProviderCli {
            binary: "/bin/sh".into(), path: "/bin".into(), cwd: std::env::temp_dir(),
        };
        for (record, exit, expected) in [
            (r#"{"type":"result","response":"response answer"}"#, "0", Some("response answer")),
            (r#"{"type":"result","text":"text answer"}"#, "0", Some("text answer")),
            ("[INFO\n{\"type\":\"result\",\"result\":\"after diagnostic\"}", "0", Some("after diagnostic")),
            (r#"{"type":"assistant","text":"tool output"}"#, "0", None),
            (r#"{"type":"tool_result","response":"private output"}"#, "0", None),
            ("{\n\"tool_output\": [\n{\"type\":\"result\",\"response\":\"nested tool output\"}\n]}", "0", None),
            (r#"{"type":"result","is_error":true,"response":"not an answer"}"#, "0", None),
            (r#"{"type":"result","subtype":"error_max_turns","text":"not an answer"}"#, "0", None),
            (r#"{"type":"result","status":"failed","response":"not an answer"}"#, "0", None),
            (r#"{"type":"result","text":"nonzero exit"}"#, "17", None),
        ] {
            let invocation = super::CliInvocation {
                args: ["-c", r#"printf '%s\n' "$1"; exit "$2""#, "fixture", record, exit]
                    .map(str::to_owned).into(),
                env: Default::default(), env_remove: Vec::new(), acp_turn: None,
            };
            let actual = cli.run_with_progress_and_usage_sink(
                "claude", &invocation, std::time::Duration::from_secs(1), None, |_| {},
            ).await;
            if let Some(answer) = expected {
                assert_eq!(actual.unwrap().parsed.text, answer);
            } else {
                assert!(actual.is_err(), "accepted non-answer: {record}");
            }
        }
    }
}

async fn persist_interrupted_files(
    db: &Arc<DeskDb>, realtime: &Arc<Batch4State>, turn: &SessionTurn<'_>, files: Option<Value>,
) {
    let Some(files) = files else { return; };
    let sid = turn.session.id.clone();
    let tid = turn.thread_id.to_owned();
    let trid = turn.turn_id.to_owned();
    if let Err(err) = run_db(db, move |d| d.record_interrupted_turn_files(&sid, &tid, &trid, files)).await {
        eprintln!("Failed to record interrupted turn file activity: {err}");
    }
    sync_db_events_and_notify(db, realtime).await;
}

async fn fail_turn_and_notify(
    db: &Arc<DeskDb>,
    realtime: &Arc<Batch4State>,
    turn: &SessionTurn<'_>,
    code: &str,
    message: &str,
    resets_at: Option<&str>,
    file_evidence: Option<Value>,
) {
    let sid = turn.session.id.clone();
    let tid = turn.thread_id.to_string();
    let trid = turn.turn_id.to_string();
    let code_owned = code.to_string();
    let msg_owned = truncate_utf8_chars(message.trim(), MAX_ERROR_MESSAGE_CHARS).to_string();
    let limit_payload = (turn.emit_native_provider_limit && code == "usage_limit_reached")
        .then(|| turn.limit_reached_payload(&msg_owned, resets_at));
    if let Err(err) = run_db(db, move |d| {
        let failed = d.fail_session_turn(&sid, &tid, &trid, &code_owned, &msg_owned, file_evidence)?;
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
    file_evidence: Option<Value>,
) {
    let sid = turn.session.id.clone();
    let tid = turn.thread_id.to_string();
    let trid = turn.turn_id.to_string();
    if let Err(err) = run_db(db, move |d| {
        d.complete_session_turn(&sid, &tid, &trid, &text, resume_token.as_deref(), file_evidence)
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
    let project_id = turn.session.project_id.clone();
    let thread_id = turn.thread_id.to_string();
    let turn_id = turn.turn_id.to_string();
    let parent_invocation_id = turn.invocation_id.to_string();
    let cwd = PathBuf::from(&turn.session.cwd);
    let body = json!({
        "content": task,
        "clientMessageId": format!("session-{}-{}", turn.session.id, turn.turn_id),
    });
    let (payload, bot_turn) = run_db(&runtime.db, move |db| {
        let selected = db.turn_subscription_model(&session_id, &turn_id)?;
        let (response, mut bot_turn) = prepare_bot_chat_turn(
            db,
            &bot_id,
            &body,
            BotChatOrigin::Session {
                session_id,
                project_id,
                thread_id,
                turn_id,
                cwd,
                context,
                parent_invocation_id,
            },
        )?;
        if let Some(turn) = &mut bot_turn {
            turn.model_selection = selected;
        }
        Ok((response, bot_turn))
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
    let session_lock = runtime.state.session_lock(&turn.session.id);
    let _session_guard = session_lock.lock().await;
    if finish_active_turn_handle(&runtime.state, &turn.session.id, turn.turn_id, cancel) {
        return true;
    }
    match result {
        Ok(text) => {
            complete_turn_and_notify(&runtime.db, &runtime.realtime, turn, text, None, None).await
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
                None,
            )
            .await;
        }
    }
    drain_next_queued_turn(
        &runtime.db,
        &runtime.state,
        &runtime.realtime,
        &runtime.data_dir,
        &turn.session.id,
    )
    .await;
    true
}

#[derive(Clone)]
pub(crate) struct UsagePersistenceTarget {
    pub(crate) session_id: String,
    pub(crate) turn_id: String,
    pub(crate) thread_id: String,
    pub(crate) project_id: Option<String>,
    pub(crate) provider: String,
    pub(crate) account_id: Option<String>,
    pub(crate) model: Option<String>,
    pub(crate) role: String,
    pub(crate) source: String,
    pub(crate) automation_id: Option<String>,
    pub(crate) codex_thread_id: Option<String>,
    pub(crate) codex_is_resumed: bool,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct AcpCostState {
    prev: Option<f64>,
    last_turn_id: String,
    last: f64,
}

struct AcpCostResolution {
    reported_cost_usd: Option<f64>,
    next_flag: Option<(String, AcpCostState)>,
}

fn resolve_agy_acp_cost_and_next_state_on_conn(
    conn: &af_desk_db::rusqlite::Connection,
    acp_session_id: Option<&str>,
    is_resumed: bool,
    turn_id: &str,
    raw_cost: f64,
) -> af_desk_db::rusqlite::Result<AcpCostResolution> {
    let unchanged = |reported_cost_usd, next_flag| AcpCostResolution {
        reported_cost_usd,
        next_flag,
    };
    if !raw_cost.is_finite() || raw_cost < 0.0 {
        return Ok(unchanged(None, None));
    }
    let Some(sid) = acp_session_id.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(unchanged((!is_resumed).then_some(raw_cost), None));
    };
    let flag_key = format!("agy_acp_cost:{sid}");
    let mut stmt = conn.prepare("SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1")?;
    let mut rows = stmt.query([flag_key.as_str()])?;
    let stored = match rows.next()? {
        Some(row) => serde_json::from_str::<AcpCostState>(&row.get::<_, String>(0)?).ok(),
        None => None,
    };
    if !is_resumed {
        let baseline = stored
            .as_ref()
            .filter(|state| state.last_turn_id == turn_id)
            .map_or(Some(0.0), |state| state.prev);
        let delta = baseline.map(|base| (raw_cost - base).max(0.0));
        let next = AcpCostState {
            prev: baseline,
            last_turn_id: turn_id.to_string(),
            last: stored
                .as_ref()
                .map_or(raw_cost, |state| raw_cost.max(state.last)),
        };
        return Ok(unchanged(delta, Some((flag_key, next))));
    }
    match stored {
        Some(state) => {
            let baseline = if state.last_turn_id == turn_id {
                state.prev
            } else {
                Some(state.last)
            };
            match baseline {
                Some(base) if raw_cost >= base => {
                    let next = AcpCostState {
                        prev: Some(base),
                        last_turn_id: turn_id.to_string(),
                        last: raw_cost.max(state.last),
                    };
                    Ok(unchanged(Some(raw_cost - base), Some((flag_key, next))))
                }
                Some(_) => Ok(unchanged(None, None)),
                None => {
                    let next = AcpCostState {
                        prev: None,
                        last_turn_id: turn_id.to_string(),
                        last: raw_cost.max(state.last),
                    };
                    Ok(unchanged(None, Some((flag_key, next))))
                }
            }
        }
        None => {
            let next = AcpCostState {
                prev: None,
                last_turn_id: turn_id.to_string(),
                last: raw_cost,
            };
            Ok(unchanged(None, Some((flag_key, next))))
        }
    }
}

pub(crate) async fn persist_usage_snapshot(
    db: &Arc<DeskDb>,
    target: UsagePersistenceTarget,
    snapshot: Option<&CliUsageSnapshot>,
) {
    let Some(snapshot) = snapshot.cloned() else {
        return;
    };
    let norm_provider = normalize_provider_id(&target.provider.trim().to_ascii_lowercase()).to_string();
    let provider = if norm_provider.is_empty() {
        "unknown".to_string()
    } else {
        norm_provider
    };
    let account_id = target
        .account_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("default:{provider}"));
    let model = snapshot
        .model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            target
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("default")
        .to_string();
    let session_id = target.session_id;
    let turn_id = target.turn_id;
    let thread_id = target.thread_id;
    let project_id = target.project_id;
    let role = target.role;
    let source = target.source;
    let automation_id = target.automation_id;
    let codex_thread_id = snapshot
        .codex_thread_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            target
                .codex_thread_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(&thread_id)
        .to_string();
    let codex_is_resumed = target.codex_is_resumed;

    if let Err(err) = run_db(db, move |d| {
        d.with_write_tx(|tx| {
            let (reported_cost_usd, acp_cost_update) = if provider == "agy" {
                match snapshot.reported_cost_usd {
                    Some(raw_cost) => {
                        let resolved = resolve_agy_acp_cost_and_next_state_on_conn(
                            tx,
                            snapshot.acp_session_id.as_deref(),
                            snapshot.acp_is_resumed,
                            &turn_id,
                            raw_cost,
                        )?;
                        (resolved.reported_cost_usd, resolved.next_flag)
                    }
                    None => (None, None),
                }
            } else {
                (snapshot.reported_cost_usd, None)
            };
            let has_usage = snapshot.has_tokens() || reported_cost_usd.is_some();
            let usage_input = has_usage.then(|| RecordTurnUsageInput {
                session_id: session_id.clone(),
                turn_id,
                thread_id,
                project_id,
                provider: provider.clone(),
                account_id: Some(account_id.clone()),
                model,
                role,
                source,
                automation_id,
                input_tokens: snapshot.input_tokens,
                output_tokens: snapshot.output_tokens,
                cache_read_tokens: snapshot.cache_read_tokens,
                cache_write_tokens: snapshot.cache_write_tokens,
                reasoning_tokens: snapshot.reasoning_tokens,
                reported_cost_usd,
                ts: None,
            });
            let codex_ctx = (provider == "codex" && !codex_thread_id.trim().is_empty()).then_some(
                CodexCumulativeContext {
                    codex_thread_id,
                    is_resumed: codex_is_resumed,
                    is_cumulative: snapshot.is_cumulative,
                },
            );
            let limits: Vec<RecordRateLimitWindowInput> = snapshot
                .rate_limits
                .into_iter()
                .map(|window| RecordRateLimitWindowInput {
                    account_id: account_id.clone(),
                    provider: provider.clone(),
                    window_id: window.window_id,
                    status: window.status,
                    used_percent: window.used_percent,
                    resets_at: window.resets_at,
                    observed_at: None,
                    session_id: Some(session_id.clone()),
                })
                .collect();
            af_desk_db::write_usage::record_turn_usage_and_limits_on_conn(
                tx,
                usage_input,
                codex_ctx,
                &limits,
            )?;
            if let Some((flag_key, next_state)) = acp_cost_update
                && let Ok(payload) = serde_json::to_string(&next_state)
            {
                let now_ms = chrono::Utc::now().timestamp_millis();
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    af_desk_db::rusqlite::params![flag_key, payload, now_ms],
                )?;
            }
            Ok(())
        })
    })
    .await
    {
        eprintln!("Failed to persist turn usage: {err}");
    }
}

async fn persist_session_turn_usage(
    db: &Arc<DeskDb>,
    session: &SessionRecord,
    resolved_account_id: Option<&str>,
    thread_id: &str,
    turn_id: &str,
    parsed_resume_token: Option<&str>,
    snapshot: Option<&CliUsageSnapshot>,
) {
    let Some(snapshot) = snapshot else {
        return;
    };
    let sid = session.id.clone();
    let attr = run_db(db, move |d| d.session_usage_attribution(&sid))
        .await
        .ok()
        .flatten();
    let codex_is_resumed = session
        .resume_token
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let codex_thread_id = parsed_resume_token
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            session
                .resume_token
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(ToString::to_string);
    let target = match attr {
        Some(a) => UsagePersistenceTarget {
            session_id: session.id.clone(),
            turn_id: turn_id.to_string(),
            thread_id: thread_id.to_string(),
            project_id: a.project_id,
            provider: a.provider,
            account_id: Some(resolved_account_id.map_or(a.account_id, str::to_owned)),
            model: Some(a.model),
            role: a.role,
            source: a.source,
            automation_id: a.automation_id,
            codex_thread_id,
            codex_is_resumed,
        },
        None => UsagePersistenceTarget {
            session_id: session.id.clone(),
            turn_id: turn_id.to_string(),
            thread_id: thread_id.to_string(),
            project_id: session.project_id.clone(),
            provider: session.provider.clone(),
            account_id: resolved_account_id.map(str::to_owned).or_else(|| session.account_id.clone()),
            model: session.model.clone(),
            role: session.role.clone(),
            source: "user".to_string(),
            automation_id: None,
            codex_thread_id,
            codex_is_resumed,
        },
    };
    persist_usage_snapshot(db, target, Some(snapshot)).await;
}

/// Spawns a background provider CLI task for a session turn, racing completion against cancellation and timeout.
pub fn spawn_session_turn(mut params: SpawnTurnParams) {
    if !params.is_queued_recovery
        && params
            .db
            .is_session_turn_queued(&params.session.id, &params.turn_id)
            .unwrap_or(false)
    {
        if let Ok(active_guard) = params.state.active_turns.lock()
            && active_guard.contains_key(&params.session.id)
        {
            return;
        }
        if let Ok(Some((thread_id, turn_id, prompt))) =
            params.db.next_queued_session_turn(&params.session.id)
        {
            params.thread_id = thread_id;
            params.turn_id = turn_id;
            params.prompt = prompt;
        }
        params.is_queued_recovery = true;
    }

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
            mut session,
            thread_id,
            turn_id,
            prompt,
            is_queued_recovery,
        } = params;
        let slot_guard = ActiveTurnSlotGuard {
            state: Arc::clone(&state),
            session_id: session.id.clone(),
            turn_id: turn_id.clone(),
        };
        let trace = InvocationTrace::root();

        if is_queued_recovery {
            let session_lock = state.session_lock(&session.id);
            let _session_guard = session_lock.lock().await;
            if cancel_rx.try_recv().is_ok() {
                return;
            }
            let sid = session.id.clone();
            let tid = thread_id.clone();
            let trid = turn_id.clone();
            let started = run_db(&db, move |d| d.start_queued_session_turn(&sid, &tid, &trid))
                .await
                .unwrap_or(false);
            if !started {
                if !finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    drain_next_queued_turn(&db, &state, &realtime, &data_dir, &session.id).await;
                }
                return;
            }
            let sid_refresh = session.id.clone();
            if let Ok(fresh) = run_db(&db, move |d| d.get_session(&sid_refresh)).await {
                session = fresh;
            }
            sync_db_events_and_notify(&db, &realtime).await;
        }

        let turn = SessionTurn {
            session: &session,
            thread_id: &thread_id,
            turn_id: &turn_id,
            prompt: &prompt,
            invocation_id: &trace.invocation_id,
            emit_native_provider_limit: true,
        };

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
                let session_lock = state.session_lock(&session.id);
                let _session_guard = session_lock.lock().await;
                if !finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    fail_turn_and_notify(&db, &realtime, &turn, error.code, &error.message, None, None)
                        .await;
                    drain_next_queued_turn(&db, &state, &realtime, &data_dir, &session.id).await;
                }
                return;
            }
        };

        let is_agy = is_agy_provider(&session.provider);
        let (account_env, account_env_remove, resolved_account_id) = match resolve_session_account_isolation(
            &db,
            &data_dir,
            &session.provider,
            session.account_id.as_deref(),
            Some((&session.id, &turn_id)),
        )
        .await
        {
            Ok(pair) => pair,
            Err(error) => {
                let session_lock = state.session_lock(&session.id);
                let _session_guard = session_lock.lock().await;
                if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
                    return;
                }
                fail_turn_and_notify(&db, &realtime, &turn, error.code, &error.message, None, None)
                    .await;
                drain_next_queued_turn(&db, &state, &realtime, &data_dir, &session.id).await;
                return;
            }
        };

        let role_prompt =
            resolve_role_prompt_for_session(&db, &data_dir, &session, preferred_cwd).await;
        let handoff_context =
            match resolve_handoff_context_for_session(&db, &session, &turn_id).await {
                Ok(context) => context,
                Err(err) => {
                    let session_lock = state.session_lock(&session.id);
                    let _session_guard = session_lock.lock().await;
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
                        None,
                    )
                    .await;
                    drain_next_queued_turn(&db, &state, &realtime, &data_dir, &session.id).await;
                    return;
                }
            };

        let effective_autonomy = load_effective_session_autonomy(&db, &data_dir, &session).await;
        let tool_profile =
            effective_session_tool_profile_with_autonomy(&session, &effective_autonomy);
        let permission_policy = resolve_turn_permission_policy_with_effective(
            &session,
            tool_profile,
            &effective_autonomy,
        );
        let unattended_non_full =
            is_unattended_session(&session) && !effective_autonomy.eq_ignore_ascii_case("full");
        let mut invocation = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: &session.provider,
            prompt: &prompt,
            resume_token: session.resume_token.as_deref(),
            model: session.model.as_deref(),
            effort: session.effort.as_deref(),
            agy_env: if is_agy { Some(&account_env) } else { None },
            role_prompt: role_prompt.as_deref(),
            handoff_context: handoff_context.as_deref(),
            tool_profile,
            permission_policy,
        })
        .with_trace(&trace);
        apply_unattended_cli_guards(&session.provider, &mut invocation, unattended_non_full);
        for (k, v) in account_env {
            invocation.env.entry(k).or_insert(v);
        }
        invocation.env_remove.extend(account_env_remove);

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
            Some(&trace),
        );
        let usage_sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        let file_sink = FileEvidenceSink::default();
        let (acp_cancel_tx, acp_cancel_rx) = oneshot::channel::<()>();
        let mut acp_cancel_tx = Some(acp_cancel_tx);
        let cancel_timeout = cancel_timeout_duration();
        let maybe_outcome = {
            let mut cli_fut = std::pin::pin!(cli.run_with_progress_and_usage_sink_with_cancel(
                &session.provider,
                &invocation,
                heartbeat_interval,
                Some(Arc::clone(&usage_sink)),
                Some(Arc::clone(&file_sink)),
                Some(acp_cancel_rx),
                |signal| {
                    emit_turn_progress(
                        &realtime,
                        &session.id,
                        &turn_id,
                        NORMAL_TURN_PROGRESS_LABEL,
                        Some("running"),
                        signal,
                        Some(&trace),
                    );
                },
            ));
            tokio::select! {
                biased;
                _ = &mut cancel_rx => {
                    if let Some(tx) = acp_cancel_tx.take() {
                        let _ = tx.send(());
                    }
                    let _ = tokio::time::timeout(cancel_timeout, &mut cli_fut).await;
                    None
                }
                result = &mut cli_fut => Some(result),
            }
        };
        let files = std::mem::take(&mut *file_sink.lock().expect("file evidence")).finish(false);
        let Some(outcome) = maybe_outcome else {
            drop(slot_guard);
            let lock = state.session_lock(&session.id);
            let _guard = lock.lock().await;
            persist_interrupted_files(&db, &realtime, &turn, files).await;
            let last_usage = usage_sink.lock().ok().and_then(|g| g.clone());
            persist_session_turn_usage(
                &db,
                &session,
                resolved_account_id.as_deref(),
                &thread_id,
                &turn_id,
                None,
                last_usage.as_ref(),
            )
            .await;
            return;
        };
        let session_lock = state.session_lock(&session.id);
        let _session_guard = session_lock.lock().await;
        if finish_active_turn_handle(&state, &session.id, &turn_id, &mut cancel_rx) {
            persist_interrupted_files(&db, &realtime, &turn, files).await;
            let (resume_tok, usage) = match &outcome {
                Ok(output) => (output.parsed.resume_token.as_deref(), output.usage.clone()),
                Err(error) => (None, error.usage.as_deref().cloned()),
            };
            let fallback = usage.or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
            persist_session_turn_usage(&db, &session, resolved_account_id.as_deref(), &thread_id, &turn_id, resume_tok, fallback.as_ref())
                .await;
            return;
        }
        match outcome {
            Ok(output) => {
                persist_session_turn_usage(
                    &db,
                    &session,
                    resolved_account_id.as_deref(),
                    &thread_id,
                    &turn_id,
                    output.parsed.resume_token.as_deref(),
                    output.usage.as_ref(),
                )
                .await;
                complete_turn_and_notify(
                    &db,
                    &realtime,
                    &turn,
                    output.parsed.text,
                    output.parsed.resume_token,
                    files,
                )
                .await;
            }
            Err(error) => {
                let fallback = error
                    .usage
                    .as_deref()
                    .cloned()
                    .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
                persist_session_turn_usage(
                    &db,
                    &session,
                    resolved_account_id.as_deref(),
                    &thread_id,
                    &turn_id,
                    None,
                    fallback.as_ref(),
                )
                .await;
                fail_turn_and_notify(
                    &db,
                    &realtime,
                    &turn,
                    error.code,
                    &error.message,
                    error.resets_at.as_deref(),
                    files,
                )
                .await;
            }
        }
        drain_next_queued_turn(&db, &state, &realtime, &data_dir, &session.id).await;
    });
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{
        CLAUDE_SESSION_ISOLATION_ARGS, CODEX_SESSION_ISOLATION_ARGS, CliInvocation,
        CliTurnInvocationInput, InvocationTrace, RolePromptContext, ToolProfile,
        TurnPermissionPolicy, build_cli_invocation, build_cli_turn_invocation,
        build_conversation_handoff_context, build_role_system_prompt, classify_cli_turn_error,
        current_utc_date_instruction, resolve_turn_permission_policy,
        resolve_workflow_step_invocation, session_needs_role_prompt,
    };
    use crate::agy_acp::{AGY_ACP_ARGS, AcpTurnPlan};

    fn acp_plan(invocation: &CliInvocation) -> &AcpTurnPlan {
        let plan = invocation.acp_turn.as_ref().expect("agy turn runs over ACP");
        let mut expected_args: Vec<&str> = AGY_ACP_ARGS.to_vec();
        if matches!(
            plan.tool_profile,
            ToolProfile::NoTools | ToolProfile::ReadOnlyExplorer
        ) {
            expected_args.push("--sandbox");
        }
        assert_eq!(invocation.args, expected_args);
        assert!(
            !invocation
                .args
                .iter()
                .any(|arg| arg == "-p" || arg == "--print")
        );
        plan
    }

    fn invocation_prompts(invocation: &CliInvocation) -> Vec<String> {
        match invocation.acp_turn.as_ref() {
            Some(plan) => vec![plan.prompt.clone()],
            None => invocation.args.clone(),
        }
    }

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

        let handoff = build_conversation_handoff_context(&items, &[], "13").unwrap();
        let expected: Vec<_> = (1..13)
            .map(|turn| format!("User: question-{turn:02}\nAssistant: answer-{turn:02}"))
            .collect();
        assert_eq!(handoff, format!("[Previous Conversation Handoff]\n{}", expected.join("\n")));
        assert_eq!(build_conversation_handoff_context(&items[28..30], &[], "13"), None);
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
        let handoff = build_conversation_handoff_context(&items, &[], "current").unwrap();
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
                tool_profile: ToolProfile::WriteWorker,
                permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
            };
            let fresh = build_cli_turn_invocation(&input);
            let prompts = invocation_prompts(&fresh);
            let prompt = prompts.iter().find(|arg| arg.contains(handoff)).unwrap();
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
                assert!(invocation_prompts(&resumed).iter().all(|arg| !arg.contains(handoff)));
                if provider == "agy" {
                    let fallback = resumed
                        .acp_turn
                        .as_ref()
                        .and_then(|plan| plan.fallback_prompt.as_deref());
                    if token.is_empty() {
                        assert_eq!(fallback, None);
                    } else {
                        let fallback = fallback.expect("agy resume keeps a handoff fallback prompt");
                        assert!(fallback.starts_with("[Role & Workspace Context]\nrole instructions\n\n"));
                        assert!(fallback.contains(handoff));
                        assert!(fallback.ends_with("\n\n[User Message]\ncurrent"));
                    }
                }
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
    fn agy_invocation_carries_model_and_effort_in_the_acp_plan() {
        let embedded = build_cli_invocation(
            "agy",
            "solve",
            None,
            Some("gemini-4-neon-high"),
            Some("medium"),
            None,
        );
        let plan = acp_plan(&embedded);
        assert_eq!(plan.prompt, "solve");
        assert_eq!(plan.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(plan.effort.as_deref(), Some("medium"));
        assert_eq!(plan.resume_session_id, None);
        assert_eq!(plan.fallback_prompt, None);

        let alias = build_cli_invocation(
            "antigravity",
            "solve",
            None,
            Some("gemini-5-pro-xhigh"),
            Some("low"),
            None,
        );
        assert_eq!(acp_plan(&alias).model.as_deref(), Some("gemini-5-pro-xhigh"));

        let default_with_effort = build_cli_invocation(
            "agy",
            "solve",
            None,
            Some("default"),
            Some("high"),
            None,
        );
        let default_plan = acp_plan(&default_with_effort);
        assert_eq!(default_plan.model, None);
        assert_eq!(default_plan.effort.as_deref(), Some("high"));
        assert_eq!(
            default_with_effort
                .env
                .get("AGY_CLI_DISABLE_AUTO_UPDATE")
                .map(String::as_str),
            Some("true")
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
                &["-p", "hello", "--output-format", "stream-json", "--verbose"],
                CLAUDE_SESSION_ISOLATION_ARGS,
                &["--effort", "high"],
            )
        );

        let agy_default =
            build_cli_invocation("agy", "hello", None, Some("default"), None, None);
        assert_eq!(acp_plan(&agy_default).model, None);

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
        let expected_date_suffix = current_utc_date_instruction();
        for prompt in [&pm, &orch] {
            assert!(!prompt.contains("`af`"));
            assert!(prompt.contains("Never invoke external browsers (such as ego-browser)"));
            assert!(prompt.contains("external orchestrators (such as Orca, OpenBot, CodeDen, or Ego)"));
            assert!(prompt.contains("AgentFlow's built-in QA browser panel"));
            assert!(prompt.contains("markdown image/HTML references"));
            assert!(prompt.contains("right-side preview panel"));
            assert!(prompt.contains(
                r#"Always refer to the platform and its workflows as "AgentFlow" in user-facing responses—never use internal abbreviations like "af"."#
            ));
            assert!(prompt.ends_with(&expected_date_suffix));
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
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::Supervised,
        });
        assert_eq!(
            claude_fresh.args,
            with_slice(
                &["-p", "너 pm역할하는거지?", "--output-format", "stream-json", "--verbose"],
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
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::Supervised,
        });
        assert_eq!(
            claude_resume.args,
            with_slice(
                &["-p", "후속 질문", "--output-format", "stream-json", "--verbose"],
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
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::Supervised,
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
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::Supervised,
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
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let agy_fresh_plan = acp_plan(&agy_fresh);
        assert_eq!(agy_fresh_plan.prompt, expected_prefixed);
        assert_eq!(agy_fresh_plan.effort.as_deref(), Some("medium"));
        assert_eq!(agy_fresh_plan.resume_session_id, None);

        let agy_resume = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "antigravity",
            prompt: "후속 질문",
            resume_token: Some("conv-9"),
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&rp),
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let agy_resume_plan = acp_plan(&agy_resume);
        assert_eq!(agy_resume_plan.prompt, "후속 질문");
        assert_eq!(agy_resume_plan.resume_session_id.as_deref(), Some("conv-9"));
        assert_eq!(
            agy_resume_plan.fallback_prompt.as_deref(),
            Some(expected_prefixed.replace("너 pm역할하는거지?", "후속 질문").as_str())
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
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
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
                "stream-json",
                "--verbose",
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
        assert_eq!(acp_plan(&agy).prompt, "inspect repo");
        assert_eq!(acp_plan(&agy).tool_profile, ToolProfile::WriteWorker);
        for key in crate::agy_acp::AGY_ACP_STRIP_ENV_KEYS {
            assert!(agy.env_remove.iter().any(|removed| removed == key));
        }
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
        let survey_plan = acp_plan(&survey_inv);
        assert_eq!(survey_plan.prompt, "run survey");
        assert_eq!(survey_plan.model.as_deref(), Some("gemini-4-neon-high"));
        assert_eq!(survey_plan.effort.as_deref(), Some("medium"));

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
                &["-p", "run review", "--output-format", "stream-json", "--verbose"],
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
        let fallback_plan = acp_plan(&fallback_inv);
        assert_eq!(fallback_plan.prompt, "run plan");
        assert_eq!(fallback_plan.model, None);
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
            .run_with_progress_and_usage_sink(
                "codex",
                &invocation,
                std::time::Duration::from_millis(30),
                None,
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
            _ = cli.run_with_progress_and_usage_sink(
                "codex",
                &invocation,
                std::time::Duration::from_millis(25),
                None,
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

    const ACP_MOCK_TEMPLATE: &str = r#"#!/bin/sh
LOG='__LOG__'
printf 'ARGS %s\n' "$*" >> "$LOG"
printf 'ENV AGY_HOME=%s AUTO_UPDATE=%s\n' "$AGY_HOME" "$AGY_CLI_DISABLE_AUTO_UPDATE" >> "$LOG"
if [ "$1" != "acp" ]; then
  echo "unexpected agy invocation: $*" >&2
  exit 64
fi
while IFS= read -r line; do
  printf 'RPC %s\n' "$line" >> "$LOG"
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"protocolVersion":1,"agentCapabilities":{"loadSession":false,"sessionCapabilities":{"resume":{},"close":{}}}}}\n' "$id" ;;
    *'"method":"session/resume"'*)
      printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32002,"message":"session not found"}}\n' "$id" ;;
    *'"method":"session/new"'*)
      printf '__NEW__\n' "$id" ;;
    *'"method":"session/set_mode"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{"modeId":"plan"}}\n' "$id" ;;
    *'"method":"session/set_config_option"'*)
      case "$line" in
        *'"configId":"mode"'*) printf '{"jsonrpc":"2.0","id":%s,"result":{"configOptions":[{"id":"mode","currentValue":"plan"}]}}\n' "$id" ;;
        *) printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id" ;;
      esac ;;
    *'"method":"session/prompt"'*)
      printf '{"jsonrpc":"2.0","id":77,"method":"session/request_permission","params":{"sessionId":"acp-new-1","toolCall":{"toolCallId":"interaction_ask","kind":"other"},"options":[{"optionId":"yes","kind":"allow_once"}]}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-new-1","update":{"sessionUpdate":"tool_call","toolCallId":"c1","title":"Search code","kind":"search","rawInput":{"query":"needle"}}}}\n'
      printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"acp-new-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"ACP 응답"}}}}\n'
      /bin/sleep 0.12
      printf '{"jsonrpc":"2.0","id":%s,"result":{"stopReason":"end_turn","usage":{"inputTokens":21,"outputTokens":9,"thoughtTokens":4,"cachedReadTokens":3,"cachedWriteTokens":2}}}\n' "$id" ;;
    *'"method":"session/close"'*)
      printf '{"jsonrpc":"2.0","id":%s,"result":{}}\n' "$id"
      exit 0 ;;
    *'"method":'*)
      if [ -n "$id" ]; then printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32601,"message":"not found"}}\n' "$id"; fi ;;
  esac
done
"#;

    const ACP_NEW_SESSION_OK: &str = r#"{"jsonrpc":"2.0","id":%s,"result":{"sessionId":"acp-new-1","configOptions":[{"id":"model","options":[{"value":"gemini-4-neon"}]},{"id":"thought_level","options":[{"value":"low"},{"value":"high"}]}]}}"#;

    fn write_acp_mock(dir: &std::path::Path, new_session_reply: &str) -> (std::path::PathBuf, std::path::PathBuf) {
        use std::os::unix::fs::PermissionsExt;
        let log = dir.join("acp.log");
        let script = dir.join("agy");
        std::fs::write(
            &script,
            ACP_MOCK_TEMPLATE
                .replace("__LOG__", &log.display().to_string())
                .replace("__NEW__", new_session_reply),
        )
        .expect("write acp mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod acp mock");
        (script, log)
    }

    #[tokio::test]
    async fn provider_cli_runs_agy_over_acp_stdio_with_resume_fallback_permissions_and_usage() {
        use std::sync::{Arc, Mutex};

        let dir = std::env::temp_dir().join(format!("af-acp-cli-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let (script, log) = write_acp_mock(&dir, ACP_NEW_SESSION_OK);
        let cli = super::ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
        };
        let mut agy_env = std::collections::BTreeMap::new();
        agy_env.insert("AGY_HOME".to_string(), "/tmp/agy-acp-home".to_string());
        let invocation = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "후속 질문",
            resume_token: Some("acp-old-1"),
            model: Some("gemini-4-neon-high"),
            effort: None,
            agy_env: Some(&agy_env),
            role_prompt: None,
            handoff_context: Some("[Previous Conversation Handoff]\nUser: 처음 질문"),
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let signals = Arc::new(Mutex::new(Vec::new()));
        let signal_sink = Arc::clone(&signals);
        let usage_sink: super::UsageSnapshotSink = Arc::new(Mutex::new(None));
        let output = cli
            .run_with_progress_and_usage_sink(
                "agy",
                &invocation,
                std::time::Duration::from_millis(20),
                Some(Arc::clone(&usage_sink)),
                move |signal| signal_sink.lock().expect("signals").push(signal),
            )
            .await
            .unwrap_or_else(|err| panic!("acp turn failed: {} {}", err.code, err.message));

        assert_eq!(output.parsed.text, "ACP 응답");
        assert_eq!(output.parsed.resume_token.as_deref(), Some("acp-new-1"));
        assert!(!output.machine_fallback);
        assert_eq!(output.parsed.tool_events[0]["name"], "Search code");
        assert_eq!(output.parsed.tool_events[0]["detail"], "needle");
        let usage = output.usage.expect("usage");
        assert_eq!((usage.input_tokens, usage.output_tokens), (21, 9));
        assert_eq!(usage.reasoning_tokens, 4);
        assert_eq!((usage.cache_read_tokens, usage.cache_write_tokens), (3, 2));
        assert_eq!(usage_sink.lock().expect("sink").as_ref(), Some(&usage));
        let recorded = signals.lock().expect("signals").clone();
        assert!(recorded.iter().any(|signal| signal.heartbeat));
        assert!(recorded.iter().any(|signal| signal.has_output && !signal.heartbeat));

        let transcript = std::fs::read_to_string(&log).expect("acp log");
        assert!(transcript.contains("ARGS acp --stdio --process-per-session\n"));
        assert!(!transcript.contains("ARGS -p") && !transcript.contains("--print"));
        assert!(transcript.contains("ENV AGY_HOME=/tmp/agy-acp-home AUTO_UPDATE=true"));
        let methods: Vec<&str> = transcript
            .lines()
            .filter_map(|line| line.strip_prefix("RPC "))
            .filter_map(|line| {
                line.split("\"method\":\"").nth(1)?.split('"').next()
            })
            .collect();
        assert_eq!(
            methods,
            vec![
                "initialize",
                "session/resume",
                "session/new",
                "session/set_config_option",
                "session/set_config_option",
                "session/prompt",
                "session/close",
            ]
        );
        assert!(transcript.contains(r#""configId":"model","sessionId":"acp-new-1","value":"gemini-4-neon""#)
            || transcript.contains(r#""sessionId":"acp-new-1","configId":"model","value":"gemini-4-neon""#));
        assert!(transcript.contains(r#""value":"high""#));
        let prompt_line = transcript
            .lines()
            .find(|line| line.contains("\"method\":\"session/prompt\""))
            .expect("prompt rpc");
        assert!(prompt_line.contains("[Previous Conversation Handoff]"));
        assert!(prompt_line.contains("후속 질문"));
        assert!(transcript.contains(r#"RPC {"id":77,"jsonrpc":"2.0","result":{"outcome":{"outcome":"cancelled"}}}"#)
            || transcript.contains(r#""id":77"#) && transcript.contains(r#""outcome":"cancelled""#));
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[tokio::test]
    async fn provider_cli_reports_agy_acp_auth_errors_with_login_hint() {
        let dir = std::env::temp_dir().join(format!("af-acp-auth-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let (script, log) = write_acp_mock(
            &dir,
            r#"{"jsonrpc":"2.0","id":%s,"error":{"code":-32000,"message":"Authentication required"}}"#,
        );
        let cli = super::ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
        };
        let invocation = build_cli_invocation("agy", "hello", None, None, None, None);
        let err = match cli
            .run_with_progress_and_usage_sink(
                "agy",
                &invocation,
                std::time::Duration::from_millis(50),
                None,
                |_| {},
            )
            .await
        {
            Ok(_) => panic!("auth failure must not succeed"),
            Err(err) => err,
        };
        assert_eq!(err.code, "auth_required");
        assert!(err.message.contains("agy acp --login"));
        let transcript = std::fs::read_to_string(&log).expect("acp log");
        assert!(!transcript.contains("\"method\":\"authenticate\""));
        assert!(!transcript.contains("\"method\":\"session/prompt\""));
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[tokio::test]
    async fn provider_cli_fails_closed_for_agy_without_an_acp_plan() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-acp-closed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let marker = dir.join("spawned");
        let script = dir.join("agy");
        std::fs::write(&script, format!("#!/bin/sh\ntouch '{}'\n", marker.display()))
            .expect("write mock");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mock");
        let cli = super::ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
        };
        let headless = CliInvocation {
            args: vec!["-p".to_string(), "hello".to_string()],
            env: std::collections::BTreeMap::new(),
            env_remove: Vec::new(),
            acp_turn: None,
        };
        for provider in ["agy", "antigravity"] {
            let err = match cli
                .run_with_progress_and_usage_sink(
                    provider,
                    &headless,
                    std::time::Duration::from_millis(50),
                    None,
                    |_| {},
                )
                .await
            {
                Ok(_) => panic!("headless agy must be refused"),
                Err(err) => err,
            };
            assert_eq!(err.code, "agy_acp_required");
        }
        assert!(!marker.exists());
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn emit_turn_progress_broadcasts_exact_camel_case_schema() {
        let realtime = crate::routes_batch4::Batch4State::default();
        let mut rx = realtime.subscribe_ephemeral();
        let trace = InvocationTrace {
            invocation_id: "inv-child".to_string(),
            parent_invocation_id: Some("inv-parent".to_string()),
        };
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
            Some(&trace),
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
                "invocationId": "inv-child",
                "parentInvocationId": "inv-parent",
            })
        );
    }

    #[test]
    fn safe_child_pgid_rejects_pid_zero_pid_one_self_and_overflow() {
        assert!(!super::is_safe_child_pgid(0));
        assert!(!super::is_safe_child_pgid(1));
        assert!(!super::is_safe_child_pgid(std::process::id()));
        assert!(!super::is_safe_child_pgid(u32::MAX));
        let safe_candidate = if std::process::id() == 42_424 {
            42_425
        } else {
            42_424
        };
        assert!(super::is_safe_child_pgid(safe_candidate));
    }

    #[test]
    fn finalize_capped_stream_bytes_preserves_utf8_boundaries_and_bounds_length() {
        let uncut = super::finalize_capped_stream_bytes("안녕하세요".as_bytes(), 64, false, "stdout");
        assert_eq!(uncut, "안녕하세요");

        let repeated = "가".repeat(64);
        let cap = 64;
        let capped = super::finalize_capped_stream_bytes(repeated.as_bytes(), cap, true, "stdout");
        assert!(capped.len() <= cap, "capped len {} exceeded {cap}", capped.len());
        assert!(capped.ends_with("\n[stdout truncated at 64 bytes]"));
        assert!(!capped.contains('\u{FFFD}'));
    }

    #[test]
    fn tool_profile_variants_and_session_role_mapping_emit_verified_flags() {
        assert_eq!(
            super::tool_profile_for_session_role("orchestrator"),
            ToolProfile::ReadOnlyExplorer
        );
        assert_eq!(
            super::tool_profile_for_session_role("explorer"),
            ToolProfile::ReadOnlyExplorer
        );
        assert_eq!(
            super::tool_profile_for_session_role("pm"),
            ToolProfile::WriteWorker
        );
        assert_eq!(
            super::tool_profile_for_session_role("worker"),
            ToolProfile::WriteWorker
        );

        let claude_no = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::NoTools,
            permission_policy: TurnPermissionPolicy::UnattendedReject,
        });
        assert!(claude_no.args.windows(2).any(|w| w == ["--tools", ""]));

        let claude_ro = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
        });
        assert!(
            claude_ro
                .args
                .windows(2)
                .any(|w| w == ["--tools", "Read,Grep,Glob"])
        );

        let claude_write = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        assert!(!claude_write.args.iter().any(|arg| arg == "--tools"));

        let codex_ro_fresh = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
        });
        assert!(
            codex_ro_fresh
                .args
                .windows(2)
                .any(|w| w == ["--sandbox", "read-only"])
        );

        let codex_ro_resume = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "hi",
            resume_token: Some("thread-1"),
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
        });
        assert!(!codex_ro_resume.args.iter().any(|arg| arg == "--sandbox"));
        assert!(
            codex_ro_resume
                .args
                .windows(2)
                .any(|w| w == ["-c", "sandbox_mode=\"read-only\""])
        );

        let agy_ro = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
        });
        assert_eq!(acp_plan(&agy_ro).tool_profile, ToolProfile::ReadOnlyExplorer);
        assert!(agy_ro.args.iter().any(|arg| arg == "--sandbox"));
    }

    #[tokio::test]
    async fn agy_acp_cumulative_cost_tracks_deltas_and_skips_unknown_resume_baseline() {
        let dir = std::env::temp_dir().join(format!("af-acp-cost-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"),
        );
        let (sess, _) = db
            .create_session(&json!({
                "provider": "agy",
                "model": "gemini-4-neon",
                "role": "pm",
                "cwd": dir.display().to_string()
            }))
            .expect("create session");
        let sid = sess.id;

        let target_for = |turn_id: &str| super::UsagePersistenceTarget {
            session_id: sid.clone(),
            turn_id: turn_id.to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "agy".to_string(),
            account_id: Some("default:agy".to_string()),
            model: Some("gemini-4-neon".to_string()),
            role: "pm".to_string(),
            source: "user".to_string(),
            automation_id: None,
            codex_thread_id: None,
            codex_is_resumed: false,
        };

        super::persist_usage_snapshot(
            &db,
            target_for("turn-1"),
            Some(&super::CliUsageSnapshot {
                input_tokens: 10,
                output_tokens: 5,
                reported_cost_usd: Some(0.10),
                acp_session_id: Some("acp-s1".to_string()),
                acp_is_resumed: false,
                ..Default::default()
            }),
        )
        .await;

        super::persist_usage_snapshot(
            &db,
            target_for("turn-2"),
            Some(&super::CliUsageSnapshot {
                input_tokens: 20,
                output_tokens: 10,
                reported_cost_usd: Some(0.25),
                acp_session_id: Some("acp-s1".to_string()),
                acp_is_resumed: true,
                ..Default::default()
            }),
        )
        .await;

        super::persist_usage_snapshot(
            &db,
            target_for("turn-2"),
            Some(&super::CliUsageSnapshot {
                input_tokens: 20,
                output_tokens: 10,
                reported_cost_usd: Some(0.30),
                acp_session_id: Some("acp-s1".to_string()),
                acp_is_resumed: true,
                ..Default::default()
            }),
        )
        .await;

        super::persist_usage_snapshot(
            &db,
            target_for("turn-3"),
            Some(&super::CliUsageSnapshot {
                reported_cost_usd: Some(0.90),
                acp_session_id: Some("acp-unknown-baseline".to_string()),
                acp_is_resumed: true,
                ..Default::default()
            }),
        )
        .await;

        super::persist_usage_snapshot(
            &db,
            target_for("turn-3"),
            Some(&super::CliUsageSnapshot {
                input_tokens: 15,
                output_tokens: 5,
                reported_cost_usd: Some(0.95),
                acp_session_id: Some("acp-unknown-baseline".to_string()),
                acp_is_resumed: true,
                ..Default::default()
            }),
        )
        .await;

        super::persist_usage_snapshot(
            &db,
            target_for("turn-4"),
            Some(&super::CliUsageSnapshot {
                input_tokens: 25,
                output_tokens: 8,
                reported_cost_usd: Some(1.05),
                acp_session_id: Some("acp-unknown-baseline".to_string()),
                acp_is_resumed: true,
                ..Default::default()
            }),
        )
        .await;

        let rows: Vec<(String, i64, Option<f64>)> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT turn_id, input_tokens, reported_cost_usd FROM usage_ledger WHERE session_id = ?1 ORDER BY rowid ASC",
                )?;
                let mut out = Vec::new();
                let mut iter = stmt.query([sid.as_str()])?;
                while let Some(row) = iter.next()? {
                    out.push((row.get(0)?, row.get(1)?, row.get(2)?));
                }
                Ok(out)
            })
            .expect("query ledger");
        assert_eq!(rows.len(), 4, "expected turn-1, turn-2 (deduped), turn-3 (no cost), turn-4 (delta from turn-3): {rows:?}");
        assert_eq!(rows[0].0, "turn-1");
        assert!((rows[0].2.unwrap_or_default() - 0.10).abs() < 1e-9);
        assert_eq!(rows[1].0, "turn-2");
        assert!((rows[1].2.unwrap_or_default() - 0.20).abs() < 1e-9);
        assert_eq!(rows[2].0, "turn-3");
        assert_eq!(rows[2].1, 15);
        assert_eq!(rows[2].2, None);
        assert_eq!(rows[3].0, "turn-4");
        assert!((rows[3].2.unwrap_or_default() - 0.10).abs() < 1e-9);
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn agy_acp_cumulative_cost_stays_monotonic_across_late_cancelled_turn() {
        let dir = std::env::temp_dir().join(format!("af-acp-mono-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"),
        );
        let (sess, _) = db
            .create_session(&json!({
                "provider": "agy",
                "model": "gemini-4-neon",
                "role": "pm",
                "cwd": dir.display().to_string()
            }))
            .expect("create session");
        let sid = sess.id;

        let target_for = |turn_id: &str| super::UsagePersistenceTarget {
            session_id: sid.clone(),
            turn_id: turn_id.to_string(),
            thread_id: "th-mono".to_string(),
            project_id: None,
            provider: "agy".to_string(),
            account_id: Some("default:agy".to_string()),
            model: Some("gemini-4-neon".to_string()),
            role: "pm".to_string(),
            source: "user".to_string(),
            automation_id: None,
            codex_thread_id: None,
            codex_is_resumed: false,
        };

        for (turn_id, is_resumed, cost) in [
            ("turn-1", false, 0.10),
            ("turn-2", true, 0.30),
            ("turn-late-cancelled", true, 0.20),
            ("turn-3", true, 0.40),
        ] {
            super::persist_usage_snapshot(
                &db,
                target_for(turn_id),
                Some(&super::CliUsageSnapshot {
                    input_tokens: 10,
                    output_tokens: 5,
                    reported_cost_usd: Some(cost),
                    acp_session_id: Some("acp-mono-1".to_string()),
                    acp_is_resumed: is_resumed,
                    ..Default::default()
                }),
            )
            .await;
        }

        let rows: Vec<(String, Option<f64>)> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT turn_id, reported_cost_usd FROM usage_ledger WHERE session_id = ?1 ORDER BY rowid ASC",
                )?;
                let mut out = Vec::new();
                let mut iter = stmt.query([sid.as_str()])?;
                while let Some(row) = iter.next()? {
                    out.push((row.get(0)?, row.get(1)?));
                }
                Ok(out)
            })
            .expect("query ledger");
        assert_eq!(rows.len(), 4, "rows: {rows:?}");
        assert!((rows[0].1.unwrap_or_default() - 0.10).abs() < 1e-9);
        assert!((rows[1].1.unwrap_or_default() - 0.20).abs() < 1e-9);
        assert_eq!(rows[2].1, None);
        assert!((rows[3].1.unwrap_or_default() - 0.10).abs() < 1e-9);
        let total: f64 = rows.iter().filter_map(|(_, cost)| *cost).sum();
        assert!((total - 0.40).abs() < 1e-9, "expected sum 0.40, got {total}");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn agy_acp_stale_turn_resave_preserves_ledger_cost_and_totals_cleanly() {
        let dir = std::env::temp_dir().join(format!("af-acp-resave-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"),
        );
        let (sess, _) = db
            .create_session(&json!({
                "provider": "agy",
                "model": "gemini-4-neon",
                "role": "pm",
                "cwd": dir.display().to_string()
            }))
            .expect("create session");
        let sid = sess.id;

        let target_for = |turn_id: &str| super::UsagePersistenceTarget {
            session_id: sid.clone(),
            turn_id: turn_id.to_string(),
            thread_id: "th-resave".to_string(),
            project_id: None,
            provider: "agy".to_string(),
            account_id: Some("default:agy".to_string()),
            model: Some("gemini-4-neon".to_string()),
            role: "pm".to_string(),
            source: "user".to_string(),
            automation_id: None,
            codex_thread_id: None,
            codex_is_resumed: false,
        };

        for (turn_id, is_resumed, cost) in [
            ("T1", false, 0.10),
            ("T2", true, 0.20),
            ("T3", true, 0.30),
            ("T2", true, 0.20),
            ("T4", true, 0.40),
        ] {
            super::persist_usage_snapshot(
                &db,
                target_for(turn_id),
                Some(&super::CliUsageSnapshot {
                    input_tokens: 10,
                    output_tokens: 5,
                    reported_cost_usd: Some(cost),
                    acp_session_id: Some("acp-resave-1".to_string()),
                    acp_is_resumed: is_resumed,
                    ..Default::default()
                }),
            )
            .await;
        }

        let rows: Vec<(String, Option<f64>)> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT turn_id, reported_cost_usd FROM usage_ledger WHERE session_id = ?1 ORDER BY rowid ASC",
                )?;
                let mut out = Vec::new();
                let mut iter = stmt.query([sid.as_str()])?;
                while let Some(row) = iter.next()? {
                    out.push((row.get(0)?, row.get(1)?));
                }
                Ok(out)
            })
            .expect("query ledger");
        assert_eq!(rows.len(), 4, "rows: {rows:?}");
        for (turn_id, cost) in &rows {
            assert!(
                (cost.unwrap_or_default() - 0.10).abs() < 1e-9,
                "turn {turn_id} expected 0.10, got {cost:?}"
            );
        }
        let total: f64 = rows.iter().filter_map(|(_, cost)| *cost).sum();
        assert!((total - 0.40).abs() < 1e-9, "expected sum 0.40, got {total}");
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn resolve_role_prompt_preserves_pm_instructions_for_agy_resume_fallback() {
        let dir = std::env::temp_dir().join(format!("af-acp-role-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"),
        );
        let (proj, _) = db
            .create_project(&json!({ "name": "Fallback PM", "path": dir.display().to_string() }))
            .expect("project");
        let pid = proj.id;
        let (sess, _) = db
            .create_session(&json!({
                "projectId": pid,
                "provider": "agy",
                "role": "pm",
                "cwd": dir.display().to_string()
            }))
            .expect("session");
        let sid = sess.id;
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET resume_token = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![&sid, "old-acp-1"],
            )?;
            Ok(())
        })
        .expect("set resume token");
        let record = db.get_session(&sid).expect("get session");
        let role_prompt = super::resolve_role_prompt_for_session(&db, &dir, &record, &record.cwd)
            .await
            .expect("agy resume must still compute role_prompt for fallback_prompt");
        assert!(role_prompt.contains("AgentFlow Project Manager (PM)"));
        assert!(role_prompt.contains("Fallback PM"));

        let inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "계속",
            resume_token: record.resume_token.as_deref(),
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&role_prompt),
            handoff_context: Some("[Previous Conversation Handoff]\nUser: 이전"),
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        let plan = acp_plan(&inv);
        assert_eq!(plan.prompt, "계속");
        let fallback = plan.fallback_prompt.as_deref().expect("fallback prompt");
        assert!(fallback.contains("AgentFlow Project Manager (PM)"));
        assert!(fallback.contains("[Previous Conversation Handoff]"));
        assert!(fallback.ends_with("\n\n[User Message]\n계속"));
        std::fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn role_system_prompt_utc_date_is_day_granular_and_prefix_cache_stable() {
        let day1 = chrono::NaiveDate::from_ymd_opt(2026, 11, 29).expect("valid date");
        let day2 = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).expect("valid date");
        let ctx = RolePromptContext {
            role: "orchestrator",
            project_name: None,
            cwd: "/work/home",
            projects: &[],
        };
        let p1a = super::build_role_system_prompt_for_date(&ctx, day1).expect("day1 a");
        let p1b = super::build_role_system_prompt_for_date(&ctx, day1).expect("day1 b");
        let p2 = super::build_role_system_prompt_for_date(&ctx, day2).expect("day2");
        assert_eq!(p1a, p1b);
        assert!(p1a.ends_with("Current UTC date: 2026-11-29."));
        assert!(p2.ends_with("Current UTC date: 2026-11-30."));
        let static_prefix_1 = p1a.strip_suffix("Current UTC date: 2026-11-29.").expect("prefix 1");
        let static_prefix_2 = p2.strip_suffix("Current UTC date: 2026-11-30.").expect("prefix 2");
        assert_eq!(static_prefix_1, static_prefix_2);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn provider_cli_reaps_pipe_holding_and_sigterm_trapping_grandchildren() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-pgid-reap-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let grandchild_pid_file = dir.join("grandchild.pid");
        let leader_exit_script = dir.join("pipe-holder.sh");
        std::fs::write(
            &leader_exit_script,
            format!(
                "#!/bin/sh\n\
set -eu\n\
/bin/sleep 30 &\n\
printf '%s\\n' \"$!\" > \"{}\"\n\
printf '%s\\n' '{{\"result\":\"leader done\",\"session_id\":\"pgid-sess-1\"}}'\n\
exit 0\n",
                grandchild_pid_file.display()
            ),
        )
        .expect("write pipe-holder script");
        std::fs::set_permissions(&leader_exit_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");

        let cli = super::ProviderCli {
            binary: leader_exit_script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
        };
        let invocation = build_cli_invocation("claude", "check", None, None, None, None);
        let output = tokio::time::timeout(
            std::time::Duration::from_secs(5),
            cli.run_with_progress_and_usage_sink(
                "claude",
                &invocation,
                std::time::Duration::from_millis(50),
                None,
                |_| {},
            ),
        )
        .await
        .expect("pipe-holding grandchild must not hang leader completion")
        .expect("leader output");
        assert_eq!(output.parsed.text, "leader done");
        let grandchild_pid: u32 = std::fs::read_to_string(&grandchild_pid_file)
            .expect("grandchild pid")
            .trim()
            .parse()
            .expect("parse pid");
        assert!(
            !crate::lock::is_pid_alive(grandchild_pid),
            "pipe-holding grandchild pid {grandchild_pid} must be reaped"
        );

        let trapped_pid_file = dir.join("trapped.pid");
        let trap_script = dir.join("trap-term.sh");
        std::fs::write(
            &trap_script,
            format!(
                "#!/bin/sh\n\
/bin/sh -c 'trap \"\" TERM; while true; do /bin/sleep 1; done' &\n\
printf '%s\\n' \"$!\" > \"{}\"\n\
/bin/sleep 30\n",
                trapped_pid_file.display()
            ),
        )
        .expect("write trap script");
        std::fs::set_permissions(&trap_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod trap script");

        let mut cmd = tokio::process::Command::new(&trap_script);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .process_group(0);
        let child = cmd.spawn().expect("spawn trap leader");
        let pgid = child.id().expect("pgid");
        let mut guard = super::ProcessGroupGuard::new(Some(pgid), std::time::Duration::from_millis(120));

        let wait_deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(3);
        let trapped_pid: u32 = loop {
            if let Ok(raw) = std::fs::read_to_string(&trapped_pid_file)
                && let Ok(pid) = raw.trim().parse::<u32>()
            {
                break pid;
            }
            assert!(tokio::time::Instant::now() < wait_deadline, "trapped pid file timeout");
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        };
        assert!(crate::lock::is_pid_alive(trapped_pid));
        drop(child);
        super::reap_process_group_async(pgid, std::time::Duration::from_millis(120)).await;
        guard.disarm();
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
        assert!(
            !crate::lock::is_pid_alive(trapped_pid),
            "SIGTERM-trapping grandchild pid {trapped_pid} must be reaped via SIGKILL"
        );
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn codex_quota_keeps_an_explicit_restriction_without_an_ordinary_meter() {
        for reply in [
            serde_json::json!({"ordinaryUsageAllowed": false}),
            serde_json::json!({"rateLimits": {"limitId":"codex", "rateLimitReachedType":"secondary"}}),
            serde_json::json!({"ordinaryUsageAllowed":false, "rateLimits":{"limitId":"code_review","primary":{"usedPercent":99}}}),
        ] {
            let windows = super::codex_account_quota_response(&reply).unwrap();
            assert_eq!(windows.len(), 1);
            assert_eq!(windows[0].window_id, "account");
            assert_eq!(windows[0].status, "restricted");
            assert_eq!(windows[0].used_percent, None);
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn collect_child_output_caps_over_1mib_stdout_and_64kib_stderr_without_deadlock() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-cap-pipes-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let script = dir.join("flood.sh");
        std::fs::write(
            &script,
            "#!/bin/sh\n\
set -eu\n\
python3 -c 'import json; print(json.dumps({\"type\":\"assistant\",\"message\":\"SECRET\" * 240000}))'\n\
echo '{\"type\":\"assistant\",\"message\":{\"content\":[{\"type\":\"tool_use\",\"id\":\"w\",\"name\":\"Edit\",\"input\":{\"file_path\":\"late.rs\"}}]}}'\n\
echo '{\"type\":\"user\",\"message\":{\"content\":[{\"type\":\"tool_result\",\"tool_use_id\":\"w\"}]}}'\n\
echo '{\"type\":\"rate_limit_event\",\"rate_limit_info\":{\"rateLimitType\":\"five_hour\",\"usedPercent\":37}}'\n\
echo '{\"type\":\"result\",\"result\":\"actual final\",\"session_id\":\"late\",\"total_cost_usd\":0.25}'\n\
python3 -c 'import sys; sys.stderr.buffer.write(b\"E\" * 98304)'\n",
        )
        .expect("write flood script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod flood script");

        let mut cmd = tokio::process::Command::new(&script);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true)
            .process_group(0);
        let child = cmd.spawn().expect("spawn flood");
        let pgid = child.id();
        let file_sink = super::FileEvidenceSink::default();
        let mut tracker = super::StreamingUsageTracker::new("claude", None);
        tracker.file_sink = Some(file_sink.clone());
        let super::CollectedChildOutput { status, stdout, stdout_truncated: truncated, stderr, usage, claude_terminal: terminal } = tokio::time::timeout(
            std::time::Duration::from_secs(10),
            super::collect_child_output_with_limits(
                child,
                super::ChildCollectConfig {
                    child_pgid: pgid,
                    reap_grace: std::time::Duration::from_millis(150),
                    stdout_cap: super::MAX_CLI_STDOUT_BYTES,
                    stderr_cap: super::MAX_CLI_STDERR_BYTES,
                    heartbeat_interval: std::time::Duration::from_millis(50),
                    startup_timeout: None,
                },
                tracker,
                |_| {},
            ),
        )
        .await
        .expect("pipe flood must not deadlock")
        .expect("collect output");

        assert!(status.success());
        assert!(truncated);
        assert!(stdout.len() <= super::MAX_CLI_STDOUT_BYTES);
        assert!(stdout.contains("[stdout truncated at 1048576 bytes]"));
        assert!(super::parse_cli_output("claude", &stdout).text.is_empty());
        let parsed = super::parse_claude_output(&stdout, terminal.as_ref());
        assert_eq!(parsed.text, "actual final");
        assert_eq!(parsed.resume_token.as_deref(), Some("late"));
        let files = std::mem::take(&mut *file_sink.lock().unwrap()).finish(false).unwrap();
        assert_eq!(files["files"].as_array().unwrap().len(), 1);
        assert_eq!(files["files"][0]["path"], "late.rs");
        assert_eq!(files["files"][0]["state"], "applied");
        assert!(files["files"][0].get("patch").is_none());
        let usage = usage.unwrap();
        assert_eq!(usage.reported_cost_usd, Some(0.25));
        assert!(usage.rate_limits.iter().any(|w| w.window_id == "5h" && w.used_percent == Some(37.0)));
        let stderr_text = String::from_utf8(stderr).expect("valid utf8 stderr");
        assert!(stderr_text.len() <= super::MAX_CLI_STDERR_BYTES);
        assert!(stderr_text.contains("[stderr truncated at 65536 bytes]"));
        std::fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn parse_cli_output_extracts_claude_codex_and_agy_tool_events_safely() {
        let claude_ndjson = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"WebSearch","input":{"query":"AI coding tools"}},{"type":"tool_use","name":"Skill","input":{"skill":"bug-reproduction","args":"login"}}]},"session_id":"c-1"}"#,
            "\n",
            r#"{"type":"result","result":"done","session_id":"c-1"}"#
        );
        let claude = super::parse_cli_output("claude", claude_ndjson);
        assert_eq!(claude.text, "done");
        assert_eq!(claude.resume_token.as_deref(), Some("c-1"));
        assert_eq!(claude.tool_events.len(), 2);
        assert_eq!(claude.tool_events[0]["kind"], "tool");
        assert_eq!(claude.tool_events[0]["name"], "WebSearch");
        assert_eq!(claude.tool_events[0]["tool"], "WebSearch");
        assert_eq!(claude.tool_events[0]["status"], "done");
        assert_eq!(claude.tool_events[0]["detail"], "AI coding tools");
        assert_eq!(claude.tool_events[1]["kind"], "skill");
        assert_eq!(claude.tool_events[1]["name"], "bug-reproduction");

        let codex_ndjson = concat!(
            r#"{"type":"thread.started","thread_id":"th-1"}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"i1","type":"command_execution","command":"git status","exit_code":0}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"i2","type":"mcp_tool_call","server":"docs","tool":"search_docs"}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"i3","type":"web_search","query":"rust gpui"}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"i4","type":"file_change","changes":[{"path":"src/main.rs","kind":"update"}]}}"#,
            "\n",
            r#"{"type":"item.completed","item":{"id":"i5","type":"agent_message","text":"finished"}}"#
        );
        let codex = super::parse_cli_output("codex", codex_ndjson);
        assert_eq!(codex.text, "finished");
        assert_eq!(codex.tool_events.len(), 4);
        assert_eq!(codex.tool_events[0]["name"], "command_execution");
        assert_eq!(codex.tool_events[0]["detail"], "git status");
        assert_eq!(codex.tool_events[1]["name"], "search_docs");
        assert_eq!(codex.tool_events[1]["detail"], "docs");
        assert_eq!(codex.tool_events[2]["name"], "web_search");
        assert_eq!(codex.tool_events[2]["detail"], "rust gpui");
        assert_eq!(codex.tool_events[3]["name"], "file_change");
        assert_eq!(codex.tool_events[3]["detail"], "src/main.rs");

        let agy_json = r#"{"conversation_id":"agy-1","toolCalls":[{"name":"read_file","arguments":{"path":"README.md"}}],"result":"ok"}"#;
        let agy = super::parse_cli_output("agy", agy_json);
        assert_eq!(agy.text, "ok");
        assert_eq!(agy.tool_events.len(), 1);
        assert_eq!(agy.tool_events[0]["kind"], "tool");
        assert_eq!(agy.tool_events[0]["name"], "read_file");
        assert_eq!(agy.tool_events[0]["detail"], "README.md");
    }

    #[test]
    fn gemini_and_cursor_preserve_role_prompt_and_readonly_flags() {
        let role = "Identity\n\nExecution boundary: return <subagent_handback>{\"reason\":\"...\"}</subagent_handback>";
        let gemini = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "gemini",
            prompt: "inspect logs",
            resume_token: None,
            model: Some("gemini-4-neon"),
            effort: None,
            agy_env: None,
            role_prompt: Some(role),
            handoff_context: None,
            tool_profile: ToolProfile::NoTools,
            permission_policy: TurnPermissionPolicy::UnattendedReject,
        });
        assert!(gemini.args.windows(2).any(|w| w == ["--output-format", "json"]));
        assert!(gemini.args.windows(2).any(|w| w == ["--approval-mode", "plan"]));
        assert!(gemini.args.iter().any(|a| a == "--sandbox"));
        assert!(gemini.args.iter().any(|a| a.contains("<subagent_handback>") && a.contains("inspect logs")));

        let cursor = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "cursor",
            prompt: "inspect repo",
            resume_token: None,
            model: Some("cursor-fast"),
            effort: None,
            agy_env: None,
            role_prompt: Some(role),
            handoff_context: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::ReadOnly,
        });
        assert!(cursor.args.windows(2).any(|w| w == ["--output-format", "json"]));
        assert!(cursor.args.windows(2).any(|w| w == ["--mode", "plan"]));
        assert!(cursor.args.iter().any(|a| a.contains("<subagent_handback>") && a.contains("inspect repo")));

        let parsed_gemini = super::parse_cli_output(
            "gemini",
            r#"{"session_id":"gem-1","response":"Gemini ok"}"#,
        );
        assert_eq!(parsed_gemini.text, "Gemini ok");
        assert_eq!(parsed_gemini.resume_token.as_deref(), Some("gem-1"));
        assert!(super::canonical_provider_bin_name("opencode").is_none());
    }

    #[test]
    fn streaming_usage_tracker_parses_large_multiline_json_and_prefers_codex_total() {
        let mut tracker = super::StreamingUsageTracker::new("agy", None);
        let mut big = String::from("{\n  \"model\": \"gemini-4-neon\",\n  \"items\": [\n");
        for idx in 0..4_000 {
            big.push_str(&format!("    \"item-{idx}\",\n"));
        }
        big.push_str("    \"last\"\n  ],\n");
        big.push_str("  \"response\": {\n    \"usageMetadata\": {\n      \"promptTokenCount\": 900,\n      \"candidatesTokenCount\": 150,\n      \"cachedContentTokenCount\": 300,\n      \"thoughtsTokenCount\": 40\n    }\n  }\n}\n");
        tracker.feed_bytes(big.as_bytes());
        let snap = tracker.finish().expect("multiline snapshot");
        assert_eq!(snap.input_tokens, 600);
        assert_eq!(snap.output_tokens, 150);
        assert_eq!(snap.cache_read_tokens, 300);
        assert_eq!(snap.reasoning_tokens, 40);

        let codex_line = r#"{"type":"token_count","info":{"total_token_usage":{"input_tokens":140,"output_tokens":40},"last_token_usage":{"input_tokens":30,"output_tokens":10}}}"#;
        let codex_snap = super::extract_cli_usage_snapshot("codex", codex_line).expect("codex");
        assert!(codex_snap.is_cumulative);
        assert_eq!(codex_snap.input_tokens, 140);
        assert_eq!(codex_snap.output_tokens, 40);
    }

    #[test]
    fn opencode_is_not_resolved_as_provider_binary() {
        assert!(super::canonical_provider_bin_name("opencode").is_none());
        assert_eq!(super::canonical_provider_bin_name("cursor"), Some("cursor"));
    }

    #[test]
    fn streaming_usage_tracker_ignores_unclosed_bracket_log_lines_and_captures_jsonl() {
        let stream = concat!(
            "[INFO] starting\n",
            "[\"unclosed\n",
            "[2026-11-30 [WARN] unclosed array [1, 2\n",
            "{corrupt unclosed json line\n",
            r#"{"type":"thread.started","thread_id":"th-log-1"}"#,
            "\n",
            r#"{"type":"turn.completed","usage":{"input_tokens":240,"cached_input_tokens":40,"output_tokens":55,"reasoning_output_tokens":12}}"#,
            "\n",
        );
        let snap = super::extract_cli_usage_snapshot("codex", stream).expect("usage captured");
        assert_eq!(snap.input_tokens, 200);
        assert_eq!(snap.cache_read_tokens, 40);
        assert_eq!(snap.output_tokens, 55);
        assert_eq!(snap.reasoning_tokens, 12);
    }

    #[test]
    fn streaming_usage_tracker_captures_first_element_of_multiline_json_array() {
        let stream = concat!(
            "[\n",
            r#"  {"type":"assistant","usage":{"input_tokens":50,"output_tokens":10}}"#,
            ",\n",
            r#"  {"type":"done"}"#,
            "\n]\n",
        );
        let snap = super::extract_cli_usage_snapshot("claude", stream).expect("array usage captured");
        assert_eq!(snap.input_tokens, 50);
        assert_eq!(snap.output_tokens, 10);
    }

    #[test]
    fn queued_turn_start_moves_user_message_after_prior_assistant_reply_for_handoff() {
        let migrations = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../app/apps/server/drizzle");
        let db = af_desk_db::DeskDb::open_in_memory(Some(&migrations)).expect("db");
        let (sess, _) = db
            .create_session(&json!({ "provider": "claude", "cwd": "/tmp" }))
            .expect("session");
        let t1 = db
            .append_session_turn_message(&sess.id, "messages", &json!({ "text": "first prompt" }))
            .expect("t1");
        let t1_id = t1["turnId"].as_str().expect("t1 id").to_string();
        let tid = t1["threadId"].as_str().expect("tid").to_string();

        let t2 = db
            .append_session_turn_message(&sess.id, "messages", &json!({ "text": "second prompt" }))
            .expect("t2 queued");
        assert_eq!(t2["status"], "queued");
        let t2_id = t2["turnId"].as_str().expect("t2 id").to_string();

        let t3 = db
            .append_session_turn_message(&sess.id, "messages", &json!({ "text": "third queued prompt" }))
            .expect("t3 queued");
        assert_eq!(t3["status"], "queued");
        let t3_id = t3["turnId"].as_str().expect("t3 id").to_string();

        db.complete_session_turn(&sess.id, &tid, &t1_id, "first assistant reply", None, None)
            .expect("complete t1");
        assert!(
            db.start_queued_session_turn(&sess.id, &tid, &t2_id)
                .expect("start t2")
        );

        let snap = db.session_snapshot(&sess.id, None).expect("snapshot");
        let item_order: Vec<(&str, &str)> = snap
            .items
            .iter()
            .map(|rec| (rec.turn_id.as_str(), rec.item["kind"].as_str().unwrap_or("")))
            .collect();
        assert_eq!(
            item_order,
            vec![
                (t1_id.as_str(), "user_message"),
                (t1_id.as_str(), "assistant_message"),
                (t2_id.as_str(), "user_message"),
                (t3_id.as_str(), "user_message"),
            ]
        );
        let items: Vec<serde_json::Value> = snap
            .items
            .into_iter()
            .filter_map(|rec| serde_json::to_value(rec).ok())
            .collect();
        let turns: Vec<serde_json::Value> = snap
            .turns
            .into_iter()
            .filter_map(|turn| serde_json::to_value(turn).ok())
            .collect();
        let handoff = build_conversation_handoff_context(&items, &turns, &t2_id).expect("handoff");
        assert!(
            handoff.contains("User: first prompt"),
            "missing first user prompt: {handoff}"
        );
        assert!(
            handoff.contains("Assistant: first assistant reply"),
            "missing first assistant reply: {handoff}"
        );
        assert!(
            !handoff.contains("third queued prompt"),
            "still-queued turn C leaked into B handoff: {handoff}"
        );
    }

    #[test]
    fn streaming_usage_tracker_recovers_multiline_json_after_unclosed_brace_prefix() {
        let mut repeated = String::new();
        for _ in 0..5_000 {
            repeated.push_str("{corrupt\n");
        }
        repeated.push_str(
            "{\n  \"type\": \"result\",\n  \"usage\": {\"input_tokens\": 80, \"output_tokens\": 20}\n}\n",
        );
        let snap = super::extract_cli_usage_snapshot("claude", &repeated)
            .expect("multiline sub-object recovered");
        assert_eq!(snap.input_tokens, 80);
        assert_eq!(snap.output_tokens, 20);
    }

    #[tokio::test]
    async fn normal_session_subscription_cli_isolated_dir_strips_host_auth_vars() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-session-iso-strip-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir temp");
        let migrations = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("agentflow.db"), Some(&migrations)).expect("db"),
        );

        db.create_provider_account(&json!({
            "id": "acc-gemini-iso",
            "providerKind": "gemini",
            "label": "Gemini Iso",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/gemini-iso"
        }))
        .expect("gemini account");
        db.create_provider_account(&json!({
            "id": "acc-claude-iso",
            "providerKind": "claude",
            "label": "Claude Iso",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/claude-iso"
        }))
        .expect("claude account");
        db.create_provider_account(&json!({
            "id": "acc-codex-iso",
            "providerKind": "codex",
            "label": "Codex Iso",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/codex-iso"
        }))
        .expect("codex account");

        let (gem_env, gem_remove, gem_account) = super::resolve_session_account_isolation(
            &db,
            &dir,
            "gemini",
            Some("acc-gemini-iso"),
            None,
        )
        .await
        .expect("gemini iso");
        assert_eq!(gem_account.as_deref(), Some("acc-gemini-iso"));
        assert!(gem_env.contains_key("GEMINI_CLI_HOME"));
        for var in [
            "GOOGLE_APPLICATION_CREDENTIALS",
            "GEMINI_API_KEY",
            "GOOGLE_API_KEY",
            "GOOGLE_CLOUD_PROJECT",
            "GOOGLE_CLOUD_LOCATION",
        ] {
            assert!(gem_remove.contains(&var.to_string()), "missing {var}");
        }

        let mut gem_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "gemini",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        gem_inv.env_remove.extend(gem_remove);
        assert!(gem_inv.env_remove.contains(&"GEMINI_API_KEY".to_string()));
        assert!(
            gem_inv
                .env_remove
                .contains(&"GOOGLE_APPLICATION_CREDENTIALS".to_string())
        );

        let (claude_env, claude_remove, _) = super::resolve_session_account_isolation(
            &db,
            &dir,
            "claude",
            Some("acc-claude-iso"),
            None,
        )
        .await
        .expect("claude iso");
        assert!(claude_env.contains_key("CLAUDE_CONFIG_DIR"));
        for var in [
            "ANTHROPIC_API_KEY",
            "ANTHROPIC_BASE_URL",
            "ANTHROPIC_AUTH_TOKEN",
            "CLAUDE_CODE_OAUTH_TOKEN",
        ] {
            assert!(claude_remove.contains(&var.to_string()), "missing {var}");
        }

        let (codex_env, codex_remove, _) = super::resolve_session_account_isolation(
            &db,
            &dir,
            "codex",
            Some("acc-codex-iso"),
            None,
        )
        .await
        .expect("codex iso");
        assert!(codex_env.contains_key("CODEX_HOME"));
        for var in [
            "OPENAI_API_KEY",
            "OPENAI_BASE_URL",
            "OPENAI_API_BASE",
            "CODEX_API_KEY",
        ] {
            assert!(codex_remove.contains(&var.to_string()), "missing {var}");
        }

        let missing_err = super::resolve_session_account_isolation(
            &db,
            &dir,
            "claude",
            Some("acc-missing-id"),
            None,
        )
        .await
        .expect_err("explicit missing account must fail closed");
        assert_eq!(missing_err.code, "account_unavailable");

        db.create_provider_account(&json!({
            "id": "acc-claude-disabled",
            "providerKind": "claude",
            "label": "Claude Disabled",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": "profiles/claude-disabled",
            "enabled": false
        }))
        .expect("disabled account");
        let disabled_err = super::resolve_session_account_isolation(
            &db,
            &dir,
            "claude",
            Some("acc-claude-disabled"),
            None,
        )
        .await
        .expect_err("explicit disabled account must fail closed");
        assert_eq!(disabled_err.code, "account_unavailable");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn codex_startup_timeout_ordering_and_validation() {
        assert!(super::CODEX_CLIENT_STARTUP_TIMEOUT > super::CODEX_SERVER_STARTUP_TIMEOUT);
        assert!(super::turn_timeout_duration() > super::CODEX_CLIENT_STARTUP_TIMEOUT);
        assert!(super::validate_codex_startup_timeouts(
            super::CODEX_CLIENT_STARTUP_TIMEOUT,
            super::CODEX_SERVER_STARTUP_TIMEOUT,
        )
        .is_ok());
        assert!(super::validate_codex_startup_timeouts(
            std::time::Duration::from_secs(15),
            std::time::Duration::from_secs(15),
        )
        .is_err());
        assert!(super::validate_codex_startup_timeouts(
            std::time::Duration::from_secs(10),
            std::time::Duration::from_secs(15),
        )
        .is_err());
        assert!(super::validate_codex_startup_timeouts(
            std::time::Duration::ZERO,
            std::time::Duration::from_secs(15),
        )
        .is_err());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn codex_startup_timeout_reaps_silent_subprocess_quickly() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-codex-boot-to-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let pid_file = dir.join("codex.pid");
        let script = dir.join("silent-codex.sh");
        std::fs::write(
            &script,
            format!(
                "#!/bin/sh\nprintf '%s' \"$$\" > \"{}\"\n/bin/sleep 30\n",
                pid_file.display()
            ),
        )
        .expect("write script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod script");

        let mut cmd = tokio::process::Command::new(&script);
        cmd.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .kill_on_drop(true);
        cmd.process_group(0);
        let child = cmd.spawn().expect("spawn");
        let child_pgid = child.id();
        let tracker = super::StreamingUsageTracker::new("codex", None);
        let err = super::collect_child_output_with_limits(
            child,
            super::ChildCollectConfig {
                child_pgid,
                reap_grace: std::time::Duration::from_millis(80),
                stdout_cap: super::MAX_CLI_STDOUT_BYTES,
                stderr_cap: super::MAX_CLI_STDERR_BYTES,
                heartbeat_interval: std::time::Duration::from_millis(25),
                startup_timeout: Some(std::time::Duration::from_millis(90)),
            },
            tracker,
            |_| {},
        )
        .await
        .err()
        .expect("silent codex startup must time out");
        assert_eq!(err.kind(), std::io::ErrorKind::TimedOut);
        assert_eq!(err.to_string(), "cli_startup_timeout");

        super::reap_child_process_group(child_pgid, std::time::Duration::from_millis(80)).await;
        if let Some(pgid) = child_pgid {
            assert!(!super::is_process_group_alive(pgid));
        }
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_invocation_never_exposes_mcp_config_or_tokens_in_argv() {
        use std::os::unix::fs::PermissionsExt;

        for profile in [
            ToolProfile::WriteWorker,
            ToolProfile::ReadOnlyExplorer,
            ToolProfile::NoTools,
        ] {
            for provider in ["claude", "claude-code"] {
                let inv = build_cli_turn_invocation(&CliTurnInvocationInput {
                    provider,
                    prompt: "inspect workspace",
                    resume_token: Some("res-1"),
                    model: Some("claude-sonnet-5-5"),
                    effort: Some("high"),
                    agy_env: None,
                    role_prompt: Some("role text"),
                    handoff_context: None,
                    tool_profile: profile,
                    permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
                });
                assert!(inv.args.iter().any(|a| a == "--strict-mcp-config"));
                assert!(
                    !inv.args
                        .iter()
                        .any(|a| a == "--mcp-config" || a.starts_with("--mcp-config=")),
                    "claude argv must never contain --mcp-config: {:?}",
                    inv.args
                );
            }
        }

        let dir = std::env::temp_dir().join(format!("af-claude-no-mcp-argv-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let argv_log = dir.join("argv.log");
        let cli = dir.join("fake-claude");
        std::fs::write(
            &cli,
            format!(
                "#!/bin/sh\nset -eu\nfor a in \"$@\"; do printf '%s\\n' \"$a\" >> \"{}\"; done\nprintf '%s\\n' '{{\"type\":\"result\",\"result\":\"ok\"}}'\n",
                argv_log.display()
            ),
        )
        .expect("write cli");
        std::fs::set_permissions(&cli, std::fs::Permissions::from_mode(0o755))
            .expect("chmod cli");

        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("db"),
        );
        let state = std::sync::Arc::new(crate::routes_batch3::Batch3State::default());
        *state.test_provider_bin.lock().expect("lock") = Some(cli);
        let realtime = std::sync::Arc::new(crate::routes_batch4::Batch4State::default());

        let (mut sess, _) = db
            .create_session(&json!({
                "provider": "claude",
                "cwd": dir.display().to_string()
            }))
            .expect("create session");
        sess.mcp_servers = Some(json!([{
            "name": "private-mcp",
            "url": "http://127.0.0.1:9999/mcp",
            "headers": { "Authorization": "Bearer mcp-secret-token-xyz-123" }
        }]));
        let turn_val = db
            .append_session_turn_message(&sess.id, "messages", &json!({ "text": "hello" }))
            .expect("append turn");
        let thread_id = turn_val["threadId"].as_str().expect("tid").to_string();
        let turn_id = turn_val["turnId"].as_str().expect("trid").to_string();

        super::spawn_session_turn(super::SpawnTurnParams {
            db: std::sync::Arc::clone(&db),
            state: std::sync::Arc::clone(&state),
            realtime: std::sync::Arc::clone(&realtime),
            data_dir: dir.clone(),
            session: sess.clone(),
            thread_id,
            turn_id,
            prompt: "hello".to_string(),
            is_queued_recovery: false,
        });

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let loaded = db.get_session(&sess.id).expect("get session");
            if loaded.status == "idle" {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "claude turn timed out: status={}, argv_exists={}, snapshot={:?}",
                loaded.status,
                argv_log.exists(),
                db.session_snapshot(&sess.id, None).map(|s| s.turns)
            );
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        let logged = std::fs::read_to_string(&argv_log).expect("read argv log");
        assert!(logged.contains("--strict-mcp-config"), "{logged}");
        assert!(!logged.contains("--mcp-config"), "{logged}");
        assert!(!logged.contains("mcp-secret-token-xyz-123"), "{logged}");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn unattended_sessions_reject_unexpected_permissions_immediately_without_hanging() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-unattended-perm-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("db"),
        );

        let (unattended_sess, _) = db
            .create_session(&json!({
                "provider": "agy",
                "role": "worker",
                "startedBy": "schedule",
                "autonomy": "supervised",
                "cwd": dir.display().to_string()
            }))
            .expect("unattended session");
        assert!(super::is_unattended_session(&unattended_sess));
        assert_eq!(
            super::effective_session_tool_profile(&unattended_sess),
            ToolProfile::NoTools
        );

        let mut claude_inv = build_cli_invocation("claude", "check", None, None, None, None);
        super::apply_unattended_cli_guards("claude", &mut claude_inv, true);
        assert!(claude_inv.args.windows(2).any(|w| w == ["--permission-mode", "dontAsk"]));

        let mut codex_inv = build_cli_invocation("codex", "check", None, None, None, None);
        super::apply_unattended_cli_guards("codex", &mut codex_inv, true);
        assert!(codex_inv.args.iter().any(|a| a == "approval_policy=\"never\""));

        let rpc_log = dir.join("agy-unattended.log");
        let agy_mock = dir.join("fake-agy");
        std::fs::write(
            &agy_mock,
            format!(
                "#!/bin/sh\n\
                 LOG='{}'\n\
                 while IFS= read -r line; do\n\
                   printf 'IN %s\\n' \"$line\" >> \"$LOG\"\n\
                   id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
                   case \"$line\" in\n\
                     *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"sessionCapabilities\":{{\"close\":{{}}}}}}}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/new\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"acp-unattended-1\",\"modes\":{{\"currentModeId\":\"default\",\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}}}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/set_mode\"'*|*'\"method\":\"session/set_config_option\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"currentModeId\":\"plan\"}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/prompt\"'*)\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"id\":901,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"acp-unattended-1\",\"toolCall\":{{\"toolCallId\":\"edit_1\",\"kind\":\"edit\"}},\"options\":[{{\"optionId\":\"yes\",\"kind\":\"allow_once\"}},{{\"optionId\":\"no\",\"kind\":\"reject_once\"}}]}}}}\\n'\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"id\":902,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"acp-unattended-1\",\"toolCall\":{{\"toolCallId\":\"interaction_ask\",\"kind\":\"other\"}},\"options\":[{{\"optionId\":\"yes\",\"kind\":\"allow_once\"}}]}}}}\\n'\n\
                       IFS= read -r rep1\n\
                       IFS= read -r rep2\n\
                       printf 'OUT1 %s\\nOUT2 %s\\n' \"$rep1\" \"$rep2\" >> \"$LOG\"\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$id\"\n\
                       ;;\n\
                     *'\"method\":\"session/close\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ; exit 0 ;;\n\
                   esac\n\
                 done\n",
                rpc_log.display()
            ),
        )
        .expect("write agy mock");
        std::fs::set_permissions(&agy_mock, std::fs::Permissions::from_mode(0o755))
            .expect("chmod agy mock");

        let state = std::sync::Arc::new(crate::routes_batch3::Batch3State::default());
        *state.test_provider_bin.lock().expect("lock") = Some(agy_mock);
        let realtime = std::sync::Arc::new(crate::routes_batch4::Batch4State::default());

        let turn_val = db
            .append_session_turn_message(&unattended_sess.id, "messages", &json!({ "text": "run nightly" }))
            .expect("append turn");
        let thread_id = turn_val["threadId"].as_str().expect("tid").to_string();
        let turn_id = turn_val["turnId"].as_str().expect("trid").to_string();

        super::spawn_session_turn(super::SpawnTurnParams {
            db: std::sync::Arc::clone(&db),
            state: std::sync::Arc::clone(&state),
            realtime: std::sync::Arc::clone(&realtime),
            data_dir: dir.clone(),
            session: unattended_sess.clone(),
            thread_id,
            turn_id,
            prompt: "run nightly".to_string(),
            is_queued_recovery: false,
        });

        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let loaded = db.get_session(&unattended_sess.id).expect("get session");
            if loaded.status == "idle" {
                break;
            }
            assert!(tokio::time::Instant::now() < deadline, "unattended turn hung");
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }

        let transcript = std::fs::read_to_string(&rpc_log).expect("read rpc log");
        assert!(transcript.contains(r#""optionId":"no""#), "{transcript}");
        assert!(transcript.contains(r#""outcome":"cancelled""#), "{transcript}");
        assert!(!transcript.contains(r#""optionId":"yes""#), "{transcript}");

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn cancel_timeout_releases_active_turn_slot_and_terminates_unresponsive_subprocess() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-cancel-timeout-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("db"),
        );

        let pid_file = dir.join("unresponsive.pid");
        let prompt_started = dir.join("prompt.started");
        let agy_mock = dir.join("unresponsive-agy");
        std::fs::write(
            &agy_mock,
            format!(
                "#!/bin/sh\n\
                 trap '' TERM\n\
                 printf '%s' \"$$\" > \"{}\"\n\
                 while IFS= read -r line; do\n\
                   id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
                   case \"$line\" in\n\
                     *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/new\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"hang-1\"}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/prompt\"'*)\n\
                       touch \"{}\"\n\
                       /bin/sleep 30\n\
                       ;;\n\
                   esac\n\
                 done\n",
                pid_file.display(),
                prompt_started.display()
            ),
        )
        .expect("write agy mock");
        std::fs::set_permissions(&agy_mock, std::fs::Permissions::from_mode(0o755))
            .expect("chmod agy mock");

        let state = std::sync::Arc::new(crate::routes_batch3::Batch3State::default());
        *state.test_provider_bin.lock().expect("lock") = Some(agy_mock);
        let realtime = std::sync::Arc::new(crate::routes_batch4::Batch4State::default());

        let (sess, _) = db
            .create_session(&json!({
                "provider": "agy",
                "cwd": dir.display().to_string()
            }))
            .expect("create session");
        let turn_val = db
            .append_session_turn_message(&sess.id, "messages", &json!({ "text": "hang forever" }))
            .expect("append turn");
        let thread_id = turn_val["threadId"].as_str().expect("tid").to_string();
        let turn_id = turn_val["turnId"].as_str().expect("trid").to_string();

        super::spawn_session_turn(super::SpawnTurnParams {
            db: std::sync::Arc::clone(&db),
            state: std::sync::Arc::clone(&state),
            realtime: std::sync::Arc::clone(&realtime),
            data_dir: dir.clone(),
            session: sess.clone(),
            thread_id,
            turn_id,
            prompt: "hang forever".to_string(),
            is_queued_recovery: false,
        });

        let wait_started = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while !prompt_started.exists() || !pid_file.exists() {
            assert!(tokio::time::Instant::now() < wait_started, "mock did not reach prompt");
            tokio::time::sleep(std::time::Duration::from_millis(15)).await;
        }
        let pid: u32 = std::fs::read_to_string(&pid_file)
            .expect("read pid")
            .trim()
            .parse()
            .expect("parse pid");

        super::cancel_active_turn(&state, &sess.id);
        assert!(
            !state
                .active_turns
                .lock()
                .expect("active turns lock")
                .contains_key(&sess.id),
            "active turn slot must be released on cancel"
        );

        let wait_killed = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
        while super::is_process_group_alive(pid) {
            assert!(
                tokio::time::Instant::now() < wait_killed,
                "unresponsive child process group {pid} was not killed after cancel timeout"
            );
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn permission_policy_matrix_covers_read_only_unattended_supervised_auto_and_full_across_providers()
    {
        let dir = std::env::temp_dir().join(format!("af-perm-matrix-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = af_desk_db::DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("db");

        let (ro_sess, _) = db
            .create_session(&json!({
                "provider": "claude",
                "role": "orchestrator",
                "autonomy": "full",
                "cwd": dir.display().to_string()
            }))
            .expect("ro session");
        let ro_profile = super::effective_session_tool_profile(&ro_sess);
        assert_eq!(ro_profile, ToolProfile::ReadOnlyExplorer);
        assert_eq!(
            resolve_turn_permission_policy(&ro_sess, ro_profile),
            TurnPermissionPolicy::ReadOnly
        );

        let (unattended_sess, _) = db
            .create_session(&json!({
                "provider": "codex",
                "role": "worker",
                "startedBy": "schedule",
                "autonomy": "auto",
                "cwd": dir.display().to_string()
            }))
            .expect("unattended session");
        let unattended_profile = super::effective_session_tool_profile(&unattended_sess);
        assert_eq!(unattended_profile, ToolProfile::NoTools);
        assert_eq!(
            resolve_turn_permission_policy(&unattended_sess, unattended_profile),
            TurnPermissionPolicy::UnattendedReject
        );

        let (supervised_sess, _) = db
            .create_session(&json!({
                "provider": "claude",
                "role": "pm",
                "autonomy": "supervised",
                "cwd": dir.display().to_string()
            }))
            .expect("supervised session");
        assert_eq!(
            resolve_turn_permission_policy(&supervised_sess, ToolProfile::WriteWorker),
            TurnPermissionPolicy::Supervised
        );

        let (auto_sess, _) = db
            .create_session(&json!({
                "provider": "codex",
                "role": "pm",
                "autonomy": "auto",
                "cwd": dir.display().to_string()
            }))
            .expect("auto session");
        assert_eq!(
            resolve_turn_permission_policy(&auto_sess, ToolProfile::WriteWorker),
            TurnPermissionPolicy::WorkspaceAutoEdit
        );

        let (full_sess, _) = db
            .create_session(&json!({
                "provider": "claude",
                "role": "pm",
                "autonomy": "full",
                "cwd": dir.display().to_string()
            }))
            .expect("full session");
        assert_eq!(
            resolve_turn_permission_policy(&full_sess, ToolProfile::WriteWorker),
            TurnPermissionPolicy::FullBypass
        );

        let claude_auto = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "edit",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        assert!(claude_auto.args.windows(2).any(|w| w == ["--permission-mode", "acceptEdits"]));
        assert!(!claude_auto.args.iter().any(|a| a == "--dangerously-skip-permissions"));

        let claude_full = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "edit",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::FullBypass,
        });
        assert!(claude_full.args.iter().any(|a| a == "--dangerously-skip-permissions"));

        let claude_sup = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "edit",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::Supervised,
        });
        assert!(!claude_sup.args.iter().any(|a| a == "--permission-mode" || a == "--dangerously-skip-permissions"));

        let codex_auto = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "edit",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        assert!(codex_auto.args.windows(2).any(|w| w == ["-c", "sandbox_mode=\"workspace-write\""]));
        assert!(codex_auto.args.windows(2).any(|w| w == ["-c", "approval_policy=\"never\""]));
        assert!(!codex_auto.args.iter().any(|a| a == "--full-auto"));
        assert_eq!(codex_auto.args.last().map(String::as_str), Some("edit"));

        let codex_full = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "edit",
            resume_token: Some("th-1"),
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::FullBypass,
        });
        assert!(codex_full.args.iter().any(|a| a == "--dangerously-bypass-approvals-and-sandbox"));
        assert_eq!(codex_full.args.last().map(String::as_str), Some("edit"));

        let agy_full = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "edit",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::FullBypass,
        });
        assert_eq!(acp_plan(&agy_full).permission_policy, TurnPermissionPolicy::FullBypass);
        assert!(!agy_full.args.iter().any(|a| a == "--sandbox"));

        let agy_ro_clamped = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "inspect",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: ToolProfile::ReadOnlyExplorer,
            permission_policy: TurnPermissionPolicy::FullBypass,
        });
        assert_eq!(acp_plan(&agy_ro_clamped).permission_policy, TurnPermissionPolicy::ReadOnly);
        assert!(agy_ro_clamped.args.iter().any(|a| a == "--sandbox"));

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn resolve_role_prompt_for_session_injects_unified_instructions_without_mutating_db() {
        let root = std::env::temp_dir().join(format!("af-session-inst-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let project_dir = root.join("proj");
        std::fs::create_dir_all(&data_dir).expect("data dir");
        std::fs::create_dir_all(project_dir.join(".agent-flow")).expect("project af dir");
        std::fs::write(
            crate::agent_instructions::global_instructions_path(&data_dir),
            "Always run clippy before finishing.",
        )
        .expect("write global instructions");
        std::fs::write(
            crate::agent_instructions::project_instructions_path(&project_dir),
            "Keep changes strictly within project scope.",
        )
        .expect("write project instructions");

        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&data_dir.join("desk.sqlite"), Some(&migrations)).expect("db"),
        );
        let (proj, _) = db
            .create_project(&json!({
                "name": "UnifiedProj",
                "path": project_dir.display().to_string(),
            }))
            .expect("create project");
        let (worker_sess, _) = db
            .create_session(&json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "worker",
                "cwd": project_dir.display().to_string(),
            }))
            .expect("create worker session");
        let turn = db
            .append_session_turn_message(&worker_sess.id, "messages", &json!({ "text": "Fix bug" }))
            .expect("append user message");
        let turn_id = turn["turnId"].as_str().expect("turn id").to_string();

        let resolved = super::resolve_role_prompt_for_session(
            &db,
            &data_dir,
            &worker_sess,
            &worker_sess.cwd,
        )
        .await
        .expect("unified instructions injected for worker");
        assert!(resolved.contains("[Global Instructions]\nAlways run clippy before finishing."));
        assert!(resolved.contains("[Project Instructions]\nKeep changes strictly within project scope."));

        let claude_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "Fix bug",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&resolved),
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        assert!(
            claude_inv
                .args
                .windows(2)
                .any(|w| w[0] == "--append-system-prompt" && w[1].contains("Always run clippy"))
        );

        let codex_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "Fix bug",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&resolved),
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        assert!(
            codex_inv
                .args
                .last()
                .expect("prompt")
                .contains("[Project Instructions]\nKeep changes strictly within project scope.")
        );

        let agy_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "Fix bug",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: Some(&resolved),
            handoff_context: None,
            tool_profile: ToolProfile::WriteWorker,
            permission_policy: TurnPermissionPolicy::WorkspaceAutoEdit,
        });
        assert!(acp_plan(&agy_inv).prompt.contains("[Global Instructions]"));

        let items = db.list_items(&worker_sess.id).expect("list items");
        let user_item = items
            .iter()
            .find(|item| item.turn_id == turn_id)
            .expect("stored user item");
        assert_eq!(user_item.item["input"]["text"], "Fix bug");
        assert!(
            !user_item.item.to_string().contains("Global Instructions"),
            "DB user prompt must remain unmodified"
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn option1_effective_autonomy_priority_chain_and_unattended_protection() {
        let root = std::env::temp_dir().join(format!("af-option1-chain-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        std::fs::create_dir_all(&data_dir).expect("mkdir data");
        std::fs::create_dir_all(&project_dir).expect("mkdir project");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations))
                .expect("open db"),
        );

        let (proj, _) = db
            .create_project(&json!({
                "path": project_dir.display().to_string(),
                "name": "Option1Chain",
            }))
            .expect("create project");
        assert_eq!(proj.autonomy, None);
        assert_eq!(proj.autonomy_mode, "assisted");

        let human_omitted = db
            .create_session(&json!({
                "projectId": proj.id,
                "provider": "claude",
                "role": "pm",
                "cwd": project_dir.display().to_string(),
            }))
            .expect("create omitted human session")
            .0;
        assert_eq!(human_omitted.autonomy, "auto");

        let eff1 = super::load_effective_session_autonomy(&db, &data_dir, &human_omitted).await;
        assert_eq!(eff1, "auto");
        let tp1 = super::effective_session_tool_profile_with_autonomy(&human_omitted, &eff1);
        let pol1 = super::resolve_turn_permission_policy_with_effective(&human_omitted, tp1, &eff1);
        assert_eq!(pol1, TurnPermissionPolicy::WorkspaceAutoEdit);
        let claude_default = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: tp1,
            permission_policy: pol1,
        });
        assert!(
            claude_default
                .args
                .windows(2)
                .any(|w| w == ["--permission-mode", "acceptEdits"])
        );
        let codex_default = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: tp1,
            permission_policy: pol1,
        });
        assert!(
            codex_default
                .args
                .windows(2)
                .any(|w| w == ["-c", r#"sandbox_mode="workspace-write""#])
        );

        db.patch_settings_json(&data_dir, &json!({ "autonomy": { "default": "full" } }))
            .expect("patch global full");
        let eff2 = super::load_effective_session_autonomy(&db, &data_dir, &human_omitted).await;
        assert_eq!(eff2, "full");
        let tp2 = super::effective_session_tool_profile_with_autonomy(&human_omitted, &eff2);
        let pol2 = super::resolve_turn_permission_policy_with_effective(&human_omitted, tp2, &eff2);
        assert_eq!(pol2, TurnPermissionPolicy::FullBypass);
        let claude_full = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "claude",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: tp2,
            permission_policy: pol2,
        });
        assert!(
            claude_full
                .args
                .contains(&"--dangerously-skip-permissions".to_string())
        );
        let codex_full = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "codex",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: tp2,
            permission_policy: pol2,
        });
        assert!(
            codex_full
                .args
                .contains(&"--dangerously-bypass-approvals-and-sandbox".to_string())
        );
        let agy_full = build_cli_turn_invocation(&CliTurnInvocationInput {
            provider: "agy",
            prompt: "hi",
            resume_token: None,
            model: None,
            effort: None,
            agy_env: None,
            role_prompt: None,
            handoff_context: None,
            tool_profile: tp2,
            permission_policy: pol2,
        });
        assert_eq!(
            acp_plan(&agy_full).permission_policy,
            TurnPermissionPolicy::FullBypass
        );

        db.update_project(&proj.id, &json!({ "autonomy": "supervised" }))
            .expect("project autonomy supervised");
        let eff3a = super::load_effective_session_autonomy(&db, &data_dir, &human_omitted).await;
        assert_eq!(eff3a, "supervised");
        let pol3a = super::resolve_turn_permission_policy_with_effective(
            &human_omitted,
            super::effective_session_tool_profile_with_autonomy(&human_omitted, &eff3a),
            &eff3a,
        );
        assert_eq!(pol3a, TurnPermissionPolicy::Supervised);

        db.update_project(
            &proj.id,
            &json!({ "autonomy": null, "autonomyMode": "supervised" }),
        )
        .expect("project autonomyMode fallback");
        let eff3b = super::load_effective_session_autonomy(&db, &data_dir, &human_omitted).await;
        assert_eq!(eff3b, "supervised");

        db.update_project(&proj.id, &json!({ "autonomy": "full" }))
            .expect("project autonomy full");
        let (explicit_sess, _) = db
            .update_session(&human_omitted.id, &json!({ "autonomy": "supervised" }))
            .expect("explicit session supervised");
        assert_eq!(
            explicit_sess
                .start_meta
                .as_ref()
                .and_then(|m| m.get("autonomyExplicit"))
                .and_then(serde_json::Value::as_bool),
            Some(true)
        );
        let eff4 = super::load_effective_session_autonomy(&db, &data_dir, &explicit_sess).await;
        assert_eq!(eff4, "supervised");
        let pol4 = super::resolve_turn_permission_policy_with_effective(
            &explicit_sess,
            super::effective_session_tool_profile_with_autonomy(&explicit_sess, &eff4),
            &eff4,
        );
        assert_eq!(pol4, TurnPermissionPolicy::Supervised);

        for started_by in [
            json!({ "kind": "cron" }),
            json!({ "kind": "github" }),
            json!({ "kind": "automation" }),
        ] {
            let unattended = db
                .create_session(&json!({
                    "projectId": proj.id,
                    "provider": "claude",
                    "role": "worker",
                    "startedBy": started_by,
                    "cwd": project_dir.display().to_string(),
                }))
                .expect("create unattended")
                .0;
            assert_eq!(unattended.autonomy, "supervised");
            let eff5 = super::load_effective_session_autonomy(&db, &data_dir, &unattended).await;
            assert_eq!(eff5, "supervised");
            let tp5 = super::effective_session_tool_profile_with_autonomy(&unattended, &eff5);
            assert_eq!(tp5, ToolProfile::NoTools);
            assert_eq!(
                super::resolve_turn_permission_policy_with_effective(&unattended, tp5, &eff5),
                TurnPermissionPolicy::UnattendedReject
            );
        }

        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn option1_read_only_autonomy_enforces_readonly_across_settings_project_and_fork() {
        let root = std::env::temp_dir().join(format!("af-option1-ro-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let project_dir = root.join("project");
        std::fs::create_dir_all(&data_dir).expect("mkdir data");
        std::fs::create_dir_all(&project_dir).expect("mkdir project");
        let migrations =
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = std::sync::Arc::new(
            af_desk_db::DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations))
                .expect("open db"),
        );

        let (proj, _) = db
            .create_project(&json!({
                "path": project_dir.display().to_string(),
                "name": "ReadOnlyProj",
            }))
            .expect("create project");
        let resolved_body = af_desk_db::resolve_session_body_with_enabled_provider(
            &db,
            &data_dir,
            "pm",
            Some(&proj.id),
            None,
            &json!({
                "projectId": proj.id,
                "provider": "claude",
                "cwd": project_dir.display().to_string()
            }),
        )
        .expect("resolve human session");
        let (human_sess, _) = db.create_session(&resolved_body).expect("create human session");
        let (forked_sess, _) = db
            .fork_session(&human_sess.id, &json!({}))
            .expect("fork inherited session");

        db.patch_settings_json(&data_dir, &json!({ "autonomy": { "default": "read_only" } }))
            .expect("patch global read_only");
        for sess in [&human_sess, &forked_sess] {
            let eff = super::load_effective_session_autonomy(&db, &data_dir, sess).await;
            assert_eq!(eff, "read_only");
            let tp = super::effective_session_tool_profile_with_autonomy(sess, &eff);
            let pol = super::resolve_turn_permission_policy_with_effective(sess, tp, &eff);
            assert_eq!(pol, TurnPermissionPolicy::ReadOnly);
            let claude_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
                provider: "claude",
                prompt: "inspect",
                resume_token: None,
                model: None,
                effort: None,
                agy_env: None,
                role_prompt: None,
                handoff_context: None,
                tool_profile: tp,
                permission_policy: pol,
            });
            assert!(
                claude_inv
                    .args
                    .windows(2)
                    .any(|w| w == ["--tools", "Read,Grep,Glob"])
            );
            let codex_inv = build_cli_turn_invocation(&CliTurnInvocationInput {
                provider: "codex",
                prompt: "inspect",
                resume_token: None,
                model: None,
                effort: None,
                agy_env: None,
                role_prompt: None,
                handoff_context: None,
                tool_profile: tp,
                permission_policy: pol,
            });
            assert!(
                codex_inv
                    .args
                    .windows(2)
                    .any(|w| w == ["--sandbox", "read-only"])
            );
        }

        assert_eq!(forked_sess.project_id.as_deref(), Some(proj.id.as_str()));
        db.patch_settings_json(&data_dir, &json!({ "autonomy": { "default": "full" } }))
            .expect("patch global full");
        let updated_proj = db
            .update_project(&proj.id, &json!({ "autonomy": "read_only" }))
            .expect("set project autonomy read_only");
        assert_eq!(updated_proj.autonomy.as_deref(), Some("read_only"));
        let eff_proj_ro =
            super::load_effective_session_autonomy(&db, &data_dir, &forked_sess).await;
        assert_eq!(eff_proj_ro, "read_only");
        assert_eq!(
            super::resolve_turn_permission_policy_with_effective(
                &forked_sess,
                super::effective_session_tool_profile_with_autonomy(&forked_sess, &eff_proj_ro),
                &eff_proj_ro,
            ),
            TurnPermissionPolicy::ReadOnly
        );

        let (explicit_sess, _) = db
            .create_session(&json!({
                "projectId": proj.id,
                "provider": "claude",
                "autonomy": "supervised",
                "cwd": project_dir.display().to_string(),
            }))
            .expect("create explicit session");
        let (forked_explicit, _) = db
            .fork_session(&explicit_sess.id, &json!({}))
            .expect("fork explicit session");
        db.update_project(&proj.id, &json!({ "autonomy": "full" }))
            .expect("set project autonomy full");
        assert_eq!(
            super::load_effective_session_autonomy(&db, &data_dir, &forked_explicit).await,
            "supervised"
        );

        let (unattended_sess, _) = db
            .create_session(&json!({
                "projectId": proj.id,
                "provider": "claude",
                "startedBy": { "kind": "cron" },
                "cwd": project_dir.display().to_string(),
            }))
            .expect("create unattended session");
        let eff_unattended =
            super::load_effective_session_autonomy(&db, &data_dir, &unattended_sess).await;
        assert_eq!(eff_unattended, "supervised");
        let tp_unattended =
            super::effective_session_tool_profile_with_autonomy(&unattended_sess, &eff_unattended);
        assert_eq!(tp_unattended, ToolProfile::NoTools);
        assert_eq!(
            super::resolve_turn_permission_policy_with_effective(
                &unattended_sess,
                tp_unattended,
                &eff_unattended,
            ),
            TurnPermissionPolicy::UnattendedReject
        );

        drop(db);
        let _ = std::fs::remove_dir_all(&root);
    }
}
