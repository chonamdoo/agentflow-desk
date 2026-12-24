use rusqlite::OptionalExtension;

use crate::{DbError, DeskDb};

pub(crate) const CUT_BY_RESTART_SQL: &str = "(NOT EXISTS (\
         SELECT 1 FROM turns \
         WHERE turns.session_id = sessions.id \
           AND (turns.status IN ('running', 'starting') \
                OR (turns.status = 'queued' AND turns.kind = 'resume_recovery'))) \
     AND COALESCE((\
         SELECT CASE WHEN json_valid(turns.error) THEN json_extract(turns.error, '$.code') END \
         FROM turns \
         WHERE turns.session_id = sessions.id AND turns.status != 'queued' \
           AND NOT EXISTS (\
               SELECT 1 FROM items \
               WHERE items.session_id = turns.session_id \
                 AND items.thread_id = turns.thread_id \
                 AND items.turn_id = turns.id \
                 AND items.kind = 'user_message' AND items.status = 'cancelled') \
         ORDER BY turns.completed_at DESC, turns.rowid DESC LIMIT 1), '') = 'server_restarted')";

impl DeskDb {
    pub fn session_cut_by_restart(&self, session_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let sql = format!("SELECT {CUT_BY_RESTART_SQL} FROM sessions WHERE id = ?1");
            let cut = conn
                .query_row(&sql, [session_id], |row| row.get(0))
                .optional()?;
            Ok(cut.unwrap_or(false))
        })
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use crate::DeskDb;
    use crate::test_support::migrations_dir;
    use crate::write_sessions::{TurnOrigin, repair_orphaned_running_turns_on_conn};
    use crate::write_usage::UsageInitiatorKind;

    fn chat() -> (DeskDb, String) {
        let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
        let (session, _) = db
            .create_session(
                &json!({"provider": "codex", "cwd": "/tmp/ws"}),
                UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        (db, session.id)
    }

    fn send(db: &DeskDb, sid: &str, action: &str) -> Value {
        db.append_session_turn_message(sid, action, &json!({"text": "go"}), TurnOrigin::Owner)
            .expect("send")
    }

    fn restart(db: &DeskDb) {
        db.with_conn(repair_orphaned_running_turns_on_conn)
            .expect("repair");
    }

    fn listed(db: &DeskDb, sid: &str, include_cut: bool) -> Option<(String, String)> {
        db.list_resumable_sessions(None, include_cut)
            .expect("list")
            .into_iter()
            .find(|item| item.id == sid)
            .map(|item| (item.status, item.reason))
    }

    #[test]
    fn a_cut_chat_is_listed_once_until_it_is_resumed() {
        let (db, sid) = chat();
        send(&db, &sid, "messages");
        restart(&db);

        assert_eq!(
            listed(&db, &sid, true),
            Some(("interrupted".to_string(), "interrupted".to_string()))
        );
        assert_eq!(listed(&db, &sid, false), None);
        db.resume_session_recovery(&sid).expect("resume");
        assert!(!db.session_cut_by_restart(&sid).expect("cut"));
        assert_eq!(listed(&db, &sid, true), None);
    }

    #[test]
    fn a_user_stop_is_not_a_restart_cut() {
        let (db, sid) = chat();
        send(&db, &sid, "messages");
        db.append_session_turn_message(&sid, "interrupt", &json!({}), TurnOrigin::Owner)
            .expect("stop");
        restart(&db);

        assert!(!db.session_cut_by_restart(&sid).expect("cut"));
        assert_eq!(listed(&db, &sid, true), None);
    }

    #[test]
    fn waiting_messages_that_never_ran_do_not_hide_the_cut_turn() {
        let (db, sid) = chat();
        send(&db, &sid, "messages");
        let waiting = send(&db, &sid, "messages");
        restart(&db);
        assert!(db.session_cut_by_restart(&sid).expect("cut"));

        let turn_id = waiting["turnId"].as_str().expect("queued turn");
        db.change_queued_owner_turn(&sid, turn_id, None)
            .expect("remove waiting message");
        assert!(db.session_cut_by_restart(&sid).expect("cut"));

        send(&db, &sid, "messages");
        assert!(!db.session_cut_by_restart(&sid).expect("cut"));
    }
}
