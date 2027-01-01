//! `af reconcile` and recovery actors (CONTRACTS.md §3.6, §6.1–§6.6; M0 K5).
//!
//! Pure-Rust, `#![forbid(unsafe_code)]`, fail-closed reconciliation engine:
//! - Converges `aborted` (steps 0–8, `empty_under_lock` before steps 3–7), `done`, `live`,
//!   corrupt ledger (`aborted.json`), pre-genesis tombstoned requests, and unreadable runs.
//! - Uses `scope::promote_intent_locked` so promoted `run.aborted` honors `afdesk/1` kit compat.
//! - Under-lock `desired` changes NEVER falsely report `converged: true` (dispatches to new
//!   state or records explicit `pending`).
//! - §6.5 lock-holder eligibility: `aborted` uses 5s + verified pidfd kill + 5s; `live` and
//!   `done` NEVER kill healthy holders (evicting ONLY §6.5(c) >=ttl verified `.owner` or
//!   §6.5(d) actual kernel `frozen 1` scope holders, re-verified right before signal).
//! - Strict two-way registered worktree `gitdir` resolution + 3-condition `index.lock` cleanup
//!   with fail-closed `/proc` scanning (canonicalized targets & args, re-scanned before unlink).
//! - Dirfd `O_NOFOLLOW` stale sidecar cleanup (fail-closed `/proc/locks` and `systemctl` checks;
//!   holds `guard.lock` during `guard.pid` reclaim so starting guards are never clobbered).
//! - Detached run guard daemon (`setsid` double-fork, `guard.lock` inode preserved, identity-
//!   verified eviction & shutdown, `spawner_dead && converged` or 120s -> OS timer, 10s pass cap).
//! - Per-run `systemd-run --user` OS timer (`afdesk-reconcile-<full-36-UUID>`, serialized under
//!   `reconcile.rearm.lock`, working `--rearm` with exact `#62` unit name & 20-cap counter).
//! - Strictly `<= 2s` verb-entry sweep with in-scope skip (`inleaf_no_sweep`) and guard handover.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, BufRead as _, Read as _, Seek as _, Write as _};
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use rustix::fd::OwnedFd;
use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, fstat, fsync, open, openat, statat, unlinkat,
};
use serde_json::{Value, json};

use crate::board;
use crate::claim;
use crate::control::{
    self, GuardLockState, HolderKillPolicy, RunGuardPidMeta, TimedLock, TimerUnitState,
    boottime_ns, bump_rearm_counter_until, current_boot_id, inspect_guard_lock_state,
    lock_file_flock_holders_checked, read_run_ledger_checked, reconcile_request_cleanups,
    run_guard_is_valid, sweep_request_cleanup_until, sweep_tombstoned_requests_until,
    timer_unit_state_bounded_in_dirfd, write_file_in_dirfd_atomic,
};
#[cfg(target_os = "linux")]
use crate::control::{
    REARM_CAP, bump_rearm_counter_under_lock_in_dirfd, read_rearm_counter_in_dirfd,
    systemd_user_timer_available_until,
};
use crate::journal;
use crate::lifecycle;
use crate::principal;
use crate::runsel;
use crate::scope::{self, GradeCKillMode, RunScopeLookup};
use crate::seams;
use crate::store::{RunDir, RunLockEviction, is_prepared_ledger_name};
use af_core::ledger::Record;
use af_core::record::Payload;

type Outcome = Result<(String, u8), (String, u8)>;

const DEFAULT_RECONCILE_TIMEOUT_SECS: u64 = 30;
const MAX_TIMEOUT_SECS: u64 = 3600;
const STEP_LOCK_WAIT: Duration = Duration::from_secs(5);
const SWEEP_CAP: Duration = Duration::from_secs(2);
const SWEEP_REAP_RESERVE: Duration = Duration::from_millis(100);
pub(crate) const ENTRY_SWEEP: &str = "--internal-entry-sweep";
const IN_SCOPE: &str = "in_scope: reconcile must be called outside worker/run scope";
const GUARD_MAX_RUN: Duration = Duration::from_secs(120);
const GUARD_PASS_CAP: Duration = Duration::from_secs(10);
const GUARD_TICK: Duration = Duration::from_secs(2);
const REARM_REQUEST_BUDGET: Duration = Duration::from_millis(500);
const REARM_RUN_BUDGET: Duration = Duration::from_secs(3);

fn line(v: &Value) -> String {
    let mut s = serde_json::to_string(v).expect("json");
    s.push('\n');
    s
}

pub(crate) fn saturating_deadline_secs(secs: u64) -> Instant {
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
    let entry = json!({ "what": what_s, "why": crate::registry::public_diagnostic(&why_s) });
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
    let why_s = crate::registry::public_diagnostic(&why_s);
    let entry = match run {
        Some(rid) => json!({ "run": rid, "what": what_s, "why": why_s }),
        None => json!({ "what": what_s, "why": why_s }),
    };
    if !pending.contains(&entry) {
        pending.push(entry);
    }
}

fn reconcile_committed_start_scopes(
    common: &Path,
    rid: &str,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let cleanup = control::cleanup_empty_committed_start_scopes(common, Some(rid), dl);
    if cleanup.removed {
        push_done_once(done_out, "start_scope");
    }
    for (_, why) in cleanup.pending {
        push_pending_item(pending_out, "start_scope", why);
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

pub(crate) fn read_regular_in_dirfd(
    dir_fd: &OwnedFd,
    name: &str,
    max_bytes: u64,
) -> io::Result<Vec<u8>> {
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
// Strict two-way registered worktree gitdir resolution & 3-condition `index.lock`
// (CONTRACTS.md §6.2, #184 B5/B6, #185 m11/m15)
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

/// Strict two-way resolution against `<common>/worktrees/<name>` requiring `(dev, ino)` match
/// in both directions (no string-path fallback, #189 B2) and distinguishing missing worktree
/// (`Ok(None)`) from unreadable/broken registration (`Err`, #189 #11).
fn open_registered_worktree_dirfd(
    common: &Path,
    ws_path: &Path,
) -> Result<Option<(OwnedFd, PathBuf)>, String> {
    let common_fd = open(
        common,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .map_err(|e| format!("open_common:{e}"))?;
    let wts_fd = match openat(
        &common_fd,
        "worktrees",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => {
            return match fs::symlink_metadata(ws_path.join(".git")) {
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(format!("worktree_dot_git_stat:{e}")),
                Ok(_) => Err("worktrees_dir_missing_with_dot_git".to_owned()),
            };
        }
        Err(e) => return Err(format!("worktrees_open:{e}")),
    };
    let mut dir = Dir::read_from(&wts_fd).map_err(|e| format!("worktrees_readdir:{e}"))?;
    let ws_opened = match open(
        ws_path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => {
            let st = fstat(&fd).map_err(|e| format!("worktree_fstat:{e}"))?;
            Some((fd, st))
        }
        Err(rustix::io::Errno::NOENT) => None,
        Err(e) => return Err(format!("worktree_open:{e}")),
    };

    let mut probe_err: Option<String> = None;
    for entry in dir.by_ref() {
        let e = entry.map_err(|err| format!("worktrees_entry:{err}"))?;
        let Ok(name) = e.file_name().to_str() else {
            probe_err.get_or_insert_with(|| "worktree_entry_non_utf8".to_owned());
            continue;
        };
        if name == "." || name == ".." || name.contains('/') {
            continue;
        }
        let wt_fd = match openat(
            &wts_fd,
            name,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        ) {
            Ok(fd) => fd,
            Err(rustix::io::Errno::NOENT) => continue,
            Err(err) => {
                probe_err.get_or_insert_with(|| format!("worktree_entry_{name}_open:{err}"));
                continue;
            }
        };
        let Ok(wt_st) = fstat(&wt_fd) else {
            probe_err.get_or_insert_with(|| format!("worktree_entry_{name}_fstat"));
            continue;
        };
        let gd_bytes = match read_regular_in_dirfd(&wt_fd, "gitdir", 4096) {
            Ok(b) => b,
            Err(err) => {
                probe_err.get_or_insert_with(|| format!("worktree_entry_{name}_gitdir:{err}"));
                continue;
            }
        };
        let raw_line = gd_bytes.split(|&b| b == b'\n').next().unwrap_or(&[]);
        let raw_trimmed = raw_line.strip_suffix(b"\r").unwrap_or(raw_line);
        if raw_trimmed.is_empty() {
            probe_err.get_or_insert_with(|| format!("worktree_entry_{name}_empty_gitdir"));
            continue;
        }
        let wt_entry_path = common.join("worktrees").join(name);
        let gd_target_raw = Path::new(OsStr::from_bytes(raw_trimmed));
        let gd_target = if gd_target_raw.is_absolute() {
            normalize_path(gd_target_raw)
        } else {
            normalize_path(&wt_entry_path.join(gd_target_raw))
        };
        if gd_target.file_name() != Some(OsStr::new(".git")) {
            continue;
        }
        let Some(registered_ws) = gd_target.parent() else {
            continue;
        };
        let claims_by_path = path_same_dir_or_norm(registered_ws, ws_path);
        let reg_ws_matches_fd = ws_opened.as_ref().is_some_and(|(_, ws_st)| {
            fs::symlink_metadata(registered_ws).is_ok_and(|m| m.is_dir())
                && rustix::fs::stat(registered_ws)
                    .is_ok_and(|rs| rs.st_dev == ws_st.st_dev && rs.st_ino == ws_st.st_ino)
        });
        if !claims_by_path && !reg_ws_matches_fd {
            continue;
        }
        let Some((ws_fd, _)) = ws_opened.as_ref() else {
            return Err("worktree_checkout_missing_for_registration".to_owned());
        };
        if !reg_ws_matches_fd {
            return Err("worktree_forward_inode_mismatch".to_owned());
        }
        let dot_git_bytes = read_regular_in_dirfd(ws_fd, ".git", 4096)
            .map_err(|err| format!("worktree_dot_git_read:{err}"))?;
        let first = dot_git_bytes.split(|&b| b == b'\n').next().unwrap_or(&[]);
        let first = first.strip_suffix(b"\r").unwrap_or(first);
        let Some(rest) = first.strip_prefix(b"gitdir:") else {
            return Err("worktree_dot_git_missing_gitdir".to_owned());
        };
        let rest_trimmed = trim_ascii_bytes(rest);
        let back_raw = Path::new(OsStr::from_bytes(rest_trimmed));
        let back_target = if back_raw.is_absolute() {
            back_raw.to_path_buf()
        } else {
            ws_path.join(back_raw)
        };
        let back_meta_ok = fs::symlink_metadata(&back_target).is_ok_and(|m| m.is_dir());
        let back_matches_fd = back_meta_ok
            && rustix::fs::stat(&back_target)
                .is_ok_and(|bs| bs.st_dev == wt_st.st_dev && bs.st_ino == wt_st.st_ino);
        if !back_matches_fd {
            return Err("worktree_reverse_inode_mismatch".to_owned());
        }
        return Ok(Some((wt_fd, wt_entry_path)));
    }

    if let Some(err) = probe_err {
        return Err(err);
    }
    if ws_opened.is_some() {
        return match fs::symlink_metadata(ws_path.join(".git")) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("worktree_dot_git_stat:{e}")),
            Ok(_) => Err("worktree_registration_not_found_for_dot_git".to_owned()),
        };
    }
    Ok(None)
}

/// Read-only index.lock status for `af status --board` (#189 #11):
/// distinguishes clean absence (`Ok(false)`) from present (`Ok(true)`) or broken registration (`Err`).
pub(crate) fn check_registered_index_lock_ro(
    common: &Path,
    ws_path: &Path,
) -> Result<bool, String> {
    let Some((wt_dirfd, _)) = open_registered_worktree_dirfd(common, ws_path)? else {
        return Ok(false);
    };
    match statat(&wt_dirfd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(_) => Ok(true),
        Err(rustix::io::Errno::NOENT) => Ok(false),
        Err(e) => Err(format!("index_lock_stat:{e}")),
    }
}

/// Fail-closed check whether another live run owns `ws_path` (#184 B5, #189 B2).
fn worktree_reowned_by_other_live_run(
    common: &Path,
    this_rid: &str,
    ws_path: &Path,
) -> Result<bool, String> {
    let runs_dir = common.join("agent-flow").join("runs");
    let entries = fs::read_dir(&runs_dir).map_err(|e| format!("reown_runs_read:{e}"))?;
    for entry_res in entries {
        let entry = entry_res.map_err(|e| format!("reown_runs_entry:{e}"))?;
        let fname = entry.file_name();
        let Some(other_rid) = fname.to_str() else {
            continue;
        };
        if other_rid == this_rid || !runsel::is_uuidv7(other_rid) {
            continue;
        }
        if scope::valid_aborted_marker(common, other_rid)
            .map_err(|e| format!("reown_aborted_{other_rid}:{e}"))?
            || scope::read_abort_intent(common, other_rid)
                .map_err(|e| format!("reown_intent_{other_rid}:{e}"))?
                .is_some()
        {
            continue;
        }
        let bytes = read_run_ledger_checked(common, other_rid)?
            .ok_or_else(|| format!("reown_ledger_missing_{other_rid}"))?;
        let read = af_core::read(&bytes, other_rid);
        if read.error.is_some() {
            return Err(format!("reown_ledger_corrupt_{other_rid}"));
        }
        let ended = read
            .ledger
            .records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunAborted(_) | Payload::RunDone(_)));
        if ended {
            continue;
        }
        if let Some((_, other_ws, _, _)) = runsel::integration_ws(&read.ledger.records)
            && path_same_dir_or_norm(&other_ws, ws_path)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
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

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn matches_any_target_with_canon(candidate: &Path, targets: &[PathBuf]) -> bool {
    // Canonicalize FIRST without lexically collapsing `..` so symlinks before `..` resolve accurately (#189 B3).
    if let Ok(canon) = fs::canonicalize(candidate) {
        return targets
            .iter()
            .any(|t| !t.as_os_str().is_empty() && path_bytes_under(&canon, t));
    }
    // Walk longest existing ancestor for symlink resolution when tail does not exist on disk.
    let mut probe = candidate.to_path_buf();
    let mut tail: Vec<std::ffi::OsString> = Vec::new();
    while !probe.as_os_str().is_empty() {
        if let Ok(canon_prefix) = fs::canonicalize(&probe) {
            let mut combined = canon_prefix;
            for comp in tail.iter().rev() {
                combined.push(comp);
            }
            let norm = normalize_path(&combined);
            if targets
                .iter()
                .any(|t| !t.as_os_str().is_empty() && path_bytes_under(&norm, t))
            {
                return true;
            }
            break;
        }
        let Some(name) = probe.file_name().map(OsStr::to_os_string) else {
            break;
        };
        tail.push(name);
        if !probe.pop() {
            break;
        }
    }
    let norm = normalize_path(candidate);
    targets
        .iter()
        .any(|t| !t.as_os_str().is_empty() && path_bytes_under(&norm, t))
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn resolve_arg_path_bytes(raw: &[u8], base_cwd: Option<&Path>) -> PathBuf {
    let p = Path::new(OsStr::from_bytes(raw));
    if p.is_absolute() {
        p.to_path_buf()
    } else if let Some(cwd) = base_cwd {
        cwd.join(p)
    } else {
        p.to_path_buf()
    }
}

/// Evaluate raw byte argv against `targets` (`ws_path`, `git_dir`, and their canonical forms).
/// Handles both:
/// - absolute `-C` and subsequent chained `-C` (without double-applying relative `-C` onto already-moved `/proc/<pid>/cwd`, #189 B3);
/// - relative `--git-dir` / `--work-tree` against `/proc/<pid>/cwd` and active `chained_cwd`.
#[cfg(any(target_os = "linux", target_os = "macos", test))]
fn cmdline_bytes_reference_targets(
    args: &[&[u8]],
    proc_cwd: Option<&Path>,
    targets: &[PathBuf],
) -> bool {
    if let Some(cwd) = proc_cwd
        && matches_any_target_with_canon(cwd, targets)
    {
        return true;
    }
    let mut chained_cwd: Option<PathBuf> = None;
    let mut i = 1usize;
    while i < args.len() {
        let arg = args[i];
        if arg == b"-C" {
            if let Some(val) = args.get(i + 1) {
                let raw_p = Path::new(OsStr::from_bytes(val));
                if raw_p.is_absolute() {
                    let next = raw_p.to_path_buf();
                    if matches_any_target_with_canon(&next, targets) {
                        return true;
                    }
                    chained_cwd = Some(next);
                } else if let Some(ref cw) = chained_cwd {
                    let next = cw.join(raw_p);
                    if matches_any_target_with_canon(&next, targets) {
                        return true;
                    }
                    chained_cwd = Some(next);
                }
                i += 2;
                continue;
            }
        } else if let Some(val) = arg.strip_prefix(b"-C")
            && !val.is_empty()
        {
            let raw_p = Path::new(OsStr::from_bytes(val));
            if raw_p.is_absolute() {
                let next = raw_p.to_path_buf();
                if matches_any_target_with_canon(&next, targets) {
                    return true;
                }
                chained_cwd = Some(next);
            } else if let Some(ref cw) = chained_cwd {
                let next = cw.join(raw_p);
                if matches_any_target_with_canon(&next, targets) {
                    return true;
                }
                chained_cwd = Some(next);
            }
        } else if arg == b"--git-dir" || arg == b"--work-tree" {
            if let Some(val) = args.get(i + 1) {
                // Check against BOTH actual `proc_cwd` (post-chdir) AND `chained_cwd` (pre-chdir)!
                let p_proc = resolve_arg_path_bytes(val, proc_cwd);
                if matches_any_target_with_canon(&p_proc, targets) {
                    return true;
                }
                let p_chain = resolve_arg_path_bytes(val, chained_cwd.as_deref());
                if matches_any_target_with_canon(&p_chain, targets) {
                    return true;
                }
                i += 2;
                continue;
            }
        } else if let Some(val) = arg
            .strip_prefix(b"--git-dir=")
            .or_else(|| arg.strip_prefix(b"--work-tree="))
        {
            let p_proc = resolve_arg_path_bytes(val, proc_cwd);
            if matches_any_target_with_canon(&p_proc, targets) {
                return true;
            }
            let p_chain = resolve_arg_path_bytes(val, chained_cwd.as_deref());
            if matches_any_target_with_canon(&p_chain, targets) {
                return true;
            }
        } else if arg == b"--" {
            break;
        }
        i += 1;
    }
    false
}

#[cfg(any(target_os = "linux", target_os = "macos", test))]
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
            if matches_any_target_with_canon(&p, targets) {
                return true;
            }
        }
    }
    false
}

#[cfg(target_os = "linux")]
fn is_process_gone_err(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(code)
            if code == rustix::io::Errno::NOENT.raw_os_error()
                || code == rustix::io::Errno::SRCH.raw_os_error()
    )
}

#[cfg(target_os = "macos")]
fn macos_git_args_reference_targets(
    args_and_env: Option<af_sandbox::groups::ProcessArguments>,
    cwd: Option<&Path>,
    targets: &[PathBuf],
    process_gone: impl FnOnce() -> bool,
) -> Result<bool, &'static str> {
    let Some(args_and_env) = args_and_env else {
        return if process_gone() {
            Ok(false)
        } else {
            Err("proc_git_args_env_unreadable")
        };
    };
    let arg_slices: Vec<&[u8]> = args_and_env.argv.iter().map(Vec::as_slice).collect();
    if cmdline_bytes_reference_targets(&arg_slices, cwd, targets) {
        return Ok(true);
    }
    let mut env_bytes = Vec::new();
    for entry in args_and_env.env {
        env_bytes.extend_from_slice(&entry);
        env_bytes.push(0);
    }
    if environ_bytes_reference_targets(&env_bytes, cwd, targets) {
        return Ok(true);
    }
    if cwd.is_none() && !process_gone() {
        return Err("proc_git_cwd_unreadable");
    }
    Ok(false)
}

/// Fail-closed CONTRACTS.md §6.2 condition (b):
/// - `Ok(true)`: an outside `git*` process references `ws_path` or `git_dir`.
/// - `Ok(false)`: confirmed NO outside `git*` process references them.
/// - `Err(why)`: `/proc` or a `git*` process's `/proc/<pid>/{cwd,cmdline,environ}` unreadable,
///   or non-Linux platform where `/proc` scan is unavailable (fail-closed: caller keeps `index.lock`!).
pub(crate) fn outside_git_using_worktree_checked(
    ws_path: &Path,
    git_dir: &Path,
) -> Result<bool, String> {
    #[cfg(target_os = "linux")]
    {
        let mut targets: Vec<PathBuf> = Vec::new();
        for p in [ws_path, git_dir] {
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
                // Even if `cwd` vanished with ENOENT/ESRCH, still inspect `cmdline` and `environ` (#189 B3)!
                Err(e) if is_process_gone_err(&e) => None,
                Err(e) => return Err(format!("proc_git_cwd_unreadable:{e}")),
            };
            if let Some(ref c) = cwd
                && matches_any_target_with_canon(c, &targets)
            {
                return Ok(true);
            }
            match fs::read(proc_dir.join("cmdline")) {
                Ok(cmd_bytes) => {
                    let args: Vec<&[u8]> = cmd_bytes
                        .split(|&b| b == 0)
                        .filter(|s| !s.is_empty())
                        .collect();
                    if cmdline_bytes_reference_targets(&args, cwd.as_deref(), &targets) {
                        return Ok(true);
                    }
                }
                Err(e) if is_process_gone_err(&e) => {}
                Err(e) => return Err(format!("proc_git_cmdline_unreadable:{e}")),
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
    #[cfg(target_os = "macos")]
    {
        let mut targets: Vec<PathBuf> = Vec::new();
        for p in [ws_path, git_dir] {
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
        let my_pid = i32::try_from(std::process::id()).unwrap_or(0);
        for pid in
            af_sandbox::groups::proc_list_all_pids().map_err(|e| format!("proc_listpids: {e}"))?
        {
            if pid <= 0 || pid == my_pid {
                continue;
            }
            let Some(comm) = af_sandbox::groups::proc_comm(pid) else {
                continue;
            };
            if !comm.starts_with("git") {
                continue;
            }
            let cwd = af_sandbox::groups::proc_cwd(pid);
            if let Some(ref c) = cwd
                && matches_any_target_with_canon(c, &targets)
            {
                return Ok(true);
            }
            if macos_git_args_reference_targets(
                af_sandbox::groups::proc_args_and_env_bytes(pid),
                cwd.as_deref(),
                &targets,
                || {
                    rustix::process::Pid::from_raw(pid).is_some_and(|pid| {
                        rustix::process::test_kill_process(pid) == Err(rustix::io::Errno::SRCH)
                    })
                },
            )? {
                return Ok(true);
            }
        }
        Ok(false)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = (ws_path, git_dir);
        Err("proc_unsupported_platform".to_owned())
    }
}

fn index_lock_old_enough(now: Duration, mtime_secs: i128, mtime_nanos: i128, min_age: u64) -> bool {
    let mtime = mtime_secs * 1_000_000_000 + mtime_nanos;
    let age = now.as_nanos() as i128 - mtime;
    age >= Duration::from_secs(min_age).as_nanos() as i128
}

/// Three-condition `index.lock` removal (CONTRACTS.md §6.2, #184 B5/B6):
/// (a) `grade_a_empty` (Step 2(b) empty-under-lock confirmed) OR Grade C/D `policy.stale_lock_min_age_s`
/// (b) worktree is strictly two-way registered, not re-owned by another live run, and NO outside
///     `git*` process references worktree or gitdir (re-verified right before final stat + unlinkat!)
/// (c) `statat(AT_SYMLINK_NOFOLLOW)` matches `(dev, ino, mtime, mtime_nsec)` right before `unlinkat`.
pub fn cleanup_index_lock_3cond(
    common: &Path,
    rid: &str,
    records: &[Record],
    grade_a_empty: bool,
    deadline: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> bool {
    let Some((_, wt_path, _, _)) = runsel::integration_ws(records) else {
        return true;
    };
    let (wt_dirfd, git_dir) = match open_registered_worktree_dirfd(common, &wt_path) {
        Ok(Some(pair)) => pair,
        Ok(None) => return true,
        Err(why) => {
            push_pending_item(pending_out, "index_lock", why);
            return false;
        }
    };
    let wt_st1 = match fstat(&wt_dirfd) {
        Ok(st) => st,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("gitdir_fstat:{e}"));
            return false;
        }
    };
    let st1 = match statat(&wt_dirfd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("stat_failed:{e}"));
            return false;
        }
    };
    if Instant::now() >= deadline {
        push_pending_item(pending_out, "index_lock", "budget_expired");
        return false;
    }
    if !FileType::from_raw_mode(st1.st_mode).is_file() {
        push_pending_item(pending_out, "index_lock", "not_regular_file");
        return false;
    }

    match worktree_reowned_by_other_live_run(common, rid, &wt_path) {
        Ok(false) => {}
        Ok(true) => {
            push_pending_item(pending_out, "index_lock", "worktree_reowned_by_live_run");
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
        let old_enough = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .is_ok_and(|now| {
                index_lock_old_enough(
                    now,
                    i128::from(st1.st_mtime),
                    i128::from(st1.st_mtime_nsec),
                    min_age,
                )
            });
        if !old_enough {
            push_pending_item(pending_out, "index_lock", "lock_too_young_unscoped");
            return false;
        }
    }

    // Condition (b): NO outside `git*` process (regardless of mtime! fail-closed on /proc error).
    match outside_git_using_worktree_checked(&wt_path, &git_dir) {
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

    // Re-verify two-way registration `(dev, ino)`, non-reownership, and `/proc` git scan
    // immediately before final stat + unlinkat (#184 B6, #189 B2).
    match open_registered_worktree_dirfd(common, &wt_path) {
        Ok(Some((wt_dirfd2, _))) => {
            let Ok(wt_st2) = fstat(&wt_dirfd2) else {
                push_pending_item(pending_out, "index_lock", "gitdir_restat_failed");
                return false;
            };
            if wt_st2.st_dev != wt_st1.st_dev || wt_st2.st_ino != wt_st1.st_ino {
                push_pending_item(pending_out, "index_lock", "worktree_registration_changed");
                return false;
            }
        }
        Ok(None) => return true,
        Err(why) => {
            push_pending_item(pending_out, "index_lock", why);
            return false;
        }
    }
    match worktree_reowned_by_other_live_run(common, rid, &wt_path) {
        Ok(false) => {}
        Ok(true) => {
            push_pending_item(pending_out, "index_lock", "worktree_reowned_by_live_run");
            return false;
        }
        Err(why) => {
            push_pending_item(pending_out, "index_lock", why);
            return false;
        }
    }
    match outside_git_using_worktree_checked(&wt_path, &git_dir) {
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

    if Instant::now() >= deadline {
        push_pending_item(pending_out, "index_lock", "budget_expired");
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
// Step 8: Symlink-safe dirfd `stale_files` cleanup (CONTRACTS.md §6.2, #184 B7/M14)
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
    #[cfg(target_os = "macos")]
    {
        i32::try_from(pid).is_ok_and(af_sandbox::groups::proc_is_alive_preserve_stopped)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        let _ = pid;
        false
    }
}

/// Remove dead-owner sidecar files in `<run_dir>` via pinned dirfd chain `O_NOFOLLOW`:
/// - `abort.intent.<pid>.<start>.tmp` whose owner is not `still_running`
/// - `*.owner` ONLY when `/proc/locks` succeeds AND recorded PID is NOT holding FLOCK on the
///   corresponding lock file (fail-closed -> reports `Err` on `/proc/locks` error; re-verifies `(dev, ino)`)
/// - `guard.pid` ONLY while holding `try_lock()` on `guard.lock` (so a newly-starting guard's
///   `guard.pid` can NEVER be unlinked out from under it, #184 B7!)
/// - `timer.unit` ONLY when `timer_unit_state_bounded` is `Inactive` (reports `Err` on `Indeterminate`, #184 M14).
fn acquire_rearm_lock_in_dirfd(dir_fd: &OwnedFd, deadline: Instant) -> Result<File, String> {
    if Instant::now() >= deadline {
        return Err("reconcile.rearm.lock_busy".to_owned());
    }
    let lock_fd = openat(
        dir_fd,
        "reconcile.rearm.lock",
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(|e| format!("open reconcile.rearm.lock: {e}"))?;
    let lock_file = File::from(lock_fd);
    let wait_dl = deadline.min(Instant::now() + Duration::from_secs(1));
    while Instant::now() < wait_dl {
        match lock_file.try_lock() {
            Ok(()) => return Ok(lock_file),
            Err(fs::TryLockError::WouldBlock) => std::thread::sleep(
                wait_dl
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_millis(10)),
            ),
            Err(_) => break,
        }
    }
    Err("reconcile.rearm.lock_busy".to_owned())
}

pub(crate) fn is_dead_owner_tmp(name: &str) -> bool {
    let Some((_, rest)) = name
        .starts_with('.')
        .then(|| name.split_once(".owner.tmp-"))
        .flatten()
    else {
        return false;
    };
    let parts: Vec<&str> = rest.split('-').collect();
    match parts.as_slice() {
        [pid_s, start_s, _n] => {
            if let (Ok(pid), Ok(st)) = (pid_s.parse::<u32>(), start_s.parse::<u64>()) {
                if st > 0 {
                    !af_sandbox::still_running(pid, st)
                } else {
                    !pid_exists_fallback(pid)
                }
            } else {
                false
            }
        }
        [pid_s, _n] => pid_s
            .parse::<u32>()
            .is_ok_and(|pid| !pid_exists_fallback(pid)),
        _ => false,
    }
}

pub(crate) fn is_dead_leader_ff_tmp(name: &str) -> bool {
    let Some(mid) = name
        .strip_prefix(".leader_ff.pending.")
        .and_then(|s| s.strip_suffix(".tmp"))
    else {
        return false;
    };
    let parts: Vec<&str> = mid.split('.').collect();
    match parts.as_slice() {
        [pid_s, start_s, _seq] => {
            if let (Ok(pid), Ok(st)) = (pid_s.parse::<u32>(), start_s.parse::<u64>()) {
                if st > 0 {
                    !af_sandbox::still_running(pid, st)
                } else {
                    !pid_exists_fallback(pid)
                }
            } else {
                false
            }
        }
        [pid_s] => pid_s
            .parse::<u32>()
            .is_ok_and(|pid| !pid_exists_fallback(pid)),
        _ => false,
    }
}

fn cleanup_owner_files_in_dirfd(
    dir_fd: &OwnedFd,
    names: &[String],
    deadline: Instant,
    first_err: &mut Option<String>,
) -> bool {
    let mut removed_any = false;
    for name in names {
        if Instant::now() >= deadline {
            break;
        }
        if is_dead_owner_tmp(name) {
            removed_any |= unlink_stale_file(dir_fd, name, deadline, first_err);
            continue;
        }
        if let Some(lock_name) = name.strip_suffix(".owner") {
            let st_owner_before = match statat(dir_fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(st) => st,
                Err(rustix::io::Errno::NOENT) => continue,
                Err(e) => {
                    first_err.get_or_insert_with(|| format!("stat {name}: {e}"));
                    continue;
                }
            };
            if !FileType::from_raw_mode(st_owner_before.st_mode).is_file() {
                continue;
            }
            let bytes = match read_regular_in_dirfd(dir_fd, name, 8192) {
                Ok(b) => b,
                Err(e) => {
                    first_err.get_or_insert_with(|| format!("read {name}: {e}"));
                    continue;
                }
            };
            let owner_pid = serde_json::from_slice::<Value>(&bytes)
                .ok()
                .and_then(|v| v.get("pid").and_then(Value::as_u64))
                .and_then(|p| u32::try_from(p).ok());

            let confirmed_stale = match openat(
                dir_fd,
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
                        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
                            match lfile.try_lock() {
                                Ok(()) => {
                                    drop(lfile);
                                    true
                                }
                                Err(std::fs::TryLockError::WouldBlock) => {
                                    serde_json::from_slice::<crate::control::LockOwner>(&bytes)
                                        .is_ok_and(|o| {
                                            let boot = current_boot_id();
                                            (!boot.is_empty()
                                                && !o.boot_id.is_empty()
                                                && o.boot_id != boot)
                                                || o.pid == 0
                                                || !pid_exists_fallback(o.pid)
                                        })
                                }
                                Err(_) => false,
                            }
                        }
                        Err(_)
                            if af_sandbox::cgroup::read_scope_json_in_dir(dir_fd, true)
                                .is_ok_and(|cfg| {
                                    cfg.is_some_and(|cfg| cfg.grade == af_sandbox::cgroup::GRADE_C)
                                }) =>
                        {
                            serde_json::from_slice::<crate::control::LockOwner>(&bytes).is_ok_and(
                                |o| {
                                    let boot = current_boot_id();
                                    (!boot.is_empty() && !o.boot_id.is_empty() && o.boot_id != boot)
                                        || (o.start_time > 0
                                            && !af_sandbox::still_running(o.pid, o.start_time))
                                },
                            )
                        }
                        Err(e) => {
                            first_err.get_or_insert_with(|| format!("proc_locks:{name}:{e}"));
                            false
                        }
                    }
                }
                Err(rustix::io::Errno::NOENT) => true,
                Err(e) => {
                    first_err.get_or_insert_with(|| format!("open {lock_name}: {e}"));
                    false
                }
            };

            if confirmed_stale
                && Instant::now() < deadline
                && let Ok(st_after) = statat(dir_fd, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)
                && st_after.st_dev == st_owner_before.st_dev
                && st_after.st_ino == st_owner_before.st_ino
            {
                removed_any |= unlink_stale_file(dir_fd, name, deadline, first_err);
            }
        }
    }
    removed_any
}

fn unlink_stale_file(
    dir_fd: &OwnedFd,
    name: &str,
    deadline: Instant,
    first_err: &mut Option<String>,
) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    match unlinkat(dir_fd, name, AtFlags::empty()) {
        Ok(()) => true,
        Err(rustix::io::Errno::NOENT) => false,
        Err(e) => {
            first_err.get_or_insert_with(|| format!("unlink {name}: {e}"));
            false
        }
    }
}

fn sweep_common_agent_flow_stale_owners(common: &Path, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let dir_path = common.join("agent-flow");
    let Ok(dir_fd) = rustix::fs::open(
        &dir_path,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return Instant::now() < deadline;
    };
    let Ok(mut dir) = Dir::read_from(&dir_fd) else {
        return Instant::now() < deadline;
    };
    let mut names = Vec::new();
    for entry in dir.by_ref().flatten() {
        if Instant::now() >= deadline {
            return false;
        }
        if let Ok(n) = entry.file_name().to_str()
            && (n.ends_with(".owner") || n.contains(".owner.tmp-"))
        {
            names.push(n.to_owned());
        }
    }
    drop(dir);
    if !names.is_empty() && Instant::now() < deadline {
        let mut _err = None;
        let _ = cleanup_owner_files_in_dirfd(&dir_fd, &names, deadline, &mut _err);
    }
    Instant::now() < deadline
}

