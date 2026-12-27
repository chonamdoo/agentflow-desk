use std::collections::{BTreeMap, BTreeSet};

use af_desk_db_core::{DbError, append_event_on_conn, now_iso, sha256_lower_hex, with_write_tx};
use af_protocol::session_todos::{
    ActiveTodoPlanSnapshot, SESSION_TODO_MAX_ENTRIES, TodoPlanChangeEnvelope,
    TodoPlanChangeSemantics, TodoPlanEntry, TodoPlanSource, TodoStepStatus, TodoTrackingMode,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::SessionsDb;
pub use crate::session_read::{get_session_for_permission_cap_on_conn, get_session_on_conn};

pub const ERR_TODO_REVISION_CONFLICT: &str = "todo_revision_conflict";
pub const ERR_TODO_IDEMPOTENCY_MISMATCH: &str = "todo_idempotency_mismatch";
pub const ERR_TODO_SINGLE_WRITER_CONFLICT: &str = "todo_single_writer_conflict";
pub const ERR_TODO_PARENT_NOT_FOUND: &str = "todo_parent_not_found";
pub const ERR_TODO_SPLIT_PARENT_CHILD_OVERLAP: &str = "todo_split_parent_child_overlap";
pub const ERR_TODO_SPLIT_SIBLING_CONFLICT: &str = "todo_split_sibling_conflict";
pub const ERR_TODO_TOO_MANY_ENTRIES: &str = "too_many_entries";
pub const ERR_TODO_SESSION_ARCHIVED: &str = "session_archived";
pub const ERR_TODO_WRITE_DISABLED: &str = "todo_write_disabled";
pub const ERR_TODO_READ_DISABLED: &str = "todo_read_disabled";
pub const ERR_TODO_PERMISSION_CHANGED: &str = "todo_permission_changed";
pub const ERR_TODO_INVALID_INTEGER: &str = "todo_invalid_integer";
pub const ERR_TODO_INVALID_PERSISTED_STATE: &str = "todo_invalid_persisted_state";
pub const SESSION_TODO_HISTORY_DEFAULT_LIMIT: usize = 100;
pub const SESSION_TODO_HISTORY_MAX_LIMIT: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTodoEntryTimestamps {
    pub entry_id: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTodoState {
    pub snapshot: ActiveTodoPlanSnapshot,
    pub tracking_mode: TodoTrackingMode,
    pub attempt_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_cursor: Option<String>,
    pub created_at: String,
    pub updated_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub entry_timestamps: Vec<SessionTodoEntryTimestamps>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionTodoHistoryEntry {
    pub id: i64,
    pub session_id: String,
    pub plan_id: String,
    pub plan_revision: u64,
    pub operation_id: String,
    pub payload_sha256: String,
    pub semantics: TodoPlanChangeSemantics,
    pub source: TodoPlanSource,
    pub tracking_mode: TodoTrackingMode,
    pub turn_id: String,
    pub attempt_id: String,
    pub generation: u64,
    pub correlation_id: String,
    pub changed: bool,
    pub active_count: u32,
    pub entries: Vec<TodoPlanEntry>,
    pub remove: Vec<String>,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoPlanApplyOutcome {
    pub state: SessionTodoState,
    pub changed: bool,
    pub deduplicated: bool,
    pub assigned_ids: Vec<String>,
    pub active_count: u32,
}

pub fn is_non_user_started_by(started_by: &serde_json::Value) -> bool {
    match started_by {
        serde_json::Value::String(s) => {
            let trimmed = s.trim();
            !trimmed.is_empty()
                && !trimmed.eq_ignore_ascii_case("human")
                && !trimmed.eq_ignore_ascii_case("user")
        }
        serde_json::Value::Object(obj) => {
            let is_non_user_field = |key: &str| match obj.get(key) {
                None | Some(serde_json::Value::Null) => false,
                Some(serde_json::Value::String(s)) => {
                    let trimmed = s.trim();
                    !trimmed.is_empty()
                        && !trimmed.eq_ignore_ascii_case("human")
                        && !trimmed.eq_ignore_ascii_case("user")
                }
                Some(_) => true,
            };
            let non_user_kind = is_non_user_field("kind") || is_non_user_field("type");
            let has_non_user_id = [
                "botId",
                "bot_id",
                "automationId",
                "automation_id",
                "roleId",
                "role_id",
            ]
            .iter()
            .any(|key| obj.get(*key).is_some_and(|v| !v.is_null()));
            non_user_kind || has_non_user_id
        }
        serde_json::Value::Null => false,
        _ => true,
    }
}

pub trait SessionTodosStore {
    fn get_session_todos(&self, session_id: &str) -> Result<Option<SessionTodoState>, DbError>;

    fn get_session_todos_checked(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionTodoState>, DbError>;

    fn list_session_todo_history(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError>;

    fn list_session_todo_history_limited(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError>;

    fn apply_session_todo_change(
        &self,
        envelope: &TodoPlanChangeEnvelope,
        tracking_mode: TodoTrackingMode,
    ) -> Result<TodoPlanApplyOutcome, DbError>;
}

struct StoredTodoRow {
    todo_id: String,
    plan_id: String,
    native_id: Option<String>,
    position: u32,
    entry_revision: u64,
    text: String,
    status: TodoStepStatus,
    source: TodoPlanSource,
    supersedes_id: Option<String>,
    deleted_at: Option<String>,
}

struct StoredPlanMeta {
    plan_id: String,
    root_thread_id: String,
    generation: u64,
    plan_revision: u64,
    active: bool,
    source: TodoPlanSource,
    tracking_mode: TodoTrackingMode,
    turn_id: String,
    attempt_id: String,
    last_seq: u64,
    source_cursor: Option<String>,
    created_at: String,
    updated_at: String,
}

struct HistoryReceipt {
    payload_sha256: String,
    changed: bool,
    entries_json: String,
}

fn to_i64(value: u64, field: &str) -> Result<i64, DbError> {
    i64::try_from(value).map_err(|_| DbError::InvalidInput {
        code: ERR_TODO_INVALID_INTEGER,
        message: format!("{field} exceeds signed 64-bit integer range"),
    })
}

fn from_i64_nonneg(value: i64, field: &str) -> Result<u64, DbError> {
    u64::try_from(value).map_err(|_| DbError::InvalidInput {
        code: ERR_TODO_INVALID_PERSISTED_STATE,
        message: format!("{field} must be non-negative"),
    })
}

fn from_i64_u32(value: i64, field: &str) -> Result<u32, DbError> {
    u32::try_from(value).map_err(|_| DbError::InvalidInput {
        code: ERR_TODO_INVALID_PERSISTED_STATE,
        message: format!("{field} exceeds unsigned 32-bit range"),
    })
}

fn parse_source(raw: &str) -> Result<TodoPlanSource, DbError> {
    match raw {
        "native_tool" => Ok(TodoPlanSource::NativeTool),
        "fallback_mcp" => Ok(TodoPlanSource::FallbackMcp),
        "observed_provisional" => Ok(TodoPlanSource::ObservedProvisional),
        "legacy_migrated" => Ok(TodoPlanSource::LegacyMigrated),
        _ => Err(DbError::InvalidInput {
            code: ERR_TODO_INVALID_PERSISTED_STATE,
            message: format!("unknown todo plan source: {raw}"),
        }),
    }
}

fn parse_tracking_mode(raw: &str) -> Result<TodoTrackingMode, DbError> {
    match raw {
        "native_structured_plan_tool" => Ok(TodoTrackingMode::NativeStructuredPlanTool),
        "fallback_mcp_todo_tool" => Ok(TodoTrackingMode::FallbackMcpTodoTool),
        "observe_only" => Ok(TodoTrackingMode::ObserveOnly),
        "disabled" => Ok(TodoTrackingMode::Disabled),
        _ => Err(DbError::InvalidInput {
            code: ERR_TODO_INVALID_PERSISTED_STATE,
            message: format!("unknown todo tracking mode: {raw}"),
        }),
    }
}

fn parse_semantics(raw: &str) -> Result<TodoPlanChangeSemantics, DbError> {
    match raw {
        "replace_complete" => Ok(TodoPlanChangeSemantics::ReplaceComplete),
        "patch" => Ok(TodoPlanChangeSemantics::Patch),
        "clear" => Ok(TodoPlanChangeSemantics::Clear),
        "split" => Ok(TodoPlanChangeSemantics::Split),
        _ => Err(DbError::InvalidInput {
            code: ERR_TODO_INVALID_PERSISTED_STATE,
            message: format!("unknown todo change semantics: {raw}"),
        }),
    }
}

fn validate_writer_mode(
    envelope: &TodoPlanChangeEnvelope,
    tracking_mode: TodoTrackingMode,
) -> Result<(), DbError> {
    match tracking_mode {
        TodoTrackingMode::NativeStructuredPlanTool => {
            if envelope.source != TodoPlanSource::NativeTool {
                return Err(DbError::Conflict {
                    code: ERR_TODO_SINGLE_WRITER_CONFLICT,
                    message: "native_structured_plan_tool accepts only native_tool writes"
                        .to_string(),
                });
            }
        }
        TodoTrackingMode::FallbackMcpTodoTool => {
            if envelope.source != TodoPlanSource::FallbackMcp {
                return Err(DbError::Conflict {
                    code: ERR_TODO_SINGLE_WRITER_CONFLICT,
                    message: "fallback_mcp_todo_tool accepts only fallback_mcp writes".to_string(),
                });
            }
        }
        TodoTrackingMode::ObserveOnly | TodoTrackingMode::Disabled => {
            return Err(DbError::Forbidden {
                code: ERR_TODO_WRITE_DISABLED,
                message: format!(
                    "todo writes are not allowed in {} mode",
                    tracking_mode.as_str()
                ),
            });
        }
    }
    if envelope
        .entries
        .iter()
        .any(|entry| entry.source != envelope.source)
    {
        return Err(DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            message: "every todo entry source must match envelope source".to_string(),
        });
    }
    Ok(())
}

fn compute_payload_sha256(
    envelope: &TodoPlanChangeEnvelope,
    tracking_mode: TodoTrackingMode,
) -> Result<String, DbError> {
    let payload = json!({
        "sessionId": envelope.session_id,
        "rootThreadId": envelope.root_thread_id,
        "turnId": envelope.turn_id,
        "attemptId": envelope.attempt_id,
        "generation": envelope.generation,
        "planId": envelope.plan_id,
        "source": envelope.source.as_str(),
        "trackingMode": tracking_mode.as_str(),
        "sourceCursor": envelope.source_cursor,
        "baseRevision": envelope.base_revision,
        "semantics": envelope.semantics.as_str(),
        "entries": envelope.entries,
        "remove": envelope.remove,
        "completeInput": envelope.complete_input,
        "confirmed": envelope.confirmed,
    });
    let encoded = serde_json::to_vec(&payload)?;
    Ok(sha256_lower_hex(&encoded))
}

fn load_plan_meta(conn: &Connection, session_id: &str) -> Result<Option<StoredPlanMeta>, DbError> {
    let row = conn
        .query_row(
            "SELECT plan_id, root_thread_id, generation, plan_revision, active, source,
                    tracking_mode, turn_id, attempt_id, last_seq, source_cursor,
                    created_at, updated_at
             FROM session_todo_plans
             WHERE session_id = ?1",
            [session_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, i64>(2)?,
                    r.get::<_, i64>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, Option<String>>(10)?,
                    r.get::<_, String>(11)?,
                    r.get::<_, String>(12)?,
                ))
            },
        )
        .optional()?;
    let Some((
        plan_id,
        root_thread_id,
        generation,
        plan_revision,
        active,
        source,
        tracking_mode,
        turn_id,
        attempt_id,
        last_seq,
        source_cursor,
        created_at,
        updated_at,
    )) = row
    else {
        return Ok(None);
    };
    Ok(Some(StoredPlanMeta {
        plan_id,
        root_thread_id,
        generation: from_i64_nonneg(generation, "generation")?,
        plan_revision: from_i64_nonneg(plan_revision, "plan_revision")?,
        active: active != 0,
        source: parse_source(&source)?,
        tracking_mode: parse_tracking_mode(&tracking_mode)?,
        turn_id,
        attempt_id,
        last_seq: from_i64_nonneg(last_seq, "last_seq")?,
        source_cursor,
        created_at,
        updated_at,
    }))
}

fn load_active_entries(
    conn: &Connection,
    session_id: &str,
) -> Result<(Vec<TodoPlanEntry>, Vec<SessionTodoEntryTimestamps>), DbError> {
    let mut stmt = conn.prepare(
        "SELECT todo_id, native_id, position, entry_revision, text, status, source,
                supersedes_id, created_at, updated_at
         FROM session_todos
         WHERE session_id = ?1 AND deleted_at IS NULL
         ORDER BY position ASC, todo_id ASC",
    )?;
    let rows = stmt.query_map([session_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, Option<String>>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, String>(9)?,
        ))
    })?;
    let mut entries = Vec::new();
    let mut timestamps = Vec::new();
    for row in rows {
        let (
            entry_id,
            native_id,
            position,
            entry_revision,
            text,
            status,
            source,
            supersedes_id,
            created_at,
            updated_at,
        ) = row?;
        timestamps.push(SessionTodoEntryTimestamps {
            entry_id: entry_id.clone(),
            created_at,
            updated_at,
        });
        entries.push(TodoPlanEntry {
            entry_id,
            native_id,
            position: from_i64_u32(position, "position")?,
            entry_revision: from_i64_nonneg(entry_revision, "entry_revision")?,
            text,
            status: TodoStepStatus::parse_lossy(&status),
            source: parse_source(&source)?,
            supersedes_id,
        });
    }
    Ok((entries, timestamps))
}

fn load_all_rows_map(
    conn: &Connection,
    session_id: &str,
) -> Result<BTreeMap<String, StoredTodoRow>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT todo_id, plan_id, native_id, position, entry_revision, text, status, source,
                supersedes_id, deleted_at
         FROM session_todos
         WHERE session_id = ?1",
    )?;
    let rows = stmt.query_map([session_id], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, Option<String>>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, Option<String>>(8)?,
            r.get::<_, Option<String>>(9)?,
        ))
    })?;
    let mut map = BTreeMap::new();
    for row in rows {
        let (
            todo_id,
            plan_id,
            native_id,
            position,
            entry_revision,
            text,
            status,
            source,
            supersedes_id,
            deleted_at,
        ) = row?;
        let key = todo_id.clone();
        map.insert(
            key,
            StoredTodoRow {
                todo_id,
                plan_id,
                native_id,
                position: from_i64_u32(position, "position")?,
                entry_revision: from_i64_nonneg(entry_revision, "entry_revision")?,
                text,
                status: TodoStepStatus::parse_lossy(&status),
                source: parse_source(&source)?,
                supersedes_id,
                deleted_at,
            },
        );
    }
    Ok(map)
}

