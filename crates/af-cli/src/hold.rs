use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use std::{fs, io};

use serde_json::{Value, json};

use crate::Outcome;
use crate::board::{self, GenesisProbe};
use crate::control;
use crate::lifecycle;
use crate::principal;
use crate::reconcile;
use crate::runsel;
use crate::scope;
use crate::seams;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoldOpts {
    pub global: bool,
    pub pause: bool,
    pub cancel: bool,
    pub clear: bool,
}

pub fn parse(args: &[&str]) -> Option<HoldOpts> {
    let mut opts = HoldOpts::default();
    let mut idx = 0;
    while idx < args.len() {
        match args[idx] {
            "--global" => opts.global = true,
            "--pause" => opts.pause = true,
            "--cancel" => opts.cancel = true,
            "--clear" => opts.clear = true,
            _ => return None,
        }
        idx += 1;
    }
    let modes = opts.pause as u8 + opts.cancel as u8 + opts.clear as u8;
    if modes != 1 {
        return None;
    }
    Some(opts)
}

pub fn run(opts: &HoldOpts) -> Outcome {
    if opts.global {
        return crate::global_hold::run_global_hold(&crate::global_hold::GlobalHoldOpts {
            pause: opts.pause,
            cancel: opts.cancel,
            clear: opts.clear,
        });
    }
    let deadline = Instant::now() + Duration::from_secs(10);
    let admission_deadline = if opts.clear {
        deadline
    } else {
        reconciliation_deadline(deadline)
    };
    let opts = opts.clone();
    let installation = Arc::new(Mutex::new(None));
    let record_installation = Arc::clone(&installation);
    let prepared = reconcile::run_before_deadline(admission_deadline, move || {
        prepare_hold(&opts, admission_deadline, &record_installation)
    });
    let result = match prepared
        .unwrap_or_else(|e| Err((format!("hold result could not be confirmed: {e}"), 1)))
    {
        Ok(result) => result,
        Err(err) => {
            let installing = installation
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            return match installing {
                Some(install) => Ok(pending_hold(
                    &install.hold,
                    install.published.then_some(true),
                    BTreeSet::new(),
                    vec![json!({"what": "control_durability", "why": err.0})],
                    deadline,
                )),
                None => Err(err),
            };
        }
    };
    match result {
        HoldResult::Complete(output) => Ok(output),
        HoldResult::Recorded(hold) => {
            seams::fault("hold.recorded")?;
            reconcile_hold(&hold, deadline)
        }
    }
}

enum HoldResult {
    Complete((String, u8)),
    Recorded(RecordedHold),
}

#[derive(Clone)]
struct RecordedHold {
    leader: PathBuf,
    common: PathBuf,
    mode: &'static str,
    generation: u64,
}

struct HoldInstallation {
    hold: RecordedHold,
    published: bool,
}

fn prepare_hold(
    opts: &HoldOpts,
    deadline: Instant,
    installation: &Mutex<Option<HoldInstallation>>,
) -> Result<HoldResult, (String, u8)> {
    let here = lifecycle::here()?;
    let scope_cls = principal::classify_scope(Some(&here.common), None);
    if scope_cls == principal::ScopeClass::RoleScope {
        return Err((
            "forbidden_role: hold is forbidden inside a role scope (CONTRACTS.md §5.3); nothing was written".to_owned(),
            2,
        ));
    }
    if matches!(
        scope_cls,
        principal::ScopeClass::WorkerLeaf
            | principal::ScopeClass::ControlOrTaskLeaf
            | principal::ScopeClass::StartScope
            | principal::ScopeClass::Error
    ) {
        return Err((
            "forbidden_in_leaf: hold is forbidden inside a leaf (CONTRACTS.md §5.3); nothing was written".to_owned(),
            2,
        ));
    }
    let principal = principal::derive_scoped(Some(&here.common), None);
    if principal != principal::Principal::Human {
        return Err((
            "needs_human: hold requires a human principal (CONTRACTS.md §5.3)".to_owned(),
            2,
        ));
    }

    let verify_protocol = || verify_hold_protocol(&here.leader, &here.common);
    verify_protocol().map_err(|e| (e.to_string(), 78))?;

    reconcile::sweep_repo_until(
        &here.leader,
        &here.common,
        None,
        deadline.min(Instant::now() + Duration::from_secs(2)),
    );
    if opts.clear {
        return run_hold_clear(&here.leader, &here.common, deadline, verify_protocol)
            .map(HoldResult::Complete);
    }
    let mode = if opts.pause {
        "pause"
    } else if opts.cancel {
        "cancel"
    } else {
        return Err((
            "invalid_hold_mode: exactly one of --pause, --cancel, or --clear is required"
                .to_owned(),
            2,
        ));
    };
    record_hold(
        &here.leader,
        &here.common,
        principal.kind(),
        mode,
        deadline,
        installation,
        verify_protocol,
    )
}

