use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{
    InboxItemRecord, SessionRecord, serialize_session_record_value, validate_session_role,
};
use crate::read::{SESSION_SELECT, get_inbox_item_on_conn, get_session_on_conn, row_to_session};
use crate::tool_call_items::cancel_open_tool_calls_on_conn;
use crate::write::{append_event_on_conn, now_iso, with_write_tx};
use crate::write_sessions::{create_session_on_conn, finalize_aborted_subagents_on_conn};
use crate::write_usage::UsageInitiatorKind;

const ACTIVE_SESSION_STATUS_PREDICATE: &str =
    "status IN ('created', 'queued', 'starting', 'running', 'waiting', 'idle')";

fn already_running_summary(existing: &SessionRecord) -> String {
    let label = existing
        .title
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(existing.purpose.as_str());
    format!("Already being worked on: {label} ({})", existing.id)
}

fn triage_item_id(project_id: &str, issue_number: i64) -> String {
    format!("triage:{project_id}:{issue_number}")
}

fn format_triage_title(issue_number: i64, title: &str) -> String {
    let trimmed = title.trim();
    if trimmed.is_empty() {
        format!("Should I take this on? #{issue_number}")
    } else if trimmed.starts_with("Should I take this on?") {
        trimmed.to_string()
    } else {
        format!("Should I take this on? #{issue_number} {trimmed}")
    }
}

fn is_valid_github_segment(s: &str) -> bool {
    !s.is_empty()
        && !matches!(s, "." | "..")
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

fn fallback_issue_url(project_id: Option<&str>, issue_number: i64) -> String {
    let seg = project_id
        .map(str::trim)
        .filter(|s| is_valid_github_segment(s))
        .unwrap_or("project");
    format!("https://issue.invalid/{seg}/issues/{issue_number}")
}

fn resolve_project_issue_url(
    conn: &Connection,
    project_id: Option<&str>,
    issue_number: i64,
) -> Option<String> {
    let pid = project_id.map(str::trim).filter(|s| !s.is_empty())?;
    let from_issue: Option<String> = conn
        .query_row(
            "SELECT url FROM github_issues WHERE project_id = ?1 AND number = ?2 LIMIT 1",
            params![pid, issue_number],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten()
        .map(|s: String| s.trim().to_string())
        .filter(|s| !s.is_empty());
    if from_issue.is_some() {
        return from_issue;
    }
    let github_json: Option<String> = conn
        .query_row(
            "SELECT github FROM projects WHERE id = ?1 LIMIT 1",
            [pid],
            |r| r.get(0),
        )
        .optional()
        .ok()
        .flatten();
    let github_val = github_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())?;
    let owner = github_val
        .get("owner")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| is_valid_github_segment(s))?;
    let repo = github_val
        .get("repo")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| is_valid_github_segment(s))?;
    Some(format!(
        "https://github.com/{owner}/{repo}/issues/{issue_number}"
    ))
}

fn build_issue_payload(
    project_id: Option<&str>,
    issue_number: i64,
    title: &str,
    body: &Value,
    resolved_url: Option<&str>,
) -> Value {
    let mut map = match body.get("issue").and_then(Value::as_object) {
        Some(obj) => obj.clone(),
        None => Map::new(),
    };
    map.insert("number".to_string(), json!(issue_number));
    let clean_title = title.trim();
    if !clean_title.is_empty() && !map.contains_key("title") {
        map.insert("title".to_string(), Value::String(clean_title.to_string()));
    }
    let has_valid_url = map
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !has_valid_url {
        let url = body
            .get("issueUrl")
            .or_else(|| body.get("url"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| resolved_url.map(str::trim).filter(|s| !s.is_empty()))
            .map(ToString::to_string)
            .unwrap_or_else(|| fallback_issue_url(project_id, issue_number));
        map.insert("url".to_string(), Value::String(url));
    }
    Value::Object(map)
}

fn extract_issue_number(item: &InboxItemRecord) -> Option<i64> {
    if let Some(n) = item
        .issue
        .as_ref()
        .and_then(|v| v.get("number"))
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)
    {
        return Some(n);
    }
    item.id
        .strip_prefix("triage:")
        .and_then(|rest| rest.rsplit_once(':'))
        .and_then(|(_, n)| n.parse::<i64>().ok())
        .filter(|&n| n > 0)
}