pub fn get_session_todo_snapshot_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<ActiveTodoPlanSnapshot>, DbError> {
    Ok(load_session_todo_state_on_conn(conn, session_id)?.map(|state| state.snapshot))
}

fn load_session_todo_state_on_conn(
    conn: &Connection,
    session_id: &str,
) -> Result<Option<SessionTodoState>, DbError> {
    let Some(meta) = load_plan_meta(conn, session_id)? else {
        return Ok(None);
    };
    let (entries, entry_timestamps) = load_active_entries(conn, session_id)?;
    Ok(Some(SessionTodoState {
        snapshot: ActiveTodoPlanSnapshot {
            plan_id: meta.plan_id,
            root_thread_id: meta.root_thread_id,
            generation: meta.generation,
            plan_revision: meta.plan_revision,
            active: meta.active,
            source: meta.source,
            turn_id: meta.turn_id,
            last_seq: meta.last_seq,
            entries,
        },
        tracking_mode: meta.tracking_mode,
        attempt_id: meta.attempt_id,
        source_cursor: meta.source_cursor,
        created_at: meta.created_at,
        updated_at: meta.updated_at,
        entry_timestamps,
    }))
}

fn find_history_receipt(
    conn: &Connection,
    session_id: &str,
    operation_id: &str,
) -> Result<Option<HistoryReceipt>, DbError> {
    let row = conn
        .query_row(
            "SELECT payload_sha256, changed, entries_json
             FROM session_todo_history
             WHERE session_id = ?1 AND operation_id = ?2",
            params![session_id, operation_id],
            |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, i64>(1)?,
                    r.get::<_, String>(2)?,
                ))
            },
        )
        .optional()?;
    let Some((payload_sha256, changed, entries_json)) = row else {
        return Ok(None);
    };
    Ok(Some(HistoryReceipt {
        payload_sha256,
        changed: changed != 0,
        entries_json,
    }))
}

