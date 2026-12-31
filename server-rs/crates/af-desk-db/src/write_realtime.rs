use std::collections::{HashMap, HashSet};

use af_desk_db_base::BaseDb;
pub use af_desk_db_base::write_realtime::{
    BotRunEventRecord, RUNNER_DIGEST_RETENTION_WINDOW, RealtimeReadiness, RunnerBotMeta,
    RunnerCommitOutcome, RunnerStructuredEventInput,
};
use af_desk_db_core::table_exists_on_conn;
use rusqlite::Connection;
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};
use crate::models::EventRecord;

pub const EVENT_BODY_OMITTED_KEY: &str = "bodyOmitted";

fn is_body_omitted(payload: &Value) -> bool {
    payload.get(EVENT_BODY_OMITTED_KEY).and_then(Value::as_bool) == Some(true)
}

fn event_str<'a>(ev_field: Option<&'a str>, payload: &'a Value, key: &str) -> Option<&'a str> {
    ev_field.filter(|s| !s.is_empty()).or_else(|| {
        payload
            .get(key)
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
    })
}

fn load_items_for_hydration(
    conn: &Connection,
    keys: &[(String, String)],
) -> Result<HashMap<(String, String), Value>, DbError> {
    if keys.is_empty() || !table_exists_on_conn(conn, "items")? {
        return Ok(HashMap::new());
    }
    let has_purge = table_exists_on_conn(conn, "history_purge")?;
    let keys_json = serde_json::to_string(keys)?;
    let sql = if has_purge {
        "SELECT i.session_id, i.id, i.data \
         FROM json_each(?1) req \
         JOIN items i \
           ON i.session_id = json_extract(req.value, '$[0]') \
          AND i.id = json_extract(req.value, '$[1]') \
         WHERE NOT EXISTS ( \
             SELECT 1 FROM history_purge hp \
             WHERE hp.kind = 'session' AND hp.owner_id = i.session_id \
         )"
    } else {
        "SELECT i.session_id, i.id, i.data \
         FROM json_each(?1) req \
         JOIN items i \
           ON i.session_id = json_extract(req.value, '$[0]') \
          AND i.id = json_extract(req.value, '$[1]')"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([keys_json], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    let mut out = HashMap::with_capacity(keys.len());
    for row in rows {
        let (session_id, item_id, raw_data) = row?;
        if let Ok(item_val) = serde_json::from_str::<Value>(&raw_data) {
            out.insert((session_id, item_id), item_val);
        }
    }
    Ok(out)
}

fn load_room_messages_for_hydration(
    conn: &Connection,
    msg_ids: &[String],
) -> Result<HashMap<(String, String), Value>, DbError> {
    if msg_ids.is_empty() || !table_exists_on_conn(conn, "p4_room_messages")? {
        return Ok(HashMap::new());
    }
    let has_purge = table_exists_on_conn(conn, "history_purge")?;
    let ids_json = serde_json::to_string(msg_ids)?;
    let sql = if has_purge {
        "SELECT m.msg_id, m.room_id, m.chain_id, m.origin_class, m.author_ref, m.taint, \
                m.body_text, m.body_sha256, m.envelope_xml, m.created_at, m.seq_order, m.body_ref \
         FROM p4_room_messages m \
         WHERE m.msg_id IN (SELECT value FROM json_each(?1)) \
           AND NOT EXISTS ( \
               SELECT 1 FROM history_purge hp \
               WHERE hp.kind = 'room' AND hp.owner_id = m.room_id \
           )"
    } else {
        "SELECT m.msg_id, m.room_id, m.chain_id, m.origin_class, m.author_ref, m.taint, \
                m.body_text, m.body_sha256, m.envelope_xml, m.created_at, m.seq_order, m.body_ref \
         FROM p4_room_messages m \
         WHERE m.msg_id IN (SELECT value FROM json_each(?1))"
    };
    let mut stmt = conn.prepare(sql)?;
    let rows = stmt.query_map([ids_json], |row| {
        let msg_id: String = row.get(0)?;
        let room_id: String = row.get(1)?;
        let msg = crate::rooms::map_room_message_row(row)?;
        Ok((room_id, msg_id, msg))
    })?;
    let mut out = HashMap::with_capacity(msg_ids.len());
    for row in rows {
        let (room_id, msg_id, msg) = row?;
        out.insert((room_id, msg_id), msg);
    }
    Ok(out)
}

pub fn hydrate_event_payloads_on_conn(
    conn: &Connection,
    events: &mut [EventRecord],
) -> Result<Vec<bool>, DbError> {
    let mut item_key_set: HashSet<(String, String)> = HashSet::new();
    let mut item_keys: Vec<(String, String)> = Vec::new();
    let mut room_msg_id_set: HashSet<String> = HashSet::new();
    let mut room_msg_ids: Vec<String> = Vec::new();

    for ev in events.iter() {
        if !is_body_omitted(&ev.payload) {
            continue;
        }
        match ev.event_type.as_str() {
            "agent.item.completed" if ev.payload.get("item").is_none() => {
                let session_id = event_str(ev.session_id.as_deref(), &ev.payload, "sessionId");
                let item_id = event_str(None, &ev.payload, "itemId");
                if let (Some(sid), Some(iid)) = (session_id, item_id) {
                    let key = (sid.to_string(), iid.to_string());
                    if item_key_set.insert(key.clone()) {
                        item_keys.push(key);
                    }
                }
            }
            "room.message" if ev.payload.get("message").is_none() => {
                if let Some(mid) = event_str(None, &ev.payload, "messageId")
                    && room_msg_id_set.insert(mid.to_string())
                {
                    room_msg_ids.push(mid.to_string());
                }
            }
            _ => {}
        }
    }

    let items_by_key = load_items_for_hydration(conn, &item_keys)?;
    let room_msgs_by_key = load_room_messages_for_hydration(conn, &room_msg_ids)?;

    let mut keep = Vec::with_capacity(events.len());
    for ev in events.iter_mut() {
        if !is_body_omitted(&ev.payload) {
            keep.push(true);
            continue;
        }
        match ev.event_type.as_str() {
            "agent.item.completed" if ev.payload.get("item").is_none() => {
                let session_id = event_str(ev.session_id.as_deref(), &ev.payload, "sessionId")
                    .map(ToString::to_string);
                let item_id = event_str(None, &ev.payload, "itemId").map(ToString::to_string);
                let hydrated = match (session_id, item_id) {
                    (Some(sid), Some(iid)) => items_by_key.get(&(sid, iid)).cloned(),
                    _ => None,
                };
                if let (Some(item_val), Some(obj)) = (hydrated, ev.payload.as_object_mut()) {
                    obj.remove(EVENT_BODY_OMITTED_KEY);
                    obj.remove("itemId");
                    obj.insert("item".to_string(), item_val);
                    keep.push(true);
                } else {
                    keep.push(false);
                }
            }
            "room.message" if ev.payload.get("message").is_none() => {
                let room_id = event_str(None, &ev.payload, "roomId").map(ToString::to_string);
                let msg_id = event_str(None, &ev.payload, "messageId").map(ToString::to_string);
                let hydrated = match (room_id, msg_id) {
                    (Some(rid), Some(mid)) => room_msgs_by_key.get(&(rid, mid)).cloned(),
                    _ => None,
                };
                if let (Some(msg_val), Some(obj)) = (hydrated, ev.payload.as_object_mut()) {
                    obj.remove(EVENT_BODY_OMITTED_KEY);
                    obj.remove("messageId");
                    obj.insert("message".to_string(), msg_val);
                    keep.push(true);
                } else {
                    keep.push(false);
                }
            }
            _ => keep.push(true),
        }
    }
    Ok(keep)
}

impl DeskDb {
    pub fn upsert_runner(
        &self,
        id: &str,
        backend: &str,
        is_home: bool,
        runner_id: Option<&str>,
        state: &str,
        version: Option<&str>,
    ) -> Result<Value, DbError> {
        BaseDb(&self.handle).upsert_runner(id, backend, is_home, runner_id, state, version)
    }

    pub fn touch_runner_heartbeat(&self, id: &str, state: Option<&str>) -> Result<bool, DbError> {
        BaseDb(&self.handle).touch_runner_heartbeat(id, state)
    }

    pub fn record_runner_ack(&self, runner_id: &str, last_acked_seq: i64) -> Result<i64, DbError> {
        BaseDb(&self.handle).record_runner_ack(runner_id, last_acked_seq)
    }

    pub fn get_runner_ack(&self, runner_id: &str) -> Result<i64, DbError> {
        BaseDb(&self.handle).get_runner_ack(runner_id)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn get_runner_stream_checkpoint(
        &self,
        runner_id: &str,
        stream_epoch: i64,
    ) -> Result<i64, DbError> {
        BaseDb(&self.handle).get_runner_stream_checkpoint(runner_id, stream_epoch)
    }

    pub fn commit_runner_structured_event(
        &self,
        input: RunnerStructuredEventInput<'_>,
    ) -> Result<RunnerCommitOutcome, DbError> {
        BaseDb(&self.handle).commit_runner_structured_event(input)
    }

    pub fn list_events_in_range(
        &self,
        after_seq: i64,
        up_to_seq: i64,
        limit: usize,
    ) -> Result<Vec<EventRecord>, DbError> {
        if up_to_seq <= after_seq {
            return Ok(Vec::new());
        }
        let cap = limit.clamp(1, 2000);
        self.with_conn(|conn| {
            let mut out = Vec::new();
            let mut scan_after = after_seq;
            while out.len() < cap && scan_after < up_to_seq {
                let remaining = (cap - out.len()) as i64;
                let mut batch = af_desk_db_base::write_realtime::list_events_page_on_conn(
                    conn, scan_after, up_to_seq, remaining,
                )?;
                let fetched = batch.len();
                let Some(last_seq) = batch.last().map(|ev| ev.seq) else {
                    break;
                };
                scan_after = last_seq;
                let keep = hydrate_event_payloads_on_conn(conn, &mut batch)?;
                for (ev, retained) in batch.into_iter().zip(keep) {
                    if retained {
                        out.push(ev);
                    }
                }
                if (fetched as i64) < remaining {
                    break;
                }
            }
            Ok(out)
        })
    }

    pub fn min_event_seq(&self) -> Result<Option<i64>, DbError> {
        BaseDb(&self.handle).min_event_seq()
    }

    pub fn head_bot_run_event_rowid(&self, bot_id: &str) -> Result<i64, DbError> {
        BaseDb(&self.handle).head_bot_run_event_rowid(bot_id)
    }

    pub fn list_bot_run_events_in_range(
        &self,
        bot_id: &str,
        after_rowid: i64,
        up_to_rowid: i64,
        limit: usize,
    ) -> Result<Vec<BotRunEventRecord>, DbError> {
        BaseDb(&self.handle).list_bot_run_events_in_range(bot_id, after_rowid, up_to_rowid, limit)
    }

    pub fn is_estop_active(&self) -> Result<bool, DbError> {
        BaseDb(&self.handle).is_estop_active()
    }

    pub fn check_realtime_readiness(&self) -> Result<RealtimeReadiness, DbError> {
        BaseDb(&self.handle).check_realtime_readiness()
    }

    pub fn issue_mcp_token(
        &self,
        raw_token: &str,
        role: &str,
        session_id: &str,
        project_id: Option<&str>,
    ) -> Result<Value, DbError> {
        BaseDb(&self.handle).issue_mcp_token(raw_token, role, session_id, project_id)
    }

    pub fn issue_mcp_token_if_turn_active(
        &self,
        raw_token: &str,
        role: &str,
        session_id: &str,
        project_id: Option<&str>,
        turn_id: &str,
    ) -> Result<Option<Value>, DbError> {
        BaseDb(&self.handle)
            .issue_mcp_token_if_turn_active(raw_token, role, session_id, project_id, turn_id)
    }

    pub fn verify_mcp_token(&self, raw_token: &str) -> Result<Option<(String, String)>, DbError> {
        BaseDb(&self.handle).verify_mcp_token(raw_token)
    }

    pub fn revoke_mcp_token(&self, raw_token: &str) -> Result<bool, DbError> {
        BaseDb(&self.handle).revoke_mcp_token(raw_token)
    }

    pub fn revoke_all_session_work_items_tokens(&self) -> Result<usize, DbError> {
        BaseDb(&self.handle).revoke_all_session_work_items_tokens()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_bot_run_events_after(
        &self,
        bot_id: &str,
        after_rowid: i64,
    ) -> Result<Vec<Value>, DbError> {
        BaseDb(&self.handle).list_bot_run_events_after(bot_id, after_rowid)
    }
}
