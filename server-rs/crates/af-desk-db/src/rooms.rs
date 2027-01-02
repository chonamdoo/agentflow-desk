use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

#[path = "room_reply.rs"]
pub mod reply;
#[path = "room_sender.rs"]
pub mod sender;

use af_redact::{SecretVerdict, inspect_chat_markdown_for_persistence};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::bot_policy::{
    ActionClass, ActionTarget, AutonomyLevel, BotGuard, BotState, GuardMode, PolicyDecision,
    PolicySnapshot, RegisteredTool, TargetKind, ToolEnvelopeV1, ToolRoute, decide,
};
use crate::migrate::{DbError, DeskDb};
use crate::write::{
    append_event_on_conn, count_qa_requests_for_room_on_conn, list_qa_requests_for_room_on_conn,
    new_uuid, now_millis, sha256_lower_hex, with_write_tx,
};

/// Maximum hops allowed in a bounded multi-bot pipeline chain.
pub const PIPELINE_MAX_HOPS: i64 = 6;

/// Maximum visits per bot allowed in a single room execution chain.
pub const MAX_VISITS_PER_BOT: i64 = 2;

pub fn register_room_attachment_tx(
    tx: &Connection,
    room_id: &str,
    attachment: &crate::write_sessions::RegisterArtifactParams<'_>,
) -> Result<(), DbError> {
    DeskDb::register_chat_attachment_tx(tx, room_id, attachment)
}

pub fn set_room_attachment_image_number_tx(
    tx: &Connection,
    room_id: &str,
    artifact_id: &str,
    image_number: Option<u32>,
) -> Result<(), DbError> {
    let encoded = match image_number {
        Some(num) => num.to_string(),
        None => "0".to_string(),
    };
    set_room_meta_tx(
        tx,
        room_id,
        &format!("att_img_num:{artifact_id}"),
        Some(&encoded),
    )
}

pub use crate::read_bots::{is_room_eligible_bot_fields, is_schedule_only_bot_fields};

fn validate_room_members_tx(
    tx: &Connection,
    members: &[String],
    coordinator: Option<&str>,
    require_all: bool,
) -> Result<(), DbError> {
    if let Some(id) = coordinator
        && !members.iter().any(|member| member == id)
    {
        return Err(DbError::InvalidInput {
            code: "room_coordinator_not_member",
            message: format!("Select a coordinator from the room members instead of {id}"),
        });
    }
    let mut lookup = tx.prepare_cached(
        "SELECT slug, kind, role, state, origin_template_id FROM bots WHERE bot_id = ?1",
    )?;
    for bot_id in members {
        let row: Option<(String, String, String, String, Option<String>)> = lookup
            .query_row([bot_id], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })
            .optional()?;
        let Some((slug, kind, role, state, origin_template_id)) = row else {
            return Err(DbError::InvalidInput {
                code: "room_member_not_found",
                message: format!("Unknown room member {bot_id}; replace the room roster"),
            });
        };
        if require_all || coordinator == Some(bot_id.as_str()) {
            if state == "paused" {
                return Err(DbError::Conflict {
                    code: "scope_paused",
                    message: format!("Resume {bot_id} or select an active member"),
                });
            }
            crate::read_bots::ensure_bot_exec_host_local_ready_on_conn(tx, bot_id)?;
        }
        if !is_room_eligible_bot_fields(&slug, &kind, &role, &state, origin_template_id.as_deref())
        {
            let reason = if matches!(state.trim(), "archived" | "estopped") {
                format!("Bot {bot_id} ({slug}) cannot join a group room while {state}")
            } else {
                format!("Schedule-only bot {bot_id} ({slug}) cannot be invited to a group room")
            };
            return Err(DbError::InvalidInput {
                code: "room_member_not_eligible",
                message: reason,
            });
        }
    }
    Ok(())
}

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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_target: Option<Value>,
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
    pub taint: i64,
    pub active_chain_tokens_used: i64,
    pub active_chain_token_budget: i64,
    pub members: Vec<String>,
    pub messages: Vec<Value>,
    pub chain_visits: BTreeMap<String, i64>,
}

/// Structured action proposal emitted by a bot turn and persisted as an owner card.
#[derive(Debug, Clone)]
pub struct RoomActionProposalInsert {
    pub reason: String,
    pub prompt: Option<String>,
    pub options_json: String,
    pub evidence_json: Option<String>,
    pub expires_at: Option<i64>,
}

/// Result returned after settling a room action proposal owner card.
#[derive(Debug, Clone)]
pub struct RoomOwnerCardSettlement {
    pub card: Value,
    pub room: Value,
}

/// Next state transition requested after committing a bot turn in a multi-bot room.
#[derive(Debug, Clone)]
pub enum RoomTurnNext {
    NextBot {
        bot_id: String,
        brief: String,
        record_handoff: bool,
    },
    Skipped {
        outcome: String,
        retry_after: Option<String>,
        next_bot_id: Option<String>,
    },
    Completed,
    AwaitingOwner {
        reason: String,
        prompt: Option<String>,
    },
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RoomSendMode {
    Default,
    Steer,
    StopAndSend,
    Queue,
}

/// Parameters for atomically committing a single executed bot turn to a room.
#[derive(Debug, Clone)]
pub struct RoomBotTurnCommit {
    pub room_id: String,
    pub expected_chain_id: Option<String>,
    pub expected_turn_seq: Option<i64>,
    pub expected_turn_progress: Option<(i64, i64)>,
    pub bot_id: String,
    pub content: String,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub handoff_summary: Option<String>,
    pub status: String,
    pub tool_events: Vec<Value>,
    pub tokens_used: i64,
    pub duration_ms: Option<i64>,
    pub action_proposal: Option<RoomActionProposalInsert>,
    pub next: RoomTurnNext,
}

pub(crate) fn sanitize_isolated_workspace_segment(raw: &str, fallback: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(48)
        .collect();
    if cleaned.is_empty() {
        return fallback.to_string();
    }
    if cleaned == raw {
        return cleaned;
    }
    let digest = Sha256::digest(raw.as_bytes());
    let mut suffix = String::with_capacity(8);
    for b in &digest[..4] {
        use std::fmt::Write;
        let _ = write!(&mut suffix, "{b:02x}");
    }
    format!("{cleaned}-{suffix}")
}

pub(crate) fn resolve_isolated_workspace_path(
    data_dir: &Path,
    kind: &str,
    scope_id: &str,
) -> PathBuf {
    let resolved = fs::canonicalize(data_dir).unwrap_or_else(|_| data_dir.to_path_buf());
    let name = resolved
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("agentflow-desk");
    let root = match resolved.parent().filter(|p| !p.as_os_str().is_empty()) {
        Some(parent) => parent.join(format!("{name}-workspaces")),
        None => std::env::temp_dir().join(format!("{name}-workspaces")),
    };
    let target = root
        .join(sanitize_isolated_workspace_segment(kind, "misc"))
        .join(sanitize_isolated_workspace_segment(scope_id, "default"));
    fs::canonicalize(&target).unwrap_or(target)
}

pub fn resolve_room_workspace_path(data_dir: &Path, room_id: &str) -> PathBuf {
    resolve_isolated_workspace_path(data_dir, "rooms", room_id)
}

pub fn room_workspace_label(workspace_path: &Path, fallback: &str) -> String {
    workspace_path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

pub fn attach_room_workspace_fields(room: &mut Value, data_dir: &Path) {
    let Some(room_id) = room
        .get("roomId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
    else {
        return;
    };
    let workspace_path = resolve_room_workspace_path(data_dir, &room_id);
    let workspace_label = room_workspace_label(&workspace_path, &room_id);
    if let Some(map) = room.as_object_mut() {
        map.insert(
            "workspacePath".to_string(),
            Value::String(workspace_path.display().to_string()),
        );
        map.insert("workspaceLabel".to_string(), Value::String(workspace_label));
    }
}

/// Result returned after committing a bot turn to a room.
#[derive(Debug, Clone)]
pub struct RoomBotTurnOutcome {
    pub room: Value,
    pub message: Value,
    pub halted_reason: Option<String>,
    pub next_bot_id: Option<String>,
    pub created_card_ids: Vec<String>,
}

pub(crate) struct RoomRow {
    pub(crate) room_id: String,
    pub(crate) name: String,
    pub(crate) mode: String,
    pub(crate) coordinator_bot_id: Option<String>,
    pub(crate) state: String,
    pub(crate) turn_owner: Option<String>,
    pub(crate) turn_seq: i64,
    pub(crate) turn_deadline: Option<i64>,
    pub(crate) policy_epoch: i64,
    pub(crate) max_hops: i64,
    pub(crate) chain_token_budget: i64,
    pub(crate) active_chain_id: Option<String>,
    pub(crate) pending_pipeline_index: i64,
    pub(crate) standup_next_index: i64,
    pub(crate) interrupt_requested: bool,
    pub(crate) hops: i64,
    pub(crate) archived_at: Option<i64>,
    pub(crate) preset_id: Option<String>,
    pub(crate) created_at: i64,
    pub(crate) updated_at: i64,
}

pub struct RoomSendKey {
    suffix: String,
    digest: String,
}

pub type RoomSendPublishHook<'a> = &'a mut dyn FnMut(&Connection) -> Result<Vec<String>, DbError>;

#[derive(Serialize, Deserialize)]
struct RoomSendReceipt<'a> {
    digest: &'a str,
    message: Option<&'a str>,
    queue: Option<&'a str>,
    steered: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    inactive_hold: bool,
}

pub(crate) fn room_send_suffix(actor: &str, id: &str) -> Result<String, DbError> {
    let key = sha256_lower_hex(&serde_json::to_vec(&(actor, id))?);
    Ok(format!("send:{key}"))
}

pub(crate) fn room_send_queue(
    conn: &Connection,
    room_id: &str,
    actor: &str,
    id: &str,
) -> Result<Option<Option<String>>, DbError> {
    let Some(raw) = load_room_meta(conn, room_id, &room_send_suffix(actor, id)?)? else {
        return Ok(None);
    };
    let receipt: RoomSendReceipt<'_> = serde_json::from_str(&raw)?;
    Ok((!receipt.inactive_hold).then(|| receipt.queue.map(str::to_owned)))
}

impl RoomSendKey {
    pub fn from_request(actor: &str, body: &mut Value) -> Result<Option<Self>, DbError> {
        let Some(raw) = body.get("clientMessageId").filter(|id| !id.is_null()) else {
            return Ok(None);
        };
        let id = raw
            .as_str()
            .filter(|id| !id.trim().is_empty() && id.len() <= 256)
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_client_message_id",
                message: "clientMessageId must be a nonempty string of at most 256 bytes"
                    .to_owned(),
            })?;
        let suffix = room_send_suffix(actor, id)?;
        body.sort_all_objects();
        let mut hash = Sha256::new();
        serde_json::to_writer(&mut hash, body)?;
        Ok(Some(Self {
            suffix,
            digest: format!("{:x}", hash.finalize()),
        }))
    }

    fn replay(&self, conn: &Connection, room_id: &str) -> Result<Option<Value>, DbError> {
        let Some(raw) = load_room_meta(conn, room_id, &self.suffix)? else {
            return Ok(None);
        };
        let receipt: RoomSendReceipt<'_> = serde_json::from_str(&raw)?;
        if receipt.digest != self.digest {
            return Err(DbError::Conflict {
                code: "room_message_id_conflict",
                message: "clientMessageId already identifies a different room request".to_owned(),
            });
        }
        if let Some(id) = receipt.queue {
            match crate::room_summary::replay_launch_state_on_conn(conn, room_id, id)? {
                Some(crate::room_summary::QueueLaunchState::Unknown) => {
                    return Err(DbError::Conflict {
                        code: "room_queue_launch_uncertain",
                        message: "Queued request execution outcome is unknown; re-check status before retrying".to_owned(),
                    });
                }
                Some(crate::room_summary::QueueLaunchState::Reserved) => {
                    return Err(DbError::Conflict {
                        code: "room_queue_launch_reserved",
                        message: "Queued request is currently reserved for execution".to_owned(),
                    });
                }
                Some(crate::room_summary::QueueLaunchState::Accepted) | None => {}
            }
        }
        let row = load_room_row(conn, room_id)?;
        let mut out = serialize_room_summary(conn, &row, true)?;
        out["duplicate"] = Value::Bool(true);
        out["steered"] = Value::Bool(receipt.steered);
        out["queued"] = Value::Bool(receipt.queue.is_some());
        out["message"] = receipt
            .message
            .map(|id| {
                out["messages"]
                    .as_array()
                    .and_then(|items| items.iter().find(|msg| msg["messageId"] == id))
                    .cloned()
                    .unwrap_or_else(|| json!({"messageId":id}))
            })
            .unwrap_or(Value::Null);
        if let Some(id) = receipt.queue {
            out["queueItem"] = out["queuedMessages"]
                .as_array()
                .and_then(|items| items.iter().find(|item| item["queueId"] == id))
                .cloned()
                .unwrap_or_else(|| json!({"queueId":id}));
        }
        Ok(Some(out))
    }
}

fn room_meta_key(room_id: &str, suffix: &str) -> String {
    format!("room:{room_id}:{suffix}")
}

pub(crate) fn load_room_meta(
    conn: &Connection,
    room_id: &str,
    suffix: &str,
) -> Result<Option<String>, DbError> {
    let key = room_meta_key(room_id, suffix);
    conn.query_row(
        "SELECT value FROM p4_room_meta WHERE key = ?1 LIMIT 1",
        [key],
        |r| r.get::<_, String>(0),
    )
    .optional()
    .map_err(DbError::from)
}

pub(crate) fn set_room_meta_tx(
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

pub(crate) fn load_room_row(conn: &Connection, room_id: &str) -> Result<RoomRow, DbError> {
    conn.query_row(
        "SELECT room_id, name, mode, coordinator_bot_id, state, turn_owner, turn_seq,
                turn_deadline, policy_epoch, max_hops, chain_token_budget, active_chain_id,
                pending_pipeline_index, standup_next_index, interrupt_requested,
                hops, archived_at, preset_id, created_at, updated_at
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
                created_at: r.get(18)?,
                updated_at: r.get(19)?,
            })
        },
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "room_not_found",
        message: format!("No room {room_id}"),
    })
}

pub(crate) fn load_room_members(conn: &Connection, room_id: &str) -> Result<Vec<String>, DbError> {
    let mut stmt =
        conn.prepare("SELECT bot_id FROM p4_room_members WHERE room_id = ?1 ORDER BY ordinal ASC")?;
    let rows = stmt
        .query_map([room_id], |r| r.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

pub(crate) fn active_room_member_on_conn(
    conn: &Connection,
    room_id: &str,
    bot_id: &str,
) -> Result<Option<Value>, DbError> {
    if !conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM p4_room_members WHERE room_id = ?1 AND bot_id = ?2)",
        params![room_id, bot_id],
        |r| r.get::<_, bool>(0),
    )? {
        return Ok(None);
    }
    let bot = match crate::read_bots::get_bot_on_conn(conn, bot_id) {
        Ok(bot) => bot,
        Err(DbError::NotFound { .. }) => return Ok(None),
        Err(err) => return Err(err),
    };
    if bot["botId"] != bot_id || bot["state"] != "active" || bot["roomEligible"] != true {
        return Ok(None);
    }
    match crate::read_bots::ensure_bot_exec_host_local_ready_on_conn(conn, bot_id) {
        Ok(_) => Ok(Some(bot)),
        Err(DbError::InvalidInput {
            code: "host_unavailable",
            ..
        }) => Ok(None),
        Err(err) => Err(err),
    }
}

fn canonical_sender_role(origin_class: &str) -> &str {
    match origin_class {
        "owner" => "user",
        "bot" => "assistant",
        other => other,
    }
}

fn origin_class_taint(origin_class: &str) -> i64 {
    match origin_class {
        "owner" | "bot" | "system" => 0,
        _ => 1,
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
    body_ref: &'a str,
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
        "bodyRef": input.body_ref,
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
        "durationMs": input.meta.duration_ms,
        "elapsedMs": input.meta.duration_ms,
        "replyTarget": input.meta.reply_target,
        "createdAt": input.created_at,
        "seqOrder": input.seq_order,
    })
}

pub(crate) fn map_room_message_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Value> {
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
    let body_ref: String = r.get(11)?;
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
        body_ref: &body_ref,
        body_sha256: &body_sha256,
        created_at,
        seq_order,
        meta: &meta,
    }))
}

