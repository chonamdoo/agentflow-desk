use chrono::{DateTime, Duration, SecondsFormat, Utc};
use rusqlite::{OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::channel_pairings::{CHANNEL_PROVIDERS, PairedChannelRecord, ct_eq_hex_64};
use crate::migrate::{DbError, DeskDb};
use crate::write::{append_event_on_conn, new_uuid, now_millis, with_write_tx};

pub const DEFAULT_CHANNEL_TICKET_TTL_MS: i64 = 15 * 60_000;
pub const DEFAULT_BOT_TICKET_TTL_MS: i64 = 5 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChannelActionTicketRecord {
    pub action_id: String,
    pub record_id: String,
    pub provider: String,
    pub channel_id: String,
    pub project: String,
    pub run: String,
    pub action_key: String,
    pub op: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_index: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub choice_key: Option<String>,
    pub created_at: String,
    pub expires_at: String,
    pub consumed_at: Option<String>,
}

#[derive(Debug, Clone)]
pub struct CreateChannelTicketInput {
    pub record_id: String,
    pub provider: String,
    pub channel_id: String,
    pub project: String,
    pub run: String,
    pub action_key: String,
    pub op: String,
    pub choice_index: Option<u32>,
    pub choice_key: Option<String>,
    pub ttl_ms: Option<i64>,
}

#[derive(Debug, Clone)]
pub struct IssueBotActionTicketInput {
    pub approval_id: String,
    pub action: String,
    pub payload_sha256: String,
    pub policy_epoch: i64,
    pub channel: String,
    pub device_binding: String,
    pub nonce: String,
    pub mac: String,
    pub ttl_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotActionTicketRecord {
    pub ticket_id: String,
    pub card_id: String,
    pub approval_id: String,
    pub action: String,
    pub payload_sha256: String,
    pub bot_id: String,
    pub policy_epoch: i64,
    pub channel: String,
    pub device_binding: String,
    pub exp: i64,
    pub nonce: String,
    pub mac: String,
    pub status: String,
    pub consumed_at: Option<i64>,
}

fn format_iso(dt: DateTime<Utc>) -> String {
    dt.to_rfc3339_opts(SecondsFormat::Millis, true)
}

fn is_lower_hex_64(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn map_channel_ticket_row(r: &Row<'_>) -> rusqlite::Result<ChannelActionTicketRecord> {
    let choice_idx: Option<i64> = r.get(8)?;
    Ok(ChannelActionTicketRecord {
        action_id: r.get(0)?,
        record_id: r.get(1)?,
        provider: r.get(2)?,
        channel_id: r.get(3)?,
        project: r.get(4)?,
        run: r.get(5)?,
        action_key: r.get(6)?,
        op: r.get(7)?,
        choice_index: choice_idx.and_then(|v| u32::try_from(v).ok()),
        choice_key: r.get(9)?,
        created_at: r.get(10)?,
        expires_at: r.get(11)?,
        consumed_at: r.get(12)?,
    })
}

fn map_bot_ticket_row(r: &Row<'_>) -> rusqlite::Result<BotActionTicketRecord> {
    Ok(BotActionTicketRecord {
        ticket_id: r.get(0)?,
        card_id: r.get(1)?,
        approval_id: r.get(2)?,
        action: r.get(3)?,
        payload_sha256: r.get(4)?,
        bot_id: r.get(5)?,
        policy_epoch: r.get(6)?,
        channel: r.get(7)?,
        device_binding: r.get(8)?,
        exp: r.get(9)?,
        nonce: r.get(10)?,
        mac: r.get(11)?,
        status: r.get(12)?,
        consumed_at: r.get(13)?,
    })
}

impl DeskDb {
    pub fn list_channel_tickets(&self) -> Result<Vec<ChannelActionTicketRecord>, DbError> {
        self.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                        op, choice_index, choice_key, created_at, expires_at, consumed_at \
                 FROM channel_action_tickets \
                 WHERE status != 'revoked' \
                 ORDER BY created_at DESC, action_id ASC",
            )?;
            let rows = stmt
                .query_map([], map_channel_ticket_row)?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
    }

    pub fn get_channel_ticket(
        &self,
        action_id: &str,
    ) -> Result<Option<ChannelActionTicketRecord>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                        op, choice_index, choice_key, created_at, expires_at, consumed_at \
                 FROM channel_action_tickets \
                 WHERE action_id = ?1 AND status != 'revoked'",
                [action_id],
                map_channel_ticket_row,
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn get_channel_ticket_with_status(
        &self,
        action_id: &str,
    ) -> Result<Option<(ChannelActionTicketRecord, String)>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                        op, choice_index, choice_key, created_at, expires_at, consumed_at, status \
                 FROM channel_action_tickets \
                 WHERE action_id = ?1",
                [action_id],
                |r| {
                    let rec = map_channel_ticket_row(r)?;
                    let status: String = r.get(13)?;
                    Ok((rec, status))
                },
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn create_channel_ticket(
        &self,
        input: &CreateChannelTicketInput,
    ) -> Result<ChannelActionTicketRecord, DbError> {
        let provider = input.provider.trim().to_ascii_lowercase();
        if !CHANNEL_PROVIDERS.contains(&provider.as_str()) {
            return Err(DbError::InvalidInput {
                code: "invalid_provider",
                message: format!("Unsupported channel provider '{}'", input.provider),
            });
        }
        let op = input.op.trim().to_ascii_lowercase();
        if !matches!(op.as_str(), "approve" | "decide") {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_op",
                message: "op must be 'approve' or 'decide'".to_string(),
            });
        }
        let record_id = input.record_id.trim();
        let channel_id = input.channel_id.trim();
        let project = input.project.trim();
        let run = input.run.trim();
        let action_key = input.action_key.trim();
        if record_id.is_empty()
            || channel_id.is_empty()
            || project.is_empty()
            || run.is_empty()
            || action_key.is_empty()
        {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_fields",
                message: "recordId, channelId, project, run, and actionKey must be non-empty"
                    .to_string(),
            });
        }

        let now_dt = Utc::now();
        let ttl = input
            .ttl_ms
            .unwrap_or(DEFAULT_CHANNEL_TICKET_TTL_MS)
            .clamp(5_000, 24 * 60 * 60_000);
        let exp_dt = now_dt + Duration::milliseconds(ttl);
        let created_at = format_iso(now_dt);
        let expires_at = format_iso(exp_dt);
        let action_id = format!("tkt_{}", new_uuid());
        let choice_idx = input.choice_index.map(i64::from);
        let choice_key = input
            .choice_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                tx.execute(
                    "INSERT INTO channel_action_tickets \
                     (action_id, record_id, provider, channel_id, project, run, action_key, \
                      op, choice_index, choice_key, status, created_at, expires_at) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, 'pending', ?11, ?12)",
                    params![
                        action_id, record_id, provider, channel_id, project, run, action_key, op,
                        choice_idx, choice_key, created_at, expires_at
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "channel_ticket.created",
                    &json!({
                        "actionId": action_id,
                        "provider": provider,
                        "project": project,
                        "run": run,
                    }),
                )?;
                Ok(ChannelActionTicketRecord {
                    action_id,
                    record_id: record_id.to_string(),
                    provider,
                    channel_id: channel_id.to_string(),
                    project: project.to_string(),
                    run: run.to_string(),
                    action_key: action_key.to_string(),
                    op,
                    choice_index: input.choice_index,
                    choice_key,
                    created_at,
                    expires_at,
                    consumed_at: None,
                })
            })
        })
    }

    pub fn consume_channel_ticket(
        &self,
        action_id: &str,
    ) -> Result<ChannelActionTicketRecord, DbError> {
        let now_dt = Utc::now();
        let now_iso = format_iso(now_dt);
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let existing: Option<(String, String)> = tx
                    .query_row(
                        "SELECT status, expires_at FROM channel_action_tickets WHERE action_id = ?1",
                        [action_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((status, expires_at)) = existing else {
                    return Err(DbError::NotFound {
                        code: "ticket_not_found",
                        message: "Channel action ticket not found".to_string(),
                    });
                };
                if status != "pending" {
                    return Err(DbError::Conflict {
                        code: "ticket_already_consumed",
                        message: format!("Ticket is already {status}"),
                    });
                }
                if DateTime::parse_from_rfc3339(&expires_at)
                    .map(|dt| dt.with_timezone(&Utc) < now_dt)
                    .unwrap_or(true)
                {
                    return Err(DbError::Conflict {
                        code: "ticket_expired",
                        message: "Channel action ticket has expired".to_string(),
                    });
                }
                tx.execute(
                    "UPDATE channel_action_tickets \
                     SET status = 'consumed', consumed_at = ?2 \
                     WHERE action_id = ?1 AND status = 'pending'",
                    params![action_id, now_iso],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "channel_ticket.consumed",
                    &json!({ "actionId": action_id }),
                )?;
                tx.query_row(
                    "SELECT action_id, record_id, provider, channel_id, project, run, action_key, \
                            op, choice_index, choice_key, created_at, expires_at, consumed_at \
                     FROM channel_action_tickets WHERE action_id = ?1",
                    [action_id],
                    map_channel_ticket_row,
                )
                .map_err(Into::into)
            })
        })
    }

    pub fn revoke_channel_ticket(&self, action_id: &str) -> Result<bool, DbError> {
        let now_iso = format_iso(Utc::now());
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let changed = tx.execute(
                    "UPDATE channel_action_tickets \
                     SET status = 'revoked', revoked_at = ?2 \
                     WHERE action_id = ?1 AND status != 'revoked'",
                    params![action_id, now_iso],
                )?;
                if changed > 0 {
                    append_event_on_conn(
                        tx,
                        None,
                        "channel_ticket.revoked",
                        &json!({ "actionId": action_id }),
                    )?;
                }
                Ok(changed > 0)
            })
        })
    }

    pub fn find_active_channel_pairing(
        &self,
        provider: &str,
        sender_id: &str,
    ) -> Result<Option<PairedChannelRecord>, DbError> {
        let list = self.list_channel_pairings()?;
        let now_dt = Utc::now();
        let prov_norm = provider.trim().to_ascii_lowercase();
        let sender_norm = sender_id.trim();
        let matched = list.pairings.into_iter().find(|p| {
            p.provider.eq_ignore_ascii_case(&prov_norm)
                && p.sender_id == sender_norm
                && p.revoked_at.is_none()
                && DateTime::parse_from_rfc3339(&p.expires_at)
                    .map(|dt| dt.with_timezone(&Utc) > now_dt)
                    .unwrap_or(false)
        });
        Ok(matched)
    }

    pub fn issue_bot_action_ticket(
        &self,
        input: &IssueBotActionTicketInput,
    ) -> Result<BotActionTicketRecord, DbError> {
        if !matches!(input.action.as_str(), "approve" | "deny") {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_action",
                message: "action must be 'approve' or 'deny'".to_string(),
            });
        }
        if !is_lower_hex_64(&input.payload_sha256) {
            return Err(DbError::InvalidInput {
                code: "invalid_payload_sha256",
                message: "payloadSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        if !is_lower_hex_64(&input.mac) {
            return Err(DbError::InvalidInput {
                code: "invalid_ticket_mac",
                message: "mac must be 64 lowercase hex characters".to_string(),
            });
        }
        if input.policy_epoch < 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_policy_epoch",
                message: "policyEpoch must be >= 1".to_string(),
            });
        }
        let now = now_millis();
        let ttl = input
            .ttl_ms
            .unwrap_or(DEFAULT_BOT_TICKET_TTL_MS)
            .clamp(5_000, 30 * 60_000);
        let exp = now + ttl;
        let ticket_id = format!("btkt_{}", new_uuid());
        let card_id = format!("card:{}", input.approval_id);

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let row: Option<(String, String, i64, String, i64)> = tx
                    .query_row(
                        "SELECT bot_id, payload_sha256, policy_epoch, status, expires_at \
                         FROM bot_approvals WHERE approval_id = ?1",
                        [&input.approval_id],
                        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                    )
                    .optional()?;
                let Some((bot_id, db_sha, db_epoch, db_status, db_exp)) = row else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Bot approval not found".to_string(),
                    });
                };
                if db_status != "pending" {
                    return Err(DbError::Conflict {
                        code: "approval_not_pending",
                        message: format!("Bot approval is already {db_status}"),
                    });
                }
                if now > db_exp {
                    return Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Bot approval has expired".to_string(),
                    });
                }
                if !ct_eq_hex_64(&db_sha, &input.payload_sha256) {
                    return Err(DbError::Conflict {
                        code: "payload_hash_mismatch",
                        message: "payloadSha256 does not match approval digest".to_string(),
                    });
                }
                if db_epoch != input.policy_epoch {
                    return Err(DbError::Conflict {
                        code: "policy_epoch_mismatch",
                        message: "policyEpoch does not match approval epoch".to_string(),
                    });
                }

                tx.execute(
                    "INSERT INTO action_tickets \
                     (ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                      policy_epoch, channel, device_binding, exp, nonce, mac, status) \
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, 'pending')",
                    params![
                        ticket_id,
                        card_id,
                        input.approval_id,
                        input.action,
                        input.payload_sha256,
                        bot_id,
                        input.policy_epoch,
                        input.channel,
                        input.device_binding,
                        exp,
                        input.nonce,
                        input.mac
                    ],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot_ticket.issued",
                    &json!({
                        "ticketId": ticket_id,
                        "approvalId": input.approval_id,
                        "action": input.action,
                    }),
                )?;
                Ok(BotActionTicketRecord {
                    ticket_id,
                    card_id,
                    approval_id: input.approval_id.clone(),
                    action: input.action.clone(),
                    payload_sha256: input.payload_sha256.clone(),
                    bot_id,
                    policy_epoch: input.policy_epoch,
                    channel: input.channel.clone(),
                    device_binding: input.device_binding.clone(),
                    exp,
                    nonce: input.nonce.clone(),
                    mac: input.mac.clone(),
                    status: "pending".to_string(),
                    consumed_at: None,
                })
            })
        })
    }

    pub fn load_bot_action_ticket(
        &self,
        ticket_id: &str,
    ) -> Result<Option<BotActionTicketRecord>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                        policy_epoch, channel, device_binding, exp, nonce, mac, status, consumed_at \
                 FROM action_tickets WHERE ticket_id = ?1",
                [ticket_id],
                map_bot_ticket_row,
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn consume_bot_action_ticket(
        &self,
        ticket_id: &str,
        presented_mac: &str,
        actor: &str,
        reason: Option<&str>,
    ) -> Result<Value, DbError> {
        let now = now_millis();
        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let rec = tx
                    .query_row(
                        "SELECT ticket_id, card_id, approval_id, action, payload_sha256, bot_id, \
                                policy_epoch, channel, device_binding, exp, nonce, mac, status, consumed_at \
                         FROM action_tickets WHERE ticket_id = ?1",
                        [ticket_id],
                        map_bot_ticket_row,
                    )
                    .optional()?
                    .ok_or_else(|| DbError::NotFound {
                        code: "ticket_not_found",
                        message: "Action ticket not found".to_string(),
                    })?;
                if !ct_eq_hex_64(&rec.mac, presented_mac) {
                    return Err(DbError::Forbidden {
                        code: "invalid_ticket_mac",
                        message: "Action ticket MAC verification failed".to_string(),
                    });
                }
                if rec.device_binding != actor {
                    return Err(DbError::Forbidden {
                        code: "ticket_actor_mismatch",
                        message: "Action ticket is bound to a different actor".to_string(),
                    });
                }
                if rec.status != "pending" {
                    return Err(DbError::Conflict {
                        code: "ticket_already_consumed",
                        message: format!("Action ticket is already {}", rec.status),
                    });
                }
                if now > rec.exp {
                    return Err(DbError::Conflict {
                        code: "ticket_expired",
                        message: "Action ticket has expired".to_string(),
                    });
                }

                let appr_row: Option<(String, i64)> = tx
                    .query_row(
                        "SELECT status, expires_at FROM bot_approvals WHERE approval_id = ?1",
                        [&rec.approval_id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                let Some((appr_status, appr_exp)) = appr_row else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: "Referenced bot approval not found".to_string(),
                    });
                };
                if appr_status != "pending" {
                    return Err(DbError::Conflict {
                        code: "approval_not_pending",
                        message: "Referenced bot approval is no longer pending".to_string(),
                    });
                }
                if now > appr_exp {
                    return Err(DbError::Conflict {
                        code: "approval_expired",
                        message: "Referenced bot approval has expired".to_string(),
                    });
                }

                let next_approval_status = if rec.action == "approve" {
                    "approved"
                } else {
                    "denied"
                };
                let updated_approval = tx.execute(
                    "UPDATE bot_approvals \
                     SET status = ?2, approved_at = ?3, approved_by = ?4, channel = ?5 \
                     WHERE approval_id = ?1 AND status = 'pending' AND payload_sha256 = ?6 \
                       AND policy_epoch = ?7 AND expires_at >= ?8",
                    params![
                        rec.approval_id,
                        next_approval_status,
                        now,
                        actor,
                        rec.channel,
                        rec.payload_sha256,
                        rec.policy_epoch,
                        now
                    ],
                )?;
                if updated_approval == 0 {
                    return Err(DbError::Conflict {
                        code: "approval_not_pending",
                        message: "Referenced bot approval is no longer pending or changed".to_string(),
                    });
                }
                if next_approval_status == "denied" {
                    let _ = tx.execute(
                        "UPDATE outbound_send_approvals SET status = 'rejected' \
                         WHERE approval_id = ?1 AND status = 'pending'",
                        [&rec.approval_id],
                    );
                }
                tx.execute(
                    "UPDATE action_tickets SET status = 'consumed', consumed_at = ?2 \
                     WHERE ticket_id = ?1 AND status = 'pending'",
                    params![ticket_id, now],
                )?;
                append_event_on_conn(
                    tx,
                    None,
                    "bot_ticket.dispatched",
                    &json!({
                        "ticketId": ticket_id,
                        "approvalId": rec.approval_id,
                        "action": rec.action,
                        "status": next_approval_status,
                        "reason": reason,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "ticketId": ticket_id,
                    "approvalId": rec.approval_id,
                    "action": rec.action,
                    "status": next_approval_status,
                    "consumedAt": now,
                }))
            })
        })
    }
}
