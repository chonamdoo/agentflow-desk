use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::write::{
    append_event_on_conn, list_qa_requests_for_room_on_conn, new_uuid, now_millis,
    sha256_lower_hex, with_write_tx,
};

/// Maximum hops allowed in a bounded multi-bot pipeline chain.
pub const PIPELINE_MAX_HOPS: i64 = 6;

/// Maximum visits per bot allowed in a single room execution chain.
pub const MAX_VISITS_PER_BOT: i64 = 2;

/// Structured metadata persisted alongside a room message row.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RoomMessageMeta {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hop: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_to: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub handoff_summary: Option<String>,
    #[serde(default)]
    pub in_room_handoff: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub qa_request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_events: Vec<Value>,
}

/// Snapshot of room state and transcript needed by the multi-bot execution engine.
#[derive(Debug, Clone)]
pub struct RoomExecutionSnapshot {
    pub room_id: String,
    pub name: String,
    pub mode: String,
    pub coordinator_bot_id: Option<String>,
    pub state: String,
    pub turn_owner: Option<String>,
    pub turn_seq: i64,
    pub hops: i64,
    pub max_hops: i64,
    pub standup_next_index: i64,
    pub pending_pipeline_index: i64,
    pub active_chain_id: Option<String>,
    pub members: Vec<String>,
    pub messages: Vec<Value>,
    pub chain_visits: BTreeMap<String, i64>,
}

/// Next state transition requested after committing a bot turn in a multi-bot room.
#[derive(Debug, Clone)]
pub enum RoomTurnNext {
    NextBot {
        bot_id: String,
        brief: String,
        record_handoff: bool,
    },
    Completed,
    AwaitingOwner {
        reason: String,
        prompt: Option<String>,
    },
    Failed,
}

/// Parameters for atomically committing a single executed bot turn to a room.
#[derive(Debug, Clone)]
pub struct RoomBotTurnCommit {
    pub room_id: String,
    pub expected_chain_id: Option<String>,
    pub bot_id: String,
    pub content: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub handoff_summary: Option<String>,
    pub status: String,
    pub tool_events: Vec<Value>,
    pub next: RoomTurnNext,
}

/// Result returned after committing a bot turn to a room.
#[derive(Debug, Clone)]
pub struct RoomBotTurnOutcome {
    pub room: Value,
    pub message: Value,
    pub halted_reason: Option<String>,
    pub next_bot_id: Option<String>,
}

struct RoomRow {
    room_id: String,
    name: String,
    mode: String,
    coordinator_bot_id: Option<String>,
    state: String,
    turn_owner: Option<String>,
    turn_seq: i64,
    turn_deadline: Option<i64>,
    policy_epoch: i64,
    max_hops: i64,
    chain_token_budget: i64,
    active_chain_id: Option<String>,
    pending_pipeline_index: i64,
    standup_next_index: i64,
    interrupt_requested: bool,
    hops: i64,
    archived_at: Option<i64>,
    preset_id: Option<String>,
}

fn room_meta_key(room_id: &str, suffix: &str) -> String {
    format!("room:{room_id}:{suffix}")
}

