use std::collections::HashMap;
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_db::conversation_quotes::ConversationMessage;

use crate::mcp_schema_compat::is_class_b_disabled;

pub const UNSHIP_TRIGGER: &str = "Remove conversation_grounding.rs and its export in lib.rs, the conversation_ref branch of FileLineGrounder::check and the conversation scope arguments of the session, bot and room grounding call sites in decision_grounding.rs, session_genui.rs, session_runner.rs, bot_genui_skills.rs and room_runner.rs, the conversation_ref normalization branch, the messageId and quote allowed keys, the quote helpers and the MCP schema entries in decision_evidence.rs, and the conv: branches in triangulation.rs, when quote_not_found plus conversation_ref evidence stay under 1% of decision card evidence over three months of measurements. After removal conversation_ref must behave as with Class B off: every conversation_ref evidence item is dropped as invalid_evidence, never kept unverified.";

#[cfg(not(any(test, feature = "test-support")))]
const CODE_QUOTE_NOT_FOUND: &str = "quote_not_found";
#[cfg(any(test, feature = "test-support"))]
pub const CODE_QUOTE_NOT_FOUND: &str = "quote_not_found";
pub(crate) const CODE_INVALID_EVIDENCE: &str = "invalid_evidence";
const MAX_CONVERSATION_REF_CHECKS_PER_CALL: usize = 64;

#[derive(Clone)]
enum ScopeKind {
    Session(String),
    Bot {
        bot_id: String,
        conversation_id: Option<String>,
    },
    Room(String),
}

#[derive(Clone)]
pub struct ConversationScope {
    db: Arc<DeskDb>,
    kind: ScopeKind,
}

impl ConversationScope {
    pub fn session(db: Arc<DeskDb>, session_id: &str) -> Self {
        Self {
            db,
            kind: ScopeKind::Session(session_id.to_string()),
        }
    }

    pub fn bot(db: Arc<DeskDb>, bot_id: &str, conversation_id: Option<&str>) -> Self {
        Self {
            db,
            kind: ScopeKind::Bot {
                bot_id: bot_id.to_string(),
                conversation_id: conversation_id
                    .filter(|id| !id.trim().is_empty())
                    .map(ToString::to_string),
            },
        }
    }

    pub fn room(db: Arc<DeskDb>, room_id: &str) -> Self {
        Self {
            db,
            kind: ScopeKind::Room(room_id.to_string()),
        }
    }