#[cfg(all(test, target_os = "linux"))]
pub fn cleanup_stale_files_in_run_dir(
    common: &Path,
    rid: &str,
    timer_cap: Duration,
    stop_active_timer: bool,
    done_out: &mut Vec<String>,
) -> Result<(), String> {
    cleanup_stale_files_in_run_dir_inner(
        common,
        rid,
        Instant::now() + timer_cap,
        stop_active_timer,
        false,
        done_out,
    )
}

fn cleanup_stale_files_in_run_dir_inner(
    common: &Path,
    rid: &str,
    deadline: Instant,
    stop_active_timer: bool,
    self_holds_guard_lock: bool,
    done_out: &mut Vec<String>,
) -> Result<(), String> {
    if Instant::now() >= deadline {
        return Err("budget_expired".to_owned());
    }
    let dir_fd = match open_run_dirfd_nofollow(common, rid) {
        Ok(fd) => fd,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(format!("open run dir: {e}")),
    };

    let mut names: Vec<String> = Vec::new();
    let mut has_prepared = false;
    let mut first_err: Option<String> = None;
    let mut dir = Dir::read_from(&dir_fd).map_err(|e| format!("read run dir: {e}"))?;
    while Instant::now() < deadline
        && let Some(entry) = dir.next()
    {
        let e = match entry {
            Ok(e) => e,
            Err(err) => {
                first_err.get_or_insert_with(|| format!("read run dir entry: {err}"));
                continue;
            }
        };
        let Ok(name) = e.file_name().to_str() else {
            first_err.get_or_insert_with(|| "run_dir_non_utf8_entry".to_owned());
            continue;
        };
        if name == "." || name == ".." {
            continue;
        }
        has_prepared |= name == crate::store::PREPARED_LEDGER_SYNC || is_prepared_ledger_name(name);
        names.push(name.to_owned());
    }
    drop(dir);

    let mut removed_any = cleanup_owner_files_in_dirfd(&dir_fd, &names, deadline, &mut first_err);
    match scope::remove_pause_request_residue(common, rid, deadline) {
        Ok(removed) => removed_any |= removed,
        Err(e) => {
            first_err.get_or_insert_with(|| format!("remove pause.request residue: {e}"));
        }
    }
    if has_prepared && Instant::now() < deadline {
        let result = (|| -> io::Result<bool> {
            let dir = RunDir::open(common, rid)?;
            if !dir.same_directory_fd(&dir_fd)? {
                return Err(io::Error::other("run directory replaced"));
            }
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let lock = dir.lock_until(deadline)?;
            dir.cleanup_prepared_ledgers(&lock, deadline)
        })();
        match result {
            Ok(removed) => removed_any |= removed,
            Err(e) => {
                first_err.get_or_insert_with(|| format!("prepared ledger cleanup: {e}"));
            }
        }
    }
    let mut guard_pid_held_by_other = false;
    let mut has_timer_unit = false;
    for name in names {
        if Instant::now() >= deadline {
            break;
        }
        if intent_tmp_owner_dead(&name) || is_dead_leader_ff_tmp(&name) {
            removed_any |= unlink_stale_file(&dir_fd, &name, deadline, &mut first_err);
            continue;
        }
        if name == "pause.request" {
            match cleanup_stale_pause_request(common, rid, deadline) {
                Ok(true) => removed_any = true,
                Ok(false) => {}
                Err(e) => {
                    first_err.get_or_insert_with(|| format!("pause_request:{e}"));
                }
            }
            continue;
        }
        if name == "guard.pid" {
            if self_holds_guard_lock {
                // The running guard itself holds `guard.lock` and unlinks `guard.pid` + stops
                // `timer.unit` upon exiting after convergence.
                continue;
            }
            // Hold `guard.lock` via `try_lock()` BEFORE unlinking `guard.pid` so a newly-starting
            // guard's `guard.pid` can NEVER be deleted out from under it (#184 B7)!
            match openat(
                &dir_fd,
                "guard.lock",
                OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
                Mode::empty(),
            ) {
                Ok(lfd) => {
                    let lfile = File::from(lfd);
                    if lfile.try_lock().is_ok() {
                        removed_any |= unlink_stale_file(&dir_fd, &name, deadline, &mut first_err);
                    } else {
                        guard_pid_held_by_other = true;
                    }
                }
                Err(rustix::io::Errno::NOENT) => {
                    // NEVER unlink `guard.pid` locklessly: serialize via `guard.lock` (#189 B4).
                    if Instant::now() >= deadline {
                        break;
                    }
                    match open_run_guard_lock_in_dirfd(&dir_fd) {
                        Ok(lfile) => {
                            if lfile.try_lock().is_ok() {
                                removed_any |=
                                    unlink_stale_file(&dir_fd, &name, deadline, &mut first_err);
                            } else {
                                guard_pid_held_by_other = true;
                            }
                        }
                        Err(e) => {
                            guard_pid_held_by_other = true;
                            first_err.get_or_insert_with(|| format!("open guard.lock: {e}"));
                        }
                    }
                }
                Err(e) => {
                    guard_pid_held_by_other = true;
                    first_err.get_or_insert_with(|| format!("open guard.lock: {e}"));
                }
            }
            continue;
        }
        if name == "timer.unit" {
            // Defer `timer.unit` handling until after the full directory scan so `readdir`
            // entry order never races against `guard.pid` / `guard.lock` inspection.
            has_timer_unit = true;
        }
    }

    if Instant::now() < deadline
        && !guard_pid_held_by_other
        && has_timer_unit
        && !self_holds_guard_lock
        && let Ok(lfd) = openat(
            &dir_fd,
            "guard.lock",
            OFlags::RDWR | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
        )
        && File::from(lfd).try_lock().is_err()
    {
        guard_pid_held_by_other = true;
    }

    if guard_pid_held_by_other {
        // Another guard holds `guard.lock` (so `guard.pid` was retained): do NOT stop or unlink
        // `timer.unit` while that guard is active, and record why so cleanup isn't falsely
        // treated as timer-safe/converged if that guard later crashes.
        first_err.get_or_insert_with(|| {
            if has_timer_unit {
                "guard_lock_held_timer_retained".to_owned()
            } else {
                "guard_lock_held".to_owned()
            }
        });
    } else if has_timer_unit && !self_holds_guard_lock && Instant::now() < deadline {
        match acquire_rearm_lock_in_dirfd(&dir_fd, deadline) {
            Ok(_rearm_lock) => {
                let stop_ok = if stop_active_timer {
                    stop_os_timer_in_dirfd(&dir_fd, rid, deadline)
                } else {
                    true
                };
                let state = if Instant::now() < deadline {
                    timer_unit_state_bounded_in_dirfd(&dir_fd, Some(rid), deadline)
                } else {
                    TimerUnitState::Indeterminate
                };
                match state {
                    TimerUnitState::Inactive => {
                        removed_any |=
                            unlink_stale_file(&dir_fd, "timer.unit", deadline, &mut first_err);
                    }
                    TimerUnitState::Indeterminate => {
                        first_err.get_or_insert_with(|| {
                            if !stop_ok {
                                "timer_stop_failed".to_owned()
                            } else {
                                "timer_state_indeterminate".to_owned()
                            }
                        });
                    }
                    TimerUnitState::Active => {
                        if stop_active_timer {
                            first_err.get_or_insert_with(|| {
                                if !stop_ok {
                                    "timer_stop_failed".to_owned()
                                } else {
                                    "timer_still_active".to_owned()
                                }
                            });
                        }
                    }
                    TimerUnitState::Absent => {}
                }
            }
            Err(e) => {
                first_err.get_or_insert(e);
            }
        }
    }

    if !has_prepared
        && Instant::now() < deadline
        && let Err(e) = fsync(&dir_fd)
    {
        first_err.get_or_insert_with(|| format!("prepared ledger cleanup: {e}"));
    }
    if removed_any {
        push_done_once(done_out, "stale_files");
    }
    if Instant::now() >= deadline {
        return Err(first_err.map_or_else(
            || "budget_expired".to_owned(),
            |e| format!("{e} (budget_expired)"),
        ));
    }
    if let Some(e) = first_err {
        Err(e)
    } else {
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// OS Timer (systemd-run --user, CONTRACTS.md §6.6, exact #62 unit name, #184 M15/M16)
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

/// Validate that `timer.unit` equals exact `#62` unit `afdesk-reconcile-<run>[.timer]`.
#[cfg(any(target_os = "linux", test))]
fn valid_timer_unit_for_run(raw: &str, run: &str) -> Option<String> {
    let trimmed = raw.trim();
    let base = trimmed.strip_suffix(".timer").unwrap_or(trimmed);
    let expected = format!("afdesk-reconcile-{run}");
    if base == expected {
        Some(format!("{expected}.timer"))
    } else {
        None
    }
}

#[cfg(target_os = "linux")]
fn running_inside_reconcile_service(run: &str) -> bool {
    let expected = format!("afdesk-reconcile-{run}.service");
    fs::read_to_string("/proc/self/cgroup")
        .ok()
        .is_some_and(|cg| cg.contains(&expected))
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
    let now = Instant::now();
    if now >= deadline {
        return false;
    }
    let _ = control::run_systemctl_bounded(
        &[
            "--user",
            "reset-failed",
            &format!("{unit}.timer"),
            &format!("{unit}.service"),
        ],
        deadline.min(now + Duration::from_millis(200)),
    );
    let mut cmd = Command::new(systemd_run);
    control::apply_xdg_runtime_fallback(&mut cmd);
    cmd.args([
        "--user",
        "--quiet",
        "--collect",
        "--property=KillMode=process",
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
    #[cfg(feature = "test-seams")]
    if let (Ok(spec), Ok(log)) = (
        std::env::var("AF_TEST_FAULT"),
        std::env::var("AF_TEST_FAULT_LOG"),
    ) && spec
        .split(',')
        .any(|entry| entry.trim() == CLAIM_HANG_FAULT)
    {
        cmd.arg(format!("--setenv=AF_TEST_FAULT={CLAIM_HANG_FAULT}"))
            .arg(format!("--setenv=AF_TEST_FAULT_LOG={log}"));
    }
    cmd.arg("--")
        .arg(abs_exe)
        .args(["reconcile", "--run", run, "--rearm"]);
    run_systemd_run_bounded(cmd, deadline)
}

#[cfg(target_os = "linux")]
fn run_systemd_run_bounded(mut cmd: Command, deadline: Instant) -> bool {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let now = Instant::now();
    if now >= deadline {
        return false;
    }
    let wait_dl = deadline.min(now + Duration::from_secs(2));
    let Ok(mut child) = cmd.spawn() else {
        return false;
    };
    loop {
        match child.try_wait() {
            Ok(Some(st)) => return st.success(),
            Ok(None) => {
                let remaining = wait_dl.saturating_duration_since(Instant::now());
                if remaining.is_zero() {
                    let _ = child.kill();
                    let _ = child.wait();
                    return false;
                }
                std::thread::sleep(remaining.min(Duration::from_millis(15)));
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                return false;
            }
        }
    }
}

#[cfg(target_os = "linux")]
fn resolve_run_state_root(dir_fd: &OwnedFd) -> Option<PathBuf> {
    match af_sandbox::cgroup::read_scope_json_in_dir(dir_fd, true).ok()? {
        Some(sj) => sj.state_root,
        None => {
            af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok()
        }
    }
}

/// Arm per-run OS timer using the EXACT `#62` unit name `afdesk-reconcile-<full-36-UUID>`,
/// serialized under `<run_dir>/reconcile.rearm.lock` across `stop -> reset-failed -> register -> write timer.unit`,
/// strictly bounded by `deadline` (#184 M15, #185 m2).
///
/// When `force_rearm == true` and invoked from INSIDE `afdesk-reconcile-<run>.service`, spawns a
/// detached `--internal-rearm-timer` helper that waits up to 2s for this `.service` process to
/// exit (allowing systemd `--collect` to release the unit name) and then re-registers the exact
/// same `afdesk-reconcile-<run>` timer!
pub(crate) fn arm_os_timer_with_deadline(
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: Instant,
    force_rearm: bool,
) -> bool {
    arm_os_timer_impl(leader, common, run, deadline, force_rearm, true)
}

fn arm_os_timer_impl(
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: Instant,
    force_rearm: bool,
    allow_detach: bool,
) -> bool {
    if seams::disabled("timer") {
        return false;
    }
    if Instant::now() >= deadline {
        return false;
    }
    #[cfg(target_os = "linux")]
    {
        if !systemd_user_timer_available_until(deadline) {
            return false;
        }
        let Some(systemd_run) = fixed_systemd_run_path() else {
            return false;
        };
        let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
            return false;
        };
        let Some(sr) = resolve_run_state_root(&dir_fd) else {
            return false;
        };

        // If we are running inside `afdesk-reconcile-<run>.service` during `--rearm`, hand off
        // exact-name re-registration to a separate transient helper unit so this `.service`
        // reaches 0 live processes and `--collect` frees `afdesk-reconcile-<run>` (#189 #12).
        // Respects `--already-detached` (`allow_detach == false`) so helper never self-recurses.
        if force_rearm && allow_detach && running_inside_reconcile_service(run) {
            match read_rearm_counter_in_dirfd(&dir_fd) {
                Ok(n) if n < REARM_CAP => {}
                _ => return false,
            }
            let Ok(exe) = std::env::current_exe() else {
                return false;
            };
            let abs_leader = normalize_path(leader);
            let abs_sr = normalize_path(&sr);
            let abs_exe = normalize_path(&exe);
            let my_pid = std::process::id();
            let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(0);
            let helper_unit = format!("afdesk-rearm-{run}-{my_pid}-{my_start}");
            let mut cmd = Command::new(systemd_run);
            control::apply_xdg_runtime_fallback(&mut cmd);
            cmd.args([
                "--user",
                "--quiet",
                "--collect",
                "--no-block",
                "--property=KillMode=process",
                "--unit",
                &helper_unit,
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
            for (k, v) in seams::active_test_env_pairs() {
                cmd.arg(format!("--setenv={k}={v}"));
            }
            cmd.arg("--").arg(abs_exe).args([
                "reconcile",
                "--internal-rearm-timer",
                "--already-detached",
                "--run",
                run,
                "--internal-guard-spawner",
                &format!("{my_pid}:{my_start}"),
            ]);
            return run_systemd_run_bounded(cmd, deadline);
        }

        // Serialize `counter -> stop -> reset-failed -> register -> write timer.unit` under `reconcile.rearm.lock`.
        let Ok(_lock_file) = acquire_rearm_lock_in_dirfd(&dir_fd, deadline) else {
            return false;
        };
        if Instant::now() >= deadline {
            return false;
        }

        if !force_rearm
            && timer_unit_state_bounded_in_dirfd(
                &dir_fd,
                Some(run),
                deadline.min(Instant::now() + Duration::from_millis(300)),
            ) == TimerUnitState::Active
        {
            return true;
        }
        if force_rearm {
            match bump_rearm_counter_under_lock_in_dirfd(&dir_fd, false) {
                Ok(n) if n <= REARM_CAP => {}
                _ => return false,
            }
            let _ = stop_os_timer_in_dirfd(
                &dir_fd,
                run,
                deadline.min(Instant::now() + Duration::from_millis(250)),
            );
        }

        let abs_leader = normalize_path(leader);
        let abs_sr = normalize_path(&sr);
        let Ok(exe) = std::env::current_exe() else {
            return false;
        };
        let abs_exe = normalize_path(&exe);

        let unit = timer_unit_name(run);
        let max_attempts = if force_rearm { 5 } else { 1 };
        let mut spawned = false;
        for attempt in 0..max_attempts {
            if spawn_systemd_timer_unit(
                systemd_run,
                &unit,
                &abs_leader,
                &abs_sr,
                &abs_exe,
                run,
                deadline,
            ) {
                spawned = true;
                break;
            }
            if attempt + 1 < max_attempts
                && deadline.saturating_duration_since(Instant::now()) > Duration::from_millis(250)
            {
                std::thread::sleep(Duration::from_millis(120));
            } else {
                break;
            }
        }
        if !spawned {
            return false;
        }
        if write_file_in_dirfd_atomic(&dir_fd, "timer.unit", format!("{unit}\n").as_bytes())
            .is_err()
        {
            // Roll back the timer unit bounded by remaining `deadline` (#184 M15, #189 #14).
            let _ = control::run_systemctl_bounded(
                &["--user", "stop", &format!("{unit}.timer")],
                deadline.min(Instant::now() + Duration::from_millis(200)),
            );
            return false;
        }
        true
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (leader, common, run, deadline, force_rearm, allow_detach);
        false
    }
}

/// Detached post-service helper that waits for the parent `afdesk-reconcile-<run>.service`
/// process to exit so systemd `--collect` frees `afdesk-reconcile-<run>`, then re-arms the
/// exact `#62` unit name. Enforces in-scope caller check, non-converged check, 20-cap, and
/// non-zero exit on failure (#189 B6, #12).
fn pending_run_cleanups_ro_until(
    leader: &Path,
    common: &Path,
    deadline: Instant,
    only_run: Option<&str>,
) -> (Vec<Value>, bool) {
    board::pending_run_cleanups_ro_with_budget(
        leader,
        common,
        only_run,
        Some(deadline),
        |idx, total| {
            let now = Instant::now();
            if now >= deadline {
                return None;
            }
            let rem_runs = total.saturating_sub(idx).max(1);
            Some(
                deadline
                    .saturating_duration_since(now)
                    .checked_div(rem_runs)
                    .unwrap_or_default()
                    .min(Duration::from_millis(250)),
            )
        },
    )
}

pub(crate) fn grade_c_terminal_cleanup_complete(
    leader: &Path,
    common: &Path,
    run: &str,
    deadline: Instant,
) -> bool {
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return false;
    };
    if ["guard.pid", "timer.unit"].iter().any(|name| {
        !matches!(
            statat(&dir_fd, *name, AtFlags::SYMLINK_NOFOLLOW),
            Err(rustix::io::Errno::NOENT)
        )
    }) {
        return false;
    }
    let Ok(Some(bytes)) = read_run_ledger_checked(common, run) else {
        return false;
    };
    let read = af_core::read(&bytes, run);
    if read.error.is_some() || !runsel::ended(&read.ledger.records) {
        return false;
    }
    let (rows, complete) = pending_run_cleanups_ro_until(leader, common, deadline, Some(run));
    if !matches!(claim::exists_checked(leader, run), Ok(false))
        || !complete
        || !rows.is_empty()
        || Instant::now() >= deadline
    {
        return false;
    }
    let mut pending = Vec::new();
    verify_abort_intent_durability(common, run, deadline, &mut pending);
    pending.is_empty()
}

fn run_internal_rearm_timer(
    run: &str,
    spawner: Option<(u32, u64)>,
    _already_detached: bool,
) -> Outcome {
    let w = lifecycle::here()?;
    caller_is_in_scope_fail_closed(&w.common, Some(run))?;
    let dl = Instant::now() + Duration::from_secs(6);
    let wait_dl = dl.min(Instant::now() + Duration::from_secs(3));
    if let Some((spid, sstart)) = spawner
        && spid > 0
    {
        while Instant::now() < wait_dl {
            let alive = if sstart > 0 {
                af_sandbox::still_running(spid, sstart)
            } else {
                pid_exists_fallback(spid)
            };
            if !alive {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        // Brief pause for systemd to finish collecting the exited transient `.service`.
        std::thread::sleep(Duration::from_millis(120));
    }
    if !run_needs_rearm(&w.leader, &w.common, run, dl) {
        return Ok((
            line(&json!({"rearm_timer": false, "reason": "converged", "run": run})),
            1,
        ));
    }
    let registration_dl = Instant::now() + Duration::from_secs(3);
    let ok = arm_os_timer_impl(&w.leader, &w.common, run, registration_dl, true, false);
    Ok((
        line(&json!({"rearm_timer": ok, "run": run})),
        if ok { 0 } else { 1 },
    ))
}

fn run_needs_rearm(leader: &Path, common: &Path, run: &str, dl: Instant) -> bool {
    if seams::fault_fail_quiet("reconcile.read") {
        return true;
    }
    let (rows, complete) = pending_run_cleanups_ro_until(leader, common, dl, Some(run));
    !complete
        || !rows.is_empty()
        || !control::cleanup_empty_committed_start_scopes(common, Some(run), dl)
            .pending
            .is_empty()
}

#[cfg(target_os = "linux")]
fn stop_os_timer_in_dirfd(dir_fd: &OwnedFd, run: &str, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let Ok(bytes) = read_regular_in_dirfd(dir_fd, "timer.unit", 4096) else {
        return true;
    };
    let Ok(text) = std::str::from_utf8(&bytes) else {
        return false;
    };
    let Some(timer_name) = valid_timer_unit_for_run(text, run) else {
        return false;
    };
    matches!(
        control::run_systemctl_bounded(
            &["--user", "stop", &timer_name],
            deadline.min(Instant::now() + Duration::from_millis(300)),
        ),
        Some(0) | Some(5)
    )
}

#[cfg(not(target_os = "linux"))]
fn stop_os_timer_in_dirfd(_dir_fd: &OwnedFd, _run: &str, _deadline: Instant) -> bool {
    true
}

// ---------------------------------------------------------------------------
// Run Guard Daemon (CONTRACTS.md §6.6, #184 B7/M16, #185 m14)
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

fn open_existing_run_guard_lock_in_dirfd(dir_fd: &OwnedFd) -> io::Result<File> {
    let fd = openat(
        dir_fd,
        "guard.lock",
        OFlags::RDWR | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let st = fstat(&fd)?;
    if !FileType::from_raw_mode(st.st_mode).is_file() {
        return Err(io::Error::other("guard.lock is not a regular file"));
    }
    Ok(File::from(fd))
}

fn probe_run_guard_lock(dir_fd: &OwnedFd, run_dir: &Path) -> GuardLockState {
    match open_existing_run_guard_lock_in_dirfd(dir_fd) {
        Ok(file) => match file.try_lock() {
            Ok(()) => GuardLockState::Vacant,
            Err(std::fs::TryLockError::WouldBlock) => {
                inspect_guard_lock_state(run_dir, control::GuardRecordFallback::Probe)
            }
            Err(std::fs::TryLockError::Error(_)) => GuardLockState::Indeterminate,
        },
        Err(error) if error.kind() == io::ErrorKind::NotFound => GuardLockState::Vacant,
        Err(_) => GuardLockState::Indeterminate,
    }
}

/// Evict an invalid run guard (stopped `T`/`t`, in-scope, or age >= 150s) pinned to the exact
/// verified `(pid, start_time)` holding `guard.lock`. Only unlinks `guard.pid` while holding
/// `try_lock()` on `guard.lock` so a newly-starting guard's `guard.pid` is never deleted (#184 B7).
pub fn evict_invalid_guard_if_present(common: &Path, run: &str, deadline: Instant) -> bool {
    if Instant::now() >= deadline {
        return false;
    }
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return false;
    };
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let GuardLockState::Invalid {
        pid,
        start_time: Some(st),
    } = inspect_guard_lock_state(&run_dir, control::GuardRecordFallback::Probe)
    else {
        return false;
    };
    if st == 0 {
        return false;
    }
    let Ok(lock_file) = open_existing_run_guard_lock_in_dirfd(&dir_fd) else {
        return false;
    };
    let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
    let killed =
        control::kill_invalid_guard_holder(&run_dir, &lock_file, pid, st, kill_dl).unwrap_or(false);
    if killed && lock_file.try_lock().is_ok() {
        let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
    }
    killed
}

#[cfg(any(feature = "test-seams", test))]
const CLAIM_HANG_FAULT: &str = "reconcile.claim:hang";

#[cfg(any(feature = "test-seams", test))]
fn filter_guard_fault_env(spec: &str) -> Option<String> {
    let kept: Vec<&str> = spec
        .split(',')
        .map(str::trim)
        .filter(|entry| entry.starts_with("guard.") || *entry == CLAIM_HANG_FAULT)
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(kept.join(","))
    }
}

/// True when `pending` entry is solely Step 8 reporting `guard.lock` held by a live guard.
pub(crate) fn is_guard_lock_held_stale_pending(v: &Value) -> bool {
    v.get("what").and_then(Value::as_str) == Some("stale_files")
        && matches!(
            v.get("why").and_then(Value::as_str),
            Some("guard_lock_held" | "guard_lock_held_timer_retained")
        )
}

/// Cleanup recovery actors (`timer.unit` + live guard) ONLY when all non-guard-lock items are
/// already clean; otherwise leave `guard` and `timer` armed so background recovery finishes.
pub(crate) fn cleanup_converged_abort_actors_if_ready(
    common: &Path,
    run: &str,
    dl: Instant,
    all_pending: &mut Vec<Value>,
) {
    let non_guard_pending = all_pending
        .iter()
        .any(|v| !is_guard_lock_held_stale_pending(v));
    if non_guard_pending {
        return;
    }
    all_pending.clear();
    for (what, why) in cleanup_recovery_actors_on_converged_abort(common, run, dl) {
        all_pending.push(json!({"what": what, "why": why}));
    }
}

/// Variant for converged `af abort`: preserves another active non-stopped spawner's guard
/// (`CONTRACTS.md §6.6`) while briefly awaiting that concurrent spawner's own finish/cleanup
/// before reporting `guard_cleanup_pending` (`rc=4`).
pub(crate) fn cleanup_converged_abort_actors_for_abort(
    common: &Path,
    run: &str,
    dl: Instant,
    all_pending: &mut Vec<Value>,
) {
    cleanup_converged_abort_actors_if_ready(common, run, dl, all_pending);
    if all_pending.is_empty() {
        return;
    }
    let wait_dl = dl.min(Instant::now() + Duration::from_secs(5));
    while Instant::now() < wait_dl
        && all_pending.iter().all(|v| {
            matches!(
                v.get("what").and_then(Value::as_str),
                Some("timer" | "guard")
            )
        })
        && all_pending
            .iter()
            .any(|v| v.get("what").and_then(Value::as_str) == Some("guard"))
    {
        let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
            break;
        };
        let active_other = guard_owned_by_other_active_spawner(&dir_fd);
        drop(dir_fd);
        if active_other {
            std::thread::sleep(Duration::from_millis(25));
        }
        let rem_actors = cleanup_recovery_actors_on_converged_abort(common, run, dl);
        all_pending.clear();
        for (what, why) in rem_actors {
            all_pending.push(json!({"what": what, "why": why}));
        }
        if !active_other {
            break;
        }
    }
}

enum GuardLaunch {
    AlreadyValid,
    Spawned,
    PendingStart,
    Failed,
}

fn spawn_detached_run_guard(leader: &Path, common: &Path, run: &str, pass_spawner: bool) -> bool {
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
    let run_dir = common.join("agent-flow").join("runs").join(run);
    if let Ok(Some(sj)) = af_sandbox::cgroup::read_scope_json(&run_dir)
        && let Some(sr) = sj.state_root
    {
        cmd.env("AGENT_FLOW_STATE_ROOT", sr);
    }
    #[cfg(feature = "test-seams")]
    if let Ok(raw) = std::env::var("AF_TEST_FAULT") {
        match filter_guard_fault_env(&raw) {
            Some(filtered) => {
                cmd.env("AF_TEST_FAULT", filtered);
            }
            None => {
                cmd.env_remove("AF_TEST_FAULT");
            }
        }
    }
    af_sandbox::spawn_detached(&mut cmd).is_ok()
}

fn launch_run_guard_if_needed(
    leader: &Path,
    common: &Path,
    run: &str,
    evict_deadline: Instant,
    pass_spawner: bool,
) -> GuardLaunch {
    if !seams::disabled("inleaf_no_sweep") && principal::is_in_scope(Some(common), Some(run)) {
        return GuardLaunch::Failed;
    }
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return GuardLaunch::Failed;
    };
    let run_dir = common.join("agent-flow").join("runs").join(run);
    match inspect_guard_lock_state(&run_dir, control::GuardRecordFallback::Probe) {
        GuardLockState::Valid { .. } => return GuardLaunch::AlreadyValid,
        GuardLockState::Starting { .. } => return GuardLaunch::PendingStart,
        GuardLockState::Invalid {
            pid,
            start_time: Some(st),
        } if st > 0 => {
            if let Ok(lock_file) = open_existing_run_guard_lock_in_dirfd(&dir_fd) {
                let kill_dl = evict_deadline.min(Instant::now() + Duration::from_secs(2));
                if control::kill_invalid_guard_holder(&run_dir, &lock_file, pid, st, kill_dl)
                    .unwrap_or(false)
                {
                    if lock_file.try_lock().is_ok() {
                        let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
                    }
                } else {
                    return GuardLaunch::Failed;
                }
            } else {
                return GuardLaunch::Failed;
            }
        }
        GuardLockState::Invalid { .. } | GuardLockState::Indeterminate => {
            return GuardLaunch::Failed;
        }
        GuardLockState::Vacant => {}
    }
    if spawn_detached_run_guard(leader, common, run, pass_spawner) {
        GuardLaunch::Spawned
    } else {
        GuardLaunch::Failed
    }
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
    if !seams::disabled("inleaf_no_sweep") && principal::is_in_scope(Some(common), Some(run)) {
        return false;
    }
    if Instant::now() >= deadline {
        return false;
    }
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return false;
    };
    let wait_dl = deadline.min(Instant::now() + Duration::from_millis(500));
    let mut initial_state = probe_run_guard_lock(&dir_fd, &run_dir);
    while Instant::now() < wait_dl
        && matches!(
            initial_state,
            GuardLockState::Starting { .. } | GuardLockState::Indeterminate
        )
    {
        std::thread::sleep(
            wait_dl
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(15)),
        );
        initial_state = probe_run_guard_lock(&dir_fd, &run_dir);
    }
    match initial_state {
        GuardLockState::Valid { .. } => return true,
        GuardLockState::Invalid {
            pid,
            start_time: Some(st),
        } if st > 0 => {
            if let Ok(lock_file) = open_existing_run_guard_lock_in_dirfd(&dir_fd) {
                let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
                if control::kill_invalid_guard_holder(&run_dir, &lock_file, pid, st, kill_dl)
                    .unwrap_or(false)
                {
                    if lock_file.try_lock().is_ok() {
                        let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
                    }
                } else {
                    return false;
                }
            } else {
                return false;
            }
        }
        GuardLockState::Invalid { .. }
        | GuardLockState::Starting { .. }
        | GuardLockState::Indeterminate => return false,
        GuardLockState::Vacant => {}
    }
    if Instant::now() >= deadline {
        return matches!(
            inspect_guard_lock_state(&run_dir, control::GuardRecordFallback::Probe),
            GuardLockState::Valid { .. }
        );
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
    match af_sandbox::cgroup::read_scope_json_in_dir(&dir_fd, true) {
        Ok(Some(sj)) => {
            if let Some(sr) = sj.state_root {
                cmd.env("AGENT_FLOW_STATE_ROOT", sr);
            }
        }
        Ok(None) => {}
        Err(_) => return false,
    }
    #[cfg(feature = "test-seams")]
    if let Ok(raw) = std::env::var("AF_TEST_FAULT") {
        match filter_guard_fault_env(&raw) {
            Some(filtered) => {
                cmd.env("AF_TEST_FAULT", filtered);
            }
            None => {
                cmd.env_remove("AF_TEST_FAULT");
            }
        }
    }
    if Instant::now() >= deadline || af_sandbox::spawn_detached(&mut cmd).is_err() {
        return false;
    }
    let handshake_dl = deadline.min(Instant::now() + Duration::from_millis(800));
    while Instant::now() < handshake_dl {
        if run_guard_is_valid(&run_dir) {
            return true;
        }
        std::thread::sleep(
            handshake_dl
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(15)),
        );
    }
    run_guard_is_valid(&run_dir)
}

fn spawner_actively_running(meta: &RunGuardPidMeta) -> bool {
    let Some(spid) = meta
        .spawner_pid
        .filter(|&p| p > 0 && p != std::process::id())
    else {
        return false;
    };
    if crate::control::pid_is_stopped(spid) {
        return false;
    }
    match meta.spawner_start_time.filter(|&st| st > 0) {
        Some(st) => af_sandbox::still_running(spid, st),
        None => false,
    }
}

fn guard_owned_by_other_active_spawner(dir_fd: &rustix::fd::OwnedFd) -> bool {
    if let Ok(bytes) = read_regular_in_dirfd(dir_fd, "guard.pid", 4096)
        && let Ok(meta) = serde_json::from_slice::<RunGuardPidMeta>(&bytes)
        && meta.start_time > 0
        && !meta.boot_id.is_empty()
        && meta.boot_id == current_boot_id()
        && af_sandbox::still_running(meta.pid, meta.start_time)
        && spawner_actively_running(&meta)
    {
        return true;
    }
    statat(dir_fd, "guard.pid", AtFlags::SYMLINK_NOFOLLOW).is_err()
        && open_existing_run_guard_lock_in_dirfd(dir_fd)
            .is_ok_and(|lock_file| lock_file.try_lock().is_err())
}

/// Called right before returning converged `Ok(..., 0)` from `af abort` or non-guard `reconcile`:
/// - Protects a valid guard and its `timer.unit` while another active (non-dead, non-stopped)
///   spawner is still running (`CONTRACTS.md §6.6` L527), while allowing self-spawned or
///   dead/stopped-spawner guards to be cleaned up.
/// - Stops the run's OS timer (unlinks `timer.unit` ONLY when confirmed stopped/inactive, #184 M14).
/// - Verifies `guard.pid` matches the live FLOCK holder of `guard.lock` via `pidfd` before
///   terminating it cleanly, then acquires `guard.lock` `try_lock()` BEFORE unlinking `guard.pid`
///   (and NEVER unlinks `guard.lock` inode, #184 B7).
///
/// Bounded by `dl` (`#51` B2, M1). Returns any cleanup items (`"timer"`, `"guard"`, `"stale_files"`)
/// that remain active/unconfirmed so callers exit `4` with accurate `pending`/`recovery` instead of
/// silently hiding leftover actors.
pub(crate) fn cleanup_recovery_actors_on_converged_abort(
    common: &Path,
    run: &str,
    dl: Instant,
) -> Vec<(&'static str, String)> {
    let mut left = Vec::new();
    let Ok(dir_fd) = open_run_dirfd_nofollow(common, run) else {
        return left;
    };

    // CONTRACTS.md §6.6 (L527): keep a valid guard and its timer untouched while a different active
    // (non-dead, non-stopped) spawner is still running; allow self or dead/stopped spawner cleanup.
    if guard_owned_by_other_active_spawner(&dir_fd) {
        if statat(&dir_fd, "timer.unit", AtFlags::SYMLINK_NOFOLLOW).is_ok() {
            left.push(("timer", "timer_stop_pending".to_owned()));
        }
        left.push(("guard", "guard_cleanup_pending".to_owned()));
        return left;
    }

    if statat(&dir_fd, "timer.unit", AtFlags::SYMLINK_NOFOLLOW).is_ok() {
        let timer_dl = dl.min(Instant::now() + Duration::from_millis(500));
        if Instant::now() < timer_dl
            && let Ok(_rearm_lock) = acquire_rearm_lock_in_dirfd(&dir_fd, timer_dl)
            && stop_os_timer_in_dirfd(&dir_fd, run, timer_dl)
            && timer_unit_state_bounded_in_dirfd(&dir_fd, Some(run), timer_dl)
                == TimerUnitState::Inactive
            && Instant::now() < timer_dl
        {
            let _ = unlinkat(&dir_fd, "timer.unit", AtFlags::empty());
        }
        if statat(&dir_fd, "timer.unit", AtFlags::SYMLINK_NOFOLLOW).is_ok() {
            left.push(("timer", "timer_stop_pending".to_owned()));
        }
    }

    #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
    let mut guard_killed = false;
    let mut guard_unlinked = false;
    if statat(&dir_fd, "guard.pid", AtFlags::SYMLINK_NOFOLLOW).is_ok() {
        let guard_dl = dl.min(Instant::now() + Duration::from_millis(600));
        if Instant::now() < guard_dl {
            if let Ok(bytes) = read_regular_in_dirfd(&dir_fd, "guard.pid", 4096)
                && let Ok(meta) = serde_json::from_slice::<RunGuardPidMeta>(&bytes)
                && meta.start_time > 0
                && !meta.boot_id.is_empty()
                && meta.boot_id == current_boot_id()
                && af_sandbox::still_running(meta.pid, meta.start_time)
            {
                #[cfg(target_os = "linux")]
                let run_dir = common.join("agent-flow").join("runs").join(run);
                #[cfg(target_os = "linux")]
                if let Ok(lock_file) = open_existing_run_guard_lock_in_dirfd(&dir_fd)
                    && control::run_guard_flock_holders(
                        &run_dir,
                        &lock_file,
                        control::GuardRecordFallback::RequireKernel,
                    )
                    .is_ok_and(|holders| holders.contains(&meta.pid))
                    && let Some(pid) = rustix::process::Pid::from_raw(meta.pid as i32)
                    && let Ok(pidfd) =
                        rustix::process::pidfd_open(pid, rustix::process::PidfdFlags::empty())
                    && control::run_guard_flock_holders(
                        &run_dir,
                        &lock_file,
                        control::GuardRecordFallback::RequireKernel,
                    )
                    .is_ok_and(|holders| holders.contains(&meta.pid))
                    && af_sandbox::supervise::start_time_of(meta.pid) == Some(meta.start_time)
                    && Instant::now() < guard_dl
                {
                    let _ =
                        rustix::process::pidfd_send_signal(&pidfd, rustix::process::Signal::KILL);
                    let wait_dl = guard_dl.min(Instant::now() + Duration::from_millis(500));
                    while Instant::now() < wait_dl {
                        let slice = wait_dl
                            .saturating_duration_since(Instant::now())
                            .min(Duration::from_millis(25));
                        let ts = rustix::event::Timespec {
                            tv_sec: i64::try_from(slice.as_secs()).unwrap_or(0),
                            tv_nsec: i64::from(slice.subsec_nanos()),
                        };
                        let mut fds = [rustix::event::PollFd::new(
                            &pidfd,
                            rustix::event::PollFlags::IN,
                        )];
                        match rustix::event::poll(&mut fds, Some(&ts)) {
                            Ok(n) if n > 0 => {
                                guard_killed = true;
                                break;
                            }
                            Ok(_) => {}
                            Err(rustix::io::Errno::INTR) => continue,
                            Err(_) => break,
                        }
                    }
                }
                #[cfg(target_os = "macos")]
                if let Ok(pid) = i32::try_from(meta.pid)
                    && !spawner_actively_running(&meta)
                    && Instant::now() < guard_dl
                    && af_sandbox::groups::signal_process_at_start(
                        pid,
                        meta.start_time,
                        rustix::process::Signal::KILL,
                    )
                    .is_ok()
                {
                    let wait_dl = guard_dl.min(Instant::now() + Duration::from_millis(500));
                    while Instant::now() < wait_dl {
                        if matches!(
                            af_sandbox::groups::process_alive_at_start(pid, meta.start_time),
                            Ok(false)
                        ) {
                            guard_killed = true;
                            break;
                        }
                        std::thread::sleep(
                            wait_dl
                                .saturating_duration_since(Instant::now())
                                .min(Duration::from_millis(25)),
                        );
                    }
                }
            }
            if Instant::now() < guard_dl
                && statat(&dir_fd, "guard.pid", AtFlags::SYMLINK_NOFOLLOW).is_ok()
                && let Ok(lock_file) = open_existing_run_guard_lock_in_dirfd(&dir_fd)
            {
                let lock_dl = guard_dl.min(Instant::now() + Duration::from_millis(100));
                let slice = lock_dl.saturating_duration_since(Instant::now());
                if af_sandbox::flock_exclusive_slice(&lock_file, slice).unwrap_or(false)
                    && Instant::now() < guard_dl
                    && unlinkat(&dir_fd, "guard.pid", AtFlags::empty()).is_ok()
                {
                    guard_unlinked = true;
                }
            }
        }
        if statat(&dir_fd, "guard.pid", AtFlags::SYMLINK_NOFOLLOW).is_ok() {
            left.push(("guard", "guard_cleanup_pending".to_owned()));
        } else if guard_killed || guard_unlinked {
            // A killed or exiting guard may have held `run.lock` / `ledger.lock` mid-pass and left
            // a dead `*.owner` sidecar behind; immediately sweep dead-owner files now that it exited.
            let mut stale_done = Vec::new();
            let sweep_res = cleanup_stale_files_in_run_dir_inner(
                common,
                run,
                dl.min(Instant::now() + Duration::from_millis(200)),
                false,
                false,
                &mut stale_done,
            );
            if matches!(
                statat(&dir_fd, "timer.unit", AtFlags::SYMLINK_NOFOLLOW),
                Err(rustix::io::Errno::NOENT)
            ) {
                left.retain(|(w, _)| *w != "timer");
            }
            if let Err(e) = sweep_res
                && !(left.iter().any(|(w, _)| *w == "timer")
                    && matches!(
                        e.as_str(),
                        "timer_stop_failed" | "timer_state_indeterminate" | "timer_still_active"
                    ))
            {
                left.push(("stale_files", e));
            }
        }
    }
    left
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
    if !seams::disabled("inleaf_no_sweep")
        && caller_is_in_scope_fail_closed(&w.common, Some(run)).is_err()
    {
        return Ok((line(&json!({"guard": "in_scope_exit"})), 0));
    }
    let Ok(dir_fd) = open_run_dirfd_nofollow(&w.common, run) else {
        return Ok((line(&json!({"guard": "no_run_dir"})), 0));
    };
    let Ok(lock_file) = open_run_guard_lock_in_dirfd(&dir_fd) else {
        return Ok((line(&json!({"guard": "lock_open_failed"})), 0));
    };
    let lock_deadline = Instant::now() + Duration::from_secs(2);
    let run_dir = w.common.join("agent-flow").join("runs").join(run);
    while lock_file.try_lock().is_err() {
        if Instant::now() >= lock_deadline || run_guard_is_valid(&run_dir) {
            return Ok((line(&json!({"guard": "already_held"})), 0));
        }
        if !evict_invalid_guard_if_present(&w.common, run, lock_deadline) {
            std::thread::sleep(Duration::from_millis(15));
        }
    }

    let my_pid = std::process::id();
    let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(0);
    let meta = RunGuardPidMeta {
        pid: my_pid,
        start_time: my_start,
        since_boottime_ns: boottime_ns(),
        boot_id: current_boot_id(),
        spawner_pid: spawner.map(|(pid, _)| pid),
        spawner_start_time: spawner.and_then(|(_, st)| (st > 0).then_some(st)),
    };
    if let Ok(mut bytes) = serde_json::to_vec(&meta) {
        bytes.push(b'\n');
        let _ = write_file_in_dirfd_atomic(&dir_fd, "guard.pid", &bytes);
    }
    let _ = seams::fault("guard.started");

    let started = Instant::now();
    let max_dl = started + GUARD_MAX_RUN;

    let is_spawner_dead = || match spawner {
        Some((spid, sstart)) if spid > 0 && sstart > 0 => !af_sandbox::still_running(spid, sstart),
        Some((spid, _)) if spid > 0 => !pid_exists_fallback(spid),
        _ => true,
    };
    let is_spawner_stopped = || match spawner {
        Some((spid, _)) if spid > 0 => crate::control::pid_is_stopped(spid),
        _ => false,
    };

    // Yield up to one guard tick (2s) before the first pass so a healthy live `af abort`
    // spawner owns `run.lock`/`claim` cleanup and `reconcile.*` seams without contention,
    // breaking immediately on spawner exit/death or SIGSTOP (CONTRACTS.md §0, §6.6).
    if spawner.is_some() {
        let grace_dl = if seams::disabled("guard_parallel_reconcile") {
            max_dl
        } else {
            max_dl.min(started + GUARD_TICK)
        };
        while Instant::now() < grace_dl && !is_spawner_dead() && !is_spawner_stopped() {
            std::thread::sleep(Duration::from_millis(25));
        }
    }

    loop {
        let spawner_dead = is_spawner_dead();

        // CONTRACTS.md §12: 10s cap per guard pass (#185 m14).
        let pass_dl = max_dl.min(Instant::now() + GUARD_PASS_CAP);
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

        // CONTRACTS.md §6.6 (#184 M16): exit ONLY when BOTH spawner is dead AND converged!
        if converged && spawner_dead {
            let timer_dl = Instant::now() + Duration::from_millis(500);
            if statat(&dir_fd, "timer.unit", AtFlags::SYMLINK_NOFOLLOW).is_ok()
                && let Ok(_rearm_lock) = acquire_rearm_lock_in_dirfd(&dir_fd, timer_dl)
                && stop_os_timer_in_dirfd(&dir_fd, run, timer_dl)
                && timer_unit_state_bounded_in_dirfd(&dir_fd, Some(run), timer_dl)
                    == TimerUnitState::Inactive
            {
                let _ = unlinkat(&dir_fd, "timer.unit", AtFlags::empty());
            }
            if matches!(
                statat(&dir_fd, "timer.unit", AtFlags::SYMLINK_NOFOLLOW),
                Err(rustix::io::Errno::NOENT)
            ) {
                let _ = bump_rearm_counter_until(
                    &w.common,
                    run,
                    true,
                    Instant::now() + Duration::from_millis(200),
                );
                let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
                drop(lock_file);
                return Ok((line(&json!({"guard": "converged", "run": run})), 0));
            }
        }

        if Instant::now() >= max_dl {
            let _ = arm_os_timer_with_deadline(
                &w.leader,
                &w.common,
                run,
                Instant::now() + Duration::from_secs(5),
                false,
            );
            let _ = unlinkat(&dir_fd, "guard.pid", AtFlags::empty());
            drop(lock_file);
            return Ok((line(&json!({"guard": "handed_to_timer", "run": run})), 0));
        }

        // Sleep up to 2s between passes while unconverged recovery retries (waking early when spawner dies).
        let sleep_end = max_dl.min(Instant::now() + GUARD_TICK);
        while Instant::now() < sleep_end {
            if !spawner_dead && is_spawner_dead() {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

// ---------------------------------------------------------------------------
// Verb-Entry Sweep (CONTRACTS.md §6.6, strictly <= 2s total, #184 M17, #185 m3)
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
    sweep_repo_until(&leader, &common, exclude_run, sweep_deadline);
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
    if let Some(rid) = row.get("run").and_then(Value::as_str)
        && matches!(scope::read_abort_intent(common, rid), Ok(Some(_)))
    {
        return false;
    }
    true
}

fn pending_items_only_ledger_unreadable(items: &[Value]) -> bool {
    !items.is_empty()
        && items.iter().all(|v| {
            v.as_str() == Some("ledger_unreadable")
                || (v.get("what").and_then(Value::as_str) == Some("ledger_unreadable")
                    && v["why"] != "timeout")
        })
}

pub fn sweep_repo(leader: &Path, common: &Path) {
    if seams::disabled("sweep") {
        return;
    }
    let deadline_ns = monotonic_ns() + (SWEEP_CAP - SWEEP_REAP_RESERVE).as_nanos();
    let deadline = Instant::now() + SWEEP_CAP;
    if !run_bounded_entry_sweep(leader, common, deadline, deadline_ns) {
        hand_over_entry_discovery(leader, common, None, true);
        eprintln!(
            "af: cleanup_pending: entry sweep incomplete; inspect with `af doctor` or retry with `af reconcile --all`"
        );
    }
}

fn monotonic_ns() -> u128 {
    let now = rustix::time::clock_gettime(rustix::time::ClockId::Monotonic);
    now.tv_sec as u128 * 1_000_000_000 + now.tv_nsec as u128
}

fn run_bounded_entry_sweep(
    leader: &Path,
    common: &Path,
    deadline: Instant,
    deadline_ns: u128,
) -> bool {
    let Ok(exe) = af_install::self_exe() else {
        return false;
    };
    let mut command = Command::new(exe);
    command
        .arg(ENTRY_SWEEP)
        .arg(leader)
        .arg(common)
        .arg(deadline_ns.to_string())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let Ok(mut child) = af_sandbox::spawn_with_pdeathsig(&mut command) else {
        return false;
    };
    let work_deadline = deadline - SWEEP_REAP_RESERVE;
    let reap_deadline = deadline - SWEEP_REAP_RESERVE / 2;
    let mut killed = false;
    while let Ok(status) = child.try_wait() {
        if let Some(status) = status {
            return !killed && status.success();
        }
        let now = Instant::now();
        if !killed && now >= work_deadline {
            let _ = child.kill();
            killed = true;
        }
        let remaining =
            if killed { reap_deadline } else { work_deadline }.saturating_duration_since(now);
        if remaining.is_zero() {
            break;
        }
        std::thread::sleep(remaining.min(Duration::from_millis(5)));
    }
    let _ = child.kill();
    let _ = child.try_wait();
    false
}

fn hand_over_entry_discovery(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    recover_requests: bool,
) {
    if seams::disabled("sweep_handover") || seams::disabled("guard") {
        return;
    }
    let Ok(exe) = af_install::self_exe() else {
        return;
    };
    let mut command = Command::new(exe);
    command
        .arg(ENTRY_SWEEP)
        .arg(leader)
        .arg(common)
        .arg(if recover_requests {
            "handover"
        } else {
            "handover-runs"
        })
        .arg(exclude_run.unwrap_or(""));
    if let Err(e) = af_sandbox::spawn_detached(&mut command) {
        eprintln!("af: entry sweep handover failed: {e}");
    }
}

fn entry_pending_run(
    leader: &Path,
    common: &Path,
    rid: &str,
    timer_cap: Duration,
) -> Option<Value> {
    board::pending_run_cleanup_row(leader, common, rid, timer_cap, || {
        let bytes = RunDir::open(common, rid).ok()?.read_ledger_quiet().ok()?;
        let read = af_core::read(&bytes, rid);
        read.error.is_none().then_some(read.ledger.records)
    })
}

fn finish_entry_discovery(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    recover_requests: bool,
) -> bool {
    if seams::disabled("sweep") || seams::disabled("sweep_handover") || seams::disabled("guard") {
        return true;
    }
    if !seams::disabled("inleaf_no_sweep")
        && let Err((reason, _)) = caller_is_in_scope_fail_closed(common, None)
    {
        return reason == IN_SCOPE;
    }
    if recover_requests
        && !seams::disabled("sweep_requests")
        && fs::symlink_metadata(common.join("agent-flow").join(control::CONTROL_LEDGER)).is_ok()
    {
        let _ = control::ensure_request_guard(leader, common, Instant::now() + GUARD_PASS_CAP);
    }
    let mut handed_over = true;
    let scanned = runsel::visit_directory_ids(common, None, |rid| {
        if exclude_run == Some(rid) {
            return;
        }
        if let Some(row) = entry_pending_run(leader, common, rid, Duration::from_millis(50))
            && !board_row_is_unactionable_unreadable(common, &row)
        {
            handed_over &=
                ensure_run_guard(leader, common, rid, Instant::now() + GUARD_PASS_CAP, false);
        }
    });
    scanned.unwrap_or(false) && handed_over
}

pub(crate) fn run_entry_sweep(args: &[std::ffi::OsString]) -> bool {
    let [leader, common, mode, rest @ ..] = args else {
        return false;
    };
    let (leader, common) = (Path::new(leader), Path::new(common));
    if !af_git::common_dir(leader)
        .as_deref()
        .is_ok_and(|found| found == common)
        || af_install::target::leader_of(common).as_deref() != Some(leader)
    {
        return false;
    }
    if let Ok(Some(pinned)) = crate::registry::check_state_root_pin(common, "reconcile", &[]) {
        af_install::state_root::pin_process_state_root(pinned);
    }
    if mode == "handover" || mode == "handover-runs" {
        let [exclude] = rest else { return false };
        let Some(exclude) = exclude.to_str() else {
            return false;
        };
        if !exclude.is_empty() && !runsel::is_uuidv7(exclude) {
            return false;
        }
        return finish_entry_discovery(
            leader,
            common,
            (!exclude.is_empty()).then_some(exclude),
            mode == "handover",
        );
    }
    if !rest.is_empty() {
        return false;
    }
    let Some(deadline_ns) = mode.to_str().and_then(|ns| ns.parse::<u128>().ok()) else {
        return false;
    };
    let remaining_ns = deadline_ns
        .saturating_sub(monotonic_ns())
        .min(SWEEP_CAP.as_nanos());
    let deadline = Instant::now() + Duration::from_nanos(remaining_ns as u64);
    sweep_repo_inner(leader, common, None, None, deadline, true)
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
/// ZERO overshoot past `sweep_deadline`, #184 M17, #185 m3).
pub(crate) fn sweep_repo_until_with_request(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    exclude_request: Option<&str>,
    sweep_deadline: Instant,
) {
    if !sweep_repo_inner(
        leader,
        common,
        exclude_run,
        exclude_request,
        sweep_deadline,
        false,
    ) {
        hand_over_entry_discovery(leader, common, exclude_run, false);
    }
}

pub(crate) fn run_before_deadline<T: Send + 'static>(
    deadline: Instant,
    work: impl FnOnce() -> T + Send + 'static,
) -> io::Result<T> {
    let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "sweep deadline elapsed");
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::Builder::new().spawn(move || {
        if Instant::now() < deadline {
            let _ = tx.send(work());
        }
    })?;
    match rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        Ok(result) => Ok(result),
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(timed_out()),
        Err(std::sync::mpsc::RecvTimeoutError::Disconnected) if Instant::now() >= deadline => {
            Err(timed_out())
        }
        Err(err) => Err(io::Error::other(err)),
    }
}

fn sweep_repo_inner(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    exclude_request: Option<&str>,
    sweep_deadline: Instant,
    guard_before_work: bool,
) -> bool {
    if seams::disabled("sweep") {
        return true;
    }
    if Instant::now() >= sweep_deadline {
        return false;
    }
    if !seams::disabled("inleaf_no_sweep")
        && let Err((reason, _)) = caller_is_in_scope_until(common, None, Some(sweep_deadline))
    {
        return reason == IN_SCOPE;
    }

    crate::global_hold::maybe_spawn_guard_for_repo(common);

    // Reserve a tail inside `sweep_deadline` for fast guard handover so total elapsed NEVER exceeds 2s!
    let total_rem = sweep_deadline.saturating_duration_since(Instant::now());
    let handover_reserve = total_rem.min(Duration::from_millis(300));
    let work_deadline = sweep_deadline
        .checked_sub(handover_reserve)
        .unwrap_or(sweep_deadline);

    let req_deadline = work_deadline.min(Instant::now() + total_rem / 2);
    let requests_finished = sweep_request_cleanup_until(
        leader,
        common,
        req_deadline,
        exclude_request,
        None,
        guard_before_work,
    );

    let scan_deadline = if seams::fault_fail_quiet("sweep.scan_budget_elapsed") {
        Instant::now()
    } else {
        work_deadline.min(Instant::now() + total_rem / 4)
    };
    let mut pending_runs = Vec::new();
    let scan_finished = Instant::now() < scan_deadline
        && runsel::visit_directory_ids(common, Some(scan_deadline), |rid| {
            if exclude_run == Some(rid) {
                return;
            }
            let timer_cap = scan_deadline
                .saturating_duration_since(Instant::now())
                .min(Duration::from_millis(50));
            if let Some(row) = entry_pending_run(leader, common, rid, timer_cap) {
                let guarded = if guard_before_work
                    && !seams::disabled("sweep_handover")
                    && !board_row_is_unactionable_unreadable(common, &row)
                {
                    let guard_deadline =
                        scan_deadline.min(Instant::now() + Duration::from_millis(100));
                    ensure_run_guard(leader, common, rid, guard_deadline, true)
                } else {
                    false
                };
                pending_runs.push((row, guarded));
            }
        })
        .unwrap_or(false);
    let mut needs_handover: Vec<String> = Vec::new();
    let mut runs_finished = scan_finished;
    let mut scan_incomplete = !scan_finished;

    for (row, guarded) in &pending_runs {
        let Some(rid) = row["run"].as_str() else {
            continue;
        };
        if exclude_run == Some(rid) || !run_dir_is_real_dir(common, rid) {
            continue;
        }
        if board_row_is_unactionable_unreadable(common, row) {
            runs_finished = false;
            continue;
        }
        if row["pending"]
            .as_array()
            .is_some_and(|items| items.iter().any(|item| item == "ledger_timeout"))
        {
            scan_incomplete = true;
            runs_finished = false;
            continue;
        }
        if guard_before_work && !guarded && !seams::disabled("sweep_handover") {
            let guard_deadline = work_deadline.min(Instant::now() + Duration::from_millis(100));
            let _ = ensure_run_guard(leader, common, rid, guard_deadline, true);
        } else if !guarded {
            let _ = evict_invalid_guard_if_present(common, rid, work_deadline);
        }

        if Instant::now() >= work_deadline {
            scan_incomplete = true;
            runs_finished = false;
            needs_handover.push(rid.to_owned());
            continue;
        }

        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        reconcile_one_run_with_actor_cleanup(
            leader,
            common,
            rid,
            false,
            work_deadline,
            GradeCKillMode::Sweep { worktree: None },
            false,
            true,
            None,
            &mut done_items,
            &mut pending_items,
        );
        let actionable_pending =
            !pending_items.is_empty() && !pending_items_only_ledger_unreadable(&pending_items);
        if actionable_pending {
            needs_handover.push(rid.to_owned());
        } else if !pending_items.is_empty() {
            runs_finished = false;
        }
    }

    let mut unhanded: Vec<String> = Vec::new();
    let count = needs_handover.len();
    for (index, rid) in needs_handover.into_iter().enumerate() {
        let now = Instant::now();
        let rem = sweep_deadline.saturating_duration_since(now);
        if rem.is_zero() || seams::disabled("sweep_handover") {
            runs_finished = false;
            unhanded.push(rid);
            continue;
        }
        let runs_left = u32::try_from(count - index).unwrap_or(u32::MAX);
        if !ensure_run_guard(leader, common, &rid, now + rem / runs_left, false) {
            runs_finished = false;
            unhanded.push(rid);
        }
    }
    if (scan_incomplete || !unhanded.is_empty())
        && !seams::disabled("sweep_handover")
        && !seams::disabled("guard")
    {
        spawn_recovery_handoff(
            leader,
            ["sweep", exclude_run.unwrap_or("-")]
                .into_iter()
                .chain(unhanded.iter().map(String::as_str)),
        );
    }
    let owners_finished = sweep_common_agent_flow_stale_owners(common, sweep_deadline);
    if Instant::now() < sweep_deadline {
        crate::roles::reconcile_repo_role_scopes(common, sweep_deadline);
    }
    requests_finished && runs_finished && owners_finished
}

pub(crate) fn handoff_run_guards<R: IntoIterator<Item = String>>(
    cwd: &Path,
    exclude_run: Option<&str>,
    exclude_request: Option<&str>,
    sync_hold: bool,
    known_pending: impl FnOnce() -> R + Send + 'static,
    deadline: Instant,
) -> io::Result<()> {
    if seams::disabled("guard") {
        return Ok(());
    }
    let cwd = cwd.to_path_buf();
    let exclude_run = exclude_run.unwrap_or_default().to_owned();
    let exclude_request = exclude_request.unwrap_or_default().to_owned();
    run_before_deadline(deadline, move || {
        let mut input = guard_handoff_input()?;
        for run in known_pending() {
            writeln!(input, "{run}")?;
        }
        let mut spawn = || {
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "guard handoff deadline elapsed",
                ));
            }
            input.rewind()?;
            let mut cmd = Command::new(std::env::current_exe()?);
            cmd.args([
                "reconcile",
                "--internal-guard-handoff",
                &exclude_run,
                &exclude_request,
                if sync_hold { "hold" } else { "" },
            ])
            .current_dir(&cwd);
            af_sandbox::supervise::spawn_detached_with_stdio(
                &mut cmd,
                Stdio::from(input.try_clone()?),
            )
        };
        match spawn() {
            Err(_) if Instant::now() < deadline => spawn(),
            result => result,
        }
    })?
}