const HOLD_PROTOCOL_REQUIRED: &str = "kit_too_old: the installed kit does not verify as hold-capable; install a compatible kit after active runs end";

fn verify_hold_protocol(leader: &Path, common: &Path) -> io::Result<()> {
    if af_install::verified_hold_protocol(leader, common) {
        Ok(())
    } else {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            HOLD_PROTOCOL_REQUIRED,
        ))
    }
}

fn hold_append_error(e: control::ControlError) -> (String, u8) {
    if let control::ControlError::Io(ref source) = e
        && source.kind() == io::ErrorKind::Unsupported
        && source.to_string() == HOLD_PROTOCOL_REQUIRED
    {
        return (HOLD_PROTOCOL_REQUIRED.to_owned(), 78);
    }
    (format!("control append: {e}"), 1)
}

const STOP_LOCK_WAIT: Duration = Duration::from_secs(5);

fn reconciliation_deadline(deadline: Instant) -> Instant {
    deadline - Duration::from_millis(300)
}

fn ensure_hold_budget(deadline: Instant) -> Result<(), (String, u8)> {
    if Instant::now() >= deadline {
        return Err(("hold deadline elapsed".to_owned(), 1));
    }
    Ok(())
}

fn record_hold(
    leader: &Path,
    common: &Path,
    by: &str,
    mode: &'static str,
    deadline: Instant,
    installation: &Mutex<Option<HoldInstallation>>,
    verify_protocol: impl FnOnce() -> io::Result<()>,
) -> Result<HoldResult, (String, u8)> {
    let (policy, reap_budget) = if mode == "cancel" {
        (
            control::HolderKillPolicy::IfStoppedOrAge(STOP_LOCK_WAIT),
            Duration::from_secs(2),
        )
    } else {
        (control::HolderKillPolicy::AfterOwnerAge, Duration::ZERO)
    };
    let lock_deadline =
        deadline.min(Instant::now() + seams::lock_deadline(STOP_LOCK_WAIT) + reap_budget);
    let ctl_lock = control::TimedLock::acquire_until(
        &control::control_lock_path(common),
        "hold-set",
        lock_deadline,
        policy,
    )
    .map_err(|e| match e {
        control::LockError::Busy(m) => (format!("busy: {m}"), 3),
        control::LockError::Io(ioe) => (format!("control.lock: {ioe}"), 1),
    })?;

    let ctl = control::read(common)
        .map_err(|e| (format!("control ledger read: {e}"), 1))?
        .unwrap_or_default();

    if let Some(active) = ctl.active_hold() {
        if active.mode == mode {
            verify_protocol().map_err(|e| (e.to_string(), 78))?;
            let hold = RecordedHold {
                leader: leader.to_path_buf(),
                common: common.to_path_buf(),
                mode,
                generation: active.r#gen,
            };
            *installation.lock().unwrap_or_else(|e| e.into_inner()) = Some(HoldInstallation {
                hold,
                published: true,
            });
            ctl_lock
                .verify_lock_inode()
                .and_then(|()| control::sync_control_ledger(common, &ctl_lock))
                .map_err(|e| (format!("control sync: {e}"), 1))?;
            return Ok(HoldResult::Complete((
                crate::line(&json!({"hold": mode, "gen": active.r#gen, "already": true})),
                0,
            )));
        }
        if active.mode == "cancel" {
            return Err((
                "conflict_state: cannot downgrade cancel hold to pause".to_owned(),
                2,
            ));
        }
    }

    let generation = ctl
        .latest_hold_gen
        .checked_add(1)
        .ok_or_else(|| ("control ledger: hold generation exhausted".to_owned(), 1))?;
    ensure_hold_budget(deadline)?;
    let hold = RecordedHold {
        leader: leader.to_path_buf(),
        common: common.to_path_buf(),
        mode,
        generation,
    };
    control::append_under_lock_observing_rename(
        common,
        &ctl_lock,
        "hold.set",
        json!({"gen": generation, "mode": mode, "by": by}),
        || {
            verify_protocol()?;
            ctl_lock.verify_lock_inode()?;
            let candidate = hold.clone();
            let mut installation = installation.lock().unwrap_or_else(|e| e.into_inner());
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "hold deadline elapsed",
                ));
            }
            *installation = Some(HoldInstallation {
                hold: candidate,
                published: false,
            });
            Ok(())
        },
        |renamed| {
            let mut installation = installation.lock().unwrap_or_else(|e| e.into_inner());
            if renamed {
                if let Some(install) = installation.as_mut() {
                    install.published = true;
                }
            } else {
                *installation = None;
            }
        },
    )
    .map_err(hold_append_error)?;
    Ok(HoldResult::Recorded(hold))
}

