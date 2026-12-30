#[cfg(any(test, feature = "test-support"))]
use rusqlite::OptionalExtension;
use rusqlite::{Connection, Params, params};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::get_bot_on_conn;

pub const MAX_CONVERSATION_SCAN_MESSAGES: usize = 200;
pub const MAX_CONVERSATION_SCAN_BYTES: usize = 1024 * 1024;

pub const SESSION_OWNER_MESSAGES_SQL: &str = "SELECT id,
            json_extract(data, '$.input.text'),
            length(CAST(json_extract(data, '$.input.text') AS BLOB))
     FROM items
     WHERE session_id = ?1
       AND kind = 'user_message'
       AND json_extract(data, '$.input.origin') = 'owner'
       AND json_type(data, '$.input.text') = 'text'
     ORDER BY position DESC";

pub const BOT_USER_MESSAGES_SQL: &str = "SELECT message_id, content, length(CAST(content AS BLOB))
     FROM bot_chat_messages
     WHERE bot_id = ?1
       AND conversation_id = ?2
       AND role = 'user'
       AND linked_approval_id IS NULL
       AND linked_run_id IS NULL
     ORDER BY seq DESC";

pub const ROOM_OWNER_MESSAGES_SQL: &str =
    "SELECT msg_id, body_text, length(CAST(body_text AS BLOB))
     FROM p4_room_messages
     WHERE room_id = ?1
       AND origin_class = 'owner'
       AND taint = 0
     ORDER BY seq_order DESC";

pub const SESSION_ITEM_BEFORE_SQL: &str = "SELECT id, position, data FROM items
     WHERE session_id = ?1 AND position < ?2
     ORDER BY position DESC
     LIMIT 1";

#[derive(Debug, Clone, PartialEq)]
pub struct PrecedingSessionItem {
    pub item_id: String,
    pub position: i64,
    pub item: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConversationMessage {
    pub message_id: String,
    pub text: String,
}

#[derive(Debug, Default)]
pub struct ConversationWindow {
    pub messages: Vec<ConversationMessage>,
    pub omitted: bool,
}

fn collect_newest_first<P: Params>(
    conn: &Connection,
    sql: &str,
    args: P,
    limit: usize,
) -> Result<ConversationWindow, DbError> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query(args)?;
    let mut window = ConversationWindow::default();
    let mut remaining = MAX_CONVERSATION_SCAN_BYTES;
    while let Some(row) = rows.next()? {
        if window.messages.len() >= limit.min(MAX_CONVERSATION_SCAN_MESSAGES) {
            window.omitted = true;
            break;
        }
        let byte_len = usize::try_from(row.get::<_, i64>(2)?).unwrap_or(usize::MAX);
        if byte_len > remaining {
            window.omitted = true;
            break;
        }
        let text: String = row.get(1)?;
        remaining -= byte_len;
        window.messages.push(ConversationMessage {
            message_id: row.get(0)?,
            text,
        });
    }
    Ok(window)
}

fn purge_queued(conn: &Connection, kind: &str, owner_id: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = ?1 AND owner_id = ?2)",
        params![kind, owner_id],
        |r| r.get(0),
    )?)
}

impl DeskDb {
    pub fn session_owner_messages(
        &self,
        session_id: &str,
    ) -> Result<Vec<ConversationMessage>, DbError> {
        self.recent_session_owner_messages(session_id, MAX_CONVERSATION_SCAN_MESSAGES)
            .map(|window| window.messages)
    }

    pub fn recent_session_owner_messages(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<ConversationWindow, DbError> {
        self.with_conn(|conn| {
            if purge_queued(conn, "session", session_id)? {
                return Ok(ConversationWindow::default());
            }
            collect_newest_first(conn, SESSION_OWNER_MESSAGES_SQL, params![session_id], limit)
        })
    }

    pub fn bot_conversation_user_messages(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<Vec<ConversationMessage>, DbError> {
        let conversation_id = conversation_id.trim();
        self.with_conn(|conn| {
            let canonical = match get_bot_on_conn(conn, bot_id) {
                Ok(bot) => bot["botId"].as_str().unwrap_or(bot_id).to_string(),
                Err(DbError::NotFound { .. }) => return Ok(Vec::new()),
                Err(e) => return Err(e),
            };
            let active: bool = conn.query_row(
                "SELECT EXISTS(
                     SELECT 1 FROM bot_conversations
                     WHERE conversation_id = ?1 AND bot_id = ?2 AND archived_at IS NULL
                 )",
                params![conversation_id, canonical],
                |r| r.get(0),
            )?;
            if !active || purge_queued(conn, "bot_conversation", conversation_id)? {
                return Ok(Vec::new());
            }
            collect_newest_first(
                conn,
                BOT_USER_MESSAGES_SQL,
                params![canonical, conversation_id],
                MAX_CONVERSATION_SCAN_MESSAGES,
            )
            .map(|window| window.messages)
        })
    }

    pub fn room_owner_messages(&self, room_id: &str) -> Result<Vec<ConversationMessage>, DbError> {
        self.with_conn(|conn| {
            let active: bool = conn.query_row(
                "SELECT EXISTS(
                     SELECT 1 FROM p4_rooms WHERE room_id = ?1 AND state != 'ARCHIVED'
                 )",
                params![room_id],
                |r| r.get(0),
            )?;
            if !active || purge_queued(conn, "room", room_id)? {
                return Ok(Vec::new());
            }
            collect_newest_first(
                conn,
                ROOM_OWNER_MESSAGES_SQL,
                params![room_id],
                MAX_CONVERSATION_SCAN_MESSAGES,
            )
            .map(|window| window.messages)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn session_item_before(
        &self,
        session_id: &str,
        position: i64,
    ) -> Result<Option<PrecedingSessionItem>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    SESSION_ITEM_BEFORE_SQL,
                    params![session_id, position],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?;
            row.map(|(item_id, position, raw)| {
                Ok::<_, DbError>(PrecedingSessionItem {
                    item_id,
                    position,
                    item: serde_json::from_str(&raw)?,
                })
            })
            .transpose()
        })
    }
}
