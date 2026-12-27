use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Once};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::cli::DEFAULT_SERVER_PORT;
use anyhow::{Context, Result, bail};
use desk_protocol::{
    DeskClient, DiscoveredDesk, EXIT_UNKNOWN_MIGRATIONS, ProcessIdentity, discover_local_desk,
    inspect_process as inspect_os_process, resolve_desk_home,
};
use serde::{Deserialize, Serialize};

pub(crate) mod leftover;

const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(250);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(18);
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(25);
const SIGKILL_REAP_TIMEOUT: Duration = Duration::from_millis(500);
const RECOVERY_TERM_GRACE: Duration = Duration::from_secs(3);
const RECOVERY_KILL_GRACE: Duration = Duration::from_secs(2);
const RECOVERY_POLL_INTERVAL: Duration = Duration::from_millis(50);
const LOG_FILENAME: &str = "gpui-server.log";
const LOG_ROTATE_LIMIT_BYTES: u64 = 5 * 1024 * 1024;
const LOG_TAIL_MAX_LINES: usize = 40;
const LOG_TAIL_MAX_BYTES: usize = 4096;
const PORT_CANDIDATES: [u16; 2] = [DEFAULT_SERVER_PORT, 0];

#[cfg(windows)]
const NODE_EXE_NAME: &str = "node.exe";
#[cfg(not(windows))]
const NODE_EXE_NAME: &str = "node";
#[cfg(windows)]
const RUST_SERVER_EXE_NAME: &str = "af-desk-server.exe";
#[cfg(not(windows))]
const RUST_SERVER_EXE_NAME: &str = "af-desk-server";
#[cfg(windows)]
const AF_EXE_NAME: &str = "af.exe";
#[cfg(not(windows))]
const AF_EXE_NAME: &str = "af";
#[cfg(windows)]
const AFX_EXE_NAME: &str = "afx.exe";
#[cfg(not(windows))]
const AFX_EXE_NAME: &str = "afx";

const AF_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const AF_PROBE_WAIT_POLL: Duration = Duration::from_millis(25);

static BUNDLED_AF_TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static LATEST_BUNDLED_AF_REPORT: std::sync::RwLock<Option<BundledAfSyncReport>> =
    std::sync::RwLock::new(None);

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BundledAfSyncReport {
    pub state_root: Option<PathBuf>,
    pub current_bin_dir: Option<PathBuf>,
    pub tools_resolve_error: Option<String>,
}

pub fn latest_bundled_af_sync_report() -> Option<BundledAfSyncReport> {
    LATEST_BUNDLED_AF_REPORT
        .read()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn store_bundled_af_sync_report(report: Option<BundledAfSyncReport>) {
    let mut slot = LATEST_BUNDLED_AF_REPORT
        .write()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *slot = report;
}

fn existing_current_bin_dir(state_root: &Path) -> Option<PathBuf> {
    let dir = state_root.join("install").join("current");
    dir.is_dir().then_some(dir)
}

fn run_command_output_with_timeout(
    command: &mut Command,
    timeout: Duration,
    label: &str,
) -> Result<std::process::Output> {
    command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .with_context(|| format!("failed to execute {label}"))?;
    let pid = child.id();
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let (stdout_tx, stdout_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let (stderr_tx, stderr_rx) = std::sync::mpsc::channel::<Vec<u8>>();
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout_pipe {
            let _ = out.read_to_end(&mut buf);
        }
        let _ = stdout_tx.send(buf);
    });
    thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut err) = stderr_pipe {
            let _ = err.read_to_end(&mut buf);
        }
        let _ = stderr_tx.send(buf);
    });
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(err) => {
                return Err(err).with_context(|| format!("failed while waiting for {label}"));
            }
        }
        let now = Instant::now();
        if now >= deadline {
            #[cfg(unix)]
            send_signal_to_child(pid, "-KILL", true);
            let _ = child.kill();
            let _ = wait_for_exit(&mut child, SIGKILL_REAP_TIMEOUT);
            bail!("{label} timed out after {}ms", timeout.as_millis());
        }
        thread::sleep(AF_PROBE_WAIT_POLL.min(deadline.saturating_duration_since(now)));
    };
    let stdout = match stdout_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(buf) => buf,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Vec::new(),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            bail!(
                "{label} stdout read timed out after {}ms",
                timeout.as_millis()
            );
        }
    };
    let stderr = match stderr_rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(buf) => buf,
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => Vec::new(),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
            bail!(
                "{label} stderr read timed out after {}ms",
                timeout.as_millis()
            );
        }
    };
    Ok(std::process::Output {
        status,
        stdout,
        stderr,
    })
}

fn inspect_bundled_af_report(
    bundled_bin_dir: &Path,
    explicit_state_root: Option<&OsStr>,
    timeout: Duration,
) -> Option<BundledAfSyncReport> {
    let bundled_af = bundled_bin_dir.join(AF_EXE_NAME);
    if !is_executable_file(&bundled_af) {
        return None;
    }
    let bundled_bytes = match fs::read(&bundled_af)
        .with_context(|| format!("failed to read bundled af binary {}", bundled_af.display()))
    {
        Ok(bytes) => bytes,
        Err(err) => {
            return Some(BundledAfSyncReport {
                state_root: None,
                current_bin_dir: None,
                tools_resolve_error: Some(format!("{err:#}")),
            });
        }
    };
    let sha256 = sha256_hex(&bundled_bytes);
    let sha8 = &sha256[..8];
    let state_root =
        match resolve_state_root_for_af_with_timeout(&bundled_af, explicit_state_root, timeout) {
            Ok(root) => root,
            Err(err) => {
                return Some(BundledAfSyncReport {
                    state_root: None,
                    current_bin_dir: None,
                    tools_resolve_error: Some(format!("{err:#}")),
                });
            }
        };
    let version = probe_af_version_with_timeout(&bundled_af, timeout);
    let version_dir_name = format!("{version}-{sha8}");
    let target_af = state_root
        .join("install")
        .join(&version_dir_name)
        .join(AF_EXE_NAME);
    let current_bin_dir = existing_current_bin_dir(&state_root);
    let tools_resolve_error = check_tools_lock_status(&state_root, &target_af, &sha256);
    Some(BundledAfSyncReport {
        state_root: Some(state_root),
        current_bin_dir,
        tools_resolve_error,
    })
}

pub fn record_bundled_af_report_if_unset() {
    if latest_bundled_af_sync_report().is_some() {
        return;
    }
    let current_exe = std::env::current_exe().ok();
    let Some(bundled_bin_dir) = bundled_af_bin_dir(current_exe.as_deref()) else {
        return;
    };
    if let Some(report) = inspect_bundled_af_report(
        &bundled_bin_dir,
        std::env::var_os("AGENT_FLOW_STATE_ROOT").as_deref(),
        AF_PROBE_TIMEOUT,
    ) {
        store_bundled_af_sync_report(Some(report));
    }
}

/// Options controlling local AgentFlow Desk server discovery and automatic startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerLaunchOptions {
    pub home: Option<PathBuf>,
    pub port: Option<u16>,
    pub server_entry: Option<PathBuf>,
    pub node_bin: Option<PathBuf>,
    pub autostart: bool,
}

impl Default for ServerLaunchOptions {
    fn default() -> Self {
        Self {
            home: None,
            port: None,
            server_entry: None,
            node_bin: None,
            autostart: true,
        }
    }
}

#[derive(Debug)]
pub struct UnknownDatabaseRefused {
    detail: String,
}

impl UnknownDatabaseRefused {
    pub(crate) fn new(detail: String) -> Self {
        Self { detail }
    }
}

impl fmt::Display for UnknownDatabaseRefused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "이 버전의 Nara가 모르는 데이터베이스라 열지 않았습니다. 데이터는 바뀌지 않았습니다. \
             데이터베이스를 만든 버전의 Nara를 다시 설치하거나 이 버전에서 만든 백업을 복원하세요.\n{}",
            self.detail
        )
    }
}

impl std::error::Error for UnknownDatabaseRefused {}

/// Owned handle to a local Desk server child process spawned by GPUI.
///
/// Dropping or calling [`ManagedDeskServer::shutdown`] terminates only this spawned child
/// (`SIGTERM` followed by a brief grace wait and `SIGKILL` fallback).
pub struct ManagedDeskServer {
    child: Option<Child>,
    pid: u32,
    grace_period: Duration,
    owns_process_group: bool,
    home_dir: Option<PathBuf>,
    adopted: Option<leftover::AdoptedServer>,
    owner_lock: Option<File>,
}

impl fmt::Debug for ManagedDeskServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManagedDeskServer")
            .field("pid", &self.pid)
            .field("active", &self.has_child())
            .finish()
    }
}

impl ManagedDeskServer {
    #[cfg(test)]
    pub(crate) fn from_child_for_test(child: Child) -> Self {
        Self::from_child_with_grace(child, Duration::from_millis(200))
    }

    #[cfg(test)]
    fn from_child_with_grace(child: Child, grace_period: Duration) -> Self {
        Self::from_child_with_options(child, grace_period, false, None)
    }

    fn from_child_with_options(
        child: Child,
        grace_period: Duration,
        owns_process_group: bool,
        home_dir: Option<PathBuf>,
    ) -> Self {
        let pid = child.id();
        let owner_lock = home_dir.as_deref().and_then(leftover::claim_ownership);
        Self {
            child: Some(child),
            pid,
            grace_period,
            owns_process_group,
            home_dir,
            adopted: None,
            owner_lock,
        }
    }

    /// Returns the OS process identifier of the managed Desk server child process.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Gracefully terminates the managed child process (`SIGTERM` -> wait -> `SIGKILL`) and reaps it.
    pub fn shutdown(&mut self) {
        let _owner_lock = self.owner_lock.take();
        if let Some(adopted) = self.adopted.take() {
            adopted.stop(self.grace_period);
            return;
        }
        let Some(mut child) = self.child.take() else {
            return;
        };
        let home_dir = self.home_dir.take();
        if matches!(child.try_wait(), Ok(Some(_))) {
            if let Some(home) = &home_dir {
                clear_desktop_backend_record(home, Some(self.pid));
            }
            return;
        }
        if self.pid <= 1 {
            return;
        }

        #[cfg(unix)]
        {
            send_signal_to_child(self.pid, "-TERM", self.owns_process_group);
            if wait_for_exit(&mut child, self.grace_period) {
                if let Some(home) = &home_dir {
                    clear_desktop_backend_record(home, Some(self.pid));
                }
                return;
            }
            if self.owns_process_group {
                send_signal_to_child(self.pid, "-KILL", true);
            }
        }

        let _ = child.kill();
        let _ = wait_for_exit(&mut child, SIGKILL_REAP_TIMEOUT);
        if let Some(home) = &home_dir {
            clear_desktop_backend_record(home, Some(self.pid));
        }
    }

    /// Polls whether the managed server child process has exited without blocking.
    pub fn try_wait_exit(&mut self) -> Result<Option<ExitStatus>> {
        if let Some(adopted) = self.adopted.as_mut() {
            if !adopted.has_exited() {
                return Ok(None);
            }
            self.adopted = None;
            return Ok(Some(ExitStatus::default()));
        }
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        let status = child
            .try_wait()
            .context("failed to inspect local Nara server child status")?;
        if status.is_some() {
            self.child = None;
            if let Some(home) = &self.home_dir {
                clear_desktop_backend_record(home, Some(self.pid));
            }
        }
        Ok(status)
    }

    /// Returns true while a managed child handle is still held.
    pub fn has_child(&self) -> bool {
        self.child.is_some() || self.adopted.is_some()
    }

    pub(crate) fn is_adopted(&self) -> bool {
        self.adopted.is_some()
    }

    pub(crate) fn leave_running(mut self) {
        let Some(home) = self.home_dir.clone() else {
            return;
        };
        let recorded = leftover::recorded_server(&home);
        self.child = None;
        self.adopted = None;
        self.owner_lock = None;
        match recorded {
            leftover::RecordedServer::Matched(record) if record.pid == self.pid => {
                if let Err(err) = leftover::spawn_watcher(&home) {
                    eprintln!("Nara server {} keeps running unwatched: {err:#}", self.pid);
                }
            }
            leftover::RecordedServer::Matched(record) => {
                eprintln!(
                    "Nara server {} kept running without watcher: backend.json points to pid {}",
                    self.pid, record.pid
                );
            }
            leftover::RecordedServer::MissingOrMismatch => {
                eprintln!(
                    "Nara server {} kept running unwatched: backend record missing or mismatched",
                    self.pid
                );
            }
            leftover::RecordedServer::LookupFailed(err) => {
                eprintln!(
                    "Nara server {} kept running unwatched: failed to verify backend record: {err:#}",
                    self.pid
                );
            }
        }
    }
}

