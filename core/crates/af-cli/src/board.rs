//! `af status --board` and pure 12-row `card_state` projection (CONTRACTS.md §3.7, §8, §14).
//!
//! Strictly read-only: takes no locks, writes no files, creates no cgroups, and never reads a clock.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use std::{fs, io};

use af_core::decision::{Decision, WaitOn};
use af_core::ledger::Record;
use af_core::record::Payload;
use af_core::recovery::{self, Class, Exit};
use af_sandbox::cgroup::Root;
use rustix::fs::{AtFlags, Mode, OFlags, fstat};
use serde_json::{Value, json};

use crate::Outcome;
use crate::control::{self, ControlState};
use crate::lifecycle::StatusOpts;
use crate::principal::{self, Principal, ScopeClass};
use crate::runsel;
use crate::scope;
use crate::store::{
    PREPARED_LEDGER_SYNC, RunDir, is_owned_prepared_ledger, is_prepared_ledger_name,
};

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
    membership_complete: bool,
    supervisor_alive: bool,
    owner_alive: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScopePresence {
    Absent,
    Active,
    NoActiveScope,
    Unscoped,
}

struct RunScopeView {
    frozen: bool,
    leaves: Vec<LeafInfo>,
    presence: ScopePresence,
    scope_error: bool,
    membership_complete: bool,
    has_members: bool,
    state_root: Option<PathBuf>,
    grade: Option<String>,
    is_grade_d: bool,
}

enum ScopeInspection {
    Board,
    Cleanup,
}

fn inspect_run_scope_ro(
    common: &Path,
    _run_dir: &Path,
    run_id: &str,
    inspection: ScopeInspection,
    worktree: Option<&Path>,
    deadline: Instant,
) -> RunScopeView {
    #[cfg(not(target_os = "macos"))]
    let _ = inspection;
    let mut view = RunScopeView {
        frozen: false,
        leaves: Vec::new(),
        presence: ScopePresence::Absent,
        scope_error: false,
        membership_complete: true,
        has_members: false,
        state_root: None,
        grade: None,
        is_grade_d: false,
    };
    match scope::read_run_scope_json(common, run_id) {
        Ok(Some(sj)) => {
            view.is_grade_d = cfg!(target_os = "macos") && sj.grade == af_sandbox::cgroup::GRADE_D;
            view.grade = Some(sj.grade.clone());
            if let Some(sr) = sj.state_root
                && !sr.as_os_str().is_empty()
            {
                view.state_root = Some(sr);
            }
            if sj.grade == af_sandbox::cgroup::GRADE_C {
                view.presence = ScopePresence::Absent;
                let Ok(receipts) = scope::list_grade_c_receipts_until(common, run_id, deadline)
                else {
                    view.scope_error = true;
                    return view;
                };
                let mut any_members = false;
                for (lname, receipt) in receipts {
                    let supervisor_alive = scope::receipt_supervisor_alive(&receipt);
                    let Ok(members) = scope::count_grade_c_leaf_members(
                        common, run_id, &receipt, worktree, deadline,
                    ) else {
                        view.scope_error = true;
                        break;
                    };
                    let populated = members > 0;
                    if populated {
                        any_members = true;
                    }
                    view.leaves.push(LeafInfo {
                        name: lname,
                        members,
                        populated,
                        membership_complete: true,
                        supervisor_alive,
                        owner_alive: supervisor_alive,
                    });
                }
                view.has_members = any_members;
                view.frozen = matches!(
                    scope::grade_c_group_state(common, run_id, None, deadline),
                    Ok((true, true))
                );
                return view;
            }
        }
        Ok(None) => {}
        Err(_) => {
            view.scope_error = true;
            return view;
        }
    }
    #[cfg(target_os = "macos")]
    if view.is_grade_d {
        let Ok(leaf_names) = scope::list_receipt_names(common, run_id) else {
            view.scope_error = true;
            return view;
        };
        let allow_partial = matches!(inspection, ScopeInspection::Board);
        let mut all_frozen = true;
        for leaf_name in leaf_names {
            match scope::read_receipt_checked(common, run_id, &leaf_name) {
                Ok(Some(r)) => {
                    let observation = if allow_partial {
                        scope::observe_grade_d_leaf_members_ro(&r)
                    } else {
                        scope::grade_d_leaf_members(&r).map(|members| (members, true))
                    };
                    let Ok((members_vec, membership_complete)) = observation else {
                        view.scope_error = true;
                        if !allow_partial {
                            return view;
                        }
                        continue;
                    };
                    view.membership_complete &= membership_complete;
                    let members = members_vec.len();
                    let populated = !members_vec.is_empty();
                    if populated {
                        view.has_members = true;
                        if r.role != "control"
                            && !members_vec
                                .iter()
                                .all(|&pid| af_sandbox::groups::proc_is_stopped(pid))
                        {
                            all_frozen = false;
                        }
                    }
                    let supervisor_alive = leaf_supervisor_alive_ro(common, run_id, &leaf_name);
                    let owner_alive = scope::receipt_supervisor_alive(&r);
                    view.leaves.push(LeafInfo {
                        name: leaf_name,
                        members,
                        populated,
                        membership_complete,
                        supervisor_alive,
                        owner_alive,
                    });
                }
                Ok(None) => {}
                Err(_) => {
                    view.scope_error = true;
                }
            }
        }
        view.presence = if view.leaves.is_empty() {
            ScopePresence::Absent
        } else {
            ScopePresence::Active
        };
        view.frozen = view.has_members
            && all_frozen
            && view.membership_complete
            && (!allow_partial || !view.scope_error);
        return view;
    }
    let lookup = scope::lookup_run_scope(common, run_id);
    view.presence = match &lookup {
        scope::RunScopeLookup::Active { .. } => ScopePresence::Active,
        scope::RunScopeLookup::NoActiveScope { .. } => ScopePresence::NoActiveScope,
        scope::RunScopeLookup::Unscoped => ScopePresence::Unscoped,
        scope::RunScopeLookup::ActiveGradeC { .. } | scope::RunScopeLookup::Error(_) => {
            ScopePresence::Absent
        }
    };
    view.scope_error = matches!(lookup, scope::RunScopeLookup::Error(_));
    if view.state_root.is_none() {
        view.state_root = lookup.pinned_state_root().map(Path::to_path_buf);
    }
    let scope::RunScopeLookup::Active { scope: sc, .. } = lookup else {
        return view;
    };
    match sc.frozen() {
        Ok(frozen) => view.frozen = frozen,
        Err(_) => view.scope_error = true,
    }
    let mut leaves = match sc.leaves() {
        Ok(l) => l,
        Err(_) => {
            view.scope_error = true;
            return view;
        }
    };
    af_core::sort::by(&mut leaves, &mut |a, b| a.name().cmp(b.name()));
    for leaf in leaves {
        let name = leaf.name().to_owned();
        let members = match leaf.members() {
            Ok(members) => members.len(),
            Err(_) => {
                view.scope_error = true;
                0
            }
        };
        let populated = members > 0
            || leaf.populated().unwrap_or_else(|_| {
                view.scope_error = true;
                true
            });
        if populated {
            view.has_members = true;
        }
        let supervisor_alive = leaf_supervisor_alive_ro(common, run_id, &name);
        let owner_alive = leaf_owner_alive_in_leaf_ro(common, run_id, &leaf);
        view.leaves.push(LeafInfo {
            name,
            members,
            populated,
            membership_complete: true,
            supervisor_alive,
            owner_alive,
        });
    }
    if !view.has_members {
        view.has_members = sc.populated().unwrap_or_else(|_| {
            view.scope_error = true;
            true
        });
    }
    view
}

fn run_verify_dir_or_cache_exists(
    common: &Path,
    run_id: &str,
    state_root: Option<&Path>,
    records: Option<&[Record]>,
) -> bool {
    scope::has_residual_verify_or_cache(common, run_id, state_root, records.unwrap_or_default())
}

fn read_run_receipts_dir(
    common: &Path,
    run_id: &str,
) -> rustix::io::Result<Option<rustix::fs::Dir>> {
    let run_fd = open_run_dir_fd_ro(common, run_id)?;
    match rustix::fs::openat(
        &run_fd,
        "scope",
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    ) {
        Ok(fd) => rustix::fs::Dir::read_from(&fd).map(Some),
        Err(rustix::io::Errno::NOENT) => Ok(None),
        Err(err) => Err(err),
    }
}

fn leaf_cancelled_task(records: Option<&[Record]>, leaf_name: &str) -> bool {
    records.is_some_and(|recs| {
        crate::scope::parse_task_leaf_name(leaf_name)
            .is_some_and(|(task, attempt)| crate::scope::attempt_cancelled(recs, task, attempt))
    })
}

fn run_orphaned_dead_receipts_exist(
    common: &Path,
    run_id: &str,
    active_leaves: &[LeafInfo],
    records: Option<&[Record]>,
) -> bool {
    let dir = match read_run_receipts_dir(common, run_id) {
        Ok(Some(dir)) => dir,
        Ok(None) => return false,
        Err(_) => return true,
    };
    for entry in dir {
        let Ok(entry) = entry else {
            return true;
        };
        let Ok(name) = entry.file_name().to_str() else {
            continue;
        };
        let lease = name.strip_suffix(".runtime");
        let Some(leaf_name) = name.strip_suffix(".json").or(lease) else {
            continue;
        };
        if active_leaves.iter().any(|l| l.name == leaf_name) {
            continue;
        }
        match scope::read_receipt_checked(common, run_id, leaf_name) {
            Ok(Some(receipt))
                if !scope::receipt_supervisor_alive(&receipt)
                    || leaf_cancelled_task(records, leaf_name) =>
            {
                return true;
            }
            Ok(None) if lease.is_some() => return true,
            Err(_) => return true,
            _ => {}
        }
    }
    false
}

