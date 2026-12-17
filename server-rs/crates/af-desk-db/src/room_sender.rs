use super::*;
use crate::room_summary::{QueueAuthorityScope, load_room_queue_on_conn};

pub type VerifiedRequest<'a> = (&'a VerifiedPost, &'a dyn Fn(&str) -> bool);

const HOLDS: &str = "sender-holds";

#[derive(Clone, Serialize, Deserialize)]
pub struct VerifiedPost {
    pub principal: String,
    pub owner: bool,
    pub corrected: bool,
    pub auto_run: bool,
    pub handoff: bool,
    pub queue_only: bool,
    pub resumed: bool,
}

impl VerifiedPost {
    pub fn may_start(&self) -> bool {
        self.owner && (!self.corrected || self.resumed) && self.auto_run && !self.handoff
    }

    pub(crate) fn bind(&self, tx: &Connection, room: &str, key: &str) -> Result<(), DbError> {
        set_room_meta_tx(
            tx,
            room,
            &format!("sender:{key}"),
            Some(&serde_json::to_string(self)?),
        )
    }
}

pub(crate) fn sender_for(
    conn: &Connection,
    room: &str,
    key: &str,
) -> Result<Option<VerifiedPost>, DbError> {
    load_room_meta(conn, room, &format!("sender:{key}"))?
        .map(|s| serde_json::from_str(&s).map_err(DbError::from))
        .transpose()
}

#[derive(Serialize, Deserialize)]
struct Hold {
    sender: VerifiedPost,
    client_id: String,
    message_id: String,
    target: QueueAuthorityScope,
    epoch: i64,
    reply: Value,
    deep_drill: bool,
}

fn holds(conn: &Connection, room: &str) -> Result<Vec<Hold>, DbError> {
    match load_room_meta(conn, room, HOLDS)? {
        Some(raw) => Ok(serde_json::from_str(&raw)?),
        None => Ok(Vec::new()),
    }
}

fn write_holds(conn: &Connection, room: &str, items: &[Hold]) -> Result<(), DbError> {
    set_room_meta_tx(conn, room, HOLDS, Some(&serde_json::to_string(items)?))
}

pub(super) fn record_hold(
    tx: &Connection,
    room: &RoomRow,
    sender: &VerifiedPost,
    body: &Value,
    message: &Value,
    explicit: Option<&str>,
    authorized: &dyn Fn(&str) -> bool,
) -> Result<(), DbError> {
    let Some(id) = body["clientMessageId"].as_str() else {
        return Ok(());
    };
    if !sender.owner || !sender.corrected || sender.handoff || !sender.auto_run {
        return Ok(());
    }
    let members = load_room_members(tx, &room.room_id)?;
    let mut reply = body["replyTarget"].clone();
    if let Some(mode) = reply["mode"].as_str() {
        reply["mode"] = json!(mode.trim().to_ascii_lowercase());
    }
    let target = match reply["mode"].as_str() {
        Some("bot") => reply["botId"].as_str().map(str::trim).map(str::to_owned),
        Some("all") => members.first().cloned(),
        None if reply.is_null() => explicit
            .map(str::to_owned)
            .or_else(|| initial_turn_owner(room, &members)),
        _ => None,
    };
    let Some(target) = target else { return Ok(()) };
    let Some(bot) = active_room_member_on_conn(tx, &room.room_id, &target)? else {
        return Ok(());
    };
    let Some(message_id) = message["messageId"].as_str() else {
        return Ok(());
    };
    let mut items = holds(tx, &room.room_id)?;
    if items.len() >= crate::room_summary::MAX_ROOM_QUEUE_LEN {
        let mut live = Vec::new();
        for item in items {
            let actor = &item.sender.principal;
            if authorized(actor) && item.current(tx, room, actor)? {
                live.push(item);
            } else {
                let suffix = room_send_suffix(actor, &item.client_id)?;
                if let Some(raw) = load_room_meta(tx, &room.room_id, &suffix)? {
                    let mut receipt: RoomSendReceipt<'_> = serde_json::from_str(&raw)?;
                    if receipt.message == Some(item.message_id.as_str()) {
                        receipt.inactive_hold = true;
                        set_room_meta_tx(
                            tx,
                            &room.room_id,
                            &suffix,
                            Some(&serde_json::to_string(&receipt)?),
                        )?;
                    }
                }
            }
        }
        items = live;
    }
    if items.len() >= crate::room_summary::MAX_ROOM_QUEUE_LEN {
        return Err(DbError::Conflict {
            code: "room_queue_full",
            message: "Room queue is full".into(),
        });
    }
    items.push(Hold {
        sender: sender.clone(),
        client_id: id.into(),
        message_id: message_id.into(),
        target: QueueAuthorityScope::from_bot(&bot),
        epoch: room.policy_epoch,
        reply,
        deep_drill: body["deepDrill"].as_bool() == Some(true),
    });
    write_holds(tx, &room.room_id, &items)
}

impl Hold {
    fn current(&self, conn: &Connection, room: &RoomRow, principal: &str) -> Result<bool, DbError> {
        if self.sender.principal != principal
            || !self.sender.owner
            || self.sender.resumed
            || !self.sender.corrected
            || !self.sender.auto_run
            || self.sender.handoff
            || self.epoch != room.policy_epoch
            || room.archived_at.is_some()
        {
            return Ok(false);
        }
        let Some(bot) = active_room_member_on_conn(conn, &room.room_id, &self.target.bot_id)?
        else {
            return Ok(false);
        };
        if QueueAuthorityScope::from_bot(&bot) != self.target {
            return Ok(false);
        }
        let Some(raw) = load_room_meta(
            conn,
            &room.room_id,
            &room_send_suffix(principal, &self.client_id)?,
        )?
        else {
            return Ok(false);
        };
        let receipt: RoomSendReceipt<'_> = serde_json::from_str(&raw)?;
        Ok(!receipt.inactive_hold
            && receipt.message == Some(&self.message_id)
            && receipt.queue.is_none())
    }
}

