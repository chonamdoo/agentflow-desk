use super::{RoomBotTurnCommit, RoomTurnNext, load_room_members};
use crate::migrate::{DbError, DeskDb};
use crate::write::{new_uuid, sha256_lower_hex};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

pub(super) fn register(
    tx: &Connection,
    room: &str,
    chain: &str,
    origin: &str,
    target: Option<&Value>,
) -> Result<(), DbError> {
    if tx.execute(
        "UPDATE p4_room_reply_chains SET request_count=request_count+1
         WHERE room_id=?1 AND chain_id=?2 AND NOT invalidated",
        params![room, chain],
    )? == 0
    {
        return Ok(());
    }
    tx.execute(
        "INSERT INTO p4_room_reply_origins(room_id,chain_id,origin_message_id) VALUES(?1,?2,?3)",
        params![room, chain, origin],
    )?;
    let targets = match target.and_then(|v| v["mode"].as_str()).map(str::trim) {
        Some("all") => load_room_members(tx, room)?,
        Some("bot") => target
            .and_then(|v| v["botId"].as_str())
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(ToOwned::to_owned)
            .into_iter()
            .collect(),
        _ => return Ok(()),
    };
    freeze(tx, room, chain, origin, &targets, false)
}

fn freeze(
    tx: &Connection,
    room: &str,
    chain: &str,
    origin: &str,
    targets: &[String],
    running: bool,
) -> Result<(), DbError> {
    let mut seen = std::collections::HashSet::new();
    let targets: Vec<_> = targets
        .iter()
        .map(|s| s.trim())
        .filter(|id| !id.is_empty() && seen.insert(*id))
        .collect();
    if targets.is_empty() || tx.execute(
        "UPDATE p4_room_reply_origins SET recipient_count=json_array_length(?4), recipients=?4
         WHERE room_id=?1 AND chain_id=?2 AND origin_message_id=?3 AND recipient_count IS NULL
         AND EXISTS (SELECT 1 FROM p4_room_reply_chains WHERE chain_id=?2 AND room_id=?1 AND NOT invalidated AND NOT completed)
         AND (NOT ?5 OR EXISTS (SELECT 1 FROM p4_rooms WHERE room_id=?1 AND active_chain_id=?2
             AND state IN ('TURN_ACTIVE','ROUTING')))",
        params![room, chain, origin, serde_json::to_string(&targets)?,running],
    )? == 0 {
        return Ok(());
    }
    for recipient in targets {
        tx.execute(
            "INSERT INTO p4_room_reply_pairs(room_id,chain_id,origin_message_id,recipient_id)
             VALUES(?1,?2,?3,?4)",
            params![room, chain, origin, recipient],
        )?;
    }
    Ok(())
}

#[derive(Clone)]
pub struct ReplyAttempt {
    room: String,
    chain: String,
    source: String,
    recipient: String,
    generation: String,
    targets: Vec<String>,
}

impl ReplyAttempt {
    pub fn new(room: &str, chain: &str, source: &str, recipient: &str, targets: &[String]) -> Self {
        Self {
            room: room.to_owned(),
            chain: chain.to_owned(),
            source: source.to_owned(),
            recipient: recipient.to_owned(),
            generation: new_uuid(),
            targets: targets.to_vec(),
        }
    }

    fn origin(&self, tx: &Connection) -> Result<String, DbError> {
        if let Some(record) =
            crate::room_summary::load_queue_launch_record(tx, &self.room, &self.source)?
            && record.chain_id == self.chain
            && record.queue_id == self.source
            && let Some(id) = record.message_id
        {
            return Ok(id);
        }
        Ok(self.source.clone())
    }

