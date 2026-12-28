use std::path::Path;

use af_desk_db::models::ItemRecord;
use af_desk_db::{DbError, DeskDb};
use serde_json::Value;

use crate::chat_attachments::{SavedChatAttachment, rehydrate_saved_attachments_from_body_checked};
use crate::policy_shadow::TurnProvenance;

const NOTICE: &str = "The server stopped before the previous turn finished. Some of the work may already be done. Check the files and current state first, then continue without repeating completed work.";

pub type ResumeInput = (String, Vec<SavedChatAttachment>, TurnProvenance);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoverySource {
    Unchanged,
    Turn(Option<String>),
}

pub fn enabled() -> bool {
    !crate::mcp_schema_compat::is_class_b_off()
}

pub fn input_after_restart(
    db: &DeskDb,
    session_id: &str,
    data_dir: &Path,
    last_message: ResumeInput,
    text_of: fn(&Value) -> Option<String>,
) -> Result<(ResumeInput, RecoverySource), DbError> {
    if !enabled() || !db.session_cut_by_restart(session_id)? {
        return Ok((last_message, RecoverySource::Unchanged));
    }
    let sender = last_message.2;
    let mut messages = db.list_items(session_id)?;
    messages.retain(|rec| rec.item["kind"] == "user_message");
    let received_last = messages.iter().map(|rec| rec.created_at.clone()).max();
    let dropped = db.turns_dropped_while_waiting(session_id)?;
    let leftovers = db.archived_leftover_turn_ids(session_id)?;
    messages.retain(|rec| !dropped.contains(&rec.turn_id) && !leftovers.contains(&rec.turn_id));
    let Some((asked, text)) = last_request(&messages, text_of) else {
        return Ok((
            (NOTICE.to_string(), Vec::new(), sender),
            RecoverySource::Turn(None),
        ));
    };
    let asked_by = crate::policy_shadow::message_sender_db(
        db,
        session_id,
        &asked.turn_id,
        received_last.as_ref() == Some(&asked.created_at),
    );
    let attachments =
        rehydrate_saved_attachments_from_body_checked(&asked.item, data_dir, Some(db)).map_err(
            |err| DbError::Conflict {
                code: err.code,
                message: err.message,
            },
        )?;
    Ok((
        (
            format!("{NOTICE}\n\nLast request:\n{text}"),
            attachments,
            crate::policy_shadow::narrow_turn_provenance(sender, asked_by),
        ),
        RecoverySource::Turn(Some(asked.turn_id.clone())),
    ))
}

