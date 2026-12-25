use std::collections::BTreeMap;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use af_desk_db::{DbError, DeskDb, ProjectionApplyReport, ProjectionWriter};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::sync::{Mutex, Notify, watch};
use tokio::task::JoinHandle;

use crate::event_hub::Batch4State;
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, default_xdg_af_state_root_if_locked_from, invoke_af_with_env,
    invoke_af_with_options, resolve_af_executable_with_default_xdg, resolve_af_executable_with_env,
    spawn_af_streaming,
};
use crate::features::read_api::registry::provision_missing;
use crate::publish_credential::PublishCredentialHandle;

pub const DEFAULT_PROJECTION_POLL_INTERVAL: Duration = Duration::from_secs(10);
const DEFAULT_BOARD_TIMEOUT: Duration = Duration::from_secs(15);

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn test_poll_interval_from_env() -> Option<Duration> {
    let raw = std::env::var("AFDESK_TEST_PROJECTION_POLL_MS").ok()?;
    let ms = raw.trim().parse::<u64>().ok()?;
    Some(Duration::from_millis(ms.max(20)))
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) fn test_skips_host_default_af(data_dir: &Path) -> bool {
    if !std::env::var_os("AFDESK_TEST_DB_TEMPLATE_DIR").is_some_and(|v| !v.is_empty()) {
        return false;
    }
    fs::symlink_metadata(data_dir.join("tools.lock.json")).is_err()
        && !["AF_BIN", "AGENT_FLOW_STATE_ROOT", "XDG_STATE_HOME"]
            .into_iter()
            .any(|k| std::env::var(k).ok().is_some_and(|v| !v.trim().is_empty()))
}
const WATCH_BACKOFF_BASE: Duration = Duration::from_secs(2);
const WATCH_BACKOFF_MAX: Duration = Duration::from_secs(30);
const WATCH_NO_PROGRESS_BACKOFF_BASE: Duration = Duration::from_millis(1000);
const WATCH_NO_PROGRESS_BACKOFF_MAX: Duration = Duration::from_secs(60);
const WATCH_TIMEOUT_WINDOW: Duration = Duration::from_secs(3600);
const WATCH_STDERR_MAX_BYTES: usize = 128 * 1024;
const MAX_WATCH_CURSOR_BYTES: usize = 65_536;
const SHUTDOWN_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionRefreshOutcome {
    AfUnavailable,
    Applied(ProjectionApplyReport),
}

pub async fn refresh_projection_once_for_publish_startup(
    data_dir: &Path,
    timeout: Option<Duration>,
    publish_credential: Option<&PublishCredentialHandle>,
    env_override: Option<&BTreeMap<String, String>>,
) -> Result<ProjectionRefreshOutcome, String> {
    refresh_projection_once_inner(
        data_dir,
        timeout,
        publish_credential,
        env_override,
        ProjectionWriter::apply_snapshot_json_without_corrupt_rebuild,
    )
    .await
}

