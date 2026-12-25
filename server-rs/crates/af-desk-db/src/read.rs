use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet, VecDeque};
use std::path::Path;

use af_protocol::providers::{PRICE_CATALOGS, ProviderId, usage_token_overlap};
use af_redact::redact_sensitive_text_untruncated;
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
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
    AutomationSpendRecord, InboxCounts, InboxItemRecord, ItemRecord, ProjectExecution,
    ProjectRecord, QueuedMessageRecord, RateLimitWindowRecord, RateLimitsResponse,
    ResumableSessionItem, RunnerRecord, SessionCompactionPolicySummary, SessionContextUsageSummary,
    SessionDetail, SessionRecord, SessionSnapshotResponse, ThreadItemsPage, ThreadRecord,
    TokenCountsSummary, TranscriptPage, TranscriptSearchHit, TranscriptSearchResponse, TurnRecord,
    UsageAutomationsSummary, UsageAveragesSummary, UsageBucket, UsageBudgetsResponse,
    UsageProjectSummary, UsageQueryEcho, UsageReportResponse, UsageSeriesRecord,
    UsageSessionRowRecord, UsageSessionSummary, UsageSettingsResponse,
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

pub const DEFAULT_USAGE_PRICES_AS_OF: &str = "2026-11-26";
const SNAPSHOT_ARCHIVED_DAYS: i64 = 7;
const SNAPSHOT_ARCHIVED_MAX: i64 = 100;
const HISTORY_FILES_MAX: usize = 64;
const HISTORY_PATCH_BYTES_MAX: usize = 16_384;
const CANONICAL_WIRE_ROLE_SQL: &str = "TRIM(role) IN ('orchestrator', 'pm', 'agent', 'worker')";
const PROJECT_ARCHIVED_WIRE_ROLE_SQL: &str = "TRIM(role) IN ('agent', 'pm', 'worker')";

pub(crate) const PROJECT_SELECT: &str = "SELECT id, kind, name, slug, path, is_git_repo, default_branch, default_provider, default_model, default_effort, autonomy, autonomy_mode, vision_path, factory_limits, kill_switch, timezone, agent_ci_env, execution_backend, pinned, sort_order, github, remote_warning, created_at, updated_at, archived_at, no_comment_policy, default_accounts_json FROM projects";

pub(crate) const SESSION_SELECT: &str = "SELECT id, project_id, role, parent_session_id, started_by, purpose, work_key, scope, progress, title, provider, account_id, model, effort, autonomy, plan_mode, checks, status, cwd, worktree_path, branch, base_branch, issue, pr, resume_token, runner_id, automation_run_id, root_thread_id, created_at, updated_at, ended_at, archived_at, worktree_removed_at, forked_from, start_meta, af_run, af_task, af_attempt, result, start_error, mcp_servers FROM (SELECT rowid, * FROM sessions WHERE deleted_at IS NULL) AS sessions";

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

fn parse_json_opt(raw: Option<String>) -> Option<Value> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

fn parse_json_req(raw: String, fallback: Value) -> Value {
    serde_json::from_str(&raw).unwrap_or(fallback)
}

fn parse_started_by(raw: String) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return json!({ "kind": "user" });
    }
    let parsed = serde_json::from_str::<Value>(trimmed)
        .unwrap_or_else(|_| Value::String(trimmed.to_string()));
    crate::write_sessions::normalize_started_by_value(&parsed)
}

pub(crate) fn parse_forked_from(raw: Option<String>) -> Option<Value> {
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(trimmed)
        .unwrap_or_else(|_| Value::String(trimmed.to_string()));
    crate::write_sessions::normalize_forked_from_value(&parsed)
}

pub(crate) fn row_to_project(row: &Row<'_>) -> rusqlite::Result<ProjectRecord> {
    let kind: String = row.get(1)?;
    let github = parse_json_opt(row.get(20)?);
    let remote_warning = parse_json_opt(row.get(21)?);
    let default_accounts: std::collections::BTreeMap<String, String> = row
        .get::<_, Option<String>>(26)?
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    Ok(ProjectRecord {
        id: row.get(0)?,
        kind,
        name: row.get(2)?,
        slug: row.get(3)?,
        path: row.get(4)?,
        is_git_repo: row.get::<_, i64>(5)? != 0,
        default_branch: row.get(6)?,
        default_provider: row.get(7)?,
        default_model: row.get(8)?,
        default_effort: row.get(9)?,
        default_accounts,
        autonomy: row.get(10)?,
        autonomy_mode: row.get(11)?,
        vision_path: row.get(12)?,
        factory_limits: parse_json_opt(row.get(13)?),
        kill_switch: row.get::<_, i64>(14)? != 0,
        timezone: row.get(15)?,
        agent_ci_env: row.get::<_, i64>(16)? != 0,
        no_comment_policy: row.get::<_, i64>(25)? != 0,
        execution: ProjectExecution {
            backend: row.get(17)?,
        },
        pinned: row.get::<_, i64>(18)? != 0,
        sort_order: row.get(19)?,
        github,
        remote_warning,
        created_at: row.get(22)?,
        updated_at: row.get(23)?,
        archived_at: row.get(24)?,
    })
}