fn last_request(
    messages: &[ItemRecord],
    text_of: fn(&Value) -> Option<String>,
) -> Option<(&ItemRecord, String)> {
    messages
        .iter()
        .rev()
        .filter(|rec| rec.item["status"] != "cancelled")
        .filter_map(|rec| text_of(&rec.item).map(|text| (rec, text)))
        .find(|(_, text)| text != crate::limit_resume::RESUME_PROMPT)
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use af_desk_db::DeskDb;
    use af_desk_db::models::ItemRecord;
    use af_desk_db::write_sessions::{TurnOrigin, repair_orphaned_running_turns_on_conn};
    use serde_json::{Value, json};

    use crate::limit_resume::RESUME_PROMPT;
    use crate::policy_shadow::TurnProvenance;

    fn text_of(item: &Value) -> Option<String> {
        item["input"]["text"].as_str().map(str::to_string)
    }

    fn message(text: &str, status: &str) -> ItemRecord {
        ItemRecord {
            session_id: "session".to_string(),
            thread_id: "thread".to_string(),
            turn_id: text.to_string(),
            position: 0,
            item: json!({"kind": "user_message", "status": status, "input": {"text": text}}),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn picked(messages: &[ItemRecord]) -> Option<String> {
        super::last_request(messages, text_of).map(|(_, text)| text)
    }

    #[test]
    fn the_last_request_is_the_latest_accepted_message_whoever_sent_it() {
        let person = message("fix it", "completed");
        let handed_over = message("check the deploy", "completed");
        let removed = message("never mind", "cancelled");
        let limit = message(RESUME_PROMPT, "completed");

        assert_eq!(
            picked(&[person, handed_over, removed, limit.clone()]).as_deref(),
            Some("check the deploy")
        );
        assert_eq!(picked(&[limit]), None);
    }

    fn chat() -> (DeskDb, String) {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        let (session, _) = db
            .create_session(
                &json!({"provider": "codex", "cwd": "/tmp/ws"}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        (db, session.id)
    }

    fn send(db: &DeskDb, sid: &str, text: &str, origin: TurnOrigin) -> Value {
        db.append_session_turn_message(sid, "messages", &json!({"text": text}), origin)
            .expect("send")
    }

    fn restart(db: &DeskDb) {
        db.with_conn(repair_orphaned_running_turns_on_conn)
            .expect("restart");
    }

    fn start(db: &DeskDb, sid: &str, turn: &Value) {
        let field = |name: &str| turn[name].as_str().expect("queued turn");
        assert_eq!(
            db.start_queued_session_turn_checked(
                (sid, field("threadId"), field("turnId")),
                false,
                &std::collections::HashSet::new(),
                false,
                None,
            )
            .expect("start")
            .0,
            af_desk_db::PreStartTurnOutcome::Ready
        );
    }

    fn ask(db: &DeskDb, sid: &str, asked_by: TurnProvenance) {
        let turn = send(db, sid, "fix it", TurnOrigin::Owner);
        let turn_id = turn["turnId"].as_str().expect("turn id");
        crate::policy_shadow::remember_turn_sender_db(db, sid, turn_id, asked_by);
    }

    fn resumed(db: &DeskDb, sid: &str, text: &str, sent_by: TurnProvenance) -> super::ResumeInput {
        let last = (text.to_string(), Vec::new(), sent_by);
        super::input_after_restart(db, sid, Path::new("/nonexistent"), last, text_of)
            .expect("resume input")
            .0
    }

    #[test]
    fn a_skipped_message_never_widens_who_the_resume_runs_as() {
        let broad = TurnProvenance::for_actor("desktop_owner:test");
        let narrow = TurnProvenance::narrowest();

        for (asked_by, other) in [(broad, narrow), (narrow, broad)] {
            let (db, sid) = chat();
            ask(&db, &sid, asked_by);
            restart(&db);
            send(&db, &sid, RESUME_PROMPT, TurnOrigin::Host);
            restart(&db);
            let (prompt, _, sender) = resumed(&db, &sid, RESUME_PROMPT, other);
            assert!(prompt.ends_with("Last request:\nfix it"), "{prompt}");
            assert_eq!(sender, narrow);

            let (db, sid) = chat();
            ask(&db, &sid, asked_by);
            send(&db, &sid, "from the manager", TurnOrigin::Host);
            restart(&db);
            db.append_session_turn_message(&sid, "interrupt", &json!({}), TurnOrigin::Owner)
                .expect("stop");
            let (prompt, _, sender) = resumed(&db, &sid, "from the manager", other);
            assert!(prompt.ends_with("Last request:\nfix it"), "{prompt}");
            assert_eq!(sender, narrow);

            let resume = db.resume_session_recovery(&sid).expect("resume");
            start(&db, &sid, &resume);
            restart(&db);
            let (prompt, ..) = resumed(&db, &sid, "from the manager", other);
            assert!(prompt.ends_with("Last request:\nfix it"), "{prompt}");
        }

        let (db, sid) = chat();
        ask(&db, &sid, broad);
        let waiting = send(&db, &sid, "from the manager", TurnOrigin::Host);
        restart(&db);
        start(&db, &sid, &waiting);
        restart(&db);
        let (prompt, ..) = resumed(&db, &sid, "from the manager", broad);
        assert!(
            prompt.ends_with("Last request:\nfrom the manager"),
            "{prompt}"
        );
    }
}
