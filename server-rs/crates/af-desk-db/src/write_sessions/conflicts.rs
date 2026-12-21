use super::{
    DbError, DeskDb, SessionGitRefs, SessionRecord, UsageInitiatorKind, append_event_on_conn,
    create_session_on_conn_with_git_refs, extract_initial_prompt_text, get_session_on_conn,
    new_uuid, normalize_started_by_value, now_iso,
};
use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

const DESKTOP_LOCAL_OWNER_ACTOR: &str = "desktop_owner:local-human";

pub enum CheckedStart {
    Created(Box<SessionRecord>, i64),
    Conflict(Value),
}

#[derive(Clone)]
pub struct Force {
    pub id: String,
    pub actor: String,
    pub reason: String,
    pub start: Value,
}

struct StoredConflict {
    conflict: Value,
    legacy: bool,
}

fn mismatch() -> DbError {
    DbError::Conflict {
        code: "work_key_changed",
        message: "Start again to check the current project and work key.".into(),
    }
}

fn closed() -> DbError {
    DbError::Conflict {
        code: "conflict_already_resolved",
        message: "This conflict has already been resolved.".into(),
    }
}

fn in_progress() -> DbError {
    DbError::Conflict {
        code: "work_in_progress",
        message: "Matching work is already in progress.".into(),
    }
}

fn not_found() -> DbError {
    DbError::NotFound {
        code: "conflict_not_found",
        message: "Conflict not found".into(),
    }
}

fn legacy_force_unsupported() -> DbError {
    DbError::Conflict {
        code: "unsupported_conflict_resolution",
        message: "Only skipping is supported for this historical conflict.".into(),
    }
}

fn is_valid_id(value: &str) -> bool {
    !value.is_empty() && value.chars().count() <= 200
}

fn parse_nullable_id(value: &Value) -> Option<Option<&str>> {
    match value {
        Value::Null => Some(None),
        Value::String(s) if is_valid_id(s) => Some(Some(s.as_str())),
        _ => None,
    }
}

fn is_valid_timestamp(value: &str) -> bool {
    DateTime::parse_from_rfc3339(value).is_ok()
}

fn is_valid_work_key(value: &str) -> bool {
    if value.is_empty() || value.chars().count() > 200 {
        return false;
    }
    let Some((prefix, rest)) = value.split_once(':') else {
        return false;
    };
    let mut prefix_bytes = prefix.bytes();
    let Some(first) = prefix_bytes.next() else {
        return false;
    };
    if !first.is_ascii_lowercase()
        || !prefix_bytes
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
    {
        return false;
    }
    rest.chars().next().is_some_and(|c| !c.is_whitespace())
        && !rest.contains('\n')
        && !rest.contains('\r')
}

fn is_valid_wrapped_work_key(value: &str) -> bool {
    is_valid_work_key(value)
        || (!value.is_empty()
            && value.chars().count() <= 200
            && !value.chars().any(char::is_whitespace)
            && !value.contains(':'))
}

fn matches_row_project_id(value: Option<&Value>, row_project_id: Option<&str>) -> bool {
    match (value, row_project_id) {
        (Some(Value::Null), None) => true,
        (Some(Value::String(s)), Some(col_pid)) => is_valid_id(col_pid) && s == col_pid,
        _ => false,
    }
}

fn is_valid_started_by(value: &Value) -> bool {
    let Some(obj) = value.as_object() else {
        return false;
    };
    let Some(kind) = obj.get("kind").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(kind, "user" | "orchestrator" | "pm" | "automation") {
        return false;
    }
    if !matches!(
        obj.get("id"),
        None | Some(Value::Null) | Some(Value::String(_))
    ) {
        return false;
    }
    match obj.get("reportTo") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s == "orchestrator",
        Some(_) => false,
    }
}

fn is_valid_wrapped_work_summary(item: &Value) -> bool {
    let Some(obj) = item.as_object() else {
        return false;
    };
    if !matches!(
        obj.get("kind").and_then(Value::as_str),
        Some("session" | "automation_run")
    ) {
        return false;
    }
    if !obj
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(is_valid_id)
    {
        return false;
    }
    if obj.get("sessionId").and_then(parse_nullable_id).is_none() {
        return false;
    }
    if obj.get("projectId").and_then(parse_nullable_id).is_none() {
        return false;
    }
    if !obj.get("startedBy").is_some_and(is_valid_started_by) {
        return false;
    }
    if obj.get("purpose").and_then(Value::as_str).is_none() {
        return false;
    }
    if !obj
        .get("workKey")
        .and_then(Value::as_str)
        .is_some_and(is_valid_wrapped_work_key)
    {
        return false;
    }
    let Some(scope) = obj.get("scope").and_then(Value::as_object) else {
        return false;
    };
    if scope.get("projectId").and_then(parse_nullable_id).is_none() {
        return false;
    }
    if let Some(paths) = scope.get("paths")
        && !paths.is_null()
        && !paths
            .as_array()
            .is_some_and(|arr| arr.iter().all(Value::is_string))
    {
        return false;
    }
    if let Some(area) = scope.get("area")
        && !area.is_null()
        && !area.is_string()
    {
        return false;
    }
    match obj.get("progress") {
        None | Some(Value::Null) => {}
        Some(Value::Object(p)) => {
            if p.get("text").and_then(Value::as_str).is_none()
                || !p
                    .get("at")
                    .and_then(Value::as_str)
                    .is_some_and(is_valid_timestamp)
            {
                return false;
            }
        }
        Some(_) => return false,
    }
    if !obj
        .get("status")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
    {
        return false;
    }
    obj.get("startedAt")
        .and_then(Value::as_str)
        .is_some_and(is_valid_timestamp)
}

fn is_valid_wrapped_start(
    value: Option<&Value>,
    row_project_id: Option<&str>,
    request_work_key: &str,
    force_allowed: bool,
) -> bool {
    match value {
        Some(Value::Null) => !force_allowed,
        Some(Value::Object(obj)) => {
            matches_row_project_id(obj.get("projectId"), row_project_id)
                && match obj.get("workKey") {
                    None | Some(Value::Null) => true,
                    Some(Value::String(k)) => k == request_work_key,
                    Some(_) => false,
                }
        }
        _ => false,
    }
}

struct QueuedOutcome {
    session_id: String,
    behind: Vec<String>,
}

struct StartedOutcome {
    session_id: String,
    automation_run_id: Option<String>,
}

enum ResolvedConflictPair {
    Skip {
        skipped: bool,
    },
    Wait {
        behind_id: Option<String>,
        queued: Option<QueuedOutcome>,
    },
    Join {
        session_id: String,
        joined: bool,
    },
    Force {
        reason: String,
        started: Option<StartedOutcome>,
    },
}

enum ConflictResolutionState {
    Open,
    Dismissed,
    Resolved(ResolvedConflictPair),
}

impl ConflictResolutionState {
    fn to_legacy_json(self) -> (Value, Value) {
        match self {
            Self::Open | Self::Dismissed => (Value::Null, Value::Null),
            Self::Resolved(pair) => pair.to_legacy_json(),
        }
    }
}

impl ResolvedConflictPair {
    fn to_legacy_json(self) -> (Value, Value) {
        match self {
            Self::Skip { skipped } => {
                let outcome = if skipped {
                    json!({ "status": "skipped" })
                } else {
                    Value::Null
                };
                (json!({ "resolution": "skip" }), outcome)
            }
            Self::Wait { behind_id, queued } => {
                let resolution = match behind_id {
                    Some(id) => json!({ "resolution": "wait", "behindId": id }),
                    None => json!({ "resolution": "wait" }),
                };
                let outcome = match queued {
                    Some(q) => json!({
                        "status": "queued",
                        "sessionId": q.session_id,
                        "behind": q.behind,
                    }),
                    None => Value::Null,
                };
                (resolution, outcome)
            }
            Self::Join { session_id, joined } => {
                let resolution = json!({ "resolution": "join", "sessionId": session_id });
                let outcome = if joined {
                    json!({ "status": "joined", "sessionId": session_id })
                } else {
                    Value::Null
                };
                (resolution, outcome)
            }
            Self::Force { reason, started } => {
                let resolution = json!({
                    "resolution": "force",
                    "reason": sanitize_summary_text(reason.trim()),
                });
                let outcome = match started {
                    Some(StartedOutcome {
                        session_id,
                        automation_run_id: Some(run_id),
                    }) => json!({
                        "status": "started",
                        "sessionId": session_id,
                        "automationRunId": run_id,
                    }),
                    Some(StartedOutcome {
                        session_id,
                        automation_run_id: None,
                    }) => json!({
                        "status": "started",
                        "sessionId": session_id,
                    }),
                    None => Value::Null,
                };
                (resolution, outcome)
            }
        }
    }
}

fn parse_valid_id(value: Option<&Value>) -> Option<&str> {
    let id = value?.as_str()?;
    is_valid_id(id).then_some(id)
}

fn existing_contains_id(existing: &[Value], candidate: &str) -> bool {
    existing.iter().any(|item| {
        item.get("id").and_then(Value::as_str) == Some(candidate)
            || item.get("sessionId").and_then(Value::as_str) == Some(candidate)
    })
}

fn parse_outcome_object(value: Option<&Value>) -> Option<Option<&Map<String, Value>>> {
    match value {
        None | Some(Value::Null) => Some(None),
        Some(Value::Object(obj)) => Some(Some(obj)),
        Some(_) => None,
    }
}

fn parse_skip_pair(outcome_obj: Option<&Map<String, Value>>) -> Option<ResolvedConflictPair> {
    let skipped = match outcome_obj {
        None => false,
        Some(out) if out.get("status").and_then(Value::as_str) == Some("skipped") => true,
        Some(_) => return None,
    };
    Some(ResolvedConflictPair::Skip { skipped })
}

fn parse_resolved_pair(
    resolution: Option<&Value>,
    outcome: Option<&Value>,
    existing: &[Value],
    allow_legacy_skip_string: bool,
) -> Option<ResolvedConflictPair> {
    let outcome_obj = parse_outcome_object(outcome)?;
    if allow_legacy_skip_string && resolution.and_then(Value::as_str) == Some("skip") {
        return parse_skip_pair(outcome_obj);
    }
    let res_obj = resolution?.as_object()?;
    match res_obj.get("resolution")?.as_str()? {
        "skip" => parse_skip_pair(outcome_obj),
        "wait" => {
            let behind_id = match res_obj.get("behindId") {
                None => None,
                Some(v) => parse_nullable_id(v)?.map(str::to_owned),
            };
            let queued = match outcome_obj {
                None => None,
                Some(out) if out.get("status").and_then(Value::as_str) == Some("queued") => {
                    let sid = parse_valid_id(out.get("sessionId"))?;
                    if existing_contains_id(existing, sid) {
                        return None;
                    }
                    let behind_raw = out.get("behind")?.as_array()?;
                    if behind_raw.is_empty() {
                        return None;
                    }
                    let mut behind = Vec::with_capacity(behind_raw.len());
                    for item in behind_raw {
                        let id = parse_valid_id(Some(item))?;
                        if id == sid {
                            return None;
                        }
                        behind.push(id.to_owned());
                    }
                    if let Some(target) = behind_id.as_deref()
                        && !behind.iter().any(|id| id == target)
                    {
                        return None;
                    }
                    Some(QueuedOutcome {
                        session_id: sid.to_owned(),
                        behind,
                    })
                }
                Some(_) => return None,
            };
            Some(ResolvedConflictPair::Wait { behind_id, queued })
        }
        "join" => {
            let target_sid = parse_valid_id(res_obj.get("sessionId"))?;
            let joined = match outcome_obj {
                None => false,
                Some(out) if out.get("status").and_then(Value::as_str) == Some("joined") => {
                    let out_sid = parse_valid_id(out.get("sessionId"))?;
                    if out_sid != target_sid {
                        return None;
                    }
                    true
                }
                Some(_) => return None,
            };
            Some(ResolvedConflictPair::Join {
                session_id: target_sid.to_owned(),
                joined,
            })
        }
        "force" => {
            let reason = res_obj.get("reason")?.as_str()?;
            if reason.trim().is_empty() {
                return None;
            }
            let started = match outcome_obj {
                None => None,
                Some(out) if out.get("status").and_then(Value::as_str) == Some("started") => {
                    let sid = parse_valid_id(out.get("sessionId"))?;
                    if existing_contains_id(existing, sid) {
                        return None;
                    }
                    let automation_run_id = match out.get("automationRunId") {
                        None => None,
                        Some(v) => match parse_nullable_id(v)? {
                            None => None,
                            Some(id) => {
                                if existing_contains_id(existing, id) {
                                    return None;
                                }
                                Some(id.to_owned())
                            }
                        },
                    };
                    Some(StartedOutcome {
                        session_id: sid.to_owned(),
                        automation_run_id,
                    })
                }
                Some(_) => return None,
            };
            Some(ResolvedConflictPair::Force {
                reason: reason.to_owned(),
                started,
            })
        }
        _ => None,
    }
}

