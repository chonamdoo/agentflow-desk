use std::fs;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::json;

use crate::Outcome;
use crate::control;
use crate::lifecycle;
use crate::principal;
use crate::reconcile;
use crate::runsel;
use crate::scope;
use crate::seams;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct HoldOpts {
    pub pause: bool,
    pub cancel: bool,
    pub clear: bool,
}

pub fn parse(args: &[&str]) -> Option<HoldOpts> {
    let mut opts = HoldOpts::default();
    let mut idx = 0;
    while idx < args.len() {
        match args[idx] {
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
    let here = lifecycle::here()?;
    let scope_cls = principal::classify_scope(Some(&here.common), None);
    if matches!(
        scope_cls,
        principal::ScopeClass::WorkerLeaf
            | principal::ScopeClass::ControlOrTaskLeaf
            | principal::ScopeClass::StartScope
            | principal::ScopeClass::RoleScope
            | principal::ScopeClass::Error
    ) {
        return Err((
            format!(
                "forbidden_in_leaf: hold is forbidden inside a leaf (CONTRACTS.md §5.3); nothing was written"
            ),
            2,
        ));
    }
    let principal = principal::derive_scoped(Some(&here.common), None);
    if principal != principal::Principal::Human {
        return Err((
            format!("needs_human: hold requires a human principal (CONTRACTS.md §5.3)"),
            2,
        ));
    }

    if opts.pause {
        run_hold_pause(&here.leader, &here.common, principal.kind())
    } else if opts.cancel {
        run_hold_cancel(&here.leader, &here.common, principal.kind())
    } else if opts.clear {
        run_hold_clear(&here.common)
    } else {
        Err((
            "invalid_hold_mode: exactly one of --pause, --cancel, or --clear is required"
                .to_owned(),
            2,
        ))
    }
}

fn run_hold_pause(leader: &Path, common: &Path, by: &str) -> Outcome {
    let ctl_lock = control::TimedLock::acquire(
        &control::control_lock_path(common),
        "hold-set",
        Duration::from_secs(control::DEFAULT_LOCK_SECS),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        control::LockError::Busy(m) => (format!("busy: {m}"), 3),
        control::LockError::Io(ioe) => (format!("control.lock: {ioe}"), 1),
    })?;

    let ctl = control::read(common)
        .map_err(|e| (format!("control ledger read: {e}"), 1))?
        .unwrap_or_default();

    if let Some(active) = ctl.active_hold() {
        if active.mode == "pause" {
            drop(ctl_lock);
            return Ok((
                crate::line(&json!({
                    "hold": "pause",
                    "gen": active.r#gen,
                    "already": true,
                })),
                0,
            ));
        }
        if active.mode == "cancel" {
            drop(ctl_lock);
            return Err((
                format!("conflict_state: cannot downgrade cancel hold to pause"),
                2,
            ));
        }
    }

    let next_gen = ctl.latest_hold_gen + 1;
    let payload = json!({
        "gen": next_gen,
        "mode": "pause",
        "by": by,
    });
    control::append_under_lock(common, &ctl_lock, "hold.set", payload)
        .map_err(|e| (format!("control append: {e}"), 1))?;

    let mut confirmed_runs = Vec::new();
    let runs_dir = common.join("agent-flow").join("runs");
    if let Ok(entries) = fs::read_dir(&runs_dir) {
        for e in entries.flatten() {
            if let Ok(name) = e.file_name().into_string() {
                if runsel::is_uuidv7(&name)
                    && crate::board::probe_genesis_ro(common, &name)
                        == crate::board::GenesisProbe::Present
                {
                    confirmed_runs.push(name);
                }
            }
        }
    }
    drop(ctl_lock);

    seams::fault("hold.recorded")?;

    let dl = Instant::now() + Duration::from_secs(10);
    let mut all_converged = true;
    for name in &confirmed_runs {
        if Instant::now() >= dl {
            all_converged = false;
            break;
        }
        let mut done_items = Vec::new();
        let mut pending_items = Vec::new();
        reconcile::reconcile_one_run(
            leader,
            common,
            name,
            false,
            dl,
            false,
            &mut done_items,
            &mut pending_items,
        );
        if !pending_items.is_empty() {
            all_converged = false;
        }
    }

    Ok((
        crate::line(&json!({
            "hold": "pause",
            "gen": next_gen,
        })),
        if all_converged { 0 } else { 4 },
    ))
}

fn run_hold_cancel(leader: &Path, common: &Path, by: &str) -> Outcome {
    let ctl_lock = control::TimedLock::acquire(
        &control::control_lock_path(common),
        "hold-set",
        Duration::from_secs(control::DEFAULT_LOCK_SECS),
        control::HolderKillPolicy::AfterOwnerAge,
    )
    .map_err(|e| match e {
        control::LockError::Busy(m) => (format!("busy: {m}"), 3),
        control::LockError::Io(ioe) => (format!("control.lock: {ioe}"), 1),
    })?;

    let ctl = control::read(common)
        .map_err(|e| (format!("control ledger read: {e}"), 1))?
        .unwrap_or_default();

    if let Some(active) = ctl.active_hold() {
        if active.mode == "cancel" {
            drop(ctl_lock);
            return Ok((
                crate::line(&json!({
                    "hold": "cancel",
                    "gen": active.r#gen,
                    "already": true,
                })),
                0,
            ));
        }
    }

    let next_gen = ctl.latest_hold_gen + 1;
    let payload = json!({
        "gen": next_gen,
        "mode": "cancel",
        "by": by,
    });
    control::append_under_lock(common, &ctl_lock, "hold.set", payload)
        .map_err(|e| (format!("control append: {e}"), 1))?;

    let mut confirmed_runs = Vec::new();
    let runs_dir = common.join("agent-flow").join("runs");
    if let Ok(entries) = fs::read_dir(&runs_dir) {
        for e in entries.flatten() {
            if let Ok(name) = e.file_name().into_string() {
                if runsel::is_uuidv7(&name)
                    && crate::board::probe_genesis_ro(common, &name)
                        == crate::board::GenesisProbe::Present
                {
                    let d = crate::board::run_desired_ro(common, &name);
                    if d != "aborted" && d != "done" {
                        if d != "paused" || !seams::disabled("obligation_paused") {
                            confirmed_runs.push(name);
                        }
                    }
                }
            }
        }
    }
    drop(ctl_lock);

    seams::fault("hold.recorded")?;

    let mut all_converged = true;
    if !seams::disabled("hold_obligation") {
        let dl = Instant::now() + Duration::from_secs(10);
        for name in &confirmed_runs {
            if Instant::now() >= dl {
                all_converged = false;
                break;
            }
            let active = control::active_hold(common);
            if !matches!(active, Some(h) if h.r#gen == next_gen && h.mode == "cancel") {
                break;
            }
            match scope::publish_abort_intent_with_opts(
                common,
                name,
                scope::AbortCause::Hold,
                Some("human"),
                Some(dl),
            ) {
                Ok(_) => {
                    let mut done_items = Vec::new();
                    let mut pending_items = Vec::new();
                    reconcile::reconcile_one_run(
                        leader,
                        common,
                        name,
                        false,
                        dl,
                        false,
                        &mut done_items,
                        &mut pending_items,
                    );
                    if !pending_items.is_empty() {
                        all_converged = false;
                    }
                }
                Err(_) => {
                    all_converged = false;
                }
            }
        }
    }

    Ok((
        crate::line(&json!({
            "hold": "cancel",
            "gen": next_gen,
        })),
        if all_converged { 0 } else { 4 },
    ))
}

fn run_hold_clear(common: &Path) -> Outcome {
    let ctl_lock = control::TimedLock::acquire(
        &control::control_lock_path(common),
        "hold-clear",
        Duration::from_secs(control::DEFAULT_LOCK_SECS),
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
        let runs_dir = common.join("agent-flow").join("runs");
        let entries = match fs::read_dir(&runs_dir) {
            Ok(e) => Some(e),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
            Err(e) => {
                return Err((format!("cannot read runs directory: {e}"), 1));
            }
        };
        if let Some(entries) = entries {
            for entry in entries {
                let entry = entry.map_err(|e| (format!("cannot read run dir entry: {e}"), 1))?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| (format!("invalid run filename"), 1))?;
                if !runsel::is_uuidv7(&name) {
                    continue;
                }
                if !entry
                    .file_type()
                    .map_err(|e| (format!("cannot read file type for run {name}: {e}"), 1))?
                    .is_dir()
                {
                    continue;
                }

                let probe = crate::board::probe_genesis_ro(common, &name);
                if probe == crate::board::GenesisProbe::Present {
                    let d = crate::board::run_desired_ro(common, &name);
                    if d == "unknown" {
                        return Err((
                            format!(
                                "hold_unfulfilled: run {name} state is unknown under cancel hold"
                            ),
                            2,
                        ));
                    }
                    if d == "live" || d == "held" {
                        return Err((
                            format!("hold_unfulfilled: run {name} is {d} under cancel hold"),
                            2,
                        ));
                    }
                    if d == "paused" && !seams::disabled("obligation_paused") {
                        return Err((
                            format!(
                                "hold_unfulfilled: paused run {name} is unfulfilled under cancel hold"
                            ),
                            2,
                        ));
                    }
                    if d == "aborted" {
                        let has_intent = scope::read_abort_intent(common, &name)
                            .map_err(|e| (format!("read abort intent for run {name}: {e}"), 1))?
                            .is_some();
                        let has_marker = common
                            .join("agent-flow")
                            .join("runs")
                            .join(&name)
                            .join("aborted.json")
                            .exists();
                        let recs = control::read_run_ledger_checked(common, &name)
                            .map_err(|e| (format!("read ledger for run {name}: {e}"), 1))?
                            .and_then(|bytes| {
                                let r = af_core::ledger::read(&bytes, &name);
                                r.error.is_none().then_some(r.ledger.records)
                            });
                        let has_term_rec = recs.as_deref().map_or(false, |r| {
                            r.iter()
                                .any(|rec| rec.kind == "run.aborted" || rec.kind == "run.done")
                        });
                        if !has_intent && !has_marker && !has_term_rec {
                            return Err((
                                format!(
                                    "hold_unfulfilled: run {name} has no valid abort marker or record"
                                ),
                                2,
                            ));
                        }
                    }
                } else if let Ok(Some(req_id)) = control::find_request_id_for_run(common, &name) {
                    if ctl.cancellation(&req_id).is_none() {
                        return Err((
                            format!(
                                "hold_unfulfilled: starting run {name} request {req_id} is unfulfilled"
                            ),
                            2,
                        ));
                    }
                }
            }
        }
    }

    let payload = json!({
        "gen": active.r#gen,
    });
    control::append_under_lock(common, &ctl_lock, "hold.cleared", payload)
        .map_err(|e| (format!("control append: {e}"), 1))?;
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