pub(crate) fn row_to_session(row: &Row<'_>) -> rusqlite::Result<SessionRecord> {
    let start_meta = parse_json_opt(row.get(34)?);
    let col_af_run: Option<String> = row.get(35)?;
    let col_af_task: Option<String> = row.get(36)?;
    let col_af_attempt: Option<i64> = row.get(37)?;

    let meta_inner = start_meta.as_ref().and_then(|m| m.get("meta"));
    let af_run_compat = col_af_run
        .clone()
        .or_else(|| {
            start_meta
                .as_ref()
                .and_then(|m| m.get("af_run"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .or_else(|| {
            meta_inner
                .and_then(|m| m.get("af_run"))
                .and_then(Value::as_str)
                .map(ToString::to_string)
        });
    let mut af_scope = start_meta
        .as_ref()
        .and_then(|m| m.get("afScope"))
        .or_else(|| meta_inner.and_then(|m| m.get("afScope")))
        .cloned();
    if let Some(Value::Object(ref mut obj)) = af_scope {
        if let Some(ref task) = col_af_task {
            obj.insert("task".to_string(), Value::String(task.clone()));
        }
        if let Some(attempt) = col_af_attempt {
            obj.insert("attempt".to_string(), json!(attempt));
        }
    }
    let session_mode = start_meta
        .as_ref()
        .and_then(|m| {
            m.get("sessionMode")
                .filter(|v| !v.is_null())
                .or_else(|| m.get("session_mode").filter(|v| !v.is_null()))
        })
        .or_else(|| {
            meta_inner.and_then(|m| {
                m.get("sessionMode")
                    .filter(|v| !v.is_null())
                    .or_else(|| m.get("session_mode").filter(|v| !v.is_null()))
            })
        })
        .map(|v| match v {
            Value::String(s) => crate::write_sessions::SessionModeKind::from_wire_str(s)
                .map(|m| Value::String(m.as_wire_str().to_string()))
                .unwrap_or_else(|| v.clone()),
            other => other.clone(),
        });
    let lens = start_meta
        .as_ref()
        .and_then(|m| m.get("lens").filter(|v| !v.is_null()))
        .or_else(|| meta_inner.and_then(|m| m.get("lens").filter(|v| !v.is_null())))
        .map(|v| match v {
            Value::String(s) => crate::write_sessions::EverydayLens::from_wire_str(s)
                .map(|l| Value::String(l.as_wire_str().to_string()))
                .unwrap_or_else(|| v.clone()),
            other => other.clone(),
        });

    Ok(SessionRecord {
        id: row.get(0)?,
        project_id: row.get(1)?,
        role: row.get(2)?,
        parent_session_id: row.get(3)?,
        started_by: parse_started_by(row.get(4)?),
        purpose: row.get(5)?,
        work_key: row.get(6)?,
        scope: parse_json_req(row.get(7)?, json!({})),
        progress: parse_json_opt(row.get(8)?),
        title: row.get(9)?,
        provider: row.get(10)?,
        account_id: row.get(11)?,
        model: row.get(12)?,
        effort: row.get(13)?,
        autonomy: row.get(14)?,
        effective_autonomy: None,
        plan_mode: row.get::<_, i64>(15)? != 0,
        checks: crate::completion_checks::read_session_checks(row.get(16)?),
        status: row.get(17)?,
        cwd: row.get(18)?,
        worktree_path: row.get(19)?,
        branch: row.get(20)?,
        base_branch: row.get(21)?,
        issue: parse_json_opt(row.get(22)?),
        pr: parse_json_opt(row.get(23)?),
        resume_token: row.get(24)?,
        runner_id: row.get(25)?,
        automation_run_id: row.get(26)?,
        root_thread_id: row.get(27)?,
        created_at: row.get(28)?,
        updated_at: row.get(29)?,
        ended_at: row.get(30)?,
        archived_at: row.get(31)?,
        worktree_removed_at: row.get(32)?,
        forked_from: parse_forked_from(row.get(33)?),
        af_run: col_af_run,
        af_task: col_af_task,
        af_attempt: col_af_attempt,
        result: parse_json_opt(row.get(38)?),
        start_error: parse_json_opt(row.get(39)?),
        mcp_servers: parse_json_opt(row.get(40)?),
        af_run_compat,
        af_scope,
        session_mode,
        lens,
        start_meta,
    })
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

pub(crate) fn row_to_turn(row: &Row<'_>) -> rusqlite::Result<TurnRecord> {
    Ok(TurnRecord {
        session_id: row.get(0)?,
        id: row.get(1)?,
        thread_id: row.get(2)?,
        status: row.get(3)?,
        started_at: row.get(4)?,
        completed_at: row.get(5)?,
        error: parse_json_opt(row.get(6)?),
        fork_point: row.get(7)?,
        kind: row.get(8)?,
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
        self.with_conn(|conn| {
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
        self.with_conn(|conn| {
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
        self.with_conn(|conn| {
            let mut clauses = Vec::new();
            let mut args: Vec<SqlValue> = Vec::new();
            if !include_archived {
                clauses.push("archived_at IS NULL".to_string());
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
        let expected_role = match role.map(str::trim).filter(|s| !s.is_empty()) {
            Some(raw) => Some(crate::models::validate_session_role(raw)?),
            None => None,
        };
        let sessions = self.list_sessions(project_id, None, status, include_archived)?;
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
        self.with_conn(|conn| get_session_on_conn(conn, id))
    }

    pub fn get_session_for_permission_cap(&self, id: &str) -> Result<SessionRecord, DbError> {
        let any_session = SESSION_SELECT.replacen(" WHERE deleted_at IS NULL", "", 1);
        let sql = format!("{any_session} WHERE id = ?1 LIMIT 1");
        self.with_conn(|conn| Ok(conn.query_row(&sql, [id], row_to_session)?))
    }

    pub fn list_sessions_for_permission_cap(
        &self,
        ids: &[String],
    ) -> Result<Vec<SessionRecord>, DbError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let any_session = SESSION_SELECT.replacen(" WHERE deleted_at IS NULL", "", 1);
        self.with_conn(|conn| {
            let mut out = Vec::new();
            for chunk in ids.chunks(500) {
                let placeholders = (1..=chunk.len())
                    .map(|i| format!("?{i}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                let sql = format!("{any_session} WHERE id IN ({placeholders})");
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
                    "SELECT session_id, automation_id FROM automation_runs \
                     WHERE session_id IN ({placeholders}) ORDER BY started_at DESC"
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
            if !crate::completion_checks::table_ready(conn)? {
                return Ok(Vec::new());
            }
            let mut out = Vec::new();
            let mut seen = HashSet::new();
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

    pub fn snapshot_sessions(&self) -> Result<Vec<SessionRecord>, DbError> {
        self.snapshot_sessions_in_projects(None)
    }

    pub fn snapshot_sessions_in_projects(
        &self,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<Vec<SessionRecord>, DbError> {
        self.with_conn(|conn| {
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
        self.with_conn(|conn| {
            let sql = format!(
                "SELECT project_id, COUNT(*) FROM sessions
                 WHERE {PROJECT_ARCHIVED_WIRE_ROLE_SQL} AND archived_at IS NOT NULL AND deleted_at IS NULL AND project_id IS NOT NULL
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
                 WHERE project_id = ?1 AND {PROJECT_ARCHIVED_WIRE_ROLE_SQL} AND archived_at IS NOT NULL AND deleted_at IS NULL{cursor_clause}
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
    ) -> Result<Vec<ResumableSessionItem>, DbError> {
        self.with_conn(|conn| {
            let in_projects = in_allowed_projects("project_id", 1);
            let sql = format!(
                "SELECT id, project_id, title, role, status, provider, account_id, updated_at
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
                   )
                 ORDER BY updated_at DESC, created_at DESC
                 LIMIT 200"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([allowed_projects_param(allowed_project_ids)], |r| {
                let status: String = r.get(4)?;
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
        self.with_conn(|conn| {
            let seq: i64 =
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
            let session = get_session_on_conn(conn, session_id)?;
            session.validate_wire_role()?;
            let project_archived = match session
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(project_id) => conn
                    .query_row(
                        "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                        [project_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                    .is_some_and(|v| !v.trim().is_empty()),
                None => false,
            };
            let threads = list_threads_on_conn(conn, session_id)?;
            let work_items = crate::work_items::list_session_work_items_on_conn(conn, session_id)?;

            let Some(SnapshotQuery {
                turns: limit,
                before,
                item,
                count_earlier,
            }) = query
            else {
                let all_turns = list_turns_on_conn(conn, session_id)?;
                let all_items = list_items_on_conn(conn, session_id)?;
                return Ok(SessionSnapshotResponse {
                    seq,
                    session,
                    project_archived,
                    threads,
                    turns: all_turns,
                    items: all_items,
                    work_items,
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
                    earlier_turns: 0,
                    has_more_turns: Some(false),
                    focused: None,
                });
            };

            let (window_root_turns, has_more) =
                load_root_turn_window(conn, session_id, &root_id, limit, before)?;
            let earlier_turns = if count_earlier && has_more {
                match window_root_turns.first() {
                    Some((first_rowid, first_turn)) => conn.query_row(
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
                ThreadOwners::load(conn, session_id, &root_id)?
            } else {
                ThreadOwners::empty()
            };
            let window = TranscriptWindow {
                conn,
                session_id,
                root: &root_id,
                owners,
                threads: &threads,
            };
            let focused = match item {
                Some(item_id) => match window.owning_turn(item_id)? {
                    Some(turn_id)
                        if !window_root_turns.iter().any(|(_, turn)| turn.id == turn_id) =>
                    {
                        match load_root_turn_by_id(conn, session_id, &root_id, &turn_id)? {
                            Some(turn_row) => Some(window.page(vec![turn_row])?),
                            None => None,
                        }
                    }
                    _ => None,
                },
                None => None,
            };
            let page = window.page(window_root_turns)?;

            Ok(SessionSnapshotResponse {
                seq,
                session,
                project_archived,
                threads: page.threads,
                turns: page.turns,
                items: page.items,
                work_items,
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
                let mut item = row?;
                hydrate_inbox_questions_on_conn(conn, &mut item);
                out.push(item);
            }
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
        mut budget_alert_visible: impl FnMut(Option<&str>) -> bool,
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
            let mut inbox_stmt = conn.prepare(&format!(
                "SELECT {}, {BUDGET_ALERT_SQL} FROM inbox_items WHERE status = 'open'",
                row_or_session_project("inbox_items")
            ))?;
            let inbox_rows = inbox_stmt.query_map([], |r| {
                Ok((r.get::<_, Option<String>>(0)?, r.get::<_, bool>(1)?))
            })?;
            for row in inbox_rows {
                let (project_id, budget_alert) = row?;
                let visible = if budget_alert {
                    budget_alert_visible(project_id.as_deref())
                } else {
                    project_visible(project_id.as_deref())
                };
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

        self.with_conn(|conn| {
            let mut clauses = vec![
                "TRIM(s.role) IN ('orchestrator', 'pm', 'agent', 'worker')".to_string(),
                "s.deleted_at IS NULL".to_string(),
            ];
            let mut args: Vec<SqlValue> = Vec::new();
            if scope.exclude_archived {
                clauses.push("s.archived_at IS NULL".to_string());
            }
            for (column, value) in [
                ("s.project_id", scope.project_id),
                ("i.session_id", scope.session_id),
                ("s.role", scope.role),
            ] {
                if let Some(value) = value {
                    args.push(SqlValue::Text(value.to_owned()));
                    clauses.push(format!("{column} = ?{}", args.len()));
                }
            }
            if let Some(c) = cursor {
                args.push(SqlValue::Integer(c));
                clauses.push(format!("i.rowid < ?{}", args.len()));
            }
            let where_sql = if clauses.is_empty() {
                String::new()
            } else {
                format!("WHERE {}", clauses.join(" AND "))
            };

            let sql = format!(
                "SELECT i.rowid, i.session_id, i.id, isrc.text, i.data, i.thread_id, i.kind,
                        json_extract(i.data, '$.toolKind'), i.created_at, s.root_thread_id, s.project_id
                 FROM items i
                 JOIN sessions s ON s.id = i.session_id
                 LEFT JOIN item_search isrc
                   ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                 {where_sql}
                 ORDER BY i.rowid DESC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut hits = Vec::new();
            let mut owners = HashMap::new();
            let mut last_seen_id: Option<i64> = None;
            let mut has_more = false;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, Option<String>>(9)?,
                    r.get::<_, Option<String>>(10)?,
                ))
            })?;
            for row in rows {
                let (
                    rowid,
                    sid,
                    iid,
                    indexed_text,
                    raw_data,
                    tid,
                    kind,
                    tool_kind,
                    created_at,
                    root,
                    project_id,
                ) = row?;
                if !project_visible(project_id.as_deref()) {
                    continue;
                }
                let text = match indexed_text {
                    Some(t) => t,
                    None => extract_item_search_text_from_raw(&kind, &raw_data),
                };
                if !matcher.matches(&text) {
                    continue;
                }
                if hits.len() >= clamped {
                    has_more = true;
                    break;
                }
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
            model: filters.model.map(str::trim).filter(|s| !s.is_empty()),
            role: parse_usage_role_filter(filters.role),
            source: parse_usage_source_filter(filters.source),
        };

        self.with_conn(|conn| {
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

            let ProviderAccountMetadata { mut billing, .. } = load_provider_account_metadata(conn)?;

            let mut totals = empty_totals();
            let mut total_sessions: HashSet<String> = HashSet::new();
            let mut day_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut provider_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut model_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut project_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();
            let mut initiator_map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)> =
                BTreeMap::new();

            let day_len = days.len();
            let mut series_provider: HashMap<String, SeriesAccumulator> = HashMap::new();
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
                let norm_role = normalize_usage_role(&row.role);
                let norm_source = normalize_usage_source(&row.source, row.automation_id.as_deref());
                if !row_matches_filters(
                    &row,
                    &norm_provider,
                    norm_role,
                    norm_source,
                    &effective_filters,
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
                        .entry(day)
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
                        .entry(row.provider.clone())
                        .or_insert_with(|| (empty_totals(), HashSet::new())),
                    &sample,
                    &row.session_id,
                );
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

                let sess = session_acc
                    .entry(row.session_id.clone())
                    .or_insert_with(|| SessionRowAccumulator {
                        project_id: clean_pid.clone(),
                        provider: norm_provider.clone(),
                        model: row.model.clone(),
                        role: norm_role.to_string(),
                        source: norm_source.to_string(),
                        cost_usd: 0.0,
                        has_estimated: false,
                        has_reported: false,
                        unpriced_turns: 0,
                        tokens: 0,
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
                sess.turns += 1;
                if dt_utc >= sess.last_at {
                    sess.last_at = dt_utc;
                    sess.model = row.model.clone();
                    sess.provider = norm_provider;
                }
            }

            finalize_summary(&mut totals, total_sessions.len());
            let by_day = map_session_buckets(day_map, None);
            let provider_names: HashMap<String, String> = provider_map
                .keys()
                .map(|id| (id.clone(), usage_provider_label(id).to_string()))
                .collect();
            let by_provider = map_session_buckets(provider_map, Some(&provider_names));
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
                        model: acc.model,
                        role: acc.role,
                        source: acc.source,
                        cost_usd: round_usd(acc.cost_usd),
                        resolved_cost_usd,
                        cost_status,
                        unpriced_turns: acc.unpriced_turns,
                        estimated: acc.has_estimated && !acc.has_reported,
                        tokens: acc.tokens.max(0),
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
                project_id: effective_filters.project_id.map(ToString::to_string),
                provider: effective_filters.provider.map(normalize_usage_provider_id),
                model: effective_filters.model.map(ToString::to_string),
                role: effective_filters.role.map(ToString::to_string),
                source: effective_filters.source.map(ToString::to_string),
            };

            Ok(UsageReportResponse {
                from: from.to_string(),
                to: to.to_string(),
                query,
                timezone,
                days,
                totals: totals.clone(),
                previous_totals,
                series,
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

        self.with_conn(|conn| {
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
                "SELECT u.session_id, u.provider, u.model, COALESCE(NULLIF(TRIM(u.project_id), ''), NULLIF(TRIM(s.project_id), '')), u.role, u.source, u.automation_id, u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.reasoning_tokens, u.reported_cost_usd, u.ts, u.cache_write_5m_tokens, u.cache_write_1h_tokens, {AF_RUN_SQL_EXPR}, {AF_TASK_SQL_EXPR}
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
                    model: r.get(2)?,
                    project_id: r.get(3)?,
                    role: r.get(4)?,
                    source: r.get(5)?,
                    automation_id: r.get(6)?,
                    input_tokens: r.get(7)?,
                    output_tokens: r.get(8)?,
                    cache_read_tokens: r.get(9)?,
                    cache_write_tokens: r.get(10)?,
                    reasoning_tokens: r.get(11)?,
                    reported_cost_usd: r.get(12)?,
                    ts: r.get(13)?,
                    cache_write_5m_tokens: r.get(14)?,
                    cache_write_1h_tokens: r.get(15)?,
                    af_run: r.get(16)?,
                    af_task: r.get(17)?,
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
                if !usage_row_matches_filters(
                    &row.model,
                    &norm_provider,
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
        self.with_conn(|conn| {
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
            let overrides = load_price_overrides(self.data_dir());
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
                })
            };
            let collected_rows: Vec<SessionUsageRow> = match (bot_context.as_ref(), conv_filter) {
                (Some((canonical_bot_id, _)), Some(cid)) => {
                    let canonical_sid = format!("bot:{canonical_bot_id}");
                    let legacy_conv_sid = format!("bot:{canonical_bot_id}:{cid}");
                    let mut stmt = conn.prepare(
                        "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0), COALESCE(tokens_observed, 1), COALESCE(thread_id, '')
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
                        "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0), COALESCE(tokens_observed, 1), COALESCE(thread_id, '')
                         FROM usage_ledger
                         WHERE session_id = ?1 OR session_id = ?2
                         ORDER BY updated_at DESC, ts DESC, rowid DESC",
                    )?;
                    stmt.query_map(params![canonical_sid, session_id], map_usage_row)?
                        .collect::<Result<Vec<_>, _>>()?
                }
                (None, _) => {
                    let mut stmt = conn.prepare(
                        "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0), COALESCE(tokens_observed, 1), COALESCE(thread_id, '')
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
                .map(|row| row.model.trim())
                .find(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"))
                .map(ToString::to_string);
            for row in collected_rows {
                if range.has_bounds() {
                    let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
                        continue;
                    };
                    if !range.contains(dt_utc) {
                        continue;
                    }
                }
                let inp = uncached_ledger_input(&row.provider, row.inp, row.cw);
                let in_context_scope = match (bot_context.as_ref(), effective_bot_conv.as_deref()) {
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
                        cost: cost_val,
                        cost_source,
                    },
                );
            }
            let turns = totals.turns;
            finalize_summary(&mut totals, usize::from(turns > 0));
            let context_usage = if let Some((canonical_bot_id, bot_row)) = bot_context {
                let pref = if table_exists_on_conn(conn, "desk_flags")? {
                    crate::bot_answer_source::configured_runtime_on_conn(conn, &canonical_bot_id)?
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
                "SELECT session_id, provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, cache_write_5m_tokens, cache_write_1h_tokens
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
                ))
            })?;
            for row in rows {
                let (sid, provider, model, inp, outp, cr, cw, reas, cost, cw5m, cw1h) = row?;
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
                "SELECT account_id, provider, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, auth_generation, observation_source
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
                let observed_at: String = r.get(7)?;
                let session_id: Option<String> = r.get(8)?;
                let auth_generation: i64 = r.get(9)?;
                let observation_source: String = r.get(10)?;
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
                            && record.account_id == format!("default:{norm_provider}")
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

pub(crate) fn get_project_on_conn(conn: &Connection, id: &str) -> Result<ProjectRecord, DbError> {
    let sql = format!("{PROJECT_SELECT} WHERE id = ?1 LIMIT 1");
    conn.query_row(&sql, [id], row_to_project)
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "project_not_found",
            message: format!("No project {id}"),
        })
}

pub(crate) fn get_session_on_conn(conn: &Connection, id: &str) -> Result<SessionRecord, DbError> {
    let sql = format!("{SESSION_SELECT} WHERE id = ?1 LIMIT 1");
    conn.query_row(&sql, [id], row_to_session)
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "session_not_found",
            message: format!("No such session {id}"),
        })
}

pub(crate) fn get_inbox_item_on_conn(
    conn: &Connection,
    id: &str,
) -> Result<InboxItemRecord, DbError> {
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
                "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, rowid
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
                |r| Ok((r.get::<_, i64>(9)?, row_to_turn(r)?)),
            )?;
            let mut out = Vec::new();
            for row in mapped {
                out.push(row?);
            }
            out
        }
        None => {
            let mut stmt = conn.prepare_cached(
                "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, rowid
                 FROM turns
                 WHERE session_id = ?1 AND thread_id = ?2
                 ORDER BY started_at DESC, rowid DESC
                 LIMIT ?3",
            )?;
            let mapped = stmt.query_map(params![session_id, root_id, fetch_limit], |r| {
                Ok((r.get::<_, i64>(9)?, row_to_turn(r)?))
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
        "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, rowid
         FROM turns
         WHERE session_id = ?1 AND thread_id = ?2 AND id = ?3 LIMIT 1",
    )?;
    stmt.query_row(params![session_id, root_id, turn_id], |r| {
        Ok((r.get::<_, i64>(9)?, row_to_turn(r)?))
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
                    "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, rowid
                     FROM turns WHERE session_id = ?1 AND thread_id IN ({placeholders})"
                );
                let mut args: Vec<SqlValue> = Vec::with_capacity(chunk.len() + 1);
                args.push(SqlValue::Text(self.session_id.to_owned()));
                args.extend(chunk.iter().map(|id| SqlValue::Text((*id).to_owned())));
                let mut stmt = self.conn.prepare(&sql)?;
                let rows = stmt.query_map(params_from_iter(args), |r| {
                    Ok((r.get::<_, i64>(9)?, row_to_turn(r)?))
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
        "SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind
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

fn build_search_snippet(text: &str, query: &str, max_chars: usize) -> String {
    crate::validation::build_utf8_safe_snippet(text, query, max_chars)
}

const MAX_ITEM_SEARCH_CHARS: usize = 16_000;

fn push_clean_search_part(seen: &mut HashSet<String>, out: &mut Vec<String>, raw: Option<&str>) {
    let Some(text) = raw else {
        return;
    };
    let cleaned = text
        .replace(['\0', '\u{0002}', '\u{0003}'], "")
        .trim()
        .to_string();
    if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
        out.push(cleaned);
    }
}

fn push_file_evidence_parts(
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
    evidence: Option<&Value>,
) {
    let Some(val) = evidence else {
        return;
    };
    if let Some(arr) = val.as_array() {
        for entry in arr {
            if let Some(s) = entry.as_str() {
                push_clean_search_part(seen, out, Some(s));
            } else {
                push_clean_search_part(seen, out, entry.get("path").and_then(Value::as_str));
            }
        }
    } else if let Some(files) = val.get("files").and_then(Value::as_array) {
        for entry in files {
            if let Some(s) = entry.as_str() {
                push_clean_search_part(seen, out, Some(s));
            } else {
                push_clean_search_part(seen, out, entry.get("path").and_then(Value::as_str));
            }
        }
    }
}

pub(crate) fn extract_item_search_text(kind: &str, item: &Value) -> String {
    let eff_kind = item
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(kind);
    let mut seen = HashSet::new();
    let mut parts = Vec::new();

    match eff_kind {
        "user_message" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("input")
                    .and_then(|v| v.get("text"))
                    .and_then(Value::as_str)
                    .or_else(|| item.get("text").and_then(Value::as_str)),
            );
            if let Some(attachments) = item
                .get("input")
                .and_then(|v| v.get("attachments"))
                .or_else(|| item.get("attachments"))
                .and_then(Value::as_array)
            {
                for att in attachments {
                    for key in ["name", "filename", "path", "url"] {
                        push_clean_search_part(
                            &mut seen,
                            &mut parts,
                            att.get(key).and_then(Value::as_str),
                        );
                    }
                }
            }
        }
        "assistant_message" | "plan" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("text").and_then(Value::as_str),
            );
            if parts.is_empty() {
                push_file_evidence_parts(&mut seen, &mut parts, item.get("fileEvidence"));
            }
        }
        "tool_call" => {
            for key in [
                "title", "command", "path", "query", "url", "toolName", "action",
            ] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
            if let (Some(server), Some(tool)) = (
                item.get("server").and_then(Value::as_str),
                item.get("tool").and_then(Value::as_str),
            ) {
                let combined = format!("{server} {tool}");
                push_clean_search_part(&mut seen, &mut parts, Some(combined.as_str()));
            }
            if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                for ch in changes {
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        ch.get("previousPath").and_then(Value::as_str),
                    );
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        ch.get("path").and_then(Value::as_str),
                    );
                }
            }
            if let Some(raw_input) = item.get("rawInput") {
                for key in ["query", "command", "path", "url"] {
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        raw_input.get(key).and_then(Value::as_str),
                    );
                }
            }
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("output")
                    .and_then(|v| v.get("text").and_then(Value::as_str).or_else(|| v.as_str())),
            );
        }
        "subagent" => {
            for key in ["agentType", "description", "prompt", "summary"] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
        }
        "user_question" => {
            if let Some(questions) = item.get("questions").and_then(Value::as_array) {
                for q_obj in questions {
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        q_obj.get("header").and_then(Value::as_str),
                    );
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        q_obj.get("question").and_then(Value::as_str),
                    );
                }
            }
            if let Some(answers) = item.get("answers").and_then(Value::as_object) {
                for val in answers.values() {
                    if let Some(s) = val.as_str() {
                        push_clean_search_part(&mut seen, &mut parts, Some(s));
                    } else if let Some(arr) = val.as_array() {
                        for entry in arr {
                            push_clean_search_part(&mut seen, &mut parts, entry.as_str());
                        }
                    }
                }
            }
        }
        "approval_request" => {
            for key in ["title", "reason", "command"] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
            if let Some(paths) = item.get("paths").and_then(Value::as_array) {
                for p in paths {
                    push_clean_search_part(&mut seen, &mut parts, p.as_str());
                }
            }
        }
        "notice" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("message")
                    .and_then(Value::as_str)
                    .or_else(|| item.get("text").and_then(Value::as_str)),
            );
        }
        "hook_run" => {
            if let Some(ev) = item
                .get("event")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let formatted = format!("{ev} hook");
                push_clean_search_part(&mut seen, &mut parts, Some(formatted.as_str()));
            }
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("label").and_then(Value::as_str),
            );
        }
        "error" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("error")
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .or_else(|| item.get("message").and_then(Value::as_str)),
            );
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("error")
                    .and_then(|v| v.get("code"))
                    .and_then(Value::as_str),
            );
        }
        "reasoning" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("text").and_then(Value::as_str),
            );
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("summary").and_then(Value::as_str),
            );
        }
        "todo_list" | "followups" => {}
        _ => {
            for key in [
                "text",
                "message",
                "title",
                "summary",
                "description",
                "prompt",
            ] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("output")
                    .and_then(|v| v.get("text").and_then(Value::as_str).or_else(|| v.as_str())),
            );
        }
    }

    let joined = parts.join("\n");
    crate::validation::truncate_utf8_chars(&joined, MAX_ITEM_SEARCH_CHARS).to_string()
}

pub(crate) fn extract_item_search_text_from_raw(kind: &str, raw_data: &str) -> String {
    match serde_json::from_str::<Value>(raw_data) {
        Ok(val) => extract_item_search_text(kind, &val),
        Err(_) => {
            let cleaned = raw_data
                .replace(['\0', '\u{0002}', '\u{0003}'], "")
                .trim()
                .to_string();
            crate::validation::truncate_utf8_chars(&cleaned, MAX_ITEM_SEARCH_CHARS).to_string()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UsageReportFilters<'a> {
    pub project_id: Option<&'a str>,
    pub allowed_project_ids: Option<&'a [String]>,
    pub provider: Option<&'a str>,
    pub model: Option<&'a str>,
    pub role: Option<&'a str>,
    pub source: Option<&'a str>,
}

struct LedgerReportRow {
    session_id: String,
    provider: String,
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
    initiator_kind: String,
}

#[derive(Debug, Clone, Default)]
struct CostBucketAcc {
    known_cost_usd: f64,
    turns: i64,
    unpriced_turns: i64,
    has_estimated: bool,
}

impl CostBucketAcc {
    fn record(&mut self, turn_cost: Option<f64>, cost_source: &'static str) {
        self.turns += 1;
        match turn_cost {
            Some(cost) => {
                self.known_cost_usd += cost;
                if cost_source == "estimated" {
                    self.has_estimated = true;
                }
            }
            None => self.unpriced_turns += 1,
        }
    }

    fn classify(&self) -> (Option<f64>, String) {
        classify_cost_state(
            self.turns,
            self.unpriced_turns,
            self.has_estimated,
            self.known_cost_usd,
        )
    }
}

fn classify_cost_state(
    turns: i64,
    unpriced_turns: i64,
    has_estimated: bool,
    known_cost_usd: f64,
) -> (Option<f64>, String) {
    if turns <= 0 {
        return (None, "no_data".to_string());
    }
    if unpriced_turns >= turns {
        return (None, "unknown".to_string());
    }
    if unpriced_turns > 0 {
        return (None, "partial".to_string());
    }
    let resolved = Some(round_usd(known_cost_usd));
    let status = if has_estimated {
        "estimated"
    } else {
        "reported"
    };
    (resolved, status.to_string())
}

struct SeriesAccumulator {
    label: String,
    cost_usd: f64,
    estimated_cost_usd: f64,
    has_estimated: bool,
    unpriced_turns: i64,
    tokens: i64,
    turns: i64,
    sessions: HashSet<String>,
    daily_cost_usd: Vec<f64>,
    daily_turns: Vec<i64>,
    daily_unpriced_turns: Vec<i64>,
    daily_tokens: Vec<i64>,
}

struct SeriesSampleInput<'a> {
    cost_usd: f64,
    estimated_cost_usd: f64,
    unpriced: bool,
    cost_source: &'static str,
    tokens: i64,
    session_id: &'a str,
    day_idx: Option<usize>,
    day_len: usize,
}

struct SessionRowAccumulator {
    project_id: Option<String>,
    provider: String,
    model: String,
    role: String,
    source: String,
    cost_usd: f64,
    has_estimated: bool,
    has_reported: bool,
    unpriced_turns: i64,
    tokens: i64,
    turns: i64,
    last_at: DateTime<Utc>,
}

struct SessionReportMetadata {
    title: Option<String>,
    pr: Option<Value>,
}

pub(crate) fn empty_totals() -> TokenCountsSummary {
    TokenCountsSummary {
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        total_tokens: 0,
        cost_usd: 0.0,
        resolved_cost_usd: None,
        cost_status: "no_data".to_string(),
        usage_status: "no_data".to_string(),
        estimated_cost_usd: 0.0,
        unpriced_turns: 0,
        turns: 0,
        sessions: 0,
        cache_hit_rate: None,
    }
}

pub(crate) fn uncached_ledger_input(provider: &str, input: i64, cache_writes: i64) -> i64 {
    if usage_token_overlap(provider).input_includes_cache_writes {
        input.saturating_sub(cache_writes).max(0)
    } else {
        input
    }
}

fn additive_reasoning_tokens(provider: &str, reasoning_tokens: i64) -> i64 {
    if usage_token_overlap(provider).reasoning_outside_output {
        reasoning_tokens.max(0)
    } else {
        0
    }
}

pub(crate) struct UsageSample<'a> {
    pub(crate) provider: &'a str,
    pub(crate) inp: i64,
    pub(crate) outp: i64,
    pub(crate) cr: i64,
    pub(crate) cw: i64,
    pub(crate) reas: i64,
    pub(crate) cost: Option<f64>,
    pub(crate) cost_source: &'static str,
}

fn sample_total_tokens(sample: &UsageSample<'_>) -> i64 {
    sample.inp
        + sample.outp
        + sample.cr
        + sample.cw
        + additive_reasoning_tokens(sample.provider, sample.reas)
}

pub(crate) fn add_usage(target: &mut TokenCountsSummary, sample: &UsageSample<'_>) {
    target.input_tokens += sample.inp;
    target.output_tokens += sample.outp;
    target.cache_read_tokens += sample.cr;
    target.cache_write_tokens += sample.cw;
    target.reasoning_tokens += sample.reas;
    target.total_tokens += sample_total_tokens(sample);
    match sample.cost {
        Some(cost) => {
            target.cost_usd += cost;
            if sample.cost_source == "estimated" {
                target.estimated_cost_usd += cost;
                target.cost_status = "estimated".to_string();
            }
        }
        None => target.unpriced_turns += 1,
    }
    target.turns += 1;
}

fn add_bucket_usage(
    target: &mut (TokenCountsSummary, HashSet<String>),
    sample: &UsageSample<'_>,
    session_id: &str,
) {
    add_usage(&mut target.0, sample);
    target.1.insert(session_id.to_string());
}

fn round_usd(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        (value * 1e9).round() / 1e9
    }
}

pub(crate) fn finalize_summary(totals: &mut TokenCountsSummary, session_count: usize) {
    totals.cost_usd = round_usd(totals.cost_usd);
    totals.estimated_cost_usd = round_usd(totals.estimated_cost_usd);
    let has_estimated = totals.cost_status == "estimated" || totals.estimated_cost_usd > 0.0;
    let (resolved_cost_usd, cost_status) = classify_cost_state(
        totals.turns,
        totals.unpriced_turns,
        has_estimated,
        totals.cost_usd,
    );
    totals.resolved_cost_usd = resolved_cost_usd;
    totals.cost_status = cost_status;
    totals.usage_status = if totals.turns > 0 {
        "observed".to_string()
    } else {
        "no_data".to_string()
    };
    totals.sessions = session_count as i64;
    let denom = totals
        .cache_read_tokens
        .saturating_add(totals.cache_write_tokens)
        .saturating_add(totals.input_tokens);
    totals.cache_hit_rate = if denom > 0 {
        Some((totals.cache_read_tokens as f64 / denom as f64).clamp(0.0, 1.0))
    } else {
        None
    };
}

fn map_session_buckets(
    map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)>,
    labels: Option<&HashMap<String, String>>,
) -> Vec<UsageBucket> {
    map.into_iter()
        .map(|(k, (mut totals, sessions))| {
            finalize_summary(&mut totals, sessions.len());
            let label = labels
                .and_then(|m| m.get(&k).cloned())
                .unwrap_or_else(|| k.clone());
            UsageBucket {
                key: k,
                label,
                totals,
            }
        })
        .collect()
}

fn normalize_usage_provider_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = normalize_provider_id(&lower);
    let mut cleaned = String::new();
    for ch in normalized.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
            cleaned.push(ch);
            if cleaned.len() >= 40 {
                break;
            }
        }
    }
    if cleaned
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
    {
        cleaned
    } else {
        "unknown".to_string()
    }
}

fn normalize_usage_role(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "orchestrator" => "orchestrator",
        "pm" => "pm",
        _ => "agent",
    }
}

fn normalize_usage_source(raw: &str, automation_id: Option<&str>) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "orchestrator" => "orchestrator",
        "pm" => "pm",
        "automation" => "automation",
        "factory" => "factory",
        "user" => "user",
        _ if automation_id.map(str::trim).is_some_and(|s| !s.is_empty()) => "automation",
        _ => "user",
    }
}

fn usage_provider_label(provider: &str) -> &str {
    match provider {
        "claude" => "Claude",
        "codex" => "Codex",
        "gemini" => "Gemini",
        "agy" => "Antigravity",
        _ => provider,
    }
}

fn usage_role_label(role: &str) -> &str {
    match role {
        "orchestrator" => "Orchestrator",
        "pm" => "Project manager",
        _ => "Agent",
    }
}

fn usage_source_label(source: &str) -> &str {
    match source {
        "automation" => "Automations",
        "factory" => "Factory",
        "orchestrator" => "Orchestrator",
        "pm" => "Project manager",
        _ => "You",
    }
}

fn rate_limit_window_label(window_id: &str) -> String {
    match window_id.trim().to_ascii_lowercase().as_str() {
        "5h" | "five_hour" | "5-hour" => "5-hour window".to_string(),
        "weekly" | "seven_day" | "7d" => "Weekly".to_string(),
        "weekly-opus" | "seven_day_opus" => "Weekly (Opus)".to_string(),
        "weekly-sonnet" | "seven_day_sonnet" => "Weekly (Sonnet)".to_string(),
        "daily" | "1d" => "Daily".to_string(),
        "account" => "Account".to_string(),
        _ => {
            let trimmed = window_id.trim();
            if trimmed.is_empty() {
                "Window".to_string()
            } else {
                trimmed.to_string()
            }
        }
    }
}

fn resolve_usage_timezone(data_dir: Option<&Path>, tz_offset_minutes: i32) -> String {
    if let Some(tz) = data_dir
        .map(read_usage_settings_json)
        .and_then(|v| {
            v.get("timezone")
                .and_then(Value::as_str)
                .map(str::trim)
                .map(ToString::to_string)
        })
        .filter(|s| !s.is_empty())
    {
        return tz;
    }
    if tz_offset_minutes == 0 {
        return "UTC".to_string();
    }
    let sign = if tz_offset_minutes >= 0 { '+' } else { '-' };
    let abs_mins = tz_offset_minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", abs_mins / 60, abs_mins % 60)
}

fn resolve_report_calendar_bounds(
    from: &str,
    to: &str,
    range: &UsageDateRange,
) -> (NaiveDate, NaiveDate) {
    let today = Utc::now().with_timezone(&range.offset).date_naive();
    let parse_prefix_date = |raw: &str| {
        let trimmed = raw.trim();
        (trimmed.len() >= 10)
            .then(|| NaiveDate::parse_from_str(&trimmed[..10], "%Y-%m-%d").ok())
            .flatten()
    };
    let from_date = parse_prefix_date(from)
        .or_else(|| {
            range
                .start_utc
                .map(|dt| dt.with_timezone(&range.offset).date_naive())
        })
        .unwrap_or(today);
    let to_date = parse_prefix_date(to)
        .or_else(|| {
            range.end_utc.map(|(dt, exclusive)| {
                let d = dt.with_timezone(&range.offset).date_naive();
                if exclusive {
                    d.pred_opt().unwrap_or(d)
                } else {
                    d
                }
            })
        })
        .unwrap_or(from_date);
    if to_date < from_date {
        (from_date, from_date)
    } else {
        (from_date, to_date)
    }
}

fn enumerate_report_days(from_date: NaiveDate, to_date: NaiveDate) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = from_date;
    while cur <= to_date && out.len() < 3660 {
        out.push(cur.format("%Y-%m-%d").to_string());
        let Some(next) = cur.succ_opt() else {
            break;
        };
        cur = next;
    }
    out
}

fn record_series_sample(
    map: &mut HashMap<String, SeriesAccumulator>,
    key: &str,
    label: &str,
    sample: &SeriesSampleInput<'_>,
) {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| SeriesAccumulator {
            label: label.to_string(),
            cost_usd: 0.0,
            estimated_cost_usd: 0.0,
            has_estimated: false,
            unpriced_turns: 0,
            tokens: 0,
            turns: 0,
            sessions: HashSet::new(),
            daily_cost_usd: vec![0.0; sample.day_len],
            daily_turns: vec![0; sample.day_len],
            daily_unpriced_turns: vec![0; sample.day_len],
            daily_tokens: vec![0; sample.day_len],
        });
    entry.cost_usd += sample.cost_usd;
    entry.estimated_cost_usd += sample.estimated_cost_usd;
    if sample.unpriced {
        entry.unpriced_turns += 1;
    } else if sample.cost_source == "estimated" {
        entry.has_estimated = true;
    }
    entry.tokens += sample.tokens;
    entry.turns += 1;
    entry.sessions.insert(sample.session_id.to_string());
    if let Some(idx) = sample.day_idx
        && idx < entry.daily_cost_usd.len()
    {
        entry.daily_cost_usd[idx] += sample.cost_usd;
        entry.daily_turns[idx] += 1;
        if sample.unpriced {
            entry.daily_unpriced_turns[idx] += 1;
        }
        entry.daily_tokens[idx] += sample.tokens;
    }
}

fn finalize_series(map: HashMap<String, SeriesAccumulator>) -> Vec<UsageSeriesRecord> {
    let mut out: Vec<UsageSeriesRecord> = map
        .into_iter()
        .map(|(key, acc)| {
            let (resolved_cost_usd, cost_status) = classify_cost_state(
                acc.turns,
                acc.unpriced_turns,
                acc.has_estimated,
                acc.cost_usd,
            );
            let daily_resolved_cost_usd = acc
                .daily_cost_usd
                .iter()
                .enumerate()
                .map(|(idx, &cost)| {
                    let turns = acc.daily_turns.get(idx).copied().unwrap_or(0);
                    let unpriced = acc.daily_unpriced_turns.get(idx).copied().unwrap_or(0);
                    if turns == 0 || unpriced > 0 {
                        None
                    } else {
                        Some(round_usd(cost))
                    }
                })
                .collect();
            UsageSeriesRecord {
                key,
                label: acc.label,
                cost_usd: round_usd(acc.cost_usd),
                resolved_cost_usd,
                cost_status,
                estimated_cost_usd: round_usd(acc.estimated_cost_usd),
                unpriced_turns: acc.unpriced_turns,
                tokens: acc.tokens.max(0),
                turns: acc.turns.max(0),
                sessions: acc.sessions.len() as i64,
                daily_cost_usd: acc.daily_cost_usd.into_iter().map(round_usd).collect(),
                daily_resolved_cost_usd,
                daily_tokens: acc.daily_tokens.into_iter().map(|t| t.max(0)).collect(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

fn parse_usage_role_filter(raw: Option<&str>) -> Option<&'static str> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    match trimmed.to_ascii_lowercase().as_str() {
        "orchestrator" => Some("orchestrator"),
        "pm" => Some("pm"),
        "agent" => Some("agent"),
        _ => None,
    }
}

fn parse_usage_source_filter(raw: Option<&str>) -> Option<&'static str> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    match trimmed.to_ascii_lowercase().as_str() {
        "user" => Some("user"),
        "orchestrator" => Some("orchestrator"),
        "pm" => Some("pm"),
        "automation" => Some("automation"),
        "factory" => Some("factory"),
        _ => None,
    }
}

fn row_matches_filters(
    row: &LedgerReportRow,
    norm_provider: &str,
    norm_role: &str,
    norm_source: &str,
    filters: &UsageReportFilters<'_>,
) -> bool {
    if let Some(p) = filters.provider.map(str::trim).filter(|s| !s.is_empty()) {
        let want = normalize_usage_provider_id(p);
        if norm_provider != want {
            return false;
        }
    }
    if let Some(m) = filters.model.map(str::trim).filter(|s| !s.is_empty())
        && row.model != m
    {
        return false;
    }
    if let Some(r) = parse_usage_role_filter(filters.role)
        && norm_role != r
    {
        return false;
    }
    if let Some(s) = parse_usage_source_filter(filters.source)
        && norm_source != s
    {
        return false;
    }
    true
}

fn load_ledger_report_rows(
    conn: &Connection,
    range: &UsageDateRange,
    filters: &UsageReportFilters<'_>,
) -> Result<Vec<LedgerReportRow>, DbError> {
    let (where_sql, args) =
        build_usage_where(range, filters.project_id, filters.allowed_project_ids);
    let sql = format!(
        "SELECT session_id, provider, model, project_id, role, source, automation_id, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, initiator_kind
         FROM usage_ledger{where_sql} ORDER BY ts ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args), |r| {
        Ok(LedgerReportRow {
            session_id: r.get(0)?,
            provider: r.get(1)?,
            model: r.get(2)?,
            project_id: r.get(3)?,
            role: r.get(4)?,
            source: r.get(5)?,
            automation_id: r.get(6)?,
            input_tokens: r.get(7)?,
            output_tokens: r.get(8)?,
            cache_read_tokens: r.get(9)?,
            cache_write_tokens: r.get(10)?,
            reasoning_tokens: r.get(11)?,
            reported_cost_usd: r.get(12)?,
            ts: r.get(13)?,
            cache_write_5m_tokens: r.get(14)?,
            cache_write_1h_tokens: r.get(15)?,
            initiator_kind: r.get(16)?,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

fn compute_previous_totals(
    conn: &Connection,
    from_date: NaiveDate,
    to_date: NaiveDate,
    tz_offset_minutes: i32,
    filters: &UsageReportFilters<'_>,
    overrides: &[ModelPriceRate],
) -> Result<TokenCountsSummary, DbError> {
    let span_days = (to_date - from_date).num_days() + 1;
    if !(1..=3660).contains(&span_days) {
        return Ok(empty_totals());
    }
    let prev_to = from_date - Duration::days(1);
    let prev_from = from_date - Duration::days(span_days);
    let prev_from_str = prev_from.format("%Y-%m-%d").to_string();
    let prev_to_str = prev_to.format("%Y-%m-%d").to_string();
    let prev_range = resolve_usage_date_range(&prev_from_str, &prev_to_str, tz_offset_minutes)?;
    let rows = load_ledger_report_rows(conn, &prev_range, filters)?;
    let mut totals = empty_totals();
    let mut sessions = HashSet::new();
    for row in rows {
        let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
            continue;
        };
        if !prev_range.contains(dt_utc) {
            continue;
        }
        let norm_provider = normalize_usage_provider_id(&row.provider);
        let norm_role = normalize_usage_role(&row.role);
        let norm_source = normalize_usage_source(&row.source, row.automation_id.as_deref());
        if !row_matches_filters(&row, &norm_provider, norm_role, norm_source, filters) {
            continue;
        }
        let inp = uncached_ledger_input(&row.provider, row.input_tokens, row.cache_write_tokens);
        let (cost_val, cost_source) = resolve_turn_cost_details(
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
            overrides,
        );
        add_usage(
            &mut totals,
            &UsageSample {
                provider: &row.provider,
                inp,
                outp: row.output_tokens,
                cr: row.cache_read_tokens,
                cw: row.cache_write_tokens,
                reas: row.reasoning_tokens,
                cost: cost_val,
                cost_source,
            },
        );
        sessions.insert(row.session_id);
    }
    finalize_summary(&mut totals, sessions.len());
    Ok(totals)
}

pub struct UsageAccount {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub auth_mode: String,
    pub active: bool,
}

struct AccountScopeInfo {
    provider: String,
    auth_generation: i64,
    archived: bool,
}

struct ProviderAccountMetadata {
    accounts: Vec<UsageAccount>,
    labels: HashMap<String, String>,
    billing: BTreeMap<String, String>,
    scopes: HashMap<String, AccountScopeInfo>,
}

fn load_provider_account_metadata(conn: &Connection) -> Result<ProviderAccountMetadata, DbError> {
    let mut accounts = Vec::new();
    let mut labels = HashMap::new();
    let mut billing: BTreeMap<String, String> = BTreeMap::new();
    let mut scopes = HashMap::new();
    let mut stmt =
        conn.prepare("SELECT id, provider_kind, label, auth_mode, enabled, archived_at IS NULL, auth_generation FROM provider_accounts ORDER BY priority, created_at, id")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, bool>(5)?,
            r.get::<_, i64>(6)?,
        ))
    })?;
    for row in rows {
        let (id, provider_kind, label, auth_mode, enabled, current, auth_generation) = row?;
        let norm_provider = normalize_usage_provider_id(&provider_kind);
        scopes.insert(
            id.clone(),
            AccountScopeInfo {
                provider: norm_provider.clone(),
                auth_generation: auth_generation.max(1),
                archived: !current,
            },
        );
        accounts.push(UsageAccount {
            id: id.clone(),
            provider: normalize_provider_id(&provider_kind.to_ascii_lowercase()).to_owned(),
            label: label.trim().to_string(),
            auth_mode: auth_mode.clone(),
            active: enabled != 0 && current,
        });
        let trimmed_label = label.trim();
        if !trimmed_label.is_empty() {
            labels.insert(id, trimmed_label.to_string());
        }
        if enabled == 0 {
            continue;
        }
        let provider = norm_provider;
        let mode = match auth_mode.trim() {
            "subscription_cli" => "subscription",
            "api_key" => "api",
            _ => "unknown",
        };
        billing
            .entry(provider)
            .and_modify(|existing| {
                if existing != "subscription" && mode == "subscription" {
                    *existing = "subscription".to_string();
                } else if existing == "unknown" && mode == "api" {
                    *existing = "api".to_string();
                }
            })
            .or_insert_with(|| mode.to_string());
    }
    Ok(ProviderAccountMetadata {
        accounts,
        labels,
        billing,
        scopes,
    })
}

fn sanitize_github_pr_ref(raw: Option<String>) -> Option<Value> {
    let val = parse_json_opt(raw)?;
    let obj = val.as_object()?;
    let number = obj
        .get("number")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)?;
    let url = obj
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    let state = obj
        .get("state")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "draft" | "open" | "closed" | "merged"))?;
    let mut out = serde_json::Map::new();
    out.insert("number".to_string(), json!(number));
    out.insert("url".to_string(), Value::String(url.to_string()));
    out.insert("state".to_string(), Value::String(state.to_string()));
    if let Some(title) = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.insert("title".to_string(), Value::String(title.to_string()));
    }
    Some(Value::Object(out))
}

fn load_session_report_metadata(
    conn: &Connection,
) -> Result<HashMap<String, SessionReportMetadata>, DbError> {
    let mut out = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, title, purpose, pr FROM sessions")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row in rows {
        let (id, title, purpose, pr_raw) = row?;
        let display = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let p = purpose.trim();
                (!p.is_empty()).then_some(p)
            })
            .map(ToString::to_string);
        out.insert(
            id,
            SessionReportMetadata {
                title: display,
                pr: sanitize_github_pr_ref(pr_raw),
            },
        );
    }
    Ok(out)
}

