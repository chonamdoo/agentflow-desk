use std::path::Path;

use af_desk_db::models::ItemRecord;
use af_desk_db::{DbError, DeskDb, SessionRecord};
use serde_json::Value;

use crate::chat_attachments::{SavedChatAttachment, rehydrate_saved_attachments_from_body_checked};
use crate::policy_shadow::TurnProvenance;

const NOTICE: &str = "The server stopped before the previous turn finished. Some of the work may already be done. Check the files and current state first, then continue without repeating completed work.";

const AUTOMATIC_NOTICE: &str = "This is an automatic notice from the server. It is not a message, an answer, or an approval from the user. Approvals given before the server stopped no longer apply.";
const INTERRUPTED_STEPS: &str = "These steps were interrupted. Check whether each one finished. If you cannot tell, do not run it again and tell the user:";
const INTERRUPTED_HELPERS: &str =
    "These helpers were interrupted. Start one again only if its work is still needed:";
const FINISHED_HELPERS: &str =
    "These helpers already finished. Use their results and do not repeat their work:";
const MAX_NOTICE_CHARS: usize = 8_000;
const MORE_CHARS: usize = 40;
const MAX_LISTED_CHARS: usize = 240;

pub type ResumeInput = (String, Vec<SavedChatAttachment>, TurnProvenance);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecoverySource {
    Unchanged,
    Turn(Option<String>),
}

pub fn enabled() -> bool {
    !crate::mcp_schema_compat::is_class_b_disabled()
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
    let messages = accepted_messages(db, session_id, db.list_items(session_id)?)?;
    let Some(asked) = messages.last_request(text_of) else {
        return Ok((
            (NOTICE.to_string(), Vec::new(), sender),
            RecoverySource::Turn(None),
        ));
    };
    Ok((
        (
            format!("{NOTICE}\n\nLast request:\n{}", asked.text),
            asked.attachments(db, data_dir)?,
            crate::policy_shadow::narrow_turn_provenance(sender, asked.sender(db, session_id)),
        ),
        RecoverySource::Turn(Some(asked.record.turn_id.clone())),
    ))
}

pub fn automatic_input(
    db: &DeskDb,
    session: &SessionRecord,
    data_dir: &Path,
    sender: TurnProvenance,
    text_of: fn(&Value) -> Option<String>,
) -> Result<(ResumeInput, RecoverySource), DbError> {
    let items = db.list_items(&session.id)?;
    let messages = accepted_messages(db, &session.id, items.clone())?;
    let asked = messages.last_request(text_of);
    let asked_at = asked.as_ref().map_or(0, |asked| asked.record.position);
    let done_since: Vec<&Value> = items
        .iter()
        .filter(|rec| rec.position > asked_at)
        .map(|rec| &rec.item)
        .filter(|item| !matches!(item["kind"].as_str(), Some("user_message" | "notice")))
        .collect();
    let notice = notice_with_lists(&done_since);
    let Some(asked) = asked else {
        return Ok(((notice, Vec::new(), sender), RecoverySource::Turn(None)));
    };
    let sender =
        crate::policy_shadow::narrow_turn_provenance(sender, asked.sender(db, &session.id));
    let cli_keeps_the_chat = session
        .resume_token
        .as_deref()
        .is_some_and(|token| !token.trim().is_empty());
    if cli_keeps_the_chat && !done_since.is_empty() {
        return Ok(((notice, Vec::new(), sender), RecoverySource::Turn(None)));
    }
    Ok((
        (
            format!("{notice}\n\nLast request:\n{}", asked.text),
            asked.attachments(db, data_dir)?,
            sender,
        ),
        RecoverySource::Turn(Some(asked.record.turn_id.clone())),
    ))
}