fn load_room_messages(conn: &Connection, room_id: &str) -> Result<Vec<Value>, DbError> {
    let mut stmt = conn.prepare(
        "SELECT msg_id, room_id, chain_id, origin_class, author_ref, taint,
                body_text, body_sha256, envelope_xml, created_at, seq_order, body_ref
         FROM p4_room_messages WHERE room_id = ?1 ORDER BY seq_order ASC",
    )?;
    let rows = stmt
        .query_map([room_id], map_room_message_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

fn load_room_handoffs(conn: &Connection, chain_id: Option<&str>) -> Result<Vec<Value>, DbError> {
    let Some(cid) = chain_id else {
        return Ok(Vec::new());
    };
    let mut stmt = conn.prepare(
        "SELECT chain_id, hop, from_bot, to_bot, brief_sha256, normalized_brief_sha256, envelope_xml, created_at
         FROM p4_room_handoffs WHERE chain_id = ?1 ORDER BY hop ASC",
    )?;
    let rows = stmt
        .query_map([cid], |r| {
            let envelope_xml: String = r.get(6)?;
            Ok(json!({
                "chainId": r.get::<_, String>(0)?,
                "hop": r.get::<_, i64>(1)?,
                "fromBot": r.get::<_, String>(2)?,
                "toBot": r.get::<_, String>(3)?,
                "briefSha256": r.get::<_, String>(4)?,
                "normalizedBriefSha256": r.get::<_, String>(5)?,
                "hasEnvelopeXml": !envelope_xml.is_empty(),
                "createdAt": r.get::<_, i64>(7)?,
            }))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows)
}

struct ChainStateSnapshot {
    taint: i64,
    visits: BTreeMap<String, i64>,
    tokens_used: i64,
    token_budget: i64,
    root_principal: Option<String>,
}

fn load_chain_state(
    conn: &Connection,
    chain_id: Option<&str>,
    fallback_budget: i64,
) -> Result<ChainStateSnapshot, DbError> {
    let Some(cid) = chain_id else {
        return Ok(ChainStateSnapshot {
            taint: 0,
            visits: BTreeMap::new(),
            tokens_used: 0,
            token_budget: fallback_budget,
            root_principal: None,
        });
    };
    let hit: Option<(i64, String, i64, i64, String)> = conn
        .query_row(
            "SELECT taint, bot_visit_counts_json, tokens_used, token_budget, root_principal
             FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
            [cid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .optional()?;
    match hit {
        Some((taint, visits_raw, tokens_used, token_budget, root_principal)) => {
            let visits = serde_json::from_str(&visits_raw).unwrap_or_default();
            Ok(ChainStateSnapshot {
                taint,
                visits,
                tokens_used,
                token_budget,
                root_principal: (!root_principal.trim().is_empty()).then_some(root_principal),
            })
        }
        None => Ok(ChainStateSnapshot {
            taint: 0,
            visits: BTreeMap::new(),
            tokens_used: 0,
            token_budget: fallback_budget,
            root_principal: None,
        }),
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
         WHERE room_id = ?1 AND kind IN ('halted_loop', 'halted_budget')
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

fn is_room_tainted_on_conn(conn: &Connection, room_id: &str) -> Result<bool, DbError> {
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM p4_room_chains WHERE room_id = ?1 AND taint != 0)
             OR EXISTS(SELECT 1 FROM p4_room_messages WHERE room_id = ?1 AND taint != 0)",
        [room_id],
        |r| r.get(0),
    )
    .map_err(DbError::from)
}

pub(crate) fn serialize_room_summary(
    conn: &Connection,
    row: &RoomRow,
    include_details: bool,
) -> Result<Value, DbError> {
    serialize_room_summary_with_members(conn, row, None, include_details)
}

fn serialize_room_summary_with_members(
    conn: &Connection,
    row: &RoomRow,
    preloaded_members: Option<Vec<String>>,
    include_details: bool,
) -> Result<Value, DbError> {
    let members = match preloaded_members {
        Some(members) => members,
        None => load_room_members(conn, &row.room_id)?,
    };
    let handoffs = load_room_handoffs(conn, row.active_chain_id.as_deref())?;
    let chain_state =
        load_chain_state(conn, row.active_chain_id.as_deref(), row.chain_token_budget)?;
    let effective_taint = if chain_state.taint != 0 || is_room_tainted_on_conn(conn, &row.room_id)?
    {
        1
    } else {
        0
    };
    let starter_prompt = load_room_meta(conn, &row.room_id, "starter_prompt")?;
    let halt_reason = load_effective_halt_reason(conn, row)?;
    let in_room_handoff = row.mode == "pipeline" && (row.hops > 0 || !handoffs.is_empty());
    let (qa_requests, qa_count) = if include_details {
        let requests = list_qa_requests_for_room_on_conn(conn, &row.room_id)?;
        let count = requests.len();
        (Some(requests), count)
    } else {
        (
            None,
            count_qa_requests_for_room_on_conn(conn, &row.room_id)?,
        )
    };
    let queued_messages = crate::room_summary::load_room_queue_on_conn(conn, &row.room_id)?;
    let (total_messages, pass_count) =
        crate::room_summary::count_room_messages_and_passes(conn, &row.room_id)?;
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
        "activeChainTokensUsed": chain_state.tokens_used,
        "activeChainTokenBudget": chain_state.token_budget,
        "activeChainId": row.active_chain_id,
        "activeChainRootPrincipal": chain_state.root_principal,
        "activeChainStatus": active_chain_status(&row.state),
        "interruptRequested": row.interrupt_requested,
        "inRoomHandoff": in_room_handoff,
        "taint": effective_taint,
        "starterPrompt": starter_prompt,
        "haltReason": halt_reason,
        "haltedReason": halt_reason,
        "memberCount": members.len(),
        "members": members,
        "memberDetails": member_details,
        "presetId": row.preset_id,
        "archivedAt": row.archived_at,
        "createdAt": (row.created_at > 0).then_some(row.created_at),
        "updatedAt": (row.updated_at > 0).then_some(row.updated_at),
        "qaCount": qa_count,
        "queuedMessages": queued_messages,
        "queuedCount": queued_messages.len(),
        "isEmpty": total_messages == 0,
        "passCount": pass_count,
    });

    if include_details && let Some(map) = obj.as_object_mut() {
        let messages = load_room_messages(conn, &row.room_id)?;
        let owner_cards = load_room_owner_cards(conn, &row.room_id)?;
        map.insert("messages".to_string(), Value::Array(messages));
        map.insert("handoffs".to_string(), Value::Array(handoffs));
        map.insert("ownerCards".to_string(), Value::Array(owner_cards));
        if let Some(requests) = qa_requests {
            map.insert("qaRequests".to_string(), Value::Array(requests));
        }
    }
    Ok(obj)
}

struct OwnerCardRecord {
    card_id: String,
    kind: String,
    room_id: String,
    chain_id: String,
    reason: String,
    bot_id: Option<String>,
    prompt: Option<String>,
    status: String,
    options_json: Option<String>,
    evidence_json: Option<String>,
    expires_at: Option<i64>,
    committed_action: Option<String>,
    committed_ref: Option<String>,
    created_at: i64,
    seq_order: i64,
}

fn effective_card_status(status: &str, expires_at: Option<i64>, now_ms: i64) -> String {
    if status == "pending" && expires_at.is_some_and(|exp| now_ms >= exp) {
        "expired".to_string()
    } else {
        status.to_string()
    }
}

fn project_owner_card_a2ui(rec: &OwnerCardRecord, effective_status: &str) -> Option<Value> {
    if rec.kind != "action_proposal" || effective_status != "pending" {
        return None;
    }
    let options: Vec<Value> = rec
        .options_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|v| v.as_array().cloned())?;
    let evidence = rec
        .evidence_json
        .as_deref()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok());
    af_protocol::a2ui_templates::compile_room_action_proposal_a2ui_express(
        &rec.card_id,
        &rec.reason,
        rec.prompt.as_deref(),
        &options,
        evidence.as_ref(),
    )
    .ok()
    .flatten()
}

fn serialize_owner_card(rec: &OwnerCardRecord, now_ms: i64) -> Value {
    let status = effective_card_status(&rec.status, rec.expires_at, now_ms);
    let mut card = json!({
        "cardId": rec.card_id,
        "kind": rec.kind,
        "roomId": rec.room_id,
        "chainId": rec.chain_id,
        "reason": rec.reason,
        "botId": rec.bot_id,
        "prompt": rec.prompt,
        "status": status,
        "optionsJson": rec.options_json,
        "evidenceJson": rec.evidence_json,
        "expiresAt": rec.expires_at,
        "committedAction": rec.committed_action,
        "committedRef": rec.committed_ref,
        "createdAt": rec.created_at,
        "seqOrder": rec.seq_order,
    });
    if let Some(surface) = project_owner_card_a2ui(rec, &status)
        && let Some(obj) = card.as_object_mut()
    {
        obj.insert("a2ui".to_string(), surface);
    }
    card
}

fn map_owner_card_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OwnerCardRecord> {
    Ok(OwnerCardRecord {
        card_id: r.get(0)?,
        kind: r.get(1)?,
        room_id: r.get(2)?,
        chain_id: r.get(3)?,
        reason: r.get(4)?,
        bot_id: r.get(5)?,
        prompt: r.get(6)?,
        status: r.get(7)?,
        options_json: r.get(8)?,
        expires_at: r.get(9)?,
        committed_action: r.get(10)?,
        committed_ref: r.get(11)?,
        created_at: r.get(12)?,
        seq_order: r.get(13)?,
        evidence_json: r.get(14)?,
    })
}

fn load_room_owner_cards(conn: &Connection, room_id: &str) -> Result<Vec<Value>, DbError> {
    let now = now_millis();
    let mut stmt = conn.prepare(
        "SELECT card_id, kind, room_id, chain_id, reason, bot_id, prompt,
                status, options_json, expires_at, committed_action, committed_ref,
                created_at, seq_order, evidence_json
         FROM p4_room_owner_cards WHERE room_id = ?1 ORDER BY seq_order ASC",
    )?;
    let rows = stmt
        .query_map([room_id], map_owner_card_row)?
        .collect::<Result<Vec<_>, _>>()?;
    Ok(rows
        .iter()
        .map(|rec| serialize_owner_card(rec, now))
        .collect())
}

fn load_owner_card_by_id(
    conn: &Connection,
    room_id: &str,
    card_id: &str,
) -> Result<OwnerCardRecord, DbError> {
    conn.query_row(
        "SELECT card_id, kind, room_id, chain_id, reason, bot_id, prompt,
                status, options_json, expires_at, committed_action, committed_ref,
                created_at, seq_order, evidence_json
         FROM p4_room_owner_cards WHERE room_id = ?1 AND card_id = ?2 LIMIT 1",
        params![room_id, card_id],
        map_owner_card_row,
    )
    .optional()?
    .ok_or_else(|| DbError::NotFound {
        code: "card_not_found",
        message: format!("No card {card_id} in room {room_id}"),
    })
}

pub(crate) fn emit_room_message_event_tx(
    tx: &Connection,
    room_id: &str,
    chain_id: Option<&str>,
    state: &str,
    turn_seq: i64,
    msg: &Value,
) -> Result<(), DbError> {
    let payload = if let Some(msg_id) = msg
        .get("messageId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        json!({
            "roomId": room_id,
            "chainId": chain_id,
            "state": state,
            "turnSeq": turn_seq,
            "messageId": msg_id,
            "bodyOmitted": true,
        })
    } else {
        json!({
            "roomId": room_id,
            "chainId": chain_id,
            "state": state,
            "turnSeq": turn_seq,
            "message": msg,
        })
    };
    append_event_on_conn(tx, None, "room.message", &payload)?;
    Ok(())
}

pub(crate) fn unlock_estopped_rooms_on_tx(tx: &Connection, now: i64) -> Result<usize, DbError> {
    let room_ids: Vec<String> = tx
        .prepare("SELECT room_id FROM p4_rooms WHERE state = 'ESTOPPED' ORDER BY room_id")?
        .query_map([], |r| r.get(0))?
        .collect::<Result<_, _>>()?;
    for room_id in &room_ids {
        tx.execute(
            "UPDATE p4_rooms SET \
                 state = CASE WHEN archived_at IS NULL THEN 'HALTED_LOOP' ELSE 'ARCHIVED' END, \
                 turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1 \
             WHERE room_id = ?2",
            params![now, room_id],
        )?;
        emit_room_updated_event_tx(tx, room_id)?;
    }
    Ok(room_ids.len())
}

pub(crate) fn emit_room_updated_event_tx(tx: &Connection, room_id: &str) -> Result<(), DbError> {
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

pub(crate) fn verify_turn_seq_cas(body: &Value, current_turn_seq: i64) -> Result<(), DbError> {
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

fn room_coordinator(body: &Value) -> Result<Option<&str>, DbError> {
    match body.get("coordinatorBotId") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(id)) if !id.trim().is_empty() => Ok(Some(id.trim())),
        _ => Err(DbError::InvalidInput {
            code: "invalid_request",
            message: "coordinatorBotId must be a nonempty bot ID or null".to_string(),
        }),
    }
}

fn parse_room_members(body: &Value) -> Result<Option<Vec<String>>, DbError> {
    let mut parsed = None;
    for raw in ["memberBotIds", "botIds", "members"]
        .into_iter()
        .filter_map(|key| body.get(key))
    {
        let members = parse_member_ids(raw)?;
        if parsed.as_ref().is_some_and(|prior| prior != &members) {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "Conflicting room member lists".to_string(),
            });
        }
        parsed = Some(members);
    }
    Ok(parsed)
}

fn parse_member_ids(raw: &Value) -> Result<Vec<String>, DbError> {
    let invalid = || DbError::InvalidInput {
        code: "invalid_request",
        message: "Provide an ordered list of nonempty room member IDs".to_string(),
    };
    let mut members = Vec::new();
    let mut seen = HashSet::new();
    for item in raw.as_array().ok_or_else(invalid)? {
        let bot_id = item
            .as_str()
            .or_else(|| item.get("botId").and_then(Value::as_str))
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(invalid)?;
        if seen.insert(bot_id) {
            members.push(bot_id.to_owned());
        }
    }
    Ok(members)
}

fn save_room_members_tx(
    tx: &Connection,
    room: &RoomRow,
    replacement: Option<Vec<String>>,
    coordinator: Option<&str>,
) -> Result<Vec<String>, DbError> {
    if coordinator.is_none() && room.coordinator_bot_id.is_some() {
        return Err(DbError::InvalidInput {
            code: "room_coordinator_not_member",
            message: "Select a replacement before removing the room coordinator".to_string(),
        });
    }
    let changed = replacement.is_some();
    let members = match replacement {
        Some(ids) => ids,
        None => load_room_members(tx, &room.room_id)?,
    };
    validate_room_members_tx(tx, &members, coordinator, false)?;
    if !changed {
        return Ok(members);
    }
    if room.state == "TURN_ACTIVE"
        && let Some(owner) = &room.turn_owner
        && !members.contains(owner)
    {
        return Err(DbError::Conflict {
            code: "room_turn_active",
            message: "Stop the active turn before removing its owner".to_string(),
        });
    }
    tx.execute(
        "DELETE FROM p4_room_members WHERE room_id = ?1",
        [&room.room_id],
    )?;
    for (ordinal, bot_id) in members.iter().enumerate() {
        tx.execute(
            "INSERT INTO p4_room_members (room_id, bot_id, ordinal) VALUES (?1, ?2, ?3)",
            params![room.room_id, bot_id, ordinal as i64],
        )?;
    }
    Ok(members)
}

fn load_run_members(
    tx: &Connection,
    room: &RoomRow,
    require_all: bool,
) -> Result<Vec<String>, DbError> {
    let members = load_room_members(tx, &room.room_id)?;
    validate_room_members_tx(
        tx,
        &members,
        room.coordinator_bot_id.as_deref(),
        require_all,
    )?;
    Ok(members)
}

fn initial_turn_owner(room: &RoomRow, members: &[String]) -> Option<String> {
    if room.mode == "coordinator" && room.coordinator_bot_id.is_some() {
        room.coordinator_bot_id.clone()
    } else {
        members.first().cloned()
    }
}

pub(crate) fn open_fresh_chain_tx(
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
    let prior_tainted = is_room_tainted_on_conn(tx, &room.room_id)?;
    let initial_taint = i64::from(prior_tainted);
    let authority_ceiling = if prior_tainted { 1 } else { 3 };
    let chain_id = format!("chain_{}", new_uuid());
    tx.execute(
        "INSERT INTO p4_room_chains (
            chain_id, room_id, root_principal, taint, authority_ceiling, hop, tokens_used,
            status, created_at, max_hops, token_budget,
            bot_visit_counts_json, seen_edges_json, seen_briefs_json
         ) VALUES (?1, ?2, 'owner', ?3, ?4, 0, 0, 'open', ?5, ?6, ?7, '{}', '[]', '[]')",
        params![
            chain_id,
            room.room_id,
            initial_taint,
            authority_ceiling,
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
    set_room_meta_tx(tx, &room.room_id, "active_queue_launch", None)?;
    set_room_meta_tx(tx, &room.room_id, "queue_retry_scope", None)?;
    room.active_chain_id = Some(chain_id.clone());
    room.hops = 0;
    room.pending_pipeline_index = 0;
    room.standup_next_index = 0;
    room.interrupt_requested = false;
    Ok(chain_id)
}

fn summary_chain_awaits_owner_turn_tx(tx: &Connection, room: &RoomRow) -> Result<bool, DbError> {
    let Some(cid) = room.active_chain_id.as_deref() else {
        return Ok(false);
    };
    let (open, total, summaries): (bool, i64, i64) = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM p4_room_chains WHERE chain_id = ?1 AND status = 'open'),
                COUNT(*),
                COUNT(CASE WHEN json_valid(envelope_xml)
                            AND json_extract(envelope_xml, '$.status') = 'summary'
                           THEN 1 END)
         FROM p4_room_messages
         WHERE room_id = ?2 AND chain_id = ?1",
        params![cid, room.room_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    Ok(open && summaries > 0 && summaries == total)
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
pub(crate) fn insert_room_message_tx(
    tx: &Connection,
    room_id: &str,
    chain_id: Option<&str>,
    origin_class: &str,
    author_ref: &str,
    body_text: &str,
    now_ms: i64,
    meta: &RoomMessageMeta,
) -> Result<Value, DbError> {
    if inspect_chat_markdown_for_persistence(body_text) != SecretVerdict::Clean {
        return Err(DbError::InvalidInput {
            code: "secret_detected",
            message: "Refusing to persist unredacted secret in room message".to_string(),
        });
    }
    let purging: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'room' AND owner_id = ?1)",
        [room_id],
        |r| r.get(0),
    )?;
    if purging {
        return Err(DbError::NotFound {
            code: "room_not_found",
            message: format!("No room {room_id}"),
        });
    }
    let msg_id = format!("rmsg_{}", new_uuid());
    let mut effective_meta = meta.clone();
    if !effective_meta.tool_events.is_empty() {
        let _ = crate::history_paging::spill_oversized_tool_events_on_conn(
            tx,
            "room_message",
            &msg_id,
            &mut effective_meta.tool_events,
        )?;
    }
    let seq_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq_order), -1) + 1 FROM p4_room_messages WHERE room_id = ?1",
        [room_id],
        |r| r.get(0),
    )?;
    let body_sha = sha256_lower_hex(body_text.as_bytes());
    let meta_json = serde_json::to_string(&effective_meta)?;
    let origin_taint = origin_class_taint(origin_class);
    let effective_taint = if let Some(cid) = chain_id {
        let existing_chain_taint: i64 = tx
            .query_row(
                "SELECT taint FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
                [cid],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let combined = origin_taint.max(existing_chain_taint);
        if combined != 0 && existing_chain_taint == 0 {
            tx.execute(
                "UPDATE p4_room_chains
                 SET taint = 1,
                     authority_ceiling = MIN(authority_ceiling, 1)
                 WHERE chain_id = ?1",
                [cid],
            )?;
        }
        combined
    } else {
        origin_taint
    };
    tx.execute(
        "INSERT INTO p4_room_messages (
            msg_id, room_id, chain_id, origin_class, author_ref, taint,
            body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
        params![
            msg_id,
            room_id,
            chain_id,
            origin_class,
            author_ref,
            effective_taint,
            format!("msg:{msg_id}"),
            body_text,
            body_sha,
            meta_json,
            now_ms,
            seq_order,
        ],
    )?;
    if let Some(chain) = chain_id
        && origin_class == "owner"
        && !effective_meta.in_room_handoff
    {
        reply::register(
            tx,
            room_id,
            chain,
            &msg_id,
            effective_meta.reply_target.as_ref(),
        )?;
    }
    Ok(serialize_room_message(&MessageWireInput {
        msg_id: &msg_id,
        room_id,
        chain_id,
        origin_class,
        author_ref,
        taint: effective_taint,
        body_text,
        body_ref: &format!("msg:{msg_id}"),
        body_sha256: &body_sha,
        created_at: now_ms,
        seq_order,
        meta: &effective_meta,
    }))
}

struct OwnerCardInsert<'a> {
    kind: &'a str,
    room_id: &'a str,
    chain_id: &'a str,
    reason: &'a str,
    bot_id: Option<&'a str>,
    prompt: Option<&'a str>,
    status: &'a str,
    options_json: Option<&'a str>,
    evidence_json: Option<&'a str>,
    expires_at: Option<i64>,
    now_ms: i64,
}

fn insert_owner_card_tx(tx: &Connection, card: &OwnerCardInsert<'_>) -> Result<Value, DbError> {
    let card_id = format!("card_{}", new_uuid());
    let seq_order: i64 = tx.query_row(
        "SELECT COALESCE(MAX(seq_order), -1) + 1 FROM p4_room_owner_cards WHERE room_id = ?1",
        [card.room_id],
        |r| r.get(0),
    )?;
    tx.execute(
        "INSERT INTO p4_room_owner_cards (
            card_id, kind, room_id, chain_id, reason, bot_id, prompt,
            status, options_json, evidence_json, expires_at, committed_action, committed_ref,
            created_at, seq_order
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, NULL, NULL, ?12, ?13)",
        params![
            card_id,
            card.kind,
            card.room_id,
            card.chain_id,
            card.reason,
            card.bot_id,
            card.prompt,
            card.status,
            card.options_json,
            card.evidence_json,
            card.expires_at,
            card.now_ms,
            seq_order,
        ],
    )?;
    let rec = OwnerCardRecord {
        card_id,
        kind: card.kind.to_string(),
        room_id: card.room_id.to_string(),
        chain_id: card.chain_id.to_string(),
        reason: card.reason.to_string(),
        bot_id: card.bot_id.map(ToString::to_string),
        prompt: card.prompt.map(ToString::to_string),
        status: card.status.to_string(),
        options_json: card.options_json.map(ToString::to_string),
        evidence_json: card.evidence_json.map(ToString::to_string),
        expires_at: card.expires_at,
        committed_action: None,
        committed_ref: None,
        created_at: card.now_ms,
        seq_order,
    };
    Ok(serialize_owner_card(&rec, card.now_ms))
}