fn reconcile_hold(hold: &RecordedHold, deadline: Instant) -> Outcome {
    let work_deadline = reconciliation_deadline(deadline);
    let work_leader = hold.leader.clone();
    let work_common = hold.common.clone();
    let known_pending = Arc::new(Mutex::new(BTreeSet::new()));
    let foreground_pending = Arc::clone(&known_pending);
    let pending = reconcile::run_before_deadline(work_deadline, move || {
        reconcile_hold_runs(
            &work_leader,
            &work_common,
            work_deadline,
            &foreground_pending,
        )
    })
    .unwrap_or_else(|e| vec![json!({"what": "reconcile", "why": format!("{e}")})]);

    seams::fault("hold.first_pass")?;

    if pending.is_empty() {
        return Ok((
            crate::line(&json!({"hold": hold.mode, "gen": hold.generation})),
            0,
        ));
    }
    let unconverged = std::mem::take(&mut *known_pending.lock().unwrap_or_else(|e| e.into_inner()));
    Ok(pending_hold(
        hold,
        Some(true),
        unconverged,
        pending,
        deadline,
    ))
}

fn pending_hold(
    hold: &RecordedHold,
    accepted: Option<bool>,
    unconverged: BTreeSet<String>,
    mut pending: Vec<Value>,
    deadline: Instant,
) -> (String, u8) {
    let unconverged = Arc::new(unconverged);
    let runs = Arc::clone(&unconverged);
    if let Err(e) = reconcile::handoff_run_guards(
        &hold.leader,
        None,
        None,
        accepted.is_none(),
        move || runs.iter().cloned().collect::<Vec<_>>(),
        deadline,
    ) {
        pending.push(json!({"what": "guard_handoff", "why": format!("{e}")}));
    }
    let probe_common = hold.common.clone();
    let recovery = reconcile::run_before_deadline(deadline, move || {
        let mut recovery = vec!["next_af_call"];
        for run in unconverged.iter().take_while(|_| Instant::now() < deadline) {
            for actor in lifecycle::recovery_list(&probe_common, run, deadline) {
                if !recovery.contains(&actor) {
                    recovery.push(actor);
                }
            }
        }
        recovery
    })
    .unwrap_or_else(|_| vec!["next_af_call"]);
    let body = json!({
        "hold": hold.mode,
        "gen": hold.generation,
        "accepted": accepted,
        "pending": pending,
        "recovery": recovery,
    });
    (crate::line(&body), 4)
}

fn reconcile_hold_runs(
    leader: &Path,
    common: &Path,
    deadline: Instant,
    known_pending: &Mutex<BTreeSet<String>>,
) -> Vec<Value> {
    let mut pending = Vec::new();
    let runs = match repo_run_ids(common, Some(deadline)) {
        Ok(runs) => runs,
        Err(e) => return vec![json!({"what": "runs", "why": format!("{e}")})],
    };
    for run in runs {
        if Instant::now() >= deadline {
            pending.push(json!({"what": "reconcile", "why": "timeout"}));
            break;
        }
        let genesis = board::probe_genesis_ro(common, &run);
        if Instant::now() >= deadline {
            pending.push(json!({"run": run, "what": "reconcile", "why": "timeout"}));
            break;
        }
        if genesis == GenesisProbe::Absent {
            continue;
        }
        known_pending
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(run.clone());
        let mut run_pending = Vec::new();
        reconcile::reconcile_one_run(
            leader,
            common,
            &run,
            false,
            deadline,
            false,
            &mut Vec::new(),
            &mut run_pending,
        );
        if run_pending.is_empty() {
            known_pending
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&run);
        } else {
            pending.extend(run_pending.into_iter().map(|mut item| {
                item["run"] = json!(run);
                item
            }));
        }
    }
    pending
}

fn repo_run_ids(common: &Path, deadline: Option<Instant>) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(common.join("agent-flow").join("runs")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut runs = BTreeSet::new();
    for entry in entries {
        if deadline.is_some_and(|dl| Instant::now() >= dl) {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "run enumeration deadline elapsed",
            ));
        }
        let entry = entry?;
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && runsel::is_uuidv7(name)
        {
            runs.insert(name.to_owned());
        }
    }
    Ok(runs.into_iter().collect())
}

