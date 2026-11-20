//! Run reconciliation, detached guard daemon, OS timer, verb-entry sweep,
//! 3-condition `index.lock` cleanup, and symlink-safe stale sidecar removal
//! (SPEC/CONTRACTS.md §3.6, §3.10, §6.1–§6.3, §6.5–§6.6; SPEC/M0.md K5).

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;
#[cfg(any(target_os = "linux", test))]
use std::path::PathBuf;
use std::process::Command;
#[cfg(target_os = "linux")]
use std::process::Stdio;
use std::time::{Duration, Instant};

use rustix::fs::{
    AtFlags, Dir, FileType, Mode, OFlags, fstat, fsync, open, openat, statat, unlinkat,
};
use serde_json::{Value, json};

use crate::board;
use crate::claim;
#[cfg(target_os = "linux")]
use crate::control::systemd_user_timer_available;
use crate::control::{
    self, HolderKillPolicy, REARM_CAP, RunGuardPidMeta, boottime_ns, bump_rearm_counter,
    canonicalize_uuid, cleanup_tombstoned_request, current_boot_id, lock_file_has_flock_holder_pid,
    pending_request_cleanups, read_regular_file_limited, read_run_ledger_checked,
    run_guard_is_valid, sweep_tombstoned_requests_until, timer_unit_is_active_bounded,
};
use crate::journal;
use crate::lifecycle;
use af_core::ledger::Record;
use af_core::record::Payload;

type Outcome = Result<(String, u8), (String, u8)>;
use crate::principal;
use crate::runsel;
use crate::scope::{self, RunScopeLookup};
use crate::seams;
use crate::store::RunDir;

const STEP_LOCK_WAIT: Duration = Duration::from_secs(5);
const STEP_FREEZE_WAIT: Duration = Duration::from_secs(5);
const STEP_KILL_WAIT: Duration = Duration::from_secs(5);
const GUARD_TICK: Duration = Duration::from_secs(2);
const GUARD_MAX_LIFE: Duration = Duration::from_secs(120);
const SWEEP_CAP: Duration = Duration::from_secs(2);

fn line(value: &Value) -> String {
    serde_json::to_string(value).expect("serialises")
}

fn push_pending_item(pending: &mut Vec<Value>, what: impl Into<String>, why: impl Into<String>) {
    let what = what.into();
    let why = why.into();
    if !pending.iter().any(|v| {
        v["what"].as_str() == Some(what.as_str()) && v["why"].as_str() == Some(why.as_str())
    }) {
        pending.push(json!({"what": what, "why": why}));
    }
}

fn push_done_once(done: &mut Vec<String>, item: impl Into<String>) {
    let item = item.into();
    if !done.iter().any(|existing| existing == &item) {
        done.push(item);
    }
}

// ---------------------------------------------------------------------------
// 3-condition `index.lock` cleanup (CONTRACTS.md §6.2)
// ---------------------------------------------------------------------------

#[allow(clippy::unnecessary_cast, clippy::cast_sign_loss)]
fn dev_u64(dev: rustix::fs::Dev) -> u64 {
    dev as u64
}

#[cfg(any(target_os = "linux", test))]
fn normalize_path(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

#[cfg(any(target_os = "linux", test))]
fn path_matches_or_under(candidate: &Path, target: &Path) -> bool {
    candidate == target || candidate.starts_with(target)
}

#[cfg(any(target_os = "linux", test))]
fn resolve_candidate_path(raw: &str, proc_cwd: Option<&Path>) -> Option<PathBuf> {
    if raw.is_empty() {
        return None;
    }
    let p = Path::new(raw);
    let joined = if p.is_absolute() {
        p.to_path_buf()
    } else {
        proc_cwd?.join(p)
    };
    Some(normalize_path(&joined))
}

#[cfg(any(target_os = "linux", test))]
fn matches_ws_or_gd(
    candidate: &Path,
    ws_norm: &Path,
    gd_norm: &Path,
    ws_raw: &Path,
    gd_raw: &Path,
) -> bool {
    path_matches_or_under(candidate, ws_norm)
        || path_matches_or_under(candidate, gd_norm)
        || path_matches_or_under(candidate, ws_raw)
        || path_matches_or_under(candidate, gd_raw)
}

/// True if any live (non-zombie/dead) `git*` process references `ws_path` or `git_dir`
/// via cwd, cmdline (`-C`, `--git-dir`, `--work-tree`, or direct arg), or environment
/// (`GIT_DIR`, `GIT_WORK_TREE`) (CONTRACTS.md §6.2 condition (b)).
pub fn outside_git_using_worktree(ws_path: &Path, git_dir: &Path) -> bool {
    #[cfg(target_os = "linux")]
    {
        let ws_norm = normalize_path(ws_path);
        let gd_norm = normalize_path(git_dir);
        let Ok(proc_dir) = fs::read_dir("/proc") else {
            return false;
        };
        let my_pid = std::process::id();
        for entry in proc_dir.flatten() {
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(pid) = name.parse::<u32>() else {
                continue;
            };
            if pid == my_pid {
                continue;
            }
            let pdir = entry.path();
            let Ok(comm) = fs::read_to_string(pdir.join("comm")) else {
                continue;
            };
            if !comm.trim().starts_with("git") {
                continue;
            }
            // Ignore zombie / dead tasks (`Z`, `X`, `x`).
            if let Ok(stat) = fs::read_to_string(pdir.join("stat"))
                && let Some((_, rest)) = stat.rsplit_once(')')
                && let Some(state) = rest.split_whitespace().next()
                && matches!(state, "Z" | "X" | "x")
            {
                continue;
            }
            let proc_cwd = fs::read_link(pdir.join("cwd")).ok();
            if let Some(ref cwd) = proc_cwd {
                let cwd_norm = normalize_path(cwd);
                if matches_ws_or_gd(&cwd_norm, &ws_norm, &gd_norm, ws_path, git_dir) {
                    return true;
                }
            }
            if let Ok(cmdline_bytes) = fs::read(pdir.join("cmdline")) {
                let args: Vec<&str> = cmdline_bytes
                    .split(|&b| b == 0)
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| std::str::from_utf8(s).ok())
                    .collect();
                if cmdline_references_git_paths(
                    &args,
                    proc_cwd.as_deref(),
                    &ws_norm,
                    &gd_norm,
                    ws_path,
                    git_dir,
                ) {
                    return true;
                }
            }
            if let Ok(env_bytes) = fs::read(pdir.join("environ")) {
                let env_vars: Vec<&str> = env_bytes
                    .split(|&b| b == 0)
                    .filter(|s| !s.is_empty())
                    .filter_map(|s| std::str::from_utf8(s).ok())
                    .collect();
                if environ_references_git_paths(
                    &env_vars,
                    proc_cwd.as_deref(),
                    &ws_norm,
                    &gd_norm,
                    ws_path,
                    git_dir,
                ) {
                    return true;
                }
            }
        }
        false
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (ws_path, git_dir);
        false
    }
}

#[cfg(any(target_os = "linux", test))]
fn cmdline_references_git_paths(
    args: &[&str],
    proc_cwd: Option<&Path>,
    ws_norm: &Path,
    gd_norm: &Path,
    ws_raw: &Path,
    gd_raw: &Path,
) -> bool {
    let mut i = 0;
    while i < args.len() {
        let a = args[i];
        let mut candidates: Vec<&str> = Vec::new();
        if let Some(v) = a.strip_prefix("--git-dir=") {
            candidates.push(v);
        } else if let Some(v) = a.strip_prefix("--work-tree=") {
            candidates.push(v);
        } else if matches!(a, "-C" | "--git-dir" | "--work-tree") {
            if let Some(next) = args.get(i + 1) {
                candidates.push(next);
                i += 1;
            }
        } else if let Some(v) = a.strip_prefix("-C")
            && !v.is_empty()
        {
            candidates.push(v);
        } else if a.starts_with('/') {
            candidates.push(a);
        }
        for c in candidates {
            if let Some(resolved) = resolve_candidate_path(c, proc_cwd)
                && matches_ws_or_gd(&resolved, ws_norm, gd_norm, ws_raw, gd_raw)
            {
                return true;
            }
        }
        i += 1;
    }
    false
}