impl Drop for ManagedDeskServer {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Persisted identity of a GPUI-spawned Desk server stored in `<home>/desktop/backend.json` (`0o600`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DesktopBackendRecord {
    pub pid: u32,
    pub start_time: String,
    pub port: u16,
    pub home: PathBuf,
    pub entry: PathBuf,
    pub recorded_at: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub command_line: String,
}

/// Result of attempting to recover an orphaned GPUI-managed Desk server.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoveryOutcome {
    None,
    CleanedStale { pid: u32 },
    Healthy { pid: u32, port: u16 },
    RefusedMismatch { pid: u32 },
    Recovered { pid: u32, signal: &'static str },
    StillAlive { pid: u32 },
}

/// Tuning options for [`recover_orphaned_backend`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryOptions {
    pub term_grace: Duration,
    pub kill_grace: Duration,
    pub poll_interval: Duration,
}

impl Default for RecoveryOptions {
    fn default() -> Self {
        Self {
            term_grace: RECOVERY_TERM_GRACE,
            kill_grace: RECOVERY_KILL_GRACE,
            poll_interval: RECOVERY_POLL_INTERVAL,
        }
    }
}

/// Guard owning the Unix `SIGTERM`/`SIGINT` cleanup watcher thread.
pub struct TerminationSignalGuard {
    #[cfg(unix)]
    handle: Option<signal_hook::iterator::Handle>,
    #[cfg(unix)]
    thread: Option<thread::JoinHandle<()>>,
}

impl Drop for TerminationSignalGuard {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if let Some(handle) = self.handle.take() {
                handle.close();
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }
}

/// Installs a `SIGTERM`/`SIGINT` cleanup handler on Unix that invokes `on_terminate` once
/// (for example `shutdown_managed_server()`) before re-raising the default signal action.
pub fn install_termination_signal_handler<F>(on_terminate: F) -> Result<TerminationSignalGuard>
where
    F: FnOnce() + Send + 'static,
{
    #[cfg(unix)]
    {
        use signal_hook::consts::signal::{SIGINT, SIGTERM};
        install_signal_cleanup_for(&[SIGTERM, SIGINT], true, on_terminate)
    }
    #[cfg(not(unix))]
    {
        let _ = on_terminate;
        Ok(TerminationSignalGuard {})
    }
}

#[cfg(unix)]
fn install_signal_cleanup_for<F>(
    signals_to_watch: &[std::ffi::c_int],
    emulate_default: bool,
    on_terminate: F,
) -> Result<TerminationSignalGuard>
where
    F: FnOnce() + Send + 'static,
{
    let mut signals = signal_hook::iterator::Signals::new(signals_to_watch)
        .context("failed to register termination signal handler")?;
    let handle = signals.handle();
    let once = Once::new();
    let triggered = Arc::new(AtomicBool::new(false));
    let triggered_clone = triggered.clone();
    let mut callback = Some(on_terminate);

    let thread = thread::Builder::new()
        .name("desk-signal-guard".to_string())
        .spawn(move || {
            if let Some(sig) = signals.forever().next() {
                triggered_clone.store(true, Ordering::SeqCst);
                once.call_once(|| {
                    if let Some(cb) = callback.take() {
                        cb();
                    }
                });
                if emulate_default {
                    let _ = signal_hook::low_level::emulate_default_handler(sig);
                }
            }
        })
        .context("failed to spawn termination signal watcher thread")?;

    Ok(TerminationSignalGuard {
        handle: Some(handle),
        thread: Some(thread),
    })
}

/// Returns `<home>/desktop/backend.json`.
pub fn desktop_backend_path(home_dir: &Path) -> PathBuf {
    home_dir.join("desktop").join("backend.json")
}

/// Inspects a running OS process (`uid`, `state`, `start_time`, `command_line`).
pub fn inspect_process(pid: u32) -> Option<ProcessIdentity> {
    try_inspect_process(pid).ok().flatten()
}

pub(crate) fn try_inspect_process(pid: u32) -> Result<Option<ProcessIdentity>> {
    inspect_os_process(pid).map_err(anyhow::Error::new)
}

/// Reads and parses `<home>/desktop/backend.json` if present and valid.
pub fn read_desktop_backend_record(home_dir: &Path) -> Option<DesktopBackendRecord> {
    let raw = fs::read_to_string(desktop_backend_path(home_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Atomically writes `<home>/desktop/backend.json` with `0o600` permissions.
pub fn write_desktop_backend_record(home_dir: &Path, record: &DesktopBackendRecord) -> Result<()> {
    let dest = desktop_backend_path(home_dir);
    let desktop_dir = dest
        .parent()
        .context("desktop/backend.json missing parent directory")?;
    fs::create_dir_all(desktop_dir)
        .with_context(|| format!("failed to create desktop dir {}", desktop_dir.display()))?;

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = desktop_dir.join(format!("backend.json.{}.{nonce}.tmp", std::process::id()));
    let payload = format!(
        "{}\n",
        serde_json::to_string_pretty(record).context("failed to serialize backend.json")?
    );

    let mut options = OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options
        .open(&tmp)
        .with_context(|| format!("failed to create temp backend file {}", tmp.display()))?;
    if let Err(err) = write_and_restrict_backend_file(&mut file, &tmp, &payload) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    drop(file);
    fs::rename(&tmp, &dest).with_context(|| format!("failed to persist {}", dest.display()))?;
    Ok(())
}

fn write_and_restrict_backend_file(file: &mut File, path: &Path, payload: &str) -> Result<()> {
    file.write_all(payload.as_bytes())
        .with_context(|| format!("failed to write {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        file.set_permissions(fs::Permissions::from_mode(0o600))
            .with_context(|| format!("failed to set 0o600 on {}", path.display()))?;
    }
    file.sync_all()
        .with_context(|| format!("failed to sync {}", path.display()))?;
    Ok(())
}

/// Removes `<home>/desktop/backend.json`, preserving records owned by a newer PID when `expected_pid` is given.
pub fn clear_desktop_backend_record(home_dir: &Path, expected_pid: Option<u32>) {
    if let Some(pid) = expected_pid
        && let Some(current) = read_desktop_backend_record(home_dir)
        && current.pid != pid
    {
        return;
    }
    let _ = fs::remove_file(desktop_backend_path(home_dir));
}

/// Inspects `pid` and persists `<home>/desktop/backend.json` (`0o600`).
pub fn record_desktop_backend(
    home_dir: &Path,
    pid: u32,
    port: u16,
    entry: &Path,
) -> Result<Option<DesktopBackendRecord>> {
    if is_protected_pid(pid) {
        return Ok(None);
    }
    let Some(identity) = try_inspect_process(pid)? else {
        return Ok(None);
    };
    let record = DesktopBackendRecord {
        pid,
        start_time: identity.start_time,
        port,
        home: absolutize_or_canonical(home_dir),
        entry: absolutize_or_canonical(entry),
        recorded_at: current_utc_iso8601(),
        command_line: identity.command_line,
    };
    write_desktop_backend_record(home_dir, &record)?;
    Ok(Some(record))
}

/// Resolves the Node.js binary used to launch the standalone Desk server.
///
/// Search order:
/// 1. `explicit` override (`--node-bin`)
/// 2. `AFDESK_NODE_BIN` environment variable
/// 3. `PATH`
/// 4. Common macOS install locations (`/opt/homebrew/bin/node`, `/usr/local/bin/node`,
///    `~/.nvm/versions/node/*/bin/node` highest version first, `~/.volta/bin/node`, `~/.fnm/...`)
pub fn resolve_node_binary(explicit: Option<&Path>) -> Result<PathBuf> {
    let env_override = std::env::var_os("AFDESK_NODE_BIN").map(PathBuf::from);
    let path_env = std::env::var_os("PATH");
    let user_home = resolve_user_home();
    let system_candidates = default_system_node_candidates();

    resolve_node_binary_with(
        explicit,
        env_override.as_deref(),
        path_env.as_deref(),
        user_home.as_deref(),
        &system_candidates,
    )
}

/// Resolves the standalone Desk server JavaScript entry (`cli.js`).
///
/// Search order:
/// 1. `explicit` override (`--server-entry`)
/// 2. `AFDESK_SERVER_ENTRY` environment variable
/// 3. App bundle relative `../Resources/desk-server/cli.js` (relative to `current_exe`)
/// 4. Dev repository relative `app/apps/cli/dist/cli.js`
pub fn resolve_server_entry(explicit: Option<&Path>) -> Result<PathBuf> {
    let env_override = std::env::var_os("AFDESK_SERVER_ENTRY").map(PathBuf::from);
    let current_exe = std::env::current_exe().ok();
    let current_dir = std::env::current_dir().ok();

    resolve_server_entry_with(
        explicit,
        env_override.as_deref(),
        current_exe.as_deref(),
        current_dir.as_deref(),
    )
}

/// Resolves the standalone Rust Desk server binary (`af-desk-server`).
///
/// Search order:
/// 1. `explicit` override (`--server-entry`, when not `.js`/`.mjs`)
/// 2. `AFDESK_SERVER_BIN` environment variable
/// 3. `AFDESK_RUST_SERVER_BIN` environment variable
/// 4. App bundle relative `../Resources/bin/af-desk-server` (or `bin/` / sibling next to `current_exe`)
/// 5. Dev repository relative `server-rs/target/release/af-desk-server`
/// 6. Dev repository relative `server-rs/target/debug/af-desk-server`
pub fn resolve_rust_server_binary(explicit: Option<&Path>) -> Result<PathBuf> {
    let env_server_bin = std::env::var_os("AFDESK_SERVER_BIN").map(PathBuf::from);
    let env_rust_server_bin = std::env::var_os("AFDESK_RUST_SERVER_BIN").map(PathBuf::from);
    let current_exe = std::env::current_exe().ok();
    let current_dir = std::env::current_dir().ok();

    resolve_rust_server_binary_with(
        explicit,
        env_server_bin.as_deref(),
        env_rust_server_bin.as_deref(),
        current_exe.as_deref(),
        current_dir.as_deref(),
    )
}

fn resolve_migrations_dir() -> Option<PathBuf> {
    let current_exe = std::env::current_exe().ok();
    let current_dir = std::env::current_dir().ok();
    resolve_migrations_dir_with(current_exe.as_deref(), current_dir.as_deref())
}

fn resolve_web_dir() -> Option<PathBuf> {
    let current_exe = std::env::current_exe().ok();
    let current_dir = std::env::current_dir().ok();
    resolve_web_dir_with(current_exe.as_deref(), current_dir.as_deref())
}

fn port_candidates_for(opts: &ServerLaunchOptions) -> Vec<u16> {
    match opts.port {
        Some(port) => vec![port],
        None => PORT_CANDIDATES.to_vec(),
    }
}

/// Ensures a local AgentFlow Desk server is reachable, reusing an existing server when available
/// or starting a managed standalone Rust `af-desk-server` (or legacy Node `cli.js` when explicitly
/// requested via `--server-entry` / `AFDESK_SERVER_ENTRY` ending in `.js`/`.mjs`) when
/// `opts.autostart` is enabled.
pub async fn ensure_local_desk_running(
    opts: &ServerLaunchOptions,
) -> Result<(DiscoveredDesk, Option<ManagedDeskServer>)> {
    ensure_local_desk_running_with_report_hook(opts, || async {
        let _ = tokio::task::spawn_blocking(record_bundled_af_report_if_unset).await;
    })
    .await
}

async fn ensure_local_desk_running_with_report_hook<F, Fut>(
    opts: &ServerLaunchOptions,
    record_report: F,
) -> Result<(DiscoveredDesk, Option<ManagedDeskServer>)>
where
    F: FnOnce() -> Fut,
    Fut: std::future::Future<Output = ()>,
{
    if !opts.autostart {
        let discovered = discover_local_desk(opts.home.as_deref()).await;
        record_report().await;
        return Ok((discovered?, None));
    }

    let home_dir =
        resolve_desk_home(opts.home.as_deref()).context("failed to resolve Nara home directory")?;
    let _startup_turn = leftover::wait_for_startup_turn(&home_dir).await;
    if let Ok(discovered) = discover_local_desk(Some(&home_dir)).await {
        record_report().await;
        let adopted = leftover::adopt(&home_dir, &discovered);
        return Ok((discovered, adopted));
    }
    match recover_orphaned_backend(&home_dir, RecoveryOptions::default()).await {
        RecoveryOutcome::Healthy { .. } => {
            if let Ok(discovered) = discover_local_desk(Some(&home_dir)).await {
                record_report().await;
                let adopted = leftover::adopt(&home_dir, &discovered);
                return Ok((discovered, adopted));
            }
        }
        RecoveryOutcome::StillAlive { pid } => {
            bail!(
                "orphaned Nara server pid {pid} in {} refused to exit during recovery",
                home_dir.display()
            );
        }
        RecoveryOutcome::None
        | RecoveryOutcome::CleanedStale { .. }
        | RecoveryOutcome::RefusedMismatch { .. }
        | RecoveryOutcome::Recovered { .. } => {}
    }

    let explicit_entry = non_empty_path(opts.server_entry.as_deref());
    let env_entry = std::env::var_os("AFDESK_SERVER_ENTRY").map(PathBuf::from);
    let port_candidates = port_candidates_for(opts);
    if should_use_legacy_node(explicit_entry, env_entry.as_deref()) {
        let node_bin = resolve_node_binary(opts.node_bin.as_deref())?;
        let server_entry = resolve_server_entry(explicit_entry)?;
        return spawn_and_wait_for_server_with_ports(
            &home_dir,
            ServerBackend::LegacyNode {
                node_bin: &node_bin,
                server_entry: &server_entry,
            },
            &port_candidates,
            STARTUP_TIMEOUT,
            STARTUP_POLL_INTERVAL,
        )
        .await;
    }

    let resolved = resolve_rust_server_binary(explicit_entry)?;
    let rust_server_bin = fs::canonicalize(&resolved).unwrap_or(resolved);
    let migrations_dir = resolve_migrations_dir();
    let web_dir = resolve_web_dir();
    spawn_and_wait_for_server_with_ports(
        &home_dir,
        ServerBackend::Rust {
            bin: &rust_server_bin,
            migrations_dir: migrations_dir.as_deref(),
            web_dir: web_dir.as_deref(),
        },
        &port_candidates,
        STARTUP_TIMEOUT,
        STARTUP_POLL_INTERVAL,
    )
    .await
}

#[derive(Clone, Copy)]
enum ServerBackend<'a> {
    Rust {
        bin: &'a Path,
        migrations_dir: Option<&'a Path>,
        web_dir: Option<&'a Path>,
    },
    LegacyNode {
        node_bin: &'a Path,
        server_entry: &'a Path,
    },
}

impl<'a> ServerBackend<'a> {
    fn launch_bin(&self) -> &'a Path {
        match self {
            Self::Rust { bin, .. } => bin,
            Self::LegacyNode { node_bin, .. } => node_bin,
        }
    }

    fn backend_entry(&self) -> &'a Path {
        match self {
            Self::Rust { bin, .. } => bin,
            Self::LegacyNode { server_entry, .. } => server_entry,
        }
    }

    fn build_args(&self, home_dir: &Path, port: u16) -> Vec<OsString> {
        match self {
            Self::Rust {
                migrations_dir,
                web_dir,
                ..
            } => build_rust_server_args(home_dir, port, *migrations_dir, *web_dir),
            Self::LegacyNode { server_entry, .. } => {
                build_server_args(server_entry, home_dir, port)
            }
        }
    }

    fn is_legacy_node(&self) -> bool {
        matches!(self, Self::LegacyNode { .. })
    }

    fn spawn_context(&self) -> String {
        match self {
            Self::Rust { bin, .. } => {
                format!("failed to spawn local Nara server ({})", bin.display())
            }
            Self::LegacyNode {
                node_bin,
                server_entry,
            } => format!(
                "failed to spawn local Nara server ({} {})",
                node_bin.display(),
                server_entry.display()
            ),
        }
    }
}

#[cfg(test)]
async fn spawn_and_wait_for_server(
    home_dir: &Path,
    backend: ServerBackend<'_>,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<(DiscoveredDesk, Option<ManagedDeskServer>)> {
    spawn_and_wait_for_server_with_ports(
        home_dir,
        backend,
        &PORT_CANDIDATES,
        timeout,
        poll_interval,
    )
    .await
}

async fn spawn_and_wait_for_server_with_ports(
    home_dir: &Path,
    backend: ServerBackend<'_>,
    ports: &[u16],
    timeout: Duration,
    poll_interval: Duration,
) -> Result<(DiscoveredDesk, Option<ManagedDeskServer>)> {
    fs::create_dir_all(home_dir).with_context(|| {
        format!(
            "failed to create Nara home directory {}",
            home_dir.display()
        )
    })?;

    let candidates = if ports.is_empty() {
        &PORT_CANDIDATES[..]
    } else {
        ports
    };
    let launch_bin = backend.launch_bin();
    let backend_entry = backend.backend_entry();
    let current_exe = std::env::current_exe().ok();
    let bundled_bin_dir = bundled_af_bin_dir(current_exe.as_deref());
    let bundled_helper_bin = bundled_computer_use_helper_bin(current_exe.as_deref(), launch_bin);
    let enriched_path = build_server_path(
        std::env::var_os("PATH").as_deref(),
        bundled_bin_dir.as_deref(),
        launch_bin,
    );
    let synced_state_root = sync_bundled_af_if_present(bundled_bin_dir.as_deref(), &enriched_path);

    for (idx, &port) in candidates.iter().enumerate() {
        let has_fallback = idx + 1 < candidates.len();
        let log_path = home_dir.join(LOG_FILENAME);
        rotate_log_if_oversized(&log_path);
        let (stdout_file, stderr_file, log_start_offset) = open_server_log(&log_path)?;

        let args = backend.build_args(home_dir, port);

        let mut command = Command::new(launch_bin);
        command
            .args(&args)
            .env("AFDESK_HOME", home_dir)
            .env("PATH", &enriched_path)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout_file))
            .stderr(Stdio::from(stderr_file));

        if let Some(ref state_root) = synced_state_root
            && std::env::var_os("AGENT_FLOW_STATE_ROOT").is_none()
        {
            command.env("AGENT_FLOW_STATE_ROOT", state_root);
        }

        if let Some(ref helper_bin) = bundled_helper_bin
            && std::env::var_os("AF_COMPUTER_USE_HELPER_BIN").is_none()
        {
            command.env("AF_COMPUTER_USE_HELPER_BIN", helper_bin);
        }

        if backend.is_legacy_node() {
            if std::env::var_os("CODEDEN_DEPS_INSTALLER").is_none() {
                command.env("CODEDEN_DEPS_INSTALLER", "registry");
            }
            if std::env::var_os("CODEDEN_NO_SWITCH").is_none() {
                command.env("CODEDEN_NO_SWITCH", "1");
            }
        }

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let child = command.spawn().with_context(|| backend.spawn_context())?;

        #[cfg(unix)]
        let mut managed = ManagedDeskServer::from_child_with_options(
            child,
            SHUTDOWN_GRACE_PERIOD,
            true,
            Some(home_dir.to_path_buf()),
        );
        #[cfg(not(unix))]
        let mut managed = ManagedDeskServer::from_child_with_options(
            child,
            SHUTDOWN_GRACE_PERIOD,
            false,
            Some(home_dir.to_path_buf()),
        );
        let deadline = Instant::now() + timeout;
        let mut retry_next_port = false;

        loop {
            if let Some(status) = managed.try_wait_exit()? {
                if status.success()
                    && let Ok(discovered) = discover_local_desk(Some(home_dir)).await
                {
                    return Ok((discovered, None));
                }
                let tail = read_log_tail(
                    &log_path,
                    log_start_offset,
                    LOG_TAIL_MAX_LINES,
                    LOG_TAIL_MAX_BYTES,
                );
                if has_fallback && is_port_in_use_failure(&tail) {
                    retry_next_port = true;
                    break;
                }
                let detail = format!(
                    "local Nara server exited early ({status}) before becoming ready (log: {}){}",
                    log_path.display(),
                    format_log_tail_suffix(&tail)
                );
                if status.code() == Some(i32::from(EXIT_UNKNOWN_MIGRATIONS)) {
                    return Err(UnknownDatabaseRefused::new(detail).into());
                }
                bail!("{detail}");
            }

            if let Ok(discovered) = discover_local_desk(Some(home_dir)).await {
                if managed.try_wait_exit()?.is_some() {
                    return Ok((discovered, None));
                }
                let actual_port = discovered.config.base_url().port().unwrap_or(port);
                if let Err(err) =
                    record_desktop_backend(home_dir, managed.pid(), actual_port, backend_entry)
                {
                    eprintln!(
                        "failed to record desktop backend for pid {}: {err:#}",
                        managed.pid()
                    );
                }
                return Ok((discovered, Some(managed)));
            }

            let now = Instant::now();
            if now >= deadline {
                break;
            }
            let sleep_for = poll_interval.min(deadline.saturating_duration_since(now));
            tokio::time::sleep(sleep_for).await;
        }

        if retry_next_port {
            continue;
        }

        managed.shutdown();
        let tail = read_log_tail(
            &log_path,
            log_start_offset,
            LOG_TAIL_MAX_LINES,
            LOG_TAIL_MAX_BYTES,
        );
        bail!(
            "timed out after {}s waiting for local Nara server in {} (log: {}){}",
            timeout.as_secs(),
            home_dir.display(),
            log_path.display(),
            format_log_tail_suffix(&tail)
        );
    }

    bail!(
        "failed to start local Nara server in {} on any candidate port",
        home_dir.display()
    )
}

