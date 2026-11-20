//! `af reconcile` and recovery actors (CONTRACTS.md §3.6, §6.1–§6.6; M0 K5).
//!
//! Pure-Rust, `#![forbid(unsafe_code)]`, fail-closed reconciliation engine:
//! - Converges `aborted` (steps 0–8, `empty_under_lock` before steps 3–7), `done`, `live`,
//!   corrupt ledger (`aborted.json`), and unreadable/I/O-error runs.
//! - §6.5 lock-holder eligibility: `aborted` uses 5s + verified pidfd kill + 5s; `live` and
//!   `done` NEVER kill healthy holders (evicting ONLY §6.5(c) >=60s verified `.owner` or
//!   §6.5(d) frozen-scope holders).
//! - Two-way registered worktree `gitdir` resolution + 3-condition `index.lock` cleanup with
//!   fail-closed `/proc` scanning (checking `ws`, `gitdir`, and `leader`, chained `-C` args,
//!   and raw byte comparison).
//! - Dirfd `O_NOFOLLOW` stale sidecar cleanup (fail-closed `/proc/locks` and `systemctl` checks).
//! - Detached run guard daemon (`setsid` double-fork, `guard.lock` inode preserved, identity-
//!   verified invalid-guard eviction & shutdown, `spawner_dead && converged` or 120s -> OS timer).
//! - Per-run `systemd-run --user` OS timer (`afdesk-reconcile-<full-36-UUID>`, working `--rearm`
//!   with per-run serialized 20-cap counter).
//! - Strictly 2s-bounded verb-entry sweep with in-scope skip (`inleaf_no_sweep`) and guard
//!   handover (`sweep_handover`).

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::Command;
#[cfg(target_os = "linux")]
use std::process::Stdio;
use std::time::{Duration, Instant};

use rustix::fd::OwnedFd;
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, fstat, fsync, open, openat, statat, unlinkat,
};
use serde_json::{Value, json};

use crate::board;
use crate::claim;
#[cfg(target_os = "linux")]
use crate::control::systemd_user_timer_available;
use crate::control::{
    self, GuardLockState, REARM_CAP, RunGuardPidMeta, TimerUnitState, boottime_ns,
    bump_rearm_counter, current_boot_id, inspect_guard_lock_state, lock_file_flock_holders_checked,
    pending_request_cleanups, read_run_ledger_checked, run_guard_is_valid,
    sweep_tombstoned_requests_until, timer_unit_state_bounded, write_file_in_dirfd_atomic,
};
use crate::journal;
use crate::lifecycle;
use crate::principal;
use crate::runsel;
use crate::scope::{self, RunScopeLookup};
use crate::seams;
use crate::store::RunDir;
use af_core::ledger::Record;
use af_core::record::Payload;

type Outcome = Result<(String, u8), (String, u8)>;

const DEFAULT_RECONCILE_TIMEOUT_SECS: u64 = 20;
const MAX_TIMEOUT_SECS: u64 = 3600;
const STEP_LOCK_WAIT: Duration = Duration::from_secs(5);
const SWEEP_CAP: Duration = Duration::from_secs(2);
const GUARD_MAX_RUN: Duration = Duration::from_secs(120);
const GUARD_TICK: Duration = Duration::from_secs(2);

fn line(v: &Value) -> String {
    let mut s = serde_json::to_string(v).expect("json");
    s.push('\n');
    s
}

fn saturating_deadline_secs(secs: u64) -> Instant {
    let clamped = secs.min(MAX_TIMEOUT_SECS);
    Instant::now()
        .checked_add(Duration::from_secs(clamped))
        .unwrap_or_else(|| Instant::now() + Duration::from_secs(MAX_TIMEOUT_SECS))
}

fn push_done_once(done: &mut Vec<String>, item: impl Into<String>) {
    let s = item.into();
    if !done.iter().any(|x| x == &s) {
        done.push(s);
    }
}

fn push_pending_item(pending: &mut Vec<Value>, what: impl Into<String>, why: impl Into<String>) {
    let what_s = what.into();
    let why_s = why.into();
    let entry = json!({ "what": what_s, "why": why_s });
    if !pending.contains(&entry) {
        pending.push(entry);
    }
}

fn push_pending_for_run(
    pending: &mut Vec<Value>,
    run: Option<&str>,
    what: impl Into<String>,
    why: impl Into<String>,
) {
    let what_s = what.into();
    let why_s = why.into();
    let entry = match run {
        Some(rid) => json!({ "run": rid, "what": what_s, "why": why_s }),
        None => json!({ "what": what_s, "why": why_s }),
    };
    if !pending.contains(&entry) {
        pending.push(entry);
    }
}

fn normalize_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c.as_os_str()),
        }
    }
    out
}

