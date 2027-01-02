use std::collections::{BTreeMap, HashSet};

use rusqlite::{Connection, OptionalExtension, TransactionBehavior, params};
use serde_json::{Value, json};

use crate::read_bots::get_bot_on_conn;
use crate::skill_script_approvals::{card_details, is_skill_script_action};
use crate::{BotsDb, RejectPersonalActionFn};
use af_desk_db_core::DbError;
use af_desk_db_core::ct_eq_hex_64;
use af_desk_db_core::millis_to_iso_utc;
use af_desk_db_core::{allowed_projects_param, bot_in_allowed_projects};
use af_desk_db_core::{append_event_on_conn, new_uuid, now_iso, now_millis, with_write_tx};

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

#[derive(Debug, Clone)]
pub struct CreateLiveSessionQuestionInput<'a> {
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub request_id: &'a str,
    pub title: &'a str,
    pub body: &'a str,
    pub questions: &'a [Value],
    pub provider_asks_questions: fn(&str) -> bool,
}

#[derive(Debug, Clone)]
pub struct LiveSessionQuestionCreated {
    pub inbox_id: String,
    pub item_id: String,
    pub thread_id: String,
}

#[derive(Debug, Clone)]
pub struct ConsumeLiveSessionQuestionInput<'a> {
    pub session_id: &'a str,
    pub turn_id: &'a str,
    pub request_id: &'a str,
    pub inbox_id: &'a str,
    pub item_id: &'a str,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConsumedLiveSessionQuestion {
    Answered(BTreeMap<String, Vec<String>>),
    Cancelled,
    Expired(Option<String>),
    Unavailable,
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
        vec![json!({ "id": "deny", "action": "deny", "label": "Cancel", "variant": "danger" })]
    } else {
        vec![
            json!({ "id": "approve", "action": "approve", "label": "Approve", "variant": "primary" }),
            json!({ "id": "deny", "action": "deny", "label": "Deny", "variant": "danger" }),
        ]
    }
}

pub fn lookup_approval_question_options_on_conn(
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
    pending_result_json: Option<String>,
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
    if let Some(result_val) = row
        .pending_result_json
        .as_deref()
        .and_then(|s| serde_json::from_str::<Value>(s).ok())
    {
        card["result"] = result_val;
    }
    if let Some(details) = card_details(&row.action_id, args_val.as_ref()) {
        card["skillScript"] = details;
    }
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
    reject_personal_action: RejectPersonalActionFn,
) -> Result<(), DbError> {
    let aid = denied.approval_id.trim();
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
    reject_personal_action(tx, aid, eff_actor, now)?;
    let _ = tx.execute(
        "UPDATE bot_pending_actions SET status = 'denied', updated_at = ?2 \
         WHERE approval_id = ?1 AND status = 'waiting'",
        params![aid, now],
    );
    if !is_skill_script_action(denied.action_id) {
        let cancelled = tx.execute(
            "UPDATE bot_runs SET state = 'CANCELLED', updated_at = ?2, finished_at = ?2 \
             WHERE run_id = ?1 AND state IN ('WAITING_APPROVAL', 'NEEDS_YOU', 'AWAITING_SIGNOFF')",
            params![denied.run_id, now],
        )?;
        if cancelled > 0 {
            tx.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [format!("routine_run_input:{}", denied.run_id)],
            )?;
        }
    }
    crate::document_drafts::cancel_document_draft_for_approval_on_tx(tx, aid, now)?;
    crate::project_improvement::sync_improvement_selection_denied_on_tx(tx, aid, now)?;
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

