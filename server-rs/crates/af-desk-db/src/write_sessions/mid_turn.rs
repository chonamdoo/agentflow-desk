use super::*;

fn conflict(code: &'static str) -> DbError {
    DbError::Conflict {
        code,
        message: code.to_string(),
    }
}

pub struct DeliveryReservation {
    pub id: String,
    pub text: String,
}

fn refresh(
    tx: &Connection,
    sid: &str,
    target: &str,
    mid: &str,
    state: &str,
) -> Result<(), DbError> {
    tx.execute(
        "UPDATE turns SET delivery_state = CASE
            WHEN EXISTS (SELECT 1 FROM mid_turn_deliveries WHERE session_id=?1 AND target_turn_id=?2) THEN 'unsure'
            WHEN EXISTS (SELECT 1 FROM items WHERE session_id=?1 AND turn_id=?2 AND kind='user_message'
                        AND json_extract(data,'$.deliveryState')='delivered') THEN 'delivered'
            ELSE NULL END WHERE session_id=?1 AND id=?2",
        params![sid, target],
    )?;
    crate::held_queue::recompute_session_status_after_remove_on_tx(tx, sid, &now_iso())?;
    let session = serialize_session_record_value(&get_session_on_conn(tx, sid)?)?;
    append_event_on_conn(
        tx,
        Some(sid),
        "session.updated",
        &json!({
            "session":session, "sessionId":sid,"turnId":target,"messageId":mid,"deliveryState":state
        }),
    )?;
    Ok(())
}

fn set_pending(tx: &Connection, sid: &str, mid: &str, pending: bool) -> Result<(), DbError> {
    let tid = queued_owner_turn_id(mid);
    let sql = if tid.is_some() {
        "UPDATE turns SET delivery_state=?3 WHERE session_id=?1 AND id=?2 AND status='queued'"
    } else {
        "UPDATE queued_messages SET delivery_state=?3 WHERE session_id=?1 AND id=?2"
    };
    if tx.execute(
        sql,
        params![sid, tid.unwrap_or(mid), pending.then_some("unsure")],
    )? != 1
    {
        return Err(conflict("already_sent"));
    }
    Ok(())
}

pub(super) fn release(
    tx: &Connection,
    sid: &str,
    mid: &str,
    removed: bool,
) -> Result<bool, DbError> {
    let target = tx.query_row(
        "DELETE FROM mid_turn_deliveries WHERE session_id=?1 AND queued_message_id=?2 RETURNING target_turn_id",
        params![sid,mid], |r| r.get::<_,String>(0)
    ).optional()?;
    if let Some(target) = target {
        if !removed {
            set_pending(tx, sid, mid, false)?;
        }
        refresh(
            tx,
            sid,
            &target,
            mid,
            if removed { "removed" } else { "queued" },
        )?;
        return Ok(true);
    }
    Ok(false)
}

pub(crate) fn has_unsure(conn: &Connection, sid: &str) -> Result<bool, DbError> {
    Ok(conn.query_row(
        "SELECT EXISTS (SELECT 1 FROM turns WHERE session_id=?1 AND status='queued' AND delivery_state='unsure')
         OR EXISTS (SELECT 1 FROM queued_messages WHERE session_id=?1 AND delivery_state='unsure')",
        [sid], |r| r.get(0),
    )?)
}

pub(super) fn ensure_editable(tx: &Connection, sid: &str, mid: &str) -> Result<(), DbError> {
    if tx.query_row("SELECT EXISTS(SELECT 1 FROM mid_turn_deliveries WHERE session_id=?1 AND queued_message_id=?2)",
         params![sid,mid], |r|r.get::<_,bool>(0))? {
        return Err(conflict("delivery_unsure"));
    }
    Ok(())
}

fn candidate(conn: &Connection, sid: &str, mid: &str) -> Result<QueuedMessageRecord, DbError> {
    ensure_editable(conn, sid, mid)?;
    let message = load_queued_messages_on_conn(conn, sid)?
        .into_iter()
        .find(|m| m.id == mid)
        .ok_or_else(|| conflict("already_sent"))?;
    if message.state.is_some() {
        return Err(conflict("message_held"));
    }
    Ok(message)
}

