use std::collections::BTreeMap;

use rusqlite::{Connection, OptionalExtension, Row, params};
use serde_json::{Value, json};

use crate::BotsDb;
use crate::bot_policy::GENERAL_APPROVAL_TTL_SEC;
use crate::read_bots::get_bot_on_conn;
use crate::write_bots::{
    append_bot_run_event_on_conn, ensure_bot_not_archived, ensure_estop_epoch_unchanged_on_conn,
    inspect_text_clean,
};
use af_desk_db_core::DbError;
use af_desk_db_core::{
    append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx,
};

const GENUI_MAX_OPEN_BLOCKS_PER_BOT: i64 = 50;

#[derive(Debug, Clone)]
pub struct BotGenUiSubmitRecord {
    pub block_id: String,
    pub bot_id: String,
    pub approval_id: String,
    pub run_id: String,
    pub payload_sha256: String,
    pub policy_epoch: i64,
    pub expires_at: i64,
    pub values: Value,
}

#[derive(Debug, Clone)]
pub struct BotGenUiDeliveryRecord {
    pub bot_id: String,
    pub block_id: String,
    pub run_id: String,
    pub conversation_id: Option<String>,
    pub approval_id: String,
    pub title: String,
    pub values: Value,
}

struct StoredGenUiRow {
    block_id: String,
    raw_json: String,
    status: String,
    run_id: Option<String>,
    conversation_id: Option<String>,
    submitted_values_json: Option<String>,
    approval_id: Option<String>,
    delivered_at: Option<i64>,
}

const GENUI_COLS: &str = "block_id, block_json, status, run_id, conversation_id, submitted_values_json, approval_id, delivered_at";

fn conflict(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::Conflict {
        code,
        message: msg.into(),
    }
}

fn not_found(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::NotFound {
        code,
        message: msg.into(),
    }
}

fn invalid_input(code: &'static str, msg: impl Into<String>) -> DbError {
    DbError::InvalidInput {
        code,
        message: msg.into(),
    }
}

fn canonical_bot_id(conn: &Connection, bot_id: &str) -> Result<String, DbError> {
    let bot = get_bot_on_conn(conn, bot_id)?;
    Ok(non_empty_prop(&bot, "botId").unwrap_or_else(|| bot_id.to_string()))
}

fn map_genui_row_at(r: &Row<'_>, off: usize) -> rusqlite::Result<StoredGenUiRow> {
    Ok(StoredGenUiRow {
        block_id: r.get(off)?,
        raw_json: r.get(off + 1)?,
        status: r.get(off + 2)?,
        run_id: r.get(off + 3)?,
        conversation_id: r.get(off + 4)?,
        submitted_values_json: r.get(off + 5)?,
        approval_id: r.get(off + 6)?,
        delivered_at: r.get(off + 7)?,
    })
}

fn map_genui_row(r: &Row<'_>) -> rusqlite::Result<StoredGenUiRow> {
    map_genui_row_at(r, 0)
}

fn resolve_bot_id_or_fallback(conn: &Connection, bot_id: &str) -> Result<String, DbError> {
    match get_bot_on_conn(conn, bot_id) {
        Ok(bot) => Ok(bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string()),
        Err(DbError::NotFound { .. }) => Ok(bot_id.to_string()),
        Err(err) => Err(err),
    }
}

fn non_empty_prop(val: &Value, key: &str) -> Option<String> {
    val.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn ensure_not_estopped_conn(conn: &Connection) -> Result<(), DbError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    if raw
        .as_deref()
        .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "on"))
    {
        return Err(conflict(
            "estop_active",
            "Operation blocked while estop is active",
        ));
    }
    Ok(())
}

pub fn compute_genui_submission_sha256(
    bot_id: &str,
    block_id: &str,
    run_id: &str,
    values: &Value,
) -> Result<String, DbError> {
    let sorted = sort_json_keys(values);
    let canonical = serde_json::to_vec(&json!(["genui_submit", block_id, bot_id, run_id, sorted]))?;
    Ok(sha256_lower_hex(&canonical))
}

