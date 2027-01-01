use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::settings::{
    AfAttachSettingsData, read_af_attach_settings, read_settings_json, try_read_settings_json,
};
use af_desk_db::write::new_uuid;
use af_desk_db::{DeskDb, ProjectRecord};
use af_redact::redact_sensitive_text_untruncated;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::JoinHandle;

use crate::config::HostMode;
use crate::features::af_cli::attach_plan::{
    ATTACH_FIRST_INPUT, AttachDecision, AttachSkipReason, AttachTarget, BoardSnapshot,
    LocalAttachState, ProgressFingerprint, parse_all_board_snapshot, plan_attach,
    progress_fingerprint_for_card,
};
use crate::features::af_cli::attach_take_over::{
    Handover, TakeOverCall, WorkerSessionSink, finished_workers, idle_owner_keys,
};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, AfSupervisedSpawn, desk_host_id, invoke_af_with_options,
    resolve_locked_provider_executable_for_cwd, scope_exec_argv, spawn_af_supervised,
};
use crate::features::af_cli::conflict_inbox::{ConflictInbox, spawn_conflict_watch};
use crate::features::af_cli::queue_start::{QueueRound, QueueStarter};
use crate::orchestration::fleet_runtime::OrchestrationRuntime;
use crate::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider, TurnInstructions,
    TurnRequest, TurnTransport,
};
use crate::publish_credential::PublishCredentialHandle;
use crate::routes_wave0::HostModeHandle;
use crate::session_runner::{ToolProfile, TurnPermissionPolicy};

const DEFAULT_POLL_INTERVAL: Duration = Duration::from_secs(5);
const DEFAULT_EXIT_REWAKE_DELAY: Duration = Duration::from_secs(1);
const DEFAULT_SHUTDOWN_WAIT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_ADMIT_WAIT_TIMEOUT: Duration = Duration::from_secs(3);
const DEFAULT_MAX_LOG_BYTES: usize = 256 * 1024;
const MAX_STDERR_TAIL_CHARS: usize = 2000;
const STATUS_POLL_STEP: Duration = Duration::from_millis(20);
const REFUSAL_EXIT_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(150);
const NO_SCOPE_GUIDANCE: &str = "Run `af scope init` and start a new run (no_scope).";

#[derive(Clone)]
pub struct AttachClock(Arc<dyn Fn() -> u64 + Send + Sync>);

impl AttachClock {
    pub fn system() -> Self {
        Self(Arc::new(now_epoch_ms))
    }

    pub fn from_fn<F>(f: F) -> Self
    where
        F: Fn() -> u64 + Send + Sync + 'static,
    {
        Self(Arc::new(f))
    }

    pub fn now_ms(&self) -> u64 {
        (self.0)()
    }
}

impl fmt::Debug for AttachClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("AttachClock(..)")
    }
}

#[derive(Debug, Clone)]
pub struct AfAttachConfig {
    pub poll_interval: Duration,
    pub exit_rewake_delay: Duration,
    pub shutdown_wait_timeout: Duration,
    pub admit_wait_timeout: Duration,
    pub max_log_bytes: usize,
    pub class_b_off_override: Option<bool>,
    pub clock: AttachClock,
}

