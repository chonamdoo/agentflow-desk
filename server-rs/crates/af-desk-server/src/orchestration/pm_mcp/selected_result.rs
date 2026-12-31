use super::{PmStatusRow, json_len, redact_field, status_row_budget, status_row_value};
use crate::features::read_api::registry::Registry;
use crate::orchestration::pm_work::{chosen_content, holds_work_tasks};
use af_desk_db::{DbError, DeskDb, PmWorkTask, WorkCompletion};
use serde_json::{Value, json};

pub(super) const FILTER: &str = "selected_result";

pub(super) fn rows(
    db: &DeskDb,
    project_id: &str,
    parent: &str,
    card: Option<&str>,
) -> Result<Vec<PmStatusRow>, DbError> {
    let session = db.get_session(parent)?;
    let registry = Registry::aliases(db)?;
    let stored = registry.stored_id(project_id);
    if !holds_work_tasks(&session)
        || session.archived_at.is_some()
        || session
            .project_id
            .as_deref()
            .map(|id| registry.stored_id(id))
            != Some(stored)
        || db.get_project(stored)?.archived_at.is_some()
    {
        return Ok(Vec::new());
    }
    Ok(db
        .list_pm_work_tasks(parent)?
        .iter()
        .rev()
        .filter(|task| {
            task.parent_session_id == parent
                && registry.stored_id(&task.slice.project_id) == stored
                && card.is_none_or(|id| id == task.slice.slice_id)
        })
        .filter_map(|task| row(task, card.is_some()))
        .collect())
}

fn row(task: &PmWorkTask, detail: bool) -> Option<PmStatusRow> {
    let result = task.result.as_ref()?;
    if !task.is_accepted() || !task.plan_approved || result["type"] != "result" {
        return None;
    }
    let choice = match task.completion {
        WorkCompletion::HumanChoice => {
            result.pointer("/content/options")?.as_array()?;
            Some(result.pointer("/choice/id")?.as_str()?)
        }
        WorkCompletion::HumanApproval if result["choice"].is_null() => None,
        _ => return None,
    };
    let content = chosen_content(result).filter(|s| !s.trim().is_empty())?;
    let mut source = json!({
        "planId": task.slice.plan_id.as_deref()?,
        "taskId": task.slice.slice_id,
        "ref": task.slice_ref,
        "attempt": task.attempt,
        "choiceId": choice,
        "title": task.title,
    });
    let mut row = PmStatusRow {
        id: task.slice.slice_id.clone(),
        kind: FILTER.into(),
        state: "confirmed".into(),
        summary: source.to_string(),
    };
    if !detail {
        return Some(row);
    }
    let room = status_row_budget();
    if content.len() < room && redact_field(content.to_owned()) == content {
        source["content"] = Value::String(content.to_owned());
        let summary = source.to_string();
        if json_len(&status_row_value(&row, &summary)) < room
            && redact_field(summary.clone()) == summary
        {
            row.summary = summary;
            return Some(row);
        }
    }
    row.state = "needs_clarification".into();
    Some(row)
}