fn load_room_meta(conn: &Connection, room_id: &str, suffix: &str) -> Result<Option<String>, DbError> {
    let key = room_meta_key(room_id, suffix);
    conn.query_row(
        "SELECT value FROM p4_room_meta WHERE key = ?1 LIMIT 1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(DbError::from)
}

fn set_room_meta_tx(
    tx: &Connection,
    room_id: &str,
    suffix: &str,
    value: Option<&str>,
) -> Result<(), DbError> {
    let key = room_meta_key(room_id, suffix);
    match value.map(str::trim).filter(|s| !s.is_empty()) {
        Some(v) => {
            tx.execute(
                "INSERT INTO p4_room_meta (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, v],
            )?;
        }
        None => {
            tx.execute("DELETE FROM p4_room_meta WHERE key = ?1", [key])?;
        }
    }
    Ok(())
}

fn load_room_row(conn: &Connection, room_id: &str) -> Result<RoomRow, DbError> {
    conn.query_row(
        "SELECT room_id, name, mode, coordinator_bot_id, state, turn_owner, turn_seq,
                turn_deadline, policy_epoch, max_hops, chain_token_budget, active_chain_id,
                pending_pipeline_index, standup_next_index, interrupt_requested,
                hops, archived_at, preset_id
         FROM p4_rooms WHERE room_id = ?1 LIMIT 1",
        [room_id],
        |r| {
            Ok(RoomRow {
                room_id: r.get(0)?,
                name: r.get(1)?,
                mode: r.get(2)?,
                coordinator_bot_id: r.get(3)?,
                state: r.get(4)?,
                turn_owner: r.get(5)?,
                turn_seq: r.get(6)?,
                turn_deadline: r.get(7)?,
                policy_epoch: r.get(8)?,
                max_hops: r.get(9)?,
                chain_token_budget: r.get(10)?,
                active_chain_id: r.get(11)?,
                pending_pipeline_index: r.get(12)?,
                standup_next_index: r.get(13)?,
                interrupt_requested: r.get::<_, i64>(14)? != 0,
                hops: r.get(15)?,
                archived_at: r.get(16)?,
                preset_id: r.get(17)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "room_not_found",
        message: format!("No room {room_id}"),
    })
}

fn load_room_members(conn: &Connection, room_id: &str) -> Result<Vec<String>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT bot_id FROM p4_room_members WHERE room_id = ?1 ORDER BY ordinal ASC",
    )?;
    let rows = stmt
        .query_map([room_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn canonical_sender_role(origin_class: &str) -> &str {
    match origin_class {
        "owner" => "user",
        "bot" => "assistant",
        other => other,
    }
}

fn canonical_sender_bot_id<'a>(origin_class: &str, author_ref: &'a str) -> Option<&'a str> {
    if origin_class == "bot" {
        let trimmed = author_ref.trim();
        (!trimmed.is_empty()).then_some(trimmed)
    } else {
        None
    }
}

struct MessageWireInput<'a> {
    msg_id: &'a str,
    room_id: &'a str,
    chain_id: Option<&'a str>,
    origin_class: &'a str,
    author_ref: &'a str,
    taint: i64,
    body_text: &'a str,
    body_sha256: &'a str,
    created_at: i64,
    seq_order: i64,
    meta: &'a RoomMessageMeta,
}

fn serialize_room_message(input: &MessageWireInput<'_>) -> Value {
    let sender_role = canonical_sender_role(input.origin_class);
    let sender_bot_id = canonical_sender_bot_id(input.origin_class, input.author_ref);
    let in_room_handoff = input.meta.in_room_handoff || input.meta.handoff_to.is_some();
    json!({
        "messageId": input.msg_id,
        "msgId": input.msg_id,
        "roomId": input.room_id,
        "chainId": input.chain_id,
        "senderRole": sender_role,
        "senderBotId": sender_bot_id,
        "originClass": input.origin_class,
        "authorRef": input.author_ref,
        "taint": input.taint,
        "content": input.body_text,
        "bodyText": input.body_text,
        "bodySha256": input.body_sha256,
        "hop": input.meta.hop,
        "turnSeq": input.meta.turn_seq,
        "handoffTo": input.meta.handoff_to,
        "handoffSummary": input.meta.handoff_summary,
        "inRoomHandoff": in_room_handoff,
        "qaRequestId": input.meta.qa_request_id,
        "provider": input.meta.provider,
        "model": input.meta.model,
        "status": input.meta.status,
        "toolEvents": input.meta.tool_events,
        "createdAt": input.created_at,
        "seqOrder": input.seq_order,
    })
}

fn load_room_messages(conn: &Connection, room_id: &str) -> Result<Vec<Value>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT msg_id, room_id, chain_id, origin_class, author_ref, taint,
                body_text, body_sha256, envelope_xml, created_at, seq_order
         FROM p4_room_messages WHERE room_id = ?1 ORDER BY seq_order ASC",
    )?;
    let rows = stmt
        .query_map([room_id], |r| {
            let msg_id: String = r.get(0)?;
            let room_id: String = r.get(1)?;
            let chain_id: Option<String> = r.get(2)?;
            let origin_class: String = r.get(3)?;
            let author_ref: String = r.get(4)?;
            let taint: i64 = r.get(5)?;
            let body_text: String = r.get(6)?;
            let body_sha256: String = r.get(7)?;
            let envelope_raw: Option<String> = r.get(8)?;
            let created_at: i64 = r.get(9)?;
            let seq_order: i64 = r.get(10)?;
            let meta = envelope_raw
                .as_deref()
                .and_then(|raw| serde_json::from_str::<RoomMessageMeta>(raw).ok())
                .unwrap_or_default();
            Ok(serialize_room_message(&MessageWireInput {
                msg_id: &msg_id,
                room_id: &room_id,
                chain_id: chain_id.as_deref(),
                origin_class: &origin_class,
                author_ref: &author_ref,
                taint,
                body_text: &body_text,
                body_sha256: &body_sha256,
                created_at,
                seq_order,
                meta: &meta,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_room_handoffs(conn: &Connection, chain_id: Option<&str>) -> Result<Vec<Value>, DbError> {
    let Some(cid) = chain_id else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT chain_id, hop, from_bot, to_bot, brief_sha256, created_at
         FROM p4_room_handoffs WHERE chain_id = ?1 ORDER BY hop ASC",
    )?;
    let rows = stmt
        .query_map([cid], |r| {
            Ok(json!({
                "chainId": r.get::<_, String>(0)?,
                "hop": r.get::<_, i64>(1)?,
                "fromBot": r.get::<_, String>(2)?,
                "toBot": r.get::<_, String>(3)?,
                "briefSha256": r.get::<_, String>(4)?,
                "createdAt": r.get::<_, i64>(5)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_chain_taint_and_visits(
    conn: &Connection,
    chain_id: Option<&str>,
) -> Result<(i64, BTreeMap<String, i64>), DbError> {
    let Some(cid) = chain_id else {
        return Ok((0, BTreeMap::new()));
    };
    let hit: Option<(i64, String)> = conn
        .query_row(
            "SELECT taint, bot_visit_counts_json FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
            [cid],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .optional()?;
    match hit {
        Some((taint, visits_raw)) => {
            let visits = serde_json::from_str(&visits_raw).unwrap_or_default();
            Ok((taint, visits))
        }
        None => Ok((0, BTreeMap::new())),
    }
}

fn load_effective_halt_reason(conn: &Connection, row: &RoomRow) -> Result<Option<String>, DbError> {
    if !matches!(
        row.state.as_str(),
        "HALTED_LOOP" | "HALTED_BUDGET" | "ESTOPPED"
    ) {
        return Ok(None);
    }
    if let Some(meta_reason) = load_room_meta(conn, &row.room_id, "halt_reason")? {
        return Ok(Some(meta_reason));
    }
    conn.query_row(
        "SELECT reason FROM p4_room_owner_cards
         WHERE room_id = ?1 AND kind = 'halted_loop'
         ORDER BY seq_order DESC LIMIT 1",
        [&row.room_id],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(DbError::from)
}

fn active_chain_status(state: &str) -> &'static str {
    match state {
        "HALTED_LOOP" | "HALTED_BUDGET" | "ESTOPPED" => "halted",
        "COMPLETED" => "completed",
        "ARCHIVED" => "archived",
        "TURN_ACTIVE" | "ROUTING" | "AWAITING_OWNER" => "running",
        _ => "idle",
    }
}

fn serialize_room_summary(
    conn: &Connection,
    row: &RoomRow,
    include_details: bool,
) -> Result<Value, DbError> {
    let members = load_room_members(conn, &row.room_id)?;
    let handoffs = load_room_handoffs(conn, row.active_chain_id.as_deref())?;
    let (taint, _) = load_chain_taint_and_visits(conn, row.active_chain_id.as_deref())?;
    let starter_prompt = load_room_meta(conn, &row.room_id, "starter_prompt")?;
    let halt_reason = load_effective_halt_reason(conn, row)?;
    let in_room_handoff = row.mode == "pipeline" && (row.hops > 0 || !handoffs.is_empty());
    let qa_requests = list_qa_requests_for_room_on_conn(conn, &row.room_id)?;
    let qa_count = qa_requests.len();
    let member_details: Vec<Value> = members
        .iter()
        .enumerate()
        .map(|(ordinal, bot_id)| json!({ "botId": bot_id, "ordinal": ordinal }))
        .collect();

    let mut obj = json!({
        "roomId": row.room_id,
        "name": row.name,
        "mode": row.mode,
        "coordinatorBotId": row.coordinator_bot_id,
        "state": row.state,
        "turnOwner": row.turn_owner,
        "turnSeq": row.turn_seq,
        "turnDeadline": row.turn_deadline,
        "policyEpoch": row.policy_epoch,
        "hopCount": row.hops,
        "hops": row.hops,
        "maxHops": row.max_hops,
        "standupNextIndex": row.standup_next_index,
        "pendingPipelineIndex": row.pending_pipeline_index,
        "chainTokenBudget": row.chain_token_budget,
        "activeChainId": row.active_chain_id,
        "activeChainStatus": active_chain_status(&row.state),
        "interruptRequested": row.interrupt_requested,
        "inRoomHandoff": in_room_handoff,
        "taint": taint,
        "starterPrompt": starter_prompt,
        "haltReason": halt_reason,
        "haltedReason": halt_reason,
        "memberCount": members.len(),
        "members": members,
        "memberDetails": member_details,
        "presetId": row.preset_id,
        "archivedAt": row.archived_at,
        "qaCount": qa_count,
    });

    if include_details && let Some(map) = obj.as_object_mut() {
        let messages = load_room_messages(conn, &row.room_id)?;
        let owner_cards = load_room_owner_cards(conn, &row.room_id)?;
        map.insert("messages".to_string(), Value::Array(messages));
        map.insert("handoffs".to_string(), Value::Array(handoffs));
        map.insert("ownerCards".to_string(), Value::Array(owner_cards));
        map.insert("qaRequests".to_string(), Value::Array(qa_requests));
    }
    Ok(obj)
}

fn load_room_owner_cards(conn: &Connection, room_id: &str) -> Result<Vec<Value>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT card_id, kind, room_id, chain_id, reason, bot_id, prompt, created_at, seq_order
         FROM p4_room_owner_cards WHERE room_id = ?1 ORDER BY seq_order ASC",
    )?;
    let rows = stmt
        .query_map([room_id], |r| {
            Ok(json!({
                "cardId": r.get::<_, String>(0)?,
                "kind": r.get::<_, String>(1)?,
                "roomId": r.get::<_, String>(2)?,
                "chainId": r.get::<_, String>(3)?,
                "reason": r.get::<_, String>(4)?,
                "botId": r.get::<_, Option<String>>(5)?,
                "prompt": r.get::<_, Option<String>>(6)?,
                "createdAt": r.get::<_, i64>(7)?,
                "seqOrder": r.get::<_, i64>(8)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn emit_room_message_event_tx(
    tx: &Connection,
    room_id: &str,
    chain_id: Option<&str>,
    state: &str,
    turn_seq: i64,
    msg: &Value,
) -> Result<(), DbError> {
    append_event_on_conn(
        tx,
        None,
        "room.message",
        &json!({
            "roomId": room_id,
            "chainId": chain_id,
            "state": state,
            "turnSeq": turn_seq,
            "message": msg,
        }),
    )?;
    Ok(())
}

fn emit_room_updated_event_tx(tx: &Connection, room_id: &str) -> Result<(), DbError> {
    let row = load_room_row(tx, room_id)?;
    let members = load_room_members(tx, room_id)?;
    let halt_reason = load_effective_halt_reason(tx, &row)?;
    append_event_on_conn(
        tx,
        None,
        "room.updated",
        &json!({
            "roomId": row.room_id,
            "name": row.name,
            "mode": row.mode,
            "state": row.state,
            "turnOwner": row.turn_owner,
            "turnSeq": row.turn_seq,
            "hopCount": row.hops,
            "hops": row.hops,
            "maxHops": row.max_hops,
            "activeChainId": row.active_chain_id,
            "haltReason": halt_reason,
            "members": members,
        }),
    )?;
    Ok(())
}

fn emit_room_completed_event_tx(
    tx: &Connection,
    room_id: &str,
    chain_id: Option<&str>,
    turn_seq: i64,
    hops: i64,
) -> Result<(), DbError> {
    append_event_on_conn(
        tx,
        None,
        "room.completed",
        &json!({
            "roomId": room_id,
            "chainId": chain_id,
            "state": "COMPLETED",
            "turnSeq": turn_seq,
            "hopCount": hops,
            "hops": hops,
        }),
    )?;
    Ok(())
}

fn verify_turn_seq_cas(body: &Value, current_turn_seq: i64) -> Result<(), DbError> {
    let Some(supplied_val) = body.get("turnSeq").or_else(|| body.get("expectedTurnSeq")) else {
        return Ok(());
    };
    if supplied_val.is_null() {
        return Ok(());
    }
    let Some(expected) = supplied_val.as_i64() else {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "turnSeq must be an integer".to_string(),
        });
    };
    if expected != current_turn_seq {
        return Err(DbError::Conflict {
            code: "turn_seq_conflict",
            message: format!(
                "Room turnSeq conflict: expected {expected}, current {current_turn_seq}"
            ),
        });
    }
    Ok(())
}

fn ensure_room_mutable(state: &str) -> Result<(), DbError> {
    if matches!(
        state,
        "HALTED_LOOP" | "HALTED_BUDGET" | "ESTOPPED" | "COMPLETED" | "ARCHIVED"
    ) {
        return Err(DbError::Conflict {
            code: "room_not_active",
            message: format!("Room cannot advance or accept turns in state '{state}'"),
        });
    }
    Ok(())
}

fn parse_members_array(arr: &[Value]) -> Vec<String> {
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    for item in arr {
        let bot_opt = item
            .as_str()
            .or_else(|| item.get("botId").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(bot_id) = bot_opt
            && seen.insert(bot_id.to_string())
        {
            members.push(bot_id.to_string());
        }
    }
    members
}

fn open_fresh_chain_tx(
    tx: &Connection,
    room: &mut RoomRow,
    now_ms: i64,
) -> Result<String, DbError> {
    if let Some(prev_cid) = room.active_chain_id.as_deref() {
        tx.execute(
            "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1 AND status = 'open'",
            [prev_cid],
        )?;
    }
    let chain_id = format!("chain_{}", new_uuid());
    tx.execute(
        "INSERT INTO p4_room_chains (
            chain_id, room_id, root_principal, taint, authority_ceiling, hop, tokens_used,
            status, created_at, max_hops, token_budget,
            bot_visit_counts_json, seen_edges_json, seen_briefs_json
         ) VALUES (?1, ?2, 'owner', 0, 3, 0, 0, 'open', ?3, ?4, ?5, '{}', '[]', '[]')",
        params![
            chain_id,
            room.room_id,
            now_ms,
            room.max_hops,
            room.chain_token_budget
        ],
    )?;
    tx.execute(
        "UPDATE p4_rooms
         SET active_chain_id = ?1,
             hops = 0,
             pending_pipeline_index = 0,
             standup_next_index = 0,
             interrupt_requested = 0,
             updated_at = ?2
         WHERE room_id = ?3",
        params![chain_id, now_ms, room.room_id],
    )?;
    set_room_meta_tx(tx, &room.room_id, "halt_reason", None)?;
    room.active_chain_id = Some(chain_id.clone());
    room.hops = 0;
    room.pending_pipeline_index = 0;
    room.standup_next_index = 0;
    room.interrupt_requested = false;
    Ok(chain_id)
}

fn ensure_active_chain_tx(
    tx: &Connection,
    room: &mut RoomRow,
    now_ms: i64,
) -> Result<String, DbError> {
    if let Some(cid) = room.active_chain_id.as_deref() {
        let open_hit: Option<String> = tx
            .query_row(
                "SELECT chain_id FROM p4_room_chains WHERE chain_id = ?1 AND status = 'open' LIMIT 1",
                [cid],
                |r| r.get(0),
            )
            .optional()?;
        if let Some(existing) = open_hit {
            return Ok(existing);
        }
    }
    open_fresh_chain_tx(tx, room, now_ms)
}

#[allow(clippy::too_many_arguments)]
fn insert_room_message_tx(
    tx: &Connection,
    room_id: &str,
    chain_id: Option<&str>,
    origin_class: &str,
    author_ref: &str,
    body_text: &str,
    now_ms: i64,
    meta: &RoomMessageMeta,
) -> Result<Value, DbError> {
    let msg_id = format!("rmsg_{}", new_uuid());
    let seq_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq_order), -1) + 1 FROM p4_room_messages WHERE room_id = ?1",
        [room_id],
        |r| r.get(0),
    )?;
    let body_sha = sha256_lower_hex(body_text.as_bytes());
    let meta_json = serde_json::to_string(meta)?;
    tx.execute(
        "INSERT INTO p4_room_messages (
            msg_id, room_id, chain_id, origin_class, author_ref, taint,
            body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
         ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, ?9, ?10, ?11)",
        params![
            msg_id,
            room_id,
            chain_id,
            origin_class,
            author_ref,
            format!("msg:{msg_id}"),
            body_text,
            body_sha,
            meta_json,
            now_ms,
            seq_order,
        ],
    )?;
    Ok(serialize_room_message(&MessageWireInput {
        msg_id: &msg_id,
        room_id,
        chain_id,
        origin_class,
        author_ref,
        taint: 0,
        body_text,
        body_sha256: &body_sha,
        created_at: now_ms,
        seq_order,
        meta,
    }))
}

struct OwnerCardInsert<'a> {
    kind: &'a str,
    room_id: &'a str,
    chain_id: &'a str,
    reason: &'a str,
    bot_id: Option<&'a str>,
    prompt: Option<&'a str>,
    now_ms: i64,
}

fn insert_owner_card_tx(tx: &Connection, card: &OwnerCardInsert<'_>) -> Result<(), DbError> {
    let seq_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq_order), -1) + 1 FROM p4_room_owner_cards WHERE room_id = ?1",
        [card.room_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO p4_room_owner_cards (
            card_id, kind, room_id, chain_id, reason, bot_id, prompt, created_at, seq_order
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
        params![
            format!("card_{}", new_uuid()),
            card.kind,
            card.room_id,
            card.chain_id,
            card.reason,
            card.bot_id,
            card.prompt,
            card.now_ms,
            seq_order,
        ],
    )?;
    Ok(())
}

fn halt_room_loop_tx(
    tx: &Connection,
    room: &RoomRow,
    chain_id: &str,
    reason: &str,
    bot_id: Option<&str>,
    now_ms: i64,
) -> Result<(), DbError> {
    let changed = tx.execute(
        "UPDATE p4_rooms
         SET state = 'HALTED_LOOP', turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
         WHERE room_id = ?2 AND turn_seq = ?3",
        params![now_ms, room.room_id, room.turn_seq],
    )?;
    if changed != 1 {
        return Err(DbError::Conflict {
            code: "turn_seq_conflict",
            message: "Concurrent room update detected".to_string(),
        });
    }
    tx.execute(
        "UPDATE p4_room_chains SET status = 'halted' WHERE chain_id = ?1",
        [chain_id],
    )?;
    set_room_meta_tx(tx, &room.room_id, "halt_reason", Some(reason))?;
    insert_owner_card_tx(
        tx,
        &OwnerCardInsert {
            kind: "halted_loop",
            room_id: &room.room_id,
            chain_id,
            reason,
            bot_id,
            prompt: None,
            now_ms,
        },
    )?;
    append_event_on_conn(
        tx,
        None,
        "room.halted_loop",
        &json!({
            "roomId": room.room_id,
            "chainId": chain_id,
            "reason": reason,
            "haltReason": reason,
        }),
    )?;
    emit_room_updated_event_tx(tx, &room.room_id)?;
    Ok(())
}

fn execute_pipeline_handoff_tx(
    tx: &Connection,
    room: &mut RoomRow,
    members: &[String],
    from_bot: &str,
    to_bot: &str,
    brief_text: &str,
    now_ms: i64,
) -> Result<Option<String>, DbError> {
    let chain_id = ensure_active_chain_tx(tx, room, now_ms)?;
    let (
        current_hop,
        max_hops,
        visits_raw,
        edges_raw,
        briefs_raw,
    ): (i64, i64, String, String, String) = tx.query_row(
        "SELECT hop, max_hops, bot_visit_counts_json, seen_edges_json, seen_briefs_json
         FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
        [&chain_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;

    let mut visits: BTreeMap<String, i64> =
        serde_json::from_str(&visits_raw).unwrap_or_default();
    let mut seen_edges: Vec<String> = serde_json::from_str(&edges_raw).unwrap_or_default();
    let mut seen_briefs: Vec<String> = serde_json::from_str(&briefs_raw).unwrap_or_default();

    let next_hop = current_hop + 1;
    let effective_max_hops = max_hops.min(PIPELINE_MAX_HOPS);
    let edge_key = format!("{from_bot}->{to_bot}");
    let norm_brief = brief_text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase();
    let brief_sha = sha256_lower_hex(brief_text.as_bytes());
    let norm_brief_sha = sha256_lower_hex(norm_brief.as_bytes());
    let brief_key = format!("{to_bot}:{norm_brief_sha}");
    let next_to_visits = visits.get(to_bot).copied().unwrap_or(0) + 1;

    let halt_reason = if next_hop > effective_max_hops {
        Some(format!("max_hops_exceeded:{next_hop}>{effective_max_hops}"))
    } else if seen_edges.iter().any(|e| e == &edge_key) {
        Some(format!("duplicate_edge:{edge_key}"))
    } else if next_to_visits > MAX_VISITS_PER_BOT {
        Some(format!("max_bot_visits_exceeded:{to_bot}:{next_to_visits}"))
    } else if !norm_brief.is_empty() && seen_briefs.iter().any(|b| b == &brief_key) {
        Some(format!("duplicate_brief:{to_bot}"))
    } else {
        None
    };

    if let Some(reason) = halt_reason {
        halt_room_loop_tx(tx, room, &chain_id, &reason, Some(to_bot), now_ms)?;
        return Ok(Some(reason));
    }

    if current_hop == 0 && !visits.contains_key(from_bot) {
        visits.insert(from_bot.to_string(), 1);
    }
    visits.insert(to_bot.to_string(), next_to_visits);
    seen_edges.push(edge_key);
    if !norm_brief.is_empty() {
        seen_briefs.push(brief_key);
    }

    let visits_json = serde_json::to_string(&visits)?;
    let edges_json = serde_json::to_string(&seen_edges)?;
    let briefs_json = serde_json::to_string(&seen_briefs)?;

    tx.execute(
        "UPDATE p4_room_chains
         SET hop = ?1, bot_visit_counts_json = ?2, seen_edges_json = ?3, seen_briefs_json = ?4
         WHERE chain_id = ?5",
        params![next_hop, visits_json, edges_json, briefs_json, chain_id],
    )?;
    tx.execute(
        "INSERT INTO p4_room_handoffs (
            chain_id, hop, from_bot, to_bot, brief_sha256, normalized_brief_sha256, envelope_xml, created_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, '', ?7)",
        params![
            chain_id,
            next_hop,
            from_bot,
            to_bot,
            brief_sha,
            norm_brief_sha,
            now_ms,
        ],
    )?;

    let next_idx = members
        .iter()
        .position(|m| m == to_bot)
        .unwrap_or(0) as i64;
    let changed = tx.execute(
        "UPDATE p4_rooms
         SET state = 'TURN_ACTIVE',
             turn_owner = ?1,
             pending_pipeline_index = ?2,
             hops = ?3,
             turn_seq = turn_seq + 1,
             updated_at = ?4
         WHERE room_id = ?5 AND turn_seq = ?6",
        params![to_bot, next_idx, next_hop, now_ms, room.room_id, room.turn_seq],
    )?;
    if changed != 1 {
        return Err(DbError::Conflict {
            code: "turn_seq_conflict",
            message: "Concurrent room update detected".to_string(),
        });
    }
    room.hops = next_hop;
    room.turn_seq += 1;
    room.turn_owner = Some(to_bot.to_string());
    room.state = "TURN_ACTIVE".to_string();
    Ok(None)
}

fn validate_room_mode(raw: &str) -> Result<&'static str, DbError> {
    match raw.trim() {
        "pipeline" => Ok("pipeline"),
        "coordinator" => Ok("coordinator"),
        "standup" => Ok("standup"),
        other => Err(DbError::InvalidInput {
            code: "invalid_room_mode",
            message: format!("Invalid room mode: {other}"),
        }),
    }
}

fn clamp_max_hops(mode: &str, requested: i64) -> i64 {
    if mode == "pipeline" {
        requested.clamp(1, PIPELINE_MAX_HOPS)
    } else {
        requested.clamp(1, 20)
    }
}

impl DeskDb {
    /// Lists multi-bot rooms with optional `botId` filter and archive exclusion.
    pub fn list_p4_rooms_filtered(
        &self,
        bot_id: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<Value>, DbError> {
        let bot_filter = bot_id.map(ToString::to_string);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT room_id, name, mode, coordinator_bot_id, state, turn_owner, turn_seq,
                        turn_deadline, policy_epoch, max_hops, chain_token_budget, active_chain_id,
                        pending_pipeline_index, standup_next_index, interrupt_requested,
                        hops, archived_at, preset_id
                 FROM p4_rooms ORDER BY room_id ASC",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(RoomRow {
                        room_id: r.get(0)?,
                        name: r.get(1)?,
                        mode: r.get(2)?,
                        coordinator_bot_id: r.get(3)?,
                        state: r.get(4)?,
                        turn_owner: r.get(5)?,
                        turn_seq: r.get(6)?,
                        turn_deadline: r.get(7)?,
                        policy_epoch: r.get(8)?,
                        max_hops: r.get(9)?,
                        chain_token_budget: r.get(10)?,
                        active_chain_id: r.get(11)?,
                        pending_pipeline_index: r.get(12)?,
                        standup_next_index: r.get(13)?,
                        interrupt_requested: r.get::<_, i64>(14)? != 0,
                        hops: r.get(15)?,
                        archived_at: r.get(16)?,
                        preset_id: r.get(17)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut out = Vec::new();
            for row in rows {
                if !include_archived && row.state == "ARCHIVED" {
                    continue;
                }
                let serialized = serialize_room_summary(conn, &row, false)?;
                if let Some(bid) = bot_filter.as_deref() {
                    let is_coord =
                        serialized.get("coordinatorBotId").and_then(Value::as_str) == Some(bid);
                    let is_member = serialized
                        .get("members")
                        .and_then(Value::as_array)
                        .is_some_and(|m| m.iter().any(|x| x.as_str() == Some(bid)));
                    if !is_coord && !is_member {
                        continue;
                    }
                }
                out.push(serialized);
            }
            Ok(out)
        })
    }

    /// Creates or updates a bounded multi-bot room with ordered members and optional starter prompt.
    pub fn create_or_upsert_p4_room(&self, body: &Value) -> Result<Value, DbError> {
        let room_id = body
            .get("roomId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("room_{}", new_uuid()));
        let name = body
            .get("name")
            .or_else(|| body.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Room")
            .to_string();
        let mode = match body.get("mode").and_then(Value::as_str) {
            None => "coordinator",
            Some(raw) => validate_room_mode(raw)?,
        }
        .to_string();
        let coordinator_bot_id = body
            .get("coordinatorBotId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let preset_id = body
            .get("presetId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let starter_prompt = body
            .get("starterPrompt")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let requested_max_hops = body
            .get("maxHops")
            .and_then(Value::as_i64)
            .unwrap_or(PIPELINE_MAX_HOPS);
        let max_hops = clamp_max_hops(&mode, requested_max_hops);
        let chain_token_budget = body
            .get("chainTokenBudget")
            .and_then(Value::as_i64)
            .filter(|&v| v > 0)
            .unwrap_or(50_000);

        let raw_members = body
            .get("memberBotIds")
            .or_else(|| body.get("botIds"))
            .or_else(|| body.get("members"))
            .and_then(Value::as_array);
        let members = raw_members
            .map(|arr| parse_members_array(arr))
            .unwrap_or_default();

        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO p4_rooms (
                        room_id, name, mode, coordinator_bot_id, state, turn_seq, policy_epoch,
                        max_hops, chain_token_budget, pending_is_lease_retry,
                        pending_pipeline_targets_json, pending_pipeline_index, standup_next_index,
                        lease_retry_count, interrupt_requested, ingress_queue_json,
                        recent_route_timestamps_json, hops, created_at, updated_at, preset_id
                     ) VALUES (
                        ?1, ?2, ?3, ?4, 'IDLE', 0, 1, ?5, ?6, 0, '[]', 0, 0, 0, 0, '[]', '[]',
                        0, ?7, ?7, ?8
                     )
                     ON CONFLICT(room_id) DO UPDATE SET
                        name = excluded.name,
                        mode = excluded.mode,
                        coordinator_bot_id = COALESCE(excluded.coordinator_bot_id, p4_rooms.coordinator_bot_id),
                        max_hops = excluded.max_hops,
                        preset_id = COALESCE(excluded.preset_id, p4_rooms.preset_id),
                        updated_at = excluded.updated_at",
                    params![
                        room_id,
                        name,
                        mode,
                        coordinator_bot_id,
                        max_hops,
                        chain_token_budget,
                        now,
                        preset_id,
                    ],
                )?;
                if raw_members.is_some() {
                    tx.execute("DELETE FROM p4_room_members WHERE room_id = ?1", [&room_id])?;
                    for (ordinal, bot_id) in members.iter().enumerate() {
                        tx.execute(
                            "INSERT INTO p4_room_members (room_id, bot_id, ordinal) VALUES (?1, ?2, ?3)",
                            params![room_id, bot_id, ordinal as i64],
                        )?;
                    }
                }
                if let Some(prompt_text) = starter_prompt.as_deref() {
                    set_room_meta_tx(tx, &room_id, "starter_prompt", Some(prompt_text))?;
                    let existing_msg_count: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM p4_room_messages WHERE room_id = ?1",
                        [&room_id],
                        |r| r.get(0),
                    )?;
                    if existing_msg_count == 0 {
                        let mut room = load_room_row(tx, &room_id)?;
                        let current_members = load_room_members(tx, &room_id)?;
                        let chain_id = open_fresh_chain_tx(tx, &mut room, now)?;
                        let next_owner = current_members.first().cloned();
                        let next_state = if next_owner.is_some() {
                            "TURN_ACTIVE"
                        } else {
                            "IDLE"
                        };
                        let next_turn_seq = room.turn_seq + 1;
                        let meta = RoomMessageMeta {
                            turn_seq: Some(next_turn_seq),
                            ..RoomMessageMeta::default()
                        };
                        let msg = insert_room_message_tx(
                            tx,
                            &room_id,
                            Some(&chain_id),
                            "owner",
                            "owner",
                            prompt_text,
                            now,
                            &meta,
                        )?;
                        tx.execute(
                            "UPDATE p4_rooms
                             SET state = ?1, turn_owner = ?2, turn_seq = ?3, updated_at = ?4
                             WHERE room_id = ?5",
                            params![next_state, next_owner, next_turn_seq, now, room_id],
                        )?;
                        emit_room_message_event_tx(
                            tx,
                            &room_id,
                            Some(&chain_id),
                            next_state,
                            next_turn_seq,
                            &msg,
                        )?;
                    }
                }
                emit_room_updated_event_tx(tx, &room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, &room_id)?;
            serialize_room_summary(conn, &row, true)
        })
    }

    /// Updates a room's title, ordered members (`botIds` / `memberBotIds` / `members`), mode, or `maxHops`.
    pub fn update_p4_room(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        let name_update = body
            .get("name")
            .or_else(|| body.get("title"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let mode_update = match body.get("mode").and_then(Value::as_str) {
            Some(raw) => Some(validate_room_mode(raw)?.to_string()),
            None => None,
        };
        let max_hops_update = body.get("maxHops").and_then(Value::as_i64);
        let has_coordinator_key = body.get("coordinatorBotId").is_some();
        let coordinator_update = body
            .get("coordinatorBotId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let raw_members = body
            .get("botIds")
            .or_else(|| body.get("memberBotIds"))
            .or_else(|| body.get("members"))
            .and_then(Value::as_array);
        let updated_members = raw_members.map(|arr| parse_members_array(arr));
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                if room.state == "ARCHIVED" {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                verify_turn_seq_cas(body, room.turn_seq)?;

                let next_name = name_update.unwrap_or_else(|| room.name.clone());
                let next_mode = mode_update.unwrap_or_else(|| room.mode.clone());
                let next_max_hops =
                    clamp_max_hops(&next_mode, max_hops_update.unwrap_or(room.max_hops));
                let next_coordinator = if has_coordinator_key {
                    coordinator_update.clone()
                } else {
                    room.coordinator_bot_id.clone()
                };

                let mut next_turn_owner = room.turn_owner.clone();
                if let Some(ref members) = updated_members {
                    tx.execute("DELETE FROM p4_room_members WHERE room_id = ?1", [room_id])?;
                    for (ordinal, bot_id) in members.iter().enumerate() {
                        tx.execute(
                            "INSERT INTO p4_room_members (room_id, bot_id, ordinal) VALUES (?1, ?2, ?3)",
                            params![room_id, bot_id, ordinal as i64],
                        )?;
                    }
                    if let Some(ref owner) = next_turn_owner
                        && !members.contains(owner)
                    {
                        next_turn_owner = if room.state == "TURN_ACTIVE" {
                            members.first().cloned()
                        } else {
                            None
                        };
                    }
                }

                let changed = tx.execute(
                    "UPDATE p4_rooms
                     SET name = ?1,
                         mode = ?2,
                         coordinator_bot_id = ?3,
                         max_hops = ?4,
                         turn_owner = ?5,
                         turn_seq = turn_seq + 1,
                         updated_at = ?6
                     WHERE room_id = ?7 AND turn_seq = ?8",
                    params![
                        next_name,
                        next_mode,
                        next_coordinator,
                        next_max_hops,
                        next_turn_owner,
                        now,
                        room.room_id,
                        room.turn_seq,
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "turn_seq_conflict",
                        message: "Concurrent room update detected".to_string(),
                    });
                }
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, true)
        })
    }

    /// Reads full room state including ordered members, messages, handoffs, and linked QA requests.
    pub fn get_p4_room(&self, room_id: &str) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, true)
        })
    }

    /// Loads the current room state, ordered members, messages, and chain visit counts for execution.
    pub fn load_p4_room_execution_snapshot(
        &self,
        room_id: &str,
    ) -> Result<RoomExecutionSnapshot, DbError> {
        self.with_conn(|conn| {
            let row = load_room_row(conn, room_id)?;
            let members = load_room_members(conn, room_id)?;
            let messages = load_room_messages(conn, room_id)?;
            let (_, chain_visits) =
                load_chain_taint_and_visits(conn, row.active_chain_id.as_deref())?;
            Ok(RoomExecutionSnapshot {
                room_id: row.room_id,
                name: row.name,
                mode: row.mode,
                coordinator_bot_id: row.coordinator_bot_id,
                state: row.state,
                turn_owner: row.turn_owner,
                turn_seq: row.turn_seq,
                hops: row.hops,
                max_hops: row.max_hops,
                standup_next_index: row.standup_next_index,
                pending_pipeline_index: row.pending_pipeline_index,
                active_chain_id: row.active_chain_id,
                members,
                messages,
                chain_visits,
            })
        })
    }

    /// Updates the room's active speaking bot and broadcasts a `room.updated` event.
    pub fn set_p4_room_turn_owner(
        &self,
        room_id: &str,
        expected_chain_id: Option<&str>,
        bot_id: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                if matches!(
                    room.state.as_str(),
                    "ARCHIVED" | "ESTOPPED" | "HALTED_LOOP" | "HALTED_BUDGET"
                ) {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!("Room {room_id} is halted or archived ({})", room.state),
                    });
                }
                if let Some(expected) = expected_chain_id
                    && room.active_chain_id.as_deref() != Some(expected)
                {
                    return Err(DbError::Conflict {
                        code: "room_chain_superseded",
                        message: format!("Room {room_id} moved to a newer chain"),
                    });
                }
                tx.execute(
                    "UPDATE p4_rooms
                     SET state = 'TURN_ACTIVE', turn_owner = ?1, updated_at = ?2
                     WHERE room_id = ?3",
                    params![bot_id, now, room_id],
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, false)
        })
    }

    /// Commits a real bot turn output, updates anti-loop/handoff state, and emits realtime room events.
    pub fn commit_p4_room_bot_turn(
        &self,
        input: &RoomBotTurnCommit,
    ) -> Result<RoomBotTurnOutcome, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            let (msg, halted_reason, next_bot_id) = with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, &input.room_id)?;
                if matches!(
                    room.state.as_str(),
                    "ARCHIVED" | "ESTOPPED" | "HALTED_LOOP" | "HALTED_BUDGET"
                ) {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!(
                            "Room {} cannot accept bot turn in state '{}'",
                            input.room_id, room.state
                        ),
                    });
                }
                if let Some(expected) = input.expected_chain_id.as_deref()
                    && room.active_chain_id.as_deref() != Some(expected)
                {
                    return Err(DbError::Conflict {
                        code: "room_chain_superseded",
                        message: format!("Room {} moved to a newer chain", input.room_id),
                    });
                }

                let members = load_room_members(tx, &input.room_id)?;
                let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;

                match &input.next {
                    RoomTurnNext::NextBot {
                        bot_id: to_bot,
                        brief,
                        record_handoff,
                    } => {
                        if *record_handoff {
                            let hop_num = u32::try_from(room.hops + 1).ok();
                            let msg_meta = RoomMessageMeta {
                                hop: hop_num,
                                turn_seq: Some(room.turn_seq + 1),
                                handoff_to: Some(to_bot.clone()),
                                handoff_summary: input.handoff_summary.clone(),
                                in_room_handoff: true,
                                provider: input.provider.clone(),
                                model: input.model.clone(),
                                status: Some(input.status.clone()),
                                tool_events: input.tool_events.clone(),
                                ..RoomMessageMeta::default()
                            };
                            let msg = insert_room_message_tx(
                                tx,
                                &input.room_id,
                                Some(&chain_id),
                                "bot",
                                &input.bot_id,
                                &input.content,
                                now,
                                &msg_meta,
                            )?;
                            let halted = execute_pipeline_handoff_tx(
                                tx,
                                &mut room,
                                &members,
                                &input.bot_id,
                                to_bot,
                                brief,
                                now,
                            )?;
                            if let Some(reason) = halted {
                                emit_room_message_event_tx(
                                    tx,
                                    &input.room_id,
                                    Some(&chain_id),
                                    "HALTED_LOOP",
                                    room.turn_seq + 1,
                                    &msg,
                                )?;
                                return Ok((msg, Some(reason), None));
                            }
                            emit_room_message_event_tx(
                                tx,
                                &input.room_id,
                                Some(&chain_id),
                                &room.state,
                                room.turn_seq,
                                &msg,
                            )?;
                            emit_room_updated_event_tx(tx, &input.room_id)?;
                            Ok((msg, None, Some(to_bot.clone())))
                        } else {
                            let next_standup_idx = room.standup_next_index + 1;
                            let hop_num = u32::try_from(next_standup_idx).ok();
                            let next_turn_seq = room.turn_seq + 1;
                            let msg_meta = RoomMessageMeta {
                                hop: hop_num,
                                turn_seq: Some(next_turn_seq),
                                handoff_to: None,
                                handoff_summary: input.handoff_summary.clone(),
                                in_room_handoff: false,
                                provider: input.provider.clone(),
                                model: input.model.clone(),
                                status: Some(input.status.clone()),
                                tool_events: input.tool_events.clone(),
                                ..RoomMessageMeta::default()
                            };
                            let msg = insert_room_message_tx(
                                tx,
                                &input.room_id,
                                Some(&chain_id),
                                "bot",
                                &input.bot_id,
                                &input.content,
                                now,
                                &msg_meta,
                            )?;
                            let changed = tx.execute(
                                "UPDATE p4_rooms
                                 SET state = 'TURN_ACTIVE',
                                     turn_owner = ?1,
                                     standup_next_index = ?2,
                                     turn_seq = turn_seq + 1,
                                     updated_at = ?3
                                 WHERE room_id = ?4 AND turn_seq = ?5",
                                params![
                                    to_bot,
                                    next_standup_idx,
                                    now,
                                    room.room_id,
                                    room.turn_seq,
                                ],
                            )?;
                            if changed != 1 {
                                return Err(DbError::Conflict {
                                    code: "turn_seq_conflict",
                                    message: "Concurrent room update detected".to_string(),
                                });
                            }
                            emit_room_message_event_tx(
                                tx,
                                &input.room_id,
                                Some(&chain_id),
                                "TURN_ACTIVE",
                                next_turn_seq,
                                &msg,
                            )?;
                            emit_room_updated_event_tx(tx, &input.room_id)?;
                            Ok((msg, None, Some(to_bot.clone())))
                        }
                    }
                    RoomTurnNext::Completed => {
                        let next_turn_seq = room.turn_seq + 1;
                        let (next_hops, next_standup_idx, msg_hop) = if room.mode == "standup" {
                            let idx = room.standup_next_index + 1;
                            (room.hops, idx, u32::try_from(idx).ok())
                        } else {
                            let hop = room.hops + 1;
                            (hop, room.standup_next_index, u32::try_from(hop).ok())
                        };
                        let msg_meta = RoomMessageMeta {
                            hop: msg_hop,
                            turn_seq: Some(next_turn_seq),
                            handoff_to: None,
                            handoff_summary: input.handoff_summary.clone(),
                            in_room_handoff: false,
                            provider: input.provider.clone(),
                            model: input.model.clone(),
                            status: Some(input.status.clone()),
                            tool_events: input.tool_events.clone(),
                            ..RoomMessageMeta::default()
                        };
                        let msg = insert_room_message_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            "bot",
                            &input.bot_id,
                            &input.content,
                            now,
                            &msg_meta,
                        )?;
                        let changed = tx.execute(
                            "UPDATE p4_rooms
                             SET state = 'COMPLETED',
                                 turn_owner = NULL,
                                 hops = ?1,
                                 standup_next_index = ?2,
                                 turn_seq = turn_seq + 1,
                                 updated_at = ?3
                             WHERE room_id = ?4 AND turn_seq = ?5",
                            params![
                                next_hops,
                                next_standup_idx,
                                now,
                                room.room_id,
                                room.turn_seq,
                            ],
                        )?;
                        if changed != 1 {
                            return Err(DbError::Conflict {
                                code: "turn_seq_conflict",
                                message: "Concurrent room update detected".to_string(),
                            });
                        }
                        tx.execute(
                            "UPDATE p4_room_chains SET hop = ?1, status = 'closed' WHERE chain_id = ?2",
                            params![next_hops, chain_id],
                        )?;
                        emit_room_message_event_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            "COMPLETED",
                            next_turn_seq,
                            &msg,
                        )?;
                        emit_room_updated_event_tx(tx, &input.room_id)?;
                        emit_room_completed_event_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            next_turn_seq,
                            next_hops,
                        )?;
                        Ok((msg, None, None))
                    }
                    RoomTurnNext::AwaitingOwner { reason, prompt } => {
                        let next_turn_seq = room.turn_seq + 1;
                        let hop_num = u32::try_from(room.hops + 1).ok();
                        let msg_meta = RoomMessageMeta {
                            hop: hop_num,
                            turn_seq: Some(next_turn_seq),
                            handoff_to: None,
                            handoff_summary: input.handoff_summary.clone(),
                            in_room_handoff: false,
                            provider: input.provider.clone(),
                            model: input.model.clone(),
                            status: Some(input.status.clone()),
                            tool_events: input.tool_events.clone(),
                            ..RoomMessageMeta::default()
                        };
                        let msg = insert_room_message_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            "bot",
                            &input.bot_id,
                            &input.content,
                            now,
                            &msg_meta,
                        )?;
                        let changed = tx.execute(
                            "UPDATE p4_rooms
                             SET state = 'AWAITING_OWNER',
                                 turn_owner = NULL,
                                 turn_seq = turn_seq + 1,
                                 updated_at = ?1
                             WHERE room_id = ?2 AND turn_seq = ?3",
                            params![now, room.room_id, room.turn_seq],
                        )?;
                        if changed != 1 {
                            return Err(DbError::Conflict {
                                code: "turn_seq_conflict",
                                message: "Concurrent room update detected".to_string(),
                            });
                        }
                        insert_owner_card_tx(
                            tx,
                            &OwnerCardInsert {
                                kind: "ask_owner",
                                room_id: &input.room_id,
                                chain_id: &chain_id,
                                reason,
                                bot_id: Some(&input.bot_id),
                                prompt: prompt.as_deref(),
                                now_ms: now,
                            },
                        )?;
                        emit_room_message_event_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            "AWAITING_OWNER",
                            next_turn_seq,
                            &msg,
                        )?;
                        emit_room_updated_event_tx(tx, &input.room_id)?;
                        Ok((msg, None, None))
                    }
                    RoomTurnNext::Failed => {
                        let next_turn_seq = room.turn_seq + 1;
                        let hop_num = u32::try_from(room.hops + 1).ok();
                        let msg_meta = RoomMessageMeta {
                            hop: hop_num,
                            turn_seq: Some(next_turn_seq),
                            handoff_to: None,
                            handoff_summary: None,
                            in_room_handoff: false,
                            provider: input.provider.clone(),
                            model: input.model.clone(),
                            status: Some("failed".to_string()),
                            tool_events: input.tool_events.clone(),
                            ..RoomMessageMeta::default()
                        };
                        let msg = insert_room_message_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            "bot",
                            &input.bot_id,
                            &input.content,
                            now,
                            &msg_meta,
                        )?;
                        let changed = tx.execute(
                            "UPDATE p4_rooms
                             SET state = 'IDLE',
                                 turn_owner = NULL,
                                 turn_seq = turn_seq + 1,
                                 updated_at = ?1
                             WHERE room_id = ?2 AND turn_seq = ?3",
                            params![now, room.room_id, room.turn_seq],
                        )?;
                        if changed != 1 {
                            return Err(DbError::Conflict {
                                code: "turn_seq_conflict",
                                message: "Concurrent room update detected".to_string(),
                            });
                        }
                        tx.execute(
                            "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                            [&chain_id],
                        )?;
                        emit_room_message_event_tx(
                            tx,
                            &input.room_id,
                            Some(&chain_id),
                            "IDLE",
                            next_turn_seq,
                            &msg,
                        )?;
                        emit_room_updated_event_tx(tx, &input.room_id)?;
                        Ok((msg, None, None))
                    }
                }
            })?;
            let row = load_room_row(conn, &input.room_id)?;
            let room = serialize_room_summary(conn, &row, true)?;
            Ok(RoomBotTurnOutcome {
                room,
                message: msg,
                halted_reason,
                next_bot_id,
            })
        })
    }

    /// Appends a message to a room with `turn_seq` CAS check, follow-up round reactivation, and optional handoff routing.
    pub fn send_p4_room_message(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        let content = body
            .get("content")
            .or_else(|| body.get("body"))
            .or_else(|| body.get("bodyText"))
            .or_else(|| body.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "content is required".to_string(),
            })?
            .to_string();
        let author_bot_id = body
            .get("senderBotId")
            .or_else(|| body.get("botId"))
            .or_else(|| body.get("authorBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let origin_class = body
            .get("originClass")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "owner" | "bot" | "guest" | "external" | "system"))
            .unwrap_or_else(|| {
                if author_bot_id.is_some() {
                    "bot"
                } else {
                    "owner"
                }
            })
            .to_string();
        let author_ref = body
            .get("authorRef")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| author_bot_id.clone())
            .unwrap_or_else(|| "owner".to_string());
        let to_bot_req = body
            .get("handoffToBotId")
            .or_else(|| body.get("toBotId"))
            .or_else(|| body.get("targetBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let handoff_flag = body.get("handoff").and_then(Value::as_bool) == Some(true);
        let resume_flag = body.get("resume").and_then(Value::as_bool) == Some(true);
        let brief_text = body
            .get("brief")
            .and_then(Value::as_str)
            .unwrap_or(&content)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            let msg = with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                let reactivate_completed = origin_class == "owner" && room.state == "COMPLETED";
                let reactivate_halted = origin_class == "owner"
                    && resume_flag
                    && matches!(room.state.as_str(), "HALTED_LOOP" | "HALTED_BUDGET");
                let start_new_round = reactivate_completed || reactivate_halted;
                if !start_new_round {
                    ensure_room_mutable(&room.state)?;
                }
                verify_turn_seq_cas(body, room.turn_seq)?;
                let members = load_room_members(tx, room_id)?;
                let chain_id = if start_new_round
                    || (origin_class == "owner" && room.state == "IDLE" && !handoff_flag)
                {
                    open_fresh_chain_tx(tx, &mut room, now)?
                } else {
                    ensure_active_chain_tx(tx, &mut room, now)?
                };

                let next_turn_seq = room.turn_seq + 1;
                let msg_meta = RoomMessageMeta {
                    turn_seq: Some(next_turn_seq),
                    handoff_to: if room.mode == "pipeline" && (handoff_flag || to_bot_req.is_some())
                    {
                        to_bot_req.clone()
                    } else {
                        None
                    },
                    in_room_handoff: room.mode == "pipeline"
                        && (handoff_flag || to_bot_req.is_some()),
                    ..RoomMessageMeta::default()
                };
                let msg = insert_room_message_tx(
                    tx,
                    room_id,
                    Some(&chain_id),
                    &origin_class,
                    &author_ref,
                    &content,
                    now,
                    &msg_meta,
                )?;

                if room.mode == "pipeline" && (handoff_flag || to_bot_req.is_some()) {
                    if members.is_empty() {
                        return Err(DbError::InvalidInput {
                            code: "room_has_no_members",
                            message: "Pipeline room has no members".to_string(),
                        });
                    }
                    let from_bot = author_bot_id
                        .clone()
                        .or_else(|| room.turn_owner.clone())
                        .unwrap_or_else(|| members[0].clone());
                    let to_bot = if let Some(explicit_to) = to_bot_req {
                        if !members.contains(&explicit_to) {
                            return Err(DbError::InvalidInput {
                                code: "invalid_handoff_target",
                                message: format!(
                                    "Bot {explicit_to} is not a member of room {room_id}"
                                ),
                            });
                        }
                        explicit_to
                    } else {
                        let cur_idx = members.iter().position(|m| m == &from_bot).unwrap_or(0);
                        let next_idx = cur_idx + 1;
                        if next_idx >= members.len() {
                            let changed = tx.execute(
                                "UPDATE p4_rooms
                                 SET state = 'COMPLETED', turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
                                 WHERE room_id = ?2 AND turn_seq = ?3",
                                params![now, room.room_id, room.turn_seq],
                            )?;
                            if changed != 1 {
                                return Err(DbError::Conflict {
                                    code: "turn_seq_conflict",
                                    message: "Concurrent room update detected".to_string(),
                                });
                            }
                            tx.execute(
                                "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                                [&chain_id],
                            )?;
                            emit_room_message_event_tx(
                                tx,
                                room_id,
                                Some(&chain_id),
                                "COMPLETED",
                                next_turn_seq,
                                &msg,
                            )?;
                            emit_room_updated_event_tx(tx, room_id)?;
                            emit_room_completed_event_tx(
                                tx,
                                room_id,
                                Some(&chain_id),
                                next_turn_seq,
                                room.hops,
                            )?;
                            return Ok(msg);
                        }
                        members[next_idx].clone()
                    };
                    let halted = execute_pipeline_handoff_tx(
                        tx,
                        &mut room,
                        &members,
                        &from_bot,
                        &to_bot,
                        &brief_text,
                        now,
                    )?;
                    let final_state = if halted.is_some() {
                        "HALTED_LOOP"
                    } else {
                        room.state.as_str()
                    };
                    emit_room_message_event_tx(
                        tx,
                        room_id,
                        Some(&chain_id),
                        final_state,
                        next_turn_seq,
                        &msg,
                    )?;
                    if halted.is_none() {
                        emit_room_updated_event_tx(tx, room_id)?;
                    }
                } else {
                    let next_owner = if start_new_round {
                        members.first().cloned()
                    } else {
                        room.turn_owner
                            .clone()
                            .or_else(|| members.first().cloned())
                    };
                    let next_state = if next_owner.is_some()
                        && (start_new_round
                            || matches!(room.state.as_str(), "IDLE" | "AWAITING_OWNER"))
                    {
                        "TURN_ACTIVE"
                    } else if start_new_round {
                        "IDLE"
                    } else {
                        room.state.as_str()
                    };
                    let changed = tx.execute(
                        "UPDATE p4_rooms
                         SET state = ?1, turn_owner = ?2, turn_seq = turn_seq + 1, updated_at = ?3
                         WHERE room_id = ?4 AND turn_seq = ?5",
                        params![next_state, next_owner, now, room.room_id, room.turn_seq],
                    )?;
                    if changed != 1 {
                        return Err(DbError::Conflict {
                            code: "turn_seq_conflict",
                            message: "Concurrent room update detected".to_string(),
                        });
                    }
                    emit_room_message_event_tx(
                        tx,
                        room_id,
                        Some(&chain_id),
                        next_state,
                        next_turn_seq,
                        &msg,
                    )?;
                    emit_room_updated_event_tx(tx, room_id)?;
                }
                Ok(msg)
            })?;
            let row = load_room_row(conn, room_id)?;
            let mut out = serialize_room_summary(conn, &row, true)?;
            if let Some(map) = out.as_object_mut() {
                map.insert("message".to_string(), msg);
            }
            Ok(out)
        })
    }

    /// Advances a bounded `pipeline` or `standup` room turn deterministically with `turn_seq` CAS.
    pub fn advance_p4_room(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        let now = now_millis();
        let from_override = body
            .get("fromBotId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let to_override = body
            .get("handoffToBotId")
            .or_else(|| body.get("toBotId"))
            .or_else(|| body.get("targetBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let content_opt = body
            .get("content")
            .or_else(|| body.get("brief"))
            .or_else(|| body.get("message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        self.with_conn(|conn| {
            let halted_reason = with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                ensure_room_mutable(&room.state)?;
                verify_turn_seq_cas(body, room.turn_seq)?;
                let members = load_room_members(tx, room_id)?;
                if members.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "room_has_no_members",
                        message: format!("Room {room_id} has no members"),
                    });
                }

                if room.mode == "standup" {
                    let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                    let idx = usize::try_from(room.standup_next_index).unwrap_or(0);
                    let next_turn_seq = room.turn_seq + 1;
                    if idx >= members.len() {
                        let changed = tx.execute(
                            "UPDATE p4_rooms
                             SET state = 'COMPLETED', turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
                             WHERE room_id = ?2 AND turn_seq = ?3",
                            params![now, room.room_id, room.turn_seq],
                        )?;
                        if changed != 1 {
                            return Err(DbError::Conflict {
                                code: "turn_seq_conflict",
                                message: "Concurrent room update detected".to_string(),
                            });
                        }
                        tx.execute(
                            "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                            [&chain_id],
                        )?;
                        emit_room_updated_event_tx(tx, room_id)?;
                        emit_room_completed_event_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            next_turn_seq,
                            room.hops,
                        )?;
                        return Ok(None);
                    }
                    let speaker = &members[idx];
                    let inserted_msg = if let Some(body_text) = content_opt.as_deref() {
                        let meta = RoomMessageMeta {
                            hop: u32::try_from(idx + 1).ok(),
                            turn_seq: Some(next_turn_seq),
                            ..RoomMessageMeta::default()
                        };
                        Some(insert_room_message_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            "bot",
                            speaker,
                            body_text,
                            now,
                            &meta,
                        )?)
                    } else {
                        None
                    };
                    let next_idx = idx + 1;
                    let (next_state, next_owner): (&str, Option<&str>) =
                        if next_idx >= members.len() {
                            ("COMPLETED", None)
                        } else {
                            ("TURN_ACTIVE", Some(members[next_idx].as_str()))
                        };
                    let changed = tx.execute(
                        "UPDATE p4_rooms
                         SET state = ?1,
                             turn_owner = ?2,
                             standup_next_index = ?3,
                             turn_seq = turn_seq + 1,
                             updated_at = ?4
                         WHERE room_id = ?5 AND turn_seq = ?6",
                        params![
                            next_state,
                            next_owner,
                            next_idx as i64,
                            now,
                            room.room_id,
                            room.turn_seq
                        ],
                    )?;
                    if changed != 1 {
                        return Err(DbError::Conflict {
                            code: "turn_seq_conflict",
                            message: "Concurrent room update detected".to_string(),
                        });
                    }
                    if next_state == "COMPLETED" {
                        tx.execute(
                            "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                            [&chain_id],
                        )?;
                    }
                    if let Some(msg) = inserted_msg.as_ref() {
                        emit_room_message_event_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            next_state,
                            next_turn_seq,
                            msg,
                        )?;
                    }
                    emit_room_updated_event_tx(tx, room_id)?;
                    if next_state == "COMPLETED" {
                        emit_room_completed_event_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            next_turn_seq,
                            room.hops,
                        )?;
                    }
                    return Ok(None);
                }

                if room.mode == "pipeline" {
                    let from_bot = from_override
                        .clone()
                        .or_else(|| room.turn_owner.clone())
                        .unwrap_or_else(|| {
                            let idx = usize::try_from(room.pending_pipeline_index)
                                .unwrap_or(0)
                                .min(members.len() - 1);
                            members[idx].clone()
                        });
                    let next_turn_seq = room.turn_seq + 1;
                    let to_bot = if let Some(explicit_to) = to_override.clone() {
                        if !members.contains(&explicit_to) {
                            return Err(DbError::InvalidInput {
                                code: "invalid_handoff_target",
                                message: format!(
                                    "Bot {explicit_to} is not a member of room {room_id}"
                                ),
                            });
                        }
                        explicit_to
                    } else if room.state == "IDLE" && room.hops == 0 && room.turn_owner.is_none() {
                        let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                        if members.len() == 1 {
                            let inserted_msg = if let Some(txt) = content_opt.as_deref() {
                                let meta = RoomMessageMeta {
                                    hop: Some(1),
                                    turn_seq: Some(next_turn_seq),
                                    ..RoomMessageMeta::default()
                                };
                                Some(insert_room_message_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "bot",
                                    &members[0],
                                    txt,
                                    now,
                                    &meta,
                                )?)
                            } else {
                                None
                            };
                            let changed = tx.execute(
                                "UPDATE p4_rooms
                                 SET state = 'COMPLETED', turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
                                 WHERE room_id = ?2 AND turn_seq = ?3",
                                params![now, room.room_id, room.turn_seq],
                            )?;
                            if changed != 1 {
                                return Err(DbError::Conflict {
                                    code: "turn_seq_conflict",
                                    message: "Concurrent room update detected".to_string(),
                                });
                            }
                            tx.execute(
                                "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                                [&chain_id],
                            )?;
                            if let Some(msg) = inserted_msg.as_ref() {
                                emit_room_message_event_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "COMPLETED",
                                    next_turn_seq,
                                    msg,
                                )?;
                            }
                            emit_room_updated_event_tx(tx, room_id)?;
                            emit_room_completed_event_tx(
                                tx,
                                room_id,
                                Some(&chain_id),
                                next_turn_seq,
                                room.hops,
                            )?;
                            return Ok(None);
                        }
                        members[1].clone()
                    } else {
                        let cur_idx = members.iter().position(|m| m == &from_bot).unwrap_or(0);
                        let next_idx = cur_idx + 1;
                        if next_idx >= members.len() {
                            let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                            let inserted_msg = if let Some(txt) = content_opt.as_deref() {
                                let meta = RoomMessageMeta {
                                    hop: u32::try_from(room.hops + 1).ok(),
                                    turn_seq: Some(next_turn_seq),
                                    ..RoomMessageMeta::default()
                                };
                                Some(insert_room_message_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "bot",
                                    &from_bot,
                                    txt,
                                    now,
                                    &meta,
                                )?)
                            } else {
                                None
                            };
                            let changed = tx.execute(
                                "UPDATE p4_rooms
                                 SET state = 'COMPLETED', turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
                                 WHERE room_id = ?2 AND turn_seq = ?3",
                                params![now, room.room_id, room.turn_seq],
                            )?;
                            if changed != 1 {
                                return Err(DbError::Conflict {
                                    code: "turn_seq_conflict",
                                    message: "Concurrent room update detected".to_string(),
                                });
                            }
                            tx.execute(
                                "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                                [&chain_id],
                            )?;
                            if let Some(msg) = inserted_msg.as_ref() {
                                emit_room_message_event_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "COMPLETED",
                                    next_turn_seq,
                                    msg,
                                )?;
                            }
                            emit_room_updated_event_tx(tx, room_id)?;
                            emit_room_completed_event_tx(
                                tx,
                                room_id,
                                Some(&chain_id),
                                next_turn_seq,
                                room.hops,
                            )?;
                            return Ok(None);
                        }
                        members[next_idx].clone()
                    };

                    let brief_text = content_opt.clone().unwrap_or_default();
                    let halted = execute_pipeline_handoff_tx(
                        tx,
                        &mut room,
                        &members,
                        &from_bot,
                        &to_bot,
                        &brief_text,
                        now,
                    )?;
                    if halted.is_none() {
                        if let Some(txt) = content_opt.as_deref() {
                            let meta = RoomMessageMeta {
                                hop: u32::try_from(room.hops).ok(),
                                turn_seq: Some(room.turn_seq),
                                handoff_to: Some(to_bot.clone()),
                                in_room_handoff: true,
                                ..RoomMessageMeta::default()
                            };
                            let msg = insert_room_message_tx(
                                tx,
                                room_id,
                                room.active_chain_id.as_deref(),
                                "bot",
                                &from_bot,
                                txt,
                                now,
                                &meta,
                            )?;
                            emit_room_message_event_tx(
                                tx,
                                room_id,
                                room.active_chain_id.as_deref(),
                                &room.state,
                                room.turn_seq,
                                &msg,
                            )?;
                        }
                        emit_room_updated_event_tx(tx, room_id)?;
                    }
                    return Ok(halted);
                }

                let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                let next_turn_seq = room.turn_seq + 1;
                let next_owner = to_override.or_else(|| members.first().cloned());
                let inserted_msg = if let Some(txt) = content_opt.as_deref() {
                    let author = from_override
                        .as_deref()
                        .or(room.turn_owner.as_deref())
                        .unwrap_or("coordinator");
                    let meta = RoomMessageMeta {
                        turn_seq: Some(next_turn_seq),
                        handoff_to: next_owner.clone(),
                        in_room_handoff: next_owner.is_some(),
                        ..RoomMessageMeta::default()
                    };
                    Some(insert_room_message_tx(
                        tx,
                        room_id,
                        Some(&chain_id),
                        "bot",
                        author,
                        txt,
                        now,
                        &meta,
                    )?)
                } else {
                    None
                };
                let changed = tx.execute(
                    "UPDATE p4_rooms
                     SET state = 'TURN_ACTIVE', turn_owner = ?1, turn_seq = turn_seq + 1, updated_at = ?2
                     WHERE room_id = ?3 AND turn_seq = ?4",
                    params![next_owner, now, room.room_id, room.turn_seq],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "turn_seq_conflict",
                        message: "Concurrent room update detected".to_string(),
                    });
                }
                if let Some(msg) = inserted_msg.as_ref() {
                    emit_room_message_event_tx(
                        tx,
                        room_id,
                        Some(&chain_id),
                        "TURN_ACTIVE",
                        next_turn_seq,
                        msg,
                    )?;
                }
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(None)
            })?;
            let row = load_room_row(conn, room_id)?;
            let mut out = serialize_room_summary(conn, &row, true)?;
            if let Some(reason) = halted_reason
                && let Some(map) = out.as_object_mut()
            {
                map.insert("haltReason".to_string(), json!(reason));
                map.insert("haltedReason".to_string(), json!(reason));
            }
            Ok(out)
        })
    }

    /// Halts a room immediately with optional CAS `turnSeq` check.
    pub fn halt_p4_room(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        let now = now_millis();
        let target_state = match body.get("state").and_then(Value::as_str) {
            Some("HALTED_BUDGET") => "HALTED_BUDGET",
            Some("ESTOPPED") => "ESTOPPED",
            _ => "HALTED_LOOP",
        };
        let reason = body
            .get("reason")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("manual_halt")
            .to_string();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                verify_turn_seq_cas(body, room.turn_seq)?;
                if room.state == "ARCHIVED" {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                let changed = tx.execute(
                    "UPDATE p4_rooms
                     SET state = ?1, turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?2
                     WHERE room_id = ?3 AND turn_seq = ?4",
                    params![target_state, now, room.room_id, room.turn_seq],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "turn_seq_conflict",
                        message: "Concurrent room update detected".to_string(),
                    });
                }
                if let Some(cid) = room.active_chain_id.as_deref() {
                    tx.execute(
                        "UPDATE p4_room_chains SET status = 'halted' WHERE chain_id = ?1",
                        [cid],
                    )?;
                }
                set_room_meta_tx(tx, room_id, "halt_reason", Some(&reason))?;
                append_event_on_conn(
                    tx,
                    None,
                    "room.halted",
                    &json!({
                        "roomId": room_id,
                        "state": target_state,
                        "reason": reason,
                        "haltReason": reason,
                    }),
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            let mut out = serialize_room_summary(conn, &row, true)?;
            if let Some(map) = out.as_object_mut() {
                map.insert("haltReason".to_string(), json!(reason));
                map.insert("haltedReason".to_string(), json!(reason));
            }
            Ok(out)
        })
    }

    /// Archives a room with optional CAS `turnSeq` check.
    pub fn archive_p4_room(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                verify_turn_seq_cas(body, room.turn_seq)?;
                let changed = tx.execute(
                    "UPDATE p4_rooms
                     SET state = 'ARCHIVED', archived_at = COALESCE(archived_at, ?1),
                         turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
                     WHERE room_id = ?2 AND turn_seq = ?3",
                    params![now, room.room_id, room.turn_seq],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "turn_seq_conflict",
                        message: "Concurrent room update detected".to_string(),
                    });
                }
                if let Some(cid) = room.active_chain_id.as_deref() {
                    tx.execute(
                        "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                        [cid],
                    )?;
                }
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, true)
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn test_db() -> DeskDb {
        let migrations =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        DeskDb::open_in_memory(Some(&migrations)).expect("open in-memory db")
    }

    #[test]
    fn canonical_wire_fields_starter_prompt_followup_and_patch_work() {
        let db = test_db();
        let created = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-wire-1",
                "name": "Architecture Review",
                "mode": "pipeline",
                "memberBotIds": ["bot-codex", "bot-claude"],
                "starterPrompt": "Review caching options."
            }))
            .expect("create room with starterPrompt");
        assert_eq!(created["starterPrompt"], "Review caching options.");
        assert_eq!(created["state"], "TURN_ACTIVE");
        assert_eq!(created["turnOwner"], "bot-codex");
        assert_eq!(created["hopCount"], 0);
        let msgs = created["messages"].as_array().expect("messages");
        assert_eq!(msgs.len(), 1);
        assert!(msgs[0]["messageId"].as_str().is_some_and(|s| !s.is_empty()));
        assert_eq!(msgs[0]["senderRole"], "user");
        assert!(msgs[0]["senderBotId"].is_null());
        assert_eq!(msgs[0]["content"], "Review caching options.");

        let first_chain = created["activeChainId"]
            .as_str()
            .expect("first chain")
            .to_string();

        let bot_reply = db
            .commit_p4_room_bot_turn(&RoomBotTurnCommit {
                room_id: "room-wire-1".to_string(),
                expected_chain_id: Some(first_chain.clone()),
                bot_id: "bot-codex".to_string(),
                content: "Option A uses local LRU.".to_string(),
                provider: Some("codex".to_string()),
                model: Some("gpt-5.4".to_string()),
                handoff_summary: Some("Proposed LRU option".to_string()),
                status: "done".to_string(),
                tool_events: Vec::new(),
                next: RoomTurnNext::Completed,
            })
            .expect("commit bot turn");
        assert_eq!(bot_reply.room["state"], "COMPLETED");
        assert_eq!(bot_reply.message["senderRole"], "assistant");
        assert_eq!(bot_reply.message["senderBotId"], "bot-codex");
        assert_eq!(bot_reply.message["content"], "Option A uses local LRU.");
        assert_eq!(bot_reply.message["provider"], "codex");
        assert_eq!(bot_reply.message["model"], "gpt-5.4");

        let followup = db
            .send_p4_room_message(
                "room-wire-1",
                &json!({ "content": "Now compare Redis vs SQLite." }),
            )
            .expect("follow-up after COMPLETED");
        assert_eq!(followup["state"], "TURN_ACTIVE");
        assert_eq!(followup["hopCount"], 0);
        assert_ne!(
            followup["activeChainId"].as_str(),
            Some(first_chain.as_str())
        );
        assert_eq!(followup["message"]["senderRole"], "user");
        assert_eq!(followup["message"]["content"], "Now compare Redis vs SQLite.");

        let patched = db
            .update_p4_room(
                "room-wire-1",
                &json!({
                    "title": "Caching Deep Dive",
                    "botIds": ["bot-claude", "bot-codex", "bot-agy"],
                    "mode": "standup",
                    "maxHops": 4
                }),
            )
            .expect("patch room");
        assert_eq!(patched["name"], "Caching Deep Dive");
        assert_eq!(patched["mode"], "standup");
        assert_eq!(patched["maxHops"], 4);
        assert_eq!(
            patched["members"],
            json!(["bot-claude", "bot-codex", "bot-agy"])
        );

        let halted = db
            .halt_p4_room("room-wire-1", &json!({ "reason": "user_clicked_stop" }))
            .expect("halt room");
        assert_eq!(halted["state"], "HALTED_LOOP");
        assert_eq!(halted["haltReason"], "user_clicked_stop");
        let fetched = db.get_p4_room("room-wire-1").expect("refetch halted room");
        assert_eq!(fetched["haltReason"], "user_clicked_stop");
    }

    #[test]
    fn standup_advance_without_content_emits_no_stub_message() {
        let db = test_db();
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-no-stub",
            "name": "Daily",
            "mode": "standup",
            "members": ["bot-a"]
        }))
        .expect("create standup");
        let done = db
            .advance_p4_room("room-no-stub", &json!({}))
            .expect("advance standup");
        assert_eq!(done["state"], "COMPLETED");
        assert_eq!(done["messages"].as_array().expect("messages").len(), 0);
    }
}
