use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use af_redact::redact_sensitive_text_untruncated;
use chrono::{Duration, Utc};
use rusqlite::{
    Connection, OptionalExtension, Row, params, params_from_iter, types::Value as SqlValue,
};
use serde_json::{Value, json};

use crate::budget_periods::BudgetPeriods;
use crate::migrate::{DbError, DeskDb};
#[cfg(any(test, feature = "test-support"))]
use crate::models::EventRecord;
use crate::models::{
    ActivitySummary, AfRunUsageBreakdown, AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow,
    ArchivedSessionsPage, ArtifactRecord, AutomationRecord, AutomationRunRecord,
    AutomationSpendRecord, InboxCounts, InboxItemRecord, ItemRecord, ProjectRecord,
    QueuedMessageRecord, RateLimitWindowRecord, RateLimitsResponse, ResumableSessionItem,
    RunnerRecord, SessionCompactionPolicySummary, SessionContextUsageSummary, SessionDetail,
    SessionRecord, SessionSnapshotResponse, ThreadItemsPage, ThreadRecord, TokenCountsSummary,
    TranscriptPage, TranscriptSearchHit, TranscriptSearchResponse, TurnRecord, UsageAccountBucket,
    UsageAutomationsSummary, UsageAveragesSummary, UsageBudgetsResponse, UsageDailyAccountRow,
    UsageProjectSummary, UsageQueryEcho, UsageReportResponse, UsageSessionRowRecord,
    UsageSessionSummary, UsageSettingsResponse,
};
use crate::role_sessions::open_role_sessions_newest_first;
use crate::settings::{
    DefaultProviderKind, normalize_provider_id, parse_session_auto_compact_override,
    read_global_auto_compact_threshold_percent, read_settings_json, read_usage_settings_json,
    resolve_default_provider_for_kind, resolve_effective_compaction_threshold,
    resolve_known_model_context_window,
};
use crate::write_sessions::{
    bot_conv_compact_counts_key, read_compaction_counts_by_key_on_conn,
    read_session_compaction_counts_on_conn, table_exists_on_conn,
};

pub use af_desk_db_base::read::*;
const SNAPSHOT_ARCHIVED_DAYS: i64 = 7;
const SNAPSHOT_ARCHIVED_MAX: i64 = 100;
const HISTORY_FILES_MAX: usize = 64;
const HISTORY_PATCH_BYTES_MAX: usize = 16_384;
const CANONICAL_WIRE_ROLE_SQL: &str = "TRIM(role) IN ('orchestrator', 'pm', 'agent', 'worker')";
const PROJECT_ARCHIVED_WIRE_ROLE_SQL: &str = "TRIM(role) IN ('agent', 'pm', 'worker')";
const PROJECT_ARCHIVED_NOT_SIDE_CHAT_SQL: &str = "COALESCE(CASE WHEN forked_from IS NOT NULL AND json_valid(forked_from) THEN json_extract(forked_from, '$.kind') END, '') != 'side_chat'";

pub(crate) use af_desk_db_core::{PROJECT_SELECT, get_project_on_conn, row_to_project};

pub(crate) use af_desk_db_sessions::session_read::{
    SESSION_SELECT, get_session_for_permission_cap_on_conn, get_session_on_conn, parse_started_by,
    row_to_session, row_to_turn,
};

pub struct SnapshotQuery<'a> {
    pub turns: usize,
    pub before: Option<&'a str>,
    pub item: Option<&'a str>,
    pub count_earlier: bool,
}

pub struct RecordedProviderSession {
    pub session_id: String,
    pub title: Option<String>,
    pub resume_token: String,
    pub status: String,
}

use af_desk_db_core::parse_json_opt;

fn parse_json_req(raw: String, fallback: Value) -> Value {
    serde_json::from_str(&raw).unwrap_or(fallback)
}

fn row_to_thread(row: &Row<'_>) -> rusqlite::Result<ThreadRecord> {
    Ok(ThreadRecord {
        session_id: row.get(0)?,
        id: row.get(1)?,
        parent_thread_id: row.get(2)?,
        parent_item_id: row.get(3)?,
        title: row.get(4)?,
        agent_type: row.get(5)?,
        created_at: row.get(6)?,
    })
}

fn normalize_legacy_item(session_id: &str, position: i64, mut item: Value) -> Value {
    let has_kind = item
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .is_some_and(|s| !s.is_empty());
    if !has_kind {
        if let Some(input) = item
            .get("input")
            .filter(|v| v.get("text").and_then(Value::as_str).is_some())
        {
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("legacy-{session_id}-{position}"));
            return json!({
                "id": id,
                "kind": "user_message",
                "status": "completed",
                "input": input.clone()
            });
        }
        if let Some(text) = item.get("text").and_then(Value::as_str) {
            let attachments = item
                .get("attachments")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let id = item
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| format!("legacy-{session_id}-{position}"));
            return json!({
                "id": id,
                "kind": "user_message",
                "status": "completed",
                "input": {
                    "text": text,
                    "attachments": attachments
                }
            });
        }
    }
    if let Some(obj) = item.as_object_mut()
        && obj.get("kind").and_then(Value::as_str) == Some("user_message")
        && !obj.contains_key("id")
    {
        obj.insert(
            "id".to_string(),
            Value::String(format!("legacy-{session_id}-{position}")),
        );
    }
    item
}

fn row_to_item(row: &Row<'_>) -> rusqlite::Result<ItemRecord> {
    let session_id: String = row.get(0)?;
    let position: i64 = row.get(3)?;
    let raw_item = parse_json_req(row.get(4)?, json!({}));
    let item = normalize_legacy_item(&session_id, position, raw_item);
    Ok(ItemRecord {
        session_id,
        thread_id: row.get(1)?,
        turn_id: row.get(2)?,
        position,
        item,
        created_at: row.get(5)?,
        updated_at: row.get(6)?,
    })
}

pub(crate) fn row_to_inbox(row: &Row<'_>) -> rusqlite::Result<InboxItemRecord> {
    Ok(InboxItemRecord {
        id: row.get(0)?,
        kind: row.get(1)?,
        status: row.get(2)?,
        priority: row.get(3)?,
        notify: row.get(4)?,
        title: row.get(5)?,
        body: row.get(6)?,
        project_id: row.get(7)?,
        session_id: row.get(8)?,
        thread_id: row.get(9)?,
        item_id: row.get(10)?,
        request_id: row.get(11)?,
        issue: parse_json_opt(row.get(12)?),
        pr: parse_json_opt(row.get(13)?),
        automation_run_id: row.get(14)?,
        attempts: row.get(15)?,
        created_at: row.get(16)?,
        updated_at: row.get(17)?,
        resolved_at: row.get(18)?,
        resolution: parse_json_opt(row.get(19)?),
        questions: None,
    })
}

pub(crate) fn hydrate_inbox_questions_on_conn(conn: &Connection, item: &mut InboxItemRecord) {
    if item.kind != "question" || item.status != "open" || item.id.starts_with("af:") {
        return;
    }
    if item.id.starts_with(crate::WORK_REQUEST_PREFIX) {
        item.questions = crate::pm_swarm::work::work_request_questions_on_conn(conn, &item.id)
            .ok()
            .flatten()
            .and_then(|questions| {
                crate::bot_approvals::canonicalize_hydrated_questions(&questions, None)
            });
        return;
    }
    let (Some(sid), Some(item_id), Some(req_id)) = (
        item.session_id.as_deref(),
        item.item_id.as_deref(),
        item.request_id.as_deref(),
    ) else {
        return;
    };
    let row: Option<(Option<String>, String, String, String)> = conn
        .query_row(
            "SELECT thread_id, turn_id, status, data FROM items \
             WHERE session_id = ?1 AND id = ?2 AND kind = 'user_question' LIMIT 1",
            params![sid, item_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()
        .ok()
        .flatten();
    let Some((item_thread_id, item_turn_id, item_status, raw_data)) = row else {
        return;
    };
    if item_status != "in_progress" {
        return;
    }
    let turn_active = conn
        .query_row(
            "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![sid, item_turn_id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .ok()
        .flatten()
        .is_some_and(|s| matches!(s.as_str(), "running" | "starting"));
    if !turn_active {
        return;
    }
    if let (Some(inbox_tid), Some(item_tid)) =
        (item.thread_id.as_deref(), item_thread_id.as_deref())
        && inbox_tid != item_tid
    {
        return;
    }
    let Ok(data) = serde_json::from_str::<Value>(&raw_data) else {
        return;
    };
    if data.get("kind").and_then(Value::as_str) != Some("user_question") {
        return;
    }
    if data.get("requestId").and_then(Value::as_str) != Some(req_id) {
        return;
    }
    let fallback_prompt = item
        .body
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            let t = item.title.trim();
            (!t.is_empty()).then_some(t)
        });
    if let Some(questions) = data.get("questions").and_then(Value::as_array)
        && let Some(canonical) =
            crate::bot_approvals::canonicalize_hydrated_questions(questions, fallback_prompt)
    {
        item.questions = Some(canonical);
    }
}

pub(crate) fn hydrate_inbox_questions_batch_on_conn(
    conn: &Connection,
    items: &mut [InboxItemRecord],
) {
    let mut work_request_indices = Vec::new();
    let mut candidates: Vec<(usize, String, String)> = Vec::new();
    let mut seen_pairs = std::collections::HashSet::new();

    for (idx, item) in items.iter().enumerate() {
        if item.kind != "question" || item.status != "open" || item.id.starts_with("af:") {
            continue;
        }
        if item.id.starts_with(crate::WORK_REQUEST_PREFIX) {
            work_request_indices.push(idx);
            continue;
        }
        if let (Some(sid), Some(item_id), Some(_req_id)) = (
            item.session_id.as_deref(),
            item.item_id.as_deref(),
            item.request_id.as_deref(),
        ) {
            let key = (sid.to_string(), item_id.to_string());
            if seen_pairs.insert(key.clone()) {
                candidates.push((idx, key.0, key.1));
            }
        }
    }

    for idx in work_request_indices {
        let item = &mut items[idx];
        item.questions = crate::pm_swarm::work::work_request_questions_on_conn(conn, &item.id)
            .ok()
            .flatten()
            .and_then(|questions| {
                crate::bot_approvals::canonicalize_hydrated_questions(&questions, None)
            });
    }

    if candidates.is_empty() {
        return;
    }

    const CHUNK_PAIRS: usize = 200;
    let mut item_rows: std::collections::HashMap<
        (String, String),
        (Option<String>, String, String, String),
    > = std::collections::HashMap::new();
    let mut turn_keys: Vec<(String, String)> = Vec::new();
    let mut seen_turns = std::collections::HashSet::new();

    for chunk in candidates.chunks(CHUNK_PAIRS) {
        let mut placeholders = Vec::with_capacity(chunk.len());
        let mut sql_args: Vec<SqlValue> = Vec::with_capacity(chunk.len() * 2);
        for (_, sid, item_id) in chunk {
            let i1 = sql_args.len() + 1;
            sql_args.push(SqlValue::Text(sid.clone()));
            let i2 = sql_args.len() + 1;
            sql_args.push(SqlValue::Text(item_id.clone()));
            placeholders.push(format!("(session_id = ?{i1} AND id = ?{i2})"));
        }
        let sql = format!(
            "SELECT session_id, id, thread_id, turn_id, status, data FROM items \
             WHERE kind = 'user_question' AND ({})",
            placeholders.join(" OR ")
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map(params_from_iter(sql_args), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                ))
            })
        {
            for row in rows.flatten() {
                let (sid, id, tid, turn_id, status, data) = row;
                if status == "in_progress" && seen_turns.insert((sid.clone(), turn_id.clone())) {
                    turn_keys.push((sid.clone(), turn_id.clone()));
                }
                item_rows.insert((sid, id), (tid, turn_id, status, data));
            }
        }
    }

    let mut active_turns = std::collections::HashSet::new();
    for chunk in turn_keys.chunks(CHUNK_PAIRS) {
        let mut placeholders = Vec::with_capacity(chunk.len());
        let mut sql_args: Vec<SqlValue> = Vec::with_capacity(chunk.len() * 2);
        for (sid, turn_id) in chunk {
            let i1 = sql_args.len() + 1;
            sql_args.push(SqlValue::Text(sid.clone()));
            let i2 = sql_args.len() + 1;
            sql_args.push(SqlValue::Text(turn_id.clone()));
            placeholders.push(format!("(session_id = ?{i1} AND id = ?{i2})"));
        }
        let sql = format!(
            "SELECT session_id, id, status FROM turns WHERE {}",
            placeholders.join(" OR ")
        );
        if let Ok(mut stmt) = conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map(params_from_iter(sql_args), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })
        {
            for row in rows.flatten() {
                let (sid, turn_id, status) = row;
                if matches!(status.as_str(), "running" | "starting") {
                    active_turns.insert((sid, turn_id));
                }
            }
        }
    }

    for item in items.iter_mut() {
        if item.kind != "question"
            || item.status != "open"
            || item.id.starts_with("af:")
            || item.id.starts_with(crate::WORK_REQUEST_PREFIX)
        {
            continue;
        }
        let (Some(sid), Some(item_id), Some(req_id)) = (
            item.session_id.as_deref(),
            item.item_id.as_deref(),
            item.request_id.as_deref(),
        ) else {
            continue;
        };
        let Some((item_thread_id, item_turn_id, item_status, raw_data)) =
            item_rows.get(&(sid.to_string(), item_id.to_string()))
        else {
            continue;
        };
        if item_status != "in_progress" {
            continue;
        }
        if !active_turns.contains(&(sid.to_string(), item_turn_id.clone())) {
            continue;
        }
        if let (Some(inbox_tid), Some(item_tid)) =
            (item.thread_id.as_deref(), item_thread_id.as_deref())
            && inbox_tid != item_tid
        {
            continue;
        }
        let Ok(data) = serde_json::from_str::<Value>(raw_data) else {
            continue;
        };
        if data.get("kind").and_then(Value::as_str) != Some("user_question") {
            continue;
        }
        if data.get("requestId").and_then(Value::as_str) != Some(req_id) {
            continue;
        }
        let fallback_prompt = item
            .body
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let t = item.title.trim();
                (!t.is_empty()).then_some(t)
            });
        if let Some(questions) = data.get("questions").and_then(Value::as_array)
            && let Some(canonical) =
                crate::bot_approvals::canonicalize_hydrated_questions(questions, fallback_prompt)
        {
            item.questions = Some(canonical);
        }
    }
}

fn row_to_artifact(row: &Row<'_>) -> rusqlite::Result<ArtifactRecord> {
    Ok(ArtifactRecord {
        id: row.get(0)?,
        kind: row.get(1)?,
        name: row.get(2)?,
        media_type: row.get(3)?,
        path: row.get(4)?,
        size_bytes: row.get(5)?,
        sha256: row.get(6)?,
        project_id: row.get(7)?,
        session_id: row.get(8)?,
        thread_id: row.get(9)?,
        item_id: row.get(10)?,
        created_at: row.get(11)?,
    })
}

impl DeskDb {
    pub fn head_seq(&self) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            let seq: i64 =
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
            Ok(seq)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_events_after(
        &self,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<EventRecord>, DbError> {
        self.list_events_in_range(after_seq, i64::MAX, limit)
    }

    pub fn list_projects(&self, include_archived: bool) -> Result<Vec<ProjectRecord>, DbError> {
        self.with_read_conn(|conn| {
            let sql = if include_archived {
                format!("{PROJECT_SELECT} ORDER BY sort_order ASC, created_at ASC")
            } else {
                format!("{PROJECT_SELECT} WHERE archived_at IS NULL ORDER BY sort_order ASC, created_at ASC")
            };
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], row_to_project)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_project(&self, id: &str) -> Result<ProjectRecord, DbError> {
        self.with_read_conn(|conn| {
            let sql = format!("{PROJECT_SELECT} WHERE id = ?1 LIMIT 1");
            conn.query_row(&sql, [id], row_to_project)
                .optional()?
                .ok_or_else(|| DbError::NotFound {
                    code: "project_not_found",
                    message: format!("No project {id}"),
                })
        })
    }

    pub fn list_sessions(
        &self,
        project_id: Option<&str>,
        role: Option<&str>,
        status: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.select_sessions(None, project_id, role, status, include_archived)
    }

    fn select_sessions(
        &self,
        ids: Option<&[String]>,
        project_id: Option<&str>,
        role: Option<&str>,
        status: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<SessionRecord>, DbError> {
        if ids.is_some_and(<[String]>::is_empty) {
            return Ok(Vec::new());
        }
        self.with_read_conn(|conn| {
            let mut clauses = Vec::new();
            let mut args: Vec<SqlValue> = Vec::new();
            if !include_archived {
                clauses.push("archived_at IS NULL".to_string());
            }
            if let Some(ids) = ids {
                args.push(SqlValue::Text(json!(ids).to_string()));
                clauses.push(format!(
                    "id IN (SELECT value FROM json_each(?{}))",
                    args.len()
                ));
            }
            if let Some(pid) = project_id {
                args.push(SqlValue::Text(pid.to_string()));
                clauses.push(format!("project_id = ?{}", args.len()));
            }
            if let Some(r) = role {
                args.push(SqlValue::Text(r.to_string()));
                clauses.push(format!("role = ?{}", args.len()));
            }
            if let Some(st) = status {
                args.push(SqlValue::Text(st.to_string()));
                clauses.push(format!("status = ?{}", args.len()));
            }
            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", clauses.join(" AND "))
            };
            let sql = format!("{SESSION_SELECT}{where_sql} ORDER BY created_at DESC");
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_session)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_visible_sessions(
        &self,
        project_id: Option<&str>,
        role: Option<&str>,
        status: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.select_visible_sessions(None, project_id, role, status, include_archived)
    }

    pub fn list_visible_sessions_by_ids(
        &self,
        ids: &[String],
        project_id: Option<&str>,
        role: Option<&str>,
        status: Option<&str>,
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.select_visible_sessions(Some(ids), project_id, role, status, true)
    }

    fn select_visible_sessions(
        &self,
        ids: Option<&[String]>,
        project_id: Option<&str>,
        role: Option<&str>,
        status: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<SessionRecord>, DbError> {
        let expected_role = match role.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(crate::models::validate_session_role(raw)?),
            None => None,
        };
        let sessions = self.select_sessions(ids, project_id, None, status, include_archived)?;
        Ok(sessions
            .into_iter()
            .filter(|session| {
                session
                    .wire_role()
                    .is_some_and(|wire| expected_role.is_none_or(|want| wire == want))
            })
            .collect())
    }

    pub fn get_session(&self, id: &str) -> Result<SessionRecord, DbError> {
        self.with_read_conn(|conn| get_session_on_conn(conn, id))
    }

    pub fn get_session_for_permission_cap(&self, id: &str) -> Result<SessionRecord, DbError> {
        self.with_conn(|conn| get_session_for_permission_cap_on_conn(conn, id))
    }

    pub fn list_sessions_for_permission_cap(
        &self,
        ids: &[String],
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.list_sessions_for_permission_cap_inner(ids, true)
    }

    pub fn list_active_sessions_for_permission_cap(
        &self,
        ids: &[String],
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.list_sessions_for_permission_cap_inner(ids, false)
    }

    fn list_sessions_for_permission_cap_inner(
        &self,
        ids: &[String],
        include_deleted: bool,
    ) -> Result<Vec<SessionRecord>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let any_session = SESSION_SELECT.replacen(" WHERE deleted_at IS NULL", "", 1);
        let deleted_clause = if include_deleted {
            ""
        } else {
            "deleted_at IS NULL AND "
        };
        self.with_conn(|conn| {
            let mut out = Vec::new();
            for chunk in ids.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!("{any_session} WHERE {deleted_clause}id IN ({placeholders})");
                let args: Vec<SqlValue> = chunk.iter().cloned().map(SqlValue::Text).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), row_to_session)?;
                for row in rows {
                    out.push(row?);
                }
            }
            Ok(out)
        })
    }

    pub fn list_raw_forked_from(&self, ids: &[String]) -> Result<Vec<(String, String)>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = Vec::new();
            for chunk in ids.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql =
                    format!("SELECT id, forked_from FROM sessions WHERE id IN ({placeholders})");
                let args: Vec<SqlValue> = chunk.iter().cloned().map(SqlValue::Text).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?;
                for row in rows {
                    let (id, raw) = row?;
                    if let Some(trimmed) =
                        raw.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
                    {
                        out.push((id, trimmed));
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn list_automation_ids_for_sessions(
        &self,
        ids: &[String],
    ) -> Result<Vec<(String, String)>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            for chunk in ids.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "SELECT r.session_id, r.automation_id FROM automation_runs r \
                     JOIN sessions s ON s.id = r.session_id \
                     WHERE r.session_id IN ({placeholders}) AND {} \
                     ORDER BY r.started_at DESC",
                    crate::write::automation_run_owns_session_sql("s")
                );
                let args: Vec<SqlValue> = chunk.iter().cloned().map(SqlValue::Text).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (sid, auto_id) = row?;
                    if seen.insert(sid.clone()) {
                        out.push((sid, auto_id));
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn list_policy_flags_by_keys(
        &self,
        keys: &[String],
    ) -> Result<Vec<(String, String)>, DbError> {
        if keys.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = Vec::new();
            for chunk in keys.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql =
                    format!("SELECT key, value FROM desk_flags WHERE key IN ({placeholders})");
                let args: Vec<SqlValue> = chunk.iter().cloned().map(SqlValue::Text).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
            Ok(out)
        })
    }