/// True only when `<common>/agent-flow`, `.../runs`, and `.../runs/<run>` are ALL real
/// directories (no symlinks along the chain).
fn open_run_dirfd_nofollow(common: &Path, run: &str) -> io::Result<OwnedFd> {
    if run.is_empty() || run == "." || run == ".." || run.contains('/') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid run id",
        ));
    }
    let common_fd = open(
        common,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let af_fd = openat(
        &common_fd,
        "agent-flow",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let runs_fd = openat(
        &af_fd,
        "runs",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let run_fd = openat(
        &runs_fd,
        run,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(run_fd)
}

fn run_dir_is_real_dir(common: &Path, run: &str) -> bool {
    open_run_dirfd_nofollow(common, run).is_ok()
}

fn read_regular_in_dirfd(dir_fd: &OwnedFd, name: &str, max_bytes: u64) -> io::Result<Vec<u8>> {
    let fd = openat(
        dir_fd,
        name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let st = fstat(&fd)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other(format!("{name} is not a regular file")));
    }
    let mut buf = Vec::new();
    File::from(fd).take(max_bytes + 1).read_to_end(&mut buf)?;
    if buf.len() as u64 > max_bytes {
        return Err(io::Error::other(format!("{name} exceeds size limit")));
    }
    Ok(buf)
}

// ---------------------------------------------------------------------------
// Two-way registered worktree gitdir resolution & 3-condition `index.lock`
// (CONTRACTS.md §6.2, #179 B9/B10, #180 M3/m3)
// ---------------------------------------------------------------------------

fn path_same_dir_or_norm(a: &Path, b: &Path) -> bool {
    if normalize_path(a).as_os_str().as_bytes() == normalize_path(b).as_os_str().as_bytes() {
        return true;
    }
    if let (Ok(ca), Ok(cb)) = (fs::canonicalize(a), fs::canonicalize(b))
        && ca.as_os_str().as_bytes() == cb.as_os_str().as_bytes()
    {
        return true;
    }
    if let (Ok(sa), Ok(sb)) = (rustix::fs::stat(a), rustix::fs::stat(b)) {
        return sa.st_dev == sb.st_dev && sa.st_ino == sb.st_ino;
    }
    false
}

/// Resolve a run's worktree `gitdir` STRICTLY two-way against `<common>/worktrees/<name>`:
/// 1. Open `<common>/worktrees/<name>` via `O_DIRECTORY|O_NOFOLLOW`.
/// 2. Read `<name>/gitdir` via `O_NOFOLLOW|O_NONBLOCK` and verify its parent directory matches `ws_path`.
/// 3. If `<ws_path>/.git` exists as a regular file, verify its `gitdir:` line points BACK to
///    `<common>/worktrees/<name>`.
///
/// NEVER trusts an unverified `<ws>/.git` pointing outside `<common>/worktrees/` or to leader `.git`.
fn open_registered_worktree_dirfd(common: &Path, ws_path: &Path) -> Option<(OwnedFd, PathBuf)> {
    let common_fd = open(
        common,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let wts_fd = openat(
        &common_fd,
        "worktrees",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let mut dir = Dir::read_from(&wts_fd).ok()?;
    for entry in dir.by_ref() {
        let Ok(e) = entry else { continue };
        let Ok(name) = e.file_name().to_str() else {
            continue;
        };
        if name == "." || name == ".." || name.contains('/') {
            continue;
        }
        let Ok(wt_fd) = openat(
            &wts_fd,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) else {
            continue;
        };
        let Ok(gd_bytes) = read_regular_in_dirfd(&wt_fd, "gitdir", 4096) else {
            continue;
        };
        let raw_line = gd_bytes.split(|&b| b == b'\n').next().unwrap_or(&[]);
        let raw_trimmed = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if raw_trimmed.is_empty() {
            continue;
        }
        let wt_entry_path = common.join("worktrees").join(name);
        let gd_target_raw = Path::new(OsStr::from_bytes(raw_trimmed));
        let gd_target = if gd_target_raw.is_absolute() {
            normalize_path(gd_target_raw)
        } else {
            normalize_path(&wt_entry_path.join(gd_target_raw))
        };
        let Some(registered_ws) = gd_target.parent() else {
            continue;
        };
        if !path_same_dir_or_norm(registered_ws, ws_path) {
            continue;
        }
        // Reverse check when `<ws>/.git` exists: it MUST point back to THIS `<common>/worktrees/<name>`.
        if let Ok(ws_fd) = open(
            ws_path,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) && let Ok(dot_git_bytes) = read_regular_in_dirfd(&ws_fd, ".git", 4096)
        {
            let first = dot_git_bytes.split(|&b| b == b'\n').next().unwrap_or(&[]);
            let first = first.strip_suffix(b"\r").unwrap_or(first);
            let Some(rest) = first.strip_prefix(b"gitdir:") else {
                continue;
            };
            let rest_trimmed = trim_ascii_bytes(rest);
            let back_raw = Path::new(OsStr::from_bytes(rest_trimmed));
            let back_target = if back_raw.is_absolute() {
                normalize_path(back_raw)
            } else {
                normalize_path(&ws_path.join(back_raw))
            };
            if !path_same_dir_or_norm(&back_target, &wt_entry_path) {
                continue;
            }
        }
        return Some((wt_fd, wt_entry_path));
    }
    None
}

pub(crate) fn resolve_registered_worktree_gitdir_path(
    common: &Path,
    ws_path: &Path,
) -> Option<PathBuf> {
    open_registered_worktree_dirfd(common, ws_path).map(|(_, p)| p)
}

#[cfg(any(target_os = "linux", test))]
fn trim_ascii_bytes(mut b: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = b.split_first() {
        if first.is_ascii_whitespace() {
            b = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = b.split_last() {
        if last.is_ascii_whitespace() {
            b = rest;
        } else {
            break;
        }
    }
    b
}

#[cfg(not(any(target_os = "linux", test)))]
fn trim_ascii_bytes(mut b: &[u8]) -> &[u8] {
    while let Some((&first, rest)) = b.split_first() {
        if first.is_ascii_whitespace() {
            b = rest;
        } else {
            break;
        }
    }
    while let Some((&last, rest)) = b.split_last() {
        if last.is_ascii_whitespace() {
            b = rest;
        } else {
            break;
        }
    }
    b
}

#[cfg(any(target_os = "linux", test))]
fn path_bytes_under(candidate: &Path, root: &Path) -> bool {
    let cb = normalize_path(candidate);
    let rb = normalize_path(root);
    let c = cb.as_os_str().as_bytes();
    let r = rb.as_os_str().as_bytes();
    if r.is_empty() {
        return false;
    }
    if c == r {
        return true;
    }
    let r_trimmed = r.strip_suffix(b"/").unwrap_or(r);
    c.len() > r_trimmed.len() && c.starts_with(r_trimmed) && c.get(r_trimmed.len()) == Some(&b'/')
}

#[cfg(any(target_os = "linux", test))]
fn matches_any_target(candidate: &Path, targets: &[PathBuf]) -> bool {
    targets
        .iter()
        .any(|t| !t.as_os_str().is_empty() && path_bytes_under(candidate, t))
}

#[cfg(any(target_os = "linux", test))]
fn resolve_arg_path_bytes(raw: &[u8], base_cwd: Option<&Path>) -> PathBuf {
    let p = Path::new(OsStr::from_bytes(raw));
    if p.is_absolute() {
        normalize_path(p)
    } else if let Some(cwd) = base_cwd {
        normalize_path(&cwd.join(p))
    } else {
        normalize_path(p)
    }
}

/// Evaluate raw byte argv for `-C` (chained sequentially!), `--git-dir`, `--work-tree`,
/// and effective cwd against `targets` (`ws`, `gitdir`, `leader`, and their canonical forms).
#[cfg(any(target_os = "linux", test))]
fn cmdline_bytes_reference_targets(
    args: &[&[u8]],
    initial_cwd: Option<&Path>,
    targets: &[PathBuf],
) -> bool {
    let mut effective_cwd: Option<PathBuf> = initial_cwd.map(normalize_path);
    let mut i = 1usize; // skip argv[0]
    while i < args.len() {
        let arg = args[i];
        if arg == b"-C" {
            if let Some(val) = args.get(i + 1) {
                let next_cwd = resolve_arg_path_bytes(val, effective_cwd.as_deref());
                if matches_any_target(&next_cwd, targets) {
                    return true;
                }
                effective_cwd = Some(next_cwd);
                i += 2;
                continue;
            }
        } else if let Some(val) = arg.strip_prefix(b"-C")
            && !val.is_empty()
        {
            let next_cwd = resolve_arg_path_bytes(val, effective_cwd.as_deref());
            if matches_any_target(&next_cwd, targets) {
                return true;
            }
            effective_cwd = Some(next_cwd);
        } else if arg == b"--git-dir" || arg == b"--work-tree" {
            if let Some(val) = args.get(i + 1) {
                let p = resolve_arg_path_bytes(val, effective_cwd.as_deref());
                if matches_any_target(&p, targets) {
                    return true;
                }
                i += 2;
                continue;
            }
        } else if let Some(val) = arg
            .strip_prefix(b"--git-dir=")
            .or_else(|| arg.strip_prefix(b"--work-tree="))
        {
            let p = resolve_arg_path_bytes(val, effective_cwd.as_deref());
            if matches_any_target(&p, targets) {
                return true;
            }
        } else if arg == b"--" {
            break;
        }
        i += 1;
    }
    if let Some(ref cwd) = effective_cwd
        && matches_any_target(cwd, targets)
    {
        return true;
    }
    false
}

#[cfg(any(target_os = "linux", test))]
fn environ_bytes_reference_targets(
    env_bytes: &[u8],
    cwd: Option<&Path>,
    targets: &[PathBuf],
) -> bool {
    for entry in env_bytes.split(|&b| b == 0) {
        if let Some(val) = entry
            .strip_prefix(b"GIT_DIR=")
            .or_else(|| entry.strip_prefix(b"GIT_WORK_TREE="))
        {
            if val.is_empty() {
                continue;
            }
            let p = resolve_arg_path_bytes(val, cwd);
            if matches_any_target(&p, targets) {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn is_process_gone_err(e: &io::Error) -> bool {
    matches!(e.raw_os_error(), Some(code) if code == rustix::io::Errno::NOENT.raw_os_error() || code == rustix::io::Errno::SRCH.raw_os_error())
}

/// Fail-closed CONTRACTS.md §6.2 condition (b):
/// - `Ok(true)`: an outside `git*` process is using `ws_path`, `git_dir`, or `leader`.
/// - `Ok(false)`: confirmed NO outside `git*` process references them.
/// - `Err(why)`: `/proc` or a `git*` process's `/proc/<pid>/{cwd,cmdline,environ}` could not
///   be inspected (fail-closed: caller MUST keep `index.lock`!).
pub(crate) fn outside_git_using_worktree_checked(
    leader: &Path,
    ws_path: &Path,
    git_dir: &Path,
) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        let mut targets: Vec<PathBuf> = Vec::new();
        for p in [ws_path, git_dir, leader] {
            let norm = normalize_path(p);
            if !norm.as_os_str().is_empty() {
                targets.push(norm.clone());
            }
            if let Ok(canon) = fs::canonicalize(p)
                && canon.as_os_str().as_bytes() != norm.as_os_str().as_bytes()
            {
                targets.push(canon);
            }
        }
        let entries = fs::read_dir("/proc").map_err(|e| format!("proc_unreadable:{e}"))?;
        let my_pid = std::process::id();
        for entry_res in entries {
            let entry = entry_res.map_err(|e| format!("proc_unreadable:{e}"))?;
            let fname = entry.file_name();
            let Some(name_str) = fname.to_str() else {
                continue;
            };
            let Ok(pid) = name_str.parse::<u32>() else {
                continue;
            };
            if pid == my_pid {
                continue;
            }
            let proc_dir = entry.path();
            let comm_bytes = match fs::read(proc_dir.join("comm")) {
                Ok(b) => b,
                Err(e) if is_process_gone_err(&e) => continue,
                Err(e) => return Err(format!("proc_comm_unreadable:{e}")),
            };
            let comm_trimmed = trim_ascii_bytes(&comm_bytes);
            if !comm_trimmed.starts_with(b"git") {
                continue;
            }
            let cwd = match fs::read_link(proc_dir.join("cwd")) {
                Ok(p) => Some(p),
                Err(e) if is_process_gone_err(&e) => continue,
                Err(e) => return Err(format!("proc_git_cwd_unreadable:{e}")),
            };
            if let Some(ref c) = cwd {
                if matches_any_target(c, &targets) {
                    return Ok(true);
                }
                if let Ok(canon) = fs::canonicalize(c)
                    && matches_any_target(&canon, &targets)
                {
                    return Ok(true);
                }
            }
            let cmd_bytes = match fs::read(proc_dir.join("cmdline")) {
                Ok(b) => b,
                Err(e) if is_process_gone_err(&e) => continue,
                Err(e) => return Err(format!("proc_git_cmdline_unreadable:{e}")),
            };
            let args: Vec<&[u8]> = cmd_bytes
                .split(|&b| b == 0)
                .filter(|s| !s.is_empty())
                .collect();
            if cmdline_bytes_reference_targets(&args, cwd.as_deref(), &targets) {
                return Ok(true);
            }
            let env_bytes = match fs::read(proc_dir.join("environ")) {
                Ok(b) => b,
                Err(e) if is_process_gone_err(&e) => continue,
                Err(e) => return Err(format!("proc_git_environ_unreadable:{e}")),
            };
            if environ_bytes_reference_targets(&env_bytes, cwd.as_deref(), &targets) {
                return Ok(true);
            }
        }
        Ok(false)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (leader, ws_path, git_dir);
        Ok(false)
    }
}

/// Three-condition `index.lock` removal (CONTRACTS.md §6.2):
/// (a) `grade_a_empty` (Step 2(b) empty-under-lock confirmed) OR Grade C/D `policy.stale_lock_min_age_s`
/// (b) no outside `git*` process references the worktree, registered gitdir, or leader (fail-closed!)
/// (c) `statat(AT_SYMLINK_NOFOLLOW)` matches `(dev, ino, mtime, mtime_nsec)` right before `unlinkat`.
pub fn cleanup_index_lock_3cond(
    leader: &Path,
    common: &Path,
    _rid: &str,
    records: &[Record],
    grade_a_empty: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> bool {
    let Some((_, wt_path, _, _)) = runsel::integration_ws(records) else {
        return true;
    };
    let Some((wt_dirfd, git_dir)) = open_registered_worktree_dirfd(common, &wt_path) else {
        return true;
    };
    let st1 = match statat(&wt_dirfd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("stat_failed:{e}"));
            return false;
        }
    };
    if !FileType::from_raw_mode(st1.st_mode).is_file() {
        push_pending_item(pending_out, "index_lock", "not_regular_file");
        return false;
    }

    // Condition (b): NO outside `git*` process (regardless of mtime! fail-closed on /proc error).
    match outside_git_using_worktree_checked(leader, &wt_path, &git_dir) {
        Ok(false) => {}
        Ok(true) => {
            push_pending_item(pending_out, "index_lock", "git_running_outside_scope");
            return false;
        }
        Err(why) => {
            push_pending_item(pending_out, "index_lock", why);
            return false;
        }
    }

    // Condition (a): Grade A empty-under-lock confirmed, OR Grade C/D age >= stale_lock_min_age_s.
    if !grade_a_empty {
        let min_age = records
            .iter()
            .rev()
            .find_map(|r| match &r.payload {
                Payload::PolicyPinned(p) => p.stale_lock_min_age_s,
                _ => None,
            })
            .unwrap_or(30);
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let age = now_s.saturating_sub(u64::try_from(st1.st_mtime).unwrap_or(0));
        if age < min_age {
            push_pending_item(pending_out, "index_lock", "lock_too_young_unscoped");
            return false;
        }
    }

    // Condition (c): re-stat `(dev, ino, mtime, mtime_nsec)` right before `unlinkat`.
    let st2 = match statat(&wt_dirfd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("restat_failed:{e}"));
            return false;
        }
    };
    if st2.st_dev != st1.st_dev
        || st2.st_ino != st1.st_ino
        || st2.st_mtime != st1.st_mtime
        || st2.st_mtime_nsec != st1.st_mtime_nsec
    {
        push_pending_item(pending_out, "index_lock", "index_lock_changed");
        return false;
    }

    match unlinkat(&wt_dirfd, "index.lock", AtFlags::empty()) {
        Ok(()) => {
            push_done_once(done_out, "index_lock");
            true
        }
        Err(rustix::io::Errno::NOENT) => true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("unlink_failed:{e}"));
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Step 8: Symlink-safe dirfd `stale_files` cleanup (CONTRACTS.md §6.2, #179 M11, #180 m2)
// ---------------------------------------------------------------------------

fn intent_tmp_owner_dead(name: &str) -> bool {
    let Some(rest) = name
        .strip_prefix("abort.intent.")
        .and_then(|s| s.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = rest.split('.');
    let Some(pid_s) = parts.next() else {
        return false;
    };
    let Some(start_s) = parts.next() else {
        return false;
    };
    let Ok(pid) = pid_s.parse::<u32>() else {
        return false;
    };
    let Ok(start_time) = start_s.parse::<u64>() else {
        return false;
    };
    if pid == 0 {
        return true;
    }
    if start_time == 0 {
        return !pid_exists_fallback(pid);
    }
    !af_sandbox::still_running(pid, start_time)
}

fn pid_exists_fallback(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        Path::new(&format!("/proc/{pid}")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

/// Remove dead-owner sidecar files in `<run_dir>` via pinned dirfd chain `O_NOFOLLOW`:
/// - `abort.intent.<pid>.<start>.tmp` whose owner is not `still_running`
/// - `*.owner` ONLY when `/proc/locks` succeeds AND recorded PID is NOT holding FLOCK on the
///   corresponding lock file (fail-closed on `/proc/locks` error; re-verifies `(dev, ino)` before unlink!)
/// - `guard.pid` ONLY when `inspect_guard_lock_state` is `Vacant` or `Invalid` (never while `Valid`/`Starting`/`Indeterminate`)
/// - `timer.unit` ONLY when `timer_unit_state_bounded` is `Inactive` (never on `Active`/`Indeterminate`)
pub fn cleanup_stale_files_in_run_dir(
    common: &Path,
    rid: &str,
    timer_cap: Duration,
    stop_active_timer: bool,
    done_out: &mut Vec<String>,
) -> Result<(), String> {
    let dir_fd = match open_run_dirfd_nofollow(common, rid) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("open run dir: {e}")),
    };
    let run_dir = common.join("agent-flow").join("runs").join(rid);

    let mut names: Vec<String> = Vec::new();
    let mut dir = Dir::read_from(&dir_fd).map_err(|e| format!("read run dir: {e}"))?;
    for entry in dir.by_ref() {
        let Ok(e) = entry else { continue };
        let Ok(name) = e.file_name().to_str() else {
            continue;
        };
        if name == "." || name == ".." {
            continue;
        }
        names.push(name.to_owned());
    }
    drop(dir);

    let mut removed_any = false;
    let mut first_err: Option<String> = None;
    for name in names {
        if name.starts_with("abort.intent.") && name.ends_with(".tmp") {
            if intent_tmp_owner_dead(&name) {
                match unlinkat(&dir_fd, name.as_str(), AtFlags::empty()) {
                    Ok(()) => removed_any = true,
                    Err(rustix::io::Errno::NOENT) => {}
                    Err(e) => {
                        first_err.get_or_insert_with(|| format!("unlink {name}: {e}"));
                    }
                }
            }
            continue;
        }
        if let Some(lock_name) = name.strip_suffix(".owner") {
            let Ok(st_owner_before) = statat(&dir_fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
            else {
                continue;
            };
            if !FileType::from_raw_mode(st_owner_before.st_mode).is_file() {
                continue;
            }
            let Ok(bytes) = read_regular_in_dirfd(&dir_fd, &name, 8192) else {
                continue;
            };
            let owner_pid = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v.get("pid").and_then(Value::as_u64))
                .and_then(|p| u32::try_from(p).ok());

            // Fail-closed default: KEEP unless we positively verify via `/proc/locks` that
            // the recorded PID is NOT holding FLOCK on `lock_name` (or `lock_name` is absent).
            let confirmed_stale = match openat(
                &dir_fd,
                lock_name,
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(lfd) => {
                    let lfile = File::from(lfd);
                    match lock_file_flock_holders_checked(&lfile) {
                        Ok(holders) => match owner_pid {
                            Some(pid) => !holders.contains(&pid),
                            None => holders.is_empty(),
                        },
                        Err(_) => false, // fail-closed: /proc/locks unreadable -> KEEP
                    }
                }
                Err(rustix::io::Errno::NOENT) => true,
                Err(_) => false,
            };

            if confirmed_stale {
                // Re-verify `(dev, ino)` via `statat(AT_SYMLINK_NOFOLLOW)` right before `unlinkat`.
                if let Ok(st_after) = statat(&dir_fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                    && st_after.st_dev == st_owner_before.st_dev
                    && st_after.st_ino == st_owner_before.st_ino
                {
                    match unlinkat(&dir_fd, name.as_str(), AtFlags::empty()) {
                        Ok(()) => removed_any = true,
                        Err(rustix::io::Errno::NOENT) => {}
                        Err(e) => {
                            first_err.get_or_insert_with(|| format!("unlink {name}: {e}"));
                        }
                    }
                }
            }
            continue;
        }
        if name == "guard.pid" {
            if matches!(
                inspect_guard_lock_state(&run_dir),
                GuardLockState::Vacant | GuardLockState::Invalid { .. }
            ) {
                match unlinkat(&dir_fd, "guard.pid", AtFlags::empty()) {
                    Ok(()) => removed_any = true,
                    Err(rustix::io::Errno::NOENT) => {}
                    Err(e) => {
                        first_err.get_or_insert_with(|| format!("unlink guard.pid: {e}"));
                    }
                }
            }
            continue;
        }
        if name == "timer.unit" {
            if stop_active_timer {
                stop_os_timer(common, rid);
            }
            if timer_unit_state_bounded(&run_dir, timer_cap) == TimerUnitState::Inactive {
                match unlinkat(&dir_fd, "timer.unit", AtFlags::empty()) {
                    Ok(()) => removed_any = true,
                    Err(rustix::io::Errno::NOENT) => {}
                    Err(e) => {
                        first_err.get_or_insert_with(|| format!("unlink timer.unit: {e}"));
                    }
                }
            }
        }
    }

    if removed_any {
        push_done_once(done_out, "stale_files");
    }
    if let Some(e) = first_err {
        Err(e)
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// OS Timer (systemd-run --user, CONTRACTS.md §6.6, M0 #62, #180 M4/m9, #179 B13/M15)
// ---------------------------------------------------------------------------

#[cfg(target_os = "linux")]
fn fixed_systemd_run_path() -> Option<&'static Path> {
    use std::os::unix::fs::PermissionsExt;
    for p in ["/usr/bin/systemd-run", "/bin/systemd-run"] {
        let path = Path::new(p);
        if let Ok(meta) = fs::metadata(path)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111 != 0)
        {
            return Some(path);
        }
    }
    None
}

#[cfg(any(target_os = "linux", test))]
pub fn timer_unit_name(run: &str) -> String {
    format!("afdesk-reconcile-{run}")
}

/// Validate that a `timer.unit` string belongs strictly to `run`:
/// either exact `afdesk-reconcile-<run>[.timer]` OR `afdesk-reconcile-<run>-r<1..=20>[.timer]`.
#[cfg(any(target_os = "linux", test))]
fn valid_timer_unit_for_run(raw: &str, run: &str) -> Option<String> {
    let trimmed = raw.trim();
    let base = trimmed.strip_suffix(".timer").unwrap_or(trimmed);
    let prefix = format!("afdesk-reconcile-{run}");
    if base == prefix {
        return Some(format!("{base}.timer"));
    }
    if let Some(suffix) = base.strip_prefix(&format!("{prefix}-r"))
        && let Ok(n) = suffix.parse::<u64>()
        && (1..=REARM_CAP).contains(&n)
    {
        return Some(format!("{base}.timer"));
    }
    None
}

#[cfg(target_os = "linux")]
fn spawn_systemd_timer_unit(
    systemd_run: &Path,
    unit: &str,
    abs_leader: &Path,
    abs_sr: &Path,
    abs_exe: &Path,
    run: &str,
    deadline: Instant,
) -> bool {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return false;
    }
    let _ = control::run_systemctl_bounded(
        &[
            "--user",
            "reset-failed",
            &format!("{unit}.timer"),
            &format!("{unit}.service"),
        ],
        rem.min(Duration::from_millis(200)),
    );
    let mut cmd = Command::new(systemd_run);
    control::apply_xdg_runtime_fallback(&mut cmd);
    cmd.args([
        "--user",
        "--quiet",
        "--collect",
        "--on-active=15",
        "--timer-property=AccuracySec=1s",
        "--unit",
        unit,
    ])
    .arg(format!("--working-directory={}", abs_leader.display()))
    .arg(format!(
        "--setenv=AGENT_FLOW_STATE_ROOT={}",
        abs_sr.display()
    ));
    if let Ok(home) = std::env::var("HOME")
        && !home.is_empty()
    {
        cmd.arg(format!("--setenv=HOME={home}"));
    }
    cmd.arg("--")
        .arg(abs_exe)
        .args(["reconcile", "--run", run, "--rearm"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    let wait_dl = deadline.min(Instant::now() + Duration::from_secs(2));
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) => {
                if Instant::now() >= wait_dl {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

/// Arm per-run OS timer bounded by `deadline`, carrying absolute repo working directory and
/// `AGENT_FLOW_STATE_ROOT` (CONTRACTS.md §6.6, #62, #180 M4/m9, #179 M15/B13).
/// - Initial arm (`force_rearm == false`): uses exact `afdesk-reconcile-<full-36-UUID>`.
/// - Re-arm (`force_rearm == true`): stops any existing `.timer`, tries `afdesk-reconcile-<run>`,
///   and if running inside the active `afdesk-reconcile-<run>.service` falls back to
///   `afdesk-reconcile-<run>-r<attempt>` so systemd actually schedules the next cycle!
/// - Writes `timer.unit` via dirfd atomic `O_NOFOLLOW|O_EXCL` writer; returns `true` ONLY when
///   both timer registration and `timer.unit` write succeed.
pub(crate) fn arm_os_timer_with_deadline(
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: Instant,
    force_rearm: bool,
    rearm_attempt: Option<u64>,
) -> bool {
    if seams::disabled("timer") {
        return false;
    }
    if Instant::now() >= deadline {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        if !systemd_user_timer_available() {
            return false;
        }
        let Some(systemd_run) = fixed_systemd_run_path() else {
            return false;
        };
        let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
            return false;
        };
        let run_dir = common.join("agent-flow").join("runs").join(run);
        if !force_rearm
            && timer_unit_state_bounded(
                &run_dir,
                deadline
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(300)),
            ) == TimerUnitState::Active
        {
            return true;
        }
        if force_rearm {
            stop_os_timer(common, run);
        }
        let abs_leader = normalize_path(leader);
        let state_root = af_sandbox::cgroup::read_scope_json(&run_dir)
            .ok()
            .flatten()
            .and_then(|sj| sj.state_root)
            .or_else(|| {
                af_install::state_root::state_root(&af_install::state_root::Env::from_process())
                    .ok()
            });
        let Some(sr) = state_root else {
            return false;
        };
        let abs_sr = normalize_path(&sr);
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let abs_exe = normalize_path(&exe);

        let primary_unit = timer_unit_name(run);
        let chosen_unit = if spawn_systemd_timer_unit(
            systemd_run,
            &primary_unit,
            &abs_leader,
            &abs_sr,
            &abs_exe,
            run,
            deadline,
        ) {
            primary_unit
        } else if force_rearm
            && let Some(n) = rearm_attempt
            && (1..=REARM_CAP).contains(&n)
        {
            // Running inside active `afdesk-reconcile-<run>.service`: schedule next cycle under
            // `afdesk-reconcile-<run>-r<n>` (preserving full 36-char UUID, #180 M4).
            let alt = format!("{primary_unit}-r{n}");
            if spawn_systemd_timer_unit(
                systemd_run,
                &alt,
                &abs_leader,
                &abs_sr,
                &abs_exe,
                run,
                deadline,
            ) {
                alt
            } else {
                return false;
            }
        } else {
            return false;
        };

        write_file_in_dirfd_atomic(&dir_fd, "timer.unit", format!("{chosen_unit}\n").as_bytes())
            .is_ok()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (leader, common, run, deadline, force_rearm, rearm_attempt);
        false
    }
}

/// Stop an active `.timer` unit belonging strictly to `run` (never stops `.service`, never
/// passes an arbitrary unit name to `systemctl`, #179 B13).
pub fn stop_os_timer(common: &Path, run: &str) {
    #[cfg(target_os = "linux")]
    {
        let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
            return;
        };
        let Ok(bytes) = read_regular_in_dirfd(&dir_fd, "timer.unit", 4096) else {
            return;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return;
        };
        let Some(timer_name) = valid_timer_unit_for_run(text, run) else {
            return;
        };
        let _ = control::run_systemctl_bounded(
            &["--user", "stop", &timer_name],
            Duration::from_millis(300),
        );
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (common, run);
    }
}

// ---------------------------------------------------------------------------
// Run Guard Daemon (CONTRACTS.md §6.6, #179 B12/B13/M14, #180 m11)
// ---------------------------------------------------------------------------

fn open_run_guard_lock_in_dirfd(dir_fd: &OwnedFd) -> io::Result<File> {
    let fd = openat(
        dir_fd,
        "guard.lock",
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let st = fstat(&fd)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other("guard.lock is not a regular file"));
    }
    Ok(File::from(fd))
}

/// Evict an invalid run guard (stopped `T`/`t`, in-scope, or age >= 150s) pinned to the exact
/// verified `(pid, start_time)` holding `guard.lock` (#179 B12). Never evicts `Valid` or
/// `Starting` guards!
pub fn evict_invalid_guard_if_present(common: &Path, run: &str, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return false;
    };
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let GuardLockState::Invalid { pid, start_time } = inspect_guard_lock_state(&run_dir) else {
        return false;
    };
    let Ok(lock_file) = open_run_guard_lock_in_dirfd(&dir_fd) else {
        return false;
    };
    let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
    let killed =
        control::kill_lock_holder_expected(&lock_file, pid, start_time, kill_dl).unwrap_or(false);
    if killed {
        let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
    }
    killed
}

/// Ensure a valid detached run guard daemon is running for `run` (CONTRACTS.md §6.6),
/// strictly bounded by `deadline`.
pub fn ensure_run_guard(
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: Instant,
    pass_spawner: bool,
) -> bool {
    if seams::disabled("guard") {
        return false;
    }
    if principal::is_in_scope(Some(common), Some(run)) {
        return false;
    }
    if Instant::now() >= deadline {
        return false;
    }
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return false;
    };
    let run_dir = common.join("agent-flow").join("runs").join(run);
    match inspect_guard_lock_state(&run_dir) {
        GuardLockState::Valid { .. } => return true,
        GuardLockState::Starting { .. } => {
            let wait_dl = deadline.min(Instant::now() + Duration::from_millis(500));
            while Instant::now() < wait_dl {
                if run_guard_is_valid(&run_dir) {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(15));
            }
            return run_guard_is_valid(&run_dir);
        }
        GuardLockState::Invalid { pid, start_time } => {
            if let Ok(lock_file) = open_run_guard_lock_in_dirfd(&dir_fd) {
                let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
                if control::kill_lock_holder_expected(&lock_file, pid, start_time, kill_dl)
                    .unwrap_or(false)
                {
                    let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
                } else {
                    return false;
                }
            } else {
                return false;
            }
        }
        GuardLockState::Indeterminate => return false,
        GuardLockState::Vacant => {}
    }

    if Instant::now() >= deadline {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = Command::new(exe);
    cmd.arg("reconcile")
        .arg("--internal-run-guard")
        .arg("--run")
        .arg(run);
    if pass_spawner {
        let my_pid = std::process::id();
        let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(0);
        cmd.arg("--internal-guard-spawner")
            .arg(format!("{my_pid}:{my_start}"));
    }
    cmd.current_dir(leader);
    if let Ok(Some(sj)) = af_sandbox::cgroup::read_scope_json(&run_dir)
        && let Some(sr) = sj.state_root
    {
        cmd.env("AGENT_FLOW_STATE_ROOT", sr);
    }
    if af_sandbox::spawn_detached(&mut cmd).is_err() {
        return false;
    }
    let handshake_dl = deadline.min(Instant::now() + Duration::from_millis(800));
    while Instant::now() < handshake_dl {
        if run_guard_is_valid(&run_dir) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    run_guard_is_valid(&run_dir)
}

/// Called by `af abort` ONLY right before returning converged `Ok(..., 0)`:
/// stops the run's OS timer, verifies `guard.pid` matches the live FLOCK holder of `guard.lock`
/// before signalling `SIGTERM` via `pidfd`, removes `guard.pid` and `timer.unit` via dirfd
/// `unlinkat`, and NEVER unlinks `guard.lock` (#179 B12, #180 m11).
pub fn cleanup_recovery_actors_on_converged_abort(common: &Path, run: &str) {
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return;
    };
    stop_os_timer(common, run);
    let _ = unlinkat(&dir_fd, "timer.unit", AtFlags::empty());

    let run_dir = common.join("agent-flow").join("runs").join(run);
    if let Ok(bytes) = read_regular_in_dirfd(&dir_fd, "guard.pid", 4096)
        && let Ok(meta) = serde_json::from_slice::<RunGuardPidMeta>(&bytes)
        && meta.start_time > 0
        && !meta.boot_id.is_empty()
        && meta.boot_id == current_boot_id()
        && af_sandbox::still_running(meta.pid, meta.start_time)
    {
        #[cfg(target_os = "linux")]
        if let Ok(lock_file) = open_run_guard_lock_in_dirfd(&dir_fd)
            && lock_file_flock_holders_checked(&lock_file)
                .is_ok_and(|holders| holders.contains(&meta.pid))
            && let Some(pid) = rustix::process::Pid::from_raw(meta.pid as i32)
            && let Ok(pidfd) =
                rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
            && lock_file_flock_holders_checked(&lock_file)
                .is_ok_and(|holders| holders.contains(&meta.pid))
            && af_sandbox::supervise::start_time_of(meta.pid) == Some(meta.start_time)
        {
            let _ = rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::TERM);
            let wait_dl = Instant::now() + Duration::from_millis(500);
            while Instant::now() < wait_dl && af_sandbox::still_running(meta.pid, meta.start_time) {
                std::thread::sleep(Duration::from_millis(15));
            }
        }
    }
    if matches!(
        inspect_guard_lock_state(&run_dir),
        GuardLockState::Vacant | GuardLockState::Invalid { .. }
    ) {
        let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
    }
}

fn run_internal_guard(run: &str, spawner: Option<(u32, u64)>) -> Outcome {
    struct GuardInterruptCleanup;
    impl Drop for GuardInterruptCleanup {
        fn drop(&mut self) {
            af_sandbox::interrupt_handlers(false);
        }
    }
    af_sandbox::interrupt_handlers(true);
    let _ig = GuardInterruptCleanup;

    let w = lifecycle::here()?;
    if caller_is_in_scope_fail_closed(&w.common, Some(run)).is_err() {
        return Ok((line(&json!({"guard": "in_scope_exit"})), 0));
    }
    let Ok(dir_fd) = open_run_dirfd_nofollow(&w.common, run) else {
        return Ok((line(&json!({"guard": "no_run_dir"})), 0));
    };
    let Ok(lock_file) = open_run_guard_lock_in_dirfd(&dir_fd) else {
        return Ok((line(&json!({"guard": "lock_open_failed"})), 0));
    };
    if lock_file.try_lock().is_err() {
        return Ok((line(&json!({"guard": "already_held"})), 0));
    }

    let my_pid = std::process::id();
    let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(0);
    let meta = RunGuardPidMeta {
        pid: my_pid,
        start_time: my_start,
        since_boottime_ns: boottime_ns(),
        boot_id: current_boot_id(),
    };
    if let Ok(mut bytes) = serde_json::to_vec(&meta) {
        bytes.push(b'\n');
        let _ = write_file_in_dirfd_atomic(&dir_fd, "guard.pid", &bytes);
    }
    let _ = seams::fault("guard.started");

    let started = Instant::now();
    let max_dl = started + GUARD_MAX_RUN;

    loop {
        let spawner_dead = match spawner {
            Some((spid, sstart)) if spid > 0 && sstart > 0 => {
                !af_sandbox::still_running(spid, sstart)
            }
            Some((spid, _)) if spid > 0 => !pid_exists_fallback(spid),
            _ => true,
        };
        let interrupted = af_sandbox::interrupted();

        let pass_dl = max_dl.min(Instant::now() + Duration::from_secs(12));
        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        let _ = reconcile_one_run(
            &w.leader,
            &w.common,
            run,
            false,
            pass_dl,
            true,
            &mut done_items,
            &mut pending_items,
        );
        let converged = pending_items.is_empty();

        // Exit ONLY when BOTH spawner is dead AND converged (or SIGTERM received after converged!),
        // NEVER letting SIGTERM exit an unconverged guard early (#179 M14).
        if converged && (spawner_dead || interrupted) {
            stop_os_timer(&w.common, run);
            let _ = unlinkat(&dir_fd, "timer.unit", AtFlags::empty());
            let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
            drop(lock_file);
            return Ok((line(&json!({"guard": "converged", "run": run})), 0));
        }

        if Instant::now() >= max_dl {
            let _ = arm_os_timer_with_deadline(
                &w.leader,
                &w.common,
                run,
                Instant::now() + Duration::from_secs(5),
                false,
                None,
            );
            let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
            drop(lock_file);
            return Ok((line(&json!({"guard": "handed_to_timer", "run": run})), 0));
        }

        // Sleep up to 2s between passes (waking early ONLY when spawner dies or new interrupt arrives).
        let sleep_end = max_dl.min(Instant::now() + GUARD_TICK);
        while Instant::now() < sleep_end {
            if let Some((spid, sstart)) = spawner {
                let now_dead = if sstart > 0 {
                    !af_sandbox::still_running(spid, sstart)
                } else {
                    !pid_exists_fallback(spid)
                };
                if now_dead && !spawner_dead {
                    break;
                }
            }
            if af_sandbox::interrupted() && !interrupted {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

// ---------------------------------------------------------------------------
// Verb-Entry Sweep (CONTRACTS.md §6.6, #179 M16/M17, #180 m4)
// ---------------------------------------------------------------------------

pub fn sweep_current_repo() {
    sweep_current_repo_capped_excluding(SWEEP_CAP, None);
}

#[allow(dead_code)]
pub fn sweep_current_repo_capped(max_budget: Duration) {
    sweep_current_repo_capped_excluding(max_budget, None);
}

pub fn sweep_current_repo_capped_excluding(max_budget: Duration, exclude_run: Option<&str>) {
    if seams::disabled("sweep") {
        return;
    }
    let sweep_deadline = Instant::now() + max_budget.min(SWEEP_CAP);
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let Ok(common) = af_git::common_dir(&cwd) else {
        return;
    };
    let Some(leader) = af_install::target::leader_of(&common) else {
        return;
    };
    sweep_repo_until_with_request(&leader, &common, exclude_run, None, sweep_deadline);
}

fn board_row_is_unactionable_unreadable(common: &Path, row: &Value) -> bool {
    let Some(arr) = row.get("pending").and_then(Value::as_array) else {
        return false;
    };
    let only_unreadable = !arr.is_empty()
        && arr.iter().all(|v| {
            v.as_str() == Some("ledger_unreadable")
                || v.get("what").and_then(Value::as_str) == Some("ledger_unreadable")
        });
    if !only_unreadable {
        return false;
    }
    // If `abort.intent` IS present (corrupt ledger with pending abort), it IS actionable!
    if let Some(rid) = row.get("run").and_then(Value::as_str)
        && let Ok(dir_fd) = open_run_dirfd_nofollow(common, rid)
        && statat(&dir_fd, "abort.intent", AtFlags::SYMLINK_NOFOLLOW).is_ok()
    {
        return false;
    }
    true
}

fn pending_items_only_ledger_unreadable(items: &[Value]) -> bool {
    !items.is_empty()
        && items.iter().all(|v| {
            v.as_str() == Some("ledger_unreadable")
                || v.get("what").and_then(Value::as_str) == Some("ledger_unreadable")
        })
}

pub fn sweep_repo_until(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    sweep_deadline: Instant,
) {
    sweep_repo_until_with_request(leader, common, exclude_run, None, sweep_deadline);
}

/// Out-of-scope verb-entry sweep strictly bounded by ONE shared `sweep_deadline` (<= 2s total,
/// #179 M16/M17, #180 m4): sweeps tombstoned requests AND pending runs, evicting invalid guards
/// and handing over unconverged runs to detached guards within the remaining budget.
pub(crate) fn sweep_repo_until_with_request(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    exclude_request: Option<&str>,
    sweep_deadline: Instant,
) {
    if seams::disabled("sweep") {
        return;
    }
    if Instant::now() >= sweep_deadline {
        return;
    }
    if !seams::disabled("inleaf_no_sweep") && caller_is_in_scope_fail_closed(common, None).is_err()
    {
        return;
    }

    // Reserve a small tail (250ms) inside the 2s budget for fast guard handover so total sweep
    // NEVER exceeds `sweep_deadline` even when multiple runs are stuck (#180 m4).
    let work_deadline = sweep_deadline
        .checked_sub(Duration::from_millis(250))
        .unwrap_or(sweep_deadline);

    // 1. Tombstoned requests (K7/K20 §3.5, §6.6).
    sweep_tombstoned_requests_until(leader, common, work_deadline, exclude_request);

    // 2. Runs with pending cleanup (K5 §6.6).
    let timer_cap = sweep_deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(120));
    let pending_runs = board::pending_run_cleanups_ro_filtered(leader, common, None, timer_cap);
    let mut needs_handover: Vec<String> = Vec::new();

    for row in &pending_runs {
        let Some(rid) = row["run"].as_str() else {
            continue;
        };
        if exclude_run == Some(rid)
            || !run_dir_is_real_dir(common, rid)
            || board_row_is_unactionable_unreadable(common, row)
        {
            continue;
        }
        let _ = evict_invalid_guard_if_present(common, rid, work_deadline);

        if Instant::now() >= work_deadline {
            needs_handover.push(rid.to_owned());
            continue;
        }

        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        let _ = reconcile_one_run(
            leader,
            common,
            rid,
            false,
            work_deadline,
            false,
            &mut done_items,
            &mut pending_items,
        );
        let actionable_pending =
            !pending_items.is_empty() && !pending_items_only_ledger_unreadable(&pending_items);
        if actionable_pending {
            needs_handover.push(rid.to_owned());
        }
    }

    if !needs_handover.is_empty() && !seams::disabled("sweep_handover") {
        let count = needs_handover.len() as u32;
        for rid in needs_handover {
            let rem = sweep_deadline.saturating_duration_since(Instant::now());
            if rem.is_zero() {
                let _ = ensure_run_guard(
                    leader,
                    common,
                    &rid,
                    Instant::now() + Duration::from_millis(30),
                    false,
                );
                continue;
            }
            let per_run = (rem / count.max(1)).max(Duration::from_millis(50)).min(rem);
            let _ = ensure_run_guard(leader, common, &rid, Instant::now() + per_run, false);
        }
    }
}

// ---------------------------------------------------------------------------
// Caller In-Scope Check (fail-closed across `--run` AND `--all`, #179 B4, #180 m8)
// ---------------------------------------------------------------------------

fn caller_is_in_scope_fail_closed(
    common: &Path,
    target_run: Option<&str>,
) -> Result<(), (String, u8)> {
    let state_dir =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    let target_dir = target_run.map(|r| common.join("agent-flow").join("runs").join(r));

    match control::self_in_scope_checked(target_dir.as_deref(), state_dir.as_deref(), None) {
        Ok(false) => {}
        Ok(true) => {
            return Err((
                "in_scope: reconcile must be called outside worker/run scope".to_owned(),
                2,
            ));
        }
        Err(why) => {
            return Err((format!("in_scope: cannot confirm outside scope: {why}"), 2));
        }
    }
    if principal::is_in_scope(Some(common), target_run) {
        return Err((
            "in_scope: reconcile must be called outside worker/run scope".to_owned(),
            2,
        ));
    }
    // For `--all` (no specific target run), also check every pinned run's `scope.json` fail-closed.
    if target_run.is_none()
        && let Ok(entries) = fs::read_dir(common.join("agent-flow").join("runs"))
    {
        for entry in entries.flatten() {
            if !entry.file_type().is_ok_and(|t| t.is_dir()) {
                continue;
            }
            let rd = entry.path();
            if rd.join("scope.json").exists() {
                match control::self_in_scope_checked(Some(&rd), state_dir.as_deref(), None) {
                    Ok(false) => {}
                    Ok(true) => {
                        return Err((
                            "in_scope: reconcile must be called outside worker/run scope"
                                .to_owned(),
                            2,
                        ));
                    }
                    Err(why) => {
                        return Err((
                            format!("in_scope: pinned run scope.json unreadable: {why}"),
                            2,
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Core per-run reconcile engine (CONTRACTS.md §6.1–§6.3)
// ---------------------------------------------------------------------------

fn run_has_any_verify_or_cache(common: &Path, rid: &str, pinned_sr: Option<&Path>) -> bool {
    scope::has_residual_verify_or_cache(common, rid, pinned_sr)
}

fn run_has_any_receipts(common: &Path, rid: &str) -> bool {
    let scope_dir = common
        .join("agent-flow")
        .join("runs")
        .join(rid)
        .join("scope");
    fs::read_dir(&scope_dir)
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .any(|e| e.file_name().to_str().is_some_and(|n| n.ends_with(".json")))
}

/// Inspect leaf owner liveness fail-closed: returns `Err` on receipt read I/O error rather
/// than silently treating an unreadable receipt as a dead owner (#179 M8).
fn leaf_owner_alive_checked(
    common: &Path,
    rid: &str,
    leaf: &af_sandbox::cgroup::Leaf,
) -> Result<bool, String> {
    let leaf_name = leaf.name();
    match scope::read_receipt_checked(common, rid, leaf_name) {
        Ok(Some(receipt)) => Ok(scope::receipt_supervisor_alive(&receipt)
            && control::pid_is_alive_not_stopped(
                receipt.supervisor.pid,
                Some(receipt.supervisor.start_time),
                Some(&receipt.boot_id),
            )),
        Ok(None) => {
            if let Some(pid_str) = leaf_name.strip_prefix("control-")
                && let Ok(pid) = pid_str.parse::<u32>()
            {
                let members = leaf
                    .members()
                    .map_err(|e| format!("leaf_members:{leaf_name}:{e}"))?;
                return Ok(
                    control::pid_is_alive_not_stopped(pid, None, None) && members.contains(&pid)
                );
            }
            Ok(false)
        }
        Err(e) => Err(format!("receipt_read:{leaf_name}:{e}")),
    }
}

/// Reconcile a single run `rid` per CONTRACTS.md §6.1–§6.2.
/// Returns the final authoritative `desired` state (`aborted`, `done`, `live`, or `unknown`).
#[allow(clippy::too_many_arguments)]
pub(crate) fn reconcile_one_run(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    dl: Instant,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(rid);

    // Step 1: initial unlocked observation of ledger + abort.intent + aborted.json.
    let dir_fd = match open_run_dirfd_nofollow(common, rid) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            push_pending_item(pending_out, "ledger_unreadable", "run_not_found");
            return "unknown";
        }
        Err(e) => {
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("open_run_dir:{e}"),
            );
            return "unknown";
        }
    };
    let has_intent = match statat(&dir_fd, "abort.intent", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => true,
        Err(rustix::io::Errno::NOENT) => false,
        Err(e) => {
            push_pending_item(pending_out, "intent_durability", format!("stat_intent:{e}"));
            return "unknown";
        }
    };
    let has_aborted_marker = match statat(&dir_fd, "aborted.json", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => true,
        Err(rustix::io::Errno::NOENT) => false,
        Err(e) => {
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("stat_aborted:{e}"),
            );
            return "unknown";
        }
    };
    let ledger_bytes_res = read_run_ledger_checked(common, rid);
    let mut ledger_err_msg: Option<String> = None;
    let initial_desired: &'static str = if has_aborted_marker {
        "aborted"
    } else {
        match &ledger_bytes_res {
            Ok(Some(bytes)) => {
                let read = af_core::read(bytes, rid);
                if read.error.is_some() {
                    ledger_err_msg = Some("corrupt_ledger".to_owned());
                    if has_intent { "aborted" } else { "unknown" }
                } else if read
                    .ledger
                    .records
                    .iter()
                    .any(|r| matches!(r.payload, Payload::RunAborted(_)))
                {
                    "aborted"
                } else if read
                    .ledger
                    .records
                    .iter()
                    .any(|r| matches!(r.payload, Payload::RunDone(_)))
                {
                    "done"
                } else if has_intent {
                    "aborted"
                } else {
                    "live"
                }
            }
            Ok(None) => {
                if has_intent {
                    "aborted"
                } else {
                    "unknown"
                }
            }
            Err(why) => {
                ledger_err_msg = Some(why.clone());
                if has_intent { "aborted" } else { "unknown" }
            }
        }
    };

    // Snapshot initial leaf deadness BEFORE acquiring lock (used for `relock_recheck` on live/done).
    let initial_dead_leaves = snapshot_dead_leaves_ro(common, rid);

    if let Err((msg, _)) = seams::fault("reconcile.read") {
        push_pending_item(pending_out, "ledger_unreadable", msg);
        return initial_desired;
    }

    match initial_desired {
        "aborted" => {
            reconcile_aborted(leader, common, rid, dl, from_guard, done_out, pending_out);
            "aborted"
        }
        "done" => reconcile_done(
            leader,
            common,
            rid,
            end_workers,
            &initial_dead_leaves,
            dl,
            done_out,
            pending_out,
        ),
        "live" => reconcile_live(common, rid, &initial_dead_leaves, dl, done_out, pending_out),
        _ => {
            if let Some(why) = ledger_err_msg {
                push_pending_item(pending_out, "ledger_unreadable", why);
            } else if !run_dir.join("ledger.jsonl").exists() && !has_intent && !has_aborted_marker {
                push_pending_item(pending_out, "ledger_unreadable", "missing_genesis");
            }
            let _ = cleanup_stale_files_in_run_dir(
                common,
                rid,
                dl.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(200)),
                false,
                done_out,
            );
            "unknown"
        }
    }
}

/// Snapshot leaf names whose owners appear dead before lock acquisition (for `relock_recheck`).
fn snapshot_dead_leaves_ro(common: &Path, rid: &str) -> BTreeSet<String> {
    let mut dead = BTreeSet::new();
    if let RunScopeLookup::Active { scope: sc, .. } = scope::lookup_run_scope(common, rid)
        && let Ok(leaves) = sc.leaves()
    {
        for leaf in leaves {
            if matches!(leaf_owner_alive_checked(common, rid, &leaf), Ok(false)) {
                dead.insert(leaf.name().to_owned());
            }
        }
    }
    dead
}

/// CONTRACTS.md §6.2 `aborted` reconciliation (steps 0–8).
fn reconcile_aborted(
    leader: &Path,
    common: &Path,
    rid: &str,
    dl: Instant,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    // Step 0: if `abort.intent` exists, fsync run_dir (durability).
    if let Ok(dir_fd) = open_run_dirfd_nofollow(common, rid)
        && statat(&dir_fd, "abort.intent", AtFlags::SYMLINK_NOFOLLOW).is_ok()
        && let Err(e) = fsync(&dir_fd)
    {
        push_pending_item(pending_out, "intent_durability", format!("fsync:{e}"));
    }

    // Step 1: lockless `cgroup.kill` & wait `populated 0` (skipped when `pre_record_kill` disabled).
    let mut prelock_scope_empty = true;
    if !seams::disabled("pre_record_kill") {
        match scope::lookup_run_scope(common, rid) {
            RunScopeLookup::Active { scope: pre_sc, .. } => {
                let leaf_names: Vec<String> = pre_sc
                    .leaves()
                    .unwrap_or_default()
                    .into_iter()
                    .map(|l| l.name().to_owned())
                    .collect();
                let had_members = pre_sc.populated().unwrap_or(true);
                let _ = pre_sc.freeze_nowait();
                let kill_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                let ok = scope::kill_scope(&pre_sc, common, rid, kill_dl).unwrap_or(false);
                if ok && had_members {
                    for lname in &leaf_names {
                        push_done_once(done_out, format!("leaf:{lname}"));
                    }
                }
                if !ok {
                    prelock_scope_empty = false;
                }
                if let Err((msg, _)) = seams::fault("reconcile.killed") {
                    push_pending_item(pending_out, "rmdir", msg);
                    return;
                }
            }
            RunScopeLookup::Error(why) => {
                push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
                prelock_scope_empty = false;
            }
            RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
        }
    }

    // Bounded managed stop (NEVER unbounded `managed::abort_stop`, #179 M16).
    crate::managed::abort_stop_until(rid, dl);

    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("open_run:{e}"));
            let _ = cleanup_stale_files_in_run_dir(
                common,
                rid,
                dl.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(200)),
                false,
                done_out,
            );
            return;
        }
    };

    // Step 2: acquire `run.lock` (5s + §6.5(a)(b) holder kill + 5s, bounded by `dl`).
    let lock_wait = dl
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    let lock = match dir.lock_timeout_or_kill_holder(lock_wait, dl) {
        Ok(lock) => lock,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            if seams::disabled("empty_under_lock") && prelock_scope_empty {
                let sl = scope::lookup_run_scope(common, rid);
                let _ =
                    scope::remove_run_verify_and_caches(common, rid, sl.pinned_state_root(), &[]);
                let _ = scope::remove_all_receipts_checked(common, rid);
                if let RunScopeLookup::Active { scope: sc, .. } = &sl {
                    let _ = sc.remove();
                }
                return;
            }
            push_pending_item(pending_out, "lock_holder", "run_lock_held");
            // §6.2: when lock fails skip ONLY steps 3–7; STILL run step 8 (`stale_files`, #180 m5)!
            if let Err(se) = cleanup_stale_files_in_run_dir(
                common,
                rid,
                dl.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(200)),
                false,
                done_out,
            ) {
                push_pending_item(pending_out, "stale_files", se);
            }
            return;
        }
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            let _ = cleanup_stale_files_in_run_dir(
                common,
                rid,
                dl.saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(200)),
                false,
                done_out,
            );
            return;
        }
    };

    // Under `run.lock`: authoritative scope lookup & ledger/intent inspection.
    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);

    let has_intent_locked = match dir.has_checked("abort.intent") {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "intent_durability",
                format!("intent_check:{e}"),
            );
            return;
        }
    };
    let has_aborted_marker_locked = match dir.has_checked("aborted.json") {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("aborted_check:{e}"),
            );
            return;
        }
    };

    // Fail-closed initialization (#180 m6): only set `true` once terminal state is verified/written.
    let mut promoted_or_ended = false;
    let mut intent_still_pending = false;
    let mut ledger_records: Vec<Record> = Vec::new();

    match dir.ledger_not_regular() {
        Ok(Some(unreadable_kind)) => {
            if has_aborted_marker_locked {
                promoted_or_ended = true;
            } else if has_intent_locked {
                let freeze_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                match scope::confirm_frozen_for_abort(&scope_lookup, common, rid, freeze_dl) {
                    Ok(true) => {
                        // Unified `aborted.json` marker matching `lifecycle::abort_unreadable_ledger` (#179 M8).
                        let ts = crate::now_rfc3339();
                        let marker = json!({
                            "run": rid,
                            "ts": ts,
                            "last_valid_hash": Value::Null,
                            "valid_records": 0,
                            "kind": "corrupt",
                            "corrupt": true,
                            "archive": Value::Null,
                            "sealed": Value::Null,
                            "unreadable": unreadable_kind,
                        });
                        if let Err(e) =
                            dir.write_sidecar(&lock, "aborted.json", line(&marker).as_bytes())
                        {
                            push_pending_item(pending_out, "promote", format!("aborted_json:{e}"));
                            intent_still_pending = true;
                        } else {
                            promoted_or_ended = true;
                            push_done_once(done_out, "promote");
                            let _ = seams::fault("reconcile.promoted");
                        }
                    }
                    Ok(false) => {
                        push_pending_item(pending_out, "promote", "freeze_timeout");
                        intent_still_pending = true;
                    }
                    Err((msg, _)) => {
                        push_pending_item(pending_out, "promote", msg);
                        intent_still_pending = true;
                    }
                }
            } else {
                push_pending_item(
                    pending_out,
                    "ledger_unreadable",
                    format!("non_regular:{unreadable_kind}"),
                );
            }
        }
        Ok(None) => match dir.read_ledger() {
            Ok(bytes) => {
                if has_aborted_marker_locked {
                    // `aborted.json` takes precedence over `run.done` consistently (#179 M6).
                    promoted_or_ended = true;
                    let read = af_core::read(&bytes, rid);
                    if read.error.is_none() {
                        ledger_records = read.ledger.records;
                    }
                } else if bytes.is_empty() {
                    if has_intent_locked {
                        let freeze_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                        match scope::confirm_frozen_for_abort(&scope_lookup, common, rid, freeze_dl)
                        {
                            Ok(true) => {
                                let read = af_core::read(&bytes, rid);
                                if let Err(e) = lifecycle::seal_and_write_corrupt_aborted_marker(
                                    common, rid, &dir, &lock, &bytes, &read,
                                ) {
                                    push_pending_item(pending_out, "promote", e);
                                    intent_still_pending = true;
                                } else {
                                    promoted_or_ended = true;
                                    push_done_once(done_out, "promote");
                                    let _ = seams::fault("reconcile.promoted");
                                }
                            }
                            Ok(false) => {
                                push_pending_item(pending_out, "promote", "freeze_timeout");
                                intent_still_pending = true;
                            }
                            Err((msg, _)) => {
                                push_pending_item(pending_out, "promote", msg);
                                intent_still_pending = true;
                            }
                        }
                    } else {
                        push_pending_item(pending_out, "ledger_unreadable", "empty_ledger");
                    }
                } else {
                    let read = af_core::read(&bytes, rid);
                    if read.error.is_some() {
                        if has_intent_locked {
                            let freeze_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                            match scope::confirm_frozen_for_abort(
                                &scope_lookup,
                                common,
                                rid,
                                freeze_dl,
                            ) {
                                Ok(true) => {
                                    if let Err(e) = lifecycle::seal_and_write_corrupt_aborted_marker(
                                        common, rid, &dir, &lock, &bytes, &read,
                                    ) {
                                        push_pending_item(pending_out, "promote", e);
                                        intent_still_pending = true;
                                    } else {
                                        promoted_or_ended = true;
                                        push_done_once(done_out, "promote");
                                        let _ = seams::fault("reconcile.promoted");
                                    }
                                }
                                Ok(false) => {
                                    push_pending_item(pending_out, "promote", "freeze_timeout");
                                    intent_still_pending = true;
                                }
                                Err((msg, _)) => {
                                    push_pending_item(pending_out, "promote", msg);
                                    intent_still_pending = true;
                                }
                            }
                        } else {
                            push_pending_item(pending_out, "ledger_unreadable", "corrupt_ledger");
                        }
                    } else {
                        let already_aborted = read
                            .ledger
                            .records
                            .iter()
                            .any(|r| matches!(r.payload, Payload::RunAborted(_)));
                        let already_done = read
                            .ledger
                            .records
                            .iter()
                            .any(|r| matches!(r.payload, Payload::RunDone(_)));
                        ledger_records = read.ledger.records.clone();
                        if already_aborted {
                            promoted_or_ended = true;
                        } else if already_done {
                            // `run.done` won the race: drop lock and finish `done` convergence.
                            drop(lock);
                            let empty_set = BTreeSet::new();
                            let _ = reconcile_done(
                                leader,
                                common,
                                rid,
                                false,
                                &empty_set,
                                dl,
                                done_out,
                                pending_out,
                            );
                            return;
                        } else if has_intent_locked {
                            if from_guard && let Err((msg, _)) = seams::fault("guard.promoting") {
                                drop(lock);
                                push_pending_item(pending_out, "promote", msg);
                                return;
                            }
                            let cause_str = match scope::read_abort_intent(common, rid)
                                .ok()
                                .flatten()
                                .map(|i| i.cause)
                                .unwrap_or(af_core::record::AbortCause::User)
                            {
                                af_core::record::AbortCause::Hold => "hold",
                                af_core::record::AbortCause::User => "user",
                            };
                            let freeze_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                            match scope::confirm_frozen_for_abort(
                                &scope_lookup,
                                common,
                                rid,
                                freeze_dl,
                            ) {
                                Ok(true) => {
                                    let p = principal::of_run_scoped(
                                        Some(common),
                                        Some(rid),
                                        &ledger_records,
                                    );
                                    let actor = json!({"kind": "controller", "user": {"uid": rustix::process::getuid().as_raw()}});
                                    let payload = json!({
                                        "authorized_by": p.authorized_by(),
                                        "recorded_by": {"kind": "controller"},
                                        "cause": cause_str,
                                        "via": "promotion",
                                    });
                                    let mut rec = crate::start::record(
                                        "run.aborted",
                                        payload,
                                        actor,
                                        None,
                                        None,
                                    );
                                    rec.insert("run".into(), json!(rid));
                                    match dir.append_locked(&lock, rec, read.ledger.tail_hash()) {
                                        Ok(_) => {
                                            promoted_or_ended = true;
                                            push_done_once(done_out, "promote");
                                            if let Err((msg, _)) =
                                                seams::fault("reconcile.promoted")
                                            {
                                                drop(lock);
                                                push_pending_item(pending_out, "promote", msg);
                                                return;
                                            }
                                        }
                                        Err(crate::store::AppendError::Conflict)
                                        | Err(crate::store::AppendError::AbortedIntent) => {
                                            push_pending_item(
                                                pending_out,
                                                "promote",
                                                "append_conflict",
                                            );
                                            intent_still_pending = true;
                                        }
                                        Err(crate::store::AppendError::Io(e)) => {
                                            push_pending_item(
                                                pending_out,
                                                "promote",
                                                format!("append_io:{e}"),
                                            );
                                            intent_still_pending = true;
                                        }
                                    }
                                }
                                Ok(false) => {
                                    push_pending_item(pending_out, "promote", "freeze_timeout");
                                    intent_still_pending = true;
                                }
                                Err((msg, _)) => {
                                    push_pending_item(pending_out, "promote", msg);
                                    intent_still_pending = true;
                                }
                            }
                        } else {
                            push_pending_item(pending_out, "promote", "not_aborted");
                        }
                    }
                }
            }
            Err(e) => {
                push_pending_item(pending_out, "ledger_unreadable", format!("io:{e}"));
                intent_still_pending = has_intent_locked;
            }
        },
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("stat:{e}"));
            intent_still_pending = has_intent_locked;
        }
    }

    // Step 2(b): confirm `populated 0` strictly under `run.lock` (CONTRACTS.md §6.2(2)(b)).
    let empty_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
    let (empty_ok, leaf_items) =
        scope::confirm_empty_under_lock(&scope_lookup, common, rid, empty_dl);
    for li in leaf_items {
        push_pending_item(pending_out, li, "scope_not_empty");
    }
    if empty_ok && let Err((msg, _)) = seams::fault("reconcile.emptied") {
        drop(lock);
        push_pending_item(pending_out, "rmdir", msg);
        return;
    }

    // Step 2(c): release claim under lock ONLY when terminal AND empty confirmed.
    if promoted_or_ended && empty_ok && !intent_still_pending && claim::exists(leader, rid) {
        match claim::release(leader, rid) {
            Ok(_) => {
                push_done_once(done_out, "claim");
                if let Err((msg, _)) = seams::fault("reconcile.claim") {
                    drop(lock);
                    push_pending_item(pending_out, "claim", msg);
                    return;
                }
            }
            Err(e) => {
                push_pending_item(pending_out, "claim", format!("{e}"));
            }
        }
    }

    let mut budget_orphans_ok = true;
    if promoted_or_ended
        && empty_ok
        && !ledger_records.is_empty()
        && let Err(e) = crate::review::end_budget_orphans(
            &dir,
            common,
            &lock,
            &ledger_records,
            rid,
            "abort",
            empty_ok,
        )
    {
        budget_orphans_ok = false;
        push_pending_item(pending_out, "verify_dir", e.0);
    }

    drop(lock);

    // Steps 3–7 run STRICTLY ONLY AFTER Step 2(b) confirmed empty under lock AND promotion succeeded!
    if promoted_or_ended && empty_ok && budget_orphans_ok && !intent_still_pending {
        // Step 3: verify dirs, run caches, and scope receipts.
        let had_verify = run_has_any_verify_or_cache(common, rid, pinned_sr.as_deref());
        let verify_res = if matches!(scope_lookup, RunScopeLookup::Unscoped)
            && ledger_records.is_empty()
        {
            scope::remove_run_caches_only(common, rid, pinned_sr.as_deref())
        } else {
            scope::remove_run_verify_and_caches(common, rid, pinned_sr.as_deref(), &ledger_records)
        };
        if let Err(e) = verify_res {
            push_pending_item(pending_out, "verify_dir", format!("{e}"));
        } else if had_verify {
            push_done_once(done_out, "verify_dir");
        }

        let had_receipts = run_has_any_receipts(common, rid);
        if let Err(e) = scope::remove_all_receipts_checked(common, rid) {
            push_pending_item(pending_out, "receipt", format!("{e}"));
        } else if had_receipts {
            push_done_once(done_out, "receipt");
        }

        // Step 5: start journal rollback/close (keep journal open if `left` non-empty, #179 M6).
        if journal::exists(common, rid) {
            if let Some(ctl) = lifecycle::ctl(common) {
                match journal::rollback_request(&ctl, leader, common, rid, dl) {
                    Ok(undone) => {
                        if !undone.committed && !undone.left.is_empty() {
                            push_pending_item(pending_out, "start_journal", undone.left.join("; "));
                        } else {
                            push_done_once(done_out, "start_journal");
                        }
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "start_journal", e);
                    }
                }
            } else if let Err(e) = journal::close_committed(common, rid) {
                push_pending_item(pending_out, "start_journal", format!("{e}"));
            } else {
                push_done_once(done_out, "start_journal");
            }
        }

        // Step 6: 3-condition `index.lock` cleanup.
        let grade_a_empty = !matches!(scope_lookup, RunScopeLookup::Unscoped);
        let _ = cleanup_index_lock_3cond(
            leader,
            common,
            rid,
            &ledger_records,
            grade_a_empty,
            done_out,
            pending_out,
        );
        if let Err((msg, _)) = seams::fault("reconcile.residue") {
            push_pending_item(pending_out, "index_lock", msg);
            return;
        }

        // Step 7: rmdir empty leaves & run scope.
        if let RunScopeLookup::Active { scope: sc, .. } = &scope_lookup {
            match sc.remove() {
                Ok(true) => {
                    push_done_once(done_out, "rmdir");
                    if let Err((msg, _)) = seams::fault("reconcile.rmdir") {
                        push_pending_item(pending_out, "rmdir", msg);
                        return;
                    }
                }
                Ok(false) => {
                    push_pending_item(pending_out, "rmdir", "scope_not_empty");
                }
                Err(e) => {
                    push_pending_item(pending_out, "rmdir", format!("{e}"));
                }
            }
        }
    }

    // Step 8: stale sidecar cleanup (runs even if steps 3–7 were skipped; stops timer ONLY when converged!).
    let stop_timer = pending_out.is_empty() && promoted_or_ended && empty_ok;
    let timer_cap = dl
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(250));
    if let Err(e) = cleanup_stale_files_in_run_dir(common, rid, timer_cap, stop_timer, done_out) {
        push_pending_item(pending_out, "stale_files", e);
    }
}