impl Default for AfAttachConfig {
    fn default() -> Self {
        Self {
            poll_interval: DEFAULT_POLL_INTERVAL,
            exit_rewake_delay: DEFAULT_EXIT_REWAKE_DELAY,
            shutdown_wait_timeout: DEFAULT_SHUTDOWN_WAIT_TIMEOUT,
            admit_wait_timeout: DEFAULT_ADMIT_WAIT_TIMEOUT,
            max_log_bytes: DEFAULT_MAX_LOG_BYTES,
            class_b_off_override: None,
            clock: AttachClock::system(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct AttachLimits {
    fast_exit_threshold_ms: u64,
    max_fast_exits: u32,
    backoff_ms: u64,
    max_stall_turns: u32,
}

impl AttachLimits {
    fn from_settings(settings: AfAttachSettingsData) -> Self {
        Self {
            fast_exit_threshold_ms: settings.fast_exit_threshold_ms,
            max_fast_exits: u32::try_from(settings.max_fast_exits).unwrap_or(u32::MAX),
            backoff_ms: settings.backoff_ms,
            max_stall_turns: u32::try_from(settings.max_stalled_turns).unwrap_or(u32::MAX),
        }
    }

    fn from_host_settings(home_dir: &Path) -> Self {
        Self::from_settings(read_af_attach_settings(&read_settings_json(home_dir)))
    }
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RunAttachState {
    Idle,
    Attached,
    BackingOff,
    Failed,
    Stalled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RunAttachStatus {
    pub state: RunAttachState,
    pub reason: Option<String>,
    pub consecutive_fast_exits: u32,
    pub consecutive_stalled_turns: u32,
    pub total_attaches: u64,
    pub backoff_until_ms: Option<u64>,
    pub last_exit_code: Option<i32>,
    pub last_stderr_tail: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttachStatus {
    pub running: bool,
    pub host_id: Option<String>,
    pub reason: Option<String>,
    pub active_runs: Vec<String>,
    pub no_scope_runs: BTreeMap<String, String>,
    pub self_refusals: BTreeMap<String, String>,
    pub runs: BTreeMap<String, RunAttachStatus>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AttachTickReport {
    pub attached_runs: Vec<String>,
    pub refused_runs: Vec<(String, String)>,
    pub skipped: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScopeStatusLine {
    Admitted,
    Refused(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ScopeObservation {
    Admitted,
    Refused(String),
    ExitedBeforeStatus(Option<i32>),
}

struct LiveSupervisor {
    term_tx: Option<oneshot::Sender<()>>,
    watcher: JoinHandle<()>,
}

#[derive(Debug, Clone, Default)]
struct RunAttachRecord {
    composite_key: String,
    consecutive_fast_exits: u32,
    consecutive_stalled_turns: u32,
    total_attaches: u64,
    backoff_until_ms: Option<u64>,
    last_exit_code: Option<i32>,
    last_stderr_tail: Option<String>,
    admitted_at_ms: Option<u64>,
    attached_fingerprint: Option<ProgressFingerprint>,
    pending_exit_fingerprint: Option<ProgressFingerprint>,
    stalled: bool,
    stalled_fingerprint: Option<ProgressFingerprint>,
    first_fast_exit_at_ms: Option<u64>,
    last_exit_at_ms: Option<u64>,
    stalled_at_ms: Option<u64>,
}

impl RunAttachRecord {
    fn clear_fast_exit_state(&mut self) {
        self.consecutive_fast_exits = 0;
        self.backoff_until_ms = None;
        self.first_fast_exit_at_ms = None;
        self.last_exit_at_ms = None;
        self.last_exit_code = None;
        self.last_stderr_tail = None;
    }

    fn clear_stall_state(&mut self) {
        self.consecutive_stalled_turns = 0;
        self.stalled = false;
        self.stalled_fingerprint = None;
        self.stalled_at_ms = None;
        self.pending_exit_fingerprint = None;
    }
}

#[derive(Default)]
struct AttachInner {
    host_id: Option<String>,
    reason: Option<String>,
    live_children: BTreeMap<String, LiveSupervisor>,
    no_scope_runs: BTreeMap<String, String>,
    self_refusals: BTreeMap<String, String>,
    run_self_refusals: BTreeMap<String, String>,
    needs_interactive_since_ms: BTreeMap<String, u64>,
    needs_interactive_causes: BTreeMap<String, NeedsInteractiveCause>,
    run_skips: BTreeMap<String, AttachSkipReason>,
    decisions_settled: bool,
    run_states: BTreeMap<String, RunAttachRecord>,
    board_cards: BTreeMap<String, BoardCardRef>,
    pending_wake_cwd: Option<PathBuf>,
    pending_wake_host_id: Option<String>,
    loop_handle: Option<JoinHandle<()>>,
    conflict_watch_handle: Option<JoinHandle<()>>,
}

struct StderrTailBuffer {
    buf: String,
    max_chars: usize,
}

impl StderrTailBuffer {
    pub fn new(max_chars: usize) -> Self {
        Self {
            buf: String::new(),
            max_chars,
        }
    }

    fn push_redacted(&mut self, redacted_line: &str) {
        if self.max_chars == 0 {
            return;
        }
        let tail = tail_slice_by_chars(redacted_line, self.max_chars);
        if tail.len() < redacted_line.len() {
            self.buf.clear();
            self.buf.push_str(tail);
            return;
        }
        if !self.buf.is_empty() {
            self.buf.push('\n');
        }
        self.buf.push_str(tail);
        let start = self.buf.len() - tail_slice_by_chars(&self.buf, self.max_chars).len();
        if start > 0 {
            self.buf.drain(..start);
        }
    }

    pub fn snapshot(&self) -> Option<String> {
        let trimmed = self.buf.trim();
        (!trimmed.is_empty()).then(|| trimmed.to_string())
    }
}

fn tail_slice_by_chars(s: &str, max_chars: usize) -> &str {
    if max_chars == 0 {
        return "";
    }
    match s.char_indices().rev().nth(max_chars - 1) {
        Some((byte_idx, _)) => &s[byte_idx..],
        None => s,
    }
}

struct CappedLogWriter {
    file: File,
    written: usize,
    max_bytes: usize,
}

impl CappedLogWriter {
    fn open(path: &Path, max_bytes: usize) -> std::io::Result<Self> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = OpenOptions::new().create(true).append(true).open(path)?;
        let written = file.metadata().map(|m| m.len() as usize).unwrap_or(0);
        Ok(Self {
            file,
            written,
            max_bytes,
        })
    }

    fn write_pre_redacted_line(&mut self, redacted: &str) {
        if self.written >= self.max_bytes {
            return;
        }
        let bytes = redacted.as_bytes();
        let remaining = self.max_bytes.saturating_sub(self.written);
        let take = bytes.len().min(remaining);
        if take > 0 && self.file.write_all(&bytes[..take]).is_ok() {
            self.written += take;
        }
        if self.written < self.max_bytes && self.file.write_all(b"\n").is_ok() {
            self.written += 1;
        }
    }
}

#[cfg(test)]
pub fn build_headless_worker_argv(
    provider_bin: &Path,
    provider: SupportedProvider,
    exec_args: &[String],
    worktree: &Path,
) -> Result<Vec<String>, &'static str> {
    build_headless_worker_argv_with_policy(provider_bin, provider, exec_args, worktree, false)
}

pub fn build_headless_worker_argv_with_policy(
    provider_bin: &Path,
    provider: SupportedProvider,
    exec_args: &[String],
    worktree: &Path,
    no_comment_policy: bool,
) -> Result<Vec<String>, &'static str> {
    build_headless_worker_argv_with_prompt(
        provider_bin,
        provider,
        exec_args,
        worktree,
        no_comment_policy,
        ATTACH_FIRST_INPUT,
    )
}

fn build_headless_worker_argv_with_prompt(
    provider_bin: &Path,
    provider: SupportedProvider,
    exec_args: &[String],
    worktree: &Path,
    no_comment_policy: bool,
    prompt: &str,
) -> Result<Vec<String>, &'static str> {
    if !provider.descriptor().capabilities.af_coding_delegation {
        return Err("unsupported");
    }
    let instructions = if no_comment_policy {
        TurnInstructions::empty()
            .with_section(crate::agent_instructions::NO_COMMENT_POLICY_INSTRUCTION_BLOCK)
    } else {
        TurnInstructions::empty()
    };
    let account_env = AccountRuntimeEnv::default();
    let permission = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let request = TurnRequest {
        prompt,
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission,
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
        cwd: Some(worktree),
    };
    let transport = provider.try_launch(&request).map_err(|_| "unsupported")?;
    let spawn = match transport {
        TurnTransport::OneShotCli { spawn, .. } => spawn,
        TurnTransport::AcpSession { .. } => return Err("unsupported"),
    };
    let (mut provider_args, input) = (spawn.args, spawn.input);
    provider.format_headless_worker_args(&mut provider_args, input, exec_args)?;
    let mut full = Vec::with_capacity(1 + provider_args.len());
    full.push(provider_bin.display().to_string());
    full.extend(provider_args);
    Ok(full)
}

fn attach_dir_for(home_dir: &Path) -> PathBuf {
    home_dir.join("af-attach")
}

fn cleanup_stale_status_files(home_dir: &Path) {
    let dir = attach_dir_for(home_dir);
    let Ok(meta) = fs::symlink_metadata(&dir) else {
        return;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return;
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|s| s.to_str()) != Some("json") {
            continue;
        }
        if let Ok(entry_meta) = fs::symlink_metadata(&path)
            && !entry_meta.file_type().is_symlink()
            && entry_meta.is_file()
        {
            let _ = fs::remove_file(&path);
        }
    }
}

fn read_scope_status_file(path: &Path) -> Option<ScopeStatusLine> {
    let raw = fs::read_to_string(path).ok()?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let val: Value = serde_json::from_str(trimmed).ok()?;
    match val.get("scope").and_then(Value::as_str) {
        Some("admitted") => Some(ScopeStatusLine::Admitted),
        Some("refused") => {
            let code = val
                .get("code")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("refused")
                .to_string();
            Some(ScopeStatusLine::Refused(code))
        }
        _ => None,
    }
}

fn now_epoch_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_class_b_off_env(raw: Option<&str>) -> bool {
    raw.is_some_and(|v| v.trim() == "1")
}

fn class_b_is_off() -> bool {
    parse_class_b_off_env(std::env::var("AFDESK_B_OFF").ok().as_deref())
}

#[derive(Debug, Clone)]
struct BoardCardRef {
    project: String,
    card: String,
    card_state: String,
    host: Option<String>,
    request_id: Option<String>,
    origin: Option<String>,
}

fn collect_board_cards(board: &BoardSnapshot) -> BTreeMap<String, BoardCardRef> {
    let mut cards = BTreeMap::new();
    for project in &board.projects {
        for card in &project.cards {
            let Some(run_id) = card.run.as_deref() else {
                continue;
            };
            cards.insert(
                run_id.to_string(),
                BoardCardRef {
                    project: project.id.clone(),
                    card: card.key.clone(),
                    card_state: card.card_state.clone(),
                    host: card
                        .host
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string),
                    request_id: card.request_id.clone(),
                    origin: card.origin.clone(),
                },
            );
        }
    }
    cards
}

struct BoardRunMeta {
    composite_key: String,
    host: Option<String>,
    desired: Option<String>,
    card_state: String,
    fingerprint: ProgressFingerprint,
}

fn collect_board_run_meta(board: &BoardSnapshot) -> BTreeMap<String, BoardRunMeta> {
    let mut meta = BTreeMap::new();
    for project in &board.projects {
        let runs_by_id: BTreeMap<&str, _> =
            project.runs.iter().map(|r| (r.run.as_str(), r)).collect();
        for card in &project.cards {
            let Some(run_row) = card
                .run
                .as_deref()
                .and_then(|rid| runs_by_id.get(rid).copied())
            else {
                continue;
            };
            meta.insert(
                run_row.run.clone(),
                BoardRunMeta {
                    composite_key: format!("{}:{}", project.id, card.key),
                    host: card
                        .host
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string),
                    desired: run_row.desired.clone(),
                    card_state: card.card_state.clone(),
                    fingerprint: progress_fingerprint_for_card(card, run_row),
                },
            );
        }
    }
    meta
}

fn collect_existing_worktrees(board: &BoardSnapshot) -> BTreeSet<String> {
    let mut existing = BTreeSet::new();
    for project in &board.projects {
        for run in &project.runs {
            if let Some(wt) = run.worktree.as_deref().filter(|s| !s.is_empty())
                && Path::new(wt).is_dir()
            {
                existing.insert(wt.to_string());
            }
        }
    }
    existing
}

fn collect_board_runs(board: &BoardSnapshot) -> BTreeSet<String> {
    let mut runs = BTreeSet::new();
    for project in &board.projects {
        for run in &project.runs {
            runs.insert(run.run.clone());
        }
    }
    runs
}

fn spawn_pipe_logger<R>(
    reader: Option<R>,
    writer: Option<Arc<Mutex<CappedLogWriter>>>,
    tail: Option<Arc<Mutex<StderrTailBuffer>>>,
    session: Option<Arc<WorkerSessionSink>>,
) -> JoinHandle<()>
where
    R: tokio::io::AsyncRead + Unpin + Send + 'static,
{
    tokio::spawn(async move {
        let Some(r) = reader else {
            return;
        };
        let mut lines = BufReader::new(r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if let Some(ref sink) = session {
                sink.observe(&line).await;
            }
            let redacted = redact_sensitive_text_untruncated(&line);
            if let Some(ref w) = writer
                && let Ok(mut guard) = w.lock()
            {
                guard.write_pre_redacted_line(&redacted);
            }
            if let Some(ref t) = tail
                && let Ok(mut guard) = t.lock()
            {
                guard.push_redacted(&redacted);
            }
        }
    })
}

async fn send_sigterm_to_supervisor(pid: u32) {
    let _ = Command::new("kill")
        .args(["-TERM", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .await;
}

async fn terminate_owned_child_gracefully(
    child: &mut tokio::process::Child,
    counter: &AtomicU64,
) -> Option<i32> {
    if let Ok(Some(status)) = child.try_wait() {
        return status.code();
    }
    if let Some(pid) = child.id() {
        counter.fetch_add(1, Ordering::SeqCst);
        send_sigterm_to_supervisor(pid).await;
    }
    child.wait().await.ok().and_then(|s| s.code())
}

async fn drain_pipe_loggers(mut stdout_task: JoinHandle<()>, mut stderr_task: JoinHandle<()>) {
    let drain = async {
        let _ = (&mut stdout_task).await;
        let _ = (&mut stderr_task).await;
    };
    if tokio::time::timeout(PIPE_DRAIN_GRACE, drain).await.is_err() {
        stdout_task.abort();
        stderr_task.abort();
    }
}

async fn wait_for_stop(
    local_stop_rx: &mut watch::Receiver<bool>,
    shutdown_rx: &mut watch::Receiver<bool>,
) {
    tokio::select! {
        _ = local_stop_rx.wait_for(|v| *v) => {}
        _ = shutdown_rx.wait_for(|v| *v) => {}
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachRetryCleared {
    Backoff,
    Stalled,
}

impl AttachRetryCleared {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Backoff => "backoff",
            Self::Stalled => "stalled",
        }
    }
}

pub const ATTACH_FAILED_KIND: &str = "attach_failed";
pub const ATTACH_STALLED_KIND: &str = "attach_stalled";
pub const ATTACH_NEEDS_INTERACTIVE_KIND: &str = "attach_needs_interactive";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NeedsInteractiveCause {
    OwnerCap,
    UnattendedCap,
    SettingsUnreadable,
    ProjectSupervised,
}

impl AttachInner {
    fn latch_needs_interactive(&mut self, run_id: &str, now_ms: u64, cause: NeedsInteractiveCause) {
        self.needs_interactive_since_ms
            .entry(run_id.to_string())
            .or_insert(now_ms);
        self.needs_interactive_causes
            .entry(run_id.to_string())
            .or_insert(cause);
    }
}

impl NeedsInteractiveCause {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OwnerCap => "owner_cap",
            Self::UnattendedCap => "unattended_cap",
            Self::SettingsUnreadable => "settings_unreadable",
            Self::ProjectSupervised => "project_supervised",
        }
    }

    pub fn from_str_exact(raw: &str) -> Option<Self> {
        match raw.trim() {
            "owner_cap" => Some(Self::OwnerCap),
            "unattended_cap" => Some(Self::UnattendedCap),
            "settings_unreadable" => Some(Self::SettingsUnreadable),
            "project_supervised" => Some(Self::ProjectSupervised),
            _ => None,
        }
    }

    pub const fn next_actions(self) -> &'static [&'static str] {
        match self {
            Self::OwnerCap => &["raise_owner_cap", "continue_interactively_on_desktop"],
            Self::UnattendedCap => &["raise_unattended_cap", "continue_interactively_on_desktop"],
            Self::SettingsUnreadable => &["fix_settings_json", "continue_interactively_on_desktop"],
            Self::ProjectSupervised => &["continue_interactively_on_desktop"],
        }
    }
}

fn match_board_projects(
    projects: &[ProjectRecord],
    board_projects: &[(String, Option<String>)],
) -> (
    BTreeSet<String>,
    BTreeMap<String, af_protocol::policy::AutonomyLevel>,
) {
    use af_protocol::policy::AutonomyLevel;
    let mut project_kills = BTreeSet::new();
    let mut project_autonomies = BTreeMap::new();
    for (board_id, board_path) in board_projects {
        let board_canon = board_path
            .as_deref()
            .map(|bp| fs::canonicalize(bp).unwrap_or_else(|_| PathBuf::from(bp)));
        let mut matched_kill = false;
        let mut matched_autonomy = None;
        for p in projects {
            if p.archived_at.is_some() {
                continue;
            }
            let path_matches = board_canon.as_deref().is_some_and(|bc| {
                board_path.as_deref() == Some(p.path.as_str())
                    || fs::canonicalize(&p.path).unwrap_or_else(|_| PathBuf::from(&p.path)) == bc
            });
            if p.id == *board_id || path_matches {
                if p.kill_switch {
                    matched_kill = true;
                }
                if matched_autonomy.is_none() {
                    matched_autonomy = Some(
                        AutonomyLevel::from_str_lossy(p.autonomy.as_deref())
                            .unwrap_or(AutonomyLevel::Supervised),
                    );
                }
            }
        }
        if matched_kill {
            project_kills.insert(board_id.clone());
        }
        if let Some(level) = matched_autonomy {
            project_autonomies.insert(board_id.clone(), level);
        }
    }
    (project_kills, project_autonomies)
}

#[derive(Debug, Clone)]
struct NeedsInteractiveSnapshot {
    settings_readable: bool,
    owner_cap: af_protocol::policy::AutonomyLevel,
    unattended_cap: af_protocol::policy::AutonomyLevel,
    project_autonomies: BTreeMap<String, af_protocol::policy::AutonomyLevel>,
    pm_slice_ids: BTreeSet<String>,
    unattended_request_ids: BTreeSet<String>,
    recorded_causes: BTreeMap<String, NeedsInteractiveCause>,
}

fn classify_needs_interactive_cause(
    snapshot: &NeedsInteractiveSnapshot,
    project_id: &str,
    origin: Option<&str>,
    request_id: Option<&str>,
) -> NeedsInteractiveCause {
    use af_protocol::policy::AutonomyLevel;
    if let Some(cause) = request_id.and_then(|rid| snapshot.recorded_causes.get(rid).copied()) {
        return cause;
    }
    if !snapshot.settings_readable {
        return NeedsInteractiveCause::SettingsUnreadable;
    }
    let requested = snapshot
        .project_autonomies
        .get(project_id)
        .copied()
        .unwrap_or(AutonomyLevel::Supervised);
    let is_unattended = origin.is_some_and(|o| {
        o.starts_with("bot:")
            || o.starts_with("system:")
            || o.starts_with("session:")
            || o.starts_with("issue:")
    }) || origin
        .and_then(|o| o.strip_prefix("card:"))
        .is_some_and(|sid| snapshot.pm_slice_ids.contains(sid))
        || request_id.is_some_and(|rid| snapshot.unattended_request_ids.contains(rid));
    NeedsInteractiveCause::from_str_exact(crate::policy_shadow::compute_af_start_interactive_cause(
        snapshot.settings_readable,
        requested,
        snapshot.owner_cap,
        snapshot.unattended_cap,
        !is_unattended,
    ))
    .unwrap_or(NeedsInteractiveCause::ProjectSupervised)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachBlockedCard {
    pub project: String,
    pub card: String,
    pub run: String,
    pub code: String,
    pub needs_interactive_cause: Option<NeedsInteractiveCause>,
    pub until_ms: Option<u64>,
    pub count: Option<u32>,
    pub request_id: Option<String>,
    pub since_ms: Option<u64>,
    pub updated_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub stderr_tail: Option<String>,
    pub stalled_fingerprint: Option<ProgressFingerprint>,
}

impl AttachBlockedCard {
    pub fn inbox_kind(&self) -> Option<&'static str> {
        if self.code == AttachSkipReason::BackedOff.as_str() {
            Some(ATTACH_FAILED_KIND)
        } else if self.code == AttachSkipReason::Stalled.as_str() {
            Some(ATTACH_STALLED_KIND)
        } else if self.code == AttachSkipReason::NeedsInteractiveSession.as_str() {
            Some(ATTACH_NEEDS_INTERACTIVE_KIND)
        } else {
            None
        }
    }

    pub fn inbox_id(&self) -> Option<String> {
        self.inbox_kind()
            .map(|kind| format!("af:{}:{}:{kind}", self.project, self.card))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachReport {
    pub status: AttachStatus,
    pub blocked: Vec<AttachBlockedCard>,
}

fn unavailable_attach_status() -> AttachStatus {
    AttachStatus {
        running: false,
        host_id: None,
        reason: Some("attach_state_unavailable".to_string()),
        active_runs: Vec::new(),
        no_scope_runs: BTreeMap::new(),
        self_refusals: BTreeMap::new(),
        runs: BTreeMap::new(),
    }
}

fn blocked_cards(guard: &AttachInner, status: &AttachStatus) -> Vec<AttachBlockedCard> {
    let Some(host_id) = guard.host_id.as_deref() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (run_id, run_status) in &status.runs {
        let code = match run_status.state {
            RunAttachState::Failed => run_status.reason.clone(),
            RunAttachState::Stalled => Some(AttachSkipReason::Stalled.as_str().to_string()),
            RunAttachState::BackingOff => Some(AttachSkipReason::BackedOff.as_str().to_string()),
            RunAttachState::Idle | RunAttachState::Attached => None,
        };
        let Some(code) = code else {
            continue;
        };
        let Some(card) = guard.board_cards.get(run_id) else {
            continue;
        };
        if card.card_state != "IDLE" || card.host.as_deref() != Some(host_id) {
            continue;
        }
        let rec = guard.run_states.get(run_id);
        let (count, until_ms, since_ms, updated_ms, stalled_fingerprint, needs_interactive_cause) =
            match run_status.state {
                RunAttachState::BackingOff => (
                    Some(run_status.consecutive_fast_exits),
                    run_status.backoff_until_ms,
                    rec.and_then(|r| r.first_fast_exit_at_ms),
                    rec.and_then(|r| r.last_exit_at_ms),
                    None,
                    None,
                ),
                RunAttachState::Stalled => (
                    Some(run_status.consecutive_stalled_turns),
                    None,
                    rec.and_then(|r| r.stalled_at_ms),
                    rec.and_then(|r| r.stalled_at_ms),
                    rec.and_then(|r| r.stalled_fingerprint.clone()),
                    None,
                ),
                RunAttachState::Failed
                    if code == AttachSkipReason::NeedsInteractiveSession.as_str() =>
                {
                    let since_ms = guard.needs_interactive_since_ms.get(run_id).copied();
                    let cause = guard
                        .needs_interactive_causes
                        .get(run_id)
                        .copied()
                        .unwrap_or(NeedsInteractiveCause::ProjectSupervised);
                    (None, None, since_ms, since_ms, None, Some(cause))
                }
                _ => (None, None, None, None, None, None),
            };
        out.push(AttachBlockedCard {
            project: card.project.clone(),
            card: card.card.clone(),
            run: run_id.clone(),
            code,
            needs_interactive_cause,
            until_ms,
            count,
            request_id: card.request_id.clone(),
            since_ms,
            updated_ms,
            exit_code: run_status.last_exit_code,
            stderr_tail: run_status.last_stderr_tail.clone(),
            stalled_fingerprint,
        });
    }
    out.sort_by(|a, b| {
        (a.project.as_str(), a.card.as_str(), a.run.as_str()).cmp(&(
            b.project.as_str(),
            b.card.as_str(),
            b.run.as_str(),
        ))
    });
    out
}

pub fn epoch_ms_to_rfc3339(ms: u64) -> Option<String> {
    let ms = i64::try_from(ms).ok()?;
    chrono::DateTime::<chrono::Utc>::from_timestamp_millis(ms).map(|dt| dt.to_rfc3339())
}

pub fn attach_contract_json(supervisor: Option<&AfAttachSupervisor>) -> Value {
    let Some(supervisor) = supervisor else {
        return json!({
            "running": false,
            "host_id": null,
            "reason": "not_started",
            "active_runs": [],
            "blocked": [],
        });
    };
    let report = supervisor.attach_report();
    let blocked: Vec<Value> = report
        .blocked
        .iter()
        .map(|card| {
            json!({
                "project": card.project,
                "card": card.card,
                "run": card.run,
                "code": card.code,
                "until": card.until_ms.and_then(epoch_ms_to_rfc3339),
                "count": card.count,
                "inbox_id": card.inbox_id(),
            })
        })
        .collect();
    json!({
        "running": report.status.running,
        "host_id": report.status.host_id,
        "reason": report.status.reason,
        "active_runs": report.status.active_runs,
        "blocked": blocked,
    })
}

fn canonical_or_raw_path(raw: &str) -> PathBuf {
    let path = Path::new(raw);
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn find_attach_project<'a>(
    projects: &'a [ProjectRecord],
    project_id: &str,
    project_path: Option<&str>,
) -> Option<&'a ProjectRecord> {
    if let Some(proj) = projects.iter().find(|p| p.id == project_id) {
        return proj.archived_at.is_none().then_some(proj);
    }
    let path = project_path.map(str::trim).filter(|p| !p.is_empty())?;
    let target = canonical_or_raw_path(path);
    let mut matches = projects
        .iter()
        .filter(|p| p.archived_at.is_none() && canonical_or_raw_path(p.path.trim()) == target);
    let proj = matches.next()?;
    matches.next().is_none().then_some(proj)
}

pub fn resolve_project_no_comment_policy_from_db(
    db: &DeskDb,
    project_id: &str,
    project_path: Option<&str>,
) -> bool {
    resolve_attach_project_flag(db, project_id, project_path, |proj| proj.no_comment_policy)
}

fn resolve_attach_project_flag(
    db: &DeskDb,
    project_id: &str,
    project_path: Option<&str>,
    flag: fn(&ProjectRecord) -> bool,
) -> bool {
    if let Ok(proj) = db.get_project(project_id) {
        return proj.archived_at.is_none() && flag(&proj);
    }
    db.list_projects(false)
        .ok()
        .and_then(|projects| find_attach_project(&projects, project_id, project_path).map(flag))
        .unwrap_or(false)
}

pub struct AfAttachSupervisor {
    home_dir: PathBuf,
    db: Option<Arc<DeskDb>>,
    host_mode: HostModeHandle,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    shutdown_rx: watch::Receiver<bool>,
    local_stop_tx: watch::Sender<bool>,
    config: AfAttachConfig,
    limits: Mutex<AttachLimits>,
    changes: watch::Sender<u64>,
    conflicts: Arc<ConflictInbox>,
    wake: Arc<Notify>,
    tick_lock: tokio::sync::Mutex<()>,
    queue: QueueStarter,
    orchestration: Option<OrchestrationRuntime>,
    shutting_down: AtomicBool,
    term_signals_sent: AtomicU64,
    inner: Mutex<AttachInner>,
    #[cfg(test)]
    after_watcher_spawn_hook: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl AfAttachSupervisor {
    pub fn new(
        home_dir: PathBuf,
        host_mode: HostModeHandle,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        shutdown_rx: watch::Receiver<bool>,
        config: AfAttachConfig,
    ) -> Arc<Self> {
        Self::new_with_db(
            home_dir,
            host_mode,
            publish_credential,
            shutdown_rx,
            config,
            None,
            None,
        )
    }

    pub fn new_with_db(
        home_dir: PathBuf,
        host_mode: HostModeHandle,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        shutdown_rx: watch::Receiver<bool>,
        config: AfAttachConfig,
        db: Option<Arc<DeskDb>>,
        orchestration: Option<OrchestrationRuntime>,
    ) -> Arc<Self> {
        if host_mode.current_mode() == HostMode::Normal {
            cleanup_stale_status_files(&home_dir);
        }
        let (local_stop_tx, _) = watch::channel(false);
        let (changes, _) = watch::channel(0u64);
        let limits = Mutex::new(AttachLimits::from_host_settings(&home_dir));
        Arc::new(Self {
            home_dir,
            db,
            host_mode,
            publish_credential,
            shutdown_rx,
            local_stop_tx,
            config,
            limits,
            conflicts: Arc::new(ConflictInbox::new(changes.clone())),
            changes,
            wake: Arc::new(Notify::new()),
            tick_lock: tokio::sync::Mutex::new(()),
            queue: QueueStarter::default(),
            orchestration,
            shutting_down: AtomicBool::new(false),
            term_signals_sent: AtomicU64::new(0),
            inner: Mutex::new(AttachInner::default()),
            #[cfg(test)]
            after_watcher_spawn_hook: Mutex::new(None),
        })
    }

    #[cfg(test)]
    fn set_after_watcher_spawn_hook(&self, hook: Option<Arc<dyn Fn() + Send + Sync>>) {
        if let Ok(mut guard) = self.after_watcher_spawn_hook.lock() {
            *guard = hook;
        }
    }

    pub fn term_signals_sent(&self) -> u64 {
        self.term_signals_sent.load(Ordering::SeqCst)
    }

    async fn resolve_no_comment_policy(
        &self,
        project_id: &str,
        project_path: Option<&str>,
    ) -> bool {
        let Some(db) = self.db.clone() else {
            return false;
        };
        let pid = project_id.to_string();
        let ppath = project_path.map(ToString::to_string);
        tokio::task::spawn_blocking(move || {
            resolve_project_no_comment_policy_from_db(&db, &pid, ppath.as_deref())
        })
        .await
        .unwrap_or(false)
    }

    async fn resolve_agent_ci_env(&self, project_id: &str, project_path: Option<&str>) -> bool {
        let Some(db) = self.db.clone() else {
            return false;
        };
        let pid = project_id.to_string();
        let ppath = project_path.map(ToString::to_string);
        tokio::task::spawn_blocking(move || {
            resolve_attach_project_flag(&db, &pid, ppath.as_deref(), |proj| proj.agent_ci_env)
        })
        .await
        .unwrap_or(false)
    }

    async fn resolve_project_id(&self, project_id: &str, project_path: Option<&str>) -> String {
        let Some(db) = self.db.clone() else {
            return project_id.to_string();
        };
        let pid = project_id.to_string();
        let ppath = project_path.map(ToString::to_string);
        tokio::task::spawn_blocking(move || {
            if let Ok(proj) = db.get_project(&pid)
                && proj.archived_at.is_none()
            {
                return proj.id;
            }
            db.list_projects(false)
                .ok()
                .and_then(|projects| {
                    find_attach_project(&projects, &pid, ppath.as_deref()).map(|p| p.id.clone())
                })
                .unwrap_or(pid)
        })
        .await
        .unwrap_or_else(|_| project_id.to_string())
    }

    async fn resolve_tick_context(
        &self,
        board_projects: Vec<(String, Option<String>)>,
        card_slice_ids: Vec<String>,
        card_request_ids: Vec<String>,
    ) -> (bool, bool, BTreeSet<String>, NeedsInteractiveSnapshot) {
        use af_protocol::policy::AutonomyLevel;
        let home_dir = self.home_dir.clone();
        let db = self.db.clone();
        tokio::task::spawn_blocking(move || {
            let (settings_readable, owner_cap, unattended_cap, mut global_kill) =
                match try_read_settings_json(&home_dir) {
                    Ok(settings) => (
                        true,
                        crate::policy_shadow::read_owner_cap_level(&settings),
                        crate::policy_shadow::read_unattended_cap_level(&settings),
                        settings
                            .get("factory")
                            .and_then(|f| f.get("killSwitch"))
                            .and_then(Value::as_bool)
                            .unwrap_or(false),
                    ),
                    Err(_) => (
                        false,
                        AutonomyLevel::Supervised,
                        AutonomyLevel::Supervised,
                        true,
                    ),
                };
            let mut estop_active = false;
            let mut project_kills = BTreeSet::new();
            let mut project_autonomies = BTreeMap::new();
            let mut pm_slice_ids = BTreeSet::new();
            let mut unattended_request_ids = BTreeSet::new();
            let mut recorded_causes = BTreeMap::new();
            if let Some(db) = db {
                estop_active = match db.get_estop_state() {
                    Ok((active, _, _)) => active,
                    Err(_) => true,
                };
                match db.list_projects(true) {
                    Ok(projects) => {
                        let (kills, autonomies) = match_board_projects(&projects, &board_projects);
                        project_kills = kills;
                        project_autonomies = autonomies;
                    }
                    Err(_) => {
                        global_kill = true;
                    }
                }
                for sid in card_slice_ids {
                    if db.get_pm_swarm_slice(&sid).ok().flatten().is_some() {
                        pm_slice_ids.insert(sid);
                    }
                }
                let (actors, causes) =
                    crate::policy_shadow::list_af_start_flags_db(&db, &card_request_ids);
                for (rid, actor) in actors {
                    if !crate::policy_shadow::TurnProvenance::for_actor(&actor).attended {
                        unattended_request_ids.insert(rid);
                    }
                }
                for (rid, raw_cause) in causes {
                    if let Some(cause) = NeedsInteractiveCause::from_str_exact(&raw_cause) {
                        recorded_causes.insert(rid, cause);
                    }
                }
            }
            (
                estop_active,
                global_kill,
                project_kills,
                NeedsInteractiveSnapshot {
                    settings_readable,
                    owner_cap,
                    unattended_cap,
                    project_autonomies,
                    pm_slice_ids,
                    unattended_request_ids,
                    recorded_causes,
                },
            )
        })
        .await
        .unwrap_or_else(|_| {
            (
                true,
                true,
                BTreeSet::new(),
                NeedsInteractiveSnapshot {
                    settings_readable: false,
                    owner_cap: AutonomyLevel::Supervised,
                    unattended_cap: AutonomyLevel::Supervised,
                    project_autonomies: BTreeMap::new(),
                    pm_slice_ids: BTreeSet::new(),
                    unattended_request_ids: BTreeSet::new(),
                    recorded_causes: BTreeMap::new(),
                },
            )
        })
    }

    pub fn now_ms(&self) -> u64 {
        self.config.clock.now_ms()
    }

    pub fn is_class_b_off(&self) -> bool {
        self.config
            .class_b_off_override
            .unwrap_or_else(class_b_is_off)
    }

    fn take_over_db(&self) -> Option<&Arc<DeskDb>> {
        self.db
            .as_ref()
            .filter(|_| !self.is_class_b_off() && !crate::mcp_schema_compat::is_class_b_disabled())
    }

    fn limits(&self) -> AttachLimits {
        self.limits
            .lock()
            .map(|guard| *guard)
            .unwrap_or_else(|_| AttachLimits::from_settings(AfAttachSettingsData::default()))
    }

    fn refresh_limits(&self) {
        let fresh = AttachLimits::from_host_settings(&self.home_dir);
        if let Ok(mut guard) = self.limits.lock() {
            *guard = fresh;
        }
    }

    fn is_backoff_enabled(&self, b_off: bool) -> bool {
        let limits = self.limits();
        !b_off
            && limits.fast_exit_threshold_ms > 0
            && limits.max_fast_exits > 0
            && limits.backoff_ms > 0
    }

    fn is_stall_cap_enabled(&self, b_off: bool) -> bool {
        !b_off && self.limits().max_stall_turns > 0
    }

    fn record_admitted(&self, run_id: &str, admitted_at_ms: u64) {
        if let Ok(mut guard) = self.inner.lock()
            && let Some(rec) = guard.run_states.get_mut(run_id)
            && rec.admitted_at_ms.is_none()
        {
            rec.admitted_at_ms = Some(admitted_at_ms);
            rec.total_attaches = rec.total_attaches.saturating_add(1);
        }
    }

    fn record_worker_exit(
        &self,
        guard: &mut AttachInner,
        run_id: &str,
        admitted_at_ms: u64,
        exited_at_ms: u64,
        exit_code: Option<i32>,
        stderr_tail: Option<String>,
    ) {
        let b_off = self.is_class_b_off();
        let backoff_enabled = self.is_backoff_enabled(b_off);
        let stall_enabled = self.is_stall_cap_enabled(b_off);
        let limits = self.limits();
        let Some(rec) = guard.run_states.get_mut(run_id) else {
            return;
        };
        rec.admitted_at_ms = None;
        let attached_fp = rec.attached_fingerprint.take();
        let elapsed_ms = exited_at_ms.saturating_sub(admitted_at_ms);
        let is_fast_exit =
            limits.fast_exit_threshold_ms > 0 && elapsed_ms <= limits.fast_exit_threshold_ms;
        if backoff_enabled {
            if is_fast_exit {
                rec.consecutive_fast_exits = rec.consecutive_fast_exits.saturating_add(1);
                rec.first_fast_exit_at_ms.get_or_insert(exited_at_ms);
                rec.last_exit_at_ms = Some(exited_at_ms);
                rec.last_exit_code = exit_code;
                rec.last_stderr_tail = stderr_tail;
                if rec.consecutive_fast_exits >= limits.max_fast_exits {
                    rec.backoff_until_ms = Some(exited_at_ms.saturating_add(limits.backoff_ms));
                }
            } else {
                rec.clear_fast_exit_state();
            }
        } else {
            rec.clear_fast_exit_state();
        }
        if stall_enabled {
            if backoff_enabled && is_fast_exit {
                rec.pending_exit_fingerprint = None;
            } else {
                rec.pending_exit_fingerprint = attached_fp;
            }
        } else {
            rec.clear_stall_state();
        }
    }

    fn reconcile_run_states(
        &self,
        guard: &mut AttachInner,
        board_meta: &BTreeMap<String, BoardRunMeta>,
        host_id: &str,
        now_ms: u64,
        b_off: bool,
    ) {
        let backoff_enabled = self.is_backoff_enabled(b_off);
        let stall_enabled = self.is_stall_cap_enabled(b_off);
        let limits = self.limits();
        let live_keys: BTreeSet<String> = guard.live_children.keys().cloned().collect();
        guard.run_states.retain(|run_id, _| {
            if live_keys.contains(run_id) {
                return true;
            }
            let Some(meta) = board_meta.get(run_id) else {
                return false;
            };
            meta.host.as_deref() == Some(host_id)
                && meta.desired.as_deref().is_none_or(|d| d == "live")
                && matches!(meta.card_state.as_str(), "IDLE" | "WORKING")
        });

        for (run_id, rec) in &mut guard.run_states {
            let is_live = live_keys.contains(run_id);
            if let Some(meta) = board_meta.get(run_id) {
                rec.composite_key = meta.composite_key.clone();
            }
            if !backoff_enabled {
                rec.clear_fast_exit_state();
            } else {
                if is_live
                    && let Some(admitted_at_ms) = rec.admitted_at_ms
                    && now_ms.saturating_sub(admitted_at_ms) > limits.fast_exit_threshold_ms
                {
                    rec.clear_fast_exit_state();
                }
                if rec.backoff_until_ms.is_some_and(|until| until <= now_ms) {
                    rec.backoff_until_ms = None;
                }
            }

            if !stall_enabled {
                rec.clear_stall_state();
                continue;
            }
            if is_live {
                continue;
            }
            let Some(meta) = board_meta.get(run_id) else {
                continue;
            };
            if meta.card_state == "WORKING" {
                continue;
            }
            if let Some(prev_fp) = rec.pending_exit_fingerprint.take() {
                if meta.fingerprint == prev_fp {
                    rec.consecutive_stalled_turns = rec.consecutive_stalled_turns.saturating_add(1);
                    if rec.consecutive_stalled_turns >= limits.max_stall_turns {
                        if !rec.stalled {
                            rec.stalled_at_ms = Some(now_ms);
                        }
                        rec.stalled = true;
                        rec.stalled_fingerprint = Some(meta.fingerprint.clone());
                    }
                } else {
                    rec.clear_stall_state();
                }
            } else if rec.stalled
                && rec
                    .stalled_fingerprint
                    .as_ref()
                    .is_some_and(|sfp| *sfp != meta.fingerprint)
            {
                rec.clear_stall_state();
            }
        }
    }

    fn build_run_statuses(
        &self,
        guard: &AttachInner,
        now_ms: u64,
        b_off: bool,
    ) -> BTreeMap<String, RunAttachStatus> {
        let mut run_ids = BTreeSet::new();
        run_ids.extend(guard.live_children.keys().cloned());
        run_ids.extend(guard.no_scope_runs.keys().cloned());
        run_ids.extend(guard.run_self_refusals.keys().cloned());
        run_ids.extend(guard.run_states.keys().cloned());

        let backoff_enabled = self.is_backoff_enabled(b_off);
        let stall_enabled = self.is_stall_cap_enabled(b_off);
        let mut out = BTreeMap::new();
        for run_id in run_ids {
            let rec = guard.run_states.get(&run_id);
            let consecutive_fast_exits = if backoff_enabled {
                rec.map_or(0, |r| r.consecutive_fast_exits)
            } else {
                0
            };
            let consecutive_stalled_turns = if stall_enabled {
                rec.map_or(0, |r| r.consecutive_stalled_turns)
            } else {
                0
            };
            let total_attaches = rec.map_or(0, |r| r.total_attaches);
            let backoff_until_ms = backoff_enabled
                .then(|| {
                    rec.and_then(|r| r.backoff_until_ms)
                        .filter(|until| now_ms < *until)
                })
                .flatten();
            let last_exit_code = backoff_enabled
                .then(|| rec.and_then(|r| r.last_exit_code))
                .flatten();
            let last_stderr_tail = backoff_enabled
                .then(|| rec.and_then(|r| r.last_stderr_tail.clone()))
                .flatten();

            let (state, reason) = if guard.live_children.contains_key(&run_id) {
                (RunAttachState::Attached, None)
            } else if guard.no_scope_runs.contains_key(&run_id) {
                (RunAttachState::Failed, Some("no_scope".to_string()))
            } else if let Some(refusal) = guard.run_self_refusals.get(&run_id) {
                (RunAttachState::Failed, Some(refusal.clone()))
            } else if stall_enabled && rec.is_some_and(|r| r.stalled) {
                (RunAttachState::Stalled, Some("attach_stalled".to_string()))
            } else if backoff_until_ms.is_some() {
                (
                    RunAttachState::BackingOff,
                    Some("attach_failed".to_string()),
                )
            } else {
                (RunAttachState::Idle, None)
            };

            out.insert(
                run_id,
                RunAttachStatus {
                    state,
                    reason,
                    consecutive_fast_exits,
                    consecutive_stalled_turns,
                    total_attaches,
                    backoff_until_ms,
                    last_exit_code,
                    last_stderr_tail,
                },
            );
        }
        out
    }

    pub fn conflicts(&self) -> &ConflictInbox {
        &self.conflicts
    }

    pub fn spawn_loop(self: &Arc<Self>) {
        let conflict_watch = spawn_conflict_watch(
            Arc::clone(&self.conflicts),
            self.home_dir.clone(),
            self.host_mode.clone(),
            self.shutdown_rx.clone(),
            self.local_stop_tx.subscribe(),
        );
        let supervisor = Arc::clone(self);
        let mut shutdown_rx = self.shutdown_rx.clone();
        let mut local_stop_rx = self.local_stop_tx.subscribe();
        let wake = Arc::clone(&self.wake);
        let poll_interval = self.config.poll_interval;
        let handle = tokio::spawn(async move {
            let mut ticker = tokio::time::interval(poll_interval);
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            ticker.tick().await;
            loop {
                if supervisor.is_stopping(&shutdown_rx) {
                    break;
                }
                tokio::select! {
                    _ = ticker.tick() => {
                        if supervisor.is_stopping(&shutdown_rx) {
                            break;
                        }
                        let _ = supervisor.tick_once().await;
                    }
                    _ = wake.notified() => {
                        if supervisor.is_stopping(&shutdown_rx) {
                            break;
                        }
                        let _ = supervisor.tick_once().await;
                    }
                    _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                        break;
                    }
                }
            }
        });
        if let Ok(mut guard) = self.inner.lock() {
            guard.loop_handle = Some(handle);
            guard.conflict_watch_handle = Some(conflict_watch);
        }
    }

    pub fn notify_start(&self, cwd: Option<&Path>, host_id: Option<&str>) {
        if self.shutting_down.load(Ordering::SeqCst) {
            return;
        }
        if let Ok(mut guard) = self.inner.lock() {
            if let Some(dir) = cwd {
                guard.pending_wake_cwd = Some(dir.to_path_buf());
            }
            if let Some(id) = host_id.map(str::trim).filter(|s| !s.is_empty()) {
                guard.pending_wake_host_id = Some(id.to_string());
            }
        }
        self.wake.notify_one();
    }

    pub fn attach_status(&self) -> AttachStatus {
        self.attach_status_at(self.now_ms())
    }

    pub fn attach_status_at(&self, now_ms: u64) -> AttachStatus {
        match self.inner.lock() {
            Ok(guard) => self.status_from_guard(&guard, now_ms),
            Err(_) => unavailable_attach_status(),
        }
    }

    fn status_from_guard(&self, guard: &AttachInner, now_ms: u64) -> AttachStatus {
        let mode_normal = self.host_mode.current_mode() == HostMode::Normal;
        let running = mode_normal
            && !self.shutting_down.load(Ordering::SeqCst)
            && !*self.shutdown_rx.borrow();
        let reason = if !mode_normal {
            Some("host_not_normal".to_string())
        } else {
            guard.reason.clone()
        };
        let b_off = self.is_class_b_off();
        let runs = self.build_run_statuses(guard, now_ms, b_off);
        AttachStatus {
            running,
            host_id: guard.host_id.clone(),
            reason,
            active_runs: guard.live_children.keys().cloned().collect(),
            no_scope_runs: guard.no_scope_runs.clone(),
            self_refusals: guard.self_refusals.clone(),
            runs,
        }
    }

    pub fn attach_report(&self) -> AttachReport {
        self.attach_report_at(self.now_ms())
    }

    pub fn settled_run_block(&self, run: &str) -> Option<Option<String>> {
        let now_ms = self.now_ms();
        let guard = self.inner.lock().ok()?;
        if !guard.decisions_settled {
            return None;
        }
        let status = self.status_from_guard(&guard, now_ms);
        Some(
            blocked_cards(&guard, &status)
                .into_iter()
                .find(|card| card.run == run)
                .map(|card| card.code)
                .or_else(|| {
                    guard
                        .run_skips
                        .get(run)
                        .map(|reason| reason.as_str().to_string())
                }),
        )
    }

    pub fn attach_report_at(&self, now_ms: u64) -> AttachReport {
        let Ok(guard) = self.inner.lock() else {
            return AttachReport {
                status: unavailable_attach_status(),
                blocked: Vec::new(),
            };
        };
        let status = self.status_from_guard(&guard, now_ms);
        let blocked = blocked_cards(&guard, &status);
        AttachReport { status, blocked }
    }

    pub fn retry_card(&self, project: &str, card: &str) -> Vec<AttachRetryCleared> {
        let now_ms = self.now_ms();
        let b_off = self.is_class_b_off();
        let backoff_enabled = self.is_backoff_enabled(b_off);
        let stall_enabled = self.is_stall_cap_enabled(b_off);
        let mut cleared = Vec::new();
        if let Ok(mut guard) = self.inner.lock() {
            let run_id = guard
                .board_cards
                .iter()
                .find(|(_, c)| c.project == project && c.card == card)
                .map(|(run_id, _)| run_id.clone());
            if let Some(rec) = run_id.and_then(|run_id| guard.run_states.get_mut(&run_id)) {
                if backoff_enabled && rec.backoff_until_ms.is_some_and(|until| now_ms < until) {
                    cleared.push(AttachRetryCleared::Backoff);
                }
                if stall_enabled && rec.stalled {
                    cleared.push(AttachRetryCleared::Stalled);
                }
                rec.clear_fast_exit_state();
                rec.clear_stall_state();
            }
        }
        self.mark_changed();
        self.wake.notify_one();
        cleared
    }

    pub fn subscribe_changes(&self) -> watch::Receiver<u64> {
        self.changes.subscribe()
    }

    fn mark_changed(&self) {
        self.changes.send_modify(|v| *v = v.wrapping_add(1));
    }

    pub async fn tick_once(self: &Arc<Self>) -> AttachTickReport {
        self.tick_once_at(self.now_ms()).await
    }

    pub async fn tick_once_at(self: &Arc<Self>, now_ms: u64) -> AttachTickReport {
        let report = self.run_tick_at(now_ms).await;
        self.mark_changed();
        report
    }

    async fn run_tick_at(self: &Arc<Self>, now_ms: u64) -> AttachTickReport {
        let Ok(_tick_guard) = self.tick_lock.try_lock() else {
            return AttachTickReport::default();
        };
        if self.host_mode.current_mode() != HostMode::Normal || self.is_stopping(&self.shutdown_rx)
        {
            return AttachTickReport::default();
        }
        self.refresh_limits();

        let (probe_cwd, hinted_host_id) = self
            .inner
            .lock()
            .ok()
            .map(|mut g| {
                (
                    g.pending_wake_cwd
                        .take()
                        .filter(|p| p.is_dir())
                        .unwrap_or_else(|| self.home_dir.clone()),
                    g.pending_wake_host_id.take(),
                )
            })
            .unwrap_or_else(|| (self.home_dir.clone(), None));

        let mut local_stop_rx = self.local_stop_tx.subscribe();
        let mut shutdown_rx = self.shutdown_rx.clone();

        let host_id = match hinted_host_id {
            Some(id) => id,
            None => {
                let id_opt = tokio::select! {
                    res = desk_host_id(
                        &self.home_dir,
                        &probe_cwd,
                        self.publish_credential.as_deref(),
                    ) => res,
                    _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                        return AttachTickReport::default();
                    }
                };
                let Some(id) = id_opt else {
                    if let Ok(mut guard) = self.inner.lock() {
                        guard.reason = Some("host_id_unavailable".to_string());
                    }
                    return AttachTickReport::default();
                };
                id
            }
        };

        if let Ok(mut guard) = self.inner.lock() {
            guard.host_id = Some(host_id.clone());
            if guard.reason.as_deref() == Some("host_id_unavailable") {
                guard.reason = None;
            }
        }

        let board_argv = vec![
            "status".to_string(),
            "--all".to_string(),
            "--board".to_string(),
        ];
        let board_res = tokio::select! {
            res = invoke_af_with_options(AfInvokeOptions {
                home_dir: &self.home_dir,
                cwd: &probe_cwd,
                argv: &board_argv,
                kind: AfCallKind::Read,
                human: false,
                timeout_override: None,
                kill_grace_override: None,
                state_root_override: None,
                publish_credential: self.publish_credential.as_deref(),
            }) => res,
            _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                return AttachTickReport::default();
            }
        };
        let Ok(board_out) = board_res else {
            return AttachTickReport::default();
        };
        if board_out.timed_out || board_out.code != Some(0) {
            return AttachTickReport::default();
        }
        let Ok(board) = parse_all_board_snapshot(&board_out.stdout) else {
            return AttachTickReport::default();
        };
        self.queue.spawn_round(QueueRound {
            all_board: board_out.stdout,
            host_id: host_id.clone(),
            home_dir: self.home_dir.clone(),
            db: self.db.clone(),
            orchestration: self.orchestration.clone(),
            host_mode: self.host_mode.clone(),
            publish_credential: self.publish_credential.clone(),
            stops: [self.shutdown_rx.clone(), self.local_stop_tx.subscribe()],
            wake: Arc::clone(&self.wake),
        });

        let present_runs = collect_board_runs(&board);
        let existing_worktrees = collect_existing_worktrees(&board);
        let board_meta = collect_board_run_meta(&board);
        let board_cards = collect_board_cards(&board);
        let b_off = self.is_class_b_off();
        let project_hints: Vec<(String, Option<String>)> = board
            .projects
            .iter()
            .map(|p| (p.id.clone(), p.path.clone()))
            .collect();
        let card_slice_ids: Vec<String> = board_cards
            .values()
            .filter_map(|c| {
                c.origin
                    .as_deref()
                    .and_then(|o| o.strip_prefix("card:"))
                    .map(ToString::to_string)
            })
            .collect();
        let card_request_ids: Vec<String> = board_cards
            .values()
            .filter_map(|c| c.request_id.clone())
            .collect();
        let (
            estop_active,
            global_factory_kill_switch,
            project_factory_kill_switches,
            needs_interactive_snapshot,
        ) = self
            .resolve_tick_context(project_hints, card_slice_ids, card_request_ids)
            .await;

        let finished_workers = match self.take_over_db() {
            Some(db) => finished_workers(db, idle_owner_keys(&board)).await,
            None => BTreeSet::new(),
        };

        let local = {
            let Ok(mut guard) = self.inner.lock() else {
                return AttachTickReport::default();
            };
            guard
                .no_scope_runs
                .retain(|run, _| present_runs.contains(run));
            guard.self_refusals.clear();
            guard.run_self_refusals.clear();
            guard.run_skips.clear();
            guard.decisions_settled = false;
            guard.board_cards = board_cards;
            self.reconcile_run_states(&mut guard, &board_meta, &host_id, now_ms, b_off);
            let stalled_runs = guard
                .run_states
                .iter()
                .filter(|(_, rec)| rec.stalled)
                .map(|(run_id, _)| run_id.clone())
                .collect();
            let backoff_until_ms = guard
                .run_states
                .values()
                .filter_map(|rec| {
                    rec.backoff_until_ms
                        .map(|until| (rec.composite_key.clone(), until))
                })
                .collect();
            LocalAttachState {
                live_runs: guard.live_children.keys().cloned().collect(),
                no_scope_runs: guard.no_scope_runs.keys().cloned().collect(),
                stalled_runs,
                existing_worktrees,
                backoff_until_ms,
                b_off,
                estop_active,
                global_factory_kill_switch,
                project_factory_kill_switches,
                finished_workers,
            }
        };

        let decisions = plan_attach(&board, &host_id, &local, now_ms);
        let mut report = AttachTickReport::default();
        let mut cut_short = false;

        for decision in decisions {
            if self.host_mode.current_mode() != HostMode::Normal
                || self.is_stopping(&self.shutdown_rx)
            {
                cut_short = true;
                break;
            }
            match decision {
                AttachDecision::Skip {
                    project_id,
                    card_key,
                    run,
                    reason,
                } => {
                    let key = format!("{project_id}:{card_key}");
                    if matches!(
                        reason,
                        AttachSkipReason::UnsupportedProvider
                            | AttachSkipReason::NeedsInteractiveSession
                    ) && let Ok(mut guard) = self.inner.lock()
                    {
                        guard
                            .self_refusals
                            .insert(key.clone(), reason.as_str().to_string());
                        if let Some(run_id) = run {
                            if reason == AttachSkipReason::NeedsInteractiveSession {
                                let (origin, req_id) = guard
                                    .board_cards
                                    .get(&run_id)
                                    .map(|c| (c.origin.as_deref(), c.request_id.as_deref()))
                                    .unwrap_or((None, None));
                                let cause = classify_needs_interactive_cause(
                                    &needs_interactive_snapshot,
                                    &project_id,
                                    origin,
                                    req_id,
                                );
                                guard.latch_needs_interactive(&run_id, now_ms, cause);
                            }
                            guard
                                .run_self_refusals
                                .insert(run_id, reason.as_str().to_string());
                        }
                    } else if matches!(
                        reason,
                        AttachSkipReason::MissingWorktree
                            | AttachSkipReason::OtherHost
                            | AttachSkipReason::NoHost
                    ) && let Some(run_id) = run
                        && let Ok(mut guard) = self.inner.lock()
                    {
                        guard.run_skips.insert(run_id, reason);
                    }
                    report.skipped.push((key, reason.as_str().to_string()));
                }
                AttachDecision::Attach(target) => {
                    self.attach_target(*target, &mut report).await;
                }
            }
        }

        if !cut_short && let Ok(mut guard) = self.inner.lock() {
            let needs_interactive = AttachSkipReason::NeedsInteractiveSession.as_str();
            let AttachInner {
                run_self_refusals,
                needs_interactive_since_ms,
                needs_interactive_causes,
                decisions_settled,
                ..
            } = &mut *guard;
            needs_interactive_since_ms.retain(|run_id, _| {
                run_self_refusals.get(run_id).map(String::as_str) == Some(needs_interactive)
            });
            needs_interactive_causes.retain(|run_id, _| {
                run_self_refusals.get(run_id).map(String::as_str) == Some(needs_interactive)
            });
            *decisions_settled = true;
        }

        report
    }

    async fn attach_target(
        self: &Arc<Self>,
        mut target: AttachTarget,
        report: &mut AttachTickReport,
    ) {
        let card_composite = format!("{}:{}", target.project_id, target.card_key);
        let worktree_path = Path::new(&target.worktree);
        let provider_bin = match resolve_locked_provider_executable_for_cwd(
            &self.home_dir,
            worktree_path,
            None,
            self.publish_credential.as_deref(),
            target.provider,
        )
        .await
        {
            Ok(path) => path,
            Err(_) => {
                if let Ok(mut guard) = self.inner.lock() {
                    guard
                        .self_refusals
                        .insert(card_composite.clone(), "provider_not_locked".to_string());
                    guard
                        .run_self_refusals
                        .insert(target.run.clone(), "provider_not_locked".to_string());
                }
                report
                    .skipped
                    .push((card_composite, "provider_not_locked".to_string()));
                return;
            }
        };

        let no_comment_policy = self
            .resolve_no_comment_policy(&target.project_id, target.project_path.as_deref())
            .await;

        let worker_argv = |prompt: &str| {
            build_headless_worker_argv_with_prompt(
                &provider_bin,
                target.provider,
                &target.exec_args,
                worktree_path,
                no_comment_policy,
                prompt,
            )
        };
        let mut argv = match worker_argv(ATTACH_FIRST_INPUT) {
            Ok(argv) => argv,
            Err(reason) => {
                if let Ok(mut guard) = self.inner.lock() {
                    guard
                        .self_refusals
                        .insert(card_composite.clone(), reason.to_string());
                    guard
                        .run_self_refusals
                        .insert(target.run.clone(), reason.to_string());
                }
                report.skipped.push((card_composite, reason.to_string()));
                return;
            }
        };

        if self.is_stopping(&self.shutdown_rx) {
            return;
        }

        let attach_dir = attach_dir_for(&self.home_dir);
        if fs::create_dir_all(&attach_dir).is_err() {
            return;
        }
        let handover = match self.take_over_db() {
            Some(_) => {
                TakeOverCall {
                    home_dir: &self.home_dir,
                    attach_dir: &attach_dir,
                    publish_credential: self.publish_credential.as_deref(),
                }
                .hand_over(&target)
                .await
            }
            None => Handover::Plain,
        };
        match handover {
            Handover::Plain => {}
            Handover::Defer(reason) => {
                report.skipped.push((card_composite, reason.to_string()));
                return;
            }
            Handover::Deliver { attempt_n, prompt } => {
                let Ok(take_over_argv) = worker_argv(&prompt) else {
                    return;
                };
                argv = take_over_argv;
                target.attempt_n = attempt_n;
                target.fingerprint.attempt_n = attempt_n;
            }
        }
        let worktree_path = Path::new(&target.worktree);
        let status_file = attach_dir.join(format!("{}-{}.json", target.run, new_uuid()));
        let scope_argv = scope_exec_argv(
            &target.run,
            target.attempt_task.as_deref(),
            target.attempt_n,
            &status_file,
            &argv,
        );

        let project_ci_env = self
            .resolve_agent_ci_env(&target.project_id, target.project_path.as_deref())
            .await;
        let canonical_project_id = self
            .resolve_project_id(&target.project_id, target.project_path.as_deref())
            .await;

        let spawned = match spawn_af_supervised(AfSupervisedSpawn {
            home_dir: &self.home_dir,
            cwd: worktree_path,
            argv: &scope_argv,
            stdout: Stdio::piped(),
            stderr: Stdio::piped(),
            publish_credential: self.publish_credential.as_deref(),
            project_ci_env,
        })
        .await
        {
            Ok(child) => child,
            Err(_) => return,
        };

        let mut child = spawned.child;
        let child_pid = child.id().unwrap_or(0);
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let log_path = attach_dir
            .join("logs")
            .join(format!("{}-{}.log", target.run, target.attempt_n));
        let log_writer = CappedLogWriter::open(&log_path, self.config.max_log_bytes)
            .ok()
            .map(|w| Arc::new(Mutex::new(w)));
        let stderr_tail_buf = Arc::new(Mutex::new(StderrTailBuffer::new(MAX_STDERR_TAIL_CHARS)));
        let worker_session = self.db.as_ref().map(|db| {
            Arc::new(WorkerSessionSink::new(
                Arc::clone(db),
                target.run.clone(),
                target.provider,
                child_pid,
            ))
        });
        let stdout_task = spawn_pipe_logger(
            stdout_pipe,
            log_writer.clone(),
            None,
            worker_session.clone(),
        );
        let stderr_task = spawn_pipe_logger(
            stderr_pipe,
            log_writer,
            Some(Arc::clone(&stderr_tail_buf)),
            None,
        );

        let (obs_tx, obs_rx) = oneshot::channel::<ScopeObservation>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let (term_tx, mut term_rx) = oneshot::channel::<()>();
        let supervisor = Arc::clone(self);
        let run_id = target.run.clone();
        let rewake_delay = self.config.exit_rewake_delay;
        let mut pending_stop = None;
        match self.inner.lock() {
            Ok(mut guard) if !self.is_stopping(&self.shutdown_rx) => {
                let rec = guard.run_states.entry(target.run.clone()).or_default();
                rec.composite_key = card_composite;
                rec.admitted_at_ms = None;
                rec.attached_fingerprint = Some(target.fingerprint);
                let status_file_for_task = status_file.clone();
                let request_id = guard
                    .board_cards
                    .get(&target.run)
                    .and_then(|card| card.request_id.clone());
                let host_child_guard = self.orchestration.as_ref().map(|rt| {
                    rt.fair.track_host_live_child(
                        target.run.clone(),
                        canonical_project_id,
                        request_id,
                        child_pid,
                        target.provider.id().to_string(),
                    )
                });
                let watcher = tokio::spawn(async move {
                    let mut host_child_guard = host_child_guard;
                    let mut obs_tx = Some(obs_tx);
                    let mut admitted_at_ms: Option<u64> = None;
                    let mut terminated_by_shutdown = false;
                    let mut refusal_code: Option<String> = None;

                    let exit_code = loop {
                        if obs_tx.is_some()
                            && let Some(status) = read_scope_status_file(&status_file_for_task)
                        {
                            match status {
                                ScopeStatusLine::Admitted => {
                                    let ts = supervisor.now_ms();
                                    admitted_at_ms = Some(ts);
                                    supervisor.record_admitted(&run_id, ts);
                                    if let Some(tx) = obs_tx.take() {
                                        let _ = tx.send(ScopeObservation::Admitted);
                                    }
                                }
                                ScopeStatusLine::Refused(code) => {
                                    refusal_code = Some(code.clone());
                                    if let Some(tx) = obs_tx.take() {
                                        let _ = tx.send(ScopeObservation::Refused(code));
                                    }
                                }
                            }
                        }

                        if obs_tx.is_none() {
                            tokio::select! {
                                wait_res = child.wait() => {
                                    break wait_res.ok().and_then(|s| s.code());
                                }
                                _ = &mut term_rx => {
                                    terminated_by_shutdown = true;
                                    break terminate_owned_child_gracefully(
                                        &mut child,
                                        &supervisor.term_signals_sent,
                                    )
                                    .await;
                                }
                            }
                        } else {
                            tokio::select! {
                                wait_res = child.wait() => {
                                    let code = wait_res.ok().and_then(|s| s.code());
                                    if let Some(status) =
                                        read_scope_status_file(&status_file_for_task)
                                    {
                                        match status {
                                            ScopeStatusLine::Admitted => {
                                                let ts = supervisor.now_ms();
                                                admitted_at_ms = Some(ts);
                                                supervisor.record_admitted(&run_id, ts);
                                                if let Some(tx) = obs_tx.take() {
                                                    let _ = tx.send(ScopeObservation::Admitted);
                                                }
                                            }
                                            ScopeStatusLine::Refused(ref_code) => {
                                                refusal_code = Some(ref_code.clone());
                                                if let Some(tx) = obs_tx.take() {
                                                    let _ = tx.send(ScopeObservation::Refused(
                                                        ref_code,
                                                    ));
                                                }
                                            }
                                        }
                                    } else if let Some(tx) = obs_tx.take() {
                                        let _ = tx.send(ScopeObservation::ExitedBeforeStatus(
                                            code,
                                        ));
                                    }
                                    break code;
                                }
                                _ = &mut term_rx => {
                                    terminated_by_shutdown = true;
                                    let code = terminate_owned_child_gracefully(
                                        &mut child,
                                        &supervisor.term_signals_sent,
                                    )
                                    .await;
                                    if let Some(tx) = obs_tx.take() {
                                        let _ = tx.send(ScopeObservation::ExitedBeforeStatus(
                                            code,
                                        ));
                                    }
                                    break code;
                                }
                                _ = tokio::time::sleep(STATUS_POLL_STEP) => {}
                            }
                        }
                    };
                    drop(term_rx);

                    drain_pipe_loggers(stdout_task, stderr_task).await;
                    if let Some(sink) = &worker_session {
                        sink.mark_ended().await;
                    }
                    let _ = fs::remove_file(&status_file_for_task);
                    let exited_at_ms = supervisor.now_ms();
                    let stderr_tail = stderr_tail_buf.lock().ok().and_then(|buf| buf.snapshot());

                    if let Ok(mut guard) = supervisor.inner.lock() {
                        guard.live_children.remove(&run_id);
                        drop(host_child_guard.take());
                        if refusal_code.as_deref() == Some("no_scope")
                            || (refusal_code.is_none()
                                && admitted_at_ms.is_none()
                                && exit_code == Some(78))
                        {
                            guard
                                .no_scope_runs
                                .insert(run_id.clone(), NO_SCOPE_GUIDANCE.to_string());
                        }
                        if let Some(observed_admitted_at_ms) = admitted_at_ms
                            && !terminated_by_shutdown
                            && !supervisor.is_stopping(&supervisor.shutdown_rx)
                        {
                            supervisor.record_worker_exit(
                                &mut guard,
                                &run_id,
                                observed_admitted_at_ms,
                                exited_at_ms,
                                exit_code,
                                stderr_tail,
                            );
                        } else if let Some(rec) = guard.run_states.get_mut(&run_id) {
                            rec.admitted_at_ms = None;
                            rec.attached_fingerprint = None;
                        }
                    }
                    supervisor.mark_changed();

                    let _ = done_tx.send(());

                    if admitted_at_ms.is_some() && !supervisor.is_stopping(&supervisor.shutdown_rx)
                    {
                        let wake = Arc::clone(&supervisor.wake);
                        let mut shutdown_rx = supervisor.shutdown_rx.clone();
                        let mut local_stop_rx = supervisor.local_stop_tx.subscribe();
                        tokio::spawn(async move {
                            tokio::select! {
                                _ = tokio::time::sleep(rewake_delay) => {
                                    if !*shutdown_rx.borrow() && !*local_stop_rx.borrow() {
                                        wake.notify_one();
                                    }
                                }
                                _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {}
                            }
                        });
                    }
                });
                #[cfg(test)]
                if let Some(hook) = self
                    .after_watcher_spawn_hook
                    .lock()
                    .ok()
                    .and_then(|g| g.clone())
                {
                    hook();
                }
                guard.live_children.insert(
                    target.run.clone(),
                    LiveSupervisor {
                        term_tx: Some(term_tx),
                        watcher,
                    },
                );
            }
            _ => {
                pending_stop = Some((child, stdout_task, stderr_task));
            }
        }

        if let Some((mut child, stdout_task, stderr_task)) = pending_stop {
            let _ = tokio::time::timeout(
                self.config.shutdown_wait_timeout,
                terminate_owned_child_gracefully(&mut child, &self.term_signals_sent),
            )
            .await;
            drain_pipe_loggers(stdout_task, stderr_task).await;
            let _ = fs::remove_file(&status_file);
            return;
        }

        let mut local_stop_rx = self.local_stop_tx.subscribe();
        let mut shutdown_rx = self.shutdown_rx.clone();
        let observed = tokio::select! {
            res = tokio::time::timeout(self.config.admit_wait_timeout, obs_rx) => Some(res),
            _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => None,
        };

        match observed {
            None => {}
            Some(Ok(Ok(ScopeObservation::Admitted))) => {
                report.attached_runs.push(target.run);
            }
            Some(Ok(Ok(ScopeObservation::Refused(code)))) => {
                if code == "no_scope"
                    && let Ok(mut guard) = self.inner.lock()
                {
                    guard
                        .no_scope_runs
                        .insert(target.run.clone(), NO_SCOPE_GUIDANCE.to_string());
                }
                tokio::select! {
                    _ = tokio::time::timeout(REFUSAL_EXIT_DRAIN_TIMEOUT, done_rx) => {}
                    _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {}
                }
                report.refused_runs.push((target.run, code));
            }
            Some(Ok(Ok(ScopeObservation::ExitedBeforeStatus(exit_code)))) => {
                if exit_code == Some(78) {
                    if let Ok(mut guard) = self.inner.lock() {
                        guard
                            .no_scope_runs
                            .insert(target.run.clone(), NO_SCOPE_GUIDANCE.to_string());
                    }
                    report
                        .refused_runs
                        .push((target.run, "no_scope".to_string()));
                } else {
                    report
                        .refused_runs
                        .push((target.run, "exited_before_status".to_string()));
                }
                tokio::select! {
                    _ = tokio::time::timeout(REFUSAL_EXIT_DRAIN_TIMEOUT, done_rx) => {}
                    _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {}
                }
            }
            Some(_) => {
                report.attached_runs.push(target.run);
            }
        }
    }

    fn drain_live_children(&self) -> Vec<LiveSupervisor> {
        self.inner
            .lock()
            .ok()
            .map(|mut guard| {
                std::mem::take(&mut guard.live_children)
                    .into_values()
                    .collect()
            })
            .unwrap_or_default()
    }

    pub async fn shutdown(&self) {
        self.shutting_down.store(true, Ordering::SeqCst);
        let _ = self.local_stop_tx.send(true);
        self.wake.notify_waiters();

        let deadline = tokio::time::Instant::now() + self.config.shutdown_wait_timeout;

        let mut watchers = Vec::new();
        for mut entry in self.drain_live_children() {
            if let Some(tx) = entry.term_tx.take() {
                let _ = tx.send(());
            }
            watchers.push(entry.watcher);
        }

        let (loop_handle, conflict_watch_handle) = self
            .inner
            .lock()
            .map(|mut guard| (guard.loop_handle.take(), guard.conflict_watch_handle.take()))
            .unwrap_or_default();
        for handle in [loop_handle, conflict_watch_handle].into_iter().flatten() {
            let _ = tokio::time::timeout_at(deadline, handle).await;
        }

        let _tick_drain = tokio::time::timeout_at(deadline, self.tick_lock.lock()).await;
        let _ = tokio::time::timeout_at(deadline, self.queue.wait_until_idle()).await;

        for mut entry in self.drain_live_children() {
            if let Some(tx) = entry.term_tx.take() {
                let _ = tx.send(());
            }
            watchers.push(entry.watcher);
        }

        let _ = tokio::time::timeout_at(deadline, async {
            for watcher in watchers {
                let _ = watcher.await;
            }
        })
        .await;
    }

    fn is_stopping(&self, shutdown_rx: &watch::Receiver<bool>) -> bool {
        self.shutting_down.load(Ordering::SeqCst) || *shutdown_rx.borrow()
    }
}

impl crate::session_extensions::AfAttachNotifier for AfAttachSupervisor {
    fn notify_start(&self, cwd: Option<&Path>, host_id: Option<&str>) {
        AfAttachSupervisor::notify_start(self, cwd, host_id);
    }

    fn blocked_runs(&self) -> Vec<crate::session_extensions::BlockedRun> {
        self.attach_report()
            .blocked
            .into_iter()
            .map(|card| crate::session_extensions::BlockedRun {
                run: card.run,
                code: card.code,
                count: card.count,
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::claude::CLAUDE_AF_WORKER_ISOLATION_ARGS;
    use crate::providers::codex::CODEX_AF_WORKER_ISOLATION_ARGS;

    #[test]
    fn build_headless_worker_argv_places_codex_exec_args_before_exec_and_keeps_host_skill_isolation()
     {
        let exec_args: Vec<String> = ["-a", "never", "-m", "gpt-5.4", "-s", "workspace-write"]
            .into_iter()
            .map(ToString::to_string)
            .collect();
        let argv = build_headless_worker_argv(
            Path::new("/opt/codex"),
            SupportedProvider::Codex,
            &exec_args,
            Path::new("/tmp/wt"),
        )
        .expect("build codex argv");

        let mut expected = vec![
            "/opt/codex".to_string(),
            "-a".to_string(),
            "never".to_string(),
            "-m".to_string(),
            "gpt-5.4".to_string(),
            "-s".to_string(),
            "workspace-write".to_string(),
            "exec".to_string(),
            "--json".to_string(),
            "--skip-git-repo-check".to_string(),
        ];
        expected.extend(
            CODEX_AF_WORKER_ISOLATION_ARGS
                .iter()
                .map(ToString::to_string),
        );
        expected.push(ATTACH_FIRST_INPUT.to_string());

        assert_eq!(argv, expected);
        assert!(
            argv.windows(2)
                .any(|w| w == ["--enable", "skip_host_skill_discovery"]),
            "af worker codex argv must isolate host skill discovery: {argv:?}"
        );
        assert!(
            argv.windows(2).any(|w| w == ["--disable", "skill_search"]),
            "af worker codex argv must disable host skill_search: {argv:?}"
        );
    }

    #[test]
    fn build_headless_worker_argv_for_claude_disables_host_slash_commands_and_appends_exec_args() {
        let exec_args: Vec<String> = ["--permission-mode", "auto", "--model", "claude-sonnet-4-5"]
            .into_iter()
            .map(ToString::to_string)
            .collect();
        let argv = build_headless_worker_argv(
            Path::new("/opt/claude"),
            SupportedProvider::Claude,
            &exec_args,
            Path::new("/tmp/wt"),
        )
        .expect("build claude argv");

        let mut expected = vec![
            "/opt/claude".to_string(),
            "-p".to_string(),
            ATTACH_FIRST_INPUT.to_string(),
            "--output-format".to_string(),
            "stream-json".to_string(),
            "--verbose".to_string(),
            "--include-partial-messages".to_string(),
        ];
        expected.extend(
            CLAUDE_AF_WORKER_ISOLATION_ARGS
                .iter()
                .map(ToString::to_string),
        );
        expected.extend(exec_args);

        assert_eq!(argv, expected);
        assert!(
            argv.iter().any(|a| a == "--disable-slash-commands"),
            "af worker claude argv must disable host slash commands: {argv:?}"
        );
    }

    #[test]
    fn headless_worker_receives_the_first_input() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-attach-input-{}", new_uuid()));
        std::fs::create_dir_all(&root).expect("root");
        let script = root.join("provider-cli");
        std::fs::write(
            &script,
            "#!/bin/sh\nhere=$(dirname \"$0\")\nfor item in \"$@\"; do printf '%s\\0' \"$item\" >> \"$here/seen\"; done\ncat >> \"$here/seen\"\n",
        )
        .expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");

        for provider in SupportedProvider::ALL.iter().copied() {
            if !provider.descriptor().capabilities.af_coding_delegation {
                continue;
            }
            let _ = std::fs::remove_file(root.join("seen"));
            let argv = build_headless_worker_argv(&script, provider, &[], &root).expect("argv");
            let status = std::process::Command::new(&argv[0])
                .args(&argv[1..])
                .stdin(std::process::Stdio::null())
                .status()
                .expect("run");
            assert!(status.success(), "{}", provider.id());
            let seen = std::fs::read_to_string(root.join("seen")).expect("seen");
            assert!(
                seen.split('\0')
                    .any(|item| item.ends_with(ATTACH_FIRST_INPUT)),
                "{}",
                provider.id()
            );
        }
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn watcher_fast_exit_does_not_leak_live_children_on_multi_thread_race() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-attach-race-{}", new_uuid()));
        let home = root.join("home");
        let wt = root.join("wt");
        let bin = root.join("bin");
        fs::create_dir_all(&home).expect("create home");
        fs::create_dir_all(&wt).expect("create wt");
        fs::create_dir_all(&bin).expect("create bin");

        let run_id = "0190a1b2-c3d4-7e5f-8a9b-00000000cafe";
        let host_id = "0190a1b2-c3d4-7e5f-8a9b-00000000f00d";
        let af_bin = bin.join("af");
        let claude_bin = bin.join("claude");
        fs::write(&claude_bin, "#!/bin/sh\nexit 0\n").expect("write fake claude");
        fs::set_permissions(&claude_bin, fs::Permissions::from_mode(0o755))
            .expect("chmod fake claude");

        let af_script = format!(
            "#!/bin/sh\n\
             case \"$1\" in\n\
               state-root) printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'; exit 0 ;;\n\
               host) printf '{host}\\n'; exit 0 ;;\n\
               status)\n\
                 printf '{{\"schema\":\"af-board/1\",\"projects\":[{{\"id\":\"p\",\"path\":\"{wt}\",\"board\":{{\"runs\":[{{\"run\":\"{run}\",\"origin\":\"card:race\",\"host\":\"{host}\",\"provider\":\"claude\",\"desired\":\"live\",\"card_state\":\"IDLE\",\"attempt\":{{\"task\":\"t1\",\"n\":1}},\"worktree\":\"{wt}\",\"exec_args\":[\"--permission-mode\",\"auto\"]}}],\"cards\":[{{\"key\":\"card:race\",\"origin\":\"card:race\",\"provider\":\"claude\",\"card_state\":\"IDLE\",\"host\":\"{host}\",\"run\":\"{run}\"}}]}}}}],\"global\":{{}}}}\\n'\n\
                 exit 0 ;;\n\
               scope)\n\
                 shift\n\
                 status_file=\"\"\n\
                 while [ $# -gt 0 ]; do\n\
                   case \"$1\" in\n\
                     --status-file) status_file=\"$2\"; shift 2 ;;\n\
                     --) break ;;\n\
                     *) shift ;;\n\
                   esac\n\
                 done\n\
                 [ -n \"$status_file\" ] && printf '{{\"scope\":\"refused\",\"code\":\"busy\"}}\\n' > \"$status_file\"\n\
                 exit 3 ;;\n\
             esac\n\
             exit 1\n",
            host = host_id,
            wt = wt.display(),
            run = run_id,
            state_root = root.join("state-root").display(),
        );
        fs::write(&af_bin, af_script).expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        fs::write(
            home.join("tools.lock.json"),
            serde_json::json!({
                "schema": 1,
                "af": { "path": af_bin.display().to_string() },
                "providers": {
                    "claude": { "path": claude_bin.display().to_string() },
                    "codex": { "path": claude_bin.display().to_string() }
                }
            })
            .to_string(),
        )
        .expect("write tools.lock.json");

        let (_tx, rx) = watch::channel(false);
        let mode_state = crate::routes_wave0::HostRuntimeState::new(HostMode::Normal);
        let supervisor = AfAttachSupervisor::new(
            home,
            mode_state.mode_handle(),
            None,
            rx,
            AfAttachConfig {
                poll_interval: Duration::from_secs(300),
                exit_rewake_delay: Duration::from_secs(300),
                shutdown_wait_timeout: Duration::from_secs(5),
                admit_wait_timeout: Duration::from_secs(3),
                max_log_bytes: 64 * 1024,
                ..AfAttachConfig::default()
            },
        );
        supervisor.set_after_watcher_spawn_hook(Some(Arc::new(|| {
            std::thread::sleep(Duration::from_millis(80));
        })));

        let first = supervisor.tick_once().await;
        assert_eq!(
            first.refused_runs,
            vec![(run_id.to_string(), "busy".to_string())]
        );
        assert!(
            supervisor.attach_status().active_runs.is_empty(),
            "fast-exiting watcher must never leak live_children: {:?}",
            supervisor.attach_status().active_runs
        );

        let second = supervisor.tick_once().await;
        assert_eq!(
            second.refused_runs,
            vec![(run_id.to_string(), "busy".to_string())]
        );
        assert!(supervisor.attach_status().active_runs.is_empty());

        supervisor.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn shutdown_waits_for_the_queued_start_that_is_being_called() {
        use std::os::unix::fs::PermissionsExt;

        let root = std::env::temp_dir().join(format!("af-attach-queue-{}", new_uuid()));
        let home = root.join("home");
        fs::create_dir_all(&home).expect("create home");
        let af_bin = root.join("af");
        let host = "0190a1b2-c3d4-7e5f-8a9b-00000000f00d";
        let board = serde_json::json!({
            "schema": "af-board/1",
            "projects": [{ "id": "p", "path": root, "board": {
                "runs": [],
                "cards": [],
                "requests": [{
                    "request_id": "q",
                    "origin": "card:q",
                    "host": host,
                    "start_args": ["task"],
                    "state": "queued",
                }],
            }}],
            "global": {},
        });
        fs::write(root.join("board.json"), board.to_string()).expect("write board");
        fs::write(
            &af_bin,
            format!(
                "#!/bin/sh\n\
                 case \"$1\" in\n\
                   state-root) printf '{{\"resolved\":\"{root}/state-root\",\"source\":\"env\"}}\\n' ;;\n\
                   host) echo {host} ;;\n\
                   status) cat '{root}/board.json' ;;\n\
                   start) : > '{root}/called'; sleep 1; : > '{root}/ended'; echo '{{\"run\":\"r\"}}' ;;\n\
                   *) exit 1 ;;\n\
                 esac\n",
                root = root.display(),
            ),
        )
        .expect("write fake af");
        fs::set_permissions(&af_bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
        fs::write(
            home.join("tools.lock.json"),
            serde_json::json!({ "schema": 1, "af": { "path": af_bin }, "providers": {} })
                .to_string(),
        )
        .expect("write tools.lock.json");

        let (_tx, rx) = watch::channel(false);
        let mode_state = crate::routes_wave0::HostRuntimeState::new(HostMode::Normal);
        let supervisor = AfAttachSupervisor::new(
            home,
            mode_state.mode_handle(),
            None,
            rx,
            AfAttachConfig {
                shutdown_wait_timeout: Duration::from_secs(30),
                ..AfAttachConfig::default()
            },
        );
        supervisor.tick_once().await;
        for _ in 0..200 {
            if root.join("called").exists() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(root.join("called").exists());
        supervisor.shutdown().await;
        assert!(root.join("ended").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn default_limits_match_class_b_backoff_and_stall_constants() {
        use crate::features::af_cli::attach_plan::{
            DEFAULT_BACKOFF_MS, DEFAULT_FAST_EXIT_THRESHOLD_MS, DEFAULT_MAX_FAST_EXITS,
            DEFAULT_MAX_STALL_TURNS,
        };
        let empty_home = std::env::temp_dir().join(format!("af-attach-limits-{}", new_uuid()));
        let limits = AttachLimits::from_host_settings(&empty_home);
        assert_eq!(
            limits,
            AttachLimits {
                fast_exit_threshold_ms: DEFAULT_FAST_EXIT_THRESHOLD_MS,
                max_fast_exits: DEFAULT_MAX_FAST_EXITS,
                backoff_ms: DEFAULT_BACKOFF_MS,
                max_stall_turns: DEFAULT_MAX_STALL_TURNS,
            }
        );
        assert_eq!(limits.fast_exit_threshold_ms, 10_000);
        assert_eq!(limits.max_fast_exits, 3);
        assert_eq!(limits.backoff_ms, 300_000);
        assert_eq!(limits.max_stall_turns, 5);
        assert_eq!(AfAttachConfig::default().class_b_off_override, None);
    }

    #[test]
    fn parse_class_b_off_env_accepts_only_one() {
        assert!(parse_class_b_off_env(Some("1")));
        assert!(parse_class_b_off_env(Some(" 1 \n")));
        assert!(!parse_class_b_off_env(Some("0")));
        assert!(!parse_class_b_off_env(Some("true")));
        assert!(!parse_class_b_off_env(None));
    }

    #[test]
    fn stderr_tail_buffer_caps_at_2000_chars_for_ascii_and_multibyte_utf8() {
        assert_eq!(MAX_STDERR_TAIL_CHARS, 2000);

        let mut ascii_buf = StderrTailBuffer::new(MAX_STDERR_TAIL_CHARS);
        let ascii_prefix = "A".repeat(1200);
        let ascii_suffix = "Z".repeat(1300);
        ascii_buf.push_redacted(&ascii_prefix);
        ascii_buf.push_redacted(&ascii_suffix);
        let ascii_snap = ascii_buf.snapshot().expect("ascii tail snapshot");
        assert_eq!(ascii_snap.chars().count(), 2000);
        assert!(ascii_snap.ends_with(&ascii_suffix));
        assert!(ascii_snap.starts_with('A'));

        let mut single_ascii = StderrTailBuffer::new(MAX_STDERR_TAIL_CHARS);
        single_ascii.push_redacted(&format!("{}END", "x".repeat(2500)));
        let single_ascii_snap = single_ascii.snapshot().expect("single ascii snapshot");
        assert_eq!(single_ascii_snap.chars().count(), 2000);
        assert!(single_ascii_snap.ends_with("END"));

        let mut utf8_buf = StderrTailBuffer::new(MAX_STDERR_TAIL_CHARS);
        let ko_prefix = "가".repeat(1200);
        let emoji_suffix = "🔥".repeat(1200);
        utf8_buf.push_redacted(&ko_prefix);
        utf8_buf.push_redacted(&emoji_suffix);
        let utf8_snap = utf8_buf.snapshot().expect("utf8 tail snapshot");
        assert_eq!(utf8_snap.chars().count(), 2000);
        assert!(utf8_snap.len() > 2000);
        assert!(utf8_snap.ends_with(&emoji_suffix));
        assert!(utf8_snap.starts_with('가'));

        let mut small_buf = StderrTailBuffer::new(16);
        small_buf.push_redacted("첫번째 줄");
        small_buf.push_redacted("두번째 줄 오류");
        small_buf.push_redacted("세번째 줄 끝");
        let small_snap = small_buf.snapshot().expect("small tail snapshot");
        assert!(
            small_snap.chars().count() <= 16,
            "tail exceeded char cap: {}",
            small_snap.chars().count()
        );
        assert!(
            small_snap.contains("세번째 줄 끝"),
            "tail must keep newest suffix: {small_snap}"
        );
    }

    #[test]
    fn classify_needs_interactive_cause_checks_requested_latch_and_session_actor() {
        use af_protocol::policy::AutonomyLevel;

        let mut project_autonomies = BTreeMap::new();
        project_autonomies.insert("proj-sup".to_string(), AutonomyLevel::Supervised);
        project_autonomies.insert("proj-full".to_string(), AutonomyLevel::Full);

        let sup_snap = NeedsInteractiveSnapshot {
            settings_readable: true,
            owner_cap: AutonomyLevel::Supervised,
            unattended_cap: AutonomyLevel::Full,
            project_autonomies: project_autonomies.clone(),
            pm_slice_ids: BTreeSet::new(),
            unattended_request_ids: BTreeSet::new(),
            recorded_causes: BTreeMap::new(),
        };
        let sup_cause = classify_needs_interactive_cause(
            &sup_snap,
            "proj-sup",
            Some("desk:req-sup"),
            Some("req-sup"),
        );
        assert_eq!(sup_cause, NeedsInteractiveCause::ProjectSupervised);
        assert!(!sup_cause.next_actions().contains(&"raise_owner_cap"));

        let mut inner = AttachInner::default();
        let initial_cause = classify_needs_interactive_cause(
            &sup_snap,
            "proj-full",
            Some("desk:req-full"),
            Some("req-full"),
        );
        assert_eq!(initial_cause, NeedsInteractiveCause::OwnerCap);
        inner.latch_needs_interactive("run-latched", 1_000, initial_cause);

        let raised_snap = NeedsInteractiveSnapshot {
            owner_cap: AutonomyLevel::Full,
            ..sup_snap.clone()
        };
        let later_cause = classify_needs_interactive_cause(
            &raised_snap,
            "proj-full",
            Some("desk:req-full"),
            Some("req-full"),
        );
        assert_eq!(later_cause, NeedsInteractiveCause::ProjectSupervised);
        inner.latch_needs_interactive("run-latched", 2_000, later_cause);
        assert_eq!(
            inner.needs_interactive_causes.get("run-latched").copied(),
            Some(NeedsInteractiveCause::OwnerCap)
        );
        assert_eq!(
            inner.needs_interactive_since_ms.get("run-latched").copied(),
            Some(1_000)
        );

        let mut unattended_request_ids = BTreeSet::new();
        assert!(!crate::policy_shadow::TurnProvenance::for_actor("session:s-1").attended);
        unattended_request_ids.insert("req-sess".to_string());
        let sess_snap = NeedsInteractiveSnapshot {
            settings_readable: true,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Supervised,
            project_autonomies: project_autonomies.clone(),
            pm_slice_ids: BTreeSet::new(),
            unattended_request_ids,
            recorded_causes: BTreeMap::new(),
        };
        assert_eq!(
            classify_needs_interactive_cause(
                &sess_snap,
                "proj-full",
                Some("desk:req-sess"),
                Some("req-sess"),
            ),
            NeedsInteractiveCause::UnattendedCap
        );

        let db = DeskDb::open_in_memory(None).expect("open db");
        let bot_unattended_cause = crate::policy_shadow::compute_af_start_interactive_cause(
            true,
            AutonomyLevel::WorkspaceAuto,
            AutonomyLevel::Full,
            AutonomyLevel::Supervised,
            false,
        );
        crate::policy_shadow::record_af_start_cause_db(&db, "req-bot-l3", bot_unattended_cause);
        let bot_supervised_cause = crate::policy_shadow::compute_af_start_interactive_cause(
            true,
            AutonomyLevel::Supervised,
            AutonomyLevel::Supervised,
            AutonomyLevel::Full,
            false,
        );
        crate::policy_shadow::record_af_start_cause_db(&db, "req-bot-l1", bot_supervised_cause);
        let (_, raw_causes) = crate::policy_shadow::list_af_start_flags_db(
            &db,
            &["req-bot-l3".to_string(), "req-bot-l1".to_string()],
        );
        let recorded_causes: BTreeMap<String, NeedsInteractiveCause> = raw_causes
            .into_iter()
            .filter_map(|(k, v)| Some((k, NeedsInteractiveCause::from_str_exact(&v)?)))
            .collect();
        let bot_snap = NeedsInteractiveSnapshot {
            settings_readable: true,
            owner_cap: AutonomyLevel::Supervised,
            unattended_cap: AutonomyLevel::Supervised,
            project_autonomies,
            pm_slice_ids: BTreeSet::new(),
            unattended_request_ids: BTreeSet::new(),
            recorded_causes,
        };
        let bot_l3 = classify_needs_interactive_cause(
            &bot_snap,
            "proj-sup",
            Some("bot:step-l3"),
            Some("req-bot-l3"),
        );
        assert_eq!(bot_l3, NeedsInteractiveCause::UnattendedCap);
        assert!(bot_l3.next_actions().contains(&"raise_unattended_cap"));
        let bot_l1 = classify_needs_interactive_cause(
            &bot_snap,
            "proj-full",
            Some("bot:step-l1"),
            Some("req-bot-l1"),
        );
        assert_eq!(bot_l1, NeedsInteractiveCause::ProjectSupervised);
        assert!(!bot_l1.next_actions().contains(&"raise_owner_cap"));
    }

    #[test]
    fn match_board_projects_suppresses_when_any_matching_project_has_kill_switch() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        let (first, _) = db
            .create_project(&json!({
                "id": "board-proj",
                "name": "First",
                "path": "/tmp/shared-kill-switch-repo",
            }))
            .expect("create first");
        let mut second = first.clone();
        second.id = "second-proj".to_string();
        second.kill_switch = true;
        let (kills, _) = match_board_projects(
            &[first, second],
            &[(
                "board-proj".to_string(),
                Some("/tmp/shared-kill-switch-repo".to_string()),
            )],
        );
        assert!(kills.contains("board-proj"));
    }

    #[cfg(unix)]
    #[test]
    fn find_attach_project_matches_symlink_alias_and_falls_back_on_missing_path() {
        let root = std::env::temp_dir().join(format!("af-attach-sym-{}", new_uuid()));
        let real_dir = root.join("real");
        let link_dir = root.join("link");
        fs::create_dir_all(&real_dir).expect("create real dir");
        std::os::unix::fs::symlink(&real_dir, &link_dir).expect("create symlink");

        let db = DeskDb::open_in_memory(None).expect("open db");
        let (proj, _) = db
            .create_project(&json!({
                "id": "desk-real-id",
                "name": "Linked",
                "path": link_dir.to_string_lossy(),
            }))
            .expect("create linked project");
        let found = find_attach_project(
            std::slice::from_ref(&proj),
            "board-slug",
            Some(&real_dir.to_string_lossy()),
        );
        assert_eq!(found.map(|p| p.id.as_str()), Some("desk-real-id"));

        let missing = "/nonexistent/af-attach-raw-fallback";
        let (raw_proj, _) = db
            .create_project(&json!({
                "id": "desk-raw-id",
                "name": "Missing",
                "path": missing,
            }))
            .expect("create missing path project");
        assert_eq!(
            find_attach_project(&[raw_proj], "other-slug", Some(missing)).map(|p| p.id.as_str()),
            Some("desk-raw-id")
        );

        let _ = fs::remove_dir_all(&root);
    }
}