fn sender_connected(
    tx: &Connection,
    sid: &str,
    mid: &str,
    connected: &std::collections::HashSet<String>,
) -> Result<bool, DbError> {
    let tid = queued_owner_turn_id(mid);
    let sql = if tid.is_some() {
        "SELECT sender_device_id,held_state FROM turns
         WHERE session_id=?1 AND id=?2 AND status='queued'"
    } else {
        "SELECT sender_device_id,held_state FROM queued_messages
         WHERE session_id=?1 AND id=?2"
    };
    let (device, held) = tx
        .query_row(sql, params![sid, tid.unwrap_or(mid)], |r| {
            Ok((
                r.get::<_, Option<String>>(0)?,
                r.get::<_, Option<String>>(1)?,
            ))
        })
        .optional()?
        .ok_or_else(|| conflict("already_sent"))?;
    if held.is_some() {
        return Err(conflict("message_held"));
    }
    let Some(device) = device else {
        return Ok(true);
    };
    if connected.contains(&device) {
        match crate::held_queue::ensure_sender_device_active_on_tx(tx, Some(&device)) {
            Ok(()) => return Ok(true),
            Err(DbError::Forbidden { .. }) => {}
            Err(err) => return Err(err),
        }
    }
    let mut turns = Vec::new();
    let mut messages = Vec::new();
    match tid {
        Some(tid) => turns.push((sid.to_owned(), tid.to_owned())),
        None => messages.push((sid.to_owned(), mid.to_owned())),
    }
    crate::held_queue::hold_turns_and_messages_on_tx(tx, turns, messages, &now_iso())?;
    Ok(false)
}

fn delivered_item(tx: &Connection, sid: &str, mid: &str) -> Result<Value, DbError> {
    if let Some(tid) = queued_owner_turn_id(mid) {
        let raw: String = tx.query_row(
            "SELECT data FROM items WHERE session_id=?1 AND turn_id=?2 AND kind='user_message' ORDER BY position,rowid LIMIT 1",
            params![sid,tid], |r| r.get(0))?;
        return Ok(serde_json::from_str(&raw)?);
    }
    let raw: String = tx.query_row(
        "DELETE FROM queued_messages WHERE session_id=?1 AND id=?2 AND delivery_state='unsure' RETURNING input",
        params![sid, mid],
        |r| r.get(0),
    )?;
    let mut input: Value = serde_json::from_str(&raw)?;
    if input.is_string() {
        input = json!({"text":input});
    }
    if input.get("origin").is_none() {
        input["origin"] = json!("owner");
    }
    let mut item =
        json!({"id":new_uuid(),"kind":"user_message","status":"completed","input":input});
    if let Some(cmid) = item["input"].get("clientMessageId").cloned() {
        item["clientMessageId"] = cmid;
    }
    Ok(item)
}

fn record_delivery(
    tx: &Connection,
    sid: &str,
    id: &str,
    target: &str,
    mid: &str,
    mut item: Value,
) -> Result<(), DbError> {
    let thread: String = tx.query_row(
        "SELECT thread_id FROM turns WHERE session_id=?1 AND id=?2",
        params![sid, target],
        |r| r.get(0),
    )?;
    item["deliveryState"] = json!("delivered");
    item["deliveryId"] = json!(id);
    let iid = item["id"]
        .as_str()
        .ok_or_else(|| conflict("delivery_unsure"))?;
    let position: i64 = tx.query_row(NEXT_ITEM_POSITION_SQL, [sid], |r| r.get(0))?;
    if let Some(tid) = queued_owner_turn_id(mid) {
        tx.execute(
            "UPDATE items SET thread_id=?3,turn_id=?4,position=?5,data=?6,updated_at=?7 WHERE session_id=?1 AND id=?2",
            params![sid,iid,thread,target,position,item.to_string(),now_iso()]
        )?;
        if tx.execute("DELETE FROM turns WHERE session_id=?1 AND id=?2 AND status='queued' AND delivery_state='unsure'",
            params![sid,tid])? != 1 {
            return Err(conflict("delivery_unsure"));
        }
    } else {
        tx.execute(
        "INSERT INTO items(session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at)
         VALUES(?1,?2,?3,?4,?5,'user_message','completed',?6,?7,?7)",
        params![sid,iid,thread,target,position,item.to_string(),now_iso()]
    )?;
    }
    upsert_item_search_on_conn(tx, sid, iid, "user_message", &item)?;
    let key = queued_owner_turn_id(mid).unwrap_or(mid);
    tx.execute(
        "DELETE FROM desk_flags WHERE key IN (?1,?2,?3)",
        params![
            format!("queued_turn_prov:{sid}:{key}"),
            format!("turn_sender:{sid}:{key}"),
            queued_msg_artifacts_flag_key(sid, mid)
        ],
    )?;
    tx.execute("DELETE FROM mid_turn_deliveries WHERE delivery_id=?1", [id])?;
    crate::held_queue::resolve_held_inbox_if_empty_on_tx(tx, sid, &now_iso())?;
    record_delivered_input(tx, sid, &thread, target, &item)?;
    append_event_on_conn(
        tx,
        Some(sid),
        "message.dequeued",
        &json!({"sessionId":sid,"messageId":mid,"reason":"sent"}),
    )?;
    refresh(tx, sid, target, mid, "delivered")
}

