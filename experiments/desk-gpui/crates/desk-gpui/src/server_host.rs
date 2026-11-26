use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, bail};
use desk_protocol::{DiscoveredDesk, discover_local_desk, resolve_desk_home};

const STARTUP_POLL_INTERVAL: Duration = Duration::from_millis(250);
const STARTUP_TIMEOUT: Duration = Duration::from_secs(20);
const SHUTDOWN_GRACE_PERIOD: Duration = Duration::from_secs(5);
const SHUTDOWN_POLL_INTERVAL: Duration = Duration::from_millis(25);
const SIGKILL_REAP_TIMEOUT: Duration = Duration::from_millis(500);
const LOG_FILENAME: &str = "gpui-server.log";
const LOG_ROTATE_LIMIT_BYTES: u64 = 5 * 1024 * 1024;
const LOG_TAIL_MAX_LINES: usize = 40;
const LOG_TAIL_MAX_BYTES: usize = 4096;
const DEFAULT_SERVER_PORT: &str = "4317";

#[cfg(windows)]
const NODE_EXE_NAME: &str = "node.exe";
#[cfg(not(windows))]
const NODE_EXE_NAME: &str = "node";

/// Options controlling local AgentFlow Desk server discovery and automatic startup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServerLaunchOptions {
    pub home: Option<PathBuf>,
    pub server_entry: Option<PathBuf>,
    pub node_bin: Option<PathBuf>,
    pub autostart: bool,
}

impl Default for ServerLaunchOptions {
    fn default() -> Self {
        Self {
            home: None,
            server_entry: None,
            node_bin: None,
            autostart: true,
        }
    }
}

/// Owned handle to a local Desk server child process spawned by GPUI.
///
/// Dropping or calling [`ManagedDeskServer::shutdown`] terminates only this spawned child
/// (`SIGTERM` followed by a brief grace wait and `SIGKILL` fallback).
pub struct ManagedDeskServer {
    child: Option<Child>,
    pid: u32,
    grace_period: Duration,
    owns_process_group: bool,
}

impl fmt::Debug for ManagedDeskServer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManagedDeskServer")
            .field("pid", &self.pid)
            .field("active", &self.child.is_some())
            .finish()
    }
}

impl ManagedDeskServer {
    #[cfg(not(unix))]
    fn from_child(child: Child) -> Self {
        Self::from_child_with_options(child, SHUTDOWN_GRACE_PERIOD, false)
    }

    #[cfg(unix)]
    fn from_group_child(child: Child) -> Self {
        Self::from_child_with_options(child, SHUTDOWN_GRACE_PERIOD, true)
    }

    #[cfg(test)]
    fn from_child_with_grace(child: Child, grace_period: Duration) -> Self {
        Self::from_child_with_options(child, grace_period, false)
    }

    fn from_child_with_options(
        child: Child,
        grace_period: Duration,
        owns_process_group: bool,
    ) -> Self {
        let pid = child.id();
        Self {
            child: Some(child),
            pid,
            grace_period,
            owns_process_group,
        }
    }

    /// Returns the OS process identifier of the managed Desk server child process.
    pub fn pid(&self) -> u32 {
        self.pid
    }

    /// Gracefully terminates the managed child process (`SIGTERM` -> wait -> `SIGKILL`) and reaps it.
    pub fn shutdown(&mut self) {
        let Some(mut child) = self.child.take() else {
            return;
        };
        if matches!(child.try_wait(), Ok(Some(_))) {
            return;
        }
        if self.pid <= 1 {
            return;
        }

        #[cfg(unix)]
        {
            send_signal_to_child(self.pid, "-TERM", self.owns_process_group);
            if wait_for_exit(&mut child, self.grace_period) {
                return;
            }
            if self.owns_process_group {
                send_signal_to_child(self.pid, "-KILL", true);
            }
        }

        let _ = child.kill();
        let _ = wait_for_exit(&mut child, SIGKILL_REAP_TIMEOUT);
    }

    fn try_wait_exit(&mut self) -> Result<Option<ExitStatus>> {
        let Some(child) = self.child.as_mut() else {
            return Ok(None);
        };
        let status = child
            .try_wait()
            .context("failed to inspect local Desk server child status")?;
        if status.is_some() {
            self.child = None;
        }
        Ok(status)
    }
}