impl BotsDb<'_> {
    pub fn list_bot_approval_cards(
        &self,
        bot_id: Option<&str>,
        status_filter: Option<&str>,
        default_pending_approvals: bool,
        allowed_project_ids: Option<&[String]>,
    ) -> Result<BotApprovalCardsResult, DbError> {
        let allowed = allowed_projects_param(allowed_project_ids);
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

            let mut stmt = conn.prepare(&format!(
                "SELECT a.approval_id, a.bot_id, COALESCE(b.display_name, a.bot_id), a.run_id, \
                        a.action_id, a.action_class, a.reversible, a.tainted, a.payload_sha256, \
                        a.policy_epoch, a.status, a.created_at, a.expires_at, a.approved_at, \
                        a.consumed_at, a.approved_by, a.channel, \
                        p.tool_name, p.target_value, p.args_json, p.result_json, \
                        o.connector_id, o.kind, o.account_label, o.recipients_json, o.subject, \
                        o.body_preview, o.attachments_json, o.thread_id, o.payload_sha256, o.status \
                 FROM bot_approvals a \
                 LEFT JOIN bots b ON b.bot_id = a.bot_id \
                 LEFT JOIN bot_pending_actions p ON p.approval_id = a.approval_id \
                 LEFT JOIN outbound_send_approvals o ON o.approval_id = a.approval_id \
                 WHERE (?1 IS NULL OR a.bot_id = ?1) AND {} \
                 ORDER BY a.created_at DESC LIMIT 200",
                bot_in_allowed_projects("a.bot_id", 2)
            ))?;
            let rows = stmt
                .query_map(params![resolved_bid, allowed], |r| {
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
                        pending_result_json: r.get(20)?,
                        send_connector_id: r.get(21)?,
                        send_kind: r.get(22)?,
                        send_account_label: r.get(23)?,
                        send_recipients_json: r.get(24)?,
                        send_subject: r.get(25)?,
                        send_body_preview: r.get(26)?,
                        send_attachments_json: r.get(27)?,
                        send_thread_id: r.get(28)?,
                        send_payload_sha256: r.get(29)?,
                        send_status: r.get(30)?,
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
                let mut ny_stmt = conn.prepare(&format!(
                    "SELECT r.run_id, r.bot_id, COALESCE(b.display_name, r.bot_id), r.domain, \
                            r.policy_epoch, r.created_at \
                     FROM bot_runs r \
                     LEFT JOIN bots b ON b.bot_id = r.bot_id \
                     WHERE r.state = 'NEEDS_YOU' AND (?1 IS NULL OR r.bot_id = ?1) AND {} \
                     ORDER BY r.updated_at DESC LIMIT 100",
                    bot_in_allowed_projects("r.bot_id", 2)
                ))?;
                let ny_rows = ny_stmt
                    .query_map(params![resolved_bid, allowed], |r| {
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
                let aid = input.approval_id.trim();
                let pending_action_id = format!("pa_{aid}");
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
                        aid,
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
        let aid = approval_id.trim();
        self.with_conn(|conn| {
            conn.query_row(
                "SELECT run_id FROM bot_approvals WHERE approval_id = ?1 LIMIT 1",
                [aid],
                |r| r.get(0),
            )
            .optional()
            .map_err(Into::into)
        })
    }

    pub fn deny_bot_approval(&self, input: &DenyBotApprovalInput<'_>) -> Result<Value, DbError> {
        self.deny_bot_approval_as(input, false)
    }

    pub fn deny_bot_approval_as(
        &self,
        input: &DenyBotApprovalInput<'_>,
        caller_is_owner: bool,
    ) -> Result<Value, DbError> {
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
                        "SELECT a.bot_id, a.run_id, a.action_id, a.payload_sha256, \
                                a.policy_epoch, a.status, a.consumed_at, a.channel, o.status \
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
                if crate::project_improvement::is_improvement_approval_on_conn(tx, aid)?
                    && !caller_is_owner
                {
                    return Err(DbError::Forbidden {
                        code: "owner_required",
                        message: "Only the local owner can deny improvement approvals.".to_string(),
                    });
                }
                let is_signoff_or_doc_draft =
                    crate::document_drafts::is_signoff_or_doc_draft_approval_on_conn(tx, aid)?;
                if !caller_is_owner && is_signoff_or_doc_draft {
                    return Err(DbError::Forbidden {
                        code: "owner_required",
                        message: "Only the Nara owner can deny document draft approvals."
                            .to_string(),
                    });
                }
                if is_signoff_or_doc_draft {
                    match crate::document_drafts::lookup_document_draft_by_approval_on_conn(
                        tx,
                        &rec.bot_id,
                        aid,
                    ) {
                        Ok(_)
                        | Err(DbError::Conflict {
                            code:
                                "document_draft_deliverable_missing"
                                | "document_draft_deliverable_mismatch"
                                | "document_draft_metadata_corrupted",
                            ..
                        }) => {}
                        Err(err) => return Err(err),
                    }
                } else {
                    let _ = crate::document_drafts::lookup_document_draft_by_approval_on_conn(
                        tx,
                        &rec.bot_id,
                        aid,
                    )?;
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
                    self.deps.reject_personal_action,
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
        let sid = validate_request_identifier(session_id, "session_id")?;
        let req_id = validate_request_identifier(request_id, "requestId")?;
        let validated = parse_runtime_response(response_payload)?;
        let target_status = validated.target_status();
        let canonical_response = validated.to_canonical_json();
        let res_str = serde_json::to_string(&canonical_response)?;
        let now = now_iso();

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

                struct InboxRequestRow {
                    id: String,
                    kind: String,
                    status: String,
                    item_id: Option<String>,
                    resolution: Option<String>,
                    title: String,
                }

                let mut stmt = tx.prepare(
                    "SELECT id, kind, status, item_id, resolution, title \
                     FROM inbox_items \
                     WHERE session_id = ?1 AND request_id = ?2 \
                     ORDER BY created_at ASC, id ASC",
                )?;
                let rows = stmt
                    .query_map(params![sid, req_id], |r| {
                        Ok(InboxRequestRow {
                            id: r.get(0)?,
                            kind: r.get(1)?,
                            status: r.get(2)?,
                            item_id: r.get(3)?,
                            resolution: r.get(4)?,
                            title: r.get(5)?,
                        })
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                drop(stmt);

                if rows.is_empty() {
                    return Err(DbError::NotFound {
                        code: "request_not_found",
                        message: format!("Session request {req_id} not found"),
                    });
                }
                if let Some(af_row) = rows.iter().find(|r| r.id.starts_with("af:")) {
                    return Err(DbError::Conflict {
                        code: "af_inbox_read_only",
                        message: format!(
                            "Inbox item {} is managed by af and read-only",
                            af_row.id
                        ),
                    });
                }
                let open_rows: Vec<&InboxRequestRow> =
                    rows.iter().filter(|r| r.status == "open").collect();
                if open_rows.len() > 1 {
                    return Err(DbError::Conflict {
                        code: "ambiguous_session_request",
                        message: format!("Multiple open inbox items match request {req_id}"),
                    });
                }

                let row = if let Some(open_row) = open_rows.first() {
                    *open_row
                } else {
                    rows.last().expect("non-empty rows")
                };
                match row.kind.as_str() {
                    "question" => {
                        if !matches!(
                            validated,
                            ValidatedRuntimeResponse::Answer { .. }
                                | ValidatedRuntimeResponse::Cancel
                        ) {
                            return Err(DbError::InvalidInput {
                                code: "invalid_runtime_response",
                                message: "question request requires answer or cancel response"
                                    .to_string(),
                            });
                        }
                    }
                    "approval" => {
                        if !matches!(
                            validated,
                            ValidatedRuntimeResponse::Approval { .. }
                                | ValidatedRuntimeResponse::Cancel
                        ) {
                            return Err(DbError::InvalidInput {
                                code: "invalid_runtime_response",
                                message: "approval request requires approval or cancel response"
                                    .to_string(),
                            });
                        }
                    }
                    other => {
                        return Err(DbError::Conflict {
                            code: "unsupported_inbox_kind",
                            message: format!(
                                "Inbox item {} of kind '{other}' cannot be settled via session respond",
                                row.id
                            ),
                        });
                    }
                }

                let linked_question_item = if row.kind == "question"
                    && let Some(item_id) = row.item_id.as_deref()
                {
                    let item_row: Option<(String, String, String, String, String)> = tx
                        .query_row(
                            "SELECT kind, status, thread_id, turn_id, data FROM items \
                             WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                            params![sid, item_id],
                            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
                        )
                        .optional()?;
                    let Some((item_kind, item_status, item_thread_id, item_turn_id, raw_data)) =
                        item_row
                    else {
                        return Err(DbError::Conflict {
                            code: "question_item_missing",
                            message: format!("Linked question item {item_id} not found"),
                        });
                    };
                    if item_kind != "user_question" {
                        return Err(DbError::Conflict {
                            code: "unsupported_inbox_kind",
                            message: format!(
                                "Linked item {item_id} of kind '{item_kind}' is not a user_question"
                            ),
                        });
                    }
                    let item_data: Value = serde_json::from_str(&raw_data)?;
                    if let Some(item_req_id) = item_data.get("requestId").and_then(Value::as_str)
                        && item_req_id != req_id
                    {
                        return Err(DbError::Conflict {
                            code: "request_id_mismatch",
                            message: "Linked question item requestId does not match requestId"
                                .to_string(),
                        });
                    }
                    if let ValidatedRuntimeResponse::Answer { ref answers } = validated {
                        let Some(questions) =
                            item_data.get("questions").and_then(Value::as_array)
                        else {
                            return Err(DbError::InvalidInput {
                                code: "invalid_question_schema",
                                message: "Linked question item is missing questions schema"
                                    .to_string(),
                            });
                        };
                        validate_answers_against_questions(answers, questions)?;
                    }
                    Some((
                        item_id.to_string(),
                        item_status,
                        item_thread_id,
                        item_turn_id,
                        item_data,
                    ))
                } else {
                    None
                };

                if row.status != "open" {
                    let stored_matches = row
                        .resolution
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
                        .and_then(|val| parse_runtime_response(&val).ok())
                        .is_some_and(|stored| stored.to_canonical_json() == canonical_response);
                    if row.status == target_status && stored_matches {
                        let existing_seq: i64 = tx
                            .query_row(
                                "SELECT seq FROM events \
                                 WHERE session_id = ?1 AND type = 'session.request.responded' \
                                   AND json_extract(payload, '$.requestId') = ?2 \
                                 ORDER BY seq DESC LIMIT 1",
                                params![sid, req_id],
                                |r| r.get(0),
                            )
                            .optional()?
                            .unwrap_or(0);
                        return Ok(json!({
                            "ok": true,
                            "seq": existing_seq,
                            "sessionId": sid,
                            "requestId": req_id,
                            "status": row.status,
                            "settledInboxCount": 0,
                            "idempotentReplay": true,
                            "runtimeResumed": false,
                        }));
                    }
                    return Err(DbError::Conflict {
                        code: "request_already_settled",
                        message: format!(
                            "Session request {req_id} was already settled with a different response"
                        ),
                    });
                }

                if let Some((ref item_id, ref item_status, _, ref item_turn_id, _)) =
                    linked_question_item
                {
                    if item_status != "in_progress" {
                        return Err(DbError::Conflict {
                            code: "request_already_settled",
                            message: format!(
                                "Linked question item {item_id} is no longer in progress"
                            ),
                        });
                    }
                    let turn_status: Option<String> = tx
                        .query_row(
                            "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                            params![sid, item_turn_id],
                            |r| r.get(0),
                        )
                        .optional()?;
                    if !matches!(turn_status.as_deref(), Some("running" | "starting")) {
                        return Err(DbError::Conflict {
                            code: "turn_not_active",
                            message: format!("Turn {item_turn_id} is no longer active"),
                        });
                    }
                }

                let is_work_request = row.id.starts_with(self.deps.work_request_prefix);
                if row.kind == "approval" && target_status == "resolved" && !is_work_request {
                    af_desk_db_core::validation::validate_inbox_approval(tx, Some(sid), row.item_id.as_deref(), Some(req_id), &row.title)?;
                }

                let updated = tx.execute(
                    "UPDATE inbox_items \
                     SET status = ?3, resolution = ?4, resolved_at = ?5, updated_at = ?5 \
                     WHERE id = ?1 AND session_id = ?2 AND status = 'open' \
                       AND id NOT LIKE 'af:%'",
                    params![row.id, sid, target_status, res_str, now],
                )?;
                if updated != 1 {
                    return Err(DbError::Conflict {
                        code: "request_already_settled",
                        message: format!("Session request {req_id} could not be settled"),
                    });
                }
                if is_work_request {
                    (self.deps.apply_work_answer)(tx, sid, req_id, &canonical_response)?;
                }

                if let Some((item_id, _, item_thread_id, item_turn_id, mut item_data)) =
                    linked_question_item
                {
                    let item_status = if matches!(validated, ValidatedRuntimeResponse::Cancel) {
                        "cancelled"
                    } else {
                        "completed"
                    };
                    if let Some(obj) = item_data.as_object_mut() {
                        obj.insert("status".to_string(), Value::String(item_status.to_string()));
                        obj.insert("response".to_string(), canonical_response.clone());
                        if let ValidatedRuntimeResponse::Answer { ref answers } = validated {
                            obj.insert("answers".to_string(), json!(answers));
                        }
                    }
                    let updated_item_data = serde_json::to_string(&item_data)?;
                    tx.execute(
                        "UPDATE items \
                         SET status = ?3, data = ?4, updated_at = ?5 \
                         WHERE session_id = ?1 AND id = ?2 AND kind = 'user_question'",
                        params![sid, item_id, item_status, updated_item_data, now],
                    )?;
                    (self.deps.sync_item_search_by_id)(&tx, sid, &item_id)?;
                    append_event_on_conn(
                        tx,
                        Some(sid),
                        "agent.item.completed",
                        &json!({
                            "type": "item.completed",
                            "sessionId": sid,
                            "threadId": item_thread_id,
                            "turnId": item_turn_id,
                            "item": item_data,
                        }),
                    )?;
                }

                if let Ok(updated_inbox) = (self.deps.get_inbox_item)(tx, &row.id) {
                    append_event_on_conn(
                        tx,
                        None,
                        "inbox.updated",
                        &json!({
                            "id": row.id,
                            "status": target_status,
                            "item": updated_inbox,
                        }),
                    )?;
                }

                let seq = append_event_on_conn(
                    tx,
                    Some(sid),
                    "session.request.responded",
                    &json!({
                        "sessionId": sid,
                        "requestId": req_id,
                        "inboxId": row.id,
                        "itemId": row.item_id,
                        "response": canonical_response,
                        "settledInboxCount": updated,
                        "runtimeResumed": false,
                    }),
                )?;
                Ok(json!({
                    "ok": true,
                    "seq": seq,
                    "sessionId": sid,
                    "requestId": req_id,
                    "status": target_status,
                    "settledInboxCount": updated,
                    "idempotentReplay": false,
                    "runtimeResumed": false,
                }))
            })
        })
    }

    pub fn create_live_session_user_question_unless_estopped(
        &self,
        input: &CreateLiveSessionQuestionInput<'_>,
    ) -> Result<(LiveSessionQuestionCreated, i64), DbError> {
        self.create_live_session_user_question_unless_closed(input, || false)
    }

    pub fn create_live_session_user_question_unless_closed(
        &self,
        input: &CreateLiveSessionQuestionInput<'_>,
        is_closed: impl FnOnce() -> bool,
    ) -> Result<(LiveSessionQuestionCreated, i64), DbError> {
        let sid = validate_request_identifier(input.session_id, "session_id")?;
        let tid = validate_request_identifier(input.turn_id, "turn_id")?;
        let req_id = validate_request_identifier(input.request_id, "requestId")?;
        validate_question_schema(input.questions)?;
        let title = input.title.trim();
        let body = input.body.trim();
        if title.is_empty() || body.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: "Question title and body must be non-empty".to_string(),
            });
        }
        let now = now_iso();
        let item_id = format!("item-uq-{}", new_uuid());
        let inbox_id = format!("inb-uq-{}", new_uuid());

        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let estop_raw: Option<String> = tx
            .query_row(
                "SELECT value FROM desk_flags WHERE key = 'estop' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        let estop_active = estop_raw
            .as_deref()
            .is_some_and(|v| matches!(v, "1" | "true" | "on"));
        let created_estop_epoch = crate::write_bots::estop_epoch_on_conn(&tx)?;
        let session = (self.deps.get_session)(&tx, sid)?;
        if !session.is_af_bound() && estop_active {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: "Emergency stop is active; new user questions are blocked".to_string(),
            });
        }
        if session.archived_at.is_some() {
            return Err(DbError::Conflict {
                code: "session_archived",
                message: format!("Session {sid} is archived"),
            });
        }
        if !(input.provider_asks_questions)(&session.provider) {
            return Err(DbError::Conflict {
                code: "unsupported_provider",
                message: format!(
                    "{} sessions cannot ask the user a question",
                    session.provider
                ),
            });
        }

        let turn_row: Option<(String, String)> = tx
            .query_row(
                "SELECT thread_id, status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![sid, tid],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((thread_id, turn_status)) = turn_row else {
            return Err(DbError::NotFound {
                code: "turn_not_found",
                message: format!("Turn {tid} not found for session {sid}"),
            });
        };
        if !matches!(turn_status.as_str(), "running" | "starting") {
            return Err(DbError::Conflict {
                code: "turn_not_active",
                message: format!("Turn {tid} is not active"),
            });
        }
        if is_closed() {
            return Err(DbError::Conflict {
                code: "turn_not_active",
                message: format!("Turn {tid} is already closing"),
            });
        }

        let existing_inbox: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM inbox_items WHERE session_id = ?1 AND request_id = ?2 LIMIT 1",
                params![sid, req_id],
                |r| r.get(0),
            )
            .optional()?;
        if existing_inbox.is_some() {
            return Err(DbError::Conflict {
                code: "duplicate_session_request",
                message: format!("Session request {req_id} already exists"),
            });
        }
        let existing_item: Option<i64> = tx
            .query_row(
                "SELECT 1 FROM items \
                 WHERE session_id = ?1 AND kind = 'user_question' \
                   AND json_extract(data, '$.requestId') = ?2 LIMIT 1",
                params![sid, req_id],
                |r| r.get(0),
            )
            .optional()?;
        if existing_item.is_some() {
            return Err(DbError::Conflict {
                code: "duplicate_session_request",
                message: format!("Question item for request {req_id} already exists"),
            });
        }

        let next_pos: i64 = tx.query_row(
            "SELECT COALESCE(MAX(position), 0) + 1 FROM items WHERE session_id = ?1",
            [sid],
            |r| r.get(0),
        )?;
        let item_json = json!({
            "id": item_id,
            "kind": "user_question",
            "status": "in_progress",
            "requestId": req_id,
            "questions": input.questions,
        });
        let item_data_str = serde_json::to_string(&item_json)?;
        tx.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, ?2, ?3, ?4, ?5, 'user_question', 'in_progress', ?6, ?7, ?7)",
            params![sid, item_id, thread_id, tid, next_pos, item_data_str, now],
        )?;
        (self.deps.sync_item_search_by_id)(&tx, sid, &item_id)?;
        tx.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, thread_id, item_id, request_id, attempts, created_at, updated_at) \
             VALUES (?1, 'question', 'open', 'high', 'needs_you', ?2, ?3, ?4, ?5, ?6, ?7, ?8, 1, ?9, ?9)",
            params![
                inbox_id,
                title,
                body,
                session.project_id,
                sid,
                thread_id,
                item_id,
                req_id,
                now
            ],
        )?;
        let inbox_item = (self.deps.get_inbox_item)(&tx, &inbox_id)?;
        append_event_on_conn(
            &tx,
            Some(sid),
            "agent.item.started",
            &json!({
                "type": "item.started",
                "sessionId": sid,
                "threadId": thread_id,
                "turnId": tid,
                "item": item_json,
            }),
        )?;
        append_event_on_conn(&tx, None, "inbox.created", &json!({ "item": inbox_item }))?;
        tx.commit()?;
        Ok((
            LiveSessionQuestionCreated {
                inbox_id,
                item_id,
                thread_id,
            },
            created_estop_epoch,
        ))
    }

    pub fn consume_settled_live_session_question(
        &self,
        input: &ConsumeLiveSessionQuestionInput<'_>,
    ) -> Result<ConsumedLiveSessionQuestion, DbError> {
        let sid = validate_request_identifier(input.session_id, "session_id")?;
        let tid = validate_request_identifier(input.turn_id, "turn_id")?;
        let req_id = validate_request_identifier(input.request_id, "requestId")?;
        let inbox_id = validate_request_identifier(input.inbox_id, "inbox_id")?;
        let item_id = validate_request_identifier(input.item_id, "item_id")?;
        let now = now_iso();

        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let session = match (self.deps.get_session)(&tx, sid) {
            Ok(s) => s,
            Err(_) => return Ok(ConsumedLiveSessionQuestion::Unavailable),
        };
        if session.archived_at.is_some() {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        }
        let turn_status: Option<String> = tx
            .query_row(
                "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![sid, tid],
                |r| r.get(0),
            )
            .optional()?;
        if !matches!(turn_status.as_deref(), Some("running" | "starting")) {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        }

        let inbox_row: Option<(String, Option<String>)> = tx
            .query_row(
                "SELECT status, resolution FROM inbox_items \
                 WHERE id = ?1 AND session_id = ?2 AND request_id = ?3 \
                   AND item_id = ?4 AND kind = 'question' AND id NOT LIKE 'af:%' LIMIT 1",
                params![inbox_id, sid, req_id, item_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        let Some((inbox_status, raw_resolution)) = inbox_row else {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        };
        if inbox_status == "dismissed" {
            let res_val = raw_resolution
                .as_deref()
                .and_then(|s| serde_json::from_str::<Value>(s).ok());
            let kind = res_val
                .as_ref()
                .and_then(|v| v.get("kind"))
                .and_then(Value::as_str);
            return match kind {
                Some("cancel") => Ok(ConsumedLiveSessionQuestion::Cancelled),
                Some("expired") => {
                    let reason = res_val
                        .as_ref()
                        .and_then(|v| v.get("reason"))
                        .and_then(Value::as_str)
                        .map(ToString::to_string);
                    Ok(ConsumedLiveSessionQuestion::Expired(reason))
                }
                _ => Ok(ConsumedLiveSessionQuestion::Unavailable),
            };
        }
        if inbox_status != "resolved" {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        }

        let item_raw: Option<String> = tx
            .query_row(
                "SELECT data FROM items \
                 WHERE session_id = ?1 AND id = ?2 AND turn_id = ?3 AND kind = 'user_question' LIMIT 1",
                params![sid, item_id, tid],
                |r| r.get(0),
            )
            .optional()?;
        let Some(raw_item_data) = item_raw else {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        };
        let mut item_data: Value = serde_json::from_str(&raw_item_data)?;
        if item_data.get("requestId").and_then(Value::as_str) != Some(req_id) {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        }
        if item_data.get("providerConsumedAt").is_some() {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        }

        let Some(res_val) = raw_resolution
            .as_deref()
            .and_then(|s| serde_json::from_str::<Value>(s).ok())
        else {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        };
        let ValidatedRuntimeResponse::Answer { answers } = parse_runtime_response(&res_val)? else {
            return Ok(ConsumedLiveSessionQuestion::Cancelled);
        };
        let Some(questions) = item_data.get("questions").and_then(Value::as_array) else {
            return Ok(ConsumedLiveSessionQuestion::Unavailable);
        };
        validate_answers_against_questions(&answers, questions)?;

        if let Some(obj) = item_data.as_object_mut() {
            obj.insert("providerConsumedAt".to_string(), Value::String(now.clone()));
        }
        let updated_item_data = serde_json::to_string(&item_data)?;
        tx.execute(
            "UPDATE items SET data = ?4, updated_at = ?5 \
             WHERE session_id = ?1 AND id = ?2 AND turn_id = ?3 AND kind = 'user_question'",
            params![sid, item_id, tid, updated_item_data, now],
        )?;
        tx.commit()?;
        Ok(ConsumedLiveSessionQuestion::Answered(answers))
    }

    pub fn expire_live_session_questions(
        &self,
        session_id: &str,
        turn_id: &str,
        request_id: Option<&str>,
        reason: &str,
    ) -> Result<Vec<String>, DbError> {
        self.expire_live_session_questions_matching(session_id, turn_id, request_id, reason, |_| {
            true
        })
    }

    pub fn expire_live_session_questions_matching(
        &self,
        session_id: &str,
        turn_id: &str,
        request_id: Option<&str>,
        reason: &str,
        includes: impl Fn(&str) -> bool,
    ) -> Result<Vec<String>, DbError> {
        let sid = session_id.trim();
        let tid = turn_id.trim();
        if sid.is_empty() || tid.is_empty() {
            return Ok(Vec::new());
        }

        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let mut rows = if let Some(req_id) = request_id {
            let mut stmt = tx.prepare(
                "SELECT inbox_items.session_id, items.turn_id, inbox_items.id, items.id, \
                        items.thread_id, inbox_items.request_id, items.data \
                 FROM inbox_items \
                 INNER JOIN items \
                   ON items.session_id = inbox_items.session_id \
                  AND items.id = inbox_items.item_id \
                 WHERE inbox_items.session_id = ?1 \
                   AND inbox_items.kind = 'question' \
                   AND inbox_items.status = 'open' \
                   AND inbox_items.id NOT LIKE 'af:%' \
                   AND inbox_items.request_id = ?3 \
                   AND items.turn_id = ?2 \
                   AND items.kind = 'user_question' \
                   AND items.status = 'in_progress' \
                 ORDER BY inbox_items.created_at ASC, inbox_items.id ASC",
            )?;
            stmt.query_map(params![sid, tid, req_id], map_open_live_question_row)?
                .collect::<Result<Vec<_>, _>>()?
        } else {
            let mut stmt = tx.prepare(
                "SELECT inbox_items.session_id, items.turn_id, inbox_items.id, items.id, \
                        items.thread_id, inbox_items.request_id, items.data \
                 FROM inbox_items \
                 INNER JOIN items \
                   ON items.session_id = inbox_items.session_id \
                  AND items.id = inbox_items.item_id \
                 WHERE inbox_items.session_id = ?1 \
                   AND inbox_items.kind = 'question' \
                   AND inbox_items.status = 'open' \
                   AND inbox_items.id NOT LIKE 'af:%' \
                   AND inbox_items.request_id IS NOT NULL \
                   AND items.turn_id = ?2 \
                   AND items.kind = 'user_question' \
                   AND items.status = 'in_progress' \
                 ORDER BY inbox_items.created_at ASC, inbox_items.id ASC",
            )?;
            stmt.query_map(params![sid, tid], map_open_live_question_row)?
                .collect::<Result<Vec<_>, _>>()?
        };

        rows.retain(|row| includes(&row.inbox_id));
        let expired_req_ids =
            expire_open_live_question_rows_on_tx(&tx, rows, reason, self.deps.get_inbox_item)?;
        tx.commit()?;
        Ok(expired_req_ids)
    }

    pub fn expire_orphaned_live_session_questions_on_boot(
        &self,
        reason: &str,
    ) -> Result<Vec<String>, DbError> {
        let mut guard = self.lock_raw()?;
        self.touch_access_time();
        let tx = guard.transaction_with_behavior(TransactionBehavior::Immediate)?;

        let rows = {
            let mut stmt = tx.prepare(
                "SELECT inbox_items.session_id, items.turn_id, inbox_items.id, items.id, \
                        items.thread_id, inbox_items.request_id, items.data \
                 FROM inbox_items \
                 INNER JOIN items \
                   ON items.session_id = inbox_items.session_id \
                  AND items.id = inbox_items.item_id \
                 WHERE inbox_items.kind = 'question' \
                   AND inbox_items.status = 'open' \
                   AND inbox_items.id NOT LIKE 'af:%' \
                   AND inbox_items.request_id IS NOT NULL \
                   AND items.kind = 'user_question' \
                   AND items.status = 'in_progress' \
                   AND NOT EXISTS ( \
                       SELECT 1 FROM turns \
                       WHERE turns.session_id = items.session_id \
                         AND turns.id = items.turn_id \
                         AND turns.status IN ('running', 'starting') \
                   ) \
                 ORDER BY inbox_items.created_at ASC, inbox_items.id ASC",
            )?;
            stmt.query_map([], map_open_live_question_row)?
                .collect::<Result<Vec<_>, _>>()?
        };

        let expired_req_ids =
            expire_open_live_question_rows_on_tx(&tx, rows, reason, self.deps.get_inbox_item)?;
        tx.commit()?;
        Ok(expired_req_ids)
    }
}

struct OpenLiveQuestionRow {
    session_id: String,
    turn_id: String,
    inbox_id: String,
    item_id: String,
    thread_id: String,
    request_id: String,
    raw_data: String,
}

fn map_open_live_question_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<OpenLiveQuestionRow> {
    Ok(OpenLiveQuestionRow {
        session_id: r.get(0)?,
        turn_id: r.get(1)?,
        inbox_id: r.get(2)?,
        item_id: r.get(3)?,
        thread_id: r.get(4)?,
        request_id: r.get(5)?,
        raw_data: r.get(6)?,
    })
}

fn expire_open_live_question_rows_on_tx(
    tx: &Connection,
    rows: Vec<OpenLiveQuestionRow>,
    reason: &str,
    get_inbox_item: crate::GetInboxItemFn,
) -> Result<Vec<String>, DbError> {
    if rows.is_empty() {
        return Ok(Vec::new());
    }
    let now = now_iso();
    let resolution_str = serde_json::to_string(&json!({
        "kind": "expired",
        "reason": reason,
    }))?;
    let mut expired_req_ids = Vec::with_capacity(rows.len());
    for row in rows {
        let updated = tx.execute(
            "UPDATE inbox_items \
             SET status = 'dismissed', resolution = ?3, resolved_at = ?4, updated_at = ?4 \
             WHERE id = ?1 AND session_id = ?2 AND status = 'open' AND id NOT LIKE 'af:%'",
            params![row.inbox_id, row.session_id, resolution_str, now],
        )?;
        if updated != 1 {
            continue;
        }
        let mut item_data: Value =
            serde_json::from_str(&row.raw_data).unwrap_or_else(|_| json!({}));
        if let Some(obj) = item_data.as_object_mut() {
            obj.insert("status".to_string(), Value::String("cancelled".to_string()));
        }
        let updated_item_data = serde_json::to_string(&item_data)?;
        tx.execute(
            "UPDATE items SET status = 'cancelled', data = ?3, updated_at = ?4 \
             WHERE session_id = ?1 AND id = ?2 AND kind = 'user_question'",
            params![row.session_id, row.item_id, updated_item_data, now],
        )?;
        append_event_on_conn(
            tx,
            Some(&row.session_id),
            "agent.item.completed",
            &json!({
                "type": "item.completed",
                "sessionId": row.session_id,
                "threadId": row.thread_id,
                "turnId": row.turn_id,
                "item": item_data,
            }),
        )?;
        if let Ok(updated_inbox) = get_inbox_item(tx, &row.inbox_id) {
            append_event_on_conn(
                tx,
                None,
                "inbox.updated",
                &json!({
                    "id": row.inbox_id,
                    "status": "dismissed",
                    "item": updated_inbox,
                }),
            )?;
        }
        expired_req_ids.push(row.request_id);
    }
    Ok(expired_req_ids)
}

const MAX_SESSION_REQUEST_ID_LEN: usize = 256;
const MAX_ANSWER_KEY_LEN: usize = 128;
const MAX_ANSWER_VALUE_BYTES: usize = 32_768;
const MAX_ANSWER_KEYS: usize = 64;
const MAX_ANSWER_VALUES_PER_KEY: usize = 64;

enum ValidatedRuntimeResponse {
    Approval {
        decision: String,
        message: Option<String>,
        decided_by: Option<String>,
    },
    Answer {
        answers: BTreeMap<String, Vec<String>>,
    },
    Cancel,
}

impl ValidatedRuntimeResponse {
    fn target_status(&self) -> &'static str {
        match self {
            Self::Cancel => "dismissed",
            Self::Approval { decision, .. } if decision == "deny" => "dismissed",
            _ => "resolved",
        }
    }

    fn to_canonical_json(&self) -> Value {
        match self {
            Self::Cancel => json!({ "kind": "cancel" }),
            Self::Answer { answers } => json!({
                "kind": "answer",
                "answers": answers,
            }),
            Self::Approval {
                decision,
                message,
                decided_by,
            } => {
                let mut map = serde_json::Map::new();
                map.insert("kind".to_string(), Value::String("approval".to_string()));
                map.insert("decision".to_string(), Value::String(decision.clone()));
                if let Some(msg) = message {
                    map.insert("message".to_string(), Value::String(msg.clone()));
                }
                if let Some(by) = decided_by {
                    map.insert("decidedBy".to_string(), Value::String(by.clone()));
                }
                Value::Object(map)
            }
        }
    }
}