pub(crate) fn cancel_covers(desired: &str) -> bool {
    !seams::disabled("hold_obligation")
        && match desired {
            "live" | "held" => true,
            "paused" => !seams::disabled("obligation_paused"),
            _ => false,
        }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum CancelObligation {
    NotApplicable,
    Published { durable: bool },
}

fn run_needs_cancel(common: &Path, run: &str) -> Result<bool, String> {
    match scope::aborted_marker_for_recovery(common, run) {
        Ok(scope::AbortedMarker::Valid) => return Ok(false),
        Ok(_) => {}
        Err(e) => return Err(format!("run {run} aborted.json is invalid: {e}")),
    }
    match board::probe_genesis_ro(common, run) {
        GenesisProbe::Absent => Ok(false),
        GenesisProbe::Unreadable => Err(format!("run {run} genesis is unreadable")),
        GenesisProbe::Present => match board::run_desired_ro(common, run) {
            "unknown" => Err(format!("run {run} state is unknown")),
            desired => Ok(cancel_covers(desired)),
        },
    }
}

pub(crate) fn publish_cancel_obligation(
    common: &Path,
    run: &str,
    generation: u64,
    deadline: Instant,
) -> Result<CancelObligation, String> {
    let published = scope::publish_abort_intent_if(
        common,
        run,
        scope::AbortCause::Hold,
        Some("human"),
        Some(deadline),
        || {
            if !run_needs_cancel(common, run).map_err(io::Error::other)? {
                return Ok(false);
            }
            let active = control::check_held(common)
                .map_err(|e| io::Error::other(format!("control ledger: {e}")))?;
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "hold deadline elapsed",
                ));
            }
            Ok(active.is_some_and(|h| h.mode == "cancel" && h.r#gen == generation))
        },
    )
    .map_err(|e| format!("{e}"))?;
    let Some(published) = published else {
        return Ok(CancelObligation::NotApplicable);
    };
    if let Some(err) = published.post_publish_err {
        return Err(err);
    }
    Ok(CancelObligation::Published {
        durable: published.durable,
    })
}

fn check_cancel_fulfilled(
    leader: &Path,
    common: &Path,
    ctl: &control::ControlState,
    ctl_lock: &control::TimedLock,
    deadline: Instant,
) -> Result<(), (String, u8)> {
    let runs =
        repo_run_ids(common, Some(deadline)).map_err(|e| (format!("cannot list runs: {e}"), 1))?;
    for run in runs {
        ensure_hold_budget(deadline)?;
        match scope::valid_aborted_marker(common, &run) {
            Ok(true) => {
                scope::sync_run_dir(common, &run).map_err(|e| {
                    (
                        format!("hold_unfulfilled: run {run} aborted marker not durable: {e}"),
                        2,
                    )
                })?;
                continue;
            }
            Ok(false) => {}
            Err(e)
                if e.kind() == io::ErrorKind::InvalidData
                    && board::run_desired_ro(common, &run) == "done" => {}
            Err(e) => {
                return Err((
                    format!("hold_unfulfilled: run {run} invalid aborted.json: {e}"),
                    2,
                ));
            }
        }
        match board::probe_genesis_ro(common, &run) {
            GenesisProbe::Absent => continue,
            GenesisProbe::Unreadable => {
                return Err((
                    format!("hold_unfulfilled: run {run} genesis is unreadable"),
                    2,
                ));
            }
            GenesisProbe::Present => {}
        }
        let desired = board::run_desired_ro(common, &run);
        if desired == "unknown" {
            return Err((format!("hold_unfulfilled: run {run} state is unknown"), 2));
        }
        if cancel_covers(desired) {
            return Err((
                format!("hold_unfulfilled: run {run} has no abort intent"),
                2,
            ));
        }
        let ended_in_ledger = control::read_run_ledger_checked(common, &run)
            .ok()
            .flatten()
            .is_some_and(|bytes| {
                let read = af_core::ledger::read(&bytes, &run);
                read.error.is_none() && runsel::ended(&read.ledger.records)
            });
        if ended_in_ledger {
            scope::sync_run_dir(common, &run).map_err(|e| {
                (
                    format!("hold_unfulfilled: run {run} dir fsync failed: {e}"),
                    2,
                )
            })?;
        } else if desired == "aborted" {
            let sync_dl = deadline.min(Instant::now() + crate::store::COMMIT_GATE_TIMEOUT);
            match scope::ensure_abort_intent_durable(common, &run, Some(sync_dl)) {
                Ok(true) => {}
                Ok(false) => {
                    return Err((
                        format!("hold_unfulfilled: run {run} has no abort intent"),
                        2,
                    ));
                }
                Err(e) => {
                    return Err((
                        format!("hold_unfulfilled: run {run} abort intent not durable: {e}"),
                        2,
                    ));
                }
            }
        }
    }
    for req in ctl.requests_by_id.values() {
        ensure_hold_budget(deadline)?;
        match board::probe_genesis_ro(common, &req.run) {
            GenesisProbe::Present => continue,
            GenesisProbe::Unreadable => match scope::valid_aborted_marker(common, &req.run) {
                Ok(true) => {
                    scope::sync_run_dir(common, &req.run).map_err(|e| {
                        (
                            format!(
                                "hold_unfulfilled: request {} run {} aborted marker not durable: {e}",
                                req.request_id, req.run
                            ),
                            2,
                        )
                    })?;
                    continue;
                }
                Ok(false) => {
                    return Err((
                        format!(
                            "hold_unfulfilled: request {} genesis is unreadable",
                            req.request_id
                        ),
                        2,
                    ));
                }
                Err(e) => {
                    return Err((
                        format!(
                            "hold_unfulfilled: request {} invalid aborted.json: {e}",
                            req.request_id
                        ),
                        2,
                    ));
                }
            },
            GenesisProbe::Absent => {}
        }
        let journal_exists = crate::journal::exists_checked(common, &req.run)
            .map_err(|e| (format!("cannot check journal for run {}: {e}", req.run), 1))?;
        let unfulfilled = |why: String| {
            (
                format!(
                    "hold_unfulfilled: starting run {} request {}: {why}",
                    req.run, req.request_id
                ),
                2,
            )
        };
        if ctl.cancellation(&req.request_id).is_some() {
            if journal_exists || !control::pending_start_cleanup(common, req, true).is_empty() {
                return Err(unfulfilled("cancelled request cleanup pending".to_owned()));
            }
            continue;
        }
        if queued_start_scope_populated(req).map_err(&unfulfilled)? {
            return Err(unfulfilled("start scope still populated".to_owned()));
        }
        if journal_exists {
            rollback_queued_start(leader, common, ctl_lock, req, deadline).map_err(unfulfilled)?;
        }
    }
    Ok(())
}

