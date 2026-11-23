//! `af tools resolve` and TOCTOU-free `tools.lock.json` verification for `af work` (CONTRACTS.md §14).

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, Mode, OFlags, fstat, fsync, openat, renameat, unlinkat};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::Outcome;
use crate::control;

pub const TOOLS_LOCK_FILE: &str = "tools.lock.json";
pub const TOOLS_LOCK_SCHEMA: u64 = 1;
const MAX_TOOLS_LOCK_BYTES: u64 = 1024 * 1024;
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolsCommand {
    Resolve(ResolveOpts),
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolveOpts {
    pub af: Option<PathBuf>,
    pub claude: Option<PathBuf>,
    pub codex: Option<PathBuf>,
}

/// An already-opened, SHA-256-verified regular executable file descriptor (`#158 B11`).
/// Keeping `fd` alive and executing via `/proc/self/fd/<fd>` closes the TOCTOU window between
/// SHA-256 verification and `execve()`.
pub struct VerifiedExecutable {
    pub fd: OwnedFd,
    pub path: PathBuf,
    pub provider: String,
    pub expected_sha256: String,
    pub is_shebang: bool,
}

impl VerifiedExecutable {
    /// Re-verify `fstat` (regular + executable) and SHA-256 on the pinned open fd immediately
    /// before spawn (after sweep, `run.lock`, and gate) so same-inode overwrites during lock
    /// waits are rejected (#167 B1).
    pub fn reverify(&self) -> Result<(), (String, u8)> {
        let _ = rustix::fs::seek(&self.fd, rustix::fs::SeekFrom::Start(0));
        let st = fstat(&self.fd).map_err(|e| {
            (
                format!(
                    "tools_not_resolved: cannot stat resolved {} at {}: {e}",
                    self.provider,
                    self.path.display()
                ),
                78,
            )
        })?;
        if (st.st_mode & 0o170000) != 0o100000 || (st.st_mode & 0o111) == 0 {
            return Err((
                format!(
                    "tools_not_resolved: resolved {} at {} is not a regular executable file — run `af tools resolve`",
                    self.provider,
                    self.path.display()
                ),
                78,
            ));
        }
        let read_fd = self.fd.try_clone().map_err(|e| {
            (
                format!(
                    "tools_not_resolved: cannot clone fd for {}: {e}",
                    self.provider
                ),
                78,
            )
        })?;
        let mut f = File::from(read_fd);
        let mut bin_bytes = Vec::new();
        f.read_to_end(&mut bin_bytes).map_err(|e| {
            (
                format!(
                    "tools_not_resolved: cannot read resolved {} at {}: {e}",
                    self.provider,
                    self.path.display()
                ),
                78,
            )
        })?;
        let actual_sha = af_core::ledger::sha256_hex(&bin_bytes);
        if !actual_sha.eq_ignore_ascii_case(&self.expected_sha256) {
            return Err((
                format!(
                    "tools_not_resolved: sha256 mismatch for {} at {} (expected {}, got {}) — run `af tools resolve`",
                    self.provider,
                    self.path.display(),
                    self.expected_sha256,
                    actual_sha
                ),
                78,
            ));
        }
        let _ = rustix::fs::seek(&self.fd, rustix::fs::SeekFrom::Start(0));
        Ok(())
    }
}

pub fn parse_tools(args: &[&str]) -> Option<ToolsCommand> {
    if args.first().copied() != Some("resolve") {
        return None;
    }
    let mut opts = ResolveOpts::default();
    let mut i = 1;
    while i < args.len() {
        match args[i] {
            "--af" => {
                let p = *args.get(i + 1)?;
                if opts.af.is_some() || p.is_empty() {
                    return None;
                }
                opts.af = Some(PathBuf::from(p));
                i += 2;
            }
            "--claude" => {
                let p = *args.get(i + 1)?;
                if opts.claude.is_some() || p.is_empty() {
                    return None;
                }
                opts.claude = Some(PathBuf::from(p));
                i += 2;
            }
            "--codex" => {
                let p = *args.get(i + 1)?;
                if opts.codex.is_some() || p.is_empty() {
                    return None;
                }
                opts.codex = Some(PathBuf::from(p));
                i += 2;
            }
            _ => return None,
        }
    }
    Some(ToolsCommand::Resolve(opts))
}

fn is_executable_file(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    meta.is_file() && (meta.permissions().mode() & 0o111 != 0)
}

fn find_in_path(name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let cand = dir.join(name);
        if is_executable_file(&cand) {
            return Some(cand);
        }
    }
    None
}