#[cfg(target_os = "linux")]
fn guard_handoff_input() -> io::Result<File> {
    Ok(File::from(rustix::fs::memfd_create(
        "af-guard-handoff",
        rustix::fs::MemfdFlags::CLOEXEC,
    )?))
}

#[cfg(not(target_os = "linux"))]
fn guard_handoff_input() -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let path = Path::new("/tmp").join(format!(
        "af-guard-handoff-{}",
        af_install::repoid::uuidv7()?
    ));
    let input = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)?;
    fs::remove_file(&path)?;
    Ok(input)
}

fn sync_repo_hold_until(
    common: &Path,
    deadline: Instant,
    lock_before_probe: bool,
) -> Result<(), String> {
    let common = common.to_path_buf();
    run_before_deadline(deadline, move || {
        if !lock_before_probe {
            if matches!(control::check_held(&common), Ok(Some(_))) {
                control::sync_control_dir(&common).map_err(|e| e.to_string())?;
            }
            return Ok(());
        }
        let lock = control::TimedLock::acquire_until(
            &control::control_lock_path(&common),
            "hold-durability",
            deadline,
            control::HolderKillPolicy::Never,
        )
        .map_err(|e| e.to_string())?;
        lock.verify_lock_inode().map_err(|e| e.to_string())?;
        if control::check_held(&common)
            .map_err(|e| e.to_string())?
            .is_some()
        {
            control::sync_control_ledger(&common, &lock).map_err(|e| e.to_string())?;
        }
        Ok(())
    })
    .map_err(|e| e.to_string())?
}

fn run_internal_guard_handoff(
    exclude_run: &str,
    exclude_request: &str,
    sync_hold: bool,
) -> Outcome {
    let w = lifecycle::here()?;
    if !seams::disabled("inleaf_no_sweep") {
        caller_is_in_scope_fail_closed(&w.common, None)?;
    }
    if seams::disabled("guard") {
        return Ok((String::new(), 0));
    }
    if let Err(why) = sync_repo_hold_until(&w.common, Instant::now() + SWEEP_CAP, sync_hold) {
        return Ok((
            line(&json!({"pending": [{"what": "control_durability", "why": why}]})),
            4,
        ));
    }
    let mut failed = Vec::new();
    let mut dispatched = BTreeSet::new();
    let mut dispatch = |run: &str| {
        if run == exclude_run
            || !run_dir_is_real_dir(&w.common, run)
            || !dispatched.insert(run.to_owned())
        {
            return;
        }
        let launch = || {
            launch_run_guard_if_needed(&w.leader, &w.common, run, Instant::now() + SWEEP_CAP, false)
        };
        if matches!(launch(), GuardLaunch::Failed)
            && matches!(launch(), GuardLaunch::Failed)
            && !arm_os_timer_with_deadline(
                &w.leader,
                &w.common,
                run,
                Instant::now() + SWEEP_CAP,
                false,
            )
        {
            failed.push(run.to_owned());
        }
    };
    for run in io::stdin().lock().lines() {
        let run = run.map_err(|e| (format!("cannot read guard handoff: {e}"), 1))?;
        if !runsel::is_uuidv7(&run) {
            return Err(("invalid run ID in guard handoff".to_owned(), 1));
        }
        dispatch(&run);
    }
    sweep_tombstoned_requests_until(
        &w.leader,
        &w.common,
        Instant::now() + SWEEP_CAP,
        Some(exclude_request),
    );
    for row in board::pending_run_cleanups_ro(&w.leader, &w.common) {
        if let Some(run) = row["run"].as_str()
            && !board_row_is_unactionable_unreadable(&w.common, &row)
        {
            dispatch(run);
        }
    }
    Ok((
        line(&json!({"failed": failed})),
        if failed.is_empty() { 0 } else { 4 },
    ))
}

fn caller_is_in_scope_fail_closed_without_repo() -> Result<(), (String, u8)> {
    #[cfg(target_os = "linux")]
    {
        let cg_opt = control::self_cgroup_v2_path_opt().map_err(|e| {
            (
                format!("in_scope: cannot confirm outside scope: /proc/self/cgroup: {e}"),
                2,
            )
        })?;
        if let Some(ref cg) = cg_opt
            && control::cgroup_path_has_scope_segment(cg)
        {
            return Err((IN_SCOPE.to_owned(), 2));
        }
    }
    let state_dir =
        match af_install::state_root::state_root(&af_install::state_root::Env::from_process()) {
            Ok(sr) => Some(sr),
            Err(e) => {
                return Err((
                    format!("in_scope: cannot resolve state_root for scope check: {e}"),
                    2,
                ));
            }
        };
    match control::self_in_scope_for_reconcile(state_dir.as_deref()) {
        Err(why) => return Err((format!("in_scope: cannot confirm outside scope: {why}"), 2)),
        Ok(true) => return Err((IN_SCOPE.to_owned(), 2)),
        Ok(false) => {}
    }
    Ok(())
}

fn caller_is_in_scope_fail_closed(
    common: &Path,
    target_run: Option<&str>,
) -> Result<(), (String, u8)> {
    caller_outside_scope_until(common, target_run, None).map(|_| ())
}

fn caller_is_in_scope_until(
    common: &Path,
    target_run: Option<&str>,
    deadline: Option<Instant>,
) -> Result<(), (String, u8)> {
    if caller_outside_scope_until(common, target_run, deadline)? {
        Ok(())
    } else {
        Err(("in_scope: scope check deadline elapsed".to_owned(), 2))
    }
}

fn caller_outside_scope_until(
    common: &Path,
    target_run: Option<&str>,
    deadline: Option<Instant>,
) -> Result<bool, (String, u8)> {
    let expired = || deadline.is_some_and(|dl| Instant::now() >= dl);
    if expired() {
        return Ok(false);
    }
    #[cfg(target_os = "linux")]
    {
        let cg_opt = control::self_cgroup_v2_path_opt().map_err(|e| {
            (
                format!("in_scope: cannot confirm outside scope: /proc/self/cgroup: {e}"),
                2,
            )
        })?;
        if let Some(ref cg) = cg_opt
            && control::cgroup_path_has_scope_segment(cg)
        {
            return Err((IN_SCOPE.to_owned(), 2));
        }
    }
    let state_dir = match crate::registry::project_state_root(common) {
        Ok(sr) => Some(sr),
        Err(e) => {
            return Err((
                format!("in_scope: cannot resolve state_root for scope check: {e}"),
                2,
            ));
        }
    };
    match control::self_in_scope_for_reconcile(state_dir.as_deref()) {
        Err(why) => return Err((format!("in_scope: cannot confirm outside scope: {why}"), 2)),
        Ok(true) => return Err((IN_SCOPE.to_owned(), 2)),
        Ok(false) => {}
    }

    let in_scope = match deadline {
        Some(dl) => match principal::is_in_scope_until(common, target_run, dl) {
            Some(in_scope) => in_scope,
            None => return Ok(false),
        },
        None => principal::is_in_scope(Some(common), target_run),
    };
    if in_scope {
        return Err((IN_SCOPE.to_owned(), 2));
    }
    if let Some(rid) = target_run {
        let target_dir = common.join("agent-flow").join("runs").join(rid);
        if let Ok(Some(cfg)) = af_sandbox::cgroup::read_scope_json(&target_dir) {
            #[cfg(target_os = "linux")]
            if cfg.grade == af_sandbox::cgroup::GRADE_A
                && matches!(control::self_under_root_checked(&cfg.root), Ok(true))
            {
                return Err((IN_SCOPE.to_owned(), 2));
            }
            #[cfg(not(target_os = "linux"))]
            let _ = cfg;
        }
        return Ok(!expired());
    }

    if expired() {
        return Ok(false);
    }
    match principal::classify_scope(Some(common), None) {
        principal::ScopeClass::Outside => {}
        principal::ScopeClass::Error => {
            return Err(("in_scope: cannot confirm outside scope".to_owned(), 2));
        }
        _ => return Err((IN_SCOPE.to_owned(), 2)),
    }
    let runs_dir = common.join("agent-flow").join("runs");
    match fs::read_dir(&runs_dir) {
        Ok(entries) => {
            for entry_res in entries {
                if expired() {
                    return Ok(false);
                }
                let entry = entry_res.map_err(|e| {
                    (
                        format!("in_scope: cannot read runs directory for scope check: {e}"),
                        2,
                    )
                })?;
                let ft = entry.file_type().map_err(|e| {
                    (
                        format!("in_scope: cannot inspect runs entry type for scope check: {e}"),
                        2,
                    )
                })?;
                if !ft.is_dir() {
                    continue;
                }
                let rd = entry.path();
                match fs::symlink_metadata(rd.join("scope.json")) {
                    Ok(_) => match af_sandbox::cgroup::read_scope_json(&rd) {
                        Ok(Some(cfg)) => {
                            #[cfg(target_os = "linux")]
                            if cfg.grade == af_sandbox::cgroup::GRADE_A {
                                match control::self_under_root_checked(&cfg.root) {
                                    Ok(true) => {
                                        return Err((
                                            "in_scope: reconcile must be called outside worker/run scope"
                                                .to_owned(),
                                            2,
                                        ));
                                    }
                                    Ok(false) => {}
                                    Err(_) => {}
                                }
                            }
                            #[cfg(not(target_os = "linux"))]
                            let _ = cfg;
                        }
                        Ok(None) => {}
                        Err(e) if e.kind() == io::ErrorKind::InvalidData => {}
                        Err(e) => {
                            return Err((
                                format!("in_scope: cannot read {} scope.json: {e}", rd.display()),
                                2,
                            ));
                        }
                    },
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err((
                            format!("in_scope: cannot stat {} scope.json: {e}", rd.display()),
                            2,
                        ));
                    }
                }
            }
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => {}
        Err(e) => {
            return Err((
                format!("in_scope: cannot open runs directory for scope check: {e}"),
                2,
            ));
        }
    }
    Ok(!expired())
}

