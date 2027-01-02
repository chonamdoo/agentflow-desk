use af_redact::{RedactedText, inspect_text_clean};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::read_bots::list_bot_chat_messages_on_conn;
use crate::rooms::map_room_message_row;
use crate::types::BotMessagePhase;
use crate::validation::truncate_utf8_bytes;
use crate::write::{new_uuid, now_millis, sha256_lower_hex, with_write_tx};
use crate::write_sessions::{
    bot_conv_compact_counts_key, canonical_bot_id_on_conn, read_compaction_counts_by_key_on_conn,
    write_compaction_counts_by_key_on_conn,
};

pub const DEFAULT_HISTORY_PAGE_LIMIT: usize = 40;
pub const MAX_HISTORY_PAGE_LIMIT: usize = 100;
pub const TOOL_OUTPUT_STORED_MAX_BYTES: usize = 65_536;
pub const TOOL_OUTPUT_PREVIEW_MAX_BYTES: usize = 16_384;
pub const CHAIN_SUMMARY_MAX_BYTES: usize = 1_536;
pub const CONVERSATION_SUMMARY_MAX_BYTES: usize = 8_192;
const COMPACTION_ROLL_MARKER: &str = "[...earlier turns compacted...]";

/// Rolls checkpoint lines from the newest tail so newly compacted turns are never silently dropped when the byte cap is reached.
pub fn roll_checkpoint_summary(
    prev_summary: Option<&str>,
    new_lines: &[String],
    max_bytes: usize,
) -> String {
    if max_bytes == 0 {
        return String::new();
    }
    let mut all_lines: Vec<&str> = Vec::new();
    if let Some(prev) = prev_summary {
        for line in prev.lines() {
            let trimmed = line.trim();
            if !trimmed.is_empty() && trimmed != COMPACTION_ROLL_MARKER {
                all_lines.push(trimmed);
            }
        }
    }
    for line in new_lines {
        let trimmed = line.trim();
        if !trimmed.is_empty() && trimmed != COMPACTION_ROLL_MARKER {
            all_lines.push(trimmed);
        }
    }
    if all_lines.is_empty() {
        return String::new();
    }
    let joined_len: usize =
        all_lines.iter().map(|l| l.len()).sum::<usize>() + all_lines.len().saturating_sub(1);
    if joined_len <= max_bytes {
        return all_lines.join("\n");
    }

    let marker_overhead = COMPACTION_ROLL_MARKER.len() + 1;
    let body_budget = max_bytes.saturating_sub(marker_overhead);
    let mut kept_rev: Vec<String> = Vec::new();
    let mut used = 0usize;
    for line in all_lines.iter().rev() {
        let sep = usize::from(!kept_rev.is_empty());
        if used + sep + line.len() <= body_budget {
            kept_rev.push((*line).to_string());
            used += sep + line.len();
        } else if kept_rev.is_empty() {
            let clipped = truncate_utf8_bytes(line, body_budget.max(max_bytes));
            kept_rev.push(clipped.to_string());
            break;
        } else {
            break;
        }
    }
    kept_rev.reverse();
    let body = kept_rev.join("\n");
    if marker_overhead + body.len() <= max_bytes && kept_rev.len() < all_lines.len() {
        format!("{COMPACTION_ROLL_MARKER}\n{body}")
    } else {
        truncate_utf8_bytes(&body, max_bytes).to_string()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredToolOutputBlob {
    pub blob_id: String,
    pub source_bytes: usize,
    pub stored_bytes: usize,
    pub truncated: bool,
    pub preview: String,
    pub preview_truncated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptCheckpointRecord {
    pub kind: String,
    pub scope_id: String,
    pub through_seq: i64,
    pub source_hash: String,
    pub mask_version: i64,
    pub summary: String,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChainPassReserveOutcome {
    Reserved {
        pass_id: String,
        reserved: i64,
        tokens_used: i64,
        pending_reserved: i64,
        token_budget: i64,
    },
    BudgetExceeded {
        tokens_used: i64,
        pending_reserved: i64,
        token_budget: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainPassSettleOutcome {
    pub already_settled: bool,
    pub tokens_used: i64,
    pub token_budget: i64,
}

/// Parses a non-negative base-10 cursor string into `i64`.
pub fn parse_decimal_cursor(raw: &str) -> Result<i64, DbError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
        return Err(DbError::InvalidInput {
            code: "invalid_cursor",
            message: "beforeSeq must be a non-negative decimal integer".to_string(),
        });
    }
    trimmed.parse::<i64>().map_err(|_| DbError::InvalidInput {
        code: "invalid_cursor",
        message: "beforeSeq integer overflow".to_string(),
    })
}

/// Validates and normalizes a history page `limit` parameter (`1..=100`, default `40`).
pub fn parse_history_page_limit(raw: Option<&str>) -> Result<usize, DbError> {
    let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(DEFAULT_HISTORY_PAGE_LIMIT);
    };
    let parsed = val.parse::<usize>().map_err(|_| DbError::InvalidInput {
        code: "invalid_limit",
        message: "limit must be an integer between 1 and 100".to_string(),
    })?;
    if parsed == 0 || parsed > MAX_HISTORY_PAGE_LIMIT {
        return Err(DbError::InvalidInput {
            code: "invalid_limit",
            message: format!("limit must be between 1 and {MAX_HISTORY_PAGE_LIMIT}"),
        });
    }
    Ok(parsed)
}

fn is_purging(conn: &Connection, kind: &str, owner_id: &str) -> Result<bool, DbError> {
    let hit: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = ?1 AND owner_id = ?2)",
        params![kind, owner_id],
        |r| r.get(0),
    )?;
    Ok(hit)
}

fn parse_json_or(raw: Option<String>, fallback: Value) -> Value {
    raw.and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .unwrap_or(fallback)
}

#[derive(Debug, Clone, Copy)]
pub struct BotCheckpointCompactionMeta<'a> {
    pub bot_id: &'a str,
    pub reason: &'a str,
    pub threshold_tokens: Option<i64>,
    pub context_tokens: Option<i64>,
}