async fn refresh_projection_once_inner(
    data_dir: &Path,
    timeout: Option<Duration>,
    publish_credential: Option<&PublishCredentialHandle>,
    env_override: Option<&BTreeMap<String, String>>,
    apply: impl FnOnce(&ProjectionWriter, &str) -> Result<ProjectionApplyReport, DbError>
    + Send
    + 'static,
) -> Result<ProjectionRefreshOutcome, String> {
    let argv = vec![
        "status".to_string(),
        "--all".to_string(),
        "--board".to_string(),
    ];
    let opts = AfInvokeOptions {
        home_dir: data_dir,
        cwd: data_dir,
        argv: &argv,
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(timeout.unwrap_or(DEFAULT_BOARD_TIMEOUT)),
        kill_grace_override: None,
        state_root_override: None,
        publish_credential,
    };
    let out = match env_override {
        Some(env_map) => {
            let af_bin_env = env_map.get("AF_BIN").map(String::as_str);
            let explicit_sr = env_map.get("AGENT_FLOW_STATE_ROOT").map(String::as_str);
            let fallback_sr = if explicit_sr.is_none()
                && af_bin_env.is_none()
                && fs::symlink_metadata(data_dir.join("tools.lock.json")).is_err()
            {
                default_xdg_af_state_root_if_locked_from(
                    env_map.get("XDG_STATE_HOME").map(String::as_str),
                    env_map.get("HOME").map(String::as_str),
                )
            } else {
                None
            };
            let state_root_env = explicit_sr.or(fallback_sr.as_deref());
            match resolve_af_executable_with_env(data_dir, None, af_bin_env, state_root_env) {
                Ok(_) => {}
                Err(err) if err.code == "tools_lock_missing" => {
                    return Ok(ProjectionRefreshOutcome::AfUnavailable);
                }
                Err(err) => {
                    return Err(format!("{}: {}", err.code, err.message));
                }
            }
            invoke_af_with_env(opts, af_bin_env, state_root_env)
                .await
                .map_err(|err| format!("{}: {}", err.code, err.message))?
        }
        None => {
            match resolve_af_executable_with_default_xdg(data_dir, None) {
                Ok(_) => {}
                Err(err) if err.code == "tools_lock_missing" => {
                    return Ok(ProjectionRefreshOutcome::AfUnavailable);
                }
                Err(err) => {
                    return Err(format!("{}: {}", err.code, err.message));
                }
            }
            invoke_af_with_options(opts)
                .await
                .map_err(|err| format!("{}: {}", err.code, err.message))?
        }
    };

    if out.timed_out {
        return Err("af status --all --board timed out".to_string());
    }
    if out.code != Some(0) {
        return Err(format!(
            "af status --all --board exited with {:?}: {}",
            out.code,
            out.stderr.trim()
        ));
    }

    let dir = data_dir.to_path_buf();
    let stdout = out.stdout;
    let report =
        tokio::task::spawn_blocking(move || apply(&ProjectionWriter::for_data_dir(&dir), &stdout))
            .await
            .map_err(|err| format!("projection write task failed: {err}"))?
            .map_err(|err| format!("projection write failed: {err}"))?;

    Ok(ProjectionRefreshOutcome::Applied(report))
}

struct RegistryUpdates {
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    signature: Option<u64>,
}

impl RegistryUpdates {
    fn apply_snapshot(
        &mut self,
        writer: &ProjectionWriter,
        raw: &str,
        after_mutation: bool,
    ) -> Result<ProjectionApplyReport, DbError> {
        let snapshot: Value = serde_json::from_str(raw.trim())?;
        let report = writer.apply_snapshot_value(&snapshot)?;
        if report.is_complete() {
            let projects = snapshot["projects"].as_array().expect("validated projects");
            let mut hasher = DefaultHasher::new();
            for project in projects {
                project["id"].hash(&mut hasher);
                project["path"].hash(&mut hasher);
                project
                    .get("kit")
                    .unwrap_or_else(|| &project["board"]["kit"])
                    .hash(&mut hasher);
            }
            let signature = hasher.finish();
            let changed = self.signature != Some(signature);
            if changed {
                provision_missing(&self.db, projects)?;
                self.signature = Some(signature);
            }
            if changed || after_mutation {
                self.realtime.publish_frame(serde_json::json!({
                    "type": "resync",
                    "reason": "projection_updated",
                    "seq": self.realtime.last_broadcast_seq.load(Ordering::Acquire),
                }));
            }
        }
        Ok(report)
    }
}

pub struct AfProjector {
    data_dir: PathBuf,
    poll_interval: Duration,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    shutdown_rx: watch::Receiver<bool>,
    local_stop_tx: watch::Sender<bool>,
    started: AtomicBool,
    stopping: AtomicBool,
    pending_mutation: AtomicBool,
    refresh_notify: Notify,
    refresh_lock: Arc<Mutex<Option<RegistryUpdates>>>,
    tasks: StdMutex<Vec<JoinHandle<()>>>,
}

impl AfProjector {
    pub fn new(
        data_dir: PathBuf,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        shutdown_rx: watch::Receiver<bool>,
    ) -> Arc<Self> {
        Self::new_with_realtime(data_dir, publish_credential, shutdown_rx, None)
    }

