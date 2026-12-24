use std::path::Path;

use af_desk_db::models::ItemRecord;
use af_desk_db::{DbError, DeskDb};
use serde_json::Value;

use crate::chat_attachments::{SavedChatAttachment, rehydrate_saved_attachments_from_body};
use crate::policy_shadow::TurnProvenance;

const NOTICE: &str = "The server stopped before the previous turn finished. Some of the work may already be done. Check the files and current state first, then continue without repeating completed work.";

pub(crate) type ResumeInput = (String, Vec<SavedChatAttachment>, TurnProvenance);

pub(crate) fn enabled() -> bool {
    !crate::mcp_schema_compat::is_class_b_off()
}

pub(crate) fn input_after_restart(
    db: &DeskDb,
    session_id: &str,
    data_dir: &Path,
    last_message: ResumeInput,
    text_of: fn(&Value) -> Option<String>,
) -> Result<ResumeInput, DbError> {
    if !enabled() || !db.session_cut_by_restart(session_id)? {
        return Ok(last_message);
    }
    let sender = last_message.2;
    let mut messages = db.list_items(session_id)?;
    messages.retain(|rec| rec.item["kind"] == "user_message");
    let Some((asked, text)) = last_request(&messages, text_of) else {
        return Ok((NOTICE.to_string(), Vec::new(), sender));
    };
    let received_last = messages.iter().map(|rec| &rec.created_at).max();
    let asked_by = crate::policy_shadow::message_sender_db(
        db,
        session_id,
        &asked.turn_id,
        received_last == Some(&asked.created_at),
    );
    Ok((
        format!("{NOTICE}\n\nLast request:\n{text}"),
        rehydrate_saved_attachments_from_body(&asked.item, data_dir, Some(db)),
        crate::policy_shadow::narrow_turn_provenance(sender, asked_by),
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

    fn cut_after_a_limit_retry(asked_by: TurnProvenance) -> (DeskDb, String) {
        let db =
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db");
        let (session, _) = db
            .create_session(
                &json!({"provider": "codex", "cwd": "/tmp/ws"}),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        for (text, origin) in [
            ("fix it", TurnOrigin::Owner),
            (RESUME_PROMPT, TurnOrigin::Host),
        ] {
            let turn = db
                .append_session_turn_message(
                    &session.id,
                    "messages",
                    &json!({"text": text}),
                    origin,
                )
                .expect("send");
            if origin == TurnOrigin::Owner {
                crate::policy_shadow::remember_turn_sender_db(
                    &db,
                    &session.id,
                    turn["turnId"].as_str().expect("turn id"),
                    asked_by,
                );
            }
            db.with_conn(repair_orphaned_running_turns_on_conn)
                .expect("restart");
        }
        (db, session.id)
    }

    #[test]
    fn skipping_the_retry_notice_never_widens_who_the_resume_runs_as() {
        let broad = TurnProvenance::for_actor("desktop_owner:test");
        let narrow = TurnProvenance::narrowest();

        for (asked_by, retried_by) in [(broad, narrow), (narrow, broad)] {
            let (db, sid) = cut_after_a_limit_retry(asked_by);
            let retry = (RESUME_PROMPT.to_string(), Vec::new(), retried_by);
            let (prompt, _, sender) =
                super::input_after_restart(&db, &sid, Path::new("/nonexistent"), retry, text_of)
                    .expect("resume input");

            assert!(prompt.ends_with("Last request:\nfix it"), "{prompt}");
            assert_eq!(sender, narrow);
        }
    }
}