#[cfg(any(target_os = "linux", test))]
fn environ_references_git_paths(
    env_vars: &[&str],
    proc_cwd: Option<&Path>,
    ws_norm: &Path,
    gd_norm: &Path,
    ws_raw: &Path,
    gd_raw: &Path,
) -> bool {
    for kv in env_vars {
        let val = kv
            .strip_prefix("GIT_DIR=")
            .or_else(|| kv.strip_prefix("GIT_WORK_TREE="));
        if let Some(v) = val
            && let Some(resolved) = resolve_candidate_path(v, proc_cwd)
            && matches_ws_or_gd(&resolved, ws_norm, gd_norm, ws_raw, gd_raw)
        {
            return true;
        }
    }
    false
}

/// Remove `index.lock` from the run's registered integration worktree's real git dir
/// iff all 3 CONTRACTS.md §6.2 conditions hold:
/// (a) past Step 2(b) (`grade_a_empty_confirmed`) or Grade C/D age >= `policy.stale_lock_min_age_s`
/// (b) no outside `git*` process references the worktree or gitdir (regardless of mtime!)
/// (c) `dev/ino/mtime` unchanged immediately before `unlinkat`.
pub fn cleanup_index_lock_3cond(
    common: &Path,
    rid: &str,
    records: &[Record],
    grade_a_empty_confirmed: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> bool {
    let fallback_recs;
    let recs = if !records.is_empty() {
        records
    } else {
        fallback_recs = read_run_ledger_checked(common, rid)
            .ok()
            .flatten()
            .map(|b| af_core::ledger::read(&b, rid).ledger.records)
            .unwrap_or_default();
        &fallback_recs
    };
    let Some((_, ws_path, _, _)) = runsel::integration_ws(recs) else {
        return true;
    };
    let Some(gd) = board::resolve_wt_git_dir(&ws_path) else {
        return true;
    };
    let gd_fd = match open(
        &gd,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("open_git_dir:{e}"));
            return false;
        }
    };
    let st0 = match statat(&gd_fd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(st) => st,
        Err(rustix::io::Errno::NOENT) => return true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("stat_index_lock:{e}"));
            return false;
        }
    };
    if FileType::from_raw_mode(st0.st_mode) != FileType::RegularFile {
        push_pending_item(pending_out, "index_lock", "not_regular_file");
        return false;
    }

    // Condition (b): NEVER remove if an outside `git*` process references worktree or gitdir,
    // regardless of how old the lock file's mtime is!
    if outside_git_using_worktree(&ws_path, &gd) {
        push_pending_item(pending_out, "index_lock", "git_running_outside_scope");
        return false;
    }

    // Condition (a): Grade A confirmed empty under lock bypasses age check;
    // Grade C/D fallback uses `policy.stale_lock_min_age_s`.
    if !grade_a_empty_confirmed {
        let min_age = af_core::next::fold(recs)
            .policy()
            .and_then(|p| p.limits.stale_lock_min_age_s)
            .unwrap_or(600);
        let now_s = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let mtime_s = u64::try_from(st0.st_mtime).unwrap_or(0);
        let age = now_s.saturating_sub(mtime_s);
        if age < min_age {
            push_pending_item(pending_out, "index_lock", "younger_than_stale_lock_min_age");
            return false;
        }
    }

    // Condition (c): re-stat identity (dev, ino, mtime, mtime_nsec) immediately before unlink.
    match statat(&gd_fd, "index.lock", AtFlags::SYMLINK_NOFOLLOW) {
        Err(rustix::io::Errno::NOENT) => return true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("restat_index_lock:{e}"));
            return false;
        }
        Ok(st1) => {
            if dev_u64(st1.st_dev) != dev_u64(st0.st_dev)
                || st1.st_ino != st0.st_ino
                || st1.st_mtime != st0.st_mtime
                || st1.st_mtime_nsec != st0.st_mtime_nsec
            {
                push_pending_item(pending_out, "index_lock", "index_lock_changed");
                return false;
            }
        }
    }
    match unlinkat(&gd_fd, "index.lock", AtFlags::empty()) {
        Ok(()) => {
            push_done_once(done_out, "index_lock");
            true
        }
        Err(rustix::io::Errno::NOENT) => true,
        Err(e) => {
            push_pending_item(pending_out, "index_lock", format!("unlink_index_lock:{e}"));
            false
        }
    }
}

// ---------------------------------------------------------------------------
// Symlink-safe stale sidecar cleanup (CONTRACTS.md §6.2 step 8)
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
    let Ok(pid) = pid_s.parse::<u32>() else {
        return false;
    };
    if let Some(start_s) = parts.next()
        && let Ok(start) = start_s.parse::<u64>()
        && start > 0
    {
        return !af_sandbox::still_running(pid, start);
    }
    #[cfg(target_os = "linux")]
    {
        !Path::new(&format!("/proc/{pid}/stat")).exists()
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = pid;
        false
    }
}