    pub(crate) fn new_with_realtime(
        data_dir: PathBuf,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        shutdown_rx: watch::Receiver<bool>,
        services: Option<(Arc<DeskDb>, Arc<Batch4State>)>,
    ) -> Arc<Self> {
        let (local_stop_tx, _) = watch::channel(false);
        let updates = services.map(|(db, realtime)| RegistryUpdates {
            db,
            realtime,
            signature: None,
        });
        #[cfg(any(test, feature = "test-support"))]
        let poll_interval =
            test_poll_interval_from_env().unwrap_or(DEFAULT_PROJECTION_POLL_INTERVAL);
        #[cfg(not(any(test, feature = "test-support")))]
        let poll_interval = DEFAULT_PROJECTION_POLL_INTERVAL;
        Arc::new(Self {
            data_dir,
            poll_interval,
            publish_credential,
            shutdown_rx,
            local_stop_tx,
            started: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            pending_mutation: AtomicBool::new(false),
            refresh_notify: Notify::new(),
            refresh_lock: Arc::new(Mutex::new(updates)),
            tasks: StdMutex::new(Vec::new()),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn new_with_realtime_and_poll_interval(
        data_dir: PathBuf,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        shutdown_rx: watch::Receiver<bool>,
        services: Option<(Arc<DeskDb>, Arc<Batch4State>)>,
        poll_interval: Option<Duration>,
    ) -> Arc<Self> {
        let mut projector =
            Self::new_with_realtime(data_dir, publish_credential, shutdown_rx, services);
        if let Some(interval) = poll_interval
            && let Some(inner) = Arc::get_mut(&mut projector)
        {
            inner.poll_interval = interval.max(Duration::from_millis(20));
        }
        projector
    }

    pub fn start(self: &Arc<Self>) {
        let mut guard = self
            .tasks
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if self.stopping.load(Ordering::SeqCst) || self.started.swap(true, Ordering::SeqCst) {
            return;
        }
        let poll_owner = Arc::clone(self);
        let poll_handle = tokio::spawn(async move {
            poll_owner.run_poll_loop().await;
        });
        let watch_owner = Arc::clone(self);
        let watch_handle = tokio::spawn(async move {
            watch_owner.run_watch_loop().await;
        });
        guard.push(poll_handle);
        guard.push(watch_handle);
    }

    pub fn notify_refresh(&self) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        self.pending_mutation.store(true, Ordering::SeqCst);
        self.refresh_notify.notify_one();
    }

    pub async fn refresh_now(&self) -> Result<ProjectionRefreshOutcome, String> {
        let mut updates = Arc::clone(&self.refresh_lock).lock_owned().await;
        if self.is_stopping() {
            return Ok(ProjectionRefreshOutcome::AfUnavailable);
        }
        #[cfg(any(test, feature = "test-support"))]
        if test_skips_host_default_af(&self.data_dir) {
            return Ok(ProjectionRefreshOutcome::AfUnavailable);
        }
        let after_mutation = self.pending_mutation.swap(false, Ordering::SeqCst);
        refresh_projection_once_inner(
            &self.data_dir,
            None,
            self.publish_credential.as_deref(),
            None,
            move |writer, raw| match updates.as_mut() {
                Some(updates) => updates.apply_snapshot(writer, raw, after_mutation),
                None => writer.apply_snapshot_json(raw),
            },
        )
        .await
    }

    pub async fn shutdown(&self) {
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self
                .tasks
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            self.stopping.store(true, Ordering::SeqCst);
            std::mem::take(&mut *guard)
        };
        let _ = self.local_stop_tx.send(true);
        self.refresh_notify.notify_waiters();
        for handle in handles {
            let mut handle = handle;
            if tokio::time::timeout(SHUTDOWN_JOIN_TIMEOUT, &mut handle)
                .await
                .is_err()
            {
                handle.abort();
                let _ = handle.await;
            }
        }
    }

    fn is_stopping(&self) -> bool {
        self.stopping.load(Ordering::SeqCst)
            || *self.shutdown_rx.borrow()
            || *self.local_stop_tx.borrow()
    }

    fn log_refresh_outcome(trigger: &str, result: Result<ProjectionRefreshOutcome, String>) {
        match result {
            Ok(ProjectionRefreshOutcome::Applied(report)) => {
                if !report.is_complete() {
                    eprintln!(
                        "af projection refresh ({trigger}) partial errors: validation={:?} projects={:?}",
                        report.validation_errors, report.project_errors
                    );
                }
            }
            Ok(ProjectionRefreshOutcome::AfUnavailable) => {}
            Err(err) => {
                eprintln!("af projection refresh ({trigger}) failed: {err}");
            }
        }
    }

    async fn run_poll_loop(self: Arc<Self>) {
        let mut shutdown_rx = self.shutdown_rx.clone();
        let mut local_stop_rx = self.local_stop_tx.subscribe();

        if !self.is_stopping() {
            Self::log_refresh_outcome("startup_poll", self.refresh_now().await);
        }

        let mut ticker = tokio::time::interval(self.poll_interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;

        loop {
            if self.is_stopping() {
                break;
            }
            tokio::select! {
                _ = ticker.tick() => {
                    if self.is_stopping() {
                        break;
                    }
                    Self::log_refresh_outcome("periodic_poll", self.refresh_now().await);
                }
                _ = self.refresh_notify.notified() => {
                    Self::log_refresh_outcome("notified_refresh", self.refresh_now().await);
                }
                _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                    break;
                }
            }
        }
    }

    async fn run_watch_loop(self: Arc<Self>) {
        let mut shutdown_rx = self.shutdown_rx.clone();
        let mut local_stop_rx = self.local_stop_tx.subscribe();
        let mut state = WatchLoopState::default();

        loop {
            if self.is_stopping() {
                break;
            }
            #[cfg(any(test, feature = "test-support"))]
            if test_skips_host_default_af(&self.data_dir) {
                if sleep_interruptible(self.poll_interval, &mut local_stop_rx, &mut shutdown_rx)
                    .await
                {
                    break;
                }
                continue;
            }
            let mut argv = vec![
                "status".to_string(),
                "--all".to_string(),
                "--watch".to_string(),
                "--events".to_string(),
            ];
            if let Some(ref cursor) = state.watch_cursor
                && state.cursor_flag_supported
            {
                argv.push("--cursor".to_string());
                argv.push(cursor.clone());
            } else if let Some(seq) = state.watch_since_seq
                && state.since_seq_flag_supported
            {
                argv.push("--since-seq".to_string());
                argv.push(seq.to_string());
            }

            let started_at = Instant::now();
            let mut stream = match spawn_af_streaming(
                &self.data_dir,
                &self.data_dir,
                &argv,
                AfCallKind::Read,
                false,
                self.publish_credential.clone(),
            )
            .await
            {
                Ok(stream) => stream,
                Err(err) if err.code == "tools_lock_missing" => {
                    if sleep_interruptible(self.poll_interval, &mut local_stop_rx, &mut shutdown_rx)
                        .await
                    {
                        break;
                    }
                    continue;
                }
                Err(_) => {
                    state.error_streak = state.error_streak.saturating_add(1);
                    let delay =
                        exp_backoff(WATCH_BACKOFF_BASE, WATCH_BACKOFF_MAX, state.error_streak);
                    if sleep_interruptible(delay, &mut local_stop_rx, &mut shutdown_rx).await {
                        break;
                    }
                    continue;
                }
            };

            let stdout = stream.child.stdout.take();
            let stderr = stream.child.stderr.take();
            let stderr_task = tokio::spawn(async move {
                match stderr {
                    Some(pipe) => read_bounded_tail(pipe, WATCH_STDERR_MAX_BYTES).await,
                    None => String::new(),
                }
            });

            let mut valid_lines: u64 = 0;
            let mut max_seq_this_run: Option<u64> = None;
            let mut stopped = false;

            if let Some(pipe) = stdout {
                let mut lines = BufReader::new(pipe).lines();
                loop {
                    tokio::select! {
                        line_res = lines.next_line() => {
                            match line_res {
                                Ok(Some(line)) => {
                                    let trimmed = line.trim();
                                    if trimmed.is_empty() {
                                        continue;
                                    }
                                    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed)
                                        && is_watch_event_object(&parsed)
                                    {
                                        valid_lines += 1;
                                        if let Some(seq) = extract_watch_seq(&parsed)
                                            && max_seq_this_run.is_none_or(|prev| seq > prev)
                                        {
                                            max_seq_this_run = Some(seq);
                                        }
                                        state.error_streak = 0;
                                        self.refresh_notify.notify_one();
                                    }
                                }
                                Ok(None) | Err(_) => break,
                            }
                        }
                        _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                            stopped = true;
                            let _ = stream.child.kill().await;
                            break;
                        }
                    }
                }
            }

            let exit_code = if stopped {
                let status = stream.child.wait().await.ok();
                let code = status.and_then(|s| s.code());
                let _ = stream.record_audit(code);
                let _ = stderr_task.await;
                break;
            } else {
                tokio::select! {
                    status = stream.child.wait() => status.ok().and_then(|s| s.code()),
                    _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                        let _ = stream.child.kill().await;
                        let status = stream.child.wait().await.ok();
                        let code = status.and_then(|s| s.code());
                        let _ = stream.record_audit(code);
                        let _ = stderr_task.await;
                        break;
                    }
                }
            };
            let _ = stream.record_audit(exit_code);

