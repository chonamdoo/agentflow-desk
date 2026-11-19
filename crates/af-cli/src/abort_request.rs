//! Pre-genesis request cancellation (`af abort --request <uuid> | --origin <origin>`),
//! implementing CONTRACTS.md §3.5 and §4.6.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::control::{
    self, ControlError, HolderKillPolicy, LockError, TimedLock, cleanup_tombstoned_request,
    control_lock_path, ledger_exists,
};
use crate::lifecycle::{AbortOpts, Select};
use crate::principal;

pub fn run(opts: &AbortOpts) -> Result<(String, u8), (String, u8)> {
    // Capture a single overflow-safe budget deadline BEFORE sweep (CONTRACTS.md §3.5, §12, #83 #7).
    let budget_deadline = control::deadline_from_secs(opts.budget.unwrap_or(20));

    let w = crate::lifecycle::here()?;
    let common = w.common.clone();
    let leader = w.leader.clone();

    let state_dir =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    let in_scope_initial = control::self_in_scope(Some(&common), state_dir.as_deref(), None);

    // Sweep other tombstoned requests within our remaining budget (max 2s) before acting.
    let sweep_cap = budget_deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(2));
    control::sweep_tombstoned_requests(&leader, &common, sweep_cap, opts.request.as_deref());

    // Acquire control.lock (up to min(5s, remaining), killing stuck holder if out-of-scope).
    let lock_rem = budget_deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(5));
    let lock_deadline = Instant::now() + lock_rem;
    let lock_policy = if in_scope_initial {
        HolderKillPolicy::Never
    } else {
        HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5))
    };
    let ctl_lock = TimedLock::acquire_until(
        &control_lock_path(&common),
        "abort-request",
        lock_deadline,
        lock_policy,
    )
    .map_err(|e| match e {
        LockError::Busy(m) => (format!("busy: {m}"), 3),
        LockError::Io(ioe) => (format!("control lock: {ioe}"), 1),
    })?;

    let ctl_state = match control::read(&common) {
        Ok(Some(s)) => s,
        Ok(None) => {
            return Err((
                if opts.request.is_some() {
                    "request_not_found: no matching start request in repository control ledger"
                        .to_owned()
                } else {
                    "origin_not_found: no matching start request in repository control ledger"
                        .to_owned()
                },
                2,
            ));
        }
        Err(ControlError::Corrupt(m)) => return Err((format!("abort: {m}"), 1)),
        Err(ControlError::Io(e)) => return Err((format!("abort: {e}"), 1)),
    };

    let req = if let Some(ref req_id) = opts.request {
        ctl_state.request(req_id).cloned().ok_or_else(|| {
            (
                format!("request_not_found: no start.requested for request {req_id}"),
                2,
            )
        })?
    } else if let Some(ref origin) = opts.origin {
        ctl_state
            .latest_request_for_origin(origin)
            .cloned()
            .ok_or_else(|| {
                (
                    format!("origin_not_found: no start.requested for origin {origin}"),
                    2,
                )
            })?
    } else {
        return Err(("abort: --request or --origin required".to_owned(), 2));
    };

    // If genesis already exists for this request's run, drop control.lock and delegate to run abort
    // (forwarding `--cause` and remaining `--budget`, #83 #14; own-abort boundary enforced there).
    if ledger_exists(&common, &req.run) {
        drop(ctl_lock);
        let rem_secs = budget_deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
            .max(1);
        return crate::lifecycle::abort_cmd_with_opts(
            &Select {
                run: Some(req.run),
                worktree: None,
            },
            opts.cause.as_deref(),
            Some(rem_secs),
        );
    }

    // Pre-genesis own-abort boundary (#83 #9, #87/#371, INV-7/INV-8): a linked checkout
    // cannot cancel a pre-genesis request (which has no checkout ownership yet).
    if w.location.linked {
        drop(ctl_lock);
        return Err((
            format!(
                "conflict_state: request {} (run {}) is not owned by linked checkout {}; \
                 abort it from the leader checkout {} — nothing was written",
                req.request_id,
                req.run,
                w.location.top.display(),
                leader.display()
            ),
            2,
        ));
    }

    // Write tombstone (`start.cancelled`) if not already tombstoned; on retry, STILL fsync
    // control.jsonl and its parent directory so prior fsync failure is repaired (#83 #6).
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
    } else {
        control::sync_control_ledger(&common, &ctl_lock)
            .map_err(|e| (format!("abort: failed to fsync control ledger: {e}"), 1))?;
    }
    drop(ctl_lock);

    // Fault point immediately after tombstone is durable (CONTRACTS.md §13).
    crate::seams::fault("abort.tombstoned")?;

    // Check caller scope (§5.3, fail-closed): in-scope callers stop here with rc 4 and never touch cgroups.
    if control::self_in_scope(
        Some(&common),
        state_dir.as_deref(),
        req.scope_root.as_deref(),
    ) {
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
    // 1) If scope_root exists -> prove start scope empty (`cgroup.kill` + `populated == 0`) ->
    //    acquire create lock (with §6.5(a) 5s wait before killing holder) -> rollback journal.
    // 2) If no scope_root -> acquire create lock without killing a live non-stopped starter
    //    (kill only if holder is stopped after 5s wait or aged >60s), then rollback journal.
    let lock_policy = if req.scope_root.is_some() {
        HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5))
    } else {
        HolderKillPolicy::IfStoppedOrAge(Duration::from_secs(5))
    };

    let pending = cleanup_tombstoned_request(&leader, &common, &req, budget_deadline, lock_policy);

    // If genesis appeared concurrently before cleanup grabbed create lock, delegate to run abort!
    if ledger_exists(&common, &req.run) {
        control::clear_request_guard(&common, &req.request_id);
        let rem_secs = budget_deadline
            .saturating_duration_since(Instant::now())
            .as_secs()
            .max(1);
        return crate::lifecycle::abort_cmd_with_opts(
            &Select {
                run: Some(req.run),
                worktree: None,
            },
            opts.cause.as_deref(),
            Some(rem_secs),
        );
    }

    if pending.is_empty() {
        control::clear_request_guard(&common, &req.request_id);
        let body = json!({
            "aborted_request": req.request_id,
            "run": req.run,
            "tombstoned": true,
            "converged": true,
        });
        Ok((crate::line(&body), 0))
    } else {
        let mut recovery = Vec::new();
        if control::detach_request_guard(&leader, &common, &req.request_id) {
            recovery.push("guard");
        }
        recovery.push("next_af_call");
        let body = json!({
            "accepted": true,
            "request_id": req.request_id,
            "run": req.run,
            "pending": pending,
            "recovery": recovery,
        });
        Ok((crate::line(&body), 4))
    }
}