pub struct HeldRun {
    pub message_id: String,
    pub chain_id: String,
    pub target: String,
    pub reply: Value,
    pub content: String,
    pub deep_drill: bool,
}

pub struct HeldActionRequest<'a> {
    pub room_id: &'a str,
    pub principal: &'a str,
    pub client_id: &'a str,
    pub token: Option<&'a str>,
}

pub enum HeldAction {
    Missing,
    Blocked,
    Reserved,
    Ready(String, HeldRun),
    Start(HeldRun),
}

impl DeskDb {
    pub fn attach_room_holds(
        &self,
        room_id: &str,
        principal: &str,
        detail: &mut Value,
    ) -> Result<(), DbError> {
        self.with_conn(|conn| {
            let items = holds(conn, room_id)?;
            if items.is_empty() {
                return Ok(());
            }
            let room = load_room_row(conn, room_id)?;
            for item in items {
                if !item.current(conn, &room, principal)? {
                    continue;
                }
                let mark = |msg: &mut Value| {
                    if msg["messageId"] == item.message_id {
                        msg["executionHold"] =
                            json!({"reason":"sender_corrected","clientMessageId":item.client_id});
                    }
                };
                if let Some(msg) = detail.get_mut("message") {
                    mark(msg);
                }
                for field in ["messages", "items"] {
                    if let Some(list) = detail.get_mut(field).and_then(Value::as_array_mut) {
                        list.iter_mut().for_each(mark);
                    }
                }
            }
            Ok(())
        })
    }

    pub fn held_action(
        &self,
        request: HeldActionRequest<'_>,
        sign: impl Fn(&[u8]) -> String,
        authorized: impl Fn(&str) -> bool,
        running: impl Fn() -> bool,
    ) -> Result<HeldAction, DbError> {
        let HeldActionRequest {
            room_id,
            principal,
            client_id: id,
            token,
        } = request;
        self.with_conn(|conn| {
            let decide = |tx: &Connection| {
                let mut items = holds(tx, room_id)?;
                let Some(index) = items.iter().position(|item| {
                    item.sender.principal == principal && item.client_id == id
                }) else {
                    return Ok(HeldAction::Missing);
                };
                let item = &items[index];
                let mut room = load_room_row(tx, room_id)?;
                if principal.is_empty() || !authorized(principal) || !item.current(tx, &room, principal)? {
                    return Ok(HeldAction::Blocked);
                }
                for prior in &items[..index] {
                    let actor = &prior.sender.principal;
                    if actor == principal && prior.current(tx, &room, actor)? {
                        return Ok(HeldAction::Reserved);
                    }
                }
                if running() || crate::room_summary::eligible_head(tx, room_id, &load_room_queue_on_conn(tx, room_id)?, &|actor| !actor.is_empty() && authorized(actor))?.is_some()
                    || !matches!(room.state.as_str(), "IDLE" | "COMPLETED")
                    || load_room_meta(tx, room_id, "active_queue_launch")?.is_some()
                {
                    return Ok(HeldAction::Reserved);
                }
                let stored = tx.query_row(
                    "SELECT body_text, body_sha256 FROM p4_room_messages
                     WHERE room_id=?1 AND msg_id=?2 AND origin_class='owner' AND author_ref='owner'",
                    params![room_id, item.message_id],
                    |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?)),
                ).optional()?;
                let Some((content, digest)) = stored else {
                    return Ok(HeldAction::Blocked);
                };
                if sha256_lower_hex(content.as_bytes()) != digest {
                    return Ok(HeldAction::Blocked);
                }
                let mut members = Vec::new();
                for member in load_room_members(tx, room_id)? {
                    let Some(bot) = active_room_member_on_conn(tx, room_id, &member)? else {
                        return Ok(HeldAction::Blocked);
                    };
                    members.push(QueueAuthorityScope::from_bot(&bot));
                }
                let signature = sign(&serde_json::to_vec(&(
                    "room-hold-v1", room_id, principal, id, &room.state, &room.active_chain_id,
                    room.turn_seq, &members, &items, &digest,
                ))?);
                let entry = items.remove(index);
                let mut run = HeldRun {
                    message_id: entry.message_id,
                    chain_id: String::new(),
                    target: entry.target.bot_id,
                    reply: entry.reply,
                    content,
                    deep_drill: entry.deep_drill,
                };
                let Some(token) = token else {
                    return Ok(HeldAction::Ready(signature, run));
                };
                if token != signature || !authorized(principal) || running() {
                    return Ok(HeldAction::Blocked);
                }
                let now = now_millis();
                run.chain_id = open_fresh_chain_tx(tx, &mut room, now)?;
                let affected = tx.execute(
                    "UPDATE p4_rooms SET state='TURN_ACTIVE', turn_owner=?1,
                     turn_seq=turn_seq+1, updated_at=?2 WHERE room_id=?3 AND turn_seq=?4
                     AND state IN ('IDLE','COMPLETED') AND policy_epoch=?5",
                    params![run.target, now, room_id, room.turn_seq, entry.epoch],
                )?;
                if affected != 1 {
                    return Err(DbError::Conflict {
                        code: "room_delivery_changed",
                        message: "Room changed".into(),
                    });
                }
                write_holds(tx, room_id, &items)?;
                let mut source = entry.sender;
                source.resumed = true;
                source.bind(tx, room_id, &run.chain_id)?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(HeldAction::Start(run))
            };
            if token.is_some() {
                with_write_tx(conn, decide)
            } else {
                decide(conn)
            }
        })
    }
}
