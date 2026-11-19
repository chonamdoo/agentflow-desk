//! Pre-genesis request cancellation (`af abort --request <uuid> | --origin <origin>`),
//! implementing CONTRACTS.md §3.5 and §4.6.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::control::{
    self, ControlError, LockError, TimedLock, cleanup_tombstoned_request, control_lock_path,
    ledger_exists,
};
use crate::lifecycle::{AbortOpts, Select};
use crate::principal;

pub fn run(opts: &AbortOpts) -> Result<(String, u8), (String, u8)> {
    let cwd = crate::cwd()?;
    let common = af_git::common_dir(&cwd)
        .map_err(|_| ("abort: not inside a git repository".to_owned(), 2))?;
    let leader = af_install::target::leader_of(&common).ok_or_else(|| {
        (
            "abort: the repository has no leader checkout (a bare or separate git dir)".to_owned(),
            2,
        )
    })?;

    let budget = Duration::from_secs(opts.budget.unwrap_or(20));
    let budget_deadline = Instant::now() + budget;
    let state_dir =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    let in_scope_initial = control::self_in_scope(state_dir.as_deref(), None);

    // Acquire control.lock (up to min(5s, remaining), killing stuck holder if out-of-scope).
    let lock_budget = budget_deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(5));
    let kill_after = if in_scope_initial {
        None
    } else {
        Some(lock_budget.min(Duration::from_secs(5)))
    };
    let ctl_lock = TimedLock::acquire(
        &control_lock_path(&common),
        "abort-request",
        lock_budget,
        kill_after,
    )
    .map_err(|e| match e {
        LockError::Busy(m) => (format!("busy: {m}"), 3),
        LockError::Io(ioe) => (format!("control lock: {ioe}"), 1),
    })?;

    let ctl_state = match control::read(&common) {
        Ok(Some(s)) => s,
        Ok(None) => {
            return Err((
                "abort: no matching start request found in repository control ledger".to_owned(),
                2,
            ));
        }
        Err(ControlError::Corrupt(m)) => return Err((format!("abort: {m}"), 1)),
        Err(ControlError::Io(e)) => return Err((format!("abort: {e}"), 1)),
    };

    let req = if let Some(ref req_id) = opts.request {
        ctl_state.request(req_id).cloned().ok_or_else(|| {
            (
                format!("abort: request_not_found: no start.requested for request {req_id}"),
                2,
            )
        })?
    } else if let Some(ref origin) = opts.origin {
        ctl_state
            .latest_request_for_origin(origin)
            .cloned()
            .ok_or_else(|| {
                (
                    format!("abort: origin_not_found: no start.requested for origin {origin}"),
                    2,
                )
            })?
    } else {
        return Err(("abort: --request or --origin required".to_owned(), 2));
    };

    // If genesis already exists for this request's run, drop control.lock and delegate to run abort.
    if ledger_exists(&common, &req.run) {
        drop(ctl_lock);
        return crate::lifecycle::abort_cmd(&Select {
            run: Some(req.run),
            worktree: None,
        });
    }

    // Write tombstone (`start.cancelled`) if not already tombstoned.
    if ctl_state.cancellation(&req.request_id).is_none() {
        let p = principal::derive();
        let cause = opts.cause.as_deref().unwrap_or("user");
        control::append_under_lock(
            &common,
            &ctl_lock,
            "start.cancelled",
            json!({
                "request_id": req.request_id,
                "cause": cause,
                "by": p.kind(),
            }),
        )
        .map_err(|e| (format!("abort: failed to record start.cancelled: {e}"), 1))?;
    }
    drop(ctl_lock);

    // Fault point immediately after tombstone is durable (CONTRACTS.md §13).
    crate::seams::fault("abort.tombstoned")?;

    // Check caller scope (§5.3): in-scope callers stop here with rc 4 and never touch cgroups.
    if control::self_in_scope(state_dir.as_deref(), req.scope_root.as_deref()) {
        let pending = control::pending_for_request(&common, &req, true);
        let body = json!({
            "accepted": true,
            "request_id": req.request_id,
            "run": req.run,
            "pending": pending,
            "recovery": ["next_af_call"],
        });
        return Ok((crate::line(&body), 4));
    }

    // Out-of-scope cleanup:
    // 1) If scope_root exists -> kill start-<req[..12]> & wait populated 0 -> acquire create lock
    //    (with §6.5 holder kill if starter wasn't in scope) -> rollback journal.
    // 2) If no scope_root -> skip step 1; acquire create lock without killing a live non-stopped
    //    starter (unless starter is dead/stopped), then rollback journal.
    let allow_kill_holder = if req.scope_root.is_some() {
        true
    } else if let Some(owner) = control::read_owner(&crate::journal::lock_path(&common)) {
        !control::owner_is_alive(&owner) || control::pid_is_stopped(owner.pid)
    } else {
        false
    };

    let pending =
        cleanup_tombstoned_request(&leader, &common, &req, budget_deadline, allow_kill_holder);

    // If genesis appeared concurrently before cleanup grabbed create lock, delegate to run abort!
    if ledger_exists(&common, &req.run) {
        return crate::lifecycle::abort_cmd(&Select {
            run: Some(req.run),
            worktree: None,
        });
    }

    if pending.is_empty() {
        let body = json!({
            "aborted_request": req.request_id,
            "run": req.run,
            "tombstoned": true,
            "converged": true,
        });
        Ok((crate::line(&body), 0))
    } else {
        let body = json!({
            "accepted": true,
            "request_id": req.request_id,
            "run": req.run,
            "pending": pending,
            "recovery": ["next_af_call"],
        });
        Ok((crate::line(&body), 4))
    }
}