fn load_automation_names(conn: &Connection) -> Result<HashMap<String, String>, DbError> {
    let mut out = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, name FROM automations")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, name) = row?;
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            out.insert(id, trimmed.to_string());
        }
    }
    Ok(out)
}

pub(crate) struct UsageDateRange {
    start_utc: Option<DateTime<Utc>>,
    end_utc: Option<(DateTime<Utc>, bool)>,
    offset: FixedOffset,
}

impl UsageDateRange {
    pub(crate) fn has_bounds(&self) -> bool {
        self.start_utc.is_some() || self.end_utc.is_some()
    }

    pub(crate) fn contains(&self, dt_utc: DateTime<Utc>) -> bool {
        if let Some(start) = self.start_utc
            && dt_utc < start
        {
            return false;
        }
        if let Some((end, exclusive)) = self.end_utc {
            if exclusive {
                if dt_utc >= end {
                    return false;
                }
            } else if dt_utc > end {
                return false;
            }
        }
        true
    }
}

fn parse_tz_offset(tz_offset_minutes: i32) -> Result<FixedOffset, DbError> {
    if !(-840..=840).contains(&tz_offset_minutes) {
        return Err(DbError::InvalidInput {
            code: "invalid_tz_offset",
            message: "tzOffsetMinutes must be between -840 and 840".to_string(),
        });
    }
    FixedOffset::east_opt(tz_offset_minutes * 60).ok_or_else(|| DbError::InvalidInput {
        code: "invalid_tz_offset",
        message: "Invalid tzOffsetMinutes".to_string(),
    })
}