fn accumulate_chain_tokens_tx(
    tx: &Connection,
    chain_id: &str,
    delta_tokens: i64,
) -> Result<(i64, i64), DbError> {
    if delta_tokens > 0 {
        tx.execute(
            "UPDATE p4_room_chains SET tokens_used = tokens_used + ?1 WHERE chain_id = ?2",
            params![delta_tokens, chain_id],
        )?;
    }
    tx.query_row(
        "SELECT tokens_used, token_budget FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
        [chain_id],
        |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)),
    )
    .map_err(DbError::from)
}

fn halt_room_budget_tx(
    tx: &Connection,
    room: &RoomRow,
    chain_id: &str,
    reason: &str,
    bot_id: Option<&str>,
    now_ms: i64,
) -> Result<(), DbError> {
    let changed = tx.execute(
        "UPDATE p4_rooms
         SET state = 'HALTED_BUDGET', turn_owner = NULL, turn_seq = turn_seq + 1, updated_at = ?1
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
            kind: "halted_budget",
            room_id: &room.room_id,
            chain_id,
            reason,
            bot_id,
            prompt: None,
            status: "pending",
            options_json: None,
            evidence_json: None,
            expires_at: None,
            now_ms,
        },
    )?;
    append_event_on_conn(
        tx,
        None,
        "room.halted_budget",
        &json!({
            "roomId": room.room_id,
            "chainId": chain_id,
            "reason": reason,
            "haltReason": reason,
            "botId": bot_id,
        }),
    )?;
    emit_room_updated_event_tx(tx, &room.room_id)?;
    Ok(())
}

pub(crate) fn halt_room_loop_tx(
    tx: &Connection,
    room: &RoomRow,
    chain_id: &str,
    reason: &str,
    bot_id: Option<&str>,
    now_ms: i64,
) -> Result<(), DbError> {
    halt_room_loop_with_evidence_tx(tx, room, chain_id, reason, bot_id, None, now_ms)
}

pub(crate) fn halt_room_loop_with_evidence_tx(
    tx: &Connection,
    room: &RoomRow,
    chain_id: &str,
    reason: &str,
    bot_id: Option<&str>,
    evidence_json: Option<&str>,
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
            status: "pending",
            options_json: None,
            evidence_json,
            expires_at: None,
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
    let (current_hop, max_hops, visits_raw, edges_raw, briefs_raw): (
        i64,
        i64,
        String,
        String,
        String,
    ) = tx.query_row(
        "SELECT hop, max_hops, bot_visit_counts_json, seen_edges_json, seen_briefs_json
         FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
        [&chain_id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
    )?;

    let mut visits: BTreeMap<String, i64> = serde_json::from_str(&visits_raw).unwrap_or_default();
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

    let next_idx = members.iter().position(|m| m == to_bot).unwrap_or(0) as i64;
    let changed = tx.execute(
        "UPDATE p4_rooms
         SET state = 'TURN_ACTIVE',
             turn_owner = ?1,
             pending_pipeline_index = ?2,
             hops = ?3,
             turn_seq = turn_seq + 1,
             updated_at = ?4
         WHERE room_id = ?5 AND turn_seq = ?6",
        params![
            to_bot,
            next_idx,
            next_hop,
            now_ms,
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
    /// Lists multi-bot rooms with optional `botId` filter and bounded archived snapshot cap (recent 7 days, max 100).
    pub fn list_p4_rooms_filtered(
        &self,
        bot_id: Option<&str>,
        include_archived: bool,
    ) -> Result<Vec<Value>, DbError> {
        const ARCHIVED_SNAPSHOT_MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;
        const ARCHIVED_SNAPSHOT_MAX_COUNT: usize = 100;
        let bot_filter = bot_id.map(ToString::to_string);
        let archived_cutoff_ms = now_millis().saturating_sub(ARCHIVED_SNAPSHOT_MAX_AGE_MS);
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT r.room_id, r.name, r.mode, r.coordinator_bot_id, r.state, r.turn_owner, r.turn_seq,
                        r.turn_deadline, r.policy_epoch, r.max_hops, r.chain_token_budget, r.active_chain_id,
                        r.pending_pipeline_index, r.standup_next_index, r.interrupt_requested,
                        r.hops, r.archived_at, r.preset_id, r.created_at, r.updated_at
                 FROM p4_rooms r
                 WHERE NOT EXISTS (
                     SELECT 1 FROM history_purge p WHERE p.kind = 'room' AND p.owner_id = r.room_id
                 )
                 ORDER BY CASE WHEN r.state = 'ARCHIVED' THEN 1 ELSE 0 END ASC,
                          COALESCE(r.archived_at, 0) DESC,
                          r.room_id ASC",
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
                        created_at: r.get(18)?,
                        updated_at: r.get(19)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut out = Vec::new();
            let mut archived_count = 0usize;
            for row in rows {
                if row.state == "ARCHIVED" {
                    if !include_archived {
                        continue;
                    }
                    if row.archived_at.is_some_and(|ts| ts < archived_cutoff_ms) {
                        continue;
                    }
                }
                let preloaded_members = if let Some(bid) = bot_filter.as_deref() {
                    if row.coordinator_bot_id.as_deref() == Some(bid) {
                        None
                    } else {
                        let members = load_room_members(conn, &row.room_id)?;
                        if !members.iter().any(|x| x == bid) {
                            continue;
                        }
                        Some(members)
                    }
                } else {
                    None
                };
                if row.state == "ARCHIVED" {
                    if archived_count >= ARCHIVED_SNAPSHOT_MAX_COUNT {
                        continue;
                    }
                    archived_count += 1;
                }
                let mut serialized =
                    serialize_room_summary_with_members(conn, &row, preloaded_members, false)?;
                if let Some(data_dir) = self.data_dir() {
                    attach_room_workspace_fields(&mut serialized, data_dir);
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
        let coordinator_bot_id = room_coordinator(body)?;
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
            .map(|value| {
                value
                    .as_i64()
                    .filter(|&v| v > 0)
                    .ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_request",
                        message: "chainTokenBudget must be a positive integer".to_string(),
                    })
            })
            .transpose()?;

        let members = parse_room_members(body)?;

        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let purging: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'room' AND owner_id = ?1)",
                    [&room_id],
                    |r| r.get(0),
                )?;
                if purging {
                    return Err(DbError::Conflict {
                        code: "room_archived",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                let existing_state: Option<String> = tx
                    .query_row(
                        "SELECT state FROM p4_rooms WHERE room_id = ?1 LIMIT 1",
                        [&room_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if existing_state.as_deref() == Some("ARCHIVED") {
                    return Err(DbError::Conflict {
                        code: "room_archived",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                tx.execute(
                    "INSERT INTO p4_rooms (
                        room_id, name, mode, coordinator_bot_id, state, turn_seq, policy_epoch,
                        max_hops, chain_token_budget, pending_is_lease_retry,
                        pending_pipeline_targets_json, pending_pipeline_index, standup_next_index,
                        lease_retry_count, interrupt_requested, ingress_queue_json,
                        recent_route_timestamps_json, hops, created_at, updated_at, preset_id
                     ) VALUES (
                        ?1, ?2, ?3, ?4, 'IDLE', 0, 1, ?5, COALESCE(?6, 50000), 0, '[]', 0, 0, 0, 0, '[]', '[]',
                        0, ?7, ?7, ?8
                     )
                     ON CONFLICT(room_id) DO UPDATE SET
                        name = excluded.name,
                        mode = excluded.mode,
                        coordinator_bot_id = COALESCE(excluded.coordinator_bot_id, p4_rooms.coordinator_bot_id),
                        max_hops = excluded.max_hops,
                        chain_token_budget = COALESCE(?6, p4_rooms.chain_token_budget),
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
                let mut room = load_room_row(tx, &room_id)?;
                let coordinator = if body.get("coordinatorBotId").is_some() {
                    coordinator_bot_id
                } else {
                    room.coordinator_bot_id.as_deref()
                };
                let current_members = save_room_members_tx(tx, &room, members, coordinator)?;
                if room.turn_owner.as_ref().is_some_and(|owner| !current_members.contains(owner)) {
                    tx.execute("UPDATE p4_rooms SET turn_owner = NULL WHERE room_id = ?1", [&room_id])?;
                    room.turn_owner = None;
                }
                if let Some(prompt_text) = starter_prompt.as_deref() {
                    set_room_meta_tx(tx, &room_id, "starter_prompt", Some(prompt_text))?;
                    let existing_msg_count: i64 = tx.query_row(
                        "SELECT COUNT(*) FROM p4_room_messages WHERE room_id = ?1",
                        [&room_id],
                        |r| r.get(0),
                    )?;
                    if existing_msg_count == 0 {
                        let chain_id = open_fresh_chain_tx(tx, &mut room, now)?;
                        let next_owner = initial_turn_owner(&room, &current_members);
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
        let coordinator_update = room_coordinator(body)?;
        let updated_members = parse_room_members(body)?;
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
                let next_coordinator = if body.get("coordinatorBotId").is_some() {
                    coordinator_update
                } else {
                    room.coordinator_bot_id.as_deref()
                };
                let members = save_room_members_tx(tx, &room, updated_members, next_coordinator)?;
                let next_turn_owner = room.turn_owner.as_ref().filter(|id| members.contains(id));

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
        self.room_detail(room_id, false)
    }

    pub fn room_detail(&self, room_id: &str, include_progress: bool) -> Result<Value, DbError> {
        self.with_conn(|connection| {
            let read = connection.unchecked_transaction()?;
            let conn = &read;
            let purging: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'room' AND owner_id = ?1)",
                [room_id],
                |r| r.get(0),
            )?;
            if purging {
                return Err(DbError::NotFound {
                    code: "room_not_found",
                    message: format!("No room {room_id}"),
                });
            }
            let row = load_room_row(conn, room_id)?;
            let mut room = serialize_room_summary(conn, &row, true)?;
            if include_progress {
                reply::attach(conn, room_id, row.active_chain_id.as_deref(), &mut room)?;
            }
            if let Some(data_dir) = self.data_dir() {
                attach_room_workspace_fields(&mut room, data_dir);
            }
            read.commit()?;
            Ok(room)
        })
    }

    pub fn reconcile_orphaned_rooms_on_boot(&self) -> Result<(usize, usize), DbError> {
        const BOOT_ROOM_INTERRUPTION_NOTICE: &str =
            "실행 중단 · 서버 재시작으로 이전 턴이 중단되었습니다.";
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut pass_stmt = tx.prepare(
                    "SELECT chain_id, COALESCE(SUM(COALESCE(reserved, 0)), 0)
                     FROM chain_pass
                     WHERE actual IS NULL
                     GROUP BY chain_id",
                )?;
                let chain_deltas: Vec<(String, i64)> = pass_stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(pass_stmt);

                let settled_passes = tx.execute(
                    "UPDATE chain_pass
                     SET actual = COALESCE(reserved, 0), settled_at = ?1
                     WHERE actual IS NULL",
                    [now],
                )?;
                for (chain_id, delta) in &chain_deltas {
                    if *delta > 0 {
                        tx.execute(
                            "UPDATE p4_room_chains
                             SET tokens_used = tokens_used + ?1
                             WHERE chain_id = ?2",
                            params![delta, chain_id],
                        )?;
                    }
                }

                let mut stmt = tx.prepare(
                    "SELECT room_id, active_chain_id, turn_seq
                     FROM p4_rooms
                     WHERE state IN ('TURN_ACTIVE', 'ROUTING')",
                )?;
                let orphaned_rooms: Vec<(String, Option<String>, i64)> = stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                let mut reconciled_rooms = 0usize;
                for (room_id, active_chain_id, turn_seq) in &orphaned_rooms {
                    let changed = tx.execute(
                        "UPDATE p4_rooms
                         SET state = 'IDLE',
                             turn_owner = NULL,
                             turn_seq = turn_seq + 1,
                             updated_at = ?1
                         WHERE room_id = ?2 AND state IN ('TURN_ACTIVE', 'ROUTING')",
                        params![now, room_id],
                    )?;
                    if changed == 1 {
                        reconciled_rooms += 1;
                        let next_turn_seq = turn_seq + 1;
                        let meta = RoomMessageMeta {
                            turn_seq: Some(next_turn_seq),
                            status: Some("failed".to_string()),
                            ..RoomMessageMeta::default()
                        };
                        if let Ok(msg) = insert_room_message_tx(
                            tx,
                            room_id,
                            active_chain_id.as_deref(),
                            "system",
                            "system",
                            BOOT_ROOM_INTERRUPTION_NOTICE,
                            now,
                            &meta,
                        ) {
                            emit_room_message_event_tx(
                                tx,
                                room_id,
                                active_chain_id.as_deref(),
                                "IDLE",
                                next_turn_seq,
                                &msg,
                            )?;
                        }
                        emit_room_updated_event_tx(tx, room_id)?;
                    }
                }
                Ok((reconciled_rooms, settled_passes))
            })
        })
    }

    pub fn recover_p4_room_to_idle_on_commit_failure(
        &self,
        room_id: &str,
        expected_chain_id: Option<&str>,
        notice: &str,
    ) -> Result<bool, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                if !matches!(room.state.as_str(), "TURN_ACTIVE" | "ROUTING") {
                    return Ok(false);
                }
                if let Some(expected) = expected_chain_id
                    && room.active_chain_id.as_deref() != Some(expected)
                {
                    return Ok(false);
                }
                let next_turn_seq = room.turn_seq + 1;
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
                    return Ok(false);
                }
                if let Some(cid) = room.active_chain_id.as_deref() {
                    tx.execute(
                        "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                        [cid],
                    )?;
                }
                let meta = RoomMessageMeta {
                    turn_seq: Some(next_turn_seq),
                    status: Some("failed".to_string()),
                    ..RoomMessageMeta::default()
                };
                if let Ok(msg) = insert_room_message_tx(
                    tx,
                    room_id,
                    room.active_chain_id.as_deref(),
                    "system",
                    "system",
                    notice,
                    now,
                    &meta,
                ) {
                    emit_room_message_event_tx(
                        tx,
                        room_id,
                        room.active_chain_id.as_deref(),
                        "IDLE",
                        next_turn_seq,
                        &msg,
                    )?;
                }
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(true)
            })
        })
    }

    pub fn append_p4_room_notice_message(
        &self,
        room_id: &str,
        content: &str,
        author_ref: Option<&str>,
    ) -> Result<Value, DbError> {
        let trimmed = content.trim();
        if trimmed.is_empty() {
            return Err(DbError::InvalidInput {
                code: "empty_message",
                message: "Notice message content is required".to_string(),
            });
        }
        let author = author_ref
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("af-core");
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let purging: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'room' AND owner_id = ?1)",
                    [room_id],
                    |r| r.get(0),
                )?;
                if purging {
                    return Err(DbError::NotFound {
                        code: "room_not_found",
                        message: format!("No room {room_id}"),
                    });
                }
                let room = load_room_row(tx, room_id)?;
                if room.state == "ARCHIVED" {
                    return Err(DbError::Conflict {
                        code: "room_archived",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                let meta = RoomMessageMeta {
                    turn_seq: Some(room.turn_seq),
                    status: Some("done".to_string()),
                    ..RoomMessageMeta::default()
                };
                let msg = insert_room_message_tx(
                    tx,
                    room_id,
                    room.active_chain_id.as_deref(),
                    "system",
                    author,
                    trimmed,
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
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(msg)
            })
        })
    }

    pub fn is_p4_room_tainted(&self, room_id: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let _ = load_room_row(conn, room_id)?;
            is_room_tainted_on_conn(conn, room_id)
        })
    }
}