// ---------------------------------------------------------------------------
// Core per-run reconcile engine (CONTRACTS.md §6.1–§6.3)
// ---------------------------------------------------------------------------

fn verify_root_subdir_count(pin: &crate::scope::PinnedStateRoot, rid: &str) -> usize {
    crate::verify::run_roots_by_id_with_pin(pin, rid)
        .into_iter()
        .map(|root| {
            fs::read_dir(root)
                .map(|entries| entries.flatten().count())
                .unwrap_or(0)
        })
        .sum()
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
        .any(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.ends_with(".json") || n.ends_with(".runtime"))
        })
}

fn cleanup_terminal_receipts(common: &Path, rid: &str, deadline: Instant) -> io::Result<()> {
    crate::store::check_cleanup_deadline(Some(deadline))?;
    let dir = match RunDir::open(common, rid) {
        Ok(dir) => dir,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    cleanup_terminal_receipts_in(&dir, deadline)
}

fn cleanup_terminal_receipts_in(dir: &RunDir, deadline: Instant) -> io::Result<()> {
    if !dir.has_checked("scope")? && !scope::receipt_cleanup_sync_pending(dir.directory_fd())? {
        return Ok(());
    }
    let _lock = lock_for_terminal_cleanup(dir, deadline)?;
    scope::remove_all_receipts_checked(dir.directory_fd(), dir.common(), dir.run(), Some(deadline))
}

fn lock_for_terminal_cleanup(dir: &RunDir, deadline: Instant) -> io::Result<crate::store::RunLock> {
    crate::store::check_cleanup_deadline(Some(deadline))?;
    let wait = deadline
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    dir.lock_timeout_with_policy(wait, deadline, false)
}

/// Inspect leaf owner liveness fail-closed: returns `Err` on receipt read I/O error rather
/// than silently treating an unreadable receipt as a dead owner (#179 M8, #184 M11).
fn leaf_owner_alive_checked(
    common: &Path,
    rid: &str,
    leaf: &af_sandbox::cgroup::Leaf,
) -> Result<bool, String> {
    leaf_owner_alive(common, rid, leaf.name(), || leaf.members())
}

fn leaf_owner_alive(
    common: &Path,
    rid: &str,
    leaf_name: &str,
    members: impl FnOnce() -> io::Result<Vec<u32>>,
) -> Result<bool, String> {
    // Preserve stopped (`T`/`t`) & non-ENOENT `/proc` errors per `receipt_supervisor_alive` (#189 #8)!
    match scope::read_receipt_checked(common, rid, leaf_name) {
        Ok(Some(receipt)) => Ok(scope::receipt_supervisor_alive(&receipt)),
        Ok(None) => {
            if let Some(pid_str) = leaf_name.strip_prefix("control-")
                && let Ok(pid) = pid_str.parse::<u32>()
            {
                let members = members().map_err(|e| format!("leaf_members:{leaf_name}:{e}"))?;
                let alive = control::pid_alive_preserve_stopped(pid)?;
                return Ok(alive && members.contains(&pid));
            }
            Ok(false)
        }
        Err(e) => Err(format!("receipt_read:{leaf_name}:{e}")),
    }
}

#[derive(Debug, PartialEq, Eq)]
enum LiveLeafAction {
    Keep,
    Recheck,
    Reaped(Result<(), String>),
}

fn reconcile_live_leaf(
    owner_alive: bool,
    was_dead_initially: bool,
    reap: impl FnOnce() -> Result<(), String>,
) -> LiveLeafAction {
    match (owner_alive, was_dead_initially) {
        (true, _) => LiveLeafAction::Keep,
        (false, true) => LiveLeafAction::Reaped(reap()),
        (false, false) => LiveLeafAction::Recheck,
    }
}

fn cleanup_orphaned_dead_receipts_locked(
    run_dir: &RunDir,
    rid: &str,
    records: &[Record],
    active_leaves: &[String],
    verify_marker: Option<(&RunDir, &crate::store::RunLock)>,
    deadline: Instant,
    out: (&mut Vec<String>, &mut Vec<Value>),
) {
    let (done_out, pending_out) = out;
    if let Err(e) = crate::store::check_cleanup_deadline(Some(deadline)) {
        push_pending_item(pending_out, "receipt", e.to_string());
        return;
    }
    let dir_fd = run_dir.directory_fd();
    if let Err(e) = scope::finish_receipt_dir_sync(dir_fd, Some(deadline)) {
        push_pending_item(pending_out, "receipt", e.to_string());
        return;
    }
    let scope_fd = match openat(
        dir_fd,
        "scope",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return,
        Err(e) => {
            push_pending_item(pending_out, "receipt", format!("scope_dir_open:{e}"));
            return;
        }
    };
    if let Err(e) = scope::finish_receipt_sync(&scope_fd, Some(deadline)) {
        push_pending_item(pending_out, "receipt", e.to_string());
        return;
    }
    let mut dir = match Dir::read_from(&scope_fd) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "receipt", format!("scope_dir_read:{e}"));
            return;
        }
    };
    for entry in dir.by_ref() {
        if let Err(e) = crate::store::check_cleanup_deadline(Some(deadline)) {
            push_pending_item(pending_out, "receipt", e.to_string());
            return;
        }
        let Ok(e) = entry else { continue };
        let Ok(name) = e.file_name().to_str() else {
            continue;
        };
        let lease = name.strip_suffix(".runtime");
        let Some(lname) = name.strip_suffix(".json").or(lease) else {
            continue;
        };
        if active_leaves.iter().any(|a| a == lname) {
            continue;
        }
        let should_remove = match scope::read_receipt_at(&scope_fd, rid, lname) {
            Ok(Some(receipt))
                if !scope::receipt_supervisor_alive(&receipt)
                    || scope::parse_task_leaf_name(lname)
                        .is_some_and(|(t, att)| scope::attempt_cancelled(records, t, att)) =>
            {
                #[cfg(target_os = "macos")]
                {
                    match scope::grade_d_leaf_members(&receipt) {
                        Ok(members) if members.is_empty() => true,
                        Ok(_) => {
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                "scope_not_empty",
                            );
                            false
                        }
                        Err(err) => {
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                format!("{err}"),
                            );
                            false
                        }
                    }
                }
                #[cfg(not(target_os = "macos"))]
                {
                    let _ = &receipt;
                    true
                }
            }
            Ok(Some(_)) => false,
            Ok(None) => lease.is_some(),
            Err(err) => {
                push_pending_item(
                    pending_out,
                    "receipt",
                    format!("receipt_read:{lname}:{err}"),
                );
                false
            }
        };
        if should_remove {
            if let Some((run_dir, lock)) = verify_marker
                && board::is_aux_leaf(lname)
                && let Err(e) = run_dir.mark_verify_cleanup(lock, deadline)
            {
                push_pending_item(pending_out, "verify_dir", e.to_string());
                continue;
            }
            match scope::remove_receipt_at(&scope_fd, run_dir.common(), rid, lname, Some(deadline))
            {
                Ok(()) => {
                    push_done_once(done_out, "receipt");
                }
                Err(err) => push_pending_item(pending_out, "receipt", format!("{err}")),
            }
        }
    }
}

fn reconcile_request_run(
    leader: &Path,
    common: &Path,
    run: &str,
    dl: Instant,
    snapshot: Option<Option<&control::ControlState>>,
    done: &mut Vec<String>,
    pending: &mut Vec<Value>,
) -> bool {
    if let Some(snapshot) = snapshot {
        return snapshot.is_some_and(|ctl| control::run_tombstone_status(ctl, run));
    }
    let ctl = match control::read_until(common, dl) {
        Ok(Some(ctl)) => ctl,
        Ok(None) => return false,
        Err(e) => {
            push_pending_item(pending, "ledger_unreadable", format!("control_ledger:{e}"));
            return false;
        }
    };
    if !control::run_tombstone_status(&ctl, run) {
        return false;
    }
    let now = Instant::now();
    let handoff_budget = (dl.saturating_duration_since(now) / 4).min(Duration::from_millis(200));
    let work_dl = dl.checked_sub(handoff_budget).unwrap_or(dl);
    let cleanup =
        control::cleanup_tombstoned_requests(leader, common, &ctl, Some(run), None, work_dl);
    if cleanup.removed {
        push_done_once(done, "start_scope");
    }
    if !cleanup.pending.is_empty() {
        let _ = control::ensure_request_guard(leader, common, dl);
    }
    for (_, what, why) in cleanup.pending {
        push_pending_item(pending, what, why);
    }
    true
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
    reconcile_one_run_with_actor_cleanup(
        leader,
        common,
        rid,
        end_workers,
        dl,
        GradeCKillMode::Graceful,
        from_guard,
        !from_guard,
        None,
        done_out,
        pending_out,
    )
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn reconcile_one_run_no_actor_cleanup(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    reconcile_one_run_with_actor_cleanup(
        leader,
        common,
        rid,
        end_workers,
        dl,
        GradeCKillMode::Graceful,
        false,
        false,
        None,
        done_out,
        pending_out,
    )
}

#[allow(clippy::too_many_arguments)]
fn reconcile_one_run_with_actor_cleanup(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    from_guard: bool,
    cleanup_actors: bool,
    control_snapshot: Option<Option<&control::ControlState>>,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(rid);

    // Step 1: initial unlocked observation of ledger + abort.intent + aborted.json.
    match open_run_dirfd_nofollow(common, rid) {
        Ok(_) => {}
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // Check tombstoned pre-genesis request matching `run == rid` (even if already cleaned up,
            // while failing closed if `control.jsonl` is unreadable, #189 #18)!
            if reconcile_request_run(
                leader,
                common,
                rid,
                dl,
                control_snapshot,
                done_out,
                pending_out,
            ) {
                return "aborted";
            }
            if pending_out.is_empty() {
                push_pending_item(pending_out, "ledger_unreadable", "run_not_found");
            }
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
    let has_intent = match scope::read_abort_intent(common, rid) {
        Ok(intent) => intent.is_some(),
        Err(e) => {
            push_pending_item(pending_out, "intent_durability", format!("stat_intent:{e}"));
            return "unknown";
        }
    };
    let prelock_scope_empty = if has_intent {
        let Some(empty) =
            abort_scope_before_lock(common, rid, dl, grade_c_mode, done_out, pending_out)
        else {
            return "aborted";
        };
        Some(empty)
    } else {
        None
    };
    let has_aborted_marker = match scope::aborted_marker_for_recovery(common, rid) {
        Ok(marker) => marker == scope::AbortedMarker::Valid,
        Err(e) => {
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("stat_aborted:{e}"),
            );
            return if has_intent { "aborted" } else { "unknown" };
        }
    };
    let active_hold = crate::global_hold::effective_hold_for_control(common);
    let ledger_read = if has_aborted_marker {
        Ok(None)
    } else {
        control::read_run_until(common, rid, dl)
    };
    let missing_genesis = matches!(ledger_read, Ok(None));
    let mut ledger_err_msg: Option<String> = None;
    let mut initial_records: Vec<Record> = Vec::new();
    let initial_desired: &'static str = if has_aborted_marker {
        "aborted"
    } else {
        match ledger_read {
            Ok(Some(read)) => {
                if read.error.is_some() {
                    ledger_err_msg = Some("corrupt_ledger".to_owned());
                    if has_intent { "aborted" } else { "unknown" }
                } else {
                    initial_records = read.ledger.records;
                    if initial_records
                        .iter()
                        .any(|r| matches!(r.payload, Payload::RunAborted(_)))
                    {
                        "aborted"
                    } else if initial_records
                        .iter()
                        .any(|r| matches!(r.payload, Payload::RunDone(_)))
                    {
                        "done"
                    } else if has_intent {
                        "aborted"
                    } else if scope::ledger_is_paused(&initial_records) {
                        "paused"
                    } else {
                        match &active_hold {
                            Ok(Some(_)) => "held",
                            Ok(None) => "live",
                            Err(why) => {
                                ledger_err_msg = Some(format!("control_ledger:{why}"));
                                "unknown"
                            }
                        }
                    }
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
                ledger_err_msg = Some(why);
                if has_intent { "aborted" } else { "unknown" }
            }
        }
    };

    #[cfg(feature = "test-seams")]
    let skip_pause_residue = seams::reboot_scope_enabled();
    #[cfg(not(feature = "test-seams"))]
    let skip_pause_residue = false;
    if !skip_pause_residue && let Err(e) = scope::remove_pause_request_residue(common, rid, dl) {
        push_pending_item(pending_out, "pause.request", e.to_string());
    }
    let initial_workspace = runsel::integration_ws(&initial_records).map(|(_, path, _, _)| path);
    let grade_c_mode = match grade_c_mode {
        GradeCKillMode::Sweep { .. } => GradeCKillMode::Sweep {
            worktree: initial_workspace.as_deref(),
        },
        _ => grade_c_mode,
    };

    // Snapshot initial leaf deadness BEFORE acquiring lock (used for `relock_recheck` on live/done).
    let initial_dead_leaves = snapshot_dead_leaves_ro(common, rid, dl);

    if let Err((msg, _)) = seams::fault("reconcile.read") {
        push_pending_item(pending_out, "ledger_unreadable", msg);
        return initial_desired;
    }

    if missing_genesis
        && !has_intent
        && !has_aborted_marker
        && reconcile_request_run(
            leader,
            common,
            rid,
            dl,
            control_snapshot,
            done_out,
            pending_out,
        )
    {
        let scope_lookup = scope::lookup_run_scope(common, rid);
        let empty = match &scope_lookup {
            RunScopeLookup::Active { scope: sc, .. } => {
                match scope::kill_scope(sc, common, rid, dl) {
                    Ok(true) => {
                        match sc.remove() {
                            Ok(true) => push_done_once(done_out, "rmdir"),
                            Ok(false) => push_pending_item(pending_out, "rmdir", "scope_not_empty"),
                            Err(e) => push_pending_item(pending_out, "rmdir", format!("{e}")),
                        }
                        true
                    }
                    Ok(false) => {
                        push_pending_item(pending_out, "rmdir", "wait_empty_timeout");
                        false
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "rmdir", format!("{e}"));
                        false
                    }
                }
            }
            RunScopeLookup::ActiveGradeC { .. } => {
                match scope::kill_grade_c_run(common, rid, dl, grade_c_mode) {
                    Ok(true) => {
                        push_done_once(done_out, "rmdir");
                        true
                    }
                    Ok(false) => {
                        push_pending_item(pending_out, "rmdir", "wait_empty_timeout");
                        false
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "rmdir", format!("{e}"));
                        false
                    }
                }
            }
            RunScopeLookup::Error(why) => {
                push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
                false
            }
            RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => true,
        };
        if empty {
            if let Err(e) = scope::remove_run_caches_only(
                common,
                rid,
                scope_lookup.pinned_state_root(),
                Some(dl),
            ) {
                push_pending_item(pending_out, "verify_dir", e.to_string());
            }
            if let Err(e) = cleanup_terminal_receipts(common, rid, dl) {
                push_pending_item(pending_out, "receipt", format!("{e}"));
            }
        }
        run_step8_stale_with_guard(
            common,
            rid,
            dl,
            pending_out.is_empty(),
            from_guard,
            done_out,
            pending_out,
        );
        if cleanup_actors && !from_guard {
            cleanup_converged_abort_actors_if_ready(common, rid, dl, pending_out);
        }
        if pending_out.is_empty() {
            let _ = fs::remove_dir(&run_dir);
        }
        return "aborted";
    }

    if control_snapshot.is_none() && !missing_genesis {
        reconcile_committed_start_scopes(common, rid, dl, done_out, pending_out);
    }
    let final_desired = match initial_desired {
        "aborted" => {
            if let Some(empty) = prelock_scope_empty {
                reconcile_aborted_after_kill(
                    leader,
                    common,
                    rid,
                    dl,
                    grade_c_mode,
                    from_guard,
                    done_out,
                    pending_out,
                    empty,
                );
            } else {
                reconcile_aborted(
                    leader,
                    common,
                    rid,
                    dl,
                    grade_c_mode,
                    from_guard,
                    done_out,
                    pending_out,
                );
            }
            "aborted"
        }
        "paused" | "held" => reconcile_stopped(
            leader,
            common,
            rid,
            initial_desired,
            active_hold,
            dl,
            grade_c_mode,
            from_guard,
            done_out,
            pending_out,
        ),
        "done" => reconcile_done(
            leader,
            common,
            rid,
            end_workers,
            &initial_records,
            has_intent,
            &initial_dead_leaves,
            dl,
            grade_c_mode,
            from_guard,
            done_out,
            pending_out,
        ),
        "live" => reconcile_live(
            leader,
            common,
            rid,
            &initial_records,
            &initial_dead_leaves,
            dl,
            grade_c_mode,
            from_guard,
            done_out,
            pending_out,
        ),
        _ => {
            if let Some(why) = ledger_err_msg {
                push_pending_item(pending_out, "ledger_unreadable", why);
            } else if !run_dir.join("ledger.jsonl").exists() && !has_intent && !has_aborted_marker {
                push_pending_item(pending_out, "ledger_unreadable", "missing_genesis");
            }
            if let Err(se) = cleanup_stale_files_in_run_dir_inner(
                common,
                rid,
                dl.min(Instant::now() + Duration::from_millis(200)),
                false,
                from_guard,
                done_out,
            ) {
                push_pending_item(pending_out, "stale_files", se);
            }
            "unknown"
        }
    };
    if cleanup_actors
        && !from_guard
        && (final_desired == "aborted"
            || (matches!(final_desired, "done" | "paused" | "held")
                && pending_out.iter().any(is_guard_lock_held_stale_pending)))
    {
        cleanup_converged_abort_actors_if_ready(common, rid, dl, pending_out);
    }
    final_desired
}

#[cfg(target_os = "macos")]
fn scope_frozen_checked(
    sc: &af_sandbox::cgroup::Scope,
    common: &Path,
    rid: &str,
) -> io::Result<bool> {
    Ok(scope::scope_is_frozen(sc, common, rid))
}

#[cfg(not(target_os = "macos"))]
fn scope_frozen_checked(sc: &af_sandbox::cgroup::Scope, _: &Path, _: &str) -> io::Result<bool> {
    sc.frozen()
}

/// Snapshot leaf names whose owners appear dead before lock acquisition (for `relock_recheck`).
fn snapshot_dead_leaves_ro(common: &Path, rid: &str, deadline: Instant) -> BTreeSet<String> {
    let mut dead = BTreeSet::new();
    match scope::lookup_run_scope(common, rid) {
        RunScopeLookup::Active { scope: sc, .. } => {
            if let Ok(leaves) = scope::scope_leaves_for_run_ro(common, rid, &sc) {
                for leaf in leaves {
                    if matches!(leaf_owner_alive_checked(common, rid, &leaf), Ok(false)) {
                        dead.insert(leaf.name().to_owned());
                    }
                }
            }
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            if let Ok(pairs) = scope::list_grade_c_receipts_until(common, rid, deadline) {
                for (lname, receipt) in pairs {
                    if !scope::receipt_supervisor_alive(&receipt) {
                        dead.insert(lname);
                    }
                }
            }
        }
        _ => {}
    }
    dead
}

/// Helper to run Step 8 (`stale_files`) on every exit path of `reconcile_aborted` (#185 m8).
fn run_step8_stale_with_guard(
    common: &Path,
    rid: &str,
    dl: Instant,
    stop_timer: bool,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let deadline = dl.min(Instant::now() + Duration::from_millis(250));
    if let Err(e) = cleanup_stale_files_in_run_dir_inner(
        common, rid, deadline, stop_timer, from_guard, done_out,
    ) {
        push_pending_item(pending_out, "stale_files", e);
    }
}

fn verify_abort_intent_durability(
    common: &Path,
    rid: &str,
    deadline: Instant,
    pending_out: &mut Vec<Value>,
) -> bool {
    match scope::read_abort_intent(common, rid) {
        Ok(None) => true,
        Ok(Some(_)) => {
            if !seams::disabled("intent_fsync") {
                let result = crate::store::check_cleanup_deadline(Some(deadline)).and_then(|()| {
                    open_run_dirfd_nofollow(common, rid)
                        .and_then(|fd| fsync(&fd).map_err(io::Error::from))
                });
                if let Err(e) = result {
                    push_pending_item(pending_out, "intent_durability", format!("fsync:{e}"));
                }
            }
            true
        }
        Err(e) => {
            push_pending_item(
                pending_out,
                "intent_durability",
                format!("intent_check:{e}"),
            );
            false
        }
    }
}

/// CONTRACTS.md §6.2 steps 3–8 shared by `reconcile_aborted` and `af abort` (`#51` M1).
#[allow(clippy::too_many_arguments)]
pub(crate) fn finish_aborted_post_lock(
    leader: &Path,
    common: &Path,
    rid: &str,
    scope_lookup: &RunScopeLookup,
    ledger_records: &[Record],
    dl: Instant,
    can_run_steps_3_to_7: bool,
    empty_ok: bool,
    allow_stop_timer: bool,
    run_step8: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    if can_run_steps_3_to_7 {
        reconcile_committed_start_scopes(common, rid, dl, done_out, pending_out);
    }
    finish_aborted_post_lock_with_guard(
        leader,
        common,
        rid,
        scope_lookup,
        ledger_records,
        dl,
        can_run_steps_3_to_7,
        empty_ok,
        allow_stop_timer,
        run_step8,
        false,
        done_out,
        pending_out,
    );
}

#[allow(clippy::too_many_arguments)]
fn finish_aborted_post_lock_with_guard(
    leader: &Path,
    common: &Path,
    rid: &str,
    scope_lookup: &RunScopeLookup,
    ledger_records: &[Record],
    dl: Instant,
    can_run_steps_3_to_7: bool,
    empty_ok: bool,
    allow_stop_timer: bool,
    run_step8: bool,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);
    if can_run_steps_3_to_7 {
        let unscoped_unreadable =
            matches!(scope_lookup, RunScopeLookup::Unscoped) && ledger_records.is_empty();
        let had_verify = if unscoped_unreadable {
            scope::has_residual_cache(common, rid, pinned_sr.as_deref())
        } else {
            scope::has_residual_verify_or_cache(common, rid, pinned_sr.as_deref(), ledger_records)
        };
        if had_verify {
            if Instant::now() >= dl {
                push_pending_item(pending_out, "verify_dir", "budget_expired");
            } else {
                let verify_res = if unscoped_unreadable {
                    scope::remove_run_caches_only(common, rid, pinned_sr.as_deref(), Some(dl))
                } else {
                    scope::remove_run_verify_and_caches(
                        common,
                        rid,
                        pinned_sr.as_deref(),
                        ledger_records,
                        Some(dl),
                    )
                };
                if let Err(e) = verify_res {
                    push_pending_item(pending_out, "verify_dir", format!("{e}"));
                } else {
                    push_done_once(done_out, "verify_dir");
                }
            }
        }

        let had_receipts = run_has_any_receipts(common, rid);
        if let Err(e) = cleanup_terminal_receipts(common, rid, dl) {
            push_pending_item(pending_out, "receipt", format!("{e}"));
        } else if had_receipts {
            push_done_once(done_out, "receipt");
        }

        if matches!(journal::exists_checked(common, rid), Ok(true) | Err(_)) {
            if Instant::now() >= dl {
                push_pending_item(pending_out, "start_journal", "budget_expired");
            } else {
                reconcile_start_journal(leader, common, rid, dl, None, done_out, pending_out);
            }
        }

        // Step 6: 3-condition `index.lock` cleanup.
        let grade_a_empty = !cfg!(target_os = "macos")
            && matches!(
                scope_lookup,
                RunScopeLookup::Active { .. } | RunScopeLookup::NoActiveScope { .. }
            )
            && !scope::run_is_best_effort(common, Some(rid));
        if Instant::now() >= dl {
            if let Some((_, wt_path, _, _)) = runsel::integration_ws(ledger_records)
                && let Ok(Some((wt_dirfd, _))) = open_registered_worktree_dirfd(common, &wt_path)
                && !matches!(
                    statat(&wt_dirfd, "index.lock", AtFlags::SYMLINK_NOFOLLOW),
                    Err(rustix::io::Errno::NOENT)
                )
            {
                push_pending_item(pending_out, "index_lock", "budget_expired");
            }
        } else {
            let _ = cleanup_index_lock_3cond(
                common,
                rid,
                ledger_records,
                grade_a_empty,
                dl,
                done_out,
                pending_out,
            );
            if let Err((msg, _)) = seams::fault("reconcile.residue") {
                push_pending_item(pending_out, "index_lock", msg);
                return;
            }
        }

        if let RunScopeLookup::Active { scope: sc, .. } = scope_lookup {
            if Instant::now() >= dl {
                push_pending_item(pending_out, "rmdir", "budget_expired");
            } else {
                match sc.remove_until(dl) {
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
    }

    if run_step8 {
        let stop_timer =
            allow_stop_timer && pending_out.is_empty() && can_run_steps_3_to_7 && empty_ok;
        run_step8_stale_with_guard(
            common,
            rid,
            dl,
            stop_timer,
            from_guard,
            done_out,
            pending_out,
        );
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "shares the run context and result buffers with the desired-state branches"
)]
fn reconcile_stopped(
    leader: &Path,
    common: &Path,
    rid: &str,
    desired: &'static str,
    active_hold: Result<Option<crate::registry::EffectiveHold>, control::ControlError>,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let active_hold = match active_hold {
        Ok(hold) => hold,
        Err(e) => {
            push_pending_item(pending_out, "control_ledger", format!("{e}"));
            return "unknown";
        }
    };
    if active_hold.as_ref().is_some_and(|hold| {
        hold.scope == "repo"
            && (desired == "held" || (hold.mode == "cancel" && crate::hold::cancel_covers(desired)))
    }) {
        let common = common.to_path_buf();
        let sync = run_before_deadline(dl, move || control::sync_control_dir(&common))
            .and_then(|result| result);
        if let Err(why) = sync {
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("control_durability:{why}"),
            );
            return desired;
        }
    }
    if let Some(active) = active_hold.as_ref().filter(|h| h.mode == "cancel")
        && crate::hold::cancel_covers(desired)
    {
        let pub_res = if active.scope == "global" {
            crate::global_hold::publish_global_cancel_obligation_for_repo(
                common,
                rid,
                active.r#gen,
                dl,
            )
        } else {
            crate::hold::publish_cancel_obligation(common, rid, active.r#gen, dl)
        };
        match pub_res {
            Ok(crate::hold::CancelObligation::Published { durable }) => {
                reconcile_aborted(
                    leader,
                    common,
                    rid,
                    dl,
                    grade_c_mode,
                    from_guard,
                    done_out,
                    pending_out,
                );
                if !durable
                    && !pending_out
                        .iter()
                        .any(|v| v.get("what").and_then(Value::as_str) == Some("intent_durability"))
                {
                    push_pending_item(pending_out, "intent_durability", "publish_dir_fsync_failed");
                }
                return "aborted";
            }
            Ok(crate::hold::CancelObligation::NotApplicable) => {}
            Err(e) => {
                push_pending_item(pending_out, "abort_intent", e);
                return desired;
            }
        }
    }
    if desired == "paused" {
        reconcile_paused(common, rid, dl, from_guard, done_out, pending_out);
        return "paused";
    }
    let hold_generation = active_hold.map(|hold| (hold.scope, hold.r#gen));
    let pending_before = pending_out.len();
    reconcile_quiescent(
        common,
        rid,
        scope::DesiredState::Held,
        hold_generation,
        dl,
        done_out,
        pending_out,
    );
    run_step8_stale_with_guard(
        common,
        rid,
        dl,
        pending_out.len() == pending_before,
        from_guard,
        done_out,
        pending_out,
    );
    desired
}

fn quiescent_records(
    dir: &RunDir,
    target: scope::DesiredState,
    hold_generation: Option<(&'static str, u64)>,
    pending_out: &mut Vec<Value>,
) -> Option<(Vec<Record>, String)> {
    if seams::disabled("relock_recheck") {
        return Some((Vec::new(), String::new()));
    }
    let bytes = match dir.read_ledger() {
        Ok(bytes) => bytes,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
            return None;
        }
    };
    let read = af_core::read(&bytes, dir.run());
    if read.error.is_some() {
        push_pending_item(pending_out, "ledger_unreadable", "corrupt_under_lock");
        return None;
    }
    match scope::desired_state_checked(dir, &read) {
        Ok(desired) if desired == target => {
            let state = if target == scope::DesiredState::Held {
                "held"
            } else {
                "paused"
            };
            match crate::global_hold::effective_hold_for_control(dir.common()) {
                Ok(Some(active))
                    if active.mode == "cancel" && crate::hold::cancel_covers(state) =>
                {
                    push_pending_item(pending_out, "abort_intent", "desired_changed_to_cancel");
                    None
                }
                Ok(None) if target == scope::DesiredState::Held => None,
                Ok(Some(active))
                    if target == scope::DesiredState::Held
                        && Some((active.scope, active.r#gen)) != hold_generation =>
                {
                    push_pending_item(pending_out, "control_ledger", "hold_generation_changed");
                    None
                }
                Ok(_) => {
                    let tail_hash = read.ledger.tail_hash().to_owned();
                    Some((read.ledger.records, tail_hash))
                }
                Err(e) => {
                    push_pending_item(pending_out, "control_ledger", format!("{e}"));
                    None
                }
            }
        }
        Ok(scope::DesiredState::Aborted) => {
            push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
            None
        }
        Ok(_) => None,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
            None
        }
    }
}

fn cancel_held_fanout_tasks_locked(
    dir: &RunDir,
    lock: &crate::store::RunLock,
    lookup: &RunScopeLookup,
    records: &mut Vec<Record>,
    tail_hash: &str,
    pending_out: &mut Vec<Value>,
) -> bool {
    if seams::disabled("pause_cancels_tasks") || tail_hash.is_empty() {
        return true;
    }
    let active_tasks = crate::managed::active_fanout_task_leaves_for_pause(
        lookup,
        dir.common(),
        dir.run(),
        records,
    );
    if active_tasks.is_empty() {
        return true;
    }
    let auth = principal::of_run(records).authorized_by();
    let cancel_records: Vec<serde_json::Map<String, Value>> = active_tasks
        .into_iter()
        .map(|(task, attempt)| {
            let mut rec = crate::start::record(
                "attempt.cancelled",
                json!({"task": task, "attempt": attempt, "authorized_by": auth}),
                crate::start::controller_actor(),
                Some(&task),
                Some(attempt),
            );
            rec.insert("run".into(), json!(dir.run()));
            rec
        })
        .collect();
    match dir.append_batch_locked(lock, cancel_records, tail_hash) {
        Ok(_) => match dir.read_ledger() {
            Ok(bytes) => {
                let fresh = af_core::read(&bytes, dir.run());
                if fresh.error.is_some() {
                    push_pending_item(pending_out, "ledger_unreadable", "corrupt_after_cancel");
                    false
                } else {
                    *records = fresh.ledger.records;
                    true
                }
            }
            Err(e) => {
                push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
                false
            }
        },
        Err(crate::store::AppendError::AbortedIntent) => {
            push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
            false
        }
        Err(crate::store::AppendError::Conflict) => {
            push_pending_item(pending_out, "ledger_unreadable", "ledger_conflict");
            false
        }
        Err(crate::store::AppendError::DurabilityPending(e)) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
            false
        }
        Err(crate::store::AppendError::Io(e)) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
            false
        }
    }
}

fn quiescent_grade_a_empty(lookup: &RunScopeLookup) -> bool {
    matches!(lookup, RunScopeLookup::Active { .. })
}

fn reconcile_quiescent(
    common: &Path,
    rid: &str,
    target: scope::DesiredState,
    hold_generation: Option<(&'static str, u64)>,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("open_run:{e}"));
            return;
        }
    };
    let acquire = || {
        let wait = dl
            .saturating_duration_since(Instant::now())
            .min(STEP_LOCK_WAIT);
        dir.lock_timeout_or_kill_holder(wait, dl)
    };
    let lock = match acquire() {
        Ok(lock) => lock,
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return;
        }
    };
    let Some((mut records, tail_hash)) =
        quiescent_records(&dir, target, hold_generation, pending_out)
    else {
        return;
    };

    if target == scope::DesiredState::Paused && !seams::disabled("req_owner_check") {
        match scope::read_pause_request(common, rid) {
            Ok(Some(req))
                if !scope::supervisor_process_alive(
                    &req.request.supervisor,
                    &req.request.boot_id,
                ) =>
            {
                if let Err(e) = scope::remove_pause_request_if_matching(common, rid, &req, dl) {
                    push_pending_item(pending_out, "pause_request", format!("{e}"));
                }
            }
            Ok(_) => {}
            Err(e) => push_pending_item(pending_out, "pause_request", format!("{e}")),
        }
    }

    let lookup = scope::lookup_run_scope(common, rid);
    if target == scope::DesiredState::Held
        && !cancel_held_fanout_tasks_locked(
            &dir,
            &lock,
            &lookup,
            &mut records,
            &tail_hash,
            pending_out,
        )
    {
        return;
    }
    match &lookup {
        RunScopeLookup::Active { scope: sc, .. } => match scope::kill_scope(sc, common, rid, dl) {
            Ok(true) => {}
            Ok(false) => {
                push_pending_item(pending_out, "kill_scope", "scope_not_empty");
                return;
            }
            Err(e) => {
                push_pending_item(pending_out, "kill_scope", format!("{e}"));
                return;
            }
        },
        RunScopeLookup::ActiveGradeC { .. } => {
            match scope::kill_grade_c_run(common, rid, dl, GradeCKillMode::Graceful) {
                Ok(true) => {}
                Ok(false) => {
                    push_pending_item(pending_out, "kill_scope", "members_remain");
                    return;
                }
                Err(e) => {
                    push_pending_item(pending_out, "kill_scope", format!("{e}"));
                    return;
                }
            }
        }
        RunScopeLookup::Error(why) => {
            push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
            return;
        }
        RunScopeLookup::NoActiveScope { .. } => {}
        RunScopeLookup::Unscoped => {
            if !crate::verify::end_unscoped_children_until(
                common,
                rid,
                lookup.pinned_state_root(),
                dl,
            ) {
                push_pending_item(pending_out, "verify_dir", "unscoped_children_running");
                return;
            }
        }
    }

    if let Err(e) = scope::remove_run_verify_and_caches(
        common,
        rid,
        lookup.pinned_state_root(),
        &records,
        Some(dl),
    ) {
        push_pending_item(pending_out, "verify_dir", format!("{e}"));
    }
    let _ = cleanup_index_lock_3cond(
        common,
        rid,
        &records,
        quiescent_grade_a_empty(&lookup),
        dl,
        done_out,
        pending_out,
    );
    drop(lock);

    if let Err((msg, _)) = seams::fault("reconcile.killed") {
        push_pending_item(pending_out, "rmdir", msg);
        return;
    }

    let _lock = match acquire() {
        Ok(lock) => lock,
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return;
        }
    };
    if quiescent_records(&dir, target, hold_generation, pending_out).is_none() {
        return;
    }
    match scope::lookup_run_scope(common, rid) {
        RunScopeLookup::Active { scope: sc, .. } => {
            if !seams::disabled("recheck_empty") {
                match sc.populated() {
                    Ok(false) => {}
                    Ok(true) => {
                        push_pending_item(pending_out, "rmdir", "scope_not_empty");
                        return;
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "rmdir", format!("{e}"));
                        return;
                    }
                }
            }
            match sc.leaves() {
                Ok(leaves) => {
                    for leaf in leaves {
                        let name = format!("leaf:{}", leaf.name());
                        match leaf.remove() {
                            Ok(true) => {}
                            Ok(false) => push_pending_item(pending_out, name, "leaf_not_removed"),
                            Err(e) => push_pending_item(pending_out, name, format!("{e}")),
                        }
                    }
                }
                Err(e) => push_pending_item(pending_out, "rmdir", format!("{e}")),
            }
            match sc.thaw() {
                Ok(()) => push_done_once(done_out, "thaw"),
                Err(e) => push_pending_item(pending_out, "thaw", format!("{e}")),
            }
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            if !seams::disabled("recheck_empty") {
                match grade_c_run_is_empty(common, rid, dl) {
                    Ok(true) => {}
                    Ok(false) => {
                        push_pending_item(pending_out, "rmdir", "members_remain");
                        return;
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "scope_lookup", format!("{e}"));
                        return;
                    }
                }
            }
            if scope::is_grade_c_run_frozen(common, rid, dl) {
                match scope::thaw_grade_c_run(common, rid, dl) {
                    Ok(()) => push_done_once(done_out, "thaw"),
                    Err(e) => push_pending_item(pending_out, "thaw", format!("{e}")),
                }
            }
        }
        RunScopeLookup::Error(why) => {
            push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
            return;
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
    }
    if let Err(e) = scope::remove_all_receipts_checked(dir.directory_fd(), common, rid, Some(dl)) {
        push_pending_item(pending_out, "receipt", format!("{e}"));
    }
}