fn find_open_triage_item_ids(
    conn: &Connection,
    project_id: &str,
    issue_number: i64,
) -> Result<Vec<String>, DbError> {
    let canonical_id = triage_item_id(project_id, issue_number);
    let mut stmt = conn.prepare(
        "SELECT id FROM inbox_items
         WHERE kind = 'triage' AND status = 'open' AND project_id = ?1
           AND (id = ?2 OR CAST(json_extract(issue, '$.number') AS INTEGER) = ?3)
         ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map(params![project_id, canonical_id, issue_number], |r| {
        r.get(0)
    })?;
    let mut ids = Vec::new();
    for row in rows {
        ids.push(row?);
    }
    Ok(ids)
}

fn settle_triage_item_on_conn(
    tx: &Connection,
    item_id: &str,
    resolution: &Value,
    now: &str,
) -> Result<i64, DbError> {
    let res_json = serde_json::to_string(resolution)?;
    tx.execute(
        "UPDATE inbox_items
         SET status = 'resolved', resolution = ?2, resolved_at = ?3, updated_at = ?3
         WHERE id = ?1",
        params![item_id, res_json, now],
    )?;
    append_event_on_conn(
        tx,
        None,
        "inbox.updated",
        &json!({ "id": item_id, "status": "resolved", "resolution": resolution }),
    )
}

fn build_issue_session_input(
    project_id: Option<&str>,
    issue_number: i64,
    issue_title: &str,
    issue_val: &Value,
    body: &Value,
    started_by: Value,
    status: &str,
) -> Value {
    let clean_title = issue_title.trim();
    let purpose_label = if clean_title.is_empty() {
        format!("Issue #{issue_number}")
    } else {
        clean_title.to_string()
    };
    let mut map = Map::new();
    if let Some(pid) = project_id {
        map.insert("projectId".to_string(), Value::String(pid.to_string()));
    }
    map.insert("role".to_string(), Value::String("agent".to_string()));
    map.insert("startedBy".to_string(), started_by);
    map.insert(
        "purpose".to_string(),
        Value::String(format!("Resolve #{issue_number}: {purpose_label}")),
    );
    map.insert(
        "workKey".to_string(),
        Value::String(format!("issue:{issue_number}")),
    );
    map.insert(
        "scope".to_string(),
        body.get("scope")
            .cloned()
            .filter(|v| !v.is_null())
            .unwrap_or_else(|| json!({ "kind": "repo" })),
    );
    map.insert(
        "title".to_string(),
        Value::String(format!("#{issue_number} {purpose_label}")),
    );
    map.insert(
        "provider".to_string(),
        Value::String(
            body.get("provider")
                .and_then(Value::as_str)
                .unwrap_or("codex")
                .to_string(),
        ),
    );
    if let Some(model) = body.get("model").and_then(Value::as_str) {
        map.insert("model".to_string(), Value::String(model.to_string()));
    }
    let unattended = map
        .get("startedBy")
        .is_some_and(crate::settings::is_unattended_started_by)
        || body
            .get("automationRunId")
            .or_else(|| body.get("automation_run_id"))
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
    let explicit_flag = body
        .get("startMeta")
        .and_then(|m| m.get("autonomyExplicit"))
        .and_then(Value::as_bool);
    let autonomy = if unattended && explicit_flag != Some(true) {
        "supervised".to_string()
    } else {
        crate::settings::normalize_autonomy_level(body.get("autonomy").and_then(Value::as_str))
            .unwrap_or(if unattended { "supervised" } else { "auto" })
            .to_string()
    };
    map.insert("autonomy".to_string(), Value::String(autonomy));
    if let Some(meta) = body.get("startMeta").filter(|v| !v.is_null()) {
        map.insert("startMeta".to_string(), meta.clone());
    }
    map.insert("status".to_string(), Value::String(status.to_string()));
    if let Some(cwd) = body.get("cwd").and_then(Value::as_str) {
        map.insert("cwd".to_string(), Value::String(cwd.to_string()));
    }
    map.insert("issue".to_string(), issue_val.clone());
    Value::Object(map)
}

fn extract_msg_str<'a>(msg: &'a Value, keys: &[&str]) -> Option<&'a str> {
    for key in keys {
        if let Some(s) = msg
            .get(*key)
            .or_else(|| msg.get("payload").and_then(|p| p.get(*key)))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Some(s);
        }
    }
    None
}

fn extract_error_json(msg: &Value) -> Result<Option<String>, DbError> {
    let raw = msg
        .get("error")
        .or_else(|| msg.get("payload").and_then(|p| p.get("error")));
    match raw {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(Some(serde_json::to_string(
            &json!({ "message": s.trim() }),
        )?)),
        Some(v) if !v.is_null() => Ok(Some(serde_json::to_string(v)?)),
        _ => Ok(None),
    }
}

/// Finds the newest non-archived active session matching `work_key` and optional `project_id`.
pub fn find_active_session_by_work_key(
    conn: &Connection,
    project_id: Option<&str>,
    work_key: &str,
) -> Result<Option<SessionRecord>, DbError> {
    let clean_key = work_key.trim();
    if clean_key.is_empty() {
        return Ok(None);
    }
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let sql = format!(
        "{SESSION_SELECT}
         WHERE archived_at IS NULL
           AND {ACTIVE_SESSION_STATUS_PREDICATE}
           AND work_key = ?1
           AND (?2 IS NULL OR project_id = ?2)
         ORDER BY updated_at DESC, created_at DESC, rowid DESC
         LIMIT 1"
    );
    let hit = conn
        .query_row(&sql, params![clean_key, clean_pid], row_to_session)
        .optional()?;
    Ok(hit)
}