fn resolve_node_binary_with(
    explicit: Option<&Path>,
    env_override: Option<&Path>,
    path_env: Option<&OsStr>,
    user_home: Option<&Path>,
    system_candidates: &[PathBuf],
) -> Result<PathBuf> {
    if let Some(path) = non_empty_path(explicit) {
        if is_executable_file(path) {
            return Ok(path.to_path_buf());
        }
        bail!(
            "explicit --node-bin path is not an executable file: {}",
            path.display()
        );
    }

    if let Some(path) = non_empty_path(env_override) {
        if is_executable_file(path) {
            return Ok(path.to_path_buf());
        }
        bail!(
            "AFDESK_NODE_BIN is not an executable file: {}",
            path.display()
        );
    }

    if let Some(path_var) = path_env {
        for dir in std::env::split_paths(path_var) {
            if dir.as_os_str().is_empty() {
                continue;
            }
            let candidate = dir.join(NODE_EXE_NAME);
            if is_executable_file(&candidate) {
                return Ok(candidate);
            }
        }
    }

    for candidate in system_candidates {
        if is_executable_file(candidate) {
            return Ok(candidate.clone());
        }
    }

    if let Some(home) = user_home {
        if let Some(nvm_node) =
            find_latest_versioned_node(&home.join(".nvm/versions/node"), &["bin", NODE_EXE_NAME])
        {
            return Ok(nvm_node);
        }

        let volta = home.join(".volta/bin").join(NODE_EXE_NAME);
        if is_executable_file(&volta) {
            return Ok(volta);
        }

        let fnm_current = home.join(".fnm/current/bin").join(NODE_EXE_NAME);
        if is_executable_file(&fnm_current) {
            return Ok(fnm_current);
        }

        for fnm_versions_root in [
            home.join(".fnm/node-versions"),
            home.join(".local/share/fnm/node-versions"),
            home.join("Library/Application Support/fnm/node-versions"),
        ] {
            if let Some(fnm_node) = find_latest_versioned_node(
                &fnm_versions_root,
                &["installation", "bin", NODE_EXE_NAME],
            ) {
                return Ok(fnm_node);
            }
        }

        for shim in [
            home.join(".asdf/shims").join(NODE_EXE_NAME),
            home.join(".mise/shims").join(NODE_EXE_NAME),
            home.join(".local/share/mise/shims").join(NODE_EXE_NAME),
        ] {
            if is_executable_file(&shim) {
                return Ok(shim);
            }
        }
    }

    bail!(
        "could not locate a Node.js executable in PATH or common macOS locations; pass --node-bin <PATH> or set AFDESK_NODE_BIN"
    )
}

fn resolve_server_entry_with(
    explicit: Option<&Path>,
    env_override: Option<&Path>,
    current_exe: Option<&Path>,
    current_dir: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(path) = non_empty_path(explicit) {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        bail!(
            "explicit --server-entry file does not exist: {}",
            path.display()
        );
    }

    if let Some(path) = non_empty_path(env_override) {
        if path.is_file() {
            return Ok(path.to_path_buf());
        }
        bail!(
            "AFDESK_SERVER_ENTRY file does not exist: {}",
            path.display()
        );
    }

    if let Some(exe_dir) = current_exe.and_then(Path::parent) {
        for rel in [
            "../Resources/desk-server/cli.js",
            "../Resources/desk-server/dist/cli.js",
            "desk-server/cli.js",
            "desk-server/dist/cli.js",
        ] {
            let candidate = exe_dir.join(rel);
            if candidate.is_file() {
                return Ok(fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }

    for start_dir in [current_exe.and_then(Path::parent), current_dir]
        .into_iter()
        .flatten()
    {
        for ancestor in start_dir.ancestors() {
            let candidate = ancestor.join("app/apps/cli/dist/cli.js");
            if candidate.is_file() {
                return Ok(fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }

    bail!(
        "could not locate Nara server entry (checked ../Resources/desk-server/cli.js and app/apps/cli/dist/cli.js); build with `pnpm --dir app build`, pass --server-entry <PATH>, or set AFDESK_SERVER_ENTRY"
    )
}

fn is_js_entrypoint(path: &Path) -> bool {
    path.extension()
        .and_then(OsStr::to_str)
        .is_some_and(|ext| ext.eq_ignore_ascii_case("js") || ext.eq_ignore_ascii_case("mjs"))
}

fn should_use_legacy_node(explicit_entry: Option<&Path>, env_entry: Option<&Path>) -> bool {
    match non_empty_path(explicit_entry) {
        Some(path) => is_js_entrypoint(path),
        None => non_empty_path(env_entry).is_some_and(is_js_entrypoint),
    }
}

fn resolve_rust_server_binary_with(
    explicit: Option<&Path>,
    env_server_bin: Option<&Path>,
    env_rust_server_bin: Option<&Path>,
    current_exe: Option<&Path>,
    current_dir: Option<&Path>,
) -> Result<PathBuf> {
    if let Some(path) = non_empty_path(explicit).filter(|p| !is_js_entrypoint(p)) {
        if is_executable_file(path) {
            return Ok(path.to_path_buf());
        }
        bail!(
            "explicit --server-entry binary is not an executable file: {}",
            path.display()
        );
    }

    for (var_name, env_path) in [
        ("AFDESK_SERVER_BIN", env_server_bin),
        ("AFDESK_RUST_SERVER_BIN", env_rust_server_bin),
    ] {
        if let Some(path) = non_empty_path(env_path) {
            if is_executable_file(path) {
                return Ok(path.to_path_buf());
            }
            bail!("{var_name} is not an executable file: {}", path.display());
        }
    }

    if let Some(exe_dir) = current_exe.and_then(Path::parent) {
        let bundle_rel_res = format!("../Resources/bin/{RUST_SERVER_EXE_NAME}");
        let bundle_rel_bin = format!("bin/{RUST_SERVER_EXE_NAME}");
        for rel in [
            bundle_rel_res.as_str(),
            bundle_rel_bin.as_str(),
            RUST_SERVER_EXE_NAME,
        ] {
            let candidate = exe_dir.join(rel);
            if is_executable_file(&candidate) {
                return Ok(fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }

    let release_rel = format!("server-rs/target/release/{RUST_SERVER_EXE_NAME}");
    let debug_rel = format!("server-rs/target/debug/{RUST_SERVER_EXE_NAME}");
    for rel in [release_rel.as_str(), debug_rel.as_str()] {
        for start_dir in [current_exe.and_then(Path::parent), current_dir]
            .into_iter()
            .flatten()
        {
            for ancestor in start_dir.ancestors() {
                let candidate = ancestor.join(rel);
                if is_executable_file(&candidate) {
                    return Ok(fs::canonicalize(&candidate).unwrap_or(candidate));
                }
            }
        }
    }

    bail!(
        "could not locate {RUST_SERVER_EXE_NAME} binary (checked ../Resources/bin/{RUST_SERVER_EXE_NAME} and server-rs/target/{{release,debug}}/{RUST_SERVER_EXE_NAME}); build with `cargo build --release --manifest-path server-rs/Cargo.toml --offline --locked`, pass --server-entry <PATH>, or set AFDESK_SERVER_BIN"
    )
}

fn resolve_migrations_dir_with(
    current_exe: Option<&Path>,
    current_dir: Option<&Path>,
) -> Option<PathBuf> {
    resolve_bundled_or_repo_dir(
        &["../Resources/drizzle", "drizzle"],
        "server-rs/crates/af-desk-db/migrations",
        current_exe,
        current_dir,
    )
}

fn resolve_web_dir_with(current_exe: Option<&Path>, current_dir: Option<&Path>) -> Option<PathBuf> {
    resolve_bundled_or_repo_dir(
        &["../Resources/web", "web"],
        "app/apps/web/dist",
        current_exe,
        current_dir,
    )
}

fn resolve_bundled_or_repo_dir(
    bundle_rels: &[&str],
    repo_rel: &str,
    current_exe: Option<&Path>,
    current_dir: Option<&Path>,
) -> Option<PathBuf> {
    if let Some(exe_dir) = current_exe.and_then(Path::parent) {
        for rel in bundle_rels {
            let candidate = exe_dir.join(rel);
            if candidate.is_dir() {
                return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }

    for start_dir in [current_exe.and_then(Path::parent), current_dir]
        .into_iter()
        .flatten()
    {
        for ancestor in start_dir.ancestors() {
            let candidate = ancestor.join(repo_rel);
            if candidate.is_dir() {
                return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
            }
        }
    }

    None
}

fn build_rust_server_args(
    home_dir: &Path,
    port: u16,
    migrations_dir: Option<&Path>,
    web_dir: Option<&Path>,
) -> Vec<OsString> {
    let mut args = vec![
        OsString::from("--home"),
        home_dir.as_os_str().to_os_string(),
        OsString::from("--port"),
        OsString::from(port.to_string()),
    ];
    if let Some(dir) = migrations_dir {
        args.push(OsString::from("--migrations-dir"));
        args.push(dir.as_os_str().to_os_string());
    }
    if let Some(dir) = web_dir {
        args.push(OsString::from("--web-dir"));
        args.push(dir.as_os_str().to_os_string());
    }
    args
}

fn build_server_args(server_entry: &Path, home_dir: &Path, port: u16) -> Vec<OsString> {
    let mut args = vec![server_entry.as_os_str().to_os_string()];
    let port_str = port.to_string();
    if server_entry.file_name() == Some(OsStr::new("server.js")) {
        args.push(OsString::from("--home"));
        args.push(home_dir.as_os_str().to_os_string());
        args.push(OsString::from("--port"));
        args.push(OsString::from(port_str));
    } else {
        args.push(OsString::from("--no-open"));
        args.push(OsString::from("--home"));
        args.push(home_dir.as_os_str().to_os_string());
        args.push(OsString::from("--port"));
        args.push(OsString::from(port_str));
    }
    args
}

fn is_port_in_use_failure(log_tail: &str) -> bool {
    let lower = log_tail.to_ascii_lowercase();
    lower.contains("eaddrinuse")
        || lower.contains("is in use")
        || lower.contains("address already in use")
        || lower.contains("only one usage of each socket address")
}

fn build_server_path(
    current_path: Option<&OsStr>,
    bundled_bin_dir: Option<&Path>,
    launch_bin: &Path,
) -> OsString {
    let mut entries: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();

    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
            entries.push(dir);
        }
    };

    if let Some(dir) = bundled_bin_dir
        && dir.is_dir()
    {
        push_unique(dir.to_path_buf());
    }

    if let Some(bin_dir) = launch_bin.parent() {
        push_unique(bin_dir.to_path_buf());
    }

    if let Some(existing) = current_path {
        for dir in std::env::split_paths(existing) {
            push_unique(dir);
        }
    }

    #[cfg(unix)]
    for fallback in [
        "/opt/homebrew/bin",
        "/usr/local/bin",
        "/usr/bin",
        "/bin",
        "/usr/sbin",
        "/sbin",
    ] {
        push_unique(PathBuf::from(fallback));
    }

    std::env::join_paths(&entries)
        .unwrap_or_else(|_| current_path.map(OsStr::to_os_string).unwrap_or_default())
}

fn bundled_af_bin_dir(current_exe: Option<&Path>) -> Option<PathBuf> {
    let exe_dir = current_exe?.parent()?;
    for rel in ["../Resources/bin", "bin"] {
        let candidate = exe_dir.join(rel);
        if candidate.is_dir() {
            return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }
    if exe_dir.join("af.exe").is_file() {
        return Some(fs::canonicalize(exe_dir).unwrap_or_else(|_| exe_dir.to_path_buf()));
    }
    None
}

fn bundled_computer_use_helper_bin(exe_path: Option<&Path>, launch_bin: &Path) -> Option<PathBuf> {
    let mut candidate_bases: Vec<&Path> = Vec::with_capacity(5);
    if let Some(exe_dir) = exe_path.and_then(Path::parent) {
        if let Some(parent) = exe_dir.parent() {
            candidate_bases.push(parent);
        }
        candidate_bases.push(exe_dir);
    }
    if let Some(launch_dir) = launch_bin.parent() {
        if let Some(grandparent) = launch_dir.parent().and_then(Path::parent) {
            candidate_bases.push(grandparent);
        }
        if let Some(parent) = launch_dir.parent() {
            candidate_bases.push(parent);
        }
        candidate_bases.push(launch_dir);
    }
    for base in candidate_bases {
        let candidate = base
            .join("Helpers")
            .join("AgentFlowComputerUse.app")
            .join("Contents")
            .join("MacOS")
            .join("AgentFlowComputerUse");
        if candidate.is_file() {
            return Some(fs::canonicalize(&candidate).unwrap_or(candidate));
        }
    }
    None
}

#[derive(Debug, Deserialize)]
struct ToolsLockDoc {
    schema: Option<u64>,
    af: Option<ToolsLockAfEntry>,
}

#[derive(Debug, Deserialize)]
struct ToolsLockAfEntry {
    path: Option<String>,
    sha256: Option<String>,
}

fn sync_bundled_af_if_present(
    bundled_bin_dir: Option<&Path>,
    enriched_path: &OsStr,
) -> Option<PathBuf> {
    let dir = bundled_bin_dir?;
    let report = sync_bundled_af_with_report(
        dir,
        std::env::var_os("AGENT_FLOW_STATE_ROOT").as_deref(),
        Some(enriched_path),
    )?;
    let state_root = if report.tools_resolve_error.is_none() {
        report.state_root.clone()
    } else {
        if let Some(err) = report.tools_resolve_error.as_deref() {
            eprintln!("desk-gpui: failed to sync bundled af tools.lock.json: {err}");
        }
        None
    };
    store_bundled_af_sync_report(Some(report));
    state_root
}

fn sync_bundled_af_with_report(
    bundled_bin_dir: &Path,
    explicit_state_root: Option<&OsStr>,
    path_env: Option<&OsStr>,
) -> Option<BundledAfSyncReport> {
    let bundled_af = bundled_bin_dir.join(AF_EXE_NAME);
    if !is_executable_file(&bundled_af) {
        return None;
    }
    let bundled_bytes = match fs::read(&bundled_af)
        .with_context(|| format!("failed to read bundled af binary {}", bundled_af.display()))
    {
        Ok(bytes) => bytes,
        Err(err) => {
            return Some(BundledAfSyncReport {
                state_root: None,
                current_bin_dir: None,
                tools_resolve_error: Some(format!("{err:#}")),
            });
        }
    };
    let sha256 = sha256_hex(&bundled_bytes);
    let sha8 = &sha256[..8];
    let state_root = match resolve_state_root_for_af(&bundled_af, explicit_state_root) {
        Ok(root) => root,
        Err(err) => {
            return Some(BundledAfSyncReport {
                state_root: None,
                current_bin_dir: None,
                tools_resolve_error: Some(format!("{err:#}")),
            });
        }
    };
    let version = probe_af_version(&bundled_af);
    let version_dir_name = format!("{version}-{sha8}");
    let version_dir = state_root.join("install").join(&version_dir_name);
    let target_af = version_dir.join(AF_EXE_NAME);

    if is_tools_lock_current(&state_root, &target_af, &sha256) {
        let symlink_err = ensure_bundled_af_symlinks(&state_root, &version_dir, &version_dir_name)
            .err()
            .map(|err| format!("{err:#}"));
        let current_bin_dir = existing_current_bin_dir(&state_root);
        return Some(BundledAfSyncReport {
            state_root: Some(state_root),
            current_bin_dir,
            tools_resolve_error: symlink_err,
        });
    }

    if let Err(err) = install_bundled_af_binary(&target_af, &bundled_bytes, &sha256) {
        let current_bin_dir = existing_current_bin_dir(&state_root);
        return Some(BundledAfSyncReport {
            state_root: Some(state_root),
            current_bin_dir,
            tools_resolve_error: Some(format!("{err:#}")),
        });
    }

    let mut resolve_cmd = Command::new(&target_af);
    resolve_cmd
        .args(["tools", "resolve", "--af"])
        .arg(&target_af)
        .env("AGENT_FLOW_STATE_ROOT", &state_root)
        .stdin(Stdio::null());
    if let Some(path_val) = path_env {
        resolve_cmd.env("PATH", path_val);
    }
    let output = match resolve_cmd.output().with_context(|| {
        format!(
            "failed to run {} tools resolve --af {}",
            target_af.display(),
            target_af.display()
        )
    }) {
        Ok(out) => out,
        Err(err) => {
            let current_bin_dir = existing_current_bin_dir(&state_root);
            return Some(BundledAfSyncReport {
                state_root: Some(state_root),
                current_bin_dir,
                tools_resolve_error: Some(format!("{err:#}")),
            });
        }
    };
    if !output.status.success() && !is_tools_lock_current(&state_root, &target_af, &sha256) {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
        let detail = if !stderr.is_empty() { stderr } else { stdout };
        let current_bin_dir = existing_current_bin_dir(&state_root);
        return Some(BundledAfSyncReport {
            state_root: Some(state_root),
            current_bin_dir,
            tools_resolve_error: Some(format!(
                "tools resolve exited with {}{}",
                output.status,
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {detail}")
                }
            )),
        });
    }
    let symlink_err = ensure_bundled_af_symlinks(&state_root, &version_dir, &version_dir_name)
        .err()
        .map(|err| format!("{err:#}"));
    let current_bin_dir = existing_current_bin_dir(&state_root);
    Some(BundledAfSyncReport {
        state_root: Some(state_root),
        current_bin_dir,
        tools_resolve_error: symlink_err,
    })
}

#[cfg(test)]
fn sync_bundled_af_with(
    bundled_bin_dir: &Path,
    explicit_state_root: Option<&OsStr>,
    path_env: Option<&OsStr>,
) -> Result<Option<PathBuf>> {
    let Some(report) = sync_bundled_af_with_report(bundled_bin_dir, explicit_state_root, path_env)
    else {
        return Ok(None);
    };
    if let Some(err) = report.tools_resolve_error {
        bail!("{err}");
    }
    Ok(report.state_root)
}

fn ensure_bundled_af_symlinks(
    state_root: &Path,
    version_dir: &Path,
    version_dir_name: &str,
) -> Result<()> {
    ensure_symlink_atomic(
        &version_dir.join(AFX_EXE_NAME),
        Path::new(AF_EXE_NAME),
        "afx",
    )?;
    ensure_symlink_atomic(
        &state_root.join("install").join("current"),
        Path::new(version_dir_name),
        "current",
    )?;
    Ok(())
}

fn ensure_symlink_atomic(link_path: &Path, target: &Path, tmp_prefix: &str) -> Result<()> {
    #[cfg(unix)]
    {
        if fs::read_link(link_path).ok().as_deref() == Some(target) {
            return Ok(());
        }
        let parent = link_path
            .parent()
            .context("symlink path has no parent directory")?;
        fs::create_dir_all(parent)
            .with_context(|| format!("failed to create {}", parent.display()))?;
        if let Ok(meta) = fs::symlink_metadata(link_path)
            && meta.is_dir()
        {
            fs::remove_dir_all(link_path)
                .with_context(|| format!("failed to remove directory {}", link_path.display()))?;
        }
        let seq = BUNDLED_AF_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp_link = parent.join(format!(".{tmp_prefix}.{}.{}.tmp", std::process::id(), seq));
        let _ = fs::remove_file(&tmp_link);
        std::os::unix::fs::symlink(target, &tmp_link).with_context(|| {
            format!(
                "failed to create temp symlink {} -> {}",
                tmp_link.display(),
                target.display()
            )
        })?;
        if let Err(err) = fs::rename(&tmp_link, link_path) {
            let _ = fs::remove_file(&tmp_link);
            return Err(err).with_context(|| {
                format!(
                    "failed to move symlink {} into {}",
                    tmp_link.display(),
                    link_path.display()
                )
            });
        }
    }
    #[cfg(not(unix))]
    {
        let _ = (link_path, target, tmp_prefix);
    }
    Ok(())
}

fn resolve_state_root_for_af(
    bundled_af: &Path,
    explicit_state_root: Option<&OsStr>,
) -> Result<PathBuf> {
    resolve_state_root_for_af_with_timeout(bundled_af, explicit_state_root, AF_PROBE_TIMEOUT)
}

fn resolve_state_root_for_af_with_timeout(
    bundled_af: &Path,
    explicit_state_root: Option<&OsStr>,
    timeout: Duration,
) -> Result<PathBuf> {
    if let Some(raw) = explicit_state_root {
        let raw_str = raw.to_string_lossy();
        let trimmed = raw_str.trim();
        if !trimmed.is_empty() {
            let path = PathBuf::from(trimmed);
            if !path.is_absolute() {
                bail!("AGENT_FLOW_STATE_ROOT must be absolute: {trimmed}");
            }
            return Ok(path);
        }
    }
    let mut cmd = Command::new(bundled_af);
    cmd.arg("state-root");
    let label = format!("{} state-root", bundled_af.display());
    let output = run_command_output_with_timeout(&mut cmd, timeout, &label)?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        bail!(
            "{} state-root failed ({}): {stderr}",
            bundled_af.display(),
            output.status
        );
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_state_root_output(&stdout).with_context(|| {
        format!(
            "invalid state-root output from {}: {}",
            bundled_af.display(),
            stdout.trim()
        )
    })
}

fn parse_state_root_output(stdout: &str) -> Option<PathBuf> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(path) = parse_state_root_json(trimmed) {
        return Some(path);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Some(path) = parse_state_root_json(candidate) {
            return Some(path);
        }
    }
    let first_line = trimmed.lines().next()?.trim();
    let path = PathBuf::from(first_line);
    path.is_absolute().then_some(path)
}

fn parse_state_root_json(raw: &str) -> Option<PathBuf> {
    if !raw.starts_with('{') {
        return None;
    }
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    for key in ["resolved", "state_root", "stateRoot"] {
        if let Some(candidate) = value.get(key).and_then(serde_json::Value::as_str) {
            let trimmed = candidate.trim();
            if !trimmed.is_empty() {
                let path = PathBuf::from(trimmed);
                if path.is_absolute() {
                    return Some(path);
                }
            }
        }
    }
    None
}

fn probe_af_version(bundled_af: &Path) -> String {
    probe_af_version_with_timeout(bundled_af, AF_PROBE_TIMEOUT)
}

fn probe_af_version_with_timeout(bundled_af: &Path, timeout: Duration) -> String {
    let mut cmd = Command::new(bundled_af);
    cmd.arg("--version");
    let label = format!("{} --version", bundled_af.display());
    let Ok(output) = run_command_output_with_timeout(&mut cmd, timeout, &label) else {
        return "unknown".to_string();
    };
    if !output.status.success() {
        return "unknown".to_string();
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    parse_af_version_output(&stdout)
}

fn parse_af_version_output(stdout: &str) -> String {
    let Some(first_line) = stdout.lines().map(str::trim).find(|line| !line.is_empty()) else {
        return "unknown".to_string();
    };
    let candidate = first_line.strip_prefix("af ").unwrap_or(first_line).trim();
    if candidate.is_empty()
        || candidate.contains('/')
        || candidate.contains('\\')
        || candidate.contains("..")
        || candidate.contains('\0')
        || candidate.chars().any(char::is_whitespace)
    {
        return "unknown".to_string();
    }
    candidate.to_string()
}

fn check_tools_lock_status(
    state_root: &Path,
    target_af: &Path,
    expected_sha256: &str,
) -> Option<String> {
    let lock_path = state_root.join("tools.lock.json");
    let raw = match fs::read_to_string(&lock_path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Some(format!(
                "tools.lock.json is missing ({})",
                lock_path.display()
            ));
        }
        Err(err) => {
            return Some(format!(
                "failed to read tools.lock.json ({}): {err}",
                lock_path.display()
            ));
        }
    };
    let doc = match serde_json::from_str::<ToolsLockDoc>(&raw) {
        Ok(doc) => doc,
        Err(err) => {
            return Some(format!(
                "tools.lock.json is invalid JSON ({}): {err}",
                lock_path.display()
            ));
        }
    };
    if doc.schema != Some(1) {
        return Some(format!(
            "tools.lock.json schema is unsupported ({:?})",
            doc.schema
        ));
    }
    let Some(af) = doc.af else {
        return Some("tools.lock.json is missing af entry".to_string());
    };
    let Some(locked_path_str) = af.path.as_deref() else {
        return Some("tools.lock.json af.path is missing".to_string());
    };
    let locked_path = Path::new(locked_path_str);
    if !locked_path.is_absolute() {
        return Some(format!(
            "tools.lock.json af.path must be absolute ({locked_path_str})"
        ));
    }
    if locked_path.parent().and_then(Path::file_name) == Some(OsStr::new("current")) {
        return Some(format!(
            "tools.lock.json af.path must not point through current symlink ({locked_path_str})"
        ));
    }
    let Ok(meta) = fs::symlink_metadata(locked_path) else {
        return Some(format!(
            "tools.lock.json af.path does not exist ({locked_path_str})"
        ));
    };
    if !meta.is_file() || meta.file_type().is_symlink() {
        return Some(format!(
            "tools.lock.json af.path is not a regular file ({locked_path_str})"
        ));
    }
    if !paths_equivalent(locked_path, target_af) {
        return Some(format!(
            "tools.lock.json af.path is outdated (expected {}, found {locked_path_str})",
            target_af.display()
        ));
    }
    if !af
        .sha256
        .as_deref()
        .is_some_and(|s| s.eq_ignore_ascii_case(expected_sha256))
    {
        return Some("tools.lock.json af.sha256 does not match bundled af".to_string());
    }
    if !is_executable_file(locked_path) {
        return Some(format!(
            "tools.lock.json af.path is not executable ({locked_path_str})"
        ));
    }
    match fs::read(locked_path) {
        Ok(bytes) if sha256_hex(&bytes) == expected_sha256 => None,
        Ok(_) => Some(format!(
            "installed af binary sha256 mismatch ({locked_path_str})"
        )),
        Err(err) => Some(format!(
            "failed to read installed af binary ({locked_path_str}): {err}"
        )),
    }
}

fn is_tools_lock_current(state_root: &Path, target_af: &Path, expected_sha256: &str) -> bool {
    check_tools_lock_status(state_root, target_af, expected_sha256).is_none()
}

fn install_bundled_af_binary(
    target_af: &Path,
    bundled_bytes: &[u8],
    expected_sha256: &str,
) -> Result<()> {
    let version_dir = target_af
        .parent()
        .context("target af path has no parent directory")?;
    fs::create_dir_all(version_dir)
        .with_context(|| format!("failed to create {}", version_dir.display()))?;

    if let Ok(meta) = fs::symlink_metadata(target_af) {
        if meta.is_file()
            && !meta.file_type().is_symlink()
            && fs::read(target_af)
                .ok()
                .is_some_and(|bytes| sha256_hex(&bytes) == expected_sha256)
        {
            set_executable_permissions(target_af)?;
            return Ok(());
        }
        if meta.is_dir() {
            fs::remove_dir_all(target_af)
                .with_context(|| format!("failed to remove directory {}", target_af.display()))?;
        }
    }

    let seq = BUNDLED_AF_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = version_dir.join(format!(".af.{}.{}.tmp", std::process::id(), seq));
    let write_result = (|| -> Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp_path)
            .with_context(|| format!("failed to create temp file {}", tmp_path.display()))?;
        file.write_all(bundled_bytes)
            .with_context(|| format!("failed to write {}", tmp_path.display()))?;
        file.sync_all()
            .with_context(|| format!("failed to sync {}", tmp_path.display()))?;
        drop(file);
        set_executable_permissions(&tmp_path)?;
        fs::rename(&tmp_path, target_af).with_context(|| {
            format!(
                "failed to move {} into {}",
                tmp_path.display(),
                target_af.display()
            )
        })?;
        Ok(())
    })();
    if write_result.is_err() {
        let _ = fs::remove_file(&tmp_path);
    }
    write_result
}

fn set_executable_permissions(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755))
            .with_context(|| format!("failed to chmod 0755 {}", path.display()))?;
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
    Ok(())
}

fn sha256_hex(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a_2f98,
        0x7137_4491,
        0xb5c0_fbcf,
        0xe9b5_dba5,
        0x3956_c25b,
        0x59f1_11f1,
        0x923f_82a4,
        0xab1c_5ed5,
        0xd807_aa98,
        0x1283_5b01,
        0x2431_85be,
        0x550c_7dc3,
        0x72be_5d74,
        0x80de_b1fe,
        0x9bdc_06a7,
        0xc19b_f174,
        0xe49b_69c1,
        0xefbe_4786,
        0x0fc1_9dc6,
        0x240c_a1cc,
        0x2de9_2c6f,
        0x4a74_84aa,
        0x5cb0_a9dc,
        0x76f9_88da,
        0x983e_5152,
        0xa831_c66d,
        0xb003_27c8,
        0xbf59_7fc7,
        0xc6e0_0bf3,
        0xd5a7_9147,
        0x06ca_6351,
        0x1429_2967,
        0x27b7_0a85,
        0x2e1b_2138,
        0x4d2c_6dfc,
        0x5338_0d13,
        0x650a_7354,
        0x766a_0abb,
        0x81c2_c92e,
        0x9272_2c85,
        0xa2bf_e8a1,
        0xa81a_664b,
        0xc24b_8b70,
        0xc76c_51a3,
        0xd192_e819,
        0xd699_0624,
        0xf40e_3585,
        0x106a_a070,
        0x19a4_c116,
        0x1e37_6c08,
        0x2748_774c,
        0x34b0_bcb5,
        0x391c_0cb3,
        0x4ed8_aa4a,
        0x5b9c_ca4f,
        0x682e_6ff3,
        0x748f_82ee,
        0x78a5_636f,
        0x84c8_7814,
        0x8cc7_0208,
        0x90be_fffa,
        0xa450_6ceb,
        0xbef9_a3f7,
        0xc671_78f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09_e667,
        0xbb67_ae85,
        0x3c6e_f372,
        0xa54f_f53a,
        0x510e_527f,
        0x9b05_688c,
        0x1f83_d9ab,
        0x5be0_cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(data.len() + 72);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for block in padded.as_chunks::<64>().0 {
        let mut w = [0u32; 64];
        for (i, word) in block.as_chunks::<4>().0.iter().enumerate() {
            w[i] = u32::from_be_bytes(*word);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{word:08x}");
    }
    hex
}

fn default_system_node_candidates() -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    if let Some(exe_dir) = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
    {
        candidates.push(exe_dir.join(NODE_EXE_NAME));
        candidates.push(exe_dir.join("bin").join(NODE_EXE_NAME));
    }
    #[cfg(windows)]
    {
        candidates.push(PathBuf::from(r"C:\Program Files\nodejs\node.exe"));
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\nodejs\node.exe"));
    }
    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/opt/homebrew/bin/node"));
        candidates.push(PathBuf::from("/usr/local/bin/node"));
    }
    candidates
}

fn resolve_user_home() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
}

fn non_empty_path(path: Option<&Path>) -> Option<&Path> {
    path.filter(|p| !p.as_os_str().is_empty())
}

fn find_latest_versioned_node(versions_dir: &Path, suffix: &[&str]) -> Option<PathBuf> {
    let entries = fs::read_dir(versions_dir).ok()?;
    let mut candidates: Vec<((u64, u64, u64), String, PathBuf)> = Vec::new();

    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let mut node_path = entry.path();
        for part in suffix {
            node_path.push(part);
        }
        if is_executable_file(&node_path) {
            candidates.push((parse_semver_triple(&name), name, node_path));
        }
    }

    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, _, path)| path)
}