fn queued_start_scope_populated(req: &control::StartRequested) -> Result<bool, String> {
    match control::open_recorded_start_leaf(req)? {
        None => Ok(false),
        Some(leaf) => leaf
            .populated()
            .map_err(|e| format!("read start scope population: {e}")),
    }
}

fn rollback_queued_start(
    leader: &Path,
    common: &Path,
    ctl_lock: &control::TimedLock,
    req: &control::StartRequested,
    deadline: Instant,
) -> Result<(), String> {
    let create_lock = control::TimedLock::acquire_until(
        &crate::journal::lock_path(common),
        "hold-clear-start",
        deadline.min(Instant::now() + Duration::from_millis(100)),
        control::HolderKillPolicy::Never,
    )
    .map_err(|e| format!("worktree-create.lock: {e}"))?;
    if board::probe_genesis_ro(common, &req.run) != GenesisProbe::Absent
        || queued_start_scope_populated(req)?
    {
        return Err("cannot prove pregenesis start scope is empty".to_owned());
    }
    ctl_lock.verify_lock_inode().map_err(|e| e.to_string())?;
    create_lock.verify_lock_inode().map_err(|e| e.to_string())?;
    let layout = af_install::kitjson::Layout::new(leader, common);
    let af_install::kitjson::Installed::Present(record) = af_install::kitjson::read(&layout) else {
        return Err("cannot read installed kit for start rollback".to_owned());
    };
    let git = crate::gitctl::Ctl::from_record(&record, common)
        .ok_or_else(|| "cannot verify git for start rollback".to_owned())?;
    let undone =
        crate::journal::rollback_verified_request(&git, leader, common, &req.run, deadline)?;
    if undone.committed {
        return Err("start committed during rollback".to_owned());
    }
    if !undone.left.is_empty() {
        return Err(undone.left.join("; "));
    }
    Ok(())
}