    fn update(&self, db: &DeskDb, started: bool) -> Result<(), DbError> {
        db.with_write_tx(|tx| {
            let origin = self.origin(tx)?;
            freeze(tx, &self.room, &self.chain, &origin, &self.targets, true)?;
            let binding=params![self.room,self.chain,origin,self.recipient,self.generation];
            if started {
                tx.execute(
                    "UPDATE p4_room_reply_pairs SET execution_generation=?5, assigned_generation=?5
                     WHERE room_id=?1 AND chain_id=?2 AND origin_message_id=?3 AND recipient_id=?4
                     AND (assigned_generation=?5 OR (assigned_generation IS NULL AND ?6!=?3))
                     AND reply_message_id IS NULL AND outcome='pending' AND EXISTS (
                       SELECT 1 FROM p4_rooms r JOIN p4_room_reply_chains c ON c.chain_id=r.active_chain_id
                       WHERE r.room_id=?1 AND r.active_chain_id=?2 AND NOT c.invalidated
                       AND r.state IN ('TURN_ACTIVE','ROUTING'))",
                    params![self.room, self.chain, origin, self.recipient, self.generation, self.source],
                )?;
            } else {
                tx.execute(
                    "UPDATE p4_room_reply_pairs SET assigned_generation=?5
                     WHERE room_id=?1 AND chain_id=?2 AND origin_message_id=?3 AND recipient_id=?4
                     AND reply_message_id IS NULL AND outcome='pending' AND EXISTS (
                       SELECT 1 FROM p4_rooms r JOIN p4_room_reply_chains c ON c.chain_id=r.active_chain_id
                       WHERE r.room_id=?1 AND r.active_chain_id=?2 AND NOT c.invalidated
                       AND r.state IN ('TURN_ACTIVE','ROUTING'))",
                    binding,
                )?;
            }
            Ok(())
        })
    }

    pub fn prepare(&self, db: &DeskDb) -> Result<(), DbError> {
        self.update(db, false)
    }

    pub fn started(&self, db: &DeskDb) -> Result<(), DbError> {
        self.update(db, true)
    }

    pub(super) fn finish(
        &self,
        tx: &Connection,
        chain: &str,
        input: &RoomBotTurnCommit,
        msg: &Value,
        has_answer: bool,
    ) -> Result<(), DbError> {
        if self.room != input.room_id
            || self.chain != chain
            || self.recipient != input.bot_id
            || input.expected_chain_id.as_deref() != Some(chain)
        {
            return Ok(());
        }
        let origin = self.origin(tx)?;
        if let RoomTurnNext::NextBot {
            bot_id,
            record_handoff: true,
            ..
        } = &input.next
        {
            tx.execute(
                "UPDATE p4_room_reply_pairs SET handoff_hop=(
                   SELECT h.hop FROM p4_room_handoffs h JOIN p4_room_chains c USING(chain_id,hop)
                   WHERE h.chain_id=?2 AND h.from_bot=?4 AND h.to_bot=?6)
                 WHERE room_id=?1 AND chain_id=?2 AND origin_message_id=?3
                 AND recipient_id=?4 AND assigned_generation=?5 AND execution_generation=?5 AND handoff_hop IS NULL
                 AND EXISTS(SELECT 1 FROM p4_room_reply_chains WHERE room_id=?1 AND chain_id=?2 AND NOT invalidated)",
                params![self.room,chain,origin,self.recipient,self.generation,bot_id],
            )?;
        }
        if let RoomTurnNext::Skipped {
            outcome,
            retry_after,
            ..
        } = &input.next
        {
            let resolved_at = crate::write::now_millis();
            tx.execute(
                "UPDATE p4_room_reply_pairs
                 SET outcome=?6, resolved_at=?7, retry_after=?8, outcome_generation=?5
                 WHERE room_id=?1 AND chain_id=?2 AND origin_message_id=?3 AND recipient_id=?4
                 AND assigned_generation=?5 AND reply_message_id IS NULL
                 AND outcome='pending'
                 AND EXISTS(SELECT 1 FROM p4_room_reply_chains WHERE room_id=?1 AND chain_id=?2 AND NOT invalidated)",
                params![
                    self.room,
                    chain,
                    origin,
                    self.recipient,
                    self.generation,
                    outcome,
                    resolved_at,
                    retry_after
                ],
            )?;
            return Ok(());
        }
        if has_answer
            && input.status == "done"
            && !input.content.trim().is_empty()
            && let Some(id) = msg["messageId"].as_str()
        {
            let digest = proof(
                &self.room,
                chain,
                &origin,
                &self.recipient,
                &self.generation,
                id,
            )?;
            let resolved_at = crate::write::now_millis();
            tx.execute(
                "UPDATE p4_room_reply_pairs SET reply_message_id=?6,reply_digest=?7,outcome='answered',resolved_at=?8,outcome_generation=?5
                 WHERE room_id=?1 AND chain_id=?2 AND origin_message_id=?3 AND recipient_id=?4
                 AND assigned_generation=?5 AND execution_generation=?5 AND reply_message_id IS NULL
                 AND outcome='pending'
                 AND EXISTS(SELECT 1 FROM p4_room_reply_chains WHERE room_id=?1 AND chain_id=?2 AND NOT invalidated)
                 AND EXISTS(SELECT 1 FROM p4_room_messages WHERE room_id=?1 AND chain_id=?2
                            AND msg_id=?6 AND origin_class='bot' AND author_ref=?4)
                 AND NOT EXISTS(SELECT 1 FROM p4_room_reply_pairs WHERE room_id=?1 AND reply_message_id=?6)",
                params![self.room,chain,origin,self.recipient,self.generation,id,digest,resolved_at],
            )?;
        }
        Ok(())
    }
}

