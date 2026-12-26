use rusqlite::Connection;
use serde_json::{Value, json};

use crate::migrate::DbError;
use crate::write::append_event_on_conn;

fn cancel_open_tool_calls_sql(scoped: bool) -> String {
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

pub(crate) fn cancel_open_tool_calls_on_conn(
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

#[cfg(test)]
mod tests {
    use rusqlite::params;

    use super::*;
    use crate::migrate::DeskDb;

    fn seed(conn: &Connection) -> Result<(), DbError> {
        conn.execute(
            "INSERT INTO sessions (id, role, started_by, purpose, title, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
             VALUES ('s-1', 'agent', '{\"kind\":\"user\"}', 'T', 'T', 't:1', '{\"kind\":\"repo\"}', 'never-seen', 'auto', 'running', '/tmp/t', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES ('s-1', 'th', '2026-12-01T00:00:00Z')",
            [],
        )?;
        for (turn, status) in [
            ("t-done", "completed"),
            ("t-failed", "failed"),
            ("t-stopped", "interrupted"),
            ("t-live", "running"),
        ] {
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES ('s-1', ?1, 'th', ?2, '2026-12-01T00:00:00Z')",
                params![turn, status],
            )?;
            for (suffix, row_status) in [("open", "in_progress"), ("ended", "failed")] {
                let id = format!("{turn}-{suffix}");
                let data = json!({ "id": id, "kind": "tool_call", "status": row_status });
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES ('s-1', ?1, 'th', ?2, (SELECT COALESCE(MAX(position), 0) + 1 FROM items), 'tool_call', ?3, ?4, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
                    params![id, turn, row_status, data.to_string()],
                )?;
            }
        }
        Ok(())
    }

    fn statuses(conn: &Connection) -> Result<Vec<(String, String, String)>, DbError> {
        let mut statement = conn.prepare(
            "SELECT id, status, json_extract(data, '$.status') FROM items ORDER BY position",
        )?;
        let rows = statement.query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))?;
        Ok(rows.collect::<Result<Vec<_>, _>>()?)
    }

    #[test]
    fn open_tool_calls_of_ended_turns_are_cancelled_once_and_others_stay() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            seed(conn)?;
            cancel_open_tool_calls_on_conn(conn, Some("another-session"), "2026-12-02T00:00:00Z")?;
            assert_eq!(statuses(conn)?[0].1, "in_progress");
            cancel_open_tool_calls_on_conn(conn, Some("s-1"), "2026-12-02T00:00:00Z")?;
            cancel_open_tool_calls_on_conn(conn, None, "2026-12-02T00:00:01Z")?;
            let expected: Vec<(String, String, String)> = [
                ("t-done-open", "cancelled"),
                ("t-done-ended", "failed"),
                ("t-failed-open", "cancelled"),
                ("t-failed-ended", "failed"),
                ("t-stopped-open", "cancelled"),
                ("t-stopped-ended", "failed"),
                ("t-live-open", "in_progress"),
                ("t-live-ended", "failed"),
            ]
            .iter()
            .map(|(id, status)| (id.to_string(), status.to_string(), status.to_string()))
            .collect();
            assert_eq!(statuses(conn)?, expected);
            let events: i64 = conn.query_row(
                "SELECT COUNT(*) FROM events WHERE type = 'agent.item.completed'
                   AND json_extract(payload, '$.item.status') = 'cancelled'",
                [],
                |row| row.get(0),
            )?;
            assert_eq!(events, 3);
            Ok(())
        })
        .expect("cancel open tool calls");
    }

    #[test]
    fn a_server_start_cancels_every_open_tool_call_and_keeps_ended_ones() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            seed(conn)?;
            crate::write_sessions::repair_orphaned_running_turns_on_conn(conn)?;
            for (id, status, shown) in statuses(conn)? {
                let expected = if id.ends_with("-open") {
                    "cancelled"
                } else {
                    "failed"
                };
                assert_eq!(
                    (status.as_str(), shown.as_str()),
                    (expected, expected),
                    "{id}"
                );
            }
            Ok(())
        })
        .expect("start again");
    }

    #[test]
    fn both_start_cleanups_read_only_in_progress_items() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.with_conn(|conn| {
            for (name, sql) in [
                (
                    "finalize_aborted_subagents",
                    crate::write_sessions::finalize_aborted_subagents_sql(false),
                ),
                ("cancel_open_tool_calls", cancel_open_tool_calls_sql(false)),
            ] {
                let mut statement = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let details = statement
                    .query_map(params!["2026-12-02T00:00:00Z"], |row| {
                        row.get::<_, String>(3)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                assert!(
                    details
                        .iter()
                        .any(|detail| detail.contains("items_in_progress")),
                    "{name}: {details:?}"
                );
                assert!(
                    !details.iter().any(|detail| detail.ends_with("SCAN items")),
                    "{name}: {details:?}"
                );
            }
            Ok(())
        })
        .expect("explain start cleanups");
    }
}