impl DeskDb {
    pub fn has_unsure_delivery(&self, sid: &str) -> Result<bool, DbError> {
        self.with_conn(|conn| has_unsure(conn, sid))
    }

    pub fn delivery_candidate(&self, sid: &str, mid: &str) -> Result<QueuedMessageRecord, DbError> {
        self.with_conn(|conn| candidate(conn, sid, mid))
    }

    pub fn reserve_delivery(
        &self,
        sid: &str,
        target: &str,
        message: &QueuedMessageRecord,
        is_owner: bool,
        connected: &std::collections::HashSet<String>,
    ) -> Result<Option<DeliveryReservation>, DbError> {
        self.with_write_tx(|tx| {
            ensure_session_not_archived_on_conn(tx, sid)?;
            if af_desk_db_core::is_estop_on_conn(tx)? {
                return Err(conflict("estop_active"));
            }
            let mid = &message.id;
            let active: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM turns
                 WHERE session_id=?1 AND id=?2 AND status='running')",
                params![sid, target],
                |r| r.get(0),
            )?;
            if !active {
                return Err(conflict("steer_unsupported"));
            }
            if let Some(tid) = queued_owner_turn_id(mid) {
                crate::held_queue::guard_send_now_owner_turn_on_tx(tx, sid, tid, is_owner)?;
            } else {
                crate::held_queue::guard_queued_message_for_send_now_on_tx(tx, sid, mid, is_owner)?;
            }
            let current = candidate(tx, sid, mid)?;
            if current.input != message.input || current.editable == Some(false) {
                return Err(conflict("steer_not_allowed"));
            }
            if !sender_connected(tx, sid, mid, connected)? {
                return Ok(None);
            }
            let text = current
                .input
                .as_str()
                .or_else(|| current.input["text"].as_str())
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| conflict("steer_not_allowed"))?
                .to_owned();
            let id = new_uuid();
            tx.execute(
                "INSERT INTO mid_turn_deliveries
                 (delivery_id,session_id,target_turn_id,queued_message_id)
                 VALUES(?1,?2,?3,?4)",
                params![id, sid, target, mid],
            )?;
            set_pending(tx, sid, mid, true)?;
            refresh(tx, sid, target, mid, "unsure")?;
            Ok(Some(DeliveryReservation { id, text }))
        })
    }

    pub fn finish_delivery(&self, sid: &str, id: &str, delivered: bool) -> Result<(), DbError> {
        self.with_write_tx(|tx| {
            let (target, mid) = tx
                .query_row(
                    "SELECT target_turn_id,queued_message_id FROM mid_turn_deliveries
                 WHERE session_id=?1 AND delivery_id=?2",
                    params![sid, id],
                    |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
                )
                .optional()?
                .ok_or_else(|| conflict("already_sent"))?;
            if delivered {
                let item = delivered_item(tx, sid, &mid)?;
                record_delivery(tx, sid, id, &target, &mid, item)
            } else {
                release(tx, sid, &mid, false)?;
                Ok(())
            }
        })
    }
}
