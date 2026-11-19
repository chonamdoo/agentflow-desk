//! `af tools resolve` and pinned `tools.lock.json` verification for `af work` (CONTRACTS.md §14).
//!
//! `af tools resolve` discovers and pins `af`, `claude`, and `codex` into
//! `<state_root>/tools.lock.json` (search order: explicit flag -> current `PATH` -> `getpwuid`
//! login shell `-lc 'command -v <name>'`).
//! `resolve_work_provider` (called by K3's gated `scope::run_work`) reads ONLY
//! `<state_root>/tools.lock.json` (`O_NOFOLLOW | O_NONBLOCK`, never searches `PATH`), verifies
//! the pinned binary's live `sha256` matches the recorded digest, and exits `78` otherwise.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use rustix::fs::{AtFlags, Mode, OFlags, fsync, openat, renameat, unlinkat};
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

fn find_in_login_shell(name: &str) -> Option<PathBuf> {
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
    {
        return None;
    }
    // Real `getpwuid(getuid())` login shell lookup (CONTRACTS.md §14, #147 M8, #148 m6).
    let shell = af_sandbox::current_user_login_shell()?;
    let script = format!("command -v {name}");
    let out = Command::new(shell)
        .args(["-lc", &script])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let line = text.lines().rev().find(|l| !l.trim().is_empty())?.trim();
    let p = PathBuf::from(line);
    if p.is_absolute() && is_executable_file(&p) {
        Some(p)
    } else {
        None
    }
}

fn resolve_one(explicit: Option<&Path>, name: &str) -> Option<PathBuf> {
    if let Some(p) = explicit {
        if is_executable_file(p) {
            return fs::canonicalize(p).ok().or_else(|| Some(p.to_path_buf()));
        }
        return None;
    }
    if let Some(p) = find_in_path(name) {
        return fs::canonicalize(&p).ok().or(Some(p));
    }
    if let Some(p) = find_in_login_shell(name) {
        return fs::canonicalize(&p).ok().or(Some(p));
    }
    None
}

/// Probe the version of an `af` executable. Never spoofs our own `VERSION` if an external
/// binary fails `--version` or does not report an `af <version>` line (#147 M8).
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
    let bytes = fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let sha256 = af_core::ledger::sha256_hex(&bytes);
    let mut obj = json!({
        "path": path.to_string_lossy(),
        "sha256": sha256,
    });
    if let Some(v) = version {
        obj["version"] = json!(v);
    }
    Ok(obj)
}

/// Atomic, symlink/clobber-safe write using `O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC`.
fn write_atomic_json(dir: &Path, filename: &str, bytes: &[u8]) -> Result<(), String> {
    fs::create_dir_all(dir).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let dir_fd = rustix::fs::open(
        dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| format!("cannot open state dir {}: {e}", dir.display()))?;

    let pid = std::process::id();
    let mut tmp_name = String::new();
    let mut tmp_fd = None;
    for _ in 0..64 {
        let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let cand = format!(".{filename}.{pid}.{seq}.tmp");
        match openat(
            &dir_fd,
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
        renameat(&dir_fd, &tmp_name, &dir_fd, filename)
            .map_err(|e| format!("cannot replace {filename}: {e}"))?;
        fsync(&dir_fd).map_err(|e| format!("cannot sync {}: {e}", dir.display()))?;
        Ok(())
    })();
    if write_res.is_err() {
        let _ = unlinkat(&dir_fd, &tmp_name, AtFlags::empty());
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

    let doc = json!({
        "schema": TOOLS_LOCK_SCHEMA,
        "af": af_val,
        "providers": {
            "claude": claude_val,
            "codex": codex_val,
        },
    });
    let mut encoded = serde_json::to_vec_pretty(&doc)
        .map_err(|e| (format!("tools resolve: serialize: {e}"), 1))?;
    encoded.push(b'\n');

    write_atomic_json(&state_root, TOOLS_LOCK_FILE, &encoded)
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
}

#[derive(Deserialize)]
struct ToolEntry {
    path: String,
    sha256: String,
}

fn is_hex64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

/// Resolve a provider binary strictly from `<state_root>/tools.lock.json` for K3's gated
/// `scope::run_work` (CONTRACTS.md §14). Never searches `PATH`; reads `tools.lock.json` via
/// `O_NOFOLLOW | O_NONBLOCK` + `fstat().is_file()` and verifies the pinned binary's live
/// `sha256` matches the recorded digest before launching.
pub fn resolve_work_provider(
    pinned_state: Option<&Path>,
    provider: &str,
) -> Result<Vec<String>, (String, u8)> {
    let state = match pinned_state {
        Some(p) => p.to_path_buf(),
        None => {
            let env = af_install::state_root::Env::from_process();
            af_install::state_root::state_root(&env)
                .map_err(|e| (format!("no_scope: cannot resolve state root: {e}"), 78))?
        }
    };
    let lock_path = state.join(TOOLS_LOCK_FILE);
    let bytes = control::read_regular_file_limited(&lock_path, MAX_TOOLS_LOCK_BYTES).map_err(
        |_| {
            (
                format!(
                    "tools_not_resolved: {} is missing or unreadable — run `af tools resolve` first",
                    lock_path.display()
                ),
                78,
            )
        },
    )?;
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
    if !path.is_absolute() || !is_executable_file(&path) {
        return Err((
            format!(
                "tools_not_resolved: resolved {provider} at {} is not an executable file — run `af tools resolve`",
                path.display()
            ),
            78,
        ));
    }
    let bin_bytes = fs::read(&path).map_err(|e| {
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
    Ok(vec![entry.path.clone()])
}

#[cfg(test)]
mod tests {
    use super::*;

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