    pub fn list_automation_created_at(
        &self,
        ids: &[String],
    ) -> Result<Vec<(String, String)>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = Vec::new();
            for chunk in ids.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql =
                    format!("SELECT id, created_at FROM automations WHERE id IN ({placeholders})");
                let args: Vec<SqlValue> = chunk.iter().cloned().map(SqlValue::Text).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    out.push(row?);
                }
            }
            Ok(out)
        })
    }

    pub fn list_running_auto_turn_origins(
        &self,
        ids: &[String],
    ) -> Result<Vec<(String, String)>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = crate::session_schedules::running_schedule_autonomies_on_conn(conn)?;
            out.retain(|(sid, _)| ids.contains(sid));
            if !crate::completion_checks::table_ready(conn)? {
                return Ok(out);
            }
            let mut seen: HashSet<String> = out.iter().map(|(sid, _)| sid.clone()).collect();
            for chunk in ids.chunks(500) {
                let mut args: Vec<SqlValue> = Vec::with_capacity(chunk.len() + 1);
                args.push(SqlValue::Text(
                    crate::completion_checks::COMPLETION_CHECK_TURN_KIND.to_string(),
                ));
                let placeholders = (0..chunk.len())
                    .map(|i| format!("?{}", i + 2))
                    .collect::<Vec<_>>()
                    .join(", ");
                for id in chunk {
                    args.push(SqlValue::Text(id.clone()));
                }
                let sql = format!(
                    "SELECT c.session_id, c.origin_autonomy FROM completion_check_chains c \
                     JOIN turns t ON t.session_id = c.session_id \
                     WHERE c.state = 'retry_running' AND t.status = 'running' AND t.kind = ?1 \
                       AND c.session_id IN ({placeholders})"
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (sid, origin) = row?;
                    if seen.insert(sid.clone()) {
                        out.push((sid, origin));
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn list_running_turn_ids_for_sessions(
        &self,
        ids: &[String],
    ) -> Result<Vec<(String, String)>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        self.with_conn(|conn| {
            let mut out = Vec::new();
            let mut seen = HashSet::new();
            for chunk in ids.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!(
                    "SELECT session_id, id FROM turns \
                     WHERE status = 'running' AND session_id IN ({placeholders}) \
                     ORDER BY started_at DESC, rowid DESC"
                );
                let args: Vec<SqlValue> = chunk.iter().cloned().map(SqlValue::Text).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
                })?;
                for row in rows {
                    let (sid, turn_id) = row?;
                    if seen.insert(sid.clone()) {
                        out.push((sid, turn_id));
                    }
                }
            }
            Ok(out)
        })
    }

    pub fn snapshot_sessions(&self) -> Result<Vec<SessionRecord>, DbError> {
        self.snapshot_sessions_in_projects(None)
    }

    pub fn snapshot_sessions_in_projects(
        &self,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.with_read_conn(|conn| {
            let since = (Utc::now() - Duration::days(SNAPSHOT_ARCHIVED_DAYS)).to_rfc3339();
            let in_projects = in_allowed_projects("project_id", 3);
            let sql = format!(
                "{SESSION_SELECT}
                 WHERE {in_projects} AND (archived_at IS NULL
                    OR id IN (
                      SELECT id FROM sessions
                      WHERE archived_at IS NOT NULL AND deleted_at IS NULL AND archived_at >= ?1 AND {CANONICAL_WIRE_ROLE_SQL}
                        AND {in_projects}
                      ORDER BY archived_at DESC LIMIT ?2
                    ))
                 ORDER BY created_at ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(
                params![
                    since,
                    SNAPSHOT_ARCHIVED_MAX,
                    allowed_projects_param(allowed_project_ids)
                ],
                row_to_session,
            )?;
            let mut out = Vec::new();
            for row in rows {
                let session = row?;
                if session.validate_wire_role().is_ok() {
                    out.push(session);
                }
            }
            Ok(out)
        })
    }

    pub fn archived_session_counts(&self) -> Result<BTreeMap<String, i64>, DbError> {
        self.with_read_conn(|conn| {
            let sql = format!(
                "SELECT project_id, COUNT(*) FROM sessions
                 WHERE {PROJECT_ARCHIVED_WIRE_ROLE_SQL} AND {PROJECT_ARCHIVED_NOT_SIDE_CHAT_SQL} AND archived_at IS NOT NULL AND deleted_at IS NULL AND project_id IS NOT NULL
                 GROUP BY project_id"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))?;
            let mut out = BTreeMap::new();
            for row in rows {
                let (pid, count) = row?;
                out.insert(pid, count);
            }
            Ok(out)
        })
    }

    pub fn archived_sessions_page(
        &self,
        project_id: &str,
        limit: usize,
        cursor: Option<&str>,
    ) -> Result<ArchivedSessionsPage, DbError> {
        let clamped = crate::validation::clamp_page_limit(limit);
        let after = match cursor {
            Some(c) if !c.is_empty() => {
                let Some((at, id)) = c.split_once('|') else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_cursor",
                        message: "Invalid cursor".to_string(),
                    });
                };
                if at.is_empty()
                    || id.is_empty()
                    || chrono::DateTime::parse_from_rfc3339(at).is_err()
                {
                    return Err(DbError::InvalidInput {
                        code: "invalid_cursor",
                        message: "Invalid cursor".to_string(),
                    });
                }
                Some((at.to_string(), id.to_string()))
            }
            _ => None,
        };
        self.with_conn(|conn| {
            let mut args: Vec<SqlValue> = vec![SqlValue::Text(project_id.to_string())];
            let cursor_clause = if let Some((ref at, ref id)) = after {
                args.push(SqlValue::Text(at.clone()));
                args.push(SqlValue::Text(at.clone()));
                args.push(SqlValue::Text(id.clone()));
                " AND (archived_at < ?2 OR (archived_at = ?3 AND id < ?4))"
            } else {
                ""
            };
            args.push(SqlValue::Integer((clamped + 1) as i64));
            let limit_param = args.len();
            let sql = format!(
                "{SESSION_SELECT}
                 WHERE project_id = ?1 AND {PROJECT_ARCHIVED_WIRE_ROLE_SQL} AND {PROJECT_ARCHIVED_NOT_SIDE_CHAT_SQL} AND archived_at IS NOT NULL AND deleted_at IS NULL{cursor_clause}
                 ORDER BY archived_at DESC, id DESC LIMIT ?{limit_param}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_session)?;
            let mut all = Vec::new();
            for row in rows {
                let session = row?;
                if session.validate_wire_role().is_ok() {
                    all.push(session);
                }
            }
            let has_more = all.len() > clamped;
            if has_more {
                all.truncate(clamped);
            }
            let next_cursor = if has_more {
                all.last()
                    .and_then(|s| s.archived_at.as_ref().map(|at| format!("{at}|{}", s.id)))
            } else {
                None
            };
            Ok(ArchivedSessionsPage {
                sessions: all,
                next_cursor,
            })
        })
    }

    pub fn list_resumable_sessions(
        &self,
        allowed_project_ids: Option<&[String]>,
        include_restart_cut: bool,
    ) -> Result<Vec<ResumableSessionItem>, DbError> {
        self.with_conn(|conn| {
            let in_projects = in_allowed_projects("project_id", 1);
            let restart_cut = if include_restart_cut {
                crate::restart_cut::CUT_BY_RESTART_SQL
            } else {
                "0"
            };
            let sql = format!(
                "SELECT id, project_id, title, role, status, provider, account_id, updated_at,
                        {restart_cut} AS cut_by_restart
                 FROM sessions
                 WHERE archived_at IS NULL
                   AND status != 'archived'
                   AND {CANONICAL_WIRE_ROLE_SQL}
                   AND {in_projects}
                   AND (
                       status IN ('interrupted', 'stalled')
                       OR (
                           status IN ('running', 'starting', 'queued')
                           AND NOT EXISTS (
                               SELECT 1 FROM turns
                               WHERE turns.session_id = sessions.id
                                 AND turns.status IN ('running', 'starting', 'queued')
                           )
                       )
                       OR cut_by_restart
                   )
                 ORDER BY updated_at DESC, created_at DESC
                 LIMIT 200"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([allowed_projects_param(allowed_project_ids)], |r| {
                let cut_by_restart: bool = r.get(8)?;
                let status: String = if cut_by_restart {
                    "interrupted".to_string()
                } else {
                    r.get(4)?
                };
                let reason = if status == "interrupted" {
                    "interrupted".to_string()
                } else {
                    "stalled".to_string()
                };
                Ok(ResumableSessionItem {
                    id: r.get(0)?,
                    project_id: r.get(1)?,
                    title: r.get(2)?,
                    role: r.get(3)?,
                    status,
                    provider: r.get(5)?,
                    account_id: r.get(6)?,
                    updated_at: r.get(7)?,
                    reason,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                let item = row?;
                if item.validate_wire_role().is_ok() {
                    out.push(item);
                }
            }
            Ok(out)
        })
    }

    pub fn role_session_refs(&self) -> Result<(Option<String>, BTreeMap<String, String>), DbError> {
        self.with_conn(|conn| {
            let mut orchestrator = None;
            let mut pms = BTreeMap::new();
            for session in open_role_sessions_newest_first(conn)? {
                if session.role == "orchestrator" {
                    orchestrator.get_or_insert(session.id);
                } else if let Some(project_id) = session.project_id {
                    pms.entry(project_id).or_insert(session.id);
                }
            }
            Ok((orchestrator, pms))
        })
    }

    pub fn list_queued_messages(
        &self,
        session_id: &str,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        self.with_conn(|conn| crate::write_sessions::load_queued_messages_on_conn(conn, session_id))
    }

    pub fn count_waiting_tasks(&self) -> Result<u32, DbError> {
        self.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM turns t
                 JOIN sessions s ON s.id = t.session_id
                 WHERE t.status = 'queued'
                   AND s.archived_at IS NULL
                   AND s.deleted_at IS NULL",
                [],
                |row| row.get(0),
            )?;
            Ok(u32::try_from(count.max(0)).unwrap_or(u32::MAX))
        })
    }

    pub fn list_threads(&self, session_id: &str) -> Result<Vec<ThreadRecord>, DbError> {
        self.with_conn(|conn| list_threads_on_conn(conn, session_id))
    }

    pub fn list_turns(&self, session_id: &str) -> Result<Vec<TurnRecord>, DbError> {
        self.with_conn(|conn| list_turns_on_conn(conn, session_id))
    }

    pub fn historical_file_evidence(
        &self,
        session_id: &str,
        turn_id: Option<&str>,
    ) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions s WHERE s.id = ?1 AND s.deleted_at IS NULL AND
                     (?2 IS NULL OR EXISTS(SELECT 1 FROM turns t WHERE t.session_id = s.id AND t.id = ?2)))",
                params![session_id, turn_id],
                |row| row.get(0),
            )?;
            if !exists {
                return Err(if turn_id.is_some() {
                    DbError::NotFound {
                        code: "turn_not_found",
                        message: "이 대화에서 해당 응답을 찾을 수 없습니다.".into(),
                    }
                } else {
                    DbError::NotFound {
                        code: "session_not_found",
                        message: format!("No such session {session_id}"),
                    }
                });
            }

            let mut stmt = conn.prepare(
                "SELECT CASE WHEN json_valid(i.data) THEN i.data -> '$.fileEvidence' END
                 FROM (
                     SELECT candidate.rowid AS item_row FROM items candidate
                     JOIN turns t ON t.session_id = candidate.session_id
                         AND t.thread_id = candidate.thread_id AND t.id = candidate.turn_id
                     WHERE candidate.session_id = ?1 AND (?2 IS NULL OR candidate.turn_id = ?2)
                         AND candidate.kind IN ('assistant_message', 'error')
                     ORDER BY candidate.position, candidate.rowid LIMIT -1 OFFSET 0
                 ) ordered CROSS JOIN items i ON i.rowid = ordered.item_row",
            )?;
            let mut rows = stmt.query(params![session_id, turn_id])?;
            let mut files = Vec::new();
            let mut patch_budget = HISTORY_PATCH_BYTES_MAX;
            let mut available = false;
            let mut truncated = false;
            'messages: while let Some(row) = rows.next()? {
                let rusqlite::types::ValueRef::Text(raw) = row.get_ref(0)? else { continue };
                let mut evidence: Value = serde_json::from_slice(raw)?;
                let Some(Value::Array(records)) = evidence.get_mut("files").map(Value::take) else { continue };
                truncated |= evidence["truncated"] == true;
                available = true;
                for mut record in records {
                    if files.len() == HISTORY_FILES_MAX {
                        truncated = true;
                        break 'messages;
                    }
                    if let Some(Value::String(patch)) = record.get_mut("patch") {
                        let len = patch.floor_char_boundary(patch_budget.min(patch.len()));
                        patch_budget -= len;
                        if len < patch.len() {
                            patch.truncate(len);
                            record["patchTruncated"] = Value::Bool(true);
                            truncated = true;
                        }
                    }
                    files.push(record);
                }
            }
            Ok(available.then(|| {
                let mut evidence = json!({ "truncated": truncated });
                evidence["files"] = Value::Array(files);
                evidence
            }))
        })
    }

    pub fn list_items(&self, session_id: &str) -> Result<Vec<ItemRecord>, DbError> {
        self.with_conn(|conn| list_items_on_conn(conn, session_id))
    }

    pub fn session_detail(&self, session_id: &str) -> Result<SessionDetail, DbError> {
        self.with_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            let session = get_session_on_conn(&read, session_id)?;
            session.validate_wire_role()?;
            Ok(SessionDetail {
                session,
                threads: list_threads_on_conn(&read, session_id)?,
                turns: list_turns_on_conn(&read, session_id)?,
                items: list_items_on_conn(&read, session_id)?,
                queued_messages: crate::write_sessions::load_queued_messages_on_conn(
                    &read, session_id,
                )?,
            })
        })
    }

    pub fn session_snapshot(
        &self,
        session_id: &str,
        query: Option<SnapshotQuery<'_>>,
    ) -> Result<SessionSnapshotResponse, DbError> {
        if query.as_ref().is_some_and(|q| {
            !(1..=500).contains(&q.turns)
                || (q.before.is_some() && q.item.is_some())
                || q.before.is_some_and(|v| v.trim().is_empty())
                || q.item.is_some_and(|v| v.trim().is_empty())
        }) {
            return Err(DbError::InvalidInput {
                code: "invalid_query",
                message: "Invalid transcript window".into(),
            });
        }
        self.with_read_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            let seq: i64 =
                read.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
            let session = get_session_on_conn(&read, session_id)?;
            session.validate_wire_role()?;
            let project_archived = match session
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(project_id) => read
                    .query_row(
                        "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                        [project_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                    .is_some(),
                None => false,
            };
            let session_archived =
                session.archived_at.is_some() || session.status.eq_ignore_ascii_case("archived");
            let has_automation_run_sql = format!(
                "SELECT EXISTS (
                    SELECT 1 FROM automation_runs r
                    JOIN sessions s ON s.id = r.session_id
                    WHERE r.session_id = ?1 AND {}
                )",
                crate::write::automation_run_owns_session_sql("s")
            );
            let has_automation_run: bool =
                read.query_row(&has_automation_run_sql, [session_id], |r| r.get(0))?;
            let unattended_non_full = (session.automation_run_id.is_some()
                || has_automation_run
                || crate::session_todos::is_non_user_started_by(&session.started_by))
                && (session.plan_mode || !session.autonomy.eq_ignore_ascii_case("full"));
            let todo_read_blocked = session_archived || project_archived || unattended_non_full;
            let threads = list_threads_on_conn(&read, session_id)?;
            let work_items = crate::work_items::list_session_work_items_on_conn(&read, session_id)?;
            let active_todo_plan = if todo_read_blocked {
                None
            } else {
                crate::session_todos::get_session_todo_snapshot_on_conn(&read, session_id)?
            };

            let Some(SnapshotQuery {
                turns: limit,
                before,
                item,
                count_earlier,
            }) = query
            else {
                let all_turns = list_turns_on_conn(&read, session_id)?;
                let mut all_items = list_items_on_conn(&read, session_id)?;
                if todo_read_blocked {
                    all_items.retain(|rec| {
                        rec.item.get("kind").and_then(Value::as_str) != Some("todo_list")
                    });
                }
                return Ok(SessionSnapshotResponse {
                    seq,
                    session,
                    project_archived,
                    threads,
                    turns: all_turns,
                    items: all_items,
                    work_items,
                    active_todo_plan,
                    earlier_turns: 0,
                    has_more_turns: None,
                    focused: None,
                });
            };

            let root_id = session.root_thread_id.clone().or_else(|| {
                threads
                    .iter()
                    .find(|t| t.parent_thread_id.is_none())
                    .map(|t| t.id.clone())
            });
            let Some(root_id) = root_id else {
                if before.is_some() {
                    return Err(invalid_turn_cursor());
                }
                return Ok(SessionSnapshotResponse {
                    seq,
                    session,
                    project_archived,
                    threads: Vec::new(),
                    turns: Vec::new(),
                    items: Vec::new(),
                    work_items,
                    active_todo_plan,
                    earlier_turns: 0,
                    has_more_turns: Some(false),
                    focused: None,
                });
            };

            let (window_root_turns, has_more) =
                load_root_turn_window(&read, session_id, &root_id, limit, before)?;
            let earlier_turns = if count_earlier && has_more {
                match window_root_turns.first() {
                    Some((first_rowid, first_turn)) => read.query_row(
                        "SELECT COUNT(*) FROM turns
                         WHERE session_id = ?1 AND thread_id = ?2
                           AND (started_at, rowid) < (?3, ?4)",
                        params![session_id, &root_id, &first_turn.started_at, first_rowid],
                        |r| r.get::<_, i64>(0),
                    )?,
                    None => 0,
                }
            } else {
                0
            };
            let owners = if threads.iter().any(|t| t.id != root_id) {
                ThreadOwners::load(&read, session_id, &root_id)?
            } else {
                ThreadOwners::empty()
            };
            let window = TranscriptWindow {
                conn: &read,
                session_id,
                root: &root_id,
                owners,
                threads: &threads,
            };
            let mut focused = match item {
                Some(item_id) => match window.owning_turn(item_id)? {
                    Some(turn_id)
                        if !window_root_turns.iter().any(|(_, turn)| turn.id == turn_id) =>
                    {
                        match load_root_turn_by_id(&read, session_id, &root_id, &turn_id)? {
                            Some(turn_row) => Some(window.page(vec![turn_row])?),
                            None => None,
                        }
                    }
                    _ => None,
                },
                None => None,
            };
            let mut page = window.page(window_root_turns)?;
            if todo_read_blocked {
                page.items.retain(|rec| {
                    rec.item.get("kind").and_then(Value::as_str) != Some("todo_list")
                });
                if let Some(focused_page) = focused.as_mut() {
                    focused_page.items.retain(|rec| {
                        rec.item.get("kind").and_then(Value::as_str) != Some("todo_list")
                    });
                }
            }

            Ok(SessionSnapshotResponse {
                seq,
                session,
                project_archived,
                threads: page.threads,
                turns: page.turns,
                items: page.items,
                work_items,
                active_todo_plan,
                earlier_turns,
                has_more_turns: Some(has_more),
                focused,
            })
        })
    }

    pub fn list_thread_items(
        &self,
        session_id: &str,
        thread_id: &str,
        limit: usize,
        offset: usize,
    ) -> Result<ThreadItemsPage, DbError> {
        let clamped_limit = crate::validation::clamp_page_limit(limit);
        self.with_conn(|conn| {
            let _ = get_session_on_conn(conn, session_id)?;
            let total: i64 = conn.query_row(
                "SELECT COUNT(*) FROM items WHERE session_id = ?1 AND thread_id = ?2",
                params![session_id, thread_id],
                |r| r.get(0),
            )?;
            let mut stmt = conn.prepare(
                "SELECT session_id, thread_id, turn_id, position, data, created_at, updated_at
                 FROM items WHERE session_id = ?1 AND thread_id = ?2
                 ORDER BY position ASC LIMIT ?3 OFFSET ?4",
            )?;
            let rows = stmt.query_map(
                params![session_id, thread_id, clamped_limit as i64, offset as i64],
                row_to_item,
            )?;
            let mut items = Vec::new();
            for row in rows {
                items.push(row?);
            }
            let has_more = (offset as i64 + items.len() as i64) < total;
            Ok(ThreadItemsPage {
                items,
                total,
                has_more,
            })
        })
    }

    pub fn get_item(&self, session_id: &str, item_id: &str) -> Result<ItemRecord, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT session_id, thread_id, turn_id, position, data, created_at, updated_at
                 FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![session_id, item_id],
                row_to_item,
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound {
                code: "item_not_found",
                message: "No such item".to_string(),
            })
        })
    }

    pub fn list_inbox(
        &self,
        status: Option<&str>,
        project_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<InboxItemRecord>, DbError> {
        self.list_inbox_for_session(status, project_id, None, None, limit)
    }

    pub fn list_inbox_for_session(
        &self,
        status: Option<&str>,
        project_id: Option<&str>,
        session_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<InboxItemRecord>, DbError> {
        let clamped = crate::validation::clamp_page_limit(limit);
        self.with_conn(|conn| {
            let mut clauses = Vec::new();
            let mut args: Vec<SqlValue> = Vec::new();
            if let Some(st) = status {
                args.push(SqlValue::Text(st.to_string()));
                clauses.push(format!("status = ?{}", args.len()));
            }
            if let Some(pid) = project_id {
                args.push(SqlValue::Text(pid.to_string()));
                clauses.push(format!("project_id = ?{}", args.len()));
            }
            if let Some(sid) = session_id {
                args.push(SqlValue::Text(sid.to_string()));
                clauses.push(format!("session_id = ?{}", args.len()));
            }
            if let Some(allowed) = allowed_projects_param(allowed_project_ids) {
                args.push(SqlValue::Text(allowed));
                clauses.push(inbox_in_allowed_projects(args.len()));
            }
            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", clauses.join(" AND "))
            };
            args.push(SqlValue::Integer(clamped as i64));
            let limit_idx = args.len();
            let sql = format!(
                "SELECT id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, issue, pr, automation_run_id, attempts, created_at, updated_at, resolved_at, resolution
                 FROM inbox_items{where_sql} ORDER BY updated_at DESC LIMIT ?{limit_idx}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_inbox)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            hydrate_inbox_questions_batch_on_conn(conn, &mut out);
            Ok(out)
        })
    }

    pub fn inbox_counts(&self) -> Result<InboxCounts, DbError> {
        self.inbox_counts_in_projects(None)
    }

    pub fn inbox_counts_in_projects(
        &self,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<InboxCounts, DbError> {
        self.with_conn(|conn| {
            let (open, needs_you, total): (i64, i64, i64) = conn.query_row(
                &format!(
                    "SELECT
                        COALESCE(SUM(CASE WHEN status = 'open' THEN 1 ELSE 0 END), 0),
                        COALESCE(SUM(CASE WHEN status = 'open' AND notify = 'needs_you' THEN 1 ELSE 0 END), 0),
                        COUNT(*)
                     FROM inbox_items WHERE {}",
                    inbox_in_allowed_projects(1)
                ),
                [allowed_projects_param(allowed_project_ids)],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            Ok(InboxCounts {
                open,
                needs_you,
                total,
            })
        })
    }

    pub fn get_inbox_item(&self, id: &str) -> Result<InboxItemRecord, DbError> {
        self.with_conn(|conn| get_inbox_item_on_conn(conn, id))
    }

    pub fn session_project_ids_by_id(
        &self,
        session_ids: &[String],
    ) -> Result<std::collections::HashMap<String, Option<String>>, DbError> {
        let mut out = std::collections::HashMap::new();
        if session_ids.is_empty() {
            return Ok(out);
        }
        const CHUNK: usize = 400;
        self.with_conn(|conn| {
            for chunk in session_ids.chunks(CHUNK) {
                let placeholders: Vec<String> =
                    (1..=chunk.len()).map(|i| format!("?{i}")).collect();
                let sql = format!(
                    "SELECT id, project_id FROM sessions WHERE id IN ({}) AND deleted_at IS NULL",
                    placeholders.join(", ")
                );
                let args: Vec<SqlValue> =
                    chunk.iter().map(|id| SqlValue::Text(id.clone())).collect();
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
                })?;
                for row in rows {
                    let (id, pid) = row?;
                    out.insert(id, pid);
                }
            }
            Ok(out)
        })
    }

    pub fn list_automations(&self) -> Result<Vec<AutomationRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, name, description, enabled, source, template_id, trigger, action, target, guards, work_key, created_by, approved_autonomy, created_at, updated_at
                 FROM automations ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(AutomationRecord {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    description: r.get(2)?,
                    enabled: r.get::<_, i64>(3)? != 0,
                    source: r.get(4)?,
                    template_id: r.get(5)?,
                    trigger: parse_json_req(r.get(6)?, json!({})),
                    action: parse_json_req(r.get(7)?, json!({})),
                    target: parse_json_req(r.get(8)?, json!({})),
                    guards: parse_json_req(r.get(9)?, json!({})),
                    work_key: r.get(10)?,
                    created_by: r.get(11)?,
                    approved_autonomy: r.get(12)?,
                    created_at: r.get(13)?,
                    updated_at: r.get(14)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_scheduled_runs(&self, limit: usize) -> Result<Vec<AutomationRunRecord>, DbError> {
        let clamped = crate::validation::clamp_page_limit(limit) as i64;
        self.query_automation_runs("ORDER BY started_at DESC LIMIT ?1", [clamped])
    }

    pub fn list_scheduled_runs_filtered(
        &self,
        project_id: Option<&str>,
        automation_id: Option<&str>,
        status: Option<&str>,
        allowed_project_ids: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<AutomationRunRecord>, DbError> {
        let clamped = crate::validation::clamp_page_limit(limit) as i64;
        self.with_conn(|conn| {
            let mut clauses = Vec::new();
            let mut args: Vec<SqlValue> = Vec::new();
            if let Some(pid) = project_id {
                args.push(SqlValue::Text(pid.to_string()));
                clauses.push(format!("project_id = ?{}", args.len()));
            }
            if let Some(aid) = automation_id {
                args.push(SqlValue::Text(aid.to_string()));
                clauses.push(format!("automation_id = ?{}", args.len()));
            }
            if let Some(st) = status {
                args.push(SqlValue::Text(st.to_string()));
                clauses.push(format!("status = ?{}", args.len()));
            }
            if let Some(allowed) = allowed_projects_param(allowed_project_ids) {
                args.push(SqlValue::Text(allowed));
                clauses.push(automation_run_in_allowed_projects(args.len()));
            }
            args.push(SqlValue::Integer(clamped));
            let limit_param = args.len();
            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", clauses.join(" AND "))
            };
            let sql = format!(
                "SELECT id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, progress, skip_reason, session_id, issue_number, started_at, finished_at, error
                 FROM automation_runs{where_sql} ORDER BY started_at DESC LIMIT ?{limit_param}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok(AutomationRunRecord {
                    id: r.get(0)?,
                    automation_id: r.get(1)?,
                    project_id: r.get(2)?,
                    status: r.get(3)?,
                    triggered_by: r.get(4)?,
                    started_by: parse_started_by(r.get(5)?),
                    purpose: r.get(6)?,
                    work_key: r.get(7)?,
                    scope: parse_json_req(r.get(8)?, json!({})),
                    progress: parse_json_opt(r.get(9)?),
                    skip_reason: r.get(10)?,
                    session_id: r.get(11)?,
                    issue_number: r.get(12)?,
                    started_at: r.get(13)?,
                    finished_at: r.get(14)?,
                    error: parse_json_opt(r.get(15)?),
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn automation_run_project_ids(&self, run_id: &str) -> Result<Option<Vec<String>>, DbError> {
        self.with_conn(|conn| {
            let owners = conn
                .query_row(
                    &format!(
                        "SELECT (SELECT json_group_array(id) FROM ({AUTOMATION_RUN_PROJECTS_SQL}))
                         FROM automation_runs WHERE automation_runs.id = ?1"
                    ),
                    [run_id],
                    |r| r.get::<_, String>(0),
                )
                .optional()?;
            Ok(owners.map(|ids| serde_json::from_str(&ids).unwrap_or_default()))
        })
    }

    pub(crate) fn query_automation_runs(
        &self,
        clause: &'static str,
        args: impl rusqlite::Params,
    ) -> Result<Vec<AutomationRunRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, progress, skip_reason, session_id, issue_number, started_at, finished_at, error
                 FROM automation_runs {clause}"
            ))?;
            let rows = stmt.query_map(args, |r| {
                Ok(AutomationRunRecord {
                    id: r.get(0)?,
                    automation_id: r.get(1)?,
                    project_id: r.get(2)?,
                    status: r.get(3)?,
                    triggered_by: r.get(4)?,
                    started_by: parse_started_by(r.get(5)?),
                    purpose: r.get(6)?,
                    work_key: r.get(7)?,
                    scope: parse_json_req(r.get(8)?, json!({})),
                    progress: parse_json_opt(r.get(9)?),
                    skip_reason: r.get(10)?,
                    session_id: r.get(11)?,
                    issue_number: r.get(12)?,
                    started_at: r.get(13)?,
                    finished_at: r.get(14)?,
                    error: parse_json_opt(r.get(15)?),
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_artifacts(
        &self,
        session_id: Option<&str>,
        project_id: Option<&str>,
    ) -> Result<Vec<ArtifactRecord>, DbError> {
        self.with_conn(|conn| {
            let mut clauses = Vec::new();
            let mut args: Vec<SqlValue> = Vec::new();
            if let Some(sid) = session_id {
                args.push(SqlValue::Text(sid.to_string()));
                clauses.push(format!("session_id = ?{}", args.len()));
            }
            if let Some(pid) = project_id {
                args.push(SqlValue::Text(pid.to_string()));
                clauses.push(format!("project_id = ?{}", args.len()));
            }
            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!(" WHERE {}", clauses.join(" AND "))
            };
            let sql = format!(
                "SELECT id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at
                 FROM artifacts{where_sql} ORDER BY created_at DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_artifact)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn get_artifact(&self, id: &str) -> Result<ArtifactRecord, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT id, kind, name, media_type, path, size_bytes, sha256, project_id, session_id, thread_id, item_id, created_at
                 FROM artifacts WHERE id = ?1 LIMIT 1",
                [id],
                row_to_artifact,
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound {
                code: "artifact_not_found",
                message: format!("No artifact {id}"),
            })
        })
    }

    pub fn list_recorded_provider_sessions(
        &self,
        provider_id: &str,
        allowed_project_ids: Option<&[String]>,
        limit: usize,
    ) -> Result<Vec<RecordedProviderSession>, DbError> {
        let normalized = normalize_provider_id(provider_id);
        let max_rows = i64::try_from(limit.max(1)).unwrap_or(500);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(&format!(
                "SELECT id, title, resume_token, status
                 FROM sessions
                 WHERE LOWER(provider) = LOWER(?1)
                   AND resume_token IS NOT NULL
                   AND TRIM(resume_token) != ''
                   AND {}
                 ORDER BY created_at DESC
                 LIMIT ?2",
                in_allowed_projects("project_id", 3)
            ))?;
            let allowed = allowed_projects_param(allowed_project_ids);
            let rows = stmt.query_map(params![normalized, max_rows, allowed], |row| {
                Ok(RecordedProviderSession {
                    session_id: row.get(0)?,
                    title: row.get(1)?,
                    resume_token: row.get(2)?,
                    status: row.get(3)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn list_runners(&self) -> Result<Vec<RunnerRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, backend, is_home, runner_id, sandbox_ref, project_id, session_id, state, version, image_version, created_at, last_seen_at, last_error
                 FROM runners ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(RunnerRecord {
                    id: r.get(0)?,
                    backend: r.get(1)?,
                    is_home: r.get::<_, i64>(2)? != 0,
                    runner_id: r.get(3)?,
                    sandbox_ref: r.get(4)?,
                    project_id: r.get(5)?,
                    session_id: r.get(6)?,
                    state: r.get(7)?,
                    version: r.get(8)?,
                    image_version: r.get(9)?,
                    created_at: r.get(10)?,
                    last_seen_at: r.get(11)?,
                    last_error: r.get(12)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn activity_summary(&self) -> Result<ActivitySummary, DbError> {
        self.activity_summary_scoped(|_| true, |_| true)
    }

    pub fn activity_summary_scoped(
        &self,
        mut project_visible: impl FnMut(Option<&str>) -> bool,
        mut inbox_project_visible: impl FnMut(Option<&str>) -> bool,
    ) -> Result<ActivitySummary, DbError> {
        self.with_conn(|conn| {
            let mut starting = 0i64;
            let mut running = 0i64;
            let mut waiting = 0i64;
            let mut stmt = conn.prepare(
                "SELECT status, project_id FROM sessions \
                 WHERE archived_at IS NULL AND status IN ('starting', 'running', 'waiting')",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            for row in rows {
                let (status, project_id) = row?;
                if !project_visible(project_id.as_deref()) {
                    continue;
                }
                match status.as_str() {
                    "starting" => starting += 1,
                    "running" => running += 1,
                    "waiting" => waiting += 1,
                    _ => {}
                }
            }
            let mut inbox = 0i64;
            let mut inbox_stmt = conn.prepare(
                "SELECT inbox_items.project_id, \
                 (SELECT project_id FROM sessions WHERE sessions.id = inbox_items.session_id) \
                 FROM inbox_items WHERE status = 'open'",
            )?;
            let inbox_rows = inbox_stmt.query_map([], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                ))
            })?;
            for row in inbox_rows {
                let (project_id, session_project_id) = row?;
                let visible = inbox_project_visible(project_id.as_deref())
                    && (session_project_id
                        .as_deref()
                        .is_none_or(|sp| sp.trim().is_empty())
                        || inbox_project_visible(session_project_id.as_deref()));
                if visible {
                    inbox += 1;
                }
            }
            Ok(ActivitySummary {
                active: starting + running + waiting,
                running: starting + running,
                waiting,
                inbox,
            })
        })
    }

    pub fn search_transcripts(
        &self,
        query: &str,
        scope: crate::models::TranscriptSearchScope<'_>,
        limit: usize,
        cursor: Option<i64>,
    ) -> Result<TranscriptSearchResponse, DbError> {
        self.search_transcripts_scoped(query, scope, limit, cursor, |_| true)
    }

    pub fn search_transcripts_scoped(
        &self,
        query: &str,
        scope: crate::models::TranscriptSearchScope<'_>,
        limit: usize,
        cursor: Option<i64>,
        mut project_visible: impl FnMut(Option<&str>) -> bool,
    ) -> Result<TranscriptSearchResponse, DbError> {
        let q = query.trim().to_string();
        let clamped = crate::validation::clamp_page_limit(limit);
        let matcher = crate::validation::SearchQueryMatcher::new(&q);
        if matcher.is_empty() {
            return Ok(TranscriptSearchResponse {
                query: q,
                hits: Vec::new(),
                next_cursor: None,
            });
        }

        if cursor.is_some_and(|c| c <= 0) {
            return Ok(TranscriptSearchResponse {
                query: q,
                hits: Vec::new(),
                next_cursor: None,
            });
        }
        let (match_expr, prefer_trigram) = if matcher.has_literal_fallback() {
            (None, false)
        } else if let Some(tri) = af_desk_db_core::build_trigram_match_expr(matcher.terms()) {
            (Some(tri), true)
        } else {
            (
                af_desk_db_core::build_bigram_match_expr(matcher.terms()),
                false,
            )
        };
        let fallback_bigram_expr = if prefer_trigram {
            af_desk_db_core::build_bigram_match_expr(matcher.terms())
        } else {
            None
        };

        self.with_search_conn(|conn| {
            let mut base_clauses = vec![
                "TRIM(s.role) IN ('orchestrator', 'pm', 'agent', 'worker')".to_string(),
                "s.deleted_at IS NULL".to_string(),
            ];
            let mut base_args: Vec<SqlValue> = Vec::new();
            if scope.exclude_archived {
                base_clauses.push("s.archived_at IS NULL".to_string());
            }
            for (column, value) in [
                ("s.project_id", scope.project_id),
                ("i.session_id", scope.session_id),
                ("s.role", scope.role),
            ] {
                if let Some(value) = value {
                    base_args.push(SqlValue::Text(value.to_owned()));
                    base_clauses.push(format!("{column} = ?{}", base_args.len()));
                }
            }
            let mut meta_stmt = conn.prepare_cached(
                "SELECT json_extract(i.data, '$.toolKind'), i.created_at
                 FROM items i
                 WHERE i.rowid = ?1",
            )?;
            let mut hits = Vec::new();
            let mut owners = HashMap::new();
            let mut last_seen_id: Option<i64> = None;
            let mut has_more = false;
            let mut visit_row = |row: (
                i64,
                String,
                String,
                Option<String>,
                Option<String>,
                String,
                String,
                Option<String>,
                Option<String>,
            )|
             -> Result<bool, DbError> {
                let (rowid, sid, iid, indexed_text, raw_data, tid, kind, root, project_id) = row;
                if !project_visible(project_id.as_deref()) {
                    return Ok(false);
                }
                let text = match indexed_text {
                    Some(t) => t,
                    None => extract_item_search_text_from_raw(
                        &kind,
                        raw_data.as_deref().unwrap_or_default(),
                    ),
                };
                if !matcher.matches(&text) {
                    return Ok(false);
                }
                if hits.len() >= clamped {
                    has_more = true;
                    return Ok(true);
                }
                let (tool_kind, created_at): (Option<String>, String) =
                    meta_stmt.query_row(params![rowid], |r| Ok((r.get(0)?, r.get(1)?)))?;
                last_seen_id = Some(rowid);
                let snippet = build_search_snippet(&text, &q, 160);
                let anchor_item_id = if root.as_deref() == Some(&tid) {
                    iid.clone()
                } else {
                    if !owners.contains_key(&sid) {
                        let root_id = match root {
                            Some(root) => root,
                            None => list_threads_on_conn(conn, &sid)?
                                .into_iter()
                                .find(|t| t.parent_thread_id.is_none())
                                .map(|t| t.id)
                                .unwrap_or_default(),
                        };
                        owners.insert(sid.clone(), ThreadOwners::load(conn, &sid, &root_id)?);
                    }
                    owners[&sid]
                        .get(&tid)
                        .map_or_else(|| iid.clone(), |owner| owner.item.clone())
                };
                hits.push(TranscriptSearchHit {
                    session_id: sid,
                    thread_id: tid,
                    item_id: iid,
                    anchor_item_id,
                    kind,
                    tool_kind,
                    snippet,
                    created_at,
                });
                Ok(false)
            };

            let read_row = |r: &rusqlite::Row<'_>| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, Option<String>>(8)?,
                ))
            };

            let fetch_rowids_in_order = |rowids: &[i64],
                                         visit: &mut dyn FnMut(
                (
                    i64,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                ),
            )
                -> Result<bool, DbError>|
             -> Result<bool, DbError> {
                const FETCH_CHUNK: usize = 64;
                for chunk in rowids.chunks(FETCH_CHUNK) {
                    let mut clauses = base_clauses.clone();
                    let mut args = base_args.clone();
                    let mut placeholders = Vec::with_capacity(chunk.len());
                    for rid in chunk {
                        args.push(SqlValue::Integer(*rid));
                        placeholders.push(format!("?{}", args.len()));
                    }
                    clauses.push(format!("i.rowid IN ({})", placeholders.join(", ")));
                    let sql = format!(
                        "SELECT i.rowid, i.session_id, i.id, isrc.text,
                                CASE WHEN isrc.text IS NULL THEN i.data END,
                                i.thread_id, i.kind, s.root_thread_id, s.project_id
                         FROM items i
                         CROSS JOIN sessions s ON s.id = i.session_id
                         LEFT JOIN item_search isrc
                           ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                         WHERE {}
                         ORDER BY i.rowid DESC",
                        clauses.join(" AND ")
                    );
                    let mut stmt = conn.prepare(&sql)?;
                    let rows = stmt.query_map(params_from_iter(args), read_row)?;
                    for row in rows {
                        if visit(row?)? {
                            return Ok(true);
                        }
                    }
                }
                Ok(false)
            };

            let run_scan = |lower_exclusive: Option<i64>,
                            upper_inclusive: Option<i64>,
                            visit: &mut dyn FnMut(
                (
                    i64,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                ),
            ) -> Result<bool, DbError>|
             -> Result<bool, DbError> {
                let mut clauses = base_clauses.clone();
                let mut args = base_args.clone();
                if let Some(upper) = upper_inclusive {
                    args.push(SqlValue::Integer(upper));
                    clauses.push(format!("i.rowid <= ?{}", args.len()));
                }
                if let Some(lower) = lower_exclusive {
                    args.push(SqlValue::Integer(lower));
                    clauses.push(format!("i.rowid > ?{}", args.len()));
                }
                if scope.session_id.is_none() && scope.project_id.is_some() {
                    let id_sql = format!(
                        "SELECT i.rowid
                         FROM items i
                         JOIN sessions s ON s.id = i.session_id
                         WHERE {}
                         ORDER BY i.rowid DESC",
                        clauses.join(" AND ")
                    );
                    let mut id_stmt = conn.prepare(&id_sql)?;
                    let rowids: Vec<i64> = id_stmt
                        .query_map(params_from_iter(args), |r| r.get(0))?
                        .collect::<Result<Vec<_>, _>>()?;
                    drop(id_stmt);
                    return fetch_rowids_in_order(&rowids, visit);
                }
                let sql = format!(
                    "SELECT i.rowid, i.session_id, i.id, isrc.text,
                            CASE WHEN isrc.text IS NULL THEN i.data END,
                            i.thread_id, i.kind, s.root_thread_id, s.project_id
                     FROM items i
                     JOIN sessions s ON s.id = i.session_id
                     LEFT JOIN item_search isrc
                       ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                     WHERE {}
                     ORDER BY i.rowid DESC",
                    clauses.join(" AND ")
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), read_row)?;
                for row in rows {
                    if visit(row?)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            };

            let narrowed_scope = scope.session_id.is_some()
                || scope.project_id.is_some()
                || scope.role.is_some()
                || scope.restricted_scope;

            let use_trigram = prefer_trigram && af_desk_db_core::has_trigram_index_on_conn(conn)?;
            let effective_expr = if use_trigram {
                match_expr.as_deref()
            } else if prefer_trigram {
                fallback_bigram_expr.as_deref()
            } else {
                match_expr.as_deref()
            };
            let fts_table = if use_trigram {
                "item_search_trigram_fts"
            } else {
                "item_search_bigram_fts"
            };

            let run_fts = |expr: &str,
                           lower_exclusive: Option<i64>,
                           upper_inclusive: Option<i64>,
                           visit: &mut dyn FnMut(
                (
                    i64,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                    String,
                    String,
                    Option<String>,
                    Option<String>,
                ),
            ) -> Result<bool, DbError>|
             -> Result<bool, DbError> {
                let min_inv_exc = upper_inclusive
                    .map(|u| u.saturating_add(1))
                    .and_then(af_desk_db_core::to_inverted_search_rowid);
                let max_inv_exc =
                    lower_exclusive.and_then(af_desk_db_core::to_inverted_search_rowid);
                if narrowed_scope {
                    let probe_cap = af_desk_db_core::ITEM_SEARCH_SCOPED_FTS_PROBE_LIMIT;
                    let probe_limit = probe_cap + 1;
                    let max_batches = if scope.session_id.is_none() && scope.project_id.is_some() {
                        4
                    } else {
                        1
                    };
                    let mut batch_min_inv_exc = min_inv_exc;
                    for batch in 0..max_batches {
                        let mut p_clauses = vec![format!("{fts_table} MATCH ?1")];
                        let mut p_args: Vec<SqlValue> = vec![SqlValue::Text(expr.to_owned())];
                        if let Some(min_exc) = batch_min_inv_exc {
                            p_args.push(SqlValue::Integer(min_exc));
                            p_clauses.push(format!("f.rowid > ?{}", p_args.len()));
                        }
                        if let Some(max_exc) = max_inv_exc {
                            p_args.push(SqlValue::Integer(max_exc));
                            p_clauses.push(format!("f.rowid < ?{}", p_args.len()));
                        }
                        p_args.push(SqlValue::Integer(probe_limit as i64));
                        let p_sql = format!(
                            "SELECT f.rowid FROM {fts_table} f
                             WHERE {}
                             ORDER BY f.rowid ASC
                             LIMIT ?{}",
                            p_clauses.join(" AND "),
                            p_args.len()
                        );
                        let mut p_stmt = conn.prepare(&p_sql)?;
                        let inv_ids: Vec<i64> = p_stmt
                            .query_map(params_from_iter(p_args), |r| r.get(0))?
                            .collect::<Result<Vec<_>, _>>()?;
                        drop(p_stmt);
                        if inv_ids.is_empty() {
                            return Ok(false);
                        }
                        let overflowed = inv_ids.len() >= probe_limit;
                        let check_count = inv_ids.len().min(probe_cap);
                        let item_rowids: Vec<i64> = inv_ids[..check_count]
                            .iter()
                            .map(|inv_id| af_desk_db_core::MAX_SEARCH_ROWID - *inv_id)
                            .collect();
                        let stopped = fetch_rowids_in_order(&item_rowids, visit)?;
                        if stopped || !overflowed {
                            return Ok(stopped);
                        }
                        let oldest_checked = item_rowids[item_rowids.len() - 1];
                        let tail_upper = oldest_checked.saturating_sub(1);
                        if lower_exclusive.is_some_and(|l| tail_upper <= l) || tail_upper <= 0 {
                            return Ok(false);
                        }
                        if batch + 1 == max_batches {
                            return run_scan(lower_exclusive, Some(tail_upper), visit);
                        }
                        batch_min_inv_exc = Some(inv_ids[check_count - 1]);
                    }
                    return Ok(false);
                }
                let mut clauses = base_clauses.clone();
                let mut args = base_args.clone();
                args.push(SqlValue::Integer(af_desk_db_core::MAX_SEARCH_ROWID));
                let inv_idx = args.len();
                args.push(SqlValue::Text(expr.to_owned()));
                clauses.push(format!("{fts_table} MATCH ?{}", args.len()));
                if let Some(min_exc) = min_inv_exc {
                    args.push(SqlValue::Integer(min_exc));
                    clauses.push(format!("f.rowid > ?{}", args.len()));
                }
                if let Some(max_exc) = max_inv_exc {
                    args.push(SqlValue::Integer(max_exc));
                    clauses.push(format!("f.rowid < ?{}", args.len()));
                }
                let sql = format!(
                    "SELECT i.rowid, i.session_id, i.id, isrc.text,
                            CASE WHEN isrc.text IS NULL THEN i.data END,
                            i.thread_id, i.kind, s.root_thread_id, s.project_id
                     FROM {fts_table} f
                     JOIN items i ON i.rowid = (?{inv_idx} - f.rowid)
                     JOIN sessions s ON s.id = i.session_id
                     LEFT JOIN item_search isrc
                       ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                     WHERE {}
                     ORDER BY f.rowid ASC",
                    clauses.join(" AND ")
                );
                let mut stmt = conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), read_row)?;
                for row in rows {
                    if visit(row?)? {
                        return Ok(true);
                    }
                }
                Ok(false)
            };

            let state = af_desk_db_core::read_bigram_backfill_state_on_conn(conn)?;
            match (effective_expr, state) {
                (Some(expr), Some(st)) if st.done => {
                    let upper = cursor.map(|c| c.saturating_sub(1));
                    let _ = run_fts(expr, None, upper, &mut visit_row)?;
                }
                (Some(expr), Some(st)) => {
                    let mut stopped = false;
                    let upper = cursor.map(|c| c.saturating_sub(1));
                    if upper.is_none_or(|u| u > st.unindexed_upper_rowid) {
                        let lower =
                            (st.unindexed_upper_rowid > 0).then_some(st.unindexed_upper_rowid);
                        stopped = run_fts(expr, lower, upper, &mut visit_row)?;
                    }
                    if !stopped && st.unindexed_upper_rowid > 0 {
                        let tail_upper = match upper {
                            Some(u) => st.unindexed_upper_rowid.min(u),
                            None => st.unindexed_upper_rowid,
                        };
                        if tail_upper > 0 {
                            let _ = run_scan(None, Some(tail_upper), &mut visit_row)?;
                        }
                    }
                }
                _ => {
                    let upper = cursor.map(|c| c.saturating_sub(1));
                    let _ = run_scan(None, upper, &mut visit_row)?;
                }
            }

            let next_cursor = if has_more {
                last_seen_id.map(|id| id.to_string())
            } else {
                None
            };
            Ok(TranscriptSearchResponse {
                query: q,
                hits,
                next_cursor,
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn usage_report(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
    ) -> Result<UsageReportResponse, DbError> {
        self.usage_report_with_tz(from, to, project_id, 0)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn usage_report_with_tz(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<UsageReportResponse, DbError> {
        self.usage_report_with_filters(
            from,
            to,
            tz_offset_minutes,
            UsageReportFilters {
                project_id,
                ..Default::default()
            },
        )
    }

    pub fn usage_report_with_filters(
        &self,
        from: &str,
        to: &str,
        tz_offset_minutes: i32,
        filters: UsageReportFilters<'_>,
    ) -> Result<UsageReportResponse, DbError> {
        let range = resolve_usage_date_range(from, to, tz_offset_minutes)?;
        let (from_date, to_date) = resolve_report_calendar_bounds(from, to, &range);
        let days = enumerate_report_days(from_date, to_date);
        let day_index: HashMap<String, usize> = days
            .iter()
            .enumerate()
            .map(|(idx, day)| (day.clone(), idx))
            .collect();
        let timezone = resolve_usage_timezone(self.data_dir(), tz_offset_minutes);
        let overrides = load_price_overrides(self.data_dir());
        let effective_filters = UsageReportFilters {
            project_id: filters.project_id.map(str::trim).filter(|s| !s.is_empty()),
            allowed_project_ids: filters.allowed_project_ids,
            provider: filters.provider.map(str::trim).filter(|s| !s.is_empty()),
            account_id: filters.account_id.map(str::trim).filter(|s| !s.is_empty()),
            model: filters.model.map(str::trim).filter(|s| !s.is_empty()),
            role: parse_usage_role_filter(filters.role),
            source: parse_usage_source_filter(filters.source),
        };

        self.with_search_conn(|conn| {
            let rows = load_ledger_report_rows(conn, &range, &effective_filters)?;

            let mut project_names = HashMap::new();
            {
                let mut pstmt = conn.prepare("SELECT id, name FROM projects")?;
                let prows = pstmt
                    .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
                for pr in prows {
                    let (id, name) = pr?;
                    project_names.insert(id, name);
                }
            }
            project_names
                .entry("unassigned".to_string())
                .or_insert_with(|| "홈 · 봇".to_string());

            let ProviderAccountMetadata {
                mut billing,
                labels: account_labels,
                scopes: account_scopes,
                ..
            } = load_provider_account_metadata(conn)?;

            let mut totals = empty_totals();
            let mut total_sessions: HashSet<String> = HashSet::new();
            let mut day_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut provider_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut account_map: BTreeMap<
                (String, String),
                (TokenCountsSummary, HashSet<String>, &'static str),
            > = BTreeMap::new();
            let mut account_day_map: BTreeMap<
                (String, String, String),
                (TokenCountsSummary, HashSet<String>, &'static str),
            > = BTreeMap::new();
            let mut model_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut project_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut initiator_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();

            let day_len = days.len();
            let mut series_provider: HashMap<String, SeriesAccumulator> = HashMap::new();
            let mut series_account: HashMap<String, SeriesAccumulator> = HashMap::new();
            let mut series_model: HashMap<String, SeriesAccumulator> = HashMap::new();
            let mut series_project: HashMap<String, SeriesAccumulator> = HashMap::new();
            let mut series_role: HashMap<String, SeriesAccumulator> = HashMap::new();
            let mut series_source: HashMap<String, SeriesAccumulator> = HashMap::new();

            let mut session_acc: HashMap<String, SessionRowAccumulator> = HashMap::new();
            let mut manual_acc = CostBucketAcc::default();
            let mut automation_total_acc = CostBucketAcc::default();
            let mut factory_acc = CostBucketAcc::default();
            let mut automation_acc: HashMap<String, (CostBucketAcc, HashSet<String>)> =
                HashMap::new();

            for row in rows {
                let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
                    continue;
                };
                if !range.contains(dt_utc) {
                    continue;
                }
                let norm_provider = normalize_usage_provider_id(&row.provider);
                let raw_account_trimmed = row.account_id.trim();
                let registered_exact = account_scopes
                    .get(raw_account_trimmed)
                    .is_some_and(|scope| scope.provider == norm_provider);
                let norm_account_id =
                    resolve_usage_account_id(&norm_provider, &row.account_id, registered_exact);
                let registered_match = account_scopes
                    .get(&norm_account_id)
                    .is_some_and(|scope| scope.provider == norm_provider);
                let account_source =
                    usage_account_source(&norm_provider, &norm_account_id, registered_match);
                let account_label = registered_match
                    .then(|| account_labels.get(&norm_account_id).map(String::as_str))
                    .flatten()
                    .unwrap_or(&norm_account_id);
                let account_key = format!("{norm_provider}:{norm_account_id}");
                let norm_role = normalize_usage_role(&row.role);
                let norm_source = normalize_usage_source(&row.source, row.automation_id.as_deref());
                if let Some(want_account) = effective_filters.account_id {
                    let want_norm = resolve_usage_account_id(
                        &norm_provider,
                        want_account,
                        account_scopes
                            .get(want_account)
                            .is_some_and(|scope| scope.provider == norm_provider),
                    );
                    if norm_account_id != want_norm {
                        continue;
                    }
                }
                if !row_matches_filters(
                    &row,
                    &norm_provider,
                    norm_role,
                    norm_source,
                    &UsageReportFilters {
                        account_id: None,
                        ..effective_filters
                    },
                ) {
                    continue;
                }
                let inp =
                    uncached_ledger_input(&row.provider, row.input_tokens, row.cache_write_tokens);
                let day = dt_utc
                    .with_timezone(&range.offset)
                    .format("%Y-%m-%d")
                    .to_string();
                let (turn_cost, cost_source) = resolve_turn_cost_details(
                    &TurnCostInput {
                        provider: &row.provider,
                        model: &row.model,
                        input_tokens: inp,
                        output_tokens: row.output_tokens,
                        cache_read_tokens: row.cache_read_tokens,
                        cache_write_tokens: row.cache_write_tokens,
                        cache_write_5m_tokens: row.cache_write_5m_tokens,
                        cache_write_1h_tokens: row.cache_write_1h_tokens,
                        reasoning_tokens: row.reasoning_tokens,
                        reported_cost_usd: row.reported_cost_usd,
                    },
                    &overrides,
                );
                let sample = UsageSample {
                    provider: &row.provider,
                    inp,
                    outp: row.output_tokens,
                    cr: row.cache_read_tokens,
                    cw: row.cache_write_tokens,
                    reas: row.reasoning_tokens,
                    tokens_observed: row.tokens_observed,
                    cost: turn_cost,
                    cost_source,
                };
                let row_tokens = sample_total_tokens(&sample);
                let known_cost = turn_cost.unwrap_or_default();
                let est_cost = if cost_source == "estimated" {
                    known_cost
                } else {
                    0.0
                };
                let d_idx = day_index.get(&day).copied();

                add_usage(&mut totals, &sample);
                total_sessions.insert(row.session_id.clone());

                add_bucket_usage(
                    day_map
                        .entry(day.clone())
                        .or_insert_with(|| (empty_totals(), HashSet::new())),
                    &sample,
                    &row.session_id,
                );
                add_bucket_usage(
                    model_map
                        .entry(row.model.clone())
                        .or_insert_with(|| (empty_totals(), HashSet::new())),
                    &sample,
                    &row.session_id,
                );
                let clean_pid = row
                    .project_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let proj_key = clean_pid
                    .clone()
                    .unwrap_or_else(|| "unassigned".to_string());
                add_bucket_usage(
                    project_map
                        .entry(proj_key.clone())
                        .or_insert_with(|| (empty_totals(), HashSet::new())),
                    &sample,
                    &row.session_id,
                );
                add_bucket_usage(
                    provider_map
                        .entry(norm_provider.clone())
                        .or_insert_with(|| (empty_totals(), HashSet::new())),
                    &sample,
                    &row.session_id,
                );
                {
                    let acc_entry = account_map
                        .entry((norm_provider.clone(), norm_account_id.clone()))
                        .or_insert_with(|| (empty_totals(), HashSet::new(), account_source));
                    add_usage(&mut acc_entry.0, &sample);
                    acc_entry.1.insert(row.session_id.clone());
                    let acc_day_entry = account_day_map
                        .entry((day, norm_provider.clone(), norm_account_id.clone()))
                        .or_insert_with(|| (empty_totals(), HashSet::new(), account_source));
                    add_usage(&mut acc_day_entry.0, &sample);
                    acc_day_entry.1.insert(row.session_id.clone());
                }
                add_bucket_usage(
                    initiator_map
                        .entry(
                            crate::write_usage::UsageInitiatorKind::parse(&row.initiator_kind)
                                .as_str()
                                .to_string(),
                        )
                        .or_insert_with(|| (empty_totals(), HashSet::new())),
                    &sample,
                    &row.session_id,
                );

                billing
                    .entry(norm_provider.clone())
                    .or_insert_with(|| "unknown".to_string());

                let series_input = SeriesSampleInput {
                    cost_usd: known_cost,
                    estimated_cost_usd: est_cost,
                    unpriced: turn_cost.is_none(),
                    cost_source,
                    tokens: row_tokens,
                    tokens_observed: row.tokens_observed,
                    session_id: &row.session_id,
                    day_idx: d_idx,
                    day_len,
                };
                record_series_sample(
                    &mut series_provider,
                    &norm_provider,
                    usage_provider_label(&norm_provider),
                    &series_input,
                );
                record_series_sample_with_meta(
                    &mut series_account,
                    &account_key,
                    account_label,
                    Some(&norm_provider),
                    Some(&norm_account_id),
                    Some(account_source),
                    &series_input,
                );
                record_series_sample(&mut series_model, &row.model, &row.model, &series_input);
                let proj_label = project_names
                    .get(&proj_key)
                    .map(String::as_str)
                    .unwrap_or(&proj_key);
                record_series_sample(&mut series_project, &proj_key, proj_label, &series_input);
                record_series_sample(
                    &mut series_role,
                    norm_role,
                    usage_role_label(norm_role),
                    &series_input,
                );
                record_series_sample(
                    &mut series_source,
                    norm_source,
                    usage_source_label(norm_source),
                    &series_input,
                );

                match norm_source {
                    "automation" => {
                        automation_total_acc.record(turn_cost, cost_source);
                        if let Some(aid) = row
                            .automation_id
                            .as_deref()
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            let entry = automation_acc
                                .entry(aid.to_string())
                                .or_insert_with(|| (CostBucketAcc::default(), HashSet::new()));
                            entry.0.record(turn_cost, cost_source);
                            entry.1.insert(row.session_id.clone());
                        }
                    }
                    "factory" => factory_acc.record(turn_cost, cost_source),
                    _ => manual_acc.record(turn_cost, cost_source),
                }

                let is_utility = norm_source == "utility";
                let sess = session_acc
                    .entry(row.session_id.clone())
                    .or_insert_with(|| SessionRowAccumulator {
                        project_id: clean_pid.clone(),
                        provider: norm_provider.clone(),
                        account_id: norm_account_id.clone(),
                        model: row.model.clone(),
                        role: norm_role.to_string(),
                        source: norm_source.to_string(),
                        cost_usd: 0.0,
                        has_estimated: false,
                        has_reported: false,
                        unpriced_turns: 0,
                        tokens: 0,
                        unknown_token_turns: 0,
                        turns: 0,
                        last_at: dt_utc,
                    });
                sess.cost_usd += known_cost;
                if turn_cost.is_none() {
                    sess.unpriced_turns += 1;
                } else if cost_source == "estimated" {
                    sess.has_estimated = true;
                } else if cost_source == "reported" {
                    sess.has_reported = true;
                }
                sess.tokens += row_tokens;
                sess.unknown_token_turns += i64::from(!row.tokens_observed);
                sess.turns += 1;
                let replace_meta = if !is_utility {
                    sess.source == "utility" || dt_utc >= sess.last_at
                } else {
                    sess.source == "utility" && dt_utc >= sess.last_at
                };
                if replace_meta {
                    sess.last_at = dt_utc;
                    sess.model = row.model.clone();
                    sess.provider = norm_provider;
                    sess.account_id = norm_account_id;
                    if !is_utility {
                        sess.role = norm_role.to_string();
                        sess.source = norm_source.to_string();
                        if clean_pid.is_some() {
                            sess.project_id = clean_pid;
                        }
                    }
                }
            }

            finalize_summary(&mut totals, total_sessions.len());
            let by_day = map_session_buckets(day_map, None);
            let provider_names: HashMap<String, String> = provider_map
                .keys()
                .map(|id| (id.clone(), usage_provider_label(id).to_string()))
                .collect();
            let by_provider = map_session_buckets(provider_map, Some(&provider_names));
            let resolve_account_label = |provider: &str, account_id: &str| {
                account_scopes
                    .get(account_id)
                    .is_some_and(|scope| scope.provider == provider)
                    .then(|| account_labels.get(account_id).cloned())
                    .flatten()
                    .unwrap_or_else(|| account_id.to_string())
            };
            let by_account: Vec<UsageAccountBucket> = account_map
                .into_iter()
                .map(
                    |((provider, account_id), (mut acc_totals, sessions, account_source))| {
                        finalize_summary(&mut acc_totals, sessions.len());
                        let label = resolve_account_label(&provider, &account_id);
                        UsageAccountBucket {
                            key: format!("{provider}:{account_id}"),
                            host_id: None,
                            provider,
                            account_id,
                            label,
                            account_source: Some(account_source.to_string()),
                            totals: acc_totals,
                        }
                    },
                )
                .collect();
            let daily_by_account: Vec<UsageDailyAccountRow> = account_day_map
                .into_iter()
                .map(
                    |((date, provider, account_id), (mut acc_totals, sessions, account_source))| {
                        finalize_summary(&mut acc_totals, sessions.len());
                        let label = resolve_account_label(&provider, &account_id);
                        UsageDailyAccountRow {
                            date,
                            host_id: None,
                            provider,
                            account_id,
                            label,
                            account_source: Some(account_source.to_string()),
                            totals: acc_totals,
                        }
                    },
                )
                .collect();
            let by_model = map_session_buckets(model_map, None);
            let by_project = map_session_buckets(project_map, Some(&project_names));
            let by_initiator_kind = map_session_buckets(initiator_map, None);

            let previous_totals = compute_previous_totals(
                conn,
                from_date,
                to_date,
                tz_offset_minutes,
                &effective_filters,
                &overrides,
            )?;

            let mut series = BTreeMap::new();
            series.insert("provider".to_string(), finalize_series(series_provider));
            series.insert("model".to_string(), finalize_series(series_model));
            series.insert("project".to_string(), finalize_series(series_project));
            series.insert("role".to_string(), finalize_series(series_role));
            series.insert("source".to_string(), finalize_series(series_source));
            let account_series = finalize_series(series_account);

            let session_meta = load_session_report_metadata(conn)?;
            let mut merged_prs = 0i64;
            let mut merged_pr_cost_usd = 0.0f64;
            let mut merged_pr_turns = 0i64;
            let mut merged_pr_unpriced_turns = 0i64;
            let mut top_sessions: Vec<UsageSessionRowRecord> = session_acc
                .into_iter()
                .map(|(session_id, acc)| {
                    let meta = session_meta.get(&session_id);
                    let title = meta
                        .and_then(|m| m.title.clone())
                        .unwrap_or_else(|| session_id.clone());
                    let pr = meta.and_then(|m| m.pr.clone());
                    if pr
                        .as_ref()
                        .and_then(|v| v.get("state"))
                        .and_then(Value::as_str)
                        == Some("merged")
                    {
                        merged_prs += 1;
                        merged_pr_cost_usd += acc.cost_usd;
                        merged_pr_turns += acc.turns;
                        merged_pr_unpriced_turns += acc.unpriced_turns;
                    }
                    let project_name = acc
                        .project_id
                        .as_deref()
                        .and_then(|pid| project_names.get(pid).cloned());
                    let (resolved_cost_usd, cost_status) = classify_cost_state(
                        acc.turns,
                        acc.unpriced_turns,
                        acc.has_estimated,
                        acc.cost_usd,
                    );
                    UsageSessionRowRecord {
                        session_id,
                        title,
                        project_id: acc.project_id,
                        project_name,
                        provider: acc.provider,
                        account_id: Some(acc.account_id),
                        model: acc.model,
                        role: acc.role,
                        source: acc.source,
                        cost_usd: round_usd(acc.cost_usd),
                        resolved_cost_usd,
                        cost_status,
                        unpriced_turns: acc.unpriced_turns,
                        estimated: acc.has_estimated && !acc.has_reported,
                        tokens: acc.tokens.max(0),
                        unknown_token_turns: acc.unknown_token_turns,
                        turns: acc.turns.max(0),
                        last_at: acc
                            .last_at
                            .to_rfc3339_opts(chrono::SecondsFormat::Millis, true),
                        pr,
                    }
                })
                .collect();
            top_sessions.sort_by(|a, b| {
                b.cost_usd
                    .total_cmp(&a.cost_usd)
                    .then_with(|| a.session_id.cmp(&b.session_id))
            });
            top_sessions.truncate(20);

            let automation_names = load_automation_names(conn)?;
            let mut by_automation: Vec<AutomationSpendRecord> = automation_acc
                .into_iter()
                .map(|(automation_id, (acc, sessions))| {
                    let name = automation_names
                        .get(&automation_id)
                        .cloned()
                        .unwrap_or_else(|| automation_id.clone());
                    let (resolved_cost_usd, cost_status) = acc.classify();
                    AutomationSpendRecord {
                        automation_id,
                        name,
                        cost_usd: round_usd(acc.known_cost_usd),
                        resolved_cost_usd,
                        cost_status,
                        unpriced_turns: acc.unpriced_turns,
                        sessions: sessions.len() as i64,
                    }
                })
                .collect();
            by_automation.sort_by(|a, b| {
                b.cost_usd
                    .total_cmp(&a.cost_usd)
                    .then_with(|| a.automation_id.cmp(&b.automation_id))
            });

            let per_session_usd =
                if totals.sessions > 0 && totals.turns > 0 && totals.unpriced_turns == 0 {
                    Some(round_usd(totals.cost_usd / totals.sessions as f64))
                } else {
                    None
                };
            let per_merged_pr_usd =
                if merged_prs > 0 && merged_pr_turns > 0 && merged_pr_unpriced_turns == 0 {
                    Some(round_usd(merged_pr_cost_usd / merged_prs as f64))
                } else {
                    None
                };

            let (manual_resolved_cost_usd, _) = manual_acc.classify();
            let (automation_resolved_cost_usd, _) = automation_total_acc.classify();
            let (factory_resolved_cost_usd, _) = factory_acc.classify();

            let query = UsageQueryEcho {
                from: from_date.format("%Y-%m-%d").to_string(),
                to: to_date.format("%Y-%m-%d").to_string(),
                host_id: None,
                project_id: effective_filters.project_id.map(ToString::to_string),
                provider: effective_filters.provider.map(normalize_usage_provider_id),
                account_id: effective_filters.account_id.map(ToString::to_string),
                model: effective_filters.model.map(ToString::to_string),
                role: effective_filters.role.map(ToString::to_string),
                source: effective_filters.source.map(ToString::to_string),
            };

            Ok(UsageReportResponse {
                from: from.to_string(),
                to: to.to_string(),
                host_id: None,
                query,
                timezone,
                days,
                totals: totals.clone(),
                previous_totals,
                series,
                account_series,
                top_sessions,
                automations: UsageAutomationsSummary {
                    manual_cost_usd: round_usd(manual_acc.known_cost_usd),
                    manual_resolved_cost_usd,
                    manual_unpriced_turns: manual_acc.unpriced_turns,
                    automation_cost_usd: round_usd(automation_total_acc.known_cost_usd),
                    automation_resolved_cost_usd,
                    automation_unpriced_turns: automation_total_acc.unpriced_turns,
                    factory_cost_usd: round_usd(factory_acc.known_cost_usd),
                    factory_resolved_cost_usd,
                    factory_unpriced_turns: factory_acc.unpriced_turns,
                    by_automation,
                },
                averages: UsageAveragesSummary {
                    per_session_usd,
                    per_merged_pr_usd,
                    merged_prs,
                    unpriced_turns: totals.unpriced_turns,
                    cost_status: totals.cost_status,
                },
                billing,
                by_day,
                by_provider,
                by_account,
                daily_by_account,
                by_model,
                by_project,
                by_initiator_kind,
            })
        })
    }

    #[cfg(test)]
    fn usage_af_run_breakdown_with_tz(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<AfRunUsageBreakdown, DbError> {
        self.usage_af_run_breakdown_with_filters(
            from,
            to,
            tz_offset_minutes,
            UsageReportFilters {
                project_id,
                ..Default::default()
            },
        )
    }

    pub fn usage_af_run_breakdown_with_filters(
        &self,
        from: &str,
        to: &str,
        tz_offset_minutes: i32,
        filters: UsageReportFilters<'_>,
    ) -> Result<AfRunUsageBreakdown, DbError> {
        struct AfRunLedgerRow {
            session_id: String,
            provider: String,
            account_id: String,
            model: String,
            project_id: Option<String>,
            role: String,
            source: String,
            automation_id: Option<String>,
            input_tokens: i64,
            output_tokens: i64,
            cache_read_tokens: i64,
            cache_write_tokens: i64,
            reasoning_tokens: i64,
            reported_cost_usd: Option<f64>,
            ts: String,
            cache_write_5m_tokens: i64,
            cache_write_1h_tokens: i64,
            af_run: String,
            af_task: Option<String>,
            tokens_observed: bool,
        }
        struct AfRunAcc {
            totals: TokenCountsSummary,
            sessions: HashSet<String>,
            tasks: BTreeSet<String>,
        }
        struct AfTaskAcc {
            totals: TokenCountsSummary,
            sessions: HashSet<String>,
        }

        let range = resolve_usage_date_range(from, to, tz_offset_minutes)?;
        let overrides = load_price_overrides(self.data_dir());
        let effective_filters = UsageReportFilters {
            project_id: filters.project_id.map(str::trim).filter(|s| !s.is_empty()),
            allowed_project_ids: filters.allowed_project_ids,
            provider: filters.provider.map(str::trim).filter(|s| !s.is_empty()),
            account_id: filters.account_id.map(str::trim).filter(|s| !s.is_empty()),
            model: filters.model.map(str::trim).filter(|s| !s.is_empty()),
            role: parse_usage_role_filter(filters.role),
            source: parse_usage_source_filter(filters.source),
        };
        let projection_map = self
            .data_dir()
            .map(|dir| {
                crate::projection::ProjectionReader::for_data_dir(dir).read_run_completion_map()
            })
            .unwrap_or_default();

        self.with_search_conn(|conn| {
            let mut project_names = HashMap::new();
            let mut project_paths = HashMap::new();
            {
                let mut pstmt = conn.prepare("SELECT id, name, path FROM projects")?;
                let prows = pstmt.query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                    ))
                })?;
                for pr in prows {
                    let (id, name, path) = pr?;
                    project_names.insert(id.clone(), name);
                    project_paths.insert(id, path);
                }
            }

            let (where_sql, args) =
                build_af_run_usage_where(
                    &range,
                    effective_filters.project_id,
                    effective_filters.allowed_project_ids,
                );
            let sql = format!(
                "SELECT u.session_id, u.provider, COALESCE(u.account_id, ''), u.model, COALESCE(NULLIF(TRIM(u.project_id), ''), NULLIF(TRIM(s.project_id), '')), u.role, u.source, u.automation_id, u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.reasoning_tokens, u.reported_cost_usd, u.ts, u.cache_write_5m_tokens, u.cache_write_1h_tokens, {AF_RUN_SQL_EXPR}, {AF_TASK_SQL_EXPR}, COALESCE(u.tokens_observed, 1)
                 FROM usage_ledger u
                 INNER JOIN sessions s ON s.id = u.session_id
                 {where_sql}
                 ORDER BY u.ts ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok(AfRunLedgerRow {
                    session_id: r.get(0)?,
                    provider: r.get(1)?,
                    account_id: r.get(2)?,
                    model: r.get(3)?,
                    project_id: r.get(4)?,
                    role: r.get(5)?,
                    source: r.get(6)?,
                    automation_id: r.get(7)?,
                    input_tokens: r.get(8)?,
                    output_tokens: r.get(9)?,
                    cache_read_tokens: r.get(10)?,
                    cache_write_tokens: r.get(11)?,
                    reasoning_tokens: r.get(12)?,
                    reported_cost_usd: r.get(13)?,
                    ts: r.get(14)?,
                    cache_write_5m_tokens: r.get(15)?,
                    cache_write_1h_tokens: r.get(16)?,
                    af_run: r.get(17)?,
                    af_task: r.get(18)?,
                    tokens_observed: r.get::<_, i64>(19)? != 0,
                })
            })?;

            let mut run_map: BTreeMap<(Option<String>, String), AfRunAcc> = BTreeMap::new();
            let mut task_map: BTreeMap<(Option<String>, String, String), AfTaskAcc> =
                BTreeMap::new();
            let mut summary_totals = empty_totals();
            let mut summary_sessions: HashSet<String> = HashSet::new();

            for row in rows {
                let row = row?;
                let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
                    continue;
                };
                if !range.contains(dt_utc) {
                    continue;
                }
                let norm_provider = normalize_usage_provider_id(&row.provider);
                let norm_role = normalize_usage_role(&row.role);
                let norm_source = normalize_usage_source(&row.source, row.automation_id.as_deref());
                if !usage_row_matches_filters_with_account(
                    &row.model,
                    &norm_provider,
                    &row.account_id,
                    norm_role,
                    norm_source,
                    &effective_filters,
                ) {
                    continue;
                }
                let inp =
                    uncached_ledger_input(&row.provider, row.input_tokens, row.cache_write_tokens);
                let (turn_cost, cost_source) = resolve_turn_cost_details(
                    &TurnCostInput {
                        provider: &row.provider,
                        model: &row.model,
                        input_tokens: inp,
                        output_tokens: row.output_tokens,
                        cache_read_tokens: row.cache_read_tokens,
                        cache_write_tokens: row.cache_write_tokens,
                        cache_write_5m_tokens: row.cache_write_5m_tokens,
                        cache_write_1h_tokens: row.cache_write_1h_tokens,
                        reasoning_tokens: row.reasoning_tokens,
                        reported_cost_usd: row.reported_cost_usd,
                    },
                    &overrides,
                );
                let sample = UsageSample {
                    provider: &row.provider,
                    inp,
                    outp: row.output_tokens,
                    cr: row.cache_read_tokens,
                    cw: row.cache_write_tokens,
                    reas: row.reasoning_tokens,
                    tokens_observed: row.tokens_observed,
                    cost: turn_cost,
                    cost_source,
                };

                add_usage(&mut summary_totals, &sample);
                summary_sessions.insert(row.session_id.clone());

                let run_key = (row.project_id.clone(), row.af_run.clone());
                let run_entry = run_map.entry(run_key).or_insert_with(|| AfRunAcc {
                    totals: empty_totals(),
                    sessions: HashSet::new(),
                    tasks: BTreeSet::new(),
                });
                add_usage(&mut run_entry.totals, &sample);
                run_entry.sessions.insert(row.session_id.clone());
                if let Some(task) = &row.af_task {
                    run_entry.tasks.insert(task.clone());
                    let task_key = (row.project_id.clone(), row.af_run.clone(), task.clone());
                    let task_entry = task_map.entry(task_key).or_insert_with(|| AfTaskAcc {
                        totals: empty_totals(),
                        sessions: HashSet::new(),
                    });
                    add_usage(&mut task_entry.totals, &sample);
                    task_entry.sessions.insert(row.session_id.clone());
                }
            }

            let mut runs: Vec<AfRunUsageRow> = run_map
                .into_iter()
                .map(|((project_id, af_run), mut acc)| {
                    finalize_summary(&mut acc.totals, acc.sessions.len());
                    let project_path = project_id
                        .as_deref()
                        .and_then(|pid| project_paths.get(pid).map(String::as_str));
                    let proj = projection_map.lookup(project_id.as_deref(), project_path, &af_run);
                    let completed = proj.is_some_and(|p| p.completed);
                    let run_state = proj.and_then(|p| p.state.clone());
                    let known_cost_usd = acc.totals.cost_usd;
                    let cost_usd = if acc.totals.turns == 0 || acc.totals.unpriced_turns > 0 {
                        None
                    } else {
                        Some(known_cost_usd)
                    };
                    let af_task = if acc.tasks.len() == 1 {
                        acc.tasks.iter().next().cloned()
                    } else {
                        None
                    };
                    let project_name = project_id
                        .as_deref()
                        .and_then(|pid| project_names.get(pid).cloned());
                    AfRunUsageRow {
                        af_run,
                        af_task,
                        project_id,
                        project_name,
                        completed,
                        run_state,
                        input_tokens: acc.totals.input_tokens,
                        output_tokens: acc.totals.output_tokens,
                        cache_read_tokens: acc.totals.cache_read_tokens,
                        cache_write_tokens: acc.totals.cache_write_tokens,
                        reasoning_tokens: acc.totals.reasoning_tokens,
                        total_tokens: acc.totals.total_tokens,
                        unknown_token_turns: acc.totals.unknown_token_turns,
                        cost_usd,
                        known_cost_usd,
                        cost_status: acc.totals.cost_status,
                        estimated_cost_usd: acc.totals.estimated_cost_usd,
                        unpriced_turns: acc.totals.unpriced_turns,
                        turns: acc.totals.turns,
                        sessions: acc.totals.sessions,
                        cache_hit_rate: acc.totals.cache_hit_rate,
                    }
                })
                .collect();
            runs.sort_by(|a, b| {
                b.total_tokens
                    .cmp(&a.total_tokens)
                    .then_with(|| a.project_id.cmp(&b.project_id))
                    .then_with(|| a.af_run.cmp(&b.af_run))
            });

            let run_completed_map: HashMap<(Option<&str>, &str), bool> = runs
                .iter()
                .map(|r| ((r.project_id.as_deref(), r.af_run.as_str()), r.completed))
                .collect();

            let mut tasks: Vec<AfTaskUsageRow> = task_map
                .into_iter()
                .map(|((project_id, af_run, af_task), mut acc)| {
                    finalize_summary(&mut acc.totals, acc.sessions.len());
                    let completed = run_completed_map
                        .get(&(project_id.as_deref(), af_run.as_str()))
                        .copied()
                        .unwrap_or(false);
                    let known_cost_usd = acc.totals.cost_usd;
                    let cost_usd = if acc.totals.turns == 0 || acc.totals.unpriced_turns > 0 {
                        None
                    } else {
                        Some(known_cost_usd)
                    };
                    let project_name = project_id
                        .as_deref()
                        .and_then(|pid| project_names.get(pid).cloned());
                    let af_runs = vec![af_run.clone()];
                    AfTaskUsageRow {
                        af_run,
                        af_task,
                        af_runs,
                        project_id,
                        project_name,
                        completed,
                        runs: 1,
                        completed_runs: i64::from(completed),
                        input_tokens: acc.totals.input_tokens,
                        output_tokens: acc.totals.output_tokens,
                        cache_read_tokens: acc.totals.cache_read_tokens,
                        cache_write_tokens: acc.totals.cache_write_tokens,
                        reasoning_tokens: acc.totals.reasoning_tokens,
                        total_tokens: acc.totals.total_tokens,
                        unknown_token_turns: acc.totals.unknown_token_turns,
                        cost_usd,
                        known_cost_usd,
                        cost_status: acc.totals.cost_status,
                        estimated_cost_usd: acc.totals.estimated_cost_usd,
                        unpriced_turns: acc.totals.unpriced_turns,
                        turns: acc.totals.turns,
                        sessions: acc.totals.sessions,
                        cache_hit_rate: acc.totals.cache_hit_rate,
                    }
                })
                .collect();
            tasks.sort_by(|a, b| {
                b.total_tokens
                    .cmp(&a.total_tokens)
                    .then_with(|| a.project_id.cmp(&b.project_id))
                    .then_with(|| a.af_run.cmp(&b.af_run))
                    .then_with(|| a.af_task.cmp(&b.af_task))
            });

            finalize_summary(&mut summary_totals, summary_sessions.len());
            let total_runs = runs.len() as i64;
            let completed_runs = runs.iter().filter(|r| r.completed).count() as i64;
            let completed_run_tokens: i64 = runs
                .iter()
                .filter(|r| r.completed)
                .map(|r| r.total_tokens)
                .sum();
            let total_tasks = tasks.len() as i64;
            let completed_tasks = tasks.iter().filter(|t| t.completed).count() as i64;
            let completed_task_tokens: i64 = tasks
                .iter()
                .filter(|t| t.completed)
                .map(|t| t.total_tokens)
                .sum();
            let tokens_per_completed_run = (completed_runs > 0)
                .then(|| round_two_decimals(completed_run_tokens as f64 / completed_runs as f64));
            let tokens_per_completed_task = (completed_tasks > 0)
                .then(|| round_two_decimals(completed_task_tokens as f64 / completed_tasks as f64));
            let known_cost_usd = summary_totals.cost_usd;
            let cost_usd = if summary_totals.turns == 0 || summary_totals.unpriced_turns > 0 {
                None
            } else {
                Some(known_cost_usd)
            };

            Ok(AfRunUsageBreakdown {
                runs,
                tasks,
                summary: AfRunUsageSummary {
                    total_runs,
                    completed_runs,
                    total_tasks,
                    completed_tasks,
                    total_tokens: summary_totals.total_tokens,
                    unknown_token_turns: summary_totals.unknown_token_turns,
                    completed_run_tokens,
                    completed_task_tokens,
                    tokens_per_completed_run,
                    tokens_per_completed_task,
                    cost_usd,
                    known_cost_usd,
                    cost_status: summary_totals.cost_status,
                    estimated_cost_usd: summary_totals.estimated_cost_usd,
                    unpriced_turns: summary_totals.unpriced_turns,
                    turns: summary_totals.turns,
                    sessions: summary_totals.sessions,
                },
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn usage_csv(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
    ) -> Result<String, DbError> {
        self.usage_csv_with_tz(from, to, project_id, 0)
    }

    pub fn usage_csv_with_tz(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<String, DbError> {
        self.usage_csv_for_projects(from, to, project_id, None, tz_offset_minutes)
    }

    pub fn usage_csv_for_projects(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
        allowed_project_ids: Option<&[String]>,
        tz_offset_minutes: i32,
    ) -> Result<String, DbError> {
        struct UsageCsvRow {
            ts: String,
            session_id: String,
            turn_id: String,
            project_id: Option<String>,
            provider: String,
            model: String,
            role: String,
            input_tokens: i64,
            output_tokens: i64,
            cache_read_tokens: i64,
            cache_write_tokens: i64,
            reasoning_tokens: i64,
            reported_cost_usd: Option<f64>,
            source: String,
            thread_id: String,
            turn_kind: String,
            api_request_count: i64,
            last_context_tokens: i64,
            cache_write_5m_tokens: i64,
            cache_write_1h_tokens: i64,
            idle_gap_ms: Option<i64>,
            prefix_sha256: Option<String>,
            peak_context_tokens: Option<i64>,
            started_at: Option<i64>,
        }

        let range = resolve_usage_date_range(from, to, tz_offset_minutes)?;
        let overrides = load_price_overrides(self.data_dir());
        self.with_search_conn(|conn| {
            let (where_sql, args) = build_usage_where(&range, project_id, allowed_project_ids);
            let sql = format!(
                "SELECT ts, session_id, turn_id, project_id, provider, model, role, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, source, thread_id, turn_kind, api_request_count, last_context_tokens, cache_write_5m_tokens, cache_write_1h_tokens, idle_gap_ms, prefix_sha256, peak_context_tokens, started_at
                 FROM usage_ledger{where_sql} ORDER BY ts ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok(UsageCsvRow {
                    ts: r.get(0)?,
                    session_id: r.get(1)?,
                    turn_id: r.get(2)?,
                    project_id: r.get(3)?,
                    provider: r.get(4)?,
                    model: r.get(5)?,
                    role: r.get(6)?,
                    input_tokens: r.get(7)?,
                    output_tokens: r.get(8)?,
                    cache_read_tokens: r.get(9)?,
                    cache_write_tokens: r.get(10)?,
                    reasoning_tokens: r.get(11)?,
                    reported_cost_usd: r.get(12)?,
                    source: r.get(13)?,
                    thread_id: r.get(14)?,
                    turn_kind: r.get(15)?,
                    api_request_count: r.get(16)?,
                    last_context_tokens: r.get(17)?,
                    cache_write_5m_tokens: r.get(18)?,
                    cache_write_1h_tokens: r.get(19)?,
                    idle_gap_ms: r.get(20)?,
                    prefix_sha256: r.get(21)?,
                    peak_context_tokens: r.get(22)?,
                    started_at: r.get(23)?,
                })
            })?;
            let mut out = String::from(
                "ts,sessionId,turnId,projectId,provider,model,role,inputTokens,outputTokens,cacheReadTokens,cacheWriteTokens,reasoningTokens,reportedCostUsd,costUsd,costSource,source,threadId,turnKind,apiRequestCount,lastContextTokens,cacheWrite5mTokens,cacheWrite1hTokens,idleGapMs,prefixSha256,peakContextTokens,startedAt\n",
            );
            for row in rows {
                let row = row?;
                let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
                    continue;
                };
                if !range.contains(dt_utc) {
                    continue;
                }
                let inp = uncached_ledger_input(&row.provider, row.input_tokens, row.cache_write_tokens);
                let (effective_cost, cost_source) = resolve_turn_cost_details(
                    &TurnCostInput {
                        provider: &row.provider,
                        model: &row.model,
                        input_tokens: inp,
                        output_tokens: row.output_tokens,
                        cache_read_tokens: row.cache_read_tokens,
                        cache_write_tokens: row.cache_write_tokens,
                        cache_write_5m_tokens: row.cache_write_5m_tokens,
                        cache_write_1h_tokens: row.cache_write_1h_tokens,
                        reasoning_tokens: row.reasoning_tokens,
                        reported_cost_usd: row.reported_cost_usd,
                    },
                    &overrides,
                );
                let line = format!(
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                    csv_cell(&redact_sensitive_text_untruncated(&row.ts)),
                    csv_cell(&redact_sensitive_text_untruncated(&row.session_id)),
                    csv_cell(&redact_sensitive_text_untruncated(&row.turn_id)),
                    csv_cell(&redact_sensitive_text_untruncated(
                        row.project_id.as_deref().unwrap_or("")
                    )),
                    csv_cell(&redact_sensitive_text_untruncated(&row.provider)),
                    csv_cell(&redact_sensitive_text_untruncated(&row.model)),
                    csv_cell(&redact_sensitive_text_untruncated(&row.role)),
                    inp,
                    row.output_tokens,
                    row.cache_read_tokens,
                    row.cache_write_tokens,
                    row.reasoning_tokens,
                    row.reported_cost_usd
                        .map(|c| format!("{c:.6}"))
                        .unwrap_or_default(),
                    effective_cost
                        .map(|c| format!("{c:.6}"))
                        .unwrap_or_default(),
                    cost_source,
                    csv_cell(&redact_sensitive_text_untruncated(&row.source)),
                    csv_cell(&redact_sensitive_text_untruncated(&row.thread_id)),
                    csv_cell(&redact_sensitive_text_untruncated(&row.turn_kind)),
                    row.api_request_count,
                    row.last_context_tokens,
                    row.cache_write_5m_tokens,
                    row.cache_write_1h_tokens,
                    row.idle_gap_ms.map(|v| v.to_string()).unwrap_or_default(),
                    csv_cell(&redact_sensitive_text_untruncated(
                        row.prefix_sha256.as_deref().unwrap_or("")
                    )),
                    row.peak_context_tokens
                        .map(|v| v.to_string())
                        .unwrap_or_default(),
                    row.started_at.map(|v| v.to_string()).unwrap_or_default(),
                );
                out.push_str(&line);
            }
            Ok(out)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn usage_session(&self, session_id: &str) -> Result<UsageSessionSummary, DbError> {
        self.usage_session_in_range(session_id, None, None, 0)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn usage_session_in_range(
        &self,
        session_id: &str,
        from: Option<&str>,
        to: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<UsageSessionSummary, DbError> {
        self.usage_session_in_range_for_conversation(session_id, None, from, to, tz_offset_minutes)
    }

    pub fn usage_session_in_range_for_conversation(
        &self,
        session_id: &str,
        conversation_id: Option<&str>,
        from: Option<&str>,
        to: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<UsageSessionSummary, DbError> {
        let range =
            resolve_usage_date_range(from.unwrap_or(""), to.unwrap_or(""), tz_offset_minutes)?;
        let conv_filter = conversation_id.map(str::trim).filter(|s| !s.is_empty());
        self.with_conn(|conn| {
            let overrides = load_price_overrides(self.data_dir());
            struct SessionUsageRow {
                session_id: String,
                provider: String,
                model: String,
                inp: i64,
                outp: i64,
                cr: i64,
                cw: i64,
                reas: i64,
                cost: Option<f64>,
                ts: String,
                cw5m: i64,
                cw1h: i64,
                last_ctx: i64,
                tokens_observed: bool,
                thread_id: String,
                source: String,
                is_provisional: bool,
            }
            let bot_context = match session_id
                .strip_prefix("bot:")
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(raw_bot_id) => {
                    let bot_row = if table_exists_on_conn(conn, "bots")? {
                        match crate::read_bots::get_bot_on_conn(conn, raw_bot_id) {
                            Ok(v) => Some(v),
                            Err(DbError::NotFound { .. }) => None,
                            Err(err) => return Err(err),
                        }
                    } else {
                        None
                    };
                    let canonical_bot_id = bot_row
                        .as_ref()
                        .and_then(|v| v["botId"].as_str())
                        .unwrap_or(raw_bot_id)
                        .to_string();
                    Some((canonical_bot_id, bot_row))
                }
                None => None,
            };
            let has_bot_conversations = table_exists_on_conn(conn, "bot_conversations")?;
            if let (Some((canonical_bot_id, _)), Some(cid)) = (bot_context.as_ref(), conv_filter)
                && has_bot_conversations
            {
                let owner_bot: Option<String> = conn
                    .query_row(
                        "SELECT bot_id FROM bot_conversations WHERE conversation_id = ?1 LIMIT 1",
                        [cid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if let Some(owner_id) = owner_bot
                    && owner_id != *canonical_bot_id
                {
                    return Err(DbError::NotFound {
                        code: "conversation_not_found",
                        message: format!(
                            "Conversation {cid} does not belong to bot {canonical_bot_id}"
                        ),
                    });
                }
            }
            let has_history_purge = table_exists_on_conn(conn, "history_purge")?;
            let pre_resolved_bot_conv: Option<String> = if let Some((canonical_bot_id, _)) =
                bot_context.as_ref()
            {
                match conv_filter {
                    Some(cid) => Some(cid.to_string()),
                    None if has_bot_conversations => {
                        if has_history_purge {
                            conn.query_row(
                                "SELECT conversation_id FROM bot_conversations
                                 WHERE bot_id = ?1 AND archived_at IS NULL
                                   AND NOT EXISTS (
                                       SELECT 1 FROM history_purge hp
                                       WHERE hp.kind = 'bot_conversation'
                                         AND hp.owner_id = bot_conversations.conversation_id
                                   )
                                 ORDER BY updated_at DESC, rowid DESC
                                 LIMIT 1",
                                [canonical_bot_id],
                                |r| r.get(0),
                            )
                            .optional()?
                        } else {
                            conn.query_row(
                                "SELECT conversation_id FROM bot_conversations
                                 WHERE bot_id = ?1 AND archived_at IS NULL
                                 ORDER BY updated_at DESC, rowid DESC
                                 LIMIT 1",
                                [canonical_bot_id],
                                |r| r.get(0),
                            )
                            .optional()?
                        }
                    }
                    None => None,
                }
            } else {
                None
            };
            let mut totals = empty_totals();
            let mut latest_turn_context_tokens: Option<u64> = None;
            let mut latest_turn_used_tokens: Option<i64> = None;
            let mut checked_latest_turn = false;
            let mut latest_turn_model: Option<String> = None;
            let mut latest_turn_provider: Option<String> = None;
            let mut latest_turn_thread_id: Option<String> = None;
            let map_usage_row = |r: &Row<'_>| -> rusqlite::Result<SessionUsageRow> {
                Ok(SessionUsageRow {
                    session_id: r.get(0)?,
                    provider: r.get(1)?,
                    model: r.get(2)?,
                    inp: r.get(3)?,
                    outp: r.get(4)?,
                    cr: r.get(5)?,
                    cw: r.get(6)?,
                    reas: r.get(7)?,
                    cost: r.get(8)?,
                    ts: r.get(9)?,
                    cw5m: r.get(10)?,
                    cw1h: r.get(11)?,
                    last_ctx: r.get(12)?,
                    tokens_observed: r.get::<_, i64>(13)? != 0,
                    thread_id: r.get(14)?,
                    source: r.get(15)?,
                    is_provisional: r.get::<_, i64>(16)? != 0,
                })
            };
            let collected_rows: Vec<SessionUsageRow> = match (bot_context.as_ref(), conv_filter) {
                (Some((canonical_bot_id, _)), Some(cid)) => {
                    let canonical_sid = format!("bot:{canonical_bot_id}");
                    let legacy_conv_sid = format!("bot:{canonical_bot_id}:{cid}");
                    let mut stmt = conn.prepare(
                        "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0), COALESCE(tokens_observed, 1), COALESCE(thread_id, ''), source, provisional
                         FROM usage_ledger
                         WHERE ((session_id = ?1 OR session_id = ?2) AND thread_id = ?3)
                            OR session_id = ?4
                         ORDER BY updated_at DESC, ts DESC, rowid DESC",
                    )?;
                    stmt.query_map(
                        params![canonical_sid, session_id, cid, legacy_conv_sid],
                        map_usage_row,
                    )?
                    .collect::<Result<Vec<_>, _>>()?
                }
                (Some((canonical_bot_id, _)), None) => {
                    let canonical_sid = format!("bot:{canonical_bot_id}");
                    let mut stmt = conn.prepare(
                        "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0), COALESCE(tokens_observed, 1), COALESCE(thread_id, ''), source, provisional
                         FROM usage_ledger
                         WHERE session_id = ?1 OR session_id = ?2
                         ORDER BY updated_at DESC, ts DESC, rowid DESC",
                    )?;
                    stmt.query_map(params![canonical_sid, session_id], map_usage_row)?
                        .collect::<Result<Vec<_>, _>>()?
                }
                (None, _) => {
                    let mut stmt = conn.prepare(
                        "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0), COALESCE(tokens_observed, 1), COALESCE(thread_id, ''), source, provisional
                         FROM usage_ledger WHERE session_id = ?1
                         ORDER BY updated_at DESC, ts DESC, rowid DESC",
                    )?;
                    stmt.query_map([session_id], map_usage_row)?
                        .collect::<Result<Vec<_>, _>>()?
                }
            };
            let effective_bot_conv: Option<String> = bot_context
                .as_ref()
                .map(|(canonical_bot_id, _)| -> Result<String, DbError> {
                    if let Some(cid) = pre_resolved_bot_conv.clone() {
                        return Ok(cid);
                    }
                    for row in &collected_rows {
                        if range.has_bounds() {
                            let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
                                continue;
                            };
                            if !range.contains(dt_utc) {
                                continue;
                            }
                        }
                        let trimmed = row.thread_id.trim();
                        if trimmed.is_empty() {
                            continue;
                        }
                        if crate::write_bots::is_bot_conversation_unavailable_on_conn(
                            conn,
                            canonical_bot_id,
                            trimmed,
                            has_history_purge,
                            has_bot_conversations,
                        )? {
                            continue;
                        }
                        return Ok(trimmed.to_string());
                    }
                    crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                        conn,
                        canonical_bot_id,
                    )
                })
                .transpose()?;
            let session_latest_model = collected_rows
                .iter()
                .filter(|row| row.source != "utility")
                .map(|row| row.model.trim())
                .find(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"))
                .map(ToString::to_string);
            let mut usage_complete = true;
            for row in collected_rows {
                if range.has_bounds() {
                    let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
                        continue;
                    };
                    if !range.contains(dt_utc) {
                        continue;
                    }
                }
                usage_complete &= !row.is_provisional;
                let inp = uncached_ledger_input(&row.provider, row.inp, row.cw);
                let in_context_scope = row.source != "utility"
                    && match (bot_context.as_ref(), effective_bot_conv.as_deref()) {
                        (Some((canonical_bot_id, _)), Some(scoped_conv)) => {
                            let legacy_conv_sid = format!("bot:{canonical_bot_id}:{scoped_conv}");
                            row.thread_id.trim() == scoped_conv || row.session_id == legacy_conv_sid
                        }
                        _ => true,
                    };
                if in_context_scope {
                    if latest_turn_context_tokens.is_none()
                        && row.tokens_observed
                        && row.last_ctx > 0
                    {
                        latest_turn_context_tokens = Some(row.last_ctx as u64);
                    }
                    if latest_turn_thread_id.is_none() {
                        let trimmed_thread = row.thread_id.trim();
                        if !trimmed_thread.is_empty() {
                            latest_turn_thread_id = Some(trimmed_thread.to_string());
                        }
                    }
                    if latest_turn_provider.is_none() {
                        latest_turn_provider = Some(row.provider.clone());
                    }
                    if latest_turn_model.is_none() {
                        let trimmed_model = row.model.trim();
                        if !trimmed_model.is_empty()
                            && !trimmed_model.eq_ignore_ascii_case("default")
                        {
                            latest_turn_model = Some(trimmed_model.to_string());
                        }
                    }
                    if !checked_latest_turn {
                        checked_latest_turn = true;
                        if row.tokens_observed {
                            let turn_ctx = if row.last_ctx > 0 {
                                row.last_ctx
                            } else {
                                inp.saturating_add(row.cr).saturating_add(row.cw).max(0)
                            };
                            latest_turn_used_tokens = Some(turn_ctx);
                        }
                    }
                }
                let (cost_val, cost_source) = resolve_turn_cost_details(
                    &TurnCostInput {
                        provider: &row.provider,
                        model: &row.model,
                        input_tokens: inp,
                        output_tokens: row.outp,
                        cache_read_tokens: row.cr,
                        cache_write_tokens: row.cw,
                        cache_write_5m_tokens: row.cw5m,
                        cache_write_1h_tokens: row.cw1h,
                        reasoning_tokens: row.reas,
                        reported_cost_usd: row.cost,
                    },
                    &overrides,
                );
                add_usage(
                    &mut totals,
                    &UsageSample {
                        provider: &row.provider,
                        inp,
                        outp: row.outp,
                        cr: row.cr,
                        cw: row.cw,
                        reas: row.reas,
                        tokens_observed: row.tokens_observed,
                        cost: cost_val,
                        cost_source,
                    },
                );
            }
            let turns = totals.turns;
            finalize_summary(&mut totals, usize::from(turns > 0));
            let context_usage = if let Some((canonical_bot_id, bot_row)) = bot_context {
                let pref = if table_exists_on_conn(conn, "desk_flags")? {
                    crate::bot_answer_source::configured_runtime_on_conn(
                        conn,
                        &canonical_bot_id,
                        crate::direct_api_binding::bot_runtime_selection_on_conn,
                    )?
                } else {
                    None
                };
                let pref_provider = match pref
                    .as_ref()
                    .and_then(|p| p.harness.as_deref())
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    Some(h) => Some(normalize_provider_id(&h.to_ascii_lowercase()).to_string()),
                    None => match pref
                        .as_ref()
                        .and_then(|p| p.account_id.as_deref())
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        Some(aid) if table_exists_on_conn(conn, "provider_accounts")? => {
                            let kind: Option<String> = conn
                                .query_row(
                                    "SELECT provider_kind FROM provider_accounts WHERE id = ?1 LIMIT 1",
                                    [aid],
                                    |r| r.get(0),
                                )
                                .optional()?;
                            kind.map(|k| {
                                normalize_provider_id(&k.trim().to_ascii_lowercase()).to_string()
                            })
                        }
                        _ => None,
                    },
                };
                let settings_json = self.data_dir().map(read_settings_json);
                let eff_provider = pref_provider
                    .or(latest_turn_provider)
                    .or_else(|| {
                        settings_json.as_ref().map(|settings| {
                            resolve_default_provider_for_kind(DefaultProviderKind::Bot, settings)
                        })
                    })
                    .unwrap_or_default();
                let clean_policy_model = |raw: Option<&str>| -> Option<String> {
                    raw.map(str::trim)
                        .filter(|m| {
                            !m.is_empty()
                                && !m.eq_ignore_ascii_case("default")
                                && !m.eq_ignore_ascii_case("auto")
                        })
                        .map(ToString::to_string)
                };
                let configured_model = clean_policy_model(
                    pref.as_ref()
                        .and_then(|p| p.model.as_deref())
                        .or_else(|| bot_row.as_ref().and_then(|v| v["model"].as_str())),
                );
                let provider_default_model = settings_json
                    .as_ref()
                    .and_then(|settings| {
                        crate::settings::read_provider_default_model(settings, &eff_provider)
                    })
                    .and_then(|m| clean_policy_model(Some(&m)));
                let policy_model = configured_model.or(provider_default_model);
                let eff_model = latest_turn_model;
                let context_window_tokens =
                    resolve_known_model_context_window(&eff_provider, eff_model.as_deref());
                let policy_window_tokens =
                    resolve_known_model_context_window(&eff_provider, policy_model.as_deref());
                let remaining_tokens = match (context_window_tokens, latest_turn_used_tokens) {
                    (Some(window), Some(used)) => Some((window - used).max(0)),
                    _ => None,
                };
                let used_percent = match (context_window_tokens, latest_turn_used_tokens) {
                    (Some(window), Some(used)) if window > 0 => {
                        Some((((used as f64) / (window as f64)) * 100.0 * 100.0).round() / 100.0)
                    }
                    _ => None,
                };
                let scoped_conv_id = match effective_bot_conv.or(latest_turn_thread_id) {
                    Some(cid) => cid,
                    None => crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                        conn,
                        &canonical_bot_id,
                    )?,
                };
                let is_deep_drill = bot_row
                    .as_ref()
                    .and_then(|v| v["executionMode"].as_str())
                    .is_some_and(|m| m.eq_ignore_ascii_case("rewrite_and_execute"));
                let uses_threshold =
                    af_protocol::usage::provider_supports_isolated_bot_resume(&eff_provider)
                        && !is_deep_drill;
                let (source, threshold_percent, threshold_tokens, would_trigger) = if uses_threshold
                {
                    let eff_window = policy_window_tokens
                        .filter(|&w| w > 0)
                        .unwrap_or(af_protocol::usage::DEFAULT_BOT_CONTEXT_WINDOW_TOKENS);
                    let limit =
                        af_protocol::usage::bot_compaction_token_threshold_for_window(eff_window);
                    let triggered = latest_turn_used_tokens.map(|used| used >= limit);
                    (
                        "desk_bot_threshold",
                        Some(af_protocol::usage::BOT_COMPACTION_THRESHOLD_PERCENT),
                        Some(limit),
                        triggered,
                    )
                } else {
                    ("desk_bot_window", None, None, None)
                };
                let counts_key = bot_conv_compact_counts_key(&canonical_bot_id, &scoped_conv_id);
                let counts = if table_exists_on_conn(conn, "desk_flags")? {
                    read_compaction_counts_by_key_on_conn(conn, &counts_key)?
                } else {
                    Default::default()
                };
                let checkpoint_through_seq: Option<i64> =
                    if table_exists_on_conn(conn, "prompt_checkpoint")? {
                        conn.query_row(
                            "SELECT through_seq FROM prompt_checkpoint WHERE kind = 'conversation' AND scope_id = ?1 LIMIT 1",
                            [&scoped_conv_id],
                            |r| r.get(0),
                        )
                        .optional()?
                    } else {
                        None
                    };
                let has_unrecorded_history = counts.has_unrecorded_history
                    || (counts.desk_compact_count == 0
                        && checkpoint_through_seq.unwrap_or(0) > 0);
                let total_compact_count = counts
                    .auto_compact_count
                    .saturating_add(counts.manual_compact_count);
                let count_status = if !has_unrecorded_history {
                    "exact"
                } else if total_compact_count == 0 {
                    "unknown"
                } else {
                    "partial"
                };
                SessionContextUsageSummary {
                    model: eff_model,
                    usage_status: if latest_turn_used_tokens.is_some() {
                        "observed".to_string()
                    } else {
                        "unknown".to_string()
                    },
                    used_tokens: latest_turn_used_tokens,
                    remaining_tokens,
                    context_window_tokens,
                    used_percent,
                    compaction: SessionCompactionPolicySummary {
                        owner: "desk".to_string(),
                        source: source.to_string(),
                        inherited_from: None,
                        threshold_percent,
                        threshold_tokens,
                        would_trigger,
                        recent_messages_window: Some(
                            af_protocol::usage::BOT_COMPACTION_RECENT_MESSAGES as u32,
                        ),
                        scope: Some("conversation".to_string()),
                        conversation_id: Some(scoped_conv_id),
                        auto_compact_count: counts.auto_compact_count,
                        manual_compact_count: counts.manual_compact_count,
                        total_compact_count,
                        desk_compact_count: counts.desk_compact_count,
                        provider_compact_count: counts.provider_compact_count,
                        count_status: Some(count_status.to_string()),
                        idle: None,
                    },
                }
            } else {
                let session_meta: Option<(String, Option<String>, String, Option<String>)> = conn
                    .query_row(
                        "SELECT provider, model, role, start_meta FROM sessions WHERE id = ?1 LIMIT 1",
                        [session_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let (eff_provider, session_model, eff_role, start_meta) = session_meta
                    .unwrap_or_else(|| {
                        (
                            latest_turn_provider.unwrap_or_default(),
                            None,
                            "worker".to_string(),
                            None,
                        )
                    });
                let explicit_model = session_model
                    .as_deref()
                    .map(str::trim)
                    .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"))
                    .map(ToString::to_string);
                let eff_model = explicit_model.clone().or(latest_turn_model);
                let context_window_tokens =
                    resolve_known_model_context_window(&eff_provider, eff_model.as_deref());
                let remaining_tokens = match (context_window_tokens, latest_turn_used_tokens) {
                    (Some(window), Some(used)) => Some((window - used).max(0)),
                    _ => None,
                };
                let used_percent = match (context_window_tokens, latest_turn_used_tokens) {
                    (Some(window), Some(used)) if window > 0 => {
                        Some((((used as f64) / (window as f64)) * 100.0 * 100.0).round() / 100.0)
                    }
                    _ => None,
                };
                let session_override = parse_session_auto_compact_override(start_meta.as_deref());
                let global_pct = read_global_auto_compact_threshold_percent(self.data_dir());
                let resolved = resolve_effective_compaction_threshold(
                    &eff_role,
                    context_window_tokens,
                    session_override,
                    global_pct,
                );
                let would_trigger = match (resolved.threshold_tokens, latest_turn_used_tokens) {
                    (Some(limit), Some(used)) if limit > 0 => Some(used >= limit),
                    _ => None,
                };
                let counts = read_session_compaction_counts_on_conn(conn, session_id)?;
                let idle = match crate::idle_compaction::read_idle_compaction_policy(self.data_dir()) {
                    Some(policy) => {
                        let session_window = resolve_known_model_context_window(
                            &eff_provider,
                            explicit_model.or(session_latest_model).as_deref(),
                        );
                        let session_threshold = resolve_effective_compaction_threshold(
                            &eff_role,
                            session_window,
                            session_override,
                            global_pct,
                        );
                        Some(
                            crate::idle_compaction::evaluate_idle_compaction_on_conn(
                                conn,
                                policy,
                                crate::idle_compaction::IdleCompactionQuery {
                                    session_id,
                                    exclude_turn_id: None,
                                    context_window_tokens: session_window,
                                    now_ms: chrono::Utc::now().timestamp_millis(),
                                },
                            )?
                            .into_summary(
                                session_threshold.threshold_tokens,
                                counts.idle_compact_count,
                            ),
                        )
                    }
                    None => None,
                };
                let split_sum = counts
                    .desk_compact_count
                    .saturating_add(counts.provider_compact_count);
                let session_count_status = if split_sum < counts.auto_compact_count {
                    if split_sum == 0 { "unknown" } else { "partial" }
                } else {
                    "exact"
                };
                SessionContextUsageSummary {
                    model: eff_model,
                    usage_status: if latest_turn_used_tokens.is_some() {
                        "observed".to_string()
                    } else {
                        "unknown".to_string()
                    },
                    used_tokens: latest_turn_used_tokens,
                    remaining_tokens,
                    context_window_tokens,
                    used_percent,
                    compaction: SessionCompactionPolicySummary {
                        owner: resolved.owner.to_string(),
                        source: resolved.source.to_string(),
                        inherited_from: resolved.inherited_from.map(ToString::to_string),
                        threshold_percent: resolved.threshold_percent,
                        threshold_tokens: resolved.threshold_tokens,
                        would_trigger,
                        recent_messages_window: None,
                        scope: Some("session".to_string()),
                        conversation_id: None,
                        auto_compact_count: counts.auto_compact_count,
                        manual_compact_count: counts.manual_compact_count,
                        total_compact_count: counts
                            .auto_compact_count
                            .saturating_add(counts.manual_compact_count),
                        desk_compact_count: counts.desk_compact_count,
                        provider_compact_count: counts.provider_compact_count,
                        count_status: Some(session_count_status.to_string()),
                        idle,
                    },
                }
            };
            let completion_checks = crate::completion_checks::session_check_usage_on_conn(
                conn, session_id, &range, &overrides,
            )?;
            Ok(UsageSessionSummary {
                session_id: session_id.to_string(),
                totals,
                turns,
                usage_complete,
                latest_turn_context_tokens,
                context_usage: Some(context_usage),
                completion_checks,
            })
        })
    }

    pub fn usage_project(&self, project_id: &str) -> Result<UsageProjectSummary, DbError> {
        self.usage_project_with_ids(project_id, &[project_id.to_string()])
    }

    pub fn usage_project_with_ids(
        &self,
        project_id: &str,
        ledger_project_ids: &[String],
    ) -> Result<UsageProjectSummary, DbError> {
        let ledger_project_ids = json!(ledger_project_ids).to_string();
        self.with_conn(|conn| {
            let overrides = load_price_overrides(self.data_dir());
            let mut totals = empty_totals();
            let mut sessions = HashSet::new();
            let mut stmt = conn.prepare(
                "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(tokens_observed, 1)
                 FROM usage_ledger WHERE project_id IN (SELECT value FROM json_each(?1))",
            )?;
            let rows = stmt.query_map([ledger_project_ids], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, Option<f64>>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, i64>(11)? != 0,
                ))
            })?;
            for row in rows {
                let (
                    sid,
                    provider,
                    model,
                    inp,
                    outp,
                    cr,
                    cw,
                    reas,
                    cost,
                    cw5m,
                    cw1h,
                    tokens_observed,
                ) = row?;
                let inp = uncached_ledger_input(&provider, inp, cw);
                let (cost_val, cost_source) = resolve_turn_cost_details(
                    &TurnCostInput {
                        provider: &provider,
                        model: &model,
                        input_tokens: inp,
                        output_tokens: outp,
                        cache_read_tokens: cr,
                        cache_write_tokens: cw,
                        cache_write_5m_tokens: cw5m,
                        cache_write_1h_tokens: cw1h,
                        reasoning_tokens: reas,
                        reported_cost_usd: cost,
                    },
                    &overrides,
                );
                add_usage(
                    &mut totals,
                    &UsageSample {
                        provider: &provider,
                        inp,
                        outp,
                        cr,
                        cw,
                        reas,
                        tokens_observed,
                        cost: cost_val,
                        cost_source,
                    },
                );
                sessions.insert(sid);
            }
            finalize_summary(&mut totals, sessions.len());
            let turns = totals.turns;
            Ok(UsageProjectSummary {
                project_id: project_id.to_string(),
                totals,
                turns,
            })
        })
    }

    pub fn usage_limits(&self) -> Result<RateLimitsResponse, DbError> {
        self.usage_limits_with_accounts().map(|(limits, _)| limits)
    }

    pub fn usage_limits_with_accounts(
        &self,
    ) -> Result<(RateLimitsResponse, Vec<UsageAccount>), DbError> {
        let now_ms = Utc::now().timestamp_millis();
        let warn_percent = self
            .data_dir()
            .map(read_usage_settings_json)
            .and_then(|v| v.get("rateLimitWarnPercent").and_then(Value::as_i64))
            .filter(|&p| (1..=100).contains(&p))
            .unwrap_or(85);
        self.with_conn(|conn| {
            let ProviderAccountMetadata {
                labels: account_labels,
                accounts,
                mut billing,
                scopes: account_scopes,
            } = load_provider_account_metadata(conn)?;
            let mut stmt = conn.prepare(
                "SELECT account_id, provider, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, auth_generation, observation_source
                 FROM rate_limit_windows ORDER BY observed_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                let account_id: String = r.get(0)?;
                let provider: String = r.get(1)?;
                let window_id: String = r.get(2)?;
                let status: String = r.get(3)?;
                let used_percent: Option<f64> = r.get(4)?;
                let used_percent_at: Option<String> = r.get(5)?;
                let resets_at: Option<String> = r.get(6)?;
                let window_minutes: Option<i64> = r.get::<_, Option<i64>>(7)?.filter(|&m| m > 0);
                let observed_at: String = r.get(8)?;
                let session_id: Option<String> = r.get(9)?;
                let auth_generation: i64 = r.get(10)?;
                let observation_source: String = r.get(11)?;
                Ok((
                    RateLimitWindowRecord {
                        account_label: None,
                        label: rate_limit_window_label(&window_id),
                        account_id,
                        provider,
                        window_id,
                        status,
                        used_percent,
                        used_percent_at,
                        resets_at,
                        window_minutes,
                        observed_at,
                        stale: false,
                        session_id,
                    },
                    auth_generation,
                    observation_source,
                ))
            })?;
            let mut windows = Vec::new();
            for row in rows {
                let (mut record, auth_generation, observation_source) = row?;
                if !matches!(
                    observation_source.as_str(),
                    "official_cli" | "rate_limit_header" | "synthetic" | "legacy_unverified"
                ) {
                    continue;
                }
                let norm_provider = normalize_usage_provider_id(&record.provider);
                let active_for_scope = match account_scopes.get(&record.account_id) {
                    Some(scope) => {
                        !scope.archived
                            && scope.provider == norm_provider
                            && scope.auth_generation == auth_generation
                    }
                    None => {
                        auth_generation == 0
                            && (record.account_id == format!("default:{norm_provider}")
                                || record.account_id == format!("host:{norm_provider}"))
                    }
                };
                if !active_for_scope {
                    continue;
                }
                record.provider = norm_provider.clone();
                record.used_percent = record
                    .used_percent
                    .filter(|v| v.is_finite())
                    .map(|v| v.clamp(0.0, 100.0));
                record.account_label = account_labels.get(&record.account_id).cloned();
                let reset_passed = record
                    .resets_at
                    .as_deref()
                    .and_then(parse_ledger_ts_utc)
                    .is_some_and(|dt| dt.timestamp_millis() <= now_ms);
                if reset_passed {
                    record.status = "expired".to_string();
                }
                let observed_stale = record.resets_at.is_none()
                    && parse_ledger_ts_utc(&record.observed_at)
                        .is_some_and(|dt| now_ms - dt.timestamp_millis() > 86_400_000);
                record.stale = reset_passed
                    || matches!(record.status.as_str(), "stale" | "expired")
                    || observed_stale;
                billing
                    .entry(norm_provider)
                    .or_insert_with(|| "unknown".to_string());
                windows.push(record);
            }
            Ok((RateLimitsResponse {
                windows,
                warn_percent,
                billing,
            }, accounts))
        })
    }

    pub fn usage_budgets_with_tz(
        &self,
        data_dir: Option<&Path>,
        tz_offset_minutes: i32,
        storage_ids: &HashMap<String, String>,
    ) -> Result<UsageBudgetsResponse, DbError> {
        let periods = BudgetPeriods::at(&parse_tz_offset(tz_offset_minutes)?, Utc::now())?;
        self.usage_budgets_in(data_dir, &periods, storage_ids)
    }

    /// Budgets with what they spent in `periods`. `storage_ids` maps a registered project id to the
    /// id its usage is stored under.
    pub fn usage_budgets_in(
        &self,
        data_dir: Option<&Path>,
        periods: &BudgetPeriods,
        storage_ids: &HashMap<String, String>,
    ) -> Result<UsageBudgetsResponse, DbError> {
        let settings = data_dir
            .map(read_usage_settings_json)
            .unwrap_or_else(|| json!({ "budgets": [] }));
        let raw_budgets = settings
            .get("budgets")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if raw_budgets.is_empty() {
            return Ok(UsageBudgetsResponse {
                budgets: Vec::new(),
            });
        }

        let daily_start_str = periods.day.format("%Y-%m-%d").to_string();
        let monthly_start_str = periods.month.format("%Y-%m-%d").to_string();

        let daily_start_utc = periods.day_start;
        let monthly_start_utc = periods.month_start;
        let tomorrow_start_utc = periods.next_day_start;
        let prefilter_from = (monthly_start_utc - Duration::days(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let prefilter_to = (tomorrow_start_utc + Duration::days(1))
            .to_rfc3339_opts(chrono::SecondsFormat::Secs, true);

        let (daily_all, monthly_all, daily_by_proj, monthly_by_proj) =
            self.with_conn(|conn| {
                let overrides = load_price_overrides(data_dir.or_else(|| self.data_dir()));
                let mut stmt = conn.prepare(
                    "SELECT project_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens
                     FROM usage_ledger
                     WHERE ts >= ?1 AND ts <= ?2",
                )?;
                let rows = stmt.query_map(params![prefilter_from, prefilter_to], |r| {
                    Ok((
                        r.get::<_, Option<String>>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, i64>(3)?,
                        r.get::<_, i64>(4)?,
                        r.get::<_, i64>(5)?,
                        r.get::<_, i64>(6)?,
                        r.get::<_, i64>(7)?,
                        r.get::<_, Option<f64>>(8)?,
                        r.get::<_, String>(9)?,
                        r.get::<_, i64>(10)?,
                        r.get::<_, i64>(11)?,
                    ))
                })?;

                let mut daily_all = CostBucketAcc::default();
                let mut monthly_all = CostBucketAcc::default();
                let mut daily_by_proj: HashMap<String, CostBucketAcc> = HashMap::new();
                let mut monthly_by_proj: HashMap<String, CostBucketAcc> = HashMap::new();

                for row in rows {
                    let (pid, provider, model, inp, outp, cr, cw, reas, cost, ts, cw5m, cw1h) = row?;
                    let Some(dt_utc) = parse_ledger_ts_utc(&ts) else {
                        continue;
                    };
                    if dt_utc < monthly_start_utc || dt_utc >= tomorrow_start_utc {
                        continue;
                    }
                    let inp = uncached_ledger_input(&provider, inp, cw);
                    let (turn_cost, cost_source) = resolve_turn_cost_details(
                        &TurnCostInput {
                            provider: &provider,
                            model: &model,
                            input_tokens: inp,
                            output_tokens: outp,
                            cache_read_tokens: cr,
                            cache_write_tokens: cw,
                            cache_write_5m_tokens: cw5m,
                            cache_write_1h_tokens: cw1h,
                            reasoning_tokens: reas,
                            reported_cost_usd: cost,
                        },
                        &overrides,
                    );
                    monthly_all.record(turn_cost, cost_source);
                    let clean_pid = pid
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    if let Some(ref p) = clean_pid {
                        monthly_by_proj
                            .entry(p.clone())
                            .or_default()
                            .record(turn_cost, cost_source);
                    }
                    if dt_utc >= daily_start_utc {
                        daily_all.record(turn_cost, cost_source);
                        if let Some(p) = clean_pid {
                            daily_by_proj
                                .entry(p)
                                .or_default()
                                .record(turn_cost, cost_source);
                        }
                    }
                }
                Ok((daily_all, monthly_all, daily_by_proj, monthly_by_proj))
            })?;

        let budgets = raw_budgets
            .into_iter()
            .filter_map(|entry| {
                let mut budget_obj = entry.as_object()?.clone();
                let period = budget_obj
                    .get("period")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| *s == "monthly" || *s == "daily")
                    .unwrap_or("daily")
                    .to_string();
                let project_id = budget_obj
                    .get("projectId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|id| storage_ids.get(id).map_or(id, String::as_str).to_string());
                let limit_usd = budget_obj
                    .get("limitUsd")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(0.0);
                let warn_at_percent = budget_obj
                    .get("warnAtPercent")
                    .and_then(Value::as_i64)
                    .unwrap_or(80);
                let enabled = budget_obj
                    .get("enabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let (period_start, window_acc) = if period == "monthly" {
                    let acc = match project_id.as_deref() {
                        Some(pid) => monthly_by_proj.get(pid).cloned().unwrap_or_default(),
                        None => monthly_all.clone(),
                    };
                    (monthly_start_str.clone(), acc)
                } else {
                    let acc = match project_id.as_deref() {
                        Some(pid) => daily_by_proj.get(pid).cloned().unwrap_or_default(),
                        None => daily_all.clone(),
                    };
                    (daily_start_str.clone(), acc)
                };
                let spent_usd = (window_acc.known_cost_usd * 1e6).round() / 1e6;
                let (resolved_spent_raw, cost_status) = window_acc.classify();
                let resolved_spent_usd = resolved_spent_raw.map(|v| (v * 1e6).round() / 1e6);
                let percent = if limit_usd > 0.0 {
                    ((spent_usd / limit_usd) * 1000.0).round() / 10.0
                } else {
                    0.0
                };
                let resolved_percent = if limit_usd > 0.0 {
                    resolved_spent_usd.map(|s| ((s / limit_usd) * 1000.0).round() / 10.0)
                } else {
                    None
                };
                let state = if !enabled {
                    "ok"
                } else if limit_usd > 0.0 && percent >= 100.0 {
                    "exceeded"
                } else if limit_usd > 0.0 && percent >= warn_at_percent as f64 {
                    "warning"
                } else {
                    "ok"
                };
                let evaluation_status = if !enabled {
                    "disabled"
                } else if limit_usd <= 0.0 {
                    "invalid_limit"
                } else if window_acc.turns == 0 {
                    "no_usage"
                } else if window_acc.unpriced_turns >= window_acc.turns {
                    "unknown_unpriced"
                } else if window_acc.unpriced_turns > 0 {
                    "partial_unpriced"
                } else {
                    "evaluated"
                };
                let priced_turns = window_acc.turns.saturating_sub(window_acc.unpriced_turns);
                budget_obj.insert("enabled".to_string(), Value::Bool(enabled));
                budget_obj.insert("spentUsd".to_string(), json!(spent_usd));
                Some(json!({
                    "budget": Value::Object(budget_obj),
                    "periodStart": period_start,
                    "spentUsd": spent_usd,
                    "knownSpentUsd": spent_usd,
                    "resolvedSpentUsd": resolved_spent_usd,
                    "percent": percent,
                    "resolvedPercent": resolved_percent,
                    "state": state,
                    "turns": window_acc.turns,
                    "pricedTurns": priced_turns,
                    "unpricedTurns": window_acc.unpriced_turns,
                    "costStatus": cost_status,
                    "evaluationStatus": evaluation_status,
                }))
            })
            .collect();

        Ok(UsageBudgetsResponse { budgets })
    }

    pub fn usage_settings(&self, data_dir: Option<&Path>) -> UsageSettingsResponse {
        let settings = data_dir
            .map(read_usage_settings_json)
            .unwrap_or_else(|| json!({ "timezone": null, "budgets": [], "prices": [] }));
        UsageSettingsResponse {
            settings,
            bundled_prices: bundled_prices_json(),
        }
    }
}

pub fn get_inbox_item_on_conn(conn: &Connection, id: &str) -> Result<InboxItemRecord, DbError> {
    let mut item = conn
        .query_row(
            "SELECT id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, issue, pr, automation_run_id, attempts, created_at, updated_at, resolved_at, resolution
         FROM inbox_items WHERE id = ?1 LIMIT 1",
            [id],
            row_to_inbox,
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "inbox_not_found",
            message: format!("No inbox item {id}"),
        })?;
    hydrate_inbox_questions_on_conn(conn, &mut item);
    Ok(item)
}

fn list_threads_on_conn(conn: &Connection, session_id: &str) -> Result<Vec<ThreadRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT session_id, id, parent_thread_id, parent_item_id, title, agent_type, created_at
         FROM threads WHERE session_id = ?1 ORDER BY created_at ASC",
    )?;
    let rows = stmt.query_map([session_id], row_to_thread)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn invalid_turn_cursor() -> DbError {
    DbError::InvalidInput {
        code: "invalid_cursor",
        message: "Expected a root turn from this session".into(),
    }
}

fn load_root_turn_window(
    conn: &Connection,
    session_id: &str,
    root_id: &str,
    limit: usize,
    before: Option<&str>,
) -> Result<(Vec<(i64, TurnRecord)>, bool), DbError> {
    if limit == 0 {
        return Err(DbError::InvalidInput {
            code: "invalid_query",
            message: "Invalid transcript window".into(),
        });
    }
    let fetch_limit = i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX);
    let mut rows: Vec<(i64, TurnRecord)> = match before {
        Some(cursor_id) => {
            let (cursor_started, cursor_rowid): (String, i64) = conn
                .query_row(
                    "SELECT started_at, rowid FROM turns
                     WHERE session_id = ?1 AND thread_id = ?2 AND id = ?3 LIMIT 1",
                    params![session_id, root_id, cursor_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?
                .ok_or_else(invalid_turn_cursor)?;
            let mut stmt = conn.prepare_cached(
                "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, stop_reason, rowid
                 FROM turns
                 WHERE session_id = ?1 AND thread_id = ?2
                   AND (started_at, rowid) < (?3, ?4)
                 ORDER BY started_at DESC, rowid DESC
                 LIMIT ?5",
            )?;
            let mapped = stmt.query_map(
                params![
                    session_id,
                    root_id,
                    cursor_started,
                    cursor_rowid,
                    fetch_limit
                ],
                |r| Ok((r.get::<_, i64>(10)?, row_to_turn(r)?)),
            )?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        }
        None => {
            let mut stmt = conn.prepare_cached(
                "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, stop_reason, rowid
                 FROM turns
                 WHERE session_id = ?1 AND thread_id = ?2
                 ORDER BY started_at DESC, rowid DESC
                 LIMIT ?3",
            )?;
            let mapped = stmt.query_map(params![session_id, root_id, fetch_limit], |r| {
                Ok((r.get::<_, i64>(10)?, row_to_turn(r)?))
            })?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        }
    };
    let has_more = rows.len() > limit;
    if has_more {
        rows.truncate(limit);
    }
    rows.reverse();
    Ok((rows, has_more))
}

fn load_root_turn_by_id(
    conn: &Connection,
    session_id: &str,
    root_id: &str,
    turn_id: &str,
) -> Result<Option<(i64, TurnRecord)>, DbError> {
    let mut stmt = conn.prepare_cached(
        "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, stop_reason, rowid
         FROM turns
         WHERE session_id = ?1 AND thread_id = ?2 AND id = ?3 LIMIT 1",
    )?;
    stmt.query_row(params![session_id, root_id, turn_id], |r| {
        Ok((r.get::<_, i64>(10)?, row_to_turn(r)?))
    })
    .optional()
    .map_err(Into::into)
}

struct TranscriptWindow<'a> {
    conn: &'a Connection,
    session_id: &'a str,
    root: &'a str,
    owners: ThreadOwners,
    threads: &'a [ThreadRecord],
}

impl TranscriptWindow<'_> {
    fn owning_turn(&self, id: &str) -> Result<Option<String>, DbError> {
        let row: Option<(String, String)> = self
            .conn
            .query_row(
                "SELECT thread_id, turn_id FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![self.session_id, id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((thread_id, turn_id)) = row else {
            return Ok(None);
        };
        if thread_id == self.root {
            Ok(Some(turn_id))
        } else {
            Ok(self.owners.get(&thread_id).map(|owner| owner.turn.clone()))
        }
    }

    fn page(&self, root_turns: Vec<(i64, TurnRecord)>) -> Result<TranscriptPage, DbError> {
        let turn_ids: Vec<String> = root_turns.iter().map(|(_, t)| t.id.clone()).collect();
        let selected_turns: HashSet<&str> = turn_ids.iter().map(String::as_str).collect();
        let child_threads: HashSet<&str> = self
            .threads
            .iter()
            .filter(|t| {
                t.id != self.root
                    && self
                        .owners
                        .get(&t.id)
                        .is_some_and(|owner| selected_turns.contains(owner.turn.as_str()))
            })
            .map(|t| t.id.as_str())
            .collect();
        let threads: Vec<ThreadRecord> = self
            .threads
            .iter()
            .filter(|t| t.id == self.root || child_threads.contains(t.id.as_str()))
            .cloned()
            .collect();

        let mut turn_rows = root_turns;
        if !child_threads.is_empty() {
            let child_ids: Vec<&str> = child_threads.iter().copied().collect();
            for chunk in child_ids.chunks(500) {
                let placeholders = (0..chunk.len())
                    .map(|i| format!("?{}", i + 2))
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, stop_reason, rowid
                     FROM turns WHERE session_id = ?1 AND thread_id IN ({placeholders})"
                );
                let mut args: Vec<SqlValue> = Vec::with_capacity(chunk.len() + 1);
                args.push(SqlValue::Text(self.session_id.to_owned()));
                args.extend(chunk.iter().map(|id| SqlValue::Text((*id).to_owned())));
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, i64>(10)?, row_to_turn(r)?))
                })?;
                for row in rows {
                    turn_rows.push(row?);
                }
            }
            turn_rows.sort_by(|(ra, a), (rb, b)| a.started_at.cmp(&b.started_at).then(ra.cmp(rb)));
        }
        let turns: Vec<TurnRecord> = turn_rows.into_iter().map(|(_, t)| t).collect();

        let mut item_rows: Vec<(i64, ItemRecord)> = Vec::new();
        if !turn_ids.is_empty() {
            for chunk in turn_ids.chunks(500) {
                let placeholders = (0..chunk.len())
                    .map(|i| format!("?{}", i + 3))
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT session_id, thread_id, turn_id, position, data, created_at, updated_at, rowid
                     FROM items WHERE session_id = ?1 AND thread_id = ?2 AND turn_id IN ({placeholders})"
                );
                let mut args: Vec<SqlValue> = Vec::with_capacity(chunk.len() + 2);
                args.push(SqlValue::Text(self.session_id.to_owned()));
                args.push(SqlValue::Text(self.root.to_owned()));
                args.extend(chunk.iter().map(|id| SqlValue::Text(id.clone())));
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, i64>(7)?, row_to_item(r)?))
                })?;
                for row in rows {
                    item_rows.push(row?);
                }
            }
        }
        let include_zero_turn_handoff = if turn_ids.is_empty() {
            true
        } else {
            let oldest_root_turn: Option<String> = self
                .conn
                .query_row(
                    "SELECT id FROM turns WHERE session_id = ?1 AND thread_id = ?2 ORDER BY started_at ASC, rowid ASC LIMIT 1",
                    params![self.session_id, self.root],
                    |r| r.get(0),
                )
                .optional()?;
            oldest_root_turn
                .as_deref()
                .is_some_and(|id| selected_turns.contains(id))
        };
        if include_zero_turn_handoff {
            let mut stmt = self.conn.prepare(
                "SELECT session_id, thread_id, turn_id, position, data, created_at, updated_at, rowid
                 FROM items
                 WHERE session_id = ?1 AND thread_id = ?2 AND turn_id LIKE 'context-handoff:%'",
            )?;
            let rows = stmt.query_map(params![self.session_id, self.root], |r| {
                Ok((r.get::<_, i64>(7)?, row_to_item(r)?))
            })?;
            for row in rows {
                item_rows.push(row?);
            }
        }
        if !child_threads.is_empty() {
            let child_ids: Vec<&str> = child_threads.iter().copied().collect();
            for chunk in child_ids.chunks(500) {
                let placeholders = (0..chunk.len())
                    .map(|i| format!("?{}", i + 2))
                    .collect::<Vec<_>>()
                    .join(",");
                let sql = format!(
                    "SELECT session_id, thread_id, turn_id, position, data, created_at, updated_at, rowid
                     FROM items WHERE session_id = ?1 AND thread_id IN ({placeholders})"
                );
                let mut args: Vec<SqlValue> = Vec::with_capacity(chunk.len() + 1);
                args.push(SqlValue::Text(self.session_id.to_owned()));
                args.extend(chunk.iter().map(|id| SqlValue::Text((*id).to_owned())));
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, i64>(7)?, row_to_item(r)?))
                })?;
                for row in rows {
                    item_rows.push(row?);
                }
            }
        }
        item_rows.sort_by(|(ra, a), (rb, b)| {
            a.thread_id
                .cmp(&b.thread_id)
                .then(a.position.cmp(&b.position))
                .then(ra.cmp(rb))
        });
        let items: Vec<ItemRecord> = item_rows.into_iter().map(|(_, i)| i).collect();

        Ok(TranscriptPage {
            threads,
            turns,
            items,
        })
    }
}