fn entry_matches_stored(entry: &TodoPlanEntry, stored: &StoredTodoRow) -> bool {
    stored.deleted_at.is_none()
        && stored.native_id == entry.native_id
        && stored.position == entry.position
        && stored.text == entry.text
        && stored.status == entry.status
        && stored.source == entry.source
        && stored.supersedes_id == entry.supersedes_id
}

fn soft_delete_row(
    tx: &Connection,
    session_id: &str,
    row: &StoredTodoRow,
    now: &str,
) -> Result<(), DbError> {
    let next_rev = row
        .entry_revision
        .checked_add(1)
        .ok_or_else(|| DbError::InvalidInput {
            code: ERR_TODO_INVALID_INTEGER,
            message: "entry_revision overflow".to_string(),
        })?;
    tx.execute(
        "UPDATE session_todos
         SET deleted_at = ?3, entry_revision = ?4, updated_at = ?3
         WHERE session_id = ?1 AND todo_id = ?2",
        params![
            session_id,
            row.todo_id,
            now,
            to_i64(next_rev, "entry_revision")?
        ],
    )?;
    Ok(())
}

fn upsert_entry(
    tx: &Connection,
    session_id: &str,
    plan_id: &str,
    entry: &TodoPlanEntry,
    existing: Option<&StoredTodoRow>,
    now: &str,
) -> Result<bool, DbError> {
    if let Some(prev) = existing {
        if entry_matches_stored(entry, prev) {
            if prev.plan_id != plan_id {
                tx.execute(
                    "UPDATE session_todos SET plan_id = ?3 WHERE session_id = ?1 AND todo_id = ?2",
                    params![session_id, entry.entry_id, plan_id],
                )?;
            }
            return Ok(false);
        }
        let next_rev = prev
            .entry_revision
            .checked_add(1)
            .ok_or_else(|| DbError::InvalidInput {
                code: ERR_TODO_INVALID_INTEGER,
                message: "entry_revision overflow".to_string(),
            })?;
        tx.execute(
            "UPDATE session_todos
             SET plan_id = ?3, native_id = ?4, position = ?5, entry_revision = ?6,
                 text = ?7, status = ?8, source = ?9, supersedes_id = ?10,
                 updated_at = ?11, deleted_at = NULL
             WHERE session_id = ?1 AND todo_id = ?2",
            params![
                session_id,
                entry.entry_id,
                plan_id,
                entry.native_id,
                i64::from(entry.position),
                to_i64(next_rev, "entry_revision")?,
                entry.text,
                entry.status.as_str(),
                entry.source.as_str(),
                entry.supersedes_id,
                now,
            ],
        )?;
        Ok(true)
    } else {
        tx.execute(
            "INSERT INTO session_todos
                 (session_id, todo_id, plan_id, native_id, position, entry_revision,
                  text, status, source, supersedes_id, created_at, updated_at, deleted_at)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, ?6, ?7, ?8, ?9, ?10, ?10, NULL)",
            params![
                session_id,
                entry.entry_id,
                plan_id,
                entry.native_id,
                i64::from(entry.position),
                entry.text,
                entry.status.as_str(),
                entry.source.as_str(),
                entry.supersedes_id,
                now,
            ],
        )?;
        Ok(true)
    }
}