/// CONTRACTS.md §6.1 `done` reconciliation:
/// - Acquires `run.lock` with `allow_wait_kill = false` (§6.5(c)(d) ONLY — never kills healthy holders!).
/// - Re-checks `desired` (`aborted.json` checked before `run.done`) and `supervisor_alive` under lock.
/// - Keeps `abort.intent` intact per CONTRACTS.md §2.4(2).
/// - When `abort.intent` or `--end-workers`: ends all leaves and runs §6.2 steps 3 -> 5 -> 6 -> 7 -> 8
///   in exact order, preserving prior `pending` before stopping timer.
#[allow(clippy::too_many_arguments)]
fn reconcile_done(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    initial_dead_leaves: &BTreeSet<String>,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("open_run:{e}"));
            return "unknown";
        }
    };
    let lock_wait = dl
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    let lock = match dir.lock_timeout_with_policy(lock_wait, dl, false) {
        Ok(l) => l,
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return "done";
        }
    };

    // Re-read authoritative state under `run.lock` (`relock_recheck`, #179 M5).
    let has_aborted_marker = match dir.has_checked("aborted.json") {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("aborted_check:{e}"),
            );
            return "unknown";
        }
    };
    if has_aborted_marker {
        drop(lock);
        return "aborted";
    }
    let has_intent = match dir.has_checked("abort.intent") {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "intent_durability",
                format!("intent_check:{e}"),
            );
            return "done";
        }
    };
    let bytes = match dir.read_ledger() {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(pending_out, "ledger_unreadable", format!("io:{e}"));
            return "unknown";
        }
    };
    let read = af_core::read(&bytes, rid);
    if read.error.is_some() {
        drop(lock);
        push_pending_item(pending_out, "ledger_unreadable", "corrupt_ledger");
        return "unknown";
    }
    if read
        .ledger
        .records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunAborted(_)))
    {
        drop(lock);
        return "aborted";
    }
    if !read
        .ledger
        .records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunDone(_)))
    {
        drop(lock);
        return if has_intent { "aborted" } else { "live" };
    }
    let records = read.ledger.records;
    let force_all = end_workers || has_intent;

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);

    let mut all_leaves_gone = true;
    match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            match sc.frozen() {
                Ok(true) => {
                    if sc.thaw().is_ok() {
                        push_done_once(done_out, "thaw");
                    } else {
                        push_pending_item(pending_out, "thaw", "thaw_failed");
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    push_pending_item(pending_out, "thaw", format!("frozen_read:{e}"));
                }
            }
            match sc.leaves() {
                Ok(leaves) => {
                    for leaf in leaves {
                        let lname = leaf.name().to_owned();
                        let is_aux = board::is_aux_leaf(&lname);
                        let owner_alive = match leaf_owner_alive_checked(common, rid, &leaf) {
                            Ok(v) => v,
                            Err(e) => {
                                push_pending_item(pending_out, format!("leaf:{lname}"), e);
                                all_leaves_gone = false;
                                continue;
                            }
                        };
                        let was_dead_initially = initial_dead_leaves.contains(&lname);
                        let kill_this = force_all
                            || is_aux
                            || (!owner_alive
                                && (was_dead_initially || seams::disabled("relock_recheck")));
                        if !kill_this {
                            all_leaves_gone = false;
                            continue;
                        }
                        let wait_dl = dl.min(Instant::now() + Duration::from_secs(3));
                        if leaf.kill(wait_dl).unwrap_or(false) {
                            if leaf.remove().is_ok() {
                                push_done_once(done_out, format!("leaf:{lname}"));
                                if let Err(e) = scope::remove_receipt_checked(common, rid, &lname) {
                                    push_pending_item(pending_out, "receipt", format!("{e}"));
                                }
                            } else {
                                all_leaves_gone = false;
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    "rmdir_failed",
                                );
                            }
                        } else {
                            all_leaves_gone = false;
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                "wait_empty_timeout",
                            );
                        }
                    }
                }
                Err(e) => {
                    all_leaves_gone = false;
                    push_pending_item(pending_out, "rmdir", format!("leaves_read:{e}"));
                }
            }
        }
        RunScopeLookup::Error(why) => {
            all_leaves_gone = false;
            push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
    }

    drop(lock);

    // When `force_all` (`abort.intent` or `--end-workers`) and all leaves are gone:
    // run §6.2 steps 3 -> 5 -> 6 -> 7 -> 8 in strict order, keeping `abort.intent` intact (§2.4(2))!
    if force_all && all_leaves_gone {
        let had_verify = run_has_any_verify_or_cache(common, rid, pinned_sr.as_deref());
        if let Err(e) =
            scope::remove_run_verify_and_caches(common, rid, pinned_sr.as_deref(), &records)
        {
            push_pending_item(pending_out, "verify_dir", format!("{e}"));
        } else if had_verify {
            push_done_once(done_out, "verify_dir");
        }

        let had_receipts = run_has_any_receipts(common, rid);
        if let Err(e) = scope::remove_all_receipts_checked(common, rid) {
            push_pending_item(pending_out, "receipt", format!("{e}"));
        } else if had_receipts {
            push_done_once(done_out, "receipt");
        }

        if journal::exists(common, rid) {
            if let Some(ctl) = lifecycle::ctl(common) {
                match journal::rollback_request(&ctl, leader, common, rid, dl) {
                    Ok(undone) => {
                        if !undone.committed && !undone.left.is_empty() {
                            push_pending_item(pending_out, "start_journal", undone.left.join("; "));
                        } else {
                            push_done_once(done_out, "start_journal");
                        }
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "start_journal", e);
                    }
                }
            } else if let Err(e) = journal::close_committed(common, rid) {
                push_pending_item(pending_out, "start_journal", format!("{e}"));
            } else {
                push_done_once(done_out, "start_journal");
            }
        }

        let grade_a_empty = !matches!(scope_lookup, RunScopeLookup::Unscoped);
        let _ = cleanup_index_lock_3cond(
            leader,
            common,
            rid,
            &records,
            grade_a_empty,
            done_out,
            pending_out,
        );

        // Step 7: rmdir empty scope AFTER steps 3, 5, 6 (#179 M7).
        if let RunScopeLookup::Active { scope: sc, .. } = &scope_lookup {
            match sc.remove() {
                Ok(true) => push_done_once(done_out, "rmdir"),
                Ok(false) => push_pending_item(pending_out, "rmdir", "scope_not_empty"),
                Err(e) => push_pending_item(pending_out, "rmdir", format!("{e}")),
            }
        }
    }

    // Step 8: stale files (stop active timer ONLY when no pending items remain!).
    let stop_timer = pending_out.is_empty();
    let timer_cap = dl
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(250));
    if let Err(e) = cleanup_stale_files_in_run_dir(common, rid, timer_cap, stop_timer, done_out) {
        push_pending_item(pending_out, "stale_files", e);
    }

    "done"
}