fn run_receipts_exist(common: &Path, run_id: &str) -> bool {
    !matches!(scope::has_any_receipt(common, run_id), Ok(false))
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

fn run_has_stale_files(run_dir: &Path, lock_held: bool, timer_cap: Option<Duration>) -> bool {
    let entries = match fs::read_dir(run_dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return false,
        Err(_) => return true,
    };
    for entry in entries {
        let Ok(entry) = entry else {
            return true;
        };
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == PREPARED_LEDGER_SYNC {
            return true;
        }
        if !lock_held
            && is_prepared_ledger_name(&name)
            && rustix::fs::statat(
                rustix::fs::CWD,
                entry.path(),
                rustix::fs::AtFlags::SYMLINK_NOFOLLOW,
            )
            .is_ok_and(|stat| is_owned_prepared_ledger(&stat))
        {
            return true;
        }
        let Some(timer_cap) = timer_cap else {
            continue;
        };
        if name.starts_with("abort.intent.")
            && name.ends_with(".tmp")
            && intent_tmp_owner_is_dead(&name)
        {
            return true;
        }
        if name == "guard.pid" && !control::run_guard_is_valid(run_dir) {
            return true;
        }
        if name == "timer.unit"
            && !timer_cap.is_zero()
            && !control::timer_unit_is_active_bounded(run_dir, timer_cap)
        {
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
    if run_dir_is_real_dir(common, run_id).is_none() {
        return "unknown";
    }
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
    let Ok(hold) = control::check_held(common) else {
        return "unknown";
    };
    let analysis = analyze_run_records(
        common,
        run_id,
        has_genesis,
        recs.as_deref(),
        None,
        None,
        hold.as_ref(),
    );
    analysis.desired
}

struct RunAnalysis {
    has_genesis: bool,
    desired: &'static str,
    intent_pending: bool,
    pause_request: bool,
    has_intent: bool,
    invalid_abort_sidecar: bool,
    cancel_obligation: bool,
    ledger_unreadable: bool,
    origin: Option<String>,
    request_id: Option<String>,
    attempt: Value,
    waiting_on: &'static str,
    abort_only_recovery: bool,
}

fn analyze_run_records(
    common: &Path,
    run_id: &str,
    has_genesis: bool,
    records: Option<&[Record]>,
    fallback_origin: Option<String>,
    fallback_request: Option<String>,
    active_hold: Option<&control::HoldSet>,
) -> RunAnalysis {
    let run_dir = common.join("agent-flow").join("runs").join(run_id);
    let intent = scope::read_abort_intent(common, run_id);
    let marker = scope::valid_aborted_marker(common, run_id);
    let invalid_abort_sidecar = intent.is_err() || marker.is_err();
    let has_intent = matches!(intent, Ok(Some(_)));
    let has_legacy_marker = !active_hold.is_some_and(|h| h.mode == "cancel")
        && fs::symlink_metadata(run_dir.join("corrupt.aborted")).is_ok();
    let has_aborted_marker = matches!(marker, Ok(true)) || has_legacy_marker;
    let is_held = active_hold.is_some();
    let runtime_replaced = af_install::status::lock_replaced(&run_dir);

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
    let desired = if intent.is_err() {
        "unknown"
    } else if has_aborted || has_aborted_marker {
        "aborted"
    } else if has_done {
        "done"
    } else if has_intent {
        "aborted"
    } else if records.is_some_and(scope::ledger_is_paused) {
        "paused"
    } else if ledger_unreadable {
        "unknown"
    } else if is_held {
        "held"
    } else {
        "live"
    };
    let intent_pending = has_intent && !has_aborted && !has_done && !has_aborted_marker;
    let pause_request = if let Ok(Some(preq)) = scope::read_pause_request(common, run_id) {
        if crate::seams::disabled("req_owner_check") {
            true
        } else {
            !scope::pause_request_is_stale(common, &preq.request).unwrap_or(true)
        }
    } else {
        false
    };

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
        pause_request,
        has_intent,
        invalid_abort_sidecar,
        cancel_obligation: active_hold.is_some_and(|h| h.mode == "cancel")
            && crate::hold::cancel_covers(desired),
        ledger_unreadable,
        origin,
        request_id,
        attempt,
        waiting_on,
        abort_only_recovery,
    }
}

fn provider_block_value(
    records: &[Record],
    state: &af_core::next::State,
    decision: &Decision,
) -> Value {
    let Decision::Blocked(af_core::Blocked::ProviderUnavailable {
        category,
        retry_after,
        exhausted,
    }) = decision
    else {
        return Value::Null;
    };
    let error_seq = state.provider_block_error_seq();
    let err_rec = error_seq.and_then(|seq| records.iter().find(|r| r.seq == seq));
    let retry_at = if *exhausted {
        None
    } else {
        retry_after
            .zip(err_rec)
            .map(|(delta, rec)| crate::project::parse_ts_secs(&rec.ts).saturating_add(delta))
    };
    let category_str = serde_json::to_value(category)
        .ok()
        .and_then(|v| v.as_str().map(str::to_owned))
        .unwrap_or_else(|| "unknown".to_owned());
    json!({
        "category": category_str,
        "exhausted": *exhausted,
        "retry_at": retry_at,
        "error_seq": error_seq,
    })
}

#[allow(clippy::too_many_arguments)]
fn run_cleanup_ro(
    leader: &Path,
    common: &Path,
    run_id: &str,
    analysis: &RunAnalysis,
    scope_view: &RunScopeView,
    records: Option<&[Record]>,
    lock: &Value,
    timer_cap: Duration,
) -> (Vec<String>, Vec<&'static str>) {
    let run_dir = common.join("agent-flow").join("runs").join(run_id);
    let run_dir = run_dir.as_path();
    let lock_held = lock["held"].as_bool() == Some(true);
    let known_holder = lock_held && lock["unknown_holder"].as_bool() != Some(true);
    let mut pending = Vec::new();
    if analysis.invalid_abort_sidecar {
        pending.push("intent_durability".to_owned());
    }
    if analysis.cancel_obligation {
        pending.push("abort_intent".to_owned());
    }
    if scope_view.scope_error {
        pending.push("rmdir".to_owned());
    }
    if !matches!(scope::has_pause_request_residue(common, run_id), Ok(false)) {
        pending.push("pause.request".to_owned());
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
                if leaf.populated || !leaf.membership_complete {
                    any_populated_leaf = true;
                    pending.push(format!("leaf:{}", leaf.name));
                }
            }
            if scope_view.presence == ScopePresence::Active
                && !any_populated_leaf
                && !scope_view.is_grade_d
            {
                pending.push("rmdir".to_owned());
            }
            if !matches!(crate::claim::exists_checked(leader, run_id), Ok(false)) {
                pending.push("claim".to_owned());
            }
            if !matches!(crate::journal::exists_checked(common, run_id), Ok(false)) {
                pending.push("start_journal".to_owned());
            }
            let verify_pending =
                if records.is_none() && scope_view.presence == ScopePresence::Unscoped {
                    scope::has_residual_cache(common, run_id, scope_view.state_root.as_deref())
                } else {
                    run_verify_dir_or_cache_exists(
                        common,
                        run_id,
                        scope_view.state_root.as_deref(),
                        records,
                    )
                };
            if verify_pending {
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
            if run_has_stale_files(run_dir, known_holder, Some(timer_cap)) {
                pending.push("stale_files".to_owned());
            }
        }
        "done" => {
            if scope_view.frozen {
                pending.push("thaw".to_owned());
            }
            let end_workers_intent =
                runtime_entry_exists(&run_dir.join("end_workers.intent")).unwrap_or(true);
            let force_all = analysis.has_intent || end_workers_intent;
            for leaf in &scope_view.leaves {
                if is_aux_leaf(&leaf.name) || !leaf.owner_alive || force_all {
                    pending.push(format!("leaf:{}", leaf.name));
                }
            }
            if force_all {
                if scope_view.presence == ScopePresence::Active
                    && scope_view.leaves.is_empty()
                    && !scope_view.is_grade_d
                {
                    pending.push("rmdir".to_owned());
                }
                if run_verify_dir_or_cache_exists(
                    common,
                    run_id,
                    scope_view.state_root.as_deref(),
                    records,
                ) {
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
            } else if run_orphaned_dead_receipts_exist(common, run_id, &scope_view.leaves, records)
            {
                pending.push("receipt".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false))
                || run_has_stale_files(run_dir, known_holder, Some(timer_cap))
            {
                pending.push("stale_files".to_owned());
            }
        }
        "paused" => {
            if scope_view.frozen {
                pending.push("thaw".to_owned());
            }
            for leaf in &scope_view.leaves {
                pending.push(format!("leaf:{}", leaf.name));
            }
            if run_receipts_exist(common, run_id)
                || !matches!(
                    crate::store::RunDir::open(common, run_id)
                        .and_then(|dir| dir.has_checked("scope")),
                    Ok(false)
                )
            {
                pending.push("receipt".to_owned());
            }
            if fs::symlink_metadata(run_dir.join("verify.cleanup.pending")).is_ok()
                || (!scope_view.scope_error
                    && scope::has_residual_verify_for_run(
                        common,
                        run_id,
                        scope_view.state_root.as_deref(),
                        records.unwrap_or(&[]),
                    ))
            {
                pending.push("verify_dir".to_owned());
            }
            if run_index_lock_exists(common, records) {
                pending.push("index_lock".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false)) {
                pending.push("promote".to_owned());
            }
            if run_has_stale_files(run_dir, known_holder, Some(timer_cap)) {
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
                if !leaf.owner_alive || leaf_cancelled_task(records, &leaf.name) {
                    pending.push(format!("leaf:{}", leaf.name));
                }
            }
            if run_orphaned_dead_receipts_exist(common, run_id, &scope_view.leaves, records) {
                pending.push("receipt".to_owned());
            }
            if (matches!(
                scope_view.presence,
                ScopePresence::Active | ScopePresence::NoActiveScope
            ) && !matches!(
                crate::store::RunDir::open(common, run_id)
                    .and_then(|dir| dir.has_checked(scope::VERIFY_CLEANUP_MARKER)),
                Ok(false)
            )) || (scope_view.presence == ScopePresence::NoActiveScope
                && run_verify_dir_or_cache_exists(
                    common,
                    run_id,
                    scope_view.state_root.as_deref(),
                    records,
                ))
            {
                pending.push("verify_dir".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false)) {
                pending.push("promote".to_owned());
            }
            if run_has_stale_files(run_dir, known_holder, Some(timer_cap)) {
                pending.push("stale_files".to_owned());
            }
        }
        "held" => {
            if scope_view.frozen {
                pending.push("thaw".to_owned());
            }
            for leaf in &scope_view.leaves {
                pending.push(format!("leaf:{}", leaf.name));
            }
            if run_orphaned_dead_receipts_exist(common, run_id, &scope_view.leaves, records) {
                pending.push("receipt".to_owned());
            }
            if fs::symlink_metadata(run_dir.join("verify.cleanup.pending")).is_ok()
                || run_verify_dir_or_cache_exists(
                    common,
                    run_id,
                    scope_view.state_root.as_deref(),
                    records,
                )
            {
                pending.push("verify_dir".to_owned());
            }
            if run_index_lock_exists(common, records) {
                pending.push("index_lock".to_owned());
            }
            if !matches!(crate::leader_ff::has_pending_in_run_dir(run_dir), Ok(false)) {
                pending.push("promote".to_owned());
            }
            if run_has_stale_files(run_dir, known_holder, Some(timer_cap)) {
                pending.push("stale_files".to_owned());
            }
        }
        _ => {
            if analysis.ledger_unreadable {
                pending.push("ledger_unreadable".to_owned());
            }
            if run_has_stale_files(run_dir, known_holder, None) {
                pending.push("stale_files".to_owned());
            }
        }
    }

    if !pending.iter().any(|item| item == "receipt")
        && let Ok(run_fd) = open_run_dir_fd_ro(common, run_id)
        && !matches!(scope::receipt_cleanup_sync_pending(&run_fd), Ok(false))
    {
        pending.push("receipt".to_owned());
    }

    let mut recovery = Vec::new();
    if !pending.is_empty() {
        if scope::has_live_supervisor(common, run_id) {
            recovery.push("supervisor");
        }
        if control::run_guard_is_valid(run_dir) {
            recovery.push("guard");
        }
        if !timer_cap.is_zero() && control::timer_unit_is_active_bounded(run_dir, timer_cap) {
            recovery.push("timer");
        }
    }
    (pending, recovery)
}

/// Strictly read-only template scope summary for `af status --board` top-level `scope`.
fn template_scope_ro(common: &Path) -> Value {
    let Ok(state) = crate::registry::project_state_root(common) else {
        return Value::Null;
    };
    let Ok(Some(sj)) = af_sandbox::cgroup::read_scope_json(&state) else {
        return Value::Null;
    };
    if sj.grade == af_sandbox::cgroup::GRADE_A {
        let Ok(Some(root)) = Root::open_existing_path(&sj.root) else {
            return Value::Null;
        };
        return json!({"grade": root.grade(), "root": root.path().to_string_lossy()});
    }
    json!({
        "grade": sj.grade,
        "root": sj.root.to_string_lossy(),
        "guarantee": "best_effort",
    })
}

fn runtime_entry_exists(path: &Path) -> std::io::Result<bool> {
    match fs::symlink_metadata(path) {
        Ok(_) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AbortedMarkerKind {
    Absent,
    RegularFile,
    NonRegular,
}

fn resolve_unfinished_ledger(
    run_id: &str,
    marker: AbortedMarkerKind,
    ledger: control::LedgerState,
) -> Result<Option<af_core::Read>, String> {
    let has_aborted_marker = match marker {
        AbortedMarkerKind::RegularFile => true,
        AbortedMarkerKind::Absent => false,
        AbortedMarkerKind::NonRegular => {
            return Err(format!(
                "aborted.json for run {run_id} is not a regular file"
            ));
        }
    };
    match ledger {
        control::LedgerState::Valid(_, read) if !read.ledger.records.is_empty() => Ok(Some(read)),
        _ if has_aborted_marker => Ok(None),
        control::LedgerState::Valid(_, _) => Err(format!("empty ledger for run {run_id}")),
        control::LedgerState::Absent => Ok(None),
        control::LedgerState::Corrupt(why) => Err(why),
    }
}

pub fn run_unfinished_ro(leader: &Path, common: &Path, run_id: &str) -> Result<bool, String> {
    let run_fd = open_run_dir_fd_ro(common, run_id)
        .map_err(|e| format!("cannot inspect run {run_id}: {e}"))?;
    let run_dir = common.join("agent-flow").join("runs").join(run_id);
    let marker = match rustix::fs::statat(&run_fd, "aborted.json", AtFlags::SYMLINK_NOFOLLOW) {
        Ok(stat) if rustix::fs::FileType::from_raw_mode(stat.st_mode).is_file() => {
            AbortedMarkerKind::RegularFile
        }
        Ok(_) => AbortedMarkerKind::NonRegular,
        Err(rustix::io::Errno::NOENT) => AbortedMarkerKind::Absent,
        Err(e) => return Err(format!("cannot inspect aborted.json for run {run_id}: {e}")),
    };
    let read =
        resolve_unfinished_ledger(run_id, marker, control::run_ledger_state(common, run_id))?;
    for marker in ["abort.intent", "corrupt.aborted"] {
        runtime_entry_exists(&run_dir.join(marker))
            .map_err(|e| format!("cannot inspect {marker} for run {run_id}: {e}"))?;
    }
    let records = read.as_ref().map(|read| read.ledger.records.as_slice());
    let analysis = analyze_run_records(common, run_id, read.is_some(), records, None, None, None);
    if !matches!(analysis.desired, "aborted" | "done") {
        return Ok(true);
    }
    let worktree = records
        .and_then(runsel::integration_ws)
        .map(|(_, path, _, _)| path);
    let scope = inspect_run_scope_ro(
        common,
        &run_dir,
        run_id,
        ScopeInspection::Cleanup,
        worktree.as_deref(),
        Instant::now() + Duration::from_millis(250),
    );
    let lock = control::read_lock_status_ro(&run_dir.join("ledger.lock"));
    let (pending, _) = run_cleanup_ro(
        leader,
        common,
        run_id,
        &analysis,
        &scope,
        records,
        &lock,
        Duration::from_millis(250),
    );
    Ok(!pending.is_empty())
}

/// Read-only list of per-run pending cleanups for `af doctor` §3.10 and `af reconcile`.
pub fn pending_run_cleanups_ro(leader: &Path, common: &Path) -> Vec<Value> {
    pending_run_cleanups_ro_with_budget(leader, common, None, None, |_, _| {
        Some(Duration::from_millis(250))
    })
    .0
}

/// Strictly budget-bounded read-only pending cleanups (`#189 #14`, uses `runsel::all_quiet` `#189 #19`).
/// Kept clockless (CONTRACTS.md §8): callers supply `next_timer_cap(idx, total)` returning
/// `None` once their external budget/deadline is exhausted.
pub fn pending_run_cleanups_ro_with_budget(
    leader: &Path,
    common: &Path,
    only_run: Option<&str>,
    deadline: Option<Instant>,
    mut next_timer_cap: impl FnMut(u32, u32) -> Option<Duration>,
) -> (Vec<Value>, bool) {
    let mut out = Vec::new();
    if next_timer_cap(0, 1).is_none() {
        return (out, false);
    }
    let names: Vec<String> = if let Some(rid) = only_run {
        vec![rid.to_owned()]
    } else {
        let mut n = match runsel::directory_ids(common) {
            Ok(names) => names,
            Err(e) => return (vec![runsel::directory_error(e)], true),
        };
        if deadline.is_some_and(|dl| Instant::now() >= dl) {
            return (out, false);
        }
        af_core::sort::ord(&mut n);
        n
    };
    let views: BTreeMap<String, Vec<Record>> = if deadline.is_none() {
        af_core::sort::btree_map(
            runsel::all_quiet(leader, common)
                .into_iter()
                .filter_map(|v| Some((v.run, v.records?))),
        )
    } else {
        BTreeMap::new()
    };
    let active_hold = std::cell::OnceCell::new();
    let total = u32::try_from(names.len().max(1)).unwrap_or(u32::MAX);
    for (idx, run_id) in names.into_iter().enumerate() {
        let idx_u32 = u32::try_from(idx).unwrap_or(u32::MAX);
        let Some(mut timer_cap) = next_timer_cap(idx_u32, total) else {
            return (out, false);
        };
        let mut bounded_read = None;
        if let Some(dl) = deadline
            && probe_genesis_ro(common, &run_id) == GenesisProbe::Present
        {
            let now = Instant::now();
            let read_dl = now + dl.saturating_duration_since(now) / (total - idx_u32).max(1) / 2;
            match control::read_run_until(common, &run_id, read_dl) {
                Ok(Some(read)) if read.error.is_none() => bounded_read = Some(read),
                Err(why) if why == "timeout" => {
                    out.push(json!({"run": run_id, "pending": ["ledger_timeout"], "recovery": []}));
                    continue;
                }
                _ => {}
            }
            timer_cap = timer_cap.min(read_dl.saturating_duration_since(Instant::now()));
        }
        let active_hold =
            active_hold.get_or_init(|| crate::global_hold::effective_hold_as_hold_set(common));
        if let Some(row) = pending_run_cleanup_row_with_hold(
            leader,
            common,
            &run_id,
            timer_cap,
            active_hold.as_ref(),
            || {
                bounded_read
                    .as_ref()
                    .map(|read| read.ledger.records.as_slice())
                    .or_else(|| views.get(&run_id).map(Vec::as_slice))
            },
        ) {
            out.push(row);
        }
    }
    (out, true)
}

pub(crate) fn pending_run_cleanup_row<R: AsRef<[Record]>>(
    leader: &Path,
    common: &Path,
    run_id: &str,
    timer_cap: Duration,
    read_records: impl FnOnce() -> Option<R>,
) -> Option<Value> {
    let hold = crate::global_hold::effective_hold_as_hold_set(common);
    pending_run_cleanup_row_with_hold(
        leader,
        common,
        run_id,
        timer_cap,
        hold.as_ref(),
        read_records,
    )
}

fn pending_run_cleanup_row_with_hold<R: AsRef<[Record]>>(
    leader: &Path,
    common: &Path,
    run_id: &str,
    timer_cap: Duration,
    active_hold: Option<&control::HoldSet>,
    read_records: impl FnOnce() -> Option<R>,
) -> Option<Value> {
    let probe = probe_genesis_ro(common, run_id);
    let run_dir = common.join("agent-flow").join("runs").join(run_id);
    let has_intent = fs::symlink_metadata(run_dir.join("abort.intent")).is_ok();
    let has_aborted_marker = fs::symlink_metadata(run_dir.join("aborted.json")).is_ok();
    if probe == GenesisProbe::Absent && !has_intent && !has_aborted_marker {
        return None;
    }
    let records = (probe == GenesisProbe::Present)
        .then(read_records)
        .flatten();
    let recs = records.as_ref().map(AsRef::as_ref);
    let analysis = analyze_run_records(
        common,
        run_id,
        probe != GenesisProbe::Absent,
        recs,
        None,
        None,
        active_hold,
    );
    let deadline = Instant::now() + timer_cap;
    let worktree = recs
        .and_then(runsel::integration_ws)
        .map(|(_, path, _, _)| path);
    let scope_view = inspect_run_scope_ro(
        common,
        &run_dir,
        run_id,
        ScopeInspection::Cleanup,
        worktree.as_deref(),
        deadline,
    );
    let lock = control::read_lock_status_ro(&run_dir.join("ledger.lock"));
    let (pending, recovery) = run_cleanup_ro(
        leader,
        common,
        run_id,
        &analysis,
        &scope_view,
        recs,
        &lock,
        if scope_view.grade.as_deref() == Some(af_sandbox::cgroup::GRADE_C) {
            deadline.saturating_duration_since(Instant::now())
        } else {
            timer_cap
        },
    );
    (!pending.is_empty()).then(|| {
        json!({
            "run": run_id,
            "pending": pending,
            "recovery": recovery,
        })
    })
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
    af_core::sort::by(&mut prs, &mut |a, b| {
        a["run"]
            .as_str()
            .unwrap_or("")
            .cmp(b["run"].as_str().unwrap_or(""))
    });
    prs
}

fn insert_optional_exec_args(obj: &mut Value, req: Option<&control::StartRequested>) {
    if let Some(exec_args) = req
        .and_then(|r| r.exec_args.as_ref())
        .filter(|a| !a.is_empty())
    {
        obj["exec_args"] = json!(exec_args);
    }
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
    let body = build_board_for_repo(&leader, &common, &opts.select)?;
    Ok((crate::line(&body), 0))
}

pub(crate) fn build_board_for_repo(
    leader: &Path,
    common: &Path,
    select: &crate::lifecycle::Select,
) -> Result<Value, (String, u8)> {
    if let (Ok(sr), Ok(pid)) = (
        crate::capacity::resolve_effective_state_root(common),
        crate::capacity::project_id_for_common(common),
    ) {
        crate::capacity::read_project_max_live_runs(&sr, &pid)
            .map_err(|e| (format!("status --board: {e}"), 1))?;
    }
    let selected_run = if let Some(ref wt) = select.worktree {
        let views = runsel::all_quiet(leader, common);
        let view = runsel::by_worktree(&views, wt, select.run.as_deref())
            .map_err(|message| (message, 2))?;
        Some(view.run.clone())
    } else {
        select.run.clone()
    };

    let self_info = control::self_info_json();
    build_board_for_repo_with_self(common, leader, selected_run, &self_info)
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
        match proj.registration_for_display(registration) {
            Ok(Some(common)) => {
                let leader =
                    af_install::target::leader_of(&common).unwrap_or_else(|| common.clone());
                match build_board_for_repo_with_self(&common, &leader, None, &self_info) {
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
                    "path": crate::registry::display_registry_path(&proj.path),
                    "error": error,
                }));
            }
        }
    }

    let global_hold = crate::registry::read_global_hold(&sr).unwrap_or_default();
    let body = json!({
        "schema": BOARD_SCHEMA,
        "projects": projects_json,
        "global": {
            "hold": global_hold.to_board_json(),
            "roles": crate::roles::global_board_roles_ro(&sr),
        },
        "state_root": sr.display().to_string(),
        "self": self_info,
    });
    Ok((crate::line(&body), 0))
}

pub fn build_board_for_repo_with_self(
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

    let views_by_run: BTreeMap<String, Vec<Record>> = af_core::sort::btree_map(
        runsel::all_quiet(leader, common)
            .into_iter()
            .filter_map(|v| Some((v.run, v.records?))),
    );

    project_board_with_self(
        leader,
        common,
        selected_run.as_deref(),
        &all_run_ids,
        &ctl_state,
        self_info,
        &|run_id| {
            let probe = probe_genesis_ro(common, run_id);
            let records = if probe == GenesisProbe::Present {
                views_by_run.get(run_id).map(Vec::as_slice)
            } else {
                None
            };
            (probe, records)
        },
    )
}

#[cfg(test)]
pub(crate) fn project_board<'a>(
    leader: &Path,
    common: &Path,
    selected_run: Option<&str>,
    all_run_ids: &[String],
    ctl_state: &ControlState,
    records_for_run: impl Fn(&str) -> (GenesisProbe, Option<&'a [Record]>),
) -> Value {
    let self_info = control::self_info_json();
    project_board_with_self(
        leader,
        common,
        selected_run,
        all_run_ids,
        ctl_state,
        &self_info,
        &records_for_run,
    )
    .expect("project_board_with_self")
}

type BoardRecordsFn<'a, 'b> = &'b dyn Fn(&str) -> (GenesisProbe, Option<&'a [Record]>);

