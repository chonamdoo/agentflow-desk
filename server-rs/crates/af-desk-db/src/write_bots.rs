use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, new_uuid, now_millis, sha256_lower_hex, with_write_tx};

fn valid_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn ensure_sha256(val: Option<&str>, seed: &str) -> String {
    match val {
        Some(s) if valid_hex(s, 64) => s.to_string(),
        _ => sha256_lower_hex(seed.as_bytes()),
    }
}

fn is_estop_on_conn(conn: &Connection) -> Result<bool, DbError> {
    let val: Option<String> = conn
        .query_row(
            "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
            [],
            |r| r.get(0),
        )
        .optional()?;
    Ok(matches!(
        val.as_deref(),
        Some("1") | Some("true") | Some("on")
    ))
}

fn ensure_not_estopped_on_conn(conn: &Connection) -> Result<(), DbError> {
    if is_estop_on_conn(conn)? {
        return Err(DbError::Forbidden {
            code: "estop_active",
            message: "Desk emergency stop is active".to_string(),
        });
    }
    Ok(())
}

pub struct ConsumeBotApprovalInput<'a> {
    pub bot_id: &'a str,
    pub approval_id: &'a str,
    pub decision: &'a str,
    pub run_id: Option<&'a str>,
    pub step_id: Option<&'a str>,
    pub expected_payload_sha256: Option<&'a str>,
    pub expected_policy_epoch: Option<i64>,
    pub channel: Option<&'a str>,
    pub actor: &'a str,
}

