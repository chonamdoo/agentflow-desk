use rusqlite::{Connection, OptionalExtension, Row};
use serde_json::{Value, json};

use af_desk_db_core::models::{SessionRecord, TurnRecord};
use af_desk_db_core::{DbError, normalize_started_by_value, parse_json_opt};

pub const SESSION_SELECT: &str = "SELECT id, project_id, role, parent_session_id, started_by, purpose, work_key, scope, progress, title, provider, account_id, model, effort, autonomy, plan_mode, checks, status, cwd, worktree_path, branch, base_branch, issue, pr, resume_token, runner_id, automation_run_id, root_thread_id, created_at, updated_at, ended_at, archived_at, worktree_removed_at, forked_from, start_meta, af_run, af_task, af_attempt, result, start_error, mcp_servers, pinned_at, service_tier FROM (SELECT rowid, * FROM sessions WHERE deleted_at IS NULL) AS sessions";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionModeKind {
    Code,
    General,
    Ideation,
    Doc,
}

impl SessionModeKind {
    pub const ALL: [Self; 4] = [Self::Code, Self::General, Self::Ideation, Self::Doc];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "code" => Some(Self::Code),
            "general" => Some(Self::General),
            "ideation" => Some(Self::Ideation),
            "doc" => Some(Self::Doc),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::Code => "code",
            Self::General => "general",
            Self::Ideation => "ideation",
            Self::Doc => "doc",
        }
    }

    pub const fn is_everyday(self) -> bool {
        matches!(self, Self::General | Self::Ideation | Self::Doc)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EverydayLens {
    FreeBrainstorm,
    DevilsAdvocate,
    Decision2x2,
    WritingPlanning,
    LifeCareerOps,
}

impl EverydayLens {
    pub const ALL: [Self; 5] = [
        Self::FreeBrainstorm,
        Self::DevilsAdvocate,
        Self::Decision2x2,
        Self::WritingPlanning,
        Self::LifeCareerOps,
    ];

    pub fn from_wire_str(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "free_brainstorm" => Some(Self::FreeBrainstorm),
            "devils_advocate" => Some(Self::DevilsAdvocate),
            "decision_2x2" => Some(Self::Decision2x2),
            "writing_planning" => Some(Self::WritingPlanning),
            "life_career_ops" => Some(Self::LifeCareerOps),
            _ => None,
        }
    }

    pub const fn as_wire_str(self) -> &'static str {
        match self {
            Self::FreeBrainstorm => "free_brainstorm",
            Self::DevilsAdvocate => "devils_advocate",
            Self::Decision2x2 => "decision_2x2",
            Self::WritingPlanning => "writing_planning",
            Self::LifeCareerOps => "life_career_ops",
        }
    }
}

pub fn read_session_checks(raw: Option<String>) -> Option<Value> {
    raw.map(|text| serde_json::from_str(&text).unwrap_or_else(|_| json!({})))
}

pub fn normalize_forked_from_value(raw: &Value) -> Option<Value> {
    match raw {
        Value::Null => None,
        Value::String(s) => {
            let trimmed = s.trim();
            (!trimmed.is_empty()).then(|| {
                json!({
                    "sessionId": trimmed,
                    "checkpoint": Value::Null,
                    "kind": "fork",
                })
            })
        }
        Value::Object(obj) => {
            let session_id = obj
                .get("sessionId")
                .or_else(|| obj.get("session_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            let mut normalized = obj.clone();
            normalized.insert("sessionId".to_string(), Value::String(session_id));
            normalized.remove("session_id");
            if !normalized.contains_key("checkpoint") {
                normalized.insert("checkpoint".to_string(), Value::Null);
            }
            if let Some(started_by) = normalized.get("startedBy").cloned() {
                if started_by.is_null() {
                    normalized.remove("startedBy");
                } else {
                    normalized.insert(
                        "startedBy".to_string(),
                        normalize_started_by_value(&started_by),
                    );
                }
            }
            Some(Value::Object(normalized))
        }
        _ => None,
    }
}

fn parse_json_req(raw: String, fallback: Value) -> Value {
    serde_json::from_str(&raw).unwrap_or(fallback)
}

pub fn parse_started_by(raw: String) -> Value {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return json!({ "kind": "user" });
    }
    let parsed = serde_json::from_str::<Value>(trimmed)
        .unwrap_or_else(|_| Value::String(trimmed.to_string()));
    normalize_started_by_value(&parsed)
}

pub fn parse_forked_from(raw: Option<String>) -> Option<Value> {
    let raw = raw?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let parsed = serde_json::from_str::<Value>(trimmed)
        .unwrap_or_else(|_| Value::String(trimmed.to_string()));
    normalize_forked_from_value(&parsed)
}

pub fn row_to_session(row: &Row<'_>) -> rusqlite::Result<SessionRecord> {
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
            Value::String(s) => SessionModeKind::from_wire_str(s)
                .map(|m| Value::String(m.as_wire_str().to_string()))
                .unwrap_or_else(|| v.clone()),
            other => other.clone(),
        });
    let lens = start_meta
        .as_ref()
        .and_then(|m| m.get("lens").filter(|v| !v.is_null()))
        .or_else(|| meta_inner.and_then(|m| m.get("lens").filter(|v| !v.is_null())))
        .map(|v| match v {
            Value::String(s) => EverydayLens::from_wire_str(s)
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
        service_tier: row.get(42)?,
        autonomy: row.get(14)?,
        effective_autonomy: None,
        plan_mode: row.get::<_, i64>(15)? != 0,
        checks: read_session_checks(row.get(16)?),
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
        pinned_at: row.get(41)?,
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

pub fn row_to_turn(row: &Row<'_>) -> rusqlite::Result<TurnRecord> {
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
        stop_reason: row.get(9)?,
    })
}

pub fn get_session_on_conn(conn: &Connection, id: &str) -> Result<SessionRecord, DbError> {
    let sql = format!("{SESSION_SELECT} WHERE id = ?1 LIMIT 1");
    conn.query_row(&sql, [id], row_to_session)
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "session_not_found",
            message: format!("No such session {id}"),
        })
}

pub fn get_session_for_permission_cap_on_conn(
    conn: &Connection,
    id: &str,
) -> Result<SessionRecord, DbError> {
    let any_session = SESSION_SELECT.replacen(" WHERE deleted_at IS NULL", "", 1);
    let sql = format!("{any_session} WHERE id = ?1 LIMIT 1");
    conn.query_row(&sql, [id], row_to_session)
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "session_not_found",
            message: format!("No such session {id}"),
        })
}
