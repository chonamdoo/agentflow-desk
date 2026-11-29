use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::write::{
    append_event_on_conn, list_qa_requests_for_room_on_conn, new_uuid, now_millis,
    sha256_lower_hex, with_write_tx,
};

const PIPELINE_MAX_HOPS: i64 = 6;
const MAX_VISITS_PER_BOT: i64 = 2;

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

fn load_room_messages(conn: &Connection, room_id: &str) -> Result<Vec<Value>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT msg_id, room_id, chain_id, origin_class, author_ref, taint, body_text, body_sha256, created_at, seq_order
         FROM p4_room_messages WHERE room_id = ?1 ORDER BY seq_order ASC",
    )?;
    let rows = stmt
        .query_map([room_id], |r| {
            Ok(json!({
                "msgId": r.get::<_, String>(0)?,
                "roomId": r.get::<_, String>(1)?,
                "chainId": r.get::<_, Option<String>>(2)?,
                "originClass": r.get::<_, String>(3)?,
                "authorRef": r.get::<_, String>(4)?,
                "taint": r.get::<_, i64>(5)?,
                "bodyText": r.get::<_, String>(6)?,
                "bodySha256": r.get::<_, String>(7)?,
                "createdAt": r.get::<_, i64>(8)?,
                "seqOrder": r.get::<_, i64>(9)?,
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
        "hops": row.hops,
        "maxHops": row.max_hops,
        "standupNextIndex": row.standup_next_index,
        "pendingPipelineIndex": row.pending_pipeline_index,
        "chainTokenBudget": row.chain_token_budget,
        "activeChainId": row.active_chain_id,
        "activeChainStatus": active_chain_status(&row.state),
        "interruptRequested": row.interrupt_requested,
        "inRoomHandoff": in_room_handoff,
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
        "UPDATE p4_rooms SET active_chain_id = ?1, updated_at = ?2 WHERE room_id = ?3",
        params![chain_id, now_ms, room.room_id],
    )?;
    room.active_chain_id = Some(chain_id.clone());
    Ok(chain_id)
}

fn insert_room_message_tx(
    tx: &Connection,
    room_id: &str,
    chain_id: Option<&str>,
    origin_class: &str,
    author_ref: &str,
    body_text: &str,
    now_ms: i64,
) -> Result<Value, DbError> {
    let msg_id = format!("rmsg_{}", new_uuid());
    let seq_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq_order), -1) + 1 FROM p4_room_messages WHERE room_id = ?1",
        [room_id],
        |r| r.get(0),
    )?;
    let body_sha = sha256_lower_hex(body_text.as_bytes());
    tx.execute(
        "INSERT INTO p4_room_messages (
            msg_id, room_id, chain_id, origin_class, author_ref, taint,
            body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
         ) VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8, NULL, ?9, ?10)",
        params![
            msg_id,
            room_id,
            chain_id,
            origin_class,
            author_ref,
            format!("msg:{msg_id}"),
            body_text,
            body_sha,
            now_ms,
            seq_order,
        ],
    )?;
    Ok(json!({
        "msgId": msg_id,
        "roomId": room_id,
        "chainId": chain_id,
        "originClass": origin_class,
        "authorRef": author_ref,
        "taint": 0,
        "bodyText": body_text,
        "bodySha256": body_sha,
        "createdAt": now_ms,
        "seqOrder": seq_order,
    }))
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
    let seq_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq_order), -1) + 1 FROM p4_room_owner_cards WHERE room_id = ?1",
        [&room.room_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO p4_room_owner_cards (
            card_id, kind, room_id, chain_id, reason, bot_id, prompt, created_at, seq_order
         ) VALUES (?1, 'halted_loop', ?2, ?3, ?4, ?5, NULL, ?6, ?7)",
        params![
            format!("card_{}", new_uuid()),
            room.room_id,
            chain_id,
            reason,
            bot_id,
            now_ms,
            seq_order,
        ],
    )?;
    append_event_on_conn(
        tx,
        None,
        "room.halted_loop",
        &json!({ "roomId": room.room_id, "chainId": chain_id, "reason": reason }),
    )?;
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
    Ok(None)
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
                    let is_coord = serialized.get("coordinatorBotId").and_then(Value::as_str) == Some(bid);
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

    /// Creates or updates a bounded multi-bot room with ordered members.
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
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Room")
            .to_string();
        let mode = match body.get("mode").and_then(Value::as_str) {
            None => "coordinator",
            Some(m) if matches!(m, "pipeline" | "coordinator" | "standup") => m,
            Some(other) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_room_mode",
                    message: format!("Invalid room mode: {other}"),
                });
            }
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
        let requested_max_hops = body
            .get("maxHops")
            .and_then(Value::as_i64)
            .unwrap_or(PIPELINE_MAX_HOPS);
        let max_hops = if mode == "pipeline" {
            requested_max_hops.clamp(1, PIPELINE_MAX_HOPS)
        } else {
            requested_max_hops.clamp(1, 20)
        };
        let chain_token_budget = body
            .get("chainTokenBudget")
            .and_then(Value::as_i64)
            .filter(|&v| v > 0)
            .unwrap_or(50_000);

        let raw_members = body
            .get("memberBotIds")
            .or_else(|| body.get("members"))
            .and_then(Value::as_array);
        let mut members = Vec::new();
        let mut seen = HashSet::new();
        if let Some(arr) = raw_members {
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
        }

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
                Ok(())
            })?;
            let row = load_room_row(conn, &room_id)?;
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

    /// Appends a message to a room with `turn_seq` CAS check and optional handoff routing.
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
            .get("botId")
            .or_else(|| body.get("authorBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let origin_class = body
            .get("originClass")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "owner" | "bot" | "guest" | "external" | "system"))
            .unwrap_or_else(|| if author_bot_id.is_some() { "bot" } else { "owner" })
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
            .get("toBotId")
            .or_else(|| body.get("targetBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let handoff_flag = body.get("handoff").and_then(Value::as_bool) == Some(true);
        let brief_text = body
            .get("brief")
            .and_then(Value::as_str)
            .unwrap_or(&content)
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            let msg = with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                ensure_room_mutable(&room.state)?;
                verify_turn_seq_cas(body, room.turn_seq)?;
                let members = load_room_members(tx, room_id)?;
                let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                let msg = insert_room_message_tx(
                    tx,
                    room_id,
                    Some(&chain_id),
                    &origin_class,
                    &author_ref,
                    &content,
                    now,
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
                                message: format!("Bot {explicit_to} is not a member of room {room_id}"),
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
                            return Ok(msg);
                        }
                        members[next_idx].clone()
                    };
                    let _ = execute_pipeline_handoff_tx(
                        tx,
                        &mut room,
                        &members,
                        &from_bot,
                        &to_bot,
                        &brief_text,
                        now,
                    )?;
                } else {
                    let next_owner = room
                        .turn_owner
                        .clone()
                        .or_else(|| members.first().cloned());
                    let next_state = if room.state == "IDLE" && next_owner.is_some() {
                        "TURN_ACTIVE"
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
            .get("toBotId")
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
                        return Ok(None);
                    }
                    let speaker = &members[idx];
                    let body_text = content_opt
                        .clone()
                        .unwrap_or_else(|| format!("Standup update from {speaker}"));
                    insert_room_message_tx(
                        tx,
                        room_id,
                        Some(&chain_id),
                        "bot",
                        speaker,
                        &body_text,
                        now,
                    )?;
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
                    let to_bot = if let Some(explicit_to) = to_override.clone() {
                        if !members.contains(&explicit_to) {
                            return Err(DbError::InvalidInput {
                                code: "invalid_handoff_target",
                                message: format!("Bot {explicit_to} is not a member of room {room_id}"),
                            });
                        }
                        explicit_to
                    } else if room.state == "IDLE" && room.hops == 0 && room.turn_owner.is_none() {
                        let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                        if members.len() == 1 {
                            if let Some(txt) = content_opt.as_deref() {
                                insert_room_message_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "bot",
                                    &members[0],
                                    txt,
                                    now,
                                )?;
                            }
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
                            return Ok(None);
                        }
                        members[1].clone()
                    } else {
                        let cur_idx = members.iter().position(|m| m == &from_bot).unwrap_or(0);
                        let next_idx = cur_idx + 1;
                        if next_idx >= members.len() {
                            let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                            if let Some(txt) = content_opt.as_deref() {
                                insert_room_message_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "bot",
                                    &from_bot,
                                    txt,
                                    now,
                                )?;
                            }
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
                    if halted.is_none() && let Some(txt) = content_opt.as_deref() {
                        insert_room_message_tx(
                            tx,
                            room_id,
                            room.active_chain_id.as_deref(),
                            "bot",
                            &from_bot,
                            txt,
                            now,
                        )?;
                    }
                    return Ok(halted);
                }

                let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                let next_owner = to_override.or_else(|| members.first().cloned());
                if let Some(txt) = content_opt.as_deref() {
                    let author = from_override
                        .as_deref()
                        .or(room.turn_owner.as_deref())
                        .unwrap_or("coordinator");
                    insert_room_message_tx(tx, room_id, Some(&chain_id), "bot", author, txt, now)?;
                }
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
                Ok(None)
            })?;
            let row = load_room_row(conn, room_id)?;
            let mut out = serialize_room_summary(conn, &row, true)?;
            if let Some(reason) = halted_reason
                && let Some(map) = out.as_object_mut()
            {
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
                append_event_on_conn(
                    tx,
                    None,
                    "room.halted",
                    &json!({ "roomId": room_id, "state": target_state, "reason": reason }),
                )?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            let mut out = serialize_room_summary(conn, &row, true)?;
            if let Some(map) = out.as_object_mut() {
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
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, true)
        })
    }
}
