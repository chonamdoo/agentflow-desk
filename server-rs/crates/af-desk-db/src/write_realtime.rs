use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::models::EventRecord;
use crate::write::{append_event_on_conn, new_uuid, now_iso, sha256_lower_hex, with_write_tx};

/// Maximum number of per-(runner, stream_epoch) sequence digests retained in SQLite.
pub const RUNNER_DIGEST_RETENTION_WINDOW: i64 = 4096;

/// Persisted per-run event row paired with its monotonic SQLite `rowid`.
#[derive(Debug, Clone)]
pub struct BotRunEventRecord {
    pub rowid: i64,
    pub run_id: String,
    pub seq: i64,
    pub event_type: String,
    pub payload: Value,
    pub at: i64,
}

/// Snapshot of live SQLite and event-store readiness signals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealtimeReadiness {
    pub event_head_seq: i64,
    pub event_min_seq: Option<i64>,
    pub estop: bool,
}

/// Validated bot metadata extracted from a structured runner event frame.
#[derive(Debug, Clone)]
pub struct RunnerBotMeta<'a> {
    pub bot_id_raw: &'a str,
    pub binding_generation: i64,
    pub policy_epoch: i64,
}

/// Parameters for atomically validating and committing a structured runner event.
#[derive(Debug, Clone)]
pub struct RunnerStructuredEventInput<'a> {
    pub runner_id: &'a str,
    pub stream_epoch: i64,
    pub seq: i64,
    pub payload_sha256: &'a str,
    pub event_type: &'a str,
    pub raw_event: &'a Value,
    pub bot_meta: Result<RunnerBotMeta<'a>, (&'static str, Option<String>)>,
}

/// Outcome of an atomic runner structured event transaction.
#[derive(Debug, Clone)]
pub enum RunnerCommitOutcome {
    Committed {
        db_seq: i64,
        canonical_bot_id: String,
        persist_payload: Value,
    },
    Duplicate,
    PayloadConflict,
    ResumeRequired {
        last_seq: i64,
    },
    Gap {
        from_seq: i64,
        to_seq: i64,
    },
    StaleStreamEpoch {
        current_epoch: i64,
    },
    Rejected {
        code: &'static str,
        reason: Option<String>,
    },
}

pub const EVENT_BODY_OMITTED_KEY: &str = "bodyOmitted";

fn is_body_omitted(payload: &Value) -> bool {
    payload.get(EVENT_BODY_OMITTED_KEY).and_then(Value::as_bool) == Some(true)
}

