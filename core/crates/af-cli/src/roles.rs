//! Role scopes (`role-pm-*`, `role-orchestrator-*`), single-session gating, and cleanup.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_sandbox::cgroup::{self, InitError, Leaf, Root, Scope};
use af_sandbox::supervise::{
    LeafAdmission, LeafCleanupStatus, Limits, PostCleanupReason, ProcessIdentity, StdioMode,
    run_admitted_in_leaf,
};
use rustix::fs::{AtFlags, Dir, Mode, OFlags, fstat, fsync, open, openat, renameat, unlinkat};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{HolderKillPolicy, LockError, TimedLock};
use crate::principal;
use crate::scope::{
    self, CLEANUP_LOCK_TIMEOUT, GATE_LOCK_TIMEOUT, JOIN_CONFIRM_TIMEOUT, KILL_TIMEOUT,
    LIVE_SUPERVISOR_WAIT, MAX_SMALL_FILE_BYTES, PIPE_OUTPUT_LIMIT, ProcessStamp, StatusTarget,
    WORKER_RUN_TIMEOUT,
};
use crate::seams;

/// Schema version for role leaf receipt files.
pub const ROLE_RECEIPT_SCHEMA: u32 = 1;

/// Options parsed for `af scope exec --role pm|orchestrator`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RoleExecOpts {
    pub role: String,
    pub project: String,
    pub stdio: StdioMode,
    pub status: Option<StatusTarget>,
    pub cwd: Option<PathBuf>,
    pub argv: Vec<String>,
}

/// Receipt persisted under `<state>/scopes/role-<role>-<project>/<leaf>.json`.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoleReceipt {
    pub schema: u32,
    pub state: String,
    pub role: String,
    pub project: String,
    pub scope_dir: String,
    pub leaf: String,
    pub supervisor: ProcessStamp,
    pub boot_id: String,
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child: Option<ProcessStamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub child_pgid: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub argv0: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub common: Option<PathBuf>,
}

fn valid_role_name(s: &str) -> bool {
    matches!(s, "pm" | "orchestrator")
}