impl DeskDb {
    /// Returns a cursor-paginated slice of group room messages ordered oldest-to-newest.
    pub fn list_p4_room_messages_page(
        &self,
        room_id: &str,
        before_seq: Option<i64>,
        limit: usize,
    ) -> Result<Value, DbError> {
        let cap = limit.clamp(1, MAX_HISTORY_PAGE_LIMIT);
        let fetch_limit = (cap + 1) as i64;
        self.with_conn(|conn| {
            let exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM p4_rooms WHERE room_id = ?1)",
                [room_id],
                |r| r.get(0),
            )?;
            if !exists || is_purging(conn, "room", room_id)? {
                return Err(DbError::NotFound {
                    code: "room_not_found",
                    message: format!("No room {room_id}"),
                });
            }
            let total_count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM p4_room_messages WHERE room_id = ?1",
                [room_id],
                |r| r.get(0),
            )?;
            let mut stmt = conn.prepare(
                "SELECT msg_id, room_id, chain_id, origin_class, author_ref, taint,
                        body_text, body_sha256, envelope_xml, created_at, seq_order, body_ref
                 FROM p4_room_messages
                 WHERE room_id = ?1 AND (?2 IS NULL OR seq_order < ?2)
                 ORDER BY seq_order DESC
                 LIMIT ?3",
            )?;
            let mut rows = stmt
                .query_map(
                    params![room_id, before_seq, fetch_limit],
                    map_room_message_row,
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() > cap;
            if has_more {
                rows.truncate(cap);
            }
            rows.reverse();
            for row in &mut rows {
                if let Some(msg_id) = row["messageId"].as_str().map(ToString::to_string) {
                    let blob_hit: Option<(String, i64)> = conn
                        .query_row(
                            "SELECT blob_id, truncated FROM tool_output_blobs
                             WHERE owner_kind = 'room_message' AND owner_id = ?1
                             ORDER BY created_at DESC LIMIT 1",
                            [&msg_id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?;
                    if let Some(obj) = row.as_object_mut() {
                        obj.insert(
                            "toolOutputBlobId".to_string(),
                            blob_hit
                                .as_ref()
                                .map(|(id, _)| Value::String(id.clone()))
                                .unwrap_or(Value::Null),
                        );
                        obj.insert("truncated".to_string(), Value::Bool(blob_hit.is_some()));
                    }
                }
            }
            let next_before_seq = if has_more {
                rows.first()
                    .and_then(|m| m["seqOrder"].as_i64())
                    .map(|seq| Value::String(seq.to_string()))
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            Ok(json!({
                "roomId": room_id,
                "messages": rows,
                "items": rows,
                "hasMore": has_more,
                "nextBeforeSeq": next_before_seq,
                "totalCount": total_count,
            }))
        })
    }
}

fn resolve_bot_and_effective_conversation(
    conn: &Connection,
    bot_id: &str,
    conversation_id: Option<&str>,
) -> Result<(String, String), DbError> {
    let conv_filter = conversation_id.map(str::trim).filter(|s| !s.is_empty());
    let canonical_bot_id: String = conn
        .query_row(
            "SELECT bot_id FROM bots WHERE bot_id = ?1 OR slug = ?1 LIMIT 1",
            [bot_id],
            |r| r.get(0),
        )
        .optional()?
        .ok_or_else(|| DbError::NotFound {
            code: "bot_not_found",
            message: format!("No bot {bot_id}"),
        })?;
    let effective_conversation_id: String = match conv_filter {
        Some(cid) => cid.to_string(),
        None => {
            let latest_paged: Option<String> = conn
                .query_row(
                    "SELECT p.conversation_id
                     FROM bot_page p
                     WHERE p.bot_id = ?1
                       AND NOT EXISTS (
                           SELECT 1 FROM history_purge hp
                           WHERE hp.kind = 'bot_conversation' AND hp.owner_id = p.conversation_id
                       )
                       AND NOT EXISTS (
                           SELECT 1 FROM bot_conversations bc
                           WHERE bc.conversation_id = p.conversation_id AND bc.archived_at IS NOT NULL
                       )
                     ORDER BY p.page_seq DESC
                     LIMIT 1",
                    [&canonical_bot_id],
                    |r| r.get(0),
                )
                .optional()?;
            match latest_paged {
                Some(cid) => cid,
                None => {
                    let latest_active: Option<String> = conn
                        .query_row(
                            "SELECT conversation_id FROM bot_conversations
                             WHERE bot_id = ?1
                               AND archived_at IS NULL
                               AND NOT EXISTS (
                                   SELECT 1 FROM history_purge hp
                                   WHERE hp.kind = 'bot_conversation' AND hp.owner_id = bot_conversations.conversation_id
                               )
                             ORDER BY updated_at DESC, conversation_id DESC
                             LIMIT 1",
                            [&canonical_bot_id],
                            |r| r.get::<_, String>(0),
                        )
                        .optional()?;
                    match latest_active {
                        Some(cid) => cid,
                        None => crate::write_bots::resolve_default_bot_conversation_id_on_conn(
                            conn,
                            &canonical_bot_id,
                        )?,
                    }
                }
            }
        }
    };
    Ok((canonical_bot_id, effective_conversation_id))
}

impl DeskDb {
    /// Returns unpaginated 1:1 bot messages scoped to the resolved effective conversation.
    pub fn list_bot_chat_messages_effective(
        &self,
        bot_id: &str,
        conversation_id: Option<&str>,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let (canonical_bot_id, effective_conversation_id) =
                resolve_bot_and_effective_conversation(conn, bot_id, conversation_id)?;
            if is_purging(conn, "bot_conversation", &effective_conversation_id)? {
                return Ok(json!({
                    "ok": true,
                    "botId": canonical_bot_id,
                    "conversationId": effective_conversation_id,
                    "messages": [],
                    "items": [],
                }));
            }
            let messages = list_bot_chat_messages_on_conn(
                conn,
                &canonical_bot_id,
                Some(&effective_conversation_id),
            )?;
            Ok(json!({
                "ok": true,
                "botId": canonical_bot_id,
                "conversationId": effective_conversation_id,
                "messages": messages,
                "items": messages,
            }))
        })
    }

    /// Returns a cursor-paginated slice of 1:1 bot messages keyed by persistent `bot_page.page_seq`.
    pub fn list_bot_chat_messages_page(
        &self,
        bot_id: &str,
        conversation_id: Option<&str>,
        before_seq: Option<i64>,
        limit: usize,
    ) -> Result<Value, DbError> {
        let cap = limit.clamp(1, MAX_HISTORY_PAGE_LIMIT);
        let fetch_limit = (cap + 1) as i64;
        self.with_conn(|conn| {
            let (canonical_bot_id, effective_conversation_id) =
                resolve_bot_and_effective_conversation(conn, bot_id, conversation_id)?;
            if is_purging(conn, "bot_conversation", &effective_conversation_id)? {
                return Ok(json!({
                    "ok": true,
                    "botId": canonical_bot_id,
                    "conversationId": effective_conversation_id,
                    "messages": [],
                    "items": [],
                    "hasMore": false,
                    "nextBeforeSeq": Value::Null,
                }));
            }
            let mut stmt = conn.prepare(
                "SELECT p.page_seq,
                        m.message_id, m.conversation_id, m.bot_id, m.seq, m.role, m.content,
                        m.content_revision, m.phase, m.client_message_id, m.linked_run_id,
                        m.linked_approval_id, m.linked_project_id, m.status_code,
                        m.reason_code, m.tool_events_json, m.created_at,
                        (SELECT b.blob_id FROM tool_output_blobs b
                         WHERE b.owner_kind = 'bot_chat_message' AND b.owner_id = m.message_id
                         ORDER BY b.created_at DESC LIMIT 1) AS blob_id,
                        (SELECT b.truncated FROM tool_output_blobs b
                         WHERE b.owner_kind = 'bot_chat_message' AND b.owner_id = m.message_id
                         ORDER BY b.created_at DESC LIMIT 1) AS blob_truncated
                 FROM bot_page p
                 INNER JOIN bot_chat_messages m ON m.message_id = p.message_id
                 WHERE p.bot_id = ?1
                   AND p.conversation_id = ?2
                   AND (?3 IS NULL OR p.page_seq < ?3)
                   AND NOT EXISTS (
                       SELECT 1 FROM history_purge hp
                       WHERE hp.kind = 'bot_conversation' AND hp.owner_id = p.conversation_id
                   )
                 ORDER BY p.page_seq DESC
                 LIMIT ?4",
            )?;
            let mut rows = stmt
                .query_map(
                    params![
                        canonical_bot_id,
                        effective_conversation_id,
                        before_seq,
                        fetch_limit
                    ],
                    |r| {
                        let page_seq: i64 = r.get(0)?;
                        let phase_raw: String = r.get(8)?;
                        let is_final = BotMessagePhase::parse(&phase_raw)
                            .is_some_and(BotMessagePhase::is_final);
                        let tools_raw: Option<String> = r.get(15)?;
                        let blob_id: Option<String> = r.get(17)?;
                        let blob_truncated: Option<i64> = r.get(18)?;
                        Ok((
                            page_seq,
                            json!({
                                "messageId": r.get::<_, String>(1)?,
                                "conversationId": r.get::<_, String>(2)?,
                                "botId": r.get::<_, String>(3)?,
                                "seq": r.get::<_, i64>(4)?,
                                "pageSeq": page_seq.to_string(),
                                "role": r.get::<_, String>(5)?,
                                "content": r.get::<_, String>(6)?,
                                "contentRevision": r.get::<_, i64>(7)?,
                                "phase": phase_raw,
                                "isFinal": is_final,
                                "clientMessageId": r.get::<_, Option<String>>(9)?,
                                "linkedRunId": r.get::<_, Option<String>>(10)?,
                                "linkedApprovalId": r.get::<_, Option<String>>(11)?,
                                "linkedProjectId": r.get::<_, Option<String>>(12)?,
                                "statusCode": r.get::<_, Option<String>>(13)?,
                                "reasonCode": r.get::<_, Option<String>>(14)?,
                                "toolEvents": parse_json_or(tools_raw, json!([])),
                                "createdAt": r.get::<_, i64>(16)?,
                                "toolOutputBlobId": blob_id,
                                "truncated": blob_id.is_some() || blob_truncated.unwrap_or(0) != 0,
                            }),
                        ))
                    },
                )?
                .collect::<Result<Vec<_>, _>>()?;
            let has_more = rows.len() > cap;
            if has_more {
                rows.truncate(cap);
            }
            rows.reverse();
            let next_before_seq = if has_more {
                rows.first()
                    .map(|(page_seq, _)| Value::String(page_seq.to_string()))
                    .unwrap_or(Value::Null)
            } else {
                Value::Null
            };
            let messages: Vec<Value> = rows.into_iter().map(|(_, item)| item).collect();
            Ok(json!({
                "ok": true,
                "botId": canonical_bot_id,
                "conversationId": effective_conversation_id,
                "messages": messages,
                "items": messages,
                "hasMore": has_more,
                "nextBeforeSeq": next_before_seq,
            }))
        })
    }

    /// Stores a redacted tool output capped at 64 KiB and returns its 16 KiB wire preview metadata.
    #[cfg(any(test, feature = "test-support"))]
    pub fn store_tool_output_blob(
        &self,
        owner_kind: &str,
        owner_id: &str,
        raw_text: &str,
    ) -> Result<StoredToolOutputBlob, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                store_tool_output_blob_on_conn(tx, owner_kind, owner_id, raw_text)
            })
        })
    }

    /// Loads one persisted tool output blob up to its stored 64 KiB cap.
    pub fn get_tool_output_blob(&self, blob_id: &str) -> Result<Value, DbError> {
        let trimmed = blob_id.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_blob_id",
                message: "blobId is required".to_string(),
            });
        }
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT blob_id, owner_kind, owner_id, source_bytes, stored_bytes,
                        truncated, body, body_sha256, created_at
                 FROM tool_output_blobs WHERE blob_id = ?1 LIMIT 1",
                [trimmed],
                |r| {
                    let stored_bytes: i64 = r.get(4)?;
                    let truncated_int: i64 = r.get(5)?;
                    Ok(json!({
                        "blobId": r.get::<_, String>(0)?,
                        "ownerKind": r.get::<_, String>(1)?,
                        "ownerId": r.get::<_, String>(2)?,
                        "sourceBytes": r.get::<_, i64>(3)?,
                        "byteLen": stored_bytes,
                        "storedBytes": stored_bytes,
                        "truncated": truncated_int != 0,
                        "content": r.get::<_, String>(6)?,
                        "bodySha256": r.get::<_, String>(7)?,
                        "createdAt": r.get::<_, i64>(8)?,
                    }))
                },
            )
            .optional()?
            .ok_or_else(|| DbError::NotFound {
                code: "blob_not_found",
                message: format!("No tool output blob {trimmed}"),
            })
        })
    }

    pub fn tool_output_owner(&self, blob_id: &str) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| {
            let owner = conn
                .query_row(
                    "SELECT CASE b.owner_kind
                       WHEN 'bot_chat_message' THEN
                         (SELECT json_object('botId', m.bot_id, 'projectId', m.linked_project_id)
                          FROM bot_chat_messages m WHERE m.message_id = b.owner_id)
                       WHEN 'room_message' THEN
                         (SELECT json_object('roomId', m.room_id, 'botId',
                                   CASE WHEN m.origin_class = 'bot' THEN m.author_ref END)
                          FROM p4_room_messages m WHERE m.msg_id = b.owner_id)
                       WHEN 'item' THEN
                         (SELECT json_object('sessionIds', json_group_array(i.session_id))
                          FROM items i WHERE i.id = b.owner_id HAVING COUNT(*) > 0)
                     END
                     FROM tool_output_blobs b WHERE b.blob_id = ?1 LIMIT 1",
                    [blob_id.trim()],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?;
            Ok(owner
                .flatten()
                .and_then(|raw| serde_json::from_str(&raw).ok()))
        })
    }

    /// Persists a redacted prompt checkpoint enforcing byte bounds and clean secret inspection.
    pub fn upsert_prompt_checkpoint(
        &self,
        kind: &str,
        scope_id: &str,
        through_seq: i64,
        source_hash: &str,
        mask_version: i64,
        summary: &RedactedText,
    ) -> Result<bool, DbError> {
        let max_bytes = match kind {
            "chain" => CHAIN_SUMMARY_MAX_BYTES,
            "conversation" => CONVERSATION_SUMMARY_MAX_BYTES,
            _ => {
                return Err(DbError::InvalidInput {
                    code: "invalid_checkpoint_kind",
                    message: format!("Unsupported checkpoint kind: {kind}"),
                });
            }
        };
        inspect_text_clean(summary.as_str()).map_err(|_| DbError::InvalidInput {
            code: "unredacted_checkpoint",
            message: "Checkpoint summary failed secret clean inspection".to_string(),
        })?;
        let bounded = if summary.len() <= max_bytes {
            summary.as_str().to_string()
        } else {
            roll_checkpoint_summary(Some(summary.as_str()), &[], max_bytes)
        };
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "INSERT INTO prompt_checkpoint (
                        kind, scope_id, through_seq, source_hash, mask_version, summary, updated_at
                     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(kind, scope_id) DO UPDATE SET
                        through_seq = excluded.through_seq,
                        source_hash = excluded.source_hash,
                        mask_version = excluded.mask_version,
                        summary = excluded.summary,
                        updated_at = excluded.updated_at
                     WHERE excluded.through_seq > prompt_checkpoint.through_seq",
                    params![
                        kind,
                        scope_id,
                        through_seq,
                        source_hash,
                        mask_version,
                        bounded,
                        now
                    ],
                )?;
                Ok(changed > 0)
            })
        })
    }

    pub fn upsert_bot_conversation_checkpoint_with_count(
        &self,
        conversation_id: &str,
        through_seq: i64,
        source_hash: &str,
        mask_version: i64,
        summary: &RedactedText,
        meta: BotCheckpointCompactionMeta<'_>,
    ) -> Result<bool, DbError> {
        inspect_text_clean(summary.as_str()).map_err(|_| DbError::InvalidInput {
            code: "unredacted_checkpoint",
            message: "Checkpoint summary failed secret clean inspection".to_string(),
        })?;
        let bounded = if summary.len() <= CONVERSATION_SUMMARY_MAX_BYTES {
            summary.as_str().to_string()
        } else {
            roll_checkpoint_summary(Some(summary.as_str()), &[], CONVERSATION_SUMMARY_MAX_BYTES)
        };
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let prev_through_seq: Option<i64> = tx
                    .query_row(
                        "SELECT through_seq FROM prompt_checkpoint WHERE kind = 'conversation' AND scope_id = ?1 LIMIT 1",
                        [conversation_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let changed = tx.execute(
                    "INSERT INTO prompt_checkpoint (
                        kind, scope_id, through_seq, source_hash, mask_version, summary, updated_at
                     ) VALUES ('conversation', ?1, ?2, ?3, ?4, ?5, ?6)
                     ON CONFLICT(kind, scope_id) DO UPDATE SET
                        through_seq = excluded.through_seq,
                        source_hash = excluded.source_hash,
                        mask_version = excluded.mask_version,
                        summary = excluded.summary,
                        updated_at = excluded.updated_at
                     WHERE excluded.through_seq > prompt_checkpoint.through_seq",
                    params![
                        conversation_id,
                        through_seq,
                        source_hash,
                        mask_version,
                        bounded,
                        now
                    ],
                )?;
                if changed > 0 {
                    let canonical_bot = canonical_bot_id_on_conn(tx, meta.bot_id)?;
                    let key = bot_conv_compact_counts_key(&canonical_bot, conversation_id);
                    let mut counts = read_compaction_counts_by_key_on_conn(tx, &key)?;
                    if prev_through_seq.unwrap_or(0) > 0 && counts.desk_compact_count == 0 {
                        counts.has_unrecorded_history = true;
                    }
                    counts.desk_compact_count = counts.desk_compact_count.saturating_add(1);
                    counts.auto_compact_count = counts.auto_compact_count.saturating_add(1);
                    let trimmed_reason = meta.reason.trim();
                    counts.last_reason =
                        (!trimmed_reason.is_empty()).then(|| trimmed_reason.to_string());
                    counts.last_threshold_owner = Some("desk".to_string());
                    counts.last_threshold_tokens = meta.threshold_tokens;
                    counts.last_context_tokens = meta.context_tokens;
                    counts.last_through_seq = Some(through_seq);
                    write_compaction_counts_by_key_on_conn(tx, &key, &counts, now)?;
                }
                Ok(changed > 0)
            })
        })
    }

    /// Reads the stored prompt checkpoint for `(kind, scope_id)` if present.
    pub fn get_prompt_checkpoint(
        &self,
        kind: &str,
        scope_id: &str,
    ) -> Result<Option<PromptCheckpointRecord>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT kind, scope_id, through_seq, source_hash, mask_version, summary, updated_at
                 FROM prompt_checkpoint
                 WHERE kind = ?1 AND scope_id = ?2 LIMIT 1",
                params![kind, scope_id],
                |r| {
                    Ok(PromptCheckpointRecord {
                        kind: r.get(0)?,
                        scope_id: r.get(1)?,
                        through_seq: r.get(2)?,
                        source_hash: r.get(3)?,
                        mask_version: r.get(4)?,
                        summary: r.get(5)?,
                        updated_at: r.get(6)?,
                    })
                },
            )
            .optional()
            .map_err(DbError::from)
        })
    }

    /// Pre-reserves token budget for a room pass idempotently by `pass_id`.
    pub fn reserve_chain_pass(
        &self,
        chain_id: &str,
        pass_id: &str,
        reserve_tokens: i64,
    ) -> Result<ChainPassReserveOutcome, DbError> {
        let reserve = reserve_tokens.max(0);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let (tokens_used, token_budget): (i64, i64) = tx
                    .query_row(
                        "SELECT tokens_used, token_budget FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
                        [chain_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "chain_not_found",
                        message: format!("No room chain {chain_id}"),
                    })?;
                let existing: Option<(i64, Option<i64>)> = tx
                    .query_row(
                        "SELECT reserved, actual FROM chain_pass WHERE pass_id = ?1 LIMIT 1",
                        [pass_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let pending_reserved: i64 = tx.query_row(
                    "SELECT COALESCE(SUM(reserved), 0) FROM chain_pass WHERE chain_id = ?1 AND actual IS NULL",
                    [chain_id],
                    |r| r.get(0),
                )?;
                if let Some((prev_reserved, _)) = existing {
                    return Ok(ChainPassReserveOutcome::Reserved {
                        pass_id: pass_id.to_string(),
                        reserved: prev_reserved,
                        tokens_used,
                        pending_reserved,
                        token_budget,
                    });
                }
                if token_budget > 0
                    && tokens_used
                        .saturating_add(pending_reserved)
                        .saturating_add(reserve)
                        > token_budget
                {
                    return Ok(ChainPassReserveOutcome::BudgetExceeded {
                        tokens_used,
                        pending_reserved,
                        token_budget,
                    });
                }
                tx.execute(
                    "INSERT INTO chain_pass (pass_id, chain_id, reserved, actual, created_at, settled_at)
                     VALUES (?1, ?2, ?3, NULL, ?4, NULL)",
                    params![pass_id, chain_id, reserve, now],
                )?;
                Ok(ChainPassReserveOutcome::Reserved {
                    pass_id: pass_id.to_string(),
                    reserved: reserve,
                    tokens_used,
                    pending_reserved: pending_reserved.saturating_add(reserve),
                    token_budget,
                })
            })
        })
    }

    /// Settles a reserved room pass once, adding `actual_tokens` to `p4_room_chains.tokens_used` without double-charging.
    pub fn settle_chain_pass(
        &self,
        chain_id: &str,
        pass_id: &str,
        actual_tokens: i64,
    ) -> Result<ChainPassSettleOutcome, DbError> {
        let actual = actual_tokens.max(0);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE chain_pass
                     SET actual = ?1, settled_at = ?2
                     WHERE pass_id = ?3 AND chain_id = ?4 AND actual IS NULL",
                    params![actual, now, pass_id, chain_id],
                )?;
                if changed == 1 && actual > 0 {
                    tx.execute(
                        "UPDATE p4_room_chains
                         SET tokens_used = tokens_used + ?1
                         WHERE chain_id = ?2",
                        params![actual, chain_id],
                    )?;
                }
                let (tokens_used, token_budget): (i64, i64) = tx
                    .query_row(
                        "SELECT tokens_used, token_budget FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
                        [chain_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .unwrap_or((0, 0));
                Ok(ChainPassSettleOutcome {
                    already_settled: changed == 0,
                    tokens_used,
                    token_budget,
                })
            })
        })
    }

    /// Returns the peak input token count across the most recent turns recorded in `usage_ledger` for a bot conversation.
    pub fn latest_bot_conversation_input_tokens(
        &self,
        bot_id: &str,
        conversation_id: &str,
    ) -> Result<i64, DbError> {
        let bot_session_id = format!("bot:{bot_id}");
        let conv_session_id = format!("bot:{bot_id}:{conversation_id}");
        self.with_conn(|conn| {
            let hit: Option<(i64, String, i64, i64, i64)> = conn
                .query_row(
                    "SELECT COALESCE(last_context_tokens, 0),
                            COALESCE(provider, ''),
                            COALESCE(input_tokens, 0),
                            COALESCE(cache_read_tokens, 0),
                            COALESCE(cache_write_tokens, 0)
                     FROM usage_ledger
                     WHERE (session_id = ?1 OR (session_id = ?2 AND thread_id = ?3))
                       AND source != 'utility'
                     ORDER BY updated_at DESC, ts DESC, rowid DESC
                     LIMIT 1",
                    params![conv_session_id, bot_session_id, conversation_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                )
                .optional()?;
            Ok(
                hit.map_or(0, |(last_ctx, provider, input, cache_read, cache_write)| {
                    if last_ctx > 0 {
                        last_ctx
                    } else {
                        crate::read::ledger_context_input_tokens(
                            &provider,
                            input,
                            cache_read,
                            cache_write,
                        )
                    }
                }),
            )
        })
    }

    /// Returns the latest recorded `usage_ledger` token metrics for a session, excluding `exclude_turn_id` when provided.
    pub fn latest_session_usage_metrics(
        &self,
        session_id: &str,
        exclude_turn_id: Option<&str>,
    ) -> Result<Option<crate::models::SessionLatestUsage>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT COALESCE(last_context_tokens, 0),
                            COALESCE(peak_context_tokens, 0),
                            COALESCE(input_tokens, 0),
                            COALESCE(output_tokens, 0),
                            COALESCE(cache_read_tokens, 0),
                            COALESCE(cache_write_tokens, 0),
                            COALESCE(tokens_observed, 1)
                     FROM usage_ledger
                     WHERE session_id = ?1
                       AND source != 'utility'
                       AND (?2 IS NULL OR turn_id != ?2)
                     ORDER BY updated_at DESC, ts DESC, rowid DESC
                     LIMIT 1",
                    params![session_id, exclude_turn_id],
                    |r| {
                        Ok((
                            crate::models::SessionLatestUsage {
                                last_context_tokens: r.get::<_, i64>(0)?.max(0),
                                peak_context_tokens: r.get::<_, i64>(1)?.max(0),
                                input_tokens: r.get::<_, i64>(2)?.max(0),
                                output_tokens: r.get::<_, i64>(3)?.max(0),
                                cache_read_tokens: r.get::<_, i64>(4)?.max(0),
                                cache_write_tokens: r.get::<_, i64>(5)?.max(0),
                            },
                            r.get::<_, i64>(6)? != 0,
                        ))
                    },
                )
                .optional()?;
            Ok(row.and_then(|(metrics, observed)| observed.then_some(metrics)))
        })
    }

    pub fn latest_session_usage_model(
        &self,
        session_id: &str,
        exclude_turn_id: Option<&str>,
    ) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            let model: Option<String> = conn
                .query_row(
                    "SELECT model
                     FROM usage_ledger
                     WHERE session_id = ?1
                       AND source != 'utility'
                       AND (?2 IS NULL OR turn_id != ?2)
                       AND TRIM(model) != ''
                       AND LOWER(TRIM(model)) != 'default'
                     ORDER BY updated_at DESC, ts DESC, rowid DESC
                     LIMIT 1",
                    params![session_id, exclude_turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(model
                .as_deref()
                .map(str::trim)
                .filter(|m| !m.is_empty() && !m.eq_ignore_ascii_case("default"))
                .map(ToString::to_string))
        })
    }

    /// Returns the `(status, error_code)` of the most recently settled prior turn for a session, excluding `exclude_turn_id` and queued turns.
    pub fn latest_prior_session_turn_outcome(
        &self,
        session_id: &str,
        exclude_turn_id: &str,
    ) -> Result<Option<(String, Option<String>)>, DbError> {
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT id, status,
                            CASE WHEN json_valid(error) THEN json_extract(error, '$.code') END
                     FROM turns
                     WHERE session_id = ?1
                       AND id != ?2
                       AND status != 'queued'
                     ORDER BY COALESCE(completed_at, started_at) DESC, started_at DESC, rowid DESC
                     LIMIT 1",
                    params![session_id, exclude_turn_id],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, Option<String>>(2)?,
                        ))
                    },
                )
                .optional()?;
            let Some((turn_id, status, code)) = row else {
                return Ok(None);
            };
            let kept = match code.as_deref() {
                Some(code) => crate::restart_continue::kept_provider_session_on_conn(
                    conn, session_id, &turn_id, code,
                )?,
                None => false,
            };
            Ok(Some((status, code.filter(|_| !kept))))
        })
    }

    pub fn has_unrecovered_inline_media_budget_failure(
        &self,
        session_id: &str,
        exclude_turn_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let found: Option<i64> = conn
                .query_row(
                    "SELECT 1
                     FROM turns f
                     WHERE f.session_id = ?1
                       AND f.id != ?2
                       AND f.status = 'failed'
                       AND json_valid(f.error)
                       AND json_extract(f.error, '$.code') = 'inline_media_budget_exceeded'
                       AND NOT EXISTS (
                           SELECT 1 FROM turns c
                           WHERE c.session_id = ?1
                             AND c.id != ?2
                             AND c.status = 'completed'
                             AND (
                                 COALESCE(c.completed_at, c.started_at) > COALESCE(f.completed_at, f.started_at)
                                 OR (
                                     COALESCE(c.completed_at, c.started_at) = COALESCE(f.completed_at, f.started_at)
                                     AND c.rowid > f.rowid
                                 )
                             )
                       )
                     LIMIT 1",
                    params![session_id, exclude_turn_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(found.is_some())
        })
    }
}

