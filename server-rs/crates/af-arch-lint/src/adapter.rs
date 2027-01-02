use std::fs;
use std::io::Read;
use std::num::NonZeroUsize;
#[cfg(unix)]
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, PoisonError, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::glob::normalize_posix_path;
use crate::schema::{
    CHECK_PROTOCOL_VERSION, CHECKS_DIR_PREFIX, GRAPH_PROTOCOL_VERSION, MAX_ADAPTER_TIMEOUT_SEC,
};

const MAX_ADAPTER_STDOUT_BYTES: usize = 8 * 1024 * 1024;
const MAX_ADAPTER_STDERR_BYTES: usize = 64 * 1024;
pub(crate) const MAX_CONCURRENT_ADAPTERS: usize = 4;
static SPAWN_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphEdge {
    pub from: String,
    pub to: String,
    #[serde(default)]
    pub file: String,
    #[serde(default = "default_line_one")]
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GraphPayload {
    pub schema_version: String,
    #[serde(default)]
    pub nodes: Vec<String>,
    #[serde(default)]
    pub edges: Vec<GraphEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckAdapterViolation {
    pub rule_id: String,
    pub path: String,
    #[serde(default = "default_line_one")]
    pub line: usize,
    #[serde(default)]
    pub fingerprint: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckPayload {
    pub schema_version: String,
    #[serde(default)]
    pub violations: Vec<CheckAdapterViolation>,
}

fn default_line_one() -> usize {
    1
}

#[derive(Debug, Clone)]
pub struct AdapterInvocation<'a> {
    pub repo_root: &'a Path,
    pub target_dir: &'a Path,
    pub rule_id: &'a str,
    pub command: &'a [String],
    pub timeout_sec: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdapterError {
    pub code: &'static str,
    pub message: String,
}

impl AdapterError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for AdapterError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

pub fn resolve_contained_path(
    repo_root: &Path,
    rel_path: &str,
    required_prefix: Option<&str>,
) -> Result<PathBuf, AdapterError> {
    let norm = normalize_posix_path(rel_path);
    if norm.is_empty() || norm.starts_with('/') {
        return Err(AdapterError::new(
            "path_not_contained",
            format!("path '{rel_path}' must be non-empty and repo-relative"),
        ));
    }
    if let Some(prefix) = required_prefix
        && !norm.starts_with(prefix)
    {
        return Err(AdapterError::new(
            "adapter_path_not_contained",
            format!("adapter path '{rel_path}' must reside under '{prefix}'"),
        ));
    }

    let rel = Path::new(&norm);
    for comp in rel.components() {
        match comp {
            Component::Normal(_) => {}
            _ => {
                return Err(AdapterError::new(
                    "path_not_contained",
                    format!("path '{rel_path}' contains forbidden traversal component"),
                ));
            }
        }
    }

    let root_canon = fs::canonicalize(repo_root).map_err(|err| {
        AdapterError::new(
            "invalid_repo_root",
            format!(
                "failed to canonicalize repo root {}: {err}",
                repo_root.display()
            ),
        )
    })?;

    let mut cur = root_canon.clone();
    for comp in rel.components() {
        cur.push(comp);
        let meta = fs::symlink_metadata(&cur).map_err(|err| {
            AdapterError::new(
                "missing_contained_path",
                format!("contained path '{}' not found: {err}", cur.display()),
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(AdapterError::new(
                "symlink_rejected",
                format!("symlink rejected inside contained path '{}'", cur.display()),
            ));
        }
    }

    let target_canon = fs::canonicalize(&cur).map_err(|err| {
        AdapterError::new(
            "missing_contained_path",
            format!("failed to canonicalize '{}': {err}", cur.display()),
        )
    })?;

    if let Some(prefix) = required_prefix {
        let prefix_dir = root_canon.join(prefix.trim_end_matches('/'));
        let prefix_canon = fs::canonicalize(&prefix_dir).map_err(|err| {
            AdapterError::new(
                "adapter_path_not_contained",
                format!("checks directory '{}' missing: {err}", prefix_dir.display()),
            )
        })?;
        if !target_canon.starts_with(&prefix_canon) || target_canon == prefix_canon {
            return Err(AdapterError::new(
                "adapter_path_not_contained",
                format!(
                    "adapter '{}' escapes checks root '{}'",
                    target_canon.display(),
                    prefix_canon.display()
                ),
            ));
        }
    } else if !target_canon.starts_with(&root_canon) {
        return Err(AdapterError::new(
            "path_not_contained",
            format!(
                "path '{}' escapes repo root '{}'",
                target_canon.display(),
                root_canon.display()
            ),
        ));
    }

    Ok(target_canon)
}

pub fn resolve_contained_write_path(
    repo_root: &Path,
    target: &Path,
) -> Result<PathBuf, AdapterError> {
    let root_canon = fs::canonicalize(repo_root).map_err(|err| {
        AdapterError::new(
            "invalid_repo_root",
            format!(
                "failed to canonicalize repo root {}: {err}",
                repo_root.display()
            ),
        )
    })?;

    let rel_buf: PathBuf = if target.is_absolute() {
        if let Ok(stripped) = target.strip_prefix(&root_canon) {
            stripped.to_path_buf()
        } else if let Ok(stripped) = target.strip_prefix(repo_root) {
            stripped.to_path_buf()
        } else {
            return Err(AdapterError::new(
                "path_not_contained",
                format!(
                    "write target '{}' escapes repo root '{}'",
                    target.display(),
                    root_canon.display()
                ),
            ));
        }
    } else if let Ok(stripped) = target.strip_prefix(repo_root) {
        stripped.to_path_buf()
    } else {
        target.to_path_buf()
    };

    let mut normal_parts = Vec::new();
    for comp in rel_buf.components() {
        match comp {
            Component::CurDir => {}
            Component::Normal(seg) => normal_parts.push(seg.to_os_string()),
            _ => {
                return Err(AdapterError::new(
                    "path_not_contained",
                    format!(
                        "write target '{}' contains forbidden traversal component",
                        target.display()
                    ),
                ));
            }
        }
    }

    if normal_parts.is_empty() {
        return Err(AdapterError::new(
            "path_not_contained",
            "write target must not be the repository root itself",
        ));
    }

    let mut cur = root_canon.clone();
    for seg in &normal_parts {
        cur.push(seg);
        if let Ok(meta) = fs::symlink_metadata(&cur) {
            if meta.file_type().is_symlink() {
                return Err(AdapterError::new(
                    "symlink_rejected",
                    format!("symlink rejected along write path '{}'", cur.display()),
                ));
            }
            let canon = fs::canonicalize(&cur).map_err(|err| {
                AdapterError::new(
                    "path_not_contained",
                    format!("failed to canonicalize '{}': {err}", cur.display()),
                )
            })?;
            if !canon.starts_with(&root_canon) {
                return Err(AdapterError::new(
                    "path_not_contained",
                    format!(
                        "write path '{}' escapes repo root '{}'",
                        canon.display(),
                        root_canon.display()
                    ),
                ));
            }
        }
    }

    Ok(cur)
}

pub fn run_graph_adapter(inv: &AdapterInvocation<'_>) -> Result<GraphPayload, AdapterError> {
    let stdout = run_contained_adapter(inv)?;
    parse_graph_payload(&stdout)
}

pub fn run_check_adapter(inv: &AdapterInvocation<'_>) -> Result<CheckPayload, AdapterError> {
    let stdout = run_contained_adapter(inv)?;
    parse_check_payload(&stdout)
}

pub fn parse_graph_payload(raw: &str) -> Result<GraphPayload, AdapterError> {
    let mut payload: GraphPayload = serde_json::from_str(raw).map_err(|err| {
        AdapterError::new(
            "invalid_adapter_protocol",
            format!("failed to parse {GRAPH_PROTOCOL_VERSION} JSON: {err}"),
        )
    })?;
    if payload.schema_version != GRAPH_PROTOCOL_VERSION {
        return Err(AdapterError::new(
            "invalid_adapter_protocol",
            format!(
                "graph adapter schemaVersion must be '{GRAPH_PROTOCOL_VERSION}' (got '{}')",
                payload.schema_version
            ),
        ));
    }
    for edge in &mut payload.edges {
        edge.file = normalize_posix_path(&edge.file);
        if edge.line == 0 {
            edge.line = 1;
        }
    }
    Ok(payload)
}

pub fn parse_check_payload(raw: &str) -> Result<CheckPayload, AdapterError> {
    let mut payload: CheckPayload = serde_json::from_str(raw).map_err(|err| {
        AdapterError::new(
            "invalid_adapter_protocol",
            format!("failed to parse {CHECK_PROTOCOL_VERSION} JSON: {err}"),
        )
    })?;
    if payload.schema_version != CHECK_PROTOCOL_VERSION {
        return Err(AdapterError::new(
            "invalid_adapter_protocol",
            format!(
                "check adapter schemaVersion must be '{CHECK_PROTOCOL_VERSION}' (got '{}')",
                payload.schema_version
            ),
        ));
    }
    for v in &mut payload.violations {
        v.path = normalize_posix_path(&v.path);
        if v.line == 0 {
            v.line = 1;
        }
        if v.fingerprint.trim().is_empty() {
            v.fingerprint = deterministic_violation_fingerprint(&v.rule_id, &v.path, &v.message);
        }
    }
    Ok(payload)
}

pub fn deterministic_violation_fingerprint(rule_id: &str, path: &str, detail: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(rule_id.as_bytes());
    hasher.update(b"\0");
    hasher.update(normalize_posix_path(path).as_bytes());
    hasher.update(b"\0");
    hasher.update(detail.as_bytes());
    let digest = format!("{:x}", hasher.finalize());
    format!("fp_{}", &digest[..16])
}

pub(crate) fn map_concurrently<T: Sync, R: Send>(
    items: &[T],
    run: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let limit = thread::available_parallelism()
        .map_or(1, NonZeroUsize::get)
        .min(MAX_CONCURRENT_ADAPTERS);
    let next = AtomicUsize::new(0);
    let done = Mutex::new(Vec::new());
    let work = || {
        std::iter::from_fn(|| {
            let index = next.fetch_add(1, Ordering::Relaxed);
            items.get(index).map(|item| (index, run(item)))
        })
        .for_each(|entry| {
            done.lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(entry)
        });
    };
    thread::scope(|scope| {
        for _ in 0..limit {
            scope.spawn(work);
        }
    });
    let mut done = done.into_inner().unwrap_or_else(PoisonError::into_inner);
    done.sort_unstable_by_key(|&(index, _)| index);
    done.into_iter().map(|(_, result)| result).collect()
}

pub(crate) fn run_contained_adapter(inv: &AdapterInvocation<'_>) -> Result<String, AdapterError> {
    let Some(program_rel) = inv.command.first() else {
        return Err(AdapterError::new(
            "unsupported_without_adapter_command",
            format!("rule '{}' has empty adapter command", inv.rule_id),
        ));
    };
    let script_path = resolve_contained_path(inv.repo_root, program_rel, Some(CHECKS_DIR_PREFIX))?;
    if !script_path.is_file() {
        return Err(AdapterError::new(
            "adapter_not_file",
            format!("adapter '{}' is not a regular file", script_path.display()),
        ));
    }

    let target_canon = fs::canonicalize(inv.target_dir).map_err(|err| {
        AdapterError::new(
            "invalid_target_dir",
            format!(
                "failed to canonicalize target dir '{}': {err}",
                inv.target_dir.display()
            ),
        )
    })?;
    let repo_canon = fs::canonicalize(inv.repo_root).map_err(|err| {
        AdapterError::new(
            "invalid_repo_root",
            format!(
                "failed to canonicalize repo root '{}': {err}",
                inv.repo_root.display()
            ),
        )
    })?;

    let mut cmd = Command::new(&script_path);
    for extra in &inv.command[1..] {
        cmd.arg(extra);
    }
    cmd.arg(&target_canon);
    cmd.current_dir(&target_canon);
    cmd.stdin(Stdio::null());
    cmd.stdout(Stdio::piped());
    cmd.stderr(Stdio::piped());
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.env_clear();

    let safe_path = std::env::var("PATH")
        .ok()
        .filter(|p| !p.trim().is_empty())
        .unwrap_or_else(|| "/usr/bin:/bin".to_string());
    cmd.env("PATH", safe_path);
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        cmd.env("HOME", home);
    }
    cmd.env("LC_ALL", "C");
    cmd.env("LANG", "C");
    cmd.env("TZ", "UTC");
    cmd.env("AF_ARCH_REPO_ROOT", &repo_canon);
    cmd.env("AF_ARCH_TARGET_DIR", &target_canon);
    cmd.env("AF_ARCH_RULE_ID", inv.rule_id);
    if let Some(bin) = resolve_arch_lint_bin() {
        cmd.env("AF_ARCH_LINT_BIN", bin);
    }

    let spawned = {
        let _guard = SPAWN_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
        cmd.spawn()
    };
    let mut child = spawned.map_err(|err| {
        AdapterError::new(
            "adapter_spawn_failed",
            format!(
                "failed to execute adapter '{}': {err}",
                script_path.display()
            ),
        )
    })?;
    let child_pid = child.id();

    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();

    let (stdout_tx, stdout_rx) = mpsc::channel();
    let (stderr_tx, stderr_rx) = mpsc::channel();

    thread::spawn(move || {
        let _ = stdout_tx.send(read_bounded(stdout_pipe, MAX_ADAPTER_STDOUT_BYTES));
    });
    thread::spawn(move || {
        let _ = stderr_tx.send(read_bounded(stderr_pipe, MAX_ADAPTER_STDERR_BYTES));
    });

    let timeout = Duration::from_secs(inv.timeout_sec.clamp(1, MAX_ADAPTER_TIMEOUT_SEC));
    let deadline = Instant::now() + timeout;

    let rem_stdout = deadline.saturating_duration_since(Instant::now());
    let stdout_res = match stdout_rx.recv_timeout(rem_stdout) {
        Ok(res) => res,
        Err(_) => {
            terminate_process_group(child_pid);
            let _ = child.kill();
            let _ = child.wait();
            return Err(AdapterError::new(
                "adapter_timeout",
                format!(
                    "adapter '{}' timed out after {}s while draining stdout",
                    program_rel,
                    timeout.as_secs()
                ),
            ));
        }
    };

    let rem_stderr = deadline.saturating_duration_since(Instant::now());
    let stderr_res = match stderr_rx.recv_timeout(rem_stderr) {
        Ok(res) => res,
        Err(_) => {
            terminate_process_group(child_pid);
            let _ = child.kill();
            let _ = child.wait();
            return Err(AdapterError::new(
                "adapter_timeout",
                format!(
                    "adapter '{}' timed out after {}s while draining stderr",
                    program_rel,
                    timeout.as_secs()
                ),
            ));
        }
    };

    let status = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => {
                if Instant::now() >= deadline {
                    terminate_process_group(child_pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(AdapterError::new(
                        "adapter_timeout",
                        format!(
                            "adapter '{}' timed out after {}s waiting for exit",
                            program_rel,
                            timeout.as_secs()
                        ),
                    ));
                }
                thread::sleep(Duration::from_millis(10));
            }
            Err(err) => {
                terminate_process_group(child_pid);
                let _ = child.kill();
                let _ = child.wait();
                return Err(AdapterError::new(
                    "adapter_wait_failed",
                    format!("failed waiting on adapter '{}': {err}", program_rel),
                ));
            }
        }
    };

    let (stdout_bytes, stdout_truncated) =
        stdout_res.map_err(|err| AdapterError::new("adapter_io_failed", err))?;
    let (stderr_bytes, _) =
        stderr_res.map_err(|err| AdapterError::new("adapter_io_failed", err))?;

    if stdout_truncated {
        return Err(AdapterError::new(
            "adapter_output_too_large",
            format!(
                "adapter '{}' stdout exceeded {} bytes",
                program_rel, MAX_ADAPTER_STDOUT_BYTES
            ),
        ));
    }

    if !status.success() {
        let stderr_text = String::from_utf8_lossy(&stderr_bytes);
        return Err(AdapterError::new(
            "adapter_exit_nonzero",
            format!(
                "adapter '{}' exited with {:?}: {}",
                program_rel,
                status.code(),
                stderr_text.trim()
            ),
        ));
    }

    String::from_utf8(stdout_bytes).map_err(|err| {
        AdapterError::new(
            "invalid_adapter_protocol",
            format!("adapter '{}' emitted non-UTF8 stdout: {err}", program_rel),
        )
    })
}

fn resolve_arch_lint_bin() -> Option<PathBuf> {
    for var in ["AF_ARCH_LINT_BIN", "CARGO_BIN_EXE_af-arch-lint"] {
        if let Ok(raw) = std::env::var(var)
            && !raw.trim().is_empty()
            && Path::new(&raw).is_file()
        {
            return Some(PathBuf::from(raw));
        }
    }
    let exe = std::env::current_exe().ok()?;
    if exe.file_stem()?.to_str()? == "af-arch-lint" {
        return Some(exe);
    }
    let parent = exe.parent()?;
    (parent.file_name()?.to_str()? == "deps")
        .then(|| {
            parent
                .parent()
                .map(|d| d.join(format!("af-arch-lint{}", std::env::consts::EXE_SUFFIX)))
        })
        .flatten()
        .filter(|p| p.is_file())
}

fn terminate_process_group(pid: u32) {
    #[cfg(unix)]
    {
        let pgid_arg = format!("-{pid}");
        let _ = Command::new("/bin/kill")
            .args(["-KILL", "--", &pgid_arg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
    }
}

fn read_bounded<R: Read>(pipe: Option<R>, limit: usize) -> Result<(Vec<u8>, bool), String> {
    let Some(pipe) = pipe else {
        return Ok((Vec::new(), false));
    };
    let mut buf = Vec::new();
    let mut limited = pipe.take((limit + 1) as u64);
    limited
        .read_to_end(&mut buf)
        .map_err(|err| format!("failed reading adapter pipe: {err}"))?;
    let truncated = buf.len() > limit;
    if truncated {
        buf.truncate(limit);
    }
    Ok((buf, truncated))
}