fn local_midnight_utc(date: NaiveDate, offset: FixedOffset) -> Result<DateTime<Utc>, DbError> {
    let ndt = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_datetime",
            message: "Invalid calendar date".to_string(),
        })?;
    offset
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc))
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_datetime",
            message: "Invalid local midnight".to_string(),
        })
}

fn parse_bound_datetime(
    raw: &str,
    offset: FixedOffset,
    is_end: bool,
) -> Result<(DateTime<Utc>, bool), DbError> {
    let trimmed = raw.trim();
    crate::validation::validate_strict_datetime(trimmed)?;
    if trimmed.len() == 10 && !trimmed.contains(['T', 't', ' ']) {
        let date =
            NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| DbError::InvalidInput {
                code: "invalid_datetime",
                message: format!("Invalid date '{trimmed}'"),
            })?;
        if is_end {
            let next_date = date.succ_opt().ok_or_else(|| DbError::InvalidInput {
                code: "invalid_datetime",
                message: format!("Date out of range '{trimmed}'"),
            })?;
            return Ok((local_midnight_utc(next_date, offset)?, true));
        }
        return Ok((local_midnight_utc(date, offset)?, false));
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok((dt.with_timezone(&Utc), false));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt)
            && let Some(local_dt) = offset.from_local_datetime(&ndt).earliest()
        {
            return Ok((local_dt.with_timezone(&Utc), false));
        }
    }
    Err(DbError::InvalidInput {
        code: "invalid_datetime",
        message: format!("Invalid datetime '{trimmed}'"),
    })
}

fn resolve_usage_date_range(
    from: &str,
    to: &str,
    tz_offset_minutes: i32,
) -> Result<UsageDateRange, DbError> {
    let offset = parse_tz_offset(tz_offset_minutes)?;
    let start_utc = if from.trim().is_empty() {
        None
    } else {
        Some(parse_bound_datetime(from, offset, false)?.0)
    };
    let end_utc = if to.trim().is_empty() {
        None
    } else {
        Some(parse_bound_datetime(to, offset, true)?)
    };
    Ok(UsageDateRange {
        start_utc,
        end_utc,
        offset,
    })
}

pub(crate) fn parse_ledger_ts_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(Utc.from_utc_datetime(&ndt));
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return date
            .and_hms_opt(0, 0, 0)
            .map(|ndt| Utc.from_utc_datetime(&ndt));
    }
    None
}

const AUTOMATION_RUN_PROJECTS_SQL: &str = "\
    SELECT TRIM(owner.id) AS id FROM (
      SELECT automation_runs.project_id AS id
      UNION ALL
      SELECT CASE WHEN json_valid(target) THEN json_extract(target, '$.projectId') END
      FROM automations WHERE automations.id = automation_runs.automation_id
      UNION ALL
      SELECT sessions.project_id FROM sessions WHERE sessions.id = automation_runs.session_id
    ) owner WHERE TRIM(owner.id) != ''";

pub(crate) fn allowed_projects_param(allowed_project_ids: Option<&[String]>) -> Option<String> {
    allowed_project_ids.map(|ids| json!(ids).to_string())
}

fn listed_in_param(project_expr: &str, param: usize) -> String {
    format!("(?{param} IS NULL OR {project_expr} IN (SELECT value FROM json_each(?{param})))")
}

pub(crate) fn in_allowed_projects(project_expr: &str, param: usize) -> String {
    listed_in_param(&format!("COALESCE(TRIM({project_expr}), '')"), param)
}

fn row_or_session_project(table: &str) -> String {
    format!(
        "COALESCE(NULLIF(TRIM({table}.project_id), ''), \
         (SELECT project_id FROM sessions WHERE sessions.id = {table}.session_id))"
    )
}

pub(crate) fn row_or_session_in_allowed_projects(table: &str, param: usize) -> String {
    in_allowed_projects(&row_or_session_project(table), param)
}

const BUDGET_ALERT_SQL: &str = "inbox_items.id LIKE 'budget:%'";

pub(crate) fn inbox_in_allowed_projects(param: usize) -> String {
    format!(
        "{} AND (?{param} IS NULL OR NOT ({BUDGET_ALERT_SQL}) \
         OR COALESCE(TRIM(inbox_items.project_id), '') != '')",
        row_or_session_in_allowed_projects("inbox_items", param)
    )
}

pub(crate) fn bot_in_allowed_projects(bot_expr: &str, param: usize) -> String {
    in_allowed_projects(
        &format!("(SELECT value FROM desk_flags WHERE key = 'bot_project_id:' || {bot_expr})"),
        param,
    )
}

pub(crate) fn session_in_allowed_projects(session_expr: &str, param: usize) -> String {
    listed_in_param(
        &format!(
            "(SELECT COALESCE(TRIM(project_id), '') FROM sessions WHERE sessions.id = {session_expr})"
        ),
        param,
    )
}

fn usage_owner_project(ledger: &str, allowed_param: usize) -> String {
    format!(
        "COALESCE(\
           NULLIF(NULLIF(TRIM({ledger}.project_id), ''), 'unassigned'), \
           (SELECT NULLIF(TRIM(owner.project_id), '') FROM sessions owner \
            WHERE owner.id = {ledger}.session_id), \
           (SELECT flag.value FROM p4_room_members member \
            JOIN desk_flags flag ON flag.key = 'bot_project_id:' || member.bot_id \
            WHERE {ledger}.session_id = 'room:' || member.room_id \
              AND flag.value NOT IN (SELECT value FROM json_each(?{allowed_param})) LIMIT 1), \
           (SELECT value FROM desk_flags WHERE key = 'bot_project_id:' || CASE \
              WHEN {ledger}.role LIKE 'bot:%' \
                THEN substr({ledger}.role, 5, instr(substr({ledger}.role, 5) || ':', ':') - 1) \
              WHEN {ledger}.session_id LIKE 'bot:%' \
                THEN substr({ledger}.session_id, 5, instr(substr({ledger}.session_id, 5) || ':', ':') - 1) \
              END))"
    )
}

fn automation_run_in_allowed_projects(param: usize) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM ({AUTOMATION_RUN_PROJECTS_SQL}))
           OR '' IN (SELECT value FROM json_each(?{param})))
         AND NOT EXISTS (
           SELECT 1 FROM ({AUTOMATION_RUN_PROJECTS_SQL})
           WHERE id NOT IN (SELECT value FROM json_each(?{param}))
         )"
    )
}

fn push_allowed_projects_clause(
    clauses: &mut Vec<String>,
    args: &mut Vec<SqlValue>,
    project_expr: impl FnOnce(usize) -> String,
    allowed_project_ids: Option<&[String]>,
) {
    if let Some(allowed) = allowed_projects_param(allowed_project_ids) {
        args.push(SqlValue::Text(allowed));
        clauses.push(in_allowed_projects(&project_expr(args.len()), args.len()));
    }
}

fn build_usage_where(
    range: &UsageDateRange,
    project_id: Option<&str>,
    allowed_project_ids: Option<&[String]>,
) -> (String, Vec<SqlValue>) {
    let mut clauses = Vec::new();
    let mut args: Vec<SqlValue> = Vec::new();
    if let Some(start) = range.start_utc {
        let pre = (start - Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("ts >= ?{}", args.len()));
    }
    if let Some((end, _)) = range.end_utc {
        let pre = (end + Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("ts <= ?{}", args.len()));
    }
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        if pid == "unassigned" {
            clauses.push(
                "(project_id IS NULL OR TRIM(project_id) = '' OR project_id = 'unassigned')"
                    .to_string(),
            );
        } else {
            args.push(SqlValue::Text(pid.to_string()));
            clauses.push(format!("project_id = ?{}", args.len()));
        }
    }
    push_allowed_projects_clause(
        &mut clauses,
        &mut args,
        |param| usage_owner_project("usage_ledger", param),
        allowed_project_ids,
    );
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (where_sql, args)
}

const AF_RUN_SQL_EXPR: &str = "COALESCE(\
    NULLIF(TRIM(COALESCE(s.af_run, '')), ''), \
    CASE WHEN json_valid(s.start_meta) THEN COALESCE(\
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.afRun') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.af_run') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.afRun') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.af_run') AS TEXT), '')), '')\
    ) END\
)";

const AF_TASK_SQL_EXPR: &str = "COALESCE(\
    NULLIF(TRIM(COALESCE(s.af_task, '')), ''), \
    CASE WHEN json_valid(s.start_meta) THEN COALESCE(\
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.afTask') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.af_task') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.afScope.task') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.afTask') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.af_task') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.afScope.task') AS TEXT), '')), '')\
    ) END\
)";

fn usage_row_matches_filters(
    model: &str,
    norm_provider: &str,
    norm_role: &str,
    norm_source: &str,
    filters: &UsageReportFilters<'_>,
) -> bool {
    if let Some(p) = filters.provider.map(str::trim).filter(|s| !s.is_empty()) {
        let want = normalize_usage_provider_id(p);
        if norm_provider != want {
            return false;
        }
    }
    if let Some(m) = filters.model.map(str::trim).filter(|s| !s.is_empty())
        && model != m
    {
        return false;
    }
    if let Some(r) = parse_usage_role_filter(filters.role)
        && norm_role != r
    {
        return false;
    }
    if let Some(s) = parse_usage_source_filter(filters.source)
        && norm_source != s
    {
        return false;
    }
    true
}

fn build_af_run_usage_where(
    range: &UsageDateRange,
    project_id: Option<&str>,
    allowed_project_ids: Option<&[String]>,
) -> (String, Vec<SqlValue>) {
    let mut clauses = vec![format!("({AF_RUN_SQL_EXPR}) IS NOT NULL")];
    let mut args: Vec<SqlValue> = Vec::new();
    if let Some(start) = range.start_utc {
        let pre = (start - Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("u.ts >= ?{}", args.len()));
    }
    if let Some((end, _)) = range.end_utc {
        let pre = (end + Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("u.ts <= ?{}", args.len()));
    }
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        if pid == "unassigned" {
            clauses.push(
                "((u.project_id IS NULL OR TRIM(u.project_id) = '' OR u.project_id = 'unassigned') AND (s.project_id IS NULL OR TRIM(s.project_id) = '' OR s.project_id = 'unassigned'))"
                    .to_string(),
            );
        } else {
            args.push(SqlValue::Text(pid.to_string()));
            clauses.push(format!(
                "COALESCE(NULLIF(TRIM(u.project_id), ''), NULLIF(TRIM(s.project_id), '')) = ?{}",
                args.len()
            ));
        }
    }
    push_allowed_projects_clause(
        &mut clauses,
        &mut args,
        |param| usage_owner_project("u", param),
        allowed_project_ids,
    );
    (format!("WHERE {}", clauses.join(" AND ")), args)
}

fn round_two_decimals(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        (value * 100.0).round() / 100.0
    }
}

fn csv_cell(raw: &str) -> String {
    if raw.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_string()
    }
}

pub(crate) struct ModelPriceRate {
    provider: String,
    model: String,
    input_per_m_tok: f64,
    output_per_m_tok: f64,
    cache_read_per_m_tok: f64,
    cache_write_per_m_tok: f64,
}