fn spill_tool_event_object_fields(
    tx: &Connection,
    owner_kind: &str,
    owner_id: &str,
    obj: &mut serde_json::Map<String, Value>,
) -> Result<Option<String>, DbError> {
    const OUTPUT_KEYS: [&str; 6] = ["output", "result", "stdout", "stderr", "detail", "content"];
    let mut spilled_blob_id = None;
    for key in OUTPUT_KEYS {
        let oversized = obj
            .get(key)
            .and_then(Value::as_str)
            .filter(|raw| raw.len() > TOOL_OUTPUT_PREVIEW_MAX_BYTES)
            .map(ToOwned::to_owned);
        if let Some(raw) = oversized {
            let stored = store_tool_output_blob_on_conn(tx, owner_kind, owner_id, &raw)?;
            obj.insert(key.to_string(), Value::String(stored.preview));
            spilled_blob_id = Some(stored.blob_id);
        }
    }
    if let Some(payload_obj) = obj.get_mut("payload").and_then(Value::as_object_mut)
        && let Some(nested_id) =
            spill_tool_event_object_fields(tx, owner_kind, owner_id, payload_obj)?
        && spilled_blob_id.is_none()
    {
        spilled_blob_id = Some(nested_id);
    }
    if let Some(ref bid) = spilled_blob_id {
        obj.insert("toolOutputBlobId".to_string(), Value::String(bid.clone()));
        obj.insert("truncated".to_string(), Value::Bool(true));
    }
    Ok(spilled_blob_id)
}