fn login_shell_path_env() -> Option<String> {
    #[cfg(feature = "test-seams")]
    if let Ok(val) = std::env::var("AF_TEST_LOGIN_SHELL_PATH") {
        return (!val.is_empty() && !val.contains('\0')).then_some(val);
    }
    let shell = af_sandbox::current_user_login_shell()?;
    login_shell_path(Command::new(shell))
}

fn login_shell_path(mut cmd: Command) -> Option<String> {
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    cmd.args(["-lc", "printf '\\000af.path_env.v1\\000%s\\000' \"$PATH\""])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().ok()?;
    let pid = child.id();
    let out_pipe = child.stdout.take()?;
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        let read = out_pipe.take(64 * 1024 + 1).read_to_end(&mut buf);
        let _ = tx.send(read.ok().filter(|&size| size <= 64 * 1024).map(|_| buf));
    });
    let dl = Instant::now() + Duration::from_secs(5);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) => {
                if Instant::now() >= dl {
                    af_sandbox::supervise::kill_pgrp(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                af_sandbox::supervise::kill_pgrp(pid);
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if !ok {
        return None;
    }
    let stdout = rx.recv_timeout(Duration::from_millis(500)).ok()??;
    let mut fields = stdout.split(|&byte| byte == 0);
    fields.next()?;
    if fields.next()? != b"af.path_env.v1" {
        return None;
    }
    let path = fields.next()?;
    fields.next()?;
    if fields.next().is_some() || path.is_empty() {
        return None;
    }
    String::from_utf8(path.to_vec()).ok()
}

fn find_in_login_shell(name: &str) -> Option<PathBuf> {
    #[cfg(unix)]
    use std::os::unix::process::CommandExt;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    let shell = af_sandbox::current_user_login_shell()?;
    let script = format!("command -v {name}");
    let mut cmd = Command::new(shell);
    cmd.args(["-lc", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(unix)]
    cmd.process_group(0);
    let mut child = cmd.spawn().ok()?;
    let pid = child.id();
    let mut out_pipe = child.stdout.take();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(ref mut p) = out_pipe {
            let _ = p.take(64 * 1024).read_to_end(&mut buf);
        }
        let _ = tx.send(buf);
    });
    let dl = Instant::now() + Duration::from_secs(5);
    let ok = loop {
        match child.try_wait() {
            Ok(Some(st)) => break st.success(),
            Ok(None) => {
                if Instant::now() >= dl {
                    af_sandbox::supervise::kill_pgrp(pid);
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            Err(_) => {
                af_sandbox::supervise::kill_pgrp(pid);
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
        }
    };
    if !ok {
        return None;
    }
    let stdout = rx.recv_timeout(Duration::from_millis(500)).ok()?;
    let text = String::from_utf8_lossy(&stdout);
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?.trim();
    let p = PathBuf::from(line);
    if p.is_absolute() && is_executable_file(&p) {
        Some(p)
    } else {
        None
    }
}

fn resolve_one(explicit: Option<&Path>, name: &str) -> Option<PathBuf> {
    let cand = if let Some(p) = explicit {
        if is_executable_file(p) {
            fs::canonicalize(p).ok().unwrap_or_else(|| p.to_path_buf())
        } else {
            return None;
        }
    } else if let Some(p) = find_in_path(name) {
        fs::canonicalize(&p).ok().unwrap_or(p)
    } else {
        let p = find_in_login_shell(name)?;
        fs::canonicalize(&p).ok().unwrap_or(p)
    };
    // Reject non-UTF-8 paths cleanly instead of lossy-corrupting pins (#158 M13).
    cand.to_str()?;
    Some(cand)
}

fn probe_af_version(path: &Path) -> Option<String> {
    if let Ok(self_exe) = af_install::self_exe_resolved()
        && self_exe == path
    {
        return Some(crate::VERSION.to_owned());
    }
    let out = Command::new(path)
        .arg("--version")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let first = text.lines().next()?.trim();
    let ver = first.strip_prefix("af ")?.trim();
    (!ver.is_empty() && !ver.contains(char::is_whitespace)).then(|| ver.to_owned())
}

fn tool_entry(path: &Path, version: Option<&str>) -> Result<Value, String> {
    let path_str = path
        .to_str()
        .ok_or_else(|| format!("non-UTF-8 executable path: {}", path.display()))?;
    let bytes = control::read_regular_file_limited(path, 512 * 1024 * 1024)
        .map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let sha256 = af_core::ledger::sha256_hex(&bytes);
    let mut obj = json!({
        "path": path_str,
        "sha256": sha256,
    });
    if let Some(v) = version {
        obj["version"] = json!(v);
    }
    Ok(obj)
}

/// Walk `state_root` from `/` strictly via per-component `openat(O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC)`
/// and `mkdirat`, closing ancestor-symlink replacement races (#158 M13, #167 M10, #168 m5).
fn ensure_safe_state_dir(dir: &Path) -> Result<OwnedFd, (String, u8)> {
    if !dir.is_absolute() {
        return Err((
            format!(
                "tools resolve: state root must be absolute: {}",
                dir.display()
            ),
            78,
        ));
    }
    let mut cur_fd = rustix::fs::open(
        "/",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| (format!("tools resolve: cannot open /: {e}"), 78))?;
    let mut cur_path = PathBuf::from("/");
    for comp in dir.components() {
        match comp {
            std::path::Component::RootDir | std::path::Component::CurDir => continue,
            std::path::Component::ParentDir => {
                return Err((
                    format!(
                        "tools resolve: unsafe state root with `..`: {}",
                        dir.display()
                    ),
                    78,
                ));
            }
            std::path::Component::Normal(part) => {
                cur_path.push(part);
                let next = match openat(
                    &cur_fd,
                    part,
                    OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                    Mode::empty(),
                ) {
                    Ok(fd) => fd,
                    Err(rustix::io::Errno::NOENT) => {
                        match rustix::fs::mkdirat(&cur_fd, part, Mode::from_raw_mode(0o755)) {
                            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
                            Err(e) => {
                                return Err((
                                    format!(
                                        "tools resolve: cannot create {}: {}",
                                        cur_path.display(),
                                        std::io::Error::from(e)
                                    ),
                                    1,
                                ));
                            }
                        }
                        openat(
                            &cur_fd,
                            part,
                            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                            Mode::empty(),
                        )
                        .map_err(|e| {
                            (
                                format!(
                                    "tools resolve: unsafe state root component {}: {}",
                                    cur_path.display(),
                                    std::io::Error::from(e)
                                ),
                                78,
                            )
                        })?
                    }
                    Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOTDIR) => {
                        return Err((
                            format!(
                                "tools resolve: unsafe state root component (symlink or not a directory): {}",
                                cur_path.display()
                            ),
                            78,
                        ));
                    }
                    Err(e) => {
                        return Err((
                            format!(
                                "tools resolve: cannot inspect {}: {}",
                                cur_path.display(),
                                std::io::Error::from(e)
                            ),
                            78,
                        ));
                    }
                };
                cur_fd = next;
            }
            std::path::Component::Prefix(_) => {}
        }
    }
    Ok(cur_fd)
}

/// Atomic, symlink/clobber-safe write using `O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC`.
fn write_atomic_json(
    dir_fd: &OwnedFd,
    dir: &Path,
    filename: &str,
    bytes: &[u8],
) -> Result<(), String> {
    let pid = std::process::id();
    let mut tmp_name = String::new();
    let mut tmp_fd = None;
    for _ in 0..64 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let cand = format!(".{filename}.{pid}.{seq}.tmp");
        match openat(
            dir_fd,
            &cand,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        ) {
            Ok(fd) => {
                tmp_name = cand;
                tmp_fd = Some(fd);
                break;
            }
            Err(rustix::io::Errno::EXIST) => continue,
            Err(e) => return Err(format!("cannot create temp file in {}: {e}", dir.display())),
        }
    }
    let Some(fd) = tmp_fd else {
        return Err(format!("exhausted temp file names in {}", dir.display()));
    };

    let write_res = (|| -> Result<(), String> {
        let mut f = File::from(fd);
        f.write_all(bytes)
            .and_then(|()| f.sync_all())
            .map_err(|e| format!("cannot write {tmp_name}: {e}"))?;
        drop(f);
        renameat(dir_fd, &tmp_name, dir_fd, filename)
            .map_err(|e| format!("cannot replace {filename}: {e}"))?;
        fsync(dir_fd).map_err(|e| format!("cannot sync {}: {e}", dir.display()))?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(dir_fd, &tmp_name, AtFlags::empty());
    }
    write_res
}

pub fn run(command: &ToolsCommand) -> Outcome {
    match command {
        ToolsCommand::Resolve(opts) => run_resolve(opts),
    }
}

fn run_resolve(opts: &ResolveOpts) -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let state_root = af_install::state_root::state_root(&env)
        .map_err(|e| (format!("tools resolve: invalid state root: {e}"), 78))?;
    let dir_fd = ensure_safe_state_dir(&state_root)?;

    let af_path = resolve_one(opts.af.as_deref(), "af");
    let claude_path = resolve_one(opts.claude.as_deref(), "claude");
    let codex_path = resolve_one(opts.codex.as_deref(), "codex");

    let mut af_resolved = false;
    let af_val = match af_path.as_deref() {
        Some(p) => match probe_af_version(p) {
            Some(ver) => {
                af_resolved = true;
                tool_entry(p, Some(&ver)).map_err(|e| (format!("tools resolve: {e}"), 1))?
            }
            None => Value::Null,
        },
        None => Value::Null,
    };
    let claude_val = match claude_path.as_deref() {
        Some(p) => tool_entry(p, None).map_err(|e| (format!("tools resolve: {e}"), 1))?,
        None => Value::Null,
    };
    let codex_val = match codex_path.as_deref() {
        Some(p) => tool_entry(p, None).map_err(|e| (format!("tools resolve: {e}"), 1))?,
        None => Value::Null,
    };

    let mut doc = json!({
        "schema": TOOLS_LOCK_SCHEMA,
        "af": af_val,
        "providers": {
            "claude": claude_val,
            "codex": codex_val,
        },
    });
    if let Some(path_env) = login_shell_path_env()
        && let Some(obj) = doc.as_object_mut()
    {
        obj.insert("path_env".to_owned(), Value::String(path_env));
    }
    let mut encoded = serde_json::to_vec_pretty(&doc)
        .map_err(|e| (format!("tools resolve: serialize: {e}"), 1))?;
    encoded.push(b'\n');

    write_atomic_json(&dir_fd, &state_root, TOOLS_LOCK_FILE, &encoded)
        .map_err(|e| (format!("tools resolve: {e}"), 1))?;

    let all_found = af_resolved && claude_path.is_some() && codex_path.is_some();
    let code = if all_found { 0 } else { 2 };
    Ok((crate::line(&doc), code))
}

#[derive(Deserialize)]
struct ToolsLockFile {
    schema: u64,
    #[serde(default)]
    providers: BTreeMap<String, Option<ToolEntry>>,
    path_env: Option<String>,
}

pub(crate) fn resolved_path_env(state: &Path) -> Option<String> {
    let bytes = read_tools_lock(&state.join(TOOLS_LOCK_FILE)).ok()?;
    let tools: ToolsLockFile = serde_json::from_slice(&bytes).ok()?;
    (tools.schema == TOOLS_LOCK_SCHEMA)
        .then_some(tools.path_env)
        .flatten()
        .filter(|path| !path.contains('\0'))
}

#[derive(Deserialize)]
struct ToolEntry {
    path: String,
    sha256: String,
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_tools_lock(path: &Path) -> std::io::Result<Vec<u8>> {
    control::read_regular_file_limited(path, MAX_TOOLS_LOCK_BYTES)
}

pub(crate) fn machine_digest(state_root: &Path) -> Option<String> {
    let bytes = read_tools_lock(&state_root.join(TOOLS_LOCK_FILE)).ok()?;
    let doc: Value = serde_json::from_slice(&bytes).ok()?;
    let digest = doc["af"]["sha256"].as_str()?;
    (doc["schema"].as_u64() == Some(TOOLS_LOCK_SCHEMA) && is_hex64(digest))
        .then(|| digest.to_owned())
}

/// TOCTOU-free provider resolution from `<state_root>/tools.lock.json` for K3's gated
/// `scope::run_work` (CONTRACTS.md §14, `#158 B11`).
///
/// Opens the pinned binary with `O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`, verifies
/// `fstat()` regular + executable bits, computes SHA-256 directly from THAT SAME open fd, and
/// returns [`VerifiedExecutable`] so the child executes `/proc/self/fd/<fd>` without reopening.
pub fn resolve_work_provider_fd(
    pinned_state: Option<&Path>,
    provider: &str,
) -> Result<VerifiedExecutable, (String, u8)> {
    let state = match pinned_state {
        Some(p) => p.to_path_buf(),
        None => {
            let env = af_install::state_root::Env::from_process();
            af_install::state_root::state_root(&env)
                .map_err(|e| (format!("no_scope: cannot resolve state root: {e}"), 78))?
        }
    };
    let lock_path = state.join(TOOLS_LOCK_FILE);
    let bytes = read_tools_lock(&lock_path).map_err(|_| {
        (
            format!(
                "tools_not_resolved: {} is missing or unreadable — run `af tools resolve` first",
                lock_path.display()
            ),
            78,
        )
    })?;
    let doc: ToolsLockFile = serde_json::from_slice(&bytes).map_err(|e| {
        (
            format!(
                "tools_not_resolved: {} is invalid ({e}) — run `af tools resolve`",
                lock_path.display()
            ),
            78,
        )
    })?;
    if doc.schema != TOOLS_LOCK_SCHEMA {
        return Err((
            format!(
                "tools_not_resolved: unsupported tools.lock.json schema {} — run `af tools resolve`",
                doc.schema
            ),
            78,
        ));
    }
    let Some(Some(entry)) = doc.providers.get(provider) else {
        return Err((
            format!(
                "tools_not_resolved: provider {provider:?} is not resolved in {} — run `af tools resolve`",
                lock_path.display()
            ),
            78,
        ));
    };
    if !is_hex64(&entry.sha256) {
        return Err((
            format!(
                "tools_not_resolved: provider {provider:?} has invalid sha256 in {} — run `af tools resolve`",
                lock_path.display()
            ),
            78,
        ));
    }
    let path = PathBuf::from(&entry.path);
    if !path.is_absolute() {
        return Err((
            format!(
                "tools_not_resolved: resolved {provider} path {} is not absolute — run `af tools resolve`",
                path.display()
            ),
            78,
        ));
    }
    // Single open (`O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC`) -> fstat -> SHA-256 -> exec fd!
    let fd = rustix::fs::open(
        &path,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| {
        (
            format!(
                "tools_not_resolved: cannot open resolved {provider} at {}: {e} — run `af tools resolve`",
                path.display()
            ),
            78,
        )
    })?;
    let st = fstat(&fd).map_err(|e| {
        (
            format!(
                "tools_not_resolved: cannot stat resolved {provider} at {}: {e}",
                path.display()
            ),
            78,
        )
    })?;
    if (st.st_mode & 0o170000) != 0o100000 || (st.st_mode & 0o111) == 0 {
        return Err((
            format!(
                "tools_not_resolved: resolved {provider} at {} is not a regular executable file — run `af tools resolve`",
                path.display()
            ),
            78,
        ));
    }
    // Read bytes via a dup of `fd` so the original fd stays at offset 0 for `/proc/self/fd/<fd>` exec.
    let read_fd = fd.try_clone().map_err(|e| {
        (
            format!("tools_not_resolved: cannot clone fd for {provider}: {e}"),
            78,
        )
    })?;
    let mut f = File::from(read_fd);
    let mut bin_bytes = Vec::new();
    f.read_to_end(&mut bin_bytes).map_err(|e| {
        (
            format!(
                "tools_not_resolved: cannot read resolved {provider} at {}: {e}",
                path.display()
            ),
            78,
        )
    })?;
    let actual_sha = af_core::ledger::sha256_hex(&bin_bytes);
    if !actual_sha.eq_ignore_ascii_case(&entry.sha256) {
        return Err((
            format!(
                "tools_not_resolved: sha256 mismatch for {provider} at {} (expected {}, got {}) — run `af tools resolve`",
                path.display(),
                entry.sha256,
                actual_sha
            ),
            78,
        ));
    }
    let is_shebang = bin_bytes.starts_with(b"#!");
    // Rewind the shared file description back to offset 0 before returning `fd` for exec.
    let _ = rustix::fs::seek(&fd, rustix::fs::SeekFrom::Start(0));
    Ok(VerifiedExecutable {
        fd,
        path,
        provider: provider.to_owned(),
        expected_sha256: entry.sha256.clone(),
        is_shebang,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolved_path_env_accepts_only_a_readable_path_string_within_the_limit() {
        let state = std::env::temp_dir().join(crate::start::uuidv7().unwrap());
        fs::create_dir(&state).unwrap();
        let lock = state.join(TOOLS_LOCK_FILE);
        assert_eq!(resolved_path_env(&state), None);

        let valid = br#"{"schema":1,"path_env":"/usr/bin:/bin"}"#;
        fs::write(&lock, valid).unwrap();
        assert_eq!(resolved_path_env(&state).as_deref(), Some("/usr/bin:/bin"));

        for invalid in [b"{".as_slice(), br#"{"schema":1}"#, br#"{"path_env":42}"#] {
            fs::write(&lock, invalid).unwrap();
            assert_eq!(resolved_path_env(&state), None);
        }

        let mut padded = valid.to_vec();
        padded.resize(MAX_TOOLS_LOCK_BYTES as usize + 1, b' ');
        fs::write(&lock, padded).unwrap();
        assert_eq!(resolved_path_env(&state), None);
        fs::remove_dir_all(&state).unwrap();
    }

    #[test]
    fn login_shell_path_ignores_output_outside_the_frame() {
        let mut shell = Command::new("/bin/sh");
        shell.args([
            "-c",
            "printf 'startup noise'; PATH=' /first:/second ' /bin/sh -c \"$2\"; printf 'exit noise'",
            "sh",
        ]);
        assert_eq!(login_shell_path(shell).as_deref(), Some(" /first:/second "));
    }

    #[test]
    fn login_shell_path_rejects_oversized_stdout() {
        let mut shell = Command::new("/bin/sh");
        shell.args(["-c", "/bin/sh \"$@\"; printf '%65537s' x", "sh"]);
        assert_eq!(login_shell_path(shell), None);
    }

    #[test]
    fn parse_tools_resolve_flags() {
        let cmd = parse_tools(&[
            "resolve",
            "--af",
            "/usr/bin/af",
            "--claude",
            "/usr/bin/claude",
            "--codex",
            "/usr/bin/codex",
        ])
        .unwrap();
        let ToolsCommand::Resolve(o) = cmd;
        assert_eq!(o.af, Some(PathBuf::from("/usr/bin/af")));
        assert_eq!(o.claude, Some(PathBuf::from("/usr/bin/claude")));
        assert_eq!(o.codex, Some(PathBuf::from("/usr/bin/codex")));
        assert!(parse_tools(&["unknown"]).is_none());
    }
}
