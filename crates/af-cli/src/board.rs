//! `af status --board` and pure 12-row `card_state` projection (CONTRACTS.md §3.7, §8, §14).
//!
//! Strictly read-only: takes no locks, writes no files, creates no cgroups, and never reads a clock.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;
use std::{fs, io};

use af_core::decision::{Decision, WaitOn};
use af_core::ledger::Record;
use af_core::record::Payload;
use af_core::recovery::{self, Class, Exit};
use af_sandbox::cgroup::Root;
use rustix::fs::{Mode, OFlags, fstat};
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, ControlState};
use crate::lifecycle::StatusOpts;
use crate::runsel;
use crate::scope;

/// Schema version of `af status --board` output (CONTRACTS.md §3.7).
pub const BOARD_SCHEMA: &str = "af-board/1";

/// Pure inputs to the 12-row card state function (CONTRACTS.md §8).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardStateInput {
    /// Row 1: associated request has a `start.cancelled` tombstone.
    pub req_tombstoned: bool,
    /// Row 2: run has a committed genesis (`run.created` / non-empty regular ledger file).
    pub has_genesis: bool,
    /// Rows 3–4, 7–8: `"live" | "done" | "aborted" | "paused" | "held" | "unknown"`.
    pub desired: &'static str,
    /// Row 3: `cleanup.pending` is non-empty.
    pub has_pending_cleanup: bool,
    /// Row 5: `pr.merged{run}` exists in control ledger.
    pub pr_merged: bool,
    /// Row 6: `pr.opened{run}` exists in control ledger.
    pub pr_opened: bool,
    /// Row 9: `"none" | "human_approval" | "human_decision" | "spec"`.
    pub waiting_on: &'static str,
    /// Row 10: recovery class is abort-only (`af-core::recovery.rs:44-65`), `runtime_replaced`, or unreadable ledger.
    pub abort_only_recovery: bool,
    /// Row 11: at least one cgroup leaf in this run's scope has live members.
    pub has_active_leaf_members: bool,
}

/// Pure 12-row card state function (CONTRACTS.md §8). First matching row wins.
/// Never reads a clock or touches the filesystem.
pub fn card_state(input: &CardStateInput) -> &'static str {
    if input.req_tombstoned {
        return "CANCELLED";
    }
    if !input.has_genesis {
        return "QUEUED";
    }
    if input.desired == "aborted" && input.has_pending_cleanup {
        return "ABORTING";
    }
    if input.desired == "aborted" {
        return "CANCELLED";
    }
    if input.pr_merged {
        return "MERGED";
    }
    if input.pr_opened {
        return "PR_OPEN";
    }
    if input.desired == "done" {
        return "READY_TO_MERGE";
    }
    if matches!(input.desired, "paused" | "held") {
        return "PAUSED";
    }
    if input.waiting_on != "none" {
        return "NEEDS_YOU";
    }
    if input.abort_only_recovery {
        return "BLOCKED";
    }
    if input.has_active_leaf_members {
        return "WORKING";
    }
    "IDLE"
}

/// True when `leaf_name` is an auxiliary/control leaf (`verify-*`, `provision-*`, `review-*`, `control-*`).
pub fn is_aux_leaf(name: &str) -> bool {
    name.starts_with("verify-")
        || name.starts_with("provision-")
        || name.starts_with("review-")
        || name.starts_with("control-")
}

/// True if the supervisor recorded in `<run_dir>/scope/<leaf>.json` is alive and NOT stopped
/// (`T`/`t`/`Z`/`X`/`x`), matching `start_time` and `boot_id` (CONTRACTS.md §4.4, §6.6).
pub fn leaf_supervisor_alive_ro(common: &Path, run_id: &str, leaf_name: &str) -> bool {
    match scope::read_receipt_checked(common, run_id, leaf_name) {
        Ok(Some(receipt)) => {
            scope::receipt_supervisor_alive(&receipt)
                && control::pid_is_alive_not_stopped(
                    receipt.supervisor.pid,
                    Some(receipt.supervisor.start_time),
                    Some(&receipt.boot_id),
                )
        }
        _ => false,
    }
}

/// Unified leaf owner liveness used by BOTH `board.rs` and `control.rs::reconcile_one_run`
/// (#167 M5, #168 m1):
/// - For `control-<pid>`, requires `<pid>` to be alive (not stopped) AND an actual member of
///   that `control-<pid>` leaf (or backed by a live supervisor receipt).
/// - For `verify-*`/`provision-*`/`review-*` and worker leaves, checks that leaf's own
///   supervisor receipt (`leaf_supervisor_alive_ro`); an unrelated live `control-*` never
///   masks a dead `verify-*` leaf.
pub fn leaf_owner_alive_in_leaf_ro(
    common: &Path,
    run_id: &str,
    leaf: &af_sandbox::cgroup::Leaf,
) -> bool {
    let leaf_name = leaf.name();
    // Ownership preserves stopped (`T`/`t`) and transient `/proc` errors matching `reconcile_live`/`done` (#189 #8)!
    match scope::read_receipt_checked(common, run_id, leaf_name) {
        Ok(Some(receipt)) => return scope::receipt_supervisor_alive(&receipt),
        Ok(None) => {}
        Err(_) => return true,
    }
    if let Some(pid_str) = leaf_name.strip_prefix("control-")
        && let Ok(pid) = pid_str.parse::<u32>()
    {
        return control::pid_alive_preserve_stopped(pid).unwrap_or(true)
            && leaf.members().is_ok_and(|ms| ms.contains(&pid));
    }
    false
}

/// Result of probing `<common>/agent-flow/runs/<run_id>/ledger.jsonl` via dirfd chain (#167 B3).
/// Distinguishes genuine absence (`ENOENT`) from corrupt/empty/FIFO/symlink/unreadable ledgers
/// so unreadable runs NEVER disappear from the board or enter `live` cleanup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GenesisProbe {
    Present,
    Absent,
    Unreadable,
}

