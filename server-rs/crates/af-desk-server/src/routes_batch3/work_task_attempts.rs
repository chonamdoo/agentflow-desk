use std::collections::HashMap;

use af_desk_db::{DbError, PmWorkTask, SliceState};
use serde_json::{Value, json};

use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::orchestration::pm_runtime::read_run_facts;
use crate::orchestration::pm_work_view::{RunFacts, WorkSnapshot};
use crate::routes_batch3::Batch3Context;

fn attempt_json(
    snapshot: &WorkSnapshot,
    runs: &HashMap<String, RunFacts>,
    task: PmWorkTask,
    session_visible: bool,
    session_provider: Option<String>,
    skill_evidence: Option<Value>,
    now: chrono::DateTime<chrono::Utc>,
) -> Option<Value> {
    let task_id = task.slice.slice_id.clone();
    let mut attempt_snapshot = snapshot.for_past_attempt(task, runs.clone());
    if let Some(provider) = session_provider {
        attempt_snapshot
            .session_providers
            .insert(task_id.clone(), provider);
    }
    let view = attempt_snapshot.one_task_json(&task_id, now)?;
    let session_id = if session_visible {
        view["sessionId"].clone()
    } else {
        Value::Null
    };
    let mut value = json!({
        "attempt": view["attempt"],
        "sessionId": session_id,
        "status": view["status"],
        "reason": view["reason"],
        "startedAt": view["startedAt"],
        "endedAt": view["endedAt"],
    });
    if let (true, Some(evidence), Some(obj)) =
        (session_visible, skill_evidence, value.as_object_mut())
    {
        obj.insert("skillEvidence".to_string(), evidence);
    }
    Some(value)
}

pub(super) async fn load_attempts_json(
    ctx: &Batch3Context<'_>,
    snapshot: &WorkSnapshot,
    task: &PmWorkTask,
    now: chrono::DateTime<chrono::Utc>,
) -> Result<Value, DbError> {
    let task_id = task.slice.slice_id.clone();
    let snapshot_session_id = snapshot.session_id.clone();
    let snapshot_project_id = snapshot.project_id.clone();
    let prior = run_db(ctx.db, move |db| {
        let attempts = db.list_prior_pm_work_attempts(&task_id)?;
        let aliases = Registry::aliases(db)?;
        let stored_project_id = aliases.stored_id(&snapshot_project_id);
        let mut out = Vec::with_capacity(attempts.len());
        for (prior_task, session_visible) in attempts {
            let session_provider = if prior_task.session_id.is_some() {
                db.pm_work_session_provider(&prior_task.slice.slice_id)?
            } else {
                None
            };
            let skill_evidence = super::skill_evidence::load_from_db_for_stored_project(
                db,
                &snapshot_session_id,
                stored_project_id,
                &prior_task,
                session_visible,
            )?;
            out.push((prior_task, session_visible, session_provider, skill_evidence));
        }
        Ok(out)
    })
    .await?;
    if prior.is_empty() {
        return Ok(json!([]));
    }
    let needs_board = prior.iter().any(|(prior_task, _, _, _)| {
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
        .filter_map(
            |(prior_task, session_visible, session_provider, skill_evidence)| {
                attempt_json(
                    snapshot,
                    &runs,
                    prior_task,
                    session_visible,
                    session_provider,
                    skill_evidence,
                    now,
                )
            },
        )
        .collect();
    Ok(Value::Array(items))
}