pub(crate) fn load_price_overrides(data_dir: Option<&Path>) -> Vec<ModelPriceRate> {
    let Some(dir) = data_dir else {
        return Vec::new();
    };
    let settings = read_usage_settings_json(dir);
    let Some(arr) = settings.get("prices").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|entry| {
            let provider = entry.get("provider").and_then(Value::as_str)?.trim();
            let model = entry.get("model").and_then(Value::as_str)?.trim();
            if provider.is_empty() || model.is_empty() {
                return None;
            }
            let provider = normalize_provider_id(&provider.to_ascii_lowercase()).to_owned();
            let input = entry
                .get("inputPerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)?;
            let output = entry
                .get("outputPerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)?;
            let cache_read = entry
                .get("cacheReadPerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            let cache_write = entry
                .get("cacheWritePerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(
                    if usage_token_overlap(&provider).input_includes_cache_writes {
                        input
                    } else {
                        0.0
                    },
                );
            Some(ModelPriceRate {
                provider,
                model: model.to_string(),
                input_per_m_tok: input,
                output_per_m_tok: output,
                cache_read_per_m_tok: cache_read,
                cache_write_per_m_tok: cache_write,
            })
        })
        .collect()
}

fn normalize_price_model(model: &str) -> String {
    let trimmed = model.trim().to_ascii_lowercase();
    if let Some(open) = trimmed.rfind('[')
        && trimmed.ends_with(']')
    {
        return trimmed[..open].trim().to_string();
    }
    trimmed
}

fn match_price_in_list(
    provider: &str,
    normalized_model: &str,
    candidates: &[ModelPriceRate],
) -> Option<ModelPriceRate> {
    let mut best_prefix: Option<(usize, &ModelPriceRate)> = None;
    for entry in candidates {
        if entry.provider != provider {
            continue;
        }
        let key = normalize_price_model(&entry.model);
        if key == normalized_model {
            return Some(ModelPriceRate {
                provider: entry.provider.clone(),
                model: entry.model.clone(),
                input_per_m_tok: entry.input_per_m_tok,
                output_per_m_tok: entry.output_per_m_tok,
                cache_read_per_m_tok: entry.cache_read_per_m_tok,
                cache_write_per_m_tok: entry.cache_write_per_m_tok,
            });
        }
        if normalized_model.starts_with(&format!("{key}-"))
            && best_prefix
                .as_ref()
                .is_none_or(|(best_len, _)| key.len() > *best_len)
        {
            best_prefix = Some((key.len(), entry));
        }
    }
    best_prefix.map(|(_, entry)| ModelPriceRate {
        provider: entry.provider.clone(),
        model: entry.model.clone(),
        input_per_m_tok: entry.input_per_m_tok,
        output_per_m_tok: entry.output_per_m_tok,
        cache_read_per_m_tok: entry.cache_read_per_m_tok,
        cache_write_per_m_tok: entry.cache_write_per_m_tok,
    })
}

fn price_lookup_keys(provider: &str) -> Vec<&str> {
    let mut keys = vec![provider];
    if let Some(known) = ProviderId::resolve(provider) {
        for catalog in known.registration().price_catalogs {
            if !keys.contains(&catalog.key) {
                keys.push(catalog.key);
            }
        }
    }
    keys
}

pub(crate) fn bundled_price_models_for_provider(provider: &str) -> Vec<String> {
    let norm = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string();
    let keys = price_lookup_keys(&norm);
    let suffixes =
        ProviderId::resolve(&norm).map_or(&[][..], |known| known.registration().effort_suffixes);
    let mut out = Vec::new();
    for catalog in PRICE_CATALOGS {
        if !keys.contains(&catalog.key) {
            continue;
        }
        for price in catalog.models {
            let m = price.model.to_string();
            if !out.contains(&m) {
                out.push(m.clone());
            }
            for suffix in suffixes {
                let combined = format!("{m}-{suffix}");
                if !out.contains(&combined) {
                    out.push(combined);
                }
            }
        }
    }
    out
}

fn bundled_price_rates() -> Vec<ModelPriceRate> {
    PRICE_CATALOGS
        .iter()
        .flat_map(|catalog| {
            catalog.models.iter().map(|price| ModelPriceRate {
                provider: catalog.key.to_string(),
                model: price.model.to_string(),
                input_per_m_tok: price.input_per_m_tok,
                output_per_m_tok: price.output_per_m_tok,
                cache_read_per_m_tok: price.cache_read_per_m_tok,
                cache_write_per_m_tok: price.cache_write_per_m_tok,
            })
        })
        .collect()
}

fn find_price_rate(
    provider: &str,
    model: &str,
    overrides: &[ModelPriceRate],
) -> Option<ModelPriceRate> {
    let norm_provider = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string();
    let norm_model = normalize_price_model(model);
    let bundled = bundled_price_rates();
    let keys = price_lookup_keys(&norm_provider);

    for list in [overrides, bundled.as_slice()] {
        for key in &keys {
            if let Some(found) = match_price_in_list(key, &norm_model, list) {
                return Some(found);
            }
        }
    }

    if let Some((vendor, rest)) = model.split_once('/') {
        let vendor = vendor.trim();
        if let Some(catalog) = PRICE_CATALOGS
            .iter()
            .find(|catalog| catalog.vendor.eq_ignore_ascii_case(vendor))
            && catalog.key != norm_provider
        {
            return find_price_rate(catalog.key, rest, overrides);
        }
    }

    None
}

pub(crate) struct TurnCostInput<'a> {
    pub(crate) provider: &'a str,
    pub(crate) model: &'a str,
    pub(crate) input_tokens: i64,
    pub(crate) output_tokens: i64,
    pub(crate) cache_read_tokens: i64,
    pub(crate) cache_write_tokens: i64,
    pub(crate) cache_write_5m_tokens: i64,
    pub(crate) cache_write_1h_tokens: i64,
    pub(crate) reasoning_tokens: i64,
    pub(crate) reported_cost_usd: Option<f64>,
}

pub(crate) fn resolve_turn_cost_details(
    input: &TurnCostInput<'_>,
    overrides: &[ModelPriceRate],
) -> (Option<f64>, &'static str) {
    let billable_output = input.output_tokens.max(0)
        + additive_reasoning_tokens(input.provider, input.reasoning_tokens);
    let cw_1h = input.cache_write_1h_tokens.max(0);
    let cw_total = input.cache_write_tokens.max(0);
    let cw_5m = if cw_1h > 0 {
        cw_total
            .saturating_sub(cw_1h)
            .max(input.cache_write_5m_tokens.max(0))
    } else {
        cw_total
    };
    let effective_cw_tokens = if cw_1h > 0 {
        (cw_5m + cw_1h).max(cw_total)
    } else {
        cw_total
    };
    let total_tokens = input.input_tokens.max(0)
        + billable_output
        + input.cache_read_tokens.max(0)
        + effective_cw_tokens;
    if let Some(reported) = input.reported_cost_usd
        && reported.is_finite()
        && reported >= 0.0
        && (reported > 0.0 || total_tokens == 0)
    {
        return (Some(reported), "reported");
    }
    let Some(price) = find_price_rate(input.provider, input.model, overrides) else {
        return (None, "unpriced");
    };
    let cache_write_cost = if cw_1h > 0 {
        cw_5m as f64 * price.cache_write_per_m_tok + cw_1h as f64 * (price.input_per_m_tok * 2.0)
    } else {
        cw_total as f64 * price.cache_write_per_m_tok
    };
    let usd = (input.input_tokens.max(0) as f64 * price.input_per_m_tok
        + billable_output as f64 * price.output_per_m_tok
        + input.cache_read_tokens.max(0) as f64 * price.cache_read_per_m_tok
        + cache_write_cost)
        / 1_000_000.0;
    (Some((usd * 1e9).round() / 1e9), "estimated")
}

pub(crate) struct SessionKeyCost {
    pub(crate) total_usd: f64,
    pub(crate) estimated_usd: f64,
    pub(crate) unpriced_turns: i64,
}

pub(crate) struct ProjectEffectiveCostBreakdown {
    pub(crate) total_usd: f64,
    pub(crate) by_session_keys: BTreeMap<(Option<String>, Option<String>), SessionKeyCost>,
}

pub(crate) fn sum_project_effective_cost_since_breakdown(
    conn: &Connection,
    data_dir: Option<&Path>,
    project_id: &str,
    since_iso: &str,
) -> Result<ProjectEffectiveCostBreakdown, DbError> {
    let overrides = load_price_overrides(data_dir);
    let mut stmt = conn.prepare(
        "SELECT u.provider, u.model, u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.reasoning_tokens, u.reported_cost_usd, u.cache_write_5m_tokens, u.cache_write_1h_tokens, s.work_key, s.af_run
         FROM usage_ledger u
         LEFT JOIN sessions s ON s.id = u.session_id
         WHERE u.project_id = ?1 AND u.ts >= ?2",
    )?;
    let rows = stmt.query_map(params![project_id, since_iso], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, Option<f64>>(7)?,
            r.get::<_, i64>(8)?,
            r.get::<_, i64>(9)?,
            r.get::<_, Option<String>>(10)?,
            r.get::<_, Option<String>>(11)?,
        ))
    })?;
    let mut total = 0.0f64;
    let mut by_session_keys: BTreeMap<(Option<String>, Option<String>), SessionKeyCost> =
        BTreeMap::new();
    for row in rows {
        let (provider, model, inp, outp, cr, cw, reas, reported, cw5m, cw1h, work_key, af_run) =
            row?;
        let inp = uncached_ledger_input(&provider, inp, cw);
        let (turn_cost, cost_kind) = resolve_turn_cost_details(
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
                reported_cost_usd: reported,
            },
            &overrides,
        );
        let known_cost = turn_cost.unwrap_or_default();
        total += known_cost;
        let norm_wk = work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let norm_run = af_run
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if norm_wk.is_some() || norm_run.is_some() {
            let entry = by_session_keys
                .entry((norm_wk, norm_run))
                .or_insert(SessionKeyCost {
                    total_usd: 0.0,
                    estimated_usd: 0.0,
                    unpriced_turns: 0,
                });
            entry.total_usd += known_cost;
            match turn_cost {
                Some(cost) if cost_kind == "estimated" => entry.estimated_usd += cost,
                Some(_) => {}
                None => entry.unpriced_turns += 1,
            }
        }
    }
    Ok(ProjectEffectiveCostBreakdown {
        total_usd: (total * 1e9).round() / 1e9,
        by_session_keys,
    })
}