/// Open `<common>/agent-flow/runs/<run_id>` strictly via `O_DIRECTORY | O_NOFOLLOW` dirfd chain (#167 M9).
fn open_run_dir_fd_ro(
    common: &Path,
    run_id: &str,
) -> Result<rustix::fd::OwnedFd, rustix::io::Errno> {
    let common_fd = rustix::fs::open(
        common,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let af_fd = rustix::fs::openat(
        &common_fd,
        "agent-flow",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    let runs_fd = rustix::fs::openat(
        &af_fd,
        "runs",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    rustix::fs::openat(
        &runs_fd,
        run_id,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )
}

/// Strictly symlink-safe check that `<common>/agent-flow/runs/<run_id>` is a real directory
/// (never follows symlinks, #158 M9, #167 M9).
fn run_dir_is_real_dir(common: &Path, run_id: &str) -> Option<PathBuf> {
    let _run_fd = open_run_dir_fd_ro(common, run_id).ok()?;
    Some(common.join("agent-flow").join("runs").join(run_id))
}

/// Probe `<common>/agent-flow/runs/<run_id>/ledger.jsonl` via pinned dirfd chain (#167 B3).
/// Verifies regular file, non-empty, and first line parses as `run.created`.
pub fn probe_genesis_ro(common: &Path, run_id: &str) -> GenesisProbe {
    use std::io::Read as _;
    let run_fd = match open_run_dir_fd_ro(common, run_id) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return GenesisProbe::Absent,
        Err(_) => return GenesisProbe::Unreadable,
    };
    let fd = match rustix::fs::openat(
        &run_fd,
        "ledger.jsonl",
        OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => fd,
        Err(rustix::io::Errno::NOENT) => return GenesisProbe::Absent,
        Err(_) => return GenesisProbe::Unreadable,
    };
    let Ok(st) = fstat(&fd) else {
        return GenesisProbe::Unreadable;
    };
    if (st.st_mode & 0o170000) != 0o100000 || st.st_size <= 0 {
        return GenesisProbe::Unreadable;
    }
    let f = fs::File::from(fd);
    let mut head = Vec::new();
    if f.take(64 * 1024).read_to_end(&mut head).is_err() {
        return GenesisProbe::Unreadable;
    }
    let first_line = head.split(|&byte| byte == b'\n').next().unwrap_or(&[]);
    let Ok(val) = serde_json::from_slice::<Value>(first_line) else {
        return GenesisProbe::Unreadable;
    };
    if val.get("type").and_then(Value::as_str) == Some("run.created") {
        GenesisProbe::Present
    } else {
        GenesisProbe::Unreadable
    }
}

struct LeafInfo {
    name: String,
    members: usize,
    populated: bool,
    supervisor_alive: bool,
    owner_alive: bool,
}

struct RunScopeView {
    frozen: bool,
    leaves: Vec<LeafInfo>,
    scope_exists: bool,
    scope_error: bool,
    unscoped: bool,
    has_members: bool,
    state_root: Option<PathBuf>,
}

fn inspect_run_scope_ro(common: &Path, run_dir: &Path, run_id: &str) -> RunScopeView {
    let mut view = RunScopeView {
        frozen: false,
        leaves: Vec::new(),
        scope_exists: false,
        scope_error: false,
        unscoped: false,
        has_members: false,
        state_root: None,
    };
    let mut no_scope_json = false;
    match af_sandbox::cgroup::read_scope_json(run_dir) {
        Ok(Some(sj)) => {
            if let Some(sr) = sj.state_root
                && !sr.as_os_str().is_empty()
            {
                view.state_root = Some(sr);
            }
        }
        Ok(None) => {
            no_scope_json = true;
        }
        Err(_) => {
            view.scope_error = true;
            return view;
        }
    }
    let root = match Root::from_run(run_dir) {
        Ok(Some(r)) => r,
        Ok(None) => {
            view.unscoped = no_scope_json;
            return view;
        }
        Err(ref e) if e.kind() == std::io::ErrorKind::NotFound => {
            view.unscoped = no_scope_json;
            return view;
        }
        Err(_) => {
            view.scope_error = true;
            return view;
        }
    };
    let sc = match root.open_scope(run_id) {
        Ok(Some(s)) => s,
        Ok(None) => return view,
        Err(_) => {
            view.scope_error = true;
            return view;
        }
    };
    view.scope_exists = true;
    view.frozen = sc.frozen().unwrap_or(false);
    let mut leaves = match sc.leaves() {
        Ok(l) => l,
        Err(_) => {
            view.scope_error = true;
            return view;
        }
    };
    leaves.sort_by(|a, b| a.name().cmp(b.name()));
    for leaf in leaves {
        let name = leaf.name().to_owned();
        let members = leaf.members().unwrap_or_default().len();
        let populated = members > 0 || leaf.populated().unwrap_or(false);
        if populated {
            view.has_members = true;
        }
        let supervisor_alive = leaf_supervisor_alive_ro(common, run_id, &name);
        let owner_alive = leaf_owner_alive_in_leaf_ro(common, run_id, &leaf);
        view.leaves.push(LeafInfo {
            name,
            members,
            populated,
            supervisor_alive,
            owner_alive,
        });
    }
    if !view.has_members && sc.populated().unwrap_or(false) {
        view.has_members = true;
    }
    view
}

fn run_verify_dir_or_cache_exists(common: &Path, run_id: &str, state_root: Option<&Path>) -> bool {
    scope::has_residual_verify_or_cache(common, run_id, state_root)
}

fn run_orphaned_dead_receipts_exist(
    common: &Path,
    run_id: &str,
    active_leaves: &[LeafInfo],
) -> bool {
    let Ok(run_fd) = open_run_dir_fd_ro(common, run_id) else {
        return false;
    };
    let Ok(scope_fd) = rustix::fs::openat(
        &run_fd,
        "scope",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(dir) = rustix::fs::Dir::read_from(&scope_fd) else {
        return false;
    };
    for entry in dir.flatten() {
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        let Some(leaf_name) = name.strip_suffix(".json") else {
            continue;
        };
        if active_leaves.iter().any(|l| l.name == leaf_name) {
            continue;
        }
        match scope::read_receipt_checked(common, run_id, leaf_name) {
            Ok(Some(receipt)) if !scope::receipt_supervisor_alive(&receipt) => return true,
            _ => {}
        }
    }
    false
}

fn run_receipts_exist(common: &Path, run_id: &str) -> bool {
    let Ok(run_fd) = open_run_dir_fd_ro(common, run_id) else {
        return false;
    };
    let Ok(scope_fd) = rustix::fs::openat(
        &run_fd,
        "scope",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) else {
        return false;
    };
    let Ok(dir) = rustix::fs::Dir::read_from(&scope_fd) else {
        return false;
    };
    for entry in dir.flatten() {
        if let Ok(name) = entry.file_name().to_str()
            && name.ends_with(".json")
        {
            return true;
        }
    }
    false
}

fn intent_tmp_owner_is_dead(name: &str) -> bool {
    // Expected format: `abort.intent.<pid>.<start_time>.tmp` (or `abort.intent.<pid>.tmp`).
    let Some(mid) = name
        .strip_prefix("abort.intent.")
        .and_then(|s| s.strip_suffix(".tmp"))
    else {
        return false;
    };
    let mut parts = mid.split('.');
    let Some(pid) = parts.next().and_then(|s| s.parse::<u32>().ok()) else {
        return true;
    };
    if let Some(st) = parts.next().and_then(|s| s.parse::<u64>().ok()) {
        !af_sandbox::supervise::still_running(pid, st)
    } else {
        !control::pid_is_alive_not_stopped(pid, None, None)
    }
}

fn run_has_stale_files(run_dir: &Path, timer_cap: Duration) -> bool {
    let Ok(entries) = fs::read_dir(run_dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with("abort.intent.")
            && name.ends_with(".tmp")
            && intent_tmp_owner_is_dead(&name)
        {
            return true;
        }
        if name == "guard.pid" && !control::run_guard_is_valid(run_dir) {
            return true;
        }
        if name == "timer.unit" && !control::timer_unit_is_active_bounded(run_dir, timer_cap) {
            return true;
        }
        if crate::reconcile::is_dead_leader_ff_tmp(&name)
            || crate::reconcile::is_dead_owner_tmp(&name)
        {
            return true;
        }
        if let Some(lock_name) = name.strip_suffix(".owner") {
            let lock_status = control::read_lock_status_ro(&run_dir.join(lock_name));
            if lock_status["held"].as_bool() != Some(true) {
                return true;
            }
        }
    }
    false
}

fn run_index_lock_exists(common: &Path, records: Option<&[Record]>) -> bool {
    let Some(recs) = records else {
        return false;
    };
    let Some((_, wt_path, _, _)) = runsel::integration_ws(recs) else {
        return false;
    };
    !matches!(
        crate::reconcile::check_registered_index_lock_ro(common, &wt_path),
        Ok(false)
    )
}

/// Authoritative CONTRACTS.md §2.4 `desired` state for `run_id` (shared by `board` & `reconcile`).
pub fn run_desired_ro(common: &Path, run_id: &str) -> &'static str {
    let probe = probe_genesis_ro(common, run_id);
    let Some(run_dir) = run_dir_is_real_dir(common, run_id) else {
        return "unknown";
    };
    let has_genesis = probe != GenesisProbe::Absent;
    let recs = if probe == GenesisProbe::Present {
        control::read_run_ledger_checked(common, run_id)
            .ok()
            .flatten()
            .and_then(|bytes| {
                let r = af_core::ledger::read(&bytes, run_id);
                r.error.is_none().then_some(r.ledger.records)
            })
    } else {
        None
    };
    let analysis = analyze_run_records(&run_dir, has_genesis, recs.as_deref(), None, None);
    analysis.desired
}

struct RunAnalysis {
    has_genesis: bool,
    desired: &'static str,
    intent_pending: bool,
    has_intent: bool,
    ledger_unreadable: bool,
    origin: Option<String>,
    request_id: Option<String>,
    attempt: Value,
    waiting_on: &'static str,
    abort_only_recovery: bool,
}

fn analyze_run_records(
    run_dir: &Path,
    has_genesis: bool,
    records: Option<&[Record]>,
    fallback_origin: Option<String>,
    fallback_request: Option<String>,
) -> RunAnalysis {
    let has_intent = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
    let has_aborted_marker = fs::symlink_metadata(run_dir.join("aborted.json")).is_ok()
        || fs::symlink_metadata(run_dir.join("corrupt.aborted")).is_ok();
    let runtime_replaced = af_install::status::lock_replaced(run_dir);

    let mut has_done = false;
    let mut has_aborted = false;
    let mut origin = None;
    let mut request_id = None;
    if let Some(recs) = records {
        for r in recs {
            match &r.payload {
                Payload::RunDone(_) => has_done = true,
                Payload::RunAborted(_) => has_aborted = true,
                Payload::RunCreated(c) => {
                    if origin.is_none() {
                        origin = c.origin.clone();
                    }
                    if request_id.is_none() {
                        request_id = c.request_id.clone();
                    }
                }
                _ => {}
            }
        }
    }
    if origin.is_none() {
        origin = fallback_origin;
    }
    if request_id.is_none() {
        request_id = fallback_request;
    }

    let ledger_unreadable = has_genesis && records.is_none();

    // Exact CONTRACTS.md §2.4 precedence:
    // 1. run.aborted or aborted.json -> aborted
    // 2. run.done -> done (even if abort.intent exists)
    // 3. abort.intent -> aborted (pending promotion)
    // 4. unreadable ledger without markers -> unknown
    // 5. otherwise -> live
    let desired = if has_aborted || has_aborted_marker {
        "aborted"
    } else if has_done {
        "done"
    } else if has_intent {
        "aborted"
    } else if ledger_unreadable {
        "unknown"
    } else {
        "live"
    };
    let intent_pending = has_intent && !has_aborted && !has_done && !has_aborted_marker;

    let attempt = records.and_then(af_core::next::session_reserved).map_or(
        Value::Null,
        |res| json!({"task": res.task, "n": res.attempt}),
    );

    let mut waiting_on: &'static str = "none";
    let mut abort_only_recovery = runtime_replaced;
    if desired == "unknown" {
        abort_only_recovery = true;
    } else if desired == "live" && !runtime_replaced {
        match records {
            None => {
                abort_only_recovery = true;
            }
            Some(recs) => {
                if recovery::managed_unknown(recs) {
                    abort_only_recovery = true;
                } else {
                    let state = af_core::next::fold(recs);
                    match state.decide() {
                        Decision::Pause => {
                            waiting_on = if state.approval_due().is_some() {
                                "human_approval"
                            } else {
                                "human_decision"
                            };
                        }
                        Decision::Wait {
                            on: WaitOn::SpecDeltaPending,
                        } => {
                            waiting_on = "spec";
                        }
                        Decision::Wait {
                            on: WaitOn::UserDecisionPending,
                        } => {
                            waiting_on = "human_decision";
                        }
                        Decision::Blocked(ref b) => {
                            let acks_left = state.revision_ack_due().is_some();
                            let (class, exits) = recovery::classify(b, acks_left);
                            if class == Class::AbortOnly {
                                abort_only_recovery = true;
                            } else if exits.contains(&Exit::Approve) {
                                waiting_on = "human_approval";
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    RunAnalysis {
        has_genesis,
        desired,
        intent_pending,
        has_intent,
        ledger_unreadable,
        origin,
        request_id,
        attempt,
        waiting_on,
        abort_only_recovery,
    }
}

#[allow(clippy::too_many_arguments)]
fn run_cleanup_ro(
    leader: &Path,
    common: &Path,
    run_id: &str,
    analysis: &RunAnalysis,
    scope_view: &RunScopeView,
    records: Option<&[Record]>,
    lock_held: bool,
    timer_cap: Duration,
) -> (Vec<String>, Vec<&'static str>) {
    let run_dir = common.join("agent-flow").join("runs").join(run_id);
    let run_dir = run_dir.as_path();
    let mut pending = Vec::new();
    if scope_view.scope_error {
        pending.push("rmdir".to_owned());
    }
    match analysis.desired {
        "aborted" => {
            if analysis.intent_pending {
                if analysis.ledger_unreadable {
                    pending.push("ledger_unreadable".to_owned());
                } else {
                    pending.push("promote".to_owned());
                }
                if lock_held {
                    pending.push("lock_holder".to_owned());
                }
            }
            let mut any_populated_leaf = false;
            for leaf in &scope_view.leaves {
                if leaf.populated {
                    any_populated_leaf = true;
                    pending.push(format!("leaf:{}", leaf.name));
                }
            }
            if scope_view.scope_exists && !any_populated_leaf {
                pending.push("rmdir".to_owned());
            }
            if !matches!(crate::claim::exists_checked(leader, run_id), Ok(false)) {
                pending.push("claim".to_owned());
            }
            if !matches!(crate::journal::exists_checked(common, run_id), Ok(false)) {
                pending.push("start_journal".to_owned());
            }
            if run_verify_dir_or_cache_exists(common, run_id, scope_view.state_root.as_deref()) {
                pending.push("verify_dir".to_owned());
            }
            if run_receipts_exist(common, run_id) {
                pending.push("receipt".to_owned());
            }
            if run_index_lock_exists(common, records) {
                pending.push("index_lock".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false)) {
                pending.push("promote".to_owned());
            }
            if run_has_stale_files(run_dir, timer_cap) {
                pending.push("stale_files".to_owned());
            }
        }
        "done" => {
            if scope_view.frozen {
                pending.push("thaw".to_owned());
            }
            let end_workers_intent =
                fs::symlink_metadata(run_dir.join("end_workers.intent")).is_ok();
            let force_all = analysis.has_intent || end_workers_intent;
            for leaf in &scope_view.leaves {
                if is_aux_leaf(&leaf.name) || !leaf.owner_alive || force_all {
                    pending.push(format!("leaf:{}", leaf.name));
                }
            }
            if force_all {
                if scope_view.scope_exists && scope_view.leaves.is_empty() {
                    pending.push("rmdir".to_owned());
                }
                if run_verify_dir_or_cache_exists(common, run_id, scope_view.state_root.as_deref())
                {
                    pending.push("verify_dir".to_owned());
                }
                if run_receipts_exist(common, run_id) {
                    pending.push("receipt".to_owned());
                }
                if !matches!(crate::journal::exists_checked(common, run_id), Ok(false)) {
                    pending.push("start_journal".to_owned());
                }
                if run_index_lock_exists(common, records) {
                    pending.push("index_lock".to_owned());
                }
            } else if run_orphaned_dead_receipts_exist(common, run_id, &scope_view.leaves) {
                pending.push("receipt".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false))
                || run_has_stale_files(run_dir, timer_cap)
            {
                pending.push("stale_files".to_owned());
            }
        }
        "live" => {
            // CONTRACTS.md §6.1 `live`: thaw unrecorded freeze; flag dead-owner leaves and leftover
            // dead-aux verify/receipt residue (#167 M5, #189 #8, #9).
            if scope_view.frozen {
                pending.push("thaw".to_owned());
            }
            for leaf in &scope_view.leaves {
                if !leaf.owner_alive {
                    pending.push(format!("leaf:{}", leaf.name));
                }
            }
            if run_orphaned_dead_receipts_exist(common, run_id, &scope_view.leaves) {
                pending.push("receipt".to_owned());
            }
            if fs::symlink_metadata(run_dir.join("verify.cleanup.pending")).is_ok() {
                pending.push("verify_dir".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false)) {
                pending.push("promote".to_owned());
            }
            if run_has_stale_files(run_dir, timer_cap) {
                pending.push("stale_files".to_owned());
            }
        }
        "paused" | "held" => {
            if scope_view.frozen {
                pending.push("thaw".to_owned());
            }
            for leaf in &scope_view.leaves {
                pending.push(format!("leaf:{}", leaf.name));
            }
            if run_orphaned_dead_receipts_exist(common, run_id, &scope_view.leaves) {
                pending.push("receipt".to_owned());
            }
            if fs::symlink_metadata(run_dir.join("verify.cleanup.pending")).is_ok()
                || run_verify_dir_or_cache_exists(common, run_id, scope_view.state_root.as_deref())
            {
                pending.push("verify_dir".to_owned());
            }
            if run_index_lock_exists(common, records) {
                pending.push("index_lock".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false)) {
                pending.push("promote".to_owned());
            }
            if run_has_stale_files(run_dir, timer_cap) {
                pending.push("stale_files".to_owned());
            }
        }
        _ => {
            if analysis.ledger_unreadable {
                pending.push("ledger_unreadable".to_owned());
            }
        }
    }

    let mut recovery = Vec::new();
    if !pending.is_empty() {
        if scope::has_live_supervisor(common, run_id) {
            recovery.push("supervisor");
        }
        if control::run_guard_is_valid(run_dir) {
            recovery.push("guard");
        }
        if control::timer_unit_is_active_bounded(run_dir, timer_cap) {
            recovery.push("timer");
        }
    }
    (pending, recovery)
}

/// Strictly read-only template scope summary for `af status --board` top-level `scope`.
fn template_scope_ro() -> Value {
    let env = af_install::state_root::Env::from_process();
    let Ok(state) = af_install::state_root::state_root(&env) else {
        return Value::Null;
    };
    let Ok(Some(root)) = Root::from_template(&state) else {
        return Value::Null;
    };
    json!({
        "grade": root.grade(),
        "root": root.path().to_string_lossy(),
    })
}

/// Read-only list of per-run pending cleanups for `af doctor` §3.10 and `af reconcile`.
pub fn pending_run_cleanups_ro(leader: &Path, common: &Path) -> Vec<Value> {
    pending_run_cleanups_ro_with_budget(leader, common, None, |_, _| {
        Some(Duration::from_millis(250))
    })
}

/// Strictly budget-bounded read-only pending cleanups (`#189 #14`, uses `runsel::all_quiet` `#189 #19`).
/// Kept clockless (CONTRACTS.md §8): callers supply `next_timer_cap(idx, total)` returning
/// `None` once their external budget/deadline is exhausted.
pub fn pending_run_cleanups_ro_with_budget(
    leader: &Path,
    common: &Path,
    only_run: Option<&str>,
    mut next_timer_cap: impl FnMut(u32, u32) -> Option<Duration>,
) -> Vec<Value> {
    let mut out = Vec::new();
    if next_timer_cap(0, 1).is_none() {
        return out;
    }
    let names: Vec<String> = if let Some(rid) = only_run {
        vec![rid.to_owned()]
    } else {
        match runsel::directory_ids(common) {
            Ok(names) => names,
            Err(e) => return vec![runsel::directory_error(e)],
        }
    };
    let views: BTreeMap<String, Vec<Record>> = runsel::all_quiet(leader, common)
        .into_iter()
        .filter_map(|v| Some((v.run, v.records?)))
        .collect();
    let total = u32::try_from(names.len().max(1)).unwrap_or(u32::MAX);
    for (idx, run_id) in names.into_iter().enumerate() {
        let idx_u32 = u32::try_from(idx).unwrap_or(u32::MAX);
        let Some(timer_cap) = next_timer_cap(idx_u32, total) else {
            break;
        };
        let probe = probe_genesis_ro(common, &run_id);
        let run_dir = common.join("agent-flow").join("runs").join(&run_id);
        let has_intent = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
        let has_aborted_marker = fs::symlink_metadata(run_dir.join("aborted.json")).is_ok();
        if probe == GenesisProbe::Absent && !has_intent && !has_aborted_marker {
            continue;
        }
        let has_genesis = probe != GenesisProbe::Absent;
        let recs = if probe == GenesisProbe::Present {
            views.get(&run_id).map(Vec::as_slice)
        } else {
            None
        };
        let analysis = analyze_run_records(&run_dir, has_genesis, recs, None, None);
        let scope_view = inspect_run_scope_ro(common, &run_dir, &run_id);
        let lock = control::read_lock_status_ro(&run_dir.join("ledger.lock"));
        let lock_held = lock["held"].as_bool() == Some(true);
        let (pending, recovery) = run_cleanup_ro(
            leader,
            common,
            &run_id,
            &analysis,
            &scope_view,
            recs,
            lock_held,
            timer_cap,
        );
        if !pending.is_empty() {
            out.push(json!({
                "run": run_id,
                "pending": pending,
                "recovery": recovery,
            }));
        }
    }
    out
}

fn collect_all_run_ids(common: &Path) -> io::Result<Vec<String>> {
    let runs_dir = common.join("agent-flow").join("runs");
    let mut names = runsel::directory_ids(common)?;
    names.retain(|name| {
        probe_genesis_ro(common, name) != GenesisProbe::Absent
            || fs::symlink_metadata(runs_dir.join(name).join("abort.intent")).is_ok()
    });
    Ok(names)
}

fn build_prs_view(ctl: &ControlState) -> Vec<Value> {
    let mut prs: Vec<Value> = ctl
        .prs_by_run
        .values()
        .map(|pr| {
            json!({
                "run": pr.run,
                "sha": pr.sha,
                "url": pr.url,
                "number": pr.number,
                "merged": ctl.merged_prs_by_run.contains_key(&pr.run),
            })
        })
        .collect();
    prs.sort_by(|a, b| {
        a["run"]
            .as_str()
            .unwrap_or("")
            .cmp(b["run"].as_str().unwrap_or(""))
    });
    prs
}

/// `af status --board [--run <id>]` (CONTRACTS.md §3.7).
pub fn status_board_cmd(opts: &StatusOpts) -> Outcome {
    if opts.summary {
        return Err((
            "status: --board and --summary cannot be combined".to_owned(),
            2,
        ));
    }
    if opts.all {
        return status_all_board_cmd(opts);
    }
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd)
        .map_err(|_| ("status --board: not inside a git repository".to_owned(), 2))?;
    let leader = af_install::target::leader_of(&common).ok_or_else(|| {
        (
            "status --board: repository has no leader checkout".to_owned(),
            2,
        )
    })?;

    let selected_run = if let Some(ref wt) = opts.select.worktree {
        let views = runsel::all(&leader, &common);
        let Some(v) = runsel::by_worktree(&views, wt) else {
            return Err((format!("no run has the integration workspace {wt:?}"), 2));
        };
        if let Some(ref r) = opts.select.run
            && r != &v.run
        {
            return Err((format!("--run and --worktree {wt} name different runs"), 2));
        }
        Some(v.run.clone())
    } else {
        opts.select.run.clone()
    };

    let self_info = control::self_info_json();
    let body = build_board_for_repo(&common, &leader, selected_run, &self_info)?;
    Ok((crate::line(&body), 0))
}

pub fn status_all_board_cmd(_opts: &StatusOpts) -> Outcome {
    let env = af_install::state_root::Env::from_process();
    let sr =
        af_install::state_root::state_root(&env).map_err(|e| (format!("state root: {e}"), 78))?;
    let projects = crate::registry::active_projects(&sr)?;
    let self_info = control::self_info_json();

    let mut projects_json = Vec::new();
    for (id, registration) in crate::registry::resolve_registrations(&sr, &projects) {
        let proj = &projects[&id];
        match registration {
            Ok(Some(common)) => {
                let leader =
                    af_install::target::leader_of(&common).unwrap_or_else(|| common.clone());
                match build_board_for_repo(&common, &leader, None, &self_info) {
                    Ok(inner_board) => {
                        projects_json.push(json!({
                            "id": proj.id,
                            "path": proj.path.display().to_string(),
                            "kit": inner_board["kit"],
                            "board": inner_board,
                        }));
                    }
                    Err(e) => {
                        projects_json.push(json!({
                            "id": proj.id,
                            "path": proj.path.display().to_string(),
                            "error": format!("{}: {}", e.1, e.0),
                        }));
                    }
                }
            }
            Ok(None) => {}
            Err((error, _)) => {
                projects_json.push(json!({
                    "id": proj.id,
                    "path": proj.path.display().to_string(),
                    "error": error,
                }));
            }
        }
    }

    let body = json!({
        "schema": BOARD_SCHEMA,
        "projects": projects_json,
        "global": {
            "hold": null,
            "roles": [],
        },
        "state_root": sr.display().to_string(),
        "self": self_info,
    });
    Ok((crate::line(&body), 0))
}

pub fn build_board_for_repo(
    common: &std::path::Path,
    leader: &std::path::Path,
    selected_run: Option<String>,
    self_info: &Value,
) -> Result<Value, (String, u8)> {
    let ctl_state = match control::read(common) {
        Ok(s) => s.unwrap_or_default(),
        Err(e) => return Err((format!("status --board: {e}"), 1)),
    };
    let all_run_ids =
        collect_all_run_ids(common).map_err(|e| (format!("status --board: {e}"), 1))?;
    if let Some(ref target) = selected_run
        && !all_run_ids.iter().any(|id| id == target)
    {
        return Err((format!("no such run: {target}"), 2));
    }

    let views_by_run: BTreeMap<String, Vec<Record>> = runsel::all_quiet(leader, common)
        .into_iter()
        .filter_map(|v| Some((v.run, v.records?)))
        .collect();

    // Compute card states for ALL runs before applying `--run` filter to `runs[]` so `cards[]`
    // never drops or misclassifies sibling runs.
    let mut runs_json = Vec::new();
    let mut run_card_states: BTreeMap<String, &'static str> = BTreeMap::new();
    let mut standalone_cards = Vec::new();

    for run_id in &all_run_ids {
        let Some(run_dir) = run_dir_is_real_dir(common, run_id) else {
            continue;
        };
        let probe = probe_genesis_ro(common, run_id);
        let has_genesis = probe != GenesisProbe::Absent;
        let recs = if probe == GenesisProbe::Present {
            views_by_run.get(run_id).map(Vec::as_slice)
        } else {
            None
        };
        let req_meta = ctl_state.request_for_run(run_id);
        let fallback_origin = req_meta
            .filter(|r| !r.origin.is_empty())
            .map(|r| r.origin.clone());
        let fallback_request = req_meta.map(|r| r.request_id.clone());
        let mut analysis = analyze_run_records(
            &run_dir,
            has_genesis,
            recs,
            fallback_origin,
            fallback_request,
        );
        if analysis.has_genesis && analysis.desired == "live" && ctl_state.hold.is_some() {
            analysis.desired = "held";
        }
        let scope_view = inspect_run_scope_ro(common, &run_dir, run_id);
        // Canonical run lock is `ledger.lock` (`store::LOCK_NAME`, CONTRACTS.md §1, §3.7, §6.5).
        let lock = control::read_lock_status_ro(&run_dir.join("ledger.lock"));
        let lock_held = lock["held"].as_bool() == Some(true);
        let (pending, recovery) = run_cleanup_ro(
            leader,
            common,
            run_id,
            &analysis,
            &scope_view,
            recs,
            lock_held,
            Duration::from_millis(250),
        );
        let pr_opened = ctl_state.prs_by_run.contains_key(run_id);
        let pr_merged = ctl_state.merged_prs_by_run.contains_key(run_id);
        // Exact CONTRACTS.md §8 row 1: associated request has a `start.cancelled` tombstone -> CANCELLED.
        let req_tombstoned =
            req_meta.is_some_and(|r| ctl_state.cancelled_by_id.contains_key(&r.request_id));
        let state = card_state(&CardStateInput {
            req_tombstoned,
            has_genesis: analysis.has_genesis,
            desired: analysis.desired,
            has_pending_cleanup: !pending.is_empty(),
            pr_merged,
            pr_opened,
            waiting_on: analysis.waiting_on,
            abort_only_recovery: analysis.abort_only_recovery,
            has_active_leaf_members: scope_view.has_members,
        });
        run_card_states.insert(run_id.clone(), state);

        let run_host = match analysis.origin.as_deref() {
            Some(origin) => ctl_state.host_for_origin(origin),
            None => req_meta.and_then(|req| req.host.as_deref()),
        };

        if analysis.has_genesis && analysis.origin.is_none() {
            standalone_cards.push(json!({
                "key": format!("run:{run_id}"),
                "origin": null,
                "title": req_meta.map(|req| &req.title),
                "provider": req_meta.map(|req| &req.provider),
                "request_id": analysis.request_id,
                "run": run_id,
                "card_state": state,
                "host": run_host,
            }));
        }

        if selected_run.as_deref().is_none_or(|t| t == run_id) {
            let leaves_json: Vec<Value> = scope_view
                .leaves
                .iter()
                .map(|l| {
                    json!({
                        "leaf": l.name,
                        "members": l.members,
                        "supervisor_alive": l.supervisor_alive,
                    })
                })
                .collect();
            runs_json.push(json!({
                "run": run_id,
                "desired": analysis.desired,
                "intent_pending": analysis.intent_pending,
                "origin": analysis.origin,
                "request_id": analysis.request_id,
                "attempt": analysis.attempt,
                "waiting_on": analysis.waiting_on,
                "host": run_host,
                "scope": {
                    "frozen": scope_view.frozen,
                    "leaves": leaves_json,
                },
                "cleanup": {
                    "pending": pending,
                    "recovery": recovery,
                },
                "lock": lock,
                "card_state": state,
            }));
        }
    }

    let guard_ok = control::request_guard_is_valid(common);
    let mut requests_json = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        let has_genesis = probe_genesis_ro(common, &req.run) != GenesisProbe::Absent;
        if has_genesis {
            continue;
        }
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = control::pending_for_request(common, req, cancelled, true);
        let mut recovery = Vec::new();
        if !pending.is_empty() && guard_ok {
            recovery.push("guard");
        }
        let state = card_state(&CardStateInput {
            req_tombstoned: cancelled,
            has_genesis: false,
            ..CardStateInput::default()
        });
        let refusal = ctl_state
            .cancelled_by_id
            .get(req_id)
            .and_then(|c| c.cause.strip_prefix("refused:").map(|s| s.to_owned()));
        if req.origin.is_empty() && refusal.is_some() {
            standalone_cards.push(json!({
                "key": format!("request:{}", req.request_id),
                "origin": null,
                "title": req.title,
                "provider": req.provider,
                "request_id": req.request_id,
                "run": null,
                "card_state": state,
                "host": req.host,
            }));
        }
        let req_state = if cancelled { "cancelled" } else { "queued" };
        requests_json.push(json!({
            "request_id": req.request_id,
            "origin": req.origin,
            "run": req.run,
            "title": req.title,
            "provider": req.provider,
            "host": req.host,
            "start_args": req.start_args.clone().unwrap_or_default(),
            "state": req_state,
            "refused": refusal,
            "card_state": state,
            "cleanup": {"pending": pending, "recovery": recovery},
        }));
    }

    // One card entry per origin (latest request for that origin), preserving K7 contract.
    let mut cards_by_origin: BTreeMap<String, Value> = BTreeMap::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if req.origin.is_empty() {
            continue;
        }
        let has_genesis = probe_genesis_ro(common, &req.run) != GenesisProbe::Absent;
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let cs = if has_genesis {
            run_card_states.get(&req.run).copied().unwrap_or("IDLE")
        } else {
            card_state(&CardStateInput {
                req_tombstoned: cancelled,
                has_genesis: false,
                ..CardStateInput::default()
            })
        };
        let host = ctl_state.host_for_origin(&req.origin);
        cards_by_origin.insert(
            req.origin.clone(),
            json!({
                "key": req.origin,
                "origin": req.origin,
                "title": req.title,
                "provider": req.provider,
                "request_id": req.request_id,
                "run": if has_genesis { Some(&req.run) } else { None },
                "card_state": cs,
                "host": host,
            }),
        );
    }
    let cards: Vec<Value> = cards_by_origin
        .into_values()
        .chain(standalone_cards)
        .collect();
    let prs = build_prs_view(&ctl_state);
    let scope_top = template_scope_ro();
    let hold_val = ctl_state.hold.map(
        |hold| json!({"gen": hold.generation, "mode": hold.mode, "scope": "repo", "drained": true}),
    );

    let repo_id = crate::registry::project_id(common)
        .map_err(|e| (format!("status --board: project id: {e}"), 1))?;
    let abs_repo = std::fs::canonicalize(leader).unwrap_or_else(|_| leader.to_path_buf());
    let (pj, pin_error) = match crate::registry::read_project_json(common) {
        Ok(pin) => (pin, None),
        Err((error, _)) => (None, Some(error)),
    };
    let (registered, registration_error) = match pin_error {
        Some(error) => (false, Some(error)),
        None => match crate::registry::pin_registered(leader, &repo_id, pj.as_ref()) {
            Ok(registered) => (registered, None),
            Err((error, _)) => (false, Some(error)),
        },
    };
    let remembered_sr = pj
        .map(|p| p.state_root.display().to_string())
        .unwrap_or_else(|| {
            let env = af_install::state_root::Env::from_process();
            af_install::state_root::state_root(&env)
                .map(|p| p.display().to_string())
                .unwrap_or_default()
        });
    let mut proj_val = json!({
        "id": repo_id,
        "path": abs_repo.display().to_string(),
        "registered": registered,
        "state_root": remembered_sr,
    });
    if let Some(error) = registration_error {
        proj_val["error"] = json!(error);
    }
    let machine_digest = crate::tools::machine_digest(Path::new(&remembered_sr));
    let kit = crate::registry::kit_summary(common, leader, machine_digest.as_deref());

    let body = json!({
        "schema": BOARD_SCHEMA,
        "runs": runs_json,
        "requests": requests_json,
        "cards": cards,
        "prs": prs,
        "scope": scope_top,
        "control": {
            "hold": hold_val,
        },
        "project": proj_val,
        "kit": kit,
        "self": self_info,
    });
    Ok(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn held_runs_keep_reporting_verify_cleanup() {
        let leader = std::env::temp_dir().join(format!("af-board-held-{}", std::process::id()));
        let common = leader.join(".git");
        let run = "01a1dcbe-1912-7b48-862d-19996bdc1a78";
        let dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("verify.cleanup.pending"), []).unwrap();
        let mut analysis = analyze_run_records(&dir, true, Some(&[]), None, None);
        analysis.desired = "held";
        let scope = inspect_run_scope_ro(&common, &dir, run);
        let (pending, _) = run_cleanup_ro(
            &leader,
            &common,
            run,
            &analysis,
            &scope,
            None,
            false,
            Duration::from_millis(1),
        );
        assert!(
            pending.iter().any(|item| item == "verify_dir"),
            "{pending:?}"
        );
        fs::remove_dir_all(leader).unwrap();
    }

    #[test]
    fn held_runs_report_live_leaves_and_index_lock() {
        let base_raw =
            std::env::temp_dir().join(format!("af-board-held-leaf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base_raw);
        fs::create_dir_all(base_raw.join("repo/.git/objects")).unwrap();
        fs::write(base_raw.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        let base = fs::canonicalize(&base_raw).unwrap();
        let leader = base.join("repo");
        let common = leader.join(".git");
        let run = "01a1dcbe-1912-7b48-862d-19996bdc1a78";
        let dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(dir.join("scope")).unwrap();
        fs::write(dir.join("verify.cleanup.pending"), []).unwrap();
        let dead_receipt = json!({
            "schema": 1,
            "state": "admitted",
            "run": run,
            "leaf": "worker-2",
            "role": "worker",
            "task": "main",
            "attempt": 1,
            "supervisor": {"pid": 999999999u32, "start_time": 1u64},
            "boot_id": "test-boot",
            "created": 1u64
        });
        fs::write(dir.join("scope/worker-2.json"), dead_receipt.to_string()).unwrap();

        let wt = base.join("wt");
        fs::create_dir_all(&wt).unwrap();
        let wt_entry = common.join("worktrees/wt");
        fs::create_dir_all(&wt_entry).unwrap();
        fs::write(
            wt_entry.join("gitdir"),
            format!("{}\n", wt.join(".git").display()),
        )
        .unwrap();
        fs::write(wt.join(".git"), format!("gitdir: {}\n", wt_entry.display())).unwrap();
        fs::write(wt_entry.join("index.lock"), []).unwrap();

        let recs = vec![Record {
            seq: 1,
            ts: "2026-11-23T00:00:00Z".to_owned(),
            kind: "ws.allocated".to_owned(),
            task: None,
            attempt: None,
            actor: af_core::record::Actor {
                kind: af_core::record::ActorKind::Controller,
                host: None,
                host_version: None,
                session_id: None,
                agent_id: None,
                user: None,
            },
            payload: Payload::WsAllocated(af_core::record::WsAllocated {
                ws: format!("int-{run}"),
                kind: af_core::record::WsKind::Integration,
                path: wt.to_string_lossy().into_owned(),
                branch: "main".to_owned(),
                base_oid: "0".repeat(40),
                host_registrations: None,
                skill_exports: None,
                identity: None,
            }),
            hash: "0".repeat(64),
        }];
        let mut analysis = analyze_run_records(&dir, true, Some(&recs), None, None);
        analysis.desired = "held";
        let scope = RunScopeView {
            frozen: false,
            leaves: vec![LeafInfo {
                name: "worker-1".to_owned(),
                members: 1,
                populated: true,
                supervisor_alive: true,
                owner_alive: true,
            }],
            scope_exists: true,
            scope_error: false,
            unscoped: false,
            has_members: true,
            state_root: None,
        };
        let (pending, _) = run_cleanup_ro(
            &leader,
            &common,
            run,
            &analysis,
            &scope,
            Some(&recs),
            false,
            Duration::from_millis(1),
        );
        assert!(
            pending.iter().any(|item| item == "leaf:worker-1"),
            "{pending:?}"
        );
        assert!(
            pending.iter().any(|item| item == "index_lock"),
            "{pending:?}"
        );
        assert!(
            pending.iter().any(|item| item == "verify_dir"),
            "{pending:?}"
        );
        assert!(pending.iter().any(|item| item == "receipt"), "{pending:?}");
        assert!(!pending.iter().any(|item| item == "claim"), "{pending:?}");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn board_registered_reflects_global_ledger_membership() {
        let base_raw = std::env::temp_dir().join(format!("af-board-reg-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base_raw);
        fs::create_dir_all(base_raw.join("repo/.git/objects")).unwrap();
        fs::write(base_raw.join("repo/.git/HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::create_dir_all(base_raw.join("s1")).unwrap();
        let base = fs::canonicalize(&base_raw).unwrap();
        let leader = base.join("repo");
        let common = leader.join(".git");
        let s1 = base.join("s1");
        let id = crate::registry::project_id(&common).unwrap();

        let seal = |mut rec: Value| -> Value {
            let h = af_core::ledger::sha256_hex(&af_core::ledger::canonical(&rec));
            rec["hash"] = json!(h);
            rec
        };
        let genesis = seal(json!({
            "seq": 1,
            "ts": "2026-11-23T00:00:00Z",
            "type": "control.created",
            "prev_hash": af_core::ledger::GENESIS,
            "payload": {"schema": 1, "scope": "global"}
        }));
        let added = seal(json!({
            "seq": 2,
            "ts": "2026-11-23T00:00:01Z",
            "type": "project.added",
            "prev_hash": genesis["hash"],
            "payload": {"id": id, "path": leader, "by": "ci"}
        }));
        let removed = seal(json!({
            "seq": 3,
            "ts": "2026-11-23T00:00:02Z",
            "type": "project.removed",
            "prev_hash": added["hash"],
            "payload": {"id": id, "path": leader, "by": "ci"}
        }));

        fs::create_dir_all(common.join("agent-flow")).unwrap();
        fs::write(
            common.join("agent-flow/project.json"),
            json!({"schema": 1, "id": id, "state_root": s1}).to_string(),
        )
        .unwrap();

        fs::write(s1.join("control.jsonl"), format!("{genesis}\n{added}\n")).unwrap();
        let active_board = build_board_for_repo(&common, &leader, None, &json!({})).unwrap();
        assert_eq!(active_board["project"]["registered"], true);

        fs::write(
            s1.join("control.jsonl"),
            format!("{genesis}\n{added}\n{removed}\n"),
        )
        .unwrap();
        let removed_board = build_board_for_repo(&common, &leader, None, &json!({})).unwrap();
        assert_eq!(removed_board["project"]["registered"], false);

        fs::write(s1.join("control.jsonl"), "{corrupt").unwrap();
        let damaged_board = build_board_for_repo(&common, &leader, None, &json!({})).unwrap();
        assert_eq!(damaged_board["project"]["registered"], false);
        assert_eq!(damaged_board["project"]["state_root"], json!(s1));
        assert!(
            damaged_board["project"]["error"]
                .as_str()
                .unwrap()
                .contains("global control ledger")
        );

        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn refused_request_without_an_origin_has_a_standalone_card() {
        let base = std::env::temp_dir().join(format!("af-board-refused-{}", std::process::id()));
        let common = base.join(".git");
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        let lock = control::TimedLock::acquire(
            &common.join("agent-flow/control.lock"),
            "test",
            Duration::from_secs(1),
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        let request = "16f20d8a-7911-41eb-9d56-118ad713b61f";
        let run = "01a1dcbe-1912-7b48-862d-19996bdc1a78";
        control::append_under_lock(
            &common,
            &lock,
            "start.requested",
            json!({
                "request_id": request, "origin": "", "run": run, "host": "terminal", "by": "ci",
            }),
        )
        .unwrap();
        control::append_under_lock(
            &common,
            &lock,
            "start.cancelled",
            json!({
                "request_id": request, "cause": "refused:dirty_leader",
            }),
        )
        .unwrap();
        drop(lock);

        let board = build_board_for_repo(&common, &base, None, &json!({})).unwrap();
        assert_eq!(board["requests"][0]["refused"], "dirty_leader");
        assert_eq!(
            board["cards"],
            json!([{
                "key": format!("request:{request}"), "origin": null, "title": null, "provider": null,
                "request_id": request, "run": null, "card_state": "CANCELLED", "host": "terminal",
            }])
        );
        fs::remove_dir_all(&base).unwrap();
    }

    fn base_live() -> CardStateInput {
        CardStateInput {
            req_tombstoned: false,
            has_genesis: true,
            desired: "live",
            has_pending_cleanup: false,
            pr_merged: false,
            pr_opened: false,
            waiting_on: "none",
            abort_only_recovery: false,
            has_active_leaf_members: false,
        }
    }

    #[test]
    fn card_state_all_12_rows_in_precedence_order() {
        assert_eq!(
            card_state(&CardStateInput {
                req_tombstoned: true,
                has_genesis: false,
                ..base_live()
            }),
            "CANCELLED"
        );
        assert_eq!(
            card_state(&CardStateInput {
                has_genesis: false,
                ..base_live()
            }),
            "QUEUED"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "aborted",
                has_pending_cleanup: true,
                ..base_live()
            }),
            "ABORTING"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "aborted",
                has_pending_cleanup: false,
                ..base_live()
            }),
            "CANCELLED"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "done",
                pr_merged: true,
                pr_opened: true,
                ..base_live()
            }),
            "MERGED"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "done",
                pr_opened: true,
                ..base_live()
            }),
            "PR_OPEN"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "done",
                ..base_live()
            }),
            "READY_TO_MERGE"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "paused",
                ..base_live()
            }),
            "PAUSED"
        );
        assert_eq!(
            card_state(&CardStateInput {
                desired: "held",
                ..base_live()
            }),
            "PAUSED"
        );
        for w in ["human_approval", "human_decision", "spec"] {
            assert_eq!(
                card_state(&CardStateInput {
                    waiting_on: w,
                    abort_only_recovery: true,
                    has_active_leaf_members: true,
                    ..base_live()
                }),
                "NEEDS_YOU"
            );
        }
        assert_eq!(
            card_state(&CardStateInput {
                abort_only_recovery: true,
                has_active_leaf_members: true,
                ..base_live()
            }),
            "BLOCKED"
        );
        assert_eq!(
            card_state(&CardStateInput {
                has_active_leaf_members: true,
                ..base_live()
            }),
            "WORKING"
        );
        assert_eq!(card_state(&base_live()), "IDLE");
    }
}