/// Remove dead-owner sidecar files in `<run_dir>` via dirfd `O_NOFOLLOW` (`unlinkat`):
/// - `abort.intent.<pid>.<start>.tmp` whose owner is not `still_running`
/// - `*.owner` whose recorded PID does NOT hold an `FLOCK` on the corresponding lock file
///   (checked against `/proc/locks` numeric `maj:min:ino`)
/// - `guard.pid` when no valid guard holds `guard.lock`
/// - `timer.unit` when its systemd timer unit is inactive (or stopped on convergence)
pub fn cleanup_stale_files_in_run_dir(
    common: &Path,
    rid: &str,
    timer_cap: Duration,
    stop_active_timer: bool,
    done_out: &mut Vec<String>,
) -> Result<(), String> {
    let run_dir = common.join("agent-flow").join("runs").join(rid);
    let dir_fd = match open(
        &run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(()),
        Err(e) => return Err(format!("open run dir for stale_files: {e}")),
    };
    let mut removed_any = false;
    let mut names: Vec<String> = Vec::new();
    if let Ok(mut iter) = Dir::read_from(&dir_fd) {
        for entry in iter.by_ref().flatten() {
            if let Ok(s) = entry.file_name().to_str()
                && s != "."
                && s != ".."
            {
                names.push(s.to_owned());
            }
        }
    }
    names.sort();

    for name in names {
        if name.starts_with("abort.intent.") && name.ends_with(".tmp") {
            if intent_tmp_owner_dead(&name)
                && unlinkat(&dir_fd, name.as_str(), AtFlags::empty()).is_ok()
            {
                removed_any = true;
            }
            continue;
        }
        if let Some(lock_name) = name.strip_suffix(".owner") {
            let mut should_remove = true;
            if let Ok(owner_fd) = openat(
                &dir_fd,
                name.as_str(),
                OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                Mode::empty(),
            ) && fstat(&owner_fd)
                .is_ok_and(|st| FileType::from_raw_mode(st.st_mode) == FileType::RegularFile)
            {
                let mut buf = Vec::new();
                use std::io::Read as _;
                let _ = File::from(owner_fd).take(4096).read_to_end(&mut buf);
                if let Ok(val) = serde_json::from_slice::<Value>(&buf)
                    && let Some(pid) = val
                        .get("pid")
                        .and_then(Value::as_u64)
                        .and_then(|p| u32::try_from(p).ok())
                    && let Ok(lfd) = openat(
                        &dir_fd,
                        lock_name,
                        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
                        Mode::empty(),
                    )
                {
                    let lfile = File::from(lfd);
                    if lock_file_has_flock_holder_pid(&lfile, pid) == Some(true) {
                        should_remove = false;
                    }
                }
            }
            if should_remove {
                match unlinkat(&dir_fd, name.as_str(), AtFlags::empty()) {
                    Ok(()) => removed_any = true,
                    Err(rustix::io::Errno::NOENT) => {}
                    Err(e) => return Err(format!("unlink {name}: {e}")),
                }
            }
            continue;
        }
        if name == "guard.pid" && !run_guard_is_valid(&run_dir) {
            match unlinkat(&dir_fd, "guard.pid", AtFlags::empty()) {
                Ok(()) => removed_any = true,
                Err(rustix::io::Errno::NOENT) => {}
                Err(e) => return Err(format!("unlink guard.pid: {e}")),
            }
            continue;
        }
        if name == "timer.unit" {
            if stop_active_timer {
                stop_os_timer(&run_dir);
            }
            if !timer_unit_is_active_bounded(&run_dir, timer_cap) {
                match unlinkat(&dir_fd, "timer.unit", AtFlags::empty()) {
                    Ok(()) => removed_any = true,
                    Err(rustix::io::Errno::NOENT) => {}
                    Err(e) => return Err(format!("unlink timer.unit: {e}")),
                }
            }
        }
    }

    if removed_any {
        push_done_once(done_out, "stale_files");
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// OS Timer (`systemd-run --user`, full 36-char UUID per CONTRACTS.md §6.6 / #62)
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

/// Arm per-run OS timer (`afdesk-reconcile-<full 36-char UUID>`), passing absolute repo
/// working directory and `AGENT_FLOW_STATE_ROOT` so timer converges from `$HOME` (CONTRACTS.md §6.6).
/// True only when `<common>/agent-flow`, `.../runs`, and `.../runs/<run>` are ALL real
/// directories (no symlinks along the chain). Prevents guards/timers/sweep from writing
/// through a swapped runtime symlink.
fn run_dir_is_real_dir(common: &Path, run: &str) -> bool {
    let af_dir = common.join("agent-flow");
    let runs_dir = af_dir.join("runs");
    let run_dir = runs_dir.join(run);
    for p in [&af_dir, &runs_dir, &run_dir] {
        let Ok(m) = fs::symlink_metadata(p) else {
            return false;
        };
        if !m.file_type().is_dir() {
            return false;
        }
    }
    true
}

fn board_row_is_only_ledger_unreadable(row: &Value) -> bool {
    let Some(arr) = row.get("pending").and_then(Value::as_array) else {
        return false;
    };
    !arr.is_empty()
        && arr.iter().all(|v| {
            v.as_str() == Some("ledger_unreadable")
                || v.get("what").and_then(Value::as_str) == Some("ledger_unreadable")
        })
}

fn pending_items_only_ledger_unreadable(items: &[Value]) -> bool {
    !items.is_empty()
        && items.iter().all(|v| {
            v.as_str() == Some("ledger_unreadable")
                || v.get("what").and_then(Value::as_str) == Some("ledger_unreadable")
        })
}

pub fn arm_os_timer(leader: &Path, common: &Path, run: &str) -> bool {
    if seams::disabled("timer") {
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
        if !run_dir_is_real_dir(common, run) {
            return false;
        }
        let run_dir = common.join("agent-flow").join("runs").join(run);
        if timer_unit_is_active_bounded(&run_dir, Duration::from_millis(300)) {
            return true;
        }
        let unit = timer_unit_name(run);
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

        // Clear any previous failed state for this unit name before arming.
        let _ = control::run_systemctl_bounded(
            &[
                "--user",
                "reset-failed",
                &format!("{unit}.timer"),
                &format!("{unit}.service"),
            ],
            Duration::from_millis(200),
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
            &unit,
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
            .arg(&abs_exe)
            .args(["reconcile", "--run", run, "--rearm"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());

        let Ok(mut child) = cmd.spawn() else {
            return false;
        };
        let dl = Instant::now() + Duration::from_secs(2);
        let ok = loop {
            match child.try_wait() {
                Ok(Some(st)) => break st.success(),
                Ok(None) => {
                    if Instant::now() >= dl {
                        let _ = child.kill();
                        let _ = child.wait();
                        break false;
                    }
                    std::thread::sleep(Duration::from_millis(15));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break false;
                }
            }
        };
        if !ok {
            return false;
        }
        let tmp = run_dir.join(format!(".timer.unit.{}.tmp", std::process::id()));
        if fs::write(&tmp, format!("{unit}\n")).is_ok() {
            let _ = fs::rename(&tmp, run_dir.join("timer.unit"));
        }
        true
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = (leader, common, run);
        false
    }
}

/// Stop an active `.timer` unit (never stops a currently running `.service`) so convergence
/// cleanly clears `timer.unit` without leaving residue.
pub fn stop_os_timer(run_dir: &Path) {
    #[cfg(target_os = "linux")]
    {
        let Ok(bytes) = read_regular_file_limited(&run_dir.join("timer.unit"), 4096) else {
            return;
        };
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return;
        };
        let unit = text.trim();
        if unit.is_empty() || unit.starts_with('-') || unit.bytes().any(|b| b == 10 || b == 0) {
            return;
        }
        let timer_name = if unit.ends_with(".timer") {
            unit.to_owned()
        } else {
            format!("{unit}.timer")
        };
        let _ = control::run_systemctl_bounded(
            &["--user", "stop", &timer_name],
            Duration::from_millis(400),
        );
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = run_dir;
    }
}

// ---------------------------------------------------------------------------
// Run Guard Daemon (CONTRACTS.md §6.6)
// ---------------------------------------------------------------------------

fn open_run_guard_lock(run_dir: &Path) -> io::Result<File> {
    let dir_fd = open(
        run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let fd = openat(
        &dir_fd,
        "guard.lock",
        OFlags::RDWR | OFlags::CREATE | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )?;
    let st = fstat(&fd)?;
    if FileType::from_raw_mode(st.st_mode) != FileType::RegularFile {
        return Err(io::Error::other("guard.lock is not a regular file"));
    }
    Ok(File::from(fd))
}

fn write_guard_pid_atomic(run_dir: &Path) -> io::Result<()> {
    let pid = std::process::id();
    let start_time = af_sandbox::supervise::start_time_of(pid).unwrap_or(0);
    let meta = json!({
        "pid": pid,
        "start_time": start_time,
        "since_boottime_ns": boottime_ns(),
        "boot_id": current_boot_id(),
    });
    let tmp = run_dir.join(format!(".guard.pid.{pid}.tmp"));
    let mut f = File::create(&tmp)?;
    f.write_all(line(&meta).as_bytes())?;
    f.write_all(b"\n")?;
    let _ = f.sync_all();
    drop(f);
    fs::rename(&tmp, run_dir.join("guard.pid"))
}

fn remove_guard_pid_if_mine(run_dir: &Path) {
    let my_pid = std::process::id();
    let path = run_dir.join("guard.pid");
    if let Ok(bytes) = read_regular_file_limited(&path, 4096)
        && let Ok(meta) = serde_json::from_slice::<RunGuardPidMeta>(&bytes)
        && meta.pid == my_pid
    {
        let _ = fs::remove_file(&path);
    }
}

/// Kill an invalid guard holding `<run_dir>/guard.lock` if present (dead/stopped/in-scope/>=150s),
/// unless `AF_TEST_DISABLE=guard_validity` is active.
pub fn evict_invalid_guard_if_present(run_dir: &Path, deadline: Instant) -> bool {
    if seams::disabled("guard_validity") {
        return false;
    }
    let Ok(lock_file) = open_run_guard_lock(run_dir) else {
        return false;
    };
    match lock_file.try_lock() {
        Ok(()) => {
            drop(lock_file);
            false
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            if run_guard_is_valid(run_dir) {
                return false;
            }
            let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
            let killed = control::kill_lock_holder_on_file(&lock_file, kill_dl).unwrap_or(false);
            if killed {
                let _ = fs::remove_file(run_dir.join("guard.pid"));
            }
            killed
        }
        Err(_) => false,
    }
}

/// Ensure a valid detached run guard daemon is running for `run` (CONTRACTS.md §6.6).
/// Returns `true` if a valid guard is active (existing or freshly spawned).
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
    if !run_dir_is_real_dir(common, run) {
        return false;
    }
    let run_dir = common.join("agent-flow").join("runs").join(run);
    let Ok(lock_file) = open_run_guard_lock(&run_dir) else {
        return false;
    };
    match lock_file.try_lock() {
        Ok(()) => {
            drop(lock_file);
        }
        Err(std::fs::TryLockError::WouldBlock) => {
            if run_guard_is_valid(&run_dir) {
                return true;
            }
            if seams::disabled("guard_validity") {
                return true;
            }
            let kill_dl = deadline.min(Instant::now() + Duration::from_secs(2));
            let _ = control::kill_lock_holder_on_file(&lock_file, kill_dl);
            let _ = fs::remove_file(run_dir.join("guard.pid"));
            drop(lock_file);
        }
        Err(_) => return false,
    }
    if Instant::now() >= deadline {
        return false;
    }
    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let mut cmd = Command::new(exe);
    cmd.args(["reconcile", "--internal-guard", run])
        .current_dir(leader);
    if pass_spawner {
        let my_pid = std::process::id();
        let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(0);
        cmd.args([
            "--spawner-pid",
            &my_pid.to_string(),
            "--spawner-start",
            &my_start.to_string(),
        ]);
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

/// Called by `af abort` right before returning `Ok(..., 0)` (already converged):
/// signals the guard to wake & exit cleanly, removes `guard.pid` and `timer.unit`,
/// so immediate `p2_no_residue` checks see zero sidecar residue.
pub fn cleanup_recovery_actors_on_converged_abort(common: &Path, run: &str) {
    if !run_dir_is_real_dir(common, run) {
        return;
    }
    let run_dir = common.join("agent-flow").join("runs").join(run);
    stop_os_timer(&run_dir);
    let _ = fs::remove_file(run_dir.join("timer.unit"));
    if let Ok(bytes) = read_regular_file_limited(&run_dir.join("guard.pid"), 4096)
        && let Ok(meta) = serde_json::from_slice::<RunGuardPidMeta>(&bytes)
        && meta.start_time > 0
        && af_sandbox::still_running(meta.pid, meta.start_time)
    {
        #[cfg(target_os = "linux")]
        if let Some(pid) = rustix::process::Pid::from_raw(meta.pid as i32) {
            let _ = rustix::process::kill_process(pid, rustix::process::Signal::TERM);
        }
        let wait_dl = Instant::now() + Duration::from_millis(500);
        while Instant::now() < wait_dl && af_sandbox::still_running(meta.pid, meta.start_time) {
            std::thread::sleep(Duration::from_millis(15));
        }
    }
    if !run_guard_is_valid(&run_dir) {
        let _ = fs::remove_file(run_dir.join("guard.pid"));
        let _ = fs::remove_file(run_dir.join("guard.lock"));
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
    if principal::is_in_scope(Some(&w.common), Some(run)) {
        return Ok((line(&json!({"guard": "in_scope_exit"})), 0));
    }
    let run_dir = w.common.join("agent-flow").join("runs").join(run);
    if !run_dir.is_dir() {
        return Ok((line(&json!({"guard": "no_run_dir"})), 0));
    }
    let Ok(lock_file) = open_run_guard_lock(&run_dir) else {
        return Ok((line(&json!({"guard": "lock_open_failed"})), 0));
    };
    if lock_file.try_lock().is_err() {
        return Ok((line(&json!({"guard": "already_held"})), 0));
    }
    let _ = write_guard_pid_atomic(&run_dir);
    let _ = seams::fault("guard.started");

    let started = Instant::now();
    let converged;

    loop {
        let spawner_dead = spawner.is_none_or(|(pid, st)| !af_sandbox::still_running(pid, st));
        let pass_dl = Instant::now() + Duration::from_secs(12);
        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        let desired = reconcile_one_run(
            &w.leader,
            &w.common,
            run,
            false,
            pass_dl,
            true,
            &mut done_items,
            &mut pending_items,
        );
        let timer_cap = Duration::from_millis(200);
        let board_pending =
            board::pending_run_cleanups_ro_filtered(&w.leader, &w.common, Some(run), timer_cap);
        let has_remaining = !pending_items.is_empty()
            || board_pending
                .iter()
                .any(|row| row["pending"].as_array().is_some_and(|a| !a.is_empty()));
        let pass_converged = !has_remaining && desired != "unknown";

        if (spawner_dead || af_sandbox::interrupted()) && pass_converged {
            converged = true;
            let mut stale_done = Vec::new();
            let _ =
                cleanup_stale_files_in_run_dir(&w.common, run, timer_cap, true, &mut stale_done);
            break;
        }
        if started.elapsed() >= GUARD_MAX_LIFE {
            converged = pass_converged;
            if !converged {
                let _ = arm_os_timer(&w.leader, &w.common, run);
            }
            break;
        }
        let sleep_until = Instant::now() + GUARD_TICK;
        while Instant::now() < sleep_until {
            if af_sandbox::interrupted() {
                break;
            }
            if !spawner_dead && spawner.is_some_and(|(pid, st)| !af_sandbox::still_running(pid, st))
            {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    remove_guard_pid_if_mine(&run_dir);
    drop(lock_file);
    Ok((
        line(&json!({"guard": "exited", "run": run, "converged": converged})),
        0,
    ))
}

// ---------------------------------------------------------------------------
// Verb-entry sweep (CONTRACTS.md §6.6, 2s cap + handover to guard)
// ---------------------------------------------------------------------------

pub fn sweep_current_repo() {
    sweep_current_repo_capped(SWEEP_CAP);
}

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

pub fn sweep_repo_until(
    leader: &Path,
    common: &Path,
    exclude_run: Option<&str>,
    sweep_deadline: Instant,
) {
    if seams::disabled("sweep") {
        return;
    }
    if Instant::now() >= sweep_deadline {
        return;
    }
    if !seams::disabled("inleaf_no_sweep") && principal::is_in_scope(Some(common), None) {
        return;
    }

    // 1. Tombstoned requests (K7/K20 §3.5, §6.6).
    sweep_tombstoned_requests_until(leader, common, sweep_deadline, None);
    if Instant::now() >= sweep_deadline {
        handover_pending_runs(leader, common, exclude_run);
        return;
    }

    // 2. Runs with pending cleanup (K5 §6.6).
    let timer_cap = sweep_deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(150));
    let pending_runs = board::pending_run_cleanups_ro_filtered(leader, common, None, timer_cap);
    for row in pending_runs {
        let Some(rid) = row["run"].as_str() else {
            continue;
        };
        if exclude_run == Some(rid) {
            continue;
        }
        if !run_dir_is_real_dir(common, rid) {
            continue;
        }
        if board_row_is_only_ledger_unreadable(&row) {
            continue;
        }
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        // Evict invalid (stopped / in-scope / aged) guard FIRST so any run.lock it held is freed!
        let _ = evict_invalid_guard_if_present(&run_dir, sweep_deadline);

        if Instant::now() >= sweep_deadline {
            if !seams::disabled("sweep_handover") {
                let _ = ensure_run_guard(
                    leader,
                    common,
                    rid,
                    Instant::now() + Duration::from_secs(1),
                    false,
                );
            }
            continue;
        }

        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        let _ = reconcile_one_run(
            leader,
            common,
            rid,
            false,
            sweep_deadline,
            false,
            &mut done_items,
            &mut pending_items,
        );
        let rem_cap = sweep_deadline
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(100));
        let remaining_rows =
            board::pending_run_cleanups_ro_filtered(leader, common, Some(rid), rem_cap);
        let actionable_pending = (!pending_items.is_empty()
            && !pending_items_only_ledger_unreadable(&pending_items))
            || remaining_rows
                .iter()
                .any(|r| !board_row_is_only_ledger_unreadable(r));
        if actionable_pending && !seams::disabled("sweep_handover") {
            let _ = ensure_run_guard(
                leader,
                common,
                rid,
                Instant::now() + Duration::from_secs(1),
                false,
            );
        }
    }
}

fn handover_pending_runs(leader: &Path, common: &Path, exclude_run: Option<&str>) {
    if seams::disabled("sweep_handover") {
        return;
    }
    let pending_runs =
        board::pending_run_cleanups_ro_filtered(leader, common, None, Duration::from_millis(100));
    for row in pending_runs {
        let Some(rid) = row["run"].as_str() else {
            continue;
        };
        if exclude_run == Some(rid)
            || !run_dir_is_real_dir(common, rid)
            || board_row_is_only_ledger_unreadable(&row)
        {
            continue;
        }
        let _ = ensure_run_guard(
            leader,
            common,
            rid,
            Instant::now() + Duration::from_secs(1),
            false,
        );
    }
}

// ---------------------------------------------------------------------------
// Core per-run reconciliation (§6.1, §6.2, §6.3, §6.5)
// ---------------------------------------------------------------------------

fn kill_and_remove_leaf_locked(
    common: &Path,
    rid: &str,
    leaf: &af_sandbox::cgroup::Leaf,
    dl: Instant,
) -> Result<(), String> {
    let lname = leaf.name().to_owned();
    let populated = leaf.populated().unwrap_or(true);
    if populated {
        let wait_dl = dl.min(Instant::now() + STEP_KILL_WAIT);
        if !seams::disabled("cgroup_kill") {
            let _ = leaf.kill(wait_dl);
        }
        while leaf.populated().unwrap_or(true) {
            if Instant::now() >= wait_dl {
                return Err("leaf_still_populated".to_owned());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    }
    match leaf.remove() {
        Ok(true) => {
            let _ = scope::remove_receipt_checked(common, rid, &lname);
            Ok(())
        }
        Ok(false) => Err("leaf_rmdir_busy".to_owned()),
        Err(e) => Err(format!("leaf_rmdir:{e}")),
    }
}

fn run_has_any_receipts(common: &Path, rid: &str) -> bool {
    let scope_dir = common
        .join("agent-flow")
        .join("runs")
        .join(rid)
        .join("scope");
    fs::read_dir(scope_dir).ok().is_some_and(|it| {
        it.flatten()
            .any(|e| e.file_name().to_string_lossy().ends_with(".json"))
    })
}

fn run_has_any_verify_or_cache(common: &Path, rid: &str, pinned_sr: Option<&Path>) -> bool {
    scope::has_residual_verify_or_cache(common, rid, pinned_sr)
}

#[allow(clippy::too_many_arguments)]
fn reconcile_one_run(
    leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    dl: Instant,
    in_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) -> &'static str {
    let run_dir = common.join("agent-flow").join("runs").join(rid);
    let desired = {
        let d = board::run_desired_ro(common, rid);
        if d == "unknown" && fs::symlink_metadata(run_dir.join("abort.intent")).is_ok() {
            "aborted"
        } else {
            d
        }
    };

    let mut prelock_dead_leaves: Vec<String> = Vec::new();
    let mut prelock_frozen = false;
    if desired == "live"
        && let RunScopeLookup::Active { scope: ref sc, .. } = scope::lookup_run_scope(common, rid)
    {
        prelock_frozen = sc.frozen().unwrap_or(false);
        if let Ok(leaves) = sc.leaves() {
            for leaf in leaves {
                if !board::leaf_owner_alive_in_leaf_ro(common, rid, &leaf) {
                    prelock_dead_leaves.push(leaf.name().to_owned());
                }
            }
        }
    }

    if let Err((msg, _)) = seams::fault("reconcile.read") {
        push_pending_item(pending_out, "reconcile_read", msg);
        return desired;
    }

    match desired {
        "aborted" => {
            reconcile_aborted_run(leader, common, rid, dl, in_guard, done_out, pending_out);
            "aborted"
        }
        "done" => {
            reconcile_done_run(leader, common, rid, end_workers, dl, done_out, pending_out);
            "done"
        }
        "live" => {
            reconcile_live_run(
                common,
                rid,
                dl,
                prelock_frozen,
                &prelock_dead_leaves,
                done_out,
                pending_out,
            );
            "live"
        }
        _ => {
            push_pending_item(pending_out, "ledger_unreadable", "cannot_read_run_ledger");
            "unknown"
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn reconcile_aborted_run(
    leader: &Path,
    common: &Path,
    rid: &str,
    dl: Instant,
    in_guard: bool,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let run_dir = common.join("agent-flow").join("runs").join(rid);
    let run_fd = match open(
        &run_dir,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return,
        Err(e) => {
            push_pending_item(pending_out, "scope_error", format!("open_run_dir:{e}"));
            return;
        }
    };
    let dir = match RunDir::open(common, rid) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return,
        Err(e) => {
            push_pending_item(pending_out, "scope_error", format!("open_run:{e}"));
            return;
        }
    };

    // Step 0: if `abort.intent` exists, fsync run dir (§6.2 step 0).
    let has_intent_pre = dir.has_checked("abort.intent").unwrap_or(true);
    if has_intent_pre && !seams::disabled("intent_fsync") && fsync(&run_fd).is_err() {
        push_pending_item(pending_out, "intent_durability", "run_dir_fsync_failed");
    }

    // Step 1: lockless scope freeze + kill (§6.2 step 1; skipped when `pre_record_kill` disabled).
    let mut prelock_scope_empty = false;
    if !seams::disabled("pre_record_kill")
        && let RunScopeLookup::Active { scope: pre_sc, .. } = scope::lookup_run_scope(common, rid)
    {
        let _ = pre_sc.freeze_nowait();
        let populated_leaves: Vec<String> = pre_sc
            .leaves()
            .unwrap_or_default()
            .into_iter()
            .filter(|l| l.populated().unwrap_or(false))
            .map(|l| l.name().to_owned())
            .collect();
        let rem = dl.saturating_duration_since(Instant::now());
        let kill_dl = Instant::now() + rem.min(STEP_KILL_WAIT);
        let killed_ok = scope::kill_scope(&pre_sc, common, rid, kill_dl).unwrap_or(false);
        prelock_scope_empty = killed_ok || !pre_sc.populated().unwrap_or(true);
        if killed_ok {
            for lname in populated_leaves {
                push_done_once(done_out, format!("leaf:{lname}"));
            }
        }
        if let Err((msg, _)) = seams::fault("reconcile.killed") {
            push_pending_item(pending_out, "leaf:scope", msg);
            return;
        }
    }

    crate::managed::abort_stop(rid);

    // Step 2: acquire `run.lock` (5s + §6.5 holder kill + 5s, bounded by `dl`).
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
            return;
        }
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return;
        }
    };

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);

    let mut promoted_or_ended = true;
    let mut intent_still_pending = false;
    let mut ledger_records: Vec<Record> = Vec::new();
    let mut switched_to_done_with_intent = false;

    let not_regular = match dir.ledger_not_regular() {
        Ok(v) => v,
        Err(e) => {
            let rem = dl.saturating_duration_since(Instant::now());
            let (_, leaf_items) = scope::confirm_empty_under_lock(
                &scope_lookup,
                common,
                rid,
                Instant::now() + rem.min(STEP_KILL_WAIT),
            );
            drop(lock);
            push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
            for item in leaf_items {
                push_pending_item(pending_out, item, "scope_still_populated");
            }
            return;
        }
    };

    let freeze_dl = dl.min(Instant::now() + STEP_FREEZE_WAIT);
    if let Some(kind) = not_regular {
        let has_marker = dir.has_checked("aborted.json").unwrap_or(false);
        let has_intent = dir.has_checked("abort.intent").unwrap_or(false);
        if !has_marker && has_intent {
            if in_guard && let Err((msg, _)) = seams::fault("guard.promoting") {
                drop(lock);
                push_pending_item(pending_out, "promote", msg);
                return;
            }
            match scope::confirm_frozen_for_abort(&scope_lookup, common, rid, freeze_dl) {
                Ok(true) => {
                    let marker = json!({
                        "schema": 1,
                        "run": rid,
                        "aborted_at": crate::now_rfc3339(),
                        "ledger": {
                            "last_valid_hash": Value::Null,
                            "valid_records": 0,
                            "kind": "corrupt",
                            "archive": Value::Null,
                            "sealed": Value::Null,
                            "unreadable": kind,
                        }
                    });
                    if dir
                        .write_sidecar(&lock, "aborted.json", line(&marker).as_bytes())
                        .is_ok()
                    {
                        push_done_once(done_out, "promote");
                        let _ = seams::fault("reconcile.promoted");
                    } else {
                        promoted_or_ended = false;
                        intent_still_pending = true;
                        push_pending_item(pending_out, "promote", "write_aborted_marker_failed");
                    }
                }
                _ => {
                    promoted_or_ended = false;
                    intent_still_pending = true;
                    push_pending_item(pending_out, "promote", "freeze_unconfirmed");
                }
            }
        }
    } else {
        match dir.read_ledger() {
            Err(e) => {
                let rem = dl.saturating_duration_since(Instant::now());
                let (_, leaf_items) = scope::confirm_empty_under_lock(
                    &scope_lookup,
                    common,
                    rid,
                    Instant::now() + rem.min(STEP_KILL_WAIT),
                );
                drop(lock);
                push_pending_item(pending_out, "ledger_unreadable", format!("{e}"));
                for item in leaf_items {
                    push_pending_item(pending_out, item, "scope_still_populated");
                }
                return;
            }
            Ok(bytes) => {
                let read = af_core::read(&bytes, rid);
                if read.error.is_some() {
                    let has_intent = dir.has_checked("abort.intent").unwrap_or(true);
                    let has_marker = dir.has_checked("aborted.json").unwrap_or(false);
                    if has_intent && !has_marker {
                        if in_guard && let Err((msg, _)) = seams::fault("guard.promoting") {
                            drop(lock);
                            push_pending_item(pending_out, "promote", msg);
                            return;
                        }
                        match scope::confirm_frozen_for_abort(&scope_lookup, common, rid, freeze_dl)
                        {
                            Ok(true) => {
                                if lifecycle::seal_and_write_corrupt_aborted_marker(
                                    common, rid, &dir, &lock, &bytes, &read,
                                )
                                .is_ok()
                                {
                                    push_done_once(done_out, "promote");
                                    let _ = seams::fault("reconcile.promoted");
                                } else {
                                    promoted_or_ended = false;
                                    intent_still_pending = true;
                                    push_pending_item(
                                        pending_out,
                                        "promote",
                                        "seal_corrupt_marker_failed",
                                    );
                                }
                            }
                            _ => {
                                promoted_or_ended = false;
                                intent_still_pending = true;
                                push_pending_item(pending_out, "promote", "freeze_unconfirmed");
                            }
                        }
                    }
                } else {
                    let has_done = read
                        .ledger
                        .records
                        .iter()
                        .any(|r| matches!(r.payload, Payload::RunDone(_)));
                    let has_aborted = read
                        .ledger
                        .records
                        .iter()
                        .any(|r| matches!(r.payload, Payload::RunAborted(_)));
                    let has_marker = dir.has_checked("aborted.json").unwrap_or(false);
                    let has_intent = dir.has_checked("abort.intent").unwrap_or(false);

                    if has_done && !has_aborted {
                        switched_to_done_with_intent = true;
                    } else if has_intent && !has_aborted && !has_marker {
                        if in_guard && let Err((msg, _)) = seams::fault("guard.promoting") {
                            drop(lock);
                            push_pending_item(pending_out, "promote", msg);
                            return;
                        }
                        let princ =
                            principal::of_run_scoped(Some(common), Some(rid), &read.ledger.records);
                        match scope::promote_intent_locked(
                            &dir,
                            rid,
                            &lock,
                            &read,
                            princ,
                            &scope_lookup,
                            freeze_dl,
                        ) {
                            Ok(true) => {
                                push_done_once(done_out, "promote");
                                let _ = seams::fault("reconcile.promoted");
                            }
                            Ok(false) => {
                                promoted_or_ended = false;
                                intent_still_pending = true;
                                push_pending_item(pending_out, "promote", "freeze_unconfirmed");
                            }
                            Err((why, _)) => {
                                promoted_or_ended = false;
                                intent_still_pending = true;
                                push_pending_item(pending_out, "promote", why);
                            }
                        }
                    }
                    ledger_records = read.ledger.records;
                }
            }
        }
    }

    if switched_to_done_with_intent {
        drop(lock);
        reconcile_done_run(leader, common, rid, true, dl, done_out, pending_out);
        return;
    }

    // Step 2(b): confirm `populated 0` strictly under `run.lock` (§6.2 step 2(b)).
    let rem = dl.saturating_duration_since(Instant::now());
    let (empty_ok, leaf_items) = scope::confirm_empty_under_lock(
        &scope_lookup,
        common,
        rid,
        Instant::now() + rem.min(STEP_KILL_WAIT),
    );
    if empty_ok {
        if matches!(scope_lookup, RunScopeLookup::Active { .. })
            && !seams::disabled("empty_under_lock")
        {
            let _ = seams::fault("reconcile.emptied");
        }
    } else {
        for item in leaf_items {
            push_pending_item(pending_out, item, "scope_still_populated");
        }
    }

    // Step 2(c): release claim under lock.
    if promoted_or_ended && empty_ok && claim::exists(leader, rid) {
        match claim::release(leader, rid) {
            Ok(_) => {
                push_done_once(done_out, "claim");
                let _ = seams::fault("reconcile.claim");
            }
            Err(e) => {
                push_pending_item(pending_out, "claim", format!("{e}"));
            }
        }
    }

    let mut budget_orphans_ok = true;
    if promoted_or_ended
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

    // Steps 3–7 run STRICTLY ONLY AFTER Step 2(b) confirmed empty under lock!
    if promoted_or_ended && empty_ok && budget_orphans_ok && !intent_still_pending {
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

        if journal::exists(common, rid) {
            if journal::close_committed(common, rid).is_ok() {
                push_done_once(done_out, "start_journal");
            } else {
                push_pending_item(pending_out, "start_journal", "close_committed_failed");
            }
        }

        let grade_a_empty = !matches!(scope_lookup, RunScopeLookup::Unscoped);
        let _ = cleanup_index_lock_3cond(
            common,
            rid,
            &ledger_records,
            grade_a_empty,
            done_out,
            pending_out,
        );
        let _ = seams::fault("reconcile.residue");

        if let RunScopeLookup::Active { scope: sc, .. } = &scope_lookup {
            match sc.remove() {
                Ok(true) => {
                    push_done_once(done_out, "rmdir");
                    let _ = seams::fault("reconcile.rmdir");
                }
                Ok(false) => {
                    push_pending_item(pending_out, "rmdir", "scope_rmdir_busy");
                }
                Err(e) => {
                    push_pending_item(pending_out, "rmdir", format!("{e}"));
                }
            }
        }
    }

    let timer_cap = dl
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(300));
    let stop_timer = pending_out.is_empty() && promoted_or_ended && empty_ok;
    if let Err(e) = cleanup_stale_files_in_run_dir(common, rid, timer_cap, stop_timer, done_out) {
        push_pending_item(pending_out, "stale_files", e);
    }
}

#[allow(clippy::too_many_arguments)]
fn reconcile_done_run(
    _leader: &Path,
    common: &Path,
    rid: &str,
    end_workers: bool,
    dl: Instant,
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let run_dir = common.join("agent-flow").join("runs").join(rid);
    let Ok(dir) = RunDir::open(common, rid) else {
        return;
    };
    let lock_wait = dl
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    let lock = match dir.lock_timeout_or_kill_holder(lock_wait, dl) {
        Ok(l) => l,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            push_pending_item(pending_out, "lock_holder", "run_lock_held");
            return;
        }
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return;
        }
    };

    if !seams::disabled("relock_recheck") {
        let recheck = board::run_desired_ro(common, rid);
        if recheck != "done" {
            return;
        }
    }

    let has_intent = dir.has_checked("abort.intent").unwrap_or(false);
    let force_done_cleanup = has_intent || end_workers;

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);
    let mut scope_emptied = false;

    match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            if sc.frozen().unwrap_or(false) {
                match sc.thaw() {
                    Ok(()) => push_done_once(done_out, "thaw"),
                    Err(e) => push_pending_item(pending_out, "thaw", format!("{e}")),
                }
            }
            let leaves = sc.leaves().unwrap_or_default();
            let mut all_leaves_gone = true;
            for leaf in leaves {
                let lname = leaf.name().to_owned();
                let owner_alive = board::leaf_owner_alive_in_leaf_ro(common, rid, &leaf);
                let is_aux = board::is_aux_leaf(&lname);
                let should_end = force_done_cleanup || is_aux || !owner_alive;
                if should_end {
                    match kill_and_remove_leaf_locked(common, rid, &leaf, dl) {
                        Ok(()) => push_done_once(done_out, format!("leaf:{lname}")),
                        Err(why) => {
                            all_leaves_gone = false;
                            push_pending_item(pending_out, format!("leaf:{lname}"), why);
                        }
                    }
                } else {
                    all_leaves_gone = false;
                }
            }
            if force_done_cleanup && all_leaves_gone {
                if !sc.populated().unwrap_or(true) {
                    match sc.remove() {
                        Ok(true) => {
                            scope_emptied = true;
                            push_done_once(done_out, "rmdir");
                        }
                        Ok(false) => push_pending_item(pending_out, "rmdir", "scope_rmdir_busy"),
                        Err(e) => push_pending_item(pending_out, "rmdir", format!("{e}")),
                    }
                } else {
                    push_pending_item(pending_out, "rmdir", "scope_still_populated");
                }
            }
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {
            scope_emptied = true;
        }
        RunScopeLookup::Error(why) => {
            push_pending_item(pending_out, "scope_error", why.clone());
        }
    }

    let recs = read_run_ledger_checked(common, rid)
        .ok()
        .flatten()
        .map(|b| af_core::ledger::read(&b, rid).ledger.records)
        .unwrap_or_default();
    drop(lock);

    if force_done_cleanup && scope_emptied {
        let mut cleanup_ok = true;
        let had_receipts = run_has_any_receipts(common, rid);
        if let Err(e) = scope::remove_all_receipts_checked(common, rid) {
            cleanup_ok = false;
            push_pending_item(pending_out, "receipt", format!("{e}"));
        } else if had_receipts {
            push_done_once(done_out, "receipt");
        }

        let had_verify = run_has_any_verify_or_cache(common, rid, pinned_sr.as_deref());
        if let Err(e) =
            scope::remove_run_verify_and_caches(common, rid, pinned_sr.as_deref(), &recs)
        {
            cleanup_ok = false;
            push_pending_item(pending_out, "verify_dir", format!("{e}"));
        } else if had_verify {
            push_done_once(done_out, "verify_dir");
        }

        if journal::exists(common, rid) {
            if journal::close_committed(common, rid).is_ok() {
                push_done_once(done_out, "start_journal");
            } else {
                cleanup_ok = false;
                push_pending_item(pending_out, "start_journal", "close_committed_failed");
            }
        }

        let grade_a_empty = !matches!(scope_lookup, RunScopeLookup::Unscoped);
        if !cleanup_index_lock_3cond(common, rid, &recs, grade_a_empty, done_out, pending_out) {
            cleanup_ok = false;
        }

        let timer_cap = dl
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(300));
        if let Err(e) = cleanup_stale_files_in_run_dir(common, rid, timer_cap, cleanup_ok, done_out)
        {
            cleanup_ok = false;
            push_pending_item(pending_out, "stale_files", e);
        }

        if cleanup_ok && has_intent {
            match fs::remove_file(run_dir.join("abort.intent")) {
                Ok(()) => push_done_once(done_out, "abort_intent"),
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => push_pending_item(pending_out, "abort_intent", format!("{e}")),
            }
        }
    } else {
        let timer_cap = dl
            .saturating_duration_since(Instant::now())
            .min(Duration::from_millis(300));
        if let Err(e) = cleanup_stale_files_in_run_dir(common, rid, timer_cap, false, done_out) {
            push_pending_item(pending_out, "stale_files", e);
        }
    }
}