pub(crate) fn evaluate_af_delegation_policy_on_conn(
    conn: &Connection,
    bot_id: &str,
    repo_target: &str,
    tainted: bool,
    chain_authority_ceiling: Option<AutonomyLevel>,
) -> Result<PolicyDecision, DbError> {
    let bot = crate::read_bots::get_bot_on_conn(conn, bot_id)?;
    let bid = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    let estop = crate::write_bots::is_estop_on_conn(conn)?;
    let target_value: String = {
        let trimmed = repo_target.trim();
        let raw = if trimmed.is_empty() {
            "unscoped"
        } else {
            trimmed
        };
        let mut end = raw.len().min(2048);
        while !raw.is_char_boundary(end) {
            end -= 1;
        }
        raw[..end].to_string()
    };
    let row: Option<(String, i64, i64, i64)> = conn
        .query_row(
            "SELECT state, autonomy_level, policy_epoch, binding_generation
             FROM bots WHERE bot_id = ?1 LIMIT 1",
            [&bid],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .optional()?;
    let Some((state_str, autonomy_raw, policy_epoch, binding_generation)) = row else {
        return Err(DbError::NotFound {
            code: "bot_not_found",
            message: format!("Bot {bid} not found"),
        });
    };
    let bot_state = match state_str.as_str() {
        "active" => BotState::Active,
        "paused" => BotState::Paused,
        "estopped" => BotState::Estopped,
        _ => BotState::Archived,
    };
    let autonomy_level =
        AutonomyLevel::from_u8(autonomy_raw.clamp(0, 3) as u8).unwrap_or(AutonomyLevel::L0);
    let mut guards = Vec::new();
    let mut stmt = conn.prepare(
        "SELECT guard, mode, daily_cap, per_action_cap_minor, tz
         FROM bot_guards WHERE bot_id = ?1",
    )?;
    let rows = stmt.query_map([&bid], |r| {
        let mode_str: String = r.get(1)?;
        let mode = match mode_str.as_str() {
            "daily_allowance" => GuardMode::DailyAllowance,
            "deny" => GuardMode::Deny,
            _ => GuardMode::AskEveryTime,
        };
        Ok(BotGuard {
            bot_id: bid.clone(),
            guard: r.get(0)?,
            mode,
            daily_cap: r
                .get::<_, Option<i64>>(2)?
                .and_then(|v| u64::try_from(v).ok()),
            per_action_cap_minor: r
                .get::<_, Option<i64>>(3)?
                .and_then(|v| u64::try_from(v).ok()),
            tz: r.get(4)?,
        })
    })?;
    for item in rows {
        guards.push(item?);
    }
    let policy_epoch_u64 = u64::try_from(policy_epoch.max(1)).unwrap_or(1);
    let binding_gen_u64 = u64::try_from(binding_generation.max(1)).unwrap_or(1);
    let snapshot = PolicySnapshot {
        bot_id: bid.clone(),
        bot_state,
        autonomy_level,
        policy_epoch: policy_epoch_u64,
        binding_generation: Some(binding_gen_u64),
        estop,
        chain_authority_ceiling: chain_authority_ceiling.unwrap_or(autonomy_level),
        capabilities: Vec::new(),
        connections: Vec::new(),
        guards,
        guard_remaining_by_key: BTreeMap::new(),
        known_recipients: Vec::new(),
        scoped_write_external_targets: Vec::new(),
        allowed_repos: Vec::new(),
        credential_grants: Vec::new(),
        registered_tools: vec![RegisteredTool {
            tool: "af_delegate".to_string(),
            class: ActionClass::AfDelegate,
            reversible: false,
            route: Some(ToolRoute::AfDelegate),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        }],
    };
    let payload_sha256 = sha256_lower_hex(format!("{bid}:{target_value}:{tainted}").as_bytes());
    let envelope = ToolEnvelopeV1 {
        action_id: new_uuid(),
        bot_id: bid,
        run_id: new_uuid(),
        chain_id: new_uuid(),
        tool: "af_delegate".to_string(),
        class: ActionClass::AfDelegate,
        route: ToolRoute::AfDelegate,
        reversible: Some(false),
        target: ActionTarget {
            kind: TargetKind::Repo,
            value: target_value,
            url_sha256: None,
            element_sha256: None,
        },
        amount: None,
        payload_sha256,
        taint: tainted,
        policy_epoch: policy_epoch_u64,
        binding_generation: Some(binding_gen_u64),
        schema_sha256: None,
        tool_manifest_sha256: None,
        credential_id: None,
        in_room_handoff: None,
    };
    Ok(decide(&envelope, &snapshot))
}

impl DeskDb {
    pub fn evaluate_af_delegation_policy(
        &self,
        bot_id: &str,
        repo_target: &str,
        tainted: bool,
        chain_authority_ceiling: Option<AutonomyLevel>,
    ) -> Result<PolicyDecision, DbError> {
        self.with_conn(|conn| {
            evaluate_af_delegation_policy_on_conn(
                conn,
                bot_id,
                repo_target,
                tainted,
                chain_authority_ceiling,
            )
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
            let chain_state =
                load_chain_state(conn, row.active_chain_id.as_deref(), row.chain_token_budget)?;
            let effective_taint =
                if chain_state.taint != 0 || is_room_tainted_on_conn(conn, &row.room_id)? {
                    1
                } else {
                    0
                };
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
                taint: effective_taint,
                active_chain_tokens_used: chain_state.tokens_used,
                active_chain_token_budget: chain_state.token_budget,
                members,
                messages,
                chain_visits: chain_state.visits,
            })
        })
    }

    /// Accumulates token usage into an active room chain and returns `(tokens_used, token_budget)`.
    pub fn add_p4_room_chain_tokens(
        &self,
        room_id: &str,
        chain_id: &str,
        delta_tokens: i64,
    ) -> Result<(i64, i64), DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = load_room_row(tx, room_id)?;
                accumulate_chain_tokens_tx(tx, chain_id, delta_tokens)
            })
        })
    }

    /// Creates an `action_proposal` owner card directly on a room and returns its serialized JSON.
    #[cfg(any(test, feature = "test-support"))]
    pub fn create_p4_room_action_proposal_card(
        &self,
        room_id: &str,
        chain_id: Option<&str>,
        bot_id: Option<&str>,
        proposal: &RoomActionProposalInsert,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                let resolved_chain = match chain_id {
                    Some(cid) if !cid.trim().is_empty() => cid.to_string(),
                    _ => ensure_active_chain_tx(tx, &mut room, now)?,
                };
                let card = insert_owner_card_tx(
                    tx,
                    &OwnerCardInsert {
                        kind: "action_proposal",
                        room_id,
                        chain_id: &resolved_chain,
                        reason: &proposal.reason,
                        bot_id,
                        prompt: proposal.prompt.as_deref(),
                        status: "pending",
                        options_json: Some(&proposal.options_json),
                        evidence_json: proposal.evidence_json.as_deref(),
                        expires_at: proposal.expires_at,
                        now_ms: now,
                    },
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "room.card_created",
                    &json!({
                        "roomId": room_id,
                        "chainId": resolved_chain,
                        "card": card,
                    }),
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(card)
            })
        })
    }

    /// Loads one room owner card by `(room_id, card_id)`.
    pub fn get_p4_room_owner_card(&self, room_id: &str, card_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            let rec = load_owner_card_by_id(conn, room_id, card_id)?;
            Ok(serialize_owner_card(&rec, now))
        })
    }

    pub fn merge_p4_room_owner_card_triangulation(
        &self,
        room_id: &str,
        card_id: &str,
        triangulation: &Value,
    ) -> Result<Option<Value>, DbError> {
        if !triangulation.is_object() {
            return Err(DbError::InvalidInput {
                code: "invalid_triangulation_payload",
                message: "triangulation payload must be a JSON object".to_string(),
            });
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                let rec = load_owner_card_by_id(tx, room_id, card_id)?;
                if room.state == "ARCHIVED"
                    || rec.kind != "action_proposal"
                    || rec.status != "pending"
                    || rec.expires_at.is_some_and(|exp| now >= exp)
                {
                    return Ok(None);
                }
                let mut map = rec
                    .evidence_json
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                    .and_then(|v| v.as_object().cloned())
                    .unwrap_or_default();
                map.insert("triangulation".into(), triangulation.clone());
                let merged_json = serde_json::to_string(&Value::Object(map))?;
                let changed = tx.execute(
                    "UPDATE p4_room_owner_cards SET evidence_json = ?1
                     WHERE room_id = ?2 AND card_id = ?3 AND status = 'pending'",
                    params![merged_json, room_id, card_id],
                )?;
                if changed != 1 {
                    return Ok(None);
                }
                let card_json =
                    serialize_owner_card(&load_owner_card_by_id(tx, room_id, card_id)?, now);
                append_event_on_conn(
                    tx,
                    None,
                    "room.card_updated",
                    &json!({ "roomId": room_id, "cardId": card_id, "card": card_json }),
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(Some(card_json))
            })
        })
    }

    /// Atomically settles a pending `action_proposal` card enforcing idempotency (409) and TTL (410).
    pub fn settle_p4_room_owner_card(
        &self,
        room_id: &str,
        card_id: &str,
        next_status: &str,
        committed_action: &str,
        committed_ref: Option<&str>,
    ) -> Result<RoomOwnerCardSettlement, DbError> {
        if !matches!(next_status, "committed" | "dismissed") {
            return Err(DbError::InvalidInput {
                code: "invalid_card_status",
                message: format!("Invalid target card status: {next_status}"),
            });
        }
        let now = now_millis();
        enum SettleTxOutcome {
            Settled(Value),
            Expired,
        }
        self.with_conn(|conn| {
            let outcome = with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                if room.state == "ARCHIVED" {
                    return Err(DbError::Conflict {
                        code: "room_archived",
                        message: format!("Cannot settle owner card in archived room {room_id}"),
                    });
                }
                let rec = load_owner_card_by_id(tx, room_id, card_id)?;
                if rec.kind != "action_proposal" {
                    return Err(DbError::InvalidInput {
                        code: "card_not_action_proposal",
                        message: format!(
                            "Card {card_id} has kind '{}' and cannot be committed",
                            rec.kind
                        ),
                    });
                }
                match rec.status.as_str() {
                    "committed" | "dismissed" => {
                        return Err(DbError::Conflict {
                            code: "card_already_settled",
                            message: format!(
                                "Card {card_id} is already {} (action={})",
                                rec.status,
                                rec.committed_action.as_deref().unwrap_or("none")
                            ),
                        });
                    }
                    "expired" => return Ok(SettleTxOutcome::Expired),
                    _ => {}
                }
                if rec.expires_at.is_some_and(|exp| now >= exp) {
                    tx.execute(
                        "UPDATE p4_room_owner_cards
                         SET status = 'expired'
                         WHERE room_id = ?1 AND card_id = ?2 AND status = 'pending'",
                        params![room_id, card_id],
                    )?;
                    emit_room_updated_event_tx(tx, room_id)?;
                    return Ok(SettleTxOutcome::Expired);
                }
                let changed = tx.execute(
                    "UPDATE p4_room_owner_cards
                     SET status = ?1, committed_action = ?2, committed_ref = ?3
                     WHERE room_id = ?4 AND card_id = ?5 AND status = 'pending'",
                    params![
                        next_status,
                        committed_action,
                        committed_ref,
                        room_id,
                        card_id
                    ],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "card_already_settled",
                        message: format!("Card {card_id} was concurrently settled"),
                    });
                }
                let updated = load_owner_card_by_id(tx, room_id, card_id)?;
                let card_json = serialize_owner_card(&updated, now);
                append_event_on_conn(
                    tx,
                    None,
                    "room.card_settled",
                    &json!({
                        "roomId": room_id,
                        "cardId": card_id,
                        "status": next_status,
                        "committedAction": committed_action,
                        "committedRef": committed_ref,
                        "card": card_json,
                    }),
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(SettleTxOutcome::Settled(card_json))
            })?;
            match outcome {
                SettleTxOutcome::Expired => Err(DbError::Gone {
                    code: "card_expired",
                    message: format!("Action proposal card {card_id} has expired"),
                }),
                SettleTxOutcome::Settled(card) => {
                    let row = load_room_row(conn, room_id)?;
                    let room = serialize_room_summary(conn, &row, true)?;
                    Ok(RoomOwnerCardSettlement { card, room })
                }
            }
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
                if !matches!(room.state.as_str(), "TURN_ACTIVE" | "ROUTING") {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!("Room {room_id} is not active ({})", room.state),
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
                if let Some(cid) = expected_chain_id.or(room.active_chain_id.as_deref()) {
                    let status: Option<String> = tx
                        .query_row(
                            "SELECT status FROM p4_room_chains WHERE chain_id = ?1 LIMIT 1",
                            [cid],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if status.as_deref() != Some("open") {
                        return Err(DbError::Conflict {
                            code: "room_chain_superseded",
                            message: format!("Room {room_id} chain {cid} is no longer open"),
                        });
                    }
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
    #[cfg(any(test, feature = "test-support"))]
    pub fn commit_p4_room_bot_turn(
        &self,
        input: &RoomBotTurnCommit,
    ) -> Result<RoomBotTurnOutcome, DbError> {
        self.commit_p4_room_bot_reply(input, None)
    }

    pub fn commit_p4_room_bot_reply(
        &self,
        input: &RoomBotTurnCommit,
        reply: Option<(&reply::ReplyAttempt, bool)>,
    ) -> Result<RoomBotTurnOutcome, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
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
                if let Some(expected_seq) = input.expected_turn_seq
                    && room.turn_seq != expected_seq
                {
                    return Err(DbError::Conflict {
                        code: "turn_seq_conflict",
                        message: format!(
                            "Room {} turn_seq conflict: expected {expected_seq}, current {}",
                            input.room_id, room.turn_seq
                        ),
                    });
                }
                if let Some((expected_hops, expected_standup_idx)) = input.expected_turn_progress {
                    if !matches!(room.state.as_str(), "TURN_ACTIVE" | "ROUTING") {
                        return Err(DbError::Conflict {
                            code: "room_not_active",
                            message: format!(
                                "Room {} is no longer active for turn commit (state '{}')",
                                input.room_id, room.state
                            ),
                        });
                    }
                    if room.hops != expected_hops || room.standup_next_index != expected_standup_idx
                    {
                        return Err(DbError::Conflict {
                            code: "turn_seq_conflict",
                            message: format!(
                                "Room {} bot turn progress already advanced: expected ({expected_hops}, {expected_standup_idx}), current ({}, {})",
                                input.room_id, room.hops, room.standup_next_index
                            ),
                        });
                    }
                }

                let members = load_room_members(tx, &input.room_id)?;
                let chain_id = ensure_active_chain_tx(tx, &mut room, now)?;
                let (tokens_used_after, token_budget) =
                    accumulate_chain_tokens_tx(tx, &chain_id, input.tokens_used)?;

                let created_card_ids = std::cell::RefCell::new(Vec::<String>::new());
                let insert_optional_proposal = |tx: &Connection| -> Result<(), DbError> {
                    if let Some(proposal) = &input.action_proposal {
                        let card = insert_owner_card_tx(
                            tx,
                            &OwnerCardInsert {
                                kind: "action_proposal",
                                room_id: &input.room_id,
                                chain_id: &chain_id,
                                reason: &proposal.reason,
                                bot_id: Some(&input.bot_id),
                                prompt: proposal.prompt.as_deref(),
                                status: "pending",
                                options_json: Some(&proposal.options_json),
                                evidence_json: proposal.evidence_json.as_deref(),
                                expires_at: proposal.expires_at,
                                now_ms: now,
                            },
                        )?;
                        if let Some(card_id) = card.get("cardId").and_then(Value::as_str) {
                            created_card_ids.borrow_mut().push(card_id.to_string());
                        }
                        append_event_on_conn(
                            tx,
                            None,
                            "room.card_created",
                            &json!({
                                "roomId": &input.room_id,
                                "chainId": &chain_id,
                                "card": card,
                            }),
                        )?;
                    }
                    Ok(())
                };

                let (msg, halted_reason, next_bot_id) = (|| -> Result<(Value, Option<String>, Option<String>), DbError> {
                    if matches!(
                        input.next,
                        RoomTurnNext::NextBot { .. }
                            | RoomTurnNext::Skipped {
                                next_bot_id: Some(_),
                                ..
                            }
                    ) && token_budget > 0
                        && tokens_used_after >= token_budget
                {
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
                        duration_ms: input.duration_ms,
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
                    insert_optional_proposal(tx)?;
                    let reason = format!(
                        "token_budget_exceeded:{tokens_used_after}>={token_budget}"
                    );
                    halt_room_budget_tx(
                        tx,
                        &room,
                        &chain_id,
                        &reason,
                        Some(&input.bot_id),
                        now,
                    )?;
                    emit_room_message_event_tx(
                        tx,
                        &input.room_id,
                        Some(&chain_id),
                        "HALTED_BUDGET",
                        next_turn_seq,
                        &msg,
                    )?;
                    return Ok((msg, Some(reason), None));
                }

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
                                duration_ms: input.duration_ms,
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
                            insert_optional_proposal(tx)?;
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
                                duration_ms: input.duration_ms,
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
                            insert_optional_proposal(tx)?;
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
                    RoomTurnNext::Skipped {
                        next_bot_id: Some(to_bot),
                        ..
                    } => {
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
                            duration_ms: input.duration_ms,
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
                    RoomTurnNext::Skipped {
                        next_bot_id: None, ..
                    }
                    | RoomTurnNext::Completed => {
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
                            duration_ms: input.duration_ms,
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
                        insert_optional_proposal(tx)?;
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
                            duration_ms: input.duration_ms,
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
                        insert_optional_proposal(tx)?;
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
                                status: "pending",
                                options_json: None,
                                evidence_json: None,
                                expires_at: None,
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
                            duration_ms: input.duration_ms,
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
                })()?;
                if let Some((attempt,has_answer))=reply{
                    attempt.finish(tx,&chain_id,input,&msg,has_answer)?;
                }
                let row = load_room_row(tx, &input.room_id)?;
                let room_summary = serialize_room_summary(tx, &row, true)?;
                Ok(RoomBotTurnOutcome {
                    room: room_summary,
                    message: msg,
                    halted_reason,
                    next_bot_id,
                    created_card_ids: created_card_ids.into_inner(),
                })
            })
        })
    }

    /// Appends a message to a room with `turn_seq` CAS check, `sendMode` interruption handling, follow-up round reactivation, and optional handoff routing.
    #[cfg(any(test, feature = "test-support"))]
    pub fn send_p4_room_message(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        self.send_p4_room_message_inner(room_id, body, None, None, None, None)
    }

    pub fn room_message_attachment_ids(
        &self,
        room_id: &str,
        message_id: &str,
    ) -> Result<Vec<String>, DbError> {
        self.with_conn(|conn| {
            let owner = crate::material_refs::room_request_owner(conn, room_id, message_id)?;
            match load_room_meta(conn, room_id, &format!("attachments:{owner}"))? {
                Some(ids) => Ok(serde_json::from_str(&ids)?),
                None => Ok(Vec::new()),
            }
        })
    }

    pub fn room_attachment_image_number(
        &self,
        room_id: &str,
        artifact_id: &str,
    ) -> Result<Option<u32>, DbError> {
        self.with_conn(|conn| {
            let raw = load_room_meta(conn, room_id, &format!("att_img_num:{artifact_id}"))?;
            match raw.as_deref().map(str::trim) {
                Some("0") | None => Ok(None),
                Some(digits) => match digits.parse::<u32>() {
                    Ok(n) if (1..=4).contains(&n) => Ok(Some(n)),
                    _ => Err(DbError::Conflict {
                        code: "corrupt_attachment_metadata",
                        message: format!("Invalid room attachment image number for {artifact_id}"),
                    }),
                },
            }
        })
    }

    pub fn replay_room_send(
        &self,
        room_id: &str,
        key: &RoomSendKey,
    ) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| key.replay(conn, room_id))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn send_p4_room_request(
        &self,
        room_id: &str,
        body: &Value,
        grant_flags: &crate::room_summary::RoomGrantFlags,
        key: Option<&RoomSendKey>,
        publish: Option<RoomSendPublishHook<'_>>,
    ) -> Result<Value, DbError> {
        self.send_p4_room_message_inner(room_id, body, Some(grant_flags), key, publish, None)
    }

    pub fn send_verified_room_request(
        &self,
        room_id: &str,
        body: &Value,
        grant_flags: &crate::room_summary::RoomGrantFlags,
        key: Option<&RoomSendKey>,
        publish: Option<RoomSendPublishHook<'_>>,
        sender: sender::VerifiedRequest<'_>,
    ) -> Result<Value, DbError> {
        self.send_p4_room_message_inner(
            room_id,
            body,
            Some(grant_flags),
            key,
            publish,
            Some(sender),
        )
    }

    fn send_p4_room_message_inner(
        &self,
        room_id: &str,
        body: &Value,
        grant_flags: Option<&crate::room_summary::RoomGrantFlags>,
        key: Option<&RoomSendKey>,
        publish: Option<RoomSendPublishHook<'_>>,
        verified: Option<sender::VerifiedRequest<'_>>,
    ) -> Result<Value, DbError> {
        let (sender, current) = match verified {
            Some((post, check)) => (Some(post), check),
            None => (None, &(|_: &str| true) as &dyn Fn(&str) -> bool),
        };
        if key.is_none() && body.get("clientMessageId").is_some_and(|id| !id.is_null()) {
            return Err(DbError::InvalidInput {
                code: "invalid_client_message_id",
                message: "A keyed room request requires its authenticated sender".to_owned(),
            });
        }
        let send_mode = match body.get("sendMode") {
            None | Some(Value::Null) => RoomSendMode::Default,
            Some(Value::String(raw)) => match raw.trim() {
                "" => RoomSendMode::Default,
                "steer" => RoomSendMode::Steer,
                "stop_and_send" => RoomSendMode::StopAndSend,
                "queue" => RoomSendMode::Queue,
                other => {
                    return Err(DbError::InvalidInput {
                        code: "invalid_send_mode",
                        message: format!(
                            "Invalid sendMode '{other}': expected 'steer', 'stop_and_send', or 'queue'"
                        ),
                    });
                }
            },
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_send_mode",
                    message: "sendMode must be a string".to_string(),
                });
            }
        };
        let resume_flag = body.get("resume").and_then(Value::as_bool) == Some(true);
        let raw_content = body
            .get("content")
            .or_else(|| body.get("body"))
            .or_else(|| body.get("bodyText"))
            .or_else(|| body.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if raw_content.is_none() && !resume_flag {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "content is required".to_string(),
            });
        }
        let author_bot_id = body
            .get("senderBotId")
            .or_else(|| body.get("botId"))
            .or_else(|| body.get("authorBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let origin_class = match body.get("originClass") {
            None | Some(Value::Null) => {
                if author_bot_id.is_some() {
                    "bot".to_string()
                } else {
                    "owner".to_string()
                }
            }
            Some(Value::String(raw)) => {
                let trimmed = raw.trim().to_ascii_lowercase();
                if trimmed.is_empty() {
                    if author_bot_id.is_some() {
                        "bot".to_string()
                    } else {
                        "owner".to_string()
                    }
                } else if matches!(
                    trimmed.as_str(),
                    "owner" | "bot" | "guest" | "external" | "system"
                ) {
                    trimmed
                } else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_origin_class",
                        message: format!("Invalid originClass '{trimmed}'"),
                    });
                }
            }
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_origin_class",
                    message: "originClass must be a string".to_string(),
                });
            }
        };
        let author_ref = body
            .get("authorRef")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| author_bot_id.clone())
            .unwrap_or_else(|| origin_class.clone());
        let to_bot_req = body
            .get("handoffToBotId")
            .or_else(|| body.get("toBotId"))
            .or_else(|| body.get("targetBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let handoff_flag = body.get("handoff").and_then(Value::as_bool) == Some(true);
        let brief_text = body
            .get("brief")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| raw_content.clone())
            .unwrap_or_default();
        let now = now_millis();
        let material = crate::material_refs::MaterialRef::from_payload(body)?;

        self.with_conn(|conn| {
            let apply = |tx: &Connection| {
                let mut room = load_room_row(tx, room_id)?;
                if let Some(source) = sender.filter(|source| !source.may_start()) {
                    verify_turn_seq_cas(body, room.turn_seq)?;
                    if room.archived_at.is_some() || matches!(room.state.as_str(), "ARCHIVED" | "ESTOPPED") {
                        return Err(DbError::Conflict {
                            code: "room_not_active",
                            message: "Room cannot accept messages".into(),
                        });
                    }
                    let content = raw_content.as_deref().ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_request",
                        message: "content is required".into(),
                    })?;
                    let chain = ensure_active_chain_tx(tx, &mut room, now)?;
                    if source.corrected {
                        tx.execute(
                            "UPDATE p4_room_chains SET taint=1, authority_ceiling=MIN(authority_ceiling,1)
                             WHERE chain_id=?1",
                            [&chain],
                        )?;
                    }
                    let meta = RoomMessageMeta {
                        reply_target: body.get("replyTarget").filter(|v| v.is_object()).cloned(),
                        ..Default::default()
                    };
                    let msg = insert_room_message_tx(
                        tx, room_id, Some(&chain), &origin_class, &author_ref, content, now, &meta,
                    )?;
                    sender::record_hold(tx, &room, source, body, &msg, to_bot_req.as_deref(), current)?;
                    emit_room_message_event_tx(tx, room_id, Some(&chain), &room.state, room.turn_seq, &msg)?;
                    emit_room_updated_event_tx(tx, room_id)?;
                    return Ok((msg, false, None));
                }
                let reactivate_halted = origin_class == "owner" && resume_flag;
                if reactivate_halted && !matches!(room.state.as_str(), "HALTED_LOOP" | "HALTED_BUDGET") {
                    verify_turn_seq_cas(body, room.turn_seq)?;
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: "Room is not waiting for resume".to_string(),
                    });
                }
                let was_awaiting_owner = room.state == "AWAITING_OWNER";
                let in_flight = matches!(room.state.as_str(), "TURN_ACTIVE" | "ROUTING");
                let require_all = body.pointer("/replyTarget/mode").and_then(Value::as_str)
                    .is_some_and(|mode| mode.trim().eq_ignore_ascii_case("all"));
                if origin_class == "owner" && send_mode == RoomSendMode::Queue
                    && (in_flight || sender.is_some_and(|s| s.queue_only))
                {
                    if room.archived_at.is_some() || matches!(room.state.as_str(), "ARCHIVED" | "ESTOPPED") {
                        return Err(DbError::Conflict {
                            code: "room_not_active",
                            message: "Room cannot accept messages".into(),
                        });
                    }
                    verify_turn_seq_cas(body, room.turn_seq)?;
                    load_run_members(tx, &room, require_all)?;
                    let content = raw_content.as_deref().ok_or_else(|| DbError::InvalidInput {
                        code: "invalid_request",
                        message: "content is required".to_string(),
                    })?;
                    let persisted_rt = body.get("replyTarget").filter(|v| v.is_object());
                    let deep_drill = body
                        .get("deepDrill")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    let (q_item, _) = crate::room_summary::push_room_queue_tx(
                        tx,
                        room_id,
                        content,
                        to_bot_req.as_deref(),
                        persisted_rt,
                        deep_drill,
                        current,
                    )?;
                    if let Some(flags) = grant_flags {
                        crate::room_summary::record_room_queue_flag_tx(tx, flags, &q_item, now)?;
                    }
                    emit_room_updated_event_tx(tx, room_id)?;
                    return Ok((Value::Null, false, Some(q_item)));
                }
                let reactivate_completed = origin_class == "owner" && room.state == "COMPLETED";
                if raw_content.is_none() && !reactivate_halted {
                    return Err(DbError::InvalidInput {
                        code: "invalid_request",
                        message: "content is required".to_string(),
                    });
                }
                let interrupt_stop_and_send = origin_class == "owner"
                    && send_mode == RoomSendMode::StopAndSend
                    && (in_flight || was_awaiting_owner);
                let steer_in_flight =
                    origin_class == "owner" && send_mode == RoomSendMode::Steer && in_flight;
                let start_new_round =
                    reactivate_completed || reactivate_halted || interrupt_stop_and_send;
                if !start_new_round {
                    ensure_room_mutable(&room.state)?;
                }
                if !steer_in_flight {
                    verify_turn_seq_cas(body, room.turn_seq)?;
                }
                let members = load_run_members(tx, &room, require_all)?;
                let idle_owner_start =
                    origin_class == "owner" && room.state == "IDLE" && !handoff_flag;
                let fresh_idle_start =
                    idle_owner_start && !summary_chain_awaits_owner_turn_tx(tx, &room)?;
                let chain_id = if start_new_round || fresh_idle_start {
                    open_fresh_chain_tx(tx, &mut room, now)?
                } else {
                    ensure_active_chain_tx(tx, &mut room, now)?
                };

                if reactivate_halted {
                    tx.execute(
                        "UPDATE p4_room_owner_cards
                         SET status = 'committed', committed_action = 'resume'
                         WHERE room_id = ?1
                           AND kind IN ('halted_loop', 'halted_budget')
                           AND status = 'pending'",
                        [room_id],
                    )?;
                }
                if origin_class == "owner" && was_awaiting_owner {
                    tx.execute(
                        "UPDATE p4_room_owner_cards
                         SET status = 'committed', committed_action = 'owner_reply'
                         WHERE room_id = ?1
                           AND kind = 'ask_owner'
                           AND status = 'pending'",
                        [room_id],
                    )?;
                }

                let persisted_reply_target = body
                    .get("replyTarget")
                    .filter(|v| v.is_object())
                    .cloned();
                let next_turn_seq = room.turn_seq + 1;
                let msg = if let Some(content) = raw_content.as_deref() {
                    let msg_meta = RoomMessageMeta {
                        turn_seq: Some(next_turn_seq),
                        handoff_to: if room.mode == "pipeline"
                            && (handoff_flag || to_bot_req.is_some())
                        {
                            to_bot_req.clone()
                        } else {
                            None
                        },
                        in_room_handoff: room.mode == "pipeline"
                            && (handoff_flag || to_bot_req.is_some()),
                        reply_target: persisted_reply_target,
                        ..RoomMessageMeta::default()
                    };
                    Some(insert_room_message_tx(
                        tx,
                        room_id,
                        Some(&chain_id),
                        &origin_class,
                        &author_ref,
                        content,
                        now,
                        &msg_meta,
                    )?)
                } else {
                    None
                };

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
                            if let Some(inserted) = msg.as_ref() {
                                emit_room_message_event_tx(
                                    tx,
                                    room_id,
                                    Some(&chain_id),
                                    "COMPLETED",
                                    next_turn_seq,
                                    inserted,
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
                            return Ok((msg.unwrap_or(Value::Null), false, None));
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
                    if let Some(inserted) = msg.as_ref() {
                        emit_room_message_event_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            final_state,
                            next_turn_seq,
                            inserted,
                        )?;
                    }
                    if halted.is_none() {
                        emit_room_updated_event_tx(tx, room_id)?;
                    }
                } else if steer_in_flight {
                    let changed = tx.execute(
                        "UPDATE p4_rooms
                         SET turn_seq = turn_seq + 1, updated_at = ?1
                         WHERE room_id = ?2 AND turn_seq = ?3",
                        params![now, room.room_id, room.turn_seq],
                    )?;
                    if changed != 1 {
                        return Err(DbError::Conflict {
                            code: "turn_seq_conflict",
                            message: "Concurrent room update detected".to_string(),
                        });
                    }
                    if let Some(inserted) = msg.as_ref() {
                        emit_room_message_event_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            room.state.as_str(),
                            next_turn_seq,
                            inserted,
                        )?;
                    }
                    if let Some(flags) = grant_flags {
                        crate::room_summary::record_room_steer_flag_tx(tx, flags, now)?;
                    }
                    emit_room_updated_event_tx(tx, room_id)?;
                    return Ok((msg.unwrap_or(Value::Null), true, None));
                } else {
                    let next_owner = if start_new_round {
                        initial_turn_owner(&room, &members)
                    } else {
                        room.turn_owner.clone().or_else(|| initial_turn_owner(&room, &members))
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
                    if let Some(inserted) = msg.as_ref() {
                        emit_room_message_event_tx(
                            tx,
                            room_id,
                            Some(&chain_id),
                            next_state,
                            next_turn_seq,
                            inserted,
                        )?;
                    }
                    emit_room_updated_event_tx(tx, room_id)?;
                }
                Ok((msg.unwrap_or(Value::Null), false, None))
            };
            with_write_tx(conn, |tx| {
                if let Some(key) = key && let Some(prior) = key.replay(tx, room_id)? {
                    return Ok(prior);
                }
                let (msg, steered, queued_item_opt) = apply(tx)?;
                let row = load_room_row(tx, room_id)?;
                if let Some(source) = sender.filter(|source| source.may_start())
                    && let Some(id) = queued_item_opt.as_ref()
                        .and_then(|v| v["queueId"].as_str())
                        .or(row.active_chain_id.as_deref())
                {
                    source.bind(tx, room_id, id)?;
                }
                let summary = serialize_room_summary(tx, &row, true)?;
                let request_owner = || {
                    queued_item_opt.as_ref().and_then(|q| q["queueId"].as_str())
                        .or_else(|| msg["messageId"].as_str())
                        .ok_or_else(|| DbError::InvalidInput {
                            code: "invalid_request",
                            message: "Room attachments require a message".to_string(),
                        })
                };
                if let Some(material) = &material {
                    crate::material_refs::save_room_material_tx(tx, room_id, request_owner()?, material)?;
                }
                if let Some(publish) = publish {
                    let owner = request_owner()?;
                    let ids = publish(tx)?;
                    set_room_meta_tx(tx, room_id, &format!("attachments:{owner}"), Some(&serde_json::to_string(&ids)?))?;
                }
                if let Some(key) = key {
                    let receipt = RoomSendReceipt {
                        digest: &key.digest,
                        message: msg["messageId"].as_str(),
                        queue: queued_item_opt.as_ref().and_then(|q| q["queueId"].as_str()),
                        steered,
                        inactive_hold:false,
                    };
                    set_room_meta_tx(tx, room_id, &key.suffix, Some(&serde_json::to_string(&receipt)?))?;
                }
                let mut out = summary;
                out["queued"] = Value::Bool(queued_item_opt.is_some());
                if let Some(q_item) = queued_item_opt {
                    out["queueItem"] = q_item;
                }
                out["message"] = msg;
                out["steered"] = Value::Bool(steered);
                Ok(out)
            })
        })
    }

    /// Reopens a completed room on a fresh chain to answer an owner steer message sent during its final turn.
    pub fn reopen_p4_room_for_steered_followup(
        &self,
        room_id: &str,
        expected_chain_id: Option<&str>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                if room.state != "COMPLETED" {
                    return Err(DbError::Conflict {
                        code: "room_not_completed",
                        message: format!(
                            "Room {room_id} is in state '{}' and cannot reopen for steered follow-up",
                            room.state
                        ),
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
                let members = load_run_members(tx, &room, false)?;
                if members.is_empty() {
                    return Err(DbError::InvalidInput {
                        code: "room_has_no_members",
                        message: format!("Room {room_id} has no members"),
                    });
                }
                open_fresh_chain_tx(tx, &mut room, now)?;
                let next_owner = initial_turn_owner(&room, &members);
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
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, true)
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
                let members = load_run_members(tx, &room, false)?;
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

    /// Halts a room immediately with optional CAS `turnSeq` check and optional `botId` target check.
    pub fn halt_p4_room(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        self.halt_p4_room_on_commit(room_id, body, None)
    }

    pub fn halt_p4_room_on_commit(
        &self,
        room_id: &str,
        body: &Value,
        on_commit: Option<&mut dyn FnMut()>,
    ) -> Result<Value, DbError> {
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
        let target_bot_id = body
            .get("botId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let expected_chain_id = body
            .get("expectedChainId")
            .or_else(|| body.get("chainId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        self.with_conn(|conn| {
            let mut out = with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                verify_turn_seq_cas(body, room.turn_seq)?;
                if room.state == "ARCHIVED" {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                if let Some(expected_chain) = expected_chain_id.as_deref()
                    && room.active_chain_id.as_deref() != Some(expected_chain)
                {
                    return Err(DbError::Conflict {
                        code: "room_chain_superseded",
                        message: format!("Room {room_id} moved to a newer chain"),
                    });
                }
                if let Some(requested_bot) = target_bot_id.as_deref()
                    && room.turn_owner.as_deref() != Some(requested_bot)
                {
                    return Err(DbError::Conflict {
                        code: "bot_not_turn_owner",
                        message: format!(
                            "Bot {requested_bot} is not the active turn owner ({})",
                            room.turn_owner.as_deref().unwrap_or("none")
                        ),
                    });
                }
                let card_bot = target_bot_id.as_deref().or(room.turn_owner.as_deref());
                halt_room_state_tx(tx, &room, target_state, &reason, card_bot, now)?;
                let row = load_room_row(tx, room_id)?;
                serialize_room_summary(tx, &row, true)
            })?;
            if let Some(after_halt) = on_commit {
                after_halt();
            }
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
                archive_p4_room_tx(tx, &room, now)?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })?;
            let row = load_room_row(conn, room_id)?;
            serialize_room_summary(conn, &row, true)
        })
    }

    pub fn delete_p4_room(&self, room_id: &str) -> Result<(), DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let purging: bool = tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM history_purge WHERE kind = 'room' AND owner_id = ?1)",
                    [room_id],
                    |r| r.get(0),
                )?;
                if purging {
                    return Err(DbError::NotFound {
                        code: "room_not_found",
                        message: format!("No room {room_id}"),
                    });
                }
                let room = load_room_row(tx, room_id)?;
                archive_p4_room_tx(tx, &room, now)?;
                af_desk_db_base::storage_maintenance::enqueue_history_purge_tx(
                    tx, "room", room_id, now,
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(())
            })
        })
    }
}

