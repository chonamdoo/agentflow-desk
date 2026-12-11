use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use af_desk_db::{ProjectionApplyReport, ProjectionWriter};
use serde_json::Value;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Mutex, Notify, watch};
use tokio::task::JoinHandle;

use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, default_xdg_af_state_root_if_locked_from, invoke_af_with_env,
    invoke_af_with_options, resolve_af_executable_with_default_xdg, resolve_af_executable_with_env,
};
use crate::publish_credential::{
    PublishCredentialHandle, strip_publish_credential_env_with_isolation,
};

pub const DEFAULT_PROJECTION_POLL_INTERVAL: Duration = Duration::from_secs(10);
const DEFAULT_BOARD_TIMEOUT: Duration = Duration::from_secs(15);
const WATCH_BACKOFF_BASE: Duration = Duration::from_secs(2);
const WATCH_BACKOFF_MAX: Duration = Duration::from_secs(30);
const WATCH_NO_PROGRESS_BACKOFF_MAX: Duration = Duration::from_secs(60);
const WATCH_HEALTHY_AFTER: Duration = Duration::from_secs(5);
const SHUTDOWN_JOIN_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectionRefreshOutcome {
    AfUnavailable,
    Applied(ProjectionApplyReport),
}

pub async fn refresh_projection_once(
    data_dir: &Path,
    timeout: Option<Duration>,
    publish_credential: Option<&PublishCredentialHandle>,
) -> Result<ProjectionRefreshOutcome, String> {
    refresh_projection_once_with_env(data_dir, timeout, publish_credential, None).await
}