fn reconcile_live_run(
    common: &Path,
    rid: &str,
    dl: Instant,
    prelock_frozen: bool,
    prelock_dead_leaves: &[String],
    done_out: &mut Vec<String>,
    pending_out: &mut Vec<Value>,
) {
    let Ok(dir) = RunDir::open(common, rid) else {
        return;
    };
    let lock_wait = dl
        .saturating_duration_since(Instant::now())
        .min(STEP_LOCK_WAIT);
    let lock = match dir.lock_timeout_or_kill_holder(lock_wait, dl) {
        Ok(l) => l,
        Err(e) if e.kind() == io::ErrorKind::TimedOut => {
            push_pending_item(pending_out, "lock_holder", "run_lock_held");
            return;
        }
        Err(e) => {
            push_pending_item(pending_out, "lock_holder", format!("run_lock:{e}"));
            return;
        }
    };

    let recheck_enabled = !seams::disabled("relock_recheck");
    if recheck_enabled {
        let recheck = board::run_desired_ro(common, rid);
        if recheck != "live" {
            return;
        }
    }

    let scope_lookup = scope::lookup_run_scope(common, rid);
    let pinned_sr = scope_lookup.pinned_state_root().map(Path::to_path_buf);
    let mut removed_dead_aux = false;
    let mut any_live_aux_remaining = false;

    match &scope_lookup {
        RunScopeLookup::Active { scope: sc, .. } => {
            let is_frozen = if recheck_enabled {
                sc.frozen().unwrap_or(false)
            } else {
                prelock_frozen || sc.frozen().unwrap_or(false)
            };
            if is_frozen {
                match sc.thaw() {
                    Ok(()) => push_done_once(done_out, "thaw"),
                    Err(e) => push_pending_item(pending_out, "thaw", format!("{e}")),
                }
            }
            for leaf in sc.leaves().unwrap_or_default() {
                let lname = leaf.name().to_owned();
                let is_aux = board::is_aux_leaf(&lname);
                let should_kill = if recheck_enabled {
                    !board::leaf_owner_alive_in_leaf_ro(common, rid, &leaf)
                } else {
                    prelock_dead_leaves.iter().any(|n| n == &lname)
                };
                if should_kill {
                    match kill_and_remove_leaf_locked(common, rid, &leaf, dl) {
                        Ok(()) => {
                            push_done_once(done_out, format!("leaf:{lname}"));
                            if is_aux {
                                removed_dead_aux = true;
                            }
                        }
                        Err(why) => {
                            if is_aux {
                                any_live_aux_remaining = true;
                            }
                            push_pending_item(pending_out, format!("leaf:{lname}"), why);
                        }
                    }
                } else if is_aux {
                    any_live_aux_remaining = true;
                }
            }
        }
        RunScopeLookup::NoActiveScope { .. } | RunScopeLookup::Unscoped => {}
        RunScopeLookup::Error(why) => {
            push_pending_item(pending_out, "scope_error", why.clone());
        }
    }

    let recs = if removed_dead_aux && !any_live_aux_remaining {
        read_run_ledger_checked(common, rid)
            .ok()
            .flatten()
            .map(|b| af_core::ledger::read(&b, rid).ledger.records)
            .unwrap_or_default()
    } else {
        Vec::new()
    };
    drop(lock);

    if removed_dead_aux && !any_live_aux_remaining {
        let had_verify = run_has_any_verify_or_cache(common, rid, pinned_sr.as_deref());
        if scope::remove_run_verify_and_caches(common, rid, pinned_sr.as_deref(), &recs).is_ok()
            && had_verify
        {
            push_done_once(done_out, "verify_dir");
        }
    }
}