    fn read_corpus(&self) -> Option<Vec<ConversationMessage>> {
        match &self.kind {
            ScopeKind::Session(id) => self.db.session_owner_messages(id).ok(),
            ScopeKind::Bot {
                bot_id,
                conversation_id: Some(conversation_id),
            } => self
                .db
                .bot_conversation_user_messages(bot_id, conversation_id)
                .ok(),
            ScopeKind::Bot {
                conversation_id: None,
                ..
            } => None,
            ScopeKind::Room(id) => self.db.room_owner_messages(id).ok(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefVerdict {
    Verified { message_id: String },
    Rejected(&'static str),
}

struct IndexedMessage {
    message_id: String,
    folded: String,
}

fn fold_whitespace(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub struct ConversationRefVerifier {
    scope: Option<ConversationScope>,
    class_b_off: bool,
    corpus: Option<Option<Vec<IndexedMessage>>>,
    verdicts: HashMap<(Option<String>, String), RefVerdict>,
}

impl ConversationRefVerifier {
    pub fn unscoped() -> Self {
        Self::with_class_b(None, is_class_b_disabled())
    }

    pub fn new(scope: ConversationScope) -> Self {
        Self::with_class_b(Some(scope), is_class_b_disabled())
    }

    pub fn with_class_b(scope: Option<ConversationScope>, class_b_off: bool) -> Self {
        Self {
            scope,
            class_b_off,
            corpus: None,
            verdicts: HashMap::new(),
        }
    }

    pub fn verify(&mut self, message_id: Option<&str>, quote: &str) -> RefVerdict {
        if self.class_b_off {
            return RefVerdict::Rejected(CODE_INVALID_EVIDENCE);
        }
        if quote.is_empty() {
            return RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND);
        }
        let key = (message_id.map(ToString::to_string), quote.to_string());
        if let Some(known) = self.verdicts.get(&key) {
            return known.clone();
        }
        if self.verdicts.len() >= MAX_CONVERSATION_REF_CHECKS_PER_CALL {
            return RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND);
        }
        let verdict = self.lookup(message_id, quote);
        self.verdicts.insert(key, verdict.clone());
        verdict
    }

    fn lookup(&mut self, message_id: Option<&str>, quote: &str) -> RefVerdict {
        let scope = self.scope.as_ref();
        let corpus = self.corpus.get_or_insert_with(|| {
            scope.and_then(ConversationScope::read_corpus).map(|rows| {
                rows.into_iter()
                    .map(|row| IndexedMessage {
                        message_id: row.message_id,
                        folded: fold_whitespace(&row.text),
                    })
                    .collect()
            })
        });
        let Some(messages) = corpus.as_deref() else {
            return RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND);
        };
        let hit = match message_id {
            Some(id) => messages
                .iter()
                .find(|m| m.message_id == id)
                .filter(|m| m.folded.contains(quote)),
            None => messages.iter().find(|m| m.folded.contains(quote)),
        };
        match hit {
            Some(found) => RefVerdict::Verified {
                message_id: found.message_id.clone(),
            },
            None => RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND),
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub mod test_helpers {
    use std::path::Path;
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use af_desk_db::rusqlite::params;
    use serde_json::{Value, json};

    pub fn open_db_with_migrations(migrations_dir: &Path) -> Arc<DeskDb> {
        Arc::new(DeskDb::open_in_memory(Some(migrations_dir)).expect("open db"))
    }

    pub fn insert_session_item(
        db: &DeskDb,
        id: &str,
        position: i64,
        kind: &str,
        text: &str,
        owner: bool,
    ) {
        let input = if owner {
            json!({ "text": text, "origin": "owner" })
        } else {
            json!({ "text": text })
        };
        let data = json!({ "id": id, "kind": kind, "input": input }).to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 VALUES ('s1', ?1, 't', 'x', ?2, ?3, 'completed', ?4, '1', '1')",
                params![id, position, kind, data],
            )?;
            Ok(())
        })
        .expect("insert item");
    }

    pub fn seed_bot_conversations(db: &DeskDb) {
        db.create_bot(&json!({
            "botId": "b1", "slug": "b1", "displayName": "Q", "kind": "specialist",
            "role": "ops", "autonomyLevel": 2
        }))
        .expect("bot");
        db.with_conn(|conn| {
            for conv in ["c1", "c2"] {
                conn.execute(
                    "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at)
                     VALUES (?1, 'b1', 't', 1, 1)",
                    params![conv],
                )?;
            }
            Ok(())
        })
        .expect("conversations");
    }

    pub fn insert_bot_message(db: &DeskDb, seq: i64, row: &Value, text: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_chat_messages
                    (message_id, conversation_id, bot_id, seq, role, content, linked_approval_id, linked_run_id, created_at)
                 VALUES (?1, ?2, 'b1', ?3, ?4, ?5, ?6, ?7, 1)",
                params![
                    row["id"].as_str().expect("id"),
                    row["conversationId"].as_str().unwrap_or("c1"),
                    seq,
                    row["role"].as_str().expect("role"),
                    text,
                    row["linkedApprovalId"].as_str(),
                    row["linkedRunId"].as_str()
                ],
            )?;
            Ok(())
        })
        .expect("bot message");
    }
}

#[cfg(test)]
mod tests {
    use super::test_helpers::{
        insert_bot_message, insert_session_item, open_db_with_migrations, seed_bot_conversations,
    };
    use super::*;
    use crate::mcp_schema_compat::is_class_b_disabled_values;
    use serde_json::json;

    fn open_db() -> Arc<DeskDb> {
        open_db_with_migrations(&af_desk_db::test_support::migrations_dir())
    }