/// CONTRACTS.md §6.1 `live` reconciliation:
/// - Acquires `run.lock` with `allow_wait_kill = false` (§6.5(c)(d) ONLY — never kills healthy holders!).
/// - Re-reads `desired`, `abort.intent`, and leaf `supervisor_alive` strictly under `run.lock`.
/// - Only kills leaves that were dead BOTH in the pre-lock snapshot AND under lock (unless
///   `AF_TEST_DISABLE=relock_recheck`).
/// - Re-checks `abort.intent` immediately before `thaw()`.
/// - Cleans dead-aux verify/cache STRICTLY INSIDE `run.lock` (never after `drop(lock)`, #179 B1, #180 M2).
fn reconcile_live(
    common: &Path,
    rid: &str,
    initial_dead_leaves: &BTreeSet<String>,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("open_run:{e}"));
            return "unknown";
        }
    };
    let lock_wait = dl
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    let lock = match dir.lock_timeout_with_policy(lock_wait, dl, false) {
        Ok(l) => l,
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return "live";
        }
    };

    let relock_disabled = seams::disabled("relock_recheck");
    let mut records: Vec<Record> = Vec::new();
    if !relock_disabled {
        match dir.has_checked("aborted.json") {
            Ok(true) => {
                drop(lock);
                return "aborted";
            }
            Ok(false) => {}
            Err(e) => {
                drop(lock);
                push_pending_item(
                    pending_out,
                    "ledger_unreadable",
                    format!("aborted_check:{e}"),
                );
                return "unknown";
            }
        }
        match dir.has_checked("abort.intent") {
            Ok(true) => {
                drop(lock);
                return "aborted";
            }
            Ok(false) => {}
            Err(e) => {
                drop(lock);
                push_pending_item(
                    pending_out,
                    "intent_durability",
                    format!("intent_check:{e}"),
                );
                return "unknown";
            }
        }
        match dir.read_ledger() {
            Ok(bytes) => {
                let read = af_core::read(&bytes, rid);
                if read.error.is_some() {
                    drop(lock);
                    push_pending_item(pending_out, "ledger_unreadable", "corrupt_ledger");
                    return "unknown";
                }
                if read
                    .ledger
                    .records
                    .iter()
                    .any(|r| matches!(r.payload, Payload::RunAborted(_)))
                {
                    drop(lock);
                    return "aborted";
                }
                if read
                    .ledger
                    .records
                    .iter()
                    .any(|r| matches!(r.payload, Payload::RunDone(_)))
                {
                    drop(lock);
                    return "done";
                }
                records = read.ledger.records;
            }
            Err(e) => {
                drop(lock);
                push_pending_item(pending_out, "ledger_unreadable", format!("io:{e}"));
                return "unknown";
            }
        }
    }

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);

    match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            // (a) Thaw unrecorded freeze — re-check `abort.intent` right before `thaw()` so an
            // intent published concurrently via `commit.gate` is NEVER thawed (#179 M5).
            match sc.frozen() {
                Ok(true) => {
                    if !relock_disabled && dir.has_checked("abort.intent").unwrap_or(true) {
                        drop(lock);
                        return "aborted";
                    }
                    if sc.thaw().is_ok() {
                        push_done_once(done_out, "thaw");
                    } else {
                        push_pending_item(pending_out, "thaw", "thaw_failed");
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    push_pending_item(pending_out, "thaw", format!("frozen_read:{e}"));
                }
            }

            // (b) & (c): dead-owner worker and aux leaves.
            let mut dead_aux_removed = false;
            let mut any_live_aux = false;
            match sc.leaves() {
                Ok(leaves) => {
                    for leaf in leaves {
                        let lname = leaf.name().to_owned();
                        let is_aux = board::is_aux_leaf(&lname);
                        let owner_alive = if relock_disabled {
                            false
                        } else {
                            match leaf_owner_alive_checked(common, rid, &leaf) {
                                Ok(v) => v,
                                Err(e) => {
                                    push_pending_item(pending_out, format!("leaf:{lname}"), e);
                                    if is_aux {
                                        any_live_aux = true;
                                    }
                                    continue;
                                }
                            }
                        };
                        if owner_alive {
                            if is_aux {
                                any_live_aux = true;
                            }
                            continue;
                        }
                        // `relock_recheck` (#179 M5): only kill leaves that were ALSO dead in the
                        // initial snapshot (unless `relock_recheck` is disabled).
                        if !relock_disabled && !initial_dead_leaves.contains(&lname) {
                            if is_aux {
                                any_live_aux = true;
                            }
                            continue;
                        }
                        let wait_dl = dl.min(Instant::now() + Duration::from_secs(3));
                        if leaf.kill(wait_dl).unwrap_or(false) {
                            if leaf.remove().is_ok() {
                                push_done_once(done_out, format!("leaf:{lname}"));
                                if let Err(e) = scope::remove_receipt_checked(common, rid, &lname) {
                                    push_pending_item(pending_out, "receipt", format!("{e}"));
                                }
                                if is_aux {
                                    dead_aux_removed = true;
                                }
                            } else {
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    "rmdir_failed",
                                );
                            }
                        } else {
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                "wait_empty_timeout",
                            );
                        }
                    }
                }
                Err(e) => {
                    push_pending_item(pending_out, "rmdir", format!("leaves_read:{e}"));
                }
            }

            // Clean dead-aux verify dirs & run cache STRICTLY UNDER `run.lock` (#179 B1, #180 M2).
            if dead_aux_removed && !any_live_aux {
                let had_verify = run_has_any_verify_or_cache(common, rid, pinned_sr.as_deref());
                if let Err(e) =
                    scope::remove_run_verify_and_caches(common, rid, pinned_sr.as_deref(), &records)
                {
                    push_pending_item(pending_out, "verify_dir", format!("{e}"));
                } else if had_verify {
                    push_done_once(done_out, "verify_dir");
                }
            }
        }
        RunScopeLookup::Error(why) => {
            push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
    }

    drop(lock);
    "live"
}