fn notice_with_lists(done_since: &[&Value]) -> String {
    let mut lines = Vec::new();
    for (title, kind, was_finished) in [
        (FINISHED_HELPERS, "subagent", true),
        (INTERRUPTED_HELPERS, "subagent", false),
        (INTERRUPTED_STEPS, "tool_call", false),
    ] {
        let listed = done_since
            .iter()
            .filter(|item| item["kind"] == kind && is_listed(item, was_finished))
            .enumerate()
            .map(|(nth, item)| match nth {
                0 => format!("\n\n{title}\n- {}", describe(item)),
                _ => format!("\n- {}", describe(item)),
            });
        lines.extend(listed);
    }
    let mut notice = format!("{AUTOMATIC_NOTICE}\n\n{NOTICE}");
    let mut left = MAX_NOTICE_CHARS - MORE_CHARS - notice.chars().count();
    for (written, line) in lines.iter().enumerate() {
        let Some(rest) = left.checked_sub(line.chars().count()) else {
            notice.push_str(&format!("\n- and {} more", lines.len() - written));
            break;
        };
        left = rest;
        notice.push_str(line);
    }
    notice
}

fn is_listed(item: &Value, was_finished: bool) -> bool {
    let status = item["status"].as_str().unwrap_or_default();
    if was_finished {
        status == "completed"
    } else {
        matches!(status, "cancelled" | "in_progress")
    }
}

fn describe(item: &Value) -> String {
    let text = |key: &str| {
        item[key]
            .as_str()
            .map(str::trim)
            .filter(|text| !text.is_empty())
    };
    let name = text("command")
        .or_else(|| text("title"))
        .or_else(|| text("toolName"))
        .or_else(|| text("name"))
        .unwrap_or("unnamed");
    let line = match text("summary") {
        Some(summary) => format!("{name}: {summary}"),
        None => name.to_string(),
    };
    let line = line.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() <= MAX_LISTED_CHARS {
        return line;
    }
    let kept: String = line.chars().take(MAX_LISTED_CHARS).collect();
    format!("{kept}…")
}

struct AcceptedMessages {
    messages: Vec<ItemRecord>,
    received_last: Option<String>,
}

struct LastRequest<'a> {
    record: &'a ItemRecord,
    text: String,
    received_last: bool,
}

fn accepted_messages(
    db: &DeskDb,
    session_id: &str,
    mut messages: Vec<ItemRecord>,
) -> Result<AcceptedMessages, DbError> {
    messages.retain(|rec| rec.item["kind"] == "user_message");
    let received_last = messages.iter().map(|rec| rec.created_at.clone()).max();
    let dropped = db.turns_dropped_while_waiting(session_id)?;
    let leftovers = db.archived_leftover_turn_ids(session_id)?;
    let waiting = db.list_non_held_queued_turn_ids(session_id)?;
    messages.retain(|rec| {
        !dropped.contains(&rec.turn_id)
            && !leftovers.contains(&rec.turn_id)
            && !waiting.contains(&rec.turn_id)
    });
    Ok(AcceptedMessages {
        messages,
        received_last,
    })
}

impl AcceptedMessages {
    fn last_request(&self, text_of: fn(&Value) -> Option<String>) -> Option<LastRequest<'_>> {
        last_request(&self.messages, text_of).map(|(record, text)| LastRequest {
            received_last: self.received_last.as_ref() == Some(&record.created_at),
            record,
            text,
        })
    }
}

impl LastRequest<'_> {
    fn sender(&self, db: &DeskDb, session_id: &str) -> TurnProvenance {
        crate::policy_shadow::message_sender_db(
            db,
            session_id,
            &self.record.turn_id,
            self.received_last,
        )
    }

    fn attachments(
        &self,
        db: &DeskDb,
        data_dir: &Path,
    ) -> Result<Vec<SavedChatAttachment>, DbError> {
        rehydrate_saved_attachments_from_body_checked(&self.record.item, data_dir, Some(db))
            .map_err(|err| DbError::Conflict {
                code: err.code,
                message: err.message,
            })
    }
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