fn find_active_session_by_id_and_work_key(
    conn: &Connection,
    session_id: &str,
    project_id: Option<&str>,
    work_key: &str,
) -> Result<Option<SessionRecord>, DbError> {
    let clean_sid = session_id.trim();
    let clean_key = work_key.trim();
    if clean_sid.is_empty() || clean_key.is_empty() {
        return Ok(None);
    }
    let clean_pid = project_id.map(str::trim).filter(|s| !s.is_empty());
    let sql = format!(
        "{SESSION_SELECT}
         WHERE id = ?1
           AND archived_at IS NULL
           AND {ACTIVE_SESSION_STATUS_PREDICATE}
           AND work_key = ?2
           AND ((?3 IS NULL AND project_id IS NULL) OR project_id = ?3)
         LIMIT 1"
    );
    let hit = conn
        .query_row(
            &sql,
            params![clean_sid, clean_key, clean_pid],
            row_to_session,
        )
        .optional()?;
    Ok(hit)
}

impl DeskDb {
    /// Reports a `ready` triage decision with active-work deduplication for `issue:<n>`.
    pub fn report_triage_ready(
        &self,
        project_id: &str,
        issue_number: i64,
        title: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(Value, i64), DbError> {
        let pid = project_id.trim();
        if pid.is_empty() || issue_number <= 0 {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "projectId and positive issueNumber are required".to_string(),
            });
        }
        let work_key = format!("issue:{issue_number}");
        let now = now_iso();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(existing) =
                    find_active_session_by_work_key(tx, Some(pid), &work_key)?
                {
                    let existing_val = serialize_session_record_value(&existing)?;
                    let open_ids = find_open_triage_item_ids(tx, pid, issue_number)?;
                    let summary = already_running_summary(&existing);
                    let resolution = json!({
                        "by": "codeden",
                        "decision": "already_running",
                        "summary": summary,
                        "existingSessionId": existing.id,
                        "workKey": work_key,
                    });
                    for item_id in &open_ids {
                        let _ = settle_triage_item_on_conn(tx, item_id, &resolution, &now)?;
                    }
                    let settled_count = open_ids.len();
                    let seq = append_event_on_conn(
                        tx,
                        Some(&existing.id),
                        "triage.already_running",
                        &json!({
                            "projectId": pid,
                            "issueNumber": issue_number,
                            "workKey": work_key,
                            "existingSessionId": existing.id,
                            "settledCount": settled_count,
                        }),
                    )?;
                    return Ok((
                        json!({
                            "status": "already_running",
                            "workKey": work_key,
                            "existing": existing_val,
                            "settledCount": settled_count,
                        }),
                        seq,
                    ));
                }

                let resolved_url = resolve_project_issue_url(tx, Some(pid), issue_number);
                let issue_val =
                    build_issue_payload(Some(pid), issue_number, title, body, resolved_url.as_deref());
                let policy_allow_start = body
                    .get("policyAllowStart")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if policy_allow_start {
                    let started_by = body
                        .get("startedBy")
                        .cloned()
                        .filter(|v| !v.is_null())
                        .unwrap_or_else(|| json!({ "kind": "automation" }));
                    let status = body
                        .get("status")
                        .and_then(Value::as_str)
                        .unwrap_or("running");
                    let session_input = build_issue_session_input(
                        Some(pid),
                        issue_number,
                        title,
                        &issue_val,
                        body,
                        started_by,
                        status,
                    );
                    let (session, seq) = create_session_on_conn(tx, &session_input, initiator)?;
                    let session_val = serialize_session_record_value(&session)?;
                    let open_ids = find_open_triage_item_ids(tx, pid, issue_number)?;
                    for item_id in &open_ids {
                        let res = json!({
                            "by": "codeden",
                            "decision": "started",
                            "sessionId": session.id,
                            "workKey": work_key,
                        });
                        let _ = settle_triage_item_on_conn(tx, item_id, &res, &now)?;
                    }
                    return Ok((
                        json!({
                            "status": "started",
                            "workKey": work_key,
                            "session": session_val.clone(),
                            "start": {
                                "status": "started",
                                "sessionId": session.id,
                                "session": session_val,
                            },
                        }),
                        seq,
                    ));
                }

