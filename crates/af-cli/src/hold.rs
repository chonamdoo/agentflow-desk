use std::path::Path;
use std::time::{Duration, Instant};
use std::{fs, io};

use serde_json::json;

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

    if opts.pause {
        run_hold_set(&here.leader, &here.common, principal.kind(), "pause")
    } else if opts.cancel {
        run_hold_set(&here.leader, &here.common, principal.kind(), "cancel")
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

const STOP_LOCK_WAIT: Duration = Duration::from_secs(5);

fn run_hold_set(leader: &Path, common: &Path, by: &str, mode: &str) -> Outcome {
    let ctl_lock = control::TimedLock::acquire(
        &control::control_lock_path(common),
        "hold-set",
        STOP_LOCK_WAIT,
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
        if active.mode == mode {
            return Ok((
                crate::line(&json!({"hold": mode, "gen": active.r#gen, "already": true})),
                0,
            ));
        }
        if active.mode == "cancel" {
            return Err((
                "conflict_state: cannot downgrade cancel hold to pause".to_owned(),
                2,
            ));
        }
    }

    let next_gen = ctl
        .latest_hold_gen
        .checked_add(1)
        .ok_or_else(|| ("control ledger: hold generation exhausted".to_owned(), 1))?;
    control::append_under_lock(
        common,
        &ctl_lock,
        "hold.set",
        json!({"gen": next_gen, "mode": mode, "by": by}),
    )
    .map_err(|e| (format!("control append: {e}"), 1))?;
    let runs = repo_run_ids(common);
    drop(ctl_lock);

    seams::fault("hold.recorded")?;

    let deadline = Instant::now() + Duration::from_secs(10);
    let work_deadline = deadline - Duration::from_millis(300);
    let mut pending = Vec::new();
    let runs = runs.unwrap_or_else(|e| {
        pending.push(json!({"what": "runs", "why": format!("{e}")}));
        Vec::new()
    });
    let mut unconverged = Vec::new();
    for run in &runs {
        if board::probe_genesis_ro(common, run) == GenesisProbe::Absent {
            continue;
        }
        let mut run_pending = Vec::new();
        if Instant::now() >= work_deadline {
            run_pending.push(json!({"what": "reconcile", "why": "timeout"}));
        } else {
            reconcile::reconcile_one_run(
                leader,
                common,
                run,
                false,
                work_deadline,
                false,
                &mut Vec::new(),
                &mut run_pending,
            );
        }
        if !run_pending.is_empty() {
            unconverged.push(run.clone());
            pending.extend(run_pending.into_iter().map(|mut item| {
                item["run"] = json!(run);
                item
            }));
        }
    }

    let mut body = json!({"hold": mode, "gen": next_gen});
    if pending.is_empty() {
        return Ok((crate::line(&body), 0));
    }
    if !unconverged.is_empty() {
        let runs = unconverged.clone();
        if let Err(e) = reconcile::handoff_run_guards(leader, None, None, move || runs, deadline) {
            pending.push(json!({"what": "guard_handoff", "why": format!("{e}")}));
        }
    }
    let mut recovery = vec!["next_af_call"];
    for run in unconverged {
        for actor in lifecycle::recovery_list(common, &run, deadline) {
            if !recovery.contains(&actor) {
                recovery.push(actor);
            }
        }
    }
    body["accepted"] = json!(true);
    body["pending"] = json!(pending);
    body["recovery"] = json!(recovery);
    Ok((crate::line(&body), 4))
}

fn repo_run_ids(common: &Path) -> io::Result<Vec<String>> {
    let entries = match fs::read_dir(common.join("agent-flow").join("runs")) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut runs = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name();
        if let Some(name) = name.to_str()
            && runsel::is_uuidv7(name)
        {
            runs.push(name.to_owned());
        }
    }
    runs.sort();
    Ok(runs)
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
    let lock = control::TimedLock::acquire_until(
        &control::control_lock_path(common),
        "hold-obligation",
        deadline.min(Instant::now() + STOP_LOCK_WAIT.saturating_mul(2)),
        control::HolderKillPolicy::AfterWaitOrAge(STOP_LOCK_WAIT),
    )
    .map_err(|e| format!("control.lock: {e}"))?;
    let active = control::check_held(common).map_err(|e| format!("control ledger: {e}"))?;
    if !active.is_some_and(|h| h.mode == "cancel" && h.r#gen == generation)
        || !run_needs_cancel(common, run)?
    {
        return Ok(CancelObligation::NotApplicable);
    }

    lock.verify_lock_inode()
        .map_err(|e| format!("control.lock: {e}"))?;
    let durable = scope::publish_abort_intent_with_opts(
        common,
        run,
        scope::AbortCause::Hold,
        Some("human"),
        Some(deadline),
    )
    .map_err(|e| format!("{e}"))?;
    Ok(CancelObligation::Published { durable })
}

fn check_cancel_fulfilled(common: &Path, ctl: &control::ControlState) -> Result<(), (String, u8)> {
    let runs = repo_run_ids(common).map_err(|e| (format!("cannot list runs: {e}"), 1))?;
    for run in runs {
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
            let sync_dl = Instant::now() + crate::store::COMMIT_GATE_TIMEOUT;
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
        let pending = control::pending_start_cleanup(common, req, true);
        let journal_exists = crate::journal::exists_checked(common, &req.run)
            .map_err(|e| (format!("cannot check journal for run {}: {e}", req.run), 1))?;
        if !pending.is_empty() || journal_exists {
            return Err((
                format!(
                    "hold_unfulfilled: starting run {} request {} is unfulfilled",
                    req.run, req.request_id
                ),
                2,
            ));
        }
    }
    Ok(())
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
        check_cancel_fulfilled(common, &ctl)?;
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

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

        let (out, code) = run_hold_set(&common, &common, "human", "pause").unwrap();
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
        let (msg, code) = run_hold_clear(&common).unwrap_err();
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
        let (msg, code) = run_hold_clear(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("hold_unfulfilled"), "{msg}");
        assert!(control::check_held(&common).unwrap().is_some());

        drop(held_gate);
        let (_, code) = run_hold_clear(&common).unwrap();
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

        let (msg, code) = run_hold_clear(&common).unwrap_err();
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
        assert_eq!(run_hold_clear(&common).unwrap().1, 0);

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

        let (msg, code) = run_hold_clear(&common).unwrap_err();
        assert_eq!(code, 2, "{msg}");
        assert!(msg.contains("hold_unfulfilled"), "{msg}");

        fs::write(
            run_dir.join("aborted.json"),
            serde_json::to_vec(&json!({"run": run, "kind": "corrupt", "corrupt": true})).unwrap(),
        )
        .unwrap();
        let (msg, code) = run_hold_clear(&common).unwrap_err();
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
        assert_eq!(run_hold_clear(&common).unwrap_err().1, 2);

        unbacked["unreadable"] = json!("directory");
        unbacked["last_valid_hash"] = Value::Null;
        unbacked["archive"] = Value::Null;
        unbacked["sealed"] = Value::Null;
        seed_run_genesis(&common, run);
        fs::write(&marker, crate::line(&unbacked)).unwrap();
        assert_eq!(run_hold_clear(&common).unwrap_err().1, 2);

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
        assert_eq!(run_hold_clear(&common).unwrap_err().1, 2);
        fs::write(sealed.join("ledger.jsonl"), bytes).unwrap();
        seed_run_genesis(&common, run);
        assert_eq!(run_hold_clear(&common).unwrap_err().1, 2);
        fs::write(&ledger, bytes).unwrap();
        let (_, code) = run_hold_clear(&common).unwrap();
        assert_eq!(code, 0);
        assert!(control::check_held(&common).unwrap().is_none());

        fs::remove_dir_all(&common).unwrap();
    }
}