fn run_hold_clear(
    leader: &Path,
    common: &Path,
    deadline: Instant,
    verify_protocol: impl FnOnce() -> io::Result<()>,
) -> Outcome {
    let ctl_lock = control::TimedLock::acquire_until(
        &control::control_lock_path(common),
        "hold-clear",
        deadline.min(
            Instant::now() + seams::lock_deadline(Duration::from_secs(control::DEFAULT_LOCK_SECS)),
        ),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        control::LockError::Busy(m) => (format!("busy: {m}"), 3),
        control::LockError::Io(ioe) => (format!("control.lock: {ioe}"), 1),
    })?;

    let ctl = control::read(common)
        .map_err(|e| (format!("control ledger read: {e}"), 1))?
        .unwrap_or_default();

    let Some(active) = ctl.active_hold() else {
        verify_protocol().map_err(|e| (e.to_string(), 78))?;
        if ctl.latest_hold_gen != 0 {
            ctl_lock
                .verify_lock_inode()
                .and_then(|()| control::sync_control_ledger(common, &ctl_lock))
                .map_err(|e| (format!("control sync: {e}"), 1))?;
        }
        drop(ctl_lock);
        return Ok((
            crate::line(&json!({
                "cleared": true,
                "already": true,
            })),
            0,
        ));
    };

    if active.mode == "cancel" && !seams::disabled("hold_obligation") {
        check_cancel_fulfilled(leader, common, &ctl, &ctl_lock, deadline)?;
    }

    ensure_hold_budget(deadline)?;
    let payload = json!({
        "gen": active.r#gen,
    });
    control::append_under_lock_observing_rename(
        common,
        &ctl_lock,
        "hold.cleared",
        payload,
        || {
            verify_protocol()?;
            ctl_lock.verify_lock_inode()?;
            ensure_hold_budget(deadline).map_err(|(why, _)| io::Error::other(why))
        },
        |_| {},
    )
    .map_err(hold_append_error)?;
    drop(ctl_lock);

    seams::fault("hold.recorded")?;

    Ok((
        crate::line(&json!({
            "cleared": true,
            "gen": active.r#gen,
        })),
        0,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn clear_hold_for_test(common: &Path) -> Outcome {
        run_hold_clear(common, common, Instant::now() + STOP_LOCK_WAIT, || Ok(()))
    }

    #[test]
    fn run_enumeration_stops_at_the_hold_deadline() {
        let common = std::env::temp_dir().join(af_install::repoid::uuidv7().unwrap());
        let run = "0196f3a0-1111-7222-8333-888888888888";
        fs::create_dir_all(common.join("agent-flow/runs").join(run)).unwrap();
        assert_eq!(repo_run_ids(&common, None).unwrap(), [run]);
        assert_eq!(
            repo_run_ids(&common, Some(Instant::now()))
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut,
        );
        fs::remove_dir_all(common).unwrap();
    }

    #[test]
    fn queued_start_scope_requires_a_verified_recorded_root() {
        let mut req = control::StartRequested {
            request_id: "0d2e8695-dd33-4fd6-b576-9e19c4c19198".to_owned(),
            run: "0196f3a0-1111-7222-8333-888888888888".to_owned(),
            origin: String::new(),
            title: None,
            provider: None,
            host: None,
            reuse_checkout: None,
            start_args: None,
            exec_args: None,
            scope_root: None,
            scope_delegated: None,
            by: "human".to_owned(),
        };
        assert!(!queued_start_scope_populated(&req).unwrap());
        req.scope_root = Some("/nonexistent/afdesk-start-scope".to_owned());
        assert!(queued_start_scope_populated(&req).is_err());
        req.scope_root = Some("/sys/fs/cgroup/../not-a-cgroup".to_owned());
        assert!(queued_start_scope_populated(&req).is_err());
    }

    #[test]
    fn stale_cancel_generation_cannot_publish_for_a_new_run() {
        let common =
            std::env::temp_dir().join(format!("af-hold-obligation-{}", std::process::id()));
        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "hold-test",
            STOP_LOCK_WAIT,
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        let hold = |generation| json!({"gen": generation, "mode": "cancel", "by": "human"});
        control::append_under_lock(&common, &lock, "hold.set", hold(1)).unwrap();
        control::append_under_lock(&common, &lock, "hold.cleared", json!({"gen": 1})).unwrap();
        let run = "0196f3a0-1111-7222-8333-888888888888";
        let run_dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        let genesis = json!({
            "schema": 1,
            "run": run,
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
            af_core::ledger::seal_genesis(run, genesis.as_object().unwrap().clone()).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), ledger).unwrap();
        drop(lock);

        let deadline = Instant::now() + STOP_LOCK_WAIT;
        assert_eq!(
            publish_cancel_obligation(&common, run, 1, deadline).unwrap(),
            CancelObligation::NotApplicable
        );
        assert!(scope::read_abort_intent(&common, run).unwrap().is_none());

        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "hold-test",
            STOP_LOCK_WAIT,
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        control::append_under_lock(&common, &lock, "hold.set", hold(2)).unwrap();
        drop(lock);

        let deadline = Instant::now() + STOP_LOCK_WAIT;
        assert_eq!(
            publish_cancel_obligation(&common, run, 1, deadline).unwrap(),
            CancelObligation::NotApplicable
        );
        assert!(scope::read_abort_intent(&common, run).unwrap().is_none());
        assert_eq!(
            publish_cancel_obligation(&common, run, 2, deadline).unwrap(),
            CancelObligation::Published { durable: true }
        );
        assert_eq!(
            scope::read_abort_intent(&common, run)
                .unwrap()
                .unwrap()
                .cause,
            scope::AbortCause::Hold
        );

        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn accepted_hold_reports_pending_and_recovery_when_runs_are_unreadable() {
        let common = std::env::temp_dir().join(format!("af-hold-pending-{}", std::process::id()));
        let _ = fs::remove_dir_all(&common);
        fs::create_dir_all(common.join("agent-flow")).unwrap();
        fs::write(common.join("agent-flow").join("runs"), b"not a directory").unwrap();

        let deadline = Instant::now() + STOP_LOCK_WAIT;
        let publication = Mutex::new(None);
        let HoldResult::Recorded(hold) = record_hold(
            &common,
            &common,
            "human",
            "pause",
            deadline,
            &publication,
            || Ok(()),
        )
        .unwrap() else {
            panic!("new hold was not recorded");
        };
        let install = publication.into_inner().unwrap().unwrap();
        assert_eq!(install.hold.generation, 1);
        assert!(install.published);
        let (out, code) = reconcile_hold(&hold, deadline).unwrap();
        let status: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(code, 4);
        assert_eq!(status["accepted"], true);
        assert_eq!(status["pending"][0]["what"], "runs");
        assert_eq!(status["recovery"], json!(["next_af_call"]));

        fs::remove_dir_all(&common).unwrap();
    }

    fn seed_run_genesis(common: &Path, run: &str) {
        let run_dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        let genesis = json!({
            "schema": 1,
            "run": run,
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
            af_core::ledger::seal_genesis(run, genesis.as_object().unwrap().clone()).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), ledger).unwrap();
    }

    #[test]
    fn publish_cancel_obligation_reports_undurable_when_dir_fsync_fails() {
        let common = std::env::temp_dir().join(format!("af-hold-undurable-{}", std::process::id()));
        let _ = fs::remove_dir_all(&common);
        let run = "0196f3a0-1111-7222-8333-888888888889";
        seed_run_genesis(&common, run);

        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "hold-test",
            STOP_LOCK_WAIT,
            control::HolderKillPolicy::Never,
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

        scope::inject_next_intent_dir_sync_failure();
        let res =
            publish_cancel_obligation(&common, run, 1, Instant::now() + STOP_LOCK_WAIT).unwrap();
        assert_eq!(res, CancelObligation::Published { durable: false });

        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn hold_clear_refuses_unfsynced_or_commit_gated_abort_intent() {
        let common =
            std::env::temp_dir().join(format!("af-hold-clear-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&common);
        let run = "0196f3a0-1111-7222-8333-888888888890";
        seed_run_genesis(&common, run);

        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "hold-test",
            STOP_LOCK_WAIT,
            control::HolderKillPolicy::Never,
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

        assert!(scope::publish_abort_intent(&common, run, scope::AbortCause::Hold).unwrap());

        scope::inject_next_intent_dir_sync_failure();
        let (msg, code) = clear_hold_for_test(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("hold_unfulfilled"), "{msg}");
        assert!(control::check_held(&common).unwrap().is_some());

        let run_dir = common.join("agent-flow").join("runs").join(run);
        let dir_fd = rustix::fs::open(
            &run_dir,
            rustix::fs::OFlags::RDONLY
                | rustix::fs::OFlags::DIRECTORY
                | rustix::fs::OFlags::NOFOLLOW
                | rustix::fs::OFlags::CLOEXEC,
            rustix::fs::Mode::empty(),
        )
        .unwrap();
        let held_gate =
            crate::store::lock_commit_gate_in(&dir_fd, crate::store::COMMIT_GATE_TIMEOUT).unwrap();
        let (msg, code) = clear_hold_for_test(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("hold_unfulfilled"), "{msg}");
        assert!(control::check_held(&common).unwrap().is_some());

        drop(held_gate);
        let (_, code) = clear_hold_for_test(&common).unwrap();
        assert_eq!(code, 0);
        assert!(control::check_held(&common).unwrap().is_none());

        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn cancel_hold_rejects_a_false_terminal_marker_and_reconcile_repairs_it() {
        let common =
            std::env::temp_dir().join(format!("af-hold-marker-repair-{}", std::process::id()));
        let run = "0196f3a0-1111-7222-8333-888888888891";
        let run_dir = common.join("agent-flow/runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        let mut genesis = crate::verify::rec(
            "run.created",
            json!({
                "kit_version": crate::VERSION,
                "render_format": "1",
                "pricing_digest": "0".repeat(64),
                "prompt_protocol_digest": "0".repeat(64),
                "providers": [],
                "host_compat": {"host": "claude", "registered": false, "roles": []},
                "enforcement": "none",
                "integration_base_oid": "0".repeat(40),
                "cost": {"coverage": "controller_spawned_only"},
            }),
        );
        genesis.insert("run".into(), json!(run));
        let ledger = af_core::ledger::seal_genesis(run, genesis).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), &ledger).unwrap();
        let hash = af_core::read(&ledger, run).ledger.tail_hash().to_owned();
        let marker = run_dir.join("aborted.json");
        fs::write(
            &marker,
            crate::line(&json!({
                "run": run, "ts": "2026-01-01T00:00:00Z", "last_valid_hash": hash,
                "valid_records": 1, "kind": "aborted", "corrupt": false,
                "archive": null, "sealed": null,
            })),
        )
        .unwrap();
        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "hold-test",
            STOP_LOCK_WAIT,
            control::HolderKillPolicy::Never,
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

        let (msg, code) = clear_hold_for_test(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("invalid aborted.json"), "{msg}");

        let repair = || {
            let mut pending = Vec::new();
            let desired = reconcile::reconcile_one_run_no_actor_cleanup(
                &common,
                &common,
                run,
                false,
                Instant::now() + STOP_LOCK_WAIT,
                &mut Vec::new(),
                &mut pending,
            );
            assert_eq!(desired, "aborted", "{pending:?}");
            assert!(
                scope::valid_aborted_marker(&common, run).unwrap(),
                "{pending:?}"
            );
        };
        repair();
        let terminal_bytes = fs::read(run_dir.join("ledger.jsonl")).unwrap();
        let terminal = af_core::read(&terminal_bytes, run);
        assert_eq!(terminal.ledger.records.last().unwrap().kind, "run.aborted");

        fs::write(&marker, b"{corrupt\n").unwrap();
        repair();
        fs::remove_file(&marker).unwrap();
        let target = run_dir.join("marker-target");
        fs::write(&target, b"unchanged").unwrap();
        std::os::unix::fs::symlink(&target, &marker).unwrap();
        repair();
        assert!(fs::symlink_metadata(&marker).unwrap().is_file());
        assert_eq!(fs::read(&target).unwrap(), b"unchanged");
        assert_eq!(
            fs::read(run_dir.join("ledger.jsonl")).unwrap(),
            terminal_bytes
        );
        assert_eq!(clear_hold_for_test(&common).unwrap().1, 0);

        fs::remove_dir_all(&common).unwrap();
    }

    #[test]
    fn hold_clear_handles_damaged_genesis_with_strict_aborted_marker() {
        let common = std::env::temp_dir().join(format!(
            "af-hold-clear-damaged-genesis-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&common);
        let run = "0196f3a0-1111-7222-8333-888888888891";
        let req_id = "0196f3a0-1111-7222-8333-888888888892";
        let run_dir = common.join("agent-flow").join("runs").join(run);
        fs::create_dir_all(&run_dir).unwrap();
        fs::write(run_dir.join("ledger.jsonl"), b"{corrupt\n").unwrap();

        let lock = control::TimedLock::acquire(
            &control::control_lock_path(&common),
            "hold-test",
            STOP_LOCK_WAIT,
            control::HolderKillPolicy::Never,
        )
        .unwrap();
        control::append_under_lock(
            &common,
            &lock,
            "start.requested",
            json!({
                "request_id": req_id,
                "origin": "card:damaged",
                "run": run,
                "by": "human",
            }),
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

        let (msg, code) = clear_hold_for_test(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("hold_unfulfilled"), "{msg}");

        fs::write(
            run_dir.join("aborted.json"),
            serde_json::to_vec(&json!({"run": run, "kind": "corrupt", "corrupt": true})).unwrap(),
        )
        .unwrap();
        let (msg, code) = clear_hold_for_test(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("hold_unfulfilled"), "{msg}");

        let marker = run_dir.join("aborted.json");
        let mut unbacked = json!({
            "run": run,
            "ts": "2026-01-01T00:00:00Z",
            "last_valid_hash": af_core::ledger::GENESIS,
            "valid_records": 0,
            "kind": "corrupt",
            "corrupt": true,
            "archive": "ledger.corrupt.jsonl",
            "sealed": run_dir.join("archive"),
        });
        fs::write(&marker, crate::line(&unbacked)).unwrap();
        assert_eq!(clear_hold_for_test(&common).unwrap_err().1, 2);

        unbacked["unreadable"] = json!("directory");
        unbacked["last_valid_hash"] = Value::Null;
        unbacked["archive"] = Value::Null;
        unbacked["sealed"] = Value::Null;
        seed_run_genesis(&common, run);
        fs::write(&marker, crate::line(&unbacked)).unwrap();
        assert_eq!(clear_hold_for_test(&common).unwrap_err().1, 2);

        let ledger = run_dir.join("ledger.jsonl");
        let bytes = b"{corrupt\n";
        let sealed = run_dir.join("archive");
        fs::create_dir(&sealed).unwrap();
        fs::write(&ledger, bytes).unwrap();
        fs::write(run_dir.join("ledger.corrupt.jsonl"), bytes).unwrap();
        fs::write(sealed.join("ledger.jsonl"), bytes).unwrap();

        unbacked.as_object_mut().unwrap().remove("unreadable");
        unbacked["last_valid_hash"] = json!(af_core::ledger::GENESIS);
        let mut seal = unbacked.clone();
        seal["files"] = json!([{
            "path": "ledger.jsonl",
            "sha256": af_core::ledger::sha256_hex(bytes),
            "bytes": bytes.len(),
        }]);
        fs::write(sealed.join("seal.json"), crate::line(&seal)).unwrap();
        unbacked["archive"] = json!("ledger.corrupt.jsonl");
        unbacked["sealed"] = json!(sealed);
        fs::write(&marker, crate::line(&unbacked)).unwrap();
        assert!(scope::valid_aborted_marker(&common, run).unwrap());
        fs::write(sealed.join("ledger.jsonl"), b"unrelated").unwrap();
        assert_eq!(clear_hold_for_test(&common).unwrap_err().1, 2);
        fs::write(sealed.join("ledger.jsonl"), bytes).unwrap();
        seed_run_genesis(&common, run);
        assert_eq!(clear_hold_for_test(&common).unwrap_err().1, 2);
        fs::write(&ledger, bytes).unwrap();
        let (_, code) = clear_hold_for_test(&common).unwrap();
        assert_eq!(code, 0);
        assert!(control::check_held(&common).unwrap().is_none());

        fs::remove_dir_all(&common).unwrap();
    }
}
