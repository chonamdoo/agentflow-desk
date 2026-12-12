use rusqlite::{OptionalExtension, Transaction, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::rooms::{
    RoomMessageMeta, emit_room_message_event_tx, emit_room_updated_event_tx,
    insert_room_message_tx, load_room_members, load_room_meta, load_room_row, open_fresh_chain_tx,
    serialize_room_summary, set_room_meta_tx, verify_turn_seq_cas,
};
use crate::write::{new_uuid, now_millis, set_policy_flag_on_tx, with_write_tx};

const ROOM_QUEUE_META_KEY: &str = "queued_messages";
const MAX_ROOM_QUEUE_LEN: usize = 50;

pub(crate) fn load_room_queue_on_conn(
    conn: &rusqlite::Connection,
    room_id: &str,
) -> Result<Vec<Value>, DbError> {
    let raw = load_room_meta(conn, room_id, ROOM_QUEUE_META_KEY)?;
    let Some(json_str) = raw else {
        return Ok(Vec::new());
    };
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(&json_str) else {
        return Ok(Vec::new());
    };
    Ok(items)
}

pub(crate) fn save_room_queue_tx(
    tx: &rusqlite::Connection,
    room_id: &str,
    items: &[Value],
) -> Result<(), DbError> {
    if items.is_empty() {
        set_room_meta_tx(tx, room_id, ROOM_QUEUE_META_KEY, None)
    } else {
        let serialized = serde_json::to_string(items)?;
        set_room_meta_tx(tx, room_id, ROOM_QUEUE_META_KEY, Some(&serialized))
    }
}

enum QueueTarget<'a> {
    Auto,
    All,
    Bot(&'a str),
    Invalid,
}

fn queue_target(item: &Value) -> QueueTarget<'_> {
    let reply = &item["replyTarget"];
    if reply.is_null() {
        return item["targetBotId"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or(QueueTarget::Auto, QueueTarget::Bot);
    }
    match reply["mode"].as_str().map(str::trim) {
        Some(mode) if mode.eq_ignore_ascii_case("all") => QueueTarget::All,
        Some(mode) if mode.eq_ignore_ascii_case("bot") => reply["botId"]
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map_or(QueueTarget::Invalid, QueueTarget::Bot),
        _ => QueueTarget::Invalid,
    }
}

#[test]
fn room_queue_legacy_blank_is_automatic_but_an_empty_explicit_recipient_is_not() {
    for raw in ["", "  "] {
        assert!(matches!(
            queue_target(&json!({"targetBotId":raw})),
            QueueTarget::Auto
        ));
        assert!(matches!(
            queue_target(&json!({"replyTarget":{"mode":"bot","botId":raw}})),
            QueueTarget::Invalid
        ));
    }
    assert!(matches!(
        queue_target(&json!({"replyTarget":null,"targetBotId":" bot-b "})),
        QueueTarget::Bot("bot-b")
    ));
}

fn queue_scope(bot: &Value) -> String {
    json!([
        bot["botId"],
        bot["role"],
        bot["writeMode"],
        bot["toolProfile"],
        bot["projectId"],
        bot["execHostId"],
        bot["bindingGeneration"],
        bot["autonomyLevel"]
    ])
    .to_string()
}

fn scope_matches(
    conn: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
    bot: &Value,
) -> Result<bool, DbError> {
    Ok(
        load_room_meta(conn, room_id, &format!("queue_scope:{queue_id}"))?
            .is_none_or(|scope| scope == queue_scope(bot)),
    )
}

fn arm_queue_launch(
    conn: &rusqlite::Connection,
    room_id: &str,
) -> Result<Option<(String, i64)>, DbError> {
    let Some(raw) = load_room_meta(conn, room_id, "queue_launch")? else {
        return Ok(None);
    };
    let claim: (String, i64) = serde_json::from_str(&raw)?;
    let key = format!("queue_attempt:{}", claim.0);
    let tx = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
    if load_room_meta(&tx, room_id, "queue_launch")?.as_deref() != Some(raw.as_str())
        || load_room_meta(&tx, room_id, &key)?.is_some()
    {
        return Err(DbError::Conflict {
            code: "room_queue_launch_uncertain",
            message: "The previous queue launch cannot be safely repeated".to_owned(),
        });
    }
    set_room_meta_tx(&tx, room_id, &key, Some("started"))?;
    tx.commit()?;
    Ok(Some(claim))
}

fn move_queue_files(
    tx: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
    msg: &Value,
) -> Result<(), DbError> {
    let key = format!("attachments:{queue_id}");
    if let Some(ids) = load_room_meta(tx, room_id, &key)? {
        let message_id = msg["messageId"]
            .as_str()
            .ok_or_else(|| std::io::Error::other("missing room message id"))?;
        set_room_meta_tx(
            tx,
            room_id,
            &format!("attachments:{message_id}"),
            Some(&ids),
        )?;
        set_room_meta_tx(tx, room_id, &key, None)?;
    }
    Ok(())
}

pub(crate) fn push_room_queue_tx(
    tx: &rusqlite::Connection,
    room_id: &str,
    content: &str,
    target_bot_id: Option<&str>,
    reply_target: Option<&Value>,
    deep_drill: bool,
    now_ms: i64,
) -> Result<(Value, Vec<Value>), DbError> {
    let mut items = load_room_queue_on_conn(tx, room_id)?;
    if items.len() >= MAX_ROOM_QUEUE_LEN {
        return Err(DbError::Conflict {
            code: "room_queue_full",
            message: format!("Room queue is full (max {MAX_ROOM_QUEUE_LEN} messages)"),
        });
    }
    let queue_id = format!("rq_{}", new_uuid());
    let item = json!({
        "queueId": queue_id,
        "content": content,
        "targetBotId": target_bot_id,
        "replyTarget": reply_target.cloned(),
        "deepDrill": deep_drill,
        "createdAt": now_ms,
    });
    if let QueueTarget::Bot(id) = queue_target(&item) {
        let bot = crate::rooms::active_room_member_on_conn(tx, room_id, id)?.ok_or_else(|| {
            DbError::InvalidInput {
                code: "room_target_unavailable",
                message: "The requested room recipient cannot run".to_owned(),
            }
        })?;
        set_room_meta_tx(
            tx,
            room_id,
            &format!("queue_scope:{queue_id}"),
            Some(&queue_scope(&bot)),
        )?;
    }
    items.push(item.clone());
    save_room_queue_tx(tx, room_id, &items)?;
    Ok((item, items))
}

pub type RoomSteerGrantFn = Box<dyn Fn(Option<&str>) -> String>;

pub struct RoomGrantFlags {
    pub queue_key_prefix: String,
    pub queue_value: String,
    pub steer_key: String,
    pub steer_value: RoomSteerGrantFn,
}

pub(crate) fn record_room_queue_flag_tx(
    tx: &rusqlite::Connection,
    flags: &RoomGrantFlags,
    queue_item: &Value,
    now_ms: i64,
) -> Result<(), DbError> {
    let queue_id = queue_item
        .get("queueId")
        .and_then(Value::as_str)
        .unwrap_or_default();
    set_policy_flag_on_tx(
        tx,
        &format!("{}{queue_id}", flags.queue_key_prefix),
        &flags.queue_value,
        now_ms,
    )
}

pub(crate) fn record_room_steer_flag_tx(
    tx: &rusqlite::Connection,
    flags: &RoomGrantFlags,
    now_ms: i64,
) -> Result<(), DbError> {
    let previous: Option<String> = tx
        .query_row(
            "SELECT value FROM desk_flags WHERE key = ?1",
            [&flags.steer_key],
            |r| r.get(0),
        )
        .optional()?;
    let next = (flags.steer_value)(previous.as_deref());
    set_policy_flag_on_tx(tx, &flags.steer_key, &next, now_ms)
}

pub(crate) fn count_room_messages_and_passes(
    conn: &rusqlite::Connection,
    room_id: &str,
) -> Result<(u64, u64), DbError> {
    let mut stmt = conn.prepare("SELECT envelope_xml FROM p4_room_messages WHERE room_id = ?1")?;
    let rows = stmt.query_map([room_id], |r| r.get::<_, Option<String>>(0))?;
    let mut total = 0u64;
    let mut passes = 0u64;
    for row in rows {
        total += 1;
        if let Some(raw) = row?
            && let Ok(meta) = serde_json::from_str::<RoomMessageMeta>(&raw)
            && meta.status.as_deref() == Some("passed")
        {
            passes += 1;
        }
    }
    Ok((total, passes))
}

impl DeskDb {
    pub fn list_p4_room_queue(&self, room_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let _ = load_room_row(conn, room_id)?;
            load_room_queue_on_conn(conn, room_id)
        })
    }

    pub fn enqueue_p4_room_queue(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        self.enqueue_p4_room_queue_inner(room_id, body, None)
    }

    pub fn enqueue_p4_room_queue_recording(
        &self,
        room_id: &str,
        body: &Value,
        grant_flags: &RoomGrantFlags,
    ) -> Result<Value, DbError> {
        self.enqueue_p4_room_queue_inner(room_id, body, Some(grant_flags))
    }

    fn enqueue_p4_room_queue_inner(
        &self,
        room_id: &str,
        body: &Value,
        grant_flags: Option<&RoomGrantFlags>,
    ) -> Result<Value, DbError> {
        let content = body
            .get("content")
            .or_else(|| body.get("text"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_request",
                message: "content is required".to_string(),
            })?
            .to_string();
        let target_bot_id = body
            .get("handoffToBotId")
            .or_else(|| body.get("toBotId"))
            .or_else(|| body.get("targetBotId"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let reply_target = body.get("replyTarget").filter(|v| v.is_object()).cloned();
        let deep_drill = body
            .get("deepDrill")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let now = now_millis();

        self.with_conn(|conn| {
            let (item, queue) = with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                if matches!(room.state.as_str(), "ARCHIVED" | "ESTOPPED") {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!(
                            "Room {room_id} cannot queue messages in state '{}'",
                            room.state
                        ),
                    });
                }
                verify_turn_seq_cas(body, room.turn_seq)?;
                let pair = push_room_queue_tx(
                    tx,
                    room_id,
                    &content,
                    target_bot_id.as_deref(),
                    reply_target.as_ref(),
                    deep_drill,
                    now,
                )?;
                if let Some(flags) = grant_flags {
                    record_room_queue_flag_tx(tx, flags, &pair.0, now)?;
                }
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(pair)
            })?;
            let row = load_room_row(conn, room_id)?;
            let room_val = serialize_room_summary(conn, &row, true)?;
            Ok(json!({ "ok": true, "queueItem": item, "queue": queue, "room": room_val }))
        })
    }

    pub fn delete_p4_room_queued_item(
        &self,
        room_id: &str,
        queue_id: &str,
    ) -> Result<Value, DbError> {
        self.with_conn(|conn| {
            let queue = with_write_tx(conn, |tx| {
                let _ = load_room_row(tx, room_id)?;
                let mut items = load_room_queue_on_conn(tx, room_id)?;
                let before = items.len();
                items.retain(|it| it.get("queueId").and_then(Value::as_str) != Some(queue_id));
                if items.len() == before {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queue item {queue_id} not found"),
                    });
                }
                set_room_meta_tx(tx, room_id, &format!("queue_scope:{queue_id}"), None)?;
                set_room_meta_tx(tx, room_id, &format!("queue_attempt:{queue_id}"), None)?;
                let key = format!("attachments:{queue_id}");
                if let Some(ids) = load_room_meta(tx, room_id, &key)? {
                    for id in serde_json::from_str::<Vec<String>>(&ids)? {
                        tx.execute("DELETE FROM blob_pin WHERE kind='chat_message' AND owner_id=?1 AND blob_id=?2", params![room_id, id])?;
                    }
                    set_room_meta_tx(tx, room_id, &key, None)?;
                }
                save_room_queue_tx(tx, room_id, &items)?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(items)
            })?;
            let row = load_room_row(conn, room_id)?;
            let room_val = serialize_room_summary(conn, &row, true)?;
            Ok(json!({ "ok": true, "queue": queue, "room": room_val }))
        })
    }

    pub fn with_room_bot_launch<T>(
        &self,
        room_id: &str,
        chain_id: Option<&str>,
        bot_id: &str,
        permits: impl FnOnce(&Value) -> bool,
        launch: impl FnOnce() -> std::io::Result<T>,
    ) -> Result<Option<T>, DbError> {
        self.with_conn(|conn| {
            let claim = arm_queue_launch(conn, room_id)?;
            let transaction = Transaction::new_unchecked(conn, TransactionBehavior::Immediate)?;
            let mut launched = false;
            let result = (|| {
                let tx = &transaction;
                let room = load_room_row(tx, room_id)?;
                if let Some(cid) = chain_id
                    && (room.active_chain_id.as_deref() != Some(cid)
                        || room.state != "TURN_ACTIVE"
                        || room.turn_owner.as_deref() != Some(bot_id))
                {
                    return Ok(None);
                }
                let Some(bot) = crate::rooms::active_room_member_on_conn(tx, room_id, bot_id)?
                else {
                    return Ok(None);
                };
                if !permits(&bot) {
                    return Ok(None);
                }
                let current = load_room_meta(tx, room_id, "queue_launch")?
                    .map(|s| serde_json::from_str::<(String, i64)>(&s))
                    .transpose()?;
                if current != claim {
                    return Ok(None);
                }
                let Some((queue_id, seq)) = current else {
                    if let Some(raw) = load_room_meta(tx, room_id, "queue_retry_scope")? {
                        let (recipient, scope): (String, String) = serde_json::from_str(&raw)?;
                        if recipient == bot_id && scope != queue_scope(&bot) {
                            return Ok(None);
                        }
                    }
                    return Ok(Some(launch()?));
                };
                let mut items = load_room_queue_on_conn(tx, room_id)?;
                let Some(item) = items.first() else {
                    return Ok(None);
                };
                if item["queueId"] != queue_id
                    || !matches!(queue_target(item), QueueTarget::Bot(id) if id == bot_id)
                    || !scope_matches(tx, room_id, &queue_id, &bot)?
                {
                    return Ok(None);
                }
                let msg = insert_room_message_tx(
                    tx,
                    room_id,
                    chain_id,
                    "owner",
                    "owner",
                    item["content"]
                        .as_str()
                        .ok_or_else(|| std::io::Error::other("missing queued content"))?,
                    now_millis(),
                    &RoomMessageMeta {
                        turn_seq: Some(seq),
                        reply_target: Some(json!({"mode":"bot","botId":bot_id})),
                        handoff_to: (room.mode == "pipeline" && item["targetBotId"].is_string())
                            .then(|| bot_id.to_owned()),
                        ..RoomMessageMeta::default()
                    },
                )?;
                move_queue_files(tx, room_id, &queue_id, &msg)?;
                items.remove(0);
                save_room_queue_tx(tx, room_id, &items)?;
                set_room_meta_tx(tx, room_id, "queue_launch", None)?;
                set_room_meta_tx(
                    tx,
                    room_id,
                    "queue_retry_scope",
                    Some(&serde_json::to_string(&(bot_id, queue_scope(&bot)))?),
                )?;
                set_room_meta_tx(tx, room_id, &format!("queue_scope:{queue_id}"), None)?;
                set_room_meta_tx(tx, room_id, &format!("queue_attempt:{queue_id}"), None)?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [format!("room_queue_grant:{room_id}:{queue_id}")],
                )?;
                emit_room_message_event_tx(
                    tx,
                    room_id,
                    chain_id,
                    &room.state,
                    room.turn_seq,
                    &msg,
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                let child = launch()?;
                launched = true;
                Ok::<_, DbError>(Some(child))
            })();
            if result.is_ok() {
                transaction.commit()?;
            } else {
                transaction.rollback()?;
            }
            if !launched && let Some((id, _)) = claim {
                set_room_meta_tx(conn, room_id, &format!("queue_attempt:{id}"), None)?;
            }
            result
        })
    }

    pub fn pop_next_p4_room_queued_item_and_open_turn(
        &self,
        room_id: &str,
    ) -> Result<Option<(Value, Value)>, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            let popped = with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                if !matches!(room.state.as_str(), "IDLE" | "COMPLETED") {
                    return Ok(None);
                }
                let mut items = load_room_queue_on_conn(tx, room_id)?;
                if items.is_empty() {
                    return Ok(None);
                }
                let mut next_item = items.remove(0);
                let chain_id = open_fresh_chain_tx(tx, &mut room, now)?;
                match queue_target(&next_item) {
                    QueueTarget::Bot(id) => {
                        let queue_id = next_item["queueId"].as_str()
                            .ok_or_else(|| std::io::Error::other("missing room queue id"))?;
                        if load_room_meta(tx,room_id,&format!("queue_attempt:{queue_id}"))?.is_some() {
                            crate::rooms::halt_room_loop_tx(tx,&room,&chain_id,"room_queue_launch_uncertain",Some(id),now)?;
                            return Ok(None);
                        }
                        let bot = crate::rooms::active_room_member_on_conn(tx, room_id, id)?;
                        let allowed = match bot {
                            Some(bot) => scope_matches(tx, room_id, queue_id, &bot)?,
                            None => false,
                        };
                        if !allowed {
                            crate::rooms::halt_room_loop_tx(tx, &room, &chain_id, "room_target_unavailable", Some(id), now)?;
                            return Ok(None);
                        }
                        let seq = room.turn_seq + 1;
                        set_room_meta_tx(tx, room_id, "queue_launch", Some(&serde_json::to_string(&(queue_id,seq))?))?;
                        tx.execute(
                            "UPDATE p4_rooms SET state='TURN_ACTIVE', turn_owner=?1, turn_seq=?2, updated_at=?3 WHERE room_id=?4",
                            params![id, seq, now, room_id],
                        )?;
                        emit_room_updated_event_tx(tx, room_id)?;
                        let claim = json!({"pendingQueueId":queue_id,"turnSeq":seq});
                        next_item["replyTarget"] = json!({"mode":"bot","botId":id});
                        return Ok(Some((next_item,claim)));
                    }
                    QueueTarget::Invalid => {
                        crate::rooms::halt_room_loop_tx(tx,&room,&chain_id,"invalid_reply_target",None,now)?;
                        return Ok(None);
                    }
                    QueueTarget::All => next_item["replyTarget"] = json!({"mode":"all"}),
                    QueueTarget::Auto => {}
                }
                save_room_queue_tx(tx, room_id, &items)?;
                let content = next_item
                    .get("content")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Continue the discussion.")
                    .to_string();
                let target_bot_id = next_item
                    .get("targetBotId")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let reply_target = next_item.get("replyTarget").cloned();
                let members = load_room_members(tx, room_id)?;
                let next_turn_seq = room.turn_seq + 1;
                let msg_meta = RoomMessageMeta {
                    turn_seq: Some(next_turn_seq),
                    handoff_to: (room.mode == "pipeline").then_some(target_bot_id).flatten(),
                    in_room_handoff: false,
                    reply_target,
                    ..RoomMessageMeta::default()
                };
                let msg = insert_room_message_tx(
                    tx,
                    room_id,
                    Some(&chain_id),
                    "owner",
                    "owner",
                    &content,
                    now,
                    &msg_meta,
                )?;
                if let Some(queue_id) = next_item["queueId"].as_str() {
                    move_queue_files(tx, room_id, queue_id, &msg)?;
                }
                let next_owner = members.first().cloned();
                let next_state = if next_owner.is_some() {
                    "TURN_ACTIVE"
                } else {
                    "IDLE"
                };
                tx.execute(
                    "UPDATE p4_rooms
                     SET state = ?1, turn_owner = ?2, turn_seq = turn_seq + 1, updated_at = ?3
                     WHERE room_id = ?4",
                    params![next_state, next_owner, now, room_id],
                )?;
                emit_room_message_event_tx(
                    tx,
                    room_id,
                    Some(&chain_id),
                    next_state,
                    next_turn_seq,
                    &msg,
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(Some((next_item, msg)))
            })?;
            match popped {
                Some((item, msg)) => {
                    let row = load_room_row(conn, room_id)?;
                    let room_val = serialize_room_summary(conn, &row, true)?;
                    Ok(Some((item, json!({ "room": room_val, "message": msg }))))
                }
                None => Ok(None),
            }
        })
    }

    pub fn summarize_p4_room_to_new_chain(
        &self,
        room_id: &str,
        summary_text: &str,
        headline: &str,
        starter_prompt: Option<&str>,
        stop_active: bool,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            let (prev_chain_id, new_chain_id, starter_msg_id) = with_write_tx(conn, |tx| {
                let mut room = load_room_row(tx, room_id)?;
                if room.state == "ARCHIVED" {
                    return Err(DbError::Conflict {
                        code: "room_archived",
                        message: format!("Room {room_id} is archived"),
                    });
                }
                if room.state == "ESTOPPED" {
                    return Err(DbError::Conflict {
                        code: "room_not_active",
                        message: format!("Room {room_id} is stopped"),
                    });
                }
                if matches!(room.state.as_str(), "TURN_ACTIVE" | "ROUTING") && !stop_active {
                    return Err(DbError::Conflict {
                        code: "room_turn_running",
                        message: "Stop or complete the running room turn before summarizing into a new chain".to_string(),
                    });
                }
                let prev_cid = room.active_chain_id.clone();
                let new_cid = open_fresh_chain_tx(tx, &mut room, now)?;
                let members = load_room_members(tx, room_id)?;
                let next_turn_seq = room.turn_seq + 1;
                let summary_meta = RoomMessageMeta {
                    turn_seq: Some(next_turn_seq),
                    handoff_summary: (!headline.trim().is_empty()).then(|| headline.to_string()),
                    status: Some("summary".to_string()),
                    ..RoomMessageMeta::default()
                };
                let summary_msg = insert_room_message_tx(
                    tx,
                    room_id,
                    Some(&new_cid),
                    "system",
                    "summary",
                    summary_text,
                    now,
                    &summary_meta,
                )?;

                let clean_prompt = starter_prompt.map(str::trim).filter(|s| !s.is_empty());
                let (next_state, next_owner, starter_id, extra_seq) =
                    if let Some(prompt_text) = clean_prompt {
                        let owner_seq = next_turn_seq + 1;
                        let owner_meta = RoomMessageMeta {
                            turn_seq: Some(owner_seq),
                            ..RoomMessageMeta::default()
                        };
                        let owner_msg = insert_room_message_tx(
                            tx,
                            room_id,
                            Some(&new_cid),
                            "owner",
                            "owner",
                            prompt_text,
                            now + 1,
                            &owner_meta,
                        )?;
                        let state = if members.is_empty() { "IDLE" } else { "TURN_ACTIVE" };
                        let owner = members.first().cloned();
                        let sid = owner_msg
                            .get("messageId")
                            .and_then(Value::as_str)
                            .map(ToString::to_string);
                        (state, owner, (Some(owner_msg), sid), owner_seq)
                    } else {
                        ("IDLE", None, (None, None), next_turn_seq)
                    };

                tx.execute(
                    "UPDATE p4_rooms
                     SET state = ?1, turn_owner = ?2, turn_seq = ?3, updated_at = ?4
                     WHERE room_id = ?5",
                    params![next_state, next_owner, extra_seq, now, room_id],
                )?;
                emit_room_message_event_tx(
                    tx,
                    room_id,
                    Some(&new_cid),
                    next_state,
                    next_turn_seq,
                    &summary_msg,
                )?;
                if let Some(owner_msg) = starter_id.0.as_ref() {
                    emit_room_message_event_tx(
                        tx,
                        room_id,
                        Some(&new_cid),
                        next_state,
                        extra_seq,
                        owner_msg,
                    )?;
                }
                emit_room_updated_event_tx(tx, room_id)?;
                Ok((prev_cid, new_cid, starter_id.1))
            })?;
            let row = load_room_row(conn, room_id)?;
            let room_val = serialize_room_summary(conn, &row, true)?;
            Ok(json!({
                "ok": true,
                "room": room_val,
                "previousChainId": prev_chain_id,
                "newChainId": new_chain_id,
                "summary": summary_text,
                "triggerMessageId": starter_msg_id,
            }))
        })
    }
}
