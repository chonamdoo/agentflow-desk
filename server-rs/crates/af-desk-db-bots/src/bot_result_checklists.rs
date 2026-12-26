use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::BotsDb;
use crate::read_bots::get_bot_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::{now_iso, with_write_tx};

pub const MAX_CHECKLIST_ID_LEN: usize = 128;
pub const MAX_CHECKLIST_ITEMS_PER_BLOCK: i64 = 100;
pub const ERR_INVALID_CHECKLIST_INPUT: &str = "invalid_checklist_input";
pub const ERR_CHECKLIST_CONVERSATION_MISMATCH: &str = "checklist_conversation_mismatch";
pub const ERR_CHECKLIST_APPROVAL_BLOCK_CONFLICT: &str = "checklist_approval_block_conflict";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotResultChecklistItemRecord {
    pub item_id: String,
    pub checked: bool,
    pub updated_at: String,
    #[serde(skip_serializing, default)]
    pub updated_by_actor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotResultChecklistResponse {
    pub bot_id: String,
    pub block_id: String,
    pub conversation_id: Option<String>,
    pub items: Vec<BotResultChecklistItemRecord>,
    pub is_run_done_truth: bool,
    pub creates_approval: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct UpsertBotResultChecklistItemInput<'a> {
    pub bot_id: &'a str,
    pub block_id: &'a str,
    pub item_id: &'a str,
    pub checked: bool,
    pub conversation_id: Option<&'a str>,
    pub actor: &'a str,
}

pub fn is_valid_checklist_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= MAX_CHECKLIST_ID_LEN
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn invalid_checklist_input(message: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code: ERR_INVALID_CHECKLIST_INPUT,
        message: message.into(),
    }
}

fn conversation_mismatch(message: impl Into<String>) -> DbError {
    DbError::Conflict {
        code: ERR_CHECKLIST_CONVERSATION_MISMATCH,
        message: message.into(),
    }
}

fn approval_block_conflict(message: impl Into<String>) -> DbError {
    DbError::Conflict {
        code: ERR_CHECKLIST_APPROVAL_BLOCK_CONFLICT,
        message: message.into(),
    }
}

fn is_approval_action_name(raw: &str) -> bool {
    let lower = raw.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "approve" | "deny" | "reject" | "execute_approval" | "submit_approval" | "approve_action"
    )
}

fn json_value_contains_approval_marker(val: &Value, depth: usize) -> bool {
    if depth > 12 {
        return false;
    }
    match val {
        Value::Object(map) => {
            if map
                .get("approvalId")
                .or_else(|| map.get("approval_id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            {
                return true;
            }
            if map
                .get("requiresApproval")
                .or_else(|| map.get("requires_approval"))
                .and_then(Value::as_bool)
                == Some(true)
            {
                return true;
            }
            for key in ["kind", "type", "cardKind", "blockKind"] {
                if map
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.to_ascii_lowercase().contains("approval"))
                {
                    return true;
                }
            }
            for key in ["action", "name", "eventName"] {
                if map
                    .get(key)
                    .and_then(Value::as_str)
                    .is_some_and(is_approval_action_name)
                {
                    return true;
                }
            }
            map.values()
                .any(|child| json_value_contains_approval_marker(child, depth + 1))
        }
        Value::Array(items) => items
            .iter()
            .any(|child| json_value_contains_approval_marker(child, depth + 1)),
        _ => false,
    }
}

