use rusqlite::{Connection, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::SessionRecord;
use crate::write::append_event_on_conn;
use crate::write_sessions::finalize_aborted_subagents_on_conn;
use crate::write_usage::UsageInitiatorKind;

pub const ROLE_SESSIONS_CHANGED_CODE: &str = "role_sessions_changed";

pub(crate) fn role_sessions_changed(role: &str) -> DbError {
    DbError::Conflict {
        code: ROLE_SESSIONS_CHANGED_CODE,
        message: format!("another {role} session opened before the open ones were archived"),
    }
}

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

pub(crate) fn open_role_session_ids_on_conn(
    conn: &Connection,
    role: &str,
    project_id: Option<&str>,
) -> Result<Vec<String>, DbError> {
    let mut statement = conn.prepare(
        "SELECT id FROM sessions WHERE role = ?1 \
         AND ((?2 IS NULL AND project_id IS NULL) OR project_id = ?2) \
         AND archived_at IS NULL \
         ORDER BY updated_at DESC, created_at DESC",
    )?;
    let ids = statement
        .query_map(params![role, project_id], |row| row.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(ids)
}

impl DeskDb {
    pub fn open_role_session_ids(
        &self,
        role: &str,
        project_id: Option<&str>,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| open_role_session_ids_on_conn(conn, role, project_id))
    }

    pub fn replace_held_role_sessions(
        &self,
        role: &str,
        project_id: Option<&str>,
        held: &[String],
        body: &Value,
        initiator: UsageInitiatorKind,
    ) -> Result<(SessionRecord, i64, Vec<String>), DbError> {
        self.start_role_session(role, project_id, true, Some(held), body, initiator)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::ROLE_SESSIONS_CHANGED_CODE;
    use crate::migrate::{DbError, DeskDb};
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
    fn start_fresh_ends_the_turns_of_every_session_it_archives() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let mut open = [
            answering_session(&db, "orchestrator"),
            answering_session(&db, "orchestrator"),
        ];
        let other_role = answering_session(&db, "agent");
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
            assert_eq!(turn_statuses(&db, session_id), ["interrupted", "queued"]);
            assert_eq!(cancelled_events(&db, session_id).len(), 1);
        }
        assert!(turn_statuses(&db, &fresh.id).is_empty());
        assert_eq!(
            db.open_role_session_ids("orchestrator", None)
                .expect("open role sessions"),
            [fresh.id]
        );
        assert_eq!(turn_statuses(&db, &other_role), ["running", "queued"]);
        assert!(cancelled_events(&db, &other_role).is_empty());
    }

    #[test]
    fn start_fresh_archives_nothing_when_an_open_session_is_not_held() {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let held = [answering_session(&db, "orchestrator")];
        let opened_since = answering_session(&db, "orchestrator");
        let body = json!({ "provider": "codex", "cwd": "/tmp" });
        let start_fresh = |held: &[String]| {
            db.replace_held_role_sessions(
                "orchestrator",
                None,
                held,
                &body,
                UsageInitiatorKind::Unknown,
            )
        };

        let refused = start_fresh(&held).expect_err("an open session is not held");
        assert!(
            matches!(
                refused,
                DbError::Conflict { code, .. } if code == ROLE_SESSIONS_CHANGED_CODE
            ),
            "{refused}"
        );
        for session_id in [&held[0], &opened_since] {
            assert_eq!(turn_statuses(&db, session_id), ["running", "queued"]);
            assert!(cancelled_events(&db, session_id).is_empty());
        }
        let mut open = db
            .open_role_session_ids("orchestrator", None)
            .expect("open role sessions");
        let mut both = [held[0].clone(), opened_since];
        open.sort();
        both.sort();
        assert_eq!(open, both);

        let (fresh, _, mut archived) = start_fresh(&both).expect("every open session is held");
        archived.sort();
        assert_eq!(archived, both);
        assert_eq!(
            db.open_role_session_ids("orchestrator", None)
                .expect("open role sessions"),
            [fresh.id.clone()]
        );

        db.set_session_archived(&fresh.id, true)
            .expect("archive the held session first");
        let (_, _, archived) =
            start_fresh(&[fresh.id]).expect("a held session that is already archived is fine");
        assert!(archived.is_empty());
    }
}