fn load_items_for_hydration(
    conn: &Connection,
    keys: &[(String, String)],
) -> Result<HashMap<(String, String), Value>, DbError> {
    if keys.is_empty() || !crate::write_sessions::table_exists_on_conn(conn, "items")? {
        return Ok(HashMap::new());
    }
    let has_purge = crate::write_sessions::table_exists_on_conn(conn, "history_purge")?;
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
    if msg_ids.is_empty() || !crate::write_sessions::table_exists_on_conn(conn, "p4_room_messages")?
    {
        return Ok(HashMap::new());
    }
    let has_purge = crate::write_sessions::table_exists_on_conn(conn, "history_purge")?;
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
                let session_id = ev
                    .session_id
                    .as_deref()
                    .or_else(|| ev.payload.get("sessionId").and_then(Value::as_str))
                    .filter(|s| !s.is_empty());
                let item_id = ev
                    .payload
                    .get("itemId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty());
                if let (Some(sid), Some(iid)) = (session_id, item_id) {
                    let key = (sid.to_string(), iid.to_string());
                    if item_key_set.insert(key.clone()) {
                        item_keys.push(key);
                    }
                }
            }
            "room.message" if ev.payload.get("message").is_none() => {
                if let Some(mid) = ev
                    .payload
                    .get("messageId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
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
                let session_id = ev
                    .session_id
                    .as_deref()
                    .or_else(|| ev.payload.get("sessionId").and_then(Value::as_str))
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let item_id = ev
                    .payload
                    .get("itemId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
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
                let room_id = ev
                    .payload
                    .get("roomId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let msg_id = ev
                    .payload
                    .get("messageId")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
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

fn ensure_runner_checkpoint_schema(conn: &Connection) -> Result<(), DbError> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS runner_stream_checkpoints (
            runner_id TEXT NOT NULL,
            stream_epoch INTEGER NOT NULL,
            last_seq INTEGER NOT NULL DEFAULT 0,
            updated_at TEXT NOT NULL,
            PRIMARY KEY (runner_id, stream_epoch)
        );
        CREATE TABLE IF NOT EXISTS runner_stream_digests (
            runner_id TEXT NOT NULL,
            stream_epoch INTEGER NOT NULL,
            seq INTEGER NOT NULL,
            payload_sha256 TEXT NOT NULL,
            event_seq INTEGER NOT NULL,
            recorded_at TEXT NOT NULL,
            PRIMARY KEY (runner_id, stream_epoch, seq)
        );",
    )?;
    Ok(())
}

pub(crate) fn read_estop_flag_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(val
        .as_deref()
        .is_some_and(|v| matches!(v, "1" | "true" | "on")))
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
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO runners (id, backend, is_home, runner_id, state, version, created_at, last_seen_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?7) \
                     ON CONFLICT(id) DO UPDATE SET backend = excluded.backend, is_home = excluded.is_home, \
                     runner_id = COALESCE(excluded.runner_id, runners.runner_id), state = excluded.state, \
                     version = COALESCE(excluded.version, runners.version), last_seen_at = excluded.last_seen_at",
                    params![id, backend, i64::from(is_home), runner_id, state, version, now],
                )?;
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "runner.connected",
                    &json!({ "id": id, "runnerId": runner_id, "backend": backend, "state": state }),
                )?;
                Ok(json!({
                    "id": id,
                    "backend": backend,
                    "isHome": is_home,
                    "runnerId": runner_id,
                    "state": state,
                    "version": version,
                    "lastSeenAt": now,
                    "seq": seq
                }))
            })
        })
    }

    pub fn touch_runner_heartbeat(&self, id: &str, state: Option<&str>) -> Result<bool, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE runners SET last_seen_at = ?2, state = COALESCE(?3, state) WHERE id = ?1 OR runner_id = ?1",
                    params![id, now, state],
                )?;
                Ok(changed > 0)
            })
        })
    }

    /// Persists a runner's outbound ACK checkpoint monotonically and returns the committed seq.
    pub fn record_runner_ack(&self, runner_id: &str, last_acked_seq: i64) -> Result<i64, DbError> {
        let now = now_iso();
        let clamped = last_acked_seq.max(0);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO runner_state (runner_id, last_acked_seq, updated_at) VALUES (?1, ?2, ?3) \
                     ON CONFLICT(runner_id) DO UPDATE SET last_acked_seq = MAX(runner_state.last_acked_seq, excluded.last_acked_seq), updated_at = excluded.updated_at",
                    params![runner_id, clamped, now],
                )?;
                let persisted: i64 = tx.query_row(
                    "SELECT last_acked_seq FROM runner_state WHERE runner_id = ?1",
                    [runner_id],
                    |r| r.get(0),
                )?;
                Ok(persisted)
            })
        })
    }

    /// Returns the persisted outbound ACK checkpoint for a runner (0 if none recorded).
    pub fn get_runner_ack(&self, runner_id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            let seq: Option<i64> = conn
                .query_row(
                    "SELECT last_acked_seq FROM runner_state WHERE runner_id = ?1 LIMIT 1",
                    [runner_id],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(seq.unwrap_or(0))
        })
    }

    /// Returns the durable highest accepted inbound sequence for `(runner_id, stream_epoch)`.
    #[cfg(any(test, feature = "test-support"))]
    pub fn get_runner_stream_checkpoint(
        &self,
        runner_id: &str,
        stream_epoch: i64,
    ) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            ensure_runner_checkpoint_schema(conn)?;
            let seq: Option<i64> = conn
                .query_row(
                    "SELECT last_seq FROM runner_stream_checkpoints \
                     WHERE runner_id = ?1 AND stream_epoch = ?2 LIMIT 1",
                    params![runner_id, stream_epoch],
                    |r| r.get(0),
                )
                .optional()?;
            Ok(seq.unwrap_or(0))
        })
    }

    /// Atomically checks sequence ordering, deduplicates against durable digests, validates bot
    /// epochs/state, appends the global event, updates the checkpoint, and prunes old digests.
    pub fn commit_runner_structured_event(
        &self,
        input: RunnerStructuredEventInput<'_>,
    ) -> Result<RunnerCommitOutcome, DbError> {
        let now = now_iso();
        self.with_conn(|conn| {
            ensure_runner_checkpoint_schema(conn)?;
            with_write_tx(conn, |tx| {
                let max_epoch: Option<i64> = tx
                    .query_row(
                        "SELECT MAX(stream_epoch) FROM runner_stream_checkpoints WHERE runner_id = ?1",
                        [input.runner_id],
                        |r| r.get(0),
                    )
                    .optional()?
                    .flatten();
                if let Some(current_epoch) = max_epoch
                    && input.stream_epoch < current_epoch
                {
                    return Ok(RunnerCommitOutcome::StaleStreamEpoch { current_epoch });
                }

                let last_seq: i64 = tx
                    .query_row(
                        "SELECT last_seq FROM runner_stream_checkpoints \
                         WHERE runner_id = ?1 AND stream_epoch = ?2 LIMIT 1",
                        params![input.runner_id, input.stream_epoch],
                        |r| r.get(0),
                    )
                    .optional()?
                    .unwrap_or(0);

                if input.seq <= last_seq {
                    let existing_sha: Option<String> = tx
                        .query_row(
                            "SELECT payload_sha256 FROM runner_stream_digests \
                             WHERE runner_id = ?1 AND stream_epoch = ?2 AND seq = ?3 LIMIT 1",
                            params![input.runner_id, input.stream_epoch, input.seq],
                            |r| r.get(0),
                        )
                        .optional()?;
                    return match existing_sha {
                        Some(sha) if sha == input.payload_sha256 => {
                            Ok(RunnerCommitOutcome::Duplicate)
                        }
                        Some(_) => Ok(RunnerCommitOutcome::PayloadConflict),
                        None => Ok(RunnerCommitOutcome::ResumeRequired { last_seq }),
                    };
                }

                if input.seq > last_seq + 1 {
                    return Ok(RunnerCommitOutcome::Gap {
                        from_seq: last_seq + 1,
                        to_seq: input.seq - 1,
                    });
                }

                let meta = match input.bot_meta {
                    Ok(meta) => meta,
                    Err((code, reason)) => {
                        return Ok(RunnerCommitOutcome::Rejected { code, reason });
                    }
                };

                let bot_row: Option<(String, i64, i64, String)> = tx
                    .query_row(
                        "SELECT bot_id, binding_generation, policy_epoch, state FROM bots \
                         WHERE bot_id = ?1 OR slug = ?1 ORDER BY bot_id = ?1 DESC LIMIT 1",
                        [meta.bot_id_raw],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((canonical_bot_id, current_binding_gen, current_policy_epoch, bot_state)) =
                    bot_row
                else {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "bot_not_found",
                        reason: None,
                    });
                };

                if meta.binding_generation != current_binding_gen {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "stale_binding_generation",
                        reason: None,
                    });
                }
                if meta.policy_epoch != current_policy_epoch {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "stale_policy_epoch",
                        reason: None,
                    });
                }
                if bot_state == "estopped" {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "estop_active",
                        reason: None,
                    });
                }
                if bot_state == "archived" {
                    return Ok(RunnerCommitOutcome::Rejected {
                        code: "bot_archived",
                        reason: None,
                    });
                }

                let persist_payload = json!({
                    "runnerId": input.runner_id,
                    "streamEpoch": input.stream_epoch,
                    "seq": input.seq,
                    "botId": canonical_bot_id,
                    "bindingGeneration": meta.binding_generation,
                    "policyEpoch": meta.policy_epoch,
                    "payloadSha256": input.payload_sha256,
                    "event": input.raw_event
                });
                let db_seq =
                    append_event_on_conn(tx, None, input.event_type, &persist_payload)?;

                tx.execute(
                    "INSERT INTO runner_stream_checkpoints (runner_id, stream_epoch, last_seq, updated_at) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(runner_id, stream_epoch) DO UPDATE SET \
                     last_seq = MAX(runner_stream_checkpoints.last_seq, excluded.last_seq), \
                     updated_at = excluded.updated_at",
                    params![input.runner_id, input.stream_epoch, input.seq, now],
                )?;
                tx.execute(
                    "INSERT INTO runner_stream_digests \
                     (runner_id, stream_epoch, seq, payload_sha256, event_seq, recorded_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![
                        input.runner_id,
                        input.stream_epoch,
                        input.seq,
                        input.payload_sha256,
                        db_seq,
                        now
                    ],
                )?;
                if input.seq > RUNNER_DIGEST_RETENTION_WINDOW {
                    let prune_through = input.seq - RUNNER_DIGEST_RETENTION_WINDOW;
                    tx.execute(
                        "DELETE FROM runner_stream_digests \
                         WHERE runner_id = ?1 AND stream_epoch = ?2 AND seq <= ?3",
                        params![input.runner_id, input.stream_epoch, prune_through],
                    )?;
                }

                Ok(RunnerCommitOutcome::Committed {
                    db_seq,
                    canonical_bot_id,
                    persist_payload,
                })
            })
        })
    }

    /// Returns global events in the half-open/closed range `(after_seq, up_to_seq]`, bounded by `limit`.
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
                let mut batch = {
                    let mut stmt = conn.prepare(
                        "SELECT seq, session_id, type, payload, ts FROM events \
                         WHERE seq > ?1 AND seq <= ?2 ORDER BY seq ASC LIMIT ?3",
                    )?;
                    let rows =
                        stmt.query_map(params![scan_after, up_to_seq, remaining], |row| {
                            let raw_payload: String = row.get(3)?;
                            let mut payload = serde_json::from_str::<Value>(&raw_payload)
                                .unwrap_or_else(|_| json!({}));
                            let event_type: String = row.get(2)?;
                            if matches!(event_type.as_str(), "project.created" | "project.updated")
                            {
                                if let Some(Value::String(slug)) =
                                    payload.pointer_mut("/project/slug")
                                    && let std::borrow::Cow::Owned(alias) =
                                        crate::models::wire_slug(slug)
                                {
                                    *slug = alias;
                                }
                                if let Some(limits) = payload.pointer_mut("/project/factoryLimits")
                                {
                                    *limits =
                                        af_factory_core::filter_known_factory_limit_keys(limits);
                                }
                            }
                            Ok(EventRecord {
                                seq: row.get(0)?,
                                session_id: row.get(1)?,
                                event_type,
                                payload,
                                ts: row.get(4)?,
                            })
                        })?;
                    let mut page = Vec::new();
                    for row in rows {
                        page.push(row?);
                    }
                    page
                };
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

    /// Returns the lowest retained `events.seq` currently present in SQLite, if any.
    pub fn min_event_seq(&self) -> Result<Option<i64>, DbError> {
        self.with_conn(|conn| {
            let min_seq: Option<i64> =
                conn.query_row("SELECT MIN(seq) FROM events", [], |r| r.get(0))?;
            Ok(min_seq)
        })
    }

    /// Returns the highest monotonic `bot_stream.stream_id` for all runs belonging to `bot_id`.
    pub fn head_bot_run_event_rowid(&self, bot_id: &str) -> Result<i64, DbError> {
        self.with_conn(|conn| {
            let head: i64 = conn.query_row(
                "SELECT COALESCE(MAX(s.stream_id), 0) \
                 FROM bot_stream s \
                 INNER JOIN bot_runs r ON r.run_id = s.run_id \
                 WHERE r.bot_id = ?1",
                [bot_id],
                |r| r.get(0),
            )?;
            Ok(head)
        })
    }

    /// Returns per-run events for `bot_id` in `(after_rowid, up_to_rowid]` ordered by `VACUUM`-invariant `bot_stream.stream_id`.
    pub fn list_bot_run_events_in_range(
        &self,
        bot_id: &str,
        after_rowid: i64,
        up_to_rowid: i64,
        limit: usize,
    ) -> Result<Vec<BotRunEventRecord>, DbError> {
        if up_to_rowid <= after_rowid {
            return Ok(Vec::new());
        }
        let cap = limit.clamp(1, 2000) as i64;
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT s.stream_id, e.run_id, e.seq, e.type, e.payload_json, e.at \
                 FROM bot_stream s \
                 INNER JOIN bot_run_events e ON e.run_id = s.run_id AND e.seq = s.seq \
                 INNER JOIN bot_runs r ON r.run_id = e.run_id \
                 WHERE r.bot_id = ?1 AND s.stream_id > ?2 AND s.stream_id <= ?3 \
                 ORDER BY s.stream_id ASC LIMIT ?4",
            )?;
            let rows = stmt
                .query_map(params![bot_id, after_rowid, up_to_rowid, cap], |r| {
                    let raw: String = r.get(4)?;
                    Ok(BotRunEventRecord {
                        rowid: r.get(0)?,
                        run_id: r.get(1)?,
                        seq: r.get(2)?,
                        event_type: r.get(3)?,
                        payload: serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw)),
                        at: r.get(5)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    /// Reads live global `estop` status directly from `desk_flags`.
    pub fn is_estop_active(&self) -> Result<bool, DbError> {
        self.with_conn(read_estop_flag_on_conn)
    }

    /// Verifies live SQLite readability and core event-store tables for `/readyz`.
    pub fn check_realtime_readiness(&self) -> Result<RealtimeReadiness, DbError> {
        self.with_conn(|conn| {
            let ping: i64 = conn.query_row("SELECT 1", [], |r| r.get(0))?;
            if ping != 1 {
                return Err(DbError::InvalidInput {
                    code: "sqlite_probe_failed",
                    message: "SQLite liveness query returned unexpected value".to_string(),
                });
            }
            let (event_head_seq, event_min_seq): (i64, Option<i64>) = conn.query_row(
                "SELECT COALESCE(MAX(seq), 0), MIN(seq) FROM events",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let _: i64 = conn.query_row("SELECT COUNT(*) FROM runner_state", [], |r| r.get(0))?;
            let _: i64 = conn.query_row("SELECT COUNT(*) FROM bots", [], |r| r.get(0))?;
            let estop = read_estop_flag_on_conn(conn)?;
            Ok(RealtimeReadiness {
                event_head_seq,
                event_min_seq,
                estop,
            })
        })
    }

    pub fn issue_mcp_token(
        &self,
        raw_token: &str,
        role: &str,
        session_id: &str,
        project_id: Option<&str>,
    ) -> Result<Value, DbError> {
        let id = new_uuid();
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO mcp_tokens (id, token_hash, role, session_id, project_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                    params![id, token_hash, role, session_id, project_id, now],
                )?;
                Ok(json!({
                    "id": id,
                    "role": role,
                    "sessionId": session_id,
                    "projectId": project_id,
                    "createdAt": now
                }))
            })
        })
    }

    pub fn verify_mcp_token(&self, raw_token: &str) -> Result<Option<(String, String)>, DbError> {
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        self.with_conn(|conn| {
            let row: Option<(String, String, Option<String>)> = conn
                .query_row(
                    "SELECT role, session_id, project_id \
                     FROM mcp_tokens \
                     WHERE token_hash = ?1 AND revoked_at IS NULL \
                     LIMIT 1",
                    [&token_hash],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .optional()?;
            let Some((role, session_id, project_id)) = row else {
                return Ok(None);
            };
            if let Some(pid) = project_id.as_deref() {
                let trimmed = pid.trim();
                if trimmed.is_empty() {
                    return Ok(None);
                }
                if matches!(
                    role.as_str(),
                    "session"
                        | "session_work_items"
                        | "session_harness_report"
                        | "session_work_items_and_report"
                ) {
                    let session_project: Option<Option<String>> = conn
                        .query_row(
                            "SELECT project_id FROM sessions WHERE id = ?1 LIMIT 1",
                            [&session_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(actual_project) = session_project
                        && actual_project.as_deref() != Some(trimmed)
                    {
                        return Ok(None);
                    }
                }
            }
            Ok(Some((role, session_id)))
        })
    }

    /// Marks an issued MCP bearer token as revoked so subsequent `/mcp` calls are rejected.
    pub fn revoke_mcp_token(&self, raw_token: &str) -> Result<bool, DbError> {
        let token_hash = sha256_lower_hex(raw_token.as_bytes());
        let now = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let updated = tx.execute(
                    "UPDATE mcp_tokens SET revoked_at = ?1 WHERE token_hash = ?2 AND revoked_at IS NULL",
                    params![now, token_hash],
                )?;
                Ok(updated > 0)
            })
        })
    }

    /// Deletes all persisted per-turn `session_work_items` MCP tokens left behind by prior runs.
    pub fn revoke_all_session_work_items_tokens(&self) -> Result<usize, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let deleted = tx.execute(
                    "DELETE FROM mcp_tokens WHERE role IN ('session_work_items','session_harness_report','session_work_items_and_report')",
                    [],
                )?;
                Ok(deleted)
            })
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn list_bot_run_events_after(
        &self,
        bot_id: &str,
        after_rowid: i64,
    ) -> Result<Vec<Value>, DbError> {
        let head = self.head_bot_run_event_rowid(bot_id)?;
        let records = self.list_bot_run_events_in_range(bot_id, after_rowid, head, 500)?;
        Ok(records
            .into_iter()
            .map(|r| {
                json!({
                    "runRowId": r.rowid,
                    "runId": r.run_id,
                    "seq": r.seq,
                    "runSeq": r.seq,
                    "type": r.event_type,
                    "payload": r.payload,
                    "at": r.at
                })
            })
            .collect())
    }
}
