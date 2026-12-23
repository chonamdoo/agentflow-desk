use rusqlite::{Connection, params};
use serde_json::json;

use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, now_iso};
use crate::write_sessions::finalize_aborted_subagents_on_conn;

pub(crate) fn end_running_turns_on_conn(
    conn: &Connection,
    session_id: &str,
    now: &str,
) -> Result<usize, DbError> {
    let mut statement = conn.prepare(
        "UPDATE turns SET status = 'interrupted', completed_at = COALESCE(completed_at, ?2) \
         WHERE session_id = ?1 AND status IN ('running', 'starting') \
         RETURNING id, thread_id",
    )?;
    let ended = statement
        .query_map(params![session_id, now], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);
    if ended.is_empty() {
        return Ok(0);
    }
    finalize_aborted_subagents_on_conn(conn, Some(session_id), now)?;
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
                "turn": {
                    "id": turn_id,
                    "sessionId": session_id,
                    "threadId": thread_id,
                    "status": "interrupted",
                    "completedAt": now
                }
            }),
        )?;
    }
    Ok(ended.len())
}

impl DeskDb {
    pub fn end_archived_session_turns(&self, session_id: &str) -> Result<usize, DbError> {
        let now = now_iso();
        self.with_write_tx(|tx| {
            let archived: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id = ?1 AND archived_at IS NOT NULL)",
                [session_id],
                |row| row.get(0),
            )?;
            if !archived {
                return Ok(0);
            }
            end_running_turns_on_conn(tx, session_id, &now)
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::migrate::DeskDb;
    use crate::test_support::migrations_dir;
    use crate::write_sessions::TurnOrigin;
    use crate::write_usage::UsageInitiatorKind;

    fn answering_session(db: &DeskDb, role: &str) -> String {
        let (session, _) = db
            .create_session(
                &json!({ "provider": "codex", "cwd": "/tmp", "role": role }),
                UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        for text in ["answering", "waiting in line"] {
            db.append_session_turn_message(
                &session.id,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Host,
            )
            .expect("append turn");
        }
        assert_eq!(turn_statuses(db, &session.id), ["running", "queued"]);
        session.id
    }

    fn turn_statuses(db: &DeskDb, session_id: &str) -> Vec<String> {
        db.session_snapshot(session_id, None)
            .expect("snapshot")
            .turns
            .into_iter()
            .map(|turn| turn.status)
            .collect()
    }

    fn cancelled_events(db: &DeskDb, session_id: &str) -> Vec<Value> {
        db.with_conn(|conn| {
            let mut statement = conn.prepare(
                "SELECT payload FROM events \
                 WHERE session_id = ?1 AND type = 'agent.turn.cancelled' ORDER BY seq",
            )?;
            let payloads = statement
                .query_map([session_id], |row| row.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(payloads
                .iter()
                .filter_map(|raw| serde_json::from_str(raw).ok())
                .collect())
        })
        .expect("events")
    }

    #[test]
    fn archiving_ends_the_running_turn_and_leaves_the_line() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let session_id = answering_session(&db, "agent");

        db.set_session_archived(&session_id, true).expect("archive");
        assert_eq!(turn_statuses(&db, &session_id), ["interrupted", "queued"]);
        let events = cancelled_events(&db, &session_id);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0]["turn"]["status"], "interrupted");
        assert!(events[0]["turn"]["completedAt"].is_string());

        db.set_session_archived(&session_id, false)
            .expect("unarchive");
        assert_eq!(turn_statuses(&db, &session_id), ["interrupted", "queued"]);
        assert_eq!(cancelled_events(&db, &session_id).len(), 1);
    }

    #[test]
    fn start_fresh_reports_every_session_it_archived() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let mut open = [
            answering_session(&db, "orchestrator"),
            answering_session(&db, "orchestrator"),
        ];
        let (fresh, _, mut archived) = db
            .ensure_role_session_with_archived(
                "orchestrator",
                None,
                true,
                &json!({ "provider": "codex", "cwd": "/tmp" }),
                UsageInitiatorKind::Unknown,
            )
            .expect("start fresh");
        open.sort();
        archived.sort();
        assert_eq!(archived, open);

        for session_id in &archived {
            assert_eq!(db.end_archived_session_turns(session_id).expect("end"), 1);
            assert_eq!(db.end_archived_session_turns(session_id).expect("end"), 0);
            assert_eq!(turn_statuses(&db, session_id), ["interrupted", "queued"]);
            assert_eq!(cancelled_events(&db, session_id).len(), 1);
        }
        assert!(turn_statuses(&db, &fresh.id).is_empty());
    }

    #[test]
    fn an_open_session_keeps_its_running_turn() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let session_id = answering_session(&db, "agent");
        assert_eq!(db.end_archived_session_turns(&session_id).expect("end"), 0);
        assert_eq!(turn_statuses(&db, &session_id), ["running", "queued"]);
        assert!(cancelled_events(&db, &session_id).is_empty());
    }
}