// ---------------------------------------------------------------------------
// Public CLI entrypoint: `af reconcile` (CONTRACTS.md §3.6, §6.3, #179 M18, #180 m1/m7/m8)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ReconcileArgs {
    run: Option<String>,
    all: bool,
    end_workers: bool,
    timeout_secs: u64,
    rearm: bool,
    internal_run_guard: bool,
    internal_guard_spawner: Option<(u32, u64)>,
}

fn parse_args(args: &[String]) -> Result<ReconcileArgs, (String, u8)> {
    let mut out = ReconcileArgs {
        run: None,
        all: false,
        end_workers: false,
        timeout_secs: DEFAULT_RECONCILE_TIMEOUT_SECS,
        rearm: false,
        internal_run_guard: false,
        internal_guard_spawner: None,
    };
    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--run" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(("reconcile: --run requires a value".to_owned(), 2));
                };
                if !runsel::is_uuidv7(val) {
                    return Err((
                        format!("reconcile: --run requires a valid canonical UUIDv7, got {val:?}"),
                        2,
                    ));
                }
                out.run = Some(val.clone());
                i += 2;
            }
            "--all" => {
                out.all = true;
                i += 1;
            }
            "--end-workers" => {
                out.end_workers = true;
                i += 1;
            }
            "--timeout" => {
                let Some(val) = args.get(i + 1) else {
                    return Err(("reconcile: --timeout requires seconds".to_owned(), 2));
                };
                let secs = val
                    .parse::<u64>()
                    .map_err(|_| (format!("reconcile: invalid --timeout {val:?}"), 2))?;
                if secs == 0 {
                    return Err(("reconcile: --timeout must be >= 1".to_owned(), 2));
                }
                out.timeout_secs = secs;
                i += 2;
            }
            "--rearm" => {
                out.rearm = true;
                i += 1;
            }
            "--internal-run-guard" => {
                out.internal_run_guard = true;
                i += 1;
            }
            "--internal-guard-spawner" => {
                let Some(val) = args.get(i + 1) else {
                    return Err((
                        "reconcile: --internal-guard-spawner requires pid:start".to_owned(),
                        2,
                    ));
                };
                let Some((p, s)) = val.split_once(':') else {
                    return Err((
                        format!("reconcile: invalid --internal-guard-spawner {val:?}"),
                        2,
                    ));
                };
                let pid = p
                    .parse::<u32>()
                    .map_err(|_| (format!("reconcile: invalid spawner pid in {val:?}"), 2))?;
                let start = s.parse::<u64>().map_err(|_| {
                    (
                        format!("reconcile: invalid spawner start_time in {val:?}"),
                        2,
                    )
                })?;
                out.internal_guard_spawner = Some((pid, start));
                i += 2;
            }
            other => {
                return Err((format!("reconcile: unknown argument {other:?}"), 2));
            }
        }
    }

    if out.internal_run_guard {
        if out.all || out.end_workers || out.rearm || out.run.is_none() {
            return Err((
                "reconcile: --internal-run-guard requires only --run <uuidv7>".to_owned(),
                2,
            ));
        }
    } else {
        if out.internal_guard_spawner.is_some() {
            return Err((
                "reconcile: --internal-guard-spawner requires --internal-run-guard".to_owned(),
                2,
            ));
        }
        if out.run.is_some() == out.all {
            return Err((
                "reconcile: specify exactly one of --run <uuidv7> or --all".to_owned(),
                2,
            ));
        }
    }
    Ok(out)
}