fn valid_project_id(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn split_flag<'a>(arg: &'a str, rest: &[&'a str], idx: &mut usize) -> Option<(&'a str, &'a str)> {
    if let Some((flag, val)) = arg.split_once('=') {
        return Some((flag, val));
    }
    let val = *rest.get(*idx + 1)?;
    *idx += 1;
    Some((arg, val))
}

pub(crate) fn parse_exec_role(rest: &[&str]) -> Option<RoleExecOpts> {
    let mut role: Option<String> = None;
    let mut project: Option<String> = None;
    let mut stdio: Option<StdioMode> = None;
    let mut status: Option<StatusTarget> = None;
    let mut cwd: Option<PathBuf> = None;
    let mut i = 0;
    let mut dash_dash = None;
    while i < rest.len() {
        let arg = rest[i];
        if arg == "--" {
            dash_dash = Some(i + 1);
            break;
        }
        let (flag, val) = split_flag(arg, rest, &mut i)?;
        match flag {
            "--role" => {
                if role.is_some() || !valid_role_name(val) {
                    return None;
                }
                role = Some(val.to_owned());
            }
            "--project" => {
                if project.is_some() || !valid_project_id(val) {
                    return None;
                }
                project = Some(val.to_owned());
            }
            "--stdio" => {
                if stdio.is_some() {
                    return None;
                }
                stdio = match val {
                    "inherit" => Some(StdioMode::Inherit),
                    "pipe" => Some(StdioMode::Pipe),
                    _ => return None,
                };
            }
            "--status-fd" => {
                if status.is_some() {
                    return None;
                }
                let fd: u32 = val.parse().ok()?;
                status = Some(StatusTarget::Fd(fd));
            }
            "--status-file" => {
                if status.is_some() || val.is_empty() {
                    return None;
                }
                status = Some(StatusTarget::File(PathBuf::from(val)));
            }
            "--cwd" => {
                if cwd.is_some() || val.is_empty() {
                    return None;
                }
                cwd = Some(PathBuf::from(val));
            }
            _ => return None,
        }
        i += 1;
    }
    let argv_start = dash_dash?;
    let argv: Vec<String> = rest[argv_start..].iter().map(|s| (*s).to_owned()).collect();
    if argv.is_empty() {
        return None;
    }
    Some(RoleExecOpts {
        role: role?,
        project: project?,
        stdio: stdio.unwrap_or(StdioMode::Inherit),
        status,
        cwd,
        argv,
    })
}

pub(crate) fn parse_end_role(rest: &[&str]) -> Option<(String, String)> {
    let mut role: Option<String> = None;
    let mut project: Option<String> = None;
    let mut i = 0;
    while i < rest.len() {
        let arg = rest[i];
        let (flag, val) = split_flag(arg, rest, &mut i)?;
        match flag {
            "--role" => {
                if role.is_some() || !valid_role_name(val) {
                    return None;
                }
                role = Some(val.to_owned());
            }
            "--project" => {
                if project.is_some() || !valid_project_id(val) {
                    return None;
                }
                project = Some(val.to_owned());
            }
            _ => return None,
        }
        i += 1;
    }
    Some((role?, project?))
}

fn line(value: &Value) -> String {
    format!("{value}\n")
}

fn role_dir_name(role: &str, project: &str) -> String {
    format!("role-{role}-{project}")
}

fn role_receipts_dir(state: &Path, role: &str, project: &str) -> PathBuf {
    state.join("scopes").join(role_dir_name(role, project))
}

fn role_lock_path(state: &Path, project: &str, common: Option<&Path>) -> PathBuf {
    if project != "global"
        && let Some(cm) = common
    {
        return crate::control::control_lock_path(cm);
    }
    state.join("control.lock")
}

fn resolve_role_lock_common(
    state: &Path,
    role: &str,
    project: &str,
    explicit: Option<&Path>,
) -> Option<PathBuf> {
    if project == "global" {
        return None;
    }
    if let Some(cm) = explicit {
        return Some(cm.to_path_buf());
    }
    for entry in read_role_receipts(state, role, project) {
        if let Some(rec) = entry.receipt
            && let Some(cm) = rec.common
        {
            return Some(cm);
        }
    }
    current_repo_common_canon(project, None)
}

fn resolve_state_root() -> Result<PathBuf, (String, u8)> {
    let env = af_install::state_root::Env::from_process();
    af_install::state_root::state_root(&env)
        .map_err(|e| (format!("no_scope: cannot resolve state_root: {e}"), 78))
}

fn ensure_dir_chain(path: &Path) -> io::Result<()> {
    fs::create_dir_all(path)?;
    let fd = open(path, scope::dir_nofollow_flags(), Mode::empty()).map_err(io::Error::from)?;
    drop(fd);
    Ok(())
}

struct RoleReceiptEntry {
    leaf: String,
    receipt: Option<RoleReceipt>,
}

fn read_small_json_at<T: for<'de> Deserialize<'de>>(
    dir_fd: &rustix::fd::OwnedFd,
    file_name: &str,
) -> Option<T> {
    let fd = openat(
        dir_fd,
        file_name,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(fd);
    let meta = file.metadata().ok()?;
    if !meta.file_type().is_file() || meta.len() > MAX_SMALL_FILE_BYTES {
        return None;
    }
    let mut buf = Vec::with_capacity(meta.len() as usize);
    if (&file)
        .take(MAX_SMALL_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .is_err()
    {
        return None;
    }
    serde_json::from_slice(&buf).ok()
}

fn read_role_receipts(state: &Path, role: &str, project: &str) -> Vec<RoleReceiptEntry> {
    let dir_path = role_receipts_dir(state, role, project);
    let Ok(dir_fd) = open(&dir_path, scope::dir_nofollow_flags(), Mode::empty()) else {
        return Vec::new();
    };
    let Ok(iter) = Dir::read_from(&dir_fd) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in iter.flatten() {
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if name.starts_with('.') {
            continue;
        }
        let Some(leaf) = name.strip_suffix(".json") else {
            continue;
        };
        if leaf.is_empty() {
            continue;
        }
        let receipt = read_small_json_at::<RoleReceipt>(&dir_fd, name);
        out.push(RoleReceiptEntry {
            leaf: leaf.to_owned(),
            receipt,
        });
    }
    out
}

fn write_role_receipt(state: &Path, receipt: &RoleReceipt) -> io::Result<()> {
    let dir_path = role_receipts_dir(state, &receipt.role, &receipt.project);
    ensure_dir_chain(&dir_path)?;
    let dir_fd =
        open(&dir_path, scope::dir_nofollow_flags(), Mode::empty()).map_err(io::Error::from)?;
    let stamp = scope::self_process_stamp()?;
    let seq = scope::next_tmp_seq();
    let tmp_name = format!(
        ".{}.json.tmp.{}.{}.{}",
        receipt.leaf, stamp.pid, stamp.start_time, seq
    );
    let final_name = format!("{}.json", receipt.leaf);
    let bytes =
        serde_json::to_vec(receipt).map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let tmp_fd = openat(
        &dir_fd,
        tmp_name.as_str(),
        OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .map_err(io::Error::from)?;
    let mut file = File::from(tmp_fd);
    if let Err(e) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        let _ = unlinkat(&dir_fd, tmp_name.as_str(), AtFlags::empty());
        return Err(e);
    }
    drop(file);
    if let Err(e) = renameat(&dir_fd, tmp_name.as_str(), &dir_fd, final_name.as_str()) {
        let err = io::Error::from(e);
        let _ = unlinkat(&dir_fd, tmp_name.as_str(), AtFlags::empty());
        return Err(err);
    }
    fsync(&dir_fd).map_err(io::Error::from)?;
    Ok(())
}

fn remove_role_receipt_file(state: &Path, role: &str, project: &str, leaf: &str) -> io::Result<()> {
    let dir_path = role_receipts_dir(state, role, project);
    let dir_fd = match open(&dir_path, scope::dir_nofollow_flags(), Mode::empty()) {
        Ok(fd) => fd,
        Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io::Error::from(e)),
    };
    let final_name = format!("{leaf}.json");
    match unlinkat(&dir_fd, final_name.as_str(), AtFlags::empty()) {
        Ok(()) => fsync(&dir_fd).map_err(io::Error::from),
        Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(io::Error::from(e)),
    }
}

fn remove_empty_receipt_dir(state: &Path, role: &str, project: &str) {
    let scopes_path = state.join("scopes");
    let Ok(scopes_fd) = open(&scopes_path, scope::dir_nofollow_flags(), Mode::empty()) else {
        return;
    };
    let dir_name = role_dir_name(role, project);
    let _ = unlinkat(&scopes_fd, dir_name.as_str(), AtFlags::REMOVEDIR);
}

fn remove_all_role_receipts_and_dir(state: &Path, role: &str, project: &str) -> io::Result<()> {
    let dir_path = role_receipts_dir(state, role, project);
    let dir_fd = match open(&dir_path, scope::dir_nofollow_flags(), Mode::empty()) {
        Ok(fd) => fd,
        Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(io::Error::from(e)),
    };
    let Ok(iter) = Dir::read_from(&dir_fd) else {
        return Ok(());
    };
    let mut files = Vec::new();
    for entry in iter.flatten() {
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        if name == "." || name == ".." {
            continue;
        }
        if name.ends_with(".json") || name.contains(".json.tmp.") {
            files.push(name.to_owned());
        }
    }
    for name in files {
        match unlinkat(&dir_fd, name.as_str(), AtFlags::empty()) {
            Ok(()) => {}
            Err(e) if io::Error::from(e).kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(io::Error::from(e)),
        }
    }
    drop(dir_fd);
    remove_empty_receipt_dir(state, role, project);
    Ok(())
}

fn is_safe_signal_target(pid: u32, self_pid: u32) -> bool {
    pid > 1 && pid != self_pid
}

fn verified_child_signal_targets(
    rec: &RoleReceipt,
    cur_boot: &str,
    self_pid: u32,
) -> Option<(u32, Option<u32>)> {
    if rec.boot_id != cur_boot {
        return None;
    }
    let ch = rec.child.as_ref()?;
    if !is_safe_signal_target(ch.pid, self_pid) || !af_sandbox::still_running(ch.pid, ch.start_time)
    {
        return None;
    }
    let pgid = rec
        .child_pgid
        .filter(|&pg| pg == ch.pid && is_safe_signal_target(pg, self_pid));
    Some((ch.pid, pgid))
}

fn signal_pid_kill(pid: u32) {
    if !is_safe_signal_target(pid, std::process::id()) {
        return;
    }
    if let Ok(raw) = i32::try_from(pid)
        && let Some(p) = rustix::process::Pid::from_raw(raw)
    {
        let _ = rustix::process::kill_process(p, rustix::process::Signal::KILL);
    }
}

fn signal_pgid_kill(pgid: u32) {
    if !is_safe_signal_target(pgid, std::process::id()) {
        return;
    }
    if let Ok(raw) = i32::try_from(pgid)
        && let Some(p) = rustix::process::Pid::from_raw(raw)
    {
        let _ = rustix::process::kill_process_group(p, rustix::process::Signal::KILL);
    }
}

fn signal_verified_receipt_child(rec: &RoleReceipt) {
    let cur_boot = scope::current_boot_id();
    let self_pid = std::process::id();
    if let Some((pid, pgid)) = verified_child_signal_targets(rec, &cur_boot, self_pid) {
        if let Some(pg) = pgid {
            signal_pgid_kill(pg);
        }
        signal_pid_kill(pid);
    }
}

fn leaf_is_empty_confirm(leaf: &Leaf) -> bool {
    match leaf.populated() {
        Ok(false) => true,
        Ok(true) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

fn scope_is_empty_confirm(sc: &Scope) -> bool {
    match sc.populated() {
        Ok(false) => true,
        Ok(true) => false,
        Err(e) if e.kind() == io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

fn kill_leaf_fallback(leaf: &Leaf, receipt: Option<&RoleReceipt>, deadline: Instant) -> bool {
    if let Some(rec) = receipt {
        signal_verified_receipt_child(rec);
    }
    loop {
        if let Ok(pids) = leaf.members() {
            for pid in pids {
                signal_pid_kill(pid);
            }
        }
        if leaf_is_empty_confirm(leaf) {
            return true;
        }
        if Instant::now() >= deadline {
            return leaf_is_empty_confirm(leaf);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn kill_role_leaf(
    leaf: &Leaf,
    receipt: Option<&RoleReceipt>,
    deadline: Instant,
) -> io::Result<bool> {
    if seams::disabled("cgroup_kill") {
        return Ok(kill_leaf_fallback(leaf, receipt, deadline));
    }
    match leaf.kill(deadline) {
        Ok(done) => Ok(done),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

fn kill_scope_fallback(sc: &Scope, receipts: &[RoleReceiptEntry], deadline: Instant) -> bool {
    for entry in receipts {
        if let Some(ref rec) = entry.receipt {
            signal_verified_receipt_child(rec);
        }
    }
    loop {
        if let Ok(pids) = sc.members() {
            for pid in pids {
                signal_pid_kill(pid);
            }
        }
        if let Ok(leaves) = sc.leaves() {
            for leaf in leaves {
                if let Ok(pids) = leaf.members() {
                    for pid in pids {
                        signal_pid_kill(pid);
                    }
                }
            }
        }
        if scope_is_empty_confirm(sc) {
            return true;
        }
        if Instant::now() >= deadline {
            return scope_is_empty_confirm(sc);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn kill_role_scope(
    sc: &Scope,
    receipts: &[RoleReceiptEntry],
    deadline: Instant,
) -> io::Result<bool> {
    if seams::disabled("cgroup_kill") {
        return Ok(kill_scope_fallback(sc, receipts, deadline));
    }
    match sc.kill(deadline) {
        Ok(done) => Ok(done),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(true),
        Err(e) => Err(e),
    }
}

fn remove_scope_strict(sc: &Scope, deadline: Instant) -> bool {
    loop {
        match sc.remove() {
            Ok(true) => return true,
            Ok(false) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => return true,
            Err(_) => return false,
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn remove_leaf_with_retry(leaf: &Leaf, deadline: Instant) -> bool {
    loop {
        if scope::remove_leaf_strict(leaf) {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn cleanup_empty_role_scope(root: &Root, role: &str, project: &str) {
    if let Ok(Some(sc)) = root.open_role_scope(role, project)
        && let Ok(leaves) = sc.leaves()
        && leaves.is_empty()
        && scope_is_empty_confirm(&sc)
    {
        let _ = remove_scope_strict(&sc, Instant::now() + Duration::from_millis(200));
    }
}

struct RoleLockTarget<'a> {
    state: &'a Path,
    project: &'a str,
    common: Option<&'a Path>,
}

fn acquire_role_lock(
    target: &RoleLockTarget<'_>,
    owner: &str,
    timeout: Duration,
    policy: HolderKillPolicy,
) -> Result<TimedLock, LockError> {
    let lock_path = role_lock_path(target.state, target.project, target.common);
    if let Some(parent) = lock_path.parent()
        && let Err(e) = ensure_dir_chain(parent)
    {
        return Err(LockError::Io(e));
    }
    TimedLock::acquire(&lock_path, owner, timeout, policy)
}

fn global_hold_active(state: &Path) -> Result<bool, String> {
    let dir_fd = match open(
        state,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(false),
        Err(e) => return Err(format!("state root {}: {e}", state.display())),
    };
    let fd = match openat(
        &dir_fd,
        crate::registry::GLOBAL_CONTROL_LEDGER,
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return Ok(false),
        Err(rustix::io::Errno::LOOP) => {
            return Err("global control.jsonl is a symlink".to_owned());
        }
        Err(e) => return Err(format!("global control.jsonl open: {e}")),
    };
    let st = fstat(&fd).map_err(|e| format!("global control.jsonl stat: {e}"))?;
    if !rustix::fs::FileType::from_raw_mode(st.st_mode).is_file() {
        return Err("global control.jsonl is not a regular file".to_owned());
    }
    let mut bytes = Vec::new();
    File::from(fd)
        .read_to_end(&mut bytes)
        .map_err(|e| format!("global control.jsonl read: {e}"))?;
    if bytes.is_empty() {
        return Err("global control.jsonl is empty".to_owned());
    }
    let text = std::str::from_utf8(&bytes)
        .map_err(|e| format!("global control.jsonl invalid utf-8: {e}"))?;
    let mut expected_prev =
        "0000000000000000000000000000000000000000000000000000000000000000".to_owned();
    let mut last_hold_gen = 0u64;
    let mut active_hold_gen: Option<u64> = None;
    let total_lines = text.split('\n').count();
    for (idx, raw_line) in text.split('\n').enumerate() {
        if raw_line.is_empty() {
            if idx + 1 == total_lines {
                break;
            }
            return Err(format!("global control.jsonl line {}: empty line", idx + 1));
        }
        let lineno = idx + 1;
        let expected_seq = lineno as u64;
        let val: Value = serde_json::from_str(raw_line)
            .map_err(|e| format!("global control.jsonl line {lineno}: invalid json: {e}"))?;
        let obj = val
            .as_object()
            .ok_or_else(|| format!("global control.jsonl line {lineno}: not an object"))?;
        let seq = obj
            .get("seq")
            .and_then(Value::as_u64)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing seq"))?;
        if seq != expected_seq {
            return Err(format!(
                "global control.jsonl line {lineno}: expected seq {expected_seq}, got {seq}"
            ));
        }
        let prev = obj
            .get("prev_hash")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing prev_hash"))?;
        if prev != expected_prev {
            return Err(format!(
                "global control.jsonl line {lineno}: prev_hash mismatch"
            ));
        }
        let hash = obj
            .get("hash")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing hash"))?;
        let mut unsealed = obj.clone();
        unsealed.remove("hash");
        let computed =
            af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(unsealed)));
        if hash != computed {
            return Err(format!("global control.jsonl line {lineno}: hash mismatch"));
        }
        let kind = obj
            .get("type")
            .and_then(Value::as_str)
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing type"))?;
        let payload = obj
            .get("payload")
            .ok_or_else(|| format!("global control.jsonl line {lineno}: missing payload"))?;
        if lineno == 1 {
            if kind != "control.created" {
                return Err(
                    "global control.jsonl line 1: first record must be control.created".to_owned(),
                );
            }
            let schema = payload.get("schema").and_then(Value::as_u64).unwrap_or(0);
            let scope = payload.get("scope").and_then(Value::as_str).unwrap_or("");
            if schema != 1 || scope != "global" {
                return Err(format!(
                    "global control.jsonl line 1: invalid control.created ({schema}, {scope:?})"
                ));
            }
        } else {
            match kind {
                "hold.set" => {
                    let p: crate::control::HoldSet = serde_json::from_value(payload.clone())
                        .map_err(|e| {
                            format!("global control.jsonl line {lineno}: invalid hold.set: {e}")
                        })?;
                    if p.r#gen <= last_hold_gen
                        || p.by.is_empty()
                        || !matches!(p.mode.as_str(), "pause" | "cancel")
                    {
                        return Err(format!(
                            "global control.jsonl line {lineno}: invalid hold.set generation, mode, or actor"
                        ));
                    }
                    last_hold_gen = p.r#gen;
                    active_hold_gen = Some(p.r#gen);
                }
                "hold.cleared" => {
                    let p: crate::control::HoldCleared = serde_json::from_value(payload.clone())
                        .map_err(|e| {
                            format!("global control.jsonl line {lineno}: invalid hold.cleared: {e}")
                        })?;
                    if p.r#gen == 0 {
                        return Err(format!(
                            "global control.jsonl line {lineno}: invalid hold.cleared generation"
                        ));
                    }
                    if active_hold_gen == Some(p.r#gen) {
                        active_hold_gen = None;
                    }
                }
                _ => {}
            }
        }
        expected_prev = hash.to_owned();
    }
    Ok(active_hold_gen.is_some())
}

fn check_role_gate_hold(state: &Path, project: &str, common: Option<&Path>) -> Option<String> {
    match global_hold_active(state) {
        Ok(true) => return Some("global hold is active".to_owned()),
        Ok(false) => {}
        Err(why) => return Some(format!("global control ledger unreadable: {why}")),
    }
    let resolved_common = match common {
        Some(c) => Some(c.to_path_buf()),
        None if project != "global" => match crate::registry::active_projects(state) {
            Ok(projects) => projects
                .get(project)
                .and_then(|entry| af_git::common_dir(&entry.path).ok()),
            Err((why, _)) => return Some(format!("global control ledger unreadable: {why}")),
        },
        None => None,
    };
    if let Some(repo_common) = resolved_common {
        match crate::control::read(&repo_common) {
            Ok(Some(ctl)) if ctl.is_held() => {
                return Some("repository is on hold".to_owned());
            }
            Ok(_) => {}
            Err(why) => return Some(format!("repository control ledger unreadable: {why}")),
        }
    }
    None
}

fn refuse_caller_in_scope(status: Option<&StatusTarget>, verb: &str) -> Result<(), (String, u8)> {
    match principal::caller_role_from_cgroup() {
        Ok(Some(_)) | Err(_) => Err(role_refuse_err(
            status,
            "forbidden_role",
            2,
            format!("{verb} cannot run inside a role scope"),
        )),
        Ok(None) => {
            if principal::is_in_scope(None, None) {
                Err(role_refuse_err(
                    status,
                    "forbidden_in_leaf",
                    2,
                    format!("{verb} cannot run inside an active worker/run scope"),
                ))
            } else {
                Ok(())
            }
        }
    }
}

fn receipt_supervisor_alive(entry: &RoleReceiptEntry) -> bool {
    entry.receipt.as_ref().is_some_and(|rec| {
        rec.boot_id == scope::current_boot_id()
            && af_sandbox::still_running(rec.supervisor.pid, rec.supervisor.start_time)
    })
}

fn prepare_existing_role_scope(
    state: &Path,
    root: &Root,
    opts: &RoleExecOpts,
) -> Result<(), (String, u8)> {
    let Some(sc) = root
        .open_role_scope(&opts.role, &opts.project)
        .map_err(|e| (format!("role scope check failed: {e}"), 1))?
    else {
        if let Err(e) = remove_all_role_receipts_and_dir(state, &opts.role, &opts.project) {
            return Err((format!("role receipt cleanup failed: {e}"), 1));
        }
        return Ok(());
    };

    let wait_dl = Instant::now() + LIVE_SUPERVISOR_WAIT;
    loop {
        let receipts = read_role_receipts(state, &opts.role, &opts.project);
        let leaves = sc
            .leaves()
            .map_err(|e| (format!("role scope leaves failed: {e}"), 1))?;
        let direct_members = sc
            .members()
            .map_err(|e| (format!("role scope members failed: {e}"), 1))?;
        let has_live_receipt = receipts.iter().any(receipt_supervisor_alive);
        let populated_leaves: Vec<&Leaf> = leaves
            .iter()
            .filter(|leaf| !leaf_is_empty_confirm(leaf))
            .collect();

        if has_live_receipt {
            if !direct_members.is_empty() || !populated_leaves.is_empty() {
                return Err(role_refuse_err(
                    opts.status.as_ref(),
                    "already_running",
                    2,
                    format!(
                        "role {} for project {} is already running",
                        opts.role, opts.project
                    ),
                ));
            }
            if Instant::now() >= wait_dl {
                return Err(role_refuse_err(
                    opts.status.as_ref(),
                    "already_running",
                    2,
                    format!(
                        "role {} for project {} already has a live supervisor",
                        opts.role, opts.project
                    ),
                ));
            }
            std::thread::sleep(Duration::from_millis(20));
            continue;
        }

        let kill_dl = Instant::now() + KILL_TIMEOUT;
        for leaf in &leaves {
            let rec = receipts
                .iter()
                .find(|entry| entry.leaf == leaf.name())
                .and_then(|entry| entry.receipt.as_ref());
            let emptied = kill_role_leaf(leaf, rec, kill_dl).unwrap_or(false);
            let removed = emptied && remove_leaf_with_retry(leaf, kill_dl);
            if !removed {
                return Err(role_refuse_err(
                    opts.status.as_ref(),
                    "busy",
                    3,
                    format!(
                        "failed to clean orphaned leaf {} in role-{}-{}",
                        leaf.name(),
                        opts.role,
                        opts.project
                    ),
                ));
            }
            if let Err(e) = remove_role_receipt_file(state, &opts.role, &opts.project, leaf.name())
            {
                return Err((format!("role receipt cleanup failed: {e}"), 1));
            }
        }
        if !remove_scope_strict(&sc, kill_dl) {
            return Err(role_refuse_err(
                opts.status.as_ref(),
                "busy",
                3,
                format!(
                    "failed to remove stale role-{}-{} cgroup",
                    opts.role, opts.project
                ),
            ));
        }
        if let Err(e) = remove_all_role_receipts_and_dir(state, &opts.role, &opts.project) {
            return Err((format!("role receipt cleanup failed: {e}"), 1));
        }
        return Ok(());
    }
}

fn role_refuse_err(
    status: Option<&StatusTarget>,
    code: &'static str,
    exit_code: u8,
    detail: String,
) -> (String, u8) {
    match scope::refuse(status, code, exit_code, detail) {
        Ok(_) => (format!("{code}: refused"), exit_code),
        Err(e) => e,
    }
}

fn next_role_leaf_name(state: &Path, scope: &Scope, role: &str, project: &str) -> String {
    let mut used = BTreeSet::new();
    if let Ok(leaves) = scope.leaves() {
        for leaf in leaves {
            used.insert(leaf.name().to_owned());
        }
    }
    for entry in read_role_receipts(state, role, project) {
        used.insert(entry.leaf);
    }
    let mut n = 1usize;
    loop {
        let candidate = format!("session-{n}");
        if !used.contains(&candidate) {
            return candidate;
        }
        n += 1;
    }
}

fn current_repo_common_canon(project: &str, cwd: Option<&Path>) -> Option<PathBuf> {
    if project == "global" {
        return None;
    }
    let dir = match cwd {
        Some(c) => c.to_path_buf(),
        None => std::env::current_dir().ok()?,
    };
    let common = af_git::common_dir(&dir).ok()?;
    Some(fs::canonicalize(&common).unwrap_or(common))
}

struct RolePreparingGuard {
    armed: bool,
    state: PathBuf,
    role: String,
    project: String,
    leaf: Leaf,
    receipt_written: bool,
    shared_lock: Arc<Mutex<Option<TimedLock>>>,
}

impl RolePreparingGuard {
    fn disarm(&mut self) {
        self.armed = false;
    }
}

impl Drop for RolePreparingGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        let kill_dl = Instant::now() + KILL_TIMEOUT;
        let emptied = kill_role_leaf(&self.leaf, None, kill_dl).unwrap_or(false);
        let removed = emptied && remove_leaf_with_retry(&self.leaf, kill_dl);
        if removed && self.receipt_written {
            let _ =
                remove_role_receipt_file(&self.state, &self.role, &self.project, self.leaf.name());
            remove_empty_receipt_dir(&self.state, &self.role, &self.project);
        }
        if let Ok(Some(root)) = Root::from_template(&self.state) {
            cleanup_empty_role_scope(&root, &self.role, &self.project);
        }
        if let Ok(mut guard) = self.shared_lock.lock() {
            let _ = guard.take();
        }
    }
}

struct OwnershipStamp {
    leaf: String,
    supervisor: ProcessStamp,
    boot_id: String,
    created: u64,
}

fn receipt_owned_by_self(
    state: &Path,
    role: &str,
    project: &str,
    own: &OwnershipStamp,
) -> Option<RoleReceipt> {
    let dir_fd = open(
        role_receipts_dir(state, role, project),
        scope::dir_nofollow_flags(),
        Mode::empty(),
    )
    .ok()?;
    let file_name = format!("{}.json", own.leaf);
    let rec = read_small_json_at::<RoleReceipt>(&dir_fd, &file_name)?;
    if rec.leaf == own.leaf
        && rec.supervisor == own.supervisor
        && rec.boot_id == own.boot_id
        && rec.created == own.created
    {
        Some(rec)
    } else {
        None
    }
}

fn post_cleanup_role_leaf(
    target: &RoleLockTarget<'_>,
    role: &str,
    own: &OwnershipStamp,
    leaf: &Leaf,
    shared_lock: &Mutex<Option<TimedLock>>,
) -> io::Result<LeafCleanupStatus> {
    let already_held = shared_lock.lock().ok().and_then(|mut g| g.take());
    let _lock = match already_held {
        Some(held) => held,
        None => match acquire_role_lock(
            target,
            "role_cleanup",
            CLEANUP_LOCK_TIMEOUT,
            HolderKillPolicy::Never,
        ) {
            Ok(lk) => lk,
            Err(LockError::Busy(_)) => {
                return Ok(LeafCleanupStatus {
                    emptied: false,
                    removed: false,
                });
            }
            Err(LockError::Io(e)) => return Err(e),
        },
    };

    let Some(rec) = receipt_owned_by_self(target.state, role, target.project, own) else {
        return Ok(LeafCleanupStatus {
            emptied: true,
            removed: true,
        });
    };

    let dl = Instant::now() + KILL_TIMEOUT;
    let emptied = kill_role_leaf(leaf, Some(&rec), dl).unwrap_or(false);
    let removed = emptied && remove_leaf_with_retry(leaf, dl);
    if emptied && removed {
        let _ = remove_role_receipt_file(target.state, role, target.project, &own.leaf);
        if let Ok(Some(root)) = Root::from_template(target.state) {
            cleanup_empty_role_scope(&root, role, target.project);
        }
        remove_empty_receipt_dir(target.state, role, target.project);
    }
    Ok(LeafCleanupStatus { emptied, removed })
}

fn build_role_command(opts: &RoleExecOpts, state: &Path, leaf_name: &str) -> Command {
    let mut cmd = Command::new(&opts.argv[0]);
    if opts.argv.len() > 1 {
        cmd.args(&opts.argv[1..]);
    }
    if let Some(ref cwd) = opts.cwd {
        cmd.current_dir(cwd);
    }
    cmd.env("AGENT_FLOW_STATE_ROOT", state);
    cmd.env("AF_ROLE", &opts.role);
    cmd.env("AF_ROLE_PROJECT", &opts.project);
    cmd.env("AF_SCOPE_LEAF", leaf_name);
    if !seams::disabled("worker_env") {
        cmd.env_remove("DBUS_SESSION_BUS_ADDRESS");
    }
    scope::strip_test_seams_env(&mut cmd);
    cmd
}

/// Execute `af scope exec --role pm|orchestrator --project <id|global> -- <argv...>`.
pub fn run_exec_role(opts: &RoleExecOpts) -> Outcome {
    refuse_caller_in_scope(opts.status.as_ref(), "scope exec --role")?;

    let expected_ppid = scope::current_ppid();
    let state = match resolve_state_root() {
        Ok(s) => s,
        Err((msg, rc)) => return scope::refuse(opts.status.as_ref(), "no_scope", rc, msg),
    };
    let common_canon =
        current_repo_common_canon(&opts.project, opts.cwd.as_deref()).or_else(|| {
            if opts.project == "global" {
                return None;
            }
            crate::registry::active_projects(&state)
                .ok()?
                .get(&opts.project)
                .and_then(|entry| af_git::common_dir(&entry.path).ok())
                .map(|c| fs::canonicalize(&c).unwrap_or(c))
        });
    let template = match cgroup::read_scope_json(&state) {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            return scope::refuse(
                opts.status.as_ref(),
                "no_scope",
                78,
                format!(
                    "scope template missing at {}/scope.json; run `af scope init` first",
                    state.display()
                ),
            );
        }
        Err(e)
            if matches!(
                e.kind(),
                io::ErrorKind::InvalidData | io::ErrorKind::Unsupported
            ) =>
        {
            return scope::refuse(opts.status.as_ref(), "no_scope", 78, e.to_string());
        }
        Err(e) => {
            return Err((format!("scope template read failed: {e}"), 1));
        }
    };
    if scope::needs_systemd_reexec(template.delegated) {
        match Root::ensure_from_template(&state) {
            Ok(Some(_)) => {
                return Err(scope::reexec_via_systemd(
                    common_canon.as_deref().unwrap_or(&state),
                ));
            }
            Ok(None) => {
                return scope::refuse(
                    opts.status.as_ref(),
                    "no_scope",
                    78,
                    format!(
                        "scope template missing at {}/scope.json; run `af scope init` first",
                        state.display()
                    ),
                );
            }
            Err(InitError::NoScope(why)) => {
                return scope::refuse(opts.status.as_ref(), "no_scope", 78, why);
            }
            Err(InitError::Io(e)) => {
                return Err((format!("scope root check failed: {e}"), 1));
            }
        }
    }

    let lock_target = RoleLockTarget {
        state: &state,
        project: &opts.project,
        common: common_canon.as_deref(),
    };

    let gate_lock = match acquire_role_lock(
        &lock_target,
        "role_exec",
        GATE_LOCK_TIMEOUT,
        HolderKillPolicy::Never,
    ) {
        Ok(lock) => Some(lock),
        Err(LockError::Busy(m)) => {
            return scope::refuse(opts.status.as_ref(), "busy", 3, m);
        }
        Err(LockError::Io(e)) => {
            return Err((format!("role lock: {e}"), 1));
        }
    };

    if !seams::disabled("role_gate_hold")
        && let Some(why) = check_role_gate_hold(&state, &opts.project, common_canon.as_deref())
    {
        return scope::refuse(opts.status.as_ref(), "on_hold", 2, why);
    }

    let root = match Root::ensure_from_template(&state) {
        Ok(Some(r)) => r,
        Ok(None) => {
            return scope::refuse(
                opts.status.as_ref(),
                "no_scope",
                78,
                format!(
                    "scope template missing at {}/scope.json; run `af scope init` first",
                    state.display()
                ),
            );
        }
        Err(InitError::NoScope(why)) => {
            return scope::refuse(opts.status.as_ref(), "no_scope", 78, why);
        }
        Err(InitError::Io(e)) => {
            return Err((format!("scope root check failed: {e}"), 1));
        }
    };

    prepare_existing_role_scope(&state, &root, opts)?;

    let scope = root
        .role_scope(&opts.role, &opts.project)
        .map_err(|e| (format!("role scope creation failed: {e}"), 1))?;
    let leaf_name = next_role_leaf_name(&state, &scope, &opts.role, &opts.project);
    let leaf = scope
        .leaf(&leaf_name)
        .map_err(|e| (format!("role leaf creation failed: {e}"), 1))?;
    let leaf_for_guard = leaf
        .try_clone()
        .map_err(|e| (format!("role leaf clone failed: {e}"), 1))?;

    let sup =
        scope::self_process_stamp().map_err(|e| (format!("role supervisor stamp: {e}"), 1))?;
    let boot_id = scope::current_boot_id();
    let created = scope::now_unix_secs();
    let dir_name = role_dir_name(&opts.role, &opts.project);

    let mut receipt = RoleReceipt {
        schema: ROLE_RECEIPT_SCHEMA,
        state: "preparing".to_owned(),
        role: opts.role.clone(),
        project: opts.project.clone(),
        scope_dir: dir_name,
        leaf: leaf_name.clone(),
        supervisor: sup,
        boot_id: boot_id.clone(),
        created,
        child: None,
        child_pgid: None,
        argv0: scope::safe_argv0(&opts.argv[0]),
        common: common_canon.clone(),
    };
    write_role_receipt(&state, &receipt)
        .map_err(|e| (format!("write role preparing receipt: {e}"), 1))?;

    let shared_lock = Arc::new(Mutex::new(gate_lock));
    let mut prep_guard = RolePreparingGuard {
        armed: true,
        state: state.clone(),
        role: opts.role.clone(),
        project: opts.project.clone(),
        leaf: leaf_for_guard,
        receipt_written: true,
        shared_lock: Arc::clone(&shared_lock),
    };

    let own = OwnershipStamp {
        leaf: leaf_name.clone(),
        supervisor: receipt.supervisor,
        boot_id,
        created,
    };

    let cmd = build_role_command(opts, &state, &leaf_name);
    let limits = Limits {
        timeout: WORKER_RUN_TIMEOUT,
        grace: Duration::from_secs(2),
        output_limit: PIPE_OUTPUT_LIMIT,
    };
    let confine = !seams::disabled("landlock");
    let status_ref = opts.status.as_ref();

    let mut admit = |ident: ProcessIdentity| -> io::Result<()> {
        receipt.state = "admitted".to_owned();
        receipt.child = Some(ProcessStamp {
            pid: ident.pid,
            start_time: ident.start_time,
        });
        receipt.child_pgid = Some(ident.pgid);
        write_role_receipt(&state, &receipt)?;
        scope::write_status_line(
            status_ref,
            &json!({
                "scope": "admitted",
                "role": opts.role,
                "project": opts.project,
                "leaf": leaf_name,
                "pid": ident.pid,
            }),
        )?;
        Ok(())
    };

    let lock_release = Arc::clone(&shared_lock);
    let mut after_admit_byte = move || {
        if let Ok(mut guard) = lock_release.lock() {
            let _ = guard.take();
        }
    };

    let mut post_cleanup_ran = false;
    let cleanup_common = common_canon.as_deref();
    let cleanup_lock = Arc::clone(&shared_lock);
    let mut post_cleanup = |leaf_ref: &Leaf, _reason: PostCleanupReason| {
        post_cleanup_ran = true;
        let target = RoleLockTarget {
            state: &state,
            project: &opts.project,
            common: cleanup_common,
        };
        post_cleanup_role_leaf(&target, &opts.role, &own, leaf_ref, &cleanup_lock)
    };

    let admission = LeafAdmission::new(&leaf, opts.stdio, confine, JOIN_CONFIRM_TIMEOUT)
        .with_expected_ppid(expected_ppid)
        .with_after_admit_byte(&mut after_admit_byte)
        .with_post_cleanup(&mut post_cleanup);

    let result = run_admitted_in_leaf(cmd, limits, admission, &mut admit);
    if post_cleanup_ran {
        prep_guard.disarm();
    }
    drop(prep_guard);

    match result {
        Ok(outcome) => scope::finish_child_outcome(opts.stdio, &outcome),
        Err(e) => Err((format!("role scope exec failed: {e}"), 1)),
    }
}

/// Execute `af scope end --role pm|orchestrator --project <id|global>`.
pub fn run_end_role(role: &str, project: &str) -> Outcome {
    refuse_caller_in_scope(None, "scope end --role")?;
    if !valid_role_name(role) || !valid_project_id(project) {
        return Err(("invalid_args: invalid role or project".to_owned(), 2));
    }
    let state = resolve_state_root()?;
    let lock_common = resolve_role_lock_common(&state, role, project, None);
    let lock_target = RoleLockTarget {
        state: &state,
        project,
        common: lock_common.as_deref(),
    };
    let _lock = match acquire_role_lock(
        &lock_target,
        "role_end",
        GATE_LOCK_TIMEOUT,
        HolderKillPolicy::AfterOwnerAge,
    ) {
        Ok(lock) => lock,
        Err(LockError::Busy(m)) => return Err((format!("busy: {m}"), 3)),
        Err(LockError::Io(e)) => return Err((format!("role lock: {e}"), 1)),
    };

    let receipts = read_role_receipts(&state, role, project);
    let root_opt = match Root::from_template(&state) {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err((format!("scope end root lookup failed: {e}"), 1)),
    };

    if let Some(root) = root_opt
        && let Some(sc) = root
            .open_role_scope(role, project)
            .map_err(|e| (format!("open role scope: {e}"), 1))?
    {
        let dl = Instant::now() + KILL_TIMEOUT;
        let emptied = kill_role_scope(&sc, &receipts, dl).unwrap_or(false);
        let removed = emptied && remove_scope_strict(&sc, dl);
        if !emptied || !removed {
            let body = json!({
                "stopped": false,
                "role": role,
                "project": project,
                "emptied": emptied,
                "removed": removed,
            });
            return Ok((line(&body), 4));
        }
    }

    remove_all_role_receipts_and_dir(&state, role, project)
        .map_err(|e| (format!("remove role receipts: {e}"), 1))?;
    let body = json!({
        "stopped": true,
        "role": role,
        "project": project,
    });
    Ok((line(&body), 0))
}

struct RoleScopeInspection {
    role: String,
    project: String,
    scope_name: String,
    cgroup_exists: bool,
    leaves: Vec<String>,
    members: Vec<u32>,
    supervisor_alive: bool,
    any_receipt: bool,
    receipt_commons: Vec<PathBuf>,
}

impl RoleScopeInspection {
    fn needs_cleanup(&self) -> bool {
        (self.cgroup_exists && !self.supervisor_alive) || (!self.cgroup_exists && self.any_receipt)
    }

    fn state_label(&self) -> &'static str {
        if self.supervisor_alive {
            "running"
        } else if self.cgroup_exists {
            "orphaned"
        } else {
            "receipt_only"
        }
    }
}

fn discover_role_pairs_ro(state: &Path, root: Option<&Root>) -> Vec<(String, String)> {
    let mut set = BTreeSet::new();
    if let Some(r) = root
        && let Ok(pairs) = r.role_scopes()
    {
        for pair in pairs {
            set.insert(pair);
        }
    }
    let scopes_dir = state.join("scopes");
    if let Ok(dir_fd) = open(&scopes_dir, scope::dir_nofollow_flags(), Mode::empty())
        && let Ok(iter) = Dir::read_from(&dir_fd)
    {
        for entry in iter.flatten() {
            let Ok(name) = entry.file_name().to_str() else {
                continue;
            };
            if let Some((role, project)) = cgroup::parse_role_scope_name(name) {
                set.insert((role.to_owned(), project.to_owned()));
            }
        }
    }
    set.into_iter().collect()
}

fn inspect_role_scope_ro(
    state: &Path,
    root: Option<&Root>,
    role: &str,
    project: &str,
) -> RoleScopeInspection {
    let sc_opt = root.and_then(|r| r.open_role_scope(role, project).ok().flatten());
    let mut members_set = BTreeSet::new();
    let mut leaves = Vec::new();
    if let Some(ref sc) = sc_opt {
        if let Ok(direct) = sc.members() {
            for pid in direct {
                members_set.insert(pid);
            }
        }
        if let Ok(leaf_handles) = sc.leaves() {
            for leaf in leaf_handles {
                leaves.push(leaf.name().to_owned());
                if let Ok(pids) = leaf.members() {
                    for pid in pids {
                        members_set.insert(pid);
                    }
                }
            }
        }
    }
    let receipts = read_role_receipts(state, role, project);
    let supervisor_alive = receipts.iter().any(receipt_supervisor_alive);
    let mut receipt_commons = Vec::new();
    for entry in &receipts {
        if let Some(ref rec) = entry.receipt
            && let Some(ref cm) = rec.common
        {
            receipt_commons.push(cm.clone());
        }
    }
    RoleScopeInspection {
        role: role.to_owned(),
        project: project.to_owned(),
        scope_name: role_dir_name(role, project),
        cgroup_exists: sc_opt.is_some(),
        leaves,
        members: members_set.into_iter().collect(),
        supervisor_alive,
        any_receipt: !receipts.is_empty(),
        receipt_commons,
    }
}

fn read_repo_id_ro(common: &Path) -> Option<String> {
    let af_fd = open(
        common.join("agent-flow"),
        scope::dir_nofollow_flags(),
        Mode::empty(),
    )
    .ok()?;
    let id_fd = openat(
        &af_fd,
        "repo-id",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
    .ok()?;
    let file = File::from(id_fd);
    let mut s = String::new();
    if (&file).take(128).read_to_string(&mut s).is_err() {
        return None;
    }
    let trimmed = s.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

fn repo_matches_role(
    common: &Path,
    common_canon: &Path,
    repo_id: Option<&str>,
    info: &RoleScopeInspection,
) -> bool {
    if info.project == "global" {
        return false;
    }
    if repo_id == Some(info.project.as_str()) {
        return true;
    }
    info.receipt_commons
        .iter()
        .any(|c| c == common || c == common_canon)
}

fn role_board_row(info: &RoleScopeInspection) -> Value {
    json!({
        "role": info.role,
        "project": info.project,
        "scope_name": info.scope_name,
        "state": info.state_label(),
        "supervisor_alive": info.supervisor_alive,
        "members": info.members.len(),
        "leaves": info.leaves,
    })
}

pub(crate) fn board_roles_for_repo_ro(common: &Path) -> Vec<Value> {
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return Vec::new();
    };
    let root_opt = Root::from_template(&state).ok().flatten();
    let pairs = discover_role_pairs_ro(&state, root_opt.as_ref());
    if pairs.is_empty() {
        return Vec::new();
    }
    let repo_id = read_repo_id_ro(common);
    let common_canon = fs::canonicalize(common).unwrap_or_else(|_| common.to_path_buf());
    let mut rows = Vec::new();
    for (role, project) in pairs {
        let info = inspect_role_scope_ro(&state, root_opt.as_ref(), &role, &project);
        if info.project == "global"
            || repo_matches_role(common, &common_canon, repo_id.as_deref(), &info)
        {
            rows.push(role_board_row(&info));
        }
    }
    rows
}

pub(crate) fn global_board_roles_ro(state: &Path) -> Vec<Value> {
    let root_opt = Root::from_template(state).ok().flatten();
    let mut rows = Vec::new();
    for (role, project) in discover_role_pairs_ro(state, root_opt.as_ref()) {
        if project != "global" {
            continue;
        }
        let info = inspect_role_scope_ro(state, root_opt.as_ref(), &role, &project);
        rows.push(role_board_row(&info));
    }
    rows
}

fn pending_role_cleanup_entry(info: &RoleScopeInspection) -> Value {
    let mut pending = Vec::new();
    if !info.members.is_empty() {
        pending.push("orphan_members");
    }
    if info.cgroup_exists {
        pending.push("role_scope");
    }
    if info.any_receipt {
        pending.push("role_receipt");
    }
    json!({
        "role": info.role,
        "project": info.project,
        "pending": pending,
        "recovery": [
            format!("af scope end --role {} --project {}", info.role, info.project),
            "af reconcile --all",
        ],
    })
}

pub(crate) fn pending_role_cleanup_entries() -> Vec<Value> {
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return Vec::new();
    };
    let root_opt = Root::from_template(&state).ok().flatten();
    let mut entries = Vec::new();
    for (role, project) in discover_role_pairs_ro(&state, root_opt.as_ref()) {
        let info = inspect_role_scope_ro(&state, root_opt.as_ref(), &role, &project);
        if !info.needs_cleanup() {
            continue;
        }
        entries.push(pending_role_cleanup_entry(&info));
    }
    entries
}

pub(crate) fn pending_role_cleanup_for_doctor_all(
    state: &Path,
    projects: &[(String, Option<PathBuf>)],
) -> (Vec<Vec<Value>>, Vec<Value>) {
    let root_opt = Root::from_template(state).ok().flatten();
    let mut per_project: Vec<Vec<Value>> = vec![Vec::new(); projects.len()];
    let mut global_or_unmatched: Vec<Value> = Vec::new();
    let project_meta: Vec<(Option<String>, Option<PathBuf>)> = projects
        .iter()
        .map(|(_, common_opt)| match common_opt {
            Some(c) => (
                read_repo_id_ro(c),
                Some(fs::canonicalize(c).unwrap_or_else(|_| c.clone())),
            ),
            None => (None, None),
        })
        .collect();
    for (role, project) in discover_role_pairs_ro(state, root_opt.as_ref()) {
        let info = inspect_role_scope_ro(state, root_opt.as_ref(), &role, &project);
        if !info.needs_cleanup() {
            continue;
        }
        let entry = pending_role_cleanup_entry(&info);
        let mut matched = false;
        if info.project != "global" {
            for (idx, (pid, common_opt)) in projects.iter().enumerate() {
                let id_match = info.project == *pid;
                let repo_match = match (common_opt, &project_meta[idx]) {
                    (Some(common), (repo_id, Some(common_canon))) => {
                        repo_matches_role(common, common_canon, repo_id.as_deref(), &info)
                    }
                    _ => false,
                };
                if id_match || repo_match {
                    per_project[idx].push(entry.clone());
                    matched = true;
                }
            }
        }
        if !matched {
            global_or_unmatched.push(entry);
        }
    }
    (per_project, global_or_unmatched)
}

enum ReconcileOneOutcome {
    SkippedAlive,
    Cleaned,
    Pending(&'static str),
}

fn reconcile_one_role_scope(
    state: &Path,
    role: &str,
    project: &str,
    common: Option<&Path>,
    deadline: Instant,
) -> ReconcileOneOutcome {
    let rem = deadline.saturating_duration_since(Instant::now());
    if rem.is_zero() {
        return ReconcileOneOutcome::Pending("timeout");
    }
    let lock_common = resolve_role_lock_common(state, role, project, common);
    let lock_target = RoleLockTarget {
        state,
        project,
        common: lock_common.as_deref(),
    };
    let _lock = match acquire_role_lock(
        &lock_target,
        "reconcile_role",
        rem,
        HolderKillPolicy::AfterOwnerAge,
    ) {
        Ok(lock) => lock,
        Err(LockError::Busy(_)) => return ReconcileOneOutcome::Pending("lock_busy"),
        Err(LockError::Io(_)) => return ReconcileOneOutcome::Pending("lock_error"),
    };

    let root_opt = match Root::from_template(state) {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => return ReconcileOneOutcome::Pending("root_open_failed"),
    };
    let info = inspect_role_scope_ro(state, root_opt.as_ref(), role, project);
    if info.supervisor_alive {
        return ReconcileOneOutcome::SkippedAlive;
    }
    if !info.needs_cleanup() {
        return ReconcileOneOutcome::SkippedAlive;
    }

    let receipts = read_role_receipts(state, role, project);
    if let Some(root) = root_opt.as_ref()
        && let Ok(Some(sc)) = root.open_role_scope(role, project)
    {
        let dl = deadline.min(Instant::now() + KILL_TIMEOUT);
        let emptied = kill_role_scope(&sc, &receipts, dl).unwrap_or(false);
        let removed = emptied && remove_scope_strict(&sc, dl);
        if !emptied || !removed {
            return ReconcileOneOutcome::Pending("role_scope");
        }
    }

    if remove_all_role_receipts_and_dir(state, role, project).is_err() {
        return ReconcileOneOutcome::Pending("role_receipt");
    }
    ReconcileOneOutcome::Cleaned
}

pub(crate) fn reconcile_repo_role_scopes(common: &Path, deadline: Instant) {
    if seams::disabled("sweep") {
        return;
    }
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return;
    };
    let root_opt = Root::from_template(&state).ok().flatten();
    let repo_id = read_repo_id_ro(common);
    let common_canon = fs::canonicalize(common).unwrap_or_else(|_| common.to_path_buf());
    for (role, project) in discover_role_pairs_ro(&state, root_opt.as_ref()) {
        if Instant::now() >= deadline {
            break;
        }
        let info = inspect_role_scope_ro(&state, root_opt.as_ref(), &role, &project);
        if !info.needs_cleanup() {
            continue;
        }
        if !repo_matches_role(common, &common_canon, repo_id.as_deref(), &info) {
            continue;
        }
        let _ = reconcile_one_role_scope(&state, &role, &project, Some(common), deadline);
    }
}

pub(crate) fn reconcile_all_role_scopes(
    deadline: Instant,
    all_done: &mut Vec<String>,
    all_pending: &mut Vec<Value>,
) {
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return;
    };
    reconcile_all_role_scopes_in_state_root(&state, deadline, all_done, all_pending);
}

pub(crate) fn end_all_role_scopes_for_global_hold(
    state: &Path,
    deadline: Instant,
    all_done: &mut Vec<String>,
    all_pending: &mut Vec<Value>,
) {
    let root_opt = match Root::from_template(state) {
        Ok(r) => r,
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(_) => {
            all_pending.push(json!({
                "what": "role_scope",
                "why": "root_open_failed",
            }));
            return;
        }
    };
    for (role, project) in discover_role_pairs_ro(state, root_opt.as_ref()) {
        let rem = deadline.saturating_duration_since(Instant::now());
        if rem.is_zero() {
            all_pending.push(json!({
                "role": role,
                "project": project,
                "what": "role_scope",
                "why": "timeout",
            }));
            continue;
        }
        let lock_common = resolve_role_lock_common(state, &role, &project, None);
        let lock_target = RoleLockTarget {
            state,
            project: &project,
            common: lock_common.as_deref(),
        };
        let _lock = match acquire_role_lock(
            &lock_target,
            "hold_global_end_role",
            rem.min(GATE_LOCK_TIMEOUT),
            HolderKillPolicy::AfterOwnerAge,
        ) {
            Ok(lock) => lock,
            Err(LockError::Busy(_)) => {
                all_pending.push(json!({
                    "role": role,
                    "project": project,
                    "what": "role_scope",
                    "why": "lock_busy",
                }));
                continue;
            }
            Err(LockError::Io(_)) => {
                all_pending.push(json!({
                    "role": role,
                    "project": project,
                    "what": "role_scope",
                    "why": "lock_error",
                }));
                continue;
            }
        };
        let receipts = read_role_receipts(state, &role, &project);
        if let Some(root) = root_opt.as_ref()
            && let Ok(Some(sc)) = root.open_role_scope(&role, &project)
        {
            let dl = deadline.min(Instant::now() + KILL_TIMEOUT);
            let emptied = kill_role_scope(&sc, &receipts, dl).unwrap_or(false);
            let removed = emptied && remove_scope_strict(&sc, dl);
            if !emptied || !removed {
                all_pending.push(json!({
                    "role": role,
                    "project": project,
                    "what": "role_scope",
                    "why": "members_remain",
                }));
                continue;
            }
        } else {
            for entry in &receipts {
                if let Some(ref rec) = entry.receipt {
                    signal_verified_receipt_child(rec);
                }
            }
        }
        if remove_all_role_receipts_and_dir(state, &role, &project).is_err() {
            all_pending.push(json!({
                "role": role,
                "project": project,
                "what": "role_receipt",
                "why": "remove_failed",
            }));
            continue;
        }
        let tag = format!("role:{role}:{project}");
        if !all_done.iter().any(|d| d == &tag) {
            all_done.push(tag);
        }
    }
}

pub(crate) fn reconcile_all_role_scopes_in_state_root(
    state: &Path,
    deadline: Instant,
    all_done: &mut Vec<String>,
    all_pending: &mut Vec<Value>,
) {
    let root_opt = Root::from_template(state).ok().flatten();
    for (role, project) in discover_role_pairs_ro(state, root_opt.as_ref()) {
        let info = inspect_role_scope_ro(state, root_opt.as_ref(), &role, &project);
        if !info.needs_cleanup() {
            continue;
        }
        let hint_common = info.receipt_commons.first().map(PathBuf::as_path);
        match reconcile_one_role_scope(state, &role, &project, hint_common, deadline) {
            ReconcileOneOutcome::SkippedAlive => {}
            ReconcileOneOutcome::Cleaned => {
                let tag = format!("role:{role}:{project}");
                if !all_done.iter().any(|d| d == &tag) {
                    all_done.push(tag);
                }
            }
            ReconcileOneOutcome::Pending(why) => {
                all_pending.push(json!({
                    "role": role,
                    "project": project,
                    "what": "role_scope",
                    "why": why,
                }));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scope::{self, ScopeCommand};

    #[test]
    fn parse_scope_role_exec_and_end_variants() {
        let cmd = scope::parse(&[
            "exec",
            "--role",
            "pm",
            "--project",
            "p1",
            "--stdio",
            "pipe",
            "--cwd",
            "/tmp",
            "--status-fd",
            "3",
            "--",
            "/bin/echo",
            "hi",
        ]);
        assert_eq!(
            cmd,
            Some(ScopeCommand::ExecRole(RoleExecOpts {
                role: "pm".to_owned(),
                project: "p1".to_owned(),
                stdio: StdioMode::Pipe,
                status: Some(StatusTarget::Fd(3)),
                cwd: Some(PathBuf::from("/tmp")),
                argv: vec!["/bin/echo".to_owned(), "hi".to_owned()],
            }))
        );

        let end = scope::parse(&["end", "--role=orchestrator", "--project=global"]);
        assert_eq!(
            end,
            Some(ScopeCommand::EndRole {
                role: "orchestrator".to_owned(),
                project: "global".to_owned(),
            })
        );

        assert_eq!(
            scope::parse(&["exec", "--role", "pm", "--", "/bin/true"]),
            None
        );
        assert_eq!(
            scope::parse(&[
                "exec",
                "--role",
                "pm",
                "--project",
                "../bad",
                "--",
                "/bin/true"
            ]),
            None
        );
        assert_eq!(
            scope::parse(&["exec", "--role", "pm", "--project", "p1", "--"]),
            None
        );
        assert_eq!(
            scope::parse(&["end", "--role", "worker", "--project", "p1"]),
            None
        );
        assert_eq!(scope::parse(&["end", "--role", "pm"]), None);
    }

    #[test]
    fn receipt_roundtrip_orphan_detection_and_repo_vs_global_matching() {
        let uniq = format!(
            "af-k21-roles-unit-{}-{}",
            std::process::id(),
            scope::now_unix_secs()
        );
        let root = std::env::temp_dir().join(uniq);
        let state = root.join("state");
        let common = root.join("repo").join(".git");
        fs::create_dir_all(common.join("agent-flow")).expect("create common");
        fs::write(
            common.join("agent-flow").join("repo-id"),
            "deadbeef01234567\n",
        )
        .expect("write repo-id");

        let pm_rec = RoleReceipt {
            schema: ROLE_RECEIPT_SCHEMA,
            state: "admitted".to_owned(),
            role: "pm".to_owned(),
            project: "deadbeef01234567".to_owned(),
            scope_dir: "role-pm-deadbeef01234567".to_owned(),
            leaf: "session-1".to_owned(),
            supervisor: ProcessStamp {
                pid: u32::MAX,
                start_time: 1,
            },
            boot_id: "different-boot-id".to_owned(),
            created: 1,
            child: Some(ProcessStamp {
                pid: u32::MAX - 1,
                start_time: 2,
            }),
            child_pgid: Some(u32::MAX - 1),
            argv0: Some("/bin/true".to_owned()),
            common: Some(common.clone()),
        };
        write_role_receipt(&state, &pm_rec).expect("write pm receipt");

        let global_rec = RoleReceipt {
            schema: ROLE_RECEIPT_SCHEMA,
            state: "admitted".to_owned(),
            role: "orchestrator".to_owned(),
            project: "global".to_owned(),
            scope_dir: "role-orchestrator-global".to_owned(),
            leaf: "session-1".to_owned(),
            supervisor: ProcessStamp {
                pid: u32::MAX,
                start_time: 1,
            },
            boot_id: "different-boot-id".to_owned(),
            created: 1,
            child: None,
            child_pgid: None,
            argv0: Some("/bin/true".to_owned()),
            common: None,
        };
        write_role_receipt(&state, &global_rec).expect("write global receipt");

        let repo_id = read_repo_id_ro(&common);
        assert_eq!(repo_id.as_deref(), Some("deadbeef01234567"));
        let common_canon = fs::canonicalize(&common).unwrap_or_else(|_| common.clone());

        let pm_info = inspect_role_scope_ro(&state, None, "pm", "deadbeef01234567");
        assert!(!pm_info.supervisor_alive);
        assert!(pm_info.needs_cleanup());
        assert!(repo_matches_role(
            &common,
            &common_canon,
            repo_id.as_deref(),
            &pm_info
        ));

        let global_info = inspect_role_scope_ro(&state, None, "orchestrator", "global");
        assert!(!global_info.supervisor_alive);
        assert!(global_info.needs_cleanup());
        assert!(!repo_matches_role(
            &common,
            &common_canon,
            repo_id.as_deref(),
            &global_info
        ));

        assert_eq!(
            cgroup::parse_role_scope_name("role-pm-deadbeef01234567"),
            Some(("pm", "deadbeef01234567"))
        );
        assert_eq!(
            cgroup::parse_role_scope_name("role-orchestrator-global"),
            Some(("orchestrator", "global"))
        );
        assert_eq!(cgroup::parse_role_scope_name("role-worker-p1"), None);
        assert_eq!(cgroup::parse_role_scope_name("role-pm-../bad"), None);

        assert_eq!(
            role_lock_path(&state, "deadbeef01234567", Some(&common)),
            common.join("agent-flow").join("control.lock")
        );
        assert_eq!(
            role_lock_path(&state, "global", Some(&common)),
            state.join("control.lock")
        );
        assert_eq!(
            role_lock_path(&state, "deadbeef01234567", None),
            state.join("control.lock")
        );

        let dl = Instant::now() + Duration::from_secs(2);
        assert!(matches!(
            reconcile_one_role_scope(&state, "pm", "deadbeef01234567", Some(&common), dl),
            ReconcileOneOutcome::Cleaned
        ));
        assert!(!role_receipts_dir(&state, "pm", "deadbeef01234567").exists());
        assert!(role_receipts_dir(&state, "orchestrator", "global").exists());

        assert!(matches!(
            reconcile_one_role_scope(&state, "orchestrator", "global", None, dl),
            ReconcileOneOutcome::Cleaned
        ));
        assert!(!role_receipts_dir(&state, "orchestrator", "global").exists());

        assert!(!is_safe_signal_target(0, 999));
        assert!(!is_safe_signal_target(1, 999));
        assert!(!is_safe_signal_target(999, 999));
        assert!(is_safe_signal_target(1000, 999));
        let stale_boot_rec = RoleReceipt {
            child: Some(ProcessStamp {
                pid: std::process::id(),
                start_time: 1,
            }),
            child_pgid: Some(1),
            ..pm_rec
        };
        assert_eq!(
            verified_child_signal_targets(&stale_boot_rec, &scope::current_boot_id(), 999_999),
            None
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_role_gate_hold_blocks_repo_global_and_corrupt_ledgers() {
        let root = std::env::temp_dir().join(format!(
            "af-k21-hold-test-{}-{}",
            std::process::id(),
            crate::start::nonce().unwrap_or_else(|_| "n".to_owned())
        ));
        let state = root.join("state");
        let common = root.join("repo").join(".git");
        fs::create_dir_all(&state).expect("mkdir state");
        fs::create_dir_all(common.join("agent-flow")).expect("mkdir agent-flow");

        let seal = |seq: u64, prev: &str, kind: &str, payload: Value| -> (Vec<u8>, String) {
            let mut obj = serde_json::Map::new();
            obj.insert("seq".into(), json!(seq));
            obj.insert("ts".into(), json!("2026-01-01T00:00:00Z"));
            obj.insert("type".into(), json!(kind));
            obj.insert("prev_hash".into(), json!(prev));
            obj.insert("payload".into(), payload);
            let hash = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&Value::Object(
                obj.clone(),
            )));
            obj.insert("hash".into(), json!(hash));
            let mut line = af_core::ledger::canonical(&Value::Object(obj));
            line.push(b'\n');
            (line, hash)
        };
        let genesis_prev = "0".repeat(64);

        assert_eq!(check_role_gate_hold(&state, "p1", Some(&common)), None);

        let (g_line, g_hash) = seal(
            1,
            &genesis_prev,
            "control.created",
            json!({"schema": 1, "scope": "repo"}),
        );
        let (h_line, h_hash) = seal(
            2,
            &g_hash,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        );
        let mut repo_bytes = g_line.clone();
        repo_bytes.extend_from_slice(&h_line);
        fs::write(common.join("agent-flow").join("control.jsonl"), &repo_bytes).expect("write");
        assert!(
            check_role_gate_hold(&state, "p1", Some(&common))
                .is_some_and(|why| why.contains("on hold"))
        );

        let (c_line, _) = seal(3, &h_hash, "hold.cleared", json!({"gen": 1}));
        repo_bytes.extend_from_slice(&c_line);
        fs::write(common.join("agent-flow").join("control.jsonl"), &repo_bytes).expect("write");
        assert_eq!(check_role_gate_hold(&state, "p1", Some(&common)), None);

        let (gg_line, gg_hash) = seal(
            1,
            &genesis_prev,
            "control.created",
            json!({"schema": 1, "scope": "global"}),
        );
        let (gh_line, gh_hash) = seal(
            2,
            &gg_hash,
            "hold.set",
            json!({"gen": 1, "mode": "pause", "by": "human"}),
        );
        let mut global_bytes = gg_line;
        global_bytes.extend_from_slice(&gh_line);
        fs::write(state.join("control.jsonl"), &global_bytes).expect("write global");
        assert!(
            check_role_gate_hold(&state, "global", None)
                .is_some_and(|why| why.contains("global hold"))
        );

        let (gc_line, _) = seal(3, &gh_hash, "hold.cleared", json!({"gen": 1}));
        global_bytes.extend_from_slice(&gc_line);
        fs::write(state.join("control.jsonl"), &global_bytes).expect("write global clear");
        assert_eq!(check_role_gate_hold(&state, "global", None), None);

        fs::write(state.join("control.jsonl"), b"not-json\n").expect("write corrupt global");
        assert!(check_role_gate_hold(&state, "global", None).is_some());

        let _ = fs::remove_file(state.join("control.jsonl"));
        fs::write(
            common.join("agent-flow").join("control.jsonl"),
            b"corrupt\n",
        )
        .expect("write corrupt repo");
        assert!(check_role_gate_hold(&state, "p1", Some(&common)).is_some());

        let _ = fs::remove_dir_all(&root);
    }
}