fn count_active_entries(conn: &Connection, session_id: &str) -> Result<usize, DbError> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM session_todos WHERE session_id = ?1 AND deleted_at IS NULL",
        [session_id],
        |r| r.get(0),
    )?;
    usize::try_from(count).map_err(|_| DbError::InvalidInput {
        code: ERR_TODO_INVALID_PERSISTED_STATE,
        message: "active todo count must be non-negative".to_string(),
    })
}

fn list_history_on_conn(
    conn: &Connection,
    session_id: &str,
    plan_id: Option<&str>,
    limit: Option<usize>,
) -> Result<Vec<SessionTodoHistoryEntry>, DbError> {
    let mut rows = Vec::new();
    let collect_row = |r: &rusqlite::Row<'_>| {
        Ok((
            r.get::<_, i64>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, String>(4)?,
            r.get::<_, String>(5)?,
            r.get::<_, String>(6)?,
            r.get::<_, String>(7)?,
            r.get::<_, String>(8)?,
            r.get::<_, String>(9)?,
            r.get::<_, String>(10)?,
            r.get::<_, i64>(11)?,
            r.get::<_, String>(12)?,
            r.get::<_, i64>(13)?,
            r.get::<_, i64>(14)?,
            r.get::<_, String>(15)?,
            r.get::<_, String>(16)?,
            r.get::<_, String>(17)?,
        ))
    };
    let raw_rows = match (plan_id, limit) {
        (Some(pid), Some(max_rows)) => {
            let clamped = i64::try_from(max_rows.min(SESSION_TODO_HISTORY_MAX_LIMIT))
                .unwrap_or(SESSION_TODO_HISTORY_MAX_LIMIT as i64);
            let mut stmt = conn.prepare(
                "SELECT id, session_id, plan_id, plan_revision, operation_id, payload_sha256,
                        semantics, source, tracking_mode, turn_id, attempt_id, generation,
                        correlation_id, changed, active_count, entries_json, remove_json, created_at
                 FROM session_todo_history
                 WHERE session_id = ?1 AND plan_id = ?2
                 ORDER BY plan_revision ASC, id ASC
                 LIMIT ?3",
            )?;
            stmt.query_map(params![session_id, pid, clamped], collect_row)?
                .collect::<Result<Vec<_>, _>>()?
        }
        (Some(pid), None) => {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, plan_id, plan_revision, operation_id, payload_sha256,
                        semantics, source, tracking_mode, turn_id, attempt_id, generation,
                        correlation_id, changed, active_count, entries_json, remove_json, created_at
                 FROM session_todo_history
                 WHERE session_id = ?1 AND plan_id = ?2
                 ORDER BY plan_revision ASC, id ASC",
            )?;
            stmt.query_map(params![session_id, pid], collect_row)?
                .collect::<Result<Vec<_>, _>>()?
        }
        (None, Some(max_rows)) => {
            let clamped = i64::try_from(max_rows.min(SESSION_TODO_HISTORY_MAX_LIMIT))
                .unwrap_or(SESSION_TODO_HISTORY_MAX_LIMIT as i64);
            let mut stmt = conn.prepare(
                "SELECT id, session_id, plan_id, plan_revision, operation_id, payload_sha256,
                        semantics, source, tracking_mode, turn_id, attempt_id, generation,
                        correlation_id, changed, active_count, entries_json, remove_json, created_at
                 FROM session_todo_history
                 WHERE session_id = ?1
                 ORDER BY plan_revision ASC, id ASC
                 LIMIT ?2",
            )?;
            stmt.query_map(params![session_id, clamped], collect_row)?
                .collect::<Result<Vec<_>, _>>()?
        }
        (None, None) => {
            let mut stmt = conn.prepare(
                "SELECT id, session_id, plan_id, plan_revision, operation_id, payload_sha256,
                        semantics, source, tracking_mode, turn_id, attempt_id, generation,
                        correlation_id, changed, active_count, entries_json, remove_json, created_at
                 FROM session_todo_history
                 WHERE session_id = ?1
                 ORDER BY plan_revision ASC, id ASC",
            )?;
            stmt.query_map([session_id], collect_row)?
                .collect::<Result<Vec<_>, _>>()?
        }
    };
    for (
        id,
        session_id,
        plan_id,
        plan_revision,
        operation_id,
        payload_sha256,
        semantics,
        source,
        tracking_mode,
        turn_id,
        attempt_id,
        generation,
        correlation_id,
        changed,
        active_count,
        entries_json,
        remove_json,
        created_at,
    ) in raw_rows
    {
        rows.push(SessionTodoHistoryEntry {
            id,
            session_id,
            plan_id,
            plan_revision: from_i64_nonneg(plan_revision, "plan_revision")?,
            operation_id,
            payload_sha256,
            semantics: parse_semantics(&semantics)?,
            source: parse_source(&source)?,
            tracking_mode: parse_tracking_mode(&tracking_mode)?,
            turn_id,
            attempt_id,
            generation: from_i64_nonneg(generation, "generation")?,
            correlation_id,
            changed: changed != 0,
            active_count: from_i64_u32(active_count, "active_count")?,
            entries: serde_json::from_str(&entries_json)?,
            remove: serde_json::from_str(&remove_json)?,
            created_at,
        });
    }
    Ok(rows)
}