fn sort_json_keys(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let ordered: BTreeMap<String, Value> = map
                .iter()
                .map(|(k, v)| (k.clone(), sort_json_keys(v)))
                .collect();
            Value::Object(ordered.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(sort_json_keys).collect()),
        other => other.clone(),
    }
}

fn hydrate_stored_row(bot_id: &str, row: &StoredGenUiRow) -> Result<Value, DbError> {
    let mut block: Value = serde_json::from_str(&row.raw_json)?;
    if let Some(obj) = block.as_object_mut() {
        obj.insert("blockId".to_string(), json!(row.block_id));
        obj.insert("botId".to_string(), json!(bot_id));
        obj.insert("status".to_string(), json!(row.status));
        for (k, opt) in [
            ("runId", row.run_id.as_deref()),
            ("conversationId", row.conversation_id.as_deref()),
            ("approvalId", row.approval_id.as_deref()),
        ] {
            if let Some(v) = opt.filter(|s| !s.is_empty()) {
                obj.insert(k.to_string(), json!(v));
            }
        }
        if let Some(raw_vals) = row.submitted_values_json.as_deref()
            && let Ok(parsed_vals) = serde_json::from_str::<Value>(raw_vals)
        {
            obj.insert("submittedValues".to_string(), parsed_vals);
        }
        if let Some(ts) = row.delivered_at {
            obj.insert("deliveredAt".to_string(), Value::from(ts));
        }
    }
    Ok(block)
}

fn load_block_row(
    conn: &Connection,
    bot_id: &str,
    block_id: &str,
) -> Result<Option<(Value, StoredGenUiRow)>, DbError> {
    let sql = format!(
        "SELECT {GENUI_COLS} FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2 LIMIT 1"
    );
    let row = conn
        .query_row(&sql, params![bot_id, block_id], map_genui_row)
        .optional()?;
    let Some(stored) = row else {
        return Ok(None);
    };
    let hydrated = hydrate_stored_row(bot_id, &stored)?;
    Ok(Some((hydrated, stored)))
}

