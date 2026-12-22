use std::sync::Arc;

use af_desk_db::automation_events::{
    canonical_automation_event_name, is_automation_event_name, is_github_automation_event,
};
use af_desk_db::{DbError, DeskDb, EventRecord};
use chrono::Utc;
use serde_json::{Value, json};

use crate::automation_engine::{AutomationRuntime, dispatch_automation_event, jstr};
use crate::routes_batch1::run_db;
use crate::schedule::resolve_timezone_offset;

const OMITTED_EXTERNAL_TEXT: &str = "[external text omitted]";
const MAX_HANDLE_CHARS: usize = 100;

fn is_trusted_author_association(assoc: Option<&str>) -> bool {
    matches!(
        assoc.map(str::trim).map(str::to_ascii_uppercase).as_deref(),
        Some("OWNER" | "MEMBER" | "COLLABORATOR")
    )
}

fn event_author_is_trusted(payload: &Value) -> bool {
    let assoc = [
        "/authorAssociation",
        "/issue/authorAssociation",
        "/pr/authorAssociation",
    ]
    .into_iter()
    .find_map(|pointer| payload.pointer(pointer).and_then(Value::as_str));
    is_trusted_author_association(assoc)
}

fn guarded(value: &Value, trusted: bool) -> Value {
    match value {
        Value::Null => Value::Null,
        _ if trusted => value.clone(),
        _ => json!(OMITTED_EXTERNAL_TEXT),
    }
}

fn handle(value: &Value) -> Value {
    match value.as_str().or_else(|| value["login"].as_str()) {
        None => Value::Null,
        Some(raw)
            if raw.chars().count() <= MAX_HANDLE_CHARS
                && raw.chars().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '/' | '[' | ']')
                }) =>
        {
            json!(raw)
        }
        Some(_) => json!(OMITTED_EXTERNAL_TEXT),
    }
}

fn handles(value: &Value) -> Value {
    value.as_array().into_iter().flatten().map(handle).collect()
}

fn link(value: &Value) -> Value {
    value
        .as_str()
        .filter(|raw| {
            raw.starts_with("https://") && !raw.chars().any(|c| c.is_whitespace() || c.is_control())
        })
        .map_or(Value::Null, |raw| json!(raw))
}

fn label_names(value: &Value) -> Value {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|label| label.as_str().or_else(|| label["name"].as_str()))
        .map(|name| json!(name.replace(|c: char| c.is_control(), " ")))
        .collect()
}

fn issue_context(payload: &Value, trusted: bool, out: &mut Value) {
    let issue = &payload["issue"];
    let labels = if issue["labels"].is_array() {
        &issue["labels"]
    } else {
        &payload["labels"]
    };
    out["issue"] = json!({
        "number": issue["number"].as_i64(),
        "title": guarded(&issue["title"], trusted),
        "url": link(&issue["url"]),
        "author": handle(&issue["author"]),
        "labels": label_names(labels),
        "body": guarded(&issue["body"], trusted),
    });
    if payload["added"].is_array() {
        out["addedLabels"] = label_names(&payload["added"]);
    }
    let comments: Vec<Value> = payload["comments"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|comment| {
            let trusted = is_trusted_author_association(comment["authorAssociation"].as_str());
            json!({
                "author": handle(&comment["author"]),
                "body": guarded(&comment["body"], trusted),
                "url": link(&comment["url"]),
                "createdAt": comment["createdAt"].as_str().filter(|at| chrono::DateTime::parse_from_rfc3339(at).is_ok()),
            })
        })
        .collect();
    if let Some(latest) = comments.last() {
        out["comment"] = latest.clone();
        out["comments"] = json!(comments);
    }
}

