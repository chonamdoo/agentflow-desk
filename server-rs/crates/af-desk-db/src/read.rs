use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rusqlite::{
    Connection, OptionalExtension, Row, params, params_from_iter, types::Value as SqlValue,
};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::{
    ActivitySummary, ArchivedSessionsPage, ArtifactRecord, AutomationRecord, AutomationRunRecord,
    EventRecord, InboxCounts, InboxItemRecord, ItemRecord, ProjectExecution, ProjectRecord,
    QueuedMessageRecord, RateLimitWindowRecord, RateLimitsResponse, ResumableSessionItem,
    RunnerRecord, SessionRecord, SessionSnapshotResponse, ThreadItemsPage, ThreadRecord,
    TokenCountsSummary, TranscriptSearchHit, TranscriptSearchResponse, TurnRecord, UsageBucket,
    UsageBudgetsResponse, UsageProjectSummary, UsageReportResponse, UsageSessionSummary,
    UsageSettingsResponse,
};
use crate::settings::{normalize_provider_id, read_usage_settings_json};

pub const DEFAULT_USAGE_PRICES_AS_OF: &str = "2026-11-26";
const SNAPSHOT_ARCHIVED_DAYS: i64 = 7;
const SNAPSHOT_ARCHIVED_MAX: i64 = 100;
const HISTORY_FILES_MAX: usize = 64;
const HISTORY_PATCH_BYTES_MAX: usize = 16_384;

pub(crate) const PROJECT_SELECT: &str = "SELECT id, kind, name, slug, path, is_git_repo, default_branch, default_provider, default_model, default_effort, autonomy, autonomy_mode, vision_path, factory_limits, kill_switch, timezone, agent_ci_env, execution_backend, pinned, sort_order, github, remote_warning, created_at, updated_at, archived_at FROM projects";

pub(crate) const SESSION_SELECT: &str = "SELECT id, project_id, role, parent_session_id, started_by, purpose, work_key, scope, progress, title, provider, account_id, model, effort, autonomy, plan_mode, checks, status, cwd, worktree_path, branch, base_branch, issue, pr, resume_token, runner_id, automation_run_id, root_thread_id, created_at, updated_at, ended_at, archived_at, worktree_removed_at, forked_from, start_meta, af_run, af_task, af_attempt, result, start_error, mcp_servers FROM sessions";

fn parse_json_opt(raw: Option<String>) -> Option<Value> {
    raw.and_then(|s| serde_json::from_str(&s).ok())
}

fn parse_json_req(raw: String, fallback: Value) -> Value {
    serde_json::from_str(&raw).unwrap_or(fallback)
}