                let existing_open_ids = find_open_triage_item_ids(tx, pid, issue_number)?;
                if let Some(open_id) = existing_open_ids.first() {
                    tx.execute(
                        "UPDATE inbox_items SET updated_at = ?2 WHERE id = ?1",
                        params![open_id, now],
                    )?;
                    let seq = append_event_on_conn(
                        tx,
                        None,
                        "inbox.updated",
                        &json!({ "id": open_id, "status": "open", "workKey": work_key }),
                    )?;
                    let item = get_inbox_item_on_conn(tx, open_id)?;
                    return Ok((
                        json!({
                            "status": "inbox",
                            "workKey": work_key,
                            "item": item,
                        }),
                        seq,
                    ));
                }

                let item_id = triage_item_id(pid, issue_number);
                let inbox_title = format_triage_title(issue_number, title);
                let inbox_body = body
                    .get("summary")
                    .or_else(|| body.get("body"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let notify = body
                    .get("notify")
                    .and_then(Value::as_str)
                    .unwrap_or("automation");
                let issue_json = serde_json::to_string(&issue_val)?;
                tx.execute(
                    "INSERT INTO inbox_items (
                        id, kind, status, priority, notify, title, body, project_id, issue,
                        attempts, created_at, updated_at, resolved_at, resolution
                     ) VALUES (?1, 'triage', 'open', 'normal', ?2, ?3, ?4, ?5, ?6, 1, ?7, ?7, NULL, NULL)
                     ON CONFLICT(id) DO UPDATE SET
                        status = 'open',
                        notify = excluded.notify,
                        title = excluded.title,
                        body = excluded.body,
                        project_id = excluded.project_id,
                        issue = excluded.issue,
                        attempts = inbox_items.attempts + 1,
                        resolved_at = NULL,
                        resolution = NULL,
                        updated_at = excluded.updated_at",
                    params![item_id, notify, inbox_title, inbox_body, pid, issue_json, now],
                )?;
                let item = get_inbox_item_on_conn(tx, &item_id)?;
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "inbox.created",
                    &json!({ "item": item, "workKey": work_key }),
                )?;
                Ok((
                    json!({
                        "status": "inbox",
                        "workKey": work_key,
                        "item": item,
                    }),
                    seq,
                ))
            })
        })
    }

    /// Accepts an open triage inbox item, settling it without creating a conflict card if active work exists.
    pub fn accept_triage_inbox_item(
        &self,
        item_id: &str,
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(Value, i64), DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let item = get_inbox_item_on_conn(tx, item_id)?;
                if item.kind != "triage" {
                    return Err(DbError::InvalidInput {
                        code: "not_triage",
                        message: "Not a triage decision".to_string(),
                    });
                }
                let conflict_obj = body.get("conflict").filter(|v| !v.is_null());
                let has_conflict_override = conflict_obj.is_some();
                let resolved_already_running = item.status == "resolved"
                    && item
                        .resolution
                        .as_ref()
                        .and_then(|r| r.get("decision"))
                        .and_then(Value::as_str)
                        == Some("already_running");
                if item.status != "open" && !(has_conflict_override && resolved_already_running) {
                    return Err(DbError::Conflict {
                        code: "resolved",
                        message: "The decision was already made".to_string(),
                    });
                }
                let Some(issue_number) = extract_issue_number(&item) else {
                    return Err(DbError::InvalidInput {
                        code: "no_issue",
                        message: "The decision has no issue".to_string(),
                    });
                };
                let work_key = format!("issue:{issue_number}");

                let conflict_action = if let Some(conflict_val) = conflict_obj {
                    let Some(action) = conflict_val
                        .as_object()
                        .and_then(|c| c.get("action").or_else(|| c.get("resolution")))
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    else {
                        return Err(DbError::InvalidInput {
                            code: "invalid_conflict_action",
                            message: "Conflict override requires an explicit action or resolution"
                                .to_string(),
                        });
                    };
                    Some(action)
                } else {
                    None
                };

                if !has_conflict_override
                    && let Some(existing) =
                        find_active_session_by_work_key(tx, item.project_id.as_deref(), &work_key)?
                {
                    let existing_val = serialize_session_record_value(&existing)?;
                    let summary = already_running_summary(&existing);
                    let resolution = json!({
                        "by": "codeden",
                        "decision": "already_running",
                        "summary": summary,
                        "existingSessionId": existing.id,
                        "workKey": work_key,
                    });
                    let seq = settle_triage_item_on_conn(tx, &item.id, &resolution, &now)?;
                    let settled_item = get_inbox_item_on_conn(tx, &item.id)?;
                    return Ok((
                        json!({
                            "item": settled_item,
                            "start": {
                                "status": "conflict",
                                "existing": existing_val,
                            },
                        }),
                        seq,
                    ));
                }

                let mut force_reason: Option<String> = None;
                match conflict_action {
                    Some("skip") => {
                        let resolution = json!({
                            "decision": "skip",
                            "workKey": work_key,
                        });
                        let seq = settle_triage_item_on_conn(tx, &item.id, &resolution, &now)?;
                        let settled_item = get_inbox_item_on_conn(tx, &item.id)?;
                        return Ok((
                            json!({
                                "item": settled_item,
                                "start": {
                                    "status": "skipped",
                                },
                            }),
                            seq,
                        ));
                    }
                    Some("join") => {
                        let requested_sid = conflict_obj
                            .and_then(|c| c.get("sessionId"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        let existing_opt = if let Some(req_sid) = requested_sid {
                            find_active_session_by_id_and_work_key(
                                tx,
                                req_sid,
                                item.project_id.as_deref(),
                                &work_key,
                            )?
                        } else {
                            find_active_session_by_work_key(
                                tx,
                                item.project_id.as_deref(),
                                &work_key,
                            )?
                        };
                        let Some(existing) = existing_opt else {
                            return Err(DbError::Conflict {
                                code: "no_active_session",
                                message: "No active session found to join".to_string(),
                            });
                        };
                        let existing_val = serialize_session_record_value(&existing)?;
                        let resolution = json!({
                            "decision": "join",
                            "workKey": work_key,
                            "start": {
                                "status": "joined",
                                "sessionId": existing.id,
                            },
                        });
                        let seq = settle_triage_item_on_conn(tx, &item.id, &resolution, &now)?;
                        let settled_item = get_inbox_item_on_conn(tx, &item.id)?;
                        return Ok((
                            json!({
                                "item": settled_item,
                                "start": {
                                    "status": "joined",
                                    "sessionId": existing.id,
                                    "session": existing_val,
                                },
                            }),
                            seq,
                        ));
                    }
                    Some("force") => {
                        let Some(reason) = conflict_obj
                            .and_then(|c| c.get("reason"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        else {
                            return Err(DbError::InvalidInput {
                                code: "missing_force_reason",
                                message: "Force resolution requires a non-empty reason".to_string(),
                            });
                        };
                        force_reason = Some(reason.to_string());
                    }
                    None | Some("queue" | "wait") => {}
                    Some(other) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_conflict_action",
                            message: format!("Unsupported conflict action: {other}"),
                        });
                    }
                }

                let issue_title = item
                    .issue
                    .as_ref()
                    .and_then(|v| v.get("title"))
                    .and_then(Value::as_str)
                    .unwrap_or(&item.title);
                let resolved_url =
                    resolve_project_issue_url(tx, item.project_id.as_deref(), issue_number);
                let issue_val = match item.issue.clone() {
                    Some(existing_issue) => build_issue_payload(
                        item.project_id.as_deref(),
                        issue_number,
                        issue_title,
                        &json!({ "issue": existing_issue }),
                        resolved_url.as_deref(),
                    ),
                    None => build_issue_payload(
                        item.project_id.as_deref(),
                        issue_number,
                        issue_title,
                        body,
                        resolved_url.as_deref(),
                    ),
                };
                let is_queue = matches!(conflict_action, Some("queue" | "wait"));
                let session_status = if is_queue { "queued" } else { "running" };
                let start_status = if is_queue { "queued" } else { "started" };
                let session_input = build_issue_session_input(
                    item.project_id.as_deref(),
                    issue_number,
                    issue_title,
                    &issue_val,
                    body,
                    json!({ "kind": "user" }),
                    session_status,
                );
                let (session, _) = create_session_on_conn(tx, &session_input, initiator)?;
                let session_val = serialize_session_record_value(&session)?;
                let resolution = if let Some(reason) = force_reason {
                    json!({
                        "decision": "force",
                        "reason": reason,
                        "workKey": work_key,
                        "start": {
                            "status": start_status,
                            "sessionId": session.id,
                        },
                    })
                } else {
                    json!({
                        "decision": "accept",
                        "start": {
                            "status": start_status,
                            "sessionId": session.id,
                        },
                    })
                };
                let seq = settle_triage_item_on_conn(tx, &item.id, &resolution, &now)?;
                let settled_item = get_inbox_item_on_conn(tx, &item.id)?;
                Ok((
                    json!({
                        "item": settled_item,
                        "start": {
                            "status": start_status,
                            "sessionId": session.id,
                            "session": session_val,
                        },
                    }),
                    seq,
                ))
            })
        })
    }

    pub fn decline_triage_inbox_item(
        &self,
        item_id: &str,
        body: &Value,
    ) -> Result<(Value, i64), DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let item = get_inbox_item_on_conn(tx, item_id)?;
                if item.kind != "triage" {
                    return Err(DbError::InvalidInput {
                        code: "not_triage",
                        message: "Not a triage decision".to_string(),
                    });
                }
                if item.status != "open" {
                    return Err(DbError::Conflict {
                        code: "resolved",
                        message: "The decision was already made".to_string(),
                    });
                }
                let reason = body
                    .get("reason")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let resolution = match reason {
                    Some(text) => json!({ "decision": "decline", "reason": text }),
                    None => json!({ "decision": "decline" }),
                };
                let res_json = serde_json::to_string(&resolution)?;
                tx.execute(
                    "UPDATE inbox_items
                     SET status = 'dismissed', resolution = ?2, resolved_at = ?3, updated_at = ?3
                     WHERE id = ?1",
                    params![&item.id, res_json, now],
                )?;
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "inbox.updated",
                    &json!({ "id": &item.id, "status": "dismissed", "resolution": resolution }),
                )?;
                let settled_item = get_inbox_item_on_conn(tx, &item.id)?;
                Ok((
                    json!({
                        "item": settled_item,
                        "start": Value::Null,
                    }),
                    seq,
                ))
            })
        })
    }

    /// Applies runner session/turn lifecycle completion events to sessions and open running turns.
    pub fn apply_runner_session_lifecycle_event(
        &self,
        event_kind: &str,
        msg: &Value,
    ) -> Result<Option<(SessionRecord, i64)>, DbError> {
        let (next_session_status, next_turn_status, set_ended_at) = match event_kind {
            "turn.completed" | "session.idle" | "session.end" | "SessionEnd" => {
                ("idle", "completed", false)
            }
            "turn.failed" => ("failed", "failed", true),
            "turn.cancelled" => ("interrupted", "interrupted", true),
            _ => return Ok(None),
        };
        let Some(session_id) = extract_msg_str(msg, &["sessionId", "session_id"]) else {
            return Ok(None);
        };
        let turn_id = extract_msg_str(msg, &["turnId", "turn_id"]).map(ToString::to_string);
        let turn_error_json = if event_kind == "turn.failed" {
            extract_error_json(msg)?
        } else {
            None
        };
        let stop_reason = (next_turn_status == "interrupted").then(|| {
            match extract_msg_str(msg, &["stopReason", "stop_reason", "reason"]) {
                Some("user" | "user_stop") => crate::models::TURN_STOP_REASON_USER_STOP,
                Some("runner_restart" | "server_restart") => {
                    crate::models::TURN_STOP_REASON_SERVER_RESTART
                }
                Some("policy_stop") => crate::models::TURN_STOP_REASON_POLICY_STOP,
                _ => crate::models::TURN_STOP_REASON_SYSTEM_INTERRUPTED,
            }
        });
        let now = now_iso();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current: Option<(String, Option<String>, String)> = tx
                    .query_row(
                        "SELECT status, archived_at, role FROM sessions WHERE id = ?1 LIMIT 1",
                        [session_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((current_status, archived_at, current_role)) = current else {
                    return Ok(None);
                };
                if archived_at.is_some()
                    || matches!(
                        current_status.as_str(),
                        "completed" | "failed" | "stopped" | "archived"
                    )
                {
                    return Ok(None);
                }
                validate_session_role(&current_role)?;

                if set_ended_at {
                    tx.execute(
                        "UPDATE sessions
                         SET status = ?2, ended_at = COALESCE(ended_at, ?3), updated_at = ?3
                         WHERE id = ?1",
                        params![session_id, next_session_status, now],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE sessions
                         SET status = ?2, ended_at = NULL, updated_at = ?3
                         WHERE id = ?1",
                        params![session_id, next_session_status, now],
                    )?;
                }

                if let Some(ref tid) = turn_id {
                    tx.execute(
                        "UPDATE turns
                         SET status = ?1, completed_at = COALESCE(completed_at, ?2), error = COALESCE(?3, error), stop_reason = COALESCE(?4, stop_reason)
                         WHERE session_id = ?5 AND id = ?6 AND status = 'running'",
                        params![
                            next_turn_status,
                            now,
                            turn_error_json,
                            stop_reason,
                            session_id,
                            tid
                        ],
                    )?;
                } else {
                    tx.execute(
                        "UPDATE turns
                         SET status = ?1, completed_at = COALESCE(completed_at, ?2), error = COALESCE(?3, error), stop_reason = COALESCE(?4, stop_reason)
                         WHERE session_id = ?5 AND status = 'running'",
                        params![
                            next_turn_status,
                            now,
                            turn_error_json,
                            stop_reason,
                            session_id
                        ],
                    )?;
                }

                if next_turn_status != "completed" {
                    finalize_aborted_subagents_on_conn(tx, Some(session_id), &now)?;
                } else {
                    cancel_open_tool_calls_on_conn(tx, Some(session_id), &now)?;
                }

                let updated = get_session_on_conn(tx, session_id)?;
                let updated_value = serialize_session_record_value(&updated)?;
                let seq = append_event_on_conn(
                    tx,
                    Some(session_id),
                    "session.updated",
                    &json!({
                        "session": updated_value,
                        "lifecycleEvent": event_kind,
                    }),
                )?;
                Ok(Some((updated, seq)))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn fallback_and_project_issue_url_use_rfc2606_and_validate_owner_repo() {
        assert_eq!(
            fallback_issue_url(Some("proj-1"), 42),
            "https://issue.invalid/proj-1/issues/42"
        );
        assert_eq!(
            fallback_issue_url(Some(".."), 42),
            "https://issue.invalid/project/issues/42"
        );
        assert_eq!(
            fallback_issue_url(Some("a/b"), 42),
            "https://issue.invalid/project/issues/42"
        );

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, github, created_at, updated_at)
                 VALUES ('p-good', 'local', 'Good', 'good', '/tmp/good', '{\"owner\":\"acme-org\",\"repo\":\"desk.app\"}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, github, created_at, updated_at)
                 VALUES ('p-bad-slash', 'local', 'Bad1', 'bad1', '/tmp/bad1', '{\"owner\":\"evil/org\",\"repo\":\"repo\"}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, github, created_at, updated_at)
                 VALUES ('p-bad-dotdot', 'local', 'Bad2', 'bad2', '/tmp/bad2', '{\"owner\":\"..\",\"repo\":\"repo?x=1\"}', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;

            assert_eq!(
                resolve_project_issue_url(conn, Some("p-good"), 9).as_deref(),
                Some("https://github.com/acme-org/desk.app/issues/9")
            );
            assert_eq!(resolve_project_issue_url(conn, Some("p-bad-slash"), 9), None);
            assert_eq!(resolve_project_issue_url(conn, Some("p-bad-dotdot"), 9), None);
            Ok(())
        })
        .expect("url resolution check");
    }

    #[test]
    fn find_active_session_by_id_and_work_key_isolates_null_project_id() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-alpha', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-proj', 'p-alpha', 'agent', '{\"kind\":\"user\"}', 'Fix #7', 'Fix #7', 'issue:7', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/alpha', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-null', NULL, 'agent', '{\"kind\":\"user\"}', 'Fix #7', 'Fix #7', 'issue:7', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;

            assert!(
                find_active_session_by_id_and_work_key(conn, "s-proj", None, "issue:7")?
                    .is_none()
            );
            assert!(
                find_active_session_by_id_and_work_key(conn, "s-proj", Some("p-alpha"), "issue:7")?
                    .is_some()
            );
            assert!(
                find_active_session_by_id_and_work_key(conn, "s-null", None, "issue:7")?
                    .is_some()
            );
            assert!(
                find_active_session_by_id_and_work_key(conn, "s-null", Some("p-alpha"), "issue:7")?
                    .is_none()
            );
            Ok(())
        })
        .expect("project isolation check");
    }

    #[test]
    fn apply_runner_session_lifecycle_event_rejects_legacy_role_before_writes_without_poisoning_db()
    {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-lc', 'local', 'LC', 'lc', '/tmp/lc', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-legacy-run', 'p-lc', 'coder', '{\"kind\":\"user\"}', 'Legacy', 'Legacy', 'legacy:1', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/lc', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-legacy-run', 't-legacy-run', 'main', 'running', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-normal-run', 'p-lc', 'agent', '{\"kind\":\"user\"}', 'Normal', 'Normal', 'normal:1', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/lc', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-normal-run', 't-normal-run', 'main', 'running', '2026-12-01T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("seed lifecycle sessions");

        for event_kind in ["turn.completed", "session.idle"] {
            let err = db
                .apply_runner_session_lifecycle_event(
                    event_kind,
                    &json!({ "sessionId": "s-legacy-run", "turnId": "t-legacy-run" }),
                )
                .expect_err("legacy role must be rejected before writes");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "invalid_session_role",
                        ..
                    }
                ),
                "unexpected error for {event_kind}: {err:?}"
            );
        }

        db.with_conn(|conn| {
            let s_status: String = conn.query_row(
                "SELECT status FROM sessions WHERE id = 's-legacy-run'",
                [],
                |r| r.get(0),
            )?;
            let t_status: String = conn.query_row(
                "SELECT status FROM turns WHERE id = 't-legacy-run'",
                [],
                |r| r.get(0),
            )?;
            let ev_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE session_id = 's-legacy-run'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(s_status, "running");
            assert_eq!(t_status, "running");
            assert_eq!(ev_count, 0);
            Ok(())
        })
        .expect("verify zero mutation and healthy db mutex");

        let (normal, seq) = db
            .apply_runner_session_lifecycle_event(
                "turn.completed",
                &json!({ "sessionId": "s-normal-run", "turnId": "t-normal-run" }),
            )
            .expect("normal session lifecycle must succeed after legacy rejection")
            .expect("normal session lifecycle recorded");
        assert_eq!(normal.id, "s-normal-run");
        assert_eq!(normal.status, "idle");
        assert!(seq > 0);
    }

    #[test]
    fn triage_lifecycle_rejects_legacy_role_work_key_before_writes_without_poisoning_db() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p-triage', 'local', 'Triage', 'triage', '/tmp/triage', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-legacy-issue', 'p-triage', 'coder', '{\"kind\":\"user\"}', 'Fix #88', 'Fix #88', 'issue:88', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/triage', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, issue, attempts, created_at, updated_at, resolved_at, resolution)
                 VALUES ('triage:p-triage:88', 'triage', 'open', 'normal', 'automation', 'Should I take this on? #88', 'Check legacy', 'p-triage', '{\"number\":88,\"title\":\"Legacy issue\"}', 1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', NULL, NULL)",
                [],
            )?;
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                 VALUES ('s-normal-issue', 'p-triage', 'agent', '{\"kind\":\"user\"}', 'Fix #89', 'Fix #89', 'issue:89', '{\"kind\":\"repo\"}', 'claude', 'auto', 'running', '/tmp/triage', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, issue, attempts, created_at, updated_at, resolved_at, resolution)
                 VALUES ('triage:p-triage:89', 'triage', 'open', 'normal', 'automation', 'Should I take this on? #89', 'Check normal', 'p-triage', '{\"number\":89,\"title\":\"Normal issue\"}', 1, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z', NULL, NULL)",
                [],
            )?;
            Ok(())
        })
        .expect("seed triage lifecycle fixtures");

        let report_err = db
            .report_triage_ready(
                "p-triage",
                88,
                "Legacy issue",
                &json!({ "summary": "dup" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect_err("report_triage_ready must reject legacy-role active work_key");
        assert!(matches!(
            report_err,
            DbError::InvalidInput {
                code: "invalid_session_role",
                ..
            }
        ));

        let accept_conflict_err = db
            .accept_triage_inbox_item(
                "triage:p-triage:88",
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect_err(
                "accept_triage_inbox_item conflict branch must reject legacy-role work_key",
            );
        assert!(matches!(
            accept_conflict_err,
            DbError::InvalidInput {
                code: "invalid_session_role",
                ..
            }
        ));

        let accept_join_by_id_err = db
            .accept_triage_inbox_item(
                "triage:p-triage:88",
                &json!({ "conflict": { "action": "join", "sessionId": "s-legacy-issue" } }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect_err("accept_triage_inbox_item join by id must reject legacy-role work_key");
        assert!(matches!(
            accept_join_by_id_err,
            DbError::InvalidInput {
                code: "invalid_session_role",
                ..
            }
        ));

        let accept_join_by_key_err = db
            .accept_triage_inbox_item(
                "triage:p-triage:88",
                &json!({ "conflict": { "action": "join" } }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect_err(
                "accept_triage_inbox_item join by work_key must reject legacy-role work_key",
            );
        assert!(matches!(
            accept_join_by_key_err,
            DbError::InvalidInput {
                code: "invalid_session_role",
                ..
            }
        ));

        db.with_conn(|conn| {
            let (status, resolved_at, resolution): (String, Option<String>, Option<String>) = conn
                .query_row(
                    "SELECT status, resolved_at, resolution FROM inbox_items WHERE id = 'triage:p-triage:88'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )?;
            let ev_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(status, "open");
            assert!(resolved_at.is_none());
            assert!(resolution.is_none());
            assert_eq!(ev_count, 0);
            Ok(())
        })
        .expect("verify zero partial writes and healthy db mutex");

        let (conflict_res, seq_conflict) = db
            .accept_triage_inbox_item(
                "triage:p-triage:89",
                &json!({}),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("normal triage conflict accept must succeed after legacy rejection");
        assert_eq!(conflict_res["start"]["status"], "conflict");
        assert_eq!(conflict_res["start"]["existing"]["id"], "s-normal-issue");
        assert_eq!(conflict_res["start"]["existing"]["role"], "agent");
        assert!(seq_conflict > 0);

        let (join_res, seq_join) = db
            .accept_triage_inbox_item(
                "triage:p-triage:89",
                &json!({ "conflict": { "action": "join", "sessionId": "s-normal-issue" } }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("normal triage join must succeed after legacy rejection");
        assert_eq!(join_res["start"]["status"], "joined");
        assert_eq!(join_res["start"]["session"]["id"], "s-normal-issue");
        assert_eq!(join_res["start"]["session"]["role"], "agent");
        assert!(seq_join > seq_conflict);

        let (report_ok, seq_report) = db
            .report_triage_ready(
                "p-triage",
                89,
                "Normal issue",
                &json!({ "summary": "dup" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("normal report_triage_ready must succeed after legacy rejection");
        assert_eq!(report_ok["status"], "already_running");
        assert_eq!(report_ok["existing"]["id"], "s-normal-issue");
        assert_eq!(report_ok["existing"]["role"], "agent");
        assert!(seq_report > seq_join);
    }
}