// ---------------------------------------------------------------------------
// CLI entrypoint (`af reconcile`)
// ---------------------------------------------------------------------------

pub fn run_cmd(args: &[String]) -> Outcome {
    let mut target_run: Option<String> = None;
    let mut all = false;
    let mut timeout_s: u64 = 30;
    let mut end_workers = false;
    let mut rearm = false;
    let mut internal_guard: Option<String> = None;
    let mut spawner_pid: Option<u32> = None;
    let mut spawner_start: Option<u64> = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--all" => all = true,
            "--end-workers" => end_workers = true,
            "--rearm" => rearm = true,
            "--internal-guard" => {
                i += 1;
                let Some(id) = args.get(i) else {
                    return Err((
                        "invalid_args: --internal-guard requires a run id".to_owned(),
                        2,
                    ));
                };
                let Some(canon) = canonicalize_uuid(id) else {
                    return Err((format!("invalid_args: invalid run id {id:?}"), 2));
                };
                internal_guard = Some(canon);
            }
            "--spawner-pid" => {
                i += 1;
                spawner_pid = args.get(i).and_then(|s| s.parse::<u32>().ok());
            }
            "--spawner-start" => {
                i += 1;
                spawner_start = args.get(i).and_then(|s| s.parse::<u64>().ok());
            }
            "--run" => {
                i += 1;
                let Some(id) = args.get(i) else {
                    return Err(("invalid_args: --run requires a run id".to_owned(), 2));
                };
                let Some(canon) = canonicalize_uuid(id) else {
                    return Err((format!("invalid_args: invalid run id {id:?}"), 2));
                };
                target_run = Some(canon);
            }
            "--timeout" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    return Err(("invalid_args: --timeout requires seconds".to_owned(), 2));
                };
                timeout_s = val
                    .parse::<u64>()
                    .map_err(|_| (format!("invalid_args: invalid --timeout {val:?}"), 2))?;
            }
            other => {
                return Err((format!("invalid_args: unknown reconcile flag {other:?}"), 2));
            }
        }
        i += 1;
    }

    if let Some(guard_run) = internal_guard {
        let spawner = match (spawner_pid, spawner_start) {
            (Some(p), Some(s)) if s > 0 => Some((p, s)),
            _ => None,
        };
        return run_internal_guard(&guard_run, spawner);
    }

    if target_run.is_some() && all {
        return Err((
            "invalid_args: --run and --all are mutually exclusive".to_owned(),
            2,
        ));
    }
    if target_run.is_none() && !all {
        return Err((
            "invalid_args: reconcile requires --run <id> or --all".to_owned(),
            2,
        ));
    }

    let w = lifecycle::here()?;
    if principal::is_in_scope(Some(&w.common), target_run.as_deref()) {
        return Err((
            "in_scope: af reconcile must be run outside any run, role, or start scope".to_owned(),
            2,
        ));
    }

    let dl = Instant::now() + Duration::from_secs(timeout_s.max(1));
    let runs_dir = w.common.join("agent-flow").join("runs");

    let ctl = match control::read(&w.common) {
        Ok(c) => c,
        Err(_) if target_run.is_some() && seams::fault_fail("ledger.corrupt_on_read") => None,
        Err(e) => return Err((format!("reconcile: control ledger error: {e}"), 1)),
    };

    let mut done_items: Vec<String> = Vec::new();
    let mut pending_items: Vec<Value> = Vec::new();

    if let Some(ref rid) = target_run {
        if let Some(ref c) = ctl
            && let Some(req) = c.request_for_run(rid)
            && c.cancelled_by_id.contains_key(&req.request_id)
            && !control::ledger_exists(&w.common, &req.run)
        {
            let rem = cleanup_tombstoned_request(
                &w.leader,
                &w.common,
                req,
                dl,
                HolderKillPolicy::AfterOwnerAge,
            );
            if rem.is_empty() {
                push_done_once(&mut done_items, "request_cleanup");
            } else {
                for what in rem {
                    push_pending_item(&mut pending_items, what, "request_cleanup_pending");
                }
            }
        }
    } else {
        sweep_tombstoned_requests_until(&w.leader, &w.common, dl, None);
    }

    let mut run_ids = Vec::new();
    if let Some(ref rid) = target_run {
        if fs::symlink_metadata(runs_dir.join(rid)).is_ok() {
            run_ids.push(rid.clone());
        }
    } else if let Ok(entries) = fs::read_dir(&runs_dir) {
        let mut names: Vec<String> = entries
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .filter(|n| runsel::is_uuidv7(n))
            .collect();
        names.sort();
        run_ids = names;
    }

    let mut last_desired = "all";
    let mut unconverged_runs: Vec<String> = Vec::new();
    for rid in &run_ids {
        if Instant::now() >= dl {
            push_pending_item(&mut pending_items, format!("run:{rid}"), "timeout");
            unconverged_runs.push(rid.clone());
            break;
        }
        let before_pending = pending_items.len();
        last_desired = reconcile_one_run(
            &w.leader,
            &w.common,
            rid,
            end_workers,
            dl,
            false,
            &mut done_items,
            &mut pending_items,
        );
        if pending_items.len() > before_pending {
            unconverged_runs.push(rid.clone());
        }
    }

    let timer_cap = dl
        .saturating_duration_since(Instant::now())
        .min(Duration::from_millis(250));
    let board_pending = board::pending_run_cleanups_ro_filtered(
        &w.leader,
        &w.common,
        target_run.as_deref(),
        timer_cap,
    );
    for entry in board_pending {
        let Some(rid) = entry["run"].as_str() else {
            continue;
        };
        if let Some(arr) = entry["pending"].as_array() {
            for p_what in arr.iter().filter_map(Value::as_str) {
                if !pending_items
                    .iter()
                    .any(|v| v["what"].as_str() == Some(p_what))
                {
                    push_pending_item(
                        &mut pending_items,
                        p_what,
                        format!("remaining_on_run:{rid}"),
                    );
                }
                if !unconverged_runs.iter().any(|r| r == rid) {
                    unconverged_runs.push(rid.to_owned());
                }
            }
        }
    }

    let req_pending = match pending_request_cleanups(&w.common) {
        Ok(items) => items,
        Err(_) if target_run.is_some() && seams::fault_fail("ledger.corrupt_on_read") => Vec::new(),
        Err(e) => return Err((format!("reconcile: control ledger error: {e}"), 1)),
    };
    for entry in req_pending {
        let req_id = entry["request_id"].as_str().unwrap_or("");
        if let Some(ref rid) = target_run {
            let matches_run = ctl
                .as_ref()
                .and_then(|c| c.request(req_id))
                .is_some_and(|r| r.run == *rid);
            if !matches_run {
                continue;
            }
        }
        if let Some(arr) = entry["pending"].as_array() {
            for p_what in arr.iter().filter_map(Value::as_str) {
                push_pending_item(
                    &mut pending_items,
                    p_what,
                    format!("remaining_on_request:{req_id}"),
                );
            }
        }
    }

    if rearm {
        if pending_items.is_empty() {
            bump_rearm_counter(&w.common, target_run.as_deref(), true);
        } else {
            let count = bump_rearm_counter(&w.common, target_run.as_deref(), false);
            if count > REARM_CAP {
                push_pending_item(
                    &mut pending_items,
                    "rearm_cap",
                    format!("reconcile --rearm exceeded {REARM_CAP} attempts"),
                );
            } else if let Some(ref rid) = target_run {
                let _ = arm_os_timer(&w.leader, &w.common, rid);
            } else {
                for rid in &unconverged_runs {
                    let _ = arm_os_timer(&w.leader, &w.common, rid);
                }
            }
        }
    }

    let converged = pending_items.is_empty();
    let run_field = target_run.as_deref().unwrap_or("all");
    let desired_field = if target_run.is_some() {
        last_desired
    } else {
        "all"
    };
    let body = json!({
        "run": run_field,
        "desired": desired_field,
        "done": done_items,
        "pending": pending_items,
        "converged": converged,
    });
    let code = if converged { 0 } else { 4 };
    Ok((line(&body), code))
}