impl BotsDb<'_> {
    pub fn create_bot_genui_block(&self, bot_id: &str, block: &Value) -> Result<Value, DbError> {
        self.create_bot_genui_block_inner(bot_id, block, None)
    }

    pub fn create_bot_genui_block_with_estop_epoch(
        &self,
        bot_id: &str,
        block: &Value,
        expected_estop_epoch: i64,
    ) -> Result<Value, DbError> {
        self.create_bot_genui_block_inner(bot_id, block, Some(expected_estop_epoch))
    }

    fn create_bot_genui_block_inner(
        &self,
        bot_id: &str,
        block: &Value,
        expected_estop_epoch: Option<i64>,
    ) -> Result<Value, DbError> {
        if !block.is_object() {
            return Err(invalid_input(
                "invalid_genui_block",
                "GenUI block must be a JSON object",
            ));
        }
        let block_id = non_empty_prop(block, "blockId").unwrap_or_else(new_uuid);
        if block_id.contains('/') || block_id.contains("..") {
            return Err(invalid_input(
                "invalid_block_id",
                "blockId contains invalid characters",
            ));
        }
        inspect_text_clean(&block_id)?;
        let kind = non_empty_prop(block, "kind").unwrap_or_else(|| "form".to_string());
        let run_id = non_empty_prop(block, "runId");
        let conversation_id = non_empty_prop(block, "conversationId");
        let requested_status = non_empty_prop(block, "status")
            .filter(|s| {
                matches!(
                    s.as_str(),
                    "open" | "dismissed" | "closed" | "expired" | "cancelled"
                )
            })
            .unwrap_or_else(|| "open".to_string());

        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if let Some(expected) = expected_estop_epoch {
                    ensure_estop_epoch_unchanged_on_conn(tx, expected)?;
                }
                let bot = get_bot_on_conn(tx, bot_id)?;
                let canonical_bot_id =
                    non_empty_prop(&bot, "botId").unwrap_or_else(|| bot_id.to_string());
                ensure_bot_not_archived(&bot, &canonical_bot_id)?;
                let existing_status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2 LIMIT 1",
                        params![canonical_bot_id, block_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                match existing_status.as_deref() {
                    Some("submitted" | "submitting") => {
                        return Err(conflict(
                            "block_already_submitted",
                            "GenUI block already submitted",
                        ));
                    }
                    Some(status) if status != "open" => {
                        return Err(conflict(
                            "block_already_settled",
                            "GenUI block is already settled",
                        ));
                    }
                    _ => {}
                }
                let mut stored_block = block.clone();
                if let Some(obj) = stored_block.as_object_mut() {
                    obj.remove("approvalId");
                    obj.remove("submittedValues");
                    obj.remove("deliveredAt");
                    obj.insert("blockId".to_string(), Value::String(block_id.clone()));
                    obj.insert("botId".to_string(), Value::String(canonical_bot_id.clone()));
                    obj.insert("status".to_string(), Value::String(requested_status.clone()));
                }
                let block_json = serde_json::to_string(&stored_block)?;
                tx.execute(
                    "INSERT INTO bot_genui_blocks \
                     (bot_id, block_id, run_id, conversation_id, kind, block_json, status, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?8) \
                     ON CONFLICT(bot_id, block_id) DO UPDATE SET \
                       run_id = excluded.run_id, conversation_id = excluded.conversation_id, \
                       kind = excluded.kind, block_json = excluded.block_json, \
                       status = excluded.status, updated_at = excluded.updated_at",
                    params![
                        canonical_bot_id, block_id, run_id, conversation_id, kind,
                        block_json, requested_status, now
                    ],
                )?;
                tx.execute(
                    "DELETE FROM bot_genui_blocks \
                     WHERE bot_id = ?1 AND status = 'open' AND block_id NOT IN ( \
                       SELECT block_id FROM bot_genui_blocks \
                        WHERE bot_id = ?1 AND status = 'open' \
                        ORDER BY created_at DESC, rowid DESC LIMIT ?2 \
                     )",
                    params![canonical_bot_id, GENUI_MAX_OPEN_BLOCKS_PER_BOT],
                )?;
                if let Some(conv) = conversation_id.as_deref()
                    && (self.deps.tombstone_if_purging)(tx, conv)?
                {
                    let raw: Option<String> = tx
                        .query_row(
                            "SELECT block_json FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2",
                            params![canonical_bot_id, block_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if let Some(raw) = raw {
                        stored_block = serde_json::from_str(&raw)?;
                    }
                }
                Ok(stored_block)
            })
        })
    }

    pub fn get_bot_genui_block(
        &self,
        bot_id: &str,
        block_id: &str,
    ) -> Result<Option<Value>, DbError> {
        self.with_conn(|conn| {
            let resolved_bot_id = resolve_bot_id_or_fallback(conn, bot_id)?;
            Ok(load_block_row(conn, &resolved_bot_id, block_id)?.map(|(b, _)| b))
        })
    }

    pub fn list_bot_genui_blocks(&self, bot_id: &str) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let resolved_bot_id = resolve_bot_id_or_fallback(conn, bot_id)?;
            let sql = format!(
                "SELECT {GENUI_COLS} FROM bot_genui_blocks WHERE bot_id = ?1 ORDER BY created_at ASC, rowid ASC"
            );
            let mut stmt = conn.prepare(&sql)?;
            let rows = stmt.query_map([&resolved_bot_id], map_genui_row)?;
            let mut out = Vec::new();
            for row in rows {
                let stored = row?;
                if let Ok(hydrated) = hydrate_stored_row(&resolved_bot_id, &stored) {
                    out.push(hydrated);
                }
            }
            Ok(out)
        })
    }

    pub fn update_open_bot_genui_block_with<F>(
        &self,
        bot_id: &str,
        block_id: &str,
        f: F,
    ) -> Result<Value, DbError>
    where
        F: FnOnce(&mut Value) -> bool,
    {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let resolved_bot_id = resolve_bot_id_or_fallback(tx, bot_id)?;
                let Some((mut block, stored)) = load_block_row(tx, &resolved_bot_id, block_id)?
                else {
                    return Err(not_found("block_not_found", "GenUI block not found"));
                };
                if stored.status != "open" {
                    return Err(conflict(
                        "block_already_submitted",
                        "GenUI block already submitted",
                    ));
                }
                if f(&mut block) {
                    let block_json = serde_json::to_string(&block)?;
                    tx.execute(
                        "UPDATE bot_genui_blocks SET block_json = ?1, updated_at = ?2 \
                         WHERE bot_id = ?3 AND block_id = ?4 AND status = 'open'",
                        params![block_json, now, resolved_bot_id, block_id],
                    )?;
                    if let Some(conv) = stored.conversation_id.as_deref()
                        && (self.deps.tombstone_if_purging)(tx, conv)?
                    {
                        let raw: Option<String> = tx
                            .query_row(
                                "SELECT block_json FROM bot_genui_blocks WHERE bot_id = ?1 AND block_id = ?2",
                                params![resolved_bot_id, block_id],
                                |r| r.get(0),
                            )
                            .optional()?;
                        if let Some(raw) = raw {
                            block = serde_json::from_str(&raw)?;
                        }
                    }
                }
                Ok(block)
            })
        })
    }

    pub fn submit_bot_genui_block(
        &self,
        bot_id: &str,
        block_id: &str,
        values: &Value,
        actor: &str,
    ) -> Result<BotGenUiSubmitRecord, DbError> {
        if !values.is_object() {
            return Err(invalid_input(
                "invalid_genui_submit",
                "Expected { values: { ... } }",
            ));
        }
        let values_json = serde_json::to_string(values)?;
        let now = now_millis();
        let approval_id = new_uuid();
        let expires_at = now + (GENERAL_APPROVAL_TTL_SEC as i64) * 1000;
        let actor_label = Some(actor.trim())
            .filter(|s| !s.is_empty())
            .unwrap_or("local-human");
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_conn(tx)?;
                let canonical_bot_id = canonical_bot_id(tx, bot_id)?;
                let (live_state, policy_epoch): (String, i64) = tx
                    .query_row(
                        "SELECT state, policy_epoch FROM bots WHERE bot_id = ?1 LIMIT 1",
                        [&canonical_bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or_else(|| not_found("bot_not_found", format!("Bot {canonical_bot_id} not found")))?;
                if live_state != "active" {
                    return Err(conflict(
                        "bot_not_active",
                        format!("Bot {canonical_bot_id} is not active (state={live_state})"),
                    ));
                }

                let Some((_, stored)) = load_block_row(tx, &canonical_bot_id, block_id)? else {
                    return Err(not_found("block_not_found", "GenUI block not found"));
                };
                if stored.status != "open" {
                    return Err(conflict("block_already_submitted", "GenUI block already submitted"));
                }

                let run_id = match stored.run_id.filter(|s| !s.trim().is_empty()) {
                    Some(rid) => {
                        let owner: Option<String> = tx
                            .query_row(
                                "SELECT bot_id FROM bot_runs WHERE run_id = ?1 LIMIT 1",
                                [&rid],
                                |r| r.get(0),
                            )
                            .optional()?;
                        match owner {
                            Some(ob) if ob != canonical_bot_id => {
                                return Err(conflict(
                                    "run_bot_mismatch",
                                    "Run does not belong to requested bot",
                                ));
                            }
                            Some(_) => rid,
                            None => {
                                insert_genui_run_on_conn(tx, &rid, &canonical_bot_id, policy_epoch, now)?
                            }
                        }
                    }
                    None => {
                        insert_genui_run_on_conn(tx, &new_uuid(), &canonical_bot_id, policy_epoch, now)?
                    }
                };

                let payload_sha256 =
                    compute_genui_submission_sha256(&canonical_bot_id, block_id, &run_id, values)?;
                let action_id = format!("genui:{block_id}");
                tx.execute(
                    "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
                     reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at, channel) \
                     VALUES (?1, ?2, ?3, ?4, 'write_external', 0, 1, ?5, ?6, 'pending', ?7, ?8, 'desktop')",
                    params![
                        approval_id, canonical_bot_id, run_id, action_id, payload_sha256,
                        policy_epoch, now, expires_at
                    ],
                )?;
                tx.execute(
                    "UPDATE bot_runs SET state = 'WAITING_APPROVAL', updated_at = ?2 WHERE run_id = ?1",
                    params![run_id, now],
                )?;

                let changed = tx.execute(
            "UPDATE bot_genui_blocks \
             SET status = 'submitted', submitted_values_json = ?1, approval_id = ?2, run_id = ?3, updated_at = ?4 \
             WHERE bot_id = ?5 AND block_id = ?6 AND status = 'open'",
            params![values_json, approval_id, run_id, now, canonical_bot_id, block_id],
        )?;
        if changed != 1 {
            return Err(conflict("block_already_submitted", "GenUI block already submitted"));
        }

        append_event_on_conn(
            tx,
            None,
            "bot.approval.created",
            &json!({
                "approvalId": approval_id, "botId": canonical_bot_id,
                "runId": run_id, "actionId": action_id, "actor": actor_label
            }),
        )?;
        append_bot_run_event_on_conn(
            tx,
            &run_id,
            "bot.genui_submitted",
            &json!({
                "blockId": block_id, "approvalId": approval_id, "payloadSha256": payload_sha256,
            }),
            Some(now),
        )?;

        Ok(BotGenUiSubmitRecord {
            block_id: block_id.to_string(),
            bot_id: canonical_bot_id,
            approval_id,
            run_id,
            payload_sha256,
            policy_epoch,
            expires_at,
            values: values.clone(),
        })
            })
        })
    }

    pub fn consume_genui_submission_for_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<Option<BotGenUiDeliveryRecord>, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let sql = format!(
                    "SELECT bot_id, {GENUI_COLS} FROM bot_genui_blocks WHERE approval_id = ?1 LIMIT 1"
                );
                let row = tx
                    .query_row(&sql, [approval_id], |r| {
                        Ok((r.get::<_, String>(0)?, map_genui_row_at(r, 1)?))
                    })
                    .optional()?;
                let Some((row_bot_id, stored)) = row else {
                    return Ok(None);
                };
                if !bot_id.is_empty() && row_bot_id != bot_id {
                    let resolved = resolve_bot_id_or_fallback(tx, bot_id).ok();
                    if resolved.as_deref() != Some(row_bot_id.as_str()) {
                        return Err(conflict(
                            "approval_bot_mismatch",
                            "GenUI approval does not belong to requested bot",
                        ));
                    }
                }
                if stored.delivered_at.is_some() {
                    return Ok(None);
                }
                let Some(run_id) = stored.run_id.filter(|s| !s.trim().is_empty()) else {
                    return Err(conflict("genui_missing_run", "GenUI block has no runId"));
                };
                let Some(sub_json) = stored.submitted_values_json else {
                    return Err(conflict("genui_missing_values", "GenUI block has no submitted values"));
                };
                let values: Value = serde_json::from_str(&sub_json)?;
                let approval_row: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT status, payload_sha256, action_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [approval_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((apr_status, apr_sha, apr_action_id)) = approval_row else {
                    return Err(not_found(
                        "approval_not_found",
                        format!("Approval {approval_id} not found"),
                    ));
                };
                if apr_status != "consumed" && apr_status != "approved" {
                    return Err(conflict(
                        "approval_not_consumed",
                        format!("Approval {approval_id} status is {apr_status}"),
                    ));
                }
                let block_id = stored.block_id;
                if apr_action_id != format!("genui:{block_id}") {
                    return Err(conflict(
                        "genui_action_mismatch",
                        "Approval actionId does not match GenUI block",
                    ));
                }
                let expected_sha =
                    compute_genui_submission_sha256(&row_bot_id, &block_id, &run_id, &values)?;
                if expected_sha != apr_sha {
                    return Err(conflict("genui_payload_hash_mismatch", "GenUI submitted values digest mismatches approval"));
                }

                if apr_status == "approved" {
                    let marked_consumed = tx.execute(
                        "UPDATE bot_approvals SET status = 'consumed', consumed_at = COALESCE(consumed_at, ?1) \
                         WHERE approval_id = ?2 AND status = 'approved' AND consumed_at IS NULL",
                        params![now, approval_id],
                    )?;
                    if marked_consumed != 1 {
                        return Ok(None);
                    }
                    let _ = tx.execute(
                        "UPDATE bot_runs SET state = 'RUNNING', updated_at = ?2 WHERE run_id = ?1 AND state = 'WAITING_APPROVAL'",
                        params![run_id, now],
                    );
                }

                let updated = tx.execute(
                    "UPDATE bot_genui_blocks SET delivered_at = ?1, updated_at = ?1 \
                     WHERE bot_id = ?2 AND block_id = ?3 AND approval_id = ?4 AND delivered_at IS NULL",
                    params![now, row_bot_id, block_id, approval_id],
                )?;
                if updated != 1 {
                    return Ok(None);
                }

                let parsed_block: Value = serde_json::from_str(&stored.raw_json).unwrap_or_else(|_| json!({}));
                let title = non_empty_prop(&parsed_block, "title").unwrap_or_default();
                let event_payload = json!({
                    "approvalId": approval_id, "blockId": block_id, "title": title,
                    "payloadSha256": expected_sha, "valuesCount": values.as_object().map_or(0, |m| m.len()),
                });
                append_bot_run_event_on_conn(tx, &run_id, "bot.genui_submission", &event_payload, Some(now))?;
                Ok(Some(BotGenUiDeliveryRecord {
                    bot_id: row_bot_id,
                    block_id,
                    run_id,
                    conversation_id: stored.conversation_id,
                    approval_id: approval_id.to_string(),
                    title,
                    values,
                }))
            })
        })
    }

    pub fn mark_genui_submission_cancelled_for_approval(
        &self,
        bot_id: &str,
        approval_id: &str,
    ) -> Result<bool, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = if bot_id.trim().is_empty() {
                    tx.execute(
                        "UPDATE bot_genui_blocks SET status = 'cancelled', updated_at = ?1 \
                         WHERE approval_id = ?2 AND status = 'submitted' AND delivered_at IS NULL",
                        params![now, approval_id],
                    )?
                } else {
                    let resolved_bot_id = resolve_bot_id_or_fallback(tx, bot_id)?;
                    tx.execute(
                        "UPDATE bot_genui_blocks SET status = 'cancelled', updated_at = ?1 \
                         WHERE bot_id = ?2 AND approval_id = ?3 AND status = 'submitted' AND delivered_at IS NULL",
                        params![now, resolved_bot_id, approval_id],
                    )?
                };
                Ok(changed > 0)
            })
        })
    }
}

fn insert_genui_run_on_conn(
    tx: &Connection,
    run_id: &str,
    bot_id: &str,
    policy_epoch: i64,
    now: i64,
) -> Result<String, DbError> {
    let chain_id = new_uuid();
    let step_id = new_uuid();
    tx.execute(
        "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, routine_id, root_principal, taint, \
         authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
         VALUES (?1, ?2, 'custom', ?3, NULL, 'owner', 0, 1, ?4, 'WAITING_APPROVAL', 100000, ?5, ?5)",
        params![run_id, bot_id, chain_id, policy_epoch, now],
    )?;
    tx.execute(
        "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state, started_at) \
         VALUES (?1, ?2, 1, 'llm_turn', 'write_external', 1, 'gated', ?3)",
        params![step_id, run_id, now],
    )?;
    let event_payload = json!({
        "runId": run_id, "botId": bot_id, "stepId": step_id, "state": "WAITING_APPROVAL"
    });
    append_bot_run_event_on_conn(tx, run_id, "bot.run.started", &event_payload, Some(now))?;
    append_event_on_conn(tx, None, "bot.run.created", &event_payload)?;
    Ok(run_id.to_string())
}