pub fn is_session_or_project_archived_on_conn(
    conn: &Connection,
    session: &af_desk_db_core::models::SessionRecord,
) -> Result<bool, DbError> {
    if session.archived_at.is_some() || session.status.eq_ignore_ascii_case("archived") {
        return Ok(true);
    }
    if let Some(project_id) = session
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let project_archived = conn
            .query_row(
                "SELECT archived_at FROM projects WHERE id = ?1 LIMIT 1",
                [project_id],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten()
            .is_some();
        return Ok(project_archived);
    }
    Ok(false)
}

pub fn ensure_session_not_archived_on_conn(
    conn: &Connection,
    session: &af_desk_db_core::models::SessionRecord,
) -> Result<(), DbError> {
    if is_session_or_project_archived_on_conn(conn, session)? {
        return Err(DbError::Conflict {
            code: ERR_TODO_SESSION_ARCHIVED,
            message: format!(
                "Session '{}' is archived and disabled for todos",
                session.id
            ),
        });
    }
    Ok(())
}

fn ensure_session_writable_for_todos(
    conn: &Connection,
    session: &af_desk_db_core::models::SessionRecord,
) -> Result<(), DbError> {
    ensure_session_not_archived_on_conn(conn, session)
}

fn apply_change_on_tx(
    tx: &Connection,
    envelope: &TodoPlanChangeEnvelope,
    tracking_mode: TodoTrackingMode,
    payload_sha256: &str,
) -> Result<TodoPlanApplyOutcome, DbError> {
    let session = get_session_on_conn(tx, &envelope.session_id)?;
    ensure_session_writable_for_todos(tx, &session)?;

    if let Some(receipt) = find_history_receipt(tx, &envelope.session_id, &envelope.operation_id)? {
        if receipt.payload_sha256 != payload_sha256 {
            return Err(DbError::Conflict {
                code: ERR_TODO_IDEMPOTENCY_MISMATCH,
                message: "operation_id was already used with a different todo payload".to_string(),
            });
        }
        let state =
            load_session_todo_state_on_conn(tx, &envelope.session_id)?.ok_or_else(|| {
                DbError::InvalidInput {
                    code: ERR_TODO_INVALID_PERSISTED_STATE,
                    message: "history receipt exists without todo plan state".to_string(),
                }
            })?;
        let active_count =
            u32::try_from(state.snapshot.entries.len()).map_err(|_| DbError::InvalidInput {
                code: ERR_TODO_INVALID_INTEGER,
                message: "active todo count overflow".to_string(),
            })?;
        let replayed_entries: Vec<TodoPlanEntry> = serde_json::from_str(&receipt.entries_json)?;
        let assigned_ids = replayed_entries.into_iter().map(|e| e.entry_id).collect();
        return Ok(TodoPlanApplyOutcome {
            state,
            changed: receipt.changed,
            deduplicated: true,
            assigned_ids,
            active_count,
        });
    }

    let existing_meta = load_plan_meta(tx, &envelope.session_id)?;
    let current_revision = existing_meta.as_ref().map_or(0, |m| m.plan_revision);

    let prior_attempt_conflict: Option<i64> = tx
        .query_row(
            "SELECT 1 FROM session_todo_history
             WHERE session_id = ?1 AND turn_id = ?2 AND attempt_id = ?3 AND tracking_mode <> ?4
             LIMIT 1",
            params![
                envelope.session_id,
                envelope.turn_id,
                envelope.attempt_id,
                tracking_mode.as_str()
            ],
            |r| r.get(0),
        )
        .optional()?;
    if prior_attempt_conflict.is_some() {
        return Err(DbError::Conflict {
            code: ERR_TODO_SINGLE_WRITER_CONFLICT,
            message: "turn attempt already bound to a different todo writer mode".to_string(),
        });
    }

    if let Some(meta) = existing_meta.as_ref() {
        if meta.turn_id == envelope.turn_id
            && meta.attempt_id == envelope.attempt_id
            && meta.tracking_mode != tracking_mode
        {
            return Err(DbError::Conflict {
                code: ERR_TODO_SINGLE_WRITER_CONFLICT,
                message: "turn attempt already bound to a different todo writer mode".to_string(),
            });
        }
        if envelope.generation < meta.generation {
            return Err(DbError::Conflict {
                code: ERR_TODO_REVISION_CONFLICT,
                message: "todo plan generation cannot move backwards".to_string(),
            });
        }
    }

    if envelope.base_revision != current_revision {
        return Err(DbError::Conflict {
            code: ERR_TODO_REVISION_CONFLICT,
            message: format!(
                "expected todo plan revision {current_revision}, got {}",
                envelope.base_revision
            ),
        });
    }

    let generation_i64 = to_i64(envelope.generation, "generation")?;
    if generation_i64 < 1 {
        return Err(DbError::InvalidInput {
            code: ERR_TODO_INVALID_INTEGER,
            message: "generation must be >= 1".to_string(),
        });
    }

    let now = now_iso();
    let existing_rows = load_all_rows_map(tx, &envelope.session_id)?;
    let mut changed = false;

    match envelope.semantics {
        TodoPlanChangeSemantics::ReplaceComplete => {
            let incoming_ids: BTreeSet<&str> = envelope
                .entries
                .iter()
                .map(|e| e.entry_id.as_str())
                .collect();
            for (todo_id, row) in &existing_rows {
                if row.deleted_at.is_none() && !incoming_ids.contains(todo_id.as_str()) {
                    soft_delete_row(tx, &envelope.session_id, row, &now)?;
                    changed = true;
                }
            }
            for entry in &envelope.entries {
                if upsert_entry(
                    tx,
                    &envelope.session_id,
                    &envelope.plan_id,
                    entry,
                    existing_rows.get(&entry.entry_id),
                    &now,
                )? {
                    changed = true;
                }
            }
        }
        TodoPlanChangeSemantics::Patch => {
            for remove_id in &envelope.remove {
                if let Some(row) = existing_rows.get(remove_id)
                    && row.deleted_at.is_none()
                {
                    soft_delete_row(tx, &envelope.session_id, row, &now)?;
                    changed = true;
                }
            }
            for entry in &envelope.entries {
                if upsert_entry(
                    tx,
                    &envelope.session_id,
                    &envelope.plan_id,
                    entry,
                    existing_rows.get(&entry.entry_id),
                    &now,
                )? {
                    changed = true;
                }
            }
        }
        TodoPlanChangeSemantics::Split => {
            let mut parent_ids = BTreeSet::new();
            for entry in &envelope.entries {
                if let Some(parent_id) = entry.supersedes_id.as_deref() {
                    parent_ids.insert(parent_id);
                }
            }
            for entry in &envelope.entries {
                if parent_ids.contains(entry.entry_id.as_str()) {
                    return Err(DbError::InvalidInput {
                        code: ERR_TODO_SPLIT_PARENT_CHILD_OVERLAP,
                        message: format!(
                            "split child entry_id overlaps with superseded parent: {}",
                            entry.entry_id
                        ),
                    });
                }
                if let Some(existing_row) = existing_rows.get(&entry.entry_id)
                    && existing_row.deleted_at.is_none()
                {
                    return Err(DbError::Conflict {
                        code: ERR_TODO_SPLIT_SIBLING_CONFLICT,
                        message: format!(
                            "split child entry_id collides with active sibling: {}",
                            entry.entry_id
                        ),
                    });
                }
            }
            for parent_id in &parent_ids {
                let Some(parent_row) = existing_rows.get(*parent_id) else {
                    return Err(DbError::NotFound {
                        code: ERR_TODO_PARENT_NOT_FOUND,
                        message: format!("split parent todo not found: {parent_id}"),
                    });
                };
                if parent_row.deleted_at.is_some() {
                    return Err(DbError::NotFound {
                        code: ERR_TODO_PARENT_NOT_FOUND,
                        message: format!("split parent todo already deleted: {parent_id}"),
                    });
                }
            }
            for parent_id in &parent_ids {
                if let Some(parent_row) = existing_rows.get(*parent_id) {
                    soft_delete_row(tx, &envelope.session_id, parent_row, &now)?;
                    changed = true;
                }
            }
            let mut active_existing: Vec<&StoredTodoRow> = existing_rows
                .values()
                .filter(|r| r.deleted_at.is_none())
                .collect();
            active_existing.sort_by(|a, b| {
                a.position
                    .cmp(&b.position)
                    .then_with(|| a.todo_id.cmp(&b.todo_id))
            });
            let mut children_by_parent: std::collections::BTreeMap<&str, Vec<&TodoPlanEntry>> =
                std::collections::BTreeMap::new();
            for entry in &envelope.entries {
                if let Some(parent_id) = entry.supersedes_id.as_deref() {
                    children_by_parent.entry(parent_id).or_default().push(entry);
                }
            }
            let mut next_pos: u32 = 0;
            for row in active_existing {
                if let Some(children) = children_by_parent.get(row.todo_id.as_str()) {
                    for child in children {
                        let mut placed = (*child).clone();
                        placed.position = next_pos;
                        next_pos = next_pos.saturating_add(1);
                        if upsert_entry(
                            tx,
                            &envelope.session_id,
                            &envelope.plan_id,
                            &placed,
                            existing_rows.get(&placed.entry_id),
                            &now,
                        )? {
                            changed = true;
                        }
                    }
                } else {
                    let pos_i64 = to_i64(u64::from(next_pos), "position")?;
                    if row.position != next_pos {
                        let next_entry_rev =
                            row.entry_revision.checked_add(1).ok_or_else(|| {
                                DbError::InvalidInput {
                                    code: ERR_TODO_INVALID_INTEGER,
                                    message: "entry_revision overflow".to_string(),
                                }
                            })?;
                        let next_entry_rev_i64 = to_i64(next_entry_rev, "entry_revision")?;
                        tx.execute(
                            "UPDATE session_todos
                             SET position = ?3, entry_revision = ?4, updated_at = ?5
                             WHERE session_id = ?1 AND todo_id = ?2",
                            params![
                                envelope.session_id,
                                row.todo_id,
                                pos_i64,
                                next_entry_rev_i64,
                                now
                            ],
                        )?;
                        changed = true;
                    }
                    next_pos = next_pos.saturating_add(1);
                }
            }
        }
        TodoPlanChangeSemantics::Clear => {
            for row in existing_rows.values() {
                if row.deleted_at.is_none() {
                    soft_delete_row(tx, &envelope.session_id, row, &now)?;
                    changed = true;
                }
            }
        }
    }

    let active_count_usize = count_active_entries(tx, &envelope.session_id)?;
    if active_count_usize > SESSION_TODO_MAX_ENTRIES {
        return Err(DbError::InvalidInput {
            code: ERR_TODO_TOO_MANY_ENTRIES,
            message: format!("active todos exceed maximum of {SESSION_TODO_MAX_ENTRIES}"),
        });
    }
    let active_count = u32::try_from(active_count_usize).map_err(|_| DbError::InvalidInput {
        code: ERR_TODO_INVALID_INTEGER,
        message: "active todo count overflow".to_string(),
    })?;
    let active_flag = match envelope.semantics {
        TodoPlanChangeSemantics::Clear => false,
        _ => active_count > 0,
    };
    if let Some(meta) = existing_meta.as_ref() {
        if meta.active != active_flag {
            changed = true;
        }
    } else {
        changed = true;
    }

    let next_revision = current_revision
        .checked_add(1)
        .ok_or_else(|| DbError::InvalidInput {
            code: ERR_TODO_INVALID_INTEGER,
            message: "plan_revision overflow".to_string(),
        })?;
    let next_revision_i64 = to_i64(next_revision, "plan_revision")?;

    let event_payload = json!({
        "sessionId": envelope.session_id,
        "planId": envelope.plan_id,
        "planRevision": next_revision,
        "semantics": envelope.semantics.as_str(),
        "active": active_flag,
        "activeCount": active_count,
        "trackingMode": tracking_mode.as_str(),
        "source": envelope.source.as_str(),
        "turnId": envelope.turn_id,
        "correlationId": envelope.correlation_id,
    });
    let last_seq = append_event_on_conn(
        tx,
        Some(&envelope.session_id),
        "session.todo_plan.changed",
        &event_payload,
    )?;

    if existing_meta.is_some() {
        tx.execute(
            "UPDATE session_todo_plans
             SET plan_id = ?2, root_thread_id = ?3, generation = ?4, plan_revision = ?5,
                 active = ?6, source = ?7, tracking_mode = ?8, turn_id = ?9,
                 attempt_id = ?10, last_seq = ?11, source_cursor = ?12, updated_at = ?13
             WHERE session_id = ?1",
            params![
                envelope.session_id,
                envelope.plan_id,
                envelope.root_thread_id,
                generation_i64,
                next_revision_i64,
                i64::from(active_flag),
                envelope.source.as_str(),
                tracking_mode.as_str(),
                envelope.turn_id,
                envelope.attempt_id,
                last_seq,
                envelope.source_cursor,
                now,
            ],
        )?;
    } else {
        tx.execute(
            "INSERT INTO session_todo_plans
                 (session_id, plan_id, root_thread_id, generation, plan_revision, active,
                  source, tracking_mode, turn_id, attempt_id, last_seq, source_cursor,
                  created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)",
            params![
                envelope.session_id,
                envelope.plan_id,
                envelope.root_thread_id,
                generation_i64,
                next_revision_i64,
                i64::from(active_flag),
                envelope.source.as_str(),
                tracking_mode.as_str(),
                envelope.turn_id,
                envelope.attempt_id,
                last_seq,
                envelope.source_cursor,
                now,
            ],
        )?;
    }

    let entries_json = serde_json::to_string(&envelope.entries)?;
    let remove_json = serde_json::to_string(&envelope.remove)?;
    tx.execute(
        "INSERT INTO session_todo_history
             (session_id, plan_id, plan_revision, operation_id, payload_sha256,
              semantics, source, tracking_mode, turn_id, attempt_id, generation,
              correlation_id, changed, active_count, entries_json, remove_json, created_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)",
        params![
            envelope.session_id,
            envelope.plan_id,
            next_revision_i64,
            envelope.operation_id,
            payload_sha256,
            envelope.semantics.as_str(),
            envelope.source.as_str(),
            tracking_mode.as_str(),
            envelope.turn_id,
            envelope.attempt_id,
            generation_i64,
            envelope.correlation_id,
            i64::from(changed),
            i64::from(active_count),
            entries_json,
            remove_json,
            now,
        ],
    )?;

    let state = load_session_todo_state_on_conn(tx, &envelope.session_id)?.ok_or_else(|| {
        DbError::InvalidInput {
            code: ERR_TODO_INVALID_PERSISTED_STATE,
            message: "todo plan state missing after commit".to_string(),
        }
    })?;
    let assigned_ids = envelope
        .entries
        .iter()
        .map(|e| e.entry_id.clone())
        .collect();
    Ok(TodoPlanApplyOutcome {
        state,
        changed,
        deduplicated: false,
        assigned_ids,
        active_count,
    })
}

