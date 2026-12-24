use super::{
    DbError, DeskDb, SessionGitRefs, SessionRecord, UsageInitiatorKind, append_event_on_conn,
    create_session_on_conn_with_git_refs, extract_initial_prompt_text, get_session_on_conn,
    new_uuid, normalize_started_by_value, now_iso,
};
use chrono::DateTime;
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ConflictStatus {
    Open,
    Resolved,
    Dismissed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum StartedByKind {
    User,
    Orchestrator,
    Pm,
    Automation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WrappedStartedBy {
    kind: StartedByKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum ConflictResolutionKind {
    Skip,
    Force,
    Wait,
    Join,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum WorkSummaryKind {
    Session,
    AutomationRun,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WrappedScope {
    project_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WrappedProgress {
    text: String,
    at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WrappedWorkSummary {
    kind: WorkSummaryKind,
    id: String,
    session_id: Option<String>,
    project_id: Option<String>,
    started_by: WrappedStartedBy,
    purpose: String,
    work_key: String,
    scope: WrappedScope,
    progress: Option<WrappedProgress>,
    status: String,
    started_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WrappedRequest {
    purpose: String,
    work_key: String,
    started_by: WrappedStartedBy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "resolution", rename_all = "lowercase", deny_unknown_fields)]
enum WrappedResolution {
    Skip {},
    Force {
        reason: String,
    },
    #[serde(rename_all = "camelCase")]
    Wait {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        behind_id: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Join {
        session_id: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "lowercase", deny_unknown_fields)]
enum WrappedOutcome {
    Skipped {},
    #[serde(rename_all = "camelCase")]
    Started {
        session_id: String,
    },
    #[serde(rename_all = "camelCase")]
    Joined {
        session_id: String,
    },
    #[serde(rename_all = "camelCase")]
    Queued {
        session_id: String,
        behind: Vec<String>,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct WrappedConflictRecord {
    id: String,
    project_id: String,
    status: ConflictStatus,
    created_at: String,
    resolved_at: Option<String>,
    request: WrappedRequest,
    supported_resolutions: Vec<ConflictResolutionKind>,
    existing: Vec<WrappedWorkSummary>,
    start: Map<String, Value>,
    resolution: Option<WrappedResolution>,
    outcome: Option<WrappedOutcome>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct WrappedConflictEnvelope {
    actor: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    signature: Option<String>,
    conflict: WrappedConflictRecord,
}

impl WrappedWorkSummary {
    fn is_valid(&self) -> bool {
        is_valid_id(&self.id)
            && self.session_id.as_deref().is_none_or(is_valid_id)
            && self.project_id.as_deref().is_none_or(is_valid_id)
            && !self.work_key.trim().is_empty()
            && self.scope.project_id.as_deref().is_none_or(is_valid_id)
            && self
                .progress
                .as_ref()
                .is_none_or(|p| is_valid_timestamp(&p.at))
            && !self.status.trim().is_empty()
            && self.status.chars().count() <= 64
            && is_valid_timestamp(&self.started_at)
    }
}

impl WrappedConflictRecord {
    fn is_valid(&self, row_id: &str, row_project_id: Option<&str>) -> bool {
        if !is_valid_id(row_id) || self.id != row_id {
            return false;
        }
        if !is_valid_id(&self.project_id) || row_project_id != Some(self.project_id.as_str()) {
            return false;
        }
        if !is_valid_timestamp(&self.created_at) {
            return false;
        }
        if self.request.work_key.trim().is_empty() {
            return false;
        }
        if self.supported_resolutions.is_empty() {
            return false;
        }
        if self.existing.is_empty() || self.existing.iter().any(|item| !item.is_valid()) {
            return false;
        }
        if self.start.get("projectId").and_then(Value::as_str) != Some(self.project_id.as_str())
            || self.start.get("workKey").and_then(Value::as_str)
                != Some(self.request.work_key.as_str())
        {
            return false;
        }
        match self.status {
            ConflictStatus::Open => {
                self.resolved_at.is_none() && self.resolution.is_none() && self.outcome.is_none()
            }
            ConflictStatus::Dismissed => {
                self.resolved_at.as_deref().is_none_or(is_valid_timestamp)
                    && self.resolution.is_none()
                    && self.outcome.is_none()
            }
            ConflictStatus::Resolved => {
                if !self.resolved_at.as_deref().is_none_or(is_valid_timestamp) {
                    return false;
                }
                match (&self.resolution, &self.outcome) {
                    (Some(WrappedResolution::Skip {}), None | Some(WrappedOutcome::Skipped {})) => {
                        true
                    }
                    (
                        Some(WrappedResolution::Force { reason }),
                        Some(WrappedOutcome::Started { session_id }),
                    ) => !reason.trim().is_empty() && is_valid_id(session_id),
                    (
                        Some(WrappedResolution::Force { reason }),
                        Some(WrappedOutcome::Queued { session_id, behind }),
                    ) => {
                        !reason.trim().is_empty()
                            && is_valid_id(session_id)
                            && behind.iter().all(|id| is_valid_id(id))
                    }
                    (Some(WrappedResolution::Wait { behind_id }), None) => {
                        behind_id.as_deref().is_none_or(is_valid_id)
                    }
                    (
                        Some(WrappedResolution::Wait { behind_id }),
                        Some(WrappedOutcome::Queued { session_id, behind }),
                    ) => {
                        behind_id.as_deref().is_none_or(is_valid_id)
                            && is_valid_id(session_id)
                            && behind.iter().all(|id| is_valid_id(id))
                    }
                    (Some(WrappedResolution::Join { session_id }), None) => is_valid_id(session_id),
                    (
                        Some(WrappedResolution::Join { session_id }),
                        Some(WrappedOutcome::Joined {
                            session_id: outcome_sid,
                        }),
                    ) => is_valid_id(session_id) && session_id == outcome_sid,
                    _ => false,
                }
            }
        }
    }
}

enum StoredConflict {
    Wrapped(Box<WrappedConflictEnvelope>),
    Legacy(Value),
}

impl StoredConflict {
    fn into_value(self) -> Result<Value, DbError> {
        match self {
            Self::Wrapped(env) => Ok(serde_json::to_value(env.conflict)?),
            Self::Legacy(v) => Ok(v),
        }
    }
}

fn parse_wrapped_conflict(
    row_id: &str,
    row_project_id: Option<&str>,
    raw_record: &str,
    actor: &str,
) -> Option<WrappedConflictEnvelope> {
    let envelope: WrappedConflictEnvelope = serde_json::from_str(raw_record).ok()?;
    if envelope.actor != actor {
        return None;
    }
    if !envelope.conflict.is_valid(row_id, row_project_id) {
        return None;
    }
    Some(envelope)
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
    !value.is_empty() && value.encode_utf16().count() <= 200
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

fn sanitize_legacy_resolution(value: Option<&Value>) -> Option<Value> {
    match value {
        None | Some(Value::Null) => Some(Value::Null),
        Some(Value::String(s)) if s == "skip" => Some(json!({ "resolution": "skip" })),
        Some(Value::Object(obj)) => match obj.get("resolution")?.as_str()? {
            "skip" => Some(json!({ "resolution": "skip" })),
            "wait" => match obj.get("behindId") {
                None | Some(Value::Null) => Some(json!({ "resolution": "wait" })),
                Some(Value::String(id)) if is_valid_id(id) => {
                    Some(json!({ "resolution": "wait", "behindId": id }))
                }
                Some(_) => None,
            },
            "join" => {
                let sid = obj.get("sessionId")?.as_str()?;
                is_valid_id(sid).then(|| json!({ "resolution": "join", "sessionId": sid }))
            }
            "force" => {
                let reason = obj.get("reason")?.as_str()?.trim();
                (!reason.is_empty()).then(|| {
                    json!({
                        "resolution": "force",
                        "reason": sanitize_summary_text(reason),
                    })
                })
            }
            _ => None,
        },
        Some(_) => None,
    }
}

fn sanitize_legacy_outcome(resolution: &Value, value: Option<&Value>) -> Option<Value> {
    let kind = resolution.get("resolution").and_then(Value::as_str)?;
    match kind {
        "skip" => match value {
            None | Some(Value::Null) => Some(json!({ "status": "skipped" })),
            Some(Value::Object(obj))
                if obj.get("status").and_then(Value::as_str) == Some("skipped") =>
            {
                Some(json!({ "status": "skipped" }))
            }
            Some(_) => None,
        },
        "force" => match value {
            Some(Value::Object(obj)) => match obj.get("status").and_then(Value::as_str) {
                Some("started") => {
                    let sid = obj.get("sessionId")?.as_str()?;
                    is_valid_id(sid).then(|| json!({ "status": "started", "sessionId": sid }))
                }
                Some("queued") => {
                    let sid = obj.get("sessionId")?.as_str()?;
                    if !is_valid_id(sid) {
                        return None;
                    }
                    let behind_raw = obj.get("behind")?.as_array()?;
                    let mut behind = Vec::with_capacity(behind_raw.len());
                    for item in behind_raw {
                        let id = item.as_str()?;
                        if !is_valid_id(id) {
                            return None;
                        }
                        behind.push(Value::String(id.to_owned()));
                    }
                    Some(json!({
                        "status": "queued",
                        "sessionId": sid,
                        "behind": behind,
                    }))
                }
                _ => None,
            },
            _ => None,
        },
        "wait" => match value {
            None | Some(Value::Null) => Some(Value::Null),
            Some(Value::Object(obj))
                if obj.get("status").and_then(Value::as_str) == Some("queued") =>
            {
                let sid = obj.get("sessionId")?.as_str()?;
                if !is_valid_id(sid) {
                    return None;
                }
                let behind_raw = obj.get("behind")?.as_array()?;
                let mut behind = Vec::with_capacity(behind_raw.len());
                for item in behind_raw {
                    let id = item.as_str()?;
                    if !is_valid_id(id) {
                        return None;
                    }
                    behind.push(Value::String(id.to_owned()));
                }
                Some(json!({
                    "status": "queued",
                    "sessionId": sid,
                    "behind": behind,
                }))
            }
            Some(_) => None,
        },
        "join" => {
            let expected_sid = resolution.get("sessionId")?.as_str()?;
            match value {
                None | Some(Value::Null) => Some(Value::Null),
                Some(Value::Object(obj))
                    if obj.get("status").and_then(Value::as_str) == Some("joined") =>
                {
                    let sid = obj.get("sessionId")?.as_str()?;
                    (is_valid_id(sid) && sid == expected_sid)
                        .then(|| json!({ "status": "joined", "sessionId": sid }))
                }
                Some(_) => None,
            }
        }
        _ => None,
    }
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
    let (resolution, outcome) = if status == "open" || status == "dismissed" {
        if map.get("resolution").is_some_and(|v| !v.is_null())
            || map.get("outcome").is_some_and(|v| !v.is_null())
        {
            return None;
        }
        (Value::Null, Value::Null)
    } else {
        let res = sanitize_legacy_resolution(map.get("resolution"))?;
        if res.is_null() {
            return None;
        }
        let out = sanitize_legacy_outcome(&res, map.get("outcome"))?;
        (res, out)
    };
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
    let Ok(Value::Object(map)) = serde_json::from_str::<Value>(raw_record) else {
        return None;
    };
    if map.contains_key("actor") || map.contains_key("conflict") || map.contains_key("signature") {
        let envelope = parse_wrapped_conflict(row_id, row_project_id, raw_record, actor)?;
        return Some(StoredConflict::Wrapped(Box::new(envelope)));
    }
    if actor != DESKTOP_LOCAL_OWNER_ACTOR {
        return None;
    }
    let conflict = project_legacy_conflict(row_id, row_project_id, row_created_at, &map)?;
    Some(StoredConflict::Legacy(conflict))
}

fn active(
    tx: &Connection,
    project: &str,
    key: &str,
    exclude_session_id: Option<&str>,
) -> Result<Vec<WrappedWorkSummary>, DbError> {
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
        let kind = match by["kind"].as_str() {
            Some("orchestrator") => StartedByKind::Orchestrator,
            Some("pm") => StartedByKind::Pm,
            Some("automation") => StartedByKind::Automation,
            _ => StartedByKind::User,
        };
        existing.push(WrappedWorkSummary {
            kind: WorkSummaryKind::Session,
            id: s.id.clone(),
            session_id: Some(s.id),
            project_id: Some(project.to_owned()),
            scope: WrappedScope {
                project_id: Some(project.to_owned()),
            },
            work_key: key.to_owned(),
            started_by: WrappedStartedBy { kind },
            purpose: s.purpose,
            status: s.status,
            started_at: s.created_at,
            progress: None,
        });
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
        "SELECT id, record FROM conflicts
         WHERE project_id = ?1
           AND json_valid(record) = 1
           AND json_extract(record, '$.actor') = ?2
           AND json_extract(record, '$.signature') = ?3
         ORDER BY created_at DESC, rowid DESC",
    )?;
    let mut rows = stmt.query(params![project, actor, signature])?;
    while let Some(row) = rows.next()? {
        let id: String = row.get(0)?;
        let raw: String = row.get(1)?;
        if let Some(envelope) = parse_wrapped_conflict(&id, Some(project), &raw, actor)
            && envelope.signature.as_deref() == Some(signature)
            && envelope.conflict.status == ConflictStatus::Open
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
    existing: Vec<WrappedWorkSummary>,
) -> Result<Value, DbError> {
    let supported = vec![ConflictResolutionKind::Skip, ConflictResolutionKind::Force];
    let mut start_map = input.as_object().cloned().unwrap_or_default();
    start_map.remove("replacesConflict");
    start_map.insert("projectId".to_owned(), Value::String(project.to_owned()));
    start_map.insert("workKey".to_owned(), Value::String(key.to_owned()));
    let start_val = Value::Object(start_map.clone());
    let existing_ids: Vec<&str> = existing.iter().map(|s| s.id.as_str()).collect();
    let signature =
        crate::write::sha256_lower_hex(&serde_json::to_vec(&json!([&start_val, existing_ids]))?);
    let open = find_open_conflict_by_signature(tx, project, actor, &signature)?;
    let id = if let Some(id) = open {
        id
    } else {
        let id = new_uuid();
        let now = now_iso();
        let purpose = start_val["purpose"]
            .as_str()
            .or_else(|| extract_initial_prompt_text(&start_val))
            .and_then(|s| s.lines().next())
            .unwrap_or("New session");
        let envelope = WrappedConflictEnvelope {
            actor: actor.to_owned(),
            signature: Some(signature),
            conflict: WrappedConflictRecord {
                id: id.clone(),
                project_id: project.to_owned(),
                status: ConflictStatus::Open,
                created_at: now.clone(),
                resolved_at: None,
                request: WrappedRequest {
                    purpose: purpose.chars().take(300).collect(),
                    work_key: key.to_owned(),
                    started_by: WrappedStartedBy {
                        kind: StartedByKind::User,
                    },
                },
                supported_resolutions: supported.clone(),
                existing: existing.clone(),
                start: start_map,
                resolution: None,
                outcome: None,
            },
        };
        tx.execute(
            "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1,?2,?3,?4)",
            params![id, project, serde_json::to_string(&envelope)?, now],
        )?;
        id
    };
    Ok(json!({
        "status": "conflict",
        "conflictId": id,
        "existing": existing,
        "supportedResolutions": supported
    }))
}

fn resolve(
    tx: &Connection,
    actor: &str,
    id: &str,
    decision: WrappedResolution,
    result: WrappedOutcome,
    start: Option<&Value>,
) -> Result<(Value, Option<i64>), DbError> {
    let stored = read_stored(tx, id, actor)?;
    let now = now_iso();
    let conflict_value = match stored {
        StoredConflict::Legacy(mut conflict) => {
            if !matches!(decision, WrappedResolution::Skip {}) {
                return Err(legacy_force_unsupported());
            }
            let decision_val = serde_json::to_value(&decision)?;
            let result_val = serde_json::to_value(&result)?;
            if conflict["status"] != "open" {
                if conflict["resolution"] == decision_val && conflict["outcome"] == result_val {
                    return Ok((conflict, None));
                }
                return Err(closed());
            }
            let decision_json = serde_json::to_string(&decision_val)?;
            let result_json = serde_json::to_string(&result_val)?;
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
            conflict["status"] = json!("resolved");
            conflict["resolvedAt"] = json!(now);
            conflict["resolution"] = decision_val;
            conflict["outcome"] = result_val;
            conflict
        }
        StoredConflict::Wrapped(mut envelope) => {
            if envelope.conflict.status != ConflictStatus::Open {
                if envelope.conflict.resolution.as_ref() == Some(&decision)
                    && envelope.conflict.outcome.as_ref() == Some(&result)
                {
                    return Ok((serde_json::to_value(envelope.conflict)?, None));
                }
                return Err(closed());
            }
            if let Some(start_val) = start {
                let Some(start_map) = start_val.as_object() else {
                    return Err(mismatch());
                };
                if start_map.get("projectId").and_then(Value::as_str)
                    != Some(envelope.conflict.project_id.as_str())
                    || start_map.get("workKey").and_then(Value::as_str)
                        != Some(envelope.conflict.request.work_key.as_str())
                {
                    return Err(mismatch());
                }
                envelope.conflict.start = start_map.clone();
            }
            envelope.signature = None;
            envelope.conflict.status = ConflictStatus::Resolved;
            envelope.conflict.resolved_at = Some(now.clone());
            envelope.conflict.resolution = Some(decision);
            envelope.conflict.outcome = Some(result);
            tx.execute(
                "UPDATE conflicts SET record = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(&envelope)?],
            )?;
            serde_json::to_value(envelope.conflict)?
        }
    };
    tx.execute(
        "UPDATE inbox_items SET status = 'resolved', resolved_at = ?2, updated_at = ?2 \
         WHERE id = ?1 AND kind = 'conflict' AND status = 'open'",
        params![id, now],
    )?;
    let seq = append_event_on_conn(tx, None, "conflict.resolved", &json!({"conflictId": id}))?;
    Ok((conflict_value, Some(seq)))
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
    let StoredConflict::Wrapped(envelope) = stored else {
        return Err(legacy_force_unsupported());
    };
    let conflict = envelope.conflict;
    if conflict.status != ConflictStatus::Open {
        return Err(closed());
    }
    if force
        .start
        .get("id")
        .and_then(Value::as_str)
        .is_some_and(|id| !id.is_empty() && id.encode_utf16().count() > 200)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_session_id",
            message: "Session id must be 200 UTF-16 code units or fewer".to_string(),
        });
    }
    let existing = active(tx, project, key, sid)?;
    if force.start["projectId"] != project
        || force.start["workKey"] != key
        || conflict.project_id != project
        || conflict.request.work_key != key
        || sid.is_some_and(|id| conflict.existing.iter().any(|row| row.id == id))
        || existing
            .iter()
            .any(|s| !conflict.existing.iter().any(|seen| seen.id == s.id))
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
        let existing: Option<(Option<String>, String)> = tx
            .query_row(
                "SELECT project_id, record FROM conflicts WHERE id = ?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((row_project, raw)) = existing
            && row_project.as_deref() == Some(project)
            && let Some(mut envelope) =
                parse_wrapped_conflict(id, row_project.as_deref(), &raw, actor)
            && envelope.conflict.status == ConflictStatus::Open
        {
            envelope.conflict.status = ConflictStatus::Dismissed;
            envelope.conflict.resolved_at = Some(now_iso());
            tx.execute(
                "UPDATE conflicts SET record = ?2 WHERE id = ?1",
                params![id, serde_json::to_string(&envelope)?],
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
    let StoredConflict::Wrapped(envelope) = stored else {
        return Err(legacy_force_unsupported());
    };
    let record = envelope.conflict;
    if force.reason.trim().is_empty()
        || session.project_id.as_deref() != Some(record.project_id.as_str())
        || record.request.work_key != session.work_key
        || force.start["projectId"] != record.project_id
        || force.start["workKey"] != record.request.work_key
        || record.existing.iter().any(|row| row.id == sid)
    {
        return Err(mismatch());
    }
    let (_, seq) = resolve(
        tx,
        &force.actor,
        &force.id,
        WrappedResolution::Force {
            reason: force.reason.clone(),
        },
        WrappedOutcome::Started {
            session_id: sid.to_owned(),
        },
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
            let (session, mut seq) = create_session_on_conn_with_git_refs(
                tx,
                input,
                self.data_dir(),
                &refs,
                initiator,
                None,
            )?;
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
        self.with_conn(|conn| read_stored(conn, id, actor)?.into_value())
    }

    pub fn skip_session_conflict(&self, id: &str, actor: &str) -> Result<Value, DbError> {
        self.with_write_tx(|tx| {
            let (conflict, _) = resolve(
                tx,
                actor,
                id,
                WrappedResolution::Skip {},
                WrappedOutcome::Skipped {},
                None,
            )?;
            Ok(conflict)
        })
    }

    pub fn conflict_with_project(&self, id: &str) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT project_id, record FROM conflicts WHERE id = ?1",
                    [id],
                    |r| Ok((r.get::<_, Option<String>>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?;
            Ok(row.map(|(project_id, record)| {
                json!({
                    "projectId": project_id,
                    "record": serde_json::from_str::<Value>(&record).unwrap_or(Value::Null),
                })
            }))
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
                ) {
                    let value = stored.into_value()?;
                    if value["status"].as_str() == Some(status) {
                        out.push(value);
                        if out.len() >= 200 {
                            break;
                        }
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
            (
                "bad-wrapped-minimal",
                json!({ "actor": DESKTOP_LOCAL_OWNER_ACTOR, "conflict": { "status": "open" } })
                    .to_string(),
            ),
            (
                "bad-wrapped-id-mismatch",
                json!({
                    "actor": DESKTOP_LOCAL_OWNER_ACTOR,
                    "conflict": {
                        "id": "other-id",
                        "projectId": project_id,
                        "status": "open",
                        "createdAt": "2026-11-07T10:25:00.000Z",
                        "resolvedAt": null,
                        "request": {
                            "purpose": "Wrapped mismatch",
                            "workKey": "issue:2222",
                            "startedBy": { "kind": "user" }
                        },
                        "supportedResolutions": ["skip", "force"],
                        "existing": valid_legacy["existing"],
                        "start": { "projectId": project_id, "workKey": "issue:2222" },
                        "resolution": null,
                        "outcome": null
                    }
                })
                .to_string(),
            ),
            ("bad-legacy-open-outcome", {
                let mut open_with_outcome = legacy_record_json(
                    "bad-legacy-open-outcome",
                    &project_id,
                    &session_id,
                    "issue:2222",
                );
                open_with_outcome["outcome"] =
                    json!({ "status": "started", "sessionId": session_id });
                serde_json::to_string(&open_with_outcome).unwrap()
            }),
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

    #[test]
    fn resolve_updates_only_conflict_kind_inbox_items_and_malformed_skip_emits_no_event() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let (project_id, session_id) = seed_project_and_active_session(&db, "issue:2222");
        let shared_id = "shared-non-conflict-id";
        let raw_legacy = legacy_record_json(shared_id, &project_id, &session_id, "issue:2222");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    shared_id,
                    project_id,
                    serde_json::to_string(&raw_legacy)?,
                    "2026-11-07T10:25:00.000Z",
                ],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, attempts, created_at, updated_at)
                 VALUES (?1, 'approval', 'open', 'normal', 'needs_you', 'Unrelated approval', ?2, 1, ?3, ?3)",
                params![shared_id, project_id, "2026-11-07T10:25:00.000Z"],
            )?;
            conn.execute(
                "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![
                    "bad-wrapper-no-event",
                    project_id,
                    json!({ "actor": DESKTOP_LOCAL_OWNER_ACTOR, "conflict": { "status": "open" } })
                        .to_string(),
                    "2026-11-07T10:25:00.000Z",
                ],
            )?;
            Ok(())
        })
        .expect("seed shared id inbox and malformed wrapper");

        assert!(matches!(
            db.skip_session_conflict("bad-wrapper-no-event", DESKTOP_LOCAL_OWNER_ACTOR),
            Err(DbError::NotFound {
                code: "conflict_not_found",
                ..
            })
        ));
        let events_before = db.list_events_after(0, 100).expect("events before");
        assert!(
            !events_before
                .iter()
                .any(|e| e.event_type == "conflict.resolved"
                    && e.payload["conflictId"] == "bad-wrapper-no-event")
        );

        let resolved = db
            .skip_session_conflict(shared_id, DESKTOP_LOCAL_OWNER_ACTOR)
            .expect("skip conflict");
        assert_eq!(resolved["status"], "resolved");
        let approval_status: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM inbox_items WHERE id = ?1 AND kind = 'approval'",
                    [shared_id],
                    |r| r.get(0),
                )?)
            })
            .expect("read approval status");
        assert_eq!(approval_status, "open");
    }

    #[test]
    fn freeform_work_key_conflicts_roundtrip_and_invalid_wrappers_stay_unmutated() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let long_key = format!("TASK-{}", "A".repeat(220));
        for key in ["TASK-1", long_key.as_str()] {
            let (project_id, _) = seed_project_and_active_session(&db, key);
            let start = json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "claude",
                "cwd": "/tmp/conflict-proj",
                "workKey": key
            });
            let CheckedStart::Conflict(first) = db
                .create_checked_session(
                    &start,
                    UsageInitiatorKind::Unknown,
                    &start,
                    Some(DESKTOP_LOCAL_OWNER_ACTOR),
                    None,
                    false,
                )
                .expect("first conflict")
            else {
                panic!("expected conflict for {key}");
            };
            let cid = first["conflictId"].as_str().expect("cid").to_owned();
            let CheckedStart::Conflict(second) = db
                .create_checked_session(
                    &start,
                    UsageInitiatorKind::Unknown,
                    &start,
                    Some(DESKTOP_LOCAL_OWNER_ACTOR),
                    None,
                    false,
                )
                .expect("dedup conflict")
            else {
                panic!("expected dedup conflict for {key}");
            };
            assert_eq!(second["conflictId"], cid);
            let listed = db
                .list_session_conflicts(Some(&project_id), DESKTOP_LOCAL_OWNER_ACTOR, "open")
                .expect("list freeform");
            assert_eq!(listed.len(), 1);
            assert_eq!(listed[0]["id"], cid);
            assert_eq!(listed[0]["request"]["workKey"], key);
            let fetched = db
                .session_conflict(&cid, DESKTOP_LOCAL_OWNER_ACTOR)
                .expect("read freeform");
            assert_eq!(fetched["request"]["workKey"], key);
            let skipped = db
                .skip_session_conflict(&cid, DESKTOP_LOCAL_OWNER_ACTOR)
                .expect("skip freeform");
            assert_eq!(skipped["status"], "resolved");
            assert_eq!(skipped["outcome"], json!({ "status": "skipped" }));
        }

        let (project_id, session_id) = seed_project_and_active_session(&db, "TASK-2");
        let existing =
            legacy_record_json("x", &project_id, &session_id, "TASK-2")["existing"].clone();
        let bad_start_empty = json!({
            "actor": DESKTOP_LOCAL_OWNER_ACTOR,
            "conflict": {
                "id": "bad-start-empty",
                "projectId": project_id,
                "status": "open",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": null,
                "request": {
                    "purpose": "Empty start",
                    "workKey": "TASK-2",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": existing,
                "start": {},
                "resolution": null,
                "outcome": null
            }
        });
        let bad_start_mismatch = json!({
            "actor": DESKTOP_LOCAL_OWNER_ACTOR,
            "conflict": {
                "id": "bad-start-mismatch",
                "projectId": project_id,
                "status": "open",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": null,
                "request": {
                    "purpose": "Mismatched start",
                    "workKey": "TASK-2",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": existing,
                "start": { "projectId": project_id, "workKey": "OTHER-KEY" },
                "resolution": null,
                "outcome": null
            }
        });
        let bad_wrapped_outcome = json!({
            "actor": DESKTOP_LOCAL_OWNER_ACTOR,
            "conflict": {
                "id": "bad-wrapped-outcome",
                "projectId": project_id,
                "status": "resolved",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": "2026-11-07T10:26:00.000Z",
                "request": {
                    "purpose": "Bad outcome",
                    "workKey": "TASK-2",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": existing,
                "start": { "projectId": project_id, "workKey": "TASK-2" },
                "resolution": { "resolution": "force", "reason": "go" },
                "outcome": { "status": "bogus" }
            }
        });
        let mut bad_legacy_outcome =
            legacy_record_json("bad-legacy-outcome", &project_id, &session_id, "issue:2222");
        bad_legacy_outcome["status"] = json!("resolved");
        bad_legacy_outcome["resolvedAt"] = json!("2026-11-07T10:26:00.000Z");
        bad_legacy_outcome["resolution"] = json!({ "resolution": "force", "reason": "go" });
        bad_legacy_outcome["outcome"] = json!({ "status": "bogus" });
        let minimal_raw =
            json!({ "actor": DESKTOP_LOCAL_OWNER_ACTOR, "conflict": { "status": "open" } })
                .to_string();

        db.with_conn(|conn| {
            for (id, raw) in [
                ("bad-start-empty", serde_json::to_string(&bad_start_empty)?),
                (
                    "bad-start-mismatch",
                    serde_json::to_string(&bad_start_mismatch)?,
                ),
                (
                    "bad-wrapped-outcome",
                    serde_json::to_string(&bad_wrapped_outcome)?,
                ),
                (
                    "bad-legacy-outcome",
                    serde_json::to_string(&bad_legacy_outcome)?,
                ),
                ("bad-dismiss-target", minimal_raw.clone()),
            ] {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, "2026-11-07T10:25:00.000Z"],
                )?;
            }
            Ok(())
        })
        .expect("seed invalid wrapped and legacy records");

        for id in [
            "bad-start-empty",
            "bad-start-mismatch",
            "bad-wrapped-outcome",
            "bad-legacy-outcome",
            "bad-dismiss-target",
        ] {
            assert!(
                matches!(
                    db.session_conflict(id, DESKTOP_LOCAL_OWNER_ACTOR),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "expected not_found for {id}"
            );
        }

        let replacement_start = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/conflict-proj",
            "workKey": "TASK-3",
            "replacesConflict": "bad-dismiss-target"
        });
        let CheckedStart::Created(_, _) = db
            .create_checked_session(
                &replacement_start,
                UsageInitiatorKind::Unknown,
                &replacement_start,
                Some(DESKTOP_LOCAL_OWNER_ACTOR),
                None,
                false,
            )
            .expect("create unrelated session")
        else {
            panic!("expected session creation");
        };
        let raw_after: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT record FROM conflicts WHERE id = 'bad-dismiss-target'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("read bad-dismiss-target");
        assert_eq!(raw_after, minimal_raw);
    }

    #[test]
    fn delayed_idle_first_turn_oversized_id_and_mismatched_outcomes_are_rejected() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let (project, _) = db
            .create_project(&json!({
                "name": "Delayed Project",
                "path": "/tmp/delayed-project"
            }))
            .expect("create project");
        let project_id = project.id;

        for oversized_id in ["s".repeat(201), "😀".repeat(101)] {
            let oversized_input = json!({
                "id": oversized_id,
                "projectId": project_id,
                "role": "agent",
                "provider": "claude",
                "cwd": "/tmp/delayed-project",
                "workKey": "TASK-9"
            });
            assert!(matches!(
                db.create_session(&oversized_input, UsageInitiatorKind::Unknown),
                Err(DbError::InvalidInput {
                    code: "invalid_session_id",
                    ..
                })
            ));
        }

        let base = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "cwd": "/tmp/delayed-project",
            "workKey": "TASK-DELAY"
        });
        let (idle_a, _) = db
            .create_session(&base, UsageInitiatorKind::Unknown)
            .expect("create idle A");
        let (prior_c, _) = db
            .create_session(&base, UsageInitiatorKind::Unknown)
            .expect("create prior C");
        let c_turn = db
            .append_session_turn_message(
                &prior_c.id,
                "messages",
                &json!({ "text": "first turn C" }),
                crate::write_sessions::TurnOrigin::Owner,
            )
            .expect("start C");
        db.complete_session_turn(
            &prior_c.id,
            c_turn["threadId"].as_str().expect("thread"),
            c_turn["turnId"].as_str().expect("turn"),
            "done",
            None,
            None,
        )
        .expect("complete C");
        let (active_b, _) = db
            .create_session(&base, UsageInitiatorKind::Unknown)
            .expect("create idle B");
        db.append_session_turn_message(
            &active_b.id,
            "messages",
            &json!({ "text": "start B" }),
            crate::write_sessions::TurnOrigin::Owner,
        )
        .expect("start B");
        assert!(matches!(
            db.append_session_turn_message(
                &idle_a.id,
                "messages",
                &json!({ "text": "delayed start A" }),
                crate::write_sessions::TurnOrigin::Owner,
            ),
            Err(DbError::Conflict {
                code: "work_in_progress",
                ..
            })
        ));
        db.append_session_turn_message(
            &prior_c.id,
            "messages",
            &json!({ "text": "follow-up turn C" }),
            crate::write_sessions::TurnOrigin::Owner,
        )
        .expect("completed idle session C allows follow-up turn");

        let existing =
            legacy_record_json("x", &project_id, &active_b.id, "TASK-DELAY")["existing"].clone();
        let bad_skip_extra = json!({
            "actor": DESKTOP_LOCAL_OWNER_ACTOR,
            "conflict": {
                "id": "bad-skip-extra",
                "projectId": project_id,
                "status": "resolved",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": "2026-11-07T10:26:00.000Z",
                "request": {
                    "purpose": "Skip extra",
                    "workKey": "TASK-DELAY",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": existing,
                "start": { "projectId": project_id, "workKey": "TASK-DELAY" },
                "resolution": { "resolution": "skip", "extra": 1 },
                "outcome": { "status": "skipped" }
            }
        });
        let bad_skipped_extra = json!({
            "actor": DESKTOP_LOCAL_OWNER_ACTOR,
            "conflict": {
                "id": "bad-skipped-extra",
                "projectId": project_id,
                "status": "resolved",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": "2026-11-07T10:26:00.000Z",
                "request": {
                    "purpose": "Skipped extra",
                    "workKey": "TASK-DELAY",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": existing,
                "start": { "projectId": project_id, "workKey": "TASK-DELAY" },
                "resolution": { "resolution": "skip" },
                "outcome": { "status": "skipped", "extra": 1 }
            }
        });
        let bad_join_mismatch = json!({
            "actor": DESKTOP_LOCAL_OWNER_ACTOR,
            "conflict": {
                "id": "bad-join-mismatch",
                "projectId": project_id,
                "status": "resolved",
                "createdAt": "2026-11-07T10:25:00.000Z",
                "resolvedAt": "2026-11-07T10:26:00.000Z",
                "request": {
                    "purpose": "Join mismatch",
                    "workKey": "TASK-DELAY",
                    "startedBy": { "kind": "user" }
                },
                "supportedResolutions": ["skip", "force"],
                "existing": existing,
                "start": { "projectId": project_id, "workKey": "TASK-DELAY" },
                "resolution": { "resolution": "join", "sessionId": "s-1" },
                "outcome": { "status": "joined", "sessionId": "s-2" }
            }
        });
        let mut bad_legacy_force_skipped = legacy_record_json(
            "bad-legacy-force-skipped",
            &project_id,
            &active_b.id,
            "issue:2222",
        );
        bad_legacy_force_skipped["status"] = json!("resolved");
        bad_legacy_force_skipped["resolvedAt"] = json!("2026-11-07T10:26:00.000Z");
        bad_legacy_force_skipped["resolution"] = json!({ "resolution": "force", "reason": "go" });
        bad_legacy_force_skipped["outcome"] = json!({ "status": "skipped" });

        let mut bad_legacy_dismissed_res = legacy_record_json(
            "bad-legacy-dismissed-res",
            &project_id,
            &active_b.id,
            "issue:2222",
        );
        bad_legacy_dismissed_res["status"] = json!("dismissed");
        bad_legacy_dismissed_res["resolvedAt"] = json!("2026-11-07T10:26:00.000Z");
        bad_legacy_dismissed_res["resolution"] = json!({ "resolution": "skip" });

        db.with_conn(|conn| {
            for (id, raw) in [
                ("bad-skip-extra", serde_json::to_string(&bad_skip_extra)?),
                (
                    "bad-skipped-extra",
                    serde_json::to_string(&bad_skipped_extra)?,
                ),
                (
                    "bad-join-mismatch",
                    serde_json::to_string(&bad_join_mismatch)?,
                ),
                (
                    "bad-legacy-force-skipped",
                    serde_json::to_string(&bad_legacy_force_skipped)?,
                ),
                (
                    "bad-legacy-dismissed-res",
                    serde_json::to_string(&bad_legacy_dismissed_res)?,
                ),
            ] {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![id, project_id, raw, "2026-11-07T10:25:00.000Z"],
                )?;
            }
            Ok(())
        })
        .expect("seed malformed resolved rows");

        for id in [
            "bad-skip-extra",
            "bad-skipped-extra",
            "bad-join-mismatch",
            "bad-legacy-force-skipped",
            "bad-legacy-dismissed-res",
        ] {
            assert!(
                matches!(
                    db.session_conflict(id, DESKTOP_LOCAL_OWNER_ACTOR),
                    Err(DbError::NotFound {
                        code: "conflict_not_found",
                        ..
                    })
                ),
                "expected not_found for {id}"
            );
        }
    }
}
