use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use crate::BotsDb;
use crate::read_bots::get_bot_on_conn;
use crate::write_bots::append_bot_run_event_on_conn;
use af_desk_db_core::DbError;
use af_desk_db_core::{append_event_on_conn, now_iso, now_millis, with_write_tx};

#[derive(Debug, Clone)]
pub struct BotBrowserDbPolicy {
    pub bot_id: String,
    pub estop: bool,
    pub estop_epoch: i64,
    pub policy_epoch: i64,
    pub binding_generation: i64,
    pub has_read_capability: bool,
    pub has_interact_capability: bool,
    pub read_scope_json: Option<String>,
    pub interact_scope_json: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub struct BotHumanWallDetails<'a> {
    pub wall_kind: &'a str,
    pub signal: &'a str,
    pub url: &'a str,
    pub origin: &'a str,
    pub site_etld1: &'a str,
    pub message: &'a str,
}

#[derive(Debug, Clone)]
pub struct BotRunWallState {
    pub run_id: String,
    pub bot_id: String,
    pub state: String,
}

impl BotsDb<'_> {
    pub fn has_verified_public_web_read_site(&self) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT scope_json FROM bot_capabilities WHERE capability = 'browser.read'",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for row in rows {
                let raw = row?;
                let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                if val.get("enabled").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                let has_verified = val
                    .get("publicSites")
                    .and_then(Value::as_array)
                    .is_some_and(|sites| {
                        sites.iter().any(|site| {
                            site.get("automationAllowed").and_then(Value::as_bool) == Some(true)
                                && site
                                    .get("siteId")
                                    .and_then(Value::as_str)
                                    .is_some_and(|s| !s.trim().is_empty())
                                && site
                                    .get("origin")
                                    .and_then(Value::as_str)
                                    .is_some_and(|s| !s.trim().is_empty())
                                && site
                                    .get("allowedPathPatterns")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty())
                                && site
                                    .get("allowedReadActions")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty())
                                && site.get("extractedFieldSchema").is_some()
                        })
                    });
                if has_verified {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn has_verified_web_handoff_site(&self) -> Result<bool, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT scope_json FROM bot_capabilities WHERE capability = 'browser.read'",
            )?;
            let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
            for row in rows {
                let raw = row?;
                let Ok(val) = serde_json::from_str::<Value>(&raw) else {
                    continue;
                };
                if val.get("enabled").and_then(Value::as_bool) == Some(false) {
                    continue;
                }
                let has_handoff = val
                    .get("publicSites")
                    .and_then(Value::as_array)
                    .is_some_and(|sites| {
                        sites.iter().any(|site| {
                            site.get("automationAllowed").and_then(Value::as_bool) == Some(true)
                                && site
                                    .get("siteId")
                                    .and_then(Value::as_str)
                                    .is_some_and(|s| !s.trim().is_empty())
                                && site
                                    .get("origin")
                                    .and_then(Value::as_str)
                                    .is_some_and(|s| !s.trim().is_empty())
                                && site
                                    .get("allowedPathPatterns")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty())
                                && site
                                    .get("allowedReadActions")
                                    .and_then(Value::as_array)
                                    .is_some_and(|a| !a.is_empty())
                                && site.get("extractedFieldSchema").is_some()
                                && site.get("handoff").is_some_and(|h| {
                                    h.get("enabled").and_then(Value::as_bool) == Some(true)
                                        && h.get("accountIdentitySelector")
                                            .and_then(Value::as_str)
                                            .is_some_and(|s| !s.trim().is_empty())
                                })
                        })
                    });
                if has_handoff {
                    return Ok(true);
                }
            }
            Ok(false)
        })
    }

    pub fn bot_browser_policy(&self, bot_id: &str) -> Result<BotBrowserDbPolicy, DbError> {
        let (estop, estop_epoch, _) = self.get_estop_state()?;
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let canonical_id = bot
                .get("botId")
                .and_then(Value::as_str)
                .unwrap_or(bot_id)
                .to_string();
            let (policy_epoch, binding_generation): (i64, i64) = conn.query_row(
                "SELECT policy_epoch, binding_generation FROM bots WHERE bot_id = ?1 LIMIT 1",
                [canonical_id.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            let mut stmt = conn.prepare(
                "SELECT capability, scope_json FROM bot_capabilities \
                 WHERE bot_id = ?1 AND capability IN ('browser.read', 'browser.interact')",
            )?;
            let mut read_scope_json = None;
            let mut interact_scope_json = None;
            let rows = stmt.query_map([canonical_id.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
            })?;
            for row in rows {
                let (cap, scope) = row?;
                if cap == "browser.read" {
                    read_scope_json = Some(scope);
                } else if cap == "browser.interact" {
                    interact_scope_json = Some(scope);
                }
            }
            Ok(BotBrowserDbPolicy {
                bot_id: canonical_id,
                estop,
                estop_epoch,
                policy_epoch,
                binding_generation,
                has_read_capability: read_scope_json.is_some(),
                has_interact_capability: interact_scope_json.is_some(),
                read_scope_json,
                interact_scope_json,
            })
        })
    }

    pub fn get_bot_browser_run_wall_state(
        &self,
        bot_id: &str,
        run_id: &str,
    ) -> Result<BotRunWallState, DbError> {
        self.with_conn(|conn| {
            let bot = get_bot_on_conn(conn, bot_id)?;
            let canonical_id = bot
                .get("botId")
                .and_then(Value::as_str)
                .unwrap_or(bot_id)
                .to_string();
            let row = conn
                .query_row(
                    "SELECT run_id, state FROM bot_runs WHERE run_id = ?1 AND bot_id = ?2 LIMIT 1",
                    params![run_id, canonical_id],
                    |r| {
                        Ok(BotRunWallState {
                            run_id: r.get(0)?,
                            bot_id: canonical_id.clone(),
                            state: r.get(1)?,
                        })
                    },
                )
                .optional()?;
            row.ok_or_else(|| DbError::NotFound {
                code: "bot_run_not_found",
                message: format!("Bot run {run_id} not found for bot {canonical_id}"),
            })
        })
    }

    pub fn pause_bot_run_for_human_wall(
        &self,
        bot_id: &str,
        run_id: &str,
        wall: BotHumanWallDetails<'_>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        let at = now_iso();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let canonical_id = bot
                    .get("botId")
                    .and_then(Value::as_str)
                    .unwrap_or(bot_id)
                    .to_string();
                let current_state: Option<String> = tx
                    .query_row(
                        "SELECT state FROM bot_runs WHERE run_id = ?1 AND bot_id = ?2 LIMIT 1",
                        params![run_id, canonical_id],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(state) = current_state else {
                    return Err(DbError::NotFound {
                        code: "bot_run_not_found",
                        message: format!("Bot run {run_id} not found for bot {canonical_id}"),
                    });
                };
                if state != "RUNNING" && state != "QUEUED" && state != "PRECHECK" {
                    return Err(DbError::Conflict {
                        code: "invalid_run_transition",
                        message: format!("Cannot pause bot run in state {state} for human wall"),
                    });
                }
                tx.execute(
                    "UPDATE bot_runs SET state = 'WAITING_HUMAN_WALL', updated_at = ?3 \
                     WHERE run_id = ?1 AND bot_id = ?2 AND finished_at IS NULL",
                    params![run_id, canonical_id, now],
                )?;
                let payload = json!({
                    "botId": canonical_id,
                    "runId": run_id,
                    "previousState": state,
                    "state": "WAITING_HUMAN_WALL",
                    "wallKind": wall.wall_kind,
                    "signal": wall.signal,
                    "url": wall.url,
                    "origin": wall.origin,
                    "siteEtld1": wall.site_etld1,
                    "message": wall.message,
                    "at": at,
                    "updatedAt": now,
                });
                append_bot_run_event_on_conn(tx, run_id, "bot.browser.wall", &payload, Some(now))?;
                append_event_on_conn(tx, None, "bot.run.updated", &payload)?;
                Ok(payload)
            })
        })
    }

    pub fn resolve_bot_run_human_wall(
        &self,
        bot_id: &str,
        run_id: Option<&str>,
        target_state: &str,
        action: &str,
    ) -> Result<Value, DbError> {
        if target_state != "DONE" && target_state != "CANCELLED" {
            return Err(DbError::InvalidInput {
                code: "invalid_wall_resolution",
                message: format!("Unsupported wall terminal state {target_state}"),
            });
        }
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let bot = get_bot_on_conn(tx, bot_id)?;
                let canonical_id = bot
                    .get("botId")
                    .and_then(Value::as_str)
                    .unwrap_or(bot_id)
                    .to_string();
                let target: Option<(String, String)> = match run_id {
                    Some(rid) => tx
                        .query_row(
                            "SELECT run_id, state FROM bot_runs WHERE run_id = ?1 AND bot_id = ?2 LIMIT 1",
                            params![rid, canonical_id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?,
                    None => tx
                        .query_row(
                            "SELECT run_id, state FROM bot_runs \
                             WHERE bot_id = ?1 AND state = 'WAITING_HUMAN_WALL' \
                             ORDER BY updated_at DESC LIMIT 1",
                            params![canonical_id],
                            |r| Ok((r.get(0)?, r.get(1)?)),
                        )
                        .optional()?,
                };
                let Some((resolved_run_id, current_state)) = target else {
                    if let Some(rid) = run_id {
                        return Err(DbError::NotFound {
                            code: "bot_run_not_found",
                            message: format!("Bot run {rid} not found for bot {canonical_id}"),
                        });
                    }
                    return Err(DbError::Conflict {
                        code: "run_state_not_waiting_human_wall",
                        message: format!("No run is waiting on a human wall for bot {canonical_id}"),
                    });
                };
                if current_state != "WAITING_HUMAN_WALL" {
                    return Err(DbError::Conflict {
                        code: "run_state_not_waiting_human_wall",
                        message: format!(
                            "Bot run {resolved_run_id} is in state {current_state}, not WAITING_HUMAN_WALL"
                        ),
                    });
                }
                let changed = tx.execute(
                    "UPDATE bot_runs SET state = ?3, updated_at = ?4, finished_at = ?4 \
                     WHERE run_id = ?1 AND bot_id = ?2 AND state = 'WAITING_HUMAN_WALL'",
                    params![resolved_run_id, canonical_id, target_state, now],
                )?;
                if changed > 0 {
                    tx.execute(
                        "DELETE FROM desk_flags WHERE key = ?1",
                        [format!("routine_run_input:{resolved_run_id}")],
                    )?;
                }
                let step_state = if target_state == "DONE" {
                    "succeeded"
                } else {
                    "failed"
                };
                tx.execute(
                    "UPDATE bot_run_steps SET state = ?2, ended_at = COALESCE(ended_at, ?3) \
                     WHERE run_id = ?1 AND ended_at IS NULL",
                    params![resolved_run_id, step_state, now],
                )?;
                let event_type = if target_state == "DONE" {
                    "bot.run.completed"
                } else {
                    "bot.run.cancelled"
                };
                let payload = json!({
                    "botId": canonical_id,
                    "runId": resolved_run_id,
                    "previousState": current_state,
                    "state": target_state,
                    "reason": format!("human_wall_{action}"),
                    "finishedAt": now,
                });
                append_bot_run_event_on_conn(
                    tx,
                    &resolved_run_id,
                    "bot.browser.wall_resolved",
                    &payload,
                    Some(now),
                )?;
                append_event_on_conn(tx, None, event_type, &payload)?;
                Ok(json!({
                    "ok": true,
                    "botId": canonical_id,
                    "action": action,
                    "runId": resolved_run_id,
                    "runState": target_state,
                }))
            })
        })
    }
}