impl SessionsDb<'_> {
    pub fn read_session_todos_with_conn<F>(
        &self,
        session_id: &str,
        authorize: F,
    ) -> Result<Option<SessionTodoState>, DbError>
    where
        F: FnOnce(&Connection, &af_desk_db_core::models::SessionRecord) -> Result<(), DbError>,
    {
        self.with_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            let session = get_session_on_conn(&read, session_id)?;
            session.validate_wire_role()?;
            authorize(&read, &session)?;
            load_session_todo_state_on_conn(&read, session_id)
        })
    }

    pub fn read_session_todo_history_with_conn<F>(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
        limit: usize,
        authorize: F,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError>
    where
        F: FnOnce(&Connection, &af_desk_db_core::models::SessionRecord) -> Result<(), DbError>,
    {
        self.with_conn(|conn| {
            let read = conn.unchecked_transaction()?;
            let session = get_session_on_conn(&read, session_id)?;
            session.validate_wire_role()?;
            authorize(&read, &session)?;
            list_history_on_conn(&read, session_id, plan_id, Some(limit))
        })
    }

    pub fn apply_session_todo_change_with_recheck<F>(
        &self,
        envelope: &TodoPlanChangeEnvelope,
        tracking_mode: TodoTrackingMode,
        recheck: F,
    ) -> Result<TodoPlanApplyOutcome, DbError>
    where
        F: FnOnce(&Connection, &af_desk_db_core::models::SessionRecord) -> Result<(), DbError>,
    {
        envelope.validate().map_err(|err| DbError::InvalidInput {
            code: err.code(),
            message: err.to_string(),
        })?;
        validate_writer_mode(envelope, tracking_mode)?;
        let payload_sha256 = compute_payload_sha256(envelope, tracking_mode)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let current = get_session_on_conn(tx, &envelope.session_id)?;
                current.validate_wire_role()?;
                recheck(tx, &current)?;
                apply_change_on_tx(tx, envelope, tracking_mode, &payload_sha256)
            })
        })
    }
}