fn halt_room_state_tx(
    tx: &Connection,
    room: &RoomRow,
    target_state: &str,
    reason: &str,
    card_bot: Option<&str>,
    now: i64,
) -> Result<(), DbError> {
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
        if target_state != "ESTOPPED" {
            let card_kind = if target_state == "HALTED_BUDGET" {
                "halted_budget"
            } else {
                "halted_loop"
            };
            insert_owner_card_tx(
                tx,
                &OwnerCardInsert {
                    kind: card_kind,
                    room_id: &room.room_id,
                    chain_id: cid,
                    reason,
                    bot_id: card_bot,
                    prompt: None,
                    status: "pending",
                    options_json: None,
                    evidence_json: None,
                    expires_at: None,
                    now_ms: now,
                },
            )?;
        }
    }
    set_room_meta_tx(tx, &room.room_id, "halt_reason", Some(reason))?;
    append_event_on_conn(
        tx,
        None,
        "room.halted",
        &json!({
            "roomId": &room.room_id,
            "state": target_state,
            "reason": reason,
            "haltReason": reason,
            "botId": card_bot,
        }),
    )?;
    emit_room_updated_event_tx(tx, &room.room_id)?;
    Ok(())
}

pub(crate) fn halt_active_rooms_for_bot_tx(
    tx: &Connection,
    bot_id: &str,
    reason: &str,
    now_ms: i64,
) -> Result<Vec<String>, DbError> {
    let mut stmt = tx.prepare(
        "SELECT room_id FROM p4_rooms
         WHERE turn_owner = ?1 AND state IN ('TURN_ACTIVE', 'ROUTING')",
    )?;
    let room_ids: Vec<String> = stmt
        .query_map([bot_id], |r| r.get(0))?
        .collect::<Result<Vec<_>, _>>()?;
    drop(stmt);
    for room_id in &room_ids {
        let room = load_room_row(tx, room_id)?;
        halt_room_state_tx(tx, &room, "HALTED_LOOP", reason, Some(bot_id), now_ms)?;
    }
    Ok(room_ids)
}