fn parse_conflict_resolution_state(
    status: &str,
    resolution: Option<&Value>,
    outcome: Option<&Value>,
    existing: &[Value],
    allow_legacy_skip_string: bool,
) -> Option<ConflictResolutionState> {
    let no_pair = resolution.is_none_or(Value::is_null) && outcome.is_none_or(Value::is_null);
    match status {
        "open" => no_pair.then_some(ConflictResolutionState::Open),
        "dismissed" => no_pair.then_some(ConflictResolutionState::Dismissed),
        "resolved" => {
            let pair =
                parse_resolved_pair(resolution, outcome, existing, allow_legacy_skip_string)?;
            Some(ConflictResolutionState::Resolved(pair))
        }
        _ => None,
    }
}

fn validate_wrapped_conflict(
    row_id: &str,
    row_project_id: Option<&str>,
    obj: &Map<String, Value>,
) -> bool {
    if !is_valid_id(row_id) || obj.get("id").and_then(Value::as_str) != Some(row_id) {
        return false;
    }
    if !matches_row_project_id(obj.get("projectId"), row_project_id) {
        return false;
    }
    let Some(status) = obj.get("status").and_then(Value::as_str) else {
        return false;
    };
    if !matches!(status, "open" | "resolved" | "dismissed") {
        return false;
    }
    let Some(created_at) = obj.get("createdAt").and_then(Value::as_str) else {
        return false;
    };
    if !is_valid_timestamp(created_at) {
        return false;
    }
    let resolved_at_ok = match obj.get("resolvedAt") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => status != "open" && is_valid_timestamp(s),
        Some(_) => false,
    };
    if !resolved_at_ok {
        return false;
    }
    let Some(request) = obj.get("request").and_then(Value::as_object) else {
        return false;
    };
    if request.get("purpose").and_then(Value::as_str).is_none() {
        return false;
    }
    let Some(work_key) = request.get("workKey").and_then(Value::as_str) else {
        return false;
    };
    if !is_valid_wrapped_work_key(work_key) {
        return false;
    }
    if !request.get("startedBy").is_some_and(is_valid_started_by) {
        return false;
    }
    let Some(existing) = obj.get("existing").and_then(Value::as_array) else {
        return false;
    };
    if existing.is_empty() || !existing.iter().all(is_valid_wrapped_work_summary) {
        return false;
    }
    let force_allowed = match obj.get("supportedResolutions") {
        None => status == "open",
        Some(Value::Array(allowed)) if !allowed.is_empty() => {
            if !allowed
                .iter()
                .all(|entry| matches!(entry.as_str(), Some("wait" | "skip" | "join" | "force")))
            {
                return false;
            }
            status == "open" && allowed.iter().any(|entry| entry.as_str() == Some("force"))
        }
        Some(_) => return false,
    };
    if !is_valid_wrapped_start(obj.get("start"), row_project_id, work_key, force_allowed) {
        return false;
    }
    parse_conflict_resolution_state(
        status,
        obj.get("resolution"),
        obj.get("outcome"),
        existing,
        false,
    )
    .is_some()
}

fn sanitize_summary_text(value: &str) -> String {
    value
        .lines()
        .next()
        .unwrap_or("")
        .chars()
        .take(300)
        .collect()
}

fn sanitize_started_by(value: &Value) -> Option<Value> {
    let kind = value.as_object()?.get("kind")?.as_str()?;
    match kind {
        "user" | "orchestrator" | "pm" | "automation" => Some(json!({ "kind": kind })),
        _ => None,
    }
}

fn sanitize_legacy_work_summary(item: &Value) -> Option<Value> {
    let obj = item.as_object()?;
    let kind = obj.get("kind")?.as_str()?;
    if !matches!(kind, "session" | "automation_run") {
        return None;
    }
    let id = obj.get("id")?.as_str()?;
    if !is_valid_id(id) {
        return None;
    }
    let session_id = parse_nullable_id(obj.get("sessionId")?)?;
    let project_id = parse_nullable_id(obj.get("projectId")?)?;
    let started_by = sanitize_started_by(obj.get("startedBy")?)?;
    let purpose = sanitize_summary_text(obj.get("purpose")?.as_str()?);
    let work_key = obj.get("workKey")?.as_str()?;
    if !is_valid_work_key(work_key) {
        return None;
    }
    let scope_project_id = parse_nullable_id(obj.get("scope")?.as_object()?.get("projectId")?)?;
    let progress = match obj.get("progress") {
        None | Some(Value::Null) => Value::Null,
        Some(Value::Object(p)) => {
            let text = sanitize_summary_text(p.get("text")?.as_str()?);
            let at = p.get("at")?.as_str()?;
            if !is_valid_timestamp(at) {
                return None;
            }
            json!({ "text": text, "at": at })
        }
        Some(_) => return None,
    };
    let status = obj.get("status")?.as_str()?;
    if status.trim().is_empty() {
        return None;
    }
    let status_clean: String = status.chars().take(64).collect();
    let started_at = obj.get("startedAt")?.as_str()?;
    if !is_valid_timestamp(started_at) {
        return None;
    }
    Some(json!({
        "kind": kind,
        "id": id,
        "sessionId": session_id,
        "projectId": project_id,
        "startedBy": started_by,
        "purpose": purpose,
        "workKey": work_key,
        "scope": { "projectId": scope_project_id },
        "progress": progress,
        "status": status_clean,
        "startedAt": started_at,
    }))
}

fn project_legacy_conflict(
    row_id: &str,
    row_project_id: Option<&str>,
    row_created_at: &str,
    map: &Map<String, Value>,
) -> Option<Value> {
    if !is_valid_id(row_id) {
        return None;
    }
    if let Some(id_val) = map.get("id")
        && id_val.as_str() != Some(row_id)
    {
        return None;
    }
    if let Some(col_pid) = row_project_id
        && !is_valid_id(col_pid)
    {
        return None;
    }
    let project_id = match map.get("projectId") {
        None => row_project_id,
        Some(Value::Null) if row_project_id.is_none() => None,
        Some(Value::String(s)) if row_project_id == Some(s.as_str()) => Some(s.as_str()),
        Some(_) => return None,
    };
    let status = map.get("status")?.as_str()?;
    if !matches!(status, "open" | "resolved" | "dismissed") {
        return None;
    }
    let created_at = match map.get("createdAt") {
        None => row_created_at,
        Some(Value::String(s)) => s.as_str(),
        Some(_) => return None,
    };
    if !is_valid_timestamp(created_at) {
        return None;
    }
    let resolved_at = match map.get("resolvedAt") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if status != "open" && is_valid_timestamp(s) => Some(s.as_str()),
        Some(_) => return None,
    };
    let request = map.get("request")?.as_object()?;
    let purpose = sanitize_summary_text(request.get("purpose")?.as_str()?);
    let work_key = request.get("workKey")?.as_str()?;
    if !is_valid_work_key(work_key) {
        return None;
    }
    let started_by = sanitize_started_by(request.get("startedBy")?)?;
    let existing_raw = map.get("existing")?.as_array()?;
    if existing_raw.is_empty() {
        return None;
    }
    let mut existing = Vec::with_capacity(existing_raw.len());
    for item in existing_raw {
        existing.push(sanitize_legacy_work_summary(item)?);
    }
    let (resolution, outcome) = parse_conflict_resolution_state(
        status,
        map.get("resolution"),
        map.get("outcome"),
        &existing,
        true,
    )?
    .to_legacy_json();
    Some(json!({
        "id": row_id,
        "projectId": project_id,
        "status": status,
        "createdAt": created_at,
        "resolvedAt": resolved_at,
        "request": {
            "purpose": purpose,
            "workKey": work_key,
            "startedBy": started_by,
        },
        "supportedResolutions": ["skip"],
        "existing": existing,
        "start": Value::Null,
        "resolution": resolution,
        "outcome": outcome,
    }))
}

fn load_visible_conflict(
    row_id: &str,
    row_project_id: Option<&str>,
    raw_record: &str,
    row_created_at: &str,
    actor: &str,
) -> Option<StoredConflict> {
    if actor.trim().is_empty() {
        return None;
    }
    let Ok(Value::Object(mut map)) = serde_json::from_str::<Value>(raw_record) else {
        return None;
    };
    if map.contains_key("actor") || map.contains_key("conflict") || map.contains_key("signature") {
        if map.get("actor").and_then(Value::as_str) != Some(actor) {
            return None;
        }
        match map.get("signature") {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if !s.trim().is_empty() => {}
            _ => return None,
        }
        let conflict = map.remove("conflict")?;
        let conflict_obj = conflict.as_object()?;
        if !validate_wrapped_conflict(row_id, row_project_id, conflict_obj) {
            return None;
        }
        return Some(StoredConflict {
            conflict,
            legacy: false,
        });
    }
    if actor != DESKTOP_LOCAL_OWNER_ACTOR {
        return None;
    }
    let conflict = project_legacy_conflict(row_id, row_project_id, row_created_at, &map)?;
    Some(StoredConflict {
        conflict,
        legacy: true,
    })
}

fn active(
    tx: &Connection,
    project: &str,
    key: &str,
    exclude_session_id: Option<&str>,
) -> Result<Vec<Value>, DbError> {
    let mut stmt = tx.prepare(
        "SELECT s.id FROM sessions s
         WHERE s.project_id = ?1 AND s.work_key = ?2 AND s.archived_at IS NULL
         AND (?3 IS NULL OR s.id != ?3)
         AND ((s.ended_at IS NULL AND s.status IN ('starting','running','queued','waiting'))
         OR EXISTS (SELECT 1 FROM turns t WHERE t.session_id = s.id
             AND t.status IN ('starting','running','queued','waiting') AND t.completed_at IS NULL))
         ORDER BY s.created_at DESC, s.id",
    )?;
    let mut rows = stmt.query(params![project, key, exclude_session_id])?;
    let mut existing = Vec::new();
    while let Some(row) = rows.next()? {
        let s = get_session_on_conn(tx, &row.get::<_, String>(0)?)?;
        let by = normalize_started_by_value(&s.started_by);
        existing.push(json!({
            "kind":"session", "id":s.id, "sessionId":s.id, "projectId":project,
            "scope":{"projectId":project}, "workKey":key, "startedBy":{"kind":by["kind"]},
            "purpose":s.purpose, "status":s.status, "startedAt":s.created_at, "progress":null
        }));
    }
    Ok(existing)
}