impl SessionTodosStore for SessionsDb<'_> {
    fn get_session_todos(&self, session_id: &str) -> Result<Option<SessionTodoState>, DbError> {
        self.with_conn(|conn| load_session_todo_state_on_conn(conn, session_id))
    }

    fn get_session_todos_checked(
        &self,
        session_id: &str,
    ) -> Result<Option<SessionTodoState>, DbError> {
        self.read_session_todos_with_conn(session_id, ensure_session_not_archived_on_conn)
    }

    fn list_session_todo_history(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError> {
        self.with_conn(|conn| list_history_on_conn(conn, session_id, plan_id, None))
    }

    fn list_session_todo_history_limited(
        &self,
        session_id: &str,
        plan_id: Option<&str>,
        limit: usize,
    ) -> Result<Vec<SessionTodoHistoryEntry>, DbError> {
        self.read_session_todo_history_with_conn(
            session_id,
            plan_id,
            limit,
            ensure_session_not_archived_on_conn,
        )
    }

    fn apply_session_todo_change(
        &self,
        envelope: &TodoPlanChangeEnvelope,
        tracking_mode: TodoTrackingMode,
    ) -> Result<TodoPlanApplyOutcome, DbError> {
        self.apply_session_todo_change_with_recheck(envelope, tracking_mode, |_, _| Ok(()))
    }
}
