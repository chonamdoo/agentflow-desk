use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::write::new_uuid;
use af_redact::redact_sensitive_text_untruncated;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, oneshot, watch};
use tokio::task::JoinHandle;

use crate::config::HostMode;
use crate::features::af_cli::attach_plan::{
    ATTACH_FIRST_INPUT, AttachDecision, AttachSkipReason, AttachTarget, BoardSnapshot,
    LocalAttachState, parse_all_board_snapshot, plan_attach,
};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, AfSupervisedSpawn, desk_host_id, invoke_af_with_options,
    resolve_locked_provider_executable_for_cwd, scope_exec_argv, spawn_af_supervised,
};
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
const STATUS_POLL_STEP: Duration = Duration::from_millis(20);
const REFUSAL_EXIT_DRAIN_TIMEOUT: Duration = Duration::from_secs(1);
const PIPE_DRAIN_GRACE: Duration = Duration::from_millis(150);
const NO_SCOPE_GUIDANCE: &str = "Run `af scope init` and start a new run (no_scope).";

#[derive(Debug, Clone)]
pub struct AfAttachConfig {
    pub poll_interval: Duration,
    pub exit_rewake_delay: Duration,
    pub shutdown_wait_timeout: Duration,
    pub admit_wait_timeout: Duration,
    pub max_log_bytes: usize,
}

impl Default for AfAttachConfig {
    fn default() -> Self {
        Self {
            poll_interval: DEFAULT_POLL_INTERVAL,
            exit_rewake_delay: DEFAULT_EXIT_REWAKE_DELAY,
            shutdown_wait_timeout: DEFAULT_SHUTDOWN_WAIT_TIMEOUT,
            admit_wait_timeout: DEFAULT_ADMIT_WAIT_TIMEOUT,
            max_log_bytes: DEFAULT_MAX_LOG_BYTES,
        }
    }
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

#[derive(Default)]
struct AttachInner {
    host_id: Option<String>,
    reason: Option<String>,
    live_children: BTreeMap<String, LiveSupervisor>,
    no_scope_runs: BTreeMap<String, String>,
    self_refusals: BTreeMap<String, String>,
    pending_wake_cwd: Option<PathBuf>,
    pending_wake_host_id: Option<String>,
    loop_handle: Option<JoinHandle<()>>,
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