impl Drop for ManagedDeskServer {
    fn drop(&mut self) {
        self.shutdown();
    }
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

/// Ensures a local AgentFlow Desk server is reachable, reusing an existing server when available
/// or starting a managed standalone Node server when `opts.autostart` is enabled.
pub async fn ensure_local_desk_running(
    opts: &ServerLaunchOptions,
) -> Result<(DiscoveredDesk, Option<ManagedDeskServer>)> {
    match discover_local_desk(opts.home.as_deref()).await {
        Ok(discovered) => return Ok((discovered, None)),
        Err(err) if !opts.autostart => return Err(anyhow::Error::new(err)),
        Err(_) => {}
    }

    let home_dir = resolve_desk_home(opts.home.as_deref())
        .context("failed to resolve AgentFlow Desk home directory")?;
    let node_bin = resolve_node_binary(opts.node_bin.as_deref())?;
    let server_entry = resolve_server_entry(opts.server_entry.as_deref())?;

    spawn_and_wait_for_server(
        &home_dir,
        &node_bin,
        &server_entry,
        STARTUP_TIMEOUT,
        STARTUP_POLL_INTERVAL,
    )
    .await
}

async fn spawn_and_wait_for_server(
    home_dir: &Path,
    node_bin: &Path,
    server_entry: &Path,
    timeout: Duration,
    poll_interval: Duration,
) -> Result<(DiscoveredDesk, Option<ManagedDeskServer>)> {
    fs::create_dir_all(home_dir).with_context(|| {
        format!(
            "failed to create Desk home directory {}",
            home_dir.display()
        )
    })?;

    let log_path = home_dir.join(LOG_FILENAME);
    rotate_log_if_oversized(&log_path);
    let (stdout_file, stderr_file, log_start_offset) = open_server_log(&log_path)?;

    let bundled_bin_dir = bundled_af_bin_dir(std::env::current_exe().ok().as_deref());
    let enriched_path = build_server_path(
        std::env::var_os("PATH").as_deref(),
        bundled_bin_dir.as_deref(),
        node_bin,
    );
    let args = build_server_args(server_entry, home_dir);

    let mut command = Command::new(node_bin);
    command
        .args(&args)
        .env("AFDESK_HOME", home_dir)
        .env("PATH", &enriched_path)
        .stdin(Stdio::null())
        .stdout(Stdio::from(stdout_file))
        .stderr(Stdio::from(stderr_file));

    if std::env::var_os("CODEDEN_DEPS_INSTALLER").is_none() {
        command.env("CODEDEN_DEPS_INSTALLER", "registry");
    }
    if std::env::var_os("CODEDEN_NO_SWITCH").is_none() {
        command.env("CODEDEN_NO_SWITCH", "1");
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }

    let child = command.spawn().with_context(|| {
        format!(
            "failed to spawn local Desk server ({} {})",
            node_bin.display(),
            server_entry.display()
        )
    })?;

    #[cfg(unix)]
    let mut managed = ManagedDeskServer::from_group_child(child);
    #[cfg(not(unix))]
    let mut managed = ManagedDeskServer::from_child(child);
    let deadline = Instant::now() + timeout;

    loop {
        if let Some(status) = managed.try_wait_exit()? {
            if status.success()
                && let Ok(discovered) = discover_local_desk(Some(home_dir)).await
            {
                return Ok((discovered, None));
            }
            let tail = read_log_tail(&log_path, log_start_offset, LOG_TAIL_MAX_LINES, LOG_TAIL_MAX_BYTES);
            bail!(
                "local Desk server exited early ({status}) before becoming ready (log: {}){}",
                log_path.display(),
                format_log_tail_suffix(&tail)
            );
        }

        if let Ok(discovered) = discover_local_desk(Some(home_dir)).await {
            if managed.try_wait_exit()?.is_some() {
                return Ok((discovered, None));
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

    managed.shutdown();
    let tail = read_log_tail(&log_path, log_start_offset, LOG_TAIL_MAX_LINES, LOG_TAIL_MAX_BYTES);
    bail!(
        "timed out after {}s waiting for local Desk server in {} (log: {}){}",
        timeout.as_secs(),
        home_dir.display(),
        log_path.display(),
        format_log_tail_suffix(&tail)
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
        if let Some(nvm_node) = find_latest_versioned_node(&home.join(".nvm/versions/node"), &["bin", NODE_EXE_NAME]) {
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
            if let Some(fnm_node) =
                find_latest_versioned_node(&fnm_versions_root, &["installation", "bin", NODE_EXE_NAME])
            {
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
        "could not locate Desk server entry (checked ../Resources/desk-server/cli.js and app/apps/cli/dist/cli.js); build with `pnpm --dir app build`, pass --server-entry <PATH>, or set AFDESK_SERVER_ENTRY"
    )
}

fn build_server_args(server_entry: &Path, home_dir: &Path) -> Vec<OsString> {
    let mut args = vec![server_entry.as_os_str().to_os_string()];
    if server_entry.file_name() == Some(OsStr::new("server.js")) {
        args.push(OsString::from("--home"));
        args.push(home_dir.as_os_str().to_os_string());
        args.push(OsString::from("--port"));
        args.push(OsString::from(DEFAULT_SERVER_PORT));
    } else {
        args.push(OsString::from("--no-open"));
        args.push(OsString::from("--home"));
        args.push(home_dir.as_os_str().to_os_string());
    }
    args
}

fn build_server_path(
    current_path: Option<&OsStr>,
    bundled_bin_dir: Option<&Path>,
    node_bin: &Path,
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

    if let Some(node_dir) = node_bin.parent() {
        push_unique(node_dir.to_path_buf());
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
                .with_context(|| {
                    format!("failed to restrict permissions on {}", path.display())
                })?;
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
        let nvm_v9 = home.join(".nvm/versions/node/v9.9.9/bin").join(NODE_EXE_NAME);
        let nvm_v20 = home.join(".nvm/versions/node/v20.11.0/bin").join(NODE_EXE_NAME);
        let nvm_v24 = home.join(".nvm/versions/node/v24.14.1/bin").join(NODE_EXE_NAME);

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

        let r_nvm = resolve_node_binary_with(None, None, None, Some(&home), &[])
            .expect("latest nvm wins");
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

        let app_exe = root.join("AgentFlow Desk GPUI.app/Contents/MacOS/desk-gpui");
        let bundle_entry = root.join("AgentFlow Desk GPUI.app/Contents/Resources/desk-server/cli.js");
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
            resolve_server_entry_with(Some(&explicit), Some(&env_entry), Some(&app_exe), Some(&dev_cwd))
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
            root.join("AgentFlow Desk GPUI.app/Contents/Resources/desk-server/dist/cli.js");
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
    fn build_server_args_and_path_match_expected_contract() {
        let root = temp_dir("args-path");
        let bundled_bin = root.join("Resources/bin");
        fs::create_dir_all(&bundled_bin).expect("mkdir bin");
        let node_bin = root.join("node-dir/node");
        let home = root.join("desk-home");

        let cli_args = build_server_args(Path::new("/tmp/desk-server/cli.js"), &home);
        assert_eq!(
            cli_args,
            vec![
                OsString::from("/tmp/desk-server/cli.js"),
                OsString::from("--no-open"),
                OsString::from("--home"),
                home.as_os_str().to_os_string(),
            ]
        );

        let server_args = build_server_args(Path::new("/tmp/desk-server/server.js"), &home);
        assert_eq!(
            server_args,
            vec![
                OsString::from("/tmp/desk-server/server.js"),
                OsString::from("--home"),
                home.as_os_str().to_os_string(),
                OsString::from("--port"),
                OsString::from("4317"),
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
            server_entry: None,
            node_bin: None,
            autostart: false,
        };

        let err = ensure_local_desk_running(&opts)
            .await
            .expect_err("autostart=false must fail when server.json is absent");
        assert!(err.to_string().contains("no running Desk server found"));
        assert!(!home.join(LOG_FILENAME).exists());

        let _ = fs::remove_dir_all(&home);
    }

    #[tokio::test]
    async fn ensure_local_desk_running_fails_fast_when_child_exits_early() {
        let root = temp_dir("early-exit");
        let home = root.join("home");
        let fake_node = root.join("fake-node.sh");
        let fake_entry = root.join("fake-cli.js");
        write_executable(
            &fake_node,
            "#!/bin/sh\necho 'boom: missing runtime addon' >&2\nexit 7\n",
        );
        fs::write(&fake_entry, "// stub\n").expect("write stub");

        let started = Instant::now();
        let err = spawn_and_wait_for_server(
            &home,
            &fake_node,
            &fake_entry,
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
    #[test]
    fn managed_desk_server_terminates_only_its_own_child_and_supports_sigkill_fallback() {
        let child = Command::new("/bin/sleep")
            .arg("30")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn sleep");
        let mut server = ManagedDeskServer::from_child_with_grace(child, Duration::from_millis(500));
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
}