fn bundled_prices_json() -> Vec<Value> {
    PRICE_CATALOGS
        .iter()
        .flat_map(|catalog| {
            catalog.models.iter().map(|price| {
                json!({
                    "provider": catalog.key,
                    "model": price.model,
                    "label": price.label,
                    "inputPerMTok": price.input_per_m_tok,
                    "outputPerMTok": price.output_per_m_tok,
                    "cacheReadPerMTok": price.cache_read_per_m_tok,
                    "cacheWritePerMTok": price.cache_write_per_m_tok,
                    "asOf": DEFAULT_USAGE_PRICES_AS_OF
                })
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use chrono::{Datelike, Duration};

    use super::*;
    use crate::write_usage::{RecordRateLimitWindowInput, RecordTurnUsageInput};

    fn migrations_dir() -> PathBuf {
        crate::test_support::migrations_dir()
    }

    #[test]
    fn usage_report_csv_session_and_budgets_respect_tz_offset_unassigned_and_effective_cost() {
        let dir = std::env::temp_dir().join(format!("af-db-read-usage-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations_dir())).expect("db");

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-kst".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-6.2-astra".to_string(),
            role: "bot".to_string(),
            source: "bot".to_string(),
            automation_id: None,
            input_tokens: 1_000,
            output_tokens: 500,
            cache_read_tokens: 0,
            cache_write_tokens: 300,
            reasoning_tokens: 100,
            reported_cost_usd: None,
            ts: Some("2026-11-29T15:30:00Z".to_string()),
            ..Default::default()
        })
        .expect("insert unassigned kst row");

        let report_kst = db
            .usage_report_with_tz("2026-11-30", "2026-11-30", None, 540)
            .expect("kst report");
        assert_eq!(report_kst.totals.turns, 1);
        assert_eq!(report_kst.totals.total_tokens, 1_500);
        assert_eq!(report_kst.totals.input_tokens, 700);
        assert_eq!(report_kst.totals.cache_write_tokens, 300);
        assert_eq!(report_kst.by_day.len(), 1);
        assert_eq!(report_kst.by_day[0].key, "2026-11-30");
        assert_eq!(report_kst.by_project.len(), 1);
        assert_eq!(report_kst.by_project[0].key, "unassigned");
        assert_eq!(report_kst.by_project[0].label, "홈 · 봇");

        let report_utc = db
            .usage_report_with_tz("2026-11-30", "2026-11-30", None, 0)
            .expect("utc report");
        assert_eq!(report_utc.totals.turns, 0);

        let csv = db
            .usage_csv_with_tz("2026-11-30", "2026-11-30", None, 540)
            .expect("csv");
        assert!(csv.contains("costUsd,costSource"));
        assert!(csv.contains(",700,500,0,300,100,,0.028600,estimated"));

        let sess_kst = db
            .usage_session_in_range("s-kst", Some("2026-11-30"), Some("2026-11-30"), 540)
            .expect("sess kst");
        assert_eq!(sess_kst.turns, 1);
        assert_eq!(sess_kst.totals.total_tokens, 1_500);
        let sess_utc = db
            .usage_session_in_range("s-kst", Some("2026-11-30"), Some("2026-11-30"), 0)
            .expect("sess utc");
        assert_eq!(sess_utc.turns, 0);

        assert!(
            db.usage_report_with_tz("2026-11-30", "2026-11-30", None, 900)
                .is_err()
        );

        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn legacy_codex_cache_creation_counts_as_input_once() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "legacy".into(),
            turn_id: "one".into(),
            thread_id: "thread".into(),
            project_id: None,
            provider: "codex".into(),
            account_id: None,
            model: "gpt-5.5".into(),
            role: "agent".into(),
            source: "user".into(),
            automation_id: None,
            input_tokens: 1_000,
            output_tokens: 0,
            cache_read_tokens: 0,
            cache_write_tokens: 1_000,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T12:00:00Z".into()),
            ..Default::default()
        })
        .expect("record turn");
        let csv = db
            .usage_csv_with_tz("2026-11-30", "2026-11-30", None, 0)
            .expect("export");
        assert!(csv.contains(",0,0,0,1000,0,,0.005000,estimated"));
    }

    #[test]
    fn usage_limits_marks_past_reset_as_expired_while_preserving_observed_metadata() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let past_reset =
            (Utc::now() - Duration::minutes(15)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let obs =
            (Utc::now() - Duration::hours(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        db.upsert_rate_limit_window(RecordRateLimitWindowInput {
            account_id: "default:claude".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            resets_at: Some(past_reset.clone()),
            observed_at: Some(obs.clone()),
            session_id: Some("s-exp".to_string()),
        })
        .expect("insert window");

        let limits = db.usage_limits().expect("limits");
        assert_eq!(limits.windows.len(), 1);
        assert_eq!(limits.windows[0].status, "expired");
        assert_eq!(limits.windows[0].used_percent, Some(100.0));
        assert_eq!(
            limits.windows[0].resets_at.as_deref(),
            Some(past_reset.as_str())
        );
        assert_eq!(limits.windows[0].observed_at, obs);
    }

    #[test]
    fn usage_budgets_computes_per_window_spent_usd() {
        let dir = std::env::temp_dir().join(format!("af-db-budgets-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations_dir())).expect("db");
        let today = Utc::now().format("%Y-%m-%d").to_string();
        let now_ts = Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        let month_day = if Utc::now().day() > 1 {
            (Utc::now() - Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
        } else {
            now_ts.clone()
        };

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-b1".to_string(),
            turn_id: "t-today".to_string(),
            thread_id: "th-1".to_string(),
            project_id: Some("p1".to_string()),
            provider: "claude".to_string(),
            account_id: None,
            model: "claude-sonnet-5-5".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 100,
            output_tokens: 50,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: Some(2.5),
            ts: Some(now_ts),
            ..Default::default()
        })
        .expect("insert today");

        if Utc::now().day() > 1 {
            db.record_turn_usage(RecordTurnUsageInput {
                session_id: "s-b1".to_string(),
                turn_id: "t-yesterday".to_string(),
                thread_id: "th-1".to_string(),
                project_id: Some("p1".to_string()),
                provider: "claude".to_string(),
                account_id: None,
                model: "claude-sonnet-5-5".to_string(),
                role: "agent".to_string(),
                source: "user".to_string(),
                automation_id: None,
                input_tokens: 100,
                output_tokens: 50,
                cache_read_tokens: 0,
                cache_write_tokens: 0,
                reasoning_tokens: 0,
                reported_cost_usd: Some(7.5),
                ts: Some(month_day),
                ..Default::default()
            })
            .expect("insert yesterday");
        }

        fs::write(
            dir.join("usage-settings.json"),
            serde_json::to_string(&json!({
                "budgets": [
                    { "id": "b-daily", "projectId": null, "period": "daily", "limitUsd": 10.0, "warnAtPercent": 80, "enabled": true },
                    { "id": "b-monthly", "projectId": "p1", "period": "monthly", "limitUsd": 10.0, "warnAtPercent": 80, "enabled": true },
                    { "id": "b-disabled-over", "projectId": null, "period": "daily", "limitUsd": 1.0, "warnAtPercent": 80, "enabled": false },
                    { "id": "b-enabled-over", "projectId": null, "period": "daily", "limitUsd": 1.0, "warnAtPercent": 80, "enabled": true }
                ]
            }))
            .expect("json"),
        )
        .expect("write settings");

        let resp = db
            .usage_budgets_with_tz(Some(&dir), 0, &HashMap::new())
            .expect("budgets");
        assert_eq!(resp.budgets.len(), 4);
        assert_eq!(resp.budgets[0]["periodStart"], today);
        assert_eq!(resp.budgets[0]["spentUsd"], 2.5);
        assert_eq!(resp.budgets[0]["budget"]["spentUsd"], 2.5);
        assert_eq!(resp.budgets[0]["state"], "ok");

        let expected_monthly = if Utc::now().day() > 1 { 10.0 } else { 2.5 };
        assert_eq!(resp.budgets[1]["spentUsd"], expected_monthly);
        assert_eq!(resp.budgets[1]["budget"]["spentUsd"], expected_monthly);

        assert_eq!(resp.budgets[2]["budget"]["id"], "b-disabled-over");
        assert_eq!(resp.budgets[2]["budget"]["enabled"], false);
        assert_eq!(resp.budgets[2]["spentUsd"], 2.5);
        assert_eq!(resp.budgets[2]["state"], "ok");

        assert_eq!(resp.budgets[3]["budget"]["id"], "b-enabled-over");
        assert_eq!(resp.budgets[3]["budget"]["enabled"], true);
        assert_eq!(resp.budgets[3]["state"], "exceeded");

        drop(db);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn agy_and_gemini_thinking_tokens_are_added_to_total_tokens_and_estimated_cost() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-agy-think".to_string(),
            turn_id: "t-agy-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: Some("p-think".to_string()),
            provider: "agy".to_string(),
            account_id: None,
            model: "gemini-4-neon".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 600,
            output_tokens: 150,
            cache_read_tokens: 300,
            cache_write_tokens: 0,
            reasoning_tokens: 40,
            reported_cost_usd: None,
            ts: Some("2026-11-30T03:00:00Z".to_string()),
            ..Default::default()
        })
        .expect("insert agy row");

        let report = db
            .usage_report("2026-11-30", "2026-11-30", None)
            .expect("report");
        assert_eq!(report.totals.total_tokens, 1_090);
        assert_eq!(report.totals.reasoning_tokens, 40);
        assert!((report.totals.cost_usd - 0.0026875).abs() < 1e-9);

        let sess = db.usage_session("s-agy-think").expect("session usage");
        assert_eq!(sess.totals.total_tokens, 1_090);
        assert!((sess.totals.cost_usd - 0.0026875).abs() < 1e-9);

        let proj = db.usage_project("p-think").expect("project usage");
        assert_eq!(proj.totals.total_tokens, 1_090);
        assert!((proj.totals.cost_usd - 0.0026875).abs() < 1e-9);
    }

    #[test]
    fn usage_session_populates_latest_turn_context_tokens_without_cumulative_fallback() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-ctx".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "claude".to_string(),
            account_id: None,
            model: "claude-sonnet-5-5".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 10_000,
            output_tokens: 1_000,
            cache_read_tokens: 75_000,
            cache_write_tokens: 5_000,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T10:00:00Z".to_string()),
            last_context_tokens: Some(90_000),
            ..Default::default()
        })
        .expect("insert turn 1");

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-ctx".to_string(),
            turn_id: "t-2".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "codex".to_string(),
            account_id: None,
            model: "gpt-5.4".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 20_000,
            output_tokens: 2_000,
            cache_read_tokens: 145_000,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T10:05:00Z".to_string()),
            last_context_tokens: Some(165_000),
            ..Default::default()
        })
        .expect("insert turn 2");

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-ctx".to_string(),
            turn_id: "t-3".to_string(),
            thread_id: "th-1".to_string(),
            project_id: None,
            provider: "agy".to_string(),
            account_id: None,
            model: "gemini-4-neon".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 400_000,
            output_tokens: 5_000,
            cache_read_tokens: 1_600_000,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T10:10:00Z".to_string()),
            last_context_tokens: None,
            ..Default::default()
        })
        .expect("insert turn 3 without context");

        let with_ctx = db.usage_session("s-ctx").expect("session with context");
        assert_eq!(with_ctx.turns, 3);
        assert_eq!(with_ctx.latest_turn_context_tokens, Some(165_000));
        let with_ctx_json = serde_json::to_value(&with_ctx).expect("serialize");
        assert_eq!(with_ctx_json["latestTurnContextTokens"], 165_000);

        let out_of_range = db
            .usage_session_in_range("s-ctx", Some("2026-12-01"), Some("2026-12-01"), 0)
            .expect("empty date range");
        assert_eq!(out_of_range.turns, 0);
        assert_eq!(out_of_range.latest_turn_context_tokens, None);

        db.record_turn_usage(RecordTurnUsageInput {
            session_id: "s-legacy-zero".to_string(),
            turn_id: "t-1".to_string(),
            thread_id: "th-2".to_string(),
            project_id: None,
            provider: "agy".to_string(),
            account_id: None,
            model: "gemini-4-neon".to_string(),
            role: "agent".to_string(),
            source: "user".to_string(),
            automation_id: None,
            input_tokens: 500_000,
            output_tokens: 10_000,
            cache_read_tokens: 1_500_000,
            cache_write_tokens: 0,
            reasoning_tokens: 0,
            reported_cost_usd: None,
            ts: Some("2026-11-30T11:00:00Z".to_string()),
            last_context_tokens: None,
            ..Default::default()
        })
        .expect("insert legacy zero-context row");

        let without_ctx = db
            .usage_session("s-legacy-zero")
            .expect("session without context");
        assert_eq!(without_ctx.turns, 1);
        assert_eq!(without_ctx.totals.total_tokens, 2_010_000);
        assert_eq!(without_ctx.latest_turn_context_tokens, None);
        let without_ctx_json = serde_json::to_value(&without_ctx).expect("serialize");
        assert!(without_ctx_json.get("latestTurnContextTokens").is_none());
    }

    #[test]
    fn default_model_without_reported_cost_is_unpriced_and_zero_estimated() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        for (idx, provider) in ProviderId::ALL.iter().map(|p| p.id()).enumerate() {
            let details = resolve_turn_cost_details(
                &TurnCostInput {
                    provider,
                    model: "default",
                    input_tokens: 100_000,
                    output_tokens: 10_000,
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                    cache_write_5m_tokens: 0,
                    cache_write_1h_tokens: 0,
                    reasoning_tokens: 0,
                    reported_cost_usd: None,
                },
                &[],
            );
            assert_eq!(details, (None, "unpriced"), "provider={provider}");

            let sid = format!("s-default-unpriced-{idx}");
            db.record_turn_usage(RecordTurnUsageInput {
                session_id: sid.clone(),
                turn_id: format!("t-{idx}"),
                thread_id: format!("th-{idx}"),
                project_id: None,
                provider: provider.to_string(),
                account_id: None,
                model: "default".to_string(),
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
            .expect("insert default-model turn");

            let summary = db.usage_session(&sid).expect("usage session");
            assert_eq!(summary.totals.unpriced_turns, 1, "provider={provider}");
            assert_eq!(
                summary.totals.estimated_cost_usd, 0.0,
                "provider={provider}"
            );
        }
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

    #[test]
    fn known_model_turn_keeps_estimated_cost_and_zero_unpriced() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        record_cost_probe_turn(&db, "s-known", "t-known", "codex", "gpt-5.4");

        let summary = db.usage_session("s-known").expect("usage session");
        assert_eq!(summary.totals.turns, 1);
        assert_eq!(summary.totals.unpriced_turns, 0);
        assert_eq!(summary.totals.cost_usd, 0.4);
        assert_eq!(summary.totals.estimated_cost_usd, 0.4);

        let csv = db
            .usage_csv_with_tz("2026-12-10", "2026-12-10", None, 0)
            .expect("csv");
        assert_eq!(
            csv_cost_cells(&csv, "t-known"),
            ("0.400000".to_string(), "estimated".to_string())
        );
    }

    #[test]
    fn mixed_known_and_unpriced_turns_sum_known_cost_and_count_unpriced() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        record_cost_probe_turn(&db, "s-mixed", "t-mixed-known", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-mixed", "t-mixed-default", "codex", "default");
        record_cost_probe_turn(&db, "s-mixed", "t-mixed-unknown", "agy", "mystery-model-9");

        let summary = db.usage_session("s-mixed").expect("usage session");
        assert_eq!(summary.totals.turns, 3);
        assert_eq!(summary.totals.unpriced_turns, 2);
        assert_eq!(summary.totals.cost_usd, 0.4);
        assert_eq!(summary.totals.estimated_cost_usd, 0.4);

        let report = db
            .usage_report_with_tz("2026-12-10", "2026-12-10", None, 0)
            .expect("report");
        assert_eq!(report.totals.turns, 3);
        assert_eq!(report.totals.unpriced_turns, 2);
        assert_eq!(report.totals.cost_usd, 0.4);
        assert_eq!(report.totals.estimated_cost_usd, 0.4);

        let csv = db
            .usage_csv_with_tz("2026-12-10", "2026-12-10", None, 0)
            .expect("csv");
        assert_eq!(
            csv_cost_cells(&csv, "t-mixed-known"),
            ("0.400000".to_string(), "estimated".to_string())
        );
        for tid in ["t-mixed-default", "t-mixed-unknown"] {
            assert_eq!(
                csv_cost_cells(&csv, tid),
                (String::new(), "unpriced".to_string()),
                "{tid}"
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
    fn af_run_breakdown_scopes_tasks_per_run_projects_by_path_and_reads_start_meta() {
        let temp_dir =
            std::env::temp_dir().join(format!("af-run-r2-test-{}", uuid::Uuid::new_v4()));
        let repo_a = temp_dir.join("repo-a");
        let repo_b = temp_dir.join("repo-b");
        std::fs::create_dir_all(&repo_a).expect("mkdir repo-a");
        std::fs::create_dir_all(&repo_b).expect("mkdir repo-b");
        let db =
            DeskDb::open(&temp_dir.join("desk.db"), Some(&migrations_dir())).expect("open desk db");

        let proj_conn =
            Connection::open(temp_dir.join("projection.db")).expect("open projection.db");
        proj_conn
            .execute_batch(&format!(
                "CREATE TABLE projects (id TEXT PRIMARY KEY, path TEXT, kit_json TEXT);
                 CREATE TABLE runs (project TEXT, run TEXT, origin TEXT, card_state TEXT, desired TEXT, row_json TEXT, PRIMARY KEY (project, run));
                 CREATE TABLE cards (project TEXT, key TEXT, origin TEXT, title TEXT, provider TEXT, host TEXT, request_id TEXT, run TEXT, card_state TEXT, exec_args_json TEXT, PRIMARY KEY (project, key));
                 CREATE TABLE meta (k TEXT PRIMARY KEY, v TEXT);
                 INSERT INTO projects (id, path, kit_json) VALUES
                   ('af-repo-a', '{}', NULL),
                   ('af-repo-b', '{}', NULL);
                 INSERT INTO runs (project, run, origin, card_state, desired, row_json) VALUES
                   ('af-repo-a', 'run-a', 'issue:1', 'DONE', 'done', '{{}}'),
                   ('af-repo-a', 'run-b', 'issue:2', 'DONE', 'live', '{{}}'),
                   ('af-repo-b', 'run-shared', 'issue:3', 'DONE', 'done', '{{}}'),
                   ('af-repo-a', 'run-meta', 'issue:4', 'DONE', 'done', '{{}}');
                 INSERT INTO cards (project, key, origin, title, provider, host, request_id, run, card_state, exec_args_json) VALUES
                   ('af-repo-a', 'card:only', 'issue:5', 'Card Only', 'codex', 'local', NULL, 'run-card-only', 'DONE', NULL);",
                repo_a.display(),
                repo_b.display()
            ))
            .expect("seed projection.db");
        drop(proj_conn);

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, is_git_repo, created_at, updated_at) VALUES
                 ('desk-proj-a', 'local', 'Repo A', 'repo-a', ?1, 1, '2026-12-10T08:00:00Z', '2026-12-10T08:00:00Z'),
                 ('desk-proj-b', 'local', 'Repo B', 'repo-b', ?2, 1, '2026-12-10T08:00:00Z', '2026-12-10T08:00:00Z')",
                params![repo_a.display().to_string(), repo_b.display().to_string()],
            )?;
            seed_af_session(conn, "s-a", Some("desk-proj-a"), "done", Some("run-a"), Some("t1"));
            seed_af_session(conn, "s-b", Some("desk-proj-a"), "done", Some("run-b"), Some("t1"));
            seed_af_session(
                conn,
                "s-shared-a",
                Some("desk-proj-a"),
                "done",
                Some("run-shared"),
                Some("t-shared"),
            );
            seed_af_session(
                conn,
                "s-shared-b",
                Some("desk-proj-b"),
                "done",
                Some("run-shared"),
                Some("t-shared"),
            );
            seed_af_session(
                conn,
                "s-card-only",
                Some("desk-proj-a"),
                "done",
                Some("run-card-only"),
                Some("t-card"),
            );
            conn.execute(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, start_meta, af_run, af_task)
                 VALUES ('s-meta', 'desk-proj-a', 'agent', 'user', 'meta fallback', 's-meta', 'write', 'codex', 'gpt-5.4', 'standard', 'done', '/tmp', '2026-12-10T09:00:00Z', '2026-12-10T09:00:00Z', '{\"afRun\":\"run-meta\",\"afTask\":\"t-meta\"}', NULL, NULL)",
                [],
            )?;
            Ok(())
        })
        .expect("seed sessions");

        record_cost_probe_turn(&db, "s-a", "turn-a", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-b", "turn-b", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-shared-a", "turn-sa", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-shared-b", "turn-sb", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-card-only", "turn-co", "codex", "gpt-5.4");
        record_cost_probe_turn(&db, "s-meta", "turn-meta", "codex", "gpt-5.4");

        let bd = db
            .usage_af_run_breakdown_with_tz("2026-12-10", "2026-12-10", None, 0)
            .expect("breakdown");

        let t1_rows: Vec<&AfTaskUsageRow> = bd.tasks.iter().filter(|t| t.af_task == "t1").collect();
        assert_eq!(t1_rows.len(), 2);
        let t1_a = t1_rows
            .iter()
            .find(|t| t.af_run == "run-a")
            .expect("run-a t1");
        let t1_b = t1_rows
            .iter()
            .find(|t| t.af_run == "run-b")
            .expect("run-b t1");
        assert!(t1_a.completed);
        assert!(!t1_b.completed);

        let r_b = bd.runs.iter().find(|r| r.af_run == "run-b").expect("run-b");
        assert!(!r_b.completed);
        assert_eq!(r_b.run_state.as_deref(), Some("live"));

        let shared_a = bd
            .runs
            .iter()
            .find(|r| r.project_id.as_deref() == Some("desk-proj-a") && r.af_run == "run-shared")
            .expect("proj-a run-shared");
        let shared_b = bd
            .runs
            .iter()
            .find(|r| r.project_id.as_deref() == Some("desk-proj-b") && r.af_run == "run-shared")
            .expect("proj-b run-shared");
        assert!(!shared_a.completed);
        assert!(shared_b.completed);

        let card_only = bd
            .runs
            .iter()
            .find(|r| r.af_run == "run-card-only")
            .expect("run-card-only");
        assert!(!card_only.completed);

        let meta_run = bd
            .runs
            .iter()
            .find(|r| r.af_run == "run-meta")
            .expect("run-meta");
        assert!(meta_run.completed);
        assert_eq!(meta_run.af_task.as_deref(), Some("t-meta"));

        assert_eq!(bd.summary.completed_runs, 3);
        assert_eq!(bd.summary.completed_tasks, 3);
        assert_eq!(bd.summary.completed_task_tokens, 330_000);
        assert_eq!(bd.summary.tokens_per_completed_task, Some(110_000.0));

        let filtered = db
            .usage_af_run_breakdown_with_filters(
                "2026-12-10",
                "2026-12-10",
                0,
                UsageReportFilters {
                    provider: Some("claude"),
                    ..Default::default()
                },
            )
            .expect("filtered");
        assert!(filtered.runs.is_empty());
        assert_eq!(filtered.summary.turns, 0);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn session_snapshot_windows_focus_cycles_ties_and_long_history() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let total_turns: usize = 240;
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
                 VALUES ('s1', 'p1', 'agent', 'user', 'Long', 'wk1', '{}', 'claude', 'assisted', 'idle', '/tmp/alpha', 'th1', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z'),
                        ('s2', 'p1', 'agent', 'user', 'Other', 'wk2', '{}', 'claude', 'assisted', 'idle', '/tmp/alpha', 'th2', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES ('s1', 'th1', NULL, NULL, '2026-12-10T00:00:00Z'),
                        ('s1', 'child-owned', 'th1', 'it-t1-0', '2026-12-10T00:00:01Z'),
                        ('s1', 'nested-stale', 'child-owned', 'deleted-parent', '2026-12-10T00:00:02Z'),
                        ('s1', 'child-null-parent', 'th1', NULL, '2026-12-10T00:00:03Z'),
                        ('s1', 'cyc-a', 'cyc-b', 'cyc-b-it', '2026-12-10T00:00:04Z'),
                        ('s1', 'cyc-b', 'cyc-a', 'cyc-a-it', '2026-12-10T00:00:05Z'),
                        ('s1', 'cyc-self', NULL, 'cyc-self-it', '2026-12-10T00:00:06Z'),
                        ('s2', 'th2', NULL, NULL, '2026-12-10T00:00:00Z');",
            )?;
            let mut turn_stmt = conn.prepare(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s1', ?1, 'th1', 'completed', ?2)",
            )?;
            let mut item_stmt = conn.prepare(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s1', ?1, 'th1', ?2, ?3, 'assistant_message', 'completed', ?4, ?5, ?5)",
            )?;
            let pad = "x".repeat(2048);
            for i in 1..=total_turns {
                let turn_id = format!("t-{i:03}");
                let ts = if i == 2 || i == 3 {
                    "2026-12-10T00:00:02Z".to_string()
                } else {
                    format!("2026-12-10T00:{:02}:{:02}Z", i / 60, i % 60)
                };
                turn_stmt.execute(params![turn_id, ts])?;
                for pos in 0..4 {
                    let item_id = format!("it-t{i}-{pos}");
                    let data = if i == 1 && pos == 3 {
                        "{\"text\":\"legacy-no-id\"}".to_string()
                    } else {
                        format!(
                            "{{\"id\":\"{item_id}\",\"kind\":\"assistant_message\",\"text\":\"turn-{i}-{pos}-{pad}\"}}"
                        )
                    };
                    item_stmt.execute(params![item_id, turn_id, (i * 10 + pos) as i64, data, ts])?;
                }
            }
            conn.execute_batch(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s1', 'child-owned-tu', 'child-owned', 'completed', '2026-12-10T00:00:01Z'),
                        ('s1', 'nested-stale-tu', 'nested-stale', 'completed', '2026-12-10T00:00:02Z'),
                        ('s1', 'child-null-tu', 'child-null-parent', 'completed', '2026-12-10T00:00:03Z'),
                        ('s1', 'cyc-a-tu', 'cyc-a', 'completed', '2026-12-10T00:00:04Z'),
                        ('s1', 'cyc-b-tu', 'cyc-b', 'completed', '2026-12-10T00:00:05Z'),
                        ('s1', 'cyc-self-tu', 'cyc-self', 'completed', '2026-12-10T00:00:06Z');
                 INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s1', 'bridge-nested', 'child-owned', 'child-owned-tu', 0, 'subagent', 'completed', '{\"id\":\"bridge-nested\",\"kind\":\"subagent\",\"childThreadId\":\"nested-stale\"}', '2026-12-10T00:00:01Z', '2026-12-10T00:00:01Z'),
                        ('s1', 'deep-nested', 'nested-stale', 'nested-stale-tu', 0, 'assistant_message', 'completed', '{\"id\":\"deep-nested\",\"kind\":\"assistant_message\",\"text\":\"needle-nested-988\"}', '2026-12-10T00:00:02Z', '2026-12-10T00:00:02Z'),
                        ('s1', 'null-parent-first', 'th1', 't-001', 99, 'subagent', 'completed', '{\"id\":\"null-parent-first\",\"kind\":\"subagent\",\"childThreadId\":\"child-null-parent\"}', '2026-12-10T00:00:01Z', '2026-12-10T00:00:01Z'),
                        ('s1', 'null-parent-dup', 'th1', 't-240', 9999, 'subagent', 'completed', '{\"id\":\"null-parent-dup\",\"kind\":\"subagent\",\"childThreadId\":\"child-null-parent\"}', '2026-12-10T00:04:00Z', '2026-12-10T00:04:00Z'),
                        ('s1', 'owned-dup', 'th1', 't-240', 10000, 'subagent', 'completed', '{\"id\":\"owned-dup\",\"kind\":\"subagent\",\"childThreadId\":\"child-owned\"}', '2026-12-10T00:04:00Z', '2026-12-10T00:04:00Z'),
                        ('s1', 'null-child-msg', 'child-null-parent', 'child-null-tu', 0, 'assistant_message', 'completed', '{\"id\":\"null-child-msg\",\"kind\":\"assistant_message\",\"text\":\"needle-null-parent-988\"}', '2026-12-10T00:00:03Z', '2026-12-10T00:00:03Z'),
                        ('s1', 'cyc-a-it', 'cyc-a', 'cyc-a-tu', 0, 'assistant_message', 'completed', '{\"id\":\"cyc-a-it\",\"kind\":\"assistant_message\",\"text\":\"needle-cycle-988\"}', '2026-12-10T00:00:04Z', '2026-12-10T00:00:04Z'),
                        ('s1', 'cyc-b-it', 'cyc-b', 'cyc-b-tu', 0, 'assistant_message', 'completed', '{\"id\":\"cyc-b-it\",\"kind\":\"assistant_message\",\"text\":\"cycle-b\"}', '2026-12-10T00:00:05Z', '2026-12-10T00:00:05Z'),
                        ('s1', 'cyc-self-it', 'cyc-self', 'cyc-self-tu', 0, 'assistant_message', 'completed', '{\"id\":\"cyc-self-it\",\"kind\":\"assistant_message\",\"text\":\"cycle-self\"}', '2026-12-10T00:00:06Z', '2026-12-10T00:00:06Z');",
            )?;
            let plan: String = conn.query_row(
                "EXPLAIN QUERY PLAN
                 SELECT session_id, id, thread_id, status, started_at, completed_at, error, fork_point, kind, rowid
                 FROM turns
                 WHERE session_id = 's1' AND thread_id = 'th1'
                   AND (started_at, rowid) < ('2026-12-10T00:04:00Z', 240)
                 ORDER BY started_at DESC, rowid DESC
                 LIMIT 11",
                [],
                |r| r.get::<_, String>(3),
            )?;
            assert!(
                plan.contains("turns_thread_started"),
                "expected turns_thread_started index in query plan, got: {plan}"
            );
            Ok(())
        })
        .expect("seed long transcript");

        let snap = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 5,
                    before: None,
                    item: Some("deep-nested"),
                    count_earlier: false,
                }),
            )
            .expect("focused snapshot");
        assert_eq!(snap.earlier_turns, 0);
        assert_eq!(snap.has_more_turns, Some(true));
        assert_eq!(snap.turns.len(), 5);
        assert_eq!(snap.turns[0].id, "t-236");
        assert_eq!(snap.turns[4].id, "t-240");
        assert_eq!(
            snap.threads
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["th1"]
        );
        assert_eq!(snap.items.len(), 5 * 4 + 2);

        let focused = snap.focused.expect("focused turn");
        let focused_thread_ids: Vec<&str> = focused.threads.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(
            focused_thread_ids,
            vec!["th1", "child-owned", "nested-stale", "child-null-parent"]
        );
        assert!(focused.turns.iter().any(|t| t.id == "t-001"));
        assert!(focused.items.iter().any(|i| i.item["id"] == "deep-nested"));
        assert!(
            focused
                .items
                .iter()
                .any(|i| i.item["id"] == "null-child-msg")
        );
        assert!(!focused.threads.iter().any(|t| t.id.starts_with("cyc-")));

        let legacy_snap = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 5,
                    before: None,
                    item: Some("it-t1-3"),
                    count_earlier: true,
                }),
            )
            .expect("legacy item focus");
        assert_eq!(legacy_snap.earlier_turns, (total_turns - 5) as i64);
        assert!(
            legacy_snap
                .focused
                .expect("legacy focused")
                .turns
                .iter()
                .any(|t| t.id == "t-001")
        );

        for cyc_item in ["cyc-a-it", "cyc-self-it"] {
            let cyc_snap = db
                .session_snapshot(
                    "s1",
                    Some(SnapshotQuery {
                        turns: 5,
                        before: None,
                        item: Some(cyc_item),
                        count_earlier: false,
                    }),
                )
                .expect("cycle snapshot");
            assert!(cyc_snap.focused.is_none());
            assert!(!cyc_snap.threads.iter().any(|t| t.id.starts_with("cyc-")));
        }

        let cyc_hits = db
            .search_transcripts(
                "needle-cycle-988",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("cycle search");
        assert_eq!(cyc_hits.hits.len(), 1);
        assert_eq!(cyc_hits.hits[0].item_id, "cyc-a-it");
        assert_eq!(cyc_hits.hits[0].anchor_item_id, "cyc-a-it");

        let tie_page = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 2,
                    before: Some("t-004"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("tie page");
        assert_eq!(
            tie_page
                .turns
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t-002", "t-003"]
        );
        assert_eq!(tie_page.earlier_turns, 1);
        assert_eq!(tie_page.has_more_turns, Some(true));

        let tie_split = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: Some("t-003"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("tie split");
        assert_eq!(
            tie_split
                .turns
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t-002"]
        );
        assert_eq!(tie_split.earlier_turns, 1);
        assert_eq!(tie_split.has_more_turns, Some(true));

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s1', 't-241', 'th1', 'completed', '2026-12-10T00:05:00Z')",
                [],
            )?;
            Ok(())
        })
        .expect("append tail turn");

        let after_tail = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: Some("t-003"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("before unaffected by tail append");
        assert_eq!(
            after_tail
                .turns
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t-002"]
        );
        assert_eq!(after_tail.earlier_turns, 1);

        let exact_boundary = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 2,
                    before: Some("t-003"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("exact first boundary");
        assert_eq!(
            exact_boundary
                .turns
                .iter()
                .filter(|t| t.thread_id == "th1")
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t-001", "t-002"]
        );
        assert_eq!(
            exact_boundary
                .turns
                .iter()
                .filter(|t| t.thread_id != "th1")
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["child-owned-tu", "nested-stale-tu", "child-null-tu"]
        );
        assert_eq!(exact_boundary.earlier_turns, 0);
        assert_eq!(exact_boundary.has_more_turns, Some(false));

        let empty_before_first = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 5,
                    before: Some("t-001"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("before first");
        assert!(empty_before_first.turns.is_empty());
        assert!(empty_before_first.items.is_empty());
        assert_eq!(empty_before_first.threads.len(), 1);
        assert_eq!(empty_before_first.earlier_turns, 0);
        assert_eq!(empty_before_first.has_more_turns, Some(false));

        assert!(
            db.session_snapshot(
                "s2",
                Some(SnapshotQuery {
                    turns: 1,
                    before: Some("t-002"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .is_err()
        );
    }

    #[test]
    fn session_snapshot_skips_unattached_subagent_refs_caches_deep_chains_and_guards_limits() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let chain_depth: usize = 1000;
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
                 VALUES ('s1', 'p1', 'agent', 'user', 'R3', 'wk1', '{}', 'claude', 'assisted', 'idle', '/tmp/alpha', 'th1', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES ('s1', 'th1', NULL, NULL, '2026-12-10T00:00:00Z'),
                        ('s1', 'orphan-a', NULL, NULL, '2026-12-10T00:00:01Z'),
                        ('s1', 'cyc-x', 'cyc-y', 'cyc-y-it', '2026-12-10T00:00:02Z'),
                        ('s1', 'cyc-y', 'cyc-x', 'cyc-x-it', '2026-12-10T00:00:03Z'),
                        ('s1', 'child-fallback', NULL, NULL, '2026-12-10T00:00:04Z'),
                        ('s1', 'child-explicit-orphan', 'orphan-a', 'orphan-anchor', '2026-12-10T00:00:05Z'),
                        ('s1', 'mutual-b', NULL, NULL, '2026-12-10T00:00:06Z'),
                        ('s1', 'mutual-a', NULL, NULL, '2026-12-10T00:00:07Z');
                 INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s1', 'tu1', 'th1', 'completed', '2026-12-10T00:01:00Z'),
                        ('s1', 'tu2', 'th1', 'completed', '2026-12-10T00:02:00Z'),
                        ('s1', 'tu3', 'th1', 'completed', '2026-12-10T00:03:00Z'),
                        ('s1', 'orphan-tu', 'orphan-a', 'completed', '2026-12-10T00:00:01Z'),
                        ('s1', 'cyc-x-tu', 'cyc-x', 'completed', '2026-12-10T00:00:02Z'),
                        ('s1', 'cyc-y-tu', 'cyc-y', 'completed', '2026-12-10T00:00:03Z'),
                        ('s1', 'fallback-tu', 'child-fallback', 'completed', '2026-12-10T00:00:04Z'),
                        ('s1', 'explicit-orphan-tu', 'child-explicit-orphan', 'completed', '2026-12-10T00:00:05Z'),
                        ('s1', 'mutual-b-tu', 'mutual-b', 'completed', '2026-12-10T00:00:06Z'),
                        ('s1', 'mutual-a-tu', 'mutual-a', 'completed', '2026-12-10T00:00:07Z');
                 INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s1', 'orphan-anchor', 'orphan-a', 'orphan-tu', 0, 'assistant_message', 'completed', '{\"id\":\"orphan-anchor\",\"kind\":\"assistant_message\",\"text\":\"orphan\"}', '2026-12-10T00:00:01Z', '2026-12-10T00:00:01Z'),
                        ('s1', 'sub-orphan-first', 'orphan-a', 'orphan-tu', 1, 'subagent', 'completed', '{\"id\":\"sub-orphan-first\",\"kind\":\"subagent\",\"childThreadId\":\"child-fallback\"}', '2026-12-10T00:00:01Z', '2026-12-10T00:00:01Z'),
                        ('s1', 'cyc-x-it', 'cyc-x', 'cyc-x-tu', 0, 'subagent', 'completed', '{\"id\":\"cyc-x-it\",\"kind\":\"subagent\",\"childThreadId\":\"child-fallback\"}', '2026-12-10T00:00:02Z', '2026-12-10T00:00:02Z'),
                        ('s1', 'cyc-y-it', 'cyc-y', 'cyc-y-tu', 0, 'assistant_message', 'completed', '{\"id\":\"cyc-y-it\",\"kind\":\"assistant_message\",\"text\":\"cyc-y\"}', '2026-12-10T00:00:03Z', '2026-12-10T00:00:03Z'),
                        ('s1', 'sub-root-early', 'th1', 'tu1', 0, 'subagent', 'completed', '{\"id\":\"sub-root-early\",\"kind\":\"subagent\",\"childThreadId\":\"child-fallback\"}', '2026-12-10T00:01:00Z', '2026-12-10T00:01:00Z'),
                        ('s1', 'chain-root-anchor', 'th1', 'tu1', 1, 'assistant_message', 'completed', '{\"id\":\"chain-root-anchor\",\"kind\":\"assistant_message\",\"text\":\"chain-start\"}', '2026-12-10T00:01:01Z', '2026-12-10T00:01:01Z'),
                        ('s1', 'tu2-msg', 'th1', 'tu2', 0, 'assistant_message', 'completed', '{\"id\":\"tu2-msg\",\"kind\":\"assistant_message\",\"text\":\"mid\"}', '2026-12-10T00:02:00Z', '2026-12-10T00:02:00Z'),
                        ('s1', 'sub-root-late', 'th1', 'tu3', 0, 'subagent', 'completed', '{\"id\":\"sub-root-late\",\"kind\":\"subagent\",\"childThreadId\":\"child-fallback\"}', '2026-12-10T00:03:00Z', '2026-12-10T00:03:00Z'),
                        ('s1', 'sub-hijack-explicit', 'th1', 'tu3', 1, 'subagent', 'completed', '{\"id\":\"sub-hijack-explicit\",\"kind\":\"subagent\",\"childThreadId\":\"child-explicit-orphan\"}', '2026-12-10T00:03:01Z', '2026-12-10T00:03:01Z'),
                        ('s1', 'fallback-msg', 'child-fallback', 'fallback-tu', 0, 'assistant_message', 'completed', '{\"id\":\"fallback-msg\",\"kind\":\"assistant_message\",\"text\":\"needle-fallback-r3\"}', '2026-12-10T00:00:04Z', '2026-12-10T00:00:04Z'),
                        ('s1', 'explicit-orphan-msg', 'child-explicit-orphan', 'explicit-orphan-tu', 0, 'assistant_message', 'completed', '{\"id\":\"explicit-orphan-msg\",\"kind\":\"assistant_message\",\"text\":\"needle-explicit-orphan-r3\"}', '2026-12-10T00:00:05Z', '2026-12-10T00:00:05Z'),
                        ('s1', 'mutual-b-to-a', 'mutual-b', 'mutual-b-tu', 0, 'subagent', 'completed', '{\"id\":\"mutual-b-to-a\",\"kind\":\"subagent\",\"childThreadId\":\"mutual-a\"}', '2026-12-10T00:00:06Z', '2026-12-10T00:00:06Z'),
                        ('s1', 'mutual-a-to-b', 'mutual-a', 'mutual-a-tu', 0, 'subagent', 'completed', '{\"id\":\"mutual-a-to-b\",\"kind\":\"subagent\",\"childThreadId\":\"mutual-b\"}', '2026-12-10T00:00:07Z', '2026-12-10T00:00:07Z'),
                        ('s1', 'mutual-root-to-a', 'th1', 'tu1', 2, 'subagent', 'completed', '{\"id\":\"mutual-root-to-a\",\"kind\":\"subagent\",\"childThreadId\":\"mutual-a\"}', '2026-12-10T00:01:02Z', '2026-12-10T00:01:02Z'),
                        ('s1', 'mutual-b-msg', 'mutual-b', 'mutual-b-tu', 1, 'assistant_message', 'completed', '{\"id\":\"mutual-b-msg\",\"kind\":\"assistant_message\",\"text\":\"needle-mutual-r3\"}', '2026-12-10T00:00:08Z', '2026-12-10T00:00:08Z');",
            )?;

            let mut thread_stmt = conn.prepare(
                "INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES ('s1', ?1, ?2, ?3, ?4)",
            )?;
            let mut turn_stmt = conn.prepare(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s1', ?1, ?2, 'completed', '2026-12-10T00:01:05Z')",
            )?;
            let mut item_stmt = conn.prepare(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s1', ?1, ?2, ?3, 0, 'assistant_message', 'completed', ?4, '2026-12-10T00:01:05Z', '2026-12-10T00:01:05Z')",
            )?;

            for i in 1..=chain_depth {
                let tid = format!("chain-{i:04}");
                let (pt, pi) = if i == 1 {
                    ("th1".to_string(), "chain-root-anchor".to_string())
                } else {
                    (format!("chain-{:04}", i - 1), format!("chain-it-{:04}", i - 1))
                };
                let created = format!("2026-12-10T01:{:02}:{:02}Z", (chain_depth - i) / 60, (chain_depth - i) % 60);
                thread_stmt.execute(params![tid, pt, pi, created])?;
                let turn_id = format!("chain-tu-{i:04}");
                turn_stmt.execute(params![turn_id, tid])?;
                let item_id = format!("chain-it-{i:04}");
                let text = if i == chain_depth {
                    "needle-chain-1000-r3"
                } else {
                    "hop"
                };
                let data = format!(
                    "{{\"id\":\"{item_id}\",\"kind\":\"assistant_message\",\"text\":\"{text}\"}}"
                );
                item_stmt.execute(params![item_id, tid, turn_id, data])?;
            }

            for i in 1..=chain_depth {
                let tid = format!("dead-{i:04}");
                let prev = if i == 1 { chain_depth } else { i - 1 };
                let pt = format!("dead-{prev:04}");
                let pi = format!("dead-it-{prev:04}");
                thread_stmt.execute(params![tid, pt, pi, "2026-12-10T02:00:00Z"])?;
                let turn_id = format!("dead-tu-{i:04}");
                turn_stmt.execute(params![turn_id, tid])?;
                let item_id = format!("dead-it-{i:04}");
                let data = format!(
                    "{{\"id\":\"{item_id}\",\"kind\":\"assistant_message\",\"text\":\"dead\"}}"
                );
                item_stmt.execute(params![item_id, tid, turn_id, data])?;
            }
            Ok(())
        })
        .expect("seed r3 graph");

        let fallback_hits = db
            .search_transcripts(
                "needle-fallback-r3",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("search fallback");
        assert_eq!(fallback_hits.hits.len(), 1);
        assert_eq!(fallback_hits.hits[0].item_id, "fallback-msg");
        assert_eq!(fallback_hits.hits[0].anchor_item_id, "sub-root-early");

        let mutual_hits = db
            .search_transcripts(
                "needle-mutual-r3",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("search mutual");
        assert_eq!(mutual_hits.hits.len(), 1);
        assert_eq!(mutual_hits.hits[0].anchor_item_id, "mutual-root-to-a");

        let chain_hits = db
            .search_transcripts(
                "needle-chain-1000-r3",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("search chain 1000");
        assert_eq!(chain_hits.hits.len(), 1);
        assert_eq!(chain_hits.hits[0].item_id, "chain-it-1000");
        assert_eq!(chain_hits.hits[0].anchor_item_id, "chain-root-anchor");

        let snap_fallback = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: None,
                    item: Some("fallback-msg"),
                    count_earlier: false,
                }),
            )
            .expect("snapshot fallback focus");
        assert_eq!(
            snap_fallback
                .threads
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["th1"]
        );
        assert_eq!(
            snap_fallback
                .turns
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["tu3"]
        );
        let focused = snap_fallback.focused.expect("focused fallback");
        assert!(focused.threads.iter().any(|t| t.id == "child-fallback"));
        assert!(focused.threads.iter().any(|t| t.id == "mutual-a"));
        assert!(focused.threads.iter().any(|t| t.id == "mutual-b"));
        assert!(focused.threads.iter().any(|t| t.id == "chain-1000"));
        assert!(
            !focused
                .threads
                .iter()
                .any(|t| t.id == "child-explicit-orphan")
        );
        assert!(!focused.threads.iter().any(|t| t.id.starts_with("dead-")));
        assert!(focused.turns.iter().any(|t| t.id == "tu1"));
        assert!(focused.items.iter().any(|i| i.item["id"] == "fallback-msg"));

        let snap_normal_tu1 = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: Some("tu2"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("normal page tu1");
        assert!(
            snap_normal_tu1
                .threads
                .iter()
                .any(|t| t.id == "child-fallback")
        );
        assert!(
            snap_normal_tu1
                .items
                .iter()
                .any(|i| i.item["id"] == "fallback-msg")
        );
        assert!(
            !snap_normal_tu1
                .threads
                .iter()
                .any(|t| t.id == "child-explicit-orphan")
        );

        let snap_explicit_orphan = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: None,
                    item: Some("explicit-orphan-msg"),
                    count_earlier: false,
                }),
            )
            .expect("explicit orphan preserved");
        assert!(snap_explicit_orphan.focused.is_none());
        assert_eq!(
            snap_explicit_orphan
                .threads
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["th1"]
        );

        let snap_deep_chain = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: None,
                    item: Some("chain-it-1000"),
                    count_earlier: false,
                }),
            )
            .expect("deep chain 1000 focus");
        let deep_focused = snap_deep_chain.focused.expect("deep chain focused");
        assert!(deep_focused.turns.iter().any(|t| t.id == "tu1"));
        assert!(
            deep_focused
                .items
                .iter()
                .any(|i| i.item["id"] == "chain-it-1000")
        );

        let snap_dead_chain = db
            .session_snapshot(
                "s1",
                Some(SnapshotQuery {
                    turns: 1,
                    before: None,
                    item: Some("dead-it-1000"),
                    count_earlier: false,
                }),
            )
            .expect("dead chain 1000");
        assert!(snap_dead_chain.focused.is_none());

        for bad_turns in [0usize, 501, usize::MAX] {
            let err = db
                .session_snapshot(
                    "s1",
                    Some(SnapshotQuery {
                        turns: bad_turns,
                        before: None,
                        item: None,
                        count_earlier: true,
                    }),
                )
                .expect_err("invalid turns rejected");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_query",
                    ..
                }
            ));
        }

        db.with_conn(|conn| {
            let err = load_root_turn_window(conn, "s1", "th1", 0, None)
                .expect_err("limit 0 rejected directly");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_query",
                    ..
                }
            ));
            let (rows, has_more) = load_root_turn_window(conn, "s1", "th1", usize::MAX, None)?;
            assert_eq!(rows.len(), 3);
            assert!(!has_more);
            Ok(())
        })
        .expect("direct window limit guards");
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
    fn session_snapshot_parentless_mutual_cycle_1000_nodes_and_51_turn_window() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("db");
        let n_cycle = 1000usize;
        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
                 VALUES ('s-cyc', 'p1', 'agent', 'user', 'Cycle', 'wk-c', '{}', 'claude', 'assisted', 'idle', '/tmp/alpha', 'th-cyc', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z'),
                        ('s-51', 'p1', 'agent', 'user', 'Turns51', 'wk-51', '{}', 'claude', 'assisted', 'idle', '/tmp/alpha', 'th-51', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES ('s-cyc', 'th-cyc', NULL, NULL, '2026-12-10T00:00:00Z'),
                        ('s-51', 'th-51', NULL, NULL, '2026-12-10T00:00:00Z');
                 INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-cyc', 'tu-c1', 'th-cyc', 'completed', '2026-12-10T00:01:00Z'),
                        ('s-cyc', 'tu-c2', 'th-cyc', 'completed', '2026-12-10T00:02:00Z');",
            )?;

            let mut th_stmt = conn.prepare(
                "INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES ('s-cyc', ?1, NULL, NULL, ?2)",
            )?;
            let mut tu_stmt = conn.prepare(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-cyc', ?1, ?2, 'completed', '2026-12-10T00:01:10Z')",
            )?;
            let mut it_stmt = conn.prepare(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s-cyc', ?1, ?2, ?3, ?4, ?5, 'completed', ?6, '2026-12-10T00:01:10Z', '2026-12-10T00:01:10Z')",
            )?;

            for i in 1..=n_cycle {
                let tid = format!("mc-{i:04}");
                let created = format!("2026-12-10T01:{:02}:{:02}Z", i / 60, i % 60);
                th_stmt.execute(params![tid, created])?;
                tu_stmt.execute(params![format!("mc-tu-{i:04}"), tid])?;
            }
            for i in 1..=n_cycle {
                let child = format!("mc-{i:04}");
                if i == 1 {
                    let from_next = format!("mc-{:04}", i + 1);
                    let from_next_tu = format!("mc-tu-{:04}", i + 1);
                    let data_next = format!(
                        "{{\"id\":\"mc-sub-2-1\",\"kind\":\"subagent\",\"childThreadId\":\"{child}\"}}"
                    );
                    it_stmt.execute(params![
                        "mc-sub-2-1",
                        from_next,
                        from_next_tu,
                        0i64,
                        "subagent",
                        data_next
                    ])?;
                    let data_root = format!(
                        "{{\"id\":\"mc-sub-root-1\",\"kind\":\"subagent\",\"childThreadId\":\"{child}\"}}"
                    );
                    it_stmt.execute(params![
                        "mc-sub-root-1",
                        "th-cyc",
                        "tu-c1",
                        0i64,
                        "subagent",
                        data_root
                    ])?;
                } else if i < n_cycle {
                    let from_next = format!("mc-{:04}", i + 1);
                    let from_next_tu = format!("mc-tu-{:04}", i + 1);
                    let sub_next_id = format!("mc-sub-next-{i:04}");
                    let data_next = format!(
                        "{{\"id\":\"{sub_next_id}\",\"kind\":\"subagent\",\"childThreadId\":\"{child}\"}}"
                    );
                    it_stmt.execute(params![
                        sub_next_id,
                        from_next,
                        from_next_tu,
                        0i64,
                        "subagent",
                        data_next
                    ])?;
                    let from_prev = format!("mc-{:04}", i - 1);
                    let from_prev_tu = format!("mc-tu-{:04}", i - 1);
                    let sub_prev_id = format!("mc-sub-prev-{i:04}");
                    let data_prev = format!(
                        "{{\"id\":\"{sub_prev_id}\",\"kind\":\"subagent\",\"childThreadId\":\"{child}\"}}"
                    );
                    it_stmt.execute(params![
                        sub_prev_id,
                        from_prev,
                        from_prev_tu,
                        1i64,
                        "subagent",
                        data_prev
                    ])?;
                } else {
                    let from_prev = format!("mc-{:04}", i - 1);
                    let from_prev_tu = format!("mc-tu-{:04}", i - 1);
                    let sub_prev_id = format!("mc-sub-prev-{i:04}");
                    let data_prev = format!(
                        "{{\"id\":\"{sub_prev_id}\",\"kind\":\"subagent\",\"childThreadId\":\"{child}\"}}"
                    );
                    it_stmt.execute(params![
                        sub_prev_id,
                        from_prev,
                        from_prev_tu,
                        1i64,
                        "subagent",
                        data_prev
                    ])?;
                }
            }
            it_stmt.execute(params![
                "mc-msg-1000",
                "mc-1000",
                "mc-tu-1000",
                2i64,
                "assistant_message",
                "{\"id\":\"mc-msg-1000\",\"kind\":\"assistant_message\",\"text\":\"needle-mutual-1000-rd988\"}"
            ])?;
            it_stmt.execute(params![
                "mc-latest-msg",
                "th-cyc",
                "tu-c2",
                0i64,
                "assistant_message",
                "{\"id\":\"mc-latest-msg\",\"kind\":\"assistant_message\",\"text\":\"latest-cyc\"}"
            ])?;

            let mut tu51 = conn.prepare(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-51', ?1, 'th-51', 'completed', ?2)",
            )?;
            let mut it51 = conn.prepare(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s-51', ?1, 'th-51', ?2, 0, 'assistant_message', 'completed', ?3, ?4, ?4)",
            )?;
            for i in 1..=51usize {
                let turn_id = format!("t51-{i:02}");
                let item_id = format!("it51-{i:02}");
                let ts = format!("2026-12-10T02:{:02}:{:02}Z", i / 60, i % 60);
                let text = if i == 1 {
                    "needle-51-oldest-db"
                } else {
                    "regular-turn"
                };
                let data = format!(
                    "{{\"id\":\"{item_id}\",\"kind\":\"assistant_message\",\"text\":\"{text}\"}}"
                );
                tu51.execute(params![turn_id, ts])?;
                it51.execute(params![item_id, turn_id, data, ts])?;
            }
            Ok(())
        })
        .expect("seed mutual cycle and 51-turn session");

        let hits = db
            .search_transcripts(
                "needle-mutual-1000-rd988",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("search 1000 mutual cycle");
        assert_eq!(hits.hits.len(), 1);
        assert_eq!(hits.hits[0].item_id, "mc-msg-1000");
        assert_eq!(hits.hits[0].anchor_item_id, "mc-sub-root-1");

        let cyc_snap = db
            .session_snapshot(
                "s-cyc",
                Some(SnapshotQuery {
                    turns: 1,
                    before: None,
                    item: Some("mc-msg-1000"),
                    count_earlier: false,
                }),
            )
            .expect("snapshot 1000 mutual cycle");
        assert_eq!(
            cyc_snap
                .threads
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["th-cyc"]
        );
        assert_eq!(
            cyc_snap
                .turns
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["tu-c2"]
        );
        let cyc_focused = cyc_snap.focused.expect("focused 1000 mutual cycle");
        assert_eq!(cyc_focused.threads.len(), n_cycle + 1);
        assert!(cyc_focused.turns.iter().any(|t| t.id == "tu-c1"));
        assert!(!cyc_focused.turns.iter().any(|t| t.id == "tu-c2"));
        assert!(
            cyc_focused
                .items
                .iter()
                .any(|i| i.item["id"] == "mc-msg-1000")
        );

        let snap_51 = db
            .session_snapshot(
                "s-51",
                Some(SnapshotQuery {
                    turns: 20,
                    before: None,
                    item: Some("it51-01"),
                    count_earlier: false,
                }),
            )
            .expect("51-turn outside 20-turn window");
        assert_eq!(snap_51.earlier_turns, 0);
        assert_eq!(snap_51.has_more_turns, Some(true));
        assert_eq!(snap_51.turns.len(), 20);
        assert_eq!(snap_51.turns.first().expect("first").id, "t51-32");
        assert_eq!(snap_51.turns.last().expect("last").id, "t51-51");
        let focused_51 = snap_51.focused.expect("focused turn 1");
        assert_eq!(
            focused_51
                .turns
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            vec!["t51-01"]
        );
        assert!(focused_51.items.iter().any(|i| i.item["id"] == "it51-01"));

        let snap_51_latest = db
            .session_snapshot(
                "s-51",
                Some(SnapshotQuery {
                    turns: 20,
                    before: None,
                    item: Some("it51-51"),
                    count_earlier: true,
                }),
            )
            .expect("51-turn inside latest window");
        assert!(snap_51_latest.focused.is_none());
        assert_eq!(snap_51_latest.earlier_turns, 31);

        let page_mid = db
            .session_snapshot(
                "s-51",
                Some(SnapshotQuery {
                    turns: 20,
                    before: Some("t51-32"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("51-turn page 2");
        assert_eq!(page_mid.turns.len(), 20);
        assert_eq!(page_mid.turns.first().expect("first").id, "t51-12");
        assert_eq!(page_mid.turns.last().expect("last").id, "t51-31");
        assert_eq!(page_mid.earlier_turns, 11);
        assert_eq!(page_mid.has_more_turns, Some(true));

        let page_oldest = db
            .session_snapshot(
                "s-51",
                Some(SnapshotQuery {
                    turns: 20,
                    before: Some("t51-12"),
                    item: None,
                    count_earlier: true,
                }),
            )
            .expect("51-turn page 3");
        assert_eq!(page_oldest.turns.len(), 11);
        assert_eq!(page_oldest.turns.first().expect("first").id, "t51-01");
        assert_eq!(page_oldest.turns.last().expect("last").id, "t51-11");
        assert_eq!(page_oldest.earlier_turns, 0);
        assert_eq!(page_oldest.has_more_turns, Some(false));

        db.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, root_thread_id, created_at, updated_at)
                 VALUES ('s-multi', 'p1', 'agent', 'user', 'MultiExit', 'wk-m', '{}', 'claude', 'assisted', 'idle', '/tmp/alpha', 'th-m', '2026-12-10T00:00:00Z', '2026-12-10T00:00:00Z');
                 INSERT INTO threads (session_id, id, parent_thread_id, parent_item_id, created_at)
                 VALUES ('s-multi', 'th-m', NULL, NULL, '2026-12-10T00:00:00Z'),
                        ('s-multi', 'me-a', NULL, NULL, '2026-12-10T00:00:01Z'),
                        ('s-multi', 'me-b', NULL, NULL, '2026-12-10T00:00:02Z'),
                        ('s-multi', 'me-c', NULL, NULL, '2026-12-10T00:00:03Z');
                 INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-multi', 'tu-m1', 'th-m', 'completed', '2026-12-10T00:01:00Z'),
                        ('s-multi', 'tu-m2', 'th-m', 'completed', '2026-12-10T00:02:00Z'),
                        ('s-multi', 'me-a-tu', 'me-a', 'completed', '2026-12-10T00:01:01Z'),
                        ('s-multi', 'me-b-tu', 'me-b', 'completed', '2026-12-10T00:02:01Z'),
                        ('s-multi', 'me-c-tu', 'me-c', 'completed', '2026-12-10T00:02:02Z');
                 INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s-multi', 'me-root-a', 'th-m', 'tu-m1', 0, 'subagent', 'completed', '{\"id\":\"me-root-a\",\"kind\":\"subagent\",\"childThreadId\":\"me-a\"}', '2026-12-10T00:01:00Z', '2026-12-10T00:01:00Z'),
                        ('s-multi', 'me-c-to-a', 'me-c', 'me-c-tu', 0, 'subagent', 'completed', '{\"id\":\"me-c-to-a\",\"kind\":\"subagent\",\"childThreadId\":\"me-a\"}', '2026-12-10T00:01:01Z', '2026-12-10T00:01:01Z'),
                        ('s-multi', 'me-root-b', 'th-m', 'tu-m2', 0, 'subagent', 'completed', '{\"id\":\"me-root-b\",\"kind\":\"subagent\",\"childThreadId\":\"me-b\"}', '2026-12-10T00:02:00Z', '2026-12-10T00:02:00Z'),
                        ('s-multi', 'me-c-to-b', 'me-c', 'me-c-tu', 1, 'subagent', 'completed', '{\"id\":\"me-c-to-b\",\"kind\":\"subagent\",\"childThreadId\":\"me-b\"}', '2026-12-10T00:02:01Z', '2026-12-10T00:02:01Z'),
                        ('s-multi', 'me-b-to-c', 'me-b', 'me-b-tu', 0, 'subagent', 'completed', '{\"id\":\"me-b-to-c\",\"kind\":\"subagent\",\"childThreadId\":\"me-c\"}', '2026-12-10T00:02:02Z', '2026-12-10T00:02:02Z'),
                        ('s-multi', 'me-a-to-c', 'me-a', 'me-a-tu', 0, 'subagent', 'completed', '{\"id\":\"me-a-to-c\",\"kind\":\"subagent\",\"childThreadId\":\"me-c\"}', '2026-12-10T00:02:03Z', '2026-12-10T00:02:03Z'),
                        ('s-multi', 'me-a-msg', 'me-a', 'me-a-tu', 1, 'assistant_message', 'completed', '{\"id\":\"me-a-msg\",\"kind\":\"assistant_message\",\"text\":\"needle-multi-exit-a\"}', '2026-12-10T00:01:02Z', '2026-12-10T00:01:02Z'),
                        ('s-multi', 'me-c-msg', 'me-c', 'me-c-tu', 2, 'assistant_message', 'completed', '{\"id\":\"me-c-msg\",\"kind\":\"assistant_message\",\"text\":\"needle-multi-exit-c\"}', '2026-12-10T00:02:04Z', '2026-12-10T00:02:04Z');",
            )?;
            Ok(())
        })
        .expect("seed multi-exit db session");

        let me_a_hits = db
            .search_transcripts(
                "needle-multi-exit-a",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("search multi-exit a");
        assert_eq!(me_a_hits.hits.len(), 1);
        assert_eq!(me_a_hits.hits[0].anchor_item_id, "me-root-a");

        let me_c_hits = db
            .search_transcripts(
                "needle-multi-exit-c",
                crate::models::TranscriptSearchScope::default(),
                10,
                None,
            )
            .expect("search multi-exit c");
        assert_eq!(me_c_hits.hits.len(), 1);
        assert_eq!(me_c_hits.hits[0].anchor_item_id, "me-root-b");

        let me_snap = db
            .session_snapshot(
                "s-multi",
                Some(SnapshotQuery {
                    turns: 1,
                    before: None,
                    item: Some("me-a-msg"),
                    count_earlier: false,
                }),
            )
            .expect("snapshot multi-exit focus");
        let latest_threads: Vec<&str> = me_snap.threads.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(latest_threads, vec!["th-m", "me-b", "me-c"]);
        let me_focused = me_snap.focused.expect("focused me-a");
        let focused_threads: Vec<&str> = me_focused.threads.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(focused_threads, vec!["th-m", "me-a"]);
        assert!(me_focused.items.iter().any(|i| i.item["id"] == "me-a-msg"));
        assert!(!me_focused.items.iter().any(|i| i.item["id"] == "me-c-msg"));
    }

    #[test]
    fn every_provider_prices_its_catalogs_and_a_new_one_needs_an_override() {
        let cost = |provider: &str, model: &str, overrides: &[ModelPriceRate]| {
            resolve_turn_cost_details(
                &TurnCostInput {
                    provider,
                    model,
                    input_tokens: 1_000_000,
                    output_tokens: 0,
                    cache_read_tokens: 0,
                    cache_write_tokens: 0,
                    cache_write_5m_tokens: 0,
                    cache_write_1h_tokens: 0,
                    reasoning_tokens: 0,
                    reported_cost_usd: None,
                },
                overrides,
            )
        };
        for provider in ProviderId::ALL {
            let registration = provider.registration();
            for catalog in registration.price_catalogs {
                for price in catalog.models {
                    assert_eq!(
                        cost(registration.id, price.model, &[]),
                        (Some(price.input_per_m_tok), "estimated"),
                        "{} {}",
                        registration.id,
                        price.model
                    );
                    assert!(
                        bundled_price_models_for_provider(registration.id)
                            .iter()
                            .any(|model| model == price.model)
                    );
                }
            }
        }

        assert_eq!(cost("newcli", "opus", &[]), (None, "unpriced"));
        assert!(bundled_price_models_for_provider("newcli").is_empty());
        assert_eq!(cost("newcli", "anthropic/opus", &[]).1, "estimated");
        let own = [ModelPriceRate {
            provider: "newcli".to_string(),
            model: "alpha-large".to_string(),
            input_per_m_tok: 7.0,
            output_per_m_tok: 0.0,
            cache_read_per_m_tok: 0.0,
            cache_write_per_m_tok: 0.0,
        }];
        assert_eq!(
            cost("newcli", "alpha-large", &own),
            (Some(7.0), "estimated")
        );
        assert_eq!(uncached_ledger_input("newcli", 100, 30), 100);
        assert_eq!(additive_reasoning_tokens("newcli", 5), 0);
    }
}