fn parse_semver_triple(raw: &str) -> (u64, u64, u64) {
    let trimmed = raw.trim().trim_start_matches('v');
    let core = trimmed.split('-').next().unwrap_or(trimmed);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn rotate_log_if_oversized(path: &Path) {
    let Ok(meta) = fs::metadata(path) else {
        return;
    };
    if meta.len() > LOG_ROTATE_LIMIT_BYTES {
        let rotated = PathBuf::from(format!("{}.1", path.display()));
        let _ = fs::rename(path, rotated);
    }
}

fn open_server_log(path: &Path) -> Result<(File, File, u64)> {
    let mut options = OpenOptions::new();
    options.create(true).append(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let stdout_file = options
        .open(path)
        .with_context(|| format!("failed to open server log {}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = stdout_file.metadata()
            && meta.permissions().mode() & 0o077 != 0
        {
            stdout_file
                .set_permissions(fs::Permissions::from_mode(0o600))
                .with_context(|| format!("failed to restrict permissions on {}", path.display()))?;
        }
    }
    let start_offset = stdout_file.metadata().map(|m| m.len()).unwrap_or(0);
    let stderr_file = stdout_file
        .try_clone()
        .with_context(|| format!("failed to duplicate log handle {}", path.display()))?;
    Ok((stdout_file, stderr_file, start_offset))
}

fn read_log_tail(path: &Path, start_offset: u64, max_lines: usize, max_bytes: usize) -> String {
    let Ok(mut file) = File::open(path) else {
        return String::new();
    };
    let Ok(len) = file.metadata().map(|m| m.len()) else {
        return String::new();
    };
    let seek_pos = if len > start_offset {
        start_offset.max(len.saturating_sub(max_bytes as u64))
    } else {
        len.saturating_sub(max_bytes as u64)
    };
    if file.seek(SeekFrom::Start(seek_pos)).is_err() {
        return String::new();
    }
    let mut buf = Vec::new();
    if file.read_to_end(&mut buf).is_err() {
        return String::new();
    }
    let text = String::from_utf8_lossy(&buf);
    let lines: Vec<&str> = text.lines().collect();
    let keep_from = lines.len().saturating_sub(max_lines);
    lines[keep_from..].join("\n").trim().to_string()
}

fn format_log_tail_suffix(tail: &str) -> String {
    if tail.is_empty() {
        String::new()
    } else {
        format!("\n--- server log tail ---\n{tail}")
    }
}

#[cfg(unix)]
fn send_signal_to_child(pid: u32, signal: &str, use_process_group: bool) {
    if pid <= 1 {
        return;
    }
    let target = if use_process_group {
        format!("-{pid}")
    } else {
        pid.to_string()
    };
    let _ = Command::new("/bin/kill")
        .args([signal, &target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

fn wait_for_exit(child: &mut Child, timeout: Duration) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) => {}
            Err(_) => return true,
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        thread::sleep(SHUTDOWN_POLL_INTERVAL.min(deadline.saturating_duration_since(now)));
    }
}

/// Detects and recovers an orphaned GPUI-managed Desk server recorded in `<home>/desktop/backend.json`.
///
/// Uses a 2s `/api/health` probe, verifies process identity (`start_time`, `command_line`, `--home`,
/// `entry`) before any signal, and escalates `SIGTERM` -> bounded wait -> `SIGKILL` (with a second
/// identity check before `SIGKILL` to guard against PID reuse).
pub async fn recover_orphaned_backend(home_dir: &Path, opts: RecoveryOptions) -> RecoveryOutcome {
    let deps = LiveRecoveryDeps;
    recover_orphaned_backend_with(home_dir, opts, &deps).await
}

#[derive(Debug, Deserialize)]
struct ServerJsonPid {
    pid: u32,
}

trait RecoveryDeps {
    fn is_alive(&self, pid: u32) -> bool;
    async fn probe_healthy(&self, port: u16) -> bool;
    fn inspect(&self, pid: u32) -> Option<ProcessIdentity>;
    fn send_signal(&self, pid: u32, signal: &'static str);
    async fn sleep(&self, dur: Duration);
}

struct LiveRecoveryDeps;

impl RecoveryDeps for LiveRecoveryDeps {
    fn is_alive(&self, pid: u32) -> bool {
        is_os_process_alive(pid)
    }

    async fn probe_healthy(&self, port: u16) -> bool {
        let url = format!("http://127.0.0.1:{port}");
        matches!(DeskClient::probe_health(&url).await, Ok(h) if h.ok)
    }

    fn inspect(&self, pid: u32) -> Option<ProcessIdentity> {
        inspect_process(pid)
    }

    fn send_signal(&self, pid: u32, signal: &'static str) {
        if is_protected_pid(pid) {
            return;
        }
        #[cfg(unix)]
        send_signal_to_child(pid, signal, false);
        #[cfg(not(unix))]
        {
            let _ = (pid, signal);
        }
    }

    async fn sleep(&self, dur: Duration) {
        tokio::time::sleep(dur).await;
    }
}

async fn recover_orphaned_backend_with<D: RecoveryDeps>(
    home_dir: &Path,
    opts: RecoveryOptions,
    deps: &D,
) -> RecoveryOutcome {
    let Some(record) = read_desktop_backend_record(home_dir) else {
        return RecoveryOutcome::None;
    };

    if is_protected_pid(record.pid) {
        clear_desktop_backend_record(home_dir, None);
        return RecoveryOutcome::RefusedMismatch { pid: record.pid };
    }

    if !deps.is_alive(record.pid) {
        cleanup_recovered_locks(home_dir, record.pid);
        return RecoveryOutcome::CleanedStale { pid: record.pid };
    }

    if deps.probe_healthy(record.port).await {
        let live = deps.inspect(record.pid);
        if verify_backend_identity(&record, home_dir, live.as_ref()) {
            return RecoveryOutcome::Healthy {
                pid: record.pid,
                port: record.port,
            };
        }
        clear_desktop_backend_record(home_dir, Some(record.pid));
        return RecoveryOutcome::RefusedMismatch { pid: record.pid };
    }

    let live = deps.inspect(record.pid);
    if !verify_backend_identity(&record, home_dir, live.as_ref()) {
        clear_desktop_backend_record(home_dir, Some(record.pid));
        return RecoveryOutcome::RefusedMismatch { pid: record.pid };
    }

    deps.send_signal(record.pid, "-TERM");
    if wait_for_pid_exit(record.pid, opts.term_grace, opts.poll_interval, deps).await {
        cleanup_recovered_locks(home_dir, record.pid);
        return RecoveryOutcome::Recovered {
            pid: record.pid,
            signal: "SIGTERM",
        };
    }

    let rechecked = deps.inspect(record.pid);
    if !verify_backend_identity(&record, home_dir, rechecked.as_ref()) {
        if !deps.is_alive(record.pid) {
            cleanup_recovered_locks(home_dir, record.pid);
            return RecoveryOutcome::Recovered {
                pid: record.pid,
                signal: "SIGTERM",
            };
        }
        clear_desktop_backend_record(home_dir, Some(record.pid));
        return RecoveryOutcome::RefusedMismatch { pid: record.pid };
    }

    deps.send_signal(record.pid, "-KILL");
    if wait_for_pid_exit(record.pid, opts.kill_grace, opts.poll_interval, deps).await {
        cleanup_recovered_locks(home_dir, record.pid);
        return RecoveryOutcome::Recovered {
            pid: record.pid,
            signal: "SIGKILL",
        };
    }

    RecoveryOutcome::StillAlive { pid: record.pid }
}

async fn wait_for_pid_exit<D: RecoveryDeps>(
    pid: u32,
    grace: Duration,
    poll_interval: Duration,
    deps: &D,
) -> bool {
    let deadline = Instant::now() + grace;
    loop {
        if !deps.is_alive(pid) {
            return true;
        }
        let now = Instant::now();
        if now >= deadline {
            return false;
        }
        let step = poll_interval.max(Duration::from_millis(1));
        deps.sleep(step.min(deadline.saturating_duration_since(now)))
            .await;
    }
}

fn cleanup_recovered_locks(home_dir: &Path, expected_pid: u32) {
    clear_desktop_backend_record(home_dir, Some(expected_pid));
    remove_matching_server_json(home_dir, expected_pid);
    remove_matching_exclusive_lock(home_dir, expected_pid);
}

fn remove_matching_server_json(home_dir: &Path, expected_pid: u32) {
    let path = home_dir.join("server.json");
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    if let Ok(parsed) = serde_json::from_str::<ServerJsonPid>(&raw)
        && parsed.pid == expected_pid
    {
        let _ = fs::remove_file(path);
    }
}

fn remove_matching_exclusive_lock(home_dir: &Path, expected_pid: u32) {
    let path = home_dir.join("desk.server.lock");
    let Ok(raw) = fs::read_to_string(&path) else {
        return;
    };
    let trimmed = raw.trim();
    let parsed_pid = trimmed.parse::<u32>().ok().or_else(|| {
        serde_json::from_str::<ServerJsonPid>(trimmed)
            .ok()
            .map(|s| s.pid)
    });
    if parsed_pid == Some(expected_pid) {
        let _ = fs::remove_file(path);
    }
}

/// Verifies that a live process matches the persisted [`DesktopBackendRecord`] and expected home.
pub fn verify_backend_identity(
    record: &DesktopBackendRecord,
    expected_home: &Path,
    live: Option<&ProcessIdentity>,
) -> bool {
    if is_protected_pid(record.pid) {
        return false;
    }
    if !paths_equivalent(&record.home, expected_home) {
        return false;
    }
    let Some(live) = live else {
        return false;
    };
    if live.state.starts_with('Z') {
        return false;
    }
    if normalize_ws(&live.start_time) != normalize_ws(&record.start_time) {
        return false;
    }
    if !record.command_line.trim().is_empty()
        && normalize_ws(&live.command_line) != normalize_ws(&record.command_line)
    {
        return false;
    }
    let entry_matches = has_command_fragment(&live.command_line, &record.entry.to_string_lossy())
        || fs::canonicalize(&record.entry).ok().is_some_and(|canon| {
            has_command_fragment(&live.command_line, &canon.to_string_lossy())
        })
        || has_linked_entry(&live.command_line, &record.entry);
    if !entry_matches {
        return false;
    }
    if !has_home_arg(&live.command_line, &record.home, expected_home) {
        return false;
    }
    if !has_command_fragment(&live.command_line, "--port") {
        return false;
    }
    true
}

fn has_home_arg(command_line: &str, record_home: &Path, expected_home: &Path) -> bool {
    let mut candidates = vec![
        record_home.to_string_lossy().into_owned(),
        expected_home.to_string_lossy().into_owned(),
    ];
    if let Ok(c) = fs::canonicalize(record_home) {
        candidates.push(c.to_string_lossy().into_owned());
    }
    if let Ok(c) = fs::canonicalize(expected_home) {
        candidates.push(c.to_string_lossy().into_owned());
    }
    candidates.into_iter().any(|home| {
        has_command_fragment(command_line, &format!("--home {home}"))
            || has_command_fragment(command_line, &format!("--home={home}"))
    }) || has_linked_home(command_line, record_home)
}

fn has_linked_home(command_line: &str, record_home: &Path) -> bool {
    let command = normalize_ws(command_line);
    command.match_indices(" --home").any(|(start, flag)| {
        let rest = &command[start + flag.len()..];
        rest.strip_prefix(' ')
            .or_else(|| rest.strip_prefix('='))
            .map(|value| value.split_once(" --").map_or(value, |(value, _)| value))
            .is_some_and(|value| paths_equivalent(Path::new(value), record_home))
    })
}

fn has_linked_entry(command_line: &str, entry: &Path) -> bool {
    let Ok(target) = fs::canonicalize(entry) else {
        return false;
    };
    let command = normalize_ws(command_line);
    let program = command
        .split_once(" --")
        .map_or(command.as_str(), |(program, _)| program);
    std::iter::once(0)
        .chain(program.match_indices(' ').map(|(space, _)| space + 1))
        .any(|start| fs::canonicalize(&program[start..]).is_ok_and(|path| path == target))
}

fn has_command_fragment(command_line: &str, fragment: &str) -> bool {
    let hay = normalize_ws(command_line);
    let needle = normalize_ws(fragment);
    if needle.is_empty() {
        return false;
    }
    let mut offset = 0usize;
    while let Some(rel) = hay[offset..].find(&needle) {
        let start = offset + rel;
        let end = start + needle.len();
        let before_ok = start == 0 || hay.as_bytes()[start - 1] == b' ';
        let after_ok = end == hay.len() || hay.as_bytes()[end] == b' ';
        if before_ok && after_ok {
            return true;
        }
        offset = start + 1;
    }
    false
}

fn normalize_ws(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn paths_equivalent(a: &Path, b: &Path) -> bool {
    let abs_a = absolutize_or_canonical(a);
    let abs_b = absolutize_or_canonical(b);
    abs_a == abs_b
}

fn absolutize_or_canonical(path: &Path) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    }
}

fn is_protected_pid(pid: u32) -> bool {
    if pid <= 1 || pid == std::process::id() {
        return true;
    }
    #[cfg(unix)]
    if pid == std::os::unix::process::parent_id() {
        return true;
    }
    false
}

fn is_os_process_alive(pid: u32) -> bool {
    if pid == 0 {
        return false;
    }
    #[cfg(unix)]
    {
        inspect_process(pid).is_some()
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

fn current_utc_iso8601() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let hour = rem / 3_600;
    let min = (rem % 3_600) / 60;
    let sec = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!("{y:04}-{m:02}-{d:02}T{hour:02}:{min:02}:{sec:02}.000Z")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static TEST_COUNTER: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(label: &str) -> PathBuf {
        let id = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "desk-gpui-server-host-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_executable(path: &Path, body: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(path, body).expect("write file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).expect("metadata").permissions();
            perms.set_mode(0o755);
            fs::set_permissions(path, perms).expect("chmod");
        }
    }

    #[test]
    fn resolve_node_binary_prefers_explicit_and_fails_fast_when_invalid() {
        let root = temp_dir("node-explicit");
        let explicit_bin = root.join("custom-node");
        write_executable(&explicit_bin, "#!/bin/sh\nexit 0\n");

        let resolved = resolve_node_binary_with(Some(&explicit_bin), None, None, None, &[])
            .expect("resolve explicit");
        assert_eq!(resolved, explicit_bin);

        let missing = root.join("missing-node");
        let err = resolve_node_binary_with(Some(&missing), None, None, None, &[])
            .expect_err("missing explicit must fail");
        assert!(err.to_string().contains("--node-bin"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_node_binary_respects_env_path_system_and_latest_nvm_semver() {
        let root = temp_dir("node-order");
        let env_bin = root.join("env-node");
        let path_dir = root.join("path-bin");
        let path_bin = path_dir.join(NODE_EXE_NAME);
        let sys_bin = root.join("homebrew/bin/node");
        let home = root.join("home");
        let nvm_v9 = home
            .join(".nvm/versions/node/v9.9.9/bin")
            .join(NODE_EXE_NAME);
        let nvm_v20 = home
            .join(".nvm/versions/node/v20.11.0/bin")
            .join(NODE_EXE_NAME);
        let nvm_v24 = home
            .join(".nvm/versions/node/v24.14.1/bin")
            .join(NODE_EXE_NAME);

        for bin in [&env_bin, &path_bin, &sys_bin, &nvm_v9, &nvm_v20, &nvm_v24] {
            write_executable(bin, "#!/bin/sh\nexit 0\n");
        }

        let r_env = resolve_node_binary_with(
            None,
            Some(&env_bin),
            Some(path_dir.as_os_str()),
            Some(&home),
            std::slice::from_ref(&sys_bin),
        )
        .expect("env wins");
        assert_eq!(r_env, env_bin);

        let r_path = resolve_node_binary_with(
            None,
            None,
            Some(path_dir.as_os_str()),
            Some(&home),
            std::slice::from_ref(&sys_bin),
        )
        .expect("PATH wins");
        assert_eq!(r_path, path_bin);

        let r_sys = resolve_node_binary_with(
            None,
            None,
            None,
            Some(&home),
            std::slice::from_ref(&sys_bin),
        )
        .expect("system wins");
        assert_eq!(r_sys, sys_bin);

        let r_nvm =
            resolve_node_binary_with(None, None, None, Some(&home), &[]).expect("latest nvm wins");
        assert_eq!(r_nvm, nvm_v24);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_node_binary_finds_volta_and_fnm_fallbacks() {
        let root = temp_dir("node-volta-fnm");
        let volta_home = root.join("volta-home");
        let volta_bin = volta_home.join(".volta/bin").join(NODE_EXE_NAME);
        write_executable(&volta_bin, "#!/bin/sh\nexit 0\n");

        let resolved_volta =
            resolve_node_binary_with(None, None, None, Some(&volta_home), &[]).expect("volta");
        assert_eq!(resolved_volta, volta_bin);

        let fnm_home = root.join("fnm-home");
        let fnm_v22 = fnm_home
            .join(".fnm/node-versions/v22.5.0/installation/bin")
            .join(NODE_EXE_NAME);
        let fnm_v24 = fnm_home
            .join(".fnm/node-versions/v24.2.0/installation/bin")
            .join(NODE_EXE_NAME);
        write_executable(&fnm_v22, "#!/bin/sh\nexit 0\n");
        write_executable(&fnm_v24, "#!/bin/sh\nexit 0\n");

        let resolved_fnm =
            resolve_node_binary_with(None, None, None, Some(&fnm_home), &[]).expect("fnm");
        assert_eq!(resolved_fnm, fnm_v24);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_server_entry_checks_explicit_env_bundle_and_dev_repo() {
        let root = temp_dir("server-entry");
        let explicit = root.join("explicit-cli.js");
        let env_entry = root.join("env-cli.js");
        fs::write(&explicit, "console.log('explicit');\n").expect("write explicit");
        fs::write(&env_entry, "console.log('env');\n").expect("write env");

        let app_exe = root.join("AgentFlow.app/Contents/MacOS/desk-gpui");
        let bundle_entry = root.join("AgentFlow.app/Contents/Resources/desk-server/cli.js");
        fs::create_dir_all(app_exe.parent().expect("macos dir")).expect("mkdir macos");
        fs::create_dir_all(bundle_entry.parent().expect("bundle dir")).expect("mkdir bundle");
        fs::write(&app_exe, "").expect("write fake exe");
        fs::write(&bundle_entry, "console.log('bundle');\n").expect("write bundle");

        let repo_root = root.join("repo");
        let dev_entry = repo_root.join("app/apps/cli/dist/cli.js");
        let dev_cwd = repo_root.join("experiments/desk-gpui");
        fs::create_dir_all(dev_entry.parent().expect("dev dir")).expect("mkdir dev");
        fs::create_dir_all(&dev_cwd).expect("mkdir cwd");
        fs::write(&dev_entry, "console.log('dev');\n").expect("write dev");

        assert_eq!(
            resolve_server_entry_with(
                Some(&explicit),
                Some(&env_entry),
                Some(&app_exe),
                Some(&dev_cwd)
            )
            .expect("explicit"),
            explicit
        );
        assert_eq!(
            resolve_server_entry_with(None, Some(&env_entry), Some(&app_exe), Some(&dev_cwd))
                .expect("env"),
            env_entry
        );
        assert_eq!(
            resolve_server_entry_with(None, None, Some(&app_exe), Some(&dev_cwd)).expect("bundle"),
            fs::canonicalize(&bundle_entry).expect("canonical bundle")
        );
        assert_eq!(
            resolve_server_entry_with(None, None, None, Some(&dev_cwd)).expect("dev"),
            fs::canonicalize(&dev_entry).expect("canonical dev")
        );

        let missing = root.join("nope.js");
        assert!(resolve_server_entry_with(Some(&missing), None, None, None).is_err());

        let _ = fs::remove_file(&bundle_entry);
        let dist_bundle_entry =
            root.join("AgentFlow.app/Contents/Resources/desk-server/dist/cli.js");
        fs::create_dir_all(dist_bundle_entry.parent().expect("dist dir")).expect("mkdir dist");
        fs::write(&dist_bundle_entry, "console.log('dist-bundle');\n").expect("write dist bundle");
        assert_eq!(
            resolve_server_entry_with(None, None, Some(&app_exe), Some(&dev_cwd))
                .expect("dist bundle"),
            fs::canonicalize(&dist_bundle_entry).expect("canonical dist bundle")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_server_entry_and_af_bin_support_windows_portable_bundle_layout() {
        let root = temp_dir("windows-portable");
        let portable_dir = root.join("AgentFlow-Desk-GPUI-windows-x64");
        let app_exe = portable_dir.join("desk-gpui.exe");
        let server_entry = portable_dir.join("desk-server/dist/cli.js");
        let af_exe = portable_dir.join("af.exe");

        fs::create_dir_all(server_entry.parent().expect("server dist dir")).expect("mkdir dist");
        fs::write(&app_exe, "").expect("write exe");
        fs::write(&server_entry, "console.log('win');\n").expect("write cli.js");
        fs::write(&af_exe, "").expect("write af.exe");

        assert_eq!(
            resolve_server_entry_with(None, None, Some(&app_exe), None).expect("portable cli.js"),
            fs::canonicalize(&server_entry).expect("canonical portable cli.js")
        );
        assert_eq!(
            bundled_af_bin_dir(Some(&app_exe)).expect("portable af dir"),
            fs::canonicalize(&portable_dir).expect("canonical portable dir")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_rust_server_binary_checks_explicit_env_bundle_and_dev_repo() {
        let root = temp_dir("rust-server-bin");
        let explicit = root.join("custom-af-desk-server");
        let js_explicit = root.join("legacy-cli.js");
        let env_server_bin = root.join("env-server-bin");
        let env_rust_bin = root.join("env-rust-bin");
        write_executable(&explicit, "#!/bin/sh\nexit 0\n");
        fs::write(&js_explicit, "// js\n").expect("write js");
        write_executable(&env_server_bin, "#!/bin/sh\nexit 0\n");
        write_executable(&env_rust_bin, "#!/bin/sh\nexit 0\n");

        let mac_exe = root.join("AgentFlow.app/Contents/MacOS/desk-gpui");
        let mac_bundle_bin = root
            .join("AgentFlow.app/Contents/Resources/bin")
            .join(RUST_SERVER_EXE_NAME);
        fs::create_dir_all(mac_exe.parent().expect("macos dir")).expect("mkdir macos");
        fs::write(&mac_exe, "").expect("write exe");
        write_executable(&mac_bundle_bin, "#!/bin/sh\nexit 0\n");

        let repo_root = root.join("repo");
        let dev_cwd = repo_root.join("experiments/desk-gpui");
        fs::create_dir_all(&dev_cwd).expect("mkdir cwd");
        let dev_debug = repo_root
            .join("server-rs/target/debug")
            .join(RUST_SERVER_EXE_NAME);
        let dev_release = repo_root
            .join("server-rs/target/release")
            .join(RUST_SERVER_EXE_NAME);
        write_executable(&dev_debug, "#!/bin/sh\nexit 0\n");

        assert_eq!(
            resolve_rust_server_binary_with(
                Some(&explicit),
                Some(&env_server_bin),
                Some(&env_rust_bin),
                Some(&mac_exe),
                Some(&dev_cwd),
            )
            .expect("explicit non-js"),
            explicit
        );
        assert_eq!(
            resolve_rust_server_binary_with(
                Some(&js_explicit),
                Some(&env_server_bin),
                Some(&env_rust_bin),
                Some(&mac_exe),
                Some(&dev_cwd),
            )
            .expect("js explicit ignored for rust binary"),
            env_server_bin
        );
        assert_eq!(
            resolve_rust_server_binary_with(
                None,
                None,
                Some(&env_rust_bin),
                Some(&mac_exe),
                Some(&dev_cwd),
            )
            .expect("AFDESK_RUST_SERVER_BIN"),
            env_rust_bin
        );
        assert_eq!(
            resolve_rust_server_binary_with(None, None, None, Some(&mac_exe), Some(&dev_cwd))
                .expect("mac bundle"),
            fs::canonicalize(&mac_bundle_bin).expect("canonical mac bundle")
        );
        assert_eq!(
            resolve_rust_server_binary_with(None, None, None, None, Some(&dev_cwd))
                .expect("dev debug fallback"),
            fs::canonicalize(&dev_debug).expect("canonical dev debug")
        );

        write_executable(&dev_release, "#!/bin/sh\nexit 0\n");
        assert_eq!(
            resolve_rust_server_binary_with(None, None, None, None, Some(&dev_cwd))
                .expect("dev release preferred over debug"),
            fs::canonicalize(&dev_release).expect("canonical dev release")
        );

        let win_dir = root.join("AgentFlow-Desk-GPUI-windows-x64");
        let win_exe = win_dir.join("desk-gpui.exe");
        let win_bin = win_dir.join("bin").join(RUST_SERVER_EXE_NAME);
        fs::create_dir_all(&win_dir).expect("mkdir win");
        fs::write(&win_exe, "").expect("write win exe");
        write_executable(&win_bin, "#!/bin/sh\nexit 0\n");
        assert_eq!(
            resolve_rust_server_binary_with(None, None, None, Some(&win_exe), None)
                .expect("win bundle"),
            fs::canonicalize(&win_bin).expect("canonical win bundle")
        );

        let missing = root.join("missing-server");
        assert!(resolve_rust_server_binary_with(Some(&missing), None, None, None, None).is_err());
        assert!(resolve_rust_server_binary_with(None, Some(&missing), None, None, None).is_err());
        assert!(resolve_rust_server_binary_with(None, None, Some(&missing), None, None).is_err());

        assert!(!should_use_legacy_node(None, None));
        assert!(!should_use_legacy_node(
            Some(Path::new("/bin/af-desk-server")),
            None
        ));
        assert!(should_use_legacy_node(Some(Path::new("/tmp/cli.js")), None));
        assert!(should_use_legacy_node(
            Some(Path::new("/tmp/cli.mjs")),
            None
        ));
        assert!(should_use_legacy_node(None, Some(Path::new("/tmp/cli.js"))));
        assert!(!should_use_legacy_node(
            Some(Path::new("/bin/af-desk-server")),
            Some(Path::new("/tmp/cli.js")),
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn resolve_migrations_and_web_dirs_check_bundle_and_dev_repo() {
        let root = temp_dir("rust-assets");
        let mac_exe = root.join("AgentFlow.app/Contents/MacOS/desk-gpui");
        let bundle_drizzle = root.join("AgentFlow.app/Contents/Resources/drizzle");
        let bundle_web = root.join("AgentFlow.app/Contents/Resources/web");
        fs::create_dir_all(mac_exe.parent().expect("macos")).expect("mkdir macos");
        fs::create_dir_all(&bundle_drizzle).expect("mkdir bundle drizzle");
        fs::create_dir_all(&bundle_web).expect("mkdir bundle web");
        fs::write(&mac_exe, "").expect("write exe");

        let repo_root = root.join("repo");
        let dev_cwd = repo_root.join("experiments/desk-gpui");
        let repo_drizzle = repo_root.join("server-rs/crates/af-desk-db/migrations");
        let repo_web = repo_root.join("app/apps/web/dist");
        fs::create_dir_all(&dev_cwd).expect("mkdir cwd");
        fs::create_dir_all(&repo_drizzle).expect("mkdir repo drizzle");
        fs::create_dir_all(&repo_web).expect("mkdir repo web");

        assert_eq!(
            resolve_migrations_dir_with(Some(&mac_exe), Some(&dev_cwd)).expect("bundle drizzle"),
            fs::canonicalize(&bundle_drizzle).expect("canonical bundle drizzle")
        );
        assert_eq!(
            resolve_web_dir_with(Some(&mac_exe), Some(&dev_cwd)).expect("bundle web"),
            fs::canonicalize(&bundle_web).expect("canonical bundle web")
        );
        assert_eq!(
            resolve_migrations_dir_with(None, Some(&dev_cwd)).expect("repo drizzle"),
            fs::canonicalize(&repo_drizzle).expect("canonical repo drizzle")
        );
        assert_eq!(
            resolve_web_dir_with(None, Some(&dev_cwd)).expect("repo web"),
            fs::canonicalize(&repo_web).expect("canonical repo web")
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn build_server_args_and_path_match_expected_contract() {
        let root = temp_dir("args-path");
        let bundled_bin = root.join("Resources/bin");
        fs::create_dir_all(&bundled_bin).expect("mkdir bin");
        let node_bin = root.join("node-dir/node");
        let home = root.join("desk-home");
        let migrations = root.join("Resources/drizzle");
        let web = root.join("Resources/web");

        assert_eq!(
            build_rust_server_args(&home, 4317, None, None),
            vec![
                OsString::from("--home"),
                home.as_os_str().to_os_string(),
                OsString::from("--port"),
                OsString::from("4317"),
            ]
        );
        assert_eq!(
            build_rust_server_args(&home, 4317, Some(&migrations), Some(&web)),
            vec![
                OsString::from("--home"),
                home.as_os_str().to_os_string(),
                OsString::from("--port"),
                OsString::from("4317"),
                OsString::from("--migrations-dir"),
                migrations.as_os_str().to_os_string(),
                OsString::from("--web-dir"),
                web.as_os_str().to_os_string(),
            ]
        );

        let cli_args = build_server_args(Path::new("/tmp/desk-server/cli.js"), &home, 4317);
        assert_eq!(
            cli_args,
            vec![
                OsString::from("/tmp/desk-server/cli.js"),
                OsString::from("--no-open"),
                OsString::from("--home"),
                home.as_os_str().to_os_string(),
                OsString::from("--port"),
                OsString::from("4317"),
            ]
        );

        let server_args = build_server_args(Path::new("/tmp/desk-server/server.js"), &home, 0);
        assert_eq!(
            server_args,
            vec![
                OsString::from("/tmp/desk-server/server.js"),
                OsString::from("--home"),
                home.as_os_str().to_os_string(),
                OsString::from("--port"),
                OsString::from("0"),
            ]
        );

        let path = build_server_path(
            Some(OsStr::new("/usr/local/bin:/usr/bin")),
            Some(&bundled_bin),
            &node_bin,
        );
        let split: Vec<PathBuf> = std::env::split_paths(&path).collect();
        assert_eq!(split[0], bundled_bin);
        assert_eq!(split[1], root.join("node-dir"));
        assert!(split.contains(&PathBuf::from("/opt/homebrew/bin")));
        assert_eq!(
            split
                .iter()
                .filter(|p| p.as_path() == Path::new("/usr/local/bin"))
                .count(),
            1
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn ensure_local_desk_running_returns_error_when_autostart_is_false() {
        let home = temp_dir("no-autostart");
        let opts = ServerLaunchOptions {
            home: Some(home.clone()),
            port: None,
            server_entry: None,
            node_bin: None,
            autostart: false,
        };

        let err = ensure_local_desk_running(&opts)
            .await
            .expect_err("autostart=false must fail when server.json is absent");
        assert!(err.to_string().contains("no running Nara server found"));
        assert!(!home.join(LOG_FILENAME).exists());

        let _ = fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn ensure_local_desk_running_fails_fast_when_child_exits_early() {
        let root = temp_dir("early-exit");
        let home = root.join("home");
        let fake_server = root.join("af-desk-server");
        write_executable(
            &fake_server,
            "#!/bin/sh\necho 'boom: missing runtime addon' >&2\nexit 7\n",
        );

        let started = Instant::now();
        let err = spawn_and_wait_for_server(
            &home,
            ServerBackend::Rust {
                bin: &fake_server,
                migrations_dir: None,
                web_dir: None,
            },
            Duration::from_secs(10),
            Duration::from_millis(50),
        )
        .await
        .expect_err("early exit must fail fast");

        assert!(started.elapsed() < Duration::from_secs(3));
        let msg = err.to_string();
        assert!(msg.contains("exited early"), "unexpected error: {msg}");
        assert!(
            msg.contains("boom: missing runtime addon"),
            "missing log tail in error: {msg}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn real_server_downgrade_reports_the_refused_database_and_the_newer_server_recovers() {
        let root = temp_dir("real-downgrade");
        let home = root.join("home");
        let older = crate::test_server_bin::migrations_dir();
        let newer = root.join("newer-migrations");
        for entry in fs::read_dir(&older).expect("read migrations") {
            let entry = entry.expect("migration entry");
            let sql = entry.path().join("migration.sql");
            if sql.is_file() {
                let dir = newer.join(entry.file_name());
                fs::create_dir_all(&dir).expect("create migration dir");
                fs::copy(sql, dir.join("migration.sql")).expect("copy migration");
            }
        }
        let future = newer.join("29990101000000_future");
        fs::create_dir_all(&future).expect("create future migration");
        fs::write(
            future.join("migration.sql"),
            "CREATE TABLE future_only (value TEXT);",
        )
        .expect("write future migration");
        let isolated = root.join("af-desk-server");
        write_executable(
            &isolated,
            &format!(
                "#!/bin/sh\nexec /usr/bin/env -i PATH=/usr/bin:/bin HOME='{0}' XDG_STATE_HOME='{0}' \
                 AFDESK_HOME=\"$AFDESK_HOME\" AFDESK_TEST=1 AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1 \
                 AFDESK_DISABLE_ROUTINE_SCHEDULER=1 AFDESK_DISABLE_STORAGE_MAINTENANCE=1 '{1}' \"$@\"\n",
                root.display(),
                crate::test_server_bin::af_desk_server_bin().display()
            ),
        );

        for (migrations, refused) in [(&newer, false), (&older, true), (&newer, false)] {
            let started = spawn_and_wait_for_server_with_ports(
                &home,
                ServerBackend::Rust {
                    bin: &isolated,
                    migrations_dir: Some(migrations),
                    web_dir: None,
                },
                &[0],
                Duration::from_secs(60),
                Duration::from_millis(50),
            )
            .await;
            match started {
                Ok((_, managed)) => {
                    assert!(!refused, "older server opened the newer database");
                    managed.expect("managed server").shutdown();
                }
                Err(err) => {
                    assert!(refused, "newer server must start: {err}");
                    assert!(err.is::<UnknownDatabaseRefused>(), "{err}");
                    let shown = crate::banners::disconnect_banner_detail(
                        &crate::surface_state::ConnectionHealth {
                            connected: false,
                            disconnect_reason: Some(err.to_string()),
                            ..Default::default()
                        },
                    );
                    assert!(shown.contains("백업을 복원하세요"), "{shown}");
                    assert!(shown.contains("29990101000000_future"), "{shown}");
                }
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn only_the_unknown_migration_exit_code_is_reported_as_a_refused_database() {
        let root = temp_dir("unknown-database");
        for (code, refused) in [(EXIT_UNKNOWN_MIGRATIONS, true), (1, false)] {
            let fake_server = root.join(format!("af-desk-server-{code}"));
            write_executable(
                &fake_server,
                &format!("#!/bin/sh\necho 'the database also has 2999_future' >&2\nexit {code}\n"),
            );
            let err = spawn_and_wait_for_server(
                &root.join(format!("home-{code}")),
                ServerBackend::Rust {
                    bin: &fake_server,
                    migrations_dir: None,
                    web_dir: None,
                },
                Duration::from_secs(10),
                Duration::from_millis(50),
            )
            .await
            .expect_err("early exit must fail");
            assert_eq!(err.is::<UnknownDatabaseRefused>(), refused, "exit {code}");
            let connection = crate::surface_state::ConnectionHealth {
                connected: false,
                disconnect_reason: Some(err.to_string()),
                ..Default::default()
            };
            let shown = crate::banners::disconnect_banner_detail(&connection);
            assert!(
                shown.contains("the database also has 2999_future"),
                "{shown}"
            );
            assert_eq!(shown.contains("다시 설치하거나"), refused, "{shown}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn managed_desk_server_terminates_only_its_own_child_and_supports_sigkill_fallback() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let mut server =
            ManagedDeskServer::from_child_with_grace(child, Duration::from_millis(500));
        let pid = server.pid();
        assert!(pid > 1);

        server.shutdown();
        assert!(server.child.is_none());
        server.shutdown();

        let stubborn = Command::new("/bin/sh")
            .args(["-c", "trap '' TERM; exec /bin/sleep 30"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn stubborn child");
        let mut stubborn_server =
            ManagedDeskServer::from_child_with_grace(stubborn, Duration::from_millis(150));
        let start = Instant::now();
        stubborn_server.shutdown();
        assert!(start.elapsed() < Duration::from_secs(2));
        assert!(stubborn_server.child.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn open_server_log_creates_and_tightens_permissions_to_0600() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("log-perms");
        let fresh_log = root.join("fresh.log");
        let (f1, f2, offset) = open_server_log(&fresh_log).expect("create fresh log");
        assert_eq!(offset, 0);
        drop(f1);
        drop(f2);
        let fresh_mode = fs::metadata(&fresh_log).unwrap().permissions().mode() & 0o777;
        assert_eq!(fresh_mode, 0o600);

        let loose_log = root.join("loose.log");
        fs::write(&loose_log, "existing").unwrap();
        fs::set_permissions(&loose_log, fs::Permissions::from_mode(0o644)).unwrap();
        let (f1, f2, offset) = open_server_log(&loose_log).expect("reopen loose log");
        assert_eq!(offset, 8);
        drop(f1);
        drop(f2);
        let tightened_mode = fs::metadata(&loose_log).unwrap().permissions().mode() & 0o777;
        assert_eq!(tightened_mode, 0o600);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn backend_json_persists_with_0600_schema_and_respects_pid_guard() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("backend-json");
        let home = root.join("desk home");
        let rec = DesktopBackendRecord {
            pid: 22222,
            start_time: "Thu Nov 26 22:20:11 2026".to_string(),
            port: 4317,
            home: home.clone(),
            entry: root.join("cli.js"),
            recorded_at: "2026-11-26T22:20:12.000Z".to_string(),
            command_line: format!(
                "/usr/bin/node {} --no-open --home {} --port 4317",
                root.join("cli.js").display(),
                home.display()
            ),
        };
        write_desktop_backend_record(&home, &rec).expect("write backend.json");

        let path = desktop_backend_path(&home);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        let raw: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(raw["pid"], 22222);
        assert_eq!(raw["start_time"], "Thu Nov 26 22:20:11 2026");
        assert_eq!(raw["port"], 4317);
        assert_eq!(raw["home"], home.to_string_lossy().as_ref());
        assert_eq!(raw["entry"], root.join("cli.js").to_string_lossy().as_ref());
        assert_eq!(raw["recorded_at"], "2026-11-26T22:20:12.000Z");

        clear_desktop_backend_record(&home, Some(11111));
        assert_eq!(read_desktop_backend_record(&home), Some(rec.clone()));
        clear_desktop_backend_record(&home, Some(22222));
        assert!(read_desktop_backend_record(&home).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn verify_backend_identity_rejects_mismatches_and_handles_spaces() {
        let root = temp_dir("verify-id");
        let home = root.join("My Desk Home");
        fs::create_dir_all(&home).unwrap();
        let entry = root.join("cli.js");
        let cmd = format!(
            "/usr/bin/node {} --no-open --home {} --port 4317",
            entry.display(),
            home.display()
        );
        let rec = DesktopBackendRecord {
            pid: 424_242,
            start_time: "Thu Nov 26 22:20:11 2026".to_string(),
            port: 4317,
            home: home.clone(),
            entry: entry.clone(),
            recorded_at: "2026-11-26T22:20:12.000Z".to_string(),
            command_line: cmd.clone(),
        };
        let live = ProcessIdentity {
            uid: 501,
            state: "S".to_string(),
            start_time: rec.start_time.clone(),
            command_line: cmd.clone(),
        };

        assert!(verify_backend_identity(&rec, &home, Some(&live)));
        assert!(!verify_backend_identity(&rec, &home, None));
        assert!(!verify_backend_identity(
            &rec,
            &home,
            Some(&ProcessIdentity {
                start_time: "Thu Nov 26 22:20:12 2026".to_string(),
                ..live.clone()
            }),
        ));
        assert!(!verify_backend_identity(
            &rec,
            &home,
            Some(&ProcessIdentity {
                state: "Z".to_string(),
                ..live.clone()
            }),
        ));
        assert!(!verify_backend_identity(
            &rec,
            &root.join("Other Home"),
            Some(&live),
        ));
        assert!(!verify_backend_identity(
            &DesktopBackendRecord {
                pid: 1,
                ..rec.clone()
            },
            &home,
            Some(&live),
        ));
        assert!(!verify_backend_identity(
            &DesktopBackendRecord {
                pid: std::process::id(),
                ..rec.clone()
            },
            &home,
            Some(&live),
        ));
        assert!(!verify_backend_identity(
            &rec,
            &home,
            Some(&ProcessIdentity {
                command_line: format!("{cmd} 2"),
                ..live
            }),
        ));

        let _ = fs::remove_dir_all(&root);
    }

    struct FakeRecoveryDeps {
        alive: std::sync::Mutex<Vec<bool>>,
        healthy: bool,
        identities: std::sync::Mutex<Vec<Option<ProcessIdentity>>>,
        signals: std::sync::Mutex<Vec<(u32, &'static str)>>,
    }

    impl RecoveryDeps for FakeRecoveryDeps {
        fn is_alive(&self, _pid: u32) -> bool {
            let mut guard = self.alive.lock().unwrap();
            if guard.len() > 1 {
                guard.remove(0)
            } else {
                guard.first().copied().unwrap_or(false)
            }
        }

        async fn probe_healthy(&self, _port: u16) -> bool {
            self.healthy
        }

        fn inspect(&self, _pid: u32) -> Option<ProcessIdentity> {
            let mut guard = self.identities.lock().unwrap();
            if guard.len() > 1 {
                guard.remove(0)
            } else {
                guard.first().cloned().flatten()
            }
        }

        fn send_signal(&self, pid: u32, signal: &'static str) {
            self.signals.lock().unwrap().push((pid, signal));
        }

        async fn sleep(&self, _dur: Duration) {}
    }

    #[tokio::test]
    async fn recover_orphaned_backend_guards_protected_pids_stale_locks_and_toctou_reuse() {
        let root = temp_dir("recover-guards");
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let entry = root.join("cli.js");
        let cmd = format!(
            "/usr/bin/node {} --no-open --home {} --port 4317",
            entry.display(),
            home.display()
        );
        let opts = RecoveryOptions {
            term_grace: Duration::from_millis(20),
            kill_grace: Duration::from_millis(20),
            poll_interval: Duration::from_millis(5),
        };

        assert_eq!(
            recover_orphaned_backend_with(
                &home,
                opts,
                &FakeRecoveryDeps {
                    alive: std::sync::Mutex::new(vec![false]),
                    healthy: false,
                    identities: std::sync::Mutex::new(vec![None]),
                    signals: std::sync::Mutex::new(Vec::new()),
                },
            )
            .await,
            RecoveryOutcome::None
        );

        let rec = DesktopBackendRecord {
            pid: 987_654,
            start_time: "Thu Nov 26 22:20:11 2026".to_string(),
            port: 4317,
            home: home.clone(),
            entry: entry.clone(),
            recorded_at: "2026-11-26T22:20:12.000Z".to_string(),
            command_line: cmd.clone(),
        };

        write_desktop_backend_record(&home, &rec).unwrap();
        fs::write(home.join("server.json"), r#"{"pid":987654}"#).unwrap();
        fs::write(home.join("desk.server.lock"), "987654\n").unwrap();
        let stale_res = recover_orphaned_backend_with(
            &home,
            opts,
            &FakeRecoveryDeps {
                alive: std::sync::Mutex::new(vec![false]),
                healthy: false,
                identities: std::sync::Mutex::new(vec![None]),
                signals: std::sync::Mutex::new(Vec::new()),
            },
        )
        .await;
        assert_eq!(stale_res, RecoveryOutcome::CleanedStale { pid: 987_654 });
        assert!(read_desktop_backend_record(&home).is_none());
        assert!(!home.join("server.json").exists());
        assert!(!home.join("desk.server.lock").exists());

        let protected = DesktopBackendRecord {
            pid: std::process::id(),
            ..rec.clone()
        };
        write_desktop_backend_record(&home, &protected).unwrap();
        let protected_deps = FakeRecoveryDeps {
            alive: std::sync::Mutex::new(vec![true]),
            healthy: false,
            identities: std::sync::Mutex::new(vec![Some(ProcessIdentity {
                uid: 501,
                state: "S".to_string(),
                start_time: rec.start_time.clone(),
                command_line: cmd.clone(),
            })]),
            signals: std::sync::Mutex::new(Vec::new()),
        };
        assert_eq!(
            recover_orphaned_backend_with(&home, opts, &protected_deps).await,
            RecoveryOutcome::RefusedMismatch {
                pid: std::process::id()
            }
        );
        assert!(protected_deps.signals.lock().unwrap().is_empty());

        write_desktop_backend_record(&home, &rec).unwrap();
        let toctou_deps = FakeRecoveryDeps {
            alive: std::sync::Mutex::new(vec![true]),
            healthy: false,
            identities: std::sync::Mutex::new(vec![
                Some(ProcessIdentity {
                    uid: 501,
                    state: "S".to_string(),
                    start_time: rec.start_time.clone(),
                    command_line: cmd.clone(),
                }),
                Some(ProcessIdentity {
                    uid: 501,
                    state: "S".to_string(),
                    start_time: "Fri Nov 27 01:00:00 2026".to_string(),
                    command_line: "/usr/bin/unrelated".to_string(),
                }),
            ]),
            signals: std::sync::Mutex::new(Vec::new()),
        };
        assert_eq!(
            recover_orphaned_backend_with(&home, opts, &toctou_deps).await,
            RecoveryOutcome::RefusedMismatch { pid: 987_654 }
        );
        assert_eq!(
            *toctou_deps.signals.lock().unwrap(),
            vec![(987_654, "-TERM")]
        );
        assert!(read_desktop_backend_record(&home).is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn recover_orphaned_backend_escalates_hung_orphan_to_sigkill_and_cleans_locks() {
        use std::io::{BufRead, BufReader};

        let root = temp_dir("recover-live");
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let entry = root.join("cli.js");
        let runner = root.join("hung-orphan.sh");
        write_executable(
            &runner,
            "#!/bin/sh\ntrap '' TERM\necho ready\nread _unused\n",
        );

        let mut child = Command::new(&runner)
            .args([
                entry.to_string_lossy().as_ref(),
                "--no-open",
                "--home",
                home.to_string_lossy().as_ref(),
                "--port",
                "1",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn hung orphan");
        let _stdin_keepalive = child.stdin.take();
        let mut ready_line = String::new();
        BufReader::new(child.stdout.take().expect("piped stdout"))
            .read_line(&mut ready_line)
            .expect("wait for trap ready");
        assert_eq!(ready_line.trim(), "ready");
        let pid = child.id();

        let rec = record_desktop_backend(&home, pid, 1, &entry)
            .expect("record backend")
            .expect("process inspectable");
        assert_eq!(rec.pid, pid);
        fs::write(home.join("server.json"), format!(r#"{{"pid":{pid}}}"#)).unwrap();
        fs::write(home.join("desk.server.lock"), format!("{pid}\n")).unwrap();

        let outcome = recover_orphaned_backend(
            &home,
            RecoveryOptions {
                term_grace: Duration::from_millis(200),
                kill_grace: Duration::from_secs(2),
                poll_interval: Duration::from_millis(25),
            },
        )
        .await;
        let _ = child.wait();

        assert_eq!(
            outcome,
            RecoveryOutcome::Recovered {
                pid,
                signal: "SIGKILL"
            }
        );
        assert!(read_desktop_backend_record(&home).is_none());
        assert!(!home.join("server.json").exists());
        assert!(!home.join("desk.server.lock").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn spawn_and_wait_for_server_falls_back_on_port_in_use_and_records_backend() {
        use std::os::unix::fs::PermissionsExt;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let root = temp_dir("port-fallback");
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let token = "b".repeat(48);
        fs::write(home.join("install-token"), format!("{token}\n")).unwrap();

        let health_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let fallback_port = health_listener.local_addr().unwrap().port();
        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = health_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = socket.read(&mut buf).await;
                    let body = r#"{"ok":true,"name":"agentflow","version":"0.7.8","uptimeSec":1}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                });
            }
        });

        let fake_server = root.join("af-desk-server");
        let migrations_dir = root.join("drizzle");
        let web_dir = root.join("web");
        fs::create_dir_all(&migrations_dir).unwrap();
        fs::create_dir_all(&web_dir).unwrap();
        let script = format!(
            r#"#!/bin/sh
port=""
prev=""
for arg in "$@"; do
  if [ "$prev" = "--port" ]; then
    port="$arg"
    break
  fi
  prev="$arg"
done
if [ "$port" = "4317" ]; then
  echo "failed to bind listener: Address already in use (os error 48)" >&2
  exit 1
fi
cat > "{home}/server.json" <<EOF
{{"pid":$$,"port":{fallback_port},"version":"0.7.10","startedAt":"{started_at}"}}
EOF
trap 'exit 0' TERM INT
while true; do sleep 1; done
"#,
            home = home.display(),
            fallback_port = fallback_port,
            started_at = current_utc_iso8601(),
        );
        write_executable(&fake_server, &script);

        let (discovered, managed_opt) = spawn_and_wait_for_server_with_ports(
            &home,
            ServerBackend::Rust {
                bin: &fake_server,
                migrations_dir: Some(&migrations_dir),
                web_dir: Some(&web_dir),
            },
            &[4317, 0],
            Duration::from_secs(5),
            Duration::from_millis(25),
        )
        .await
        .expect("fallback port 0 should succeed after 4317 EADDRINUSE");

        let mut managed = managed_opt.expect("managed server handle expected");
        assert_eq!(discovered.config.base_url().port(), Some(fallback_port));

        let record = read_desktop_backend_record(&home).expect("backend.json recorded");
        assert_eq!(record.pid, managed.pid());
        assert_eq!(record.port, fallback_port);
        assert_eq!(record.home, absolutize_or_canonical(&home));
        assert_eq!(record.entry, absolutize_or_canonical(&fake_server));
        assert!(!record.start_time.is_empty());
        assert!(!record.recorded_at.is_empty());
        let mode = fs::metadata(desktop_backend_path(&home))
            .unwrap()
            .permissions()
            .mode()
            & 0o777;
        assert_eq!(mode, 0o600);

        managed.shutdown();
        assert!(read_desktop_backend_record(&home).is_none());

        server_task.abort();
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn termination_signal_handler_invokes_cleanup_callback_on_signal() {
        let called = Arc::new(AtomicBool::new(false));
        let called_clone = called.clone();
        let (done_tx, done_rx) = std::sync::mpsc::channel();

        let _guard =
            install_signal_cleanup_for(&[signal_hook::consts::signal::SIGUSR1], false, move || {
                called_clone.store(true, Ordering::SeqCst);
                let _ = done_tx.send(());
            })
            .expect("install signal handler");

        signal_hook::low_level::raise(signal_hook::consts::signal::SIGUSR1).expect("raise SIGUSR1");
        done_rx
            .recv_timeout(Duration::from_secs(2))
            .expect("signal callback should fire promptly");
        assert!(called.load(Ordering::SeqCst));
    }

    #[test]
    fn sha256_hex_matches_standard_vectors() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[cfg(unix)]
    #[test]
    fn sync_bundled_af_installs_real_binary_and_updates_stale_tools_lock() {
        use std::os::unix::fs::PermissionsExt;

        let root = temp_dir("sync-bundled-af");
        let bundled_dir = root.join("Resources/bin");
        let state_root = root.join("state");
        fs::create_dir_all(&bundled_dir).unwrap();
        fs::create_dir_all(&state_root).unwrap();

        let calls_log = state_root.join("resolve-calls.log");
        let expected_sha_file = state_root.join("expected.sha256");
        let bundled_af = bundled_dir.join("af");
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{state_root}","source":"env"}}\n'
  exit 0
fi
if [ "$1" = "--version" ]; then
  printf 'af 2.0.0-alpha.5\n'
  exit 0
fi
if [ "$1" = "tools" ] && [ "$2" = "resolve" ] && [ "$3" = "--af" ]; then
  target="$4"
  echo "$target" >> "{calls_log}"
  sha="$(cat "{expected_sha_file}")"
  cat > "{state_root}/tools.lock.json" <<EOF
{{"schema":1,"af":{{"path":"$target","sha256":"$sha","version":"2.0.0-alpha.5"}}}}
EOF
  exit 2
fi
exit 1
"#,
            state_root = state_root.display(),
            calls_log = calls_log.display(),
            expected_sha_file = expected_sha_file.display(),
        );
        write_executable(&bundled_af, &script);
        let bundled_bytes = fs::read(&bundled_af).unwrap();
        let bundled_sha = sha256_hex(&bundled_bytes);
        fs::write(&expected_sha_file, &bundled_sha).unwrap();

        let old_af = state_root.join("install/2.0.0-alpha.2-06ffaa40/af");
        write_executable(&old_af, "#!/bin/sh\nexit 0\n");
        fs::write(
            state_root.join("tools.lock.json"),
            serde_json::json!({
                "schema": 1,
                "af": {
                    "path": old_af.display().to_string(),
                    "sha256": "0".repeat(64),
                    "version": "2.0.0-alpha.2"
                }
            })
            .to_string(),
        )
        .unwrap();

        let synced_first = sync_bundled_af_with(&bundled_dir, Some(state_root.as_os_str()), None)
            .expect("sync should upgrade stale tools.lock.json");
        assert_eq!(synced_first.as_deref(), Some(state_root.as_path()));

        let expected_target = state_root
            .join("install")
            .join(format!("2.0.0-alpha.5-{}", &bundled_sha[..8]))
            .join("af");
        let target_meta = fs::symlink_metadata(&expected_target).expect("target af installed");
        assert!(target_meta.is_file());
        assert!(!target_meta.file_type().is_symlink());
        assert_eq!(target_meta.permissions().mode() & 0o777, 0o755);
        assert_eq!(fs::read(&expected_target).unwrap(), bundled_bytes);

        let lock_json: serde_json::Value =
            serde_json::from_str(&fs::read_to_string(state_root.join("tools.lock.json")).unwrap())
                .unwrap();
        assert_eq!(
            lock_json["af"]["path"].as_str(),
            Some(expected_target.to_string_lossy().as_ref())
        );
        assert_eq!(
            lock_json["af"]["sha256"].as_str(),
            Some(bundled_sha.as_str())
        );

        let logged_calls = fs::read_to_string(&calls_log).unwrap();
        assert_eq!(logged_calls.lines().count(), 1);

        sync_bundled_af_with(&bundled_dir, None, None)
            .expect("second sync should be a no-op via state-root command");
        let logged_calls_after = fs::read_to_string(&calls_log).unwrap();
        assert_eq!(logged_calls_after.lines().count(), 1);

        fs::remove_file(&expected_target).unwrap();
        std::os::unix::fs::symlink(&bundled_af, &expected_target).unwrap();
        assert!(
            fs::symlink_metadata(&expected_target)
                .unwrap()
                .file_type()
                .is_symlink()
        );
        sync_bundled_af_with(&bundled_dir, Some(state_root.as_os_str()), None)
            .expect("sync should replace symlink target with real file");
        let replaced_meta = fs::symlink_metadata(&expected_target).unwrap();
        assert!(replaced_meta.is_file());
        assert!(!replaced_meta.file_type().is_symlink());

        let broken_dir = root.join("broken/bin");
        write_executable(&broken_dir.join("af"), "#!/bin/sh\nexit 1\n");
        let broken_res = sync_bundled_af_if_present(Some(&broken_dir), OsStr::new("/usr/bin:/bin"));
        assert_eq!(broken_res, None);
        assert!(
            latest_bundled_af_sync_report()
                .and_then(|r| r.tools_resolve_error)
                .is_some_and(|err| err.contains("state-root failed"))
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sync_bundled_af_report_captures_tools_resolve_failure_reason() {
        let root = temp_dir("sync-bundled-af-resolve-fail");
        let bundled_dir = root.join("Resources/bin");
        let state_root = root.join("state");
        fs::create_dir_all(&bundled_dir).unwrap();
        fs::create_dir_all(&state_root).unwrap();

        let bundled_af = bundled_dir.join("af");
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{state_root}","source":"env"}}\n'
  exit 0
fi
if [ "$1" = "--version" ]; then
  printf 'af 2.0.0-alpha.5\n'
  exit 0
fi
if [ "$1" = "tools" ] && [ "$2" = "resolve" ]; then
  printf 'missing git binary\n' >&2
  exit 78
fi
exit 1
"#,
            state_root = state_root.display(),
        );
        write_executable(&bundled_af, &script);

        let report = sync_bundled_af_with_report(&bundled_dir, Some(state_root.as_os_str()), None)
            .expect("report should be returned");
        assert_eq!(report.state_root.as_deref(), Some(state_root.as_path()));
        let err = report
            .tools_resolve_error
            .expect("error should be captured");
        assert!(err.contains("78"), "{err}");
        assert!(err.contains("missing git binary"), "{err}");

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn inspect_bundled_af_report_flags_missing_corrupt_and_stale_tools_lock() {
        let root = temp_dir("inspect-bundled-af-lock");
        let bundled_dir = root.join("Resources/bin");
        let state_root = root.join("state");
        fs::create_dir_all(&bundled_dir).unwrap();
        fs::create_dir_all(state_root.join("install/current")).unwrap();

        let bundled_af = bundled_dir.join("af");
        let script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then\n  printf '{}\\n'\n  exit 0\nfi\nif [ \"$1\" = \"--version\" ]; then\n  printf 'af 2.0.0-alpha.5\\n'\n  exit 0\nfi\nexit 1\n",
            state_root.display(),
        );
        write_executable(&bundled_af, &script);
        let bundled_bytes = fs::read(&bundled_af).unwrap();
        let bundled_sha = sha256_hex(&bundled_bytes);

        let missing = inspect_bundled_af_report(
            &bundled_dir,
            Some(state_root.as_os_str()),
            Duration::from_secs(2),
        )
        .expect("report");
        assert_eq!(missing.state_root.as_deref(), Some(state_root.as_path()));
        assert!(missing.current_bin_dir.is_some());
        assert!(
            missing
                .tools_resolve_error
                .as_deref()
                .is_some_and(|err| err.contains("missing")),
            "{missing:?}"
        );

        fs::write(state_root.join("tools.lock.json"), "{not-json").unwrap();
        let corrupt = inspect_bundled_af_report(
            &bundled_dir,
            Some(state_root.as_os_str()),
            Duration::from_secs(2),
        )
        .expect("report");
        assert!(
            corrupt
                .tools_resolve_error
                .as_deref()
                .is_some_and(|err| err.contains("invalid JSON")),
            "{corrupt:?}"
        );

        let old_af = state_root.join("install/2.0.0-alpha.1-00000000/af");
        write_executable(&old_af, "#!/bin/sh\nexit 0\n");
        fs::write(
            state_root.join("tools.lock.json"),
            serde_json::json!({
                "schema": 1,
                "af": {
                    "path": old_af.display().to_string(),
                    "sha256": "0".repeat(64),
                }
            })
            .to_string(),
        )
        .unwrap();
        let stale = inspect_bundled_af_report(
            &bundled_dir,
            Some(state_root.as_os_str()),
            Duration::from_secs(2),
        )
        .expect("report");
        assert!(
            stale
                .tools_resolve_error
                .as_deref()
                .is_some_and(|err| err.contains("outdated")),
            "{stale:?}"
        );

        let target_af = state_root
            .join("install")
            .join(format!("2.0.0-alpha.5-{}", &bundled_sha[..8]))
            .join("af");
        write_executable(&target_af, &script);
        fs::write(
            state_root.join("tools.lock.json"),
            serde_json::json!({
                "schema": 1,
                "af": {
                    "path": target_af.display().to_string(),
                    "sha256": bundled_sha,
                }
            })
            .to_string(),
        )
        .unwrap();
        let ok = inspect_bundled_af_report(
            &bundled_dir,
            Some(state_root.as_os_str()),
            Duration::from_secs(2),
        )
        .expect("report");
        assert_eq!(ok.tools_resolve_error, None);

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn resolve_state_root_times_out_for_hanging_af() {
        let root = temp_dir("state-root-timeout");
        let bundled_af = root.join("af");
        write_executable(&bundled_af, "#!/bin/sh\nsleep 5\n");

        let started = Instant::now();
        let err =
            resolve_state_root_for_af_with_timeout(&bundled_af, None, Duration::from_millis(150))
                .unwrap_err();
        assert!(err.to_string().contains("timed out"), "{err:#}");
        assert!(started.elapsed() < Duration::from_secs(3));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn run_command_output_times_out_when_descendant_keeps_stdout_open() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 2 & exit 0"]);

        let started = Instant::now();
        let err =
            run_command_output_with_timeout(&mut cmd, Duration::from_millis(150), "pipe-hold")
                .unwrap_err();
        assert!(err.to_string().contains("stdout read timed out"), "{err:#}");
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn ensure_local_desk_running_no_autostart_records_bundled_af_report() {
        use std::sync::atomic::AtomicUsize;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        struct FakeServerGuard {
            child: Option<Child>,
            server_task: tokio::task::JoinHandle<()>,
            root: PathBuf,
        }

        impl Drop for FakeServerGuard {
            fn drop(&mut self) {
                if let Some(mut child) = self.child.take() {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                self.server_task.abort();
                let _ = fs::remove_dir_all(&self.root);
            }
        }

        let root = temp_dir("no-autostart-report");
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        let token = "c".repeat(48);
        fs::write(home.join("install-token"), format!("{token}\n")).unwrap();

        let health_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = health_listener.local_addr().unwrap().port();
        let server_task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = health_listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = socket.read(&mut buf).await;
                    let body = r#"{"ok":true,"name":"agentflow","version":"0.7.8","uptimeSec":1}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = socket.write_all(resp.as_bytes()).await;
                    let _ = socket.shutdown().await;
                });
            }
        });

        let fake_server = root.join("af-desk-server");
        let script = format!(
            "#!/bin/sh\ncat > \"{home}/server.json.tmp\" <<EOF\n{{\"pid\":$$,\"port\":{port},\"version\":\"0.7.10\",\"startedAt\":\"{started_at}\"}}\nEOF\nmv \"{home}/server.json.tmp\" \"{home}/server.json\"\ntrap 'exit 0' TERM INT\nwhile true; do sleep 1; done\n",
            home = home.display(),
            port = port,
            started_at = current_utc_iso8601(),
        );
        write_executable(&fake_server, &script);
        let child = Command::new(&fake_server)
            .args(["--home"])
            .arg(&home)
            .args(["--port", &port.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let _guard = FakeServerGuard {
            child: Some(child),
            server_task,
            root: root.clone(),
        };
        let deadline = Instant::now() + Duration::from_secs(3);
        while !home.join("server.json").is_file() && Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(home.join("server.json").is_file());

        let hook_calls = Arc::new(AtomicUsize::new(0));
        let hook_calls_ref = hook_calls.clone();
        let opts = ServerLaunchOptions {
            home: Some(home.clone()),
            port: None,
            server_entry: None,
            node_bin: None,
            autostart: false,
        };
        let (_discovered, managed) = ensure_local_desk_running_with_report_hook(&opts, || {
            let hook_calls_ref = hook_calls_ref.clone();
            async move {
                hook_calls_ref.fetch_add(1, Ordering::Relaxed);
            }
        })
        .await
        .expect("no-autostart discovery should succeed");
        assert!(managed.is_none());
        assert_eq!(hook_calls.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn ensure_local_desk_running_no_autostart_failure_records_bundled_af_report() {
        use std::sync::atomic::AtomicUsize;

        let root = temp_dir("no-autostart-fail-report");
        let hook_calls = Arc::new(AtomicUsize::new(0));
        let hook_calls_ref = hook_calls.clone();
        let opts = ServerLaunchOptions {
            home: Some(root.clone()),
            port: None,
            server_entry: None,
            node_bin: None,
            autostart: false,
        };
        let err = ensure_local_desk_running_with_report_hook(&opts, || {
            let hook_calls_ref = hook_calls_ref.clone();
            async move {
                hook_calls_ref.fetch_add(1, Ordering::Relaxed);
            }
        })
        .await
        .expect_err("missing server.json must fail");
        assert!(
            err.to_string().contains("no running Nara server"),
            "{err:#}"
        );
        assert_eq!(hook_calls.load(Ordering::Relaxed), 1);
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn sync_bundled_af_updates_current_and_afx_symlinks() {
        let root = temp_dir("sync-bundled-af-symlinks");
        let bundled_dir = root.join("Resources/bin");
        let state_root = root.join("state");
        fs::create_dir_all(&bundled_dir).unwrap();
        fs::create_dir_all(&state_root).unwrap();

        let calls_log = state_root.join("resolve-calls.log");
        let expected_sha_file = state_root.join("expected.sha256");
        let bundled_af = bundled_dir.join("af");
        let script = format!(
            r#"#!/bin/sh
if [ "$1" = "state-root" ]; then
  printf '{{"resolved":"{state_root}","source":"env"}}\n'
  exit 0
fi
if [ "$1" = "--version" ]; then
  printf 'af 2.0.0-alpha.6\n'
  exit 0
fi
if [ "$1" = "tools" ] && [ "$2" = "resolve" ] && [ "$3" = "--af" ]; then
  target="$4"
  echo "$target" >> "{calls_log}"
  sha="$(cat "{expected_sha_file}")"
  cat > "{state_root}/tools.lock.json" <<EOF
{{"schema":1,"af":{{"path":"$target","sha256":"$sha","version":"2.0.0-alpha.6"}}}}
EOF
  exit 0
fi
exit 1
"#,
            state_root = state_root.display(),
            calls_log = calls_log.display(),
            expected_sha_file = expected_sha_file.display(),
        );
        write_executable(&bundled_af, &script);
        let bundled_bytes = fs::read(&bundled_af).unwrap();
        let bundled_sha = sha256_hex(&bundled_bytes);
        fs::write(&expected_sha_file, &bundled_sha).unwrap();

        let old_dir_name = "2.0.0-alpha.2-06ffaa40";
        let old_af = state_root.join("install").join(old_dir_name).join("af");
        write_executable(&old_af, "#!/bin/sh\nexit 0\n");
        let current_link = state_root.join("install").join("current");
        std::os::unix::fs::symlink(old_dir_name, &current_link).unwrap();

        sync_bundled_af_with(&bundled_dir, Some(state_root.as_os_str()), None)
            .expect("sync should update install/current and afx symlinks");

        let expected_dir_name = format!("2.0.0-alpha.6-{}", &bundled_sha[..8]);
        let expected_version_dir = state_root.join("install").join(&expected_dir_name);
        let expected_afx = expected_version_dir.join("afx");

        assert_eq!(
            fs::read_link(&current_link).unwrap(),
            PathBuf::from(&expected_dir_name)
        );
        assert_eq!(fs::read_link(&expected_afx).unwrap(), PathBuf::from("af"));
        assert_eq!(
            fs::canonicalize(current_link.join("afx")).unwrap(),
            fs::canonicalize(expected_version_dir.join("af")).unwrap()
        );

        fs::remove_file(&current_link).unwrap();
        std::os::unix::fs::symlink(old_dir_name, &current_link).unwrap();
        fs::remove_file(&expected_afx).unwrap();

        sync_bundled_af_with(&bundled_dir, Some(state_root.as_os_str()), None)
            .expect("sync should repair symlinks even when tools.lock.json is current");

        assert_eq!(
            fs::read_link(&current_link).unwrap(),
            PathBuf::from(&expected_dir_name)
        );
        assert_eq!(fs::read_link(&expected_afx).unwrap(), PathBuf::from("af"));
        assert_eq!(fs::read_to_string(&calls_log).unwrap().lines().count(), 1);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn port_candidates_for_honors_explicit_port_without_primary_fallback() {
        let explicit = ServerLaunchOptions {
            port: Some(4517),
            ..Default::default()
        };
        let explicit_candidates = port_candidates_for(&explicit);
        assert_eq!(explicit_candidates, vec![4517]);
        assert!(!explicit_candidates.contains(&DEFAULT_SERVER_PORT));

        let ephemeral = ServerLaunchOptions {
            port: Some(0),
            ..Default::default()
        };
        assert_eq!(port_candidates_for(&ephemeral), vec![0]);

        assert_eq!(
            port_candidates_for(&ServerLaunchOptions::default()),
            vec![DEFAULT_SERVER_PORT, 0]
        );
    }

    #[tokio::test]
    async fn ensure_local_desk_running_passes_explicit_port_without_falling_back_to_default() {
        let root = temp_dir("explicit-port");
        let home = root.join("home");
        let fake_server = root.join("af-desk-server");
        write_executable(
            &fake_server,
            "#!/bin/sh\necho \"received_args: $*\" >&2\nexit 7\n",
        );

        let opts = ServerLaunchOptions {
            home: Some(home),
            port: Some(4517),
            server_entry: Some(fake_server),
            node_bin: None,
            autostart: true,
        };
        let err = ensure_local_desk_running(&opts)
            .await
            .expect_err("fake server exits early");
        let msg = err.to_string();
        assert!(msg.contains("--port 4517"), "missing explicit port: {msg}");
        assert!(
            !msg.contains(&format!("--port {DEFAULT_SERVER_PORT}")),
            "must not fall back to primary port: {msg}"
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn bundled_computer_use_helper_bin_resolves_app_bundle_helpers_path() {
        let root = temp_dir("bundled-computer-helper");
        let app_contents = root.join("AgentFlow.app").join("Contents");
        let gui_exe = app_contents.join("MacOS").join("desk-gpui");
        let server_exe = app_contents
            .join("Resources")
            .join("bin")
            .join(RUST_SERVER_EXE_NAME);
        let helper_bin = app_contents
            .join("Helpers")
            .join("AgentFlowComputerUse.app")
            .join("Contents")
            .join("MacOS")
            .join("AgentFlowComputerUse");
        fs::create_dir_all(gui_exe.parent().unwrap()).unwrap();
        fs::create_dir_all(server_exe.parent().unwrap()).unwrap();
        fs::create_dir_all(helper_bin.parent().unwrap()).unwrap();
        fs::write(&gui_exe, b"gui").unwrap();
        fs::write(&server_exe, b"server").unwrap();
        fs::write(&helper_bin, b"helper").unwrap();

        let expected = fs::canonicalize(&helper_bin).unwrap_or(helper_bin.clone());
        assert_eq!(
            bundled_computer_use_helper_bin(Some(&gui_exe), &server_exe),
            Some(expected.clone())
        );
        assert_eq!(
            bundled_computer_use_helper_bin(None, &server_exe),
            Some(expected)
        );

        let _ = fs::remove_dir_all(&root);
    }
}
