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
    run_with_deadline(opts, budget_deadline)
}

/// Entry point shared with `af abort --run <pre_genesis_run>` so pre-genesis run aborts
/// ALWAYS execute the full §3.5 tombstone + start-scope kill + rollback sequence (#114 #1).
pub fn run_with_deadline(
    opts: &AbortOpts,
    budget_deadline: Instant,
) -> Result<(String, u8), (String, u8)> {
    #[cfg(target_os = "macos")]
    principal::refuse_joined_control_abort()?;
    let w = crate::lifecycle::here()?;
    let common = w.common.clone();
    let leader = w.leader.clone();

    let state_dir =
        af_install::state_root::state_root(&af_install::state_root::Env::from_process()).ok();
    let scope_initial = control::self_in_scope_checked(None, state_dir.as_deref(), None);
    let confirmed_out_of_scope_initial = matches!(scope_initial, Ok(false));

    // Sweep other tombstoned requests within our remaining budget (max 2s) before acting.
    let sweep_cap = budget_deadline
        .saturating_duration_since(Instant::now())
        .min(Duration::from_secs(2));
    crate::reconcile::sweep_repo_until_with_request(
        &leader,
        &common,
        None,
        opts.request.as_deref(),
        Instant::now() + sweep_cap,
    );

    // Out-of-scope callers use overall `budget_deadline` with `AfterWaitOrAge(5s)` (#113 #2);
    // in-scope/unknown-scope callers cap `control.lock` wait at 5s with `Never` (§6.5, #124 #7).
    let (ctl_lock_deadline, lock_policy) = if confirmed_out_of_scope_initial {
        (
            budget_deadline,
            HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5)),
        )
    } else {
        (
            budget_deadline.min(Instant::now() + Duration::from_secs(5)),
            HolderKillPolicy::Never,
        )
    };
    let ctl_lock = TimedLock::acquire_until(
        &control_lock_path(&common),
        "abort-request",
        ctl_lock_deadline,
        lock_policy,
    )
    .map_err(|e| match e {
        LockError::Busy(m) => (format!("busy: {m}"), 3),
        LockError::Io(ioe) => (format!("control lock: {ioe}"), 1),
    })?;

    let ctl_state = match control::read_control_records(&common) {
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
        return Err(("invalid_args: --request or --origin required".to_owned(), 2));
    };

    let start_scope_matches = |sid: &str| -> bool {
        let canonical = req.request_id.to_ascii_lowercase();
        let sid_low = sid.to_ascii_lowercase();
        if sid_low == canonical {
            return true;
        }
        crate::control::use_legacy_start_scope_prefix()
            && canonical.chars().take(12).collect::<String>() == sid_low
    };
    let caller = principal::caller_scope(Some(&common), Some(&req.run));
    let owned_start = match &caller {
        principal::CallerScope::Outside => false,
        principal::CallerScope::Run(c) => {
            if c != &req.run {
                drop(ctl_lock);
                return Err((
                    format!(
                        "conflict_state: caller runs inside run {c} scope and does not own request {} (run {}) — nothing was written",
                        req.request_id, req.run
                    ),
                    2,
                ));
            }
            false
        }
        principal::CallerScope::Start(sid) => {
            if !start_scope_matches(sid) {
                drop(ctl_lock);
                return Err((
                    format!(
                        "conflict_state: caller start scope {sid} does not own request {} (run {}) — nothing was written",
                        req.request_id, req.run
                    ),
                    2,
                ));
            }
            true
        }
        principal::CallerScope::UnownedOrError => {
            drop(ctl_lock);
            return Err((
                format!(
                    "conflict_state: caller scope cannot prove ownership of request {} (run {}) — nothing was written",
                    req.request_id, req.run
                ),
                2,
            ));
        }
    };

    // If genesis already exists for this request's run, drop control.lock and delegate to run abort
    // forwarding `--cause` and exact `budget_deadline` (no sub-second truncation, #113 #8, #114 #6).
    if ledger_exists(&common, &req.run) {
        drop(ctl_lock);
        return crate::lifecycle::abort_cmd_with_opts_with_owner(
            &Select {
                run: Some(req.run),
                worktree: None,
            },
            opts.cause.as_deref(),
            Some(budget_deadline),
            owned_start,
        );
    }

    // Pre-genesis own-abort boundary (#83 #9, #87/#371, INV-7/INV-8).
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
        let p = principal::derive_scoped(Some(&common), Some(&req.run));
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

    // Check caller scope (§5.3, non-poisoning, fail-closed on error): pass target run_dir
    // if present (#125 B2). In-scope or scope-check-error callers stop here with rc 4 and
    // NEVER open or modify cgroup files (#114 #5).
    let run_dir = common.join("agent-flow").join("runs").join(&req.run);
    let is_best_effort = crate::scope::run_is_best_effort(&common, Some(&req.run))
        || matches!(
            crate::scope::lookup_run_scope(&common, &req.run),
            crate::scope::RunScopeLookup::ActiveGradeC { .. }
        )
        || state_dir
            .as_deref()
            .and_then(|s| af_sandbox::cgroup::read_scope_json(s).ok().flatten())
            .is_some_and(|sj| sj.grade != af_sandbox::cgroup::GRADE_A);
    let scope_after = control::self_in_scope_checked(
        Some(&run_dir),
        state_dir.as_deref(),
        req.scope_root.as_deref(),
    );
    if !confirmed_out_of_scope_initial || !matches!(scope_after, Ok(false)) {
        let pending = control::pending_for_request(&common, &req, true, false);
        let mut body = json!({
            "accepted": true,
            "request_id": req.request_id,
            "run": req.run,
            "pending": pending,
            "recovery": ["next_af_call"],
        });
        if is_best_effort {
            body["guarantee"] = json!("best_effort");
        }
        return Ok((crate::line(&body), 4));
    }

    // Out-of-scope cleanup:
    // 1) If scope_root exists -> prove start scope empty (`cgroup.kill` + `populated == 0`) ->
    //    acquire create lock (5s wait before killing holder) -> rollback journal.
    // 2) If no scope_root -> acquire create lock killing only stopped/aged holder -> rollback journal.
    let lock_policy = if req.scope_root.is_some() {
        HolderKillPolicy::AfterWaitOrAge(Duration::from_secs(5))
    } else {
        HolderKillPolicy::IfStoppedOrAge(Duration::from_secs(5))
    };

    let pending = cleanup_tombstoned_request(&leader, &common, &req, budget_deadline, lock_policy);

    // If genesis appeared concurrently before cleanup grabbed create lock, delegate to run abort!
    if ledger_exists(&common, &req.run) {
        return crate::lifecycle::abort_cmd_with_opts(
            &Select {
                run: Some(req.run),
                worktree: None,
            },
            opts.cause.as_deref(),
            Some(budget_deadline),
        );
    }

    if pending.is_empty() {
        let mut body = json!({
            "aborted_request": req.request_id,
            "run": req.run,
            "tombstoned": true,
            "converged": true,
        });
        if is_best_effort {
            body["guarantee"] = json!("best_effort");
        }
        Ok((crate::line(&body), 0))
    } else {
        let mut recovery = Vec::new();
        if control::ensure_request_guard(&leader, &common, budget_deadline) {
            recovery.push("guard");
        }
        recovery.push("next_af_call");
        let mut body = json!({
            "accepted": true,
            "request_id": req.request_id,
            "run": req.run,
            "pending": pending,
            "recovery": recovery,
        });
        if is_best_effort {
            body["guarantee"] = json!("best_effort");
        }
        Ok((crate::line(&body), 4))
    }
}