pub async fn refresh_projection_once_with_env(
    data_dir: &Path,
    timeout: Option<Duration>,
    publish_credential: Option<&PublishCredentialHandle>,
    env_override: Option<&BTreeMap<String, String>>,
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
            if resolve_af_executable_with_env(data_dir, None, af_bin_env, state_root_env).is_err() {
                return Ok(ProjectionRefreshOutcome::AfUnavailable);
            }
            invoke_af_with_env(opts, af_bin_env, state_root_env)
                .await
                .map_err(|err| format!("{}: {}", err.code, err.message))?
        }
        None => {
            if resolve_af_executable_with_default_xdg(data_dir, None).is_err() {
                return Ok(ProjectionRefreshOutcome::AfUnavailable);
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
    let report = tokio::task::spawn_blocking(move || {
        ProjectionWriter::for_data_dir(&dir).apply_snapshot_json(&stdout)
    })
    .await
    .map_err(|err| format!("projection write task failed: {err}"))?
    .map_err(|err| format!("projection write failed: {err}"))?;

    Ok(ProjectionRefreshOutcome::Applied(report))
}

pub struct AfProjector {
    data_dir: PathBuf,
    poll_interval: Duration,
    publish_credential: Option<Arc<PublishCredentialHandle>>,
    shutdown_rx: watch::Receiver<bool>,
    local_stop_tx: watch::Sender<bool>,
    started: AtomicBool,
    stopping: AtomicBool,
    pending_refresh: AtomicBool,
    refresh_notify: Arc<Notify>,
    refresh_lock: Mutex<()>,
    tasks: Mutex<Vec<JoinHandle<()>>>,
}

impl AfProjector {
    pub fn new(
        data_dir: PathBuf,
        publish_credential: Option<Arc<PublishCredentialHandle>>,
        shutdown_rx: watch::Receiver<bool>,
    ) -> Arc<Self> {
        let (local_stop_tx, _) = watch::channel(false);
        Arc::new(Self {
            data_dir,
            poll_interval: DEFAULT_PROJECTION_POLL_INTERVAL,
            publish_credential,
            shutdown_rx,
            local_stop_tx,
            started: AtomicBool::new(false),
            stopping: AtomicBool::new(false),
            pending_refresh: AtomicBool::new(false),
            refresh_notify: Arc::new(Notify::new()),
            refresh_lock: Mutex::new(()),
            tasks: Mutex::new(Vec::new()),
        })
    }

    pub fn start(self: &Arc<Self>) {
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
        let tasks_ref = Arc::clone(self);
        tokio::spawn(async move {
            let mut guard = tasks_ref.tasks.lock().await;
            if tasks_ref.stopping.load(Ordering::SeqCst) {
                poll_handle.abort();
                watch_handle.abort();
                return;
            }
            guard.push(poll_handle);
            guard.push(watch_handle);
        });
    }

    pub fn notify_refresh(&self) {
        if self.stopping.load(Ordering::SeqCst) {
            return;
        }
        self.pending_refresh.store(true, Ordering::SeqCst);
        self.refresh_notify.notify_one();
    }

    pub async fn refresh_now(&self) -> Result<ProjectionRefreshOutcome, String> {
        let _guard = self.refresh_lock.lock().await;
        if self.is_stopping() {
            return Ok(ProjectionRefreshOutcome::AfUnavailable);
        }
        refresh_projection_once(&self.data_dir, None, self.publish_credential.as_deref()).await
    }

    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::SeqCst);
        let _ = self.local_stop_tx.send(true);
        self.refresh_notify.notify_waiters();
        let handles: Vec<JoinHandle<()>> = {
            let mut guard = self.tasks.lock().await;
            std::mem::take(&mut *guard)
        };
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

    async fn run_poll_loop(self: Arc<Self>) {
        let mut shutdown_rx = self.shutdown_rx.clone();
        let mut local_stop_rx = self.local_stop_tx.subscribe();

        if !self.is_stopping() {
            let _ = self.refresh_now().await;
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
                    let _ = self.refresh_now().await;
                }
                _ = self.refresh_notify.notified() => {
                    while self.pending_refresh.swap(false, Ordering::SeqCst) {
                        if self.is_stopping() {
                            return;
                        }
                        let _ = self.refresh_now().await;
                    }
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
        let mut watch_cursor: Option<String> = None;
        let mut watch_since_seq: Option<u64> = None;
        let mut cursor_flag_supported = true;
        let mut since_seq_flag_supported = true;
        let mut error_streak: u32 = 0;
        let mut no_progress_streak: u32 = 0;

        loop {
            if self.is_stopping() {
                break;
            }
            let Ok(exe_path) = resolve_af_executable_with_default_xdg(&self.data_dir, None) else {
                if sleep_interruptible(self.poll_interval, &mut local_stop_rx, &mut shutdown_rx)
                    .await
                {
                    break;
                }
                continue;
            };

            let probed_state_root = self.probe_state_root_if_needed().await;
            let mut argv = vec![
                "status".to_string(),
                "--all".to_string(),
                "--watch".to_string(),
                "--events".to_string(),
            ];
            if let Some(ref cursor) = watch_cursor
                && cursor_flag_supported
            {
                argv.push("--cursor".to_string());
                argv.push(cursor.clone());
            } else if let Some(seq) = watch_since_seq
                && since_seq_flag_supported
            {
                argv.push("--since-seq".to_string());
                argv.push(seq.to_string());
            }

            let mut cmd = Command::new(&exe_path);
            cmd.args(&argv)
                .current_dir(&self.data_dir)
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            strip_publish_credential_env_with_isolation(
                &mut cmd,
                self.publish_credential.is_some(),
            );
            cmd.env_remove("AF_HUMAN_SURFACE");
            if let Some(ref sr) = probed_state_root {
                cmd.env("AGENT_FLOW_STATE_ROOT", sr);
            }

            let started_at = Instant::now();
            let mut child = match cmd.spawn() {
                Ok(child) => child,
                Err(_) => {
                    error_streak = error_streak.saturating_add(1);
                    let delay = exp_backoff(WATCH_BACKOFF_BASE, WATCH_BACKOFF_MAX, error_streak);
                    if sleep_interruptible(delay, &mut local_stop_rx, &mut shutdown_rx).await {
                        break;
                    }
                    continue;
                }
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();
            let stderr_task = tokio::spawn(async move {
                let mut buf = Vec::new();
                if let Some(mut pipe) = stderr {
                    let _ = pipe.read_to_end(&mut buf).await;
                }
                String::from_utf8_lossy(&buf).into_owned()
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
                                    if let Ok(parsed) = serde_json::from_str::<Value>(trimmed) {
                                        valid_lines += 1;
                                        if let Some(seq) = extract_watch_seq(&parsed)
                                            && max_seq_this_run.is_none_or(|prev| seq > prev)
                                        {
                                            max_seq_this_run = Some(seq);
                                        }
                                        error_streak = 0;
                                    }
                                    self.notify_refresh();
                                }
                                Ok(None) | Err(_) => break,
                            }
                        }
                        _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                            stopped = true;
                            let _ = child.kill().await;
                            break;
                        }
                    }
                }
            }

            let exit_code = if stopped {
                let _ = child.wait().await;
                let _ = stderr_task.await;
                break;
            } else {
                tokio::select! {
                    status = child.wait() => status.ok().and_then(|s| s.code()),
                    _ = wait_for_stop(&mut local_stop_rx, &mut shutdown_rx) => {
                        let _ = child.kill().await;
                        let _ = child.wait().await;
                        let _ = stderr_task.await;
                        break;
                    }
                }
            };

            let stderr_text = stderr_task.await.unwrap_or_default();
            let prev_cursor = watch_cursor.clone();
            let prev_seq = watch_since_seq;
            let resumed_cursor = parse_resume_cursor(&stderr_text);
            let cursor_advanced = resumed_cursor.is_some() && resumed_cursor != prev_cursor;
            let seq_advanced = max_seq_this_run.is_some_and(|s| prev_seq.is_none_or(|p| s > p));

            if cursor_advanced {
                watch_cursor = resumed_cursor;
            } else if seq_advanced && resumed_cursor.is_none() {
                watch_cursor = None;
            }
            if seq_advanced && let Some(seq) = max_seq_this_run {
                watch_since_seq = Some(seq);
            }

            let mut use_no_progress_backoff = false;
            if exit_code == Some(2) {
                let lower = stderr_text.to_ascii_lowercase();
                if lower.contains("--cursor")
                    && (lower.contains("unexpected") || lower.contains("unknown"))
                {
                    cursor_flag_supported = false;
                    watch_cursor = None;
                    use_no_progress_backoff = true;
                } else if lower.contains("--since-seq")
                    && (lower.contains("unexpected") || lower.contains("unknown"))
                {
                    since_seq_flag_supported = false;
                    watch_since_seq = None;
                    use_no_progress_backoff = true;
                } else if lower.contains("cursor") {
                    watch_cursor = None;
                    use_no_progress_backoff = true;
                } else if lower.contains("since-seq") || lower.contains("since_seq") {
                    watch_since_seq = None;
                    use_no_progress_backoff = true;
                }
            }

            let healthy_window = started_at.elapsed() >= WATCH_HEALTHY_AFTER;
            let made_progress = valid_lines > 0
                && (cursor_advanced
                    || seq_advanced
                    || (prev_cursor.is_none() && max_seq_this_run.is_none()));

            let delay = if exit_code == Some(0) && made_progress {
                error_streak = 0;
                no_progress_streak = 0;
                Duration::from_millis(100)
            } else if use_no_progress_backoff || (exit_code == Some(0) && !made_progress) {
                no_progress_streak = no_progress_streak.saturating_add(1);
                exp_backoff(
                    WATCH_BACKOFF_BASE,
                    WATCH_NO_PROGRESS_BACKOFF_MAX,
                    no_progress_streak,
                )
            } else if healthy_window && made_progress {
                error_streak = 0;
                no_progress_streak = 0;
                WATCH_BACKOFF_BASE
            } else {
                error_streak = error_streak.saturating_add(1);
                exp_backoff(WATCH_BACKOFF_BASE, WATCH_BACKOFF_MAX, error_streak)
            };

            if sleep_interruptible(delay, &mut local_stop_rx, &mut shutdown_rx).await {
                break;
            }
        }
    }

    async fn probe_state_root_if_needed(&self) -> Option<PathBuf> {
        if std::env::var("AGENT_FLOW_STATE_ROOT")
            .ok()
            .is_some_and(|v| !v.trim().is_empty())
        {
            return None;
        }
        let argv = vec!["state-root".to_string()];
        let out = invoke_af_with_options(AfInvokeOptions {
            home_dir: &self.data_dir,
            cwd: &self.data_dir,
            argv: &argv,
            kind: AfCallKind::Read,
            human: false,
            timeout_override: Some(Duration::from_secs(5)),
            kill_grace_override: None,
            state_root_override: None,
            publish_credential: self.publish_credential.as_deref(),
        })
        .await
        .ok()?;
        if out.timed_out || out.code != Some(0) {
            return None;
        }
        let parsed: Value = serde_json::from_str(out.stdout.trim()).ok()?;
        parsed
            .get("resolved")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
    }
}

fn extract_watch_seq(parsed: &Value) -> Option<u64> {
    parsed
        .get("seq")
        .or_else(|| parsed.get("sequence"))
        .and_then(Value::as_u64)
}

fn parse_resume_cursor(stderr: &str) -> Option<String> {
    for line in stderr.lines().rev() {
        if let Some(idx) = line.find("--cursor ") {
            let rest = line[idx + "--cursor ".len()..].trim();
            let token = rest.split_whitespace().next()?;
            if !token.is_empty() {
                return Some(token.to_string());
            }
        }
    }
    None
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