impl DeskDb {
    pub fn get_estop(&self) -> Result<(bool, i64), DbError> {
        self.with_conn(|conn| {
            let row: Option<(String, i64)> = conn
                .query_row(
                    "SELECT value, updated_at FROM desk_flags WHERE key = 'estop' LIMIT 1",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            match row {
                Some((v, ts)) => Ok((matches!(v.as_str(), "1" | "true" | "on"), ts)),
                None => Ok((false, 0)),
            }
        })
    }

    pub fn set_estop(&self, enabled: bool) -> Result<Value, DbError> {
        let now = now_millis();
        let val = if enabled { "true" } else { "false" };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', ?1, ?2) \
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                    params![val, now],
                )?;
                if enabled {
                    let _ = tx.execute(
                        "UPDATE bots SET state = 'estopped', updated_at = ?1 WHERE state = 'active'",
                        [now],
                    );
                    let _ = tx.execute(
                        "UPDATE bot_runs SET state = 'ESTOPPED', updated_at = ?1, finished_at = COALESCE(finished_at, ?1) \
                         WHERE state IN ('QUEUED','PRECHECK','RUNNING','WAITING_APPROVAL','WAITING_HUMAN_WALL','WAITING_DELEGATION')",
                        [now],
                    );
                } else {
                    let _ = tx.execute(
                        "UPDATE bots SET state = 'active', updated_at = ?1 WHERE state = 'estopped'",
                        [now],
                    );
                }
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "bots.estop.updated",
                    &json!({ "estop": enabled, "active": enabled }),
                )?;
                Ok(json!({ "ok": true, "estop": enabled, "active": enabled, "updatedAt": now, "seq": seq }))
            })
        })
    }

    pub fn list_bots(&self) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, \
                 exec_tier, binding_id, policy_epoch, state, parent_bot_id, expires_at, \
                 created_at, updated_at, exec_host_id, origin_template_id, avatar_seed \
                 FROM bots ORDER BY created_at DESC",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    Ok(json!({
                        "botId": r.get::<_, String>(0)?,
                        "slug": r.get::<_, String>(1)?,
                        "displayName": r.get::<_, String>(2)?,
                        "kind": r.get::<_, String>(3)?,
                        "role": r.get::<_, String>(4)?,
                        "soulSha256": r.get::<_, String>(5)?,
                        "autonomyLevel": r.get::<_, i64>(6)?,
                        "execTier": r.get::<_, i64>(7)?,
                        "bindingId": r.get::<_, Option<String>>(8)?,
                        "policyEpoch": r.get::<_, i64>(9)?,
                        "state": r.get::<_, String>(10)?,
                        "parentBotId": r.get::<_, Option<String>>(11)?,
                        "expiresAt": r.get::<_, Option<i64>>(12)?,
                        "createdAt": r.get::<_, i64>(13)?,
                        "updatedAt": r.get::<_, i64>(14)?,
                        "execHostId": r.get::<_, Option<String>>(15)?,
                        "originTemplateId": r.get::<_, Option<String>>(16)?,
                        "avatarSeed": r.get::<_, Option<String>>(17)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_bot(&self, bot_id: &str) -> Result<Value, DbError> {
        let bid = bot_id.to_string();
        self.with_conn(|conn| {
            let row = conn
                .query_row(
                    "SELECT bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, \
                     exec_tier, binding_id, policy_epoch, state, parent_bot_id, expires_at, \
                     created_at, updated_at, exec_host_id, origin_template_id, avatar_seed \
                     FROM bots WHERE bot_id = ?1 OR slug = ?1 LIMIT 1",
                    [&bid],
                    |r| {
                        Ok(json!({
                            "botId": r.get::<_, String>(0)?,
                            "slug": r.get::<_, String>(1)?,
                            "displayName": r.get::<_, String>(2)?,
                            "kind": r.get::<_, String>(3)?,
                            "role": r.get::<_, String>(4)?,
                            "soulSha256": r.get::<_, String>(5)?,
                            "autonomyLevel": r.get::<_, i64>(6)?,
                            "execTier": r.get::<_, i64>(7)?,
                            "bindingId": r.get::<_, Option<String>>(8)?,
                            "policyEpoch": r.get::<_, i64>(9)?,
                            "state": r.get::<_, String>(10)?,
                            "parentBotId": r.get::<_, Option<String>>(11)?,
                            "expiresAt": r.get::<_, Option<i64>>(12)?,
                            "createdAt": r.get::<_, i64>(13)?,
                            "updatedAt": r.get::<_, i64>(14)?,
                            "execHostId": r.get::<_, Option<String>>(15)?,
                            "originTemplateId": r.get::<_, Option<String>>(16)?,
                            "avatarSeed": r.get::<_, Option<String>>(17)?
                        }))
                    },
                )
                .optional()?;
            row.ok_or_else(|| DbError::NotFound {
                code: "bot_not_found",
                message: format!("Bot {bid} not found"),
            })
        })
    }

    pub fn create_bot(&self, input: &Value) -> Result<Value, DbError> {
        let bot_id = input
            .get("botId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let display_name = input
            .get("displayName")
            .or_else(|| input.get("name"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("Bot")
            .to_string();
        let slug = input
            .get("slug")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("bot-{}", bot_id.chars().take(8).collect::<String>()));
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| matches!(*k, "primary" | "specialist" | "ephemeral"))
            .unwrap_or("specialist")
            .to_string();
        let role = input
            .get("role")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("assistant")
            .to_string();
        let soul_sha = ensure_sha256(
            input.get("soulSha256").and_then(Value::as_str),
            &format!("{bot_id}:{display_name}:{role}"),
        );
        let autonomy_level = input
            .get("autonomyLevel")
            .and_then(Value::as_i64)
            .unwrap_or(0)
            .clamp(0, 3);
        let exec_tier = input
            .get("execTier")
            .and_then(Value::as_i64)
            .filter(|v| *v == 1 || *v == 2)
            .unwrap_or(1);
        let binding_id = input
            .get("bindingId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let parent_bot_id = input
            .get("parentBotId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let expires_at = input.get("expiresAt").and_then(Value::as_i64);
        if kind == "ephemeral" && (parent_bot_id.is_none() || expires_at.is_none()) {
            return Err(DbError::InvalidInput {
                code: "invalid_bot",
                message: "Ephemeral bot requires parentBotId and expiresAt".to_string(),
            });
        }
        let now = now_millis();
        let bid = bot_id.clone();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, \
                     autonomy_level, exec_tier, binding_id, policy_epoch, state, parent_bot_id, \
                     expires_at, created_at, updated_at, origin_template_id, avatar_seed) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, 1, 'active', ?10, ?11, ?12, ?12, ?13, ?14)",
                    params![
                        bid,
                        slug,
                        display_name,
                        kind,
                        role,
                        soul_sha,
                        autonomy_level,
                        exec_tier,
                        binding_id,
                        parent_bot_id,
                        expires_at,
                        now,
                        input.get("originTemplateId").and_then(Value::as_str),
                        input.get("avatarSeed").and_then(Value::as_str)
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.created",
                    &json!({ "botId": bid, "slug": slug }),
                )?;
                Ok(())
            })
        })?;
        self.get_bot(&bot_id)
    }

    pub fn update_bot(&self, bot_id: &str, patch: &Value) -> Result<Value, DbError> {
        let current = self.get_bot(bot_id)?;
        let bid = current
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let display_name = patch
            .get("displayName")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                current
                    .get("displayName")
                    .and_then(Value::as_str)
                    .unwrap_or("Bot")
                    .to_string()
            });
        let role = patch
            .get("role")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                current
                    .get("role")
                    .and_then(Value::as_str)
                    .unwrap_or("assistant")
                    .to_string()
            });
        let state = patch
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| matches!(*s, "active" | "paused" | "estopped" | "archived"))
            .unwrap_or_else(|| {
                current
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("active")
            })
            .to_string();
        let autonomy_level = patch
            .get("autonomyLevel")
            .and_then(Value::as_i64)
            .unwrap_or_else(|| {
                current
                    .get("autonomyLevel")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            })
            .clamp(0, 3);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "UPDATE bots SET display_name = ?2, role = ?3, state = ?4, \
                     autonomy_level = ?5, policy_epoch = policy_epoch + 1, updated_at = ?6 \
                     WHERE bot_id = ?1",
                    params![bid, display_name, role, state, autonomy_level, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.updated",
                    &json!({ "botId": bid, "state": state }),
                )?;
                Ok(())
            })
        })?;
        self.get_bot(&bid)
    }

    pub fn archive_bot(&self, bot_id: &str) -> Result<Value, DbError> {
        self.update_bot(bot_id, &json!({ "state": "archived" }))
    }

    pub fn create_bot_run(&self, bot_id: &str, input: &Value) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
        if bot_state == "estopped" {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: format!("Bot {bid} is estopped"),
            });
        }
        if bot_state == "archived" {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid} is archived"),
            });
        }
        let domain = input
            .get("domain")
            .and_then(Value::as_str)
            .filter(|d| {
                matches!(
                    *d,
                    "research"
                        | "browser_ops"
                        | "studio"
                        | "inbox"
                        | "calendar"
                        | "finance"
                        | "crm"
                        | "hardware"
                        | "custom"
                )
            })
            .unwrap_or("custom")
            .to_string();
        let run_id = input
            .get("runId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let chain_id = new_uuid();
        let policy_epoch = bot.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1);
        let token_budget = input
            .get("tokenBudget")
            .and_then(Value::as_i64)
            .filter(|v| *v > 0)
            .unwrap_or(100_000);
        let initial_state = input
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("RUNNING")
            .to_string();
        let prompt = input
            .get("prompt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let now = now_millis();
        let step_id = new_uuid();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
                     authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, 'owner', 0, 1, ?5, ?6, ?7, ?8, ?8)",
                    params![run_id, bid, domain, chain_id, policy_epoch, initial_state, token_budget, now],
                )?;
                tx.execute(
                    "INSERT INTO bot_run_steps (step_id, run_id, seq, kind, action_class, side_effect, state, started_at) \
                     VALUES (?1, ?2, 1, 'llm_turn', 'write_external', 1, 'gated', ?3)",
                    params![step_id, run_id, now],
                )?;
                let event_payload = json!({ "runId": run_id, "botId": bid, "stepId": step_id, "state": initial_state });
                let payload_str = serde_json::to_string(&event_payload)?;
                let prev = "0000000000000000000000000000000000000000000000000000000000000000";
                let sha = sha256_lower_hex(payload_str.as_bytes());
                tx.execute(
                    "INSERT INTO bot_run_events (run_id, seq, type, payload_json, prev_sha256, sha256, at) \
                     VALUES (?1, 1, 'run.started', ?2, ?3, ?4, ?5)",
                    params![run_id, payload_str, prev, sha, now],
                )?;
                append_event_on_conn(tx, None, "bot.run.created", &event_payload)?;
                Ok(json!({
                    "runId": run_id,
                    "botId": bid,
                    "stepId": step_id,
                    "domain": domain,
                    "state": initial_state,
                    "prompt": prompt,
                    "policyEpoch": policy_epoch,
                    "createdAt": now,
                    "updatedAt": now
                }))
            })
        })
    }

    pub fn create_bot_approval(
        &self,
        bot_id: &str,
        run_id: &str,
        step_or_action_id: &str,
        action_class: &str,
        channel: Option<&str>,
    ) -> Result<Value, DbError> {
        if channel.is_some_and(|ch| ch.eq_ignore_ascii_case("email")) {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Email approval channel is forbidden".to_string(),
            });
        }
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let policy_epoch = bot.get("policyEpoch").and_then(Value::as_i64).unwrap_or(1);
        let approval_id = new_uuid();
        let payload_sha =
            sha256_lower_hex(format!("{bid}:{run_id}:{step_or_action_id}").as_bytes());
        let now = now_millis();
        let expires_at = now + 3_600_000;
        let cls = match action_class {
            "read_local"
            | "read_remote_verified"
            | "read_remote"
            | "draft_local"
            | "write_scoped"
            | "write_external"
            | "send"
            | "financial"
            | "destructive"
            | "bot_contact"
            | "credential_fill"
            | "af_delegate"
            | "deliverable_signoff"
            | "resume_run" => action_class,
            _ => "write_external",
        };
        let aid = approval_id.clone();
        let rid = run_id.to_string();
        let act_id = step_or_action_id.to_string();
        let ch = channel.map(ToString::to_string);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, \
                     reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at, channel) \
                     VALUES (?1, ?2, ?3, ?4, ?5, 0, 1, ?6, ?7, 'pending', ?8, ?9, ?10)",
                    params![aid, bid, rid, act_id, cls, payload_sha, policy_epoch, now, expires_at, ch],
                )?;
                let _ = tx.execute(
                    "UPDATE bot_runs SET state = 'WAITING_APPROVAL', updated_at = ?2 WHERE run_id = ?1",
                    params![rid, now],
                );
                append_event_on_conn(
                    tx,
                    None,
                    "bot.approval.created",
                    &json!({ "approvalId": aid, "botId": bid, "runId": rid, "actionId": act_id }),
                )?;
                Ok(json!({
                    "approvalId": aid,
                    "botId": bid,
                    "runId": rid,
                    "actionId": act_id,
                    "actionClass": cls,
                    "payloadSha256": payload_sha,
                    "policyEpoch": policy_epoch,
                    "status": "pending",
                    "expiresAt": expires_at
                }))
            })
        })
    }

    pub fn consume_bot_approval_cas(
        &self,
        input: ConsumeBotApprovalInput<'_>,
    ) -> Result<Value, DbError> {
        if input
            .channel
            .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
        {
            return Err(DbError::Forbidden {
                code: "email_approval_channel_forbidden",
                message: "Approvals over email channel are forbidden".to_string(),
            });
        }
        let aid = input.approval_id.to_string();
        let bid_input = input.bot_id.to_string();
        let dec = input.decision.to_string();
        let rid = input.run_id.map(ToString::to_string);
        let sid = input.step_id.map(ToString::to_string);
        let exp_sha = input.expected_payload_sha256.map(ToString::to_string);
        let exp_epoch = input.expected_policy_epoch;
        let act_by = input.actor.to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let existing: Option<(String, String, String, String, Option<String>)> = tx
                    .query_row(
                        "SELECT bot_id, run_id, action_id, status, channel FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                        [&aid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()?;
                let Some((row_bot_id, row_run_id, row_action_id, row_status, row_channel)) = existing
                else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: format!("Approval {aid} not found"),
                    });
                };
                if row_channel
                    .as_deref()
                    .is_some_and(|c| c.eq_ignore_ascii_case("email"))
                {
                    return Err(DbError::Forbidden {
                        code: "email_approval_channel_forbidden",
                        message: "Approvals over email channel are forbidden".to_string(),
                    });
                }
                if !bid_input.is_empty() && row_bot_id != bid_input {
                    return Err(DbError::Conflict {
                        code: "approval_bot_mismatch",
                        message: "Approval does not belong to requested bot".to_string(),
                    });
                }
                if dec == "deny" {
                    let changed = tx.execute(
                        "UPDATE bot_approvals SET status = 'denied', approved_by = ?2 \
                         WHERE approval_id = ?1 AND status = 'pending' \
                         AND (?3 IS NULL OR payload_sha256 = ?3) \
                         AND (?4 IS NULL OR policy_epoch = ?4)",
                        params![aid, act_by, exp_sha, exp_epoch],
                    )?;
                    if changed != 1 {
                        return Err(DbError::Conflict {
                            code: "approval_already_consumed",
                            message: format!("Approval {aid} already decided or mismatched (status={row_status})"),
                        });
                    }
                    let _ = tx.execute(
                        "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 WHERE run_id = ?1",
                        params![row_run_id, now],
                    );
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.approval.denied",
                        &json!({ "approvalId": aid, "botId": row_bot_id, "runId": row_run_id }),
                    )?;
                    return Ok(json!({
                        "ok": true,
                        "approvalId": aid,
                        "botId": row_bot_id,
                        "runId": row_run_id,
                        "actionId": row_action_id,
                        "status": "denied"
                    }));
                }

                let changed = tx.execute(
                    "UPDATE bot_approvals \
                     SET status = 'consumed', approved_at = COALESCE(approved_at, ?1), consumed_at = ?1, approved_by = ?2 \
                     WHERE approval_id = ?3 AND status IN ('pending', 'approved') \
                     AND expires_at > ?1 \
                     AND (?4 IS NULL OR run_id = ?4) \
                     AND (?5 IS NULL OR action_id = ?5) \
                     AND (?6 IS NULL OR payload_sha256 = ?6) \
                     AND (?7 IS NULL OR policy_epoch = ?7)",
                    params![now, act_by, aid, rid, sid, exp_sha, exp_epoch],
                )?;
                if changed != 1 {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed_or_mismatched",
                        message: format!(
                            "Approval {aid} cannot be consumed (status={row_status})"
                        ),
                    });
                }
                let _ = tx.execute(
                    "UPDATE bot_runs SET state = 'RUNNING', updated_at = ?2 WHERE run_id = ?1 AND state = 'WAITING_APPROVAL'",
                    params![row_run_id, now],
                );
                let seq = append_event_on_conn(
                    tx,
                    None,
                    "bot.approval.consumed",
                    &json!({
                        "approvalId": aid,
                        "botId": row_bot_id,
                        "runId": row_run_id,
                        "actionId": row_action_id
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "approvalId": aid,
                    "botId": row_bot_id,
                    "runId": row_run_id,
                    "actionId": row_action_id,
                    "status": "consumed",
                    "consumedAt": now
                }))
            })
        })
    }

    pub fn upsert_bot_chat_turn(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let conv_id = body
            .get("conversationId")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("conv-{bid}"));
        let client_msg_id = body
            .get("clientMessageId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let content = body
            .get("content")
            .or_else(|| body.get("message"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                if let Some(cmid) = client_msg_id.as_deref() {
                    let dup: Option<(String, String, i64, String)> = tx
                        .query_row(
                            "SELECT message_id, conversation_id, seq, content FROM bot_chat_messages \
                             WHERE bot_id = ?1 AND client_message_id = ?2 LIMIT 1",
                            params![bid, cmid],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                        )
                        .optional()?;
                    if let Some((mid, stored_conv, user_seq, stored_content)) = dup {
                        let stored_reply: Option<(String, i64, String)> = tx
                            .query_row(
                                "SELECT message_id, seq, content FROM bot_chat_messages \
                                 WHERE conversation_id = ?1 AND seq > ?2 AND role = 'assistant' \
                                 ORDER BY seq ASC LIMIT 1",
                                params![stored_conv, user_seq],
                                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                            )
                            .optional()?;
                        let (reply_id, reply_seq, reply_content) = stored_reply
                            .unwrap_or_else(|| (format!("{mid}-reply"), user_seq + 1, String::new()));
                        return Ok(json!({
                            "ok": true,
                            "conversationId": stored_conv,
                            "duplicate": true,
                            "userMessage": { "messageId": mid, "role": "user", "content": stored_content, "seq": user_seq },
                            "assistantMessage": { "messageId": reply_id, "role": "assistant", "content": reply_content, "seq": reply_seq, "toolEvents": [] },
                            "pendingApprovals": []
                        }));
                    }
                }
                tx.execute(
                    "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?4) \
                     ON CONFLICT(conversation_id) DO UPDATE SET updated_at = excluded.updated_at",
                    params![conv_id, bid, body.get("title").and_then(Value::as_str), now],
                )?;
                let next_seq: i64 = tx.query_row(
                    "SELECT COALESCE(MAX(seq), 0) + 1 FROM bot_chat_messages WHERE conversation_id = ?1",
                    [&conv_id],
                    |r| r.get(0),
                )?;
                let user_mid = new_uuid();
                let assistant_mid = new_uuid();
                tx.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, client_message_id, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'user', ?5, ?6, ?7)",
                    params![user_mid, conv_id, bid, next_seq, content, client_msg_id, now],
                )?;
                let reply = format!("Queued for bot {bid}: {content}");
                tx.execute(
                    "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, created_at) \
                     VALUES (?1, ?2, ?3, ?4, 'assistant', ?5, ?6)",
                    params![assistant_mid, conv_id, bid, next_seq + 1, reply, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.chat.message",
                    &json!({ "botId": bid, "conversationId": conv_id, "messageId": user_mid }),
                )?;
                Ok(json!({
                    "ok": true,
                    "conversationId": conv_id,
                    "duplicate": false,
                    "userMessage": { "messageId": user_mid, "role": "user", "content": content, "seq": next_seq },
                    "assistantMessage": { "messageId": assistant_mid, "role": "assistant", "content": reply, "seq": next_seq + 1, "toolEvents": [] },
                    "pendingApprovals": [],
                    "toolEvents": []
                }))
            })
        })
    }

    pub fn upsert_bot_page(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        let _ = self.get_bot(bot_id)?;
        let page_id = body
            .get("pageId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let title = body
            .get("title")
            .and_then(Value::as_str)
            .unwrap_or("Bot Page")
            .to_string();
        let source_kind = body
            .get("sourceKind")
            .and_then(Value::as_str)
            .filter(|k| *k == "html_subset" || *k == "page_blocks_v1")
            .unwrap_or("page_blocks_v1")
            .to_string();
        let sha = sha256_lower_hex(format!("{bot_id}:{page_id}:{title}").as_bytes());
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO bot_pages (page_id, bot_id, owner_id, title, source_kind, current_version, \
                     visibility, allowed_readers_json, bundle_path, compiled_sha256, source_sha256, \
                     data_snapshot_sha256, assets_sha256, style_sha256, compiler_version, created_at, updated_at) \
                     VALUES (?1, ?2, 'local-human', ?3, ?4, 1, 'private', '[]', ?5, ?6, ?6, ?6, ?6, ?6, 'v1', ?7, ?7) \
                     ON CONFLICT(page_id) DO UPDATE SET title = excluded.title, current_version = current_version + 1, updated_at = excluded.updated_at",
                    params![page_id, bot_id, title, source_kind, format!("pages/{page_id}"), sha, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.page.updated",
                    &json!({ "botId": bot_id, "pageId": page_id }),
                )?;
                Ok(json!({ "pageId": page_id, "botId": bot_id, "title": title, "sourceKind": source_kind, "visibility": "private" }))
            })
        })
    }

    pub fn create_workflow_run(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        let _ = self.get_bot(bot_id)?;
        let wf_run_id = new_uuid();
        let wf_id = body
            .get("workflowId")
            .and_then(Value::as_str)
            .unwrap_or("default-workflow")
            .to_string();
        let state_json = body.get("state").cloned().unwrap_or_else(|| json!({}));
        let state_str = serde_json::to_string(&state_json)?;
        let sha = sha256_lower_hex(state_str.as_bytes());
        let step_count = body
            .get("stepCount")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .max(1);
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO workflow_runs (workflow_run_id, workflow_id, definition_version, \
                     definition_sha256, bot_id, status, step_count, completed_steps, current_step_index, \
                     state_seq, state_json, state_sha256, taint, authority_ceiling, policy_epoch, created_at, updated_at) \
                     VALUES (?1, ?2, 1, ?3, ?4, 'RUNNING', ?5, 0, 0, 1, ?6, ?3, 0, 1, 1, ?7, ?7)",
                    params![wf_run_id, wf_id, sha, bot_id, step_count, state_str, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.run.created",
                    &json!({ "workflowRunId": wf_run_id, "botId": bot_id, "workflowId": wf_id }),
                )?;
                Ok(json!({
                    "workflowRunId": wf_run_id,
                    "workflowId": wf_id,
                    "botId": bot_id,
                    "status": "RUNNING",
                    "stepCount": step_count,
                    "createdAt": now
                }))
            })
        })
    }

    pub fn upsert_connector(&self, input: &Value) -> Result<Value, DbError> {
        let id = input
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let kind = input
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| {
                matches!(
                    *k,
                    "slack"
                        | "telegram"
                        | "discord"
                        | "whatsapp"
                        | "gmail"
                        | "imap_smtp"
                        | "x"
                        | "threads"
                        | "linkedin"
                )
            })
            .unwrap_or("slack")
            .to_string();
        let label = input
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or(&kind)
            .to_string();
        let transport_mode = input
            .get("transportMode")
            .and_then(Value::as_str)
            .filter(|m| {
                matches!(
                    *m,
                    "socket" | "polling" | "webhook" | "oauth_polling" | "imap_smtp" | "oauth_rest"
                )
            })
            .unwrap_or("webhook")
            .to_string();
        let state = input
            .get("state")
            .and_then(Value::as_str)
            .filter(|s| {
                matches!(
                    *s,
                    "connected" | "reconnecting" | "paused" | "disconnected" | "error"
                )
            })
            .unwrap_or("disconnected")
            .to_string();
        let cfg = serde_json::to_string(input.get("config").unwrap_or(&json!({})))?;
        let allowlist = serde_json::to_string(input.get("allowlist").unwrap_or(&json!({})))?;
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO external_connectors (id, kind, label, transport_mode, state, \
                     config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, '{}', ?7, ?8, ?8) \
                     ON CONFLICT(id) DO UPDATE SET label = excluded.label, state = excluded.state, \
                     config_json_nonsecret = excluded.config_json_nonsecret, allowlist_json = excluded.allowlist_json, updated_at = excluded.updated_at",
                    params![id, kind, label, transport_mode, state, cfg, allowlist, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "connector.upserted",
                    &json!({ "id": id, "kind": kind, "state": state }),
                )?;
                Ok(json!({
                    "id": id,
                    "kind": kind,
                    "label": label,
                    "transportMode": transport_mode,
                    "state": state,
                    "updatedAt": now
                }))
            })
        })
    }

    pub fn list_connectors(&self) -> Result<Vec<Value>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT id, kind, label, transport_mode, state, config_json_nonsecret, created_at, updated_at \
                 FROM external_connectors ORDER BY created_at DESC",
            )?;
            let rows = stmt
                .query_map([], |r| {
                    let cfg_raw: String = r.get(5)?;
                    Ok(json!({
                        "id": r.get::<_, String>(0)?,
                        "kind": r.get::<_, String>(1)?,
                        "label": r.get::<_, String>(2)?,
                        "transportMode": r.get::<_, String>(3)?,
                        "state": r.get::<_, String>(4)?,
                        "config": serde_json::from_str::<Value>(&cfg_raw).unwrap_or_else(|_| json!({})),
                        "createdAt": r.get::<_, i64>(6)?,
                        "updatedAt": r.get::<_, i64>(7)?
                    }))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn delete_connector(&self, id: &str) -> Result<bool, DbError> {
        let cid = id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let _ = tx.execute(
                    "DELETE FROM bot_channel_bindings WHERE connector_id = ?1",
                    [&cid],
                );
                let changed =
                    tx.execute("DELETE FROM external_connectors WHERE id = ?1", [&cid])?;
                if changed > 0 {
                    append_event_on_conn(tx, None, "connector.deleted", &json!({ "id": cid }))?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn upsert_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
        mode: &str,
        owner_only: bool,
        allowlist: &Value,
    ) -> Result<Value, DbError> {
        let _ = self.get_bot(bot_id)?;
        let checked_mode = match mode {
            "read_only" | "draft_only" | "owner_chat" | "send_with_approval" => mode,
            _ => "read_only",
        };
        let allow_json = serde_json::to_string(allowlist)?;
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6) \
                     ON CONFLICT(bot_id, connector_id) DO UPDATE SET mode = excluded.mode, \
                     owner_only_chat = excluded.owner_only_chat, allowlist_json = excluded.allowlist_json, updated_at = excluded.updated_at",
                    params![bot_id, connector_id, checked_mode, i64::from(owner_only), allow_json, now],
                )?;
                Ok(json!({
                    "botId": bot_id,
                    "connectorId": connector_id,
                    "mode": checked_mode,
                    "ownerOnlyChat": owner_only,
                    "updatedAt": now
                }))
            })
        })
    }

    pub fn upsert_provider_binding(
        &self,
        binding_id: &str,
        body: &Value,
    ) -> Result<Value, DbError> {
        let harness = body
            .get("harness")
            .and_then(Value::as_str)
            .unwrap_or("codex")
            .to_string();
        let model = body
            .get("model")
            .and_then(Value::as_str)
            .unwrap_or("gpt-5")
            .to_string();
        let auth_mode = body
            .get("authMode")
            .and_then(Value::as_str)
            .unwrap_or("host_cli_login")
            .to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
                     VALUES (?1, ?2, ?3, ?4) \
                     ON CONFLICT(binding_id) DO UPDATE SET harness = excluded.harness, model = excluded.model, auth_mode = excluded.auth_mode",
                    params![binding_id, harness, model, auth_mode],
                )?;
                Ok(json!({ "bindingId": binding_id, "harness": harness, "model": model, "authMode": auth_mode }))
            })
        })
    }

    pub fn upsert_p4_room(&self, body: &Value) -> Result<Value, DbError> {
        let room_id = body
            .get("roomId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let name = body
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Room")
            .to_string();
        let mode = body
            .get("mode")
            .and_then(Value::as_str)
            .filter(|m| matches!(*m, "pipeline" | "coordinator" | "standup"))
            .unwrap_or("coordinator")
            .to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO p4_rooms (room_id, name, mode, state, turn_seq, policy_epoch, max_hops, \
                     chain_token_budget, pending_is_lease_retry, pending_pipeline_targets_json, \
                     pending_pipeline_index, standup_next_index, lease_retry_count, interrupt_requested, \
                     ingress_queue_json, recent_route_timestamps_json) \
                     VALUES (?1, ?2, ?3, 'IDLE', 0, 1, 8, 50000, 0, '[]', 0, 0, 0, 0, '[]', '[]') \
                     ON CONFLICT(room_id) DO UPDATE SET name = excluded.name, mode = excluded.mode",
                    params![room_id, name, mode],
                )?;
                Ok(json!({ "roomId": room_id, "name": name, "mode": mode, "state": "IDLE" }))
            })
        })
    }

    pub fn upsert_exec_host(&self, body: &Value) -> Result<Value, DbError> {
        let host_id = body
            .get("hostId")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let kind = body
            .get("kind")
            .and_then(Value::as_str)
            .filter(|k| matches!(*k, "local" | "ssh" | "remote_agentflow"))
            .unwrap_or("local")
            .to_string();
        let label = body
            .get("label")
            .and_then(Value::as_str)
            .unwrap_or("Local Host")
            .to_string();
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO bot_exec_hosts (host_id, kind, label, address, state, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, 'ready', ?5, ?5) \
                     ON CONFLICT(host_id) DO UPDATE SET label = excluded.label, address = excluded.address, updated_at = excluded.updated_at",
                    params![host_id, kind, label, body.get("address").and_then(Value::as_str), now],
                )?;
                Ok(json!({ "hostId": host_id, "kind": kind, "label": label, "state": "ready" }))
            })
        })
    }

    pub fn revoke_bot_page(&self, bot_id: &str, page_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let exists: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_pages WHERE page_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![page_id, bot_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if exists.is_none() {
                    return Err(DbError::NotFound {
                        code: "page_not_found",
                        message: format!("Page {page_id} not found"),
                    });
                }
                tx.execute(
                    "UPDATE bot_pages \
                     SET visibility = 'private', approved_version = NULL, share_approval_id = NULL, \
                     share_approval_digest = NULL, revoked_at = COALESCE(revoked_at, ?1), updated_at = ?1 \
                     WHERE page_id = ?2 AND bot_id = ?3",
                    params![now, page_id, bot_id],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.page.revoked",
                    &json!({ "botId": bot_id, "pageId": page_id, "revokedAt": now }),
                )?;
                Ok(())
            })
        })?;
        let page = self.get_bot_page(bot_id, page_id)?;
        Ok(json!({ "ok": true, "revoked": true, "page": page }))
    }

    pub fn force_delete_bot_worktree(
        &self,
        bot_id: &str,
        worktree_id: &str,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, String, String)> = tx
                    .query_row(
                        "SELECT slug, canonical_path, status FROM bot_worktrees \
                         WHERE worktree_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![worktree_id, bot_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((slug, canonical_path, status)) = row else {
                    return Err(DbError::NotFound {
                        code: "worktree_not_found",
                        message: format!("Worktree {worktree_id} not found"),
                    });
                };
                if status == "RELEASED" {
                    return Err(DbError::Conflict {
                        code: "worktree_already_retired",
                        message: format!("Worktree {worktree_id} is already retired"),
                    });
                }
                tx.execute(
                    "UPDATE bot_worktrees SET status = 'RELEASED', updated_at = ?2 \
                     WHERE worktree_id = ?1",
                    params![worktree_id, now],
                )?;
                tx.execute(
                    "INSERT OR IGNORE INTO retired_worktree_slugs \
                     (slug, canonical_path, retired_reason, retired_at) \
                     VALUES (?1, ?2, 'owner_force_delete', ?3)",
                    params![slug, canonical_path, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.worktree.force_deleted",
                    &json!({
                        "botId": bot_id,
                        "worktreeId": worktree_id,
                        "slug": slug
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "retired": true,
                    "worktreeId": worktree_id,
                    "tombstone": {
                        "slug": slug,
                        "canonicalPath": canonical_path,
                        "retiredReason": "owner_force_delete",
                        "retiredAt": now
                    }
                }))
            })
        })
    }

    pub fn replace_bot_route_steps(
        &self,
        bot_id: &str,
        routine_key: &str,
        steps: &[Value],
    ) -> Result<Vec<Value>, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let mut normalized = Vec::with_capacity(steps.len());
        let mut seen_seqs = std::collections::HashSet::new();
        for (idx, step) in steps.iter().enumerate() {
            let step_key = step
                .get("stepKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Each route step requires a non-empty stepKey".to_string(),
                })?
                .to_string();
            let slot = step
                .get("slot")
                .and_then(Value::as_str)
                .filter(|s| matches!(*s, "bot_turn" | "bot_draft" | "bot_polish" | "bot_media"))
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Invalid route step slot".to_string(),
                })?
                .to_string();
            let binding_id = step
                .get("bindingId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Each route step requires bindingId".to_string(),
                })?
                .to_string();
            let seq = step
                .get("seq")
                .and_then(Value::as_i64)
                .unwrap_or((idx + 1) as i64);
            if seq < 1 || !seen_seqs.insert(seq) {
                return Err(DbError::InvalidInput {
                    code: "invalid_route_steps",
                    message: "Route step seq must be positive and unique".to_string(),
                });
            }
            let required_caps = step
                .get("requiredCaps")
                .filter(|v| v.is_array())
                .cloned()
                .unwrap_or_else(|| json!([]));
            let params_val = step
                .get("params")
                .filter(|v| v.is_object())
                .cloned()
                .unwrap_or_else(|| json!({}));
            normalized.push((
                seq,
                step_key,
                slot,
                binding_id,
                serde_json::to_string(&required_caps)?,
                serde_json::to_string(&params_val)?,
            ));
        }

        let now = now_millis();
        let rkey = routine_key.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                for (_, _, _, binding_id, _, _) in &normalized {
                    let exists: Option<i64> = tx
                        .query_row(
                            "SELECT 1 FROM provider_bindings WHERE binding_id = ?1 LIMIT 1",
                            [binding_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if exists.is_none() {
                        return Err(DbError::NotFound {
                            code: "binding_not_found",
                            message: format!("Provider binding {binding_id} not found"),
                        });
                    }
                }
                tx.execute(
                    "DELETE FROM bot_route_steps WHERE bot_id = ?1 AND routine_key = ?2",
                    params![bid, rkey],
                )?;
                for (seq, step_key, slot, binding_id, caps_json, params_json) in &normalized {
                    tx.execute(
                        "INSERT INTO bot_route_steps \
                         (bot_id, routine_key, seq, step_key, slot, binding_id, required_caps_json, params_json, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?9)",
                        params![
                            bid,
                            rkey,
                            seq,
                            step_key,
                            slot,
                            binding_id,
                            caps_json,
                            params_json,
                            now
                        ],
                    )?;
                }
                append_event_on_conn(
                    tx,
                    None,
                    "bot.route_steps.updated",
                    &json!({ "botId": bid, "routineKey": rkey, "count": normalized.len() }),
                )?;
                Ok(())
            })
        })?;
        let all = self.list_bot_route_steps(&bid)?;
        Ok(all
            .into_iter()
            .filter(|s| s.get("routineKey").and_then(Value::as_str) == Some(routine_key))
            .collect())
    }

    pub fn cancel_workflow_run(&self, run_id: &str) -> Result<Value, DbError> {
        let now = now_millis();
        let rid = run_id.to_string();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let status: Option<String> = tx
                    .query_row(
                        "SELECT status FROM workflow_runs WHERE workflow_run_id = ?1 LIMIT 1",
                        [&rid],
                        |r| r.get(0),
                    )
                    .optional()?;
                if status.is_none() {
                    return Err(DbError::NotFound {
                        code: "workflow_run_not_found",
                        message: format!("Workflow run {rid} not found"),
                    });
                }
                tx.execute(
                    "UPDATE workflow_runs SET status = 'CANCELLED', updated_at = ?2 \
                     WHERE workflow_run_id = ?1 AND status NOT IN ('SUCCEEDED', 'FAILED', 'CANCELLED')",
                    params![rid, now],
                )?;
                tx.execute(
                    "UPDATE workflow_handoffs SET state = 'superseded', updated_at = ?2 \
                     WHERE workflow_run_id = ?1 AND state IN ('queued', 'dispatched')",
                    params![rid, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.run.cancelled",
                    &json!({ "workflowRunId": rid }),
                )?;
                Ok(())
            })
        })?;
        let runs = self.list_workflow_runs(None)?;
        runs.into_iter()
            .find(|r| r.get("workflowRunId").and_then(Value::as_str) == Some(run_id))
            .ok_or_else(|| DbError::NotFound {
                code: "workflow_run_not_found",
                message: format!("Workflow run {run_id} not found"),
            })
    }

    pub fn complete_workflow_handoff(
        &self,
        run_id: &str,
        handoff_id: &str,
        output: &Value,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        let rid = run_id.to_string();
        let hid = handoff_id.to_string();
        let output_str = serde_json::to_string(output)?;
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                let handoff_row: Option<(String, i64, i64, String)> = tx
                    .query_row(
                        "SELECT state, step_index, generation, kind FROM workflow_handoffs \
                         WHERE handoff_id = ?1 AND workflow_run_id = ?2 LIMIT 1",
                        params![hid, rid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                    )
                    .optional()?;
                let Some((h_state, step_index, generation, kind)) = handoff_row else {
                    return Err(DbError::NotFound {
                        code: "handoff_not_found",
                        message: format!("Workflow handoff {hid} not found"),
                    });
                };
                if !matches!(h_state.as_str(), "queued" | "dispatched") {
                    return Err(DbError::Conflict {
                        code: "handoff_already_completed",
                        message: format!("Handoff {hid} is in terminal state {h_state}"),
                    });
                }

                let run_row: Option<(String, i64, i64, i64, i64, String)> = tx
                    .query_row(
                        "SELECT status, step_count, completed_steps, current_step_index, state_seq, state_json \
                         FROM workflow_runs WHERE workflow_run_id = ?1 LIMIT 1",
                        [&rid],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?)),
                    )
                    .optional()?;
                let Some((r_status, step_count, completed_steps, cur_idx, state_seq, state_raw)) =
                    run_row
                else {
                    return Err(DbError::NotFound {
                        code: "workflow_run_not_found",
                        message: format!("Workflow run {rid} not found"),
                    });
                };
                if matches!(r_status.as_str(), "SUCCEEDED" | "FAILED" | "CANCELLED") {
                    return Err(DbError::Conflict {
                        code: "workflow_run_terminal",
                        message: format!("Workflow run {rid} is already {r_status}"),
                    });
                }

                tx.execute(
                    "UPDATE workflow_handoffs SET state = 'consumed', result_json = ?3, updated_at = ?4 \
                     WHERE handoff_id = ?1 AND workflow_run_id = ?2 AND state IN ('queued', 'dispatched')",
                    params![hid, rid, output_str, now],
                )?;

                let mut state_val: Value =
                    serde_json::from_str(&state_raw).unwrap_or_else(|_| json!({}));
                if let Some(obj) = state_val.as_object_mut() {
                    obj.insert("lastHandoffOutput".to_string(), output.clone());
                }
                let next_state_str = serde_json::to_string(&state_val)?;
                let next_state_sha = sha256_lower_hex(next_state_str.as_bytes());
                let next_completed = (completed_steps + 1).min(step_count.max(1));
                let next_step_idx = (cur_idx + 1).min(step_count.max(1));
                let next_seq = (state_seq + 1).max(1);
                let next_status = if next_completed >= step_count.max(1) {
                    "SUCCEEDED"
                } else {
                    "RUNNING"
                };

                tx.execute(
                    "UPDATE workflow_runs \
                     SET status = ?2, completed_steps = ?3, current_step_index = ?4, state_seq = ?5, \
                     state_json = ?6, state_sha256 = ?7, updated_at = ?8 \
                     WHERE workflow_run_id = ?1",
                    params![
                        rid,
                        next_status,
                        next_completed,
                        next_step_idx,
                        next_seq,
                        next_state_str,
                        next_state_sha,
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "workflow.handoff.completed",
                    &json!({
                        "workflowRunId": rid,
                        "handoffId": hid,
                        "stepIndex": step_index,
                        "generation": generation,
                        "kind": kind,
                        "status": next_status
                    }),
                )?;
                Ok(())
            })
        })?;
        self.list_workflow_steps(run_id)
    }

    pub fn upsert_bot_watch_cursor(&self, body: &Value) -> Result<Value, DbError> {
        let now = now_millis();
        if body.get("action").and_then(Value::as_str) == Some("set_disabled") {
            let watch_id = body
                .get("watchId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_watch_request",
                    message: "watchId is required".to_string(),
                })?
                .to_string();
            let disabled = body
                .get("disabled")
                .and_then(Value::as_bool)
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_watch_request",
                    message: "disabled boolean is required".to_string(),
                })?;
            self.with_conn(|conn| {
                with_write_tx(conn, |tx| {
                    ensure_not_estopped_on_conn(tx)?;
                    let changed = tx.execute(
                        "UPDATE bot_watch_cursors SET watch_disabled = ?2, updated_at = ?3 WHERE watch_id = ?1",
                        params![watch_id, i64::from(disabled), now],
                    )?;
                    if changed == 0 {
                        return Err(DbError::NotFound {
                            code: "watch_not_found",
                            message: format!("Watch cursor {watch_id} not found"),
                        });
                    }
                    Ok(())
                })
            })?;
            let list = self.list_bot_watch_cursors(None)?;
            let cursor = list
                .into_iter()
                .find(|w| w.get("watchId").and_then(Value::as_str) == Some(&watch_id))
                .unwrap_or(Value::Null);
            return Ok(json!({
                "watchId": watch_id,
                "watchDisabled": disabled,
                "updated": true,
                "cursor": cursor
            }));
        }

        let spec = body.get("spec").unwrap_or(body);
        let bot_id_raw = spec
            .get("botId")
            .or_else(|| body.get("botId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| DbError::InvalidInput {
                code: "invalid_watch_request",
                message: "botId is required".to_string(),
            })?;
        let bot = self.get_bot(bot_id_raw)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id_raw)
            .to_string();
        let watch_id = spec
            .get("watchId")
            .or_else(|| body.get("watchId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let routine_id = spec
            .get("routineId")
            .or_else(|| body.get("routineId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or("default")
            .to_string();
        let baseline_recorded = body
            .get("baselineRecorded")
            .and_then(Value::as_bool)
            .unwrap_or(true);
        let change_seq = body.get("changeSeq").and_then(Value::as_i64).unwrap_or(0);
        let last_digest = body
            .get("lastDigestSha256")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let watermark = body
            .get("watermark")
            .cloned()
            .unwrap_or_else(|| spec.clone());
        let watermark_json = serde_json::to_string(&watermark)?;
        let consecutive_errors = body
            .get("consecutiveErrors")
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let watch_disabled = body
            .get("watchDisabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                ensure_not_estopped_on_conn(tx)?;
                tx.execute(
                    "INSERT INTO bot_watch_cursors \
                     (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, \
                      watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, NULL, ?9, ?10) \
                     ON CONFLICT(watch_id) DO UPDATE SET \
                     routine_id = excluded.routine_id, baseline_recorded = excluded.baseline_recorded, \
                     change_seq = excluded.change_seq, last_digest_sha256 = excluded.last_digest_sha256, \
                     watermark_json = excluded.watermark_json, consecutive_errors = excluded.consecutive_errors, \
                     watch_disabled = excluded.watch_disabled, updated_at = excluded.updated_at",
                    params![
                        watch_id,
                        bid,
                        routine_id,
                        i64::from(baseline_recorded),
                        change_seq,
                        last_digest,
                        watermark_json,
                        consecutive_errors,
                        i64::from(watch_disabled),
                        now
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.watch.upserted",
                    &json!({ "watchId": watch_id, "botId": bid, "routineId": routine_id }),
                )?;
                Ok(())
            })
        })?;
        let list = self.list_bot_watch_cursors(Some(&bid))?;
        let cursor = list
            .into_iter()
            .find(|w| w.get("watchId").and_then(Value::as_str) == Some(&watch_id))
            .unwrap_or(Value::Null);
        Ok(json!({ "watchId": watch_id, "cursor": cursor }))
    }

    pub fn delete_bot_channel_binding(
        &self,
        bot_id: &str,
        connector_id: &str,
    ) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "DELETE FROM bot_channel_bindings WHERE bot_id = ?1 AND connector_id = ?2",
                    params![bot_id, connector_id],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "bot.channel_binding.deleted",
                        &json!({ "botId": bot_id, "connectorId": connector_id }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn create_bot_routine(&self, bot_id: &str, body: &Value) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        if bot.get("state").and_then(Value::as_str) == Some("archived") {
            return Err(DbError::Conflict {
                code: "bot_archived",
                message: format!("Bot {bid} is archived"),
            });
        }
        let paused = body.get("paused").and_then(Value::as_bool).unwrap_or(true);
        let raw_id = body
            .get("routineId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let routine_id = if raw_id.starts_with(&format!("{bid}:")) {
            raw_id
        } else {
            format!("{bid}:{raw_id}")
        };
        let watch_id = format!("rt_{bid}_{routine_id}")
            .chars()
            .take(128)
            .collect::<String>();
        let mut meta = body.as_object().cloned().unwrap_or_default();
        meta.remove("routineId");
        meta.remove("paused");
        let watermark_json = serde_json::to_string(&json!({ "routineMeta": Value::Object(meta) }))?;
        let pipeline_state = if paused { "paused" } else { "enabled" };
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                if !paused {
                    ensure_not_estopped_on_conn(tx)?;
                }
                let dup: Option<i64> = tx
                    .query_row(
                        "SELECT 1 FROM bot_watch_cursors WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                        params![bid, routine_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                if dup.is_some() {
                    return Err(DbError::Conflict {
                        code: "routine_exists",
                        message: format!("Routine {routine_id} already exists"),
                    });
                }
                tx.execute(
                    "INSERT INTO bot_watch_cursors \
                     (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, \
                      watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
                     VALUES (?1, ?2, ?3, 0, 0, NULL, ?4, 0, NULL, ?5, ?6)",
                    params![
                        watch_id,
                        bid,
                        routine_id,
                        watermark_json,
                        i64::from(paused),
                        now
                    ],
                )?;
                tx.execute(
                    "INSERT OR REPLACE INTO trigger_routine_state \
                     (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) \
                     VALUES (?1, ?2, NULL, 0, ?3)",
                    params![routine_id, bid, pipeline_state],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.routine.created",
                    &json!({ "botId": bid, "routineId": routine_id }),
                )?;
                Ok(())
            })
        })?;

        let routines = self.list_bot_routines(&bid)?;
        routines
            .into_iter()
            .find(|r| r.get("routineId").and_then(Value::as_str) == Some(&routine_id))
            .ok_or_else(|| DbError::NotFound {
                code: "routine_not_found",
                message: format!("Routine {routine_id} not found"),
            })
    }

    pub fn patch_bot_routine(
        &self,
        bot_id: &str,
        routine_id: &str,
        patch: &Value,
    ) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let scoped_alt = if routine_id.starts_with(&format!("{bid}:")) {
            routine_id.to_string()
        } else {
            format!("{bid}:{routine_id}")
        };
        let now = now_millis();

        let resolved_id = self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, String, i64)> = tx
                    .query_row(
                        "SELECT routine_id, watermark_json, watch_disabled FROM bot_watch_cursors \
                         WHERE bot_id = ?1 AND routine_id IN (?2, ?3) LIMIT 1",
                        params![bid, routine_id, scoped_alt],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                    )
                    .optional()?;
                let Some((resolved, wm_raw, cur_disabled)) = row else {
                    return Err(DbError::NotFound {
                        code: "routine_not_found",
                        message: format!("Routine {routine_id} not found"),
                    });
                };
                let new_disabled = patch
                    .get("paused")
                    .and_then(Value::as_bool)
                    .unwrap_or(cur_disabled != 0);
                if patch.get("paused").and_then(Value::as_bool) == Some(false) {
                    ensure_not_estopped_on_conn(tx)?;
                }
                let mut wm: Value =
                    serde_json::from_str(&wm_raw).unwrap_or_else(|_| json!({}));
                let mut meta = wm
                    .get("routineMeta")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                if let Some(patch_obj) = patch.as_object() {
                    for (k, v) in patch_obj {
                        if k != "paused" {
                            meta.insert(k.clone(), v.clone());
                        }
                    }
                }
                if let Some(wm_obj) = wm.as_object_mut() {
                    wm_obj.insert("routineMeta".to_string(), Value::Object(meta));
                }
                let next_wm = serde_json::to_string(&wm)?;
                tx.execute(
                    "UPDATE bot_watch_cursors SET watermark_json = ?3, watch_disabled = ?4, updated_at = ?5 \
                     WHERE bot_id = ?1 AND routine_id = ?2",
                    params![bid, resolved, next_wm, i64::from(new_disabled), now],
                )?;
                let next_state = if new_disabled { "paused" } else { "enabled" };
                tx.execute(
                    "INSERT OR REPLACE INTO trigger_routine_state \
                     (routine_id, bot_id, last_precheck_sha256, consecutive_precheck_failures, state) \
                     VALUES (?1, ?2, NULL, 0, ?3)",
                    params![resolved, bid, next_state],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.routine.updated",
                    &json!({ "botId": bid, "routineId": resolved, "paused": new_disabled }),
                )?;
                Ok(resolved)
            })
        })?;

        let routines = self.list_bot_routines(&bid)?;
        routines
            .into_iter()
            .find(|r| r.get("routineId").and_then(Value::as_str) == Some(&resolved_id))
            .ok_or_else(|| DbError::NotFound {
                code: "routine_not_found",
                message: format!("Routine {routine_id} not found"),
            })
    }

    pub fn delete_bot_routine(&self, bot_id: &str, routine_id: &str) -> Result<Value, DbError> {
        let bot = self.get_bot(bot_id)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(bot_id)
            .to_string();
        let scoped_alt = if routine_id.starts_with(&format!("{bid}:")) {
            routine_id.to_string()
        } else {
            format!("{bid}:{routine_id}")
        };
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let resolved: Option<String> = tx
                    .query_row(
                        "SELECT routine_id FROM bot_watch_cursors \
                         WHERE bot_id = ?1 AND routine_id IN (?2, ?3) LIMIT 1",
                        params![bid, routine_id, scoped_alt],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(resolved_id) = resolved else {
                    return Err(DbError::NotFound {
                        code: "routine_not_found",
                        message: format!("Routine {routine_id} not found"),
                    });
                };
                tx.execute(
                    "DELETE FROM bot_watch_cursors WHERE bot_id = ?1 AND routine_id = ?2",
                    params![bid, resolved_id],
                )?;
                tx.execute(
                    "DELETE FROM trigger_routine_state WHERE routine_id = ?1 AND (bot_id = ?2 OR bot_id IS NULL)",
                    params![resolved_id, bid],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot.routine.deleted",
                    &json!({ "botId": bid, "routineId": resolved_id }),
                )?;
                Ok(json!({ "ok": true, "routineId": resolved_id }))
            })
        })
    }
}
