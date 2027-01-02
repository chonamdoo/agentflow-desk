use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use af_desk_db::bot_workflows::{
    MAX_WORKFLOW_STEPS, PARALLEL_STEP_DEADLINE_MS, eval_extract_step,
    execute_tabular_query_with_deadline, handed_input, parallel,
};
use serde_json::{Map, Value};
use tokio::runtime::Handle;

use super::jstr;

pub(crate) fn deadline() -> Instant {
    Instant::now() + Duration::from_millis(PARALLEL_STEP_DEADLINE_MS as u64)
}

pub(crate) struct Completed {
    pub output: Value,
    pub cap: i64,
    pub sessions: Vec<String>,
}

pub(crate) fn run(
    index: usize,
    step: &Value,
    state: &Map<String, Value>,
    deadline: Instant,
    check: impl Fn() -> Result<(), &'static str> + Sync,
    invoke: impl Fn(
        usize,
        &Value,
        Value,
        Duration,
        &AtomicBool,
    ) -> Result<(Value, String, i64), &'static str>
    + Sync,
) -> Result<Completed, String> {
    parallel::check_state(std::slice::from_ref(step), state).map_err(|_| "invariant_violation")?;
    let failed = AtomicBool::new(false);
    let runtime = Handle::try_current().ok();
    let branch = |lane: usize, steps: &[Value]| -> Result<_, String> {
        let _guard = runtime.as_ref().map(Handle::enter);
        let mut local = state.clone();
        let mut cap = 3;
        let mut sessions = Vec::new();
        for (offset, child) in steps.iter().enumerate() {
            if failed.load(Ordering::Acquire) {
                return Err("parallel_stopped".into());
            }
            check()?;
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return Err("trial_timeout".into());
            }
            let value = match jstr(child, "kind") {
                "extract" => eval_extract_step(child, &local)?.0,
                "tabular_query" => {
                    execute_tabular_query_with_deadline(child, &local, Some(deadline))?.0
                }
                "bot_turn" => {
                    let id = MAX_WORKFLOW_STEPS
                        + (index * parallel::MAX_BRANCHES + lane) * parallel::MAX_BRANCH_STEPS
                        + offset;
                    let (out, session, limit) = invoke(
                        id,
                        child,
                        handed_input(child, &local),
                        remaining.min(Duration::from_millis(
                            child["deadlineMs"].as_u64().unwrap_or(u64::MAX).max(1000),
                        )),
                        &failed,
                    )?;
                    cap = cap.min(limit);
                    sessions.push(session);
                    out
                }
                _ => return Err("invariant_violation".into()),
            };
            local.insert(jstr(child, "outputKey").to_string(), value);
        }
        local.retain(|k, _| !state.contains_key(k));
        Ok((local, cap, sessions))
    };
    let mut patch = Map::new();
    let mut cap = 3;
    let mut sessions = Vec::new();
    let unavailable = || {
        failed.store(true, Ordering::Release);
        "parallel_unavailable".to_string()
    };
    thread::scope(|scope| {
        let mut workers = Vec::new();
        for (lane, steps) in parallel::branches(step).enumerate() {
            let (branch, failed) = (&branch, &failed);
            workers.push(
                thread::Builder::new()
                    .spawn_scoped(scope, move || {
                        let result = catch_unwind(AssertUnwindSafe(|| branch(lane, steps)))
                            .unwrap_or_else(|_| Err("parallel_unavailable".into()));
                        if result.is_err() {
                            failed.store(true, Ordering::Release);
                        }
                        result
                    })
                    .map_err(|_| unavailable())?,
            );
        }
        let mut failure = None;
        for worker in workers {
            match worker.join().unwrap_or_else(|_| Err(unavailable())) {
                Ok((values, limit, ids)) => {
                    patch.extend(values);
                    cap = cap.min(limit);
                    sessions.extend(ids);
                }
                Err(e) if e != "parallel_stopped" && failure.is_none() => failure = Some(e),
                Err(_) => {}
            }
        }
        if let Some(e) = failure {
            return Err(e);
        }
        Ok(())
    })?;
    check()?;
    if Instant::now() >= deadline {
        return Err("trial_timeout".into());
    }
    let output = Value::Object(patch);
    if output.to_string().len() > parallel::MAX_OUTPUT_BYTES {
        return Err("workflow_output_too_large".into());
    }
    Ok(Completed {
        output,
        cap,
        sessions,
    })
}