fn pr_context(payload: &Value, trusted: bool, out: &mut Value) {
    let pr = &payload["pr"];
    let failed: Value = pr["checks"]["checks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|check| {
            check["conclusion"]
                .as_str()
                .is_some_and(|end| !matches!(end, "success" | "neutral" | "skipped"))
        })
        .map(|check| guarded(&check["name"], trusted))
        .collect();
    let reviewers = if payload["reviewers"].is_array() {
        &payload["reviewers"]
    } else {
        &pr["requestedReviewers"]
    };
    out["pr"] = json!({
        "number": pr["number"].as_i64(),
        "title": guarded(&pr["title"], trusted),
        "url": link(&pr["url"]),
        "author": handle(&pr["author"]),
        "branch": guarded(&pr["headBranch"], trusted),
        "base": handle(&pr["baseBranch"]),
        "headSha": handle(&pr["headSha"]),
        "failedChecks": failed,
        "reviewers": handles(reviewers),
    });
}

fn session_context(db: &DeskDb, event: &str, session_id: &str) -> Result<Value, DbError> {
    let session = db.get_session(session_id)?;
    let own_text = session.issue.is_none() && !session.work_key.starts_with("issue:");
    let summary = session
        .result
        .as_ref()
        .and_then(|result| result.as_str().or_else(|| result["summary"].as_str()));
    Ok(json!({
        "id": session.id,
        "purpose": guarded(&json!(session.purpose), own_text),
        "workKey": session.work_key,
        "summary": guarded(&json!(summary), own_text),
        "outcome": event.strip_prefix("session.").unwrap_or(event),
    }))
}

pub(crate) fn automation_event_context(
    db: &DeskDb,
    raw_event: &str,
    project_id: Option<&str>,
    payload: &Value,
) -> Result<Value, DbError> {
    let event = canonical_automation_event_name(raw_event);
    if !is_automation_event_name(event) {
        return Ok(payload.clone());
    }
    let project = project_id.and_then(|id| db.get_project(id).ok());
    let offset = resolve_timezone_offset(project.as_ref().and_then(|p| p.timezone.as_deref()), 0);
    let now = Utc::now().with_timezone(&offset);
    let mut out = json!({
        "event": event,
        "projectId": project_id,
        "project": { "name": project.map(|p| p.name) },
        "date": now.format("%Y-%m-%d").to_string(),
        "time": now.format("%H:%M").to_string(),
    });
    let trusted = event_author_is_trusted(payload);
    if is_github_automation_event(event) {
        out["authorTrusted"] = json!(trusted);
    }
    if event.starts_with("issue.") {
        issue_context(payload, trusted, &mut out);
    } else if event.starts_with("pr.") {
        pr_context(payload, trusted, &mut out);
    } else if let Some(session_id) = jstr(payload, "sessionId") {
        out["session"] = session_context(db, event, session_id)?;
    }
    Ok(out)
}

pub(crate) async fn load_automation_event_context(
    db: &Arc<DeskDb>,
    event: &str,
    project_id: Option<&str>,
    payload: &Value,
) -> Result<Value, DbError> {
    let (event, project_id, payload) = (
        event.to_string(),
        project_id.map(ToString::to_string),
        payload.clone(),
    );
    run_db(db, move |db| {
        automation_event_context(db, &event, project_id.as_deref(), &payload)
    })
    .await
}

async fn dispatch_stored_event(runtime: &AutomationRuntime, event: &EventRecord) {
    if let Some(session_id) = event.session_id.clone()
        && run_db(&runtime.db, move |db| {
            db.is_automation_run_session(&session_id)
        })
        .await
        .unwrap_or(true)
    {
        return;
    }
    dispatch_automation_event(
        runtime,
        &event.event_type,
        jstr(&event.payload, "projectId"),
        &event.payload,
    )
    .await;
}

pub async fn drain_automation_events(runtime: &AutomationRuntime) {
    while let Ok(Some(event)) = run_db(&runtime.db, DeskDb::take_automation_event).await {
        dispatch_stored_event(runtime, &event).await;
    }
}

pub(crate) fn listens_to_github(trigger: &Value) -> bool {
    jstr(trigger, "type").is_some_and(|kind| kind.eq_ignore_ascii_case("event"))
        && jstr(trigger, "event")
            .map(canonical_automation_event_name)
            .is_some_and(is_github_automation_event)
}