            let stderr_text = stderr_task.await.unwrap_or_default();
            let delay = decide_watch_restart(
                &mut state,
                exit_code,
                &stderr_text,
                valid_lines,
                max_seq_this_run,
                started_at.elapsed(),
                WATCH_TIMEOUT_WINDOW,
            );
            if !delay.is_zero()
                && sleep_interruptible(delay, &mut local_stop_rx, &mut shutdown_rx).await
            {
                break;
            }
        }
    }
}

#[derive(Debug, Clone)]
struct WatchLoopState {
    watch_cursor: Option<String>,
    watch_since_seq: Option<u64>,
    cursor_flag_supported: bool,
    since_seq_flag_supported: bool,
    error_streak: u32,
    no_progress_streak: u32,
}

impl Default for WatchLoopState {
    fn default() -> Self {
        Self {
            watch_cursor: None,
            watch_since_seq: None,
            cursor_flag_supported: true,
            since_seq_flag_supported: true,
            error_streak: 0,
            no_progress_streak: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ParsedWatchCursor {
    stream_seq: u64,
    global_seq: u64,
    runs: BTreeMap<(String, String), u64>,
}

fn parse_watch_cursor_parts(token: &str) -> Option<ParsedWatchCursor> {
    if token.is_empty() || token.len() > MAX_WATCH_CURSOR_BYTES {
        return None;
    }
    if token
        .bytes()
        .any(|b| b.is_ascii_control() || b.is_ascii_whitespace())
    {
        return None;
    }
    let body = token.strip_prefix("v1:")?;
    let (header, runs_part) = match body.split_once(';') {
        Some((h, r)) => (h, Some(r)),
        None => (body, None),
    };
    let (stream_str, global_str) = header.split_once(':')?;
    let stream_seq = stream_str.parse::<u64>().ok()?;
    let global_seq = global_str.parse::<u64>().ok()?;
    let mut runs = BTreeMap::new();
    if let Some(raw_runs) = runs_part
        && !raw_runs.is_empty()
    {
        for entry in raw_runs.split(',') {
            let (key, seq_str) = entry.split_once('=')?;
            let (project_id, run_id) = key.split_once('/')?;
            if project_id.is_empty() || run_id.is_empty() {
                return None;
            }
            let seq = seq_str.parse::<u64>().ok()?;
            runs.insert((project_id.to_string(), run_id.to_string()), seq);
        }
    }
    Some(ParsedWatchCursor {
        stream_seq,
        global_seq,
        runs,
    })
}

fn cursor_progressed(prev: Option<&str>, next: Option<&str>) -> bool {
    let Some(next_raw) = next else {
        return false;
    };
    let Some(next_parsed) = parse_watch_cursor_parts(next_raw) else {
        return false;
    };
    let Some(prev_parsed) = prev.and_then(parse_watch_cursor_parts) else {
        return next_parsed.stream_seq > 0
            || next_parsed.global_seq > 0
            || !next_parsed.runs.is_empty();
    };
    if next_parsed.global_seq > prev_parsed.global_seq {
        return true;
    }
    for (k, next_seq) in &next_parsed.runs {
        match prev_parsed.runs.get(k) {
            Some(prev_seq) if next_seq > prev_seq => return true,
            None => return true,
            _ => {}
        }
    }
    false
}

fn decide_watch_restart(
    state: &mut WatchLoopState,
    exit_code: Option<i32>,
    stderr_text: &str,
    valid_lines: u64,
    max_seq_this_run: Option<u64>,
    elapsed: Duration,
    timeout_window: Duration,
) -> Duration {
    let prev_cursor = state.watch_cursor.clone();
    let prev_seq = state.watch_since_seq;
    let resumed_cursor = parse_resume_cursor(stderr_text);
    let cursor_advanced = cursor_progressed(prev_cursor.as_deref(), resumed_cursor.as_deref());
    let seq_advanced = max_seq_this_run.is_some_and(|s| prev_seq.is_none_or(|p| s > p));
    let lower_stderr = stderr_text.to_ascii_lowercase();
    let cursor_omitted_for_size = resumed_cursor.is_none()
        && (lower_stderr.contains("65536")
            || lower_stderr.contains("65,536")
            || lower_stderr.contains("omitted"));

    if let Some(ref cur) = resumed_cursor {
        if let Some(parsed) = parse_watch_cursor_parts(cur)
            && parsed.stream_seq > 0
            && state
                .watch_since_seq
                .is_none_or(|prev| parsed.stream_seq > prev)
        {
            state.watch_since_seq = Some(parsed.stream_seq);
        }
        state.watch_cursor = Some(cur.clone());
    } else if cursor_omitted_for_size {
        state.watch_cursor = None;
    }
    if seq_advanced && let Some(seq) = max_seq_this_run {
        state.watch_since_seq = Some(seq);
    }

    if exit_code == Some(2) {
        let lower = stderr_text.to_ascii_lowercase();
        if lower.contains("--cursor") && (lower.contains("unexpected") || lower.contains("unknown"))
        {
            state.cursor_flag_supported = false;
            state.watch_cursor = None;
        } else if lower.contains("--since-seq")
            && (lower.contains("unexpected") || lower.contains("unknown"))
        {
            state.since_seq_flag_supported = false;
            state.watch_since_seq = None;
        } else if lower.contains("cursor") {
            state.watch_cursor = None;
        } else if lower.contains("since-seq") || lower.contains("since_seq") {
            state.watch_since_seq = None;
        }
        state.no_progress_streak = state.no_progress_streak.saturating_add(1);
        return exp_backoff(
            WATCH_NO_PROGRESS_BACKOFF_BASE,
            WATCH_NO_PROGRESS_BACKOFF_MAX,
            state.no_progress_streak,
        );
    }

    let progressed = cursor_advanced || seq_advanced;
    if exit_code == Some(1) {
        if progressed || elapsed >= timeout_window {
            state.error_streak = 0;
            state.no_progress_streak = 0;
            if resumed_cursor.is_none() && prev_cursor.is_none() {
                state.watch_cursor = None;
            }
            return Duration::ZERO;
        }
        state.no_progress_streak = state.no_progress_streak.saturating_add(1);
        return exp_backoff(
            WATCH_NO_PROGRESS_BACKOFF_BASE,
            WATCH_NO_PROGRESS_BACKOFF_MAX,
            state.no_progress_streak,
        );
    }

    if exit_code == Some(0) {
        if progressed && valid_lines > 0 {
            state.error_streak = 0;
            state.no_progress_streak = 0;
            return Duration::ZERO;
        }
        state.no_progress_streak = state.no_progress_streak.saturating_add(1);
        return exp_backoff(
            WATCH_NO_PROGRESS_BACKOFF_BASE,
            WATCH_NO_PROGRESS_BACKOFF_MAX,
            state.no_progress_streak,
        );
    }

    state.error_streak = state.error_streak.saturating_add(1);
    exp_backoff(WATCH_BACKOFF_BASE, WATCH_BACKOFF_MAX, state.error_streak)
}

fn is_watch_event_object(parsed: &Value) -> bool {
    let Some(obj) = parsed.as_object() else {
        return false;
    };
    if obj.is_empty() {
        return false;
    }
    const WATCH_KEYS: &[&str] = &[
        "watch_seq",
        "global_seq",
        "seq",
        "sequence",
        "event",
        "kind",
        "type",
        "run",
        "project",
        "ts",
        "at",
        "card_state",
        "state",
        "action",
        "payload",
    ];
    WATCH_KEYS.iter().any(|k| obj.contains_key(*k))
}

fn extract_watch_seq(parsed: &Value) -> Option<u64> {
    parsed
        .get("watch_seq")
        .or_else(|| parsed.get("global_seq"))
        .or_else(|| parsed.get("seq"))
        .or_else(|| parsed.get("sequence"))
        .and_then(Value::as_u64)
        .filter(|&seq| seq > 0)
}

fn parse_resume_cursor(stderr: &str) -> Option<String> {
    for line in stderr.lines().rev() {
        if let Some(idx) = line.find("--cursor ") {
            let rest = line[idx + "--cursor ".len()..].trim();
            let token = rest.split_whitespace().next()?;
            if parse_watch_cursor_parts(token).is_some() {
                return Some(token.to_string());
            }
        }
    }
    None
}

async fn read_bounded_tail<R: tokio::io::AsyncRead + Unpin>(
    mut pipe: R,
    max_bytes: usize,
) -> String {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > max_bytes {
                    let drop_len = buf.len() - max_bytes;
                    buf.drain(..drop_len);
                }
            }
        }
    }
    String::from_utf8_lossy(&buf).into_owned()
}

