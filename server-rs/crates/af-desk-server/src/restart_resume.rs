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
    let sent = || {
        messages
            .iter()
            .rev()
            .filter(|rec| rec.item["status"] != "cancelled")
            .filter_map(|rec| text_of(&rec.item).map(|text| (rec, text)))
    };
    sent()
        .find(|(rec, _)| rec.item["input"]["origin"] == "owner")
        .or_else(|| sent().find(|(_, text)| text != crate::limit_resume::RESUME_PROMPT))
}

#[cfg(test)]
mod tests {
    use af_desk_db::models::ItemRecord;
    use serde_json::json;

    fn message(text: &str, origin: &str) -> ItemRecord {
        ItemRecord {
            session_id: "session".to_string(),
            thread_id: "thread".to_string(),
            turn_id: text.to_string(),
            position: 0,
            item: json!({"kind": "user_message", "status": "completed",
                "input": {"text": text, "origin": origin}}),
            created_at: String::new(),
            updated_at: String::new(),
        }
    }

    fn picked(messages: &[ItemRecord]) -> Option<String> {
        super::last_request(messages, |item| {
            item["input"]["text"].as_str().map(str::to_string)
        })
        .map(|(_, text)| text)
    }

    #[test]
    fn the_last_request_is_what_a_person_wrote() {
        let limit = message(crate::limit_resume::RESUME_PROMPT, "host");
        let automation = message("nightly check", "host");

        assert_eq!(
            picked(&[
                message("fix it", "owner"),
                automation.clone(),
                limit.clone()
            ])
            .as_deref(),
            Some("fix it")
        );
        assert_eq!(
            picked(&[automation, limit.clone()]).as_deref(),
            Some("nightly check")
        );
        assert_eq!(picked(&[limit]), None);
    }
}