fn list_turns_on_conn(conn: &Connection, session_id: &str) -> Result<Vec<TurnRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, stop_reason
         FROM turns WHERE session_id = ?1 ORDER BY started_at ASC, rowid ASC",
    )?;
    let rows = stmt.query_map([session_id], row_to_turn)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn list_items_on_conn(conn: &Connection, session_id: &str) -> Result<Vec<ItemRecord>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT session_id, thread_id, turn_id, position, data, created_at, updated_at
         FROM items WHERE session_id = ?1 ORDER BY thread_id ASC, position ASC",
    )?;
    let rows = stmt.query_map([session_id], row_to_item)?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ParentItem {
    thread: String,
    item: String,
    turn: String,
}

#[derive(Clone, Copy)]
enum OwnerEdgeTarget {
    Root,
    Node(usize),
}

struct OwnerEdge<'a> {
    target: OwnerEdgeTarget,
    item: &'a ParentItem,
}

struct ThreadOwners {
    resolved: HashMap<String, ParentItem>,
}

impl ThreadOwners {
    fn empty() -> Self {
        Self {
            resolved: HashMap::new(),
        }
    }

    fn load(conn: &Connection, session_id: &str, root: &str) -> Result<Self, DbError> {
        let mut stmt = conn.prepare_cached(
            "SELECT t.id, t.parent_thread_id, p.thread_id, p.id, p.turn_id
             FROM threads t
             LEFT JOIN items p
               ON p.session_id = t.session_id
              AND p.id = t.parent_item_id
              AND p.thread_id <> t.id
              AND (t.parent_thread_id IS NULL OR p.thread_id = t.parent_thread_id)
             WHERE t.session_id = ?1 AND t.id <> ?2
             ORDER BY t.created_at ASC, t.id ASC",
        )?;
        let mut thread_order = Vec::new();
        let mut candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        let mut fallback_threads: HashMap<String, Option<String>> = HashMap::new();
        let rows = stmt.query_map(params![session_id, root], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, Option<String>>(1)?,
                row.get::<_, Option<String>>(2)?,
                row.get::<_, Option<String>>(3)?,
                row.get::<_, Option<String>>(4)?,
            ))
        })?;
        for row in rows {
            let (tid, parent_thread_id, item_thread, item_id, item_turn) = row?;
            thread_order.push(tid.clone());
            if let (Some(thread), Some(item), Some(turn)) = (item_thread, item_id, item_turn) {
                candidates.insert(tid, vec![ParentItem { thread, item, turn }]);
            } else {
                fallback_threads.insert(tid, parent_thread_id);
            }
        }
        if !fallback_threads.is_empty() {
            let mut sub_stmt = conn.prepare_cached(
                "SELECT json_extract(p.data, '$.childThreadId'), p.thread_id, p.id, p.turn_id
                 FROM items p
                 WHERE p.session_id = ?1
                   AND p.kind = 'subagent'
                   AND json_valid(p.data)
                   AND json_type(p.data, '$.childThreadId') = 'text'
                 ORDER BY p.rowid ASC",
            )?;
            let sub_rows = sub_stmt.query_map(params![session_id], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                ))
            })?;
            for row in sub_rows {
                let (child_id, thread, item, turn) = row?;
                let Some(required_parent) = fallback_threads.get(&child_id) else {
                    continue;
                };
                if thread == child_id {
                    continue;
                }
                if required_parent
                    .as_deref()
                    .is_some_and(|expected| expected != thread)
                {
                    continue;
                }
                candidates
                    .entry(child_id)
                    .or_default()
                    .push(ParentItem { thread, item, turn });
            }
        }
        Ok(Self {
            resolved: resolve_thread_owners(root, &thread_order, &candidates),
        })
    }

    fn get(&self, id: &str) -> Option<&ParentItem> {
        self.resolved.get(id)
    }
}