pub(crate) fn row_to_project(row: &Row<'_>) -> rusqlite::Result<ProjectRecord> {
    let kind: String = row.get(1)?;
    let github = if kind == "github" {
        parse_json_opt(row.get(20)?)
    } else {
        None
    };
    let remote_warning = parse_json_opt(row.get(21)?);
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
        autonomy: row.get(10)?,
        autonomy_mode: row.get(11)?,
        vision_path: row.get(12)?,
        factory_limits: parse_json_opt(row.get(13)?),
        kill_switch: row.get::<_, i64>(14)? != 0,
        timezone: row.get(15)?,
        agent_ci_env: row.get::<_, i64>(16)? != 0,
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
        .and_then(|m| m.get("sessionMode"))
        .or_else(|| meta_inner.and_then(|m| m.get("sessionMode")))
        .cloned();
    let lens = start_meta
        .as_ref()
        .and_then(|m| m.get("lens"))
        .or_else(|| meta_inner.and_then(|m| m.get("lens")))
        .cloned();

    Ok(SessionRecord {
        id: row.get(0)?,
        project_id: row.get(1)?,
        role: row.get(2)?,
        parent_session_id: row.get(3)?,
        started_by: parse_json_req(row.get(4)?, json!({})),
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
        plan_mode: row.get::<_, i64>(15)? != 0,
        checks: parse_json_opt(row.get(16)?),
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
        forked_from: parse_json_opt(row.get(33)?),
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

fn row_to_turn(row: &Row<'_>) -> rusqlite::Result<TurnRecord> {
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
    })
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

    pub fn list_events_after(
        &self,
        after_seq: i64,
        limit: usize,
    ) -> Result<Vec<EventRecord>, DbError> {
        let cap = limit.clamp(1, 2000) as i64;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT seq, session_id, type, payload, ts FROM events
                 WHERE seq > ?1 ORDER BY seq ASC LIMIT ?2",
            )?;
            let rows = stmt.query_map(params![after_seq, cap], |row| {
                let raw_payload: String = row.get(3)?;
                let payload = parse_json_req(raw_payload, json!({}));
                Ok(EventRecord {
                    seq: row.get(0)?,
                    session_id: row.get(1)?,
                    event_type: row.get(2)?,
                    payload,
                    ts: row.get(4)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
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

    pub fn get_session(&self, id: &str) -> Result<SessionRecord, DbError> {
        self.with_conn(|conn| get_session_on_conn(conn, id))
    }

    pub fn snapshot_sessions(&self) -> Result<Vec<SessionRecord>, DbError> {
        self.with_conn(|conn| {
            let since = (Utc::now() - Duration::days(SNAPSHOT_ARCHIVED_DAYS)).to_rfc3339();
            let sql = format!(
                "{SESSION_SELECT}
                 WHERE archived_at IS NULL
                    OR id IN (
                      SELECT id FROM sessions
                      WHERE archived_at IS NOT NULL AND archived_at >= ?1
                      ORDER BY archived_at DESC LIMIT ?2
                    )
                 ORDER BY created_at ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params![since, SNAPSHOT_ARCHIVED_MAX], row_to_session)?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn archived_session_counts(&self) -> Result<BTreeMap<String, i64>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT project_id, COUNT(*) FROM sessions
                 WHERE role IN ('agent', 'pm') AND archived_at IS NOT NULL AND project_id IS NOT NULL
                 GROUP BY project_id",
            )?;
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
                 WHERE project_id = ?1 AND role IN ('agent', 'pm') AND archived_at IS NOT NULL{cursor_clause}
                 ORDER BY archived_at DESC, id DESC LIMIT ?{limit_param}"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), row_to_session)?;
            let mut all = Vec::new();
            for row in rows {
                all.push(row?);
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

    pub fn list_resumable_sessions(&self) -> Result<Vec<ResumableSessionItem>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, project_id, title, role, status, provider, account_id, updated_at
                 FROM sessions
                 WHERE archived_at IS NULL
                   AND status != 'archived'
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
                 LIMIT 200",
            )?;
            let rows = stmt.query_map([], |r| {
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
                out.push(row?);
            }
            Ok(out)
        })
    }

    pub fn role_session_refs(&self) -> Result<(Option<String>, BTreeMap<String, String>), DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, role, project_id FROM sessions
                 WHERE role IN ('orchestrator', 'pm') AND archived_at IS NULL
                 ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                ))
            })?;
            let mut orchestrator = None;
            let mut pms = BTreeMap::new();
            for row in rows {
                let (id, role, project_id) = row?;
                if role == "orchestrator" {
                    orchestrator = Some(id);
                } else if let Some(pid) = project_id {
                    pms.insert(pid, id);
                }
            }
            Ok((orchestrator, pms))
        })
    }

    pub fn list_queued_messages(
        &self,
        session_id: &str,
    ) -> Result<Vec<QueuedMessageRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, input, sender, created_at FROM queued_messages
                 WHERE session_id = ?1 ORDER BY created_at ASC",
            )?;
            let rows = stmt.query_map([session_id], |r| {
                Ok(QueuedMessageRecord {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    input: parse_json_req(r.get(2)?, json!({})),
                    sender: r.get(3)?,
                    created_at: r.get(4)?,
                })
            })?;
            let mut out = Vec::new();
            for row in rows {
                out.push(row?);
            }
            Ok(out)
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
                "SELECT EXISTS(SELECT 1 FROM sessions s WHERE s.id = ?1 AND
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

    pub fn session_snapshot(
        &self,
        session_id: &str,
        turns_limit: Option<usize>,
    ) -> Result<SessionSnapshotResponse, DbError> {
        self.with_conn(|conn| {
            let seq: i64 =
                conn.query_row("SELECT COALESCE(MAX(seq), 0) FROM events", [], |r| r.get(0))?;
            let session = get_session_on_conn(conn, session_id)?;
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
            let all_turns = list_turns_on_conn(conn, session_id)?;
            let all_items = list_items_on_conn(conn, session_id)?;
            let work_items = crate::work_items::list_session_work_items_on_conn(conn, session_id)?;

            let Some(limit) = turns_limit else {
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
                });
            };

            let root_id = session.root_thread_id.clone().or_else(|| {
                threads
                    .iter()
                    .find(|t| t.parent_thread_id.is_none())
                    .map(|t| t.id.clone())
            });
            let Some(root_id) = root_id else {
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
                });
            };

            let root_turns: Vec<&TurnRecord> = all_turns
                .iter()
                .filter(|t| t.thread_id == root_id)
                .collect();
            let total_root = root_turns.len();
            let keep_count = limit.max(1).min(total_root);
            let earlier_turns = (total_root - keep_count) as i64;
            let has_more = total_root > keep_count;
            let kept_root_turn_ids: HashSet<String> = root_turns[total_root - keep_count..]
                .iter()
                .map(|t| t.id.clone())
                .collect();

            let mut included_threads: HashSet<String> = HashSet::from([root_id.clone()]);
            let mut included_items: Vec<ItemRecord> = all_items
                .iter()
                .filter(|it| it.thread_id == root_id && kept_root_turn_ids.contains(&it.turn_id))
                .cloned()
                .collect();
            let mut frontier_item_ids: HashSet<String> = included_items
                .iter()
                .filter_map(|it| {
                    it.item
                        .get("id")
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                })
                .collect();

            while !frontier_item_ids.is_empty() {
                let mut next_threads = Vec::new();
                for th in &threads {
                    if !included_threads.contains(&th.id)
                        && th
                            .parent_item_id
                            .as_ref()
                            .is_some_and(|pid| frontier_item_ids.contains(pid))
                    {
                        next_threads.push(th.id.clone());
                    }
                }
                for it in &included_items {
                    if it.item.get("kind").and_then(Value::as_str) == Some("subagent")
                        && let Some(cid) = it.item.get("childThreadId").and_then(Value::as_str)
                        && !included_threads.contains(cid)
                    {
                        next_threads.push(cid.to_string());
                    }
                }
                if next_threads.is_empty() {
                    break;
                }
                for tid in &next_threads {
                    included_threads.insert(tid.clone());
                }
                frontier_item_ids.clear();
                for it in &all_items {
                    if next_threads.contains(&it.thread_id) {
                        if let Some(id) = it.item.get("id").and_then(Value::as_str) {
                            frontier_item_ids.insert(id.to_string());
                        }
                        included_items.push(it.clone());
                    }
                }
            }

            let out_threads: Vec<ThreadRecord> = threads
                .into_iter()
                .filter(|t| included_threads.contains(&t.id))
                .collect();
            let out_turns: Vec<TurnRecord> = all_turns
                .into_iter()
                .filter(|t| {
                    if t.thread_id == root_id {
                        kept_root_turn_ids.contains(&t.id)
                    } else {
                        included_threads.contains(&t.thread_id)
                    }
                })
                .collect();

            Ok(SessionSnapshotResponse {
                seq,
                session,
                project_archived,
                threads: out_threads,
                turns: out_turns,
                items: included_items,
                work_items,
                earlier_turns,
                has_more_turns: Some(has_more),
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
            Ok(out)
        })
    }

    pub fn inbox_counts(&self) -> Result<InboxCounts, DbError> {
        self.with_conn(|conn| {
            let (open, needs_you, total): (i64, i64, i64) = conn.query_row(
                "SELECT
                    COALESCE(SUM(CASE WHEN status = 'open' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN status = 'open' AND notify = 'needs_you' THEN 1 ELSE 0 END), 0),
                    COUNT(*)
                 FROM inbox_items",
                [],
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
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, progress, skip_reason, session_id, issue_number, started_at, finished_at, error
                 FROM automation_runs ORDER BY started_at DESC LIMIT ?1",
            )?;
            let rows = stmt.query_map([clamped], |r| {
                Ok(AutomationRunRecord {
                    id: r.get(0)?,
                    automation_id: r.get(1)?,
                    project_id: r.get(2)?,
                    status: r.get(3)?,
                    triggered_by: r.get(4)?,
                    started_by: parse_json_req(r.get(5)?, json!({})),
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
        self.with_conn(|conn| {
            let (starting, running, waiting): (i64, i64, i64) = conn.query_row(
                "SELECT
                    COALESCE(SUM(CASE WHEN status = 'starting' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN status = 'running' THEN 1 ELSE 0 END), 0),
                    COALESCE(SUM(CASE WHEN status = 'waiting' THEN 1 ELSE 0 END), 0)
                 FROM sessions WHERE archived_at IS NULL",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
            let inbox: i64 = conn.query_row(
                "SELECT COUNT(*) FROM inbox_items WHERE status = 'open'",
                [],
                |r| r.get(0),
            )?;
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
        project_id: Option<&str>,
        session_id: Option<&str>,
        limit: usize,
        cursor: Option<i64>,
    ) -> Result<TranscriptSearchResponse, DbError> {
        let q = query.trim().to_string();
        let clamped = crate::validation::clamp_page_limit(limit);
        if q.is_empty() {
            return Ok(TranscriptSearchResponse {
                query: q,
                hits: Vec::new(),
                next_cursor: None,
            });
        }
        let lower_q = q.to_lowercase();
        let needle_escaped = format!(
            "%{}%",
            lower_q
                .replace('\\', "\\\\")
                .replace('%', "\\%")
                .replace('_', "\\_")
        );

        self.with_conn(|conn| {
            let mut clauses = vec!["LOWER(item_search.text) LIKE ?1 ESCAPE '\\'".to_string()];
            let mut args: Vec<SqlValue> = vec![SqlValue::Text(needle_escaped.clone())];
            if let Some(pid) = project_id {
                args.push(SqlValue::Text(pid.to_string()));
                clauses.push(format!("s.project_id = ?{}", args.len()));
            }
            if let Some(sid) = session_id {
                args.push(SqlValue::Text(sid.to_string()));
                clauses.push(format!("item_search.session_id = ?{}", args.len()));
            }
            if let Some(c) = cursor {
                args.push(SqlValue::Integer(c));
                clauses.push(format!("item_search.id < ?{}", args.len()));
            }
            args.push(SqlValue::Integer((clamped + 1) as i64));
            let limit_idx = args.len();

            let sql = format!(
                "SELECT item_search.id, item_search.session_id, item_search.item_id, item_search.text,
                        i.thread_id, i.kind, json_extract(i.data, '$.toolKind'), i.created_at
                 FROM item_search
                 JOIN sessions s ON s.id = item_search.session_id
                 JOIN items i ON i.session_id = item_search.session_id AND i.id = item_search.item_id
                 WHERE {}
                 ORDER BY item_search.id DESC LIMIT ?{limit_idx}",
                clauses.join(" AND ")
            );
            let mut stmt = conn.prepare(&sql)?;
            let mut hits = Vec::new();
            let mut last_seen_id: Option<i64> = None;
            let mut has_more = false;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, String>(7)?,
                ))
            })?;
            for row in rows {
                let (id, sid, iid, text, tid, kind, tool_kind, created_at) = row?;
                if hits.len() >= clamped {
                    has_more = true;
                    break;
                }
                last_seen_id = Some(id);
                let snippet = build_search_snippet(&text, &q, 160);
                let anchor_item_id = resolve_anchor_item_id(conn, &sid, &tid, &iid);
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

            if hits.is_empty() && cursor.is_none() {
                let mut fallback_clauses = vec!["LOWER(i.data) LIKE ?1 ESCAPE '\\'".to_string()];
                let mut fb_args: Vec<SqlValue> = vec![SqlValue::Text(needle_escaped)];
                if let Some(pid) = project_id {
                    fb_args.push(SqlValue::Text(pid.to_string()));
                    fallback_clauses.push(format!("s.project_id = ?{}", fb_args.len()));
                }
                if let Some(sid) = session_id {
                    fb_args.push(SqlValue::Text(sid.to_string()));
                    fallback_clauses.push(format!("i.session_id = ?{}", fb_args.len()));
                }
                fb_args.push(SqlValue::Integer((clamped + 1) as i64));
                let fb_limit_idx = fb_args.len();
                let fb_sql = format!(
                    "SELECT i.rowid, i.session_id, i.id, i.data, i.thread_id, i.kind, json_extract(i.data, '$.toolKind'), i.created_at
                     FROM items i
                     JOIN sessions s ON s.id = i.session_id
                     WHERE {}
                     ORDER BY i.rowid DESC LIMIT ?{fb_limit_idx}",
                    fallback_clauses.join(" AND ")
                );
                let mut fb_stmt = conn.prepare(&fb_sql)?;
                let fb_rows = fb_stmt.query_map(params_from_iter(fb_args), |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, String>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, String>(3)?,
                        r.get::<_, String>(4)?,
                        r.get::<_, String>(5)?,
                        r.get::<_, Option<String>>(6)?,
                        r.get::<_, String>(7)?,
                    ))
                })?;
                for row in fb_rows {
                    let (rowid, sid, iid, raw_data, tid, kind, tool_kind, created_at) = row?;
                    if hits.len() >= clamped {
                        has_more = true;
                        break;
                    }
                    last_seen_id = Some(rowid);
                    let snippet = build_search_snippet(&raw_data, &q, 160);
                    let anchor_item_id = resolve_anchor_item_id(conn, &sid, &tid, &iid);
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

    pub fn usage_report(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
    ) -> Result<UsageReportResponse, DbError> {
        self.usage_report_with_tz(from, to, project_id, 0)
    }

    pub fn usage_report_with_tz(
        &self,
        from: &str,
        to: &str,
        project_id: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<UsageReportResponse, DbError> {
        let range = resolve_usage_date_range(from, to, tz_offset_minutes)?;
        self.with_conn(|conn| {
            let (where_sql, args) = build_usage_where(&range, project_id);
            let sql = format!(
                "SELECT provider, model, project_id, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens
                 FROM usage_ledger{where_sql} ORDER BY ts ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map(params_from_iter(args), |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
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

            let mut project_names = HashMap::new();
            {
                let mut pstmt = conn.prepare("SELECT id, name FROM projects")?;
                let prows = pstmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
                for pr in prows {
                    let (id, name) = pr?;
                    project_names.insert(id, name);
                }
            }
            project_names
                .entry("unassigned".to_string())
                .or_insert_with(|| "홈 · 봇".to_string());

            let overrides = load_price_overrides(self.data_dir());
            let mut totals = empty_totals();
            let mut day_map: BTreeMap<String, TokenCountsSummary> = BTreeMap::new();
            let mut provider_map: BTreeMap<String, TokenCountsSummary> = BTreeMap::new();
            let mut model_map: BTreeMap<String, TokenCountsSummary> = BTreeMap::new();
            let mut project_map: BTreeMap<String, TokenCountsSummary> = BTreeMap::new();

            for row in rows {
                let (provider, model, pid, inp, outp, cr, cw, reas, cost, ts, cw5m, cw1h) = row?;
                let Some(dt_utc) = parse_ledger_ts_utc(&ts) else {
                    continue;
                };
                if !range.contains(dt_utc) {
                    continue;
                }
                let inp = uncached_ledger_input(&provider, inp, cw);
                let day = dt_utc
                    .with_timezone(&range.offset)
                    .format("%Y-%m-%d")
                    .to_string();
                let cost_val = resolve_turn_cost_usd(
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
                let sample = UsageSample {
                    provider: &provider,
                    inp,
                    outp,
                    cr,
                    cw,
                    reas,
                    cost: cost_val,
                };
                add_usage(&mut totals, &sample);
                add_usage(day_map.entry(day).or_insert_with(empty_totals), &sample);
                add_usage(model_map.entry(model).or_insert_with(empty_totals), &sample);
                let proj_key = pid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("unassigned")
                    .to_string();
                add_usage(
                    project_map.entry(proj_key).or_insert_with(empty_totals),
                    &sample,
                );
                add_usage(
                    provider_map.entry(provider.clone()).or_insert_with(empty_totals),
                    &sample,
                );
            }
            round_summary_cost(&mut totals);
            for bucket_totals in day_map
                .values_mut()
                .chain(provider_map.values_mut())
                .chain(model_map.values_mut())
                .chain(project_map.values_mut())
            {
                round_summary_cost(bucket_totals);
            }

            Ok(UsageReportResponse {
                from: from.to_string(),
                to: to.to_string(),
                totals,
                by_day: map_to_buckets(day_map, None),
                by_provider: map_to_buckets(provider_map, None),
                by_model: map_to_buckets(model_map, None),
                by_project: map_to_buckets(project_map, Some(&project_names)),
            })
        })
    }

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
            let (where_sql, args) = build_usage_where(&range, project_id);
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
                    "{},{},{},{},{},{},{},{},{},{},{},{},{},{:.6},{},{},{},{},{},{},{},{},{},{},{},{}\n",
                    csv_cell(&row.ts),
                    csv_cell(&row.session_id),
                    csv_cell(&row.turn_id),
                    csv_cell(row.project_id.as_deref().unwrap_or("")),
                    csv_cell(&row.provider),
                    csv_cell(&row.model),
                    csv_cell(&row.role),
                    inp,
                    row.output_tokens,
                    row.cache_read_tokens,
                    row.cache_write_tokens,
                    row.reasoning_tokens,
                    row.reported_cost_usd
                        .map(|c| format!("{c:.6}"))
                        .unwrap_or_default(),
                    effective_cost,
                    cost_source,
                    csv_cell(&row.source),
                    csv_cell(&row.thread_id),
                    csv_cell(&row.turn_kind),
                    row.api_request_count,
                    row.last_context_tokens,
                    row.cache_write_5m_tokens,
                    row.cache_write_1h_tokens,
                    row.idle_gap_ms.map(|v| v.to_string()).unwrap_or_default(),
                    csv_cell(row.prefix_sha256.as_deref().unwrap_or("")),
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

    pub fn usage_session(&self, session_id: &str) -> Result<UsageSessionSummary, DbError> {
        self.usage_session_in_range(session_id, None, None, 0)
    }

    pub fn usage_session_in_range(
        &self,
        session_id: &str,
        from: Option<&str>,
        to: Option<&str>,
        tz_offset_minutes: i32,
    ) -> Result<UsageSessionSummary, DbError> {
        let range =
            resolve_usage_date_range(from.unwrap_or(""), to.unwrap_or(""), tz_offset_minutes)?;
        self.with_conn(|conn| {
            let overrides = load_price_overrides(self.data_dir());
            let mut totals = empty_totals();
            let mut latest_turn_context_tokens: Option<u64> = None;
            let mut stmt = conn.prepare(
                "SELECT provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, COALESCE(last_context_tokens, 0)
                 FROM usage_ledger WHERE session_id = ?1
                 ORDER BY updated_at DESC, ts DESC, rowid DESC",
            )?;
            let rows = stmt.query_map([session_id], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, Option<f64>>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, i64>(10)?,
                    r.get::<_, i64>(11)?,
                ))
            })?;
            for row in rows {
                let (provider, model, inp, outp, cr, cw, reas, cost, ts, cw5m, cw1h, last_ctx) =
                    row?;
                if range.has_bounds() {
                    let Some(dt_utc) = parse_ledger_ts_utc(&ts) else {
                        continue;
                    };
                    if !range.contains(dt_utc) {
                        continue;
                    }
                }
                if latest_turn_context_tokens.is_none() && last_ctx > 0 {
                    latest_turn_context_tokens = Some(last_ctx as u64);
                }
                let inp = uncached_ledger_input(&provider, inp, cw);
                let cost_val = resolve_turn_cost_usd(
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
                    },
                );
            }
            round_summary_cost(&mut totals);
            let turns = totals.turns;
            Ok(UsageSessionSummary {
                session_id: session_id.to_string(),
                totals,
                turns,
                latest_turn_context_tokens,
            })
        })
    }

    pub fn usage_project(&self, project_id: &str) -> Result<UsageProjectSummary, DbError> {
        self.with_conn(|conn| {
            let overrides = load_price_overrides(self.data_dir());
            let mut totals = empty_totals();
            let mut stmt = conn.prepare(
                "SELECT provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, cache_write_5m_tokens, cache_write_1h_tokens
                 FROM usage_ledger WHERE project_id = ?1",
            )?;
            let rows = stmt.query_map([project_id], |r| {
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
                ))
            })?;
            for row in rows {
                let (provider, model, inp, outp, cr, cw, reas, cost, cw5m, cw1h) = row?;
                let inp = uncached_ledger_input(&provider, inp, cw);
                let cost_val = resolve_turn_cost_usd(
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
                    },
                );
            }
            round_summary_cost(&mut totals);
            let turns = totals.turns;
            Ok(UsageProjectSummary {
                project_id: project_id.to_string(),
                totals,
                turns,
            })
        })
    }

    pub fn usage_limits(&self) -> Result<RateLimitsResponse, DbError> {
        let now_ms = Utc::now().timestamp_millis();
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT account_id, provider, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id
                 FROM rate_limit_windows ORDER BY observed_at DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok(RateLimitWindowRecord {
                    account_id: r.get(0)?,
                    provider: r.get(1)?,
                    window_id: r.get(2)?,
                    status: r.get(3)?,
                    used_percent: r.get(4)?,
                    used_percent_at: r.get(5)?,
                    resets_at: r.get(6)?,
                    observed_at: r.get(7)?,
                    session_id: r.get(8)?,
                })
            })?;
            let mut windows = Vec::new();
            for row in rows {
                let mut record = row?;
                if record
                    .resets_at
                    .as_deref()
                    .and_then(parse_ledger_ts_utc)
                    .is_some_and(|dt| dt.timestamp_millis() <= now_ms)
                {
                    record.status = "expired".to_string();
                }
                windows.push(record);
            }
            Ok(RateLimitsResponse { windows })
        })
    }

    pub fn usage_budgets(&self, data_dir: Option<&Path>) -> UsageBudgetsResponse {
        self.usage_budgets_with_tz(data_dir, 0)
            .unwrap_or(UsageBudgetsResponse {
                budgets: Vec::new(),
            })
    }

    pub fn usage_budgets_with_tz(
        &self,
        data_dir: Option<&Path>,
        tz_offset_minutes: i32,
    ) -> Result<UsageBudgetsResponse, DbError> {
        let offset = parse_tz_offset(tz_offset_minutes)?;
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

        let today_local = Utc::now().with_timezone(&offset).date_naive();
        let tomorrow_local = today_local + Duration::days(1);
        let month_start_local = NaiveDate::from_ymd_opt(today_local.year(), today_local.month(), 1)
            .unwrap_or(today_local);
        let daily_start_str = today_local.format("%Y-%m-%d").to_string();
        let monthly_start_str = month_start_local.format("%Y-%m-%d").to_string();

        let daily_start_utc = local_midnight_utc(today_local, offset)?;
        let monthly_start_utc = local_midnight_utc(month_start_local, offset)?;
        let tomorrow_start_utc = local_midnight_utc(tomorrow_local, offset)?;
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

                let mut daily_all = 0.0f64;
                let mut monthly_all = 0.0f64;
                let mut daily_by_proj: HashMap<String, f64> = HashMap::new();
                let mut monthly_by_proj: HashMap<String, f64> = HashMap::new();

                for row in rows {
                    let (pid, provider, model, inp, outp, cr, cw, reas, cost, ts, cw5m, cw1h) = row?;
                    let Some(dt_utc) = parse_ledger_ts_utc(&ts) else {
                        continue;
                    };
                    if dt_utc < monthly_start_utc || dt_utc >= tomorrow_start_utc {
                        continue;
                    }
                    let inp = uncached_ledger_input(&provider, inp, cw);
                    let cost_val = resolve_turn_cost_usd(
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
                    monthly_all += cost_val;
                    let clean_pid = pid
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(ToString::to_string);
                    if let Some(ref p) = clean_pid {
                        *monthly_by_proj.entry(p.clone()).or_insert(0.0) += cost_val;
                    }
                    if dt_utc >= daily_start_utc {
                        daily_all += cost_val;
                        if let Some(p) = clean_pid {
                            *daily_by_proj.entry(p).or_insert(0.0) += cost_val;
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
                    .map(ToString::to_string);
                let limit_usd = budget_obj
                    .get("limitUsd")
                    .and_then(Value::as_f64)
                    .filter(|v| v.is_finite() && *v >= 0.0)
                    .unwrap_or(0.0);
                let warn_at_percent = budget_obj
                    .get("warnAtPercent")
                    .and_then(Value::as_i64)
                    .unwrap_or(80);
                let (period_start, raw_spent) = if period == "monthly" {
                    let spent = match project_id.as_deref() {
                        Some(pid) => monthly_by_proj.get(pid).copied().unwrap_or(0.0),
                        None => monthly_all,
                    };
                    (monthly_start_str.clone(), spent)
                } else {
                    let spent = match project_id.as_deref() {
                        Some(pid) => daily_by_proj.get(pid).copied().unwrap_or(0.0),
                        None => daily_all,
                    };
                    (daily_start_str.clone(), spent)
                };
                let spent_usd = (raw_spent * 1e6).round() / 1e6;
                let percent = if limit_usd > 0.0 {
                    ((spent_usd / limit_usd) * 1000.0).round() / 10.0
                } else {
                    0.0
                };
                let state = if limit_usd > 0.0 && percent >= 100.0 {
                    "exceeded"
                } else if limit_usd > 0.0 && percent >= warn_at_percent as f64 {
                    "warning"
                } else {
                    "ok"
                };
                budget_obj.insert("spentUsd".to_string(), json!(spent_usd));
                Some(json!({
                    "budget": Value::Object(budget_obj),
                    "periodStart": period_start,
                    "spentUsd": spent_usd,
                    "percent": percent,
                    "state": state,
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
    conn.query_row(
        "SELECT id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, issue, pr, automation_run_id, attempts, created_at, updated_at, resolved_at, resolution
         FROM inbox_items WHERE id = ?1 LIMIT 1",
        [id],
        row_to_inbox,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "inbox_not_found",
        message: format!("No inbox item {id}"),
    })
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

fn resolve_anchor_item_id(
    conn: &Connection,
    session_id: &str,
    thread_id: &str,
    item_id: &str,
) -> String {
    let mut cur_tid = thread_id.to_string();
    let mut cur_item = item_id.to_string();
    for _ in 0..16 {
        let row: Option<(Option<String>, Option<String>)> = conn
            .query_row(
                "SELECT parent_thread_id, parent_item_id FROM threads WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![session_id, cur_tid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .ok()
            .flatten();
        let Some((Some(pt), Some(pi))) = row else {
            break;
        };
        cur_tid = pt;
        cur_item = pi;
    }
    cur_item
}

fn build_search_snippet(text: &str, query: &str, max_chars: usize) -> String {
    crate::validation::build_utf8_safe_snippet(text, query, max_chars)
}

fn empty_totals() -> TokenCountsSummary {
    TokenCountsSummary {
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        total_tokens: 0,
        cost_usd: 0.0,
        turns: 0,
    }
}

pub(crate) fn uncached_ledger_input(provider: &str, input: i64, cache_writes: i64) -> i64 {
    if provider == "codex" {
        input.saturating_sub(cache_writes).max(0)
    } else {
        input
    }
}

fn additive_reasoning_tokens(provider: &str, reasoning_tokens: i64) -> i64 {
    match crate::settings::normalize_provider_id(&provider.trim().to_ascii_lowercase()) {
        "agy" | "gemini" => reasoning_tokens.max(0),
        _ => 0,
    }
}

struct UsageSample<'a> {
    provider: &'a str,
    inp: i64,
    outp: i64,
    cr: i64,
    cw: i64,
    reas: i64,
    cost: f64,
}

fn add_usage(target: &mut TokenCountsSummary, sample: &UsageSample<'_>) {
    target.input_tokens += sample.inp;
    target.output_tokens += sample.outp;
    target.cache_read_tokens += sample.cr;
    target.cache_write_tokens += sample.cw;
    target.reasoning_tokens += sample.reas;
    target.total_tokens += sample.inp
        + sample.outp
        + sample.cr
        + sample.cw
        + additive_reasoning_tokens(sample.provider, sample.reas);
    target.cost_usd += sample.cost;
    target.turns += 1;
}

struct UsageDateRange {
    start_utc: Option<DateTime<Utc>>,
    end_utc: Option<(DateTime<Utc>, bool)>,
    offset: FixedOffset,
}

impl UsageDateRange {
    fn has_bounds(&self) -> bool {
        self.start_utc.is_some() || self.end_utc.is_some()
    }

    fn contains(&self, dt_utc: DateTime<Utc>) -> bool {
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

fn build_usage_where(range: &UsageDateRange, project_id: Option<&str>) -> (String, Vec<SqlValue>) {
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
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (where_sql, args)
}

fn map_to_buckets(
    map: BTreeMap<String, TokenCountsSummary>,
    labels: Option<&HashMap<String, String>>,
) -> Vec<UsageBucket> {
    map.into_iter()
        .map(|(k, totals)| {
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

const BUNDLED_MODEL_PRICES: &[(&str, &str, &str, f64, f64, f64, f64)] = &[
    (
        "claude",
        "claude-fable-5-2",
        "Fable 5.2",
        8.0,
        40.0,
        0.2,
        10.0,
    ),
    (
        "claude",
        "claude-fable-5-1",
        "Fable 5.1",
        10.0,
        50.0,
        0.25,
        12.5,
    ),
    ("claude", "claude-fable-5", "Fable 5", 10.0, 50.0, 1.0, 12.5),
    ("claude", "claude-opus-5-5", "Opus 5.5", 4.0, 20.0, 0.2, 5.0),
    ("claude", "claude-opus-5", "Opus 5", 5.0, 25.0, 0.5, 6.25),
    (
        "claude",
        "claude-opus-4-8",
        "Opus 4.8",
        5.0,
        25.0,
        0.5,
        6.25,
    ),
    (
        "claude",
        "claude-opus-4-7",
        "Opus 4.7",
        5.0,
        25.0,
        0.5,
        6.25,
    ),
    (
        "claude",
        "claude-opus-4-6",
        "Opus 4.6",
        5.0,
        25.0,
        0.5,
        6.25,
    ),
    (
        "claude",
        "claude-opus-4-5",
        "Opus 4.5",
        5.0,
        25.0,
        0.5,
        6.25,
    ),
    (
        "claude",
        "claude-opus-4-1",
        "Opus 4.1",
        15.0,
        75.0,
        1.5,
        18.75,
    ),
    ("claude", "claude-opus-4", "Opus 4", 15.0, 75.0, 1.5, 18.75),
    (
        "claude",
        "claude-sonnet-5-5",
        "Sonnet 5.5",
        2.0,
        10.0,
        0.1,
        2.5,
    ),
    ("claude", "claude-sonnet-5", "Sonnet 5", 2.0, 10.0, 0.2, 2.5),
    (
        "claude",
        "claude-sonnet-4-6",
        "Sonnet 4.6",
        3.0,
        15.0,
        0.3,
        3.75,
    ),
    (
        "claude",
        "claude-sonnet-4-5",
        "Sonnet 4.5",
        3.0,
        15.0,
        0.3,
        3.75,
    ),
    (
        "claude",
        "claude-haiku-5-5",
        "Haiku 5.5",
        0.1,
        0.5,
        0.01,
        0.125,
    ),
    (
        "claude",
        "claude-haiku-4-5",
        "Haiku 4.5",
        1.0,
        5.0,
        0.1,
        1.25,
    ),
    ("claude", "fable", "Fable (latest)", 8.0, 40.0, 0.2, 10.0),
    ("claude", "opus", "Opus (latest)", 4.0, 20.0, 0.2, 5.0),
    ("claude", "sonnet", "Sonnet (latest)", 2.0, 10.0, 0.1, 2.5),
    ("claude", "haiku", "Haiku (latest)", 0.1, 0.5, 0.01, 0.125),
    (
        "codex",
        "gpt-6.2-astra",
        "GPT-6.2 Astra",
        8.0,
        40.0,
        0.4,
        10.0,
    ),
    ("codex", "gpt-6.2-sol", "GPT-6.2 Sol", 2.0, 10.0, 0.1, 2.5),
    ("codex", "gpt-6.1-sol", "GPT-6.1 Sol", 2.0, 10.0, 0.1, 2.5),
    (
        "codex",
        "gpt-6.1-terra",
        "GPT-6.1 Terra",
        1.0,
        5.0,
        0.05,
        1.25,
    ),
    ("codex", "gpt-6-sol", "GPT-6 Sol", 2.0, 10.0, 0.2, 2.5),
    ("codex", "gpt-6-astra", "GPT-6 Astra", 10.0, 50.0, 1.0, 12.5),
    ("codex", "gpt-6-luna", "GPT-6 Luna", 0.1, 0.5, 0.01, 0.125),
    ("codex", "gpt-5.6-sol", "GPT-5.6 Sol", 4.0, 20.0, 0.4, 5.0),
    (
        "codex",
        "gpt-5.6-terra",
        "GPT-5.6 Terra",
        2.0,
        12.0,
        0.2,
        2.5,
    ),
    (
        "codex",
        "gpt-5.6-luna",
        "GPT-5.6 Luna",
        0.2,
        1.2,
        0.02,
        0.25,
    ),
    ("codex", "gpt-5.5", "GPT-5.5", 5.0, 30.0, 0.5, 5.0),
    ("codex", "gpt-5.4", "GPT-5.4", 2.5, 15.0, 0.25, 2.5),
    (
        "codex",
        "gpt-5.4-mini",
        "GPT-5.4 mini",
        0.75,
        4.5,
        0.075,
        0.75,
    ),
    (
        "codex",
        "gpt-5.3-codex",
        "GPT-5.3 Codex",
        1.75,
        14.0,
        0.175,
        1.75,
    ),
    (
        "codex",
        "gpt-5.2-codex",
        "GPT-5.2 Codex",
        1.75,
        14.0,
        0.175,
        1.75,
    ),
    ("codex", "gpt-5.2", "GPT-5.2", 1.75, 14.0, 0.175, 1.75),
    (
        "codex",
        "gpt-5.1-codex-max",
        "GPT-5.1 Codex Max",
        1.25,
        10.0,
        0.125,
        1.25,
    ),
    (
        "codex",
        "gpt-5.1-codex-mini",
        "GPT-5.1 Codex mini",
        0.25,
        2.0,
        0.025,
        0.25,
    ),
    (
        "codex",
        "gpt-5.1-codex",
        "GPT-5.1 Codex",
        1.25,
        10.0,
        0.125,
        1.25,
    ),
    ("codex", "gpt-5.1", "GPT-5.1", 1.25, 10.0, 0.125, 1.25),
    (
        "codex",
        "gpt-5-codex",
        "GPT-5 Codex",
        1.25,
        10.0,
        0.125,
        1.25,
    ),
    ("codex", "gpt-5-mini", "GPT-5 mini", 0.25, 2.0, 0.025, 0.25),
    ("codex", "gpt-5", "GPT-5", 1.25, 10.0, 0.125, 1.25),
    ("codex", "o3", "o3", 2.0, 8.0, 0.5, 2.0),
    ("codex", "o4-mini", "o4-mini", 1.1, 4.4, 0.275, 1.1),
    (
        "gemini",
        "gemini-5-pro",
        "Gemini 5 Pro",
        1.25,
        10.0,
        0.125,
        0.0,
    ),
    (
        "gemini",
        "gemini-4-neon",
        "Gemini 4 Neon",
        1.25,
        10.0,
        0.125,
        0.0,
    ),
    (
        "gemini",
        "gemini-4-flash",
        "Gemini 4 Flash",
        0.3,
        2.5,
        0.03,
        0.0,
    ),
    (
        "gemini",
        "gemini-4-draft",
        "Gemini 4 Draft",
        0.3,
        2.5,
        0.03,
        0.0,
    ),
    ("gemini", "gemini-4", "Gemini 4", 1.25, 10.0, 0.125, 0.0),
    (
        "gemini",
        "gemini-3.8-flash",
        "Gemini 3.8 Flash",
        0.3,
        2.5,
        0.03,
        0.0,
    ),
    (
        "gemini",
        "gemini-2.5-pro",
        "Gemini 2.5 Pro",
        1.25,
        10.0,
        0.125,
        0.0,
    ),
    (
        "gemini",
        "gemini-2.5-flash",
        "Gemini 2.5 Flash",
        0.3,
        2.5,
        0.03,
        0.0,
    ),
];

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
                .unwrap_or(if provider == "codex" { input } else { 0.0 });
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

fn bundled_price_rates() -> Vec<ModelPriceRate> {
    BUNDLED_MODEL_PRICES
        .iter()
        .map(
            |(provider, model, _, inp, outp, read, write)| ModelPriceRate {
                provider: (*provider).to_string(),
                model: (*model).to_string(),
                input_per_m_tok: *inp,
                output_per_m_tok: *outp,
                cache_read_per_m_tok: *read,
                cache_write_per_m_tok: *write,
            },
        )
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

    for list in [overrides, bundled.as_slice()] {
        if let Some(found) = match_price_in_list(&norm_provider, &norm_model, list) {
            return Some(found);
        }
        if norm_provider == "agy" {
            for alias_provider in ["gemini", "claude"] {
                if let Some(found) = match_price_in_list(alias_provider, &norm_model, list) {
                    return Some(found);
                }
            }
        }
    }

    if let Some((vendor, rest)) = model.split_once('/') {
        let mapped = match vendor.trim().to_ascii_lowercase().as_str() {
            "anthropic" => Some("claude"),
            "openai" => Some("codex"),
            "google" => Some("gemini"),
            _ => None,
        };
        if let Some(target_provider) = mapped
            && target_provider != norm_provider
        {
            return find_price_rate(target_provider, rest, overrides);
        }
    }

    if norm_model == "default" {
        let default_model = match norm_provider.as_str() {
            "claude" => Some(("claude", "sonnet")),
            "codex" => Some(("codex", "gpt-5.4")),
            "gemini" | "agy" => Some(("gemini", "gemini-2.5-pro")),
            _ => None,
        };
        if let Some((fallback_provider, fallback_model)) = default_model {
            return match_price_in_list(fallback_provider, fallback_model, &bundled);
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

fn resolve_turn_cost_details(
    input: &TurnCostInput<'_>,
    overrides: &[ModelPriceRate],
) -> (f64, &'static str) {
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
        return (reported, "reported");
    }
    let Some(price) = find_price_rate(input.provider, input.model, overrides) else {
        return (0.0, "unpriced");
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
    ((usd * 1e9).round() / 1e9, "estimated")
}

pub(crate) fn resolve_turn_cost_usd(
    input: &TurnCostInput<'_>,
    overrides: &[ModelPriceRate],
) -> f64 {
    resolve_turn_cost_details(input, overrides).0
}

pub(crate) fn sum_project_effective_cost_since(
    conn: &Connection,
    data_dir: Option<&Path>,
    project_id: &str,
    since_iso: &str,
) -> Result<f64, DbError> {
    let overrides = load_price_overrides(data_dir);
    let mut stmt = conn.prepare(
        "SELECT provider, model, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, cache_write_5m_tokens, cache_write_1h_tokens
         FROM usage_ledger
         WHERE project_id = ?1 AND ts >= ?2",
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
        ))
    })?;
    let mut total = 0.0f64;
    for row in rows {
        let (provider, model, inp, outp, cr, cw, reas, reported, cw5m, cw1h) = row?;
        let inp = uncached_ledger_input(&provider, inp, cw);
        total += resolve_turn_cost_usd(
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
    }
    Ok((total * 1e9).round() / 1e9)
}

fn round_summary_cost(totals: &mut TokenCountsSummary) {
    totals.cost_usd = (totals.cost_usd * 1e9).round() / 1e9;
}

fn bundled_prices_json() -> Vec<Value> {
    BUNDLED_MODEL_PRICES
        .iter()
        .map(|(provider, model, label, inp, outp, read, write)| {
            json!({
                "provider": provider,
                "model": model,
                "label": label,
                "inputPerMTok": inp,
                "outputPerMTok": outp,
                "cacheReadPerMTok": read,
                "cacheWritePerMTok": write,
                "asOf": DEFAULT_USAGE_PRICES_AS_OF
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;

    use chrono::Duration;

    use super::*;
    use crate::write_usage::{RecordRateLimitWindowInput, RecordTurnUsageInput};

    fn migrations_dir() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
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
                    { "id": "b-monthly", "projectId": "p1", "period": "monthly", "limitUsd": 10.0, "warnAtPercent": 80, "enabled": true }
                ]
            }))
            .expect("json"),
        )
        .expect("write settings");

        let resp = db.usage_budgets_with_tz(Some(&dir), 0).expect("budgets");
        assert_eq!(resp.budgets.len(), 2);
        assert_eq!(resp.budgets[0]["periodStart"], today);
        assert_eq!(resp.budgets[0]["spentUsd"], 2.5);
        assert_eq!(resp.budgets[0]["budget"]["spentUsd"], 2.5);
        assert_eq!(resp.budgets[0]["state"], "ok");

        let expected_monthly = if Utc::now().day() > 1 { 10.0 } else { 2.5 };
        assert_eq!(resp.budgets[1]["spentUsd"], expected_monthly);
        assert_eq!(resp.budgets[1]["budget"]["spentUsd"], expected_monthly);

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
}
