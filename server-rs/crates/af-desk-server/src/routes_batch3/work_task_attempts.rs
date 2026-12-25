use std::collections::HashMap;

use af_desk_db::{DbError, PmAnswerSummary, PmWorkTask, SliceState};
use serde_json::{Value, json};

use crate::orchestration::pm_runtime::read_run_facts;
use crate::orchestration::pm_work_view::{RunFacts, WorkSnapshot};
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3Context;

fn attempt_json(
    snapshot: &WorkSnapshot,
    runs: &HashMap<String, RunFacts>,
    task: PmWorkTask,
    session_visible: bool,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Value> {
    let task_id = task.slice.slice_id.clone();
    let attempt_snapshot = WorkSnapshot {
        session_id: snapshot.session_id.clone(),
        project_id: snapshot.project_id.clone(),
        tasks: vec![task],
        notes: HashMap::new(),
        runs: runs.clone(),
        answers: PmAnswerSummary::default(),
        estop: snapshot.estop,
        estop_epoch: snapshot.estop_epoch,
        host_hold: snapshot.host_hold,
    };
    let view = attempt_snapshot.one_task_json(&task_id, now)?;
    let session_id = if session_visible {
        view["sessionId"].clone()
    } else {
        Value::Null
    };
    Some(json!({
        "attempt": view["attempt"],
        "sessionId": session_id,
        "status": view["status"],
        "reason": view["reason"],
        "startedAt": view["startedAt"],
        "endedAt": view["endedAt"],
    }))
}

pub(super) async fn load_attempts_json(
    ctx: &Batch3Context<'_>,
    snapshot: &WorkSnapshot,
    task: &PmWorkTask,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Value, DbError> {
    let task_id = task.slice.slice_id.clone();
    let prior = run_db(ctx.db, move |db| db.list_prior_pm_work_attempts(&task_id)).await?;
    if prior.is_empty() {
        return Ok(json!([]));
    }
    let needs_board = prior.iter().any(|(prior_task, _)| {
        !prior_task.runs_in_session()
            && !snapshot.runs.contains_key(&prior_task.slice.slice_id)
            && matches!(
                prior_task.slice.state,
                SliceState::Submitted | SliceState::Unknown
            )
    });
    let runs = if needs_board {
        match read_run_facts(ctx.db, ctx.data_dir, &task.slice.project_id).await {
            Ok(fresh) => {
                let mut merged = snapshot.runs.clone();
                merged.extend(fresh);
                merged
            }
            Err(_) => snapshot.runs.clone(),
        }
    } else {
        snapshot.runs.clone()
    };
    let items: Vec<Value> = prior
        .into_iter()
        .filter_map(|(prior_task, session_visible)| {
            attempt_json(snapshot, &runs, prior_task, session_visible, now)
        })
        .collect();
    Ok(Value::Array(items))
}