    #[test]
    fn t_ref_limits_cap_distinct_pairs_per_call_and_count_repeats_once() {
        let db = open_db();
        let quotes: Vec<String> = (0..=MAX_CONVERSATION_REF_CHECKS_PER_CALL)
            .map(|i| format!("limit quote number {i:03}"))
            .collect();
        insert_session_item(&db, "old", 1, "user_message", &quotes.join(" / "), true);
        let filler = "x".repeat(5000);
        for i in 0..199 {
            insert_session_item(&db, &format!("f{i}"), 2 + i, "user_message", &filler, true);
        }
        let mut verifier = ConversationRefVerifier::with_class_b(
            Some(ConversationScope::session(Arc::clone(&db), "s1")),
            false,
        );
        for quote in &quotes[..MAX_CONVERSATION_REF_CHECKS_PER_CALL] {
            assert_eq!(
                verifier.verify(None, quote),
                RefVerdict::Verified {
                    message_id: "old".into()
                },
                "{quote}"
            );
        }
        assert_eq!(
            verifier.verify(None, &quotes[0]),
            RefVerdict::Verified {
                message_id: "old".into()
            },
            "a repeated pair is answered without using a new slot"
        );
        assert_eq!(
            verifier.verify(None, &quotes[MAX_CONVERSATION_REF_CHECKS_PER_CALL]),
            RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND),
            "the 65th distinct pair is closed even though the quote is in the corpus"
        );
        let mut fresh = ConversationRefVerifier::with_class_b(
            Some(ConversationScope::session(db, "s1")),
            false,
        );
        assert_eq!(
            fresh.verify(None, &quotes[MAX_CONVERSATION_REF_CHECKS_PER_CALL]),
            RefVerdict::Verified {
                message_id: "old".into()
            },
            "the budget is per call"
        );
    }

    #[test]
    fn t_ref_failclosed_for_unreadable_db_missing_scope_and_missing_conversation() {
        let unmigrated = Arc::new(DeskDb::open_in_memory(None).expect("bare db"));
        let mut broken = ConversationRefVerifier::with_class_b(
            Some(ConversationScope::session(unmigrated, "s1")),
            false,
        );
        assert_eq!(
            broken.verify(None, "some owner sentence"),
            RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND)
        );
        let mut unscoped = ConversationRefVerifier::with_class_b(None, false);
        assert_eq!(
            unscoped.verify(None, "some owner sentence"),
            RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND)
        );
        let db = open_db();
        seed_bot_conversations(&db);
        insert_bot_message(
            &db,
            1,
            &json!({"id": "m1", "role": "user"}),
            "some owner sentence",
        );
        let mut no_conversation = ConversationRefVerifier::with_class_b(
            Some(ConversationScope::bot(Arc::clone(&db), "b1", Some("  "))),
            false,
        );
        assert_eq!(
            no_conversation.verify(None, "some owner sentence"),
            RefVerdict::Rejected(CODE_QUOTE_NOT_FOUND)
        );
        let mut padded = ConversationRefVerifier::with_class_b(
            Some(ConversationScope::bot(db, "b1", Some(" c1 "))),
            false,
        );
        assert_eq!(
            padded.verify(None, "some owner sentence"),
            RefVerdict::Verified {
                message_id: "m1".into()
            },
            "a padded conversation id is trimmed to match storage"
        );
    }

    #[test]
    fn t_ref_classb_injected_values_decide_between_drop_and_verification() {
        let db = open_db();
        insert_session_item(&db, "u1", 1, "user_message", "owner sentence here", true);
        let scope = || Some(ConversationScope::session(Arc::clone(&db), "s1"));
        for (afdesk, legacy) in [(Some("1"), None), (None, Some("1"))] {
            let mut off = ConversationRefVerifier::with_class_b(
                scope(),
                is_class_b_disabled_values(afdesk, legacy),
            );
            assert_eq!(
                off.verify(None, "owner sentence"),
                RefVerdict::Rejected(CODE_INVALID_EVIDENCE)
            );
        }
        let mut on = ConversationRefVerifier::with_class_b(
            scope(),
            is_class_b_disabled_values(Some("0"), None),
        );
        assert_eq!(
            on.verify(None, "owner sentence"),
            RefVerdict::Verified {
                message_id: "u1".into()
            }
        );
        assert!(!UNSHIP_TRIGGER.is_empty());
    }
}