fn proof(
    room: &str,
    chain: &str,
    origin: &str,
    bot: &str,
    generation: &str,
    id: &str,
) -> Result<String, DbError> {
    Ok(sha256_lower_hex(&serde_json::to_vec(&(
        room, chain, origin, bot, generation, id,
    ))?))
}

fn is_terminal_non_reply_outcome(outcome: &str) -> bool {
    matches!(
        outcome,
        "skipped_quota"
            | "skipped_subscription"
            | "skipped_auth"
            | "skipped_revoked"
            | "skipped_cli_missing"
            | "failed"
            | "blocked_dependency"
    )
}

fn progress(conn: &Connection, room: &str, chain: &str) -> Result<Option<Value>, DbError> {
    let check = conn.query_row(
        "SELECT s.completed,s.request_count FROM p4_room_reply_chains s
         JOIN p4_rooms r ON r.room_id=s.room_id
         JOIN p4_room_chains c ON c.chain_id=s.chain_id AND c.room_id=s.room_id
         WHERE s.room_id=?1 AND s.chain_id=?2 AND NOT s.invalidated AND s.request_count>0
           AND NOT EXISTS (SELECT 1 FROM p4_room_reply_requests WHERE room_id=?1 AND chain_id=?2)
           AND s.request_count=(SELECT COUNT(*) FROM p4_room_reply_origins WHERE room_id=?1 AND chain_id=?2)
           AND (NOT s.completed OR (c.status='closed' AND (r.active_chain_id IS NOT s.chain_id OR r.state='COMPLETED')))",
        params![room, chain], |row| Ok((row.get::<_, bool>(0)?, row.get::<_, i64>(1)?)),
    ).optional()?;
    let Some((chain_completed, expected)) = check else {
        return Ok(None);
    };
    let mut complete = chain_completed;
    let mut all_settled = true;
    let mut answered_count = 0usize;
    let mut skipped_count = 0usize;
    let mut origins = conn.prepare(
        "SELECT o.origin_message_id,o.recipient_count,o.recipients FROM p4_room_reply_origins o
         JOIN p4_room_messages m ON m.msg_id=o.origin_message_id AND m.room_id=o.room_id
           AND m.chain_id=o.chain_id AND m.origin_class='owner'
         WHERE o.room_id=?1 AND o.chain_id=?2 ORDER BY m.seq_order",
    )?;
    let mut records = origins.query(params![room, chain])?;
    let mut pairs=conn.prepare(
        "SELECT p.recipient_id,p.execution_generation,p.handoff_hop,p.reply_message_id,p.reply_digest,
            m.msg_id IS NOT NULL AND p.assigned_generation IS p.execution_generation,h.hop IS NOT NULL,
            p.outcome,p.retry_after,p.resolved_at,
            p.outcome_generation IS NOT NULL AND p.outcome_generation IS p.assigned_generation
         FROM p4_room_reply_pairs p
         LEFT JOIN p4_room_messages m ON m.msg_id=p.reply_message_id AND m.room_id=p.room_id
            AND m.chain_id=p.chain_id AND m.origin_class='bot' AND m.author_ref=p.recipient_id
            AND trim(m.body_text)<>'' AND CASE WHEN json_valid(m.envelope_xml)
              THEN json_extract(m.envelope_xml,'$.status')='done' ELSE 0 END
         LEFT JOIN p4_room_handoffs h ON h.chain_id=p.chain_id AND h.hop=p.handoff_hop AND h.from_bot=p.recipient_id
         WHERE p.room_id=?1 AND p.chain_id=?2 AND p.origin_message_id=?3 ORDER BY p.recipient_id")?;
    let mut count = 0;
    let mut all = Vec::new();
    while let Some(row) = records.next()? {
        count += 1;
        let origin: String = row.get(0)?;
        let (Some(size), Some(encoded)) = (
            row.get::<_, Option<i64>>(1)?,
            row.get::<_, Option<String>>(2)?,
        ) else {
            return Ok(None);
        };
        let Ok(mut targets) = serde_json::from_str::<Vec<String>>(&encoded) else {
            return Ok(None);
        };
        if targets.is_empty() || usize::try_from(size).ok() != Some(targets.len()) {
            return Ok(None);
        }
        targets.sort();
        let mut evidence = pairs.query(params![room, chain, origin])?;
        for recipient in targets {
            let Some(pair) = evidence.next()? else {
                return Ok(None);
            };
            let generation: Option<String> = pair.get(1)?;
            let handed = pair.get::<_, Option<i64>>(2)?.is_some();
            let reply: Option<String> = pair.get(3)?;
            let digest: Option<String> = pair.get(4)?;
            let stored_outcome: String = pair.get(7)?;
            let retry_after: Option<String> = pair.get(8)?;
            let resolved_at: Option<i64> = pair.get(9)?;
            let outcome_gen_valid: bool = pair.get(10)?;
            if pair.get::<_, String>(0)? != recipient
                || recipient.trim().is_empty()
                || (handed && !pair.get::<_, bool>(6)?)
                || resolved_at.is_some_and(|ts| ts < 0)
            {
                return Ok(None);
            }
            let effective_outcome = if let Some(id) = reply.as_deref() {
                let Some(token) = generation.as_deref() else {
                    return Ok(None);
                };
                if !pair.get::<_, bool>(5)?
                    || digest != Some(proof(room, chain, &origin, &recipient, token, id)?)
                    || (stored_outcome != "pending" && stored_outcome != "answered")
                    || (stored_outcome == "answered" && !outcome_gen_valid)
                {
                    return Ok(None);
                }
                answered_count += 1;
                "answered"
            } else {
                if digest.is_some() || stored_outcome == "answered" {
                    return Ok(None);
                }
                complete = false;
                if is_terminal_non_reply_outcome(&stored_outcome) {
                    if !outcome_gen_valid || !resolved_at.is_some_and(|ts| ts >= 0) {
                        return Ok(None);
                    }
                    skipped_count += 1;
                } else {
                    all_settled = false;
                }
                stored_outcome.as_str()
            };
            let mut item = json!({
                "originMessageId": origin,
                "recipientId": recipient,
                "outcome": effective_outcome,
                "executed": generation.is_some(),
                "handedOff": handed,
                "replyMessageId": reply,
            });
            if let Some(ref ra) = retry_after {
                item["retryAfter"] = json!(ra);
            }
            if let Some(ts) = resolved_at {
                item["resolvedAt"] = json!(ts);
            }
            all.push(item);
        }
        if evidence.next()?.is_some() {
            return Ok(None);
        }
    }
    if count != expected || all.is_empty() {
        return Ok(None);
    }
    let settled = chain_completed && all_settled;
    let result = if complete {
        "complete"
    } else if !settled {
        "pending"
    } else if answered_count > 0 {
        "partial"
    } else {
        "unavailable"
    };
    Ok(Some(json!({
        "chainId": chain,
        "complete": complete,
        "settled": settled,
        "result": result,
        "answeredCount": answered_count,
        "skippedCount": skipped_count,
        "pairs": all,
    })))
}

pub(super) fn attach(
    conn: &Connection,
    room: &str,
    active: Option<&str>,
    detail: &mut Value,
) -> Result<(), DbError> {
    let chain = match active {
        Some(id) => Some(id.to_string()),
        None => conn
            .query_row(
                "SELECT chain_id FROM p4_room_chains WHERE room_id=?1 AND status!='open'
             ORDER BY created_at DESC,rowid DESC LIMIT 1",
                [room],
                |r| r.get::<_, String>(0),
            )
            .optional()?,
    };
    if let Some(chain) = chain
        && let Some(value) = progress(conn, room, &chain)?
    {
        detail["replyProgress"] = value;
    }
    Ok(())
}

impl DeskDb {
    pub fn room_reply_progress(&self, room: &str, chain: &str) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| {
            let tx = conn.unchecked_transaction()?;
            let visible: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM p4_room_chains JOIN p4_rooms USING(room_id)
                 WHERE room_id=?1 AND chain_id=?2 AND NOT EXISTS
                 (SELECT 1 FROM history_purge WHERE kind='room' AND owner_id=?1))",
                params![room, chain],
                |r| r.get(0),
            )?;
            if !visible {
                return Ok(None);
            }
            let mut value = json!({"chainId":chain});
            if let Some(result) = progress(&tx, room, chain)? {
                value["replyProgress"] = result;
            }
            tx.commit()?;
            Ok(Some(value))
        })
    }
}