fn ensure_not_approval_bearing_block_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
    block_id: &str,
) -> Result<(), DbError> {
    let has_approval_row: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM bot_approvals WHERE bot_id = ?1 AND (approval_id = ?2 OR action_id = ?2) LIMIT 1",
            params![canonical_bot_id, block_id],
            |r| r.get(0),
        )
        .optional()?;
    if has_approval_row.is_some() {
        return Err(approval_block_conflict(
            "Checklist cannot be stored against an approval-bearing block.",
        ));
    }

    let has_pending_action: Option<i64> = conn
        .query_row(
            "SELECT 1 FROM bot_pending_actions WHERE bot_id = ?1 AND (approval_id = ?2 OR action_id = ?2) LIMIT 1",
            params![canonical_bot_id, block_id],
            |r| r.get(0),
        )
        .optional()?;
    if has_pending_action.is_some() {
        return Err(approval_block_conflict(
            "Checklist cannot be stored against an approval-bearing action block.",
        ));
    }

    let genui_row: Option<(Option<String>, String, String)> = conn
        .query_row(
            "SELECT approval_id, kind, block_json FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2 LIMIT 1",
            params![canonical_bot_id, block_id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?;
    if let Some((approval_id, kind, block_json)) = genui_row {
        if approval_id
            .as_deref()
            .map(str::trim)
            .is_some_and(|s| !s.is_empty())
        {
            return Err(approval_block_conflict(
                "Checklist cannot target a GenUI block linked to an approval.",
            ));
        }
        if kind.to_ascii_lowercase().contains("approval") {
            return Err(approval_block_conflict(
                "Checklist cannot target an approval card block.",
            ));
        }
        if let Ok(parsed) = serde_json::from_str::<Value>(&block_json)
            && json_value_contains_approval_marker(&parsed, 0)
        {
            return Err(approval_block_conflict(
                "Checklist cannot target a block containing approval actions.",
            ));
        }
    }

    Ok(())
}

fn load_checklist_on_conn(
    conn: &Connection,
    canonical_bot_id: &str,
    block_id: &str,
) -> Result<BotResultChecklistResponse, DbError> {
    let mut stmt = conn.prepare(
        "SELECT item_id, conversation_id, checked, updated_at, updated_by_actor \
         FROM bot_result_checklist_items \
         WHERE bot_id = ?1 AND block_id = ?2 \
         ORDER BY item_id ASC",
    )?;
    let rows = stmt.query_map(params![canonical_bot_id, block_id], |r| {
        let item_id: String = r.get(0)?;
        let conversation_id: Option<String> = r.get(1)?;
        let checked_int: i64 = r.get(2)?;
        let updated_at: String = r.get(3)?;
        let updated_by_actor: String = r.get(4)?;
        Ok((
            conversation_id,
            BotResultChecklistItemRecord {
                item_id,
                checked: checked_int != 0,
                updated_at,
                updated_by_actor,
            },
        ))
    })?;
    let mut conversation_id: Option<String> = None;
    let mut items = Vec::new();
    for row in rows {
        let (conv, item) = row?;
        if conversation_id.is_none()
            && let Some(c) = conv.filter(|s| !s.trim().is_empty())
        {
            conversation_id = Some(c);
        }
        items.push(item);
    }
    Ok(BotResultChecklistResponse {
        bot_id: canonical_bot_id.to_string(),
        block_id: block_id.to_string(),
        conversation_id,
        items,
        is_run_done_truth: false,
        creates_approval: false,
    })
}

fn validate_bot_conversation_ownership(
    conn: &Connection,
    canonical_bot_id: &str,
    conversation_id: &str,
) -> Result<(), DbError> {
    let owner: Option<String> = conn
        .query_row(
            "SELECT bot_id FROM bot_conversations WHERE conversation_id = ?1 LIMIT 1",
            [conversation_id],
            |r| r.get(0),
        )
        .optional()?;
    match owner {
        Some(owner_bot_id) if owner_bot_id == canonical_bot_id => Ok(()),
        Some(_) => Err(conversation_mismatch(
            "Conversation does not belong to the target bot.",
        )),
        None => {
            let default_conv = crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                conn,
                canonical_bot_id,
            )?;
            if conversation_id == default_conv {
                Ok(())
            } else {
                Err(conversation_mismatch(
                    "Conversation does not exist for the target bot.",
                ))
            }
        }
    }
}

