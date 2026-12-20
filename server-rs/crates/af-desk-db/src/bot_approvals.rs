use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use crate::channel_pairings::ct_eq_hex_64;
use crate::connectors::millis_to_iso_utc;
use crate::migrate::{DbError, DeskDb};
use crate::read_bots::get_bot_on_conn;
use crate::write::{append_event_on_conn, now_iso, now_millis, with_write_tx};

#[derive(Debug, Clone)]
pub struct BotApprovalCardsResult {
    pub cards: Vec<Value>,
    pub approvals: Vec<Value>,
}

#[derive(Debug, Clone)]
pub struct DenyBotApprovalInput<'a> {
    pub bot_id: Option<&'a str>,
    pub approval_id: &'a str,
    pub expected_payload_sha256: Option<&'a str>,
    pub expected_policy_epoch: Option<i64>,
    pub actor: &'a str,
    pub reason: Option<&'a str>,
}

#[derive(Debug, Clone)]
pub struct AttachPendingApprovalMetaInput<'a> {
    pub approval_id: &'a str,
    pub bot_id: &'a str,
    pub run_id: &'a str,
    pub action_id: &'a str,
    pub action_class: &'a str,
    pub payload_sha256: &'a str,
    pub policy_epoch: i64,
    pub tool_name: Option<&'a str>,
    pub target: Option<&'a str>,
    pub question_options: &'a [String],
    pub prompt: Option<&'a str>,
}

fn parse_string_array_json(raw: Option<&str>) -> Vec<String> {
    raw.and_then(|s| serde_json::from_str::<Vec<String>>(s).ok())
        .unwrap_or_default()
}