/// Public CLI handler for `af reconcile (--run <id> | --all) [--end-workers] [--timeout <s=20>] [--rearm]`.
pub fn run_cmd(args: &[String]) -> Outcome {
    let opts = parse_args(args)?;
    let dl = saturating_deadline_secs(opts.timeout_secs);

    if opts.internal_run_guard {
        let rid = opts.run.as_deref().expect("validated");
        return run_internal_guard(rid, opts.internal_guard_spawner);
    }

    let w = lifecycle::here()?;
    // Fail-closed in-scope check (CONTRACTS.md §5.3, #179 B4, #180 m8 -> `af: in_scope: ...`).
    caller_is_in_scope_fail_closed(&w.common, opts.run.as_deref())?;

    let mut all_done: Vec<String> = Vec::new();
    let mut all_pending: Vec<Value> = Vec::new();
    let mut unconverged_runs: Vec<String> = Vec::new();

    if let Some(ref rid) = opts.run {
        // Explicit `--run <uuidv7>`: non-existent run MUST return converged=false, exit 4 (#180 m7).
        if !run_dir_is_real_dir(&w.common, rid) {
            push_pending_item(&mut all_pending, "ledger_unreadable", "run_not_found");
            let body = json!({
                "run": rid,
                "desired": "unknown",
                "done": all_done,
                "pending": all_pending,
                "converged": false,
            });
            return Ok((line(&body), 4));
        }
        if opts.rearm {
            let _ = evict_invalid_guard_if_present(&w.common, rid, dl);
        }
        let desired = reconcile_one_run(
            &w.leader,
            &w.common,
            rid,
            opts.end_workers,
            dl,
            false,
            &mut all_done,
            &mut all_pending,
        );
        if all_pending.is_empty() {
            let _ = bump_rearm_counter(&w.common, rid, true);
        } else {
            unconverged_runs.push(rid.clone());
        }
        if opts.rearm && !unconverged_runs.is_empty() {
            match bump_rearm_counter(&w.common, rid, false) {
                Ok(n) if n <= REARM_CAP => {
                    let _ = arm_os_timer_with_deadline(
                        &w.leader,
                        &w.common,
                        rid,
                        dl.max(Instant::now() + Duration::from_secs(2)),
                        true,
                        Some(n),
                    );
                }
                _ => {
                    // Cap reached or corrupt counter (fail-closed): do not re-arm further.
                }
            }
        }
        let converged = all_pending.is_empty();
        let body = json!({
            "run": rid,
            "desired": desired,
            "done": all_done,
            "pending": all_pending,
            "converged": converged,
        });
        return Ok((line(&body), if converged { 0 } else { 4 }));
    }

    // `--all`: reconcile tombstoned requests AND every run directory in the repo.
    let initial_reqs =
        pending_request_cleanups(&w.common).map_err(|e| (format!("control_ledger: {e}"), 1))?;
    let had_pending_reqs = !initial_reqs.is_empty();
    if had_pending_reqs {
        sweep_tombstoned_requests_until(&w.leader, &w.common, dl, None);
        let remaining_reqs =
            pending_request_cleanups(&w.common).map_err(|e| (format!("control_ledger: {e}"), 1))?;
        if remaining_reqs.is_empty() {
            push_done_once(&mut all_done, "start_scope");
        } else {
            for item in remaining_reqs {
                let req_id = item
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown");
                let run_opt = item.get("run").and_then(Value::as_str);
                if let Some(arr) = item.get("pending").and_then(Value::as_array) {
                    for w_item in arr {
                        let what = w_item.as_str().unwrap_or("start_scope");
                        push_pending_for_run(
                            &mut all_pending,
                            run_opt,
                            what,
                            format!("request:{req_id}"),
                        );
                    }
                } else {
                    push_pending_for_run(
                        &mut all_pending,
                        run_opt,
                        "start_scope",
                        format!("request:{req_id}"),
                    );
                }
            }
        }
    }

    let runs_dir = w.common.join("agent-flow").join("runs");
    let mut run_ids: Vec<String> = Vec::new();
    match fs::read_dir(&runs_dir) {
        Ok(entries) => {
            for entry_res in entries {
                match entry_res {
                    Ok(e) => {
                        if let Some(name) = e.file_name().to_str()
                            && runsel::is_uuidv7(name)
                        {
                            run_ids.push(name.to_owned());
                        }
                    }
                    Err(e) => {
                        push_pending_for_run(
                            &mut all_pending,
                            None,
                            "ledger_unreadable",
                            format!("runs_readdir:{e}"),
                        );
                    }
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            push_pending_for_run(
                &mut all_pending,
                None,
                "ledger_unreadable",
                format!("runs_opendir:{e}"),
            );
        }
    }
    run_ids.sort();

    for rid in &run_ids {
        if Instant::now() >= dl {
            push_pending_for_run(&mut all_pending, Some(rid), "lock_holder", "timeout");
            unconverged_runs.push(rid.clone());
            continue;
        }
        if opts.rearm {
            let _ = evict_invalid_guard_if_present(&w.common, rid, dl);
        }
        let mut r_done = Vec::new();
        let mut r_pending = Vec::new();
        let _ = reconcile_one_run(
            &w.leader,
            &w.common,
            rid,
            opts.end_workers,
            dl,
            false,
            &mut r_done,
            &mut r_pending,
        );
        for d in r_done {
            push_done_once(&mut all_done, d);
        }
        if r_pending.is_empty() {
            let _ = bump_rearm_counter(&w.common, rid, true);
        } else {
            unconverged_runs.push(rid.clone());
            for p in r_pending {
                let what = p
                    .get("what")
                    .and_then(Value::as_str)
                    .unwrap_or("ledger_unreadable")
                    .to_owned();
                let why = p
                    .get("why")
                    .and_then(Value::as_str)
                    .unwrap_or("pending")
                    .to_owned();
                push_pending_for_run(&mut all_pending, Some(rid), what, why);
            }
        }
    }

    if opts.rearm && !unconverged_runs.is_empty() {
        for rid in &unconverged_runs {
            if let Ok(n) = bump_rearm_counter(&w.common, rid, false)
                && n <= REARM_CAP
            {
                let _ = arm_os_timer_with_deadline(
                    &w.leader,
                    &w.common,
                    rid,
                    dl.max(Instant::now() + Duration::from_secs(2)),
                    true,
                    Some(n),
                );
            }
        }
    }

    let converged = all_pending.is_empty();
    let body = json!({
        "run": "all",
        "desired": "all",
        "done": all_done,
        "pending": all_pending,
        "converged": converged,
    });
    Ok((line(&body), if converged { 0 } else { 4 }))
}

#[cfg(test)]
mod k5_reconcile_unit_tests {
    use super::*;

    #[test]
    fn cmdline_and_environ_match_git_dir_and_worktree() {
        let targets = vec![
            PathBuf::from("/tmp/repo/ws"),
            PathBuf::from("/tmp/repo/.git/worktrees/ws"),
            PathBuf::from("/tmp/repo"),
        ];
        // Chained relative `-C` arguments normalize sequentially (#179 B10).
        assert!(cmdline_bytes_reference_targets(
            &[b"git", b"-C", b"/tmp", b"-C", b"repo/ws", b"status"],
            Some(Path::new("/var/empty")),
            &targets,
        ));
        assert!(cmdline_bytes_reference_targets(
            &[b"git", b"--git-dir=/tmp/repo/.git/worktrees/ws", b"status"],
            Some(Path::new("/var/empty")),
            &targets,
        ));
        assert!(!cmdline_bytes_reference_targets(
            &[b"git", b"-C", b"/tmp/other-repo", b"status"],
            Some(Path::new("/var/empty")),
            &targets,
        ));
        // Non-UTF-8 raw bytes in env/args do not panic or drop matches.
        assert!(environ_bytes_reference_targets(
            b"FOO=bar\0GIT_DIR=/tmp/repo/.git/worktrees/ws\0",
            None,
            &targets,
        ));
    }

    #[test]
    fn timer_unit_uses_full_36_char_uuid() {
        let uuid = "0192f3a4-5b6c-7001-8000-000000000042";
        assert_eq!(uuid.len(), 36);
        assert_eq!(
            timer_unit_name(uuid),
            "afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042"
        );
        assert_eq!(
            valid_timer_unit_for_run(
                "afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042",
                uuid
            ),
            Some("afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042.timer".to_owned())
        );
        assert_eq!(
            valid_timer_unit_for_run(
                "afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042-r3",
                uuid
            ),
            Some("afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042-r3.timer".to_owned())
        );
        assert_eq!(valid_timer_unit_for_run("other-unit.service", uuid), None);
        assert_eq!(
            valid_timer_unit_for_run(
                "afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042-r21",
                uuid
            ),
            None
        );
    }

    #[test]
    fn intent_tmp_owner_dead_checks_pid_and_start_time() {
        let my_pid = std::process::id();
        let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(1);
        assert!(!intent_tmp_owner_dead(&format!(
            "abort.intent.{my_pid}.{my_start}.tmp"
        )));
        assert!(intent_tmp_owner_dead(&format!(
            "abort.intent.{my_pid}.{}.tmp",
            my_start.saturating_add(999_999)
        )));
    }

    #[test]
    fn parse_args_rejects_invalid_run_and_internal_flag_mixing() {
        assert_eq!(
            parse_args(&["--run".into(), "not-a-uuid".into()])
                .unwrap_err()
                .1,
            2
        );
        assert_eq!(
            parse_args(&[
                "--run".into(),
                "0192f3a4-5b6c-4001-8000-000000000042".into()
            ])
            .unwrap_err()
            .1,
            2
        );
        assert_eq!(
            parse_args(&[
                "--all".into(),
                "--internal-guard-spawner".into(),
                "123:456".into()
            ])
            .unwrap_err()
            .1,
            2
        );
        let dl = saturating_deadline_secs(u64::MAX);
        assert!(dl > Instant::now());
    }

    #[test]
    fn rearm_counter_enforces_cap_and_fails_closed_on_corrupt_file() {
        let td = std::env::temp_dir().join(format!("af-k5-rearm-test-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7001-8000-000000000099";
        let run_dir = td.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        for expected in 1..=21u64 {
            assert_eq!(bump_rearm_counter(&td, run, false).unwrap(), expected);
        }
        assert_eq!(bump_rearm_counter(&td, run, true).unwrap(), 0);
        // Corrupt counter fails closed (Err), never resets silently to 0 (#179 M15).
        fs::write(run_dir.join("reconcile.rearm"), b"not-a-number\n").unwrap();
        assert!(bump_rearm_counter(&td, run, false).is_err());
        let _ = fs::remove_dir_all(&td);
    }

    #[test]
    fn stale_owner_removed_only_when_flock_absent_and_kept_when_live() {
        let td = std::env::temp_dir().join(format!("af-k5-owner-test-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7001-8000-000000000088";
        let run_dir = td.join("agent-flow").join("runs").join(run);
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&run_dir).unwrap();
        let my_pid = std::process::id();
        // 1. Live flock held on `live.lock` with matching `live.lock.owner` -> MUST BE KEPT!
        let live_lock = File::create(run_dir.join("live.lock")).unwrap();
        live_lock.lock().unwrap();
        fs::write(
            run_dir.join("live.lock.owner"),
            format!("{{\"pid\":{my_pid},\"start_time\":1}}\n"),
        )
        .unwrap();
        // 2. Dead flock on `dead.lock` (unlocked) with `dead.lock.owner` -> MUST BE REMOVED!
        File::create(run_dir.join("dead.lock")).unwrap();
        fs::write(
            run_dir.join("dead.lock.owner"),
            "{\"pid\":9999999,\"start_time\":1}\n",
        )
        .unwrap();
        let mut done = Vec::new();
        cleanup_stale_files_in_run_dir(&td, run, Duration::from_millis(100), false, &mut done)
            .unwrap();
        assert!(done.iter().any(|d| d == "stale_files"), "done={done:?}");
        assert!(
            run_dir.join("live.lock.owner").exists(),
            "live .owner must stay!"
        );
        assert!(
            !run_dir.join("dead.lock.owner").exists(),
            "dead .owner must be removed!"
        );
        drop(live_lock);
        let _ = fs::remove_dir_all(&td);
    }
}