impl BotsDb<'_> {
    pub fn get_bot_result_checklist(
        &self,
        bot_id: &str,
        block_id: &str,
    ) -> Result<BotResultChecklistResponse, DbError> {
        if !is_valid_checklist_id(block_id) {
            return Err(invalid_checklist_input(
                "blockId must be 1..=128 ASCII characters in [A-Za-z0-9._:-].",
            ));
        }
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let canonical_bot_id = bot["botId"].as_str().unwrap_or(bot_id).to_string();
            ensure_not_approval_bearing_block_on_conn(conn, &canonical_bot_id, block_id)?;
            load_checklist_on_conn(conn, &canonical_bot_id, block_id)
        })
    }

    pub fn upsert_bot_result_checklist_item(
        &self,
        input: UpsertBotResultChecklistItemInput<'_>,
    ) -> Result<BotResultChecklistResponse, DbError> {
        if !is_valid_checklist_id(input.block_id) {
            return Err(invalid_checklist_input(
                "blockId must be 1..=128 ASCII characters in [A-Za-z0-9._:-].",
            ));
        }
        if !is_valid_checklist_id(input.item_id) {
            return Err(invalid_checklist_input(
                "itemId must be 1..=128 ASCII characters in [A-Za-z0-9._:-].",
            ));
        }
        let requested_conv = match input.conversation_id {
            Some(raw) => {
                let trimmed = raw.trim();
                if trimmed.is_empty() {
                    return Err(invalid_checklist_input(
                        "conversationId must be a non-empty string when provided.",
                    ));
                }
                Some(trimmed.to_string())
            }
            None => None,
        };
        let actor = input.actor.trim();
        let actor = if actor.is_empty() { "unknown" } else { actor };
        let updated_at = now_iso();
        let checked_int: i64 = i64::from(input.checked);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, input.bot_id)?;
                let canonical_bot_id = bot["botId"].as_str().unwrap_or(input.bot_id).to_string();
                if let Some(state) = bot.get("state").and_then(Value::as_str)
                    && matches!(state, "archived" | "deleted")
                {
                    return Err(DbError::Conflict {
                        code: "bot_not_active",
                        message: format!("Bot {canonical_bot_id} is not active (state={state})"),
                    });
                }
                ensure_not_approval_bearing_block_on_conn(tx, &canonical_bot_id, input.block_id)?;

                if let Some(ref cid) = requested_conv {
                    validate_bot_conversation_ownership(tx, &canonical_bot_id, cid)?;
                }

                let genui_conv: Option<String> = tx
                    .query_row(
                        "SELECT conversation_id FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2 LIMIT 1",
                        params![&canonical_bot_id, input.block_id],
                        |r| r.get::<_, Option<String>>(0),
                    )
                    .optional()?
                    .flatten()
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                if let (Some(bound), Some(req)) = (genui_conv.as_deref(), requested_conv.as_deref())
                    && bound != req
                {
                    return Err(conversation_mismatch(
                        "conversationId does not match the block's bound conversation.",
                    ));
                }

                let existing_conv: Option<String> = tx
                    .query_row(
                        "SELECT conversation_id FROM bot_result_checklist_items \
                         WHERE bot_id = ?1 AND block_id = ?2 AND conversation_id IS NOT NULL \
                         LIMIT 1",
                        params![&canonical_bot_id, input.block_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .map(|s: String| s.trim().to_string())
                    .filter(|s| !s.is_empty());

                if let (Some(existing), Some(req)) =
                    (existing_conv.as_deref(), requested_conv.as_deref())
                    && existing != req
                {
                    return Err(conversation_mismatch(
                        "conversationId conflicts with existing checklist conversation binding.",
                    ));
                }

                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_result_checklist_items \
                         WHERE bot_id = ?1 AND block_id = ?2 AND item_id = ?3 LIMIT 1",
                        params![&canonical_bot_id, input.block_id, input.item_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    let count: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM bot_result_checklist_items WHERE bot_id = ?1 AND block_id = ?2",
                        params![&canonical_bot_id, input.block_id],
                        |r| r.get(0),
                    )?;
                    if count >= MAX_CHECKLIST_ITEMS_PER_BLOCK {
                        return Err(invalid_checklist_input(
                            "Checklist block cannot store more than 100 items.",
                        ));
                    }
                }

                let effective_conv = existing_conv.or(requested_conv).or(genui_conv);
                if let Some(ref conv) = effective_conv {
                    tx.execute(
                        "UPDATE bot_result_checklist_items \
                         SET conversation_id = ?1 \
                         WHERE bot_id = ?2 AND block_id = ?3 AND conversation_id IS NULL",
                        params![conv, &canonical_bot_id, input.block_id],
                    )?;
                }

                tx.execute(
                    "INSERT INTO bot_result_checklist_items \
                     (bot_id, block_id, item_id, conversation_id, checked, updated_at, updated_by_actor) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7) \
                     ON CONFLICT(bot_id, block_id, item_id) DO UPDATE SET \
                       conversation_id = COALESCE(bot_result_checklist_items.conversation_id, excluded.conversation_id), \
                       checked = excluded.checked, \
                       updated_at = excluded.updated_at, \
                       updated_by_actor = excluded.updated_by_actor",
                    params![
                        &canonical_bot_id,
                        input.block_id,
                        input.item_id,
                        effective_conv.as_deref(),
                        checked_int,
                        &updated_at,
                        actor,
                    ],
                )?;

                load_checklist_on_conn(tx, &canonical_bot_id, input.block_id)
            })
        })
    }
}