#[cfg(test)]
mod k5_reconcile_unit_tests {
    use super::*;

    #[test]
    fn cmdline_and_environ_match_git_dir_and_worktree() {
        let ws = Path::new("/tmp/repo/wt-1");
        let gd = Path::new("/tmp/repo/.git/worktrees/wt-1");
        assert!(cmdline_references_git_paths(
            &["git", "--git-dir=/tmp/repo/.git/worktrees/wt-1", "status"],
            Some(Path::new("/tmp")),
            ws,
            gd,
            ws,
            gd,
        ));
        assert!(cmdline_references_git_paths(
            &["git", "-C", "/tmp/repo/wt-1", "status"],
            Some(Path::new("/tmp")),
            ws,
            gd,
            ws,
            gd,
        ));
        assert!(environ_references_git_paths(
            &["PATH=/usr/bin", "GIT_DIR=/tmp/repo/.git/worktrees/wt-1"],
            Some(Path::new("/tmp")),
            ws,
            gd,
            ws,
            gd,
        ));
        assert!(!cmdline_references_git_paths(
            &["git", "-C", "/tmp/other-repo", "status"],
            Some(Path::new("/tmp")),
            ws,
            gd,
            ws,
            gd,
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
    }

    #[test]
    fn intent_tmp_owner_dead_checks_pid_and_start_time() {
        let my_pid = std::process::id();
        let my_start = af_sandbox::supervise::start_time_of(my_pid).unwrap_or(1);
        assert!(!intent_tmp_owner_dead(&format!(
            "abort.intent.{my_pid}.{my_start}.tmp"
        )));
        assert!(intent_tmp_owner_dead(&format!(
            "abort.intent.{my_pid}.99999999999999.tmp"
        )));
        assert!(intent_tmp_owner_dead("abort.intent.4194300.12345.tmp"));
    }
}