fn resolve_thread_owners(
    root: &str,
    thread_order: &[String],
    candidates: &HashMap<String, Vec<ParentItem>>,
) -> HashMap<String, ParentItem> {
    resolve_thread_owners_with_metrics(root, thread_order, candidates).0
}

fn resolve_thread_owners_with_metrics(
    root: &str,
    thread_order: &[String],
    candidates: &HashMap<String, Vec<ParentItem>>,
) -> (HashMap<String, ParentItem>, usize) {
    let mut node_ids: Vec<&str> = Vec::with_capacity(thread_order.len());
    let mut id_to_idx: HashMap<&str, usize> = HashMap::with_capacity(thread_order.len());
    for tid in thread_order {
        let id = tid.as_str();
        if id == root || id_to_idx.contains_key(id) {
            continue;
        }
        id_to_idx.insert(id, node_ids.len());
        node_ids.push(id);
    }
    let n = node_ids.len();
    if n == 0 {
        return (HashMap::new(), 0);
    }

    let mut adj: Vec<Vec<OwnerEdge<'_>>> = Vec::with_capacity(n);
    let mut rev: Vec<Vec<usize>> = vec![Vec::new(); n];
    let mut reachable = vec![false; n];
    let mut queue = VecDeque::new();
    let mut edge_visits: usize = 0;

    for (u, &id) in node_ids.iter().enumerate() {
        let mut edges = Vec::new();
        if let Some(raw_edges) = candidates.get(id) {
            edges.reserve(raw_edges.len());
            for edge in raw_edges {
                if edge.thread == root {
                    edges.push(OwnerEdge {
                        target: OwnerEdgeTarget::Root,
                        item: edge,
                    });
                    if !reachable[u] {
                        reachable[u] = true;
                        queue.push_back(u);
                    }
                } else if let Some(&target_idx) = id_to_idx.get(edge.thread.as_str()) {
                    edges.push(OwnerEdge {
                        target: OwnerEdgeTarget::Node(target_idx),
                        item: edge,
                    });
                    rev[target_idx].push(u);
                }
            }
        }
        adj.push(edges);
    }

    while let Some(parent) = queue.pop_front() {
        for &child in &rev[parent] {
            edge_visits += 1;
            if !reachable[child] {
                reachable[child] = true;
                queue.push_back(child);
            }
        }
    }

    let mut resolved_by_idx: Vec<Option<ParentItem>> = vec![None; n];
    let mut seen = vec![false; n];
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let mut visited_component: Vec<usize> = Vec::new();

    for start in 0..n {
        if !reachable[start] || resolved_by_idx[start].is_some() {
            continue;
        }
        stack.clear();
        visited_component.clear();
        seen[start] = true;
        stack.push((start, 0));
        visited_component.push(start);
        let mut found: Option<ParentItem> = None;

        while let Some((node, next_idx)) = stack.last_mut() {
            let node = *node;
            let edges = &adj[node];
            let mut pushed = false;
            while *next_idx < edges.len() {
                let edge = &edges[*next_idx];
                *next_idx += 1;
                edge_visits += 1;
                match edge.target {
                    OwnerEdgeTarget::Root => {
                        found = Some(edge.item.clone());
                        break;
                    }
                    OwnerEdgeTarget::Node(w) => {
                        if !reachable[w] {
                            continue;
                        }
                        if let Some(owner) = &resolved_by_idx[w] {
                            found = Some(owner.clone());
                            break;
                        }
                        if !seen[w] {
                            seen[w] = true;
                            stack.push((w, 0));
                            visited_component.push(w);
                            pushed = true;
                            break;
                        }
                    }
                }
            }
            if found.is_some() {
                break;
            }
            if !pushed {
                stack.pop();
            }
        }

        if let Some(owner) = found {
            for &node in &visited_component {
                resolved_by_idx[node] = Some(owner.clone());
            }
        }
    }

    let mut resolved = HashMap::new();
    for (idx, owner) in resolved_by_idx.into_iter().enumerate() {
        if let Some(owner) = owner {
            resolved.insert(node_ids[idx].to_owned(), owner);
        }
    }
    (resolved, edge_visits)
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::write_usage::RecordTurnUsageInput;

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    fn record_cost_probe_turn(
        db: &DeskDb,
        session_id: &str,
        turn_id: &str,
        provider: &str,
        model: &str,
    ) {
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: session_id.to_string(),
            turn_id: turn_id.to_string(),
            thread_id: format!("th-{turn_id}"),
            project_id: None,
            provider: provider.to_string(),
            account_id: None,
            model: model.to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 100_000,
            output_tokens: 10_000,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-12-10T10:00:00Z".to_string()),
            last_context_tokens: None,
            ..Default::default()
        })
        .expect("insert cost probe turn");
    }

    fn csv_cost_cells(csv: &str, turn_id: &str) -> (String, String) {
        let mut lines = csv.lines();
        let header: Vec<&str> = lines.next().expect("csv header").split(',').collect();
        let column = |name: &str| {
            header
                .iter()
                .position(|h| *h == name)
                .unwrap_or_else(|| panic!("missing csv column {name}"))
        };
        let (turn_idx, cost_idx, source_idx) =
            (column("turnId"), column("costUsd"), column("costSource"));
        let cells: Vec<&str> = lines
            .map(|line| line.split(',').collect::<Vec<_>>())
            .find(|cells| cells.get(turn_idx) == Some(&turn_id))
            .unwrap_or_else(|| panic!("missing csv row for {turn_id}"));
        (cells[cost_idx].to_string(), cells[source_idx].to_string())
    }

    #[test]
    fn unpriced_default_and_unknown_model_turns_have_null_cost_and_count_once() {
        use af_protocol::providers::ProviderId;
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let cases: Vec<(&str, &str)> = ["default", "mystery-model-9"]
            .into_iter()
            .flat_map(|model| ProviderId::ALL.iter().map(move |p| (p.id(), model)))
            .collect();
        for (idx, (provider, model)) in cases.iter().enumerate() {
            let sid = format!("s-unpriced-{idx}");
            let tid = format!("t-unpriced-{idx}");
            record_cost_probe_turn(&db, &sid, &tid, provider, model);

            let summary = db.usage_session(&sid).expect("usage session");
            assert_eq!(summary.totals.turns, 1, "{provider}/{model}");
            assert_eq!(summary.totals.unpriced_turns, 1, "{provider}/{model}");
            assert_eq!(summary.totals.cost_usd, 0.0, "{provider}/{model}");
            assert_eq!(summary.totals.estimated_cost_usd, 0.0, "{provider}/{model}");

            let csv = db
                .usage_csv_with_tz("2026-12-10", "2026-12-10", None, 0)
                .expect("csv");
            assert_eq!(
                csv_cost_cells(&csv, &tid),
                (String::new(), "unpriced".to_string()),
                "{provider}/{model}"
            );
        }
    }

    fn seed_af_session(
        conn: &Connection,
        session_id: &str,
        project_id: Option<&str>,
        status: &str,
        af_run: Option<&str>,
        af_task: Option<&str>,
    ) {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, af_run, af_task)
             VALUES (?1, ?2, 'agent', 'user', 'af run usage test', ?1, 'write', 'codex', 'gpt-5.4', 'standard', ?3, '/tmp', '2026-12-10T09:00:00Z', '2026-12-10T09:00:00Z', ?4, ?5)",
            params![session_id, project_id, status, af_run, af_task],
        )
        .expect("insert session");
    }

    #[test]
    fn af_run_breakdown_sums_sessions_uses_projection_done_and_nulls_unpriced_cost() {
        let temp_dir =
            std::env::temp_dir().join(format!("af-run-usage-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&temp_dir).expect("mkdir");
        let db =
            DeskDb::open(&temp_dir.join("desk.db"), Some(&migrations_dir())).expect("open desk db");

        let proj_conn =
            Connection::open(temp_dir.join("projection.db")).expect("open projection.db");
        proj_conn
            .execute_batch(
                "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
                 CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
                 CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
                 CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
                 INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES
                   ('proj-1', 'run-done', 'issue:1', 'DONE', 'done', '{\"run\":\"run-done\",\"desired\":\"done\",\"card_state\":\"DONE\"}'),
                   ('proj-1', 'run-unpriced', 'issue:2', 'PR_OPEN', 'done', '{\"run\":\"run-unpriced\",\"desired\":\"done\",\"card_state\":\"PR_OPEN\"}'),
                   ('proj-1', 'run-live', 'issue:3', 'DONE', 'live', '{\"run\":\"run-live\",\"desired\":\"live\",\"card_state\":\"DONE\"}');",
            )
            .expect("seed projection.db");
        drop(proj_conn);

        db.with_conn(|conn| {
            seed_af_session(
                conn,
                "s-1",
                Some("proj-1"),
                "done",
                Some("run-done"),
                Some("task-a"),
            );
            seed_af_session(
                conn,
                "s-2",
                Some("proj-1"),
                "done",
                Some("run-done"),
                Some("task-a"),
            );
            seed_af_session(
                conn,
                "s-3",
                Some("proj-1"),
                "done",
                Some("run-unpriced"),
                Some("task-b"),
            );
            seed_af_session(
                conn,
                "s-4",
                Some("proj-1"),
                "done",
                Some("run-live"),
                Some("task-c"),
            );
            seed_af_session(conn, "s-plain", Some("proj-1"), "done", None, None);
            Ok(())
        })
        .expect("seed sessions");

        record_cost_probe_turn(&db, "s-1", "t-1", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-2", "t-2", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-3", "t-3", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-3", "t-4", "agy", "mystery-model-9");
        record_cost_probe_turn(&db, "s-4", "t-5", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-plain", "t-6", "codex", "gpt-5.4");

        let bd = db
            .usage_af_run_breakdown_with_tz("2026-12-10", "2026-12-10", None, 0)
            .expect("breakdown");

        assert_eq!(bd.runs.len(), 3);
        let r_done = bd
            .runs
            .iter()
            .find(|r| r.af_run == "run-done")
            .expect("run-done");
        assert!(r_done.completed);
        assert_eq!(r_done.sessions, 2);
        assert_eq!(r_done.turns, 2);
        assert_eq!(r_done.total_tokens, 220_000);
        assert_eq!(r_done.cost_usd, Some(0.8));
        assert_eq!(r_done.known_cost_usd, 0.8);
        assert_eq!(r_done.unpriced_turns, 0);

        let r_unpriced = bd
            .runs
            .iter()
            .find(|r| r.af_run == "run-unpriced")
            .expect("run-unpriced");
        assert!(r_unpriced.completed);
        assert_eq!(r_unpriced.total_tokens, 220_000);
        assert_eq!(r_unpriced.cost_usd, None);
        assert_eq!(r_unpriced.known_cost_usd, 0.4);
        assert_eq!(r_unpriced.unpriced_turns, 1);

        let r_live = bd
            .runs
            .iter()
            .find(|r| r.af_run == "run-live")
            .expect("run-live");
        assert!(!r_live.completed);
        assert_eq!(r_live.total_tokens, 110_000);
        assert_eq!(r_live.cost_usd, Some(0.4));

        assert_eq!(bd.tasks.len(), 3);
        let t_b = bd
            .tasks
            .iter()
            .find(|t| t.af_task == "task-b")
            .expect("task-b");
        assert!(t_b.completed);
        assert_eq!(t_b.cost_usd, None);
        assert_eq!(t_b.known_cost_usd, 0.4);
        assert_eq!(t_b.unpriced_turns, 1);

        let t_c = bd
            .tasks
            .iter()
            .find(|t| t.af_task == "task-c")
            .expect("task-c");
        assert!(!t_c.completed);

        assert_eq!(bd.summary.total_runs, 3);
        assert_eq!(bd.summary.completed_runs, 2);
        assert_eq!(bd.summary.total_tasks, 3);
        assert_eq!(bd.summary.completed_tasks, 2);
        assert_eq!(bd.summary.total_tokens, 550_000);
        assert_eq!(bd.summary.completed_run_tokens, 440_000);
        assert_eq!(bd.summary.completed_task_tokens, 440_000);
        assert_eq!(bd.summary.tokens_per_completed_run, Some(220_000.0));
        assert_eq!(bd.summary.tokens_per_completed_task, Some(220_000.0));
        assert_eq!(bd.summary.cost_usd, None);
        assert_eq!(bd.summary.known_cost_usd, 1.6);
        assert_eq!(bd.summary.unpriced_turns, 1);

        let empty_bd = db
            .usage_af_run_breakdown_with_tz("2026-12-11", "2026-12-11", None, 0)
            .expect("empty breakdown");
        assert_eq!(empty_bd.summary.completed_runs, 0);
        assert_eq!(empty_bd.summary.tokens_per_completed_run, None);
        assert_eq!(empty_bd.summary.tokens_per_completed_task, None);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn resolve_thread_owners_64_to_1000_mutual_cycle_linear_visits() {
        let root_edge = |item: &str, turn: &str| ParentItem {
            thread: "root".to_string(),
            item: item.to_string(),
            turn: turn.to_string(),
        };
        let node_edge = |thread: String, item: &str, turn: &str| ParentItem {
            thread,
            item: item.to_string(),
            turn: turn.to_string(),
        };

        let mut measured = Vec::new();
        for n in [64usize, 128, 256, 512, 1000] {
            let mut thread_order = Vec::with_capacity(n);
            let mut candidates: HashMap<String, Vec<ParentItem>> = HashMap::with_capacity(n);
            for i in 1..=n {
                let id = format!("A{i}");
                thread_order.push(id.clone());
                let mut edges = Vec::new();
                if i == 1 {
                    edges.push(node_edge("A2".to_string(), "sub-a2-to-a1", "tu-a2"));
                    edges.push(root_edge("sub-root-to-a1", "tu-root-1"));
                } else if i < n {
                    edges.push(node_edge(
                        format!("A{}", i + 1),
                        &format!("sub-next-{i}"),
                        &format!("tu-next-{i}"),
                    ));
                    edges.push(node_edge(
                        format!("A{}", i - 1),
                        &format!("sub-prev-{i}"),
                        &format!("tu-prev-{i}"),
                    ));
                } else {
                    edges.push(node_edge(
                        format!("A{}", i - 1),
                        &format!("sub-prev-{i}"),
                        &format!("tu-prev-{i}"),
                    ));
                }
                candidates.insert(id, edges);
            }
            let total_edges: usize = candidates.values().map(Vec::len).sum();
            assert_eq!(total_edges, 2 * n - 1);

            let expected = root_edge("sub-root-to-a1", "tu-root-1");
            for reversed in [false, true] {
                let order: Vec<String> = if reversed {
                    thread_order.iter().rev().cloned().collect()
                } else {
                    thread_order.clone()
                };
                let (resolved, edge_visits) =
                    resolve_thread_owners_with_metrics("root", &order, &candidates);
                assert_eq!(resolved.len(), n);
                for id in &thread_order {
                    assert_eq!(resolved.get(id), Some(&expected));
                }
                assert!(
                    edge_visits <= 2 * total_edges,
                    "expected linear O(V+E) edge visits for n={n} (reversed={reversed}), got {edge_visits} > {}",
                    2 * total_edges
                );
                if !reversed {
                    measured.push((n, total_edges, edge_visits));
                }
            }
        }
        assert_eq!(
            measured,
            vec![
                (64, 127, 253),
                (128, 255, 509),
                (256, 511, 1021),
                (512, 1023, 2045),
                (1000, 1999, 3997),
            ]
        );

        let n_dead = 1000usize;
        let mut dead_order = Vec::with_capacity(n_dead);
        let mut dead_candidates: HashMap<String, Vec<ParentItem>> = HashMap::with_capacity(n_dead);
        for i in 1..=n_dead {
            let id = format!("D{i}");
            dead_order.push(id.clone());
            let mut edges = Vec::new();
            if i < n_dead {
                edges.push(node_edge(
                    format!("D{}", i + 1),
                    &format!("d-next-{i}"),
                    &format!("tu-d-next-{i}"),
                ));
            }
            if i > 1 {
                edges.push(node_edge(
                    format!("D{}", i - 1),
                    &format!("d-prev-{i}"),
                    &format!("tu-d-prev-{i}"),
                ));
            }
            dead_candidates.insert(id, edges);
        }
        let dead_edges: usize = dead_candidates.values().map(Vec::len).sum();
        let (dead_resolved, dead_visits) =
            resolve_thread_owners_with_metrics("root", &dead_order, &dead_candidates);
        assert!(dead_resolved.is_empty());
        assert!(dead_visits <= 2 * dead_edges);
        assert_eq!(dead_visits, 0);
    }

    #[test]
    fn resolve_thread_owners_multi_exit_preserves_existing_parent_and_candidate_priority() {
        fn reference_dfs_resolve(
            root: &str,
            thread_order: &[String],
            candidates: &HashMap<String, Vec<ParentItem>>,
        ) -> (HashMap<String, ParentItem>, usize) {
            let mut rev: HashMap<&str, Vec<&str>> = HashMap::new();
            for (child, edges) in candidates {
                for edge in edges {
                    rev.entry(edge.thread.as_str())
                        .or_default()
                        .push(child.as_str());
                }
            }
            let mut reachable: HashSet<&str> = HashSet::from([root]);
            let mut queue = std::collections::VecDeque::from([root]);
            while let Some(parent) = queue.pop_front() {
                if let Some(children) = rev.get(parent) {
                    for &child in children {
                        if reachable.insert(child) {
                            queue.push_back(child);
                        }
                    }
                }
            }
            let mut resolved: HashMap<String, ParentItem> = HashMap::new();
            let mut visits = 0usize;
            for start in thread_order {
                let start_id = start.as_str();
                if start_id == root
                    || !reachable.contains(start_id)
                    || resolved.contains_key(start_id)
                {
                    continue;
                }
                let mut stack: Vec<(&str, usize)> = vec![(start_id, 0)];
                let mut seen: HashSet<&str> = HashSet::from([start_id]);
                let mut found: Option<ParentItem> = None;
                while let Some((node, next_idx)) = stack.last_mut() {
                    let node_id = *node;
                    let Some(edges) = candidates.get(node_id) else {
                        stack.pop();
                        continue;
                    };
                    let mut pushed = false;
                    while *next_idx < edges.len() {
                        let edge = &edges[*next_idx];
                        *next_idx += 1;
                        visits += 1;
                        if edge.thread == root {
                            found = Some(edge.clone());
                            break;
                        }
                        if !reachable.contains(edge.thread.as_str()) {
                            continue;
                        }
                        if let Some(owner) = resolved.get(&edge.thread) {
                            found = Some(owner.clone());
                            break;
                        }
                        if seen.insert(edge.thread.as_str()) {
                            stack.push((edge.thread.as_str(), 0));
                            pushed = true;
                            break;
                        }
                    }
                    if found.is_some() {
                        break;
                    }
                    if !pushed {
                        stack.pop();
                    }
                }
                if let Some(owner) = found {
                    for (node_id, _) in stack {
                        resolved.insert(node_id.to_owned(), owner.clone());
                    }
                }
            }
            (resolved, visits)
        }

        let root_edge = |item: &str, turn: &str| ParentItem {
            thread: "root".to_string(),
            item: item.to_string(),
            turn: turn.to_string(),
        };
        let node_edge = |thread: String, item: &str, turn: &str| ParentItem {
            thread,
            item: item.to_string(),
            turn: turn.to_string(),
        };

        let mut pair_candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        pair_candidates.insert(
            "A".to_string(),
            vec![
                node_edge("B".to_string(), "b-to-a", "tu-b"),
                root_edge("root-a", "tu1"),
            ],
        );
        pair_candidates.insert(
            "B".to_string(),
            vec![
                node_edge("A".to_string(), "a-to-b", "tu-a"),
                root_edge("root-b", "tu2"),
            ],
        );
        let pair_order = vec!["A".to_string(), "B".to_string()];
        let (pair_scc, _) =
            resolve_thread_owners_with_metrics("root", &pair_order, &pair_candidates);
        let (pair_ref, _) = reference_dfs_resolve("root", &pair_order, &pair_candidates);
        assert_eq!(pair_scc, pair_ref);
        assert_eq!(pair_scc.get("A"), Some(&root_edge("root-b", "tu2")));
        assert_eq!(pair_scc.get("B"), Some(&root_edge("root-b", "tu2")));

        let mut trio_candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        trio_candidates.insert(
            "A".to_string(),
            vec![
                node_edge("B".to_string(), "b-to-a", "tu-b"),
                root_edge("root-a", "tu1"),
            ],
        );
        trio_candidates.insert(
            "B".to_string(),
            vec![
                node_edge("C".to_string(), "c-to-b", "tu-c"),
                node_edge("A".to_string(), "a-to-b", "tu-a"),
            ],
        );
        trio_candidates.insert(
            "C".to_string(),
            vec![
                node_edge("A".to_string(), "a-to-c", "tu-a"),
                root_edge("root-c", "tu2"),
            ],
        );
        let trio_order = vec!["A".to_string(), "B".to_string(), "C".to_string()];
        let (trio_scc, _) =
            resolve_thread_owners_with_metrics("root", &trio_order, &trio_candidates);
        let (trio_ref, _) = reference_dfs_resolve("root", &trio_order, &trio_candidates);
        assert_eq!(trio_scc, trio_ref);
        assert_eq!(trio_scc.get("A"), Some(&root_edge("root-c", "tu2")));
        assert_eq!(trio_scc.get("B"), Some(&root_edge("root-c", "tu2")));
        assert_eq!(trio_scc.get("C"), Some(&root_edge("root-c", "tu2")));

        let mut shared_candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        shared_candidates.insert(
            "A".to_string(),
            vec![
                root_edge("root-a", "tu1"),
                node_edge("C".to_string(), "c-to-a", "tu-c"),
            ],
        );
        shared_candidates.insert(
            "B".to_string(),
            vec![
                root_edge("root-b", "tu2"),
                node_edge("C".to_string(), "c-to-b", "tu-c"),
            ],
        );
        shared_candidates.insert(
            "C".to_string(),
            vec![
                node_edge("B".to_string(), "b-to-c", "tu-b"),
                node_edge("A".to_string(), "a-to-c", "tu-a"),
            ],
        );
        let (shared_scc, _) =
            resolve_thread_owners_with_metrics("root", &trio_order, &shared_candidates);
        let (shared_ref, _) = reference_dfs_resolve("root", &trio_order, &shared_candidates);
        assert_eq!(shared_scc, shared_ref);
        assert_eq!(shared_scc.get("A"), Some(&root_edge("root-a", "tu1")));
        assert_eq!(shared_scc.get("B"), Some(&root_edge("root-b", "tu2")));
        assert_eq!(shared_scc.get("C"), Some(&root_edge("root-b", "tu2")));

        let mut direct_candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        direct_candidates.insert(
            "A".to_string(),
            vec![
                root_edge("root-a", "tu1"),
                node_edge("B".to_string(), "b-to-a", "tu-b"),
            ],
        );
        direct_candidates.insert(
            "B".to_string(),
            vec![
                node_edge("A".to_string(), "a-to-b", "tu-a"),
                root_edge("root-b", "tu2"),
            ],
        );
        let (direct_scc, _) =
            resolve_thread_owners_with_metrics("root", &pair_order, &direct_candidates);
        let (direct_ref, _) = reference_dfs_resolve("root", &pair_order, &direct_candidates);
        assert_eq!(direct_scc, direct_ref);
        assert_eq!(direct_scc.get("A"), Some(&root_edge("root-a", "tu1")));
        assert_eq!(direct_scc.get("B"), Some(&root_edge("root-a", "tu1")));

        let mut self_loop_candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        self_loop_candidates.insert(
            "A".to_string(),
            vec![
                node_edge("A".to_string(), "self-a", "tu-a"),
                root_edge("root-a", "tu1"),
                node_edge("B".to_string(), "b-to-a", "tu-b"),
            ],
        );
        self_loop_candidates.insert(
            "B".to_string(),
            vec![
                node_edge("A".to_string(), "a-to-b", "tu-a"),
                root_edge("root-b", "tu2"),
            ],
        );
        let (self_loop_scc, _) =
            resolve_thread_owners_with_metrics("root", &pair_order, &self_loop_candidates);
        let (self_loop_ref, _) = reference_dfs_resolve("root", &pair_order, &self_loop_candidates);
        assert_eq!(self_loop_scc, self_loop_ref);
        assert_eq!(self_loop_scc.get("A"), Some(&root_edge("root-a", "tu1")));
        assert_eq!(self_loop_scc.get("B"), Some(&root_edge("root-a", "tu1")));

        let n_multi = 1000usize;
        let mut endpoint_order = Vec::with_capacity(n_multi);
        let mut endpoint_candidates: HashMap<String, Vec<ParentItem>> =
            HashMap::with_capacity(n_multi);
        for i in 1..=n_multi {
            let id = format!("M{i}");
            endpoint_order.push(id.clone());
            let mut edges = Vec::new();
            if i == 1 {
                edges.push(node_edge("M2".to_string(), "m2-to-m1", "tu-m2"));
                edges.push(root_edge("root-m1", "tu-root-1"));
            } else if i < n_multi {
                edges.push(node_edge(
                    format!("M{}", i + 1),
                    &format!("m-next-{i}"),
                    &format!("tu-m-next-{i}"),
                ));
                edges.push(node_edge(
                    format!("M{}", i - 1),
                    &format!("m-prev-{i}"),
                    &format!("tu-m-prev-{i}"),
                ));
            } else {
                edges.push(node_edge(
                    format!("M{}", i - 1),
                    &format!("m-prev-{i}"),
                    &format!("tu-m-prev-{i}"),
                ));
                edges.push(root_edge("root-m1000", "tu-root-2"));
            }
            endpoint_candidates.insert(id, edges);
        }
        let endpoint_edges: usize = endpoint_candidates.values().map(Vec::len).sum();
        let (endpoint_scc, endpoint_visits) =
            resolve_thread_owners_with_metrics("root", &endpoint_order, &endpoint_candidates);
        let (endpoint_ref, _) =
            reference_dfs_resolve("root", &endpoint_order, &endpoint_candidates);
        assert_eq!(endpoint_scc, endpoint_ref);
        assert_eq!(endpoint_scc.len(), n_multi);
        assert_eq!(
            endpoint_scc.get("M1"),
            Some(&root_edge("root-m1000", "tu-root-2"))
        );
        assert!(
            endpoint_visits <= 3 * endpoint_edges,
            "expected linear O(V+E) visits for endpoint multi-exit 1000-node cycle, got {endpoint_visits} > {}",
            3 * endpoint_edges
        );

        let mut mid_candidates = endpoint_candidates.clone();
        mid_candidates.get_mut("M1000").expect("M1000").pop();
        mid_candidates
            .get_mut("M500")
            .expect("M500")
            .push(root_edge("root-m500", "tu-root-500"));
        let mid_edges: usize = mid_candidates.values().map(Vec::len).sum();
        let (mid_scc, mid_visits) =
            resolve_thread_owners_with_metrics("root", &endpoint_order, &mid_candidates);
        let (mid_ref, mid_ref_visits) =
            reference_dfs_resolve("root", &endpoint_order, &mid_candidates);
        assert_eq!(mid_scc, mid_ref);
        assert_eq!(
            mid_scc.get("M1"),
            Some(&root_edge("root-m500", "tu-root-500"))
        );
        assert_eq!(
            mid_scc.get("M1000"),
            Some(&root_edge("root-m500", "tu-root-500"))
        );
        assert!(mid_ref_visits > 200_000);
        assert!(
            mid_visits <= 5 * mid_edges,
            "expected linear O(V+E) visits for mid-cycle multi-exit 1000-node cycle, got {mid_visits} > {}",
            5 * mid_edges
        );

        let mut direct_tail_candidates: HashMap<String, Vec<ParentItem>> =
            HashMap::with_capacity(n_multi);
        for i in 1..=n_multi {
            let id = format!("M{i}");
            let mut edges = Vec::new();
            if i <= 500 {
                edges.push(root_edge(&format!("root-d{i}"), &format!("tu-d{i}")));
            }
            if i < n_multi {
                edges.push(node_edge(
                    format!("M{}", i + 1),
                    &format!("dt-next-{i}"),
                    &format!("tu-dt-next-{i}"),
                ));
            }
            if i > 1 {
                edges.push(node_edge(
                    format!("M{}", i - 1),
                    &format!("dt-prev-{i}"),
                    &format!("tu-dt-prev-{i}"),
                ));
            }
            direct_tail_candidates.insert(id, edges);
        }
        let direct_tail_edges: usize = direct_tail_candidates.values().map(Vec::len).sum();
        let (direct_tail_scc, direct_tail_visits) =
            resolve_thread_owners_with_metrics("root", &endpoint_order, &direct_tail_candidates);
        let (direct_tail_ref, direct_tail_ref_visits) =
            reference_dfs_resolve("root", &endpoint_order, &direct_tail_candidates);
        assert_eq!(direct_tail_scc, direct_tail_ref);
        assert_eq!(
            direct_tail_scc.get("M1"),
            Some(&root_edge("root-d1", "tu-d1"))
        );
        assert_eq!(
            direct_tail_scc.get("M500"),
            Some(&root_edge("root-d500", "tu-d500"))
        );
        assert_eq!(
            direct_tail_scc.get("M1000"),
            Some(&root_edge("root-d500", "tu-d500"))
        );
        assert!(direct_tail_ref_visits > 200_000);
        assert!(
            direct_tail_visits <= 2 * direct_tail_edges,
            "expected linear O(V+E) visits for direct-seed + tail cycle, got {direct_tail_visits} > {}",
            2 * direct_tail_edges
        );

        let mut min_a_candidates: HashMap<String, Vec<ParentItem>> = HashMap::new();
        min_a_candidates.insert(
            "A".to_string(),
            vec![node_edge("C".to_string(), "c-to-a", "tu-c")],
        );
        min_a_candidates.insert(
            "B".to_string(),
            vec![
                node_edge("C".to_string(), "c-to-b", "tu-c"),
                root_edge("root1", "tu1"),
            ],
        );
        min_a_candidates.insert(
            "C".to_string(),
            vec![
                node_edge("B".to_string(), "b-to-c", "tu-b"),
                root_edge("root2", "tu2"),
            ],
        );
        let (min_a_res, _) =
            resolve_thread_owners_with_metrics("root", &trio_order, &min_a_candidates);
        let (min_a_ref, _) = reference_dfs_resolve("root", &trio_order, &min_a_candidates);
        assert_eq!(min_a_res, min_a_ref);
        assert_eq!(min_a_res.get("A"), Some(&root_edge("root1", "tu1")));
        assert_eq!(min_a_res.get("B"), Some(&root_edge("root1", "tu1")));
        assert_eq!(min_a_res.get("C"), Some(&root_edge("root1", "tu1")));

        let mut min_b_candidates = min_a_candidates.clone();
        min_b_candidates.get_mut("C").expect("C").push(node_edge(
            "D".to_string(),
            "d-to-c",
            "tu-d",
        ));
        min_b_candidates.insert(
            "D".to_string(),
            vec![
                root_edge("root3", "tu3"),
                node_edge("A".to_string(), "a-to-d", "tu-a"),
            ],
        );
        let quad_order = vec![
            "A".to_string(),
            "B".to_string(),
            "C".to_string(),
            "D".to_string(),
        ];
        let (min_b_res, _) =
            resolve_thread_owners_with_metrics("root", &quad_order, &min_b_candidates);
        let (min_b_ref, _) = reference_dfs_resolve("root", &quad_order, &min_b_candidates);
        assert_eq!(min_b_res, min_b_ref);
        assert_eq!(min_b_res.get("A"), Some(&root_edge("root1", "tu1")));
        assert_eq!(min_b_res.get("B"), Some(&root_edge("root1", "tu1")));
        assert_eq!(min_b_res.get("C"), Some(&root_edge("root1", "tu1")));
        assert_eq!(min_b_res.get("D"), Some(&root_edge("root3", "tu3")));

        let n_adv = 1000usize;
        let mut adv_a_order = Vec::with_capacity(n_adv);
        let mut adv_a_candidates: HashMap<String, Vec<ParentItem>> = HashMap::with_capacity(n_adv);
        for i in 0..n_adv {
            let id = format!("AA{i}");
            adv_a_order.push(id.clone());
            let mut edges = Vec::new();
            if i == 0 {
                edges.push(root_edge("adv-a-root1", "tu-adv-1"));
                edges.push(node_edge("AA1".to_string(), "aa-1-0", "tu-aa-1"));
            } else if i + 1 < n_adv {
                edges.push(node_edge(
                    format!("AA{}", i - 1),
                    &format!("aa-prev-{i}"),
                    &format!("tu-aa-prev-{i}"),
                ));
                edges.push(node_edge(
                    format!("AA{}", i + 1),
                    &format!("aa-next-{i}"),
                    &format!("tu-aa-next-{i}"),
                ));
                edges.push(root_edge("adv-a-root2", "tu-adv-2"));
            } else {
                edges.push(node_edge(
                    format!("AA{}", i - 1),
                    &format!("aa-prev-{i}"),
                    &format!("tu-aa-prev-{i}"),
                ));
                edges.push(root_edge("adv-a-root2", "tu-adv-2"));
            }
            adv_a_candidates.insert(id, edges);
        }
        let adv_a_edges: usize = adv_a_candidates.values().map(Vec::len).sum();
        assert_eq!(adv_a_edges, 2998);
        let (adv_a_res, adv_a_visits) =
            resolve_thread_owners_with_metrics("root", &adv_a_order, &adv_a_candidates);
        let (adv_a_ref, _) = reference_dfs_resolve("root", &adv_a_order, &adv_a_candidates);
        assert_eq!(adv_a_res, adv_a_ref);
        assert_eq!(
            adv_a_res.get("AA999"),
            Some(&root_edge("adv-a-root1", "tu-adv-1"))
        );
        assert_eq!(adv_a_visits, 2998);
        assert!(adv_a_visits <= 2 * adv_a_edges);

        let m_adv = n_adv / 2;
        let mut adv_b_order = Vec::with_capacity(n_adv);
        let mut adv_b_candidates: HashMap<String, Vec<ParentItem>> = HashMap::with_capacity(n_adv);
        for i in 0..m_adv {
            let a_id = format!("BA{i}");
            let b_id = format!("BB{i}");
            adv_b_order.push(a_id.clone());
            adv_b_order.push(b_id.clone());
            let mut a_edges = vec![
                node_edge(
                    b_id.clone(),
                    &format!("bb-to-ba-{i}"),
                    &format!("tu-bb-{i}"),
                ),
                root_edge(
                    if i % 2 == 0 {
                        "adv-b-root0"
                    } else {
                        "adv-b-root1"
                    },
                    if i % 2 == 0 { "tu-b0" } else { "tu-b1" },
                ),
            ];
            if i + 1 < m_adv {
                a_edges.push(node_edge(
                    format!("BA{}", i + 1),
                    &format!("ba-next-{i}"),
                    &format!("tu-ba-next-{i}"),
                ));
            }
            if i > 0 {
                a_edges.push(node_edge(
                    format!("BA{}", i - 1),
                    &format!("ba-prev-{i}"),
                    &format!("tu-ba-prev-{i}"),
                ));
            }
            adv_b_candidates.insert(a_id.clone(), a_edges);
            adv_b_candidates.insert(
                b_id,
                vec![node_edge(
                    a_id,
                    &format!("ba-to-bb-{i}"),
                    &format!("tu-ba-{i}"),
                )],
            );
        }
        let adv_b_edges: usize = adv_b_candidates.values().map(Vec::len).sum();
        assert_eq!(adv_b_edges, 2498);
        let (adv_b_res, adv_b_visits) =
            resolve_thread_owners_with_metrics("root", &adv_b_order, &adv_b_candidates);
        let (adv_b_ref, _) = reference_dfs_resolve("root", &adv_b_order, &adv_b_candidates);
        assert_eq!(adv_b_res, adv_b_ref);
        assert_eq!(adv_b_visits, 3498);
        assert!(adv_b_visits <= 2 * adv_b_edges);

        let mut rng_state: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut next_u64 = || -> u64 {
            rng_state = rng_state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut z = rng_state;
            z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            z ^ (z >> 31)
        };
        for case_idx in 0..5000usize {
            let n_rand = 3 + (next_u64() as usize % 5);
            let order: Vec<String> = (0..n_rand).map(|i| format!("N{i}")).collect();
            let mut cands: HashMap<String, Vec<ParentItem>> = HashMap::with_capacity(n_rand);
            for (u, u_id) in order.iter().enumerate() {
                let deg = next_u64() as usize % 5;
                let mut edges = Vec::with_capacity(deg);
                for e_idx in 0..deg {
                    let pick = next_u64() as usize % (n_rand + 4);
                    if pick < n_rand {
                        edges.push(node_edge(
                            order[pick].clone(),
                            &format!("e-{case_idx}-{u}-{e_idx}"),
                            &format!("t-{u}-{e_idx}"),
                        ));
                    } else if pick < n_rand + 3 {
                        let root_idx = pick - n_rand;
                        edges.push(root_edge(
                            &format!("r-{root_idx}"),
                            &format!("rtu-{root_idx}"),
                        ));
                    } else {
                        edges.push(node_edge(
                            "ghost".to_string(),
                            &format!("g-{u}-{e_idx}"),
                            "tu-ghost",
                        ));
                    }
                }
                cands.insert(u_id.clone(), edges);
            }
            let total_edges: usize = cands.values().map(Vec::len).sum();
            let (got, visits) = resolve_thread_owners_with_metrics("root", &order, &cands);
            let (expected_ref, _) = reference_dfs_resolve("root", &order, &cands);
            assert_eq!(
                got, expected_ref,
                "mismatch on random graph case {case_idx}"
            );
            assert!(
                visits <= 2 * total_edges,
                "non-linear visits on random graph case {case_idx}: {visits} > {}",
                2 * total_edges
            );
        }
    }

    #[test]
    fn list_visible_sessions_by_ids_filters_visibility_archives_and_large_json_lists() {
        use af_protocol::providers::ProviderId;

        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let provider = ProviderId::ALL[0].id();
        db.with_conn(|conn| {
            let insert = |id: &str, role: &str, archived: Option<&str>, deleted: Option<&str>| {
                conn.execute(
                    "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, archived_at, deleted_at)
                     VALUES (?1, 'proj-1', ?2, 'user', 'ids lookup test', ?1, 'write', ?3, 'm1', 'standard', 'idle', '/tmp', '2026-12-10T09:00:00Z', '2026-12-10T09:00:00Z', ?4, ?5)",
                    params![id, role, provider, archived, deleted],
                )
                .expect("insert session");
            };
            insert("s-active", "agent", None, None);
            insert("s-archived", "agent", Some("2026-12-10T10:00:00Z"), None);
            insert("s-unrequested", "agent", None, None);
            insert(
                "s-deleted",
                "agent",
                Some("2026-12-10T10:00:00Z"),
                Some("2026-12-10T11:00:00Z"),
            );
            insert("s-unknown-role", "bogus_role", None, None);
            Ok(())
        })
        .expect("seed sessions");

        let default_ids: Vec<String> = db
            .list_visible_sessions(None, None, None, false)
            .expect("list default")
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert!(default_ids.contains(&"s-active".to_string()));
        assert!(default_ids.contains(&"s-unrequested".to_string()));
        assert!(!default_ids.contains(&"s-archived".to_string()));

        let mut lookup: Vec<String> = vec![
            "s-active".to_string(),
            "s-archived".to_string(),
            "s-deleted".to_string(),
            "s-unknown-role".to_string(),
            "s-missing".to_string(),
            "s-active' OR 1=1 --".to_string(),
        ];
        lookup.extend((0..1050).map(|idx| format!("s-pad-{idx}")));
        let mut found: Vec<String> = db
            .list_visible_sessions_by_ids(&lookup, None, None, None)
            .expect("list by ids")
            .into_iter()
            .map(|s| s.id)
            .collect();
        found.sort();
        assert_eq!(
            found,
            vec!["s-active".to_string(), "s-archived".to_string()]
        );

        let empty = db
            .list_visible_sessions_by_ids(&[], None, None, None)
            .expect("empty ids");
        assert!(empty.is_empty());
        assert!(matches!(
            db.list_visible_sessions_by_ids(&[], None, Some("bogus_role"), None),
            Err(DbError::InvalidInput { .. })
        ));
    }

    #[test]
    fn batched_open_question_hydration_and_session_project_lookup_match_semantics() {
        let dir = std::env::temp_dir().join(format!("af-batch-read-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");
        let (s1, _) = db
            .create_session(
                &serde_json::json!({ "cwd": dir.display().to_string() }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("s1");
        let (s2, _) = db
            .create_session(
                &serde_json::json!({ "cwd": dir.display().to_string() }),
                crate::UsageInitiatorKind::Unknown,
            )
            .expect("s2");
        db.with_conn(|conn| {
            let now = "2026-12-29T00:00:00Z";
            for (sid, tid, trid, item_id, req_id, turn_status) in [
                (&s1.id, "th-1", "tr-1", "it-1", "req-1", "running"),
                (&s2.id, "th-2", "tr-2", "it-2", "req-2", "completed"),
            ] {
                conn.execute(
                    "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
                    params![sid, tid, now],
                )?;
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, ?2, ?3, ?4, ?5)",
                    params![sid, trid, tid, turn_status, now],
                )?;
                let data = serde_json::json!({
                    "kind": "user_question",
                    "requestId": req_id,
                    "questions": [{
                        "id": "choice",
                        "question": "Pick one",
                        "options": [{ "label": "Yes" }, { "label": "No" }]
                    }]
                })
                .to_string();
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, 1, 'user_question', 'in_progress', ?5, ?6, ?6)",
                    params![sid, item_id, tid, trid, data, now],
                )?;
                conn.execute(
                    "INSERT INTO inbox_items (id, kind, status, priority, notify, title, session_id, thread_id, item_id, request_id, attempts, created_at, updated_at) \
                     VALUES (?1, 'question', 'open', 'normal', 'needs_you', 'Need input', ?2, ?3, ?4, ?5, 0, ?6, ?6)",
                    params![format!("inb-{req_id}"), sid, tid, item_id, req_id, now],
                )?;
            }
            Ok(())
        })
        .expect("seed");

        let inbox = db
            .list_inbox_for_session(Some("open"), None, None, None, 50)
            .expect("list inbox");
        let active = inbox.iter().find(|i| i.id == "inb-req-1").expect("active");
        let inactive = inbox
            .iter()
            .find(|i| i.id == "inb-req-2")
            .expect("inactive");
        assert!(active.questions.is_some());
        assert!(inactive.questions.is_none());

        let mut lookup = vec![s1.id.clone(), s2.id.clone(), "missing".to_string()];
        lookup.extend((0..450).map(|i| format!("pad-{i}")));
        let map = db.session_project_ids_by_id(&lookup).expect("batch map");
        assert!(map.contains_key(&s1.id));
        assert!(map.contains_key(&s2.id));
        assert!(!map.contains_key("missing"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