    fn write_redacted_line(&mut self, line: &str) {
        if self.written >= self.max_bytes {
            return;
        }
        let redacted = redact_sensitive_text_untruncated(line);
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

pub fn build_headless_worker_argv(
    provider_bin: &Path,
    provider: SupportedProvider,
    exec_args: &[String],
    worktree: &Path,
) -> Result<Vec<String>, &'static str> {
    if !provider.descriptor().capabilities.af_coding_delegation {
        return Err("unsupported");
    }
    let instructions = TurnInstructions::empty();
    let account_env = AccountRuntimeEnv::default();
    let permission = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::Supervised,
        false,
    );
    let request = TurnRequest {
        prompt: ATTACH_FIRST_INPUT,
        resume_token: None,
        model: None,
        effort: None,
        instructions: &instructions,
        handoff_context: None,
        permission,
        isolation: IsolationScope::AfWorker,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(worktree),
    };
    let transport = provider.launch(&request);
    let mut provider_args = match transport {
        TurnTransport::OneShotCli { spawn, .. } => spawn.args,
        TurnTransport::AcpSession { .. } => return Err("unsupported"),
    };
    match provider {
        SupportedProvider::Claude => {
            provider_args.extend(exec_args.iter().cloned());
        }
        SupportedProvider::Codex => {
            let exec_pos = provider_args
                .iter()
                .position(|arg| arg == "exec")
                .unwrap_or(0);
            provider_args.splice(exec_pos..exec_pos, exec_args.iter().cloned());
        }
        SupportedProvider::Agy => return Err("unsupported"),
    }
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

fn class_b_is_off() -> bool {
    std::env::var("AFDESK_B_OFF")
        .ok()
        .is_some_and(|v| v.trim() == "1")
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
            if let Some(ref w) = writer
                && let Ok(mut guard) = w.lock()
            {
                guard.write_redacted_line(&line);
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

pub struct AfAttachSupervisor {
    home_dir: PathBuf,
    host_mode: HostModeHandle,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    shutdown_rx: watch::Receiver<bool>,
    local_stop_tx: watch::Sender<bool>,
    config: AfAttachConfig,
    wake: Arc<Notify>,
    tick_lock: tokio::sync::Mutex<()>,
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
        if host_mode.current_mode() == HostMode::Normal {
            cleanup_stale_status_files(&home_dir);
        }
        let (local_stop_tx, _) = watch::channel(false);
        Arc::new(Self {
            home_dir,
            host_mode,
            publish_credential,
            shutdown_rx,
            local_stop_tx,
            config,
            wake: Arc::new(Notify::new()),
            tick_lock: tokio::sync::Mutex::new(()),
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

    pub fn spawn_loop(self: &Arc<Self>) {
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
        let mode_normal = self.host_mode.current_mode() == HostMode::Normal;
        let running = mode_normal
            && !self.shutting_down.load(Ordering::SeqCst)
            && !*self.shutdown_rx.borrow();
        let Ok(guard) = self.inner.lock() else {
            return AttachStatus {
                running: false,
                host_id: None,
                reason: Some("attach_state_unavailable".to_string()),
                active_runs: Vec::new(),
                no_scope_runs: BTreeMap::new(),
                self_refusals: BTreeMap::new(),
            };
        };
        let reason = if !mode_normal {
            Some("host_not_normal".to_string())
        } else {
            guard.reason.clone()
        };
        AttachStatus {
            running,
            host_id: guard.host_id.clone(),
            reason,
            active_runs: guard.live_children.keys().cloned().collect(),
            no_scope_runs: guard.no_scope_runs.clone(),
            self_refusals: guard.self_refusals.clone(),
        }
    }

    pub async fn tick_once(self: &Arc<Self>) -> AttachTickReport {
        self.tick_once_at(now_epoch_ms()).await
    }

    pub async fn tick_once_at(self: &Arc<Self>, now_ms: u64) -> AttachTickReport {
        let Ok(_tick_guard) = self.tick_lock.try_lock() else {
            return AttachTickReport::default();
        };
        if self.host_mode.current_mode() != HostMode::Normal || self.is_stopping(&self.shutdown_rx)
        {
            return AttachTickReport::default();
        }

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

        let present_runs = collect_board_runs(&board);
        let existing_worktrees = collect_existing_worktrees(&board);

        let local = {
            let Ok(mut guard) = self.inner.lock() else {
                return AttachTickReport::default();
            };
            guard
                .no_scope_runs
                .retain(|run, _| present_runs.contains(run));
            guard.self_refusals.clear();
            LocalAttachState {
                live_runs: guard.live_children.keys().cloned().collect(),
                no_scope_runs: guard.no_scope_runs.keys().cloned().collect(),
                existing_worktrees,
                backoff_until_ms: BTreeMap::new(),
                b_off: class_b_is_off(),
            }
        };

        let decisions = plan_attach(&board, &host_id, &local, now_ms);
        let mut report = AttachTickReport::default();

        for decision in decisions {
            if self.host_mode.current_mode() != HostMode::Normal
                || self.is_stopping(&self.shutdown_rx)
            {
                break;
            }
            match decision {
                AttachDecision::Skip {
                    project_id,
                    card_key,
                    reason,
                    ..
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
                    }
                    report.skipped.push((key, reason.as_str().to_string()));
                }
                AttachDecision::Attach(target) => {
                    self.attach_target(target, &mut report).await;
                }
            }
        }

        report
    }

    async fn attach_target(self: &Arc<Self>, target: AttachTarget, report: &mut AttachTickReport) {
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
                }
                report
                    .skipped
                    .push((card_composite, "provider_not_locked".to_string()));
                return;
            }
        };

        let worker_argv = match build_headless_worker_argv(
            &provider_bin,
            target.provider,
            &target.exec_args,
            worktree_path,
        ) {
            Ok(argv) => argv,
            Err(reason) => {
                if let Ok(mut guard) = self.inner.lock() {
                    guard
                        .self_refusals
                        .insert(card_composite.clone(), reason.to_string());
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
        let status_file = attach_dir.join(format!("{}-{}.json", target.run, new_uuid()));
        let scope_argv = scope_exec_argv(
            &target.run,
            target.attempt_task.as_deref(),
            target.attempt_n,
            &status_file,
            &worker_argv,
        );

        let spawned = match spawn_af_supervised(AfSupervisedSpawn {
            home_dir: &self.home_dir,
            cwd: worktree_path,
            argv: &scope_argv,
            stdout: Stdio::piped(),
            stderr: Stdio::piped(),
            publish_credential: self.publish_credential.as_deref(),
        })
        .await
        {
            Ok(child) => child,
            Err(_) => return,
        };

        let mut child = spawned.child;
        let stdout_pipe = child.stdout.take();
        let stderr_pipe = child.stderr.take();
        let log_path = attach_dir
            .join("logs")
            .join(format!("{}-{}.log", target.run, target.attempt_n));
        let log_writer = CappedLogWriter::open(&log_path, self.config.max_log_bytes)
            .ok()
            .map(|w| Arc::new(Mutex::new(w)));
        let stdout_task = spawn_pipe_logger(stdout_pipe, log_writer.clone());
        let stderr_task = spawn_pipe_logger(stderr_pipe, log_writer);

        let (obs_tx, obs_rx) = oneshot::channel::<ScopeObservation>();
        let (done_tx, done_rx) = oneshot::channel::<()>();
        let (term_tx, mut term_rx) = oneshot::channel::<()>();
        let supervisor = Arc::clone(self);
        let run_id = target.run.clone();
        let rewake_delay = self.config.exit_rewake_delay;
        let mut pending_stop = None;
        match self.inner.lock() {
            Ok(mut guard) if !self.is_stopping(&self.shutdown_rx) => {
                let status_file_for_task = status_file.clone();
                let watcher = tokio::spawn(async move {
                    let mut obs_tx = Some(obs_tx);
                    let mut admitted = false;
                    let mut refusal_code: Option<String> = None;

                    let exit_code = loop {
                        if obs_tx.is_some()
                            && let Some(status) = read_scope_status_file(&status_file_for_task)
                        {
                            match status {
                                ScopeStatusLine::Admitted => {
                                    admitted = true;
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
                                                admitted = true;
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
                    let _ = fs::remove_file(&status_file_for_task);

                    if let Ok(mut guard) = supervisor.inner.lock() {
                        guard.live_children.remove(&run_id);
                        if refusal_code.as_deref() == Some("no_scope")
                            || (refusal_code.is_none() && !admitted && exit_code == Some(78))
                        {
                            guard
                                .no_scope_runs
                                .insert(run_id.clone(), NO_SCOPE_GUIDANCE.to_string());
                        }
                    }

                    let _ = done_tx.send(());

                    if admitted && !supervisor.is_stopping(&supervisor.shutdown_rx) {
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

        let loop_handle = self
            .inner
            .lock()
            .ok()
            .and_then(|mut guard| guard.loop_handle.take());
        if let Some(handle) = loop_handle {
            let _ = tokio::time::timeout_at(deadline, handle).await;
        }

        let _tick_drain = tokio::time::timeout_at(deadline, self.tick_lock.lock()).await;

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
               state-root) exit 1 ;;\n\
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
}
