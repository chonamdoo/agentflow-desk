use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
#[cfg(any(test, feature = "test-support"))]
use crate::rooms::verify_turn_seq_cas;
use crate::rooms::{
    RoomMessageMeta, emit_room_message_event_tx, emit_room_updated_event_tx,
    insert_room_message_tx, load_room_members, load_room_meta, load_room_row, open_fresh_chain_tx,
    serialize_room_summary, set_room_meta_tx,
};
use crate::write::{new_uuid, now_millis, set_policy_flag_on_tx, with_write_tx};

const ROOM_QUEUE_META_KEY: &str = "queued_messages";
const ACTIVE_QUEUE_LAUNCH_KEY: &str = "active_queue_launch";
const QUEUE_RETRY_SCOPE_KEY: &str = "queue_retry_scope";
pub(crate) const MAX_ROOM_QUEUE_LEN: usize = 50;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueLaunchState {
    Reserved,
    Accepted,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueAuthorityScope {
    pub bot_id: String,
    pub role: String,
    pub write_mode: String,
    pub tool_profile: Option<String>,
    pub project_id: Option<String>,
    pub exec_host_id: Option<String>,
    pub binding_generation: i64,
    pub autonomy_level: i64,
}

impl QueueAuthorityScope {
    pub(crate) fn from_bot(bot: &Value) -> Self {
        Self {
            bot_id: bot["botId"].as_str().unwrap_or_default().to_owned(),
            role: bot["role"].as_str().unwrap_or_default().to_owned(),
            write_mode: bot["writeMode"].as_str().unwrap_or_default().to_owned(),
            tool_profile: bot["toolProfile"].as_str().map(ToOwned::to_owned),
            project_id: bot["projectId"].as_str().map(ToOwned::to_owned),
            exec_host_id: bot["execHostId"].as_str().map(ToOwned::to_owned),
            binding_generation: bot["bindingGeneration"].as_i64().unwrap_or_default(),
            autonomy_level: bot["autonomyLevel"].as_i64().unwrap_or_default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct QueueLaunchRecord {
    pub request_id: String,
    pub queue_id: String,
    pub chain_id: String,
    pub bot_id: String,
    pub turn_seq: i64,
    pub state: QueueLaunchState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external_pid: Option<u32>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ActiveQueueLaunch {
    chain_id: String,
    queue_id: String,
    request_id: String,
    turn_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomQueuedLaunchTicket {
    pub queue_id: String,
    pub request_id: String,
    pub chain_id: String,
    pub bot_id: String,
    pub turn_seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RoomBotLaunchAdmission {
    Denied,
    Direct,
    Queued(RoomQueuedLaunchTicket),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QueueLaunchCheckResult {
    StillUnknown,
    ConfirmedNotExecuted,
    ConfirmedExecuted { external_pid: Option<u32> },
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

fn queue_scope_key(queue_id: &str) -> String {
    format!("queue_scope:{queue_id}")
}

fn queue_launch_key(queue_id: &str) -> String {
    format!("queue_launch:{queue_id}")
}

fn non_execution_key(queue_id: &str) -> String {
    format!("queue_not_executed:{queue_id}")
}

fn queue_request_key(request_id: &str) -> String {
    format!("queue_request:{request_id}")
}

fn load_queue_scope(
    conn: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
) -> Result<Option<QueueAuthorityScope>, DbError> {
    load_room_meta(conn, room_id, &queue_scope_key(queue_id))?
        .map(|raw| serde_json::from_str::<QueueAuthorityScope>(&raw).map_err(DbError::from))
        .transpose()
}

fn scope_matches(
    conn: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
    bot: &Value,
) -> Result<bool, DbError> {
    Ok(load_queue_scope(conn, room_id, queue_id)?
        .is_none_or(|scope| scope == QueueAuthorityScope::from_bot(bot)))
}

pub(crate) fn load_queue_launch_record(
    conn: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
) -> Result<Option<QueueLaunchRecord>, DbError> {
    load_room_meta(conn, room_id, &queue_launch_key(queue_id))?
        .map(|raw| serde_json::from_str::<QueueLaunchRecord>(&raw).map_err(DbError::from))
        .transpose()
}

fn load_queue_launch_by_request(
    conn: &rusqlite::Connection,
    room_id: &str,
    request_id: &str,
) -> Result<Option<QueueLaunchRecord>, DbError> {
    load_room_meta(conn, room_id, &queue_request_key(request_id))?
        .map(|raw| serde_json::from_str::<QueueLaunchRecord>(&raw).map_err(DbError::from))
        .transpose()
}

fn save_queue_launch_record_tx(
    tx: &rusqlite::Connection,
    room_id: &str,
    record: &QueueLaunchRecord,
) -> Result<(), DbError> {
    if record.message_id.is_none() {
        tx.execute(
            "INSERT OR IGNORE INTO p4_room_reply_requests(room_id,chain_id,request_id)
            SELECT ?1,?2,?3 WHERE EXISTS(SELECT 1 FROM p4_room_reply_chains WHERE room_id=?1 AND chain_id=?2)",
            rusqlite::params![room_id, record.chain_id, record.request_id],
        )?;
    } else {
        tx.execute(
            "DELETE FROM p4_room_reply_requests WHERE room_id=?1 AND chain_id=?2 AND request_id=?3",
            rusqlite::params![room_id, record.chain_id, record.request_id],
        )?;
    }
    let serialized = serde_json::to_string(record)?;
    set_room_meta_tx(tx, room_id, &non_execution_key(&record.queue_id), None)?;
    set_room_meta_tx(
        tx,
        room_id,
        &queue_launch_key(&record.queue_id),
        Some(&serialized),
    )?;
    set_room_meta_tx(
        tx,
        room_id,
        &queue_request_key(&record.request_id),
        Some(&serialized),
    )?;
    Ok(())
}

fn save_not_executed(
    tx: &rusqlite::Connection,
    room_id: &str,
    record: &mut QueueLaunchRecord,
    now: i64,
) -> Result<(), DbError> {
    record.state = QueueLaunchState::Reserved;
    record.updated_at = now;
    save_queue_launch_record_tx(tx, room_id, record)?;
    set_room_meta_tx(
        tx,
        room_id,
        &non_execution_key(&record.queue_id),
        Some(&serde_json::to_string(record)?),
    )
}

fn load_active_queue_launch(
    conn: &rusqlite::Connection,
    room_id: &str,
) -> Result<Option<ActiveQueueLaunch>, DbError> {
    load_room_meta(conn, room_id, ACTIVE_QUEUE_LAUNCH_KEY)?
        .map(|raw| serde_json::from_str::<ActiveQueueLaunch>(&raw).map_err(DbError::from))
        .transpose()
}

pub(crate) fn replay_launch_state_on_conn(
    conn: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
) -> Result<Option<QueueLaunchState>, DbError> {
    let Some(record) = load_queue_launch_record(conn, room_id, queue_id)? else {
        return Ok(None);
    };
    match record.state {
        QueueLaunchState::Unknown => Ok(Some(QueueLaunchState::Unknown)),
        QueueLaunchState::Accepted => Ok(Some(QueueLaunchState::Accepted)),
        QueueLaunchState::Reserved => {
            if load_active_queue_launch(conn, room_id)?
                .is_some_and(|active| active.queue_id == queue_id)
            {
                Ok(Some(QueueLaunchState::Reserved))
            } else {
                Ok(None)
            }
        }
    }
}

fn delete_queue_attachments_tx(
    tx: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
) -> Result<(), DbError> {
    let key = format!("attachments:{queue_id}");
    if let Some(ids) = load_room_meta(tx, room_id, &key)? {
        for id in serde_json::from_str::<Vec<String>>(&ids)? {
            tx.execute(
                "DELETE FROM blob_pin WHERE kind='chat_message' AND owner_id=?1 AND blob_id=?2",
                params![room_id, id],
            )?;
            set_room_meta_tx(tx, room_id, &format!("att_img_num:{id}"), None)?;
        }
        set_room_meta_tx(tx, room_id, &key, None)?;
    }
    crate::material_refs::delete_room_material_tx(tx, room_id, queue_id)
}

fn move_queue_files(
    tx: &rusqlite::Connection,
    room_id: &str,
    queue_id: &str,
    msg: &Value,
) -> Result<(), DbError> {
    let message_id = msg["messageId"]
        .as_str()
        .ok_or_else(|| std::io::Error::other("missing room message id"))?;
    crate::material_refs::move_room_material_tx(tx, room_id, queue_id, message_id)?;
    let key = format!("attachments:{queue_id}");
    if let Some(ids) = load_room_meta(tx, room_id, &key)? {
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

#[test]
fn room_queue_legacy_blank_is_automatic_but_an_empty_explicit_recipient_is_not() {
    for raw in ["", "  "] {
        assert!(matches!(
            queue_target(&json!({ "targetBotId": raw })),
            QueueTarget::Auto
        ));
        assert!(matches!(
            queue_target(&json!({ "replyTarget": { "mode": "bot", "botId": raw } })),
            QueueTarget::Invalid
        ));
    }
    assert!(matches!(
        queue_target(&json!({ "replyTarget": null, "targetBotId": " bot-b " })),
        QueueTarget::Bot("bot-b")
    ));
}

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

fn eligible_sender(
    conn: &rusqlite::Connection,
    room_id: &str,
    item: &Value,
    current: &dyn Fn(&str) -> bool,
) -> Result<bool, DbError> {
    let Some(id) = item["queueId"].as_str() else {
        return Ok(false);
    };
    let source = crate::rooms::sender::sender_for(conn, room_id, id)?;
    Ok(match source {
        Some(source) => source.may_start() && current(&source.principal),
        None => current(""),
    })
}

pub(crate) fn eligible_head(
    conn: &rusqlite::Connection,
    room_id: &str,
    items: &[Value],
    current: &dyn Fn(&str) -> bool,
) -> Result<Option<usize>, DbError> {
    for (index, item) in items.iter().enumerate() {
        if eligible_sender(conn, room_id, item, current)? {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

fn active_queue_tx(
    tx: &rusqlite::Connection,
    room_id: &str,
    current: &dyn Fn(&str) -> bool,
) -> Result<Vec<Value>, DbError> {
    let items = load_room_queue_on_conn(tx, room_id)?;
    let active = load_active_queue_launch(tx, room_id)?;
    let mut kept = Vec::with_capacity(items.len().min(MAX_ROOM_QUEUE_LEN));
    let total = items.len();
    for item in items {
        let id = item["queueId"].as_str().ok_or_else(stale_delivery)?;
        if active.as_ref().is_some_and(|launch| launch.queue_id == id)
            || eligible_sender(tx, room_id, &item, current)?
        {
            kept.push(item);
        } else {
            set_room_meta_tx(
                tx,
                room_id,
                &format!("inactive-queue:{id}"),
                Some(&serde_json::to_string(&item)?),
            )?;
        }
    }
    if kept.len() != total {
        save_room_queue_tx(tx, room_id, &kept)?;
    }
    Ok(kept)
}

pub(crate) fn push_room_queue_tx(
    tx: &rusqlite::Connection,
    room_id: &str,
    content: &str,
    target_bot_id: Option<&str>,
    reply_target: Option<&Value>,
    deep_drill: bool,
    current: &dyn Fn(&str) -> bool,
) -> Result<(Value, Vec<Value>), DbError> {
    let now_ms = now_millis();
    let mut items = active_queue_tx(tx, room_id, current)?;
    if items.len() >= MAX_ROOM_QUEUE_LEN {
        return Err(DbError::Conflict {
            code: "room_queue_full",
            message: format!("Room queue is full (max {MAX_ROOM_QUEUE_LEN} messages)"),
        });
    }
    let queue_id = format!("rq_{}", new_uuid());
    let request_id = format!("rql_{}", new_uuid());
    let item = json!({
        "queueId": queue_id,
        "requestId": request_id,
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
        let scope = serde_json::to_string(&QueueAuthorityScope::from_bot(&bot))?;
        set_room_meta_tx(tx, room_id, &queue_scope_key(&queue_id), Some(&scope))?;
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
    let total_i64: i64 = conn.query_row(
        "SELECT COUNT(*) FROM p4_room_messages WHERE room_id = ?1",
        [room_id],
        |r| r.get(0),
    )?;
    let total = u64::try_from(total_i64.max(0)).unwrap_or(0);
    let mut stmt = conn.prepare(
        r#"SELECT envelope_xml FROM p4_room_messages
           WHERE room_id = ?1 AND instr(envelope_xml, '"passed"') > 0"#,
    )?;
    let rows = stmt.query_map([room_id], |r| r.get::<_, String>(0))?;
    let mut passes = 0u64;
    for row in rows {
        let raw = row?;
        if let Ok(meta) = serde_json::from_str::<RoomMessageMeta>(&raw)
            && meta.status.as_deref() == Some("passed")
        {
            passes += 1;
        }
    }
    Ok((total, passes))
}

fn has_turn_message(
    conn: &rusqlite::Connection,
    room_id: &str,
    chain_id: &str,
    turn_seq: i64,
) -> Result<bool, DbError> {
    let mut stmt = conn.prepare(
        "SELECT envelope_xml FROM p4_room_messages WHERE room_id = ?1 AND chain_id = ?2",
    )?;
    let rows = stmt.query_map(params![room_id, chain_id], |r| {
        r.get::<_, Option<String>>(0)
    })?;
    for row in rows {
        if let Some(raw) = row?
            && let Ok(meta) = serde_json::from_str::<RoomMessageMeta>(&raw)
            && meta.turn_seq == Some(turn_seq)
        {
            return Ok(true);
        }
    }
    Ok(false)
}

#[derive(PartialEq, Eq, Serialize)]
pub struct RoomResume {
    pub record: QueueLaunchRecord,
    pub confirmed_not_executed: bool,
    pub item: Value,
    room_chain: Option<String>,
    room_seq: i64,
    policy_epoch: i64,
    members: Vec<QueueAuthorityScope>,
}

pub enum RoomDelivery {
    Unknown,
    Accepted,
    Reserved,
    Candidate(Box<RoomResume>),
}

fn delivery_on_conn(
    conn: &rusqlite::Connection,
    room_id: &str,
    actor: &str,
    id: &str,
    current: &dyn Fn(&str) -> bool,
) -> Result<RoomDelivery, DbError> {
    let room = load_room_row(conn, room_id)?;
    let queue_id = match crate::rooms::room_send_queue(conn, room_id, actor, id)? {
        None => return Ok(RoomDelivery::Unknown),
        Some(None) => return Ok(RoomDelivery::Accepted),
        Some(Some(q)) => q,
    };
    if !crate::rooms::sender::sender_for(conn, room_id, &queue_id)?
        .is_some_and(|s| s.may_start() && s.principal == actor && current(actor))
    {
        return Ok(RoomDelivery::Unknown);
    }
    let items = load_room_queue_on_conn(conn, room_id)?;
    let Some(record) = load_queue_launch_record(conn, room_id, &queue_id)? else {
        return Ok(if items.iter().any(|v| v["queueId"] == queue_id) {
            RoomDelivery::Reserved
        } else {
            RoomDelivery::Unknown
        });
    };
    if record.queue_id != queue_id
        || load_queue_launch_by_request(conn, room_id, &record.request_id)?.as_ref()
            != Some(&record)
    {
        return Ok(RoomDelivery::Unknown);
    }
    if record.state == QueueLaunchState::Accepted
        || has_turn_message(conn, room_id, &record.chain_id, record.turn_seq)?
    {
        return Ok(RoomDelivery::Accepted);
    }
    if !matches!(room.state.as_str(), "IDLE" | "COMPLETED")
        || room.archived_at.is_some()
        || load_active_queue_launch(conn, room_id)?.is_some_and(|active| {
            active.request_id != record.request_id
                || active.queue_id != queue_id
                || active.chain_id != record.chain_id
                || active.turn_seq != record.turn_seq
        })
    {
        return Ok(if record.state == QueueLaunchState::Unknown {
            RoomDelivery::Unknown
        } else {
            RoomDelivery::Reserved
        });
    }
    let Some(item) = eligible_head(conn, room_id, &items, current)?
        .map(|index| items[index].clone())
        .filter(|v| v["queueId"] == queue_id && v["requestId"] == record.request_id)
    else {
        return Ok(RoomDelivery::Unknown);
    };
    let mut members = Vec::new();
    for member in load_room_members(conn, room_id)? {
        let Some(bot) = crate::rooms::active_room_member_on_conn(conn, room_id, &member)? else {
            return Ok(RoomDelivery::Unknown);
        };
        if member == record.bot_id
            && matches!(queue_target(&item), QueueTarget::Bot(_))
            && !scope_matches(conn, room_id, &queue_id, &bot)?
        {
            return Ok(RoomDelivery::Unknown);
        }
        members.push(QueueAuthorityScope::from_bot(&bot));
    }
    if !members.iter().any(|m| m.bot_id == record.bot_id) {
        return Ok(RoomDelivery::Unknown);
    }
    let confirmed_not_executed = record.state == QueueLaunchState::Reserved
        && load_room_meta(conn, room_id, &non_execution_key(&queue_id))?.as_deref()
            == Some(serde_json::to_string(&record)?.as_str());
    Ok(RoomDelivery::Candidate(Box::new(RoomResume {
        confirmed_not_executed,
        record,
        item,
        room_chain: room.active_chain_id,
        room_seq: room.turn_seq,
        policy_epoch: room.policy_epoch,
        members,
    })))
}

fn stale_delivery() -> DbError {
    DbError::Conflict {
        code: "room_delivery_changed",
        message: "Check the original delivery again".to_owned(),
    }
}

impl DeskDb {
    pub fn list_p4_room_queue(&self, room_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let _ = load_room_row(conn, room_id)?;
            load_room_queue_on_conn(conn, room_id)
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn enqueue_p4_room_queue(&self, room_id: &str, body: &Value) -> Result<Value, DbError> {
        self.enqueue_p4_room_queue_inner(room_id, body, None)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn enqueue_p4_room_queue_recording(
        &self,
        room_id: &str,
        body: &Value,
        grant_flags: &RoomGrantFlags,
    ) -> Result<Value, DbError> {
        self.enqueue_p4_room_queue_inner(room_id, body, Some(grant_flags))
    }

    #[cfg(any(test, feature = "test-support"))]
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
                    &|_| true,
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
        let now = now_millis();
        self.with_conn(|conn| {
            let queue = with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                let mut items = load_room_queue_on_conn(tx, room_id)?;
                let before = items.len();
                items.retain(|it| it.get("queueId").and_then(Value::as_str) != Some(queue_id));
                if items.len() == before {
                    return Err(DbError::NotFound {
                        code: "queue_item_not_found",
                        message: format!("Queue item {queue_id} not found"),
                    });
                }
                if let Some(record) = load_queue_launch_record(tx, room_id, queue_id)? {
                    if record.state == QueueLaunchState::Unknown {
                        return Err(DbError::Conflict {
                            code: "room_queue_launch_uncertain",
                            message: "Cannot delete a queued item while its launch outcome is unknown; re-check status first".to_owned(),
                        });
                    }
                    if record.state == QueueLaunchState::Reserved {
                        set_room_meta_tx(tx, room_id, &queue_request_key(&record.request_id), None)?;
                        if load_active_queue_launch(tx, room_id)?
                            .is_some_and(|active| active.queue_id == queue_id)
                        {
                            set_room_meta_tx(tx, room_id, ACTIVE_QUEUE_LAUNCH_KEY, None)?;
                        }
                        if room.state == "TURN_ACTIVE"
                            && room.active_chain_id.as_deref() == Some(record.chain_id.as_str())
                        {
                            tx.execute(
                                "UPDATE p4_rooms SET state = 'IDLE', turn_owner = NULL, active_chain_id = NULL, turn_seq = turn_seq + 1, updated_at = ?1 WHERE room_id = ?2",
                                params![now, room_id],
                            )?;
                            tx.execute(
                                "UPDATE p4_room_chains SET status = 'closed' WHERE chain_id = ?1",
                                [&record.chain_id],
                            )?;
                        }
                    }
                }
                set_room_meta_tx(tx, room_id, &queue_scope_key(queue_id), None)?;
                set_room_meta_tx(tx, room_id, &queue_launch_key(queue_id), None)?;
                set_room_meta_tx(tx, room_id, &non_execution_key(queue_id), None)?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [format!("room_queue_grant:{room_id}:{queue_id}")],
                )?;
                delete_queue_attachments_tx(tx, room_id, queue_id)?;
                save_room_queue_tx(tx, room_id, &items)?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(items)
            })?;
            let row = load_room_row(conn, room_id)?;
            let room_val = serialize_room_summary(conn, &row, true)?;
            Ok(json!({ "ok": true, "queue": queue, "room": room_val }))
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn get_room_queue_launch_record(
        &self,
        room_id: &str,
        queue_id: &str,
    ) -> Result<Option<QueueLaunchRecord>, DbError> {
        self.with_conn(|conn| load_queue_launch_record(conn, room_id, queue_id))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn get_room_queue_launch_by_request_id(
        &self,
        room_id: &str,
        request_id: &str,
    ) -> Result<Option<QueueLaunchRecord>, DbError> {
        self.with_conn(|conn| load_queue_launch_by_request(conn, room_id, request_id))
    }

    pub fn list_room_queue_launch_records(
        &self,
        room_id: &str,
    ) -> Result<Vec<QueueLaunchRecord>, DbError> {
        let prefix = format!("room:{room_id}:queue_launch:");
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT value FROM p4_room_meta WHERE SUBSTR(key, 1, LENGTH(?1)) = ?1 ORDER BY key ASC",
            )?;
            let rows = stmt
                .query_map([&prefix], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut records = Vec::with_capacity(rows.len());
            for raw in rows {
                if let Ok(rec) = serde_json::from_str::<QueueLaunchRecord>(&raw) {
                    records.push(rec);
                }
            }
            records.sort_by_key(|rec| rec.updated_at);
            Ok(records)
        })
    }

    pub fn list_all_unknown_room_queue_launches(
        &self,
    ) -> Result<Vec<(String, QueueLaunchRecord)>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT key, value FROM p4_room_meta WHERE key LIKE 'room:%:queue_launch:%' ORDER BY key ASC",
            )?;
            let rows = stmt
                .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
                .collect::<Result<Vec<_>, _>>()?;
            let mut out = Vec::new();
            for (key, raw) in rows {
                let Some(rest) = key.strip_prefix("room:") else {
                    continue;
                };
                let Some((room_id, _)) = rest.split_once(":queue_launch:") else {
                    continue;
                };
                if let Ok(rec) = serde_json::from_str::<QueueLaunchRecord>(&raw)
                    && rec.state == QueueLaunchState::Unknown
                {
                    out.push((room_id.to_owned(), rec));
                }
            }
            Ok(out)
        })
    }

    pub fn room_chain_has_turn_message(
        &self,
        room_id: &str,
        chain_id: &str,
        turn_seq: i64,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| has_turn_message(conn, room_id, chain_id, turn_seq))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn begin_room_bot_launch(
        &self,
        room_id: &str,
        chain_id: Option<&str>,
        bot_id: &str,
        permits: impl FnOnce(&Value) -> bool,
    ) -> Result<RoomBotLaunchAdmission, DbError> {
        self.begin_room_bot_launch_inner(room_id, chain_id, bot_id, permits, |_| true)
    }

    pub fn begin_verified_room_bot_launch(
        &self,
        room_id: &str,
        chain_id: Option<&str>,
        bot_id: &str,
        permits: impl FnOnce(&Value) -> bool,
        current: impl Fn(&str) -> bool,
    ) -> Result<RoomBotLaunchAdmission, DbError> {
        self.begin_room_bot_launch_inner(room_id, chain_id, bot_id, permits, |sender| {
            !sender.is_empty() && current(sender)
        })
    }

    fn begin_room_bot_launch_inner(
        &self,
        room_id: &str,
        chain_id: Option<&str>,
        bot_id: &str,
        permits: impl FnOnce(&Value) -> bool,
        current: impl Fn(&str) -> bool,
    ) -> Result<RoomBotLaunchAdmission, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                if let Some(cid) = chain_id
                    && (room.active_chain_id.as_deref() != Some(cid)
                        || room.state != "TURN_ACTIVE"
                        || room.turn_owner.as_deref() != Some(bot_id))
                {
                    return Ok(RoomBotLaunchAdmission::Denied);
                }
                let Some(bot) = crate::rooms::active_room_member_on_conn(tx, room_id, bot_id)?
                else {
                    return Ok(RoomBotLaunchAdmission::Denied);
                };
                if !permits(&bot) {
                    return Ok(RoomBotLaunchAdmission::Denied);
                }
                let Some(active) = load_active_queue_launch(tx, room_id)? else {
                    if let Some(chain) = chain_id
                        && let Some(source) = crate::rooms::sender::sender_for(tx, room_id, chain)?
                        && (!source.may_start() || !current(&source.principal))
                    {
                        return Ok(RoomBotLaunchAdmission::Denied);
                    }
                    if let Some(raw) = load_room_meta(tx, room_id, QUEUE_RETRY_SCOPE_KEY)? {
                        let retry_scope: QueueAuthorityScope = serde_json::from_str(&raw)?;
                        if retry_scope.bot_id == bot_id
                            && retry_scope != QueueAuthorityScope::from_bot(&bot)
                        {
                            return Ok(RoomBotLaunchAdmission::Denied);
                        }
                    }
                    return Ok(RoomBotLaunchAdmission::Direct);
                };
                let source = crate::rooms::sender::sender_for(tx, room_id, &active.queue_id)?;
                if !source.as_ref().map_or_else(
                    || current(""),
                    |source| source.may_start() && current(&source.principal),
                ) {
                    return Ok(RoomBotLaunchAdmission::Denied);
                }
                if let Some(cid) = chain_id
                    && active.chain_id != cid
                {
                    return Ok(RoomBotLaunchAdmission::Denied);
                }
                let Some(mut record) = load_queue_launch_record(tx, room_id, &active.queue_id)?
                else {
                    return Ok(RoomBotLaunchAdmission::Denied);
                };
                if record.request_id != active.request_id || record.chain_id != active.chain_id {
                    return Ok(RoomBotLaunchAdmission::Denied);
                }
                if record.state != QueueLaunchState::Reserved {
                    return Err(DbError::Conflict {
                        code: "room_queue_launch_uncertain",
                        message: "The previous queue launch outcome is uncertain and cannot be automatically repeated".to_owned(),
                    });
                }
                if let Some(req_rec) =
                    load_queue_launch_by_request(tx, room_id, &record.request_id)?
                    && req_rec.state != QueueLaunchState::Reserved
                {
                    return Err(DbError::Conflict {
                        code: "room_queue_launch_uncertain",
                        message: "The launch requestId is already dispatched or uncertain"
                            .to_owned(),
                    });
                }
                let items = load_room_queue_on_conn(tx, room_id)?;
                let Some(item) = eligible_head(tx,room_id,&items,&current)?.map(|index| &items[index]) else {
                    return Ok(RoomBotLaunchAdmission::Denied);
                };
                if item["queueId"] != record.queue_id {
                    return Ok(RoomBotLaunchAdmission::Denied);
                }
                match queue_target(item) {
                    QueueTarget::Bot(id) => {
                        if id != bot_id
                            || record.bot_id != bot_id
                            || !scope_matches(tx, room_id, &record.queue_id, &bot)?
                        {
                            return Ok(RoomBotLaunchAdmission::Denied);
                        }
                    }
                    QueueTarget::All => {
                        let members = load_room_members(tx, room_id)?;
                        if members.is_empty() {
                            return Ok(RoomBotLaunchAdmission::Denied);
                        }
                        for member in &members {
                            if crate::rooms::active_room_member_on_conn(tx, room_id, member)?
                                .is_none()
                            {
                                return Ok(RoomBotLaunchAdmission::Denied);
                            }
                        }
                        record.bot_id = bot_id.to_owned();
                    }
                    QueueTarget::Auto => {
                        record.bot_id = bot_id.to_owned();
                    }
                    QueueTarget::Invalid => {
                        return Ok(RoomBotLaunchAdmission::Denied);
                    }
                }
                record.state = QueueLaunchState::Unknown;
                record.updated_at = now;
                save_queue_launch_record_tx(tx, room_id, &record)?;
                Ok(RoomBotLaunchAdmission::Queued(RoomQueuedLaunchTicket {
                    queue_id: record.queue_id,
                    request_id: record.request_id,
                    chain_id: record.chain_id,
                    bot_id: record.bot_id,
                    turn_seq: record.turn_seq,
                }))
            })
        })
    }

    pub fn abort_unstarted_room_queue_launch(
        &self,
        room_id: &str,
        queue_id: &str,
        request_id: &str,
    ) -> Result<bool, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(mut record) = load_queue_launch_record(tx, room_id, queue_id)? else {
                    return Ok(false);
                };
                if record.request_id != request_id || record.state != QueueLaunchState::Unknown {
                    return Ok(false);
                }
                save_not_executed(tx, room_id, &mut record, now)?;
                Ok(true)
            })
        })
    }

    pub fn commit_room_queue_launch_dispatched(
        &self,
        room_id: &str,
        ticket: &RoomQueuedLaunchTicket,
        external_pid: Option<u32>,
    ) -> Result<QueueLaunchRecord, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let Some(mut record) = load_queue_launch_record(tx, room_id, &ticket.queue_id)?
                else {
                    return Err(DbError::NotFound {
                        code: "queue_launch_not_found",
                        message: format!("Queue launch record {} not found", ticket.queue_id),
                    });
                };
                if record.request_id != ticket.request_id {
                    return Err(DbError::Conflict {
                        code: "room_queue_request_id_mismatch",
                        message: "Queue launch requestId does not match the reserved record"
                            .to_owned(),
                    });
                }
                if record.state == QueueLaunchState::Accepted {
                    return Ok(record);
                }
                if record.state != QueueLaunchState::Unknown {
                    return Err(DbError::Conflict {
                        code: "room_queue_launch_invalid_state",
                        message: "Queue launch record is not awaiting dispatch confirmation"
                            .to_owned(),
                    });
                }
                let room = load_room_row(tx, room_id)?;
                let mut items = load_room_queue_on_conn(tx, room_id)?;
                if let Some(pos) = items.iter().position(|it| it["queueId"] == ticket.queue_id) {
                    let item = items.remove(pos);
                    let content = item["content"]
                        .as_str()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .unwrap_or("Continue the discussion.");
                    let reply_target = match queue_target(&item) {
                        QueueTarget::Bot(id) => Some(json!({ "mode": "bot", "botId": id })),
                        QueueTarget::All => Some(json!({ "mode": "all" })),
                        QueueTarget::Auto | QueueTarget::Invalid => {
                            item.get("replyTarget").filter(|v| !v.is_null()).cloned()
                        }
                    };
                    let handoff_to = (room.mode == "pipeline")
                        .then(|| {
                            item["targetBotId"]
                                .as_str()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToOwned::to_owned)
                        })
                        .flatten();
                    let msg = insert_room_message_tx(
                        tx,
                        room_id,
                        Some(&ticket.chain_id),
                        "owner",
                        "owner",
                        content,
                        now,
                        &RoomMessageMeta {
                            turn_seq: Some(ticket.turn_seq),
                            reply_target,
                            handoff_to,
                            ..RoomMessageMeta::default()
                        },
                    )?;
                    move_queue_files(tx, room_id, &ticket.queue_id, &msg)?;
                    save_room_queue_tx(tx, room_id, &items)?;
                    emit_room_message_event_tx(
                        tx,
                        room_id,
                        Some(&ticket.chain_id),
                        &room.state,
                        room.turn_seq,
                        &msg,
                    )?;
                    record.message_id = msg["messageId"].as_str().map(ToOwned::to_owned);
                }
                if let Ok(bot) = crate::read_bots::get_bot_on_conn(tx, &ticket.bot_id) {
                    let retry_scope = serde_json::to_string(&QueueAuthorityScope::from_bot(&bot))?;
                    set_room_meta_tx(tx, room_id, QUEUE_RETRY_SCOPE_KEY, Some(&retry_scope))?;
                }
                set_room_meta_tx(tx, room_id, ACTIVE_QUEUE_LAUNCH_KEY, None)?;
                set_room_meta_tx(tx, room_id, &queue_scope_key(&ticket.queue_id), None)?;
                tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [format!("room_queue_grant:{room_id}:{}", ticket.queue_id)],
                )?;
                record.state = QueueLaunchState::Accepted;
                record.external_pid = external_pid;
                record.updated_at = now;
                save_queue_launch_record_tx(tx, room_id, &record)?;
                emit_room_updated_event_tx(tx, room_id)?;
                Ok(record)
            })
        })
    }

    pub fn recheck_room_queue_launch_status(
        &self,
        room_id: &str,
        queue_id: &str,
        request_id: &str,
        check: QueueLaunchCheckResult,
    ) -> Result<QueueLaunchRecord, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let room = load_room_row(tx, room_id)?;
                let mut record = load_queue_launch_record(tx, room_id, queue_id)?
                    .or(load_queue_launch_by_request(tx, room_id, request_id)?)
                    .ok_or_else(|| DbError::NotFound {
                        code: "queue_launch_not_found",
                        message: format!("Queue launch record {queue_id} not found"),
                    })?;
                if record.queue_id != queue_id || record.request_id != request_id {
                    return Err(DbError::Conflict {
                        code: "room_queue_request_id_mismatch",
                        message:
                            "Status re-check requestId does not match the unknown launch record"
                                .to_owned(),
                    });
                }
                if record.state != QueueLaunchState::Unknown {
                    return Err(DbError::Conflict {
                        code: "room_queue_launch_not_unknown",
                        message: "Status re-check is only valid while launch state is unknown"
                            .to_owned(),
                    });
                }
                if room.state == "TURN_ACTIVE"
                    && room.active_chain_id.as_deref() == Some(record.chain_id.as_str())
                {
                    return Err(DbError::Conflict {
                        code: "room_turn_active",
                        message:
                            "Halt or recover the active turn before reconciling an unknown launch"
                                .to_owned(),
                    });
                }
                match check {
                    QueueLaunchCheckResult::StillUnknown => {
                        record.updated_at = now;
                        save_queue_launch_record_tx(tx, room_id, &record)?;
                    }
                    QueueLaunchCheckResult::ConfirmedNotExecuted => {
                        save_not_executed(tx, room_id, &mut record, now)?;
                        if load_active_queue_launch(tx, room_id)?
                            .is_some_and(|active| active.queue_id == record.queue_id)
                        {
                            set_room_meta_tx(tx, room_id, ACTIVE_QUEUE_LAUNCH_KEY, None)?;
                        }
                    }
                    QueueLaunchCheckResult::ConfirmedExecuted { external_pid } => {
                        record.state = QueueLaunchState::Accepted;
                        record.external_pid = external_pid;
                        record.updated_at = now;
                        save_queue_launch_record_tx(tx, room_id, &record)?;
                        let mut items = load_room_queue_on_conn(tx, room_id)?;
                        let before = items.len();
                        items.retain(|it| it["queueId"] != record.queue_id);
                        if items.len() != before {
                            save_room_queue_tx(tx, room_id, &items)?;
                        }
                        set_room_meta_tx(tx, room_id, &queue_scope_key(&record.queue_id), None)?;
                        tx.execute(
                            "DELETE FROM desk_flags WHERE key = ?1",
                            [format!("room_queue_grant:{room_id}:{}", record.queue_id)],
                        )?;
                        delete_queue_attachments_tx(tx, room_id, &record.queue_id)?;
                        if load_active_queue_launch(tx, room_id)?
                            .is_some_and(|active| active.queue_id == record.queue_id)
                        {
                            set_room_meta_tx(tx, room_id, ACTIVE_QUEUE_LAUNCH_KEY, None)?;
                        }
                        emit_room_updated_event_tx(tx, room_id)?;
                    }
                }
                Ok(record)
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn with_room_bot_launch<T>(
        &self,
        room_id: &str,
        chain_id: Option<&str>,
        bot_id: &str,
        permits: impl FnOnce(&Value) -> bool,
        launch: impl FnOnce(Option<&str>) -> std::io::Result<T>,
    ) -> Result<Option<T>, DbError> {
        let ticket = match self.begin_room_bot_launch(room_id, chain_id, bot_id, permits)? {
            RoomBotLaunchAdmission::Denied => return Ok(None),
            RoomBotLaunchAdmission::Direct => None,
            RoomBotLaunchAdmission::Queued(ticket) => Some(ticket),
        };
        let launched = match launch(ticket.as_ref().map(|t| t.request_id.as_str())) {
            Ok(value) => value,
            Err(err) => {
                if let Some(ticket) = ticket {
                    let _ = self.abort_unstarted_room_queue_launch(
                        room_id,
                        &ticket.queue_id,
                        &ticket.request_id,
                    );
                }
                return Err(DbError::Io(err));
            }
        };
        if let Some(ticket) = ticket {
            self.commit_room_queue_launch_dispatched(room_id, &ticket, None)?;
        }
        Ok(Some(launched))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn pop_next_p4_room_queued_item_and_open_turn(
        &self,
        room_id: &str,
    ) -> Result<Option<(Value, Value)>, DbError> {
        self.pop_room_queue_inner(room_id, |_| true)
    }

    pub fn pop_verified_room_queue(
        &self,
        room_id: &str,
        current: impl Fn(&str) -> bool,
    ) -> Result<Option<(Value, Value)>, DbError> {
        self.pop_room_queue_inner(room_id, |actor| !actor.is_empty() && current(actor))
    }

    fn pop_room_queue_inner(
        &self,
        room_id: &str,
        current: impl Fn(&str) -> bool,
    ) -> Result<Option<(Value, Value)>, DbError> {
        self.claim_queue_turn(room_id, None, current, |conn, item, record| {
            let row = load_room_row(conn, room_id)?;
            let room = serialize_room_summary(conn, &row, true)?;
            let msg = json!({
                "pendingQueueId": record.queue_id,
                "requestId": record.request_id,
                "turnSeq": record.turn_seq,
            });
            Ok((item, json!({ "room": room, "message": msg })))
        })
    }

    pub fn room_delivery(
        &self,
        room_id: &str,
        actor: &str,
        id: &str,
        current: impl Fn(&str) -> bool,
    ) -> Result<RoomDelivery, DbError> {
        self.with_conn(|conn| {
            delivery_on_conn(conn, room_id, actor, id, &|sender| {
                !sender.is_empty() && current(sender)
            })
        })
    }

    pub fn resume_delivery(
        &self,
        room_id: &str,
        actor: &str,
        id: &str,
        expected: &RoomResume,
        current: impl Fn(&str) -> bool,
    ) -> Result<QueueLaunchRecord, DbError> {
        self.claim_queue_turn(
            room_id,
            Some((actor, id, expected)),
            |sender| !sender.is_empty() && current(sender),
            |_, _, record| Ok(record),
        )?
        .ok_or_else(stale_delivery)
    }

    fn claim_queue_turn<T>(
        &self,
        room_id: &str,
        expected: Option<(&str, &str, &RoomResume)>,
        current: impl Fn(&str) -> bool,
        project: impl FnOnce(&rusqlite::Connection, Value, QueueLaunchRecord) -> Result<T, DbError>,
    ) -> Result<Option<T>, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            let popped = with_write_tx(conn, |tx| {
                if let Some((actor, id, original)) = expected {
                    let RoomDelivery::Candidate(current) = delivery_on_conn(tx, room_id, actor, id,&current)? else {
                        return Err(stale_delivery());
                    };
                    if current.as_ref() != original {
                        return Err(stale_delivery());
                    }
                    let mut record = current.record;
                    record.state = QueueLaunchState::Reserved;
                    save_queue_launch_record_tx(tx, room_id, &record)?;
                }
                let mut room = load_room_row(tx, room_id)?;
                if !matches!(room.state.as_str(), "IDLE" | "COMPLETED") {
                    return Ok(None);
                }
                let mut items = active_queue_tx(tx, room_id,&current)?;
                let Some(index) = eligible_head(tx,room_id,&items,&current)? else {
                    if expected.is_some() { return Err(stale_delivery()); }
                    return Ok(None);
                };
                let mut next_item = items.remove(index);
                if let Some((_,_,original)) = expected
                    && original.item != next_item {
                    return Err(stale_delivery());
                }
                let id = next_item["queueId"].as_str().ok_or_else(stale_delivery)?;
                let sender = crate::rooms::sender::sender_for(tx, room_id, id)?;
                if !sender.as_ref().map_or_else(
                    || current(""),
                    |source| source.may_start() && current(&source.principal),
                ) {
                    if expected.is_some() {
                        return Err(stale_delivery());
                    }
                    return Ok(None);
                }
                let chain_id = open_fresh_chain_tx(tx, &mut room, now)?;
                if let Some(source) = sender {
                    source.bind(tx, room_id, &chain_id)?;
                }
                let queue_id = next_item["queueId"]
                    .as_str()
                    .ok_or_else(|| std::io::Error::other("missing room queue id"))?
                    .to_owned();
                let existing_by_queue = load_queue_launch_record(tx, room_id, &queue_id)?;
                let item_req_id = next_item["requestId"]
                    .as_str()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned);
                let existing_by_req = match item_req_id.as_deref() {
                    Some(rid) => load_queue_launch_by_request(tx, room_id, rid)?,
                    None => None,
                };
                if let Some(blocking) = existing_by_queue
                    .as_ref()
                    .filter(|rec| rec.state != QueueLaunchState::Reserved)
                    .or_else(|| {
                        existing_by_req
                            .as_ref()
                            .filter(|rec| rec.state != QueueLaunchState::Reserved)
                    })
                {
                    let evidence = json!({
                        "queueId": queue_id,
                        "requestId": blocking.request_id,
                        "launchState": blocking.state,
                    })
                    .to_string();
                    let blocked_bot = match queue_target(&next_item) {
                        QueueTarget::Bot(id) => Some(id.to_owned()),
                        _ => Some(blocking.bot_id.clone()),
                    };
                    crate::rooms::halt_room_loop_with_evidence_tx(
                        tx,
                        &room,
                        &chain_id,
                        "room_queue_launch_uncertain",
                        blocked_bot.as_deref(),
                        Some(&evidence),
                        now,
                    )?;
                    return Ok(None);
                }
                let initial_bot_id = match queue_target(&next_item) {
                    QueueTarget::Bot(id) => {
                        let bot_id = id.to_owned();
                        let bot = crate::rooms::active_room_member_on_conn(tx, room_id, &bot_id)?;
                        let allowed = match bot {
                            Some(bot) => scope_matches(tx, room_id, &queue_id, &bot)?,
                            None => false,
                        };
                        if !allowed {
                            crate::rooms::halt_room_loop_tx(
                                tx,
                                &room,
                                &chain_id,
                                "room_target_unavailable",
                                Some(&bot_id),
                                now,
                            )?;
                            return Ok(None);
                        }
                        next_item["replyTarget"] = json!({ "mode": "bot", "botId": bot_id });
                        bot_id
                    }
                    QueueTarget::Invalid => {
                        crate::rooms::halt_room_loop_tx(
                            tx,
                            &room,
                            &chain_id,
                            "invalid_reply_target",
                            None,
                            now,
                        )?;
                        return Ok(None);
                    }
                    QueueTarget::All => {
                        let members = load_room_members(tx, room_id)?;
                        if members.is_empty() {
                            crate::rooms::halt_room_loop_tx(
                                tx,
                                &room,
                                &chain_id,
                                "room_member_unavailable",
                                None,
                                now,
                            )?;
                            return Ok(None);
                        }
                        for member in &members {
                            if crate::rooms::active_room_member_on_conn(tx, room_id, member)?
                                .is_none()
                            {
                                crate::rooms::halt_room_loop_tx(
                                    tx,
                                    &room,
                                    &chain_id,
                                    "room_member_unavailable",
                                    Some(member),
                                    now,
                                )?;
                                return Ok(None);
                            }
                        }
                        next_item["replyTarget"] = json!({ "mode": "all" });
                        members[0].clone()
                    }
                    QueueTarget::Auto => {
                        let members = load_room_members(tx, room_id)?;
                        let mut speaker = None;
                        if let Some((_, _, original)) = expected
                            && members.contains(&original.record.bot_id)
                            && crate::rooms::active_room_member_on_conn(
                                tx,
                                room_id,
                                &original.record.bot_id,
                            )?
                            .is_some()
                        {
                            speaker = Some(original.record.bot_id.clone());
                        }
                        if speaker.is_none()
                            && room.mode == "coordinator"
                            && let Some(coord) = room.coordinator_bot_id.as_deref()
                            && members.iter().any(|m| m == coord)
                            && crate::rooms::active_room_member_on_conn(tx, room_id, coord)?
                                .is_some()
                        {
                            speaker = Some(coord.to_owned());
                        }
                        if speaker.is_none() {
                            for member in &members {
                                if crate::rooms::active_room_member_on_conn(tx, room_id, member)?
                                    .is_some()
                                {
                                    speaker = Some(member.clone());
                                    break;
                                }
                            }
                        }
                        let Some(chosen) = speaker else {
                            crate::rooms::halt_room_loop_tx(
                                tx,
                                &room,
                                &chain_id,
                                "room_target_unavailable",
                                None,
                                now,
                            )?;
                            return Ok(None);
                        };
                        chosen
                    }
                };
                if expected.is_some_and(|(_, _, original)| original.record.bot_id != initial_bot_id) {
                    return Err(stale_delivery());
                }
                let request_id = existing_by_queue
                    .map(|rec| rec.request_id)
                    .or(item_req_id)
                    .unwrap_or_else(|| format!("rql_{}", new_uuid()));
                let seq = room.turn_seq + 1;
                let record = QueueLaunchRecord {
                    request_id: request_id.clone(),
                    queue_id: queue_id.clone(),
                    chain_id: chain_id.clone(),
                    bot_id: initial_bot_id.clone(),
                    turn_seq: seq,
                    state: QueueLaunchState::Reserved,
                    message_id: None,
                    external_pid: None,
                    updated_at: now,
                };
                save_queue_launch_record_tx(tx, room_id, &record)?;
                let active = serde_json::to_string(&ActiveQueueLaunch {
                    chain_id: chain_id.clone(),
                    queue_id: queue_id.clone(),
                    request_id: request_id.clone(),
                    turn_seq: seq,
                })?;
                set_room_meta_tx(tx, room_id, ACTIVE_QUEUE_LAUNCH_KEY, Some(&active))?;
                tx.execute(
                    "UPDATE p4_rooms SET state = 'TURN_ACTIVE', turn_owner = ?1, turn_seq = ?2, updated_at = ?3 WHERE room_id = ?4",
                    params![initial_bot_id, seq, now, room_id],
                )?;
                emit_room_updated_event_tx(tx, room_id)?;
                next_item["requestId"] = Value::String(request_id);
                Ok(Some((next_item, record)))
            })?;
            popped.map(|(item, record)| project(conn, item, record)).transpose()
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