pub(crate) fn spill_oversized_tool_events_on_conn(
    tx: &Connection,
    owner_kind: &str,
    owner_id: &str,
    tool_events: &mut [Value],
) -> Result<bool, DbError> {
    let mut any_spilled = false;
    for ev in tool_events.iter_mut() {
        if let Some(obj) = ev.as_object_mut()
            && spill_tool_event_object_fields(tx, owner_kind, owner_id, obj)?.is_some()
        {
            any_spilled = true;
        }
    }
    Ok(any_spilled)
}

pub(crate) fn store_tool_output_blob_on_conn(
    tx: &Connection,
    owner_kind: &str,
    owner_id: &str,
    raw_text: &str,
) -> Result<StoredToolOutputBlob, DbError> {
    if !matches!(owner_kind, "bot_chat_message" | "room_message" | "item") {
        return Err(DbError::InvalidInput {
            code: "invalid_blob_owner_kind",
            message: format!("Unsupported tool output owner_kind: {owner_kind}"),
        });
    }
    let source_bytes = raw_text.len();
    let clean = RedactedText::redact(raw_text);
    let stored_body = truncate_utf8_bytes(clean.as_str(), TOOL_OUTPUT_STORED_MAX_BYTES);
    let stored_bytes = stored_body.len();
    let truncated = clean.len() > stored_bytes;
    let preview = truncate_utf8_bytes(stored_body, TOOL_OUTPUT_PREVIEW_MAX_BYTES).to_string();
    let preview_truncated = clean.len() > preview.len();
    let body_sha256 = sha256_lower_hex(stored_body.as_bytes());
    let blob_id = format!("tblob_{}", new_uuid());
    let now = now_millis();

    tx.execute(
        "INSERT INTO tool_output_blobs (
            blob_id, owner_kind, owner_id, source_bytes, stored_bytes,
            truncated, body, body_sha256, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            blob_id,
            owner_kind,
            owner_id,
            source_bytes as i64,
            stored_bytes as i64,
            i64::from(truncated),
            stored_body,
            body_sha256,
            now,
        ],
    )?;

    Ok(StoredToolOutputBlob {
        blob_id,
        source_bytes,
        stored_bytes,
        truncated,
        preview,
        preview_truncated,
    })
}