fn archive_p4_room_tx(tx: &Connection, room: &RoomRow, now: i64) -> Result<(), DbError> {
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_db() -> DeskDb {
        let migrations = crate::test_support::migrations_dir();
        let db = DeskDb::open_in_memory(Some(&migrations)).expect("open in-memory db");
        crate::test_support::seed_room_bots(
            &db,
            &[
                "bot-a",
                "bot-b",
                "bot-c",
                "bot-claude",
                "bot-codex",
                "bot-agy",
                "bot-coord",
                "bot-worker",
            ],
        );
        db
    }

    #[test]
    fn room_roster_rejects_invalid_ids_and_preserves_previous_members_on_error() {
        let db = test_db();
        let room = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "roster", "members": ["bot-a", "bot-b"], "coordinatorBotId": "bot-a"
            }))
            .unwrap();
        for bad in [
            json!({"members": ["bot-b"]}),
            json!({"coordinatorBotId": null}),
            json!({"members": ["bot-b"], "coordinatorBotId": null}),
            json!({"members": ["bot-a", {"botId": "ghost"}]}),
            json!({"memberBotIds": ["bot-a", {}]}),
            json!({"botIds": ["bot-a", " "]}),
            json!({"members": null}),
            json!({"members": [], "botIds": ["bot-a"]}),
            json!({"coordinatorBotId": "bot-c"}),
            json!({"coordinatorBotId": 1}),
        ] {
            let mut body = bad;
            body["roomId"] = json!("roster");
            assert!(
                matches!(
                    db.update_p4_room("roster", &body),
                    Err(DbError::InvalidInput { .. })
                ),
                "{body}"
            );
            assert!(
                matches!(
                    db.create_or_upsert_p4_room(&body),
                    Err(DbError::InvalidInput { .. })
                ),
                "{body}"
            );
            let stored = db.get_p4_room("roster").unwrap();
            for key in ["members", "coordinatorBotId", "turnSeq", "updatedAt"] {
                assert_eq!(stored[key], room[key], "{key}: {body}");
            }
        }
        let updated = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "roster", "memberBotIds": ["bot-a", {"botId":"bot-b"}],
                "members": ["bot-a","bot-b"], "coordinatorBotId":"bot-b", "starterPrompt":"begin"
            }))
            .unwrap();
        assert_eq!(updated["turnOwner"], "bot-b");
        assert_eq!(updated["coordinatorBotId"], "bot-b");
    }

    #[test]
    fn room_reply_all_rejects_unavailable_members_before_queueing_or_recording() {
        let db = test_db();
        db.create_or_upsert_p4_room(&json!({"roomId":"all","members":["bot-a","bot-b"]}))
            .unwrap();
        db.upsert_exec_host(
            &json!({"hostId":"remote","kind":"ssh","label":"Remote","address":"192.0.2.1"}),
        )
        .unwrap();
        let all = json!({"content":"no partial delivery","sendMode":"queue","replyTarget":{"mode":" ALL "}});
        db.update_bot("bot-b", &json!({"execHostId":"remote"}))
            .unwrap();
        assert!(matches!(
            db.send_p4_room_message("all", &all),
            Err(DbError::InvalidInput {
                code: "host_unavailable",
                ..
            })
        ));
        let idle = db.get_p4_room("all").unwrap();
        assert_eq!(idle["messages"], json!([]));
        assert_eq!(idle["state"], "IDLE");
        db.update_bot("bot-b", &json!({"execHostId":"local","state":"paused"}))
            .unwrap();
        db.send_p4_room_message(
            "all",
            &json!({"content":"solo","replyTarget":{"mode":"bot","botId":"bot-a"}}),
        )
        .unwrap();
        assert!(matches!(
            db.send_p4_room_message("all", &all),
            Err(DbError::Conflict {
                code: "scope_paused",
                ..
            })
        ));
        let active = db.get_p4_room("all").unwrap();
        assert_eq!(active["queuedCount"], 0);
        assert_eq!(active["messages"].as_array().unwrap().len(), 1);
    }

    #[test]
    fn send_mode_steer_and_stop_and_send_handle_in_flight_turns_without_spurious_conflict() {
        let db = test_db();
        let created = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-interrupt-1",
                "name": "Council",
                "mode": "standup",
                "memberBotIds": ["bot-a", "bot-b", "bot-c"],
                "starterPrompt": "Start standup"
            }))
            .expect("create room");
        let chain_one = created["activeChainId"]
            .as_str()
            .expect("chain_one")
            .to_string();
        let stale_seq = created["turnSeq"].as_i64().expect("turnSeq");

        let hop1 = db
            .commit_p4_room_bot_turn(&RoomBotTurnCommit {
                room_id: "room-interrupt-1".to_string(),
                expected_chain_id: Some(chain_one.clone()),
                expected_turn_seq: None,
                expected_turn_progress: None,
                bot_id: "bot-a".to_string(),
                content: "Bot A update".to_string(),
                provider: Some("codex".to_string()),
                model: None,
                handoff_summary: None,
                status: "done".to_string(),
                tool_events: Vec::new(),
                tokens_used: 120,
                duration_ms: None,
                action_proposal: None,
                next: RoomTurnNext::NextBot {
                    bot_id: "bot-b".to_string(),
                    brief: "Bot A update".to_string(),
                    record_handoff: false,
                },
            })
            .expect("hop 1");
        assert_eq!(hop1.room["standupNextIndex"], 1);
        assert_eq!(hop1.room["turnOwner"], "bot-b");
        assert_eq!(hop1.room["activeChainTokensUsed"], 120);

        let steered = db
            .send_p4_room_message(
                "room-interrupt-1",
                &json!({
                    "content": "Focus on security risks next.",
                    "sendMode": "steer",
                    "turnSeq": stale_seq
                }),
            )
            .expect("steer must not 409 on stale turnSeq");
        assert_eq!(steered["steered"], true);
        assert_eq!(steered["activeChainId"], chain_one);
        assert_eq!(steered["standupNextIndex"], 1);
        assert_eq!(steered["turnOwner"], "bot-b");
        assert_eq!(steered["state"], "TURN_ACTIVE");

        let stale_stop = db.send_p4_room_message(
            "room-interrupt-1",
            &json!({
                "content": "Stale stop_and_send must not halt newer turn.",
                "sendMode": "stop_and_send",
                "turnSeq": stale_seq
            }),
        );
        assert!(matches!(
            stale_stop,
            Err(DbError::Conflict {
                code: "turn_seq_conflict",
                ..
            })
        ));

        let current_seq = steered["turnSeq"].as_i64().expect("current turnSeq");
        let restarted = db
            .send_p4_room_message(
                "room-interrupt-1",
                &json!({
                    "content": "Reset topic: mobile launch plan.",
                    "sendMode": "stop_and_send",
                    "turnSeq": current_seq
                }),
            )
            .expect("stop_and_send with matching turnSeq must open a fresh chain");
        assert_eq!(restarted["steered"], false);
        assert_ne!(restarted["activeChainId"], chain_one);
        assert_eq!(restarted["standupNextIndex"], 0);
        assert_eq!(restarted["hops"], 0);
        assert_eq!(restarted["turnOwner"], "bot-a");
        assert_eq!(restarted["state"], "TURN_ACTIVE");
        assert_eq!(restarted["activeChainTokensUsed"], 0);

        let invalid = db.send_p4_room_message(
            "room-interrupt-1",
            &json!({ "content": "bad", "sendMode": "unknown_mode" }),
        );
        assert!(matches!(
            invalid,
            Err(DbError::InvalidInput {
                code: "invalid_send_mode",
                ..
            })
        ));

        let idle_room = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-idle-cas",
                "name": "Idle CAS Room",
                "mode": "coordinator",
                "memberBotIds": ["bot-a"]
            }))
            .expect("create idle room");
        assert_eq!(idle_room["state"], "IDLE");
        let stale_idle_steer = db.send_p4_room_message(
            "room-idle-cas",
            &json!({ "content": "stale steer on idle", "sendMode": "steer", "turnSeq": 999 }),
        );
        assert!(matches!(
            stale_idle_steer,
            Err(DbError::Conflict {
                code: "turn_seq_conflict",
                ..
            })
        ));
        let stale_idle_stop = db.send_p4_room_message(
            "room-idle-cas",
            &json!({
                "content": "stale stop_and_send on idle",
                "sendMode": "stop_and_send",
                "turnSeq": 999
            }),
        );
        assert!(matches!(
            stale_idle_stop,
            Err(DbError::Conflict {
                code: "turn_seq_conflict",
                ..
            })
        ));
    }

    #[test]
    fn room_budget_upsert_only_changes_future_chains() {
        let db = test_db();
        let first = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "budget-edit", "memberBotIds": ["bot-a"],
                "starterPrompt": "first", "chainTokenBudget": 1500, "maxHops": 2
            }))
            .expect("start chain");
        let lowered = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "budget-edit", "chainTokenBudget": 12, "maxHops": 1
            }))
            .expect("lower next budget");
        assert_eq!(lowered["chainTokenBudget"], 12);
        assert_eq!(lowered["maxHops"], 1);
        assert_eq!(lowered["activeChainId"], first["activeChainId"]);
        assert_eq!(lowered["activeChainTokenBudget"], 1500);
        let renamed = db
            .create_or_upsert_p4_room(&json!({"roomId": "budget-edit", "name": "Renamed"}))
            .expect("omit budget");
        assert_eq!(renamed["chainTokenBudget"], 12);
        for invalid in [json!(0), json!(-1), json!("12"), json!(1.5), Value::Null] {
            assert!(matches!(
                db.create_or_upsert_p4_room(&json!({
                    "roomId": "budget-edit", "chainTokenBudget": invalid
                })),
                Err(DbError::InvalidInput { .. })
            ));
        }
        for budget in [12, 2400] {
            if budget == 2400 {
                db.create_or_upsert_p4_room(&json!({
                    "roomId": "budget-edit", "chainTokenBudget": budget
                }))
                .expect("raise next budget");
            }
            let next = db
                .send_p4_room_message(
                    "budget-edit",
                    &json!({"content": "restart", "sendMode": "stop_and_send"}),
                )
                .expect("start another chain");
            assert_ne!(next["activeChainId"], first["activeChainId"]);
            assert_eq!(next["activeChainTokenBudget"], budget);
        }
    }

    #[test]
    fn token_budget_halts_chain_and_resume_and_per_bot_halt_work() {
        let db = test_db();
        let created = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-budget-1",
                "name": "Budgeted Room",
                "mode": "pipeline",
                "memberBotIds": ["bot-a", "bot-b"],
                "chainTokenBudget": 500,
                "starterPrompt": "Analyze pricing"
            }))
            .expect("create room");
        let chain_one = created["activeChainId"]
            .as_str()
            .expect("chain_one")
            .to_string();
        assert_eq!(created["activeChainTokensUsed"], 0);
        assert_eq!(created["activeChainTokenBudget"], 500);

        let mismatch_halt = db.halt_p4_room(
            "room-budget-1",
            &json!({ "botId": "bot-b", "reason": "wrong_bot" }),
        );
        assert!(matches!(
            mismatch_halt,
            Err(DbError::Conflict {
                code: "bot_not_turn_owner",
                ..
            })
        ));

        let halted_budget = db
            .commit_p4_room_bot_turn(&RoomBotTurnCommit {
                room_id: "room-budget-1".to_string(),
                expected_chain_id: Some(chain_one.clone()),
                expected_turn_seq: None,
                expected_turn_progress: None,
                bot_id: "bot-a".to_string(),
                content: "Heavy analysis completed".to_string(),
                provider: Some("codex".to_string()),
                model: None,
                handoff_summary: None,
                status: "done".to_string(),
                tool_events: Vec::new(),
                tokens_used: 550,
                duration_ms: None,
                action_proposal: None,
                next: RoomTurnNext::NextBot {
                    bot_id: "bot-b".to_string(),
                    brief: "Continue".to_string(),
                    record_handoff: true,
                },
            })
            .expect("commit over-budget turn");
        assert_eq!(halted_budget.room["state"], "HALTED_BUDGET");
        assert!(halted_budget.next_bot_id.is_none());
        assert_eq!(halted_budget.room["activeChainTokensUsed"], 550);
        assert_eq!(halted_budget.room["activeChainTokenBudget"], 500);
        assert!(
            halted_budget
                .halted_reason
                .as_deref()
                .is_some_and(|r| r.starts_with("token_budget_exceeded:"))
        );
        let cards = halted_budget.room["ownerCards"].as_array().expect("cards");
        assert_eq!(cards.len(), 1);
        assert_eq!(cards[0]["kind"], "halted_budget");
        assert_eq!(cards[0]["status"], "pending");

        let msg_count_before_resume = halted_budget.room["messages"]
            .as_array()
            .expect("messages")
            .len();
        let resumed = db
            .send_p4_room_message("room-budget-1", &json!({ "resume": true }))
            .expect("resume halted budget room without explicit content");
        assert_eq!(resumed["state"], "TURN_ACTIVE");
        assert_eq!(resumed["turnOwner"], "bot-a");
        assert_ne!(resumed["activeChainId"], chain_one);
        assert_eq!(resumed["activeChainTokensUsed"], 0);
        assert!(resumed["message"].is_null());
        assert_eq!(
            resumed["messages"].as_array().expect("messages").len(),
            msg_count_before_resume
        );
        let cards_after_resume = resumed["ownerCards"].as_array().expect("cards");
        assert_eq!(cards_after_resume[0]["status"], "committed");
        let stale_resume = db.send_p4_room_message(
            "room-budget-1",
            &json!({
                "content": "other device",
                "resume": true,
                "turnSeq": halted_budget.room["turnSeq"],
                "sendMode": "steer"
            }),
        );
        assert!(matches!(
            stale_resume,
            Err(DbError::Conflict {
                code: "turn_seq_conflict",
                ..
            })
        ));
        assert_eq!(
            db.get_p4_room("room-budget-1").unwrap()["messages"],
            resumed["messages"]
        );

        let stale_chain_halt = db.halt_p4_room(
            "room-budget-1",
            &json!({ "expectedChainId": chain_one, "reason": "stale_chain" }),
        );
        assert!(matches!(
            stale_chain_halt,
            Err(DbError::Conflict {
                code: "room_chain_superseded",
                ..
            })
        ));

        let final_over_budget = db
            .commit_p4_room_bot_turn(&RoomBotTurnCommit {
                room_id: "room-budget-1".to_string(),
                expected_chain_id: resumed["activeChainId"].as_str().map(ToString::to_string),
                expected_turn_seq: None,
                expected_turn_progress: None,
                bot_id: "bot-a".to_string(),
                content: "Final wrap-up over budget".to_string(),
                provider: Some("codex".to_string()),
                model: None,
                handoff_summary: None,
                status: "done".to_string(),
                tool_events: Vec::new(),
                tokens_used: 600,
                duration_ms: None,
                action_proposal: None,
                next: RoomTurnNext::Completed,
            })
            .expect("final turn completes even if tokens >= budget");
        assert_eq!(final_over_budget.room["state"], "COMPLETED");
        assert!(final_over_budget.halted_reason.is_none());
        assert_eq!(final_over_budget.room["activeChainTokensUsed"], 600);

        let halt_none_owner = db.halt_p4_room(
            "room-budget-1",
            &json!({ "botId": "bot-a", "reason": "stop_when_idle" }),
        );
        assert!(matches!(
            halt_none_owner,
            Err(DbError::Conflict {
                code: "bot_not_turn_owner",
                ..
            })
        ));

        let reactivated = db
            .send_p4_room_message("room-budget-1", &json!({ "content": "Next round" }))
            .expect("reactivate completed room");
        assert_eq!(reactivated["turnOwner"], "bot-a");

        let stopped_bot = db
            .halt_p4_room(
                "room-budget-1",
                &json!({ "botId": "bot-a", "reason": "stop_bot_a" }),
            )
            .expect("halt matching turn owner bot-a");
        assert_eq!(stopped_bot["state"], "HALTED_LOOP");
        assert_eq!(stopped_bot["haltReason"], "stop_bot_a");
    }

    #[test]
    fn action_proposal_cards_enforce_idempotency_and_ttl_expiry() {
        let db = test_db();
        let created = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-cards-1",
                "name": "Action Cards Room",
                "mode": "coordinator",
                "memberBotIds": ["bot-a"],
                "starterPrompt": "Propose next steps"
            }))
            .expect("create room");
        let chain_id = created["activeChainId"]
            .as_str()
            .expect("chain id")
            .to_string();

        let future_exp = now_millis() + 60_000;
        let card = db
            .create_p4_room_action_proposal_card(
                "room-cards-1",
                Some(&chain_id),
                Some("bot-a"),
                &RoomActionProposalInsert {
                    reason: "Choose next deliverable".to_string(),
                    prompt: Some("Select one action".to_string()),
                    options_json: r#"[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"Save"}]"#.to_string(),
                    evidence_json: None,
                    expires_at: Some(future_exp),
                },
            )
            .expect("create proposal card");
        let card_id = card["cardId"].as_str().expect("cardId").to_string();
        assert_eq!(card["kind"], "action_proposal");
        assert_eq!(card["status"], "pending");
        assert_eq!(card["evidenceJson"], Value::Null);
        assert_eq!(card["a2ui"]["surfaceId"], card_id);
        assert_eq!(
            card["a2ui"]["catalogId"],
            af_protocol::a2ui_express::A2UI_CATALOG_ID
        );
        assert_eq!(card["a2ui"]["root"], "root");

        let settled = db
            .settle_p4_room_owner_card(
                "room-cards-1",
                &card_id,
                "committed",
                "save_research_artifact",
                Some("rooms/room-cards-1/artifacts/report.md"),
            )
            .expect("commit card once");
        assert_eq!(settled.card["status"], "committed");
        assert_eq!(settled.card["committedAction"], "save_research_artifact");
        assert_eq!(
            settled.card["committedRef"],
            "rooms/room-cards-1/artifacts/report.md"
        );
        assert!(settled.card.get("a2ui").is_none());

        let double_commit = db.settle_p4_room_owner_card(
            "room-cards-1",
            &card_id,
            "committed",
            "save_research_artifact",
            Some("again"),
        );
        assert!(matches!(
            double_commit,
            Err(DbError::Conflict {
                code: "card_already_settled",
                ..
            })
        ));

        let expired_card = db
            .create_p4_room_action_proposal_card(
                "room-cards-1",
                Some(&chain_id),
                Some("bot-a"),
                &RoomActionProposalInsert {
                    reason: "Stale proposal".to_string(),
                    prompt: None,
                    options_json: "[]".to_string(),
                    evidence_json: None,
                    expires_at: Some(now_millis() - 1_000),
                },
            )
            .expect("create expired card");
        let expired_id = expired_card["cardId"]
            .as_str()
            .expect("expired id")
            .to_string();
        assert!(expired_card.get("a2ui").is_none());

        let expired_with_options = db
            .create_p4_room_action_proposal_card(
                "room-cards-1",
                Some(&chain_id),
                Some("bot-a"),
                &RoomActionProposalInsert {
                    reason: "Expired proposal with options".to_string(),
                    prompt: None,
                    options_json:
                        r#"[{"optionId":"opt-exp","actionKind":"dismiss","label":"Close"}]"#
                            .to_string(),
                    evidence_json: None,
                    expires_at: Some(now_millis() - 1_000),
                },
            )
            .expect("create expired card with options");
        assert_eq!(expired_with_options["status"], "expired");
        assert!(expired_with_options.get("a2ui").is_none());
        let expired_err =
            db.settle_p4_room_owner_card("room-cards-1", &expired_id, "committed", "dismiss", None);
        assert!(matches!(
            expired_err,
            Err(DbError::Gone {
                code: "card_expired",
                ..
            })
        ));
        let reloaded = db
            .get_p4_room_owner_card("room-cards-1", &expired_id)
            .expect("reload expired card");
        assert_eq!(reloaded["status"], "expired");
    }

    #[test]
    fn schedule_only_and_estopped_bots_are_rejected_from_group_rooms() {
        let db = test_db();
        let regular_bot = db
            .create_bot(&json!({
                "slug": "pm-bot",
                "displayName": "PM 봇",
                "role": "프로덕트 기획",
            }))
            .expect("create regular bot");
        let schedule_bot = db
            .create_bot(&json!({
                "slug": "daily-watch-competitors",
                "displayName": "경쟁 레포 감시",
                "kind": "schedule",
                "role": "스케줄 전용",
            }))
            .expect("create schedule bot");
        assert_eq!(regular_bot["roomEligible"], true);
        assert_eq!(schedule_bot["roomEligible"], false);

        let rejected = db.create_or_upsert_p4_room(&json!({
            "name": "Invalid Room",
            "memberBotIds": [regular_bot["botId"], schedule_bot["botId"]],
        }));
        assert!(matches!(
            rejected,
            Err(DbError::InvalidInput {
                code: "room_member_not_eligible",
                ..
            })
        ));

        let created = db
            .create_or_upsert_p4_room(&json!({
                "name": "Valid Room",
                "memberBotIds": [regular_bot["botId"]],
            }))
            .expect("regular bot room succeeds");
        let room_id = created["roomId"].as_str().expect("room id");
        let update_rejected = db.update_p4_room(
            room_id,
            &json!({
                "memberBotIds": [regular_bot["botId"], schedule_bot["botId"]],
            }),
        );
        assert!(matches!(
            update_rejected,
            Err(DbError::InvalidInput {
                code: "room_member_not_eligible",
                ..
            })
        ));
    }

    #[test]
    fn reconcile_orphaned_rooms_on_boot_resets_active_rooms_and_settles_chain_passes() {
        let db = test_db();
        let active = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-boot-active",
                "name": "Boot Active",
                "mode": "pipeline",
                "members": ["bot-a", "bot-b"],
                "starterPrompt": "Run pipeline"
            }))
            .expect("create active room");
        let chain_id = active["activeChainId"]
            .as_str()
            .expect("chain id")
            .to_string();
        assert_eq!(active["state"], "TURN_ACTIVE");

        db.reserve_chain_pass(&chain_id, "pass-orphan-1", 100)
            .expect("reserve chain pass");

        let done_room = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-boot-done",
                "name": "Boot Done",
                "mode": "standup",
                "members": ["bot-a"],
                "starterPrompt": "Finish"
            }))
            .expect("create done room");
        db.commit_p4_room_bot_turn(&RoomBotTurnCommit {
            room_id: "room-boot-done".to_string(),
            expected_chain_id: done_room["activeChainId"].as_str().map(ToString::to_string),
            expected_turn_seq: None,
            expected_turn_progress: None,
            bot_id: "bot-a".to_string(),
            content: "Done".to_string(),
            provider: Some("codex".to_string()),
            model: None,
            handoff_summary: None,
            status: "done".to_string(),
            tool_events: Vec::new(),
            tokens_used: 0,
            duration_ms: Some(10),
            action_proposal: None,
            next: RoomTurnNext::Completed,
        })
        .expect("complete room");

        let (rooms_fixed, passes_fixed) = db
            .reconcile_orphaned_rooms_on_boot()
            .expect("reconcile on boot");
        assert_eq!(rooms_fixed, 1);
        assert_eq!(passes_fixed, 1);

        let after_active = db.get_p4_room("room-boot-active").expect("get active");
        assert_eq!(after_active["state"], "IDLE");
        assert!(after_active["turnOwner"].is_null());
        assert_eq!(after_active["activeChainTokensUsed"], 100);
        assert!(
            after_active["messages"]
                .as_array()
                .expect("messages")
                .iter()
                .any(|m| m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("서버 재시작으로 이전 턴이 중단"))),
            "boot reconciliation must post interruption notice: {after_active}"
        );

        let secret_rejected = db.append_p4_room_notice_message(
            "room-boot-active",
            "leaked sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF",
            Some("system"),
        );
        assert!(matches!(
            secret_rejected,
            Err(DbError::InvalidInput {
                code: "secret_detected",
                ..
            })
        ));

        let after_done = db.get_p4_room("room-boot-done").expect("get done");
        assert_eq!(after_done["state"], "COMPLETED");

        let unsettled_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM chain_pass WHERE actual IS NULL",
                    [],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("count unsettled passes");
        assert_eq!(unsettled_count, 0);

        let (rooms_again, passes_again) = db
            .reconcile_orphaned_rooms_on_boot()
            .expect("idempotent second reconcile");
        assert_eq!(rooms_again, 0);
        assert_eq!(passes_again, 0);
    }

    #[test]
    fn commit_p4_room_bot_turn_rejects_stale_turn_seq_and_progress_without_double_commit() {
        let db = test_db();
        let created = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-idemp-1",
                "name": "Idempotency Room",
                "mode": "standup",
                "members": ["bot-a", "bot-b"],
                "starterPrompt": "Start"
            }))
            .expect("create room");
        let chain_id = created["activeChainId"]
            .as_str()
            .expect("chain id")
            .to_string();
        let initial_seq = created["turnSeq"].as_i64().expect("turnSeq");

        let commit = RoomBotTurnCommit {
            room_id: "room-idemp-1".to_string(),
            expected_chain_id: Some(chain_id.clone()),
            expected_turn_seq: Some(initial_seq),
            expected_turn_progress: Some((0, 0)),
            bot_id: "bot-a".to_string(),
            content: "First bot reply".to_string(),
            provider: Some("codex".to_string()),
            model: None,
            handoff_summary: None,
            status: "done".to_string(),
            tool_events: Vec::new(),
            tokens_used: 120,
            duration_ms: Some(40),
            action_proposal: None,
            next: RoomTurnNext::NextBot {
                bot_id: "bot-b".to_string(),
                brief: "First bot reply".to_string(),
                record_handoff: false,
            },
        };
        let first = db.commit_p4_room_bot_turn(&commit).expect("first commit");
        assert_eq!(first.room["activeChainTokensUsed"], 120);

        let retry_stale_seq = db.commit_p4_room_bot_turn(&commit);
        assert!(matches!(
            retry_stale_seq,
            Err(DbError::Conflict {
                code: "turn_seq_conflict",
                ..
            })
        ));

        let mut retry_stale_progress = commit.clone();
        retry_stale_progress.expected_turn_seq = None;
        let retry_prog_err = db.commit_p4_room_bot_turn(&retry_stale_progress);
        assert!(matches!(
            retry_prog_err,
            Err(DbError::Conflict {
                code: "turn_seq_conflict",
                ..
            })
        ));

        let room_after = db.get_p4_room("room-idemp-1").expect("get room");
        let assistant_msgs = room_after["messages"]
            .as_array()
            .expect("msgs")
            .iter()
            .filter(|m| m["senderRole"].as_str() == Some("assistant"))
            .count();
        assert_eq!(assistant_msgs, 1);
        assert_eq!(room_after["activeChainTokensUsed"], 120);
    }

    #[test]
    fn owner_card_evidence_migration_and_legacy_backfill_d01_d02_d03() {
        let db = test_db();
        let (has_col, has_mig) = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare("PRAGMA table_info(p4_room_owner_cards)")?;
                let cols: Vec<String> = stmt
                    .query_map([], |r| r.get::<_, String>(1))?
                    .collect::<Result<Vec<_>, _>>()?;
                let mig_applied: Option<i64> = conn
                    .query_row(
                        "SELECT 1 FROM __drizzle_migrations WHERE name = '20261206120000_room_owner_card_evidence' LIMIT 1",
                        [],
                        |r| r.get(0),
                    )
                    .optional()?;
                Ok((cols.iter().any(|c| c == "evidence_json"), mig_applied.is_some()))
            })
            .expect("inspect schema");
        assert!(has_col, "D01: evidence_json column must exist");
        assert!(
            has_mig,
            "D01: room_owner_card_evidence migration must be recorded"
        );

        let legacy_dir = std::env::temp_dir().join(format!("af_dc1_legacy_{}", new_uuid()));
        let legacy_migs = legacy_dir.join("migrations");
        std::fs::create_dir_all(&legacy_migs).expect("create legacy dir");
        let real_migs = crate::migrate::find_migrations_dir(None).expect("find migrations");
        for entry in std::fs::read_dir(&real_migs).expect("read migrations") {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            if name.to_string_lossy() == "20261206120000_room_owner_card_evidence" {
                continue;
            }
            let src_sql = entry.path().join("migration.sql");
            if src_sql.is_file() {
                let dst_dir = legacy_migs.join(&name);
                std::fs::create_dir_all(&dst_dir).expect("dst mig dir");
                std::fs::copy(&src_sql, dst_dir.join("migration.sql")).expect("copy mig");
            }
        }
        let legacy_db_path = legacy_dir.join("legacy.db");
        let legacy_card_id = {
            let seeded = DeskDb::open(&legacy_db_path, Some(&legacy_migs)).expect("seed legacy db");
            seeded
                .create_bot(
                    &json!({ "botId": "bot-leg", "slug": "bot-leg", "displayName": "Legacy Bot" }),
                )
                .expect("seed bot");
            let _ = seeded
                .create_or_upsert_p4_room(&json!({
                    "roomId": "room-legacy",
                    "name": "Legacy Room",
                    "mode": "coordinator",
                    "members": ["bot-leg"],
                }))
                .expect("seed room");
            let inserted = seeded
                .create_p4_room_action_proposal_card(
                    "room-legacy",
                    None,
                    Some("bot-leg"),
                    &RoomActionProposalInsert {
                        reason: "legacy reason".to_string(),
                        prompt: Some("legacy prompt".to_string()),
                        options_json: r#"[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"Save"}]"#.to_string(),
                        evidence_json: None,
                        expires_at: None,
                    },
                )
                .expect("seed legacy card");
            let cid = inserted["cardId"].as_str().expect("cardId").to_string();
            seeded
                .with_conn(|conn| {
                    conn.execute_batch(
                        "ALTER TABLE p4_room_owner_cards DROP COLUMN evidence_json;",
                    )?;
                    Ok(())
                })
                .expect("drop evidence_json to simulate legacy db");
            let _ = seeded.close();
            cid
        };
        let reopened = DeskDb::open(&legacy_db_path, Some(&legacy_migs)).expect("reopen legacy");
        let legacy_card = reopened
            .get_p4_room_owner_card("room-legacy", &legacy_card_id)
            .expect("load legacy card");
        assert_eq!(legacy_card["cardId"], legacy_card_id);
        assert_eq!(legacy_card["evidenceJson"], Value::Null);
        let _ = reopened.close();
        let _ = std::fs::remove_dir_all(&legacy_dir);

        db.create_bot(&json!({ "botId": "bot-ev", "slug": "bot-ev", "displayName": "Bot EV" }))
            .expect("create bot");
        let _ = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-ev-1",
                "name": "Evidence Room",
                "mode": "coordinator",
                "members": ["bot-ev"],
            }))
            .expect("create room");
        let ev_payload = r#"{"recommendation":{"optionId":"opt-1","reason":"Backed","evidence":[{"kind":"file_line","path":"src/lib.rs","line":10}]},"unverified":[{"text":"Check mobile","origin":"agent"}]}"#;
        let card = db
            .create_p4_room_action_proposal_card(
                "room-ev-1",
                None,
                Some("bot-ev"),
                &RoomActionProposalInsert {
                    reason: "Evidence card".to_string(),
                    prompt: Some("Pick one".to_string()),
                    options_json: r#"[{"optionId":"opt-1","actionKind":"save_research_artifact","label":"Save"}]"#.to_string(),
                    evidence_json: Some(ev_payload.to_string()),
                    expires_at: None,
                },
            )
            .expect("insert card with evidence");
        let card_id = card["cardId"].as_str().expect("cardId").to_string();
        assert_eq!(card["evidenceJson"].as_str(), Some(ev_payload));

        let loaded = db
            .get_p4_room_owner_card("room-ev-1", &card_id)
            .expect("load by id");
        assert_eq!(loaded["evidenceJson"].as_str(), Some(ev_payload));

        let detail = db.get_p4_room("room-ev-1").expect("room detail");
        assert_eq!(
            detail["ownerCards"][0]["evidenceJson"].as_str(),
            Some(ev_payload)
        );

        let event_card_ev: Option<String> = db
            .with_conn(|conn| {
                let raw: String = conn.query_row(
                    "SELECT payload FROM events WHERE type = 'room.card_created' ORDER BY seq DESC LIMIT 1",
                    [],
                    |r| r.get(0),
                )?;
                let val: Value = serde_json::from_str(&raw)?;
                Ok(val["card"]["evidenceJson"].as_str().map(ToString::to_string))
            })
            .expect("query card_created event");
        assert_eq!(event_card_ev.as_deref(), Some(ev_payload));

        let empty_ev_card = db
            .create_p4_room_action_proposal_card(
                "room-ev-1",
                None,
                Some("bot-ev"),
                &RoomActionProposalInsert {
                    reason: "New card without evidence".to_string(),
                    prompt: None,
                    options_json:
                        r#"[{"optionId":"opt-1","actionKind":"dismiss","label":"Dismiss"}]"#
                            .to_string(),
                    evidence_json: Some("{}".to_string()),
                    expires_at: None,
                },
            )
            .expect("insert q3 empty object card");
        let empty_id = empty_ev_card["cardId"].as_str().expect("cardId");
        let reloaded_empty = db
            .get_p4_room_owner_card("room-ev-1", empty_id)
            .expect("reload empty ev card");
        assert_eq!(reloaded_empty["evidenceJson"].as_str(), Some("{}"));
    }

    #[test]
    fn merge_owner_card_triangulation_updates_only_pending_cards_and_emits_card_updated() {
        let db = test_db();
        db.create_bot(&json!({ "botId": "b1", "slug": "b1", "displayName": "B1" }))
            .expect("bot");
        let rm = json!({ "roomId": "r1", "name": "R1", "mode": "coordinator", "members": ["b1"] });
        db.create_or_upsert_p4_room(&rm).expect("room");
        let ev = r#"{"recommendation":{"optionId":"opt-1","reason":"Backed","evidence":[{"kind":"file_line","path":"src/lib.rs","line":10}]}}"#;
        let opts = r#"[{"optionId":"opt-1","actionKind":"start_coding_new_branch","label":"Go"}]"#;
        let mk = |r: &str, e: &str, exp: i64| -> String {
            let it = RoomActionProposalInsert {
                reason: r.into(),
                prompt: None,
                options_json: opts.into(),
                evidence_json: Some(e.into()),
                expires_at: Some(exp),
            };
            let c = db
                .create_p4_room_action_proposal_card("r1", None, Some("b1"), &it)
                .expect("c");
            c["cardId"].as_str().expect("id").into()
        };
        let pid = mk("Pending", ev, now_millis() + 60_000);
        let tri = json!({ "mode": "auto", "independence": "cross_provider", "votes": [], "outcome": "split", "evidenceCheck": { "verified": [], "failed": [] } });
        assert!(matches!(
            db.merge_p4_room_owner_card_triangulation("r1", &pid, &json!("bad")),
            Err(DbError::InvalidInput { .. })
        ));
        assert!(matches!(
            db.merge_p4_room_owner_card_triangulation("r1", &pid, &json!([])),
            Err(DbError::InvalidInput { .. })
        ));
        let up = db
            .merge_p4_room_owner_card_triangulation("r1", &pid, &tri)
            .expect("m")
            .expect("u");
        assert_eq!(
            (up["status"].as_str(), up["optionsJson"].as_str()),
            (Some("pending"), Some(opts))
        );
        let m: Value = serde_json::from_str(up["evidenceJson"].as_str().expect("ev")).expect("j");
        assert_eq!(m["recommendation"]["optionId"], "opt-1");
        assert_eq!(m["triangulation"]["outcome"], "split");
        let sql = "SELECT COUNT(*) FROM events WHERE type = 'room.card_updated'";
        let cnt = || {
            db.with_conn(|c| {
                c.query_row(sql, [], |r| r.get::<_, i64>(0))
                    .map_err(DbError::from)
            })
            .expect("n")
        };
        assert_eq!(cnt(), 1);
        let _ = db
            .settle_p4_room_owner_card(
                "r1",
                &pid,
                "committed",
                "start_coding_new_branch",
                Some("x"),
            )
            .expect("s");
        assert!(
            db.merge_p4_room_owner_card_triangulation("r1", &pid, &tri)
                .expect("p")
                .is_none()
        );
        let did = mk("Dismissed", ev, now_millis() + 60_000);
        let _ = db
            .settle_p4_room_owner_card("r1", &did, "dismissed", "dismiss", None)
            .expect("d");
        assert!(
            db.merge_p4_room_owner_card_triangulation("r1", &did, &tri)
                .expect("dis")
                .is_none()
        );
        let eid = mk("Expired", "{}", now_millis() - 1_000);
        assert!(
            db.merge_p4_room_owner_card_triangulation("r1", &eid, &tri)
                .expect("e")
                .is_none()
        );
        let aid = mk("Archived", ev, now_millis() + 60_000);
        let _ = db.archive_p4_room("r1", &json!({})).expect("archive");
        assert!(
            db.merge_p4_room_owner_card_triangulation("r1", &aid, &tri)
                .expect("arch")
                .is_none()
        );
        assert_eq!(cnt(), 1);
    }

    #[test]
    fn guest_and_external_messages_force_taint_and_propagate_monotonically_across_chain() {
        let db = test_db();
        let created = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-taint-1",
                "name": "Taint Propagation Room",
                "mode": "coordinator",
                "coordinatorBotId": "bot-coord",
                "memberBotIds": ["bot-coord", "bot-worker"]
            }))
            .expect("create room");
        assert_eq!(created["taint"], 0);

        let bad_origin = db.send_p4_room_message(
            "room-taint-1",
            &json!({ "originClass": "webhook_spoof", "content": "bad" }),
        );
        assert!(matches!(
            bad_origin,
            Err(DbError::InvalidInput {
                code: "invalid_origin_class",
                ..
            })
        ));

        let guest_msg = db
            .send_p4_room_message(
                "room-taint-1",
                &json!({
                    "originClass": "guest",
                    "authorRef": "guest-alice",
                    "content": "Guest message"
                }),
            )
            .expect("guest message");
        assert_eq!(guest_msg["taint"], 1);
        assert_eq!(guest_msg["message"]["taint"], 1);
        assert_eq!(guest_msg["message"]["senderRole"], "guest");
        assert_eq!(guest_msg["message"]["authorRef"], "guest-alice");
        let chain_one = guest_msg["activeChainId"]
            .as_str()
            .expect("chain_one")
            .to_string();

        let ext_msg = db
            .send_p4_room_message(
                "room-taint-1",
                &json!({
                    "originClass": "external",
                    "content": "External message without explicit authorRef"
                }),
            )
            .expect("external message");
        assert_eq!(ext_msg["taint"], 1);
        assert_eq!(ext_msg["message"]["taint"], 1);
        assert_eq!(ext_msg["message"]["senderRole"], "external");
        assert_eq!(ext_msg["message"]["authorRef"], "external");

        let owner_msg = db
            .send_p4_room_message(
                "room-taint-1",
                &json!({
                    "originClass": "owner",
                    "authorRef": "owner-bob",
                    "content": "Owner prompt on tainted chain"
                }),
            )
            .expect("owner message");
        assert_eq!(owner_msg["taint"], 1);
        assert_eq!(owner_msg["message"]["taint"], 1);
        assert_eq!(owner_msg["activeChainId"], chain_one);

        let bot_turn = db
            .commit_p4_room_bot_turn(&RoomBotTurnCommit {
                room_id: "room-taint-1".to_string(),
                expected_chain_id: Some(chain_one.clone()),
                expected_turn_seq: None,
                expected_turn_progress: None,
                bot_id: "bot-coord".to_string(),
                content: "Reviewed tainted input".to_string(),
                provider: Some("codex".to_string()),
                model: None,
                handoff_summary: None,
                status: "done".to_string(),
                tool_events: Vec::new(),
                tokens_used: 50,
                duration_ms: Some(15),
                action_proposal: None,
                next: RoomTurnNext::Completed,
            })
            .expect("commit bot turn");
        assert_eq!(bot_turn.room["taint"], 1);
        assert_eq!(bot_turn.message["taint"], 1);

        let followup = db
            .send_p4_room_message(
                "room-taint-1",
                &json!({
                    "originClass": "owner",
                    "authorRef": "owner-bob",
                    "content": "Followup round after completion"
                }),
            )
            .expect("followup round");
        let chain_two = followup["activeChainId"]
            .as_str()
            .expect("chain_two")
            .to_string();
        assert_ne!(chain_two, chain_one);
        assert_eq!(followup["taint"], 1);
        assert_eq!(followup["message"]["taint"], 1);

        let restarted = db
            .send_p4_room_message(
                "room-taint-1",
                &json!({
                    "originClass": "owner",
                    "content": "Stop and send on tainted room",
                    "sendMode": "stop_and_send"
                }),
            )
            .expect("stop_and_send");
        assert_eq!(restarted["taint"], 1);
        assert_eq!(restarted["message"]["taint"], 1);

        let (chains, msgs, page_taints) = db
            .with_conn(|conn| {
                let mut c_stmt = conn.prepare(
                    "SELECT taint, authority_ceiling FROM p4_room_chains WHERE room_id = 'room-taint-1'",
                )?;
                let chains: Vec<(i64, i64)> = c_stmt
                    .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
                    .collect::<Result<Vec<_>, _>>()?;
                let mut m_stmt = conn.prepare(
                    "SELECT taint FROM p4_room_messages WHERE room_id = 'room-taint-1' ORDER BY seq_order",
                )?;
                let msgs: Vec<i64> = m_stmt
                    .query_map([], |r| r.get(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((chains, msgs))
            })
            .map(|(chains, msgs)| {
                let page = db
                    .list_p4_room_messages_page("room-taint-1", None, 50)
                    .expect("page");
                let page_taints: Vec<i64> = page["items"]
                    .as_array()
                    .expect("items")
                    .iter()
                    .map(|m| m["taint"].as_i64().expect("taint"))
                    .collect();
                (chains, msgs, page_taints)
            })
            .expect("inspect sqlite");
        assert_eq!(chains.len(), 3);
        assert!(chains.iter().all(|(t, c)| *t == 1 && *c <= 1));
        assert_eq!(msgs, vec![1, 1, 1, 1, 1, 1]);
        assert_eq!(page_taints, vec![1, 1, 1, 1, 1, 1]);
        assert_eq!(
            db.load_p4_room_execution_snapshot("room-taint-1")
                .expect("snap")
                .taint,
            1
        );

        let clean = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-clean-1",
                "name": "Clean Room",
                "mode": "coordinator",
                "memberBotIds": ["bot-coord"],
                "starterPrompt": "Owner only start"
            }))
            .expect("clean room");
        assert_eq!(clean["taint"], 0);
        assert_eq!(clean["messages"][0]["taint"], 0);
        assert!(clean["createdAt"].as_i64().is_some_and(|v| v > 0));
        assert!(clean["updatedAt"].as_i64().is_some_and(|v| v > 0));
        assert!(
            clean["activeChainRootPrincipal"]
                .as_str()
                .is_some_and(|s| !s.is_empty())
        );
        let clean_msg_id = clean["messages"][0]["msgId"].as_str().expect("msgId");
        assert_eq!(
            clean["messages"][0]["bodyRef"].as_str(),
            Some(format!("msg:{clean_msg_id}").as_str())
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE p4_rooms SET created_at = 0, updated_at = 0 WHERE room_id = 'room-clean-1'",
                [],
            )?;
            Ok(())
        })
        .expect("zero legacy timestamps");
        let legacy_clean = db.get_p4_room("room-clean-1").expect("reload legacy room");
        assert!(legacy_clean["createdAt"].is_null());
        assert!(legacy_clean["updatedAt"].is_null());
        let (clean_taint, clean_ceiling): (i64, i64) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT taint, authority_ceiling FROM p4_room_chains WHERE room_id = 'room-clean-1'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .map_err(DbError::from)
            })
            .expect("clean chain");
        assert_eq!((clean_taint, clean_ceiling), (0, 3));
        assert!(
            !db.is_p4_room_tainted("room-clean-1")
                .expect("clean taint check")
        );
        assert!(
            db.is_p4_room_tainted("room-taint-1")
                .expect("tainted room check")
        );
    }

    #[test]
    fn evaluate_af_delegation_policy_gates_tainted_and_paused_bots() {
        let db = test_db();
        db.create_bot(&json!({
            "botId": "bot-del-l3",
            "slug": "bot-del-l3",
            "displayName": "L3 Bot",
            "role": "coding",
            "autonomyLevel": 3
        }))
        .expect("create l3 bot");
        db.create_bot(&json!({
            "botId": "bot-del-paused",
            "slug": "bot-del-paused",
            "displayName": "Paused Bot",
            "role": "coding",
            "autonomyLevel": 3
        }))
        .expect("create paused bot");
        db.update_bot("bot-del-paused", &json!({ "state": "paused" }))
            .expect("pause bot");

        let clean_l3 = db
            .evaluate_af_delegation_policy("bot-del-l3", "proj-1", false, None)
            .expect("clean l3 decision");
        assert_eq!(clean_l3.effect, crate::bot_policy::DecisionEffect::Allow);
        assert_eq!(clean_l3.effective_class, ActionClass::AfDelegate);

        let tainted_l3 = db
            .evaluate_af_delegation_policy("bot-del-l3", "proj-1", true, None)
            .expect("tainted l3 decision");
        assert_eq!(tainted_l3.effect, crate::bot_policy::DecisionEffect::Ask);
        assert_eq!(tainted_l3.effective_class, ActionClass::AfDelegate);

        let paused = db
            .evaluate_af_delegation_policy("bot-del-paused", "proj-1", false, None)
            .expect("paused decision");
        assert_eq!(paused.effect, crate::bot_policy::DecisionEffect::Deny);
        assert_eq!(paused.reason_code, "bot_paused");

        let multibyte_target = "가".repeat(1000);
        let long_utf8 = db
            .evaluate_af_delegation_policy("bot-del-l3", &multibyte_target, false, None)
            .expect("long utf8 decision");
        assert_eq!(long_utf8.effect, crate::bot_policy::DecisionEffect::Allow);
        assert_eq!(long_utf8.effective_class, ActionClass::AfDelegate);
    }

    fn summarized_idle_room(db: &DeskDb, room_id: &str) -> String {
        db.create_or_upsert_p4_room(&json!({
            "roomId": room_id, "mode": "pipeline", "members": ["bot-a", "bot-b"]
        }))
        .expect("create room");
        db.send_p4_room_message(room_id, &json!({ "content": "pre summary round" }))
            .expect("pre summary owner message");
        set_room_state_for_test(db, room_id, "COMPLETED");
        let summarized = db
            .summarize_p4_room_to_new_chain(room_id, "summary body K1", "headline", None, false)
            .expect("summarize into new chain");
        assert_eq!(summarized["room"]["state"], "IDLE");
        summarized["newChainId"]
            .as_str()
            .expect("new chain id")
            .to_string()
    }

    fn set_room_state_for_test(db: &DeskDb, room_id: &str, state: &str) {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE p4_rooms SET state = ?1, turn_owner = NULL WHERE room_id = ?2",
                params![state, room_id],
            )?;
            Ok(())
        })
        .expect("set room state");
    }

    #[test]
    fn idle_summary_only_chain_carries_over_to_first_owner_message() {
        let db = test_db();
        let summary_chain = summarized_idle_room(&db, "carry");
        let sent = db
            .send_p4_room_message("carry", &json!({ "content": "first after summary" }))
            .expect("first post-summary owner message");
        assert_eq!(sent["activeChainId"], summary_chain.as_str());
        let room = db.get_p4_room("carry").expect("room");
        assert_eq!(room["activeChainId"], summary_chain.as_str());
        let owner_msg = room["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .find(|m| m["content"] == "first after summary")
            .cloned()
            .expect("owner message persisted");
        assert_eq!(owner_msg["chainId"], summary_chain.as_str());
    }

    #[test]
    fn idle_after_summary_chain_has_owner_turn_opens_fresh_chain() {
        let db = test_db();
        let summary_chain = summarized_idle_room(&db, "fresh");
        db.send_p4_room_message("fresh", &json!({ "content": "first after summary" }))
            .expect("first post-summary owner message");
        set_room_state_for_test(&db, "fresh", "IDLE");
        let second = db
            .send_p4_room_message("fresh", &json!({ "content": "second idle start" }))
            .expect("second idle owner message");
        let second_chain = second["activeChainId"]
            .as_str()
            .expect("chain id")
            .to_string();
        assert_ne!(second_chain, summary_chain);
        set_room_state_for_test(&db, "fresh", "COMPLETED");
        let resumed = db
            .send_p4_room_message("fresh", &json!({ "content": "completed follow up" }))
            .expect("completed follow-up owner message");
        assert_ne!(resumed["activeChainId"], second_chain.as_str());
        assert_ne!(resumed["activeChainId"], summary_chain.as_str());
    }

    #[test]
    fn idle_new_room_and_closed_summary_chain_open_fresh_chains() {
        let db = test_db();
        db.create_or_upsert_p4_room(&json!({ "roomId": "plain", "members": ["bot-a"] }))
            .expect("create room");
        let first = db
            .send_p4_room_message("plain", &json!({ "content": "hello" }))
            .expect("first owner message");
        assert!(first["activeChainId"].as_str().is_some());

        let summary_chain = summarized_idle_room(&db, "closed");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                [&summary_chain],
            )?;
            Ok(())
        })
        .expect("close summary chain");
        let after_close = db
            .send_p4_room_message("closed", &json!({ "content": "after close" }))
            .expect("owner message after closed summary chain");
        assert_ne!(after_close["activeChainId"], summary_chain.as_str());
    }

    #[test]
    fn halted_resume_after_summary_carryover_opens_fresh_chain() {
        let db = test_db();
        let summary_chain = summarized_idle_room(&db, "halted");
        db.send_p4_room_message("halted", &json!({ "content": "first after summary" }))
            .expect("first post-summary owner message");
        set_room_state_for_test(&db, "halted", "HALTED_LOOP");
        let resumed = db
            .send_p4_room_message("halted", &json!({ "resume": true }))
            .expect("resume halted room");
        assert_ne!(resumed["activeChainId"], summary_chain.as_str());
    }

    #[test]
    fn list_p4_rooms_filtered_preserves_summary_json_and_counts() {
        let db = test_db();
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-a",
            "members": ["bot-a", "bot-b"],
            "coordinatorBotId": "bot-a"
        }))
        .expect("create room-a");
        db.create_or_upsert_p4_room(&json!({
            "roomId": "room-b",
            "members": ["bot-b", "bot-c"],
            "coordinatorBotId": "bot-c"
        }))
        .expect("create room-b");

        let now = now_millis();
        db.with_conn(|conn| {
            insert_room_message_tx(
                conn,
                "room-a",
                None,
                "bot",
                "bot-a",
                "passed turn",
                now,
                &RoomMessageMeta {
                    status: Some("passed".to_string()),
                    ..RoomMessageMeta::default()
                },
            )?;
            insert_room_message_tx(
                conn,
                "room-a",
                None,
                "bot",
                "bot-a",
                "body mentions \"passed\" only",
                now,
                &RoomMessageMeta {
                    status: Some("done".to_string()),
                    reply_target: Some(json!({ "label": "passed" })),
                    ..RoomMessageMeta::default()
                },
            )?;
            insert_room_message_tx(
                conn,
                "room-a",
                None,
                "bot",
                "bot-b",
                "plain done",
                now,
                &RoomMessageMeta {
                    status: Some("done".to_string()),
                    ..RoomMessageMeta::default()
                },
            )?;
            conn.execute(
                "INSERT INTO p4_room_messages (
                    msg_id, room_id, chain_id, origin_class, author_ref, taint,
                    body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
                 ) VALUES (?1, 'room-a', NULL, 'bot', 'bot-a', 0, ?2, ?3, 'sha', ?4, ?5, ?6)",
                params![
                    "rmsg-broken",
                    "msg:rmsg-broken",
                    "broken json",
                    r#"{"status":"passed""#,
                    now,
                    10i64,
                ],
            )?;
            conn.execute(
                "INSERT INTO p4_room_messages (
                    msg_id, room_id, chain_id, origin_class, author_ref, taint,
                    body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
                 ) VALUES (?1, 'room-a', NULL, 'bot', 'bot-a', 0, ?2, ?3, 'sha', ?4, ?5, ?6)",
                params![
                    "rmsg-bad-type",
                    "msg:rmsg-bad-type",
                    "wrong hop type",
                    r#"{"status":"passed","hop":"bad"}"#,
                    now,
                    11i64,
                ],
            )?;
            conn.execute(
                "INSERT INTO p4_room_messages (
                    msg_id, room_id, chain_id, origin_class, author_ref, taint,
                    body_ref, body_text, body_sha256, envelope_xml, created_at, seq_order
                 ) VALUES (?1, 'room-a', NULL, 'owner', 'owner', 0, ?2, ?3, 'sha', NULL, ?4, ?5)",
                params![
                    "rmsg-null-env",
                    "msg:rmsg-null-env",
                    "owner said \"passed\"",
                    now,
                    12i64,
                ],
            )?;

            insert_room_message_tx(
                conn,
                "room-b",
                None,
                "bot",
                "bot-c",
                "pass 1",
                now,
                &RoomMessageMeta {
                    status: Some("passed".to_string()),
                    ..RoomMessageMeta::default()
                },
            )?;
            insert_room_message_tx(
                conn,
                "room-b",
                None,
                "bot",
                "bot-b",
                "pass 2",
                now,
                &RoomMessageMeta {
                    status: Some("passed".to_string()),
                    ..RoomMessageMeta::default()
                },
            )?;
            insert_room_message_tx(
                conn,
                "room-b",
                None,
                "bot",
                "bot-c",
                "done with \"passed\" text",
                now,
                &RoomMessageMeta {
                    status: Some("done".to_string()),
                    ..RoomMessageMeta::default()
                },
            )?;
            Ok(())
        })
        .expect("seed room messages");

        for (req_id, room_id) in [
            ("qa-a-1", Some("room-a")),
            ("qa-a-2", Some("room-a")),
            ("qa-b-1", Some("room-b")),
            ("qa-none", None),
        ] {
            let mut input = json!({
                "requestId": req_id,
                "projectId": "proj-1",
                "afRun": "run-1",
                "commitSha": "abc1234",
                "requiredPlatforms": ["android"],
            });
            if let Some(rid) = room_id {
                input["roomId"] = json!(rid);
            }
            db.create_qa_request(&input).expect("create qa request");
        }

        let all = db.list_p4_rooms_filtered(None, false).expect("list all");
        assert_eq!(all.len(), 2);
        let all_a = all
            .iter()
            .find(|r| r["roomId"] == "room-a")
            .expect("room-a");
        let all_b = all
            .iter()
            .find(|r| r["roomId"] == "room-b")
            .expect("room-b");
        assert_eq!(all_a["passCount"], 1);
        assert_eq!(all_a["qaCount"], 2);
        assert_eq!(all_a["isEmpty"], false);
        assert_eq!(all_b["passCount"], 2);
        assert_eq!(all_b["qaCount"], 1);
        assert_eq!(all_b["isEmpty"], false);

        let by_a = db
            .list_p4_rooms_filtered(Some("bot-a"), false)
            .expect("list bot-a");
        assert_eq!(by_a, vec![all_a.clone()]);

        let by_b = db
            .list_p4_rooms_filtered(Some("bot-b"), false)
            .expect("list bot-b");
        assert_eq!(by_b, all);

        let by_c = db
            .list_p4_rooms_filtered(Some("bot-c"), false)
            .expect("list bot-c");
        assert_eq!(by_c, vec![all_b.clone()]);

        let detail_a = db.get_p4_room("room-a").expect("detail room-a");
        assert_eq!(detail_a["qaCount"], 2);
        assert_eq!(
            detail_a["qaRequests"].as_array().expect("qaRequests").len(),
            2
        );
        assert_eq!(detail_a["passCount"], 1);
    }

    #[test]
    fn skipped_pair_cannot_be_overwritten_and_progress_validates_outcome_generation() {
        let db = test_db();
        let room = db
            .create_or_upsert_p4_room(&json!({
                "roomId": "room-skip-guard",
                "name": "Skip Guard",
                "mode": "standup",
                "memberBotIds": ["bot-a", "bot-b"],
            }))
            .expect("create room");
        assert_eq!(room["roomId"], "room-skip-guard");
        let sent = db
            .send_p4_room_message(
                "room-skip-guard",
                &json!({
                    "content": "check all",
                    "replyTarget": { "mode": "all" },
                }),
            )
            .expect("send");
        let chain = sent["activeChainId"].as_str().expect("chain").to_string();
        let origin = sent["messages"]
            .as_array()
            .and_then(|msgs| msgs.last())
            .and_then(|m| m["messageId"].as_str())
            .expect("origin")
            .to_string();

        let attempt_a = reply::ReplyAttempt::new(
            "room-skip-guard",
            &chain,
            &origin,
            "bot-a",
            &["bot-a".to_string(), "bot-b".to_string()],
        );
        attempt_a.prepare(&db).expect("prepare a");
        let skip_commit = RoomBotTurnCommit {
            room_id: "room-skip-guard".to_string(),
            expected_chain_id: Some(chain.clone()),
            expected_turn_seq: None,
            expected_turn_progress: None,
            bot_id: "bot-a".to_string(),
            content: "응답 불가 · 구독 비활성".to_string(),
            provider: Some("codex".to_string()),
            model: Some("codex-test-model".to_string()),
            handoff_summary: None,
            status: "skipped".to_string(),
            tool_events: Vec::new(),
            tokens_used: 0,
            duration_ms: Some(10),
            action_proposal: None,
            next: RoomTurnNext::Skipped {
                outcome: "skipped_subscription".to_string(),
                retry_after: Some("2026-12-30T00:00:00Z".to_string()),
                next_bot_id: Some("bot-b".to_string()),
            },
        };
        db.commit_p4_room_bot_reply(&skip_commit, Some((&attempt_a, false)))
            .expect("skip a");

        let stale_a = reply::ReplyAttempt::new(
            "room-skip-guard",
            &chain,
            &origin,
            "bot-a",
            &["bot-a".to_string(), "bot-b".to_string()],
        );
        stale_a.prepare(&db).expect("stale prepare");
        stale_a.started(&db).expect("stale started");
        let (stored_outcome, stored_reply, stored_gen_ok, stored_resolved): (
            String,
            Option<String>,
            bool,
            Option<i64>,
        ) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT outcome, reply_message_id,
                            outcome_generation IS NOT NULL AND outcome_generation IS assigned_generation,
                            resolved_at
                     FROM p4_room_reply_pairs
                     WHERE room_id='room-skip-guard' AND chain_id=?1 AND origin_message_id=?2 AND recipient_id='bot-a'",
                    params![chain, origin],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?)
            })
            .expect("read pair a");
        assert_eq!(stored_outcome, "skipped_subscription");
        assert_eq!(stored_reply, None);
        assert!(stored_gen_ok);
        assert!(stored_resolved.is_some());

        let attempt_b = reply::ReplyAttempt::new(
            "room-skip-guard",
            &chain,
            &origin,
            "bot-b",
            &["bot-a".to_string(), "bot-b".to_string()],
        );
        attempt_b.prepare(&db).expect("prepare b");
        attempt_b.started(&db).expect("started b");
        let answer_b = RoomBotTurnCommit {
            room_id: "room-skip-guard".to_string(),
            expected_chain_id: Some(chain.clone()),
            expected_turn_seq: None,
            expected_turn_progress: None,
            bot_id: "bot-b".to_string(),
            content: "healthy answer".to_string(),
            provider: Some("claude".to_string()),
            model: Some("claude-test-model".to_string()),
            handoff_summary: None,
            status: "done".to_string(),
            tool_events: Vec::new(),
            tokens_used: 0,
            duration_ms: Some(15),
            action_proposal: None,
            next: RoomTurnNext::Completed,
        };
        db.commit_p4_room_bot_reply(&answer_b, Some((&attempt_b, true)))
            .expect("answer b");

        let prog = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read prog")
            .expect("visible");
        let rp = &prog["replyProgress"];
        assert_eq!(rp["complete"], false);
        assert_eq!(rp["settled"], true);
        assert_eq!(rp["result"], "partial");
        assert_eq!(rp["answeredCount"], 1);
        assert_eq!(rp["skippedCount"], 1);
        let pair_a = rp["pairs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["recipientId"] == "bot-a")
            .unwrap();
        assert_eq!(pair_a["outcome"], "skipped_subscription");
        assert_eq!(pair_a["retryAfter"], "2026-12-30T00:00:00Z");
        assert!(pair_a["resolvedAt"].is_i64());

        let saved_gen: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT outcome_generation FROM p4_room_reply_pairs
                     WHERE room_id='room-skip-guard' AND recipient_id='bot-a'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("saved gen");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_reply_pairs SET outcome_generation = NULL
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-a'",
                [],
            )?;
            Ok(())
        })
        .expect("null gen");
        let missing = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read")
            .expect("visible");
        assert!(missing.get("replyProgress").is_none(), "{missing}");

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_reply_pairs SET outcome_generation = ?1, outcome = 'answered'
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-a'",
                params![saved_gen],
            )?;
            Ok(())
        })
        .expect("corrupt answered");
        let corrupt = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read")
            .expect("visible");
        assert!(corrupt.get("replyProgress").is_none(), "{corrupt}");

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_reply_pairs
                 SET outcome = 'skipped_subscription', resolved_at = NULL
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-a'",
                [],
            )?;
            Ok(())
        })
        .expect("null skip resolved_at");
        let missing_skip_ts = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read")
            .expect("visible");
        assert!(
            missing_skip_ts.get("replyProgress").is_none(),
            "{missing_skip_ts}"
        );

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_reply_pairs SET resolved_at = -1
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-a'",
                [],
            )?;
            Ok(())
        })
        .expect("negative skip resolved_at");
        let negative_skip_ts = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read")
            .expect("visible");
        assert!(
            negative_skip_ts.get("replyProgress").is_none(),
            "{negative_skip_ts}"
        );

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_reply_pairs SET resolved_at = 100
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-a'",
                [],
            )?;
            tx.execute(
                "UPDATE p4_room_reply_pairs SET resolved_at = NULL
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-b'",
                [],
            )?;
            Ok(())
        })
        .expect("legacy null answered resolved_at");
        let legacy_answered = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read")
            .expect("visible");
        assert!(
            legacy_answered.get("replyProgress").is_some(),
            "{legacy_answered}"
        );

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE p4_room_reply_pairs SET resolved_at = -5
                 WHERE room_id='room-skip-guard' AND recipient_id='bot-b'",
                [],
            )?;
            Ok(())
        })
        .expect("negative answered resolved_at");
        let negative_answered_ts = db
            .room_reply_progress("room-skip-guard", &chain)
            .expect("read")
            .expect("visible");
        assert!(
            negative_answered_ts.get("replyProgress").is_none(),
            "{negative_answered_ts}"
        );
    }
}
