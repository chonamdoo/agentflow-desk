use rusqlite::Connection;
use serde_json::{Value, json};

use af_desk_db_core::DbError;
use af_desk_db_core::append_event_on_conn;

pub fn cancel_open_tool_calls_sql(scoped: bool) -> String {
    let scope = if scoped {
        "AND items.session_id = ?2"
    } else {
        ""
    };
    format!(
        "UPDATE items
         SET status = 'cancelled', data = json_set(data, '$.status', 'cancelled'), updated_at = ?1
         WHERE items.kind = 'tool_call' AND items.status = 'in_progress' AND json_valid(items.data)
           AND EXISTS (
               SELECT 1 FROM turns
               WHERE turns.session_id = items.session_id AND turns.id = items.turn_id
                 AND turns.status IN ('completed', 'failed', 'interrupted')
           )
           {scope}
         RETURNING session_id, thread_id, turn_id, data"
    )
}

pub fn finalize_aborted_subagents_sql(scoped: bool) -> String {
    let scope = if scoped {
        "AND items.session_id = ?2"
    } else {
        ""
    };
    format!(
        "UPDATE items
         SET status = parent.child_status, data = json_remove(json_set(data, '$.status', parent.child_status), '$.waiting'), updated_at = ?1
         FROM (
             SELECT session_id AS sid, id AS tid,
                    CASE status WHEN 'failed' THEN 'failed' ELSE 'cancelled' END AS child_status
             FROM turns WHERE status IN ('failed', 'interrupted')
         ) AS parent
         WHERE items.session_id = parent.sid AND items.turn_id = parent.tid
           AND items.kind = 'subagent' AND items.status = 'in_progress' AND json_valid(items.data)
           {scope}
         RETURNING session_id, thread_id, turn_id, data"
    )
}

pub fn finalize_aborted_subagents_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    now: &str,
    get_inbox: fn(&Connection, &str) -> Result<af_desk_db_core::models::InboxItemRecord, DbError>,
) -> Result<(), DbError> {
    crate::pm_swarm::work::withdraw_requests_of_cut_teams_on_conn(conn, session_id, get_inbox)?;
    let mut statement = conn.prepare(&finalize_aborted_subagents_sql(session_id.is_some()))?;
    let mut rows = statement.query(rusqlite::params_from_iter(
        std::iter::once(now).chain(session_id),
    ))?;
    while let Some(row) = rows.next()? {
        let sid: String = row.get(0)?;
        let thread_id: String = row.get(1)?;
        let turn_id: String = row.get(2)?;
        let item: Value = serde_json::from_str(&row.get::<_, String>(3)?)?;
        append_event_on_conn(
            conn,
            Some(&sid),
            "agent.item.completed",
            &json!({
                "type": "item.completed",
                "sessionId": sid,
                "threadId": thread_id,
                "turnId": turn_id,
                "item": item
            }),
        )?;
    }
    cancel_open_tool_calls_on_conn(conn, session_id, now)
}

pub fn cancel_open_tool_calls_on_conn(
    conn: &Connection,
    session_id: Option<&str>,
    now: &str,
) -> Result<(), DbError> {
    let mut statement = conn.prepare(&cancel_open_tool_calls_sql(session_id.is_some()))?;
    let mut rows = statement.query(rusqlite::params_from_iter(
        std::iter::once(now).chain(session_id),
    ))?;
    while let Some(row) = rows.next()? {
        let sid: String = row.get(0)?;
        let thread_id: String = row.get(1)?;
        let turn_id: String = row.get(2)?;
        let item: Value = serde_json::from_str(&row.get::<_, String>(3)?)?;
        append_event_on_conn(
            conn,
            Some(&sid),
            "agent.item.completed",
            &json!({
                "type": "item.completed",
                "sessionId": sid,
                "threadId": thread_id,
                "turnId": turn_id,
                "item": item
            }),
        )?;
    }
    Ok(())
}