fn read_stored(tx: &Connection, id: &str, actor: &str) -> Result<StoredConflict, DbError> {
    let row: Option<(String, Option<String>, String, String)> = tx
        .query_row(
            "SELECT id, project_id, record, created_at FROM conflicts WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((row_id, row_project_id, raw, row_created_at)) = row else {
        return Err(not_found());
    };
    load_visible_conflict(
        &row_id,
        row_project_id.as_deref(),
        &raw,
        &row_created_at,
        actor,
    )
    .ok_or_else(not_found)
}

fn find_open_conflict_by_signature(
    tx: &Connection,
    project: &str,
    actor: &str,
    signature: &str,
) -> Result<Option<String>, DbError> {
    let mut stmt = tx.prepare(
        "SELECT id, project_id, record, created_at FROM conflicts WHERE project_id = ?1 ORDER BY created_at DESC, rowid DESC",
    )?;
    let mut rows = stmt.query([project])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let row_project_id: Option<String> = row.get(1)?;
        let raw: String = row.get(2)?;
        let row_created_at: String = row.get(3)?;
        let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
            continue;
        };
        if parsed.get("signature").and_then(Value::as_str) == Some(signature)
            && let Some(stored) =
                load_visible_conflict(&id, row_project_id.as_deref(), &raw, &row_created_at, actor)
            && !stored.legacy
            && stored.conflict["status"].as_str() == Some("open")
        {
            return Ok(Some(id));
        }
    }
    Ok(None)
}

fn record_conflict(
    tx: &Connection,
    project: &str,
    key: &str,
    actor: &str,
    input: &Value,
    existing: Vec<Value>,
) -> Result<Value, DbError> {
    let supported = ["skip", "force"];
    let mut start = input.clone();
    if let Some(fields) = start.as_object_mut() {
        fields.remove("replacesConflict");
    }
    start["projectId"] = json!(project);
    start["workKey"] = json!(key);
    let signature = crate::write::sha256_lower_hex(&serde_json::to_vec(&json!([
        &start,
        existing.iter().map(|s| &s["id"]).collect::<Vec<_>>()
    ]))?);
    let open = find_open_conflict_by_signature(tx, project, actor, &signature)?;
    let id = if let Some(id) = open {
        id
    } else {
        let id = new_uuid();
        let now = now_iso();
        let purpose = start["purpose"]
            .as_str()
            .or_else(|| extract_initial_prompt_text(&start))
            .and_then(|s| s.lines().next())
            .unwrap_or("New session");
        let record = json!({
            "actor":actor,"signature":signature,"conflict":{
                "id":id,"projectId":project,"status":"open","createdAt":now,"resolvedAt":null,
                "request":{"purpose":purpose.chars().take(300).collect::<String>(), "workKey":key,"startedBy":{"kind":"user"}},
                "supportedResolutions":supported,"existing":existing,"start":start,"resolution":null,"outcome":null
            }
        });
        tx.execute(
            "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1,?2,?3,?4)",
            params![id, project, serde_json::to_string(&record)?, now],
        )?;
        id
    };
    Ok(
        json!({"status":"conflict","conflictId":id,"existing":existing,"supportedResolutions":supported}),
    )
}

fn resolve(
    tx: &Connection,
    actor: &str,
    id: &str,
    decision: Value,
    result: Value,
    start: Option<&Value>,
) -> Result<(Value, Option<i64>), DbError> {
    let mut stored = read_stored(tx, id, actor)?;
    let resolution_kind = decision.get("resolution").and_then(Value::as_str);
    if stored.legacy && resolution_kind != Some("skip") {
        return Err(legacy_force_unsupported());
    }
    if let Some(allowed) = stored
        .conflict
        .get("supportedResolutions")
        .and_then(Value::as_array)
        && let Some(kind) = resolution_kind
        && !allowed.iter().any(|entry| entry.as_str() == Some(kind))
    {
        return Err(legacy_force_unsupported());
    }
    if stored.conflict["status"] != "open" {
        if stored.conflict["resolution"] == decision && stored.conflict["outcome"] == result {
            return Ok((stored.conflict, None));
        }
        return Err(closed());
    }
    let now = now_iso();
    if stored.legacy {
        let decision_json = serde_json::to_string(&decision)?;
        let result_json = serde_json::to_string(&result)?;
        tx.execute(
            "UPDATE conflicts
             SET record = json_set(
                 record,
                 '$.status', 'resolved',
                 '$.resolvedAt', ?2,
                 '$.resolution', json(?3),
                 '$.outcome', json(?4)
             )
             WHERE id = ?1",
            params![id, now, decision_json, result_json],
        )?;
        stored.conflict["status"] = json!("resolved");
        stored.conflict["resolvedAt"] = json!(now);
        stored.conflict["resolution"] = decision;
        stored.conflict["outcome"] = result;
    } else {
        if let Some(start) = start {
            stored.conflict["start"] = start.clone();
        }
        stored.conflict["status"] = json!("resolved");
        stored.conflict["resolvedAt"] = json!(now);
        stored.conflict["resolution"] = decision;
        stored.conflict["outcome"] = result;
        tx.execute(
            "UPDATE conflicts SET record = ?2 WHERE id = ?1",
            params![
                id,
                serde_json::to_string(&json!({"actor": actor, "conflict": stored.conflict}))?
            ],
        )?;
    }
    tx.execute(
        "UPDATE inbox_items SET status = 'resolved', resolved_at = ?2, updated_at = ?2 \
         WHERE id = ?1 AND kind = 'conflict' AND status = 'open'",
        params![id, now],
    )?;
    let seq = append_event_on_conn(tx, None, "conflict.resolved", &json!({"conflictId": id}))?;
    Ok((stored.conflict, Some(seq)))
}

fn validate_force(
    tx: &Connection,
    force: &Force,
    project: &str,
    key: &str,
    owner: Option<&str>,
    sid: Option<&str>,
) -> Result<(), DbError> {
    if owner != Some(force.actor.as_str()) || force.reason.trim().is_empty() {
        return Err(mismatch());
    }
    let stored = read_stored(tx, &force.id, &force.actor)?;
    if stored.legacy {
        return Err(legacy_force_unsupported());
    }
    let conflict = stored.conflict;
    if conflict
        .get("supportedResolutions")
        .and_then(Value::as_array)
        .is_some_and(|allowed| !allowed.iter().any(|entry| entry.as_str() == Some("force")))
    {
        return Err(legacy_force_unsupported());
    }
    if conflict["status"] != "open" {
        return Err(closed());
    }
    let existing = active(tx, project, key, sid)?;
    if force.start["projectId"] != project
        || force.start["workKey"] != key
        || conflict["projectId"] != project
        || conflict["request"]["workKey"] != key
        || sid.is_some_and(|id| {
            conflict["existing"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|row| row["id"] == id))
        })
        || existing.iter().any(|s| {
            !conflict["existing"]
                .as_array()
                .is_some_and(|rows| rows.iter().any(|seen| seen["id"] == s["id"]))
        })
    {
        return Err(mismatch());
    }
    Ok(())
}

pub(super) fn check_initial_turn(
    tx: &Connection,
    sid: &str,
    owner: Option<&str>,
    force: Option<&Force>,
) -> Result<(), DbError> {
    let session = get_session_on_conn(tx, sid)?;
    let project = session
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let key = session.work_key.trim();
    if let Some(force) = force {
        let Some(project) = project else {
            return Err(mismatch());
        };
        if key.is_empty() {
            return Err(mismatch());
        }
        return validate_force(tx, force, project, key, owner, Some(sid));
    }
    if let Some(project) = project
        && !key.is_empty()
        && !active(tx, project, key, Some(sid))?.is_empty()
    {
        return Err(in_progress());
    }
    Ok(())
}