fn cleanup_stale_pause_request(common: &Path, rid: &str, deadline: Instant) -> io::Result<bool> {
    if seams::disabled("req_owner_check") {
        return Ok(false);
    }
    let Some(observed) = scope::read_pause_request(common, rid)? else {
        return Ok(false);
    };
    if !scope::pause_request_is_stale(common, &observed.request)? {
        return Ok(false);
    }
    scope::remove_pause_request_if_matching(common, rid, &observed, deadline)
}

fn reconcile_stale_pause_request(
    common: &Path,
    rid: &str,
    deadline: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    match cleanup_stale_pause_request(common, rid, deadline) {
        Ok(true) => push_done_once(done_out, "pause_request"),
        Ok(false) => {}
        Err(e) => push_pending_item(pending_out, "stale_files", format!("pause_request:{e}")),
    }
}

fn confirm_ledger_durable(
    dir: &RunDir,
    lock: &crate::store::RunLock,
    what: &str,
    pending: &mut Vec<Value>,
) -> bool {
    match dir.confirm_durable(lock) {
        Ok(()) => true,
        Err(e) => {
            push_pending_item(pending, what, e.to_string());
            false
        }
    }
}

fn confirm_resume_durable(
    dir: &RunDir,
    lock: &crate::store::RunLock,
    records: &[Record],
    done: &mut Vec<String>,
    pending: &mut Vec<Value>,
) -> bool {
    if records
        .iter()
        .any(|r| matches!(r.payload, Payload::RunResumed(_)))
    {
        if !confirm_ledger_durable(dir, lock, "resume_durability", pending) {
            return false;
        }
        push_done_once(done, "resume_durability");
    }
    true
}

fn read_paused_or_held_records(
    dir: &RunDir,
    rid: &str,
    pending: &mut Vec<Value>,
) -> Option<Vec<Record>> {
    if seams::disabled("relock_recheck") {
        return Some(Vec::new());
    }
    let bytes = match dir.read_ledger_quiet() {
        Ok(bytes) => bytes,
        Err(e) => {
            push_pending_item(pending, "ledger_unreadable", format!("io:{e}"));
            return None;
        }
    };
    let read = af_core::read(&bytes, rid);
    match scope::desired_state_checked(dir, &read) {
        Ok(scope::DesiredState::Paused) => {
            match crate::global_hold::effective_hold_for_control(dir.common()) {
                Ok(Some(active))
                    if active.mode == "cancel" && crate::hold::cancel_covers("paused") =>
                {
                    push_pending_item(pending, "abort_intent", "desired_changed_to_cancel");
                    return None;
                }
                Err(e) => {
                    push_pending_item(pending, "control_ledger", format!("{e}"));
                    return None;
                }
                Ok(_) => return Some(read.ledger.records),
            }
        }
        Ok(scope::DesiredState::Aborted) => {
            push_pending_item(pending, "promote", "desired_changed_to_aborted");
        }
        Ok(scope::DesiredState::Unknown) => {
            push_pending_item(pending, "ledger_unreadable", "corrupt_under_lock");
        }
        Ok(_) => push_pending_item(pending, "thaw", "desired_changed_from_paused"),
        Err(e) => push_pending_item(pending, "ledger_unreadable", format!("desired_state:{e}")),
    }
    None
}

fn grade_c_run_is_empty(common: &Path, rid: &str, dl: Instant) -> io::Result<bool> {
    let receipts = scope::list_grade_c_receipts_until(common, rid, dl)?;
    for (_, receipt) in &receipts {
        if scope::count_grade_c_leaf_members(common, rid, receipt, None, dl)? > 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn reconcile_paused(
    common: &Path,
    rid: &str,
    dl: Instant,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    if let Ok(dir_fd) = open_run_dirfd_nofollow(common, rid) {
        let mut owner_err = None;
        let owner_name = ["ledger.lock.owner".to_owned()];
        if cleanup_owner_files_in_dirfd(&dir_fd, &owner_name, dl, &mut owner_err) {
            push_done_once(done_out, "stale_files");
        }
    }
    let pending_before = pending_out.len();
    reconcile_paused_inner(common, rid, dl, done_out, pending_out);
    run_step8_stale_with_guard(
        common,
        rid,
        dl,
        pending_out.len() == pending_before,
        from_guard,
        done_out,
        pending_out,
    );
}

fn reconcile_paused_inner(
    common: &Path,
    rid: &str,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("open_run:{e}"));
            return;
        }
    };

    let lock = match dir.lock_timeout_while(STEP_LOCK_WAIT, dl, RunLockEviction::AfterWait, || {
        Ok(read_paused_or_held_records(&dir, rid, pending_out).is_some())
    }) {
        Ok(Some(l)) => l,
        Ok(None) => return,
        Err(e) => {
            if e.kind() == io::ErrorKind::TimedOut {
                push_pending_item(pending_out, "lock_holder", "busy: lock held");
            } else {
                push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            }
            return;
        }
    };

    let Some(records) = read_paused_or_held_records(&dir, rid, pending_out) else {
        return;
    };

    if !confirm_ledger_durable(&dir, &lock, "pause_durability", pending_out) {
        return;
    }

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);
    let scope_empty = match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            let kill_ok = match scope::kill_scope(sc, common, rid, dl) {
                Ok(true) => true,
                Ok(false) => {
                    push_pending_item(pending_out, "kill_scope", "members_remain");
                    false
                }
                Err(e) => {
                    push_pending_item(pending_out, "kill_scope", format!("{e}"));
                    false
                }
            };
            if let Ok(leaves) = sc.leaves() {
                for leaf in leaves {
                    let _ = scope::kill_leaf(&leaf, common, rid, dl);
                }
            }
            let pop_zero = matches!(sc.populated(), Ok(false));
            if !pop_zero {
                push_pending_item(pending_out, "kill_scope", "scope_not_empty");
            }
            kill_ok && pop_zero
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            match scope::kill_grade_c_run(common, rid, dl, GradeCKillMode::Graceful) {
                Ok(true) => true,
                Ok(false) => {
                    push_pending_item(pending_out, "kill_scope", "members_remain");
                    false
                }
                Err(e) => {
                    push_pending_item(pending_out, "kill_scope", format!("{e}"));
                    false
                }
            }
        }
        RunScopeLookup::NoActiveScope { .. } => true,
        RunScopeLookup::Unscoped => {
            if crate::verify::end_unscoped_children_until(common, rid, pinned_sr.as_deref(), dl) {
                true
            } else {
                push_pending_item(pending_out, "verify_dir", "unscoped_children_running");
                false
            }
        }
        RunScopeLookup::Error(e) => {
            push_pending_item(pending_out, "scope_lookup", e.clone());
            return;
        }
    };

    if let Err(why) =
        crate::leader_ff::reconcile_pending_for_run_until(common, rid, false, Some(dl))
    {
        push_pending_item(pending_out, "promote", format!("leader_ff:{why}"));
    }

    if scope_empty {
        let verify_ok = match scope::remove_run_verify(common, rid, pinned_sr.as_deref(), &records)
        {
            Ok(()) => true,
            Err(e) => {
                push_pending_item(pending_out, "verify_dir", format!("{e}"));
                false
            }
        };
        if verify_ok {
            match dir.has_checked("verify.cleanup.pending") {
                Ok(true) => {
                    if let Err(e) = dir.clear_verify_cleanup(&lock, dl) {
                        push_pending_item(pending_out, "verify_dir", format!("{e}"));
                    }
                }
                Ok(false) => {}
                Err(e) => push_pending_item(pending_out, "verify_dir", format!("{e}")),
            }
        }
        let grade_a_empty = matches!(
            scope_lookup,
            RunScopeLookup::Active { .. } | RunScopeLookup::NoActiveScope { .. }
        );
        let _ = cleanup_index_lock_3cond(
            common,
            rid,
            &records,
            grade_a_empty,
            dl,
            done_out,
            pending_out,
        );
    }

    drop(lock);

    if let Err((msg, _)) = seams::fault("reconcile.killed") {
        push_pending_item(pending_out, "rmdir", msg);
        return;
    }

    let lock2 = match dir.lock_timeout_while(STEP_LOCK_WAIT, dl, RunLockEviction::AfterWait, || {
        if read_paused_or_held_records(&dir, rid, pending_out).is_none() {
            return Ok(false);
        }
        if !seams::disabled("recheck_empty") {
            match scope::lookup_run_scope(common, rid) {
                RunScopeLookup::Active { scope: sc, .. } if sc.populated()? => {
                    push_pending_item(pending_out, "rmdir", "scope_not_empty");
                    return Ok(false);
                }
                RunScopeLookup::ActiveGradeC { .. } => {
                    match grade_c_run_is_empty(common, rid, dl) {
                        Ok(true) => {}
                        Ok(false) => {
                            push_pending_item(pending_out, "rmdir", "members_remain");
                            return Ok(false);
                        }
                        Err(e) => {
                            push_pending_item(pending_out, "scope_lookup", format!("{e}"));
                            return Ok(false);
                        }
                    }
                }
                RunScopeLookup::Error(e) => {
                    push_pending_item(pending_out, "scope_lookup", e);
                    return Ok(false);
                }
                _ => {}
            }
        }
        Ok(true)
    }) {
        Ok(Some(l)) => l,
        Ok(None) => return,
        Err(e) => {
            if e.kind() == io::ErrorKind::TimedOut {
                push_pending_item(pending_out, "lock_holder", "busy: lock held");
            } else {
                push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            }
            return;
        }
    };

    if read_paused_or_held_records(&dir, rid, pending_out).is_none()
        || !confirm_ledger_durable(&dir, &lock2, "pause_durability", pending_out)
    {
        return;
    }

    push_done_once(done_out, "pause_durability");
    let scope_lookup = scope::lookup_run_scope(common, rid);
    let mut leaves_clean = true;
    match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            if let Err((message, _)) = seams::fault("reconcile.pause_cleanup") {
                push_pending_item(pending_out, "rmdir", message);
                return;
            }
            if !seams::disabled("recheck_empty") {
                match sc.populated() {
                    Ok(false) => {}
                    Ok(true) => {
                        push_pending_item(pending_out, "rmdir", "scope_not_empty");
                        return;
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "rmdir", format!("populated_read:{e}"));
                        return;
                    }
                }
            }
            match sc.leaves() {
                Ok(leaves) => {
                    for leaf in leaves {
                        match scope::without_abort_intent(&dir, dl, || leaf.remove()) {
                            Ok(Some(true)) => {}
                            Ok(None) => {
                                push_pending_item(pending_out, "promote", "abort_intent_present");
                                return;
                            }
                            Ok(Some(false)) => {
                                leaves_clean = false;
                                push_pending_item(pending_out, "leaf", "leaf_busy_or_populated");
                            }
                            Err(e) => {
                                leaves_clean = false;
                                push_pending_item(pending_out, "leaf", format!("{e}"));
                            }
                        }
                    }
                }
                Err(e) => {
                    leaves_clean = false;
                    push_pending_item(pending_out, "leaf", format!("{e}"));
                }
            }
            if leaves_clean || seams::disabled("recheck_empty") {
                match sc.frozen() {
                    Ok(true) => match scope::without_abort_intent(&dir, dl, || sc.thaw()) {
                        Ok(Some(())) => push_done_once(done_out, "thaw"),
                        Ok(None) => {
                            push_pending_item(pending_out, "promote", "abort_intent_present");
                            return;
                        }
                        Err(e) => push_pending_item(pending_out, "thaw", format!("{e}")),
                    },
                    Ok(false) => {}
                    Err(e) => {
                        push_pending_item(pending_out, "thaw", format!("frozen_read:{e}"));
                    }
                }
            }
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            if let Err((message, _)) = seams::fault("reconcile.pause_cleanup") {
                push_pending_item(pending_out, "rmdir", message);
                return;
            }
            if !seams::disabled("recheck_empty") {
                match grade_c_run_is_empty(common, rid, dl) {
                    Ok(true) => {}
                    Ok(false) => {
                        push_pending_item(pending_out, "rmdir", "members_remain");
                        return;
                    }
                    Err(e) => {
                        push_pending_item(pending_out, "scope_lookup", format!("{e}"));
                        return;
                    }
                }
            }
            if scope::is_grade_c_run_frozen(common, rid, dl) {
                match scope::without_abort_intent(&dir, dl, || {
                    scope::thaw_grade_c_run(common, rid, dl)
                }) {
                    Ok(Some(())) => push_done_once(done_out, "thaw"),
                    Ok(None) => {
                        push_pending_item(pending_out, "promote", "abort_intent_present");
                        return;
                    }
                    Err(e) => push_pending_item(pending_out, "thaw", format!("{e}")),
                }
            }
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
        RunScopeLookup::Error(e) => {
            leaves_clean = false;
            push_pending_item(pending_out, "scope_lookup", e.clone());
        }
    }

    if leaves_clean {
        match scope::remove_paused_receipts_checked(common, rid) {
            Ok(true) => push_pending_item(pending_out, "receipt", "managed_supervisor_cleanup"),
            Ok(false) => {}
            Err(e) => push_pending_item(pending_out, "receipt", format!("{e}")),
        }
    }
    drop(lock2);
    #[cfg(feature = "test-seams")]
    let skip_pause_residue = seams::reboot_scope_enabled();
    #[cfg(not(feature = "test-seams"))]
    let skip_pause_residue = false;
    if !skip_pause_residue && let Err(e) = scope::remove_pause_request_residue(common, rid, dl) {
        push_pending_item(pending_out, "pause.request", e.to_string());
    }
}

/// CONTRACTS.md §6.2 `aborted` reconciliation (steps 0–8).
#[expect(
    clippy::too_many_arguments,
    reason = "aborted reconciliation shares the caller's deadline and report buffers"
)]
fn reconcile_aborted(
    leader: &Path,
    common: &Path,
    rid: &str,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    if let Some(empty) =
        abort_scope_before_lock(common, rid, dl, grade_c_mode, done_out, pending_out)
    {
        reconcile_aborted_after_kill(
            leader,
            common,
            rid,
            dl,
            grade_c_mode,
            from_guard,
            done_out,
            pending_out,
            empty,
        );
    }
}

fn abort_scope_before_lock(
    common: &Path,
    rid: &str,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> Option<bool> {
    if !verify_abort_intent_durability(common, rid, dl, pending_out) {
        return None;
    }

    let mut prelock_scope_empty = true;
    if !seams::disabled("pre_record_kill") {
        match scope::lookup_run_scope(common, rid) {
            RunScopeLookup::Active { scope: pre_sc, .. } => {
                let leaf_names =
                    scope::scope_leaf_names_for_run(common, rid, &pre_sc).unwrap_or_default();
                let had_members =
                    scope::scope_populated_for_run(common, rid, &pre_sc).unwrap_or(true);
                let _ = scope::freeze_scope(&pre_sc, common, rid);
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
                    return None;
                }
            }
            RunScopeLookup::ActiveGradeC { .. } => {
                let kill_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                let pairs =
                    scope::list_grade_c_receipts_until(common, rid, kill_dl).unwrap_or_default();
                let ok =
                    scope::kill_grade_c_run(common, rid, kill_dl, grade_c_mode).unwrap_or(false);
                if ok {
                    for (lname, _) in &pairs {
                        push_done_once(done_out, format!("leaf:{lname}"));
                    }
                }
                if !ok {
                    if matches!(grade_c_mode, GradeCKillMode::Sweep { .. }) {
                        push_pending_item(pending_out, "rmdir", "wait_empty_timeout");
                        return None;
                    }
                    prelock_scope_empty = false;
                }
                if let Err((msg, _)) = seams::fault("reconcile.killed") {
                    push_pending_item(pending_out, "rmdir", msg);
                    return None;
                }
            }
            RunScopeLookup::Error(why) => {
                push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
                prelock_scope_empty = false;
            }
            RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
        }
    }
    Some(prelock_scope_empty)
}