fn validate_request_identifier<'a>(raw: &'a str, field: &str) -> Result<&'a str, DbError> {
    if raw.is_empty()
        || raw != raw.trim()
        || raw.len() > MAX_SESSION_REQUEST_ID_LEN
        || raw.chars().any(char::is_control)
    {
        return Err(DbError::InvalidInput {
            code: "invalid_request",
            message: format!("{field} must be a valid non-empty identifier"),
        });
    }
    Ok(raw)
}

fn parse_runtime_response(response_payload: &Value) -> Result<ValidatedRuntimeResponse, DbError> {
    let Some(obj) = response_payload.as_object() else {
        return Err(DbError::InvalidInput {
            code: "invalid_runtime_response",
            message: "response must be an object".to_string(),
        });
    };
    let kind = obj.get("kind").and_then(Value::as_str).unwrap_or("");
    match kind {
        "cancel" => Ok(ValidatedRuntimeResponse::Cancel),
        "approval" => {
            let Some(decision) = obj.get("decision").and_then(Value::as_str) else {
                return Err(DbError::InvalidInput {
                    code: "invalid_runtime_response",
                    message: "approval response requires decision".to_string(),
                });
            };
            if !matches!(decision, "allow_once" | "allow_session" | "deny") {
                return Err(DbError::InvalidInput {
                    code: "invalid_runtime_response",
                    message: "approval decision must be allow_once, allow_session, or deny"
                        .to_string(),
                });
            }
            let message = match obj.get("message") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s.clone()),
                _ => {
                    return Err(DbError::InvalidInput {
                        code: "invalid_runtime_response",
                        message: "approval message must be a string".to_string(),
                    });
                }
            };
            let decided_by = match obj.get("decidedBy") {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) if matches!(s.as_str(), "user" | "policy" | "pm") => {
                    Some(s.clone())
                }
                _ => {
                    return Err(DbError::InvalidInput {
                        code: "invalid_runtime_response",
                        message: "approval decidedBy must be user, policy, or pm".to_string(),
                    });
                }
            };
            Ok(ValidatedRuntimeResponse::Approval {
                decision: decision.to_string(),
                message,
                decided_by,
            })
        }
        "answer" => {
            let Some(answers_obj) = obj.get("answers").and_then(Value::as_object) else {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_answer",
                    message: "answer response requires a non-empty answers object".to_string(),
                });
            };
            if answers_obj.is_empty() || answers_obj.len() > MAX_ANSWER_KEYS {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_answer",
                    message: "answers must contain between 1 and 64 keys".to_string(),
                });
            }
            let mut answers = BTreeMap::new();
            for (key, raw_vals) in answers_obj {
                if key.is_empty()
                    || key != key.trim()
                    || key.len() > MAX_ANSWER_KEY_LEN
                    || key.chars().any(char::is_control)
                {
                    return Err(DbError::InvalidInput {
                        code: "invalid_question_answer",
                        message: "answer key must be a valid non-empty identifier".to_string(),
                    });
                }
                let Some(arr) = raw_vals.as_array() else {
                    return Err(DbError::InvalidInput {
                        code: "invalid_question_answer",
                        message: format!("answers.{key} must be a non-empty array of strings"),
                    });
                };
                if arr.is_empty() || arr.len() > MAX_ANSWER_VALUES_PER_KEY {
                    return Err(DbError::InvalidInput {
                        code: "invalid_question_answer",
                        message: format!("answers.{key} must contain between 1 and 64 entries"),
                    });
                }
                let mut vals = Vec::with_capacity(arr.len());
                for item in arr {
                    let Some(s) = item.as_str() else {
                        return Err(DbError::InvalidInput {
                            code: "invalid_question_answer",
                            message: format!("answers.{key} entries must be strings"),
                        });
                    };
                    if s.trim().is_empty() || s.contains('\0') || s.len() > MAX_ANSWER_VALUE_BYTES {
                        return Err(DbError::InvalidInput {
                            code: "invalid_question_answer",
                            message: format!(
                                "answers.{key} entries must be non-empty valid strings"
                            ),
                        });
                    }
                    vals.push(s.to_string());
                }
                answers.insert(key.clone(), vals);
            }
            Ok(ValidatedRuntimeResponse::Answer { answers })
        }
        _ => Err(DbError::InvalidInput {
            code: "invalid_runtime_response",
            message: "response.kind must be approval, answer, or cancel".to_string(),
        }),
    }
}