pub(super) fn dismiss_replaced(
    tx: &Connection,
    project: Option<&str>,
    actor: Option<&str>,
    start: &Value,
) -> Result<(), DbError> {
    if let (Some(project), Some(actor), Some(id)) =
        (project, actor, start["replacesConflict"].as_str())
    {
        let existing: Option<(String, Option<String>, String, String)> = tx
            .query_row(
                "SELECT id, project_id, record, created_at FROM conflicts WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )
            .optional()?;
        if let Some((row_id, row_project, raw, row_created_at)) = existing
            && row_project.as_deref() == Some(project)
            && let Some(stored) = load_visible_conflict(
                &row_id,
                row_project.as_deref(),
                &raw,
                &row_created_at,
                actor,
            )
            && !stored.legacy
            && stored.conflict["status"].as_str() == Some("open")
        {
            let now = now_iso();
            tx.execute(
                "UPDATE conflicts SET record = json_set(record, '$.conflict.status', 'dismissed', '$.conflict.resolvedAt', ?2) WHERE id = ?1",
                params![id, now],
            )?;
            tx.execute(
                "UPDATE inbox_items SET status = 'dismissed', resolved_at = ?2, updated_at = ?2 \
                 WHERE id = ?1 AND kind = 'conflict' AND status = 'open'",
                params![id, now],
            )?;
        }
    }
    Ok(())
}

pub(super) fn finish_force(
    tx: &Connection,
    force: &Force,
    sid: &str,
) -> Result<Option<i64>, DbError> {
    let session = get_session_on_conn(tx, sid)?;
    let stored = read_stored(tx, &force.id, &force.actor)?;
    if stored.legacy {
        return Err(legacy_force_unsupported());
    }
    let record = stored.conflict;
    if record
        .get("supportedResolutions")
        .and_then(Value::as_array)
        .is_some_and(|allowed| !allowed.iter().any(|entry| entry.as_str() == Some("force")))
    {
        return Err(legacy_force_unsupported());
    }
    if force.reason.trim().is_empty()
        || !force.start.is_object()
        || session.project_id.is_none()
        || session.project_id.as_deref() != record["projectId"].as_str()
        || record["request"]["workKey"] != session.work_key
        || force.start["projectId"] != record["projectId"]
        || force.start["workKey"] != record["request"]["workKey"]
        || record["existing"]
            .as_array()
            .is_some_and(|items| items.iter().any(|row| row["id"] == sid))
    {
        return Err(mismatch());
    }
    let (_, seq) = resolve(
        tx,
        &force.actor,
        &force.id,
        json!({"resolution":"force","reason":force.reason}),
        json!({"status":"started","sessionId":sid}),
        Some(&force.start),
    )?;
    Ok(seq)
}

impl DeskDb {
    pub fn create_checked_session(
        &self,
        input: &Value,
        initiator: UsageInitiatorKind,
        start: &Value,
        owner: Option<&str>,
        force: Option<&Force>,
        initial_turn: bool,
    ) -> Result<CheckedStart, DbError> {
        let project = input["projectId"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let key = input["workKey"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if force.is_some() && (project.is_none() || key.is_none()) {
            return Err(mismatch());
        }
        if project.is_none() || (key.is_none() && !start["replacesConflict"].is_string()) {
            let (session, seq) = self.create_session(input, initiator)?;
            return Ok(CheckedStart::Created(Box::new(session), seq));
        };
        let branch = self.resolve_public_session_git_branch(input)?;
        let refs = SessionGitRefs {
            branch: branch.as_deref(),
            base_branch: None,
        };
        self.with_write_tx(|tx| {
            if let (Some(project), Some(key)) = (project, key) {
                if let Some(force) = force {
                    validate_force(tx, force, project, key, owner, None)?;
                } else {
                    let existing = active(tx, project, key, None)?;
                    if !existing.is_empty() {
                        let actor = owner.ok_or_else(in_progress)?;
                        dismiss_replaced(tx, Some(project), Some(actor), start)?;
                        return record_conflict(tx, project, key, actor, start, existing)
                            .map(CheckedStart::Conflict);
                    }
                }
            }
            let (session, mut seq) =
                create_session_on_conn_with_git_refs(tx, input, self.data_dir(), &refs, initiator)?;
            if !initial_turn {
                if let Some(force) = force {
                    seq = finish_force(tx, force, &session.id)?.unwrap_or(seq);
                } else {
                    dismiss_replaced(tx, project, owner, start)?;
                }
            }
            Ok(CheckedStart::Created(Box::new(session), seq))
        })
    }

    pub fn session_conflict(&self, id: &str, actor: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| read_stored(conn, id, actor).map(|stored| stored.conflict))
    }

    pub fn skip_session_conflict(&self, id: &str, actor: &str) -> Result<Value, DbError> {
        self.with_write_tx(|tx| {
            let (conflict, _) = resolve(
                tx,
                actor,
                id,
                json!({"resolution":"skip"}),
                json!({"status":"skipped"}),
                None,
            )?;
            Ok(conflict)
        })
    }

    pub fn list_conflicts(&self, project: Option<&str>) -> Result<Vec<Value>, DbError> {
        self.list_session_conflicts(project, DESKTOP_LOCAL_OWNER_ACTOR, "open")
    }

    pub fn list_session_conflicts(
        &self,
        project: Option<&str>,
        actor: &str,
        status: &str,
    ) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, record, created_at FROM conflicts
                 WHERE (?1 IS NULL OR project_id = ?1)
                 ORDER BY created_at DESC, rowid DESC",
            )?;
            let mut rows = stmt.query([project])?;
            let mut out = Vec::new();
            while let Some(row) = rows.next()? {
                let row_id: String = row.get(0)?;
                let row_project_id: Option<String> = row.get(1)?;
                let raw: String = row.get(2)?;
                let row_created_at: String = row.get(3)?;
                if let Some(stored) = load_visible_conflict(
                    &row_id,
                    row_project_id.as_deref(),
                    &raw,
                    &row_created_at,
                    actor,
                ) && stored.conflict["status"].as_str() == Some(status)
                {
                    out.push(stored.conflict);
                    if out.len() >= 200 {
                        break;
                    }
                }
            }
            Ok(out)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{CheckedStart, DESKTOP_LOCAL_OWNER_ACTOR, Force};
    use crate::{DbError, DeskDb, UsageInitiatorKind};
    use rusqlite::params;
    use serde_json::{Value, json};

    fn open_test_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db")
    }

    fn seed_project_and_active_session(db: &DeskDb, work_key: &str) -> (String, String) {
        let (project, _) = db
            .create_project(&json!({
                "name": "conflict-proj",
                "path": "/tmp/conflict-proj"
            }))
            .expect("create project");
        let (session, _) = db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": "/tmp/conflict-proj",
                    "purpose": "Active work",
                    "workKey": work_key,
                    "status": "running"
                }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create active session");
        (project.id, session.id)
    }

    fn legacy_record_json(id: &str, project_id: &str, session_id: &str, work_key: &str) -> Value {
        json!({
            "id": id,
            "projectId": project_id,
            "status": "open",
            "createdAt": "2026-11-07T10:25:00.000Z",
            "resolvedAt": null,
            "request": {
                "purpose": "Fix login timeout\nSECOND_LINE_SECRET_BODY",
                "workKey": work_key,
                "startedBy": { "kind": "user", "id": "SECRET_USER_ID" },
                "extraReq": "SECRET_REQ_FIELD"
            },
            "existing": [{
                "kind": "session",
                "id": session_id,
                "sessionId": session_id,
                "projectId": project_id,
                "startedBy": { "kind": "user", "id": "SECRET_EXISTING_USER" },
                "purpose": "Running task",
                "workKey": work_key,
                "scope": { "projectId": project_id, "area": "SECRET_SCOPE_AREA" },
                "progress": null,
                "status": "running",
                "startedAt": "2026-11-07T10:24:00.000Z",
                "extraExisting": "SECRET_EXISTING_FIELD"
            }],
            "start": {
                "projectId": project_id,
                "workKey": work_key,
                "provider": "claude",
                "input": { "text": "SECRET_LEGACY_START_PROMPT" },
                "attachments": [{ "name": "secret.env" }]
            },
            "rawBody": "SECRET_RAW_LEGACY_BODY",
            "resolution": null,
            "outcome": null
        })
    }

    #[test]
    fn legacy_conflict_is_visible_sanitized_and_skippable_by_exact_local_owner_only() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let legacy_id = "legacy-conflict-1";
        let raw_legacy = legacy_record_json(legacy_id, &project_id, &session_id, "issue:2222");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    legacy_id,
                    project_id,
                    serde_json::to_string(&raw_legacy)?,
                    "2026-11-07T10:25:00.000Z",
                ],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, attempts, created_at, updated_at)
                 VALUES (?1, 'conflict', 'open', 'normal', 'needs_you', 'Already running', ?2, 1, ?3, ?3)",
                params![legacy_id, project_id, "2026-11-07T10:25:00.000Z"],
            )?;
            Ok(())
        })
        .expect("seed legacy row");

        for actor in [
            "ssh_attach:session-a",
            "desktop_owner:other-human",
            "mobile:standard",
        ] {
            assert!(
                db.list_session_conflicts(Some(&project_id), actor, "open")
                    .expect("list")
                    .is_empty(),
                "actor={actor}"
            );
            assert!(
                matches!(
                    db.session_conflict(legacy_id, actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "actor={actor}"
            );
            assert!(
                matches!(
                    db.skip_session_conflict(legacy_id, actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "actor={actor}"
            );
        }

        let listed = db
            .list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "open")
            .expect("local list");
        assert_eq!(listed.len(), 1);
        assert_eq!(
            db.list_conflicts(Some(&project_id))
                .expect("list_conflicts")
                .len(),
            1
        );
        let fetched = db
            .session_conflict(legacy_id, DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("local fetch");
        assert_eq!(fetched, listed[0]);
        assert_eq!(fetched["id"], legacy_id);
        assert_eq!(fetched["projectId"], project_id);
        assert_eq!(fetched["status"], "open");
        assert_eq!(fetched["supportedResolutions"], json!(["skip"]));
        assert!(fetched["start"].is_null());
        assert_eq!(fetched["request"]["purpose"], "Fix login timeout");
        let serialized = serde_json::to_string(&fetched).expect("serialize");
        for secret in [
            "SECRET_LEGACY_START_PROMPT",
            "SECRET_RAW_LEGACY_BODY",
            "SECRET_REQ_FIELD",
            "SECRET_EXISTING_FIELD",
            "SECRET_USER_ID",
            "SECRET_EXISTING_USER",
            "SECRET_SCOPE_AREA",
            "SECOND_LINE_SECRET_BODY",
            "secret.env",
            "rawBody",
        ] {
            assert!(!serialized.contains(secret), "leaked {secret}");
        }

        let start_body = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2222"
        });
        let force = Force {
            id: legacy_id.to_owned(),
            actor: DESKTOP_LOCAL_OWNER_ACTOR.to_owned(),
            reason: "force legacy must fail".to_owned(),
            start: start_body.clone(),
        };
        let force_err = db
            .create_checked_session(
                &start_body,
                UsageInitiatorKind::Unknown,
                &start_body,
                Some(DESKTOP_LOCAL_OWNER_ACTOR),
                Some(&force),
                false,
            )
            .err()
            .expect("legacy force must fail");
        assert!(matches!(
            force_err,
            DbError::Conflict {
                code: "unsupported_conflict_resolution",
                ..
            }
        ));
        assert_eq!(
            db.list_sessions(Some(&project_id), None, None, true)
                .expect("sessions")
                .len(),
            1
        );

        let skipped = db
            .skip_session_conflict(legacy_id, DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("skip legacy");
        assert_eq!(skipped["status"], "resolved");
        assert_eq!(skipped["resolution"], json!({"resolution": "skip"}));
        assert_eq!(skipped["outcome"], json!({"status": "skipped"}));
        assert_eq!(skipped["supportedResolutions"], json!(["skip"]));
        assert!(skipped["start"].is_null());
        let first_resolved_at = skipped["resolvedAt"]
            .as_str()
            .expect("resolvedAt")
            .to_owned();

        let (raw_stored, inbox_status, inbox_updated_at, event_count): (
            String,
            String,
            String,
            i64,
        ) = db
            .with_conn(|conn| {
                let raw_stored: String = conn.query_row(
                    "SELECT record FROM conflicts WHERE id = ?1",
                    [legacy_id],
                    |r| r.get(0),
                )?;
                let (inbox_status, inbox_updated_at): (String, String) = conn.query_row(
                    "SELECT status, updated_at FROM inbox_items WHERE id = ?1",
                    [legacy_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let event_count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'conflict.resolved'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((raw_stored, inbox_status, inbox_updated_at, event_count))
            })
            .expect("inspect db");
        let raw_parsed: Value = serde_json::from_str(&raw_stored).expect("parse stored");
        assert!(raw_parsed.get("actor").is_none());
        assert!(raw_parsed.get("conflict").is_none());
        assert_eq!(inbox_status, "resolved");
        assert_eq!(event_count, 1);

        let skipped_again = db
            .skip_session_conflict(legacy_id, DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("idempotent second skip");
        assert_eq!(skipped_again["resolvedAt"], first_resolved_at);
        let (inbox_updated_after, event_count_after): (String, i64) = db
            .with_conn(|conn| {
                let inbox_updated_after: String = conn.query_row(
                    "SELECT updated_at FROM inbox_items WHERE id = ?1",
                    [legacy_id],
                    |r| r.get(0),
                )?;
                let event_count_after: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'conflict.resolved'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((inbox_updated_after, event_count_after))
            })
            .expect("inspect after second skip");
        assert_eq!(inbox_updated_after, inbox_updated_at);
        assert_eq!(event_count_after, 1);

        assert!(
            db.list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "open")
                .expect("open after skip")
                .is_empty()
        );
        let resolved_list = db
            .list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "resolved")
            .expect("resolved list");
        assert_eq!(resolved_list.len(), 1);
        assert!(resolved_list[0]["start"].is_null());
    }

    #[test]
    fn malformed_and_foreign_rows_are_ignored_without_inferring_ownership() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let valid_legacy =
            legacy_record_json("good-legacy", &project_id, &session_id, "issue:2222");
        let mut null_actor =
            legacy_record_json("bad-null-actor", &project_id, &session_id, "issue:2222");
        null_actor["actor"] = Value::Null;
        let mut empty_existing =
            legacy_record_json("bad-empty-existing", &project_id, &session_id, "issue:2222");
        empty_existing["existing"] = json!([]);
        let id_mismatch =
            legacy_record_json("different-id", &project_id, &session_id, "issue:2222");
        let mut bad_work_key =
            legacy_record_json("bad-work-key", &project_id, &session_id, "issue:2222");
        bad_work_key["request"]["workKey"] = json!("not a valid key");
        let foreign_wrapped = json!({
            "actor": "ssh_attach:other-session",
            "signature": "sig-other",
            "conflict": legacy_record_json("foreign-wrapped", &project_id, &session_id, "issue:2222")
        });

        let malformed_rows = [
            ("bad-json", "{not valid json".to_owned()),
            ("bad-array", "[1,2,3]".to_owned()),
            ("bad-empty-obj", "{}".to_owned()),
            (
                "bad-null-actor",
                serde_json::to_string(&null_actor).unwrap(),
            ),
            (
                "bad-nonobj-conflict",
                json!({ "conflict": "corrupt", "status": "open" }).to_string(),
            ),
            (
                "bad-empty-existing",
                serde_json::to_string(&empty_existing).unwrap(),
            ),
            (
                "bad-id-mismatch",
                serde_json::to_string(&id_mismatch).unwrap(),
            ),
            (
                "bad-work-key",
                serde_json::to_string(&bad_work_key).unwrap(),
            ),
            (
                "foreign-wrapped",
                serde_json::to_string(&foreign_wrapped).unwrap(),
            ),
        ];

        db.with_conn(|conn| {
            for (id, raw) in &malformed_rows {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, "2026-11-07T10:25:00.000Z"],
                )?;
            }
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    "good-legacy",
                    project_id,
                    serde_json::to_string(&valid_legacy)?,
                    "2026-11-07T10:25:00.000Z",
                ],
            )?;
            Ok(())
        })
        .expect("seed malformed rows");

        let listed = db
            .list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "open")
            .expect("list ignores malformed rows");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0]["id"], "good-legacy");

        for (id, _) in &malformed_rows {
            assert!(
                matches!(
                    db.session_conflict(id, DESKTOP_LOCAL_OWNER_ACTOR),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "id={id}"
            );
            assert!(
                matches!(
                    db.skip_session_conflict(id, DESKTOP_LOCAL_OWNER_ACTOR),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "id={id}"
            );
        }

        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2222"
        });
        let created = db
            .create_checked_session(
                &start,
                UsageInitiatorKind::Unknown,
                &start,
                Some("ssh_attach:fresh"),
                None,
                false,
            )
            .expect("checked start survives malformed rows");
        assert!(matches!(created, CheckedStart::Conflict(_)));
    }

    #[test]
    fn new_connection_resubmitting_same_project_and_key_lists_only_its_own_conflict() {
        let db = open_test_db();
        let (project_id, _) = seed_project_and_active_session(&db, "issue:2222");
        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "purpose": "Retry same work key",
            "workKey": "issue:2222"
        });

        let CheckedStart::Conflict(c1) = db
            .create_checked_session(
                &start,
                UsageInitiatorKind::Unknown,
                &start,
                Some("ssh_attach:session-1"),
                None,
                false,
            )
            .expect("ssh 1 conflict")
        else {
            panic!("expected conflict for ssh_attach:session-1");
        };
        let c1_id = c1["conflictId"].as_str().expect("c1 id").to_owned();

        let CheckedStart::Conflict(c_local) = db
            .create_checked_session(
                &start,
                UsageInitiatorKind::Unknown,
                &start,
                Some(DESKTOP_LOCAL_OWNER_ACTOR),
                None,
                false,
            )
            .expect("local conflict")
        else {
            panic!("expected conflict for local owner");
        };
        let c_local_id = c_local["conflictId"].as_str().expect("local id").to_owned();
        assert_ne!(c1_id, c_local_id);

        assert!(
            db.list_session_conflicts(Some(&project_id), "ssh_attach:session-2", "open")
                .expect("ssh 2 before submit")
                .is_empty()
        );
        assert!(db.session_conflict(&c1_id, "ssh_attach:session-2").is_err());
        assert!(
            db.session_conflict(&c_local_id, "ssh_attach:session-2")
                .is_err()
        );

        let CheckedStart::Conflict(c2) = db
            .create_checked_session(
                &start,
                UsageInitiatorKind::Unknown,
                &start,
                Some("ssh_attach:session-2"),
                None,
                false,
            )
            .expect("ssh 2 resubmit")
        else {
            panic!("expected conflict for ssh_attach:session-2");
        };
        let c2_id = c2["conflictId"].as_str().expect("c2 id").to_owned();
        assert_ne!(c2_id, c1_id);
        assert_ne!(c2_id, c_local_id);

        let ssh2_list = db
            .list_session_conflicts(Some(&project_id), "ssh_attach:session-2", "open")
            .expect("ssh 2 list");
        assert_eq!(ssh2_list.len(), 1);
        assert_eq!(ssh2_list[0]["id"], c2_id);

        let ssh1_list = db
            .list_session_conflicts(Some(&project_id), "ssh_attach:session-1", "open")
            .expect("ssh 1 list");
        assert_eq!(ssh1_list.len(), 1);
        assert_eq!(ssh1_list[0]["id"], c1_id);

        let local_list = db
            .list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "open")
            .expect("local list");
        assert_eq!(local_list.len(), 1);
        assert_eq!(local_list[0]["id"], c_local_id);
    }

    fn seed_inbox_item(db: &DeskDb, id: &str, kind: &str, project_id: &str, ts: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, attempts, created_at, updated_at)
                 VALUES (?1, ?2, 'open', 'normal', 'needs_you', 'Item', ?3, 1, ?4, ?4)",
                params![id, kind, project_id, ts],
            )?;
            Ok(())
        })
        .expect("seed inbox item");
    }

    fn inbox_row_state(db: &DeskDb, id: &str) -> (String, Option<String>, String) {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT status, resolved_at, updated_at FROM inbox_items WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .map_err(DbError::from)
        })
        .expect("read inbox state")
    }

    fn conflict_resolved_event_count(db: &DeskDb) -> i64 {
        db.with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'conflict.resolved'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("count conflict.resolved events")
    }

    fn valid_wrapped_record_json(
        actor: &str,
        id: &str,
        project_id: &str,
        session_id: &str,
        work_key: &str,
    ) -> Value {
        json!({
            "actor": actor,
            "signature": "sig-valid-1",
            "conflict": {
                "id": id,
                "projectId": project_id,
                "status": "open",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": null,
                "request": {
                    "purpose": "Investigate conflict",
                    "workKey": work_key,
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": [{
                    "kind": "session",
                    "id": session_id,
                    "sessionId": session_id,
                    "projectId": project_id,
                    "startedBy": { "kind": "user" },
                    "purpose": "Active work",
                    "workKey": work_key,
                    "scope": { "projectId": project_id },
                    "progress": null,
                    "status": "running",
                    "startedAt": "2026-11-07T10:24:00.000Z"
                }],
                "start": {
                    "projectId": project_id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": "/tmp/conflict-proj",
                    "workKey": work_key
                },
                "resolution": null,
                "outcome": null
            }
        })
    }

    #[test]
    fn malformed_actor_matching_wrappers_cannot_list_read_resolve_dismiss_or_force_bypass() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let actor = "ssh_attach:session-1";
        let ts = "2026-11-07T10:25:00.000Z";
        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2222"
        });
        let sig = crate::write::sha256_lower_hex(
            &serde_json::to_vec(&json!([&start, [&session_id]])).expect("encode sig"),
        );

        let mut id_mismatch = valid_wrapped_record_json(
            actor,
            "different-id",
            &project_id,
            &session_id,
            "issue:2222",
        );
        id_mismatch["conflict"]["id"] = json!("wrong-row-id");

        let mut project_mismatch = valid_wrapped_record_json(
            actor,
            "bad-project-mismatch",
            &project_id,
            &session_id,
            "issue:2222",
        );
        project_mismatch["conflict"]["projectId"] = json!("other-project");

        let mut empty_existing = valid_wrapped_record_json(
            actor,
            "bad-empty-existing",
            &project_id,
            &session_id,
            "issue:2222",
        );
        empty_existing["conflict"]["existing"] = json!([]);

        let mut bad_existing_item = valid_wrapped_record_json(
            actor,
            "bad-existing-shape",
            &project_id,
            &session_id,
            "issue:2222",
        );
        bad_existing_item["conflict"]["existing"] = json!([{ "id": session_id }]);

        let mut bad_status =
            valid_wrapped_record_json(actor, "bad-status", &project_id, &session_id, "issue:2222");
        bad_status["conflict"]["status"] = json!("pending");

        let mut bad_created_at = valid_wrapped_record_json(
            actor,
            "bad-created-at",
            &project_id,
            &session_id,
            "issue:2222",
        );
        bad_created_at["conflict"]["createdAt"] = json!("not-a-timestamp");

        let mut open_resolved_at = valid_wrapped_record_json(
            actor,
            "bad-open-resolved-at",
            &project_id,
            &session_id,
            "issue:2222",
        );
        open_resolved_at["conflict"]["resolvedAt"] = json!(ts);

        let mut open_resolution = valid_wrapped_record_json(
            actor,
            "bad-open-resolution",
            &project_id,
            &session_id,
            "issue:2222",
        );
        open_resolution["conflict"]["resolution"] = json!({ "resolution": "skip" });

        let mut bad_work_key = valid_wrapped_record_json(
            actor,
            "bad-work-key",
            &project_id,
            &session_id,
            "issue:2222",
        );
        bad_work_key["conflict"]["request"]["workKey"] = json!("not a valid key");

        let mut bad_start_project = valid_wrapped_record_json(
            actor,
            "bad-start-project",
            &project_id,
            &session_id,
            "issue:2222",
        );
        bad_start_project["conflict"]["start"]["projectId"] = json!("other-project");

        let mut null_forceable_start = valid_wrapped_record_json(
            actor,
            "bad-null-start",
            &project_id,
            &session_id,
            "issue:2222",
        );
        null_forceable_start["conflict"]["start"] = Value::Null;

        let mut bad_supported = valid_wrapped_record_json(
            actor,
            "bad-supported",
            &project_id,
            &session_id,
            "issue:2222",
        );
        bad_supported["conflict"]["supportedResolutions"] = json!([]);

        let mut resolved_null_res = valid_wrapped_record_json(
            actor,
            "bad-resolved-null-res",
            &project_id,
            &session_id,
            "issue:2222",
        );
        resolved_null_res["conflict"]["status"] = json!("resolved");
        resolved_null_res["conflict"]["resolvedAt"] = json!(ts);

        let mut resolved_bad_outcome = valid_wrapped_record_json(
            actor,
            "bad-resolved-outcome",
            &project_id,
            &session_id,
            "issue:2222",
        );
        resolved_bad_outcome["conflict"]["status"] = json!("resolved");
        resolved_bad_outcome["conflict"]["resolvedAt"] = json!(ts);
        resolved_bad_outcome["conflict"]["resolution"] = json!({ "resolution": "skip" });
        resolved_bad_outcome["conflict"]["outcome"] =
            json!({ "status": "started", "sessionId": session_id });

        let mut dismissed_with_res = valid_wrapped_record_json(
            actor,
            "bad-dismissed-res",
            &project_id,
            &session_id,
            "issue:2222",
        );
        dismissed_with_res["conflict"]["status"] = json!("dismissed");
        dismissed_with_res["conflict"]["resolvedAt"] = json!(ts);
        dismissed_with_res["conflict"]["resolution"] = json!({ "resolution": "skip" });

        let mut bad_signature_type = valid_wrapped_record_json(
            actor,
            "bad-sig-type",
            &project_id,
            &session_id,
            "issue:2222",
        );
        bad_signature_type["signature"] = json!(123);

        let bad_rows = [
            (
                "bad-minimal-wrapper",
                json!({
                    "actor": actor,
                    "signature": sig,
                    "conflict": { "status": "open" }
                })
                .to_string(),
            ),
            ("bad-id-mismatch", id_mismatch.to_string()),
            ("bad-project-mismatch", project_mismatch.to_string()),
            ("bad-empty-existing", empty_existing.to_string()),
            ("bad-existing-shape", bad_existing_item.to_string()),
            ("bad-status", bad_status.to_string()),
            ("bad-created-at", bad_created_at.to_string()),
            ("bad-open-resolved-at", open_resolved_at.to_string()),
            ("bad-open-resolution", open_resolution.to_string()),
            ("bad-work-key", bad_work_key.to_string()),
            ("bad-start-project", bad_start_project.to_string()),
            ("bad-null-start", null_forceable_start.to_string()),
            ("bad-supported", bad_supported.to_string()),
            ("bad-resolved-null-res", resolved_null_res.to_string()),
            ("bad-resolved-outcome", resolved_bad_outcome.to_string()),
            ("bad-dismissed-res", dismissed_with_res.to_string()),
            ("bad-sig-type", bad_signature_type.to_string()),
        ];

        db.with_conn(|conn| {
            for (id, raw) in &bad_rows {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, ts],
                )?;
            }
            Ok(())
        })
        .expect("seed malformed wrapped rows");
        for (id, _) in &bad_rows {
            seed_inbox_item(&db, id, "conflict", &project_id, ts);
        }

        for status in ["open", "resolved", "dismissed"] {
            assert!(
                db.list_session_conflicts(Some(&project_id), actor, status)
                    .expect("list")
                    .is_empty(),
                "status={status}"
            );
        }

        let (idle_session, _) = db
            .create_session(
                &json!({
                    "projectId": project_id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": "/tmp/conflict-proj",
                    "purpose": "Pending turn check",
                    "workKey": "issue:2222",
                    "status": "idle"
                }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create idle session");
        let sessions_before = db
            .list_sessions(Some(&project_id), None, None, true)
            .expect("sessions before")
            .len();

        for (id, raw_before) in &bad_rows {
            assert!(
                matches!(
                    db.session_conflict(id, actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "get id={id}"
            );
            assert!(
                matches!(
                    db.skip_session_conflict(id, actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "skip id={id}"
            );
            let force = Force {
                id: (*id).to_owned(),
                actor: actor.to_owned(),
                reason: "bypass attempt".to_owned(),
                start: start.clone(),
            };
            assert!(
                matches!(
                    db.create_checked_session(
                        &start,
                        UsageInitiatorKind::Unknown,
                        &start,
                        Some(actor),
                        Some(&force),
                        false,
                    ),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "force create id={id}"
            );
            assert!(
                matches!(
                    db.append_initial_session_turn(
                        &idle_session.id,
                        &json!({ "text": "bypass turn" }),
                        None,
                        Some(&force),
                        Some(actor),
                    ),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "force initial turn id={id}"
            );

            let replace_start = json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "claude",
                "cwd": "/tmp/conflict-proj",
                "workKey": "issue:2222",
                "replacesConflict": id
            });
            let CheckedStart::Conflict(created) = db
                .create_checked_session(
                    &replace_start,
                    UsageInitiatorKind::Unknown,
                    &replace_start,
                    Some(actor),
                    None,
                    false,
                )
                .expect("checked start ignores malformed row")
            else {
                panic!("expected fresh conflict for id={id}");
            };
            let created_id = created["conflictId"].as_str().expect("created id");
            assert_ne!(created_id, *id);
            assert_ne!(created_id, "bad-minimal-wrapper");

            let raw_after: String = db
                .with_conn(|conn| {
                    conn.query_row("SELECT record FROM conflicts WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })
                    .map_err(DbError::from)
                })
                .expect("read raw after");
            assert_eq!(raw_after, *raw_before, "malformed row mutated id={id}");
            assert_eq!(
                inbox_row_state(&db, id),
                ("open".to_owned(), None, ts.to_owned()),
                "inbox mutated id={id}"
            );
        }

        assert_eq!(conflict_resolved_event_count(&db), 0);
        assert_eq!(
            db.list_sessions(Some(&project_id), None, None, true)
                .expect("sessions after")
                .len(),
            sessions_before
        );
        assert!(db.list_turns(&idle_session.id).expect("turns").is_empty());
        let open_after = db
            .list_session_conflicts(Some(&project_id), actor, "open")
            .expect("list open after");
        assert_eq!(open_after.len(), 1);
        assert!(bad_rows.iter().all(|(id, _)| open_after[0]["id"] != *id));
    }

    #[test]
    fn open_conflicts_with_non_null_outcome_are_rejected_for_legacy_and_wrapped() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let ts = "2026-11-07T10:25:00.000Z";
        let ssh_actor = "ssh_attach:session-outcome";

        let mut legacy_started = legacy_record_json(
            "legacy-open-started-outcome",
            &project_id,
            &session_id,
            "issue:2222",
        );
        legacy_started["resolution"] = Value::Null;
        legacy_started["outcome"] = json!({ "status": "started", "sessionId": session_id });

        let mut legacy_skipped = legacy_record_json(
            "legacy-open-skipped-outcome",
            &project_id,
            &session_id,
            "issue:2222",
        );
        legacy_skipped["resolution"] = Value::Null;
        legacy_skipped["outcome"] = json!({ "status": "skipped" });

        let mut wrapped_local = valid_wrapped_record_json(
            DESKTOP_LOCAL_OWNER_ACTOR,
            "wrapped-local-open-outcome",
            &project_id,
            &session_id,
            "issue:2222",
        );
        wrapped_local["conflict"]["resolution"] = Value::Null;
        wrapped_local["conflict"]["outcome"] =
            json!({ "status": "started", "sessionId": session_id });

        let mut wrapped_ssh = valid_wrapped_record_json(
            ssh_actor,
            "wrapped-ssh-open-outcome",
            &project_id,
            &session_id,
            "issue:2222",
        );
        wrapped_ssh["conflict"]["resolution"] = Value::Null;
        wrapped_ssh["conflict"]["outcome"] = json!({ "status": "skipped" });

        let cases = [
            (
                "legacy-open-started-outcome",
                DESKTOP_LOCAL_OWNER_ACTOR,
                legacy_started.to_string(),
            ),
            (
                "legacy-open-skipped-outcome",
                DESKTOP_LOCAL_OWNER_ACTOR,
                legacy_skipped.to_string(),
            ),
            (
                "wrapped-local-open-outcome",
                DESKTOP_LOCAL_OWNER_ACTOR,
                wrapped_local.to_string(),
            ),
            (
                "wrapped-ssh-open-outcome",
                ssh_actor,
                wrapped_ssh.to_string(),
            ),
        ];

        db.with_conn(|conn| {
            for (id, _, raw) in &cases {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, ts],
                )?;
            }
            Ok(())
        })
        .expect("seed open outcome rows");
        for (id, _, _) in &cases {
            seed_inbox_item(&db, id, "conflict", &project_id, ts);
        }

        assert!(
            db.list_conflicts(Some(&project_id))
                .expect("list_conflicts")
                .is_empty()
        );
        assert!(
            db.list_session_conflicts(Some(&project_id), ssh_actor, "open")
                .expect("ssh list")
                .is_empty()
        );

        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2222"
        });
        for (id, actor, raw_before) in &cases {
            assert!(
                matches!(
                    db.session_conflict(id, actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "get id={id}"
            );
            assert!(
                matches!(
                    db.skip_session_conflict(id, actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "skip id={id}"
            );
            let force = Force {
                id: (*id).to_owned(),
                actor: (*actor).to_owned(),
                reason: "force bad open outcome".to_owned(),
                start: start.clone(),
            };
            assert!(
                matches!(
                    db.create_checked_session(
                        &start,
                        UsageInitiatorKind::Unknown,
                        &start,
                        Some(actor),
                        Some(&force),
                        false,
                    ),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "force id={id}"
            );
            let raw_after: String = db
                .with_conn(|conn| {
                    conn.query_row("SELECT record FROM conflicts WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })
                    .map_err(DbError::from)
                })
                .expect("read raw");
            assert_eq!(raw_after, *raw_before);
            assert_eq!(
                inbox_row_state(&db, id),
                ("open".to_owned(), None, ts.to_owned())
            );
        }

        assert_eq!(conflict_resolved_event_count(&db), 0);
        assert_eq!(
            db.list_sessions(Some(&project_id), None, None, true)
                .expect("sessions")
                .len(),
            1
        );
    }

    #[test]
    fn resolve_and_dismiss_only_update_conflict_inbox_items_and_preserve_unrelated_same_id_items() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let ts = "2026-11-07T10:25:00.000Z";
        let actor_skip = "ssh_attach:skip-actor";
        let actor_force = "ssh_attach:force-actor";
        let actor_replace = "ssh_attach:replace-actor";
        let actor_conflict_inbox = "ssh_attach:conflict-inbox-actor";
        let actor_dismiss_inbox = "ssh_attach:dismiss-inbox-actor";
        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "purpose": "Retry same work key",
            "workKey": "issue:2222"
        });

        let create_conflict = |actor: &str| -> String {
            let CheckedStart::Conflict(c) = db
                .create_checked_session(
                    &start,
                    UsageInitiatorKind::Unknown,
                    &start,
                    Some(actor),
                    None,
                    false,
                )
                .expect("create conflict")
            else {
                panic!("expected conflict");
            };
            c["conflictId"].as_str().expect("conflictId").to_owned()
        };

        let c_skip_id = create_conflict(actor_skip);
        seed_inbox_item(&db, &c_skip_id, "approval", &project_id, ts);
        let skipped = db
            .skip_session_conflict(&c_skip_id, actor_skip)
            .expect("skip wrapped conflict");
        assert_eq!(skipped["status"], "resolved");
        assert_eq!(
            inbox_row_state(&db, &c_skip_id),
            ("open".to_owned(), None, ts.to_owned())
        );

        let c_force_id = create_conflict(actor_force);
        seed_inbox_item(&db, &c_force_id, "question", &project_id, ts);
        let force = Force {
            id: c_force_id.clone(),
            actor: actor_force.to_owned(),
            reason: "explicit force".to_owned(),
            start: start.clone(),
        };
        let CheckedStart::Created(forced_session, _) = db
            .create_checked_session(
                &start,
                UsageInitiatorKind::Unknown,
                &start,
                Some(actor_force),
                Some(&force),
                false,
            )
            .expect("force wrapped conflict")
        else {
            panic!("expected forced session");
        };
        let forced_conflict = db
            .session_conflict(&c_force_id, actor_force)
            .expect("read forced conflict");
        assert_eq!(forced_conflict["status"], "resolved");
        assert_eq!(
            forced_conflict["outcome"],
            json!({ "status": "started", "sessionId": forced_session.id })
        );
        assert_eq!(
            inbox_row_state(&db, &c_force_id),
            ("open".to_owned(), None, ts.to_owned())
        );

        let legacy_id = "legacy-unrelated-inbox-id";
        let raw_legacy = legacy_record_json(legacy_id, &project_id, &session_id, "issue:2222");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![legacy_id, project_id, raw_legacy.to_string(), ts],
            )?;
            Ok(())
        })
        .expect("seed legacy");
        seed_inbox_item(&db, legacy_id, "triage", &project_id, ts);
        let legacy_skipped = db
            .skip_session_conflict(legacy_id, DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("skip legacy");
        assert_eq!(legacy_skipped["status"], "resolved");
        assert_eq!(
            inbox_row_state(&db, legacy_id),
            ("open".to_owned(), None, ts.to_owned())
        );

        let c_replace_id = create_conflict(actor_replace);
        seed_inbox_item(&db, &c_replace_id, "approval", &project_id, ts);
        let replace_start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2223",
            "replacesConflict": c_replace_id
        });
        assert!(matches!(
            db.create_checked_session(
                &replace_start,
                UsageInitiatorKind::Unknown,
                &replace_start,
                Some(actor_replace),
                None,
                false,
            )
            .expect("replace with new key"),
            CheckedStart::Created(_, _)
        ));
        assert_eq!(
            db.session_conflict(&c_replace_id, actor_replace)
                .expect("dismissed conflict")["status"],
            "dismissed"
        );
        assert_eq!(
            inbox_row_state(&db, &c_replace_id),
            ("open".to_owned(), None, ts.to_owned())
        );

        let c_conflict_inbox_id = create_conflict(actor_conflict_inbox);
        seed_inbox_item(&db, &c_conflict_inbox_id, "conflict", &project_id, ts);
        db.skip_session_conflict(&c_conflict_inbox_id, actor_conflict_inbox)
            .expect("skip with conflict inbox item");
        let (status, resolved_at, _) = inbox_row_state(&db, &c_conflict_inbox_id);
        assert_eq!(status, "resolved");
        assert!(resolved_at.is_some());

        let c_dismiss_inbox_id = create_conflict(actor_dismiss_inbox);
        seed_inbox_item(&db, &c_dismiss_inbox_id, "conflict", &project_id, ts);
        let dismiss_replace = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2224",
            "replacesConflict": c_dismiss_inbox_id
        });
        assert!(matches!(
            db.create_checked_session(
                &dismiss_replace,
                UsageInitiatorKind::Unknown,
                &dismiss_replace,
                Some(actor_dismiss_inbox),
                None,
                false,
            )
            .expect("dismiss with conflict inbox item"),
            CheckedStart::Created(_, _)
        ));
        let (dismiss_status, dismiss_resolved_at, _) = inbox_row_state(&db, &c_dismiss_inbox_id);
        assert_eq!(dismiss_status, "dismissed");
        assert!(dismiss_resolved_at.is_some());
    }

    #[test]
    fn valid_wrapped_writers_and_old_scoped_histories_remain_preserved() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let actor = "ssh_attach:history-actor";
        let other_actor = "ssh_attach:other-actor";
        let ts = "2026-11-07T10:25:00.000Z";

        let old_open = json!({
            "actor": actor,
            "conflict": {
                "id": "old-scoped-open",
                "projectId": project_id,
                "status": "open",
                "createdAt": ts,
                "resolvedAt": null,
                "request": {
                    "purpose": "Nightly audit",
                    "workKey": "automation:security-audit",
                    "startedBy": {
                        "kind": "automation",
                        "id": "auto-1",
                        "reportTo": "orchestrator"
                    }
                },
                "existing": [{
                    "kind": "automation_run",
                    "id": "run-1",
                    "sessionId": null,
                    "projectId": project_id,
                    "startedBy": { "kind": "automation", "id": "auto-1" },
                    "purpose": "Nightly audit",
                    "workKey": "automation:security-audit",
                    "scope": {
                        "projectId": project_id,
                        "paths": ["src/"],
                        "area": "security"
                    },
                    "progress": {
                        "text": "Scanning",
                        "at": "2026-11-07T10:24:30.000Z"
                    },
                    "status": "running",
                    "startedAt": "2026-11-07T10:24:00.000Z"
                }],
                "start": {
                    "projectId": project_id,
                    "role": "agent"
                },
                "resolution": null,
                "outcome": null
            }
        });

        let old_wait_resolved = json!({
            "actor": actor,
            "conflict": {
                "id": "old-scoped-wait",
                "projectId": project_id,
                "status": "resolved",
                "createdAt": ts,
                "resolvedAt": "2026-11-07T10:26:00.000Z",
                "request": {
                    "purpose": "Queued follow-up",
                    "workKey": "issue:2222",
                    "startedBy": { "kind": "user" }
                },
                "existing": [{
                    "kind": "session",
                    "id": session_id,
                    "sessionId": session_id,
                    "projectId": project_id,
                    "startedBy": { "kind": "user" },
                    "purpose": "Active work",
                    "workKey": "issue:2222",
                    "scope": { "projectId": project_id },
                    "progress": null,
                    "status": "running",
                    "startedAt": "2026-11-07T10:24:00.000Z"
                }],
                "start": {
                    "projectId": project_id,
                    "workKey": "issue:2222"
                },
                "resolution": { "resolution": "wait", "behindId": session_id },
                "outcome": { "status": "queued", "sessionId": "queued-s1", "behind": [session_id] }
            }
        });

        let old_null_project = json!({
            "actor": actor,
            "conflict": {
                "id": "old-scoped-null-project",
                "projectId": null,
                "status": "resolved",
                "createdAt": ts,
                "resolvedAt": "2026-11-07T10:26:00.000Z",
                "request": {
                    "purpose": "Global check",
                    "workKey": "request:global check",
                    "startedBy": { "kind": "orchestrator" }
                },
                "existing": [{
                    "kind": "session",
                    "id": session_id,
                    "sessionId": session_id,
                    "projectId": null,
                    "startedBy": { "kind": "orchestrator" },
                    "purpose": "Active work",
                    "workKey": "request:global check",
                    "scope": { "projectId": null },
                    "progress": null,
                    "status": "running",
                    "startedAt": "2026-11-07T10:24:00.000Z"
                }],
                "start": null,
                "resolution": { "resolution": "join", "sessionId": session_id },
                "outcome": { "status": "joined", "sessionId": session_id }
            }
        });

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params!["old-scoped-open", project_id, old_open.to_string(), ts],
            )?;
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params!["old-scoped-wait", project_id, old_wait_resolved.to_string(), ts],
            )?;
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, NULL, ?2, ?3)",
                params!["old-scoped-null-project", old_null_project.to_string(), ts],
            )?;
            Ok(())
        })
        .expect("seed old scoped histories");

        assert!(
            db.list_session_conflicts(None, other_actor, "open")
                .expect("other open")
                .is_empty()
        );
        assert!(
            db.list_session_conflicts(None, other_actor, "resolved")
                .expect("other resolved")
                .is_empty()
        );
        assert!(db.session_conflict("old-scoped-open", other_actor).is_err());

        let open_list = db
            .list_session_conflicts(Some(&project_id), actor, "open")
            .expect("open history");
        assert_eq!(open_list.len(), 1);
        assert_eq!(open_list[0]["id"], "old-scoped-open");

        let resolved_all = db
            .list_session_conflicts(None, actor, "resolved")
            .expect("resolved histories");
        assert_eq!(resolved_all.len(), 2);

        let skipped = db
            .skip_session_conflict("old-scoped-open", actor)
            .expect("skip old scoped open");
        assert_eq!(skipped["status"], "resolved");
        assert_eq!(skipped["resolution"], json!({ "resolution": "skip" }));
        assert_eq!(skipped["outcome"], json!({ "status": "skipped" }));

        let skipped_again = db
            .skip_session_conflict("old-scoped-open", actor)
            .expect("idempotent skip old scoped");
        assert_eq!(skipped_again, skipped);

        let skip_only_wrapped = json!({
            "actor": actor,
            "conflict": {
                "id": "wrapped-skip-only",
                "projectId": project_id,
                "status": "open",
                "createdAt": ts,
                "resolvedAt": null,
                "request": {
                    "purpose": "Skip only conflict",
                    "workKey": "issue:2222",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip"],
                "existing": [{
                    "kind": "session",
                    "id": session_id,
                    "sessionId": session_id,
                    "projectId": project_id,
                    "startedBy": { "kind": "user" },
                    "purpose": "Active work",
                    "workKey": "issue:2222",
                    "scope": { "projectId": project_id },
                    "progress": null,
                    "status": "running",
                    "startedAt": "2026-11-07T10:24:00.000Z"
                }],
                "start": null,
                "resolution": null,
                "outcome": null
            }
        });
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params!["wrapped-skip-only", project_id, skip_only_wrapped.to_string(), ts],
            )?;
            Ok(())
        })
        .expect("seed skip-only wrapped");
        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2222"
        });
        let force = Force {
            id: "wrapped-skip-only".to_owned(),
            actor: actor.to_owned(),
            reason: "must fail on skip-only".to_owned(),
            start: start.clone(),
        };
        assert!(matches!(
            db.create_checked_session(
                &start,
                UsageInitiatorKind::Unknown,
                &start,
                Some(actor),
                Some(&force),
                false,
            ),
            Err(DbError::Conflict {
                code: "unsupported_conflict_resolution",
                ..
            })
        ));
        let skipped_only = db
            .skip_session_conflict("wrapped-skip-only", actor)
            .expect("skip skip-only wrapped");
        assert_eq!(skipped_only["status"], "resolved");
    }

    #[test]
    fn typed_pair_accepts_valid_resolved_and_optional_histories_for_scoped_and_legacy() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let actor = "ssh_attach:typed-valid";
        let other_actor = "ssh_attach:typed-other";
        let ts = "2026-11-07T10:25:00.000Z";
        let resolved_ts = "2026-11-07T10:26:00.000Z";

        let make_scoped = |id: &str, status: &str, resolution: Value, outcome: Value| {
            let mut rec =
                valid_wrapped_record_json(actor, id, &project_id, &session_id, "issue:2222");
            rec["conflict"]["status"] = json!(status);
            rec["conflict"]["resolvedAt"] = json!(resolved_ts);
            rec["conflict"]["resolution"] = resolution;
            rec["conflict"]["outcome"] = outcome;
            (id.to_owned(), rec.to_string())
        };
        let make_legacy = |id: &str, status: &str, resolution: Value, outcome: Value| {
            let mut rec = legacy_record_json(id, &project_id, &session_id, "issue:2222");
            rec["status"] = json!(status);
            rec["resolvedAt"] = json!(resolved_ts);
            rec["resolution"] = resolution;
            rec["outcome"] = outcome;
            (id.to_owned(), rec.to_string())
        };

        let scoped_rows = [
            make_scoped(
                "scoped-skip-done",
                "resolved",
                json!({ "resolution": "skip" }),
                json!({ "status": "skipped" }),
            ),
            make_scoped(
                "scoped-skip-opt",
                "resolved",
                json!({ "resolution": "skip" }),
                Value::Null,
            ),
            make_scoped(
                "scoped-force-done",
                "resolved",
                json!({ "resolution": "force", "reason": "urgent" }),
                json!({
                    "status": "started",
                    "sessionId": "forced-s1",
                    "automationRunId": "run-new-1"
                }),
            ),
            make_scoped(
                "scoped-force-opt",
                "resolved",
                json!({ "resolution": "force", "reason": "urgent" }),
                Value::Null,
            ),
            make_scoped(
                "scoped-join-done",
                "resolved",
                json!({ "resolution": "join", "sessionId": session_id }),
                json!({ "status": "joined", "sessionId": session_id }),
            ),
            make_scoped(
                "scoped-join-opt",
                "resolved",
                json!({ "resolution": "join", "sessionId": session_id }),
                Value::Null,
            ),
            make_scoped(
                "scoped-wait-target",
                "resolved",
                json!({ "resolution": "wait", "behindId": session_id }),
                json!({
                    "status": "queued",
                    "sessionId": "queued-s1",
                    "behind": [session_id, "other-active"]
                }),
            ),
            make_scoped(
                "scoped-wait-notarget",
                "resolved",
                json!({ "resolution": "wait" }),
                json!({
                    "status": "queued",
                    "sessionId": "queued-s2",
                    "behind": [session_id]
                }),
            ),
            make_scoped(
                "scoped-wait-opt",
                "resolved",
                json!({ "resolution": "wait" }),
                Value::Null,
            ),
            make_scoped("scoped-dismissed", "dismissed", Value::Null, Value::Null),
        ];

        let legacy_rows = [
            make_legacy("legacy-skip-str", "resolved", json!("skip"), Value::Null),
            make_legacy(
                "legacy-skip-done",
                "resolved",
                json!({ "resolution": "skip" }),
                json!({ "status": "skipped" }),
            ),
            make_legacy(
                "legacy-force-done",
                "resolved",
                json!({ "resolution": "force", "reason": "  hotfix\nSECRET_REASON_LINE" }),
                json!({
                    "status": "started",
                    "sessionId": "legacy-forced-1",
                    "automationRunId": "legacy-run-1"
                }),
            ),
            make_legacy(
                "legacy-join-done",
                "resolved",
                json!({ "resolution": "join", "sessionId": session_id }),
                json!({ "status": "joined", "sessionId": session_id }),
            ),
            make_legacy(
                "legacy-wait-done",
                "resolved",
                json!({ "resolution": "wait", "behindId": session_id }),
                json!({
                    "status": "queued",
                    "sessionId": "legacy-queued-1",
                    "behind": [session_id]
                }),
            ),
            make_legacy(
                "legacy-wait-opt",
                "resolved",
                json!({ "resolution": "wait" }),
                Value::Null,
            ),
            make_legacy("legacy-dismissed", "dismissed", Value::Null, Value::Null),
        ];

        db.with_conn(|conn| {
            for (id, raw) in scoped_rows.iter().chain(legacy_rows.iter()) {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, ts],
                )?;
            }
            Ok(())
        })
        .expect("seed valid typed histories");

        assert_eq!(
            db.list_session_conflicts(Some(&project_id), actor, "resolved")
                .expect("scoped resolved")
                .len(),
            9
        );
        assert_eq!(
            db.list_session_conflicts(Some(&project_id), actor, "dismissed")
                .expect("scoped dismissed")
                .len(),
            1
        );
        assert!(
            db.list_session_conflicts(Some(&project_id), other_actor, "resolved")
                .expect("other resolved")
                .is_empty()
        );
        assert!(
            db.list_session_conflicts(Some(&project_id), other_actor, "dismissed")
                .expect("other dismissed")
                .is_empty()
        );

        assert_eq!(
            db.list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "resolved")
                .expect("legacy resolved")
                .len(),
            6
        );
        assert_eq!(
            db.list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "dismissed")
                .expect("legacy dismissed")
                .len(),
            1
        );

        let legacy_skip = db
            .session_conflict("legacy-skip-str", DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("legacy skip str");
        assert_eq!(legacy_skip["resolution"], json!({ "resolution": "skip" }));
        assert!(legacy_skip["outcome"].is_null());

        let legacy_force = db
            .session_conflict("legacy-force-done", DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("legacy force");
        assert_eq!(
            legacy_force["resolution"],
            json!({ "resolution": "force", "reason": "hotfix" })
        );
        assert_eq!(
            legacy_force["outcome"],
            json!({
                "status": "started",
                "sessionId": "legacy-forced-1",
                "automationRunId": "legacy-run-1"
            })
        );
        assert!(legacy_force["start"].is_null());
        let force_serialized = serde_json::to_string(&legacy_force).expect("serialize");
        assert!(!force_serialized.contains("SECRET_REASON_LINE"));
        assert!(!force_serialized.contains("SECRET_LEGACY_START_PROMPT"));

        assert!(db.session_conflict("legacy-force-done", actor).is_err());
        assert!(
            db.session_conflict("legacy-force-done", "desktop_owner:other-human")
                .is_err()
        );
        assert!(
            db.session_conflict("scoped-join-done", DESKTOP_LOCAL_OWNER_ACTOR)
                .is_err()
        );
    }

    #[test]
    fn typed_pair_rejects_swapped_ids_mismatched_outcomes_and_preserves_unrelated_inbox() {
        let db = open_test_db();
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let actor = "ssh_attach:typed-bad";
        let ts = "2026-11-07T10:25:00.000Z";
        let resolved_ts = "2026-11-07T10:26:00.000Z";

        let bad_pairs = [
            (
                "join-swapped-target",
                "resolved",
                json!({ "resolution": "join", "sessionId": session_id }),
                json!({ "status": "joined", "sessionId": "session-other" }),
            ),
            (
                "wait-wrong-behind",
                "resolved",
                json!({ "resolution": "wait", "behindId": session_id }),
                json!({
                    "status": "queued",
                    "sessionId": "queued-1",
                    "behind": ["session-other"]
                }),
            ),
            (
                "wait-swapped-ids",
                "resolved",
                json!({ "resolution": "wait", "behindId": session_id }),
                json!({
                    "status": "queued",
                    "sessionId": session_id,
                    "behind": ["queued-1"]
                }),
            ),
            (
                "wait-notarget-swapped",
                "resolved",
                json!({ "resolution": "wait" }),
                json!({
                    "status": "queued",
                    "sessionId": session_id,
                    "behind": ["queued-1"]
                }),
            ),
            (
                "wait-self-behind",
                "resolved",
                json!({ "resolution": "wait" }),
                json!({
                    "status": "queued",
                    "sessionId": "queued-1",
                    "behind": ["queued-1"]
                }),
            ),
            (
                "wait-empty-behind",
                "resolved",
                json!({ "resolution": "wait" }),
                json!({
                    "status": "queued",
                    "sessionId": "queued-1",
                    "behind": []
                }),
            ),
            (
                "force-reused-existing",
                "resolved",
                json!({ "resolution": "force", "reason": "override" }),
                json!({ "status": "started", "sessionId": session_id }),
            ),
            (
                "force-reused-run",
                "resolved",
                json!({ "resolution": "force", "reason": "override" }),
                json!({
                    "status": "started",
                    "sessionId": "new-s1",
                    "automationRunId": session_id
                }),
            ),
            (
                "force-bad-run-type",
                "resolved",
                json!({ "resolution": "force", "reason": "override" }),
                json!({
                    "status": "started",
                    "sessionId": "new-s1",
                    "automationRunId": 123
                }),
            ),
            (
                "skip-mismatched-started",
                "resolved",
                json!({ "resolution": "skip" }),
                json!({ "status": "started", "sessionId": "new-s1" }),
            ),
            (
                "force-mismatched-skipped",
                "resolved",
                json!({ "resolution": "force", "reason": "override" }),
                json!({ "status": "skipped" }),
            ),
            (
                "force-nonobj-outcome",
                "resolved",
                json!({ "resolution": "force", "reason": "override" }),
                json!("garbage"),
            ),
            (
                "force-unknown-outcome",
                "resolved",
                json!({ "resolution": "force", "reason": "override" }),
                json!({ "status": "unknown" }),
            ),
            (
                "join-mismatched-started",
                "resolved",
                json!({ "resolution": "join", "sessionId": session_id }),
                json!({ "status": "started", "sessionId": "new-s1" }),
            ),
            (
                "wait-mismatched-joined",
                "resolved",
                json!({ "resolution": "wait", "behindId": session_id }),
                json!({ "status": "joined", "sessionId": session_id }),
            ),
            (
                "resolved-null-res",
                "resolved",
                Value::Null,
                json!({ "status": "skipped" }),
            ),
            (
                "dismissed-with-res",
                "dismissed",
                json!({ "resolution": "skip" }),
                Value::Null,
            ),
            (
                "dismissed-with-out",
                "dismissed",
                Value::Null,
                json!({ "status": "skipped" }),
            ),
        ];

        let mut cases: Vec<(String, &str, String)> = Vec::new();
        for (suffix, status, resolution, outcome) in &bad_pairs {
            let scoped_id = format!("scoped-bad-{suffix}");
            let mut scoped = valid_wrapped_record_json(
                actor,
                &scoped_id,
                &project_id,
                &session_id,
                "issue:2222",
            );
            scoped["conflict"]["status"] = json!(status);
            scoped["conflict"]["resolvedAt"] = json!(resolved_ts);
            scoped["conflict"]["resolution"] = resolution.clone();
            scoped["conflict"]["outcome"] = outcome.clone();
            cases.push((scoped_id, actor, scoped.to_string()));

            let lid = format!("legacy-bad-{suffix}");
            let mut legacy = legacy_record_json(&lid, &project_id, &session_id, "issue:2222");
            legacy["status"] = json!(status);
            legacy["resolvedAt"] = json!(resolved_ts);
            legacy["resolution"] = resolution.clone();
            legacy["outcome"] = outcome.clone();
            cases.push((lid, DESKTOP_LOCAL_OWNER_ACTOR, legacy.to_string()));
        }

        let mut scoped_bare_skip = valid_wrapped_record_json(
            actor,
            "scoped-bad-bare-skip",
            &project_id,
            &session_id,
            "issue:2222",
        );
        scoped_bare_skip["conflict"]["status"] = json!("resolved");
        scoped_bare_skip["conflict"]["resolvedAt"] = json!(resolved_ts);
        scoped_bare_skip["conflict"]["resolution"] = json!("skip");
        let bare_skip_raw = scoped_bare_skip.to_string();
        cases.push(("scoped-bad-bare-skip".to_owned(), actor, bare_skip_raw));

        let mut legacy_bare_skip_bad = legacy_record_json(
            "legacy-bad-bare-skip-out",
            &project_id,
            &session_id,
            "issue:2222",
        );
        legacy_bare_skip_bad["status"] = json!("resolved");
        legacy_bare_skip_bad["resolvedAt"] = json!(resolved_ts);
        legacy_bare_skip_bad["resolution"] = json!("skip");
        legacy_bare_skip_bad["outcome"] = json!({ "status": "started", "sessionId": "new-s1" });
        cases.push((
            "legacy-bad-bare-skip-out".to_owned(),
            DESKTOP_LOCAL_OWNER_ACTOR,
            legacy_bare_skip_bad.to_string(),
        ));

        db.with_conn(|conn| {
            for (id, _, raw) in &cases {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, ts],
                )?;
            }
            Ok(())
        })
        .expect("seed bad typed pair rows");

        for (idx, (id, _, _)) in cases.iter().enumerate() {
            let inbox_kind = if idx.is_multiple_of(2) {
                "approval"
            } else {
                "conflict"
            };
            seed_inbox_item(&db, id, inbox_kind, &project_id, ts);
        }

        for check_actor in [actor, DESKTOP_LOCAL_OWNER_ACTOR] {
            for status in ["open", "resolved", "dismissed"] {
                assert!(
                    db.list_session_conflicts(Some(&project_id), check_actor, status)
                        .expect("list")
                        .is_empty(),
                    "actor={check_actor} status={status}"
                );
            }
        }

        let start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "issue:2222"
        });
        for (id, row_actor, raw_before) in &cases {
            assert!(
                matches!(
                    db.session_conflict(id, row_actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "get id={id}"
            );
            assert!(
                matches!(
                    db.skip_session_conflict(id, row_actor),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "skip id={id}"
            );
            let force = Force {
                id: id.clone(),
                actor: (*row_actor).to_owned(),
                reason: "bypass malformed typed pair".to_owned(),
                start: start.clone(),
            };
            assert!(
                matches!(
                    db.create_checked_session(
                        &start,
                        UsageInitiatorKind::Unknown,
                        &start,
                        Some(row_actor),
                        Some(&force),
                        false,
                    ),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "force id={id}"
            );
            let raw_after: String = db
                .with_conn(|conn| {
                    conn.query_row("SELECT record FROM conflicts WHERE id = ?1", [id], |r| {
                        r.get(0)
                    })
                    .map_err(DbError::from)
                })
                .expect("read raw");
            assert_eq!(raw_after, *raw_before, "mutated id={id}");
            assert_eq!(
                inbox_row_state(&db, id),
                ("open".to_owned(), None, ts.to_owned()),
                "inbox mutated id={id}"
            );
        }

        assert_eq!(conflict_resolved_event_count(&db), 0);
        assert_eq!(
            db.list_sessions(Some(&project_id), None, None, true)
                .expect("sessions")
                .len(),
            1
        );
    }
}