fn project_board_with_self<'a>(
    leader: &Path,
    common: &Path,
    selected_run: Option<&str>,
    all_run_ids: &[String],
    ctl_state: &ControlState,
    self_info: &Value,
    records_for_run: BoardRecordsFn<'a, '_>,
) -> Result<Value, (String, u8)> {
    // Compute card states for ALL runs before applying `--run` filter to `runs[]` so `cards[]`
    // never drops or misclassifies sibling runs.
    let mut runs_json = Vec::new();
    let mut run_card_states: Vec<(String, &'static str)> = Vec::new();
    let mut run_origins: Vec<(String, Option<String>)> = Vec::new();
    let mut run_hosts: Vec<(String, Option<String>)> = Vec::new();
    let mut standalone_cards = Vec::new();
    let inside_scope = principal::classify_scope(Some(common), None) != ScopeClass::Outside;
    let mut capacity_counted = 0u64;

    for run_id in all_run_ids {
        let Some(run_dir) = run_dir_is_real_dir(common, run_id) else {
            continue;
        };
        let (probe, recs) = records_for_run(run_id);
        let has_genesis = probe != GenesisProbe::Absent;
        let req_meta = ctl_state.request_for_run(run_id);
        let fallback_origin = req_meta
            .filter(|r| !r.origin.is_empty())
            .map(|r| r.origin.clone());
        let fallback_request = req_meta.map(|r| r.request_id.clone());
        let effective_hold_set = crate::global_hold::effective_hold_as_hold_set(common);
        let mut analysis = analyze_run_records(
            common,
            run_id,
            has_genesis,
            recs,
            fallback_origin,
            fallback_request,
            effective_hold_set.as_ref(),
        );
        if analysis.has_genesis && analysis.desired == "live" && effective_hold_set.is_some() {
            analysis.desired = "held";
        }
        let worktree = recs
            .and_then(runsel::integration_ws)
            .map(|(_, path, _, _)| path);
        let scope_view = inspect_run_scope_ro(
            common,
            &run_dir,
            run_id,
            ScopeInspection::Board,
            worktree.as_deref(),
            Instant::now() + Duration::from_secs(5),
        );
        let waiting = crate::project::compute_waiting(&crate::project::WaitingInput {
            run_id,
            desired: analysis.desired,
            waiting_on: analysis.waiting_on,
            records: recs,
            has_active_members: scope_view.has_members,
            pr_opened_ts: ctl_state
                .pr_opened_ts_by_run
                .get(run_id)
                .map(String::as_str),
            fallback_provider: req_meta.and_then(|r| r.provider.as_deref()),
        });
        if analysis.desired == "live" && crate::project::counts_against_capacity(waiting.kind) {
            capacity_counted += 1;
        }
        // Canonical run lock is `ledger.lock` (`store::LOCK_NAME`, CONTRACTS.md §1, §3.7, §6.5).
        let lock = control::read_lock_status_ro(&run_dir.join("ledger.lock"));
        let (pending, recovery) = run_cleanup_ro(
            leader,
            common,
            run_id,
            &analysis,
            &scope_view,
            recs,
            &lock,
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
        run_card_states.push((run_id.clone(), state));
        if recs.is_some() || req_meta.is_some() {
            run_origins.push((run_id.clone(), analysis.origin.clone()));
        }

        let run_host = match analysis.origin.as_deref() {
            Some(origin) => ctl_state.host_for_origin(origin),
            None => req_meta.and_then(|req| req.host.as_deref()),
        };
        run_hosts.push((run_id.clone(), run_host.map(str::to_owned)));

        if selected_run.is_none_or(|t| t == run_id) {
            let leaves_json: Vec<Value> = scope_view
                .leaves
                .iter()
                .map(|l| {
                    let mut leaf = json!({
                        "leaf": l.name,
                        "members": l.members,
                        "supervisor_alive": l.supervisor_alive,
                    });
                    if scope_view.is_grade_d {
                        leaf["membership_complete"] = json!(l.membership_complete);
                    }
                    leaf
                })
                .collect();
            let mut run_scope = json!({
                "frozen": scope_view.frozen,
                "leaves": leaves_json,
            });
            if scope_view.is_grade_d {
                run_scope["membership_complete"] =
                    json!(scope_view.membership_complete && !scope_view.scope_error);
            }
            if let Some(ref g) = scope_view.grade {
                run_scope["grade"] = json!(g);
            }
            let is_best_effort = scope_view
                .grade
                .as_deref()
                .map(|g| g != af_sandbox::cgroup::GRADE_A)
                .unwrap_or_else(|| {
                    template_scope_ro(common)
                        .get("grade")
                        .and_then(Value::as_str)
                        .map(|g| g != af_sandbox::cgroup::GRADE_A)
                        .unwrap_or(false)
                });
            if is_best_effort {
                run_scope["guarantee"] = json!("best_effort");
            }

            let ws_info = recs.and_then(runsel::integration_ws);
            let worktree_str = ws_info
                .as_ref()
                .map(|(_, path, _, _)| path.to_string_lossy().into_owned());
            let ws_valid = if let (Some(records), Some((_, ws_path, true, _))) = (recs, &ws_info) {
                crate::lifecycle::verified_ws_registration(common, leader, run_id, ws_path, records)
                    .is_some()
            } else {
                false
            };
            let validated_worktree = worktree_str.as_deref().filter(|_| ws_valid);

            let mut actions = Vec::new();
            let run_ended = analysis.desired != "live" || analysis.intent_pending;
            let folded = recs.map(af_core::next::fold);
            let decision = folded.as_ref().map(|fold| fold.decide());
            let provider_block = match (run_ended, recs, folded.as_ref(), decision.as_ref()) {
                (false, Some(records), Some(fold), Some(decision)) => {
                    provider_block_value(records, fold, decision)
                }
                _ => Value::Null,
            };
            let next_cmd_val = decision
                .as_ref()
                .filter(|_| !run_ended)
                .and_then(|decision| {
                    crate::project::next_command_argv(run_id, validated_worktree, decision)
                })
                .map_or(Value::Null, |mut argv| {
                    if argv.first().map(String::as_str) != Some("abort") {
                        argv.extend(["--run".to_owned(), run_id.clone()]);
                    }
                    json!(argv)
                });
            if let (Some(records), Some(wt), Some(fold), Some(decision)) =
                (recs, validated_worktree, folded, decision.as_ref())
            {
                let runtime_replaced = af_install::status::lock_replaced(&run_dir);
                let kit_compatible = crate::lifecycle::pinned_kit(records)
                    .is_none_or(|pinned| pinned == crate::VERSION);
                let can_have_actions = !inside_scope
                    && !run_ended
                    && !runtime_replaced
                    && !analysis.abort_only_recovery
                    && kit_compatible
                    && ws_valid;
                if can_have_actions {
                    let run_principal = principal::of_run_projected(common, run_id, records);
                    let can_approve = match decision {
                        Decision::Blocked(af_core::Blocked::RevisionCap) => {
                            matches!(run_principal, Principal::Human | Principal::Harness)
                        }
                        Decision::Blocked(af_core::Blocked::LeaderStatusDrift) => {
                            run_principal == Principal::Human
                        }
                        Decision::Wait {
                            on: af_core::WaitOn::UserDecisionPending,
                        } => run_principal == Principal::Human && fold.approval_due().is_some(),
                        _ => false,
                    };
                    if can_approve
                        && let Ok(dir) = RunDir::open(common, run_id)
                        && let Some(token) = crate::lifecycle::token_of(&dir, run_id, records)
                        && let Some(mut argv) =
                            crate::project::approval_command_argv(wt, decision, Some(&token))
                    {
                        if let Some(pos) = argv.iter().position(|x| x == "--worktree") {
                            argv.insert(pos + 2, "--run".to_string());
                            argv.insert(pos + 3, run_id.to_string());
                        }
                        actions.push(json!({
                            "op": "approve",
                            "label": "Approve",
                            "argv": argv,
                        }));
                    }
                    if matches!(run_principal, Principal::Human | Principal::Harness)
                        && !crate::recorder::is_drift_blocked(decision)
                    {
                        if let Some((rev, items)) = af_core::next::spec_latest(records) {
                            if let Some((_, observed)) = af_core::specdelta::pending(records)
                                && !observed.secret_shaped
                                && !observed.items.is_empty()
                                && af_core::specdelta::validate_confirmation_limits(
                                    &items,
                                    &observed.items,
                                )
                                .is_ok()
                                && let Some(delta) = &observed.delta_digest
                            {
                                actions.push(json!({
                                    "op": "spec_confirm",
                                    "label": "Confirm spec delta",
                                    "rev": rev,
                                    "delta": delta,
                                    "argv": ["spec", "confirm", "--worktree", wt, "--run", run_id,
                                        "--spec-rev", &rev.to_string(), "--delta", delta],
                                }));
                            }
                            let delta = records.iter().rev().find_map(|r| match &r.payload {
                                Payload::SpecDeltaConfirmed(d) if d.rev == rev => {
                                    Some(d.delta_digest.clone())
                                }
                                _ => None,
                            });
                            for item in &items {
                                if item.verifier.kind == af_core::record::VerifierKind::Manual
                                    && af_core::next::criterion_receipt(records, item, rev, None)
                                        .is_none()
                                {
                                    actions.push(json!({
                                        "op": "spec_approve",
                                        "label": format!("Approve {}", item.spec_id),
                                        "spec_id": item.spec_id,
                                        "rev": rev,
                                        "delta": delta,
                                        "argv": vec![
                                            "spec".into(),
                                            "approve".into(),
                                            "--worktree".into(),
                                            wt.to_string(),
                                            "--run".into(),
                                            run_id.to_string(),
                                            "--spec-rev".into(),
                                            rev.to_string(),
                                            "--".into(),
                                            item.spec_id.clone(),
                                        ],
                                    }));
                                }
                            }
                        }
                        let answered = af_core::decisions::answers(records);
                        let opened_all = af_core::decisions::opened(records);
                        for (_, opened) in opened_all {
                            if answered.iter().any(|(id, _, _)| *id == opened.id.as_str()) {
                                continue;
                            }
                            if opened.options.is_empty() {
                                actions.push(json!({
                                    "op": "decide",
                                    "decision": opened.id,
                                    "question": opened.question,
                                    "choices": [],
                                    "input": "text",
                                    "argv": [
                                        "decision",
                                        "answer",
                                        "--worktree",
                                        wt,
                                        "--run",
                                        run_id,
                                        "--id",
                                        opened.id,
                                        "--text-stdin",
                                    ],
                                }));
                            } else {
                                let choices: Vec<Value> = opened
                                    .options
                                    .iter()
                                    .enumerate()
                                    .map(|(idx, opt)| {
                                        let opt_str = (idx + 1).to_string();
                                        json!({
                                            "label": opt,
                                            "argv": vec![
                                                "decision".into(),
                                                "answer".into(),
                                                "--worktree".into(),
                                                wt.to_string(),
                                                "--run".into(),
                                                run_id.to_string(),
                                                "--option".into(),
                                                opt_str,
                                                "--if-unanswered".into(),
                                                "--".into(),
                                                opened.id.clone(),
                                            ],
                                        })
                                    })
                                    .collect();
                                actions.push(json!({
                                    "op": "decide",
                                    "decision": opened.id,
                                    "question": opened.question,
                                    "choices": choices,
                                }));
                            }
                        }
                    }
                }
            }

            let mut run_row = json!({
                "run": run_id,
                "desired": analysis.desired,
                "intent_pending": analysis.intent_pending,
                "pause_request": analysis.pause_request,
                "origin": analysis.origin,
                "request_id": analysis.request_id,
                "attempt": analysis.attempt,
                "waiting_on": analysis.waiting_on,
                "waiting": {
                    "kind": waiting.kind,
                    "since": waiting.since,
                    "retry_at": waiting.retry_at,
                    "retries": waiting.retries,
                    "argv": waiting.argv,
                },
                "provider_block": provider_block,
                "worktree": validated_worktree,
                "worker": recs.and_then(crate::workers::recorded),
                "owner_session_id": recs
                    .filter(|_| !inside_scope)
                    .and_then(|records| {
                        crate::lifecycle::public_owner_session_id(common, leader, run_id, records)
                    }),
                "actions": actions,
                "next_command": next_cmd_val,
                "host": run_host,
                "scope": run_scope,
                "cleanup": {
                    "pending": pending,
                    "recovery": recovery,
                },
                "lock": lock,
                "card_state": state,
            });
            insert_optional_exec_args(&mut run_row, req_meta);
            runs_json.push(run_row);
        }
    }

    let guard_ok = control::request_guard_is_valid(common);
    let mut requests_json = Vec::new();
    for req_id in &ctl_state.request_order {
        let Some(req) = ctl_state.requests_by_id.get(req_id) else {
            continue;
        };
        if probe_genesis_ro(common, &req.run) != GenesisProbe::Absent {
            continue;
        }
        let cancelled = ctl_state.cancelled_by_id.contains_key(req_id);
        let pending = control::pending_start_cleanup(common, req, true);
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
            "exec_args": req.exec_args.clone().unwrap_or_default(),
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
            run_card_states
                .iter()
                .rev()
                .find(|(id, _)| id == &req.run)
                .map(|(_, s)| *s)
                .unwrap_or("IDLE")
        } else {
            card_state(&CardStateInput {
                req_tombstoned: cancelled,
                has_genesis: false,
                ..CardStateInput::default()
            })
        };
        let card_key = if req.origin.starts_with("run:") {
            format!("origin:{}", req.origin)
        } else {
            req.origin.clone()
        };
        let host = ctl_state.host_for_origin(&req.origin);
        let mut card = json!({
            "key": card_key,
            "origin": req.origin,
            "title": req.title,
            "provider": req.provider,
            "request_id": req.request_id,
            "run": if has_genesis { Some(&req.run) } else { None },
            "card_state": cs,
            "host": host,
        });
        insert_optional_exec_args(&mut card, Some(req));
        cards_by_origin.insert(req.origin.clone(), card);
    }
    let mut cards: Vec<Value> = cards_by_origin.into_values().collect();
    let mut seen_keys: BTreeSet<String> = af_core::sort::btree_set(
        cards
            .iter()
            .filter_map(|c| c.get("key").and_then(|k| k.as_str()).map(str::to_owned)),
    );
    let origin_runs: BTreeSet<String> = af_core::sort::btree_set(
        cards
            .iter()
            .filter_map(|c| c.get("run").and_then(|r| r.as_str()).map(str::to_owned)),
    );

    for run_id in all_run_ids {
        if !origin_runs.contains(run_id.as_str()) {
            let req_meta = ctl_state.request_for_run(run_id);
            let req_origin = req_meta.map(|r| r.origin.as_str()).unwrap_or("");
            let originless = run_origins
                .iter()
                .rev()
                .find(|(id, _)| id == run_id)
                .is_some_and(|(_, o)| o.as_deref().is_none_or(str::is_empty));
            if req_origin.is_empty() && originless {
                let card_key = format!("run:{run_id}");
                if let Some(cs) = run_card_states
                    .iter()
                    .rev()
                    .find(|(id, _)| id == run_id)
                    .map(|(_, s)| *s)
                    && seen_keys.insert(card_key.clone())
                {
                    cards.push(json!({
                        "key": card_key,
                        "origin": Value::Null,
                        "title": req_meta.and_then(|r| r.title.as_deref()),
                        "provider": req_meta.and_then(|r| r.provider.as_deref()),
                        "request_id": req_meta.map(|r| &r.request_id),
                        "run": run_id,
                        "card_state": cs,
                        "host": run_hosts
                            .iter()
                            .rev()
                            .find(|(id, _)| id == run_id)
                            .and_then(|(_, h)| h.as_deref()),
                    }));
                }
            }
        }
    }
    for card in standalone_cards {
        if card
            .get("key")
            .and_then(|k| k.as_str())
            .is_some_and(|key| seen_keys.insert(key.to_owned()))
        {
            cards.push(card);
        }
    }
    let prs = build_prs_view(ctl_state);
    let scope_top = template_scope_ro(common);
    let hold_drained = runs_json
        .iter()
        .all(|r| r["pending_cleanup"].as_array().is_none_or(Vec::is_empty))
        && requests_json
            .iter()
            .all(|r| r["pending_cleanup"].as_array().is_none_or(Vec::is_empty));
    let repo_hold = ctl_state
        .active_hold
        .as_ref()
        .map(|hold| (hold.mode.as_str(), hold.r#gen, hold_drained));
    let global_hold = crate::registry::read_global_hold_for_repo(common)
        .ok()
        .flatten()
        .map(|(_, st)| st);
    let hold_val =
        crate::registry::combine_holds_with_repo_drained(repo_hold, global_hold.as_ref())
            .map(|eff| eff.to_board_json());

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
    let machine_digest =
        crate::registry::machine_sha(self_info["sha256"].as_str().unwrap_or_default());
    let kit = crate::registry::kit_summary(
        common,
        leader,
        (!machine_digest.is_empty()).then_some(machine_digest.as_str()),
    );
    let max_live_runs = crate::capacity::resolve_effective_state_root(common)
        .ok()
        .and_then(|sr| {
            crate::capacity::project_id_for_common(common)
                .ok()
                .and_then(|id| crate::capacity::read_project_max_live_runs(&sr, &id).ok())
        })
        .unwrap_or(crate::capacity::DEFAULT_MAX_LIVE_RUNS);

    let body = json!({
        "schema": BOARD_SCHEMA,
        "runs": runs_json,
        "requests": requests_json,
        "cards": cards,
        "roles": crate::roles::board_roles_for_repo_ro(common),
        "prs": prs,
        "scope": scope_top,
        "control": {
            "hold": hold_val,
        },
        "project": proj_val,
        "kit": kit,
        "self": self_info,
        "capacity": {
            "max_live_runs": max_live_runs,
            "counted": capacity_counted,
        },
    });
    Ok(body)
}

pub(crate) fn count_capacity_runs(
    leader: &Path,
    common: &Path,
    ctl_state: &control::ControlState,
    exclude_run: Option<&str>,
) -> u64 {
    let all_run_ids = collect_all_run_ids(common).unwrap_or_default();
    let views_by_run: BTreeMap<String, Vec<Record>> = af_core::sort::btree_map(
        runsel::all_quiet(leader, common)
            .into_iter()
            .filter_map(|v| Some((v.run, v.records?))),
    );
    let mut counted = 0u64;
    for run_id in &all_run_ids {
        if exclude_run == Some(run_id.as_str()) {
            continue;
        }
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
        let effective_hold_set = crate::global_hold::effective_hold_as_hold_set(common);
        let analysis = analyze_run_records(
            common,
            run_id,
            has_genesis,
            recs,
            fallback_origin,
            fallback_request,
            effective_hold_set.as_ref(),
        );
        if analysis.desired != "live" {
            continue;
        }
        let worktree = recs
            .and_then(runsel::integration_ws)
            .map(|(_, path, _, _)| path);
        let scope_view = inspect_run_scope_ro(
            common,
            &run_dir,
            run_id,
            ScopeInspection::Board,
            worktree.as_deref(),
            Instant::now() + Duration::from_secs(5),
        );
        let waiting = crate::project::compute_waiting(&crate::project::WaitingInput {
            run_id,
            desired: analysis.desired,
            waiting_on: analysis.waiting_on,
            records: recs,
            has_active_members: scope_view.has_members,
            pr_opened_ts: ctl_state
                .pr_opened_ts_by_run
                .get(run_id)
                .map(String::as_str),
            fallback_provider: req_meta.and_then(|r| r.provider.as_deref()),
        });
        if crate::project::counts_against_capacity(waiting.kind) {
            counted += 1;
        }
    }
    counted
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_runs_only_emit_cards_with_control_provenance() {
        let tmp =
            std::env::temp_dir().join(format!("af-board-corrupt-origin-{}", std::process::id()));
        let common = tmp.join(".git");
        fs::create_dir_all(&common).unwrap();
        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "test",
            Duration::from_secs(5),
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        let missing = "0196f3a0-1111-7222-8333-999999999991";
        let tagged = "0196f3a0-1111-7222-8333-999999999992";
        let originless = "0196f3a0-1111-7222-8333-999999999993";
        let intent_only = "0196f3a0-1111-7222-8333-999999999994";
        for run in [missing, tagged, originless] {
            let dir = common.join("agent-flow/runs").join(run);
            fs::create_dir_all(&dir).unwrap();
            fs::write(
                dir.join("ledger.jsonl"),
                b"{\"type\":\"run.created\"}\n{corrupt\n",
            )
            .unwrap();
        }
        for (id, run, origin) in [
            ("0196f3a0-1111-7222-8333-444444444441", tagged, "card:known"),
            ("0196f3a0-1111-7222-8333-444444444442", originless, ""),
        ] {
            control::append_under_lock(
                &common,
                &lock,
                "start.requested",
                json!({"request_id": id, "run": run, "origin": origin, "by": "human"}),
            )
            .unwrap();
        }
        drop(lock);
        fs::create_dir_all(common.join("agent-flow/runs").join(intent_only)).unwrap();
        assert!(
            scope::publish_abort_intent(&common, intent_only, af_core::record::AbortCause::User)
                .unwrap()
        );
        let board =
            build_board_for_repo(&tmp, &common, &crate::lifecycle::Select::default()).unwrap();
        let runs = board["runs"].as_array().unwrap();
        assert_eq!(runs.len(), 4);
        assert_eq!(
            runs.iter()
                .filter(|row| row["desired"] == "unknown")
                .count(),
            3
        );
        assert!(
            runs.iter()
                .any(|row| row["run"] == intent_only && row["desired"] == "aborted")
        );
        let cards = board["cards"].as_array().unwrap();
        assert_eq!(cards.len(), 2);
        assert!(cards.iter().any(|card| {
            card["key"] == "card:known" && card["origin"] == "card:known" && card["run"] == tagged
        }));
        assert!(cards.iter().any(|card| {
            card["key"] == format!("run:{originless}")
                && card["origin"].is_null()
                && card["run"] == originless
        }));
        fs::remove_dir_all(tmp).unwrap();
    }

    #[test]
    fn held_runs_keep_reporting_verify_cleanup() {
        let leader = std::env::temp_dir().join(format!("af-board-held-{}", std::process::id()));
        let common = leader.join(".git");
        let run = "01a1dcbe-1912-7b48-862d-19996bdc1a78";
        let dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("verify.cleanup.pending"), []).unwrap();
        let mut analysis = analyze_run_records(&common, run, true, Some(&[]), None, None, None);
        analysis.desired = "held";
        let scope = inspect_run_scope_ro(
            &common,
            &dir,
            run,
            ScopeInspection::Cleanup,
            None,
            Instant::now() + Duration::from_secs(1),
        );
        let (pending, _) = run_cleanup_ro(
            &leader,
            &common,
            run,
            &analysis,
            &scope,
            None,
            &json!({"held": false}),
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
        let mut analysis = analyze_run_records(&common, run, true, Some(&recs), None, None, None);
        analysis.desired = "held";
        let scope = RunScopeView {
            frozen: false,
            leaves: vec![LeafInfo {
                name: "worker-1".to_owned(),
                members: 1,
                populated: true,
                membership_complete: true,
                supervisor_alive: true,
                owner_alive: true,
            }],
            presence: ScopePresence::Active,
            scope_error: false,
            membership_complete: true,
            has_members: true,
            state_root: None,
            grade: None,
            is_grade_d: false,
        };
        let (pending, _) = run_cleanup_ro(
            &leader,
            &common,
            run,
            &analysis,
            &scope,
            Some(&recs),
            &json!({"held": false}),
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
        let active_board =
            build_board_for_repo_with_self(&common, &leader, None, &json!({})).unwrap();
        assert_eq!(active_board["project"]["registered"], true);

        fs::write(
            s1.join("control.jsonl"),
            format!("{genesis}\n{added}\n{removed}\n"),
        )
        .unwrap();
        let removed_board =
            build_board_for_repo_with_self(&common, &leader, None, &json!({})).unwrap();
        assert_eq!(removed_board["project"]["registered"], false);

        fs::write(s1.join("control.jsonl"), "{corrupt").unwrap();
        let damaged_board =
            build_board_for_repo_with_self(&common, &leader, None, &json!({})).unwrap();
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

        let board = build_board_for_repo_with_self(&common, &base, None, &json!({})).unwrap();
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

    #[test]
    fn unfinished_run_accepts_terminal_marker_for_corrupt_ledger() {
        let run = "0192f3a4-5b6c-7000-8000-000000000022";
        assert!(
            resolve_unfinished_ledger(
                run,
                AbortedMarkerKind::Absent,
                control::LedgerState::Corrupt("corrupt".to_owned()),
            )
            .is_err()
        );
        assert!(
            resolve_unfinished_ledger(
                run,
                AbortedMarkerKind::NonRegular,
                control::LedgerState::Corrupt("corrupt".to_owned()),
            )
            .is_err()
        );
        assert!(
            resolve_unfinished_ledger(
                run,
                AbortedMarkerKind::RegularFile,
                control::LedgerState::Corrupt("corrupt".to_owned()),
            )
            .unwrap()
            .is_none()
        );
        let empty_read = af_core::Read {
            ledger: af_core::Ledger::default(),
            error: None,
        };
        assert!(
            resolve_unfinished_ledger(
                run,
                AbortedMarkerKind::Absent,
                control::LedgerState::Valid(Vec::new(), empty_read.clone()),
            )
            .is_err()
        );
        assert!(
            resolve_unfinished_ledger(
                run,
                AbortedMarkerKind::RegularFile,
                control::LedgerState::Valid(Vec::new(), empty_read),
            )
            .unwrap()
            .is_none()
        );
        assert!(
            resolve_unfinished_ledger(
                run,
                AbortedMarkerKind::RegularFile,
                control::LedgerState::Absent,
            )
            .unwrap()
            .is_none()
        );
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

    #[test]
    fn paused_run_with_stale_files_projects_pending_cleanup() {
        let base =
            std::env::temp_dir().join(format!("af-board-paused-stale-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("leader");
        let common = base.join("common");
        let rid = "0192f3a4-5b6c-7000-8000-000000000012";
        let run_dir = common.join("agent-flow").join("runs").join(rid);
        fs::create_dir_all(&leader).unwrap();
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
        let cleanups = pending_run_cleanups_ro(&leader, &common);
        assert_eq!(cleanups.len(), 1, "cleanups={cleanups:?}");
        assert_eq!(cleanups[0]["run"], json!(rid));
        let pending = cleanups[0]["pending"].as_array().unwrap();
        assert!(pending.iter().any(|v| v == "stale_files"), "{pending:?}");
        let recovery = cleanups[0]["recovery"].as_array().unwrap();
        assert!(recovery.is_empty(), "{recovery:?}");

        fs::remove_file(run_dir.join("guard.pid")).unwrap();
        assert!(pending_run_cleanups_ro(&leader, &common).is_empty());
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn legacy_replaced_worktree_clears_worktree_actions_and_next_command() {
        let tmp = std::env::temp_dir().join(format!("af-board-legacy-ws-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        let leader = tmp.join("leader");
        fs::create_dir_all(&leader).unwrap();

        let git = |dir: &Path, args: &[&str]| -> std::process::Output {
            let out = std::process::Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@e"])
                .args(args)
                .current_dir(dir)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .env("GIT_CONFIG_GLOBAL", "/dev/null")
                .env_remove("GIT_DIR")
                .env_remove("GIT_WORK_TREE")
                .output()
                .unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
            out
        };

        git(&leader, &["init", "-b", "main"]);
        fs::write(leader.join("README.md"), "init\n").unwrap();
        git(&leader, &["add", "README.md"]);
        git(&leader, &["commit", "-m", "init"]);

        let common = af_git::common_dir(&leader).unwrap();
        let base_out = git(&leader, &["rev-parse", "HEAD"]);
        let base_oid = String::from_utf8_lossy(&base_out.stdout).trim().to_owned();
        let run_id = "0192f3a4-5b6c-7000-8000-000000000099";
        let ws_name = format!("int-{run_id}");
        let ws_path = tmp.join(&ws_name);
        let ws_str = ws_path.to_string_lossy().into_owned();
        git(
            &leader,
            &[
                "worktree",
                "add",
                "-b",
                &ws_name,
                "--no-track",
                &ws_str,
                &base_oid,
            ],
        );

        let orig_reg = af_boundary::repo::registration(&common, &ws_path).expect("registered");

        let rec = |kind: &str, payload: Value| -> serde_json::Map<String, Value> {
            json!({
                "ts": "2025-01-01T00:00:00Z",
                "type": kind,
                "run": run_id,
                "schema": 1,
                "actor": {"kind": "controller"},
                "payload": payload,
            })
            .as_object()
            .unwrap()
            .clone()
        };

        let created = rec(
            "run.created",
            json!({
                "kit_version": crate::VERSION,
                "render_format": "1",
                "pricing_digest": "d",
                "prompt_protocol_digest": "d",
                "providers": [],
                "host_compat": {"host": "claude", "registered": true, "roles": []},
                "enforcement": "none",
                "integration_base_oid": base_oid,
                "cost": {"coverage": "controller_spawned_only"},
                "security_digest": "S",
                "principal": "harness",
            }),
        );
        let limits = rec(
            "policy.pinned",
            json!({
                "max_attempts": 3,
                "max_plan_revs": 2,
                "review_rounds_max": 3,
                "max_plan_submissions": 5,
                "max_revisions": 3,
                "max_revision_acks": 2,
                "max_node_invocations": null,
                "provider_retry": {"max": 3, "backoff_s": [1]},
                "verify": {"rerun_on_fail": 1},
                "changed_paths_max": 10,
            }),
        );
        let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
        let bundle = rec(
            "bundle.pinned",
            json!({
                "graph": {
                    "id": "core-stage1",
                    "version": 1,
                    "digest_source": "d",
                    "digest_expanded": digest,
                    "treatment_digest": "d",
                    "subgraphs": {},
                    "node_types": {},
                    "prompts": {},
                    "loader_format": "1",
                    "source": null,
                    "eval_status": "candidate",
                    "selected_by": "explicit",
                },
                "team": null,
                "skills": {},
                "skills_placements": {},
                "profile": {
                    "stacks": [],
                    "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                    "detect_rules_digest": "d",
                    "stacks_declaration_digest": "d",
                    "effective_digest": "d",
                },
            }),
        );
        let observed = rec(
            "leader.observed",
            json!({
                "observation_seq": 1,
                "head": {"old": base_oid, "new": base_oid, "branch": "refs/heads/main"},
                "status_paths": [],
                "security_digest": "S",
                "report_digest": "R1",
            }),
        );
        let ws_alloc = rec(
            "ws.allocated",
            json!({
                "ws": ws_name,
                "kind": "integration",
                "path": ws_str,
                "branch": format!("refs/heads/{ws_name}"),
                "base_oid": base_oid,
                "host_registrations": null,
            }),
        );
        let decision_opened = rec(
            "decision.opened",
            json!({
                "id": "d2",
                "question": "Free text?",
                "options": [],
                "blocking": true,
                "handoff_seq": 1,
            }),
        );

        let mut bytes = af_core::ledger::seal_genesis(run_id, created).unwrap();
        for item in [limits, bundle, observed, ws_alloc, decision_opened] {
            let line = af_core::ledger::seal_next(&bytes, run_id, item).unwrap();
            bytes.extend_from_slice(&line);
        }
        let run_dir = common.join("agent-flow").join("runs").join(run_id);
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), &bytes).unwrap();

        let claim_bytes = crate::claim::body(run_id, &ws_name, &ws_path, &orig_reg, 5);
        crate::claim::publish(&leader, run_id, &claim_bytes).unwrap();

        let select = crate::lifecycle::Select::default();
        let board_row = || {
            let board = build_board_for_repo(&leader, &common, &select).unwrap();
            board["runs"]
                .as_array()
                .unwrap()
                .iter()
                .find(|r| r["run"] == json!(run_id))
                .unwrap()
                .clone()
        };
        let assert_unavailable = || {
            let row = board_row();
            assert_eq!(row["worktree"], Value::Null);
            assert_eq!(row["actions"], json!([]));
            assert_eq!(row["next_command"], Value::Null);
        };
        let row_before = board_row();
        assert_eq!(row_before["worktree"], json!(ws_str));
        let next_before = row_before["next_command"].as_array().unwrap();
        assert!(next_before.contains(&json!("--worktree")));
        assert!(next_before.contains(&json!(ws_str)));
        let decide_action = row_before["actions"]
            .as_array()
            .unwrap()
            .iter()
            .find(|a| a["op"] == "decide" && a["decision"] == "d2")
            .unwrap();
        assert_eq!(decide_action["choices"], json!([]));
        assert_eq!(decide_action["input"], json!("text"));
        assert_eq!(
            decide_action["argv"],
            json!([
                "decision",
                "answer",
                "--worktree",
                ws_str,
                "--run",
                run_id,
                "--id",
                "d2",
                "--text-stdin",
            ])
        );

        let reverse = common
            .join("worktrees")
            .join(&orig_reg.entry)
            .join("gitdir");
        for pointer in [ws_path.join(".git"), reverse] {
            let saved = pointer.with_extension("saved");
            fs::rename(&pointer, &saved).unwrap();
            fs::create_dir(&pointer).unwrap();
            assert_unavailable();
            fs::remove_dir(&pointer).unwrap();
            std::os::unix::fs::symlink(&saved, &pointer).unwrap();
            assert_unavailable();
            fs::remove_file(&pointer).unwrap();
            fs::write(&pointer, [0xff]).unwrap();
            assert_unavailable();
            let mut oversized = fs::read(&saved).unwrap();
            oversized.resize(4097, b'\n');
            fs::write(&pointer, oversized).unwrap();
            assert_unavailable();
            fs::rename(&saved, &pointer).unwrap();
            let restored = board_row();
            for key in ["worktree", "actions", "next_command"] {
                assert_eq!(restored[key], row_before[key]);
            }
        }
        assert_eq!(fs::read(run_dir.join("ledger.jsonl")).unwrap(), bytes);

        let repl_wt = tmp.join("repl_wt");
        let repl_str = repl_wt.to_string_lossy().into_owned();
        git(
            &leader,
            &["worktree", "add", "-b", "repl", &repl_str, &base_oid],
        );
        git(&leader, &["worktree", "remove", "--force", &ws_str]);
        git(&leader, &["worktree", "move", &repl_str, &ws_str]);
        let new_reg = af_boundary::repo::registration(&common, &ws_path).expect("re-registered");
        assert_ne!(new_reg.ino, orig_reg.ino);

        assert_unavailable();

        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn insert_optional_exec_args_omits_when_absent_or_empty() {
        let req_none = control::StartRequested {
            request_id: "0194b8c0-1234-7000-8000-000000000001".to_owned(),
            origin: "card:demo".to_owned(),
            run: "0194b8c0-1234-7000-8000-000000000002".to_owned(),
            title: None,
            provider: None,
            host: None,
            start_args: None,
            reuse_checkout: None,
            scope_root: None,
            scope_delegated: None,
            exec_args: None,
            by: "human".to_owned(),
        };
        let mut obj = json!({"run": "r"});
        insert_optional_exec_args(&mut obj, None);
        insert_optional_exec_args(&mut obj, Some(&req_none));
        assert!(obj.get("exec_args").is_none());

        let req_empty = control::StartRequested {
            exec_args: Some(Vec::new()),
            ..req_none.clone()
        };
        insert_optional_exec_args(&mut obj, Some(&req_empty));
        assert!(obj.get("exec_args").is_none());

        let req_with = control::StartRequested {
            exec_args: Some(vec!["--model".to_owned(), "opus".to_owned()]),
            ..req_none
        };
        insert_optional_exec_args(&mut obj, Some(&req_with));
        assert_eq!(obj["exec_args"], json!(["--model", "opus"]));
    }

    #[test]
    fn cancelled_task_leaf_is_flagged_in_live_run_cleanup_even_when_owner_alive() {
        let tmp = std::env::temp_dir().join(format!("af-k23-board-{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp);
        fs::create_dir_all(&tmp).expect("mkdir");
        let rec = Record {
            seq: 1,
            ts: "1970-01-01T00:00:00Z".to_owned(),
            kind: "attempt.cancelled".to_owned(),
            task: Some("t1".to_owned()),
            attempt: Some(1),
            actor: af_core::record::Actor {
                kind: af_core::record::ActorKind::Human,
                host: None,
                host_version: None,
                session_id: None,
                agent_id: None,
                user: None,
            },
            payload: af_core::record::Payload::AttemptCancelled(
                af_core::record::AttemptCancelled {
                    task: "t1".to_owned(),
                    attempt: 1,
                    authorized_by: af_core::record::AuthorizedBy {
                        kind: af_core::record::PrincipalKind::Human,
                        channel: af_core::record::Channel::Chat,
                        session_id: None,
                        turn_ref: None,
                    },
                },
            ),
            hash: String::new(),
        };
        let analysis = RunAnalysis {
            has_genesis: true,
            desired: "live",
            intent_pending: false,
            has_intent: false,
            ledger_unreadable: false,
            origin: None,
            request_id: None,
            attempt: serde_json::Value::Null,
            waiting_on: "none",
            abort_only_recovery: false,
            pause_request: false,
            cancel_obligation: false,
            invalid_abort_sidecar: false,
        };
        let scope_view = RunScopeView {
            grade: Some("A".to_owned()),
            frozen: false,
            leaves: vec![LeafInfo {
                name: "task-t1-1".to_owned(),
                members: 1,
                populated: true,
                supervisor_alive: true,
                owner_alive: true,
                membership_complete: true,
            }],
            presence: ScopePresence::Active,
            scope_error: false,
            has_members: true,
            membership_complete: true,
            is_grade_d: false,
            state_root: None,
        };
        let (pending, _) = run_cleanup_ro(
            &tmp,
            &tmp,
            "0194b8c0-1234-7000-8000-000000000001",
            &analysis,
            &scope_view,
            Some(&[rec]),
            &json!({"held": false}),
            Duration::from_secs(1),
        );
        assert!(pending.iter().any(|p| p == "leaf:task-t1-1"), "{pending:?}");
        let _ = fs::remove_dir_all(&tmp);
    }

    #[test]
    fn paused_cleanup_ro_ignores_caches_and_flags_only_verify_dir() {
        let base =
            std::env::temp_dir().join(format!("af-board-paused-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let leader = base.join("repo");
        let common = leader.join(".git");
        let state = base.join("state");
        let run = "0192f3a4-5b6c-7001-8000-0000000000aa";
        let run_dir = common.join("agent-flow/runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        fs::create_dir_all(common.join("agent-flow/cache").join(run)).unwrap();
        fs::create_dir_all(state.join("cache").join(run)).unwrap();
        fs::write(common.join("agent-flow/repo-id"), b"repo-paused\n").unwrap();
        let scope_view = RunScopeView {
            frozen: false,
            leaves: Vec::new(),
            presence: ScopePresence::NoActiveScope,
            scope_error: false,
            membership_complete: true,
            has_members: false,
            state_root: Some(state.clone()),
            grade: None,
            is_grade_d: false,
        };
        let mut analysis = analyze_run_records(&common, run, true, Some(&[]), None, None, None);
        analysis.desired = "paused";
        let lock = json!({"held": false});
        let (empty, _) = run_cleanup_ro(
            &leader,
            &common,
            run,
            &analysis,
            &scope_view,
            Some(&[]),
            &lock,
            Duration::from_millis(50),
        );
        assert!(empty.is_empty(), "{empty:?}");

        let verify_dir = state.join("verify/repo-paused").join(run);
        fs::create_dir_all(&verify_dir).unwrap();
        let (flagged, _) = run_cleanup_ro(
            &leader,
            &common,
            run,
            &analysis,
            &scope_view,
            Some(&[]),
            &lock,
            Duration::from_millis(50),
        );
        assert_eq!(flagged, vec!["verify_dir".to_owned()]);
        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn provider_block_value_distinguishes_auth_exhausted_rate_limit_and_normal_runs() {
        let run = "0194b8c0-1234-7000-8000-000000000099";
        let genesis = af_core::ledger::seal_genesis(
            run,
            json!({
                "schema": 1,
                "run": run,
                "ts": "2026-11-24T00:00:00Z",
                "actor": {"kind": "human"},
                "type": "run.created",
                "payload": {
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [{"role": "worker", "model": "codex:gpt-5.3-codex"}],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"},
                    "managed_worker": true
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        let append = |buf: &mut Vec<u8>, ts: &str, kind: &str, payload: serde_json::Value| {
            let line = af_core::ledger::seal_next(
                buf,
                run,
                json!({
                    "schema": 1,
                    "run": run,
                    "ts": ts,
                    "actor": {"kind": "controller"},
                    "type": kind,
                    "payload": payload
                })
                .as_object()
                .unwrap()
                .clone(),
            )
            .unwrap();
            buf.extend_from_slice(&line);
        };
        let digest = af_core::graph::expand(&af_core::graph::core_stage1()).digest();
        let limits_payload = json!({
            "max_attempts": 3, "max_plan_revs": 2, "review_rounds_max": 3, "max_plan_submissions": 5,
            "max_revisions": 3, "max_revision_acks": 2, "max_node_invocations": null,
            "provider_retry": {"max": 3, "backoff_s": [60]}, "verify": {"rerun_on_fail": 1},
            "changed_paths_max": 10
        });
        let bundle_payload = json!({
            "graph": {
                "id": "core-stage1", "version": 1, "digest_source": "d", "digest_expanded": digest,
                "treatment_digest": "d", "subgraphs": {}, "node_types": {}, "prompts": {},
                "loader_format": "1", "source": null, "eval_status": "candidate", "selected_by": "explicit"
            },
            "team": null, "skills": {}, "skills_placements": {},
            "profile": {
                "stacks": [], "policy": {"verify": {"stacks": "all"}, "require_gates": "warn"},
                "detect_rules_digest": "d", "stacks_declaration_digest": "d", "effective_digest": "d"
            }
        });
        let mut buf = genesis;
        append(
            &mut buf,
            "2026-11-24T00:00:01Z",
            "policy.pinned",
            limits_payload.clone(),
        );
        append(
            &mut buf,
            "2026-11-24T00:00:02Z",
            "bundle.pinned",
            bundle_payload.clone(),
        );
        append(
            &mut buf,
            "2026-11-24T00:01:00Z",
            "provider.error",
            json!({
                "call_id": "c1",
                "kind": "reviewer",
                "category": "auth",
                "retry_after_s": null,
                "observed_from": "result",
                "observed_at": "2026-11-24T00:01:00Z"
            }),
        );
        let auth_read = af_core::ledger::read(&buf, run);
        assert!(auth_read.error.is_none(), "{:?}", auth_read.error);
        let auth_records = auth_read.ledger.records;
        let auth_state = af_core::next::fold(&auth_records);
        let auth_decision = auth_state.decide();
        assert_eq!(
            provider_block_value(&auth_records, &auth_state, &auth_decision),
            json!({
                "category": "auth",
                "exhausted": true,
                "retry_at": null,
                "error_seq": 4,
            })
        );

        append(
            &mut buf,
            "2026-11-24T00:02:00Z",
            "provider.error",
            json!({
                "call_id": "c2",
                "kind": "reviewer",
                "category": "rate_limit",
                "retry_after_s": 30,
                "observed_from": "result",
                "observed_at": "2026-11-24T00:02:00Z"
            }),
        );
        let rl_read = af_core::ledger::read(&buf, run);
        assert!(rl_read.error.is_none(), "{:?}", rl_read.error);
        let rl_records = rl_read.ledger.records;
        let rl_state = af_core::next::fold(&rl_records);
        let rl_after_auth_decision = rl_state.decide();
        assert_eq!(rl_state.provider_block_error_seq(), Some(4));
        assert_eq!(
            provider_block_value(&rl_records, &rl_state, &rl_after_auth_decision),
            json!({
                "category": "auth",
                "exhausted": true,
                "retry_at": null,
                "error_seq": 4,
            })
        );

        let rl_since = crate::project::parse_ts_secs("2026-11-24T00:02:00Z");
        let mut tbuf = af_core::ledger::seal_genesis(
            run,
            json!({
                "schema": 1,
                "run": run,
                "ts": "2026-11-24T00:00:00Z",
                "actor": {"kind": "human"},
                "type": "run.created",
                "payload": {
                    "kit_version": "2.0.0-alpha.0",
                    "render_format": "1",
                    "pricing_digest": "0".repeat(64),
                    "prompt_protocol_digest": "0".repeat(64),
                    "providers": [{"role": "worker", "model": "codex:gpt-5.3-codex"}],
                    "host_compat": {"host": "claude", "registered": false, "roles": []},
                    "enforcement": "none",
                    "integration_base_oid": "0".repeat(40),
                    "cost": {"coverage": "controller_spawned_only"},
                    "managed_worker": true
                }
            })
            .as_object()
            .unwrap()
            .clone(),
        )
        .unwrap();
        append(
            &mut tbuf,
            "2026-11-24T00:00:01Z",
            "policy.pinned",
            limits_payload,
        );
        append(
            &mut tbuf,
            "2026-11-24T00:00:02Z",
            "bundle.pinned",
            bundle_payload,
        );
        append(
            &mut tbuf,
            "2026-11-24T00:02:00Z",
            "provider.error",
            json!({
                "call_id": "c3",
                "kind": "worker",
                "category": "rate_limit",
                "retry_after_s": null,
                "observed_from": "result",
                "observed_at": "2026-11-24T00:02:00Z"
            }),
        );
        let t_read = af_core::ledger::read(&tbuf, run);
        assert!(t_read.error.is_none(), "{:?}", t_read.error);
        let t_records = t_read.ledger.records;
        let t_state = af_core::next::fold(&t_records);
        let rl_decision = t_state.decide();
        assert_eq!(
            provider_block_value(&t_records, &t_state, &rl_decision),
            json!({
                "category": "rate_limit",
                "exhausted": false,
                "retry_at": rl_since + 60,
                "error_seq": 4,
            })
        );

        assert_eq!(
            provider_block_value(&t_records, &t_state, &Decision::Done),
            Value::Null
        );
    }
}
