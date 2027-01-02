use rusqlite::{Connection, params};
use serde_json::json;

use crate::SessionsDb;
use crate::role_sessions::open_role_session_ids_newest_first;
use crate::tool_call_items::finalize_aborted_subagents_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::append_event_on_conn;
use af_desk_db_core::models::TURN_STOP_REASON_SYSTEM_INTERRUPTED;

pub const ROLE_SESSIONS_CHANGED_CODE: &str = "role_sessions_changed";

pub fn role_sessions_changed(role: &str) -> DbError {
    DbError::Conflict {
        code: ROLE_SESSIONS_CHANGED_CODE,
        message: format!("another {role} session opened before the open ones were archived"),
    }
}

pub fn end_running_turns_on_conn(
    conn: &Connection,
    session_id: &str,
    now: &str,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<usize, DbError> {
    let mut statement = conn.prepare(
        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2), stop_reason = ?3 \
         WHERE session_id = ?1 AND status IN ('running', 'starting') \
         RETURNING id, thread_id",
    )?;
    let ended = statement
        .query_map(
            params![session_id, now, TURN_STOP_REASON_SYSTEM_INTERRUPTED],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
        )?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    if ended.is_empty() {
        return Ok(0);
    }
    finalize_aborted_subagents_on_conn(conn, Some(session_id), now, get_inbox)?;
    crate::pm_swarm::work::clear_session_work_request_turn_flags_on_conn(conn, session_id)?;
    for (turn_id, thread_id) in &ended {
        append_event_on_conn(
            conn,
            Some(session_id),
            "agent.turn.cancelled",
            &json!({
                "type": "turn.cancelled",
                "sessionId": session_id,
                "threadId": thread_id,
                "turnId": turn_id,
                "stopReason": TURN_STOP_REASON_SYSTEM_INTERRUPTED,
                "turn": {
                    "id": turn_id,
                    "sessionId": session_id,
                    "threadId": thread_id,
                    "status": "interrupted",
                    "stopReason": TURN_STOP_REASON_SYSTEM_INTERRUPTED,
                    "completedAt": now
                }
            }),
        )?;
    }
    Ok(ended.len())
}

impl SessionsDb<'_> {
    pub fn open_role_session_ids(
        &self,
        role: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| Ok(open_role_session_ids_newest_first(conn, role, project_id)?))
    }
}