fn extract_question_options_from_args(args: Option<&Value>) -> Vec<String> {
    let Some(obj) = args.and_then(Value::as_object) else {
        return Vec::new();
    };
    obj.get("questionOptions")
        .or_else(|| obj.get("options"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn extract_explanation_from_args(args: Option<&Value>) -> Option<String> {
    let obj = args.and_then(Value::as_object)?;
    obj.get("botExplanation")
        .or_else(|| obj.get("prompt"))
        .or_else(|| obj.get("reason"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn build_actions_for_card(is_resume_run: bool) -> Vec<Value> {
    if is_resume_run {
        vec![
            json!({ "id": "answer", "action": "answer", "label": "Answer & Resume", "variant": "primary" }),
            json!({ "id": "deny", "action": "deny", "label": "Cancel", "variant": "danger" }),
        ]
    } else {
        vec![
            json!({ "id": "approve", "action": "approve", "label": "Approve", "variant": "primary" }),
            json!({ "id": "deny", "action": "deny", "label": "Deny", "variant": "danger" }),
        ]
    }
}

pub(crate) fn lookup_approval_question_options_on_conn(
    conn: &Connection,
    approval_id: &str,
) -> Result<Vec<String>, DbError> {
    let args_raw: Option<String> = conn
        .query_row(
            "SELECT args_json FROM bot_pending_actions WHERE approval_id = ?1 LIMIT 1",
            [approval_id],
            |r| r.get(0),
        )
        .optional()?;
    let parsed = args_raw
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    Ok(extract_question_options_from_args(parsed.as_ref()))
}

struct ApprovalJoinRow {
    approval_id: String,
    bot_id: String,
    bot_name: String,
    run_id: String,
    action_id: String,
    action_class: String,
    reversible: bool,
    tainted: bool,
    payload_sha256: String,
    policy_epoch: i64,
    status: String,
    created_at: i64,
    expires_ms: i64,
    approved_at: Option<i64>,
    consumed_at: Option<i64>,
    approved_by: Option<String>,
    channel: Option<String>,
    pending_tool_name: Option<String>,
    pending_target_value: Option<String>,
    pending_args_json: Option<String>,
    send_connector_id: Option<String>,
    send_kind: Option<String>,
    send_account_label: Option<String>,
    send_recipients_json: Option<String>,
    send_subject: Option<String>,
    send_body_preview: Option<String>,
    send_attachments_json: Option<String>,
    send_thread_id: Option<String>,
    send_payload_sha256: Option<String>,
    send_status: Option<String>,
}

fn row_to_card_json(row: ApprovalJoinRow) -> (Value, bool, bool) {
    let args_val = row
        .pending_args_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok());
    let question_options = extract_question_options_from_args(args_val.as_ref());
    let bot_explanation = extract_explanation_from_args(args_val.as_ref());

    let send_preview = if let (
        Some(conn_id),
        Some(kind),
        Some(account_label),
        Some(body_preview),
        Some(send_sha),
    ) = (
        row.send_connector_id,
        row.send_kind,
        row.send_account_label,
        row.send_body_preview,
        row.send_payload_sha256,
    ) {
        let recipients = parse_string_array_json(row.send_recipients_json.as_deref());
        let attachments = parse_string_array_json(row.send_attachments_json.as_deref());
        Some((
            kind.clone(),
            recipients.clone(),
            json!({
                "connectorId": conn_id,
                "kind": kind,
                "accountLabel": account_label,
                "recipientsOrTarget": recipients,
                "subject": row.send_subject,
                "bodyPreview": body_preview,
                "attachmentCount": attachments.len() as u64,
                "attachmentSha256s": attachments,
                "threadId": row.send_thread_id,
                "payloadSha256": send_sha,
            }),
        ))
    } else {
        None
    };

    let is_resume_run = row.action_class == "resume_run";
    let kind = if is_resume_run || !question_options.is_empty() {
        "question"
    } else {
        "approval"
    };
    let source = if is_resume_run {
        "needs_you_run"
    } else {
        "bot_approval"
    };

    let mut descriptor = json!({
        "tool": row
            .pending_tool_name
            .clone()
            .or_else(|| send_preview.as_ref().map(|(k, _, _)| format!("{k}.send")))
            .unwrap_or_else(|| row.action_id.clone()),
        "actionClass": row.action_class,
        "target": row
            .pending_target_value
            .clone()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| send_preview.as_ref().map(|(_, r, _)| r.join(", ")))
            .unwrap_or_default(),
    });
    if let Some((_, recipients, _)) = &send_preview {
        descriptor["recipientCount"] = json!(recipients.len() as u64);
    }

    let send_is_pending = row.send_status.as_deref() == Some("pending");
    let send_preview_val = send_preview.map(|(_, _, val)| val);
    let mut card = json!({
        "approvalId": row.approval_id,
        "cardId": format!("apr:{}", row.approval_id),
        "kind": kind,
        "botId": row.bot_id,
        "botName": row.bot_name,
        "runId": row.run_id,
        "actionId": row.action_id,
        "actionClass": row.action_class,
        "descriptor": descriptor,
        "reversible": row.reversible,
        "tainted": row.tainted,
        "payloadSha256": row.payload_sha256,
        "policyEpoch": row.policy_epoch,
        "status": row.status,
        "createdAt": row.created_at,
        "expiresAt": millis_to_iso_utc(row.expires_ms),
        "approvedAt": row.approved_at,
        "consumedAt": row.consumed_at,
        "approvedBy": row.approved_by,
        "channel": row.channel,
        "actions": build_actions_for_card(is_resume_run),
        "source": source,
        "isAfItem": false,
        "questionOptions": question_options,
    });
    if let Some(expl) = bot_explanation {
        card["botExplanation"] = Value::String(expl);
    }
    if let Some(preview_val) = send_preview_val {
        card["sendPreview"] = preview_val;
    }

    let is_actionable = row.consumed_at.is_none()
        && (row.status == "pending" || (row.status == "approved" && send_is_pending));
    (card, is_actionable, is_resume_run)
}

pub(crate) struct DeniedApproval<'a> {
    pub approval_id: &'a str,
    pub bot_id: &'a str,
    pub run_id: &'a str,
    pub action_id: &'a str,
    pub actor: &'a str,
    pub reason: Option<&'a str>,
}

pub(crate) fn deny_bot_approval_on_tx(
    tx: &Connection,
    denied: &DeniedApproval<'_>,
    now: i64,
) -> Result<(), DbError> {
    let aid = denied.approval_id;
    let eff_actor = denied.actor;
    let updated = tx.execute(
        "UPDATE bot_approvals SET status = 'denied', approved_by = ?2 \
         WHERE approval_id = ?1 AND status IN ('pending', 'approved') AND consumed_at IS NULL",
        params![aid, eff_actor],
    )?;
    if updated != 1 {
        return Err(DbError::Conflict {
            code: "approval_already_consumed",
            message: format!("Approval {aid} is no longer deniable"),
        });
    }
    let _ = tx.execute(
        "UPDATE outbound_send_approvals SET status = 'rejected' \
         WHERE approval_id = ?1 AND status = 'pending'",
        [aid],
    );
    let _ = tx.execute(
        "UPDATE personal_action_approvals \
         SET state = 'rejected', outcome_code = 'operator_denied', \
             payload_json = NULL, completed_at = ?2, updated_at = ?2 \
         WHERE approval_id = ?1 AND state IN ('proposed', 'pending_approval')",
        params![aid, now],
    );
    let _ = tx.execute(
        "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?2 \
         WHERE approval_id = ?1 AND status = 'waiting'",
        params![aid, now],
    );
    let _ = tx.execute(
        "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 \
         WHERE run_id = ?1 AND state IN ('WAITING_APPROVAL', 'NEEDS_YOU')",
        params![denied.run_id, now],
    );
    append_event_on_conn(
        tx,
        None,
        "bot.approval.denied",
        &json!({
            "approvalId": aid,
            "botId": denied.bot_id,
            "runId": denied.run_id,
            "actionId": denied.action_id,
            "actor": eff_actor,
            "reason": denied.reason.map(str::trim).filter(|s| !s.is_empty()),
        }),
    )?;
    Ok(())
}

impl DeskDb {
    pub fn list_bot_approval_cards(
        &self,
        bot_id: Option<&str>,
        status_filter: Option<&str>,
        default_pending_approvals: bool,
    ) -> Result<BotApprovalCardsResult, DbError> {
        let now = now_millis();
        let bid_input = bot_id.map(str::trim).filter(|s| !s.is_empty());
        let status_norm = status_filter.map(str::trim).filter(|s| !s.is_empty());

        self.with_conn(|conn| {
            let resolved_bid = bid_input.map(|raw| {
                get_bot_on_conn(conn, raw)
                    .ok()
                    .and_then(|b| {
                        b.get("botId")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                    })
                    .unwrap_or_else(|| raw.to_string())
            });

            let mut stmt = conn.prepare(
                "SELECT a.approval_id, a.bot_id, COALESCE(b.display_name, a.bot_id), a.run_id, \
                        a.action_id, a.action_class, a.reversible, a.tainted, a.payload_sha256, \
                        a.policy_epoch, a.status, a.created_at, a.expires_at, a.approved_at, \
                        a.consumed_at, a.approved_by, a.channel, \
                        p.tool_name, p.target_value, p.args_json, \
                        o.connector_id, o.kind, o.account_label, o.recipients_json, o.subject, \
                        o.body_preview, o.attachments_json, o.thread_id, o.payload_sha256, o.status \
                 FROM bot_approvals a \
                 LEFT JOIN bots b ON b.bot_id = a.bot_id \
                 LEFT JOIN bot_pending_actions p ON p.approval_id = a.approval_id \
                 LEFT JOIN outbound_send_approvals o ON o.approval_id = a.approval_id \
                 WHERE (?1 IS NULL OR a.bot_id = ?1) \
                 ORDER BY a.created_at DESC LIMIT 200",
            )?;
            let rows = stmt
                .query_map([resolved_bid.as_deref()], |r| {
                    Ok(ApprovalJoinRow {
                        approval_id: r.get(0)?,
                        bot_id: r.get(1)?,
                        bot_name: r.get(2)?,
                        run_id: r.get(3)?,
                        action_id: r.get(4)?,
                        action_class: r.get(5)?,
                        reversible: r.get::<_, i64>(6)? != 0,
                        tainted: r.get::<_, i64>(7)? != 0,
                        payload_sha256: r.get(8)?,
                        policy_epoch: r.get(9)?,
                        status: r.get(10)?,
                        created_at: r.get(11)?,
                        expires_ms: r.get(12)?,
                        approved_at: r.get(13)?,
                        consumed_at: r.get(14)?,
                        approved_by: r.get(15)?,
                        channel: r.get(16)?,
                        pending_tool_name: r.get(17)?,
                        pending_target_value: r.get(18)?,
                        pending_args_json: r.get(19)?,
                        send_connector_id: r.get(20)?,
                        send_kind: r.get(21)?,
                        send_account_label: r.get(22)?,
                        send_recipients_json: r.get(23)?,
                        send_subject: r.get(24)?,
                        send_body_preview: r.get(25)?,
                        send_attachments_json: r.get(26)?,
                        send_thread_id: r.get(27)?,
                        send_payload_sha256: r.get(28)?,
                        send_status: r.get(29)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut cards = Vec::new();
            let mut approvals = Vec::new();
            let mut active_resume_run_ids = std::collections::HashSet::new();

            for row in rows {
                let row_status = row.status.clone();
                let expires_ms = row.expires_ms;
                let run_id = row.run_id.clone();
                let (card, is_actionable, is_resume_run) = row_to_card_json(row);

                let include_in_approvals = match status_norm {
                    Some("all") => true,
                    Some(st) => row_status == st,
                    None if default_pending_approvals => row_status == "pending",
                    None => true,
                };
                if include_in_approvals {
                    approvals.push(card.clone());
                }

                let include_in_cards = match status_norm {
                    Some("all") | Some("pending") | None => is_actionable && expires_ms > now,
                    Some(st) => row_status == st,
                };
                if include_in_cards {
                    if is_resume_run {
                        active_resume_run_ids.insert(run_id);
                    }
                    cards.push(card);
                }
            }

            if matches!(status_norm, Some("all") | Some("pending") | None) {
                let mut ny_stmt = conn.prepare(
                    "SELECT r.run_id, r.bot_id, COALESCE(b.display_name, r.bot_id), r.domain, \
                            r.policy_epoch, r.created_at \
                     FROM bot_runs r \
                     LEFT JOIN bots b ON b.bot_id = r.bot_id \
                     WHERE r.state = 'NEEDS_YOU' AND (?1 IS NULL OR r.bot_id = ?1) \
                     ORDER BY r.updated_at DESC LIMIT 100",
                )?;
                let ny_rows = ny_stmt
                    .query_map([resolved_bid.as_deref()], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, String>(3)?,
                            r.get::<_, i64>(4)?,
                            r.get::<_, i64>(5)?,
                        ))
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                for (run_id, bot_id, bot_name, domain, policy_epoch, created_at) in ny_rows {
                    if active_resume_run_ids.contains(&run_id) {
                        continue;
                    }
                    let synthetic_id = format!("needs_you:{run_id}");
                    cards.push(json!({
                        "cardId": synthetic_id,
                        "approvalId": format!("needs_you:{run_id}"),
                        "kind": "question",
                        "botId": bot_id,
                        "botName": bot_name,
                        "runId": run_id,
                        "descriptor": {
                            "tool": domain,
                            "actionClass": "resume_run",
                            "target": run_id,
                        },
                        "payloadSha256": "0".repeat(64),
                        "policyEpoch": policy_epoch,
                        "status": "pending",
                        "createdAt": created_at,
                        "expiresAt": millis_to_iso_utc(now + 600_000),
                        "actions": build_actions_for_card(true),
                        "source": "needs_you_run",
                        "isAfItem": false,
                        "questionOptions": [],
                    }));
                }
            }

            Ok(BotApprovalCardsResult { cards, approvals })
        })
    }

    pub fn attach_pending_approval_meta(
        &self,
        input: &AttachPendingApprovalMetaInput<'_>,
    ) -> Result<(), DbError> {
        let has_options = !input.question_options.is_empty();
        let has_meta = has_options
            || input
                .tool_name
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            || input.target.map(str::trim).is_some_and(|s| !s.is_empty())
            || input.prompt.map(str::trim).is_some_and(|s| !s.is_empty());
        if !has_meta {
            return Ok(());
        }
        let now = now_millis();
        let tool_name = input
            .tool_name
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(input.action_id);
        let target_val = input
            .target
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(input.run_id);
        let mut args_obj = serde_json::Map::new();
        if has_options {
            args_obj.insert("questionOptions".to_string(), json!(input.question_options));
        }
        if let Some(prompt) = input.prompt.map(str::trim).filter(|s| !s.is_empty()) {
            args_obj.insert(
                "botExplanation".to_string(),
                Value::String(prompt.to_string()),
            );
        }
        let args_json = serde_json::to_string(&Value::Object(args_obj))?;

        self.with_conn(|conn| {
            let run_exists: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM bot_runs WHERE run_id = ?1)",
                [input.run_id],
                |r| r.get(0),
            )?;
            if !run_exists {
                return Ok(());
            }
            with_write_tx(conn, |tx| {
                let pending_action_id = format!("pa_{}", input.approval_id);
                tx.execute(
                    "INSERT INTO bot_pending_actions \
                     (action_id, approval_id, bot_id, run_id, conversation_id, tool_name, \
                      action_class, target_kind, target_value, args_json, payload_sha256, \
                      policy_epoch, status, created_at, updated_at) \
                     VALUES (?1, ?2, ?3, ?4, NULL, ?5, ?6, 'run', ?7, ?8, ?9, ?10, 'waiting', ?11, ?11) \
                     ON CONFLICT(approval_id) DO UPDATE SET \
                      tool_name = excluded.tool_name, \
                      target_value = excluded.target_value, \
                      args_json = excluded.args_json, \
                      updated_at = excluded.updated_at",
                    params![
                        pending_action_id,
                        input.approval_id,
                        input.bot_id,
                        input.run_id,
                        tool_name,
                        input.action_class,
                        target_val,
                        args_json,
                        input.payload_sha256,
                        input.policy_epoch,
                        now,
                    ],
                )?;
                Ok(())
            })
        })
    }

    pub fn lookup_bot_approval_run_id(&self, approval_id: &str) -> Result<Option<String>, DbError> {
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT run_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                [approval_id],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn deny_bot_approval(&self, input: &DenyBotApprovalInput<'_>) -> Result<Value, DbError> {
        let aid = input.approval_id.trim();
        if aid.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_approval_id",
                message: "approvalId must be non-empty".to_string(),
            });
        }
        let actor = input.actor.trim();
        let eff_actor = if actor.is_empty() {
            "local-human"
        } else {
            actor
        };
        if let Some(exp_sha) = input.expected_payload_sha256.map(str::trim)
            && (exp_sha.len() != 64
                || !exp_sha
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        {
            return Err(DbError::InvalidInput {
                code: "invalid_payload_sha256",
                message: "expectedPayloadSha256 must be 64 lowercase hex characters".to_string(),
            });
        }
        let now = now_millis();

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                struct DenyRow {
                    bot_id: String,
                    run_id: String,
                    action_id: String,
                    payload_sha256: String,
                    policy_epoch: i64,
                    status: String,
                    consumed_at: Option<i64>,
                    channel: Option<String>,
                    outbound_status: Option<String>,
                }
                let row: Option<DenyRow> = tx
                    .query_row(
                        "SELECT a.bot_id, a.run_id, a.action_id, a.payload_sha256, a.policy_epoch, \
                                a.status, a.consumed_at, a.channel, o.status \
                         FROM bot_approvals a \
                         LEFT JOIN outbound_send_approvals o ON o.approval_id = a.approval_id \
                         WHERE a.approval_id = ?1 LIMIT 1",
                        [aid],
                        |r| {
                            Ok(DenyRow {
                                bot_id: r.get(0)?,
                                run_id: r.get(1)?,
                                action_id: r.get(2)?,
                                payload_sha256: r.get(3)?,
                                policy_epoch: r.get(4)?,
                                status: r.get(5)?,
                                consumed_at: r.get(6)?,
                                channel: r.get(7)?,
                                outbound_status: r.get(8)?,
                            })
                        },
                    )
                    .optional()?;
                let Some(rec) = row else {
                    return Err(DbError::NotFound {
                        code: "approval_not_found",
                        message: format!("Approval {aid} not found"),
                    });
                };

                if let Some(req_bid) = input.bot_id.map(str::trim).filter(|s| !s.is_empty()) {
                    let resolved_bid = get_bot_on_conn(tx, req_bid)
                        .ok()
                        .and_then(|b| {
                            b.get("botId")
                                .and_then(Value::as_str)
                                .map(ToString::to_string)
                        })
                        .unwrap_or_else(|| req_bid.to_string());
                    if rec.bot_id != resolved_bid {
                        return Err(DbError::Conflict {
                            code: "approval_bot_mismatch",
                            message: "Approval does not belong to requested bot".to_string(),
                        });
                    }
                }
                if rec
                    .channel
                    .as_deref()
                    .is_some_and(|ch| ch.eq_ignore_ascii_case("email"))
                {
                    return Err(DbError::Forbidden {
                        code: "email_approval_channel_forbidden",
                        message: "Approvals over email channel are forbidden".to_string(),
                    });
                }
                if let Some(exp_sha) = input.expected_payload_sha256.map(str::trim)
                    && !ct_eq_hex_64(&rec.payload_sha256, exp_sha)
                {
                    return Err(DbError::Conflict {
                        code: "payload_hash_mismatch",
                        message: "expectedPayloadSha256 does not match approval digest".to_string(),
                    });
                }
                if let Some(exp_epoch) = input.expected_policy_epoch
                    && rec.policy_epoch != exp_epoch
                {
                    return Err(DbError::Conflict {
                        code: "policy_epoch_mismatch",
                        message: "expectedPolicyEpoch does not match approval epoch".to_string(),
                    });
                }

                let deniable_approved =
                    rec.status == "approved" && rec.outbound_status.as_deref() == Some("pending");
                if (rec.status != "pending" && !deniable_approved) || rec.consumed_at.is_some() {
                    return Err(DbError::Conflict {
                        code: "approval_already_consumed",
                        message: format!("Approval {aid} cannot be denied (status={})", rec.status),
                    });
                }

                deny_bot_approval_on_tx(
                    tx,
                    &DeniedApproval {
                        approval_id: aid,
                        bot_id: &rec.bot_id,
                        run_id: &rec.run_id,
                        action_id: &rec.action_id,
                        actor: eff_actor,
                        reason: input.reason,
                    },
                    now,
                )?;
                Ok(json!({
                    "ok": true,
                    "approvalId": aid,
                    "botId": rec.bot_id,
                    "runId": rec.run_id,
                    "actionId": rec.action_id,
                    "status": "denied",
                }))
            })
        })
    }

    pub fn settle_session_inbox_request(
        &self,
        session_id: &str,
        request_id: &str,
        response_payload: &Value,
    ) -> Result<Value, DbError> {
        let sid = session_id.trim();
        let req_id = request_id.trim();
        if sid.is_empty() || req_id.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_request",
                message: "session_id and requestId must be non-empty".to_string(),
            });
        }
        let kind = response_payload
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if !matches!(kind, "approval" | "answer" | "cancel") {
            return Err(DbError::InvalidInput {
                code: "invalid_runtime_response",
                message: "response.kind must be approval, answer, or cancel".to_string(),
            });
        }
        let target_status = match kind {
            "cancel" => "dismissed",
            "approval"
                if response_payload.get("decision").and_then(Value::as_str) == Some("deny") =>
            {
                "dismissed"
            }
            _ => "resolved",
        };
        let now = now_iso();
        let res_str = serde_json::to_string(response_payload)?;

        self.with_conn(|conn| {
            with_write_tx(conn, |tx| {
                let exists: Option<Option<String>> = tx
                    .query_row(
                        "SELECT archived_at FROM sessions WHERE id = ?1 LIMIT 1",
                        [sid],
                        |r| r.get(0),
                    )
                    .optional()?;
                let Some(archived_at) = exists else {
                    return Err(DbError::NotFound {
                        code: "session_not_found",
                        message: format!("Session {sid} not found"),
                    });
                };
                if archived_at.is_some() {
                    return Err(DbError::Conflict {
                        code: "session_archived",
                        message: format!("Session {sid} is archived"),
                    });
                }

                let updated = tx.execute(
                    "UPDATE inbox_items \
                     SET status = ?3, resolution = ?4, resolved_at = ?5, updated_at = ?5 \
                     WHERE session_id = ?1 AND request_id = ?2 AND status = 'open' \
                       AND id NOT LIKE 'af:%'",
                    params![sid, req_id, target_status, res_str, now],
                )?;
                let seq = append_event_on_conn(
                    tx,
                    Some(sid),
                    "session.request.responded",
                    &json!({
                        "sessionId": sid,
                        "requestId": req_id,
                        "response": response_payload,
                        "settledInboxCount": updated,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "requestId": req_id,
                    "status": target_status,
                    "settledInboxCount": updated,
                }))
            })
        })
    }
}