fn exp_backoff(base: Duration, max: Duration, streak: u32) -> Duration {
    let shift = streak.saturating_sub(1).min(16);
    let mult = 1u32.checked_shl(shift).unwrap_or(u32::MAX);
    base.saturating_mul(mult).min(max)
}

async fn wait_for_stop(
    local_stop_rx: &mut watch::Receiver<bool>,
    shutdown_rx: &mut watch::Receiver<bool>,
) {
    loop {
        if *local_stop_rx.borrow() || *shutdown_rx.borrow() {
            return;
        }
        tokio::select! {
            res = local_stop_rx.changed() => {
                if res.is_err() || *local_stop_rx.borrow() {
                    return;
                }
            }
            res = shutdown_rx.changed() => {
                if res.is_err() || *shutdown_rx.borrow() {
                    return;
                }
            }
        }
    }
}

async fn sleep_interruptible(
    duration: Duration,
    local_stop_rx: &mut watch::Receiver<bool>,
    shutdown_rx: &mut watch::Receiver<bool>,
) -> bool {
    if *local_stop_rx.borrow() || *shutdown_rx.borrow() {
        return true;
    }
    tokio::select! {
        _ = tokio::time::sleep(duration) => false,
        _ = wait_for_stop(local_stop_rx, shutdown_rx) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn extract_watch_seq_prefers_watch_seq_and_global_seq_and_rejects_zero() {
        assert_eq!(
            extract_watch_seq(&json!({"watch_seq": 42, "global_seq": 10, "seq": 3})),
            Some(42)
        );
        assert_eq!(
            extract_watch_seq(&json!({"global_seq": 19, "seq": 3})),
            Some(19)
        );
        assert_eq!(extract_watch_seq(&json!({"seq": 7})), Some(7));
        assert_eq!(extract_watch_seq(&json!({"watch_seq": 0})), None);
        assert_eq!(extract_watch_seq(&json!({"seq": 0})), None);
    }

    #[test]
    fn parse_resume_cursor_validates_v1_grammar_and_rejects_malformed_or_oversized() {
        assert_eq!(
            parse_resume_cursor(
                "rotated; resume with --cursor v1:1000:12;proj-a/run-1=45,proj-b/run-2=9"
            ),
            Some("v1:1000:12;proj-a/run-1=45,proj-b/run-2=9".to_string())
        );
        assert_eq!(
            parse_resume_cursor("resume --cursor v1:10:0"),
            Some("v1:10:0".to_string())
        );
        assert_eq!(parse_resume_cursor("invalid --cursor value"), None);
        assert_eq!(parse_resume_cursor("error --cursor v2:1:2"), None);
        assert_eq!(parse_resume_cursor("error --cursor v1:1:2;badentry"), None);
        let huge = format!(
            "resume --cursor v1:1:1;p/{}=1",
            "a".repeat(MAX_WATCH_CURSOR_BYTES)
        );
        assert_eq!(parse_resume_cursor(&huge), None);
    }

    #[test]
    fn decide_watch_restart_implements_section_10_exit_1_rotation_timeout_and_backoff() {
        let mut state = WatchLoopState::default();
        let d1 = decide_watch_restart(
            &mut state,
            Some(1),
            "max events; resume with --cursor v1:1000:5;p1/r1=10",
            1000,
            Some(1000),
            Duration::from_secs(1),
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d1, Duration::ZERO);
        assert_eq!(state.watch_cursor.as_deref(), Some("v1:1000:5;p1/r1=10"));
        assert_eq!(state.watch_since_seq, Some(1000));
        assert_eq!(state.no_progress_streak, 0);

        let d2 = decide_watch_restart(
            &mut state,
            Some(1),
            "watch timed out at watch_seq=1000",
            0,
            None,
            WATCH_TIMEOUT_WINDOW,
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d2, Duration::ZERO);
        assert_eq!(
            state.watch_cursor.as_deref(),
            Some("v1:1000:5;p1/r1=10"),
            "3600s timeout must retain last --cursor"
        );

        let d3 = decide_watch_restart(
            &mut state,
            Some(1),
            "exited early without progress",
            0,
            None,
            Duration::from_secs(2),
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d3, Duration::from_millis(1000));
        let d4 = decide_watch_restart(
            &mut state,
            Some(1),
            "exited early without progress",
            0,
            None,
            Duration::from_secs(2),
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d4, Duration::from_millis(2000));

        let d5 = decide_watch_restart(
            &mut state,
            Some(1),
            "cursor omitted (>65,536 B), resume with --since-seq 2000",
            1000,
            Some(2000),
            Duration::from_secs(3),
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d5, Duration::ZERO);
        assert_eq!(state.watch_cursor, None);
        assert_eq!(state.watch_since_seq, Some(2000));
        assert_eq!(state.no_progress_streak, 0);

        let d6 = decide_watch_restart(
            &mut state,
            Some(0),
            "",
            0,
            None,
            Duration::from_millis(5),
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d6, Duration::from_millis(1000));
        let d7 = decide_watch_restart(
            &mut state,
            Some(0),
            "",
            1,
            None,
            Duration::from_millis(5),
            WATCH_TIMEOUT_WINDOW,
        );
        assert_eq!(d7, Duration::from_millis(2000));
    }

    #[test]
    fn is_watch_event_object_rejects_empty_and_stub_objects() {
        assert!(!is_watch_event_object(&json!({})));
        assert!(!is_watch_event_object(&json!({"ok": true})));
        assert!(!is_watch_event_object(&json!(42)));
        assert!(is_watch_event_object(
            &json!({"watch_seq": 1, "event": "run.started"})
        ));
        assert!(is_watch_event_object(
            &json!({"event": "run.updated", "run": "r1"})
        ));
    }

    #[test]
    fn resync_tracks_committed_registry_and_explicit_mutations_only() {
        let dir = std::env::temp_dir().join(format!("af-proj-registry-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("mkdir");
        let writer = ProjectionWriter::for_data_dir(&dir);
        let db = Arc::new(
            DeskDb::open(
                &dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open desk db"),
        );
        let realtime = Arc::new(Batch4State::default());
        realtime.last_broadcast_seq.store(42, Ordering::Release);
        let mut frames = realtime.subscribe_frames();
        let mut updates = RegistryUpdates {
            db: Arc::clone(&db),
            realtime,
            signature: None,
        };
        let mut apply = |projects: &Value, after_mutation: bool, expected: bool| {
            let raw = json!({"schema": "af-board/1", "projects": projects}).to_string();
            let report = updates
                .apply_snapshot(&writer, &raw, after_mutation)
                .expect("apply board");
            if expected {
                let frame = frames.try_recv().expect("projection resync");
                assert_eq!(
                    serde_json::from_str::<Value>(&frame).unwrap(),
                    json!({"type": "resync", "reason": "projection_updated", "seq": 42})
                );
            }
            assert!(matches!(
                frames.try_recv(),
                Err(tokio::sync::broadcast::error::TryRecvError::Empty)
            ));
            report
        };
        let empty = json!([]);
        apply(&empty, false, true);
        apply(&empty, false, false);
        let mut projects = json!([
            {"id": "a", "path": "/a", "board": {"runs": [], "kit": {"version": 1}}},
            {"id": "b", "path": "/b", "board": {"runs": []}}
        ]);
        apply(&projects, false, true);
        assert_eq!(db.get_project("a").expect("provisioned project").path, "/a");
        projects[0]["board"]["runs"] =
            json!([{"run": "r1", "desired": "done", "card_state": "PR_OPEN"}]);
        assert!(apply(&projects, false, false).is_complete());
        apply(&projects, true, true);
        projects[0]["path"] = json!("/moved");
        apply(&projects, false, true);
        projects[0]["board"]["kit"]["version"] = json!(2);
        apply(&projects, false, true);
        projects[0]["kit"] = json!({"version": 3});
        apply(&projects, false, true);
        projects.as_array_mut().unwrap().reverse();
        apply(&projects, false, true);
        let partial = json!([
            {"id": "c", "path": "/c", "board": {"runs": []}},
            {"id": "b", "error": "busy"}
        ]);
        assert!(!apply(&partial, true, false).is_complete());
        assert!(db.get_project("c").is_err());
        apply(&projects, false, false);
        apply(&empty, false, true);
        apply(&empty, false, false);
        db.close().expect("close desk db");
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn start_followed_immediately_by_shutdown_drains_all_handles_without_race() {
        let dir = std::env::temp_dir().join(format!(
            "af-proj-lifecycle-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let fake_af = dir.join("fake-af");
        fs::write(&fake_af, "#!/bin/sh\nexit 1\n").expect("write fake af");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod");
        }
        fs::write(
            dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
        )
        .expect("write tools.lock.json");
        let (_tx, rx) = watch::channel(false);
        let projector = AfProjector::new(dir.clone(), None, rx);
        projector.start();
        {
            let guard = projector.tasks.lock().expect("lock tasks");
            assert_eq!(guard.len(), 2);
        }
        projector.shutdown().await;
        {
            let guard = projector.tasks.lock().expect("lock tasks");
            assert!(guard.is_empty());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