pub(crate) struct ValidatedQuestionRule {
    pub(crate) key: String,
    pub(crate) valid_option_ids: HashSet<String>,
    pub(crate) allow_free_text: bool,
    pub(crate) multi_select: bool,
}

pub(crate) fn validate_question_schema(
    questions: &[Value],
) -> Result<Vec<ValidatedQuestionRule>, DbError> {
    if questions.is_empty() || questions.len() > MAX_ANSWER_KEYS {
        return Err(DbError::InvalidInput {
            code: "invalid_question_schema",
            message: "Question item must define between 1 and 64 questions".to_string(),
        });
    }
    let mut expected_keys = HashSet::with_capacity(questions.len());
    let mut rules = Vec::with_capacity(questions.len());
    for q in questions {
        let Some(q_obj) = q.as_object() else {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: "Each question definition must be an object".to_string(),
            });
        };
        let Some(raw_key) = q_obj
            .get("id")
            .or_else(|| q_obj.get("key"))
            .and_then(Value::as_str)
        else {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: "Each question definition must have a non-empty id or key".to_string(),
            });
        };
        if raw_key.is_empty()
            || raw_key != raw_key.trim()
            || raw_key.len() > MAX_ANSWER_KEY_LEN
            || raw_key.chars().any(char::is_control)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: "Each question id must be a valid non-empty identifier".to_string(),
            });
        }
        if !expected_keys.insert(raw_key.to_string()) {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: format!("Duplicate question key '{raw_key}' in schema"),
            });
        }
        if let Some(q_text) = q_obj.get("question") {
            let Some(s) = q_text.as_str() else {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_schema",
                    message: format!("Question '{raw_key}' prompt must be a string"),
                });
            };
            if s.trim().is_empty() || s.contains('\0') || s.len() > MAX_ANSWER_VALUE_BYTES {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_schema",
                    message: format!(
                        "Question '{raw_key}' prompt must be a valid non-empty string"
                    ),
                });
            }
        }
        if let Some(hdr) = q_obj.get("header")
            && !hdr.is_null()
            && !hdr
                .as_str()
                .is_some_and(|s| !s.contains('\0') && s.len() <= MAX_ANSWER_VALUE_BYTES)
        {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: format!("Question '{raw_key}' header must be a valid string"),
            });
        }

        let mut valid_option_ids = HashSet::new();
        match q_obj.get("options") {
            None | Some(Value::Null) => {}
            Some(Value::Array(options)) => {
                if options.len() > MAX_ANSWER_VALUES_PER_KEY {
                    return Err(DbError::InvalidInput {
                        code: "invalid_question_schema",
                        message: format!("Question '{raw_key}' exceeds maximum option count"),
                    });
                }
                for opt in options {
                    match opt {
                        Value::String(s) => {
                            if s.is_empty()
                                || s != s.trim()
                                || s.len() > MAX_ANSWER_KEY_LEN
                                || s.chars().any(char::is_control)
                            {
                                return Err(DbError::InvalidInput {
                                    code: "invalid_question_schema",
                                    message: format!(
                                        "Question '{raw_key}' contains an invalid option string"
                                    ),
                                });
                            }
                            if !valid_option_ids.insert(s.clone()) {
                                return Err(DbError::InvalidInput {
                                    code: "invalid_question_schema",
                                    message: format!(
                                        "Duplicate option identifier in question '{raw_key}'"
                                    ),
                                });
                            }
                        }
                        Value::Object(o) => {
                            let opt_id = match o.get("id") {
                                None | Some(Value::Null) => None,
                                Some(Value::String(s)) => {
                                    if s.is_empty()
                                        || s != s.trim()
                                        || s.len() > MAX_ANSWER_KEY_LEN
                                        || s.chars().any(char::is_control)
                                    {
                                        return Err(DbError::InvalidInput {
                                            code: "invalid_question_schema",
                                            message: format!(
                                                "Question '{raw_key}' contains an invalid option id"
                                            ),
                                        });
                                    }
                                    Some(s.as_str())
                                }
                                Some(_) => {
                                    return Err(DbError::InvalidInput {
                                        code: "invalid_question_schema",
                                        message: format!(
                                            "Question '{raw_key}' option id must be a string"
                                        ),
                                    });
                                }
                            };
                            let opt_label = match o.get("label") {
                                None | Some(Value::Null) => None,
                                Some(Value::String(s)) => {
                                    if s.trim().is_empty()
                                        || s.contains('\0')
                                        || s.len() > MAX_ANSWER_VALUE_BYTES
                                    {
                                        return Err(DbError::InvalidInput {
                                            code: "invalid_question_schema",
                                            message: format!(
                                                "Question '{raw_key}' option label must be non-empty"
                                            ),
                                        });
                                    }
                                    Some(s.as_str())
                                }
                                Some(_) => {
                                    return Err(DbError::InvalidInput {
                                        code: "invalid_question_schema",
                                        message: format!(
                                            "Question '{raw_key}' option label must be a string"
                                        ),
                                    });
                                }
                            };
                            if let Some(desc) = o.get("description")
                                && !desc.is_null()
                                && !desc.as_str().is_some_and(|s| {
                                    !s.contains('\0') && s.len() <= MAX_ANSWER_VALUE_BYTES
                                })
                            {
                                return Err(DbError::InvalidInput {
                                    code: "invalid_question_schema",
                                    message: format!(
                                        "Question '{raw_key}' option description must be a string"
                                    ),
                                });
                            }
                            let Some(effective_id) = opt_id.or(opt_label) else {
                                return Err(DbError::InvalidInput {
                                    code: "invalid_question_schema",
                                    message: format!(
                                        "Question '{raw_key}' option must specify id or label"
                                    ),
                                });
                            };
                            if !valid_option_ids.insert(effective_id.to_string()) {
                                return Err(DbError::InvalidInput {
                                    code: "invalid_question_schema",
                                    message: format!(
                                        "Duplicate option identifier in question '{raw_key}'"
                                    ),
                                });
                            }
                        }
                        _ => {
                            return Err(DbError::InvalidInput {
                                code: "invalid_question_schema",
                                message: format!(
                                    "Question '{raw_key}' options must be objects or strings"
                                ),
                            });
                        }
                    }
                }
            }
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_schema",
                    message: format!("Question '{raw_key}' options must be an array"),
                });
            }
        }

        let multi_select = match q_obj.get("multiSelect") {
            None | Some(Value::Null) => false,
            Some(Value::Bool(b)) => *b,
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_schema",
                    message: format!("Question '{raw_key}' multiSelect must be a boolean"),
                });
            }
        };
        let allow_free_text = match q_obj.get("allowFreeText") {
            Some(Value::Bool(b)) => *b,
            None | Some(Value::Null) => {
                match q_obj.get("allowCustom").or_else(|| q_obj.get("allowOther")) {
                    Some(Value::Bool(b)) => *b,
                    None | Some(Value::Null) => valid_option_ids.is_empty(),
                    Some(_) => {
                        return Err(DbError::InvalidInput {
                            code: "invalid_question_schema",
                            message: format!(
                                "Question '{raw_key}' allowFreeText must be a boolean"
                            ),
                        });
                    }
                }
            }
            Some(_) => {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_schema",
                    message: format!("Question '{raw_key}' allowFreeText must be a boolean"),
                });
            }
        };
        if !allow_free_text && valid_option_ids.is_empty() {
            return Err(DbError::InvalidInput {
                code: "invalid_question_schema",
                message: format!(
                    "Question '{raw_key}' must define options or enable allowFreeText"
                ),
            });
        }
        rules.push(ValidatedQuestionRule {
            key: raw_key.to_string(),
            valid_option_ids,
            allow_free_text,
            multi_select,
        });
    }
    Ok(rules)
}