#[expect(
    clippy::too_many_arguments,
    reason = "shares the aborted reconciliation context and result buffers"
)]
fn reconcile_aborted_after_kill(
    leader: &Path,
    common: &Path,
    rid: &str,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    from_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
    prelock_scope_empty: bool,
) {
    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) => {
            push_pending_item(pending_out, "ledger_unreadable", format!("open_run:{e}"));
            run_step8_stale_with_guard(common, rid, dl, false, from_guard, done_out, pending_out);
            return;
        }
    };

    let lock_wait = dl
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    let lock = match dir.lock_timeout_or_kill_holder(lock_wait, dl) {
        Ok(lock) => lock,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            if seams::disabled("empty_under_lock") && prelock_scope_empty {
                let sl = scope::lookup_run_scope(common, rid);
                let _ = scope::remove_run_verify_and_caches(
                    common,
                    rid,
                    sl.pinned_state_root(),
                    &[],
                    None,
                );
                let _ = scope::remove_all_receipts_checked(dir.directory_fd(), common, rid, None);
                if let RunScopeLookup::Active { scope: sc, .. } = &sl {
                    let _ = sc.remove();
                }
                return;
            }
            push_pending_item(pending_out, "lock_holder", "run_lock_held");
            run_step8_stale_with_guard(common, rid, dl, false, from_guard, done_out, pending_out);
            return;
        }
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            run_step8_stale_with_guard(common, rid, dl, false, from_guard, done_out, pending_out);
            return;
        }
    };

    // Under `run.lock`: authoritative scope lookup & ledger/intent inspection.
    let scope_lookup = scope::lookup_run_scope(common, rid);
    #[cfg(feature = "test-seams")]
    if reconcile_reboot_scope(&scope_lookup, done_out, pending_out) {
        return;
    }

    let has_intent_locked = match dir.read_abort_intent().map(|intent| intent.is_some()) {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "intent_durability",
                format!("intent_check:{e}"),
            );
            run_step8_stale_with_guard(common, rid, dl, false, from_guard, done_out, pending_out);
            return;
        }
    };
    let aborted_marker_locked = match dir.aborted_marker_for_recovery() {
        Ok(marker) => marker,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "ledger_unreadable",
                format!("aborted_check:{e}"),
            );
            run_step8_stale_with_guard(common, rid, dl, false, from_guard, done_out, pending_out);
            return;
        }
    };

    let mut promoted_or_ended = false;
    let mut intent_still_pending = false;
    let mut ledger_records: Vec<Record> = Vec::new();

    if aborted_marker_locked == scope::AbortedMarker::Valid {
        if let Err(why) =
            crate::leader_ff::reconcile_pending_for_run_until(common, rid, false, Some(dl))
        {
            push_pending_item(pending_out, "promote", format!("leader_ff:{why}"));
        }
        promoted_or_ended = true;
        if let Ok(None) = dir.ledger_not_regular()
            && let Ok(bytes) = dir.read_ledger()
        {
            let read = af_core::read(&bytes, rid);
            if read.error.is_none() {
                ledger_records = read.ledger.records;
            }
        }
    } else {
        match dir.ledger_not_regular() {
            Ok(Some(unreadable_kind)) => {
                if let Err(why) =
                    crate::leader_ff::reconcile_pending_for_run_until(common, rid, false, Some(dl))
                {
                    push_pending_item(pending_out, "promote", format!("leader_ff:{why}"));
                }
                if has_intent_locked {
                    let freeze_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                    match scope::confirm_frozen_for_abort(&scope_lookup, common, rid, freeze_dl) {
                        Ok(true) => {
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
                                push_pending_item(
                                    pending_out,
                                    "promote",
                                    format!("aborted_json:{e}"),
                                );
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
                    if bytes.is_empty() || af_core::read(&bytes, rid).error.is_some() {
                        let read = af_core::read(&bytes, rid);
                        if let Err(why) = crate::leader_ff::reconcile_pending_for_run_until(
                            common,
                            rid,
                            false,
                            Some(dl),
                        ) {
                            push_pending_item(pending_out, "promote", format!("leader_ff:{why}"));
                        }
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
                            let kind = if bytes.is_empty() {
                                "empty_ledger"
                            } else {
                                "corrupt_ledger"
                            };
                            push_pending_item(pending_out, "ledger_unreadable", kind);
                        }
                    } else {
                        let read = af_core::read(&bytes, rid);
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
                            if let Err(why) = crate::leader_ff::reconcile_pending_for_run_until(
                                common,
                                rid,
                                false,
                                Some(dl),
                            ) {
                                push_pending_item(
                                    pending_out,
                                    "promote",
                                    format!("leader_ff:{why}"),
                                );
                            }
                            promoted_or_ended = true;
                        } else if already_done {
                            drop(lock);
                            let empty_set = BTreeSet::new();
                            let _ = reconcile_done(
                                leader,
                                common,
                                rid,
                                false,
                                &ledger_records,
                                has_intent_locked,
                                &empty_set,
                                dl,
                                grade_c_mode,
                                from_guard,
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
                            let p =
                                principal::of_run_scoped(Some(common), Some(rid), &ledger_records);
                            let freeze_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
                            match scope::promote_intent_locked_outcome(
                                &dir,
                                rid,
                                &lock,
                                &read,
                                p,
                                &scope_lookup,
                                freeze_dl,
                            ) {
                                Ok(scope::PromoteIntentOutcome::Promoted) => {
                                    promoted_or_ended = true;
                                    push_done_once(done_out, "promote");
                                    if let Err((msg, _)) = seams::fault("reconcile.promoted") {
                                        drop(lock);
                                        push_pending_item(pending_out, "promote", msg);
                                        return;
                                    }
                                }
                                Ok(scope::PromoteIntentOutcome::PromotedPendingFf(why)) => {
                                    promoted_or_ended = true;
                                    push_pending_item(
                                        pending_out,
                                        "promote",
                                        format!("leader_ff:{why}"),
                                    );
                                    if let Err((msg, _)) = seams::fault("reconcile.promoted") {
                                        drop(lock);
                                        push_pending_item(pending_out, "promote", msg);
                                        return;
                                    }
                                }
                                Ok(scope::PromoteIntentOutcome::FreezeTimeout) => {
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
    }

    if aborted_marker_locked == scope::AbortedMarker::Invalid
        && promoted_or_ended
        && !ledger_records.is_empty()
        && let Err(e) = lifecycle::repair_recorded_abort_marker(&dir, &lock)
    {
        push_pending_item(pending_out, "promote", e);
    }

    // Step 2(b): confirm `populated 0` strictly under `run.lock` (CONTRACTS.md §6.2(2)(b)).
    let empty_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
    let (empty_ok, leaf_items) = scope::confirm_empty_under_lock_with_mode(
        &scope_lookup,
        common,
        rid,
        empty_dl,
        grade_c_mode,
    );
    for li in leaf_items {
        push_pending_item(pending_out, li, "scope_not_empty");
    }
    if empty_ok && let Err((msg, _)) = seams::fault("reconcile.emptied") {
        drop(lock);
        push_pending_item(pending_out, "rmdir", msg);
        return;
    }

    // Step 2(c): release claim under lock ONLY when terminal AND empty confirmed.
    if promoted_or_ended && empty_ok && !intent_still_pending {
        match claim::release(leader, rid) {
            Ok(true) => {
                push_done_once(done_out, "claim");
                if let Err((msg, _)) = seams::fault("reconcile.claim") {
                    drop(lock);
                    push_pending_item(pending_out, "claim", msg);
                    return;
                }
            }
            Ok(false) => {}
            Err(e) => {
                push_pending_item(pending_out, "claim", format!("{e}"));
            }
        }
    }

    let mut budget_orphans_ok = true;
    if promoted_or_ended && empty_ok {
        if !ledger_records.is_empty() {
            if let Err(e) = crate::review::end_budget_orphans_until(
                &dir,
                common,
                &lock,
                &ledger_records,
                rid,
                "abort",
                empty_ok,
                Some(dl),
            ) {
                budget_orphans_ok = false;
                push_pending_item(pending_out, "verify_dir", e.0);
            }
        } else if matches!(scope_lookup, RunScopeLookup::Unscoped) {
            let reviewers = crate::review::end_reviewers_by_id_until(Some(common), rid, dl);
            let pin = crate::scope::read_pinned_state_root_strict(common, rid);
            let before_entries = verify_root_subdir_count(&pin, rid);
            crate::verify::remove_ended_run_dirs_by_id_with_pin(&pin, rid, &reviewers.unconfirmed);
            let after_entries = verify_root_subdir_count(&pin, rid);
            if after_entries < before_entries && reviewers.unconfirmed.is_empty() {
                push_done_once(done_out, "verify_dir");
            }
            if !reviewers.unconfirmed.is_empty() {
                budget_orphans_ok = false;
                push_pending_item(
                    pending_out,
                    "verify_dir",
                    format!(
                        "unconfirmed_reviewers:{}",
                        reviewers
                            .unconfirmed
                            .iter()
                            .map(|p| p.to_string_lossy().into_owned())
                            .collect::<Vec<_>>()
                            .join(",")
                    ),
                );
            }
        }
    }

    confirm_resume_durable(&dir, &lock, &ledger_records, done_out, pending_out);

    drop(lock);

    // Bounded managed supervisor stop AFTER lock release so Step 2 never starves (#184 M19).
    let managed_dl = dl.min(Instant::now() + Duration::from_secs(2));
    crate::managed::abort_stop_until(rid, managed_dl);

    let steps_3_to_7 = promoted_or_ended && empty_ok && budget_orphans_ok && !intent_still_pending;
    finish_aborted_post_lock_with_guard(
        leader,
        common,
        rid,
        &scope_lookup,
        &ledger_records,
        dl,
        steps_3_to_7,
        empty_ok,
        true,
        true,
        from_guard,
        done_out,
        pending_out,
    );
}

/// Step 5 start-journal rollback under `worktree-create.lock` (#184 M12):
/// keeps journal open and emits `pending: start_journal` if `ctl` unavailable or `left > 0`.
fn reconcile_start_journal(
    leader: &Path,
    common: &Path,
    rid: &str,
    dl: Instant,
    committed_dir: Option<&RunDir>,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let jpath = journal::dir(common).join(format!("{rid}.json"));
    match fs::symlink_metadata(&jpath) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => {
            push_pending_item(pending_out, "start_journal", format!("stat:{e}"));
            return;
        }
        Ok(_) => {}
    }
    if Instant::now() >= dl {
        push_pending_item(pending_out, "start_journal", "budget_expired");
        return;
    }
    let lock_dl = dl.min(Instant::now() + STEP_LOCK_WAIT);
    let _create_lock = match TimedLock::acquire_until(
        &journal::lock_path(common),
        "reconcile-journal",
        lock_dl,
        HolderKillPolicy::AfterOwnerAge,
    ) {
        Ok(l) => l,
        Err(e) => {
            push_pending_item(pending_out, "start_journal", format!("create_lock:{e}"));
            return;
        }
    };
    if let Some(dir) = committed_dir {
        let result = (|| -> io::Result<()> {
            let _lock = lock_for_terminal_cleanup(dir, dl)?;
            if !dir.has_checked(crate::store::LEDGER)? {
                return Err(io::Error::other("committed ledger unavailable"));
            }
            journal::close_committed_until(common, rid, dl)
        })();
        match result {
            Ok(()) => push_done_once(done_out, "start_journal"),
            Err(e) => push_pending_item(pending_out, "start_journal", e.to_string()),
        }
        return;
    }
    let Some(ctl) = lifecycle::ctl(common) else {
        push_pending_item(pending_out, "start_journal", "git_ctl_unavailable");
        return;
    };
    match journal::rollback_request_with_policy(&ctl, leader, common, rid, dl, true) {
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
}

/// CONTRACTS.md §6.1 `done` reconciliation.
/// NEVER returns empty `pending` if `desired` changed under lock (#185 M1, #184 B3).
#[allow(clippy::too_many_arguments)]
fn reconcile_done(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    initial_records: &[Record],
    initial_has_intent: bool,
    initial_dead_leaves: &BTreeSet<String>,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    from_guard: bool,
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

    let relock_disabled = seams::disabled("relock_recheck");
    let mut records: Vec<Record> = initial_records.to_vec();
    let mut has_intent = initial_has_intent;
    if !relock_disabled {
        let has_aborted_marker = match dir.aborted_marker_for_recovery() {
            Ok(marker) => marker == scope::AbortedMarker::Valid,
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
            if Instant::now() < dl {
                reconcile_aborted(
                    leader,
                    common,
                    rid,
                    dl,
                    grade_c_mode,
                    from_guard,
                    done_out,
                    pending_out,
                );
            } else {
                push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
            }
            return "aborted";
        }
        has_intent = match dir.read_abort_intent().map(|intent| intent.is_some()) {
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
            if Instant::now() < dl {
                reconcile_aborted(
                    leader,
                    common,
                    rid,
                    dl,
                    grade_c_mode,
                    from_guard,
                    done_out,
                    pending_out,
                );
            } else {
                push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
            }
            return "aborted";
        }
        if !read
            .ledger
            .records
            .iter()
            .any(|r| matches!(r.payload, Payload::RunDone(_)))
        {
            drop(lock);
            if has_intent {
                if Instant::now() < dl {
                    reconcile_aborted(
                        leader,
                        common,
                        rid,
                        dl,
                        grade_c_mode,
                        from_guard,
                        done_out,
                        pending_out,
                    );
                } else {
                    push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
                }
                return "aborted";
            }
            push_pending_item(pending_out, "thaw", "desired_changed_to_live");
            return "live";
        }
        records = read.ledger.records;
    }
    if !confirm_resume_durable(&dir, &lock, &records, done_out, pending_out) {
        return "done";
    }
    if let Err(why) = crate::leader_ff::reconcile_pending_for_run_until(common, rid, true, Some(dl))
    {
        push_pending_item(pending_out, "stale_files", format!("leader_ff:{why}"));
    }
    if has_intent && !verify_abort_intent_durability(common, rid, dl, pending_out) {
        return "done";
    }

    let mut has_end_workers_intent = match dir.has_checked("end_workers.intent") {
        Ok(b) => b,
        Err(e) => {
            drop(lock);
            push_pending_item(
                pending_out,
                "intent_durability",
                format!("end_workers_check:{e}"),
            );
            return "done";
        }
    };
    if end_workers && !has_end_workers_intent {
        let result = crate::store::check_cleanup_deadline(Some(dl))
            .and_then(|()| dir.write_sidecar(&lock, "end_workers.intent", b"1\n"));
        if let Err(e) = result {
            drop(lock);
            push_pending_item(
                pending_out,
                "intent_durability",
                format!("end_workers_write:{e}"),
            );
            return "done";
        }
        has_end_workers_intent = true;
    }
    let force_all = end_workers || has_intent || has_end_workers_intent;

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);

    let mut all_leaves_gone = true;
    let mut active_leaf_names: Vec<String> = Vec::new();
    match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            match scope_frozen_checked(sc, common, rid) {
                Ok(true) => {
                    match crate::store::check_cleanup_deadline(Some(dl))
                        .and_then(|()| scope::thaw_scope(sc, common, rid))
                    {
                        Ok(()) => push_done_once(done_out, "thaw"),
                        Err(e) => push_pending_item(pending_out, "thaw", e.to_string()),
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    push_pending_item(pending_out, "thaw", format!("frozen_read:{e}"));
                }
            }
            match scope::scope_leaves_for_run_ro(common, rid, sc) {
                Ok(leaves) => {
                    for leaf in leaves {
                        let lname = leaf.name().to_owned();
                        active_leaf_names.push(lname.clone());
                        let is_aux = board::is_aux_leaf(&lname);
                        let was_dead_initially = initial_dead_leaves.contains(&lname);
                        let kill_this = if force_all || is_aux {
                            true
                        } else if relock_disabled {
                            was_dead_initially
                        } else {
                            let owner_alive = match leaf_owner_alive_checked(common, rid, &leaf) {
                                Ok(v) => v,
                                Err(e) => {
                                    push_pending_item(pending_out, format!("leaf:{lname}"), e);
                                    all_leaves_gone = false;
                                    continue;
                                }
                            };
                            if owner_alive {
                                all_leaves_gone = false;
                                false
                            } else if was_dead_initially {
                                true
                            } else {
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    "state_changed_recheck",
                                );
                                all_leaves_gone = false;
                                false
                            }
                        };
                        if !kill_this {
                            continue;
                        }
                        let now = Instant::now();
                        if now >= dl {
                            all_leaves_gone = false;
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                "budget_expired",
                            );
                            continue;
                        }
                        let wait_dl = dl.min(now + Duration::from_secs(3));
                        if scope::kill_leaf(&leaf, common, rid, wait_dl).unwrap_or(false) {
                            // Strictly check `Ok(true)` on `leaf.remove()` — NEVER treat `Ok(false)` as success (#184 B4)!
                            match leaf.remove_until(dl) {
                                Ok(true) => {
                                    push_done_once(done_out, format!("leaf:{lname}"));
                                    if let Err(e) = scope::remove_receipt_in_run_dir(
                                        dir.directory_fd(),
                                        common,
                                        rid,
                                        &lname,
                                        Some(dl),
                                    ) {
                                        push_pending_item(pending_out, "receipt", format!("{e}"));
                                    }
                                }
                                Ok(false) => {
                                    all_leaves_gone = false;
                                    push_pending_item(
                                        pending_out,
                                        format!("leaf:{lname}"),
                                        "leaf_not_empty",
                                    );
                                }
                                Err(e) => {
                                    all_leaves_gone = false;
                                    push_pending_item(
                                        pending_out,
                                        format!("leaf:{lname}"),
                                        format!("rmdir_failed:{e}"),
                                    );
                                }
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
        RunScopeLookup::ActiveGradeC { .. } => {
            if scope::is_grade_c_run_frozen(common, rid, dl) {
                if scope::thaw_grade_c_run(common, rid, dl).is_ok() {
                    push_done_once(done_out, "thaw");
                } else {
                    push_pending_item(pending_out, "thaw", "thaw_failed");
                }
            }
            match scope::list_grade_c_receipts_until(common, rid, dl) {
                Ok(pairs) => {
                    for (lname, receipt) in pairs {
                        active_leaf_names.push(lname.clone());
                        let is_aux = board::is_aux_leaf(&lname);
                        let was_dead_initially = initial_dead_leaves.contains(&lname);
                        let kill_this = if force_all || is_aux {
                            true
                        } else if relock_disabled {
                            was_dead_initially
                        } else if scope::receipt_supervisor_alive(&receipt) {
                            all_leaves_gone = false;
                            false
                        } else if was_dead_initially {
                            true
                        } else {
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                "state_changed_recheck",
                            );
                            all_leaves_gone = false;
                            false
                        };
                        if !kill_this {
                            continue;
                        }
                        let wait_dl = dl.min(Instant::now() + Duration::from_secs(3));
                        match scope::kill_grade_c_leaf_with_mode(
                            common,
                            rid,
                            &receipt,
                            wait_dl,
                            grade_c_mode,
                        ) {
                            Ok(true) => {
                                push_done_once(done_out, format!("leaf:{lname}"));
                                if let Err(e) = scope::remove_receipt_checked(common, rid, &lname) {
                                    push_pending_item(pending_out, "receipt", format!("{e}"));
                                }
                            }
                            Ok(false) => {
                                all_leaves_gone = false;
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    "wait_empty_timeout",
                                );
                            }
                            Err(e) => {
                                all_leaves_gone = false;
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    format!("{e}"),
                                );
                            }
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

    if !(matches!(scope_lookup, RunScopeLookup::Error(_)) || force_all && all_leaves_gone) {
        cleanup_orphaned_dead_receipts_locked(
            &dir,
            rid,
            initial_records,
            &active_leaf_names,
            None,
            dl,
            (done_out, pending_out),
        );
    }

    drop(lock);

    // When `force_all` (`abort.intent`, `--end-workers`, or `end_workers.intent`) and all leaves are gone:
    // run §6.2 steps 3 -> 5 -> 6 -> 7 -> 8 in strict order, keeping `abort.intent` intact (§2.4(2))!
    if force_all && all_leaves_gone {
        let pending_before = pending_out.len();
        let had_verify =
            scope::has_residual_verify_or_cache(common, rid, pinned_sr.as_deref(), &records);
        if let Err(e) = scope::remove_run_verify_and_caches(
            common,
            rid,
            pinned_sr.as_deref(),
            &records,
            Some(dl),
        ) {
            push_pending_item(pending_out, "verify_dir", format!("{e}"));
        } else if had_verify {
            push_done_once(done_out, "verify_dir");
        }

        let had_receipts = run_has_any_receipts(common, rid);
        if let Err(e) = cleanup_terminal_receipts_in(&dir, dl) {
            push_pending_item(pending_out, "receipt", format!("{e}"));
        } else if had_receipts {
            push_done_once(done_out, "receipt");
        }

        reconcile_start_journal(leader, common, rid, dl, Some(&dir), done_out, pending_out);

        let grade_a_empty = !cfg!(target_os = "macos")
            && matches!(
                scope_lookup,
                RunScopeLookup::Active { .. } | RunScopeLookup::NoActiveScope { .. }
            )
            && !scope::run_is_best_effort(common, Some(rid));
        let _ = cleanup_index_lock_3cond(
            common,
            rid,
            &records,
            grade_a_empty,
            dl,
            done_out,
            pending_out,
        );

        if let RunScopeLookup::Active { scope: sc, .. } = &scope_lookup {
            match sc.remove_until(dl) {
                Ok(true) => push_done_once(done_out, "rmdir"),
                Ok(false) => push_pending_item(pending_out, "rmdir", "scope_not_empty"),
                Err(e) => push_pending_item(pending_out, "rmdir", format!("{e}")),
            }
        }
        if has_end_workers_intent && pending_out.len() == pending_before && Instant::now() < dl {
            let _ = unlinkat(dir.directory_fd(), "end_workers.intent", AtFlags::empty());
        }
    }

    // Stop active timer ONLY when converged AND `force_all` (so a plain `done` pass never stops
    // a timer armed by a concurrent `abort` that hasn't published `abort.intent` yet, #184 M16)!
    let stop_timer = pending_out.is_empty() && force_all;
    run_step8_stale_with_guard(
        common,
        rid,
        dl,
        stop_timer,
        from_guard,
        done_out,
        pending_out,
    );
    "done"
}

/// CONTRACTS.md §6.1 `live` reconciliation:
/// - Acquires `run.lock` with `allow_wait_kill = false` (§6.5(c)(d) ONLY — never kills healthy holders!).
/// - NEVER returns empty `pending` if `desired` changed under lock (dispatches to `aborted` or emits `pending`, #185 M1, #184 B3).
/// - Minimal `AF_TEST_DISABLE=relock_recheck` (#185 m12): only skips under-lock re-read and uses
///   pre-lock `initial_dead_leaves`, without forcing live leaves dead.
/// - Treats `Leaf::remove() == Ok(false)` or `kill/remove Err` as `any_live_aux = true` + `pending` (#184 B4).
/// - Cleans dead-aux verify/cache STRICTLY INSIDE `run.lock` (never after `drop(lock)`).
#[allow(clippy::too_many_arguments)]
fn reconcile_live(
    leader: &Path,
    common: &Path,
    rid: &str,
    initial_records: &[Record],
    initial_dead_leaves: &BTreeSet<String>,
    dl: Instant,
    grade_c_mode: GradeCKillMode<'_>,
    from_guard: bool,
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

    let prepared_deadline = dl.min(Instant::now() + Duration::from_millis(250));
    match dir.cleanup_prepared_ledgers(&lock, prepared_deadline) {
        Ok(true) => push_done_once(done_out, "stale_files"),
        Ok(false) => {}
        Err(e) => push_pending_item(
            pending_out,
            "stale_files",
            format!("prepared ledger cleanup: {e}"),
        ),
    }

    let relock_disabled = seams::disabled("relock_recheck");
    let mut records: Vec<Record> = initial_records.to_vec();
    if !relock_disabled {
        // CONTRACTS.md §2.4 precedence: `aborted.json`/`run.aborted` > `run.done` > `abort.intent`.
        match scope::valid_aborted_marker(common, rid) {
            Ok(true) => {
                drop(lock);
                if Instant::now() < dl {
                    reconcile_aborted(
                        leader,
                        common,
                        rid,
                        dl,
                        grade_c_mode,
                        from_guard,
                        done_out,
                        pending_out,
                    );
                } else {
                    push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
                }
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
        match dir.read_ledger() {
            Ok(bytes) => {
                let read = af_core::read(&bytes, rid);
                if read.error.is_some() {
                    match dir.read_abort_intent().map(|intent| intent.is_some()) {
                        Ok(true) => {
                            drop(lock);
                            if Instant::now() < dl {
                                reconcile_aborted(
                                    leader,
                                    common,
                                    rid,
                                    dl,
                                    grade_c_mode,
                                    from_guard,
                                    done_out,
                                    pending_out,
                                );
                            } else {
                                push_pending_item(
                                    pending_out,
                                    "promote",
                                    "desired_changed_to_aborted",
                                );
                            }
                            return "aborted";
                        }
                        Ok(false) => {
                            drop(lock);
                            push_pending_item(pending_out, "ledger_unreadable", "corrupt_ledger");
                            return "unknown";
                        }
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
                }
                if read
                    .ledger
                    .records
                    .iter()
                    .any(|r| matches!(r.payload, Payload::RunAborted(_)))
                {
                    drop(lock);
                    if Instant::now() < dl {
                        reconcile_aborted(
                            leader,
                            common,
                            rid,
                            dl,
                            grade_c_mode,
                            from_guard,
                            done_out,
                            pending_out,
                        );
                    } else {
                        push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
                    }
                    return "aborted";
                }
                if read
                    .ledger
                    .records
                    .iter()
                    .any(|r| matches!(r.payload, Payload::RunDone(_)))
                {
                    drop(lock);
                    if Instant::now() < dl {
                        return reconcile_done(
                            leader,
                            common,
                            rid,
                            false,
                            &read.ledger.records,
                            false,
                            initial_dead_leaves,
                            dl,
                            grade_c_mode,
                            from_guard,
                            done_out,
                            pending_out,
                        );
                    }
                    push_pending_item(pending_out, "thaw", "desired_changed_to_done");
                    return "done";
                }
                let active_hold = crate::global_hold::effective_hold_for_control(common);
                let stopped = if scope::ledger_is_paused(&read.ledger.records) {
                    Some("paused")
                } else if matches!(active_hold, Ok(Some(_))) {
                    Some("held")
                } else {
                    None
                };
                if let Some(desired) = stopped {
                    drop(lock);
                    if Instant::now() < dl {
                        return reconcile_stopped(
                            leader,
                            common,
                            rid,
                            desired,
                            active_hold,
                            dl,
                            grade_c_mode,
                            from_guard,
                            done_out,
                            pending_out,
                        );
                    }
                    push_pending_item(pending_out, "thaw", format!("desired_changed_to_{desired}"));
                    return desired;
                }
                if let Err(e) = active_hold {
                    push_pending_item(pending_out, "control_ledger", format!("{e}"));
                    return "unknown";
                }
                match dir.has_checked("abort.intent") {
                    Ok(true) => {
                        drop(lock);
                        if Instant::now() < dl {
                            reconcile_aborted(
                                leader,
                                common,
                                rid,
                                dl,
                                grade_c_mode,
                                from_guard,
                                done_out,
                                pending_out,
                            );
                        } else {
                            push_pending_item(pending_out, "promote", "desired_changed_to_aborted");
                        }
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
                if let Err(why) =
                    crate::leader_ff::reconcile_pending_for_run_until(common, rid, false, Some(dl))
                {
                    drop(lock);
                    push_pending_item(pending_out, "promote", why);
                    return "live";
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

    if !confirm_resume_durable(&dir, &lock, &records, done_out, pending_out) {
        return "live";
    }

    let scope_lookup = scope::lookup_run_scope(common, rid);
    #[cfg(feature = "test-seams")]
    if reconcile_reboot_scope(&scope_lookup, done_out, pending_out) {
        return "live";
    }
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);

    let mut active_leaf_names = Vec::new();
    let can_clean_verify = match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            if let Err(e) = sc.populated() {
                push_pending_item(pending_out, "rmdir", format!("populated_read:{e}"));
            }
            match scope_frozen_checked(sc, common, rid) {
                Ok(true) => {
                    match scope::without_abort_intent(&dir, dl, || {
                        scope::thaw_scope(sc, common, rid)
                    }) {
                        Ok(Some(())) => push_done_once(done_out, "thaw"),
                        Ok(None) => {
                            drop(lock);
                            if Instant::now() < dl {
                                reconcile_aborted(
                                    leader,
                                    common,
                                    rid,
                                    dl,
                                    grade_c_mode,
                                    from_guard,
                                    done_out,
                                    pending_out,
                                );
                            } else {
                                push_pending_item(
                                    pending_out,
                                    "promote",
                                    "desired_changed_before_thaw",
                                );
                            }
                            return "aborted";
                        }
                        Err(e) => {
                            push_pending_item(pending_out, "thaw", format!("thaw_failed:{e}"))
                        }
                    }
                }
                Ok(false) => {}
                Err(e) => {
                    push_pending_item(pending_out, "thaw", format!("frozen_read:{e}"));
                }
            }

            // (b) & (c): dead-owner worker and aux leaves.
            let mut any_live_aux = false;
            let cancelled_task_leaves: BTreeSet<_> = records
                .iter()
                .filter_map(|record| match &record.payload {
                    Payload::AttemptCancelled(cancel) => {
                        Some(format!("task-{}-{}", cancel.task, cancel.attempt))
                    }
                    _ => None,
                })
                .collect();
            match scope::scope_leaves_for_run_ro(common, rid, sc) {
                Ok(leaves) => {
                    for leaf in leaves {
                        let lname = leaf.name().to_owned();
                        let is_aux = board::is_aux_leaf(&lname);
                        let was_dead_initially = initial_dead_leaves.contains(&lname);
                        let reap = || {
                            let now = Instant::now();
                            if now >= dl {
                                return Err("budget_expired".to_owned());
                            }
                            let wait_dl = dl.min(now + Duration::from_secs(3));
                            if !scope::kill_leaf(&leaf, common, rid, wait_dl).unwrap_or(false) {
                                return Err("wait_empty_timeout".to_owned());
                            }
                            if is_aux {
                                dir.mark_verify_cleanup(&lock, dl)
                                    .map_err(|e| e.to_string())?;
                            }
                            crate::store::check_cleanup_deadline(Some(dl))
                                .map_err(|e| e.to_string())?;
                            match scope::without_abort_intent(&dir, dl, || leaf.remove_until(dl)) {
                                Ok(None) => Err("abort_intent_present".to_owned()),
                                Ok(Some(true)) => Ok(()),
                                Ok(Some(false)) => Err("leaf_not_empty".to_owned()),
                                Err(e) => Err(format!("rmdir_failed:{e}")),
                            }
                        };
                        let action = if cancelled_task_leaves.contains(&lname) {
                            reconcile_live_leaf(false, true, reap)
                        } else if relock_disabled {
                            // Minimal `relock_recheck` disable (#185 m12): trust stale pre-lock
                            // snapshot without re-checking current owner liveness!
                            reconcile_live_leaf(!was_dead_initially, was_dead_initially, reap)
                        } else {
                            let owner_alive = match leaf_owner_alive_checked(common, rid, &leaf) {
                                Ok(v) => v,
                                Err(e) => {
                                    push_pending_item(pending_out, format!("leaf:{lname}"), e);
                                    if is_aux {
                                        any_live_aux = true;
                                    }
                                    active_leaf_names.push(lname);
                                    continue;
                                }
                            };
                            reconcile_live_leaf(owner_alive, was_dead_initially, reap)
                        };
                        match action {
                            LiveLeafAction::Keep => {
                                if let Err(e) = leaf.populated() {
                                    push_pending_item(
                                        pending_out,
                                        format!("leaf:{lname}"),
                                        format!("populated_read:{e}"),
                                    );
                                }
                                any_live_aux |= is_aux && !relock_disabled;
                            }
                            LiveLeafAction::Recheck => {
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    "state_changed_recheck",
                                );
                                any_live_aux |= is_aux;
                            }
                            LiveLeafAction::Reaped(Ok(())) => {
                                push_done_once(done_out, format!("leaf:{lname}"));
                                if let Err(e) = scope::remove_receipt_in_run_dir(
                                    dir.directory_fd(),
                                    common,
                                    rid,
                                    &lname,
                                    Some(dl),
                                ) {
                                    push_pending_item(pending_out, "receipt", format!("{e}"));
                                }
                                continue;
                            }
                            LiveLeafAction::Reaped(Err(reason))
                                if reason == "abort_intent_present" =>
                            {
                                drop(lock);
                                if Instant::now() < dl {
                                    reconcile_aborted(
                                        leader,
                                        common,
                                        rid,
                                        dl,
                                        grade_c_mode,
                                        from_guard,
                                        done_out,
                                        pending_out,
                                    );
                                } else {
                                    push_pending_item(
                                        pending_out,
                                        "promote",
                                        "abort_intent_present",
                                    );
                                }
                                return "aborted";
                            }
                            LiveLeafAction::Reaped(Err(reason)) => {
                                any_live_aux |= is_aux;
                                push_pending_item(pending_out, format!("leaf:{lname}"), reason);
                            }
                        }
                        active_leaf_names.push(lname);
                    }
                }
                Err(e) => {
                    any_live_aux = true;
                    push_pending_item(pending_out, "rmdir", format!("leaves_read:{e}"));
                }
            }

            Some(!any_live_aux)
        }
        RunScopeLookup::ActiveGradeC { .. } => {
            if scope::is_grade_c_run_frozen(common, rid, dl) {
                let gate_wait = dl
                    .saturating_duration_since(Instant::now())
                    .min(Duration::from_secs(1));
                let gate = match dir.lock_commit_gate_with_budget(gate_wait, Some(dl)) {
                    Ok(g) => g,
                    Err(e) => {
                        push_pending_item(pending_out, "thaw", format!("commit_gate:{e}"));
                        drop(lock);
                        return "live";
                    }
                };
                if let Some(ref g) = gate
                    && let Err(e) = g.verify_inode()
                {
                    drop(gate);
                    drop(lock);
                    push_pending_item(pending_out, "thaw", format!("commit_gate_verify:{e}"));
                    return "live";
                }
                if !relock_disabled {
                    let aborted_now = match dir.has_checked("aborted.json") {
                        Ok(v) => v,
                        Err(e) => {
                            drop(gate);
                            drop(lock);
                            push_pending_item(
                                pending_out,
                                "ledger_unreadable",
                                format!("aborted_check:{e}"),
                            );
                            return "unknown";
                        }
                    };
                    let intent_now = match dir.has_checked("abort.intent") {
                        Ok(v) => v,
                        Err(e) => {
                            drop(gate);
                            drop(lock);
                            push_pending_item(
                                pending_out,
                                "intent_durability",
                                format!("intent_check:{e}"),
                            );
                            return "unknown";
                        }
                    };
                    if aborted_now || intent_now {
                        drop(gate);
                        drop(lock);
                        if Instant::now() < dl {
                            reconcile_aborted(
                                leader,
                                common,
                                rid,
                                dl,
                                grade_c_mode,
                                from_guard,
                                done_out,
                                pending_out,
                            );
                        } else {
                            push_pending_item(
                                pending_out,
                                "promote",
                                "desired_changed_before_thaw",
                            );
                        }
                        return "aborted";
                    }
                }
                if let Err(e) = scope::thaw_grade_c_run(common, rid, dl) {
                    push_pending_item(pending_out, "thaw", format!("thaw_failed:{e}"));
                } else {
                    push_done_once(done_out, "thaw");
                }
                drop(gate);
            }
            let mut any_live_aux = false;
            match scope::list_grade_c_receipts_until(common, rid, dl) {
                Ok(pairs) => {
                    for (lname, receipt) in pairs {
                        let is_aux = board::is_aux_leaf(&lname);
                        let was_dead_initially = initial_dead_leaves.contains(&lname);
                        let should_kill = if relock_disabled {
                            was_dead_initially
                        } else if scope::receipt_supervisor_alive(&receipt) {
                            if is_aux {
                                any_live_aux = true;
                            }
                            false
                        } else if was_dead_initially {
                            true
                        } else {
                            push_pending_item(
                                pending_out,
                                format!("leaf:{lname}"),
                                "state_changed_recheck",
                            );
                            if is_aux {
                                any_live_aux = true;
                            }
                            false
                        };
                        if !should_kill {
                            active_leaf_names.push(lname);
                            continue;
                        }
                        if is_aux && let Err(e) = dir.mark_verify_cleanup(&lock, dl) {
                            any_live_aux = true;
                            active_leaf_names.push(lname);
                            push_pending_item(pending_out, "verify_dir", e.to_string());
                            continue;
                        }
                        let wait_dl = dl.min(Instant::now() + Duration::from_secs(3));
                        match scope::kill_grade_c_leaf_with_mode(
                            common,
                            rid,
                            &receipt,
                            wait_dl,
                            grade_c_mode,
                        ) {
                            Ok(true) => {
                                push_done_once(done_out, format!("leaf:{lname}"));
                                if let Err(e) = scope::remove_receipt_in_run_dir(
                                    dir.directory_fd(),
                                    common,
                                    rid,
                                    &lname,
                                    Some(dl),
                                ) {
                                    push_pending_item(pending_out, "receipt", format!("{e}"));
                                }
                            }
                            Ok(false) => {
                                if is_aux {
                                    any_live_aux = true;
                                }
                                active_leaf_names.push(lname.clone());
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    "wait_empty_timeout",
                                );
                            }
                            Err(e) => {
                                if is_aux {
                                    any_live_aux = true;
                                }
                                active_leaf_names.push(lname.clone());
                                push_pending_item(
                                    pending_out,
                                    format!("leaf:{lname}"),
                                    format!("{e}"),
                                );
                            }
                        }
                    }
                }
                Err(e) => {
                    any_live_aux = true;
                    push_pending_item(pending_out, "rmdir", format!("leaves_read:{e}"));
                }
            }
            Some(!any_live_aux)
        }
        RunScopeLookup::Error(why) => {
            push_pending_item(pending_out, "rmdir", format!("scope_error:{why}"));
            None
        }
        RunScopeLookup::NoActiveScope { .. } => Some(true),
        RunScopeLookup::Unscoped => None,
    };

    if can_clean_verify.is_some() {
        cleanup_orphaned_dead_receipts_locked(
            &dir,
            rid,
            &records,
            &active_leaf_names,
            Some((&dir, &lock)),
            dl,
            (done_out, pending_out),
        );
    } else if let Err(e) = scope::retry_receipt_sync(dir.directory_fd(), dl) {
        push_pending_item(pending_out, "receipt", e.to_string());
    }

    match dir.has_checked("verify.cleanup.pending") {
        Ok(marker)
            if (marker || scope_lookup.has_no_active_scope())
                && can_clean_verify == Some(true)
                && Instant::now() < dl =>
        {
            let had_verify =
                scope::has_residual_verify_or_cache(common, rid, pinned_sr.as_deref(), &records);
            let result = if marker || had_verify {
                scope::remove_run_verify_and_caches(
                    common,
                    rid,
                    pinned_sr.as_deref(),
                    &records,
                    Some(dl),
                )
                .and_then(|()| {
                    if marker {
                        dir.clear_verify_cleanup(&lock, dl)
                    } else {
                        Ok(())
                    }
                })
            } else {
                Ok(())
            };
            if let Err(e) = result {
                if scope_lookup.has_no_active_scope()
                    && !marker
                    && let Err(me) = dir.mark_verify_cleanup(&lock, dl)
                {
                    push_pending_item(pending_out, "verify_dir", format!("cleanup_marker:{me}"));
                }
                push_pending_item(pending_out, "verify_dir", e.to_string());
            } else if had_verify {
                push_done_once(done_out, "verify_dir");
            }
        }
        Ok(true) => {
            let why = if Instant::now() >= dl {
                "budget_expired"
            } else {
                "aux_scope_not_empty_or_unverified"
            };
            push_pending_item(pending_out, "verify_dir", why);
        }
        Err(e) => push_pending_item(pending_out, "verify_dir", e.to_string()),
        Ok(false) => {}
    }

    reconcile_stale_pause_request(common, rid, dl, done_out, pending_out);

    drop(lock);
    "live"
}

#[cfg(feature = "test-seams")]
fn reconcile_reboot_scope(
    lookup: &RunScopeLookup,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> bool {
    if !seams::reboot_scope_enabled() {
        return false;
    }
    let RunScopeLookup::Active { scope, .. } = lookup else {
        return false;
    };
    match scope.remove() {
        Ok(true) => push_done_once(done_out, "rmdir"),
        Ok(false) => push_pending_item(pending_out, "rmdir", "scope_not_empty"),
        Err(e) => push_pending_item(pending_out, "rmdir", format!("{e}")),
    }
    true
}

// ---------------------------------------------------------------------------
// Public CLI entrypoint: `af reconcile` (CONTRACTS.md §3.6, §6.3, §12)
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct ReconcileArgs {
    run: Option<String>,
    all: bool,
    end_workers: bool,
    timeout_secs: Option<u64>,
    rearm: bool,
    internal_run_guard: bool,
    internal_rearm_timer: bool,
    internal_hold_guard: bool,
    already_detached: bool,
    internal_guard_spawner: Option<(u32, u64)>,
}

fn parse_args(args: &[String]) -> Result<ReconcileArgs, (String, u8)> {
    let mut out = ReconcileArgs {
        run: None,
        all: false,
        end_workers: false,
        timeout_secs: None,
        rearm: false,
        internal_run_guard: false,
        internal_rearm_timer: false,
        internal_hold_guard: false,
        already_detached: false,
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
                out.timeout_secs = Some(secs);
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
            "--internal-rearm-timer" => {
                out.internal_rearm_timer = true;
                i += 1;
            }
            "--internal-hold-guard" => {
                out.internal_hold_guard = true;
                i += 1;
            }
            "--already-detached" => {
                out.already_detached = true;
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

    if out.internal_run_guard && out.internal_rearm_timer {
        return Err((
            "reconcile: cannot combine --internal-run-guard and --internal-rearm-timer".to_owned(),
            2,
        ));
    }
    if out.internal_run_guard || out.internal_rearm_timer {
        if out.all
            || out.end_workers
            || out.rearm
            || out.timeout_secs.is_some()
            || out.run.is_none()
            || (out.already_detached && !out.internal_rearm_timer)
        {
            return Err((
                "reconcile: internal mode requires only --run <uuidv7> [--internal-guard-spawner]"
                    .to_owned(),
                2,
            ));
        }
    } else {
        if out.internal_guard_spawner.is_some() || out.already_detached {
            return Err((
                "reconcile: internal flags require --internal-run-guard or --internal-rearm-timer"
                    .to_owned(),
                2,
            ));
        }
        if out.run.is_some() && out.all {
            return Err((
                "reconcile: cannot combine --run <uuidv7> and --all".to_owned(),
                2,
            ));
        }
        if out.run.is_none() {
            out.all = true;
        }
    }
    Ok(out)
}

fn reconcile_all_in_state_root(
    sr: &Path,
    current: Option<(&Path, &Path)>,
    opts: &ReconcileArgs,
    dl: Instant,
) -> Outcome {
    let mut all_done: Vec<String> = Vec::new();
    let mut all_pending: Vec<Value> = Vec::new();
    let mut unconverged_runs: Vec<String> = Vec::new();

    if let Ok(projects) = crate::registry::active_projects(sr) {
        for project in projects.values() {
            if let Ok(common) = af_git::common_dir(&project.path) {
                caller_is_in_scope_fail_closed(&common, None)?;
            }
        }
    }

    let mut global_ledger_ok = true;
    let registrations = match crate::registry::resolve_registrations_for_reconcile(sr) {
        Ok(registrations) => registrations,
        Err((error, _)) => {
            global_ledger_ok = false;
            push_pending_item(
                &mut all_pending,
                "ledger_unreadable",
                format!("global_control_ledger:{error}"),
            );
            Default::default()
        }
    };
    let mut seen = BTreeSet::new();
    let mut targets: Vec<(PathBuf, PathBuf)> = Vec::new();

    for (project_id, registration) in registrations {
        match registration {
            Ok(Some(common)) => {
                let Some(leader) = af_install::target::leader_of(&common) else {
                    all_pending.push(json!({
                        "project": project_id,
                        "what": "ledger_unreadable",
                        "why": "unsupported_repository_layout",
                    }));
                    continue;
                };
                if !seen.insert(common.clone()) {
                    continue;
                }
                targets.push((leader, common));
            }
            Ok(None) => {}
            Err((error, _)) => {
                all_pending.push(json!({
                    "project": project_id,
                    "what": "ledger_unreadable",
                    "why": crate::registry::public_diagnostic(&format!("project:{error}")),
                }));
            }
        }
    }
    for (_, common) in &targets {
        caller_is_in_scope_fail_closed(common, None)?;
    }
    for (leader, common) in targets {
        reconcile_repo_internal(
            &leader,
            &common,
            opts,
            dl,
            &mut all_done,
            &mut all_pending,
            &mut unconverged_runs,
        );
    }
    if let Some((leader, common)) = current
        && seen.insert(common.to_path_buf())
    {
        match crate::registry::check_state_root_pin(common, "reconcile", &[]) {
            Ok(pinned) => {
                if let Some(pinned) = pinned {
                    af_install::state_root::pin_process_state_root(pinned);
                }
                reconcile_repo_internal(
                    leader,
                    common,
                    opts,
                    dl,
                    &mut all_done,
                    &mut all_pending,
                    &mut unconverged_runs,
                );
            }
            Err((error, _)) => push_pending_item(
                &mut all_pending,
                "ledger_unreadable",
                format!("state_root_pin:{error}"),
            ),
        }
    }

    crate::roles::reconcile_all_role_scopes_in_state_root(sr, dl, &mut all_done, &mut all_pending);
    if global_ledger_ok {
        crate::global_hold::reconcile_global_hold_in_state_root(
            sr,
            dl,
            &mut all_done,
            &mut all_pending,
        );
    }
    if opts.rearm && !all_pending.is_empty() {
        let _ = crate::global_hold::arm_global_timer(sr, dl);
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

fn register_rearm(
    runs: &[String],
    deadline: Instant,
    mut guard: impl FnMut(&str, Instant),
    mut timer: impl FnMut(&str, Instant),
) {
    let count = runs.len();
    for (idx, run) in runs.iter().enumerate() {
        let now = Instant::now();
        let budget = deadline.saturating_duration_since(now) / (count - idx) as u32;
        if budget.is_zero() {
            break;
        }
        guard(run, now + budget / 2);
        if Instant::now() < now + budget {
            timer(run, now + budget);
        }
    }
}

fn rearm_pending_runs(
    leader: &Path,
    common: &Path,
    runs: &[String],
    request_guard: bool,
    deadline: Instant,
) {
    if request_guard {
        let _ = control::ensure_request_guard(
            leader,
            common,
            deadline.min(Instant::now() + REARM_REQUEST_BUDGET),
        );
    }
    register_rearm(
        runs,
        deadline.min(Instant::now() + REARM_RUN_BUDGET),
        |run, dl| {
            let _ = ensure_run_guard(leader, common, run, dl, false);
        },
        |run, dl| {
            let _ = arm_os_timer_with_deadline(leader, common, run, dl, true);
        },
    );
}

fn spawn_recovery_handoff<'a>(leader: &Path, args: impl IntoIterator<Item = &'a str>) {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let mut cmd = Command::new(exe);
    cmd.args(["reconcile", "--internal-recovery-handoff"])
        .args(args)
        .current_dir(leader);
    let _ = af_sandbox::spawn_detached(&mut cmd);
}

fn spawn_rearm_handoff(leader: &Path, opts: &ReconcileArgs, request_guard: bool) {
    let mode = if request_guard {
        "rearm-with-requests"
    } else {
        "rearm"
    };
    let end_workers = opts.end_workers.then_some("--end-workers");
    let target = opts
        .run
        .as_deref()
        .into_iter()
        .flat_map(|run| ["--run", run]);
    spawn_recovery_handoff(leader, [mode].into_iter().chain(end_workers).chain(target));
}

fn recovery_run_ids(common: &Path) -> impl Iterator<Item = String> + use<> {
    fs::read_dir(common.join("agent-flow/runs"))
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|run| runsel::is_uuidv7(run))
}

fn sweep_handover_runs(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    pending_ids: &BTreeSet<&str>,
    mut ensure_guard: impl FnMut(&str),
) {
    for &run in pending_ids {
        if Some(run) != exclude_run && run_dir_is_real_dir(common, run) {
            ensure_guard(run);
        }
    }
    for run in recovery_run_ids(common) {
        if Some(run.as_str()) == exclude_run
            || pending_ids.contains(run.as_str())
            || !run_dir_is_real_dir(common, &run)
        {
            continue;
        }
        let dl = Instant::now() + GUARD_PASS_CAP;
        let (rows, complete) = pending_run_cleanups_ro_until(leader, common, dl, Some(&run));
        if !complete
            || rows
                .iter()
                .any(|row| !board_row_is_unactionable_unreadable(common, row))
        {
            ensure_guard(&run);
        }
    }
}

fn run_internal_recovery_handoff(args: &[String]) -> Outcome {
    let Some((mode, args)) = args.split_first() else {
        return Err(("reconcile: missing recovery handoff mode".to_owned(), 2));
    };
    let mode = mode.as_str();
    if !matches!(mode, "sweep" | "rearm" | "rearm-with-requests") {
        return Err(("reconcile: invalid recovery handoff mode".to_owned(), 2));
    }
    let w = lifecycle::here()?;
    if mode == "sweep" {
        let Some((exclude, pending_ids)) = args.split_first() else {
            return Err(("reconcile: missing sweep handoff target".to_owned(), 2));
        };
        let exclude_run = (exclude != "-").then_some(exclude.as_str());
        if exclude_run.is_some_and(|run| !runsel::is_uuidv7(run))
            || pending_ids.iter().any(|run| !runsel::is_uuidv7(run))
        {
            return Err(("reconcile: invalid sweep handoff target".to_owned(), 2));
        }
        if !seams::disabled("sweep")
            && !seams::disabled("sweep_handover")
            && (seams::disabled("inleaf_no_sweep")
                || caller_is_in_scope_fail_closed(&w.common, None).is_ok())
        {
            let pending_ids = pending_ids.iter().map(String::as_str).collect();
            sweep_handover_runs(&w.leader, &w.common, exclude_run, &pending_ids, |rid| {
                let dl = Instant::now() + REARM_RUN_BUDGET;
                let _ = ensure_run_guard(&w.leader, &w.common, rid, dl, false);
            });
        }
        return Ok((String::new(), 0));
    }

    let opts = parse_args(args)?;
    caller_is_in_scope_fail_closed(&w.common, opts.run.as_deref())?;
    let request_guard = mode == "rearm-with-requests";
    if let Some(run) = opts.run {
        if opts.end_workers {
            reconcile_for_rearm(&w.leader, &w.common, &run, true);
        }
        rearm_pending_runs(
            &w.leader,
            &w.common,
            &[run],
            request_guard,
            Instant::now() + REARM_REQUEST_BUDGET + REARM_RUN_BUDGET,
        );
    } else {
        if request_guard {
            let dl = Instant::now() + REARM_REQUEST_BUDGET;
            let _ = control::ensure_request_guard(&w.leader, &w.common, dl);
        }
        for rid in recovery_run_ids(&w.common) {
            if run_dir_is_real_dir(&w.common, &rid)
                && reconcile_for_rearm(&w.leader, &w.common, &rid, opts.end_workers)
            {
                rearm_pending_runs(
                    &w.leader,
                    &w.common,
                    &[rid],
                    false,
                    Instant::now() + REARM_RUN_BUDGET,
                );
            }
        }
    }
    Ok((String::new(), 0))
}

fn reconcile_for_rearm(leader: &Path, common: &Path, run: &str, end_workers: bool) -> bool {
    let mut done = Vec::new();
    let mut pending = Vec::new();
    reconcile_one_run(
        leader,
        common,
        run,
        end_workers,
        Instant::now() + GUARD_PASS_CAP,
        false,
        &mut done,
        &mut pending,
    );
    !pending.is_empty()
}

/// Public CLI handler for `af reconcile (--run <id> | --all) [--end-workers] [--timeout <s=30>] [--rearm]`.
pub fn run_cmd(args: &[String], global_all: bool) -> Outcome {
    if let [arg, exclude_run, exclude_request, handoff] = args
        && arg == "--internal-guard-handoff"
        && matches!(handoff.as_str(), "" | "hold")
    {
        return run_internal_guard_handoff(exclude_run, exclude_request, handoff == "hold");
    }
    if let Some((flag, handoff_args)) = args.split_first()
        && flag == "--internal-recovery-handoff"
    {
        return run_internal_recovery_handoff(handoff_args);
    }
    let opts = parse_args(args)?;
    let dl = saturating_deadline_secs(opts.timeout_secs.unwrap_or(DEFAULT_RECONCILE_TIMEOUT_SECS));

    if opts.internal_run_guard {
        let rid = opts.run.as_deref().expect("validated");
        return run_internal_guard(rid, opts.internal_guard_spawner);
    }
    if opts.internal_rearm_timer {
        let rid = opts.run.as_deref().expect("validated");
        return run_internal_rearm_timer(rid, opts.internal_guard_spawner, opts.already_detached);
    }
    if opts.internal_hold_guard {
        let env = af_install::state_root::Env::from_process();
        let sr = af_install::state_root::state_root(&env)
            .map_err(|e| (format!("state root: {e}"), 78))?;
        return crate::global_hold::run_internal_hold_guard(&sr);
    }

    if global_all && opts.all {
        let current = lifecycle::here().ok();
        if let Some(w) = &current {
            caller_is_in_scope_fail_closed(&w.common, None)?;
        } else {
            caller_is_in_scope_fail_closed_without_repo()?;
        }
        let env = af_install::state_root::Env::from_process();
        let sr = af_install::state_root::state_root(&env)
            .map_err(|e| (format!("state root: {e}"), 78))?;
        let current_paths = current
            .as_ref()
            .map(|w| (w.leader.as_path(), w.common.as_path()));
        return reconcile_all_in_state_root(&sr, current_paths, &opts, dl);
    }

    let work_dl = if opts.rearm {
        dl - Duration::from_millis(50)
    } else {
        dl
    };
    let w = lifecycle::here()?;
    if !caller_outside_scope_until(
        &w.common,
        opts.run.as_deref(),
        opts.rearm.then_some(work_dl),
    )? {
        spawn_rearm_handoff(&w.leader, &opts, true);
        let body = json!({
            "run": opts.run.as_deref().unwrap_or("all"),
            "desired": if opts.run.is_some() { "unknown" } else { "all" },
            "done": [],
            "pending": [{"what":"ledger_unreadable","why":"scope_check_timeout"}],
            "converged": false,
        });
        return Ok((line(&body), 4));
    }
    crate::global_hold::maybe_spawn_guard_for_repo(&w.common);
    reconcile_in_repo(
        &w.leader,
        &w.common,
        &opts,
        work_dl,
        |runs, request_guard, scan_complete| {
            if runs.is_empty() && !request_guard && scan_complete {
                return;
            }
            if scan_complete && can_register_rearm_inline(work_dl) {
                rearm_pending_runs(&w.leader, &w.common, runs, request_guard, work_dl);
            } else {
                spawn_rearm_handoff(&w.leader, &opts, request_guard);
            }
        },
    )
}

fn can_register_rearm_inline(deadline: Instant) -> bool {
    deadline.saturating_duration_since(Instant::now()) >= REARM_REQUEST_BUDGET + REARM_RUN_BUDGET
}

fn reconcile_in_repo(
    leader: &Path,
    common: &Path,
    opts: &ReconcileArgs,
    dl: Instant,
    mut rearm: impl FnMut(&[String], bool, bool),
) -> Outcome {
    let mut all_done: Vec<String> = Vec::new();
    let mut all_pending: Vec<Value> = Vec::new();
    let mut unconverged_runs: Vec<String> = Vec::new();

    if let Some(ref rid) = opts.run {
        if opts.rearm {
            let _ = evict_invalid_guard_if_present(common, rid, dl);
        }
        let desired = reconcile_one_run(
            leader,
            common,
            rid,
            opts.end_workers,
            dl,
            false,
            &mut all_done,
            &mut all_pending,
        );
        if all_pending.is_empty() {
            let _ = bump_rearm_counter_until(common, rid, true, dl);
        } else {
            unconverged_runs.push(rid.clone());
        }
        if opts.rearm && !unconverged_runs.is_empty() {
            // Ensure a valid guard is spawned too so invalid-guard eviction never strands recovery (#184 M16, #185 m6).
            let request_guard = !control::ledger_exists(common, rid)
                || all_pending.iter().any(|item| {
                    item["what"] == "start_journal"
                        || (item["what"] == "start_scope"
                            && item["why"]
                                .as_str()
                                .is_some_and(|why| why.starts_with("request:")))
                });
            rearm(&unconverged_runs, request_guard, true);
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

    // `--all`: reconcile tombstoned requests (continuing to independent runs even if control ledger is corrupt, #184 M13).
    let now = Instant::now();
    let start_dl = now + dl.saturating_duration_since(now) / 2;
    let snapshot = control::read_until(common, start_dl);
    let ctl = snapshot.as_ref().ok().and_then(Option::as_ref);
    let mut start_pending_by_run = BTreeMap::<String, Vec<Value>>::new();
    let mut start_cleanup = control::StartScopeCleanup::default();
    let mut request_guard = false;
    match &snapshot {
        Ok(Some(ctl)) => {
            let now = Instant::now();
            let tombstone_dl = now + start_dl.saturating_duration_since(now) / 2;
            let tombstones =
                control::cleanup_tombstoned_requests(leader, common, ctl, None, None, tombstone_dl);
            request_guard = !tombstones.pending.is_empty();
            if tombstones.removed {
                push_done_once(&mut all_done, "start_scope");
            }
            for (run, what, why) in tombstones.pending {
                if let Some(run) = run {
                    push_pending_item(start_pending_by_run.entry(run).or_default(), what, why);
                } else {
                    push_pending_for_run(&mut all_pending, None, what, why);
                }
            }
            start_cleanup =
                control::cleanup_committed_start_scopes(common, ctl, None, None, start_dl);
        }
        Ok(None) => {}
        Err(e) if Instant::now() < start_dl => {
            push_pending_for_run(
                &mut all_pending,
                None,
                "ledger_unreadable",
                format!("control_ledger:{e}"),
            );
        }
        Err(_) => {
            start_cleanup.pending.push((None, "timeout".to_owned()));
        }
    }
    request_guard |= start_cleanup.pending.iter().any(|(run, _)| run.is_none());
    if request_guard && !opts.rearm {
        let guard_dl = dl.min(Instant::now() + Duration::from_millis(200));
        let _ = control::ensure_request_guard(leader, common, guard_dl);
    }
    if start_cleanup.removed {
        push_done_once(&mut all_done, "start_scope");
    }
    let mut global_start_pending = Vec::new();
    for (run, why) in start_cleanup.pending {
        if let Some(run) = run {
            push_pending_item(
                start_pending_by_run.entry(run).or_default(),
                "start_scope",
                why,
            );
        } else {
            push_pending_item(&mut global_start_pending, "start_scope", why);
        }
    }

    let mut run_ids: Vec<String> = Vec::new();
    let mut scan_complete = match runsel::visit_directory_ids(common, Some(dl), |id| {
        run_ids.push(id.to_owned());
    }) {
        Ok(complete) => complete,
        Err(e) => {
            push_pending_for_run(
                &mut all_pending,
                None,
                "ledger_unreadable",
                format!("runs_dir:{e}"),
            );
            true
        }
    };
    if scan_complete {
        af_core::sort::ord(&mut run_ids);
    }

    let run_count = run_ids.len();
    for (idx, rid) in run_ids.iter().enumerate() {
        let now = Instant::now();
        let run_dl = now + dl.saturating_duration_since(now) / (run_count - idx) as u32;
        if now >= run_dl {
            scan_complete = false;
            break;
        }
        if opts.rearm {
            let _ = evict_invalid_guard_if_present(common, rid, run_dl);
        }
        let mut r_done = Vec::new();
        let mut r_pending = global_start_pending.clone();
        r_pending.extend(start_pending_by_run.remove(rid).unwrap_or_default());
        reconcile_one_run_with_actor_cleanup(
            leader,
            common,
            rid,
            opts.end_workers,
            run_dl,
            GradeCKillMode::Graceful,
            false,
            true,
            Some(ctl),
            &mut r_done,
            &mut r_pending,
        );
        for d in r_done {
            push_done_once(&mut all_done, d);
        }
        if r_pending.is_empty() {
            let _ = bump_rearm_counter_until(common, rid, true, run_dl);
        } else {
            unconverged_runs.push(rid.clone());
            for p in r_pending.into_iter().skip(global_start_pending.len()) {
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
    if !scan_complete {
        push_pending_for_run(&mut all_pending, None, "lock_holder", "timeout");
    }
    all_pending.extend(global_start_pending);
    for (rid, items) in start_pending_by_run {
        for mut item in items {
            item["run"] = json!(rid);
            all_pending.push(item);
        }
    }
    crate::roles::reconcile_all_role_scopes(dl, &mut all_done, &mut all_pending);

    if opts.rearm {
        rearm(&unconverged_runs, request_guard, scan_complete);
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

fn reconcile_repo_internal(
    leader: &Path,
    common: &Path,
    opts: &ReconcileArgs,
    dl: Instant,
    all_done: &mut Vec<String>,
    all_pending: &mut Vec<Value>,
    unconverged_runs: &mut Vec<String>,
) {
    match reconcile_request_cleanups(common, dl) {
        Ok(initial_reqs) if !initial_reqs.is_empty() => {
            sweep_tombstoned_requests_until(leader, common, dl, None);
            let committed = control::cleanup_empty_committed_start_scopes(common, None, dl);
            if committed.removed {
                push_done_once(all_done, "start_scope");
            }
            match reconcile_request_cleanups(common, dl) {
                Ok(remaining_reqs) if remaining_reqs.is_empty() => {
                    push_done_once(all_done, "start_scope");
                }
                Ok(remaining_reqs) => {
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
                                    all_pending,
                                    run_opt,
                                    what,
                                    format!("request:{req_id}"),
                                );
                            }
                        } else {
                            push_pending_for_run(
                                all_pending,
                                run_opt,
                                "start_scope",
                                format!("request:{req_id}"),
                            );
                        }
                    }
                }
                Err(e) => {
                    push_pending_for_run(
                        all_pending,
                        None,
                        "ledger_unreadable",
                        format!("control_ledger:{e}"),
                    );
                }
            }
        }
        Ok(_) => {}
        Err(e) => {
            push_pending_for_run(
                all_pending,
                None,
                "ledger_unreadable",
                format!("control_ledger:{e}"),
            );
        }
    }

    let mut run_ids = match runsel::directory_ids(common) {
        Ok(ids) => ids,
        Err(e) => {
            push_pending_for_run(
                all_pending,
                None,
                "ledger_unreadable",
                format!("runs_dir:{e}"),
            );
            Vec::new()
        }
    };
    let mut repo_unconverged_runs: Vec<String> = Vec::new();
    af_core::sort::ord(&mut run_ids);

    for rid in &run_ids {
        if Instant::now() >= dl {
            push_pending_for_run(all_pending, Some(rid), "lock_holder", "timeout");
            unconverged_runs.push(rid.clone());
            repo_unconverged_runs.push(rid.clone());
            continue;
        }
        if opts.rearm {
            evict_invalid_guard_if_present(common, rid, dl);
        }
        let mut r_done = Vec::new();
        let mut r_pending = Vec::new();
        reconcile_one_run(
            leader,
            common,
            rid,
            opts.end_workers,
            dl,
            false,
            &mut r_done,
            &mut r_pending,
        );
        for d in r_done {
            push_done_once(all_done, d);
        }
        if r_pending.is_empty() {
            if let Err(e) = bump_rearm_counter_until(common, rid, true, dl) {
                push_pending_for_run(
                    all_pending,
                    Some(rid),
                    "ledger_unreadable",
                    format!("bump_rearm:{e}"),
                );
                unconverged_runs.push(rid.clone());
                repo_unconverged_runs.push(rid.clone());
            }
        } else {
            unconverged_runs.push(rid.clone());
            repo_unconverged_runs.push(rid.clone());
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
                push_pending_for_run(all_pending, Some(rid), what, why);
            }
        }
    }

    if opts.rearm && !repo_unconverged_runs.is_empty() {
        for rid in &repo_unconverged_runs {
            if Instant::now() >= dl {
                break;
            }
            ensure_run_guard(leader, common, rid, dl, false);
            if Instant::now() < dl {
                arm_os_timer_with_deadline(leader, common, rid, dl, true);
            }
        }
    }
}

#[cfg(test)]
mod k5_reconcile_unit_tests {
    use super::*;
    use crate::control::bump_rearm_counter;

    #[test]
    fn managed_task_admission_receipts_drive_live_reconciliation() {
        use std::io::Write;
        use std::process::Stdio;

        let common = std::env::temp_dir().join(crate::start::nonce().unwrap());
        let run = "0192f3a4-5b6c-7001-8000-000000000042";
        let run_dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        let leaf = "task-live-1";
        let read = || {
            scope::read_receipt_checked(&common, run, leaf)
                .unwrap()
                .unwrap()
        };
        let owner_alive =
            |name: &str| leaf_owner_alive(&common, run, name, || panic!("{name}")).unwrap();
        let leaf_dir = |name: &str| run_dir.join("leaves").join(name);
        let reap = |name: &str| fs::remove_dir(leaf_dir(name)).map_err(|err| err.to_string());
        fs::create_dir_all(leaf_dir(leaf)).unwrap();
        let preparing = scope::LeafReceipt::prepare_task(&common, run, leaf, "live", 1).unwrap();
        assert_eq!(read(), preparing);
        assert_eq!(preparing.state, "preparing");
        assert_eq!(preparing.supervisor.pid, std::process::id());
        assert_eq!(
            Some(preparing.supervisor.start_time),
            af_sandbox::supervise::start_time_of(preparing.supervisor.pid)
        );
        assert_eq!(
            reconcile_live_leaf(owner_alive(leaf), true, || reap(leaf)),
            LiveLeafAction::Keep
        );

        let mut child = Command::new("/bin/sh")
            .args([
                "-c",
                r#"read -r approval && [ "$approval" = admit ] && exec /bin/cat "$1""#,
                "task-worker",
            ])
            .arg(run_dir.join("scope").join(format!("{leaf}.json")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let child_stamp = scope::ProcessStamp {
            pid: child.id(),
            start_time: af_sandbox::supervise::start_time_of(child.id()).unwrap(),
        };
        assert_eq!(read(), preparing);
        let admitted = preparing
            .admit_task_then(&common, child_stamp, "/bin/cat", Ok)
            .unwrap();
        assert_eq!(admitted.child, Some(child_stamp));
        assert_eq!(
            reconcile_live_leaf(owner_alive(leaf), false, || reap(leaf)),
            LiveLeafAction::Keep
        );
        child.stdin.take().unwrap().write_all(b"admit\n").unwrap();
        let outcome = child.wait_with_output().unwrap();
        assert!(outcome.status.success());
        assert_eq!(
            serde_json::from_slice::<scope::LeafReceipt>(&outcome.stdout).unwrap(),
            admitted
        );
        assert_eq!(read(), admitted);
        assert_eq!(admitted.state, "admitted");
        assert_eq!(admitted.supervisor, preparing.supervisor);

        let dead_leaf = "task-dead-1";
        let mut dead =
            scope::LeafReceipt::prepare_task(&common, run, dead_leaf, "dead", 1).unwrap();
        dead.supervisor = admitted.child.unwrap();
        scope::write_receipt(&common, run, &dead).unwrap();
        for orphan in [dead_leaf, "task-receiptless-1"] {
            fs::create_dir(leaf_dir(orphan)).unwrap();
            assert_eq!(
                reconcile_live_leaf(owner_alive(orphan), true, || reap(orphan)),
                LiveLeafAction::Reaped(Ok(()))
            );
            assert!(!leaf_dir(orphan).exists());
        }
        assert!(leaf_dir(leaf).is_dir());
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn expired_receipt_verify_and_cache_cleanup_preserves_retry_inputs() {
        let common =
            std::env::temp_dir().join(format!("af-live-cleanup-deadline-{}", std::process::id()));
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7001-8000-000000000097";
        let dir = RunDir::create(&common, run).unwrap();
        let lock = dir.lock().unwrap();
        let state = common.join("state");
        let receipt = common
            .join("agent-flow/runs")
            .join(run)
            .join("scope/worker-1.json");
        let verify = state.join("verify/example").join(run);
        let cache = state.join("cache").join(run);
        fs::create_dir_all(receipt.parent().unwrap()).unwrap();
        fs::write(&receipt, b"{}").unwrap();
        fs::create_dir_all(&verify).unwrap();
        fs::create_dir_all(&cache).unwrap();

        let expired = Instant::now();
        let err = scope::remove_receipt_checked_until(&common, run, "worker-1", Some(expired))
            .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        let err =
            scope::remove_run_verify_and_caches(&common, run, Some(&state), &[], Some(expired))
                .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::TimedOut);
        assert!(receipt.is_file() && verify.is_dir() && cache.is_dir());

        let retry = Instant::now() + Duration::from_secs(5);
        dir.mark_verify_cleanup(&lock, retry).unwrap();
        scope::remove_receipt_checked_until(&common, run, "worker-1", Some(retry)).unwrap();
        scope::remove_run_verify_and_caches(&common, run, Some(&state), &[], Some(retry)).unwrap();
        dir.clear_verify_cleanup(&lock, retry).unwrap();
        assert!(!receipt.exists() && !verify.exists() && !cache.exists());
        assert!(!dir.has("verify.cleanup.pending"));
        drop(lock);
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn staging_wait_leaves_no_fresh_timer_budget() {
        let common =
            std::env::temp_dir().join(format!("af-reconcile-deadline-{}", std::process::id()));
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7001-8000-000000000098";
        let dir = RunDir::create(&common, run).unwrap();
        let lock = dir.lock().unwrap();
        let run_dir = common.join("agent-flow/runs").join(run);
        let prepared = run_dir.join(format!(".ledger.jsonl.tmp-{}-0", std::process::id()));
        let timer = run_dir.join("timer.unit");
        let stale_intent = run_dir.join("abort.intent.0.0.tmp");
        let stale_guard = run_dir.join("guard.pid");
        open(
            &prepared,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .unwrap();
        fs::write(&timer, format!("afdesk-reconcile-{run}\n")).unwrap();
        fs::write(&stale_intent, b"stale\n").unwrap();
        fs::write(&stale_guard, b"stale\n").unwrap();

        let mut done = Vec::new();
        let mut pending = Vec::new();
        run_step8_stale_with_guard(
            &common,
            run,
            Instant::now() + Duration::from_millis(200),
            true,
            false,
            &mut done,
            &mut pending,
        );
        let [item] = pending.as_slice() else {
            panic!("expected one pending cleanup, got {pending:?}");
        };
        assert_eq!(item["what"], "stale_files");
        assert!(
            item["why"]
                .as_str()
                .unwrap()
                .contains("prepared ledger cleanup")
        );
        assert!(done.is_empty());
        assert!(prepared.is_file());
        assert!(timer.is_file());
        assert!(stale_intent.is_file());
        assert!(stale_guard.is_file());
        assert!(!run_dir.join("guard.lock").exists());
        assert!(!run_dir.join("reconcile.rearm.lock").exists());

        drop(lock);
        fs::remove_file(timer).unwrap();
        cleanup_stale_files_in_run_dir_inner(
            &common,
            run,
            Instant::now() + Duration::from_secs(1),
            false,
            false,
            &mut done,
        )
        .unwrap();
        assert_eq!(done, ["stale_files"]);
        assert!(!prepared.exists());
        assert!(!stale_intent.exists());
        assert!(!stale_guard.exists());
        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn stale_cleanup_waits_for_the_prepare_lock_and_keeps_other_entries() {
        let common =
            std::env::temp_dir().join(format!("af-reconcile-prepare-{}", std::process::id()));
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let run = "0192f3a4-5b6c-7001-8000-000000000099";
        let dir = RunDir::create(&common, run).unwrap();
        let lock = dir.lock().unwrap();
        let run_dir = common.join("agent-flow").join("runs").join(run);
        let prepared = run_dir.join(format!(".ledger.jsonl.tmp-{}-0", std::process::id()));
        let other = run_dir.join(".ledger.jsonl.tmp-not-staging");
        let alias = run_dir.join(".ledger.jsonl.tmp-1-0");
        open(
            &prepared,
            OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::CLOEXEC,
            Mode::from_raw_mode(0o600),
        )
        .unwrap();
        fs::write(&other, b"keep").unwrap();
        std::os::unix::fs::symlink(&other, &alias).unwrap();

        let mut done = Vec::new();
        let busy = cleanup_stale_files_in_run_dir_inner(
            &common,
            run,
            Instant::now() + Duration::from_millis(200),
            false,
            false,
            &mut done,
        );
        assert!(busy.unwrap_err().contains("prepared ledger cleanup"));
        assert!(prepared.is_file());
        drop(lock);

        cleanup_stale_files_in_run_dir_inner(
            &common,
            run,
            Instant::now() + Duration::from_secs(1),
            false,
            false,
            &mut done,
        )
        .unwrap();
        assert_eq!(done, ["stale_files"]);
        assert!(!prepared.exists());
        assert_eq!(fs::read(&other).unwrap(), b"keep");
        assert!(fs::symlink_metadata(&alias).unwrap().is_symlink());
        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn unscoped_index_lock_age_includes_fractional_seconds() {
        let modified_secs = 100;
        let modified_nanos = 900_000_000;
        for (now_ms, old_enough) in [
            (130_001, false),
            (130_800, false),
            (130_900, true),
            (131_000, true),
        ] {
            assert_eq!(
                index_lock_old_enough(
                    Duration::from_millis(now_ms),
                    modified_secs,
                    modified_nanos,
                    30
                ),
                old_enough,
                "{now_ms}"
            );
        }
    }

    #[test]
    fn expired_start_scope_work_hands_off_guard_and_timer_registration() {
        let common = std::env::temp_dir().join(format!("af-rearm-expired-{}", std::process::id()));
        let rid = "0192f3a4-5b6c-7001-8000-000000000097";
        let run_dir = common.join("agent-flow/runs").join(rid);
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), b"{}\n").unwrap();
        for (mode, expected_request_guard) in [(vec!["--run", rid], false), (vec!["--all"], true)] {
            let args: Vec<String> = mode
                .into_iter()
                .chain(["--rearm"])
                .map(str::to_owned)
                .collect();
            let opts = parse_args(&args).unwrap();
            let work_deadline = Instant::now();
            let mut handed_off = false;
            let (output, rc) = reconcile_in_repo(
                &common,
                &common,
                &opts,
                work_deadline,
                |runs, request_guard, scan_complete| {
                    assert_eq!(request_guard, expected_request_guard);
                    assert_eq!(scan_complete, opts.run.is_some());
                    assert_eq!(runs.first().map(String::as_str), opts.run.as_deref());
                    assert!(!can_register_rearm_inline(work_deadline));
                    handed_off = true;
                },
            )
            .unwrap();
            assert_eq!(rc, 4, "{output}");
            let body: Value = serde_json::from_str(&output).unwrap();
            assert_eq!(body["converged"], false);
            assert!(
                body["pending"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|item| { item["what"] == "start_scope" && item["why"] == "timeout" }),
                "{output}"
            );
            assert!(handed_off);
        }
        register_rearm(
            &[rid.to_owned()],
            Instant::now(),
            |_, _| panic!("guard registration exceeded the deadline"),
            |_, _| panic!("timer registration exceeded the deadline"),
        );
        fs::remove_dir_all(common).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn sweep_removes_paused_run_index_lock_when_it_is_the_only_pending_item() {
        use crate::start::{controller_actor, record};

        let base = std::env::temp_dir().join(format!("af-paused-index-{}", std::process::id()));
        let leader = base.join("repo");
        let common = leader.join(".git");
        let ws = base.join("integration");
        let gitdir = common.join("worktrees/integration");
        let rid = "0192f3a4-5b6c-7001-8000-000000000096";
        let run_dir = common.join("agent-flow/runs").join(rid);
        fs::create_dir_all(&run_dir).unwrap();
        fs::create_dir_all(&gitdir).unwrap();
        fs::create_dir_all(&ws).unwrap();
        fs::write(ws.join(".git"), format!("gitdir: {}\n", gitdir.display())).unwrap();
        fs::write(gitdir.join("gitdir"), format!("{}/.git\n", ws.display())).unwrap();

        let unsealed = |kind, payload| {
            let mut entry = record(kind, payload, controller_actor(), None, None);
            entry.insert("run".into(), json!(rid));
            entry
        };
        let dir = RunDir::open(&common, rid).unwrap();
        let lock = dir.lock().unwrap();
        let genesis = af_core::ledger::seal_genesis(
            rid,
            unsealed(
                "run.created",
                json!({
                    "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                    "prompt_protocol_digest": "q", "providers": [],
                    "host_compat": {"host": "generic", "registered": false, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "controller_spawned_only"}
                }),
            ),
        )
        .unwrap();
        dir.write_genesis(&lock, &genesis, || Ok(())).unwrap();
        let tail = af_core::read(&genesis, rid);
        assert!(matches!(
            dir.append_locked(
                &lock,
                unsealed(
                    "ws.allocated",
                    json!({
                        "ws": "integration", "kind": "integration", "path": ws,
                        "branch": "refs/heads/integration", "base_oid": "a"
                    }),
                ),
                tail.ledger.tail_hash(),
            ),
            Ok(2)
        ));
        let read = af_core::read(&dir.read_ledger_quiet().unwrap(), rid);
        assert!(matches!(
            dir.append_locked(
                &lock,
                unsealed("run.paused", json!({"cause": "user"})),
                read.ledger.tail_hash(),
            ),
            Ok(3)
        ));
        drop(lock);

        let index_lock = gitdir.join("index.lock");
        fs::write(&index_lock, b"stale index").unwrap();
        let board = board::pending_run_cleanups_ro(&leader, &common);
        assert_eq!(board.len(), 1);
        assert_eq!(board[0]["run"], rid);
        assert_eq!(board::run_desired_ro(&common, rid), "paused");
        assert_eq!(board[0]["pending"], json!(["index_lock"]));

        sweep_repo_until(
            &leader,
            &common,
            None,
            Instant::now() + Duration::from_secs(2),
        );
        assert!(index_lock.exists());

        File::open(&index_lock)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        sweep_repo_until(
            &leader,
            &common,
            None,
            Instant::now() + Duration::from_secs(2),
        );
        assert!(!index_lock.exists());
        assert!(board::pending_run_cleanups_ro(&leader, &common).is_empty());
        assert_eq!(board::run_desired_ro(&common, rid), "paused");

        let earlier = "0192f3a4-5b6c-7001-8000-000000000095";
        let earlier_path = common.join("agent-flow/runs").join(earlier);
        fs::create_dir(&earlier_path).unwrap();
        let earlier_dir = RunDir::open(&common, earlier).unwrap();
        let earlier_lock = earlier_dir.lock().unwrap();
        let earlier_unsealed = |kind, payload| {
            let mut entry = record(kind, payload, controller_actor(), None, None);
            entry.insert("run".into(), json!(earlier));
            entry
        };
        let earlier_genesis = af_core::ledger::seal_genesis(
            earlier,
            earlier_unsealed(
                "run.created",
                json!({
                    "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                    "prompt_protocol_digest": "q", "providers": [],
                    "host_compat": {"host": "generic", "registered": false, "roles": []},
                    "enforcement": "none", "integration_base_oid": "a",
                    "cost": {"coverage": "controller_spawned_only"}
                }),
            ),
        )
        .unwrap();
        earlier_dir
            .write_genesis(&earlier_lock, &earlier_genesis, || Ok(()))
            .unwrap();
        drop(earlier_lock);
        fs::write(&index_lock, b"stale index").unwrap();
        File::open(&index_lock)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - Duration::from_secs(60))
            .unwrap();
        let (rows, complete) = board::pending_run_cleanups_ro_with_budget(
            &leader,
            &common,
            None,
            Some(Instant::now() + Duration::from_secs(2)),
            |idx, _| (idx == 0).then_some(Duration::ZERO),
        );
        assert!(rows.is_empty());
        assert!(!complete);
        let mut handed_off = Vec::new();
        sweep_handover_runs(&leader, &common, None, &BTreeSet::from([earlier]), |run| {
            handed_off.push(run.to_owned());
            if run == earlier {
                return;
            }
            assert_eq!(run, rid);
            let mut done = Vec::new();
            let mut pending = Vec::new();
            reconcile_one_run(
                &leader,
                &common,
                run,
                false,
                Instant::now() + GUARD_PASS_CAP,
                true,
                &mut done,
                &mut pending,
            );
            assert!(pending.is_empty(), "{pending:?}");
        });
        assert_eq!(handed_off, [earlier, rid]);
        assert!(!index_lock.exists());
        fs::remove_dir_all(base).unwrap();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn paused_scope_error_and_residual_receipts_remain_pending() {
        use crate::start::{controller_actor, record};

        let common = std::env::temp_dir().join(format!("af-paused-cleanup-{}", std::process::id()));
        let rid = "0192f3a4-5b6c-7001-8000-000000000095";
        let run_dir = common.join("agent-flow/runs").join(rid);
        let cache = common.join("agent-flow/cache").join(rid);
        let receipt = run_dir.join("scope/verify-1.json");
        fs::create_dir_all(&cache).unwrap();
        fs::create_dir_all(&receipt).unwrap();
        fs::write(run_dir.join("scope.json"), b"invalid scope").unwrap();
        let mut genesis = record(
            "run.created",
            json!({
                "kit_version": "v", "render_format": "r", "pricing_digest": "p",
                "prompt_protocol_digest": "q", "providers": [],
                "host_compat": {"host": "generic", "registered": false, "roles": []},
                "enforcement": "none", "integration_base_oid": "a",
                "cost": {"coverage": "controller_spawned_only"}
            }),
            controller_actor(),
            None,
            None,
        );
        genesis.insert("run".into(), json!(rid));
        let dir = RunDir::open(&common, rid).unwrap();
        let lock = dir.lock().unwrap();
        let genesis = af_core::ledger::seal_genesis(rid, genesis).unwrap();
        dir.write_genesis(&lock, &genesis, || Ok(())).unwrap();
        let tail = af_core::read(&genesis, rid);
        let mut paused = record(
            "run.paused",
            json!({"cause": "user"}),
            controller_actor(),
            None,
            None,
        );
        paused.insert("run".into(), json!(rid));
        assert!(matches!(
            dir.append_locked(&lock, paused, tail.ledger.tail_hash()),
            Ok(2)
        ));
        drop(lock);

        let reconcile = || {
            let mut pending = Vec::new();
            assert_eq!(
                reconcile_one_run(
                    &common,
                    &common,
                    rid,
                    false,
                    Instant::now() + Duration::from_secs(2),
                    false,
                    &mut Vec::new(),
                    &mut pending,
                ),
                "paused"
            );
            pending
        };
        let pending = reconcile();
        assert!(
            pending
                .iter()
                .any(|item| item["what"] == "scope_lookup" || item["what"] == "rmdir"),
            "{pending:?}"
        );
        assert!(cache.is_dir());
        fs::remove_file(run_dir.join("scope.json")).unwrap();
        let pending = reconcile();
        assert!(
            pending.iter().any(|item| item["what"] == "receipt"),
            "{pending:?}"
        );
        let board = board::pending_run_cleanups_ro(&common, &common);
        assert_eq!(board[0]["pending"], json!(["receipt"]));
        fs::remove_dir(&receipt).unwrap();
        fs::write(&receipt, b"residual receipt").unwrap();
        let pending = reconcile();
        assert!(pending.is_empty(), "{pending:?}");
        assert!(!receipt.exists());
        assert!(board::pending_run_cleanups_ro(&common, &common).is_empty());
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn cmdline_and_environ_match_git_dir_and_worktree() {
        let targets = vec![
            PathBuf::from("/tmp/repo/ws"),
            PathBuf::from("/tmp/repo/.git/worktrees/ws"),
        ];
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
        assert!(environ_bytes_reference_targets(
            b"FOO=bar\0GIT_DIR=/tmp/repo/.git/worktrees/ws\0",
            None,
            &targets,
        ));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn macos_git_args_scan_keeps_lock_when_live_process_cannot_be_inspected() {
        use af_sandbox::groups::ProcessArguments;

        let targets = [PathBuf::from("/tmp/repo/ws")];
        let outside = Some(Path::new("/tmp/other-repo"));
        assert_eq!(
            macos_git_args_reference_targets(None, outside, &targets, || false),
            Err("proc_git_args_env_unreadable")
        );
        assert_eq!(
            macos_git_args_reference_targets(None, outside, &targets, || true),
            Ok(false)
        );
        let args_and_env = |env: Vec<Vec<u8>>| {
            Some(ProcessArguments {
                argv: vec![b"git".to_vec()],
                env,
            })
        };
        assert_eq!(
            macos_git_args_reference_targets(args_and_env(vec![]), None, &targets, || false),
            Err("proc_git_cwd_unreadable")
        );
        assert_eq!(
            macos_git_args_reference_targets(args_and_env(vec![]), outside, &targets, || false),
            Ok(false)
        );
        assert_eq!(
            macos_git_args_reference_targets(
                args_and_env(vec![b"GIT_WORK_TREE=/tmp/repo/ws".to_vec()]),
                None,
                &targets,
                || false,
            ),
            Ok(true)
        );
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
        assert_eq!(valid_timer_unit_for_run("other-unit.service", uuid), None);
        assert_eq!(
            valid_timer_unit_for_run(
                "afdesk-reconcile-0192f3a4-5b6c-7001-8000-000000000042-r1",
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
        // Bare `af reconcile` defaults to `--all` (#189 #18).
        let bare = parse_args(&[]).unwrap();
        assert!(bare.all && bare.run.is_none());
        assert_eq!(
            parse_args(&[
                "--run".into(),
                "0192f3a4-5b6c-7001-8000-000000000042".into(),
                "--all".into()
            ])
            .unwrap_err()
            .1,
            2
        );
        assert_eq!(
            parse_args(&["--already-detached".into(), "--all".into()])
                .unwrap_err()
                .1,
            2
        );
        assert_eq!(
            parse_args(&[
                "--internal-run-guard".into(),
                "--run".into(),
                "0192f3a4-5b6c-7001-8000-000000000042".into(),
                "--already-detached".into()
            ])
            .unwrap_err()
            .1,
            2
        );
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
                "--internal-run-guard".into(),
                "--run".into(),
                "0192f3a4-5b6c-7001-8000-000000000042".into(),
                "--timeout".into(),
                "5".into(),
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
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&run_dir).unwrap();
        // Reset when absent must NOT create reconcile.rearm.lock (#185 m10).
        assert_eq!(bump_rearm_counter(&td, run, true).unwrap(), 0);
        assert!(!run_dir.join("reconcile.rearm.lock").exists());
        for expected in 1..=21u64 {
            assert_eq!(bump_rearm_counter(&td, run, false).unwrap(), expected);
        }
        assert_eq!(bump_rearm_counter(&td, run, true).unwrap(), 0);
        fs::write(run_dir.join("reconcile.rearm"), b"not-a-number\n").unwrap();
        assert!(bump_rearm_counter(&td, run, false).is_err());
        let _ = fs::remove_dir_all(&td);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn stale_owner_removed_only_when_flock_absent_and_kept_when_live() {
        let td = std::env::temp_dir().join(format!("af-k5-owner-test-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7001-8000-000000000088";
        let run_dir = td.join("agent-flow").join("runs").join(run);
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&run_dir).unwrap();
        let my_pid = std::process::id();
        let live_lock = File::create(run_dir.join("live.lock")).unwrap();
        live_lock.lock().unwrap();
        fs::write(
            run_dir.join("live.lock.owner"),
            format!("{{\"pid\":{my_pid},\"start_time\":1}}\n"),
        )
        .unwrap();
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

    #[cfg(target_os = "linux")]
    #[test]
    fn timer_unit_preserved_when_guard_lock_is_held() {
        let td =
            std::env::temp_dir().join(format!("af-k5-timer-guard-test-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7001-8000-000000000087";
        let run_dir = td.join("agent-flow").join("runs").join(run);
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&run_dir).unwrap();

        let guard_lock = File::create(run_dir.join("guard.lock")).unwrap();
        guard_lock.lock().unwrap();
        fs::write(
            run_dir.join("guard.pid"),
            format!("{{\"pid\":{},\"start_time\":1}}\n", std::process::id()),
        )
        .unwrap();
        fs::write(
            run_dir.join("timer.unit"),
            format!("afdesk-reconcile-{run}\n"),
        )
        .unwrap();

        // Non-guard cleanup while `guard.lock` is held MUST preserve `timer.unit` and `guard.pid`
        // AND report why (`guard_lock_held_timer_retained`) instead of falsely converging.
        let mut done = Vec::new();
        let err =
            cleanup_stale_files_in_run_dir(&td, run, Duration::from_millis(200), true, &mut done)
                .unwrap_err();
        assert_eq!(err, "guard_lock_held_timer_retained");
        assert!(
            run_dir.join("guard.pid").exists(),
            "held guard.pid must remain"
        );
        assert!(
            run_dir.join("timer.unit").exists(),
            "timer.unit must remain while guard.lock is held"
        );

        // Self-guard pass (`self_holds_guard_lock = true`) leaves own `guard.pid` and `timer.unit`
        // intact without reporting an error so `run_guard_main` can converge and stop the timer itself.
        let mut guard_done = Vec::new();
        cleanup_stale_files_in_run_dir_inner(
            &td,
            run,
            Instant::now() + Duration::from_millis(200),
            true,
            true,
            &mut guard_done,
        )
        .unwrap();
        assert!(run_dir.join("guard.pid").exists());
        assert!(run_dir.join("timer.unit").exists());

        // Starting-guard window: `guard.lock` held BEFORE `guard.pid` is written MUST STILL
        // preserve `timer.unit` and report `guard_lock_held_timer_retained`.
        fs::remove_file(run_dir.join("guard.pid")).unwrap();
        let mut early_done = Vec::new();
        let early_err = cleanup_stale_files_in_run_dir(
            &td,
            run,
            Duration::from_millis(200),
            true,
            &mut early_done,
        )
        .unwrap_err();
        assert_eq!(early_err, "guard_lock_held_timer_retained");
        assert!(
            run_dir.join("timer.unit").exists(),
            "timer.unit must remain when guard.lock is held before guard.pid exists"
        );
        fs::write(
            run_dir.join("guard.pid"),
            format!("{{\"pid\":{},\"start_time\":1}}\n", std::process::id()),
        )
        .unwrap();

        // Explicitly unlock before drop so a concurrent test thread mid-`fork()` before
        // `O_CLOEXEC` finishes `execve()` cannot keep the `flock` file description locked.
        guard_lock.unlock().unwrap();
        drop(guard_lock);
        let mut after_done = Vec::new();
        let _ = cleanup_stale_files_in_run_dir(
            &td,
            run,
            Duration::from_millis(200),
            true,
            &mut after_done,
        );
        assert!(
            !run_dir.join("guard.pid").exists(),
            "unheld guard.pid must be removed"
        );
        let _ = fs::remove_dir_all(&td);
    }

    #[test]
    fn filter_guard_fault_env_keeps_guard_entries_and_claim_hang() {
        assert_eq!(
            filter_guard_fault_env("guard.started:hang"),
            Some("guard.started:hang".to_owned())
        );
        assert_eq!(filter_guard_fault_env("reconcile.residue:kill"), None);
        assert_eq!(
            filter_guard_fault_env("abort.intent_written:kill, reconcile.claim:hang"),
            Some(CLAIM_HANG_FAULT.to_owned())
        );
        assert_eq!(
            filter_guard_fault_env("reconcile.killed:kill,abort.frozen:fail"),
            None
        );
        assert_eq!(filter_guard_fault_env(" ,  "), None);
        assert_eq!(
            filter_guard_fault_env(
                "abort.intent_written:kill, guard.promoting:hang, reconcile.claim:kill, guard.started:kill"
            ),
            Some("guard.promoting:hang,guard.started:kill".to_owned())
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn third_party_cleanup_preserves_active_spawner_guard_and_sweeps_owner_after_kill() {
        struct TestGuard {
            children: Vec<std::process::Child>,
            root: std::path::PathBuf,
        }
        impl Drop for TestGuard {
            fn drop(&mut self) {
                for ch in &mut self.children {
                    let _ = ch.kill();
                    let _ = ch.wait();
                }
                let _ = fs::remove_dir_all(&self.root);
            }
        }

        fn spawn_guard_holder(lock_path: &Path) -> std::process::Child {
            let child = std::process::Command::new("python3")
                .arg("-c")
                .arg(
                    "import fcntl, sys, time\nf = open(sys.argv[1], 'a+')\nfcntl.flock(f.fileno(), fcntl.LOCK_EX)\ntime.sleep(20)\n",
                )
                .arg(lock_path)
                .spawn()
                .unwrap();
            let wait_dl = Instant::now() + Duration::from_secs(5);
            loop {
                let probe = std::fs::OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(lock_path)
                    .unwrap();
                if probe.try_lock().is_err() {
                    break;
                }
                drop(probe);
                assert!(
                    Instant::now() < wait_dl,
                    "guard child failed to acquire guard.lock"
                );
                std::thread::sleep(Duration::from_millis(15));
            }
            child
        }

        let td =
            std::env::temp_dir().join(format!("af-k5-spawner-protect-test-{}", std::process::id()));
        let run = "0192f3a4-5b6c-7001-8000-000000000086";
        let run_dir = td.join("agent-flow").join("runs").join(run);
        let _ = fs::remove_dir_all(&td);
        fs::create_dir_all(&run_dir).unwrap();
        let mut cleanup = TestGuard {
            children: Vec::new(),
            root: td.clone(),
        };

        let spawner_child = std::process::Command::new("/bin/sleep")
            .arg("20")
            .spawn()
            .unwrap();
        let spid = spawner_child.id();
        let sstart = af_sandbox::supervise::start_time_of(spid).unwrap();
        cleanup.children.push(spawner_child);

        let lock_path = run_dir.join("guard.lock");
        let guard_child = spawn_guard_holder(&lock_path);
        let gpid = guard_child.id();
        let gstart = af_sandbox::supervise::start_time_of(gpid).unwrap();
        cleanup.children.push(guard_child);

        let meta = RunGuardPidMeta {
            pid: gpid,
            start_time: gstart,
            since_boottime_ns: boottime_ns(),
            boot_id: current_boot_id(),
            spawner_pid: Some(spid),
            spawner_start_time: Some(sstart),
        };
        fs::write(
            run_dir.join("guard.pid"),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        fs::write(
            run_dir.join("timer.unit"),
            format!("afdesk-reconcile-{run}\n"),
        )
        .unwrap();
        fs::File::create(run_dir.join("ledger.lock")).unwrap();
        fs::write(
            run_dir.join("ledger.lock.owner"),
            format!("{{\"pid\":{gpid},\"start_time\":{gstart}}}\n"),
        )
        .unwrap();

        // 1) Active other spawner protects valid guard, timer.unit, and sidecars.
        let dl = Instant::now() + Duration::from_secs(3);
        let left = cleanup_recovery_actors_on_converged_abort(&td, run, dl);
        assert!(left.iter().any(|(w, _)| *w == "guard"), "left={left:?}");
        assert!(run_dir.join("guard.pid").exists());
        assert!(run_dir.join("timer.unit").exists());
        assert!(af_sandbox::still_running(gpid, gstart));

        // 2) Once that spawner ends, cleanup kills the guard and sweeps ledger.lock.owner.
        let _ = cleanup.children[0].kill();
        let _ = cleanup.children[0].wait();
        let _ = fs::remove_file(run_dir.join("timer.unit"));
        let mut pending = vec![json!({"what": "stale_files", "why": "guard_lock_held"})];
        cleanup_converged_abort_actors_if_ready(
            &td,
            run,
            Instant::now() + Duration::from_secs(3),
            &mut pending,
        );
        let _ = cleanup.children[1].wait();
        assert!(pending.is_empty(), "pending={pending:?}");
        assert!(!run_dir.join("guard.pid").exists());
        assert!(
            !run_dir.join("ledger.lock.owner").exists(),
            "stale *.owner from killed guard must be swept immediately"
        );

        // 3) Self-spawned guard (spawner_pid == self) is cleaned up uniformly without bypass.
        let guard_self = spawn_guard_holder(&lock_path);
        let g2pid = guard_self.id();
        let g2start = af_sandbox::supervise::start_time_of(g2pid).unwrap();
        cleanup.children.push(guard_self);
        let self_pid = std::process::id();
        let self_start = af_sandbox::supervise::start_time_of(self_pid).unwrap();
        let self_meta = RunGuardPidMeta {
            pid: g2pid,
            start_time: g2start,
            since_boottime_ns: boottime_ns(),
            boot_id: current_boot_id(),
            spawner_pid: Some(self_pid),
            spawner_start_time: Some(self_start),
        };
        fs::write(
            run_dir.join("guard.pid"),
            serde_json::to_vec(&self_meta).unwrap(),
        )
        .unwrap();
        fs::write(
            run_dir.join("ledger.lock.owner"),
            format!("{{\"pid\":{g2pid},\"start_time\":{g2start}}}\n"),
        )
        .unwrap();
        let mut self_pending = vec![json!({"what": "stale_files", "why": "guard_lock_held"})];
        cleanup_converged_abort_actors_if_ready(
            &td,
            run,
            Instant::now() + Duration::from_secs(3),
            &mut self_pending,
        );
        let _ = cleanup.children[2].wait();
        assert!(self_pending.is_empty(), "self_pending={self_pending:?}");
        assert!(!run_dir.join("guard.pid").exists());
        assert!(!run_dir.join("ledger.lock.owner").exists());

        // 4) Abort grace path awaits a short-lived concurrent spawner cleanly without killing its guard.
        let short_spawner = std::process::Command::new("python3")
            .arg("-c")
            .arg("import time; time.sleep(0.15)")
            .spawn()
            .unwrap();
        let sh_pid = short_spawner.id();
        let sh_start = af_sandbox::supervise::start_time_of(sh_pid).unwrap();
        cleanup.children.push(short_spawner);
        let guard_short = spawn_guard_holder(&lock_path);
        let gs_pid = guard_short.id();
        let gs_start = af_sandbox::supervise::start_time_of(gs_pid).unwrap();
        cleanup.children.push(guard_short);
        let short_meta = RunGuardPidMeta {
            pid: gs_pid,
            start_time: gs_start,
            since_boottime_ns: boottime_ns(),
            boot_id: current_boot_id(),
            spawner_pid: Some(sh_pid),
            spawner_start_time: Some(sh_start),
        };
        fs::write(
            run_dir.join("guard.pid"),
            serde_json::to_vec(&short_meta).unwrap(),
        )
        .unwrap();
        let mut abort_pending = vec![json!({"what": "stale_files", "why": "guard_lock_held"})];
        cleanup_converged_abort_actors_for_abort(
            &td,
            run,
            Instant::now() + Duration::from_secs(3),
            &mut abort_pending,
        );
        assert!(
            cleanup.children[3].try_wait().unwrap().is_some(),
            "spawner must have exited before abort grace cleaned up its guard"
        );
        let _ = cleanup.children[4].wait();
        assert!(abort_pending.is_empty(), "abort_pending={abort_pending:?}");
        assert!(!run_dir.join("guard.pid").exists());
    }

    struct KillOnDrop(std::process::Child);

    impl Drop for KillOnDrop {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    fn run_unscoped_unreadable_reconcile_case(base: &Path, sr: &Path, check_done_no_cache: bool) {
        let leader = base.join("leader");
        let common = base.join("common");
        let rid = "0192f3a4-5b6c-7000-8000-000000000088";
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        let sr_cache = sr.join("cache").join(rid);
        let common_cache = common.join("agent-flow").join("cache").join(rid);
        let verify_root = sr.join("verify").join("unknown").join(rid);
        let ended_ctl = verify_root.join("ended").join("ctl");
        let running_ctl = verify_root.join("running").join("ctl");

        fs::create_dir_all(&leader).unwrap();
        fs::create_dir_all(run_dir.join("ledger.jsonl")).unwrap();
        fs::write(
            run_dir.join("aborted.json"),
            format!("{{\"run\":\"{rid}\",\"ts\":\"2026-01-01T00:00:00Z\",\"last_valid_hash\":null,\"valid_records\":0,\"kind\":\"corrupt\",\"corrupt\":true,\"archive\":null,\"sealed\":null,\"unreadable\":\"directory\"}}\n"),
        )
        .unwrap();
        if !check_done_no_cache {
            fs::create_dir_all(&sr_cache).unwrap();
            fs::write(sr_cache.join("entry.json"), b"{}").unwrap();
            fs::create_dir_all(&common_cache).unwrap();
            fs::write(common_cache.join("entry.json"), b"{}").unwrap();
        }
        fs::create_dir_all(&ended_ctl).unwrap();
        fs::write(ended_ctl.join("owner"), b"999999999:1").unwrap();
        fs::create_dir_all(&running_ctl).unwrap();

        let sleeper = KillOnDrop(
            std::process::Command::new("/bin/sleep")
                .arg("30")
                .spawn()
                .unwrap(),
        );
        let spid = sleeper.0.id();
        let sstart = af_sandbox::supervise::start_time_of(spid).unwrap();
        fs::write(running_ctl.join("owner"), format!("{spid}:{sstart}")).unwrap();

        let mut done = Vec::new();
        let mut pending = Vec::new();
        reconcile_aborted(
            &leader,
            &common,
            rid,
            Instant::now() + Duration::from_secs(5),
            GradeCKillMode::Graceful,
            false,
            &mut done,
            &mut pending,
        );
        drop(sleeper);

        assert!(pending.is_empty(), "pending={pending:?}");
        assert!(done.iter().any(|d| d == "verify_dir"), "done={done:?}");
        assert!(!sr_cache.exists());
        assert!(!common_cache.exists());
        assert!(!verify_root.join("ended").exists());
        assert!(verify_root.join("running").is_dir());
    }

    #[test]
    fn reconcile_aborted_unscoped_unreadable_removes_caches_and_ended_verify_keeping_live_owner() {
        if let Some(base_raw) = std::env::var_os("AF_PARITY_R2_REC_DIR") {
            let base = PathBuf::from(base_raw);
            let sr = base.join("xdg").join("agent-flow");
            run_unscoped_unreadable_reconcile_case(&base, &sr, false);
            let base_no_cache = base.join("no-cache");
            let sr_no_cache = base_no_cache.join("xdg").join("agent-flow");
            fs::create_dir_all(base.join("xdg")).unwrap();
            run_unscoped_unreadable_reconcile_case(&base_no_cache, &sr, true);
            assert!(!sr_no_cache.exists());
            println!("PARITY_R2_REC_OK");
            return;
        }

        let tmp =
            std::env::temp_dir().join(format!("af-reconcile-unscoped-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(tmp.join("xdg")).unwrap();
        let out = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "reconcile::k5_reconcile_unit_tests::reconcile_aborted_unscoped_unreadable_removes_caches_and_ended_verify_keeping_live_owner",
                "--nocapture",
                "--test-threads=1",
            ])
            .env_remove("AGENT_FLOW_STATE_ROOT")
            .env("AF_PARITY_R2_REC_DIR", &tmp)
            .env("XDG_STATE_HOME", tmp.join("xdg"))
            .output()
            .unwrap();
        let _ = fs::remove_dir_all(&tmp);
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            out.status.success() && stdout.contains("PARITY_R2_REC_OK"),
            "child test failed: {stdout}\n{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    #[test]
    fn reconcile_aborted_unscoped_unreadable_follows_symlinked_state_root_cleaning_caches() {
        if let Some(mode) = std::env::var_os("AF_PARITY_R3_SYM_MODE") {
            let base = PathBuf::from(std::env::var_os("AF_PARITY_R3_SYM_BASE").unwrap());
            let real_sr = base.join("real-sr");
            let sym_sr = if mode == "xdg" {
                base.join("xdg").join("agent-flow")
            } else {
                base.join("env-sr-link")
            };
            fs::create_dir_all(&real_sr).unwrap();
            if let Some(parent) = sym_sr.parent() {
                fs::create_dir_all(parent).unwrap();
            }
            std::os::unix::fs::symlink(&real_sr, &sym_sr).unwrap();
            run_unscoped_unreadable_reconcile_case(&base, &real_sr, false);
            println!("PARITY_R3_SYM_OK");
            return;
        }

        for mode in ["env", "xdg"] {
            let tmp = std::env::temp_dir()
                .join(format!("af-reconcile-sym-{mode}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let mut cmd = std::process::Command::new(std::env::current_exe().unwrap());
            cmd.args([
                "--exact",
                "reconcile::k5_reconcile_unit_tests::reconcile_aborted_unscoped_unreadable_follows_symlinked_state_root_cleaning_caches",
                "--nocapture",
                "--test-threads=1",
            ])
            .env("AF_PARITY_R3_SYM_MODE", mode)
            .env("AF_PARITY_R3_SYM_BASE", &tmp);
            if mode == "env" {
                cmd.env("AGENT_FLOW_STATE_ROOT", tmp.join("env-sr-link"))
                    .env_remove("XDG_STATE_HOME");
            } else {
                cmd.env_remove("AGENT_FLOW_STATE_ROOT")
                    .env("XDG_STATE_HOME", tmp.join("xdg"));
            }
            let out = cmd.output().unwrap();
            let _ = fs::remove_dir_all(&tmp);
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("PARITY_R3_SYM_OK"),
                "symlink mode={mode} failed: {stdout}\n{}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    }

    #[test]
    fn quiescent_grade_a_empty_is_false_without_active_scope() {
        assert!(!quiescent_grade_a_empty(&RunScopeLookup::Unscoped));
        assert!(!quiescent_grade_a_empty(&RunScopeLookup::NoActiveScope {
            state_root: None
        }));
        assert!(!quiescent_grade_a_empty(&RunScopeLookup::Error(
            "boom".to_owned()
        )));
    }

    #[test]
    fn sweep_deadline_does_not_wait_for_unfinished_work() {
        let (release, blocked) = std::sync::mpsc::channel::<()>();
        let deadline = Instant::now() + Duration::from_millis(20);
        let result = run_before_deadline(deadline, move || blocked.recv_timeout(SWEEP_CAP));
        assert_eq!(result.unwrap_err().kind(), io::ErrorKind::TimedOut);
        drop(release);
    }

    #[test]
    fn pending_run_cleanups_ro_until_stops_when_deadline_expired() {
        let base = std::env::temp_dir().join(format!("af-pending-scan-dl-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("leader");
        let common = base.join("common");
        let rid = "0196f3a0-1111-7222-8333-888888888893";
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        fs::create_dir_all(&leader).unwrap();
        fs::create_dir_all(run_dir.join("ledger.jsonl")).unwrap();

        let expired = Instant::now() - Duration::from_millis(1);
        assert!(
            pending_run_cleanups_ro_until(&leader, &common, expired, None)
                .0
                .is_empty()
        );
        let (pending, complete) = pending_run_cleanups_ro_until(&leader, &common, expired, None);
        assert!(pending.is_empty());
        assert!(!complete);

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn reconcile_stopped_records_intent_durability_when_publish_sync_fails() {
        let base =
            std::env::temp_dir().join(format!("af-reconcile-stopped-dur-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("leader");
        let common = base.join("common");
        let rid = "0196f3a0-1111-7222-8333-888888888894";
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        fs::create_dir_all(&leader).unwrap();
        fs::create_dir_all(&run_dir).unwrap();
        let genesis = json!({
            "schema": 1,
            "run": rid,
            "ts": "2026-01-01T00:00:00Z",
            "actor": {"kind": "human"},
            "type": "run.created",
            "payload": {
                "kit_version": "2.0.0-alpha.0",
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"},
            }
        });
        let ledger =
            af_core::ledger::seal_genesis(rid, genesis.as_object().unwrap().clone()).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), ledger).unwrap();

        let lock = TimedLock::acquire(
            &control::control_lock_path(&common),
            "reconcile-stopped-test",
            Duration::from_secs(1),
            HolderKillPolicy::Never,
        )
        .unwrap();
        control::append_under_lock(
            &common,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "cancel", "by": "human"}),
        )
        .unwrap();
        drop(lock);
        let hold = crate::global_hold::effective_hold_for_control(&common);
        scope::inject_next_intent_dir_sync_failure();

        let mut done = Vec::new();
        let mut pending = Vec::new();
        let final_desired = reconcile_stopped(
            &leader,
            &common,
            rid,
            "held",
            hold,
            Instant::now() + Duration::from_secs(5),
            GradeCKillMode::Graceful,
            false,
            &mut done,
            &mut pending,
        );
        assert_eq!(final_desired, "aborted");
        assert!(
            pending
                .iter()
                .any(|v| v.get("what").and_then(Value::as_str) == Some("intent_durability")),
            "pending={pending:?}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn reconcile_quiescent_unscoped_keeps_young_index_lock() {
        let base = std::env::temp_dir().join(format!(
            "af-reconcile-quiescent-unscoped-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("leader");
        let common = leader.join(".git");
        fs::create_dir_all(&leader).unwrap();
        assert!(
            Command::new("git")
                .args(["init", "-q", "-b", "main"])
                .current_dir(&leader)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            Command::new("git")
                .args([
                    "-c",
                    "user.name=t",
                    "-c",
                    "user.email=t@e",
                    "commit",
                    "--allow-empty",
                    "-q",
                    "-m",
                    "init"
                ])
                .current_dir(&leader)
                .status()
                .unwrap()
                .success()
        );
        let wt = base.join("ws-unscoped");
        assert!(
            Command::new("git")
                .args(["worktree", "add", "--detach", wt.to_str().unwrap(), "HEAD"])
                .current_dir(&leader)
                .status()
                .unwrap()
                .success()
        );
        let wt_gitdir_raw = Command::new("git")
            .args(["-C", wt.to_str().unwrap(), "rev-parse", "--git-dir"])
            .output()
            .unwrap();
        assert!(wt_gitdir_raw.status.success());
        let wt_gitdir = PathBuf::from(String::from_utf8(wt_gitdir_raw.stdout).unwrap().trim());
        let idx_lock = wt_gitdir.join("index.lock");
        fs::write(&idx_lock, b"fresh-lock\n").unwrap();

        let rid = "0196f3a0-1111-7222-8333-888888888895";
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        fs::create_dir_all(&run_dir).unwrap();
        let genesis = json!({
            "schema": 1,
            "run": rid,
            "ts": "2026-01-01T00:00:00Z",
            "actor": {"kind": "human"},
            "type": "run.created",
            "payload": {
                "kit_version": "2.0.0-alpha.0",
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"},
            }
        });
        let mut bytes =
            af_core::ledger::seal_genesis(rid, genesis.as_object().unwrap().clone()).unwrap();
        let ws_unsealed = json!({
            "schema": 1,
            "run": rid,
            "ts": "2026-01-01T00:00:01Z",
            "actor": {"kind": "human"},
            "type": "ws.allocated",
            "payload": {
                "ws": "int-test",
                "kind": "integration",
                "path": wt,
                "branch": "int-test",
                "base_oid": "0".repeat(40),
                "identity": {"entry": "int-test", "dev": 0, "ino": 0},
            },
        });
        let ws_rec =
            af_core::ledger::seal_next(&bytes, rid, ws_unsealed.as_object().unwrap().clone())
                .unwrap();
        bytes.extend_from_slice(&ws_rec);
        fs::write(run_dir.join("ledger.jsonl"), bytes).unwrap();

        let lock = TimedLock::acquire(
            &control::control_lock_path(&common),
            "quiescent-test",
            Duration::from_secs(1),
            HolderKillPolicy::Never,
        )
        .unwrap();
        control::append_under_lock(
            &common,
            &lock,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        )
        .unwrap();
        drop(lock);

        let mut done = Vec::new();
        let mut pending = Vec::new();
        reconcile_quiescent(
            &common,
            rid,
            scope::DesiredState::Held,
            Some(("repo", 1)),
            Instant::now() + Duration::from_secs(5),
            &mut done,
            &mut pending,
        );
        assert!(idx_lock.is_file());
        assert!(
            pending.iter().any(|v| {
                v.get("what").and_then(Value::as_str) == Some("index_lock")
                    && v.get("why").and_then(Value::as_str) == Some("lock_too_young_unscoped")
            }),
            "pending={pending:?}"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn reconcile_paused_cleans_stale_files_when_converged_and_unconverged() {
        let base =
            std::env::temp_dir().join(format!("af-reconcile-paused-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let common = base.join("common");
        let rid = "0192f3a4-5b6c-7000-8000-000000000011";
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        fs::create_dir_all(&run_dir).unwrap();

        let dir = crate::store::RunDir::open(&common, rid).unwrap();
        let lock = dir.lock().unwrap();
        let mut created = crate::start::record(
            "run.created",
            json!({
                "kit_version": "x",
                "render_format": "r",
                "pricing_digest": "d",
                "prompt_protocol_digest": "d",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "b0",
                "cost": {"coverage": "c"},
            }),
            crate::start::controller_actor(),
            None,
            None,
        );
        created.insert("run".into(), json!(rid));
        let line = af_core::ledger::seal_genesis(rid, created).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), line).unwrap();
        let read = af_core::read(&dir.read_ledger_quiet().unwrap(), rid);
        let mut paused = crate::start::record(
            "run.paused",
            json!({"cause": "user"}),
            crate::start::controller_actor(),
            None,
            None,
        );
        paused.insert("run".into(), json!(rid));
        assert!(
            dir.append_locked(&lock, paused, read.ledger.tail_hash())
                .is_ok()
        );
        drop(lock);

        fs::write(
            run_dir.join("guard.pid"),
            br#"{"pid":999999999,"start_time":1}"#,
        )
        .unwrap();
        fs::write(run_dir.join("abort.intent.999999999.1.tmp"), b"").unwrap();

        let mut done = Vec::new();
        let mut pending = Vec::new();
        reconcile_paused(
            &common,
            rid,
            Instant::now() + Duration::from_secs(5),
            false,
            &mut done,
            &mut pending,
        );
        assert!(pending.is_empty(), "pending={pending:?}");
        assert!(done.iter().any(|d| d == "stale_files"), "done={done:?}");
        assert!(!run_dir.join("guard.pid").exists());
        assert!(!run_dir.join("abort.intent.999999999.1.tmp").exists());

        fs::remove_file(run_dir.join("ledger.jsonl")).unwrap();
        fs::create_dir(run_dir.join("ledger.jsonl")).unwrap();
        fs::write(run_dir.join("abort.intent.999999999.1.tmp"), b"").unwrap();
        let mut done2 = Vec::new();
        let mut pending2 = Vec::new();
        reconcile_paused(
            &common,
            rid,
            Instant::now() + Duration::from_secs(5),
            false,
            &mut done2,
            &mut pending2,
        );
        assert!(
            pending2.iter().any(|p| p["what"] == "ledger_unreadable"),
            "pending2={pending2:?}"
        );
        assert!(done2.iter().any(|d| d == "stale_files"), "done2={done2:?}");
        assert!(!run_dir.join("abort.intent.999999999.1.tmp").exists());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn reconcile_repo_reports_runs_symlink_errors_with_contract_fields() {
        let root_raw =
            std::env::temp_dir().join(format!("af-reconcile-runs-sym-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root_raw);
        fs::create_dir_all(root_raw.join(".git/objects")).unwrap();
        fs::write(root_raw.join(".git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let root = fs::canonicalize(&root_raw).unwrap();
        let common = root.join(".git");
        let runtime = common.join("agent-flow");
        fs::create_dir_all(&runtime).unwrap();
        let empty = root.join("empty");
        fs::create_dir(&empty).unwrap();
        let runs = runtime.join("runs");
        let opts = ReconcileArgs {
            run: None,
            all: true,
            end_workers: false,
            timeout_secs: None,
            rearm: false,
            internal_run_guard: false,
            internal_rearm_timer: false,
            internal_hold_guard: false,
            already_detached: false,
            internal_guard_spawner: None,
        };

        for target in [&empty, &root.join("missing")] {
            std::os::unix::fs::symlink(target, &runs).unwrap();
            let mut done = Vec::new();
            let mut pending = Vec::new();
            let mut unconverged = Vec::new();
            reconcile_repo_internal(
                &root,
                &common,
                &opts,
                Instant::now() + Duration::from_secs(5),
                &mut done,
                &mut pending,
                &mut unconverged,
            );
            assert_eq!(pending.len(), 1, "{pending:?}");
            assert_eq!(pending[0]["what"], "ledger_unreadable");
            assert!(
                pending[0]["why"].as_str().unwrap().starts_with("runs_dir:"),
                "{pending:?}"
            );
            fs::remove_file(&runs).unwrap();
        }
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reconcile_all_reports_corrupt_global_ledger_with_contract_fields() {
        let base_raw = std::env::temp_dir().join(format!(
            "af-reconcile-corrupt-global-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&base_raw);
        fs::create_dir_all(base_raw.join("repo/.git/objects")).unwrap();
        fs::write(base_raw.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(base_raw.join("sr")).unwrap();
        let base = fs::canonicalize(&base_raw).unwrap();
        let leader = base.join("repo");
        let common = leader.join(".git");
        let sr = base.join("sr");
        fs::write(sr.join("control.jsonl"), "{corrupt").unwrap();

        let opts = ReconcileArgs {
            run: None,
            all: true,
            end_workers: false,
            timeout_secs: None,
            rearm: false,
            internal_run_guard: false,
            internal_rearm_timer: false,
            internal_hold_guard: false,
            already_detached: false,
            internal_guard_spawner: None,
        };
        let dl = Instant::now() + Duration::from_secs(5);
        for current in [None, Some((leader.as_path(), common.as_path()))] {
            let (text, code) = reconcile_all_in_state_root(&sr, current, &opts, dl).unwrap();
            assert_eq!(code, 4);
            let body: Value = serde_json::from_str(&text).unwrap();
            assert_eq!(body["run"], "all");
            assert_eq!(body["desired"], "all");
            assert_eq!(body["converged"], false);
            let pending = body["pending"].as_array().unwrap();
            assert!(pending.iter().any(|item| {
                item["what"] == "ledger_unreadable"
                    && item["why"]
                        .as_str()
                        .is_some_and(|why| why.starts_with("global_control_ledger:"))
            }));
        }
        fs::remove_dir_all(&base).unwrap();
    }
}