pub fn canonicalize_hydrated_questions(
    questions: &[Value],
    fallback_prompt: Option<&str>,
) -> Option<Vec<Value>> {
    let rules = validate_question_schema(questions).ok()?;
    let single_fallback = if questions.len() == 1 {
        fallback_prompt
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.contains('\0') && s.len() <= MAX_ANSWER_VALUE_BYTES)
    } else {
        None
    };
    let mut out = Vec::with_capacity(questions.len());
    for (raw_q, rule) in questions.iter().zip(rules.iter()) {
        let q_obj = raw_q.as_object()?;
        let header = q_obj
            .get("header")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let prompt = q_obj
            .get("question")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .or_else(|| header.clone())
            .or_else(|| single_fallback.map(ToString::to_string))
            .unwrap_or_else(|| rule.key.clone());

        let mut canonical_options = Vec::new();
        if let Some(options) = q_obj.get("options").and_then(Value::as_array) {
            for opt in options {
                match opt {
                    Value::String(s) => {
                        let mut o = serde_json::Map::new();
                        o.insert("id".to_string(), Value::String(s.clone()));
                        o.insert("label".to_string(), Value::String(s.clone()));
                        canonical_options.push(Value::Object(o));
                    }
                    Value::Object(o) => {
                        let opt_id = o.get("id").and_then(Value::as_str);
                        let opt_label = o.get("label").and_then(Value::as_str);
                        let effective_id = opt_id.or(opt_label)?;
                        if effective_id.is_empty()
                            || effective_id != effective_id.trim()
                            || effective_id.len() > MAX_ANSWER_KEY_LEN
                            || effective_id.chars().any(char::is_control)
                        {
                            return None;
                        }
                        let effective_label = opt_label.or(opt_id)?;
                        if effective_label.trim().is_empty()
                            || effective_label.contains('\0')
                            || effective_label.len() > MAX_ANSWER_VALUE_BYTES
                        {
                            return None;
                        }
                        let mut opt_map = serde_json::Map::new();
                        opt_map.insert("id".to_string(), Value::String(effective_id.to_string()));
                        opt_map.insert(
                            "label".to_string(),
                            Value::String(effective_label.to_string()),
                        );
                        if let Some(desc) = o
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            opt_map
                                .insert("description".to_string(), Value::String(desc.to_string()));
                        }
                        canonical_options.push(Value::Object(opt_map));
                    }
                    _ => return None,
                }
            }
        }

        let mut map = serde_json::Map::new();
        map.insert("id".to_string(), Value::String(rule.key.clone()));
        if let Some(hdr) = header {
            map.insert("header".to_string(), Value::String(hdr));
        }
        map.insert("question".to_string(), Value::String(prompt));
        map.insert("options".to_string(), Value::Array(canonical_options));
        map.insert("multiSelect".to_string(), Value::Bool(rule.multi_select));
        map.insert(
            "allowFreeText".to_string(),
            Value::Bool(rule.allow_free_text),
        );
        out.push(Value::Object(map));
    }
    Some(out)
}

fn validate_answers_against_questions(
    answers: &BTreeMap<String, Vec<String>>,
    questions: &[Value],
) -> Result<(), DbError> {
    let rules = validate_question_schema(questions)?;
    let mut expected_keys = HashSet::with_capacity(rules.len());
    for rule in &rules {
        expected_keys.insert(rule.key.as_str());
        let Some(submitted) = answers.get(&rule.key) else {
            return Err(DbError::InvalidInput {
                code: "invalid_question_answer",
                message: format!("Missing answer for question key '{}'", rule.key),
            });
        };
        if !rule.multi_select && submitted.len() != 1 {
            return Err(DbError::InvalidInput {
                code: "invalid_question_answer",
                message: format!("Question key '{}' accepts exactly one answer", rule.key),
            });
        }
        let mut seen_vals = HashSet::with_capacity(submitted.len());
        for val in submitted {
            if !seen_vals.insert(val.as_str()) {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_answer",
                    message: format!("Duplicate answer values for question key '{}'", rule.key),
                });
            }
            if !rule.allow_free_text && !rule.valid_option_ids.contains(val.as_str()) {
                return Err(DbError::InvalidInput {
                    code: "invalid_question_answer",
                    message: format!(
                        "Answer for question key '{}' must match a valid option id",
                        rule.key
                    ),
                });
            }
        }
    }
    if answers.len() != expected_keys.len() {
        let extra = answers
            .keys()
            .find(|k| !expected_keys.contains(k.as_str()))
            .map(String::as_str)
            .unwrap_or("unknown");
        return Err(DbError::InvalidInput {
            code: "invalid_question_answer",
            message: format!("Unknown question answer key '{extra}'"),
        });
    }
    Ok(())
}
