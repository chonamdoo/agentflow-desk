use std::fmt::Write as _;

use af_desk_db::channel_tickets::RecordSignedWebhookDeliveryInput;
use af_desk_db::write::{new_uuid, now_millis, sha256_lower_hex};
use af_desk_db::{
    AnswerNeedsYouRunInput, CHANNEL_PROVIDERS, ChannelActionTicketRecord, ChannelPairingsList,
    ConnectorRuntimeRecord, CreateChannelTicketInput, DbError, DeskDb, IssueBotActionTicketInput,
    PairedChannelRecord, ct_eq_hex_64, millis_to_iso_utc,
};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderMap, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::approved_recall::RecallProjectScope;
use crate::auth::IngressMode;
use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::connectors_runtime::{
    WEBHOOK_SIGNING_NAMES, hydrate_connector_status, load_connector_secrets, messenger_account,
    require_connector_gate_open, resolve_vault, safe_connector_http_request,
};
use crate::routes_wave0::json_response_opts;
use crate::workflow_runtime::channel_text::{
    ChannelAsk, ChannelHandoff, ChannelMessage, hand_channel_message_to_bots,
};

const MAX_INBOUND_BODY_BYTES: usize = 262_144;
const MAX_WEBHOOK_REPLAY_SKEW_SECS: i64 = 300;
pub(crate) const WEBHOOK_DEDUP_TTL_MS: i64 = (MAX_WEBHOOK_REPLAY_SKEW_SECS * 2 + 60) * 1_000;
const MAX_WEBHOOK_DELIVERY_ID_BYTES: usize = 160;
const MESSENGER_PROVIDERS: [&str; 4] = ["telegram", "slack", "discord", "whatsapp"];

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

fn require_local_owner_ingress(
    ingress_mode: &IngressMode,
    actor: &str,
    message: &str,
) -> Result<(), (StatusCode, &'static str, String)> {
    if matches!(ingress_mode, IngressMode::Local) && actor.starts_with("desktop_owner:") {
        Ok(())
    } else {
        Err((
            StatusCode::FORBIDDEN,
            "local_confirmation_required",
            message.to_string(),
        ))
    }
}

pub fn hmac_sha256_lower_hex(key: &[u8], msg: &[u8]) -> String {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let digest = Sha256::digest(key);
        block_key[..32].copy_from_slice(&digest);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= block_key[i];
        opad[i] ^= block_key[i];
    }
    let mut inner = Sha256::new();
    inner.update(ipad);
    inner.update(msg);
    let inner_hash = inner.finalize();

    let mut outer = Sha256::new();
    outer.update(opad);
    outer.update(inner_hash);
    let outer_hash = outer.finalize();

    let mut out = String::with_capacity(64);
    for b in outer_hash {
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

fn random_hex(len_bytes: usize) -> Result<String, &'static str> {
    let mut raw = vec![0u8; len_bytes];
    getrandom::fill(&mut raw).map_err(|_| "os_rng_unavailable")?;
    let mut out = String::with_capacity(len_bytes * 2);
    for b in raw {
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn build_ingress_payload(
    channels: Vec<Value>,
    paired_count: usize,
    pending_count: usize,
    active_tickets: usize,
) -> Value {
    let configured_providers: Vec<String> = channels
        .iter()
        .filter(|c| c.get("hasCredentials") == Some(&Value::Bool(true)))
        .filter_map(|c| c.get("kind").and_then(Value::as_str).map(str::to_string))
        .filter(|k| MESSENGER_PROVIDERS.contains(&k.as_str()))
        .collect();
    let configured = !configured_providers.is_empty();
    let webhook_ingress = json!({
        "configured": configured,
        "endpointBasePath": "/api/webhooks",
        "supportedProviders": MESSENGER_PROVIDERS,
        "configuredProviders": configured_providers,
        "signatureHeader": "x-agentflow-signature",
        "timestampHeader": "x-agentflow-timestamp",
        "signatureAlgorithm": "hmac-sha256",
        "maxBodyBytes": MAX_INBOUND_BODY_BYTES,
        "maxReplaySkewSeconds": MAX_WEBHOOK_REPLAY_SKEW_SECS,
        "allowedActions": ["board:read", "request:start", "action:approve", "run:abort"],
    });
    let inbound_email = json!({
        "mode": "read_only_trigger",
        "previewPath": "/api/channels/inbound/email/preview",
        "taint": 1,
        "authorityCeiling": 1,
        "maxAutonomyMode": "read_and_draft",
        "approvalAllowed": false,
        "outboundSendAllowed": false,
        "maxBodyBytes": MAX_INBOUND_BODY_BYTES,
        "allowedActions": ["read", "draft"],
        "rejectedCommandClasses": ["action:approve", "run:abort", "send", "financial", "destructive"],
    });
    json!({
        "ok": true,
        "channels": channels,
        "emailApprovalEnabled": false,
        "webhookIngress": webhook_ingress,
        "inboundEmail": inbound_email,
        "pairedCount": paired_count,
        "pendingPairingCount": pending_count,
        "activeTicketCount": active_tickets,
    })
}

pub(crate) fn visible_connectors(
    db: &DeskDb,
    scope: &RecallProjectScope,
) -> Result<Vec<ConnectorRuntimeRecord>, DbError> {
    let mut connectors = db.list_connectors_rich()?;
    if !scope.is_restricted() {
        return Ok(connectors);
    }
    let mut bots = db.list_bots()?;
    crate::mobile_project_scope::retain_rows_in_scope(db, scope, &mut bots)?;
    let mut bound = std::collections::HashMap::<String, u64>::new();
    for bot_id in bots.iter().filter_map(|bot| bot["botId"].as_str()) {
        for binding in db.list_bot_channel_bindings(bot_id)? {
            if let Some(id) = binding["connectorId"].as_str() {
                *bound.entry(id.to_string()).or_default() += 1;
            }
        }
    }
    for connector in &mut connectors {
        connector.bound_bot_count = bound.get(&connector.id).copied().unwrap_or_default();
    }
    Ok(connectors)
}

pub(crate) fn visible_channel_pairings(
    db: &DeskDb,
    scope: &RecallProjectScope,
) -> Result<ChannelPairingsList, DbError> {
    let mut list = db.list_channel_pairings()?;
    if scope.is_restricted() {
        let aliases = Registry::aliases(db)?;
        let visible = |projects: &Option<Vec<String>>| match projects.as_deref() {
            None | Some([]) => scope.allows_projectless(),
            Some(ids) => ids.iter().all(|id| scope.allows(Some(id), &aliases)),
        };
        list.pairings.retain(|row| visible(&row.allowed_projects));
        list.pending.retain(|row| visible(&row.allowed_projects));
    }
    Ok(list)
}

fn visible_channel_tickets(
    db: &DeskDb,
    scope: &RecallProjectScope,
) -> Result<Vec<ChannelActionTicketRecord>, DbError> {
    let mut tickets = db.list_channel_tickets()?;
    if scope.is_restricted() {
        let aliases = Registry::aliases(db)?;
        tickets.retain(|ticket| scope.allows_or_projectless(Some(&ticket.project), &aliases));
    }
    Ok(tickets)
}

pub async fn handle_channel_ingress_or_status(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let vault = resolve_vault(ctx);
    let scope = crate::routes_batch3::request_read_scope(ctx);
    let res = run_db(ctx.db, move |db| {
        let connectors = visible_connectors(db, &scope)?;
        let pairings = visible_channel_pairings(db, &scope)?;
        let tickets = visible_channel_tickets(db, &scope)?;
        Ok((connectors, pairings, tickets))
    })
    .await;
    match res {
        Ok((connectors, pairings, tickets)) => {
            let hydrated: Vec<Value> = connectors
                .iter()
                .map(|rec| hydrate_connector_status(&vault, rec))
                .collect();
            let active_pairings = pairings
                .pairings
                .iter()
                .filter(|p| p.revoked_at.is_none())
                .count();
            let payload = build_ingress_payload(
                hydrated,
                active_pairings,
                pairings.pending.len(),
                tickets.len(),
            );
            json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

pub async fn handle_channel_tickets(
    method: &Method,
    sub: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if sub == "/tickets" || sub == "/tickets/" {
        if *method == Method::GET {
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| visible_channel_tickets(db, &scope)).await;
            return Some(match res {
                Ok(tickets) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "tickets": tickets }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            if let Err((st, code, msg)) = require_local_owner_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel action tickets must be issued from a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let input = CreateChannelTicketInput {
                record_id: body
                    .get("recordId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                provider: body
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                channel_id: body
                    .get("channelId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                project: body
                    .get("project")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                run: body
                    .get("run")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                action_key: body
                    .get("actionKey")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                op: body
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("approve")
                    .to_string(),
                choice_index: body
                    .get("choiceIndex")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok()),
                choice_key: body
                    .get("choiceKey")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                ttl_ms: body.get("ttlMs").and_then(Value::as_i64),
            };
            let connector_id = body
                .get("connectorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            let res = run_db(ctx.db, move |db| {
                let ticket =
                    db.create_channel_ticket_scoped(&input, connector_id.as_deref(), true)?;
                let tickets = db.list_channel_tickets()?;
                Ok((ticket, tickets))
            })
            .await;
            return Some(match res {
                Ok((ticket, tickets)) => with_no_store(json_response_opts(
                    StatusCode::CREATED,
                    &json!({ "ok": true, "ticket": ticket, "tickets": tickets }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            });
        }
        return Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Only GET and POST are allowed on /api/channels/tickets",
        ));
    }

    if let Some(tid) = sub.strip_prefix("/tickets/")
        && !tid.is_empty()
        && !tid.contains('/')
    {
        if *method == Method::DELETE {
            if let Err((st, code, msg)) = require_local_owner_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel action ticket revocation requires a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let tid_owned = tid.to_string();
            let res = run_db(ctx.db, move |db| db.revoke_channel_ticket(&tid_owned)).await;
            return Some(match res {
                Ok(true) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "actionId": tid }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Ok(false) => ctx.err(
                    StatusCode::NOT_FOUND,
                    "ticket_not_found",
                    "Channel action ticket not found",
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        return Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Only DELETE is allowed on /api/channels/tickets/:id",
        ));
    }
    None
}

fn without_bot_mention(text: &str) -> String {
    let (word, rest) = match text.find(char::is_whitespace) {
        Some(at) => text.split_at(at),
        None => (text, ""),
    };
    match word.split_once('@') {
        Some((command, _)) if command.starts_with('/') => format!("{command}{rest}"),
        _ => text.to_string(),
    }
}

fn parse_inbound_command(text: &str) -> (Value, Option<&'static str>, Option<String>) {
    let command_text = without_bot_mention(text.trim());
    let trimmed = command_text.as_str();
    if let Some(rest) = trimmed.strip_prefix("/board") {
        let project = rest.trim();
        let proj_opt = (!project.is_empty()).then(|| project.to_string());
        let mut cmd = json!({
            "kind": "board_status",
            "requiredScope": "board:read",
        });
        if let Some(ref p) = proj_opt {
            cmd["projectId"] = Value::String(p.clone());
        }
        return (cmd, Some("board:read"), proj_opt);
    }
    if let Some(rest) = trimmed.strip_prefix("/start") {
        let rest = rest.trim();
        if let Some((proj, task)) = rest.split_once(char::is_whitespace) {
            let proj_t = proj.trim();
            let task_t = task.trim();
            if !proj_t.is_empty() && !task_t.is_empty() {
                return (
                    json!({
                        "kind": "request_start",
                        "requiredScope": "request:start",
                        "projectId": proj_t,
                        "task": task_t,
                    }),
                    Some("request:start"),
                    Some(proj_t.to_string()),
                );
            }
        }
        return (
            json!({
                "kind": "rejected",
                "code": "invalid_command_syntax",
                "reason": "Usage: /start <projectId> <task>",
            }),
            None,
            None,
        );
    }
    if let Some(rest) = trimmed.strip_prefix("/approve") {
        let action_id = rest.trim();
        if !action_id.is_empty() {
            return (
                json!({
                    "kind": "action_approve",
                    "requiredScope": "action:approve",
                    "actionId": action_id,
                }),
                Some("action:approve"),
                None,
            );
        }
        return (
            json!({
                "kind": "rejected",
                "code": "invalid_command_syntax",
                "reason": "Usage: /approve <actionId>",
            }),
            None,
            None,
        );
    }
    if let Some(rest) = trimmed.strip_prefix("/abort") {
        let mut parts = rest.split_whitespace();
        if let Some(run_id) = parts.next() {
            let project_id = parts.next().map(str::to_string);
            let mut cmd = json!({
                "kind": "run_abort",
                "requiredScope": "run:abort",
                "runId": run_id,
            });
            if let Some(ref p) = project_id {
                cmd["projectId"] = Value::String(p.clone());
            }
            return (cmd, Some("run:abort"), project_id);
        }
        return (
            json!({
                "kind": "rejected",
                "code": "invalid_command_syntax",
                "reason": "Usage: /abort <runId> [projectId]",
            }),
            None,
            None,
        );
    }
    (
        json!({ "kind": "untrusted_text", "text": text.trim() }),
        None,
        None,
    )
}

fn channel_command_allowed(
    sender: &PairedChannelRecord,
    required_scope: Option<&str>,
    target_project: Option<&str>,
) -> bool {
    let scope_ok = required_scope.is_none_or(|req| sender.scopes.iter().any(|s| s == req));
    let project_ok = match (&sender.allowed_projects, target_project) {
        (Some(allowed), Some(target)) if !allowed.is_empty() => allowed.iter().any(|p| p == target),
        _ => true,
    };
    scope_ok && project_ok
}

pub(crate) struct IncomingChannelText<'a> {
    pub provider: &'a str,
    pub connector_id: Option<&'a str>,
    pub channel_id: &'a str,
    pub message_id: Option<&'a str>,
    pub sender_name: Option<&'a str>,
    pub text: &'a str,
}

pub(crate) async fn hand_over_channel_text(
    ctx: &Batch3Context<'_>,
    incoming: IncomingChannelText<'_>,
    sender: PairedChannelRecord,
) -> Result<ChannelHandoff, DbError> {
    let (command, required_scope, target_project) = parse_inbound_command(incoming.text);
    if !channel_command_allowed(&sender, required_scope, target_project.as_deref()) {
        return Ok(ChannelHandoff::Refused(
            "insufficient_channel_scope",
            "Paired sender lacks required scope or project permission for this command",
        ));
    }
    let ask = match command.get("kind").and_then(Value::as_str) {
        Some("untrusted_text") if incoming.text.trim().is_empty() => {
            return Ok(ChannelHandoff::NotRun("empty_text"));
        }
        Some("untrusted_text") => ChannelAsk::Talk {
            text: incoming.text.trim().to_string(),
        },
        Some("board_status") => ChannelAsk::BoardStatus {
            projects: target_project.map(|project| vec![project]).or_else(|| {
                sender
                    .allowed_projects
                    .clone()
                    .filter(|allowed| !allowed.is_empty())
            }),
        },
        _ => return Ok(ChannelHandoff::NotRun("command_not_supported")),
    };
    if ctx.host_state.current_mode().as_str() != "normal" {
        return Ok(ChannelHandoff::Waiting("host_boot_hold"));
    }
    let message = ChannelMessage {
        provider: incoming.provider.to_string(),
        connector_id: incoming.connector_id.map(str::to_string),
        channel_id: incoming.channel_id.to_string(),
        message_id: incoming.message_id.map(str::to_string),
        raw_text: incoming.text.to_string(),
        ask,
        sender,
        sender_name: incoming.sender_name.map(str::to_string),
    };
    let vault = resolve_vault(ctx);
    let limiter = std::sync::Arc::clone(&ctx.state.webhook_rate_limiter);
    let handoff = run_db(ctx.db, move |db| {
        hand_channel_message_to_bots(db, &limiter, &message, &|connector| {
            messenger_account(&vault, connector)
        })
    })
    .await;
    if matches!(handoff, Ok(ChannelHandoff::Queued(_))) {
        ctx.state.bot.webhook_wake_notify.notify_one();
    }
    handoff
}

fn too_many_channel_messages(
    ctx: &Batch3Context<'_>,
    message: &str,
    retry_after_secs: u64,
) -> Response<Full<Bytes>> {
    let mut resp = ctx.err(
        StatusCode::TOO_MANY_REQUESTS,
        "webhook_rate_limited",
        message,
    );
    if let Ok(hv) = HeaderValue::from_str(&retry_after_secs.to_string()) {
        resp.headers_mut().insert(http::header::RETRY_AFTER, hv);
    }
    resp
}

pub async fn handle_channel_inbound_routes(
    method: &Method,
    sub: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if sub == "/inbound/email/preview" {
        if *method != Method::POST {
            return Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Only POST is allowed on /api/channels/inbound/email/preview",
            ));
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let from = body
            .get("from")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let subject = body
            .get("subject")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if from.is_empty() || subject.is_empty() {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_email_preview",
                "from and subject must be non-empty strings",
            ));
        }
        let body_text = body.get("bodyText").and_then(Value::as_str).unwrap_or("");
        if body_text.len() > MAX_INBOUND_BODY_BYTES {
            return Some(ctx.err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "inbound_body_too_large",
                "Email bodyText exceeds 262144 byte limit",
            ));
        }
        let message_id = body
            .get("messageId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .unwrap_or_else(|| format!("email_{}", new_uuid()));
        let to = body
            .get("to")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("desk@localhost");
        let received_at = millis_to_iso_utc(now_millis());
        let canonical = json!({
            "bodyText": body_text,
            "from": from,
            "messageId": message_id,
            "subject": subject,
            "to": to,
        });
        let payload_sha256 = sha256_lower_hex(&serde_json::to_vec(&canonical).unwrap_or_default());
        let trigger = json!({
            "source": "inbound_email",
            "messageId": message_id,
            "from": from,
            "to": to,
            "subject": subject,
            "receivedAt": received_at,
            "payloadSha256": payload_sha256,
            "untrusted": true,
            "taint": 1,
            "authorityCeiling": 1,
            "maxAutonomyMode": "read_and_draft",
            "canApprove": false,
            "canConsumeTickets": false,
            "canResumeRuns": false,
            "canSignOff": false,
            "canSendOutbound": false,
            "canMutateAfLedger": false,
        });
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "approvalAllowed": false,
                "preview": trigger,
                "trigger": trigger,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if sub == "/inbound/test" || sub == "/inbound" {
        if *method != Method::POST {
            return Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Only POST is allowed on inbound routes",
            ));
        }
        let body = match ctx.parse_json() {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let provider = body
            .get("provider")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_ascii_lowercase();
        let source = body
            .get("source")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        if sub == "/inbound" && (provider == "email" || source == "inbound_email") {
            return Some(ctx.err(
                StatusCode::FORBIDDEN,
                "email_approval_channel_forbidden",
                "Inbound email is restricted to read-only trigger previews and cannot execute channel actions",
            ));
        }
        if !CHANNEL_PROVIDERS.contains(&provider.as_str()) {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_provider",
                "provider must be one of telegram, slack, discord, whatsapp, matrix, webhook",
            ));
        }
        let sender_id = body
            .get("senderId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let channel_id = body
            .get("channelId")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let raw_text = body.get("text").and_then(Value::as_str).unwrap_or("");
        if sender_id.is_empty() || channel_id.is_empty() {
            return Some(ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_inbound_message",
                "senderId and channelId must be non-empty strings",
            ));
        }
        if raw_text.len() > MAX_INBOUND_BODY_BYTES {
            return Some(ctx.err(
                StatusCode::PAYLOAD_TOO_LARGE,
                "inbound_body_too_large",
                "Inbound message text exceeds 262144 byte limit",
            ));
        }

        let prov_q = provider.clone();
        let sender_q = sender_id.to_string();
        let paired_record = match run_db(ctx.db, move |db| {
            db.find_active_channel_pairing(&prov_q, &sender_q)
        })
        .await
        {
            Ok(rec) => rec,
            Err(err) => return Some(db_error_response(err, &b1)),
        };

        let (parsed_cmd, required_scope, target_project) = parse_inbound_command(raw_text);
        let cmd_rejected = parsed_cmd.get("kind").and_then(Value::as_str) == Some("rejected");
        let sender_paired = paired_record.is_some();
        let command_allowed = paired_record.as_ref().is_some_and(|rec| {
            channel_command_allowed(rec, required_scope, target_project.as_deref())
        });
        let would_allow = !cmd_rejected && command_allowed;

        let mut delivery = None;
        if sub == "/inbound" {
            let Some(sender) = paired_record.clone() else {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "sender_not_paired",
                    "Inbound sender does not have an active channel pairing",
                ));
            };
            let message_id = body
                .get("messageId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let incoming = IncomingChannelText {
                provider: &provider,
                connector_id: None,
                channel_id,
                message_id,
                sender_name: None,
                text: raw_text,
            };
            match hand_over_channel_text(ctx, incoming, sender).await {
                Ok(ChannelHandoff::Refused(code, message)) => {
                    return Some(ctx.err(StatusCode::FORBIDDEN, code, message));
                }
                Ok(ChannelHandoff::RateLimited(retry_after_secs)) => {
                    return Some(too_many_channel_messages(
                        ctx,
                        "Too many channel messages; retry later",
                        retry_after_secs,
                    ));
                }
                Ok(handoff) => delivery = Some(handoff.to_json()),
                Err(err) => return Some(db_error_response(err, &b1)),
            }
        }

        let tagged_message = json!({
            "source": format!("channel:{provider}"),
            "provider": provider,
            "senderId": sender_id,
            "channelId": channel_id,
            "messageId": format!("inb_{}", new_uuid()),
            "untrusted": true,
            "canAuthorizeOwnerTrustWords": false,
            "canUnlockLocalFiles": false,
            "canUnlockComputerUse": false,
            "rawText": raw_text,
            "receivedAt": millis_to_iso_utc(now_millis()),
        });
        let active_tickets = run_db(ctx.db, |db| db.list_channel_tickets())
            .await
            .unwrap_or_default();

        let mut received = json!({
            "ok": true,
            "taggedMessage": tagged_message,
            "parsedCommand": parsed_cmd,
            "senderPaired": sender_paired,
            "pairedRecord": paired_record,
            "wouldAllow": would_allow,
            "tickets": active_tickets,
        });
        if let Some(delivery) = delivery {
            received["delivery"] = delivery;
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &received,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    None
}

pub async fn handle_channel_connector_delivery(
    method: &Method,
    provider: &str,
    action: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let b1 = ctx.as_batch1();
    if !MESSENGER_PROVIDERS.contains(&provider) {
        return Some(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_provider",
            "provider must be one of telegram, slack, discord, whatsapp",
        ));
    }
    if *method != Method::POST {
        return Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "Only POST is allowed on channel connector delivery routes",
        ));
    }
    match action {
        "test" => {
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let channel_id = body
                .get("channelId")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if channel_id.is_empty() {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_channel_id",
                    "channelId must be a non-empty string",
                ));
            }
            let text = body
                .get("text")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("Nara test message");
            let dry_run = match body.get("dryRun") {
                None | Some(Value::Null) => true,
                Some(Value::Bool(v)) => *v,
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_dry_run",
                        "dryRun must be a boolean",
                    ));
                }
            };
            let formatted = match provider {
                "slack" => json!({ "channel": channel_id, "text": text }),
                "telegram" => json!({ "chat_id": channel_id, "text": text }),
                "discord" => json!({ "content": text }),
                _ => json!({
                    "messaging_product": "whatsapp",
                    "to": channel_id,
                    "type": "text",
                    "text": { "body": text },
                }),
            };
            if dry_run {
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "dryRun": true,
                        "provider": provider,
                        "formattedPayload": formatted,
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            if let Err((st, code, msg)) = require_local_owner_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel connector test delivery requires a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            Some(ctx.err(
                StatusCode::FORBIDDEN,
                "publish_approval_required",
                "Live publishing requires explicit owner approval; connector test only permits dryRun: true",
            ))
        }
        "send" => {
            if let Err((st, code, msg)) = require_local_owner_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel action ticket delivery requires a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let ticket_id = body
                .get("ticketId")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("");
            if ticket_id.is_empty() {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_ticket_id",
                    "ticketId must be a non-empty string",
                ));
            }
            let requested_connector_id = body
                .get("connectorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            let tid_q = ticket_id.to_string();
            let (ticket, ticket_status, bound_connector_id, pairing_lock_id) =
                match run_db(ctx.db, move |db| {
                    let Some((t, st)) = db.get_channel_ticket_with_status(&tid_q)? else {
                        return Ok(None);
                    };
                    let bound = db.get_channel_ticket_bound_connector(&t.action_id)?;
                    let pair_lock = db.resolve_channel_pairing_lock_id(&t.record_id)?;
                    Ok(Some((t, st, bound, pair_lock)))
                })
                .await
                {
                    Ok(Some(v)) => v,
                    Ok(None) => {
                        return Some(ctx.err(
                            StatusCode::NOT_FOUND,
                            "ticket_not_found",
                            "Channel action ticket not found",
                        ));
                    }
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
            if ticket_status == "revoked" {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "ticket_revoked",
                    "Channel action ticket has been revoked",
                ));
            }
            if ticket_status == "consumed" || ticket.consumed_at.is_some() {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "ticket_already_consumed",
                    "Channel action ticket has already been consumed",
                ));
            }
            let is_expired = chrono::DateTime::parse_from_rfc3339(&ticket.expires_at)
                .map(|dt| dt.with_timezone(&chrono::Utc) <= chrono::Utc::now())
                .unwrap_or(true);
            if is_expired {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "ticket_expired",
                    "Channel action ticket has expired",
                ));
            }
            if !ticket.provider.eq_ignore_ascii_case(provider) {
                return Some(ctx.err(
                    StatusCode::CONFLICT,
                    "ticket_provider_mismatch",
                    "Channel action ticket provider does not match delivery provider",
                ));
            }
            let target_connector_id = match resolve_delivery_connector_id(
                provider,
                bound_connector_id.as_deref(),
                requested_connector_id.as_deref(),
                ctx,
            )
            .await
            {
                Ok(cid) => cid,
                Err(err_resp) => return Some(*err_resp),
            };
            let channel_id = body
                .get("channelId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&ticket.channel_id);
            let title = body
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or("ActionTicket");
            let summary = body
                .get("summary")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or(&ticket.action_key);
            let card_text = format!("[{title}] {summary} (ticket: {})", ticket.action_id);
            let formatted = match provider {
                "slack" => json!({ "channel": channel_id, "text": card_text }),
                "telegram" => json!({ "chat_id": channel_id, "text": card_text }),
                "discord" => json!({ "content": card_text }),
                _ => json!({
                    "messaging_product": "whatsapp",
                    "to": channel_id,
                    "type": "text",
                    "text": { "body": card_text },
                }),
            };

            let conn_lock = ctx
                .state
                .card_commit_lock("connector_lifecycle", &target_connector_id);
            let _conn_guard = conn_lock.lock().await;
            let pair_lock = ctx
                .state
                .card_commit_lock("pairing_lifecycle", &pairing_lock_id);
            let _pair_guard = pair_lock.lock().await;
            let send_lock = ctx.state.card_commit_lock("channel_ticket_send", ticket_id);
            let _send_guard = send_lock.lock().await;
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }

            let (url, hdrs) = match prepare_messenger_delivery_target_by_id(
                provider,
                &target_connector_id,
                channel_id,
                ctx,
            )
            .await
            {
                Ok(target) => target,
                Err(err_resp) => return Some(*err_resp),
            };
            let tid_claim = ticket.action_id.clone();
            let prov_claim = provider.to_string();
            let cid_claim = target_connector_id.clone();
            let claimed = match run_db(ctx.db, move |db| {
                db.claim_channel_ticket_delivery(&tid_claim, &prov_claim, &cid_claim)
            })
            .await
            {
                Ok(c) => c,
                Err(af_desk_db::DbError::Conflict { code, message })
                    if matches!(
                        code,
                        "ticket_delivery_indeterminate"
                            | "ticket_already_delivered"
                            | "ticket_delivery_failed"
                    ) =>
                {
                    let tid_rcpt = ticket.action_id.clone();
                    let receipt = run_db(ctx.db, move |db| {
                        db.get_channel_ticket_delivery_receipt(&tid_rcpt)
                    })
                    .await
                    .ok()
                    .flatten();
                    return Some(json_response_opts(
                        StatusCode::CONFLICT,
                        &json!({
                            "error": {
                                "code": code,
                                "message": message,
                            },
                            "reconcileRequired": code == "ticket_delivery_indeterminate",
                            "receipt": receipt,
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                Err(err) => return Some(db_error_response(err, &b1)),
            };

            let tid_fin = claimed.ticket.action_id.clone();
            let cid_fin = claimed.connector_id.clone();
            let att_fin = claimed.delivery_attempt_id.clone();
            Some(
                match execute_messenger_delivery(provider, channel_id, &url, &hdrs, &formatted, ctx)
                    .await
                {
                    Ok(delivery) => {
                        let ok = delivery.get("ok") == Some(&Value::Bool(true));
                        let http_status = delivery
                            .get("status")
                            .and_then(Value::as_u64)
                            .unwrap_or(502);
                        let final_state = if ok {
                            "delivered"
                        } else if (200..500).contains(&http_status) {
                            "failed"
                        } else {
                            "indeterminate"
                        };
                        let ext_id = delivery
                            .get("externalMessageId")
                            .and_then(Value::as_str)
                            .map(str::to_string);
                        let err_code = (!ok).then_some("delivery_failed");
                        let fin_res = run_db(ctx.db, move |db| {
                            db.finalize_channel_ticket_delivery(
                                &tid_fin,
                                &cid_fin,
                                &att_fin,
                                final_state,
                                ext_id.as_deref(),
                                err_code,
                            )
                        })
                        .await;
                        if fin_res.is_err() {
                            let tid_rcpt = claimed.ticket.action_id.clone();
                            let receipt = run_db(ctx.db, move |db| {
                                db.get_channel_ticket_delivery_receipt(&tid_rcpt)
                            })
                            .await
                            .ok()
                            .flatten();
                            return Some(json_response_opts(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                &json!({
                                    "error": {
                                        "code": "delivery_finalize_failed",
                                        "message": "Delivery receipt persistence failed; inspect delivery receipt before deciding next steps"
                                    },
                                    "reconcileRequired": true,
                                    "upstreamOutcome": if ok { "succeeded" } else { final_state },
                                    "deliveryAttemptId": claimed.delivery_attempt_id,
                                    "connectorId": claimed.connector_id,
                                    "delivery": delivery,
                                    "receipt": receipt,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        if !ok {
                            if final_state == "indeterminate" {
                                let tid_rcpt = claimed.ticket.action_id.clone();
                                let receipt = run_db(ctx.db, move |db| {
                                    db.get_channel_ticket_delivery_receipt(&tid_rcpt)
                                })
                                .await
                                .ok()
                                .flatten();
                                json_response_opts(
                                    StatusCode::BAD_GATEWAY,
                                    &json!({
                                        "error": {
                                            "code": "delivery_failed",
                                            "message": "Upstream messenger connector returned ambiguous server error; inspect delivery receipt before deciding next steps"
                                        },
                                        "reconcileRequired": true,
                                        "deliveryState": "indeterminate",
                                        "deliveryAttemptId": claimed.delivery_attempt_id,
                                        "connectorId": claimed.connector_id,
                                        "receipt": receipt,
                                    }),
                                    ctx.csp_host,
                                    ctx.skip_csp,
                                )
                            } else {
                                ctx.err(
                                    StatusCode::BAD_GATEWAY,
                                    "delivery_failed",
                                    "Upstream messenger connector rejected delivery",
                                )
                            }
                        } else {
                            json_response_opts(
                                StatusCode::OK,
                                &json!({
                                    "delivery": delivery,
                                    "deliveryAttemptId": claimed.delivery_attempt_id,
                                    "connectorId": claimed.connector_id,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                    }
                    Err((err_status, err_code, err_msg)) => {
                        let certain_fail = is_pre_send_certain_failure(err_code);
                        let final_state = if certain_fail {
                            "failed"
                        } else {
                            "indeterminate"
                        };
                        let fin_res = run_db(ctx.db, move |db| {
                            db.finalize_channel_ticket_delivery(
                                &tid_fin,
                                &cid_fin,
                                &att_fin,
                                final_state,
                                None,
                                Some(err_code),
                            )
                        })
                        .await;
                        if fin_res.is_err() {
                            let tid_rcpt = claimed.ticket.action_id.clone();
                            let receipt = run_db(ctx.db, move |db| {
                                db.get_channel_ticket_delivery_receipt(&tid_rcpt)
                            })
                            .await
                            .ok()
                            .flatten();
                            return Some(json_response_opts(
                                StatusCode::INTERNAL_SERVER_ERROR,
                                &json!({
                                    "error": {
                                        "code": "delivery_finalize_failed",
                                        "message": "Upstream delivery failed and local failure receipt could not be persisted; inspect delivery receipt before deciding next steps"
                                    },
                                    "reconcileRequired": true,
                                    "upstreamOutcome": final_state,
                                    "upstreamErrorCode": err_code,
                                    "deliveryAttemptId": claimed.delivery_attempt_id,
                                    "connectorId": claimed.connector_id,
                                    "receipt": receipt,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            ));
                        }
                        if certain_fail {
                            ctx.err(err_status, err_code, &err_msg)
                        } else {
                            let tid_rcpt = claimed.ticket.action_id.clone();
                            let receipt = run_db(ctx.db, move |db| {
                                db.get_channel_ticket_delivery_receipt(&tid_rcpt)
                            })
                            .await
                            .ok()
                            .flatten();
                            json_response_opts(
                                err_status,
                                &json!({
                                    "error": {
                                        "code": err_code,
                                        "message": err_msg,
                                    },
                                    "reconcileRequired": true,
                                    "deliveryState": "indeterminate",
                                    "deliveryAttemptId": claimed.delivery_attempt_id,
                                    "connectorId": claimed.connector_id,
                                    "receipt": receipt,
                                }),
                                ctx.csp_host,
                                ctx.skip_csp,
                            )
                        }
                    }
                },
            )
        }
        "webhook" => Some(handle_signed_webhook(provider, headers, ctx).await),
        _ => None,
    }
}

async fn resolve_delivery_connector_id(
    provider: &str,
    bound_connector_id: Option<&str>,
    requested_connector_id: Option<&str>,
    ctx: &Batch3Context<'_>,
) -> Result<String, Box<Response<Full<Bytes>>>> {
    if let Some(bound) = bound_connector_id {
        if let Some(req) = requested_connector_id
            && req != bound
        {
            return Err(Box::new(ctx.err(
                StatusCode::CONFLICT,
                "ticket_connector_mismatch",
                "Channel action ticket is bound to a different connector",
            )));
        }
        return Ok(bound.to_string());
    }
    if let Some(req) = requested_connector_id {
        if !req.eq_ignore_ascii_case(provider) {
            return Err(Box::new(ctx.err(
                StatusCode::CONFLICT,
                "ticket_connector_unbound",
                "Channel action ticket was issued without a bound connector and cannot deliver through a custom connector",
            )));
        }
        return Ok(req.to_string());
    }
    let b1 = ctx.as_batch1();
    let connectors = run_db(ctx.db, |db| db.list_connectors_rich())
        .await
        .map_err(|err| Box::new(db_error_response(err, &b1)))?;
    let matching: Vec<_> = connectors
        .into_iter()
        .filter(|c| c.id == provider || c.kind.eq_ignore_ascii_case(provider))
        .collect();
    if matching.is_empty() {
        return Err(Box::new(ctx.err(
            StatusCode::NOT_FOUND,
            "connector_not_found",
            "No configured connector found for provider",
        )));
    }
    if let Some(exact) = matching.iter().find(|c| c.id == provider) {
        return Ok(exact.id.clone());
    }
    Err(Box::new(ctx.err(
        StatusCode::CONFLICT,
        "ticket_connector_unbound",
        "Channel action ticket was issued without a bound connector and cannot deliver through a custom connector",
    )))
}

async fn prepare_messenger_delivery_target_by_id(
    provider: &str,
    connector_id: &str,
    channel_id: &str,
    ctx: &Batch3Context<'_>,
) -> Result<(String, Vec<(String, String)>), Box<Response<Full<Bytes>>>> {
    let b1 = ctx.as_batch1();
    let cid_owned = connector_id.to_string();
    let rec = run_db(ctx.db, move |db| {
        db.get_connector_runtime_record(&cid_owned)
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &b1)))?
    .ok_or_else(|| {
        Box::new(ctx.err(
            StatusCode::NOT_FOUND,
            "connector_not_found",
            "No configured connector found for provider",
        ))
    })?;
    if !rec.kind.eq_ignore_ascii_case(provider) {
        return Err(Box::new(ctx.err(
            StatusCode::CONFLICT,
            "ticket_connector_mismatch",
            "Target connector kind does not match ticket provider",
        )));
    }
    if rec.state == "paused" {
        return Err(Box::new(ctx.err(
            StatusCode::CONFLICT,
            "connector_paused",
            "Connector is paused and cannot deliver outbound messages",
        )));
    }
    let vault = resolve_vault(ctx);
    let secrets = load_connector_secrets(&vault, &rec.id).ok_or_else(|| {
        Box::new(ctx.err(
            StatusCode::CONFLICT,
            "connector_credentials_missing",
            "Connector credentials are not loaded in vault",
        ))
    })?;
    let base = rec
        .config_nonsecret
        .get("apiBaseUrl")
        .or_else(|| rec.config_nonsecret.get("baseUrl"))
        .and_then(Value::as_str)
        .map(|s| s.trim().trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| match provider {
            "slack" => "https://slack.com/api".to_string(),
            "telegram" => "https://api.telegram.org".to_string(),
            "discord" => "https://discord.com/api/v10".to_string(),
            _ => "https://graph.facebook.com/v20.0".to_string(),
        });

    let target = match provider {
        "slack" => {
            let tok = secrets
                .get("botToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    Box::new(ctx.err(
                        StatusCode::CONFLICT,
                        "connector_credentials_missing",
                        "Missing Slack botToken",
                    ))
                })?;
            (
                format!("{base}/chat.postMessage"),
                vec![
                    ("Authorization".to_string(), format!("Bearer {tok}")),
                    ("Content-Type".to_string(), "application/json".to_string()),
                ],
            )
        }
        "telegram" => {
            let tok = secrets
                .get("botToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    Box::new(ctx.err(
                        StatusCode::CONFLICT,
                        "connector_credentials_missing",
                        "Missing Telegram botToken",
                    ))
                })?;
            (
                format!("{base}/bot{tok}/sendMessage"),
                vec![("Content-Type".to_string(), "application/json".to_string())],
            )
        }
        "discord" => {
            let tok = secrets
                .get("botToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    Box::new(ctx.err(
                        StatusCode::CONFLICT,
                        "connector_credentials_missing",
                        "Missing Discord botToken",
                    ))
                })?;
            let enc_ch: String =
                url::form_urlencoded::byte_serialize(channel_id.as_bytes()).collect();
            (
                format!("{base}/channels/{enc_ch}/messages"),
                vec![
                    ("Authorization".to_string(), format!("Bot {tok}")),
                    ("Content-Type".to_string(), "application/json".to_string()),
                ],
            )
        }
        _ => {
            let tok = secrets
                .get("accessToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    Box::new(ctx.err(
                        StatusCode::CONFLICT,
                        "connector_credentials_missing",
                        "Missing WhatsApp accessToken",
                    ))
                })?;
            let phone_id = secrets
                .get("phoneNumberId")
                .or_else(|| rec.config_nonsecret.get("phoneNumberId"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| {
                    Box::new(ctx.err(
                        StatusCode::CONFLICT,
                        "connector_credentials_missing",
                        "Missing WhatsApp phoneNumberId",
                    ))
                })?;
            (
                format!("{base}/{phone_id}/messages"),
                vec![
                    ("Authorization".to_string(), format!("Bearer {tok}")),
                    ("Content-Type".to_string(), "application/json".to_string()),
                ],
            )
        }
    };
    Ok(target)
}

pub(crate) fn is_pre_send_certain_failure(code: &str) -> bool {
    matches!(
        code,
        "invalid_header_value"
            | "ssrf_blocked"
            | "egress_check_failed"
            | "invalid_url"
            | "upstream_resolve_failed"
            | "egress_exec_failed"
    )
}

async fn execute_messenger_delivery(
    provider: &str,
    channel_id: &str,
    url: &str,
    hdrs: &[(String, String)],
    payload: &Value,
    ctx: &Batch3Context<'_>,
) -> Result<Value, (StatusCode, &'static str, String)> {
    let body_str = payload.to_string();
    let resp = safe_connector_http_request("POST", url, hdrs, Some(&body_str), ctx)
        .await
        .map_err(|fail| {
            (
                fail.status,
                fail.code,
                af_redact::redact_sensitive_text(&fail.message),
            )
        })?;
    let parsed: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
    let ok = (200..300).contains(&resp.status)
        && (!matches!(provider, "slack" | "telegram")
            || parsed.get("ok") != Some(&Value::Bool(false)));
    let ext_id = parsed
        .get("ts")
        .or_else(|| parsed.get("id"))
        .or_else(|| parsed.get("result").and_then(|r| r.get("message_id")))
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        });
    Ok(json!({
        "ok": ok,
        "provider": provider,
        "channelId": channel_id,
        "externalMessageId": ext_id,
        "status": resp.status,
        "deliveredAt": millis_to_iso_utc(now_millis()),
    }))
}

pub async fn handle_webhooks(
    method: &Method,
    path: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/webhooks")?;
    if sub == "/status" && *method == Method::GET {
        return Some(handle_channel_ingress_or_status(ctx).await);
    }
    if let Some(provider) = sub.strip_prefix('/')
        && !provider.is_empty()
        && !provider.contains('/')
    {
        if *method != Method::POST {
            return Some(ctx.err(
                StatusCode::METHOD_NOT_ALLOWED,
                "method_not_allowed",
                "Only POST is allowed on /api/webhooks/:provider",
            ));
        }
        return Some(handle_signed_webhook(provider, headers, ctx).await);
    }
    Some(ctx.err(
        StatusCode::NOT_FOUND,
        "webhook_route_not_found",
        "Unknown webhook route",
    ))
}

fn resolve_explicit_webhook_delivery_id(
    headers: Option<&HeaderMap>,
) -> Result<Option<String>, (&'static str, String)> {
    const DELIVERY_HEADERS: [&str; 4] = [
        "x-agentflow-delivery-id",
        "x-webhook-delivery-id",
        "x-github-delivery",
        "x-slack-request-id",
    ];
    if let Some(hdrs) = headers {
        for name in DELIVERY_HEADERS {
            if let Some(val) = hdrs.get(name) {
                let raw = val.to_str().map_err(|_| {
                    (
                        "invalid_delivery_id",
                        format!("{name} header must be valid UTF-8"),
                    )
                })?;
                let trimmed = raw.trim();
                if trimmed.is_empty()
                    || trimmed.len() > MAX_WEBHOOK_DELIVERY_ID_BYTES
                    || trimmed.chars().any(char::is_control)
                {
                    return Err((
                        "invalid_delivery_id",
                        format!("{name} must be a non-empty string up to 160 printable characters"),
                    ));
                }
                return Ok(Some(trimmed.to_string()));
            }
        }
    }
    Ok(None)
}

fn extract_webhook_body_event_id(body: &[u8]) -> Option<String> {
    let parsed: Value = serde_json::from_slice(body).ok()?;
    let obj = parsed.as_object()?;
    for key in ["event_id", "eventId", "id", "update_id"] {
        match obj.get(key) {
            Some(Value::String(s)) => {
                let trimmed = s.trim();
                if !trimmed.is_empty()
                    && trimmed.len() <= MAX_WEBHOOK_DELIVERY_ID_BYTES
                    && !trimmed.chars().any(char::is_control)
                {
                    return Some(format!("{key}:str:{trimmed}"));
                }
            }
            Some(Value::Number(n)) => return Some(format!("{key}:num:{n}")),
            _ => {}
        }
    }
    None
}

async fn handle_signed_webhook(
    provider: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if !MESSENGER_PROVIDERS.contains(&provider) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_provider",
            "Unsupported webhook provider",
        );
    }
    if ctx.body.len() > MAX_INBOUND_BODY_BYTES {
        return ctx.err(
            StatusCode::PAYLOAD_TOO_LARGE,
            "inbound_body_too_large",
            "Webhook payload exceeds 262144 byte limit",
        );
    }
    let connectors = match run_db(ctx.db, |db| db.list_connectors_rich()).await {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };
    let matching: Vec<_> = connectors
        .into_iter()
        .filter(|c| c.id == provider || c.kind == provider)
        .collect();
    if !matching.is_empty() && matching.iter().all(|c| c.state == "paused") {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "webhook_connector_paused",
            "Webhook connector is paused and cannot accept inbound events",
        );
    }
    let vault = resolve_vault(ctx);
    let candidates: Vec<(String, String)> = matching
        .into_iter()
        .filter(|c| c.state != "paused")
        .filter_map(|c| {
            let secrets = load_connector_secrets(&vault, &c.id)?;
            let sec = WEBHOOK_SIGNING_NAMES
                .iter()
                .find_map(|name| secrets.get(*name))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)?;
            Some((c.id, sec))
        })
        .collect();
    if candidates.is_empty() {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "webhook_not_configured",
            "Webhook signing secret is not configured in vault for this provider",
        );
    }
    let sig_header = headers
        .and_then(|h| h.get("x-agentflow-signature"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .unwrap_or("");
    let sig_hex = sig_header
        .strip_prefix("sha256=")
        .unwrap_or(sig_header)
        .to_ascii_lowercase();
    let Some(ts_raw) = headers
        .and_then(|h| h.get("x-agentflow-timestamp"))
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ctx.err(
            StatusCode::UNAUTHORIZED,
            "invalid_webhook_signature",
            "Missing required x-agentflow-timestamp header",
        );
    };
    let Ok(ts_secs) = ts_raw.parse::<i64>() else {
        return ctx.err(
            StatusCode::UNAUTHORIZED,
            "invalid_webhook_signature",
            "x-agentflow-timestamp must be a valid unix timestamp in seconds",
        );
    };
    let now_secs = now_millis() / 1_000;
    if (now_secs - ts_secs).abs() > MAX_WEBHOOK_REPLAY_SKEW_SECS {
        return ctx.err(
            StatusCode::UNAUTHORIZED,
            "invalid_webhook_signature",
            "Webhook timestamp exceeded replay skew window",
        );
    }
    let mut signed_payload = Vec::with_capacity(ts_raw.len() + 1 + ctx.body.len());
    signed_payload.extend_from_slice(ts_raw.as_bytes());
    signed_payload.push(b'.');
    signed_payload.extend_from_slice(ctx.body);

    let matched_connector_id = candidates.iter().find_map(|(cid, secret)| {
        let expected = hmac_sha256_lower_hex(secret.as_bytes(), &signed_payload);
        ct_eq_hex_64(&expected, &sig_hex).then(|| cid.clone())
    });
    let Some(connector_id) = matched_connector_id else {
        return ctx.err(
            StatusCode::UNAUTHORIZED,
            "invalid_webhook_signature",
            "Webhook HMAC-SHA256 signature verification failed",
        );
    };
    let explicit_delivery_id = match resolve_explicit_webhook_delivery_id(headers) {
        Ok(id) => id,
        Err((code, msg)) => return ctx.err(StatusCode::BAD_REQUEST, code, &msg),
    };
    let envelope_digest = sha256_lower_hex(&signed_payload);
    let body_digest = sha256_lower_hex(ctx.body);
    let body_event_id = extract_webhook_body_event_id(ctx.body);
    let reported_delivery_id = explicit_delivery_id
        .clone()
        .unwrap_or_else(|| envelope_digest.clone());
    let prov_owned = provider.to_string();
    let cid_owned = connector_id.clone();
    let env_owned = envelope_digest.clone();
    let body_owned = body_digest;
    let exp_owned = explicit_delivery_id.clone();
    let body_id_owned = body_event_id.clone();

    let cid_bind = connector_id.clone();
    let bound_bots = match run_db(ctx.db, move |db| {
        crate::workflow_runtime::resolve_bound_bots_for_connector(db, &cid_bind)
    })
    .await
    {
        Ok(list) => list,
        Err(err) => return db_error_response(err, &b1),
    };

    if bound_bots.is_empty() {
        let fresh = match run_db(ctx.db, move |db| {
            db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: &prov_owned,
                connector_id: &cid_owned,
                envelope_digest: &env_owned,
                body_digest: &body_owned,
                explicit_delivery_id: exp_owned.as_deref(),
                body_event_id: body_id_owned.as_deref(),
                ttl_ms: WEBHOOK_DEDUP_TTL_MS,
            })
        })
        .await
        {
            Ok(is_fresh) => is_fresh,
            Err(err) => return db_error_response(err, &b1),
        };
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "provider": provider,
                "connectorId": connector_id,
                "verified": true,
                "accepted": fresh,
                "duplicate": !fresh,
                "outcome": if fresh { "accepted" } else { "duplicate" },
                "deliveryId": reported_delivery_id,
                "receivedAt": millis_to_iso_utc(now_millis()),
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let payload_json_str = match std::str::from_utf8(ctx.body) {
        Ok(s) => s.to_string(),
        Err(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_webhook_payload",
                "Webhook payload must be valid UTF-8 JSON",
            );
        }
    };
    let parsed_payload: Value = match serde_json::from_str(&payload_json_str) {
        Ok(v) => v,
        Err(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_webhook_payload",
                "Webhook payload must be valid JSON",
            );
        }
    };
    let now_ms = now_millis();

    let estop_active = run_db(ctx.db, |db| Ok(db.is_estop_active().unwrap_or(false)))
        .await
        .unwrap_or(false);
    if estop_active {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "estop_active",
            "Emergency stop is active; webhook bot wake rejected",
        );
    }

    let mut allowed_bots: Vec<String> = Vec::new();
    let mut first_sender_err: Option<(&'static str, &'static str)> = None;
    let mut saw_inactive_bot = false;
    for binding in &bound_bots {
        let Some(bot_id) = binding.get("botId").and_then(Value::as_str) else {
            continue;
        };
        let bot_state = binding
            .get("botState")
            .and_then(Value::as_str)
            .unwrap_or("active");
        if !bot_state.eq_ignore_ascii_case("active") {
            saw_inactive_bot = true;
            continue;
        }
        match crate::workflow_runtime::check_webhook_sender_policy(binding, &parsed_payload) {
            Ok(()) => {
                if !allowed_bots.iter().any(|b| b == bot_id) {
                    allowed_bots.push(bot_id.to_string());
                }
            }
            Err(err) => {
                if first_sender_err.is_none() {
                    first_sender_err = Some(err);
                }
            }
        }
    }
    if allowed_bots.is_empty() {
        if saw_inactive_bot && first_sender_err.is_none() {
            return ctx.err(
                StatusCode::CONFLICT,
                "scope_paused",
                "Bound bot is paused or inactive and cannot accept webhook wakes",
            );
        }
        let (code, msg) = first_sender_err.unwrap_or((
            "webhook_sender_forbidden",
            "Webhook sender is not allowed for bound bots",
        ));
        if code == "webhook_owner_approval_required" {
            let fresh = match run_db(ctx.db, move |db| {
                db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                    provider: &prov_owned,
                    connector_id: &cid_owned,
                    envelope_digest: &env_owned,
                    body_digest: &body_owned,
                    explicit_delivery_id: exp_owned.as_deref(),
                    body_event_id: body_id_owned.as_deref(),
                    ttl_ms: WEBHOOK_DEDUP_TTL_MS,
                })
            })
            .await
            {
                Ok(is_fresh) => is_fresh,
                Err(err) => return db_error_response(err, &b1),
            };
            return json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": true,
                    "provider": provider,
                    "connectorId": connector_id,
                    "verified": true,
                    "accepted": fresh,
                    "duplicate": !fresh,
                    "outcome": if fresh { "accepted" } else { "duplicate" },
                    "deliveryId": reported_delivery_id,
                    "wokenBots": Vec::<String>::new(),
                    "wakeSkipped": code,
                    "receivedAt": millis_to_iso_utc(now_ms),
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        return ctx.err(StatusCode::FORBIDDEN, code, msg);
    }

    let prov_dup = prov_owned.clone();
    let cid_dup = cid_owned.clone();
    let rep_dup = reported_delivery_id.clone();
    let env_dup = env_owned.clone();
    let body_dup = body_owned.clone();
    let exp_dup = exp_owned.clone();
    let body_id_dup = body_id_owned.clone();
    let bots_dup = allowed_bots.clone();
    let all_existing = match run_db(ctx.db, move |db| {
        db.with_conn(|conn| {
            let mut all_present = true;
            for bid in &bots_dup {
                let job_key = format!("{prov_dup}:{cid_dup}:{bid}:{rep_dup}");
                let job_exists: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM webhook_bot_wake_jobs WHERE delivery_key = ?1",
                    [&job_key],
                    |r| r.get(0),
                )?;
                if job_exists > 0 {
                    continue;
                }
                let scope = format!("{cid_dup}:{bid}");
                let mut dedup_keys = vec![format!("webhook_dedup:{prov_dup}:{scope}:env:{env_dup}")];
                if let Some(ref deliv) = exp_dup {
                    let d = sha256_lower_hex(deliv.as_bytes());
                    dedup_keys.push(format!("webhook_dedup:{prov_dup}:{scope}:id:{d}"));
                    dedup_keys.push(format!("webhook_dedup:{prov_dup}:{scope}:nohdr:{body_dup}"));
                } else {
                    dedup_keys.push(format!("webhook_dedup:{prov_dup}:{scope}:body:{body_dup}"));
                    if let Some(ref body_id) = body_id_dup {
                        let d = sha256_lower_hex(body_id.as_bytes());
                        dedup_keys.push(format!("webhook_dedup:{prov_dup}:{scope}:bodyid:{d}"));
                    }
                }
                let mut found = false;
                for key in dedup_keys {
                    let active: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM desk_flags WHERE key = ?1 AND CAST(value AS INTEGER) > ?2",
                        af_desk_db::rusqlite::params![key, now_ms],
                        |r| r.get(0),
                    )?;
                    if active > 0 {
                        found = true;
                        break;
                    }
                }
                if !found {
                    all_present = false;
                    break;
                }
            }
            Ok(all_present)
        })
    })
    .await
    {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };
    if all_existing {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "provider": provider,
                "connectorId": connector_id,
                "verified": true,
                "accepted": false,
                "duplicate": true,
                "outcome": "duplicate",
                "deliveryId": reported_delivery_id,
                "wokenBots": Vec::<String>::new(),
                "receivedAt": millis_to_iso_utc(now_ms),
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    if let Err(limit_err) =
        ctx.state
            .webhook_rate_limiter
            .check_and_record(&connector_id, &allowed_bots, now_ms)
    {
        return too_many_channel_messages(
            ctx,
            &format!(
                "Webhook {} rate limit exceeded; retry after {}s",
                limit_err.scope, limit_err.retry_after_secs
            ),
            limit_err.retry_after_secs,
        );
    }

    let mut woken_bots = Vec::new();
    let mut failed_bots = Vec::new();
    let mut any_fresh = false;
    let mut any_dup = false;
    let mut last_err: Option<af_desk_db::migrate::DbError> = None;
    for bot_id in allowed_bots {
        let prov_i = prov_owned.clone();
        let cid_i = cid_owned.clone();
        let env_i = env_owned.clone();
        let body_i = body_owned.clone();
        let exp_i = exp_owned.clone();
        let body_id_i = body_id_owned.clone();
        let bid_i = bot_id.clone();
        let payload_i = payload_json_str.clone();
        let outcome = run_db(ctx.db, move |db| {
            use af_desk_db::WebhookBotWakeStore;
            db.record_signed_webhook_delivery_and_enqueue_wake(
                af_desk_db::WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: &prov_i,
                        connector_id: &cid_i,
                        envelope_digest: &env_i,
                        body_digest: &body_i,
                        explicit_delivery_id: exp_i.as_deref(),
                        body_event_id: body_id_i.as_deref(),
                        ttl_ms: WEBHOOK_DEDUP_TTL_MS,
                    },
                    bot_id: &bid_i,
                    payload_json: &payload_i,
                    taint_level: 1,
                    authority_ceiling: 1,
                    now_ms,
                },
            )
        })
        .await;
        match outcome {
            Ok(af_desk_db::WebhookBotWakeEnqueueOutcome::Enqueued(_)) => {
                any_fresh = true;
                woken_bots.push(bot_id);
            }
            Ok(af_desk_db::WebhookBotWakeEnqueueOutcome::Duplicate { .. }) => {
                any_dup = true;
            }
            Err(err) => {
                failed_bots.push(bot_id);
                last_err = Some(err);
            }
        }
    }
    if !any_fresh
        && !any_dup
        && let Some(err) = last_err
    {
        return db_error_response(err, &b1);
    }
    if any_fresh {
        ctx.state.bot.webhook_wake_notify.notify_one();
    }
    let status = if failed_bots.is_empty() {
        StatusCode::OK
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    };
    json_response_opts(
        status,
        &json!({
            "ok": failed_bots.is_empty(),
            "provider": provider,
            "connectorId": connector_id,
            "verified": true,
            "accepted": any_fresh,
            "duplicate": !any_fresh && any_dup,
            "outcome": if !failed_bots.is_empty() {
                "partial_failure"
            } else if any_fresh {
                "accepted"
            } else {
                "duplicate"
            },
            "deliveryId": reported_delivery_id,
            "wokenBots": woken_bots,
            "failedBots": failed_bots,
            "receivedAt": millis_to_iso_utc(now_millis()),
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BotTicketOp {
    Issue,
    Dispatch,
}

pub async fn handle_bot_ticket_route(
    op: BotTicketOp,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let is_needs_you_answer = matches!(op, BotTicketOp::Dispatch)
        && body.get("kind").and_then(Value::as_str).map(str::trim) == Some("answer");
    if !is_needs_you_answer && let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }

    match op {
        BotTicketOp::Issue => {
            if let Some(approval_id) = body
                .get("approvalId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let action = body
                    .get("action")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let payload_sha256 = body
                    .get("payloadSha256")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("");
                let policy_epoch = body.get("policyEpoch").and_then(Value::as_i64).unwrap_or(0);
                let nonce = match random_hex(16) {
                    Ok(n) => n,
                    Err(code) => {
                        return ctx.err(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            code,
                            "Failed to generate ticket nonce",
                        );
                    }
                };
                let channel = body
                    .get("channel")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("desktop")
                    .to_string();
                let device_binding = ctx.actor.to_string();
                let mac_msg = format!(
                    "{approval_id}|{action}|{payload_sha256}|{policy_epoch}|{channel}|{device_binding}|{nonce}"
                );
                let hmac_key = ctx.state.ticket_hmac_key();
                let mac = hmac_sha256_lower_hex(&hmac_key, mac_msg.as_bytes());
                let input = IssueBotActionTicketInput {
                    approval_id: approval_id.to_string(),
                    action: action.to_string(),
                    payload_sha256: payload_sha256.to_string(),
                    policy_epoch,
                    channel,
                    device_binding,
                    nonce,
                    mac,
                    ttl_ms: body.get("ttlMs").and_then(Value::as_i64),
                };
                return match run_db(ctx.db, move |db| db.issue_bot_action_ticket(&input)).await {
                    Ok(ticket) => with_no_store(json_response_opts(
                        StatusCode::CREATED,
                        &json!({ "ok": true, "ticket": ticket }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )),
                    Err(err) => db_error_response(err, &b1),
                };
            }

            if let Err((st, code, msg)) = require_local_owner_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel action ticket creation requires a local Nara owner session",
            ) {
                return ctx.err(st, code, &msg);
            }
            let input = CreateChannelTicketInput {
                record_id: body
                    .get("recordId")
                    .and_then(Value::as_str)
                    .unwrap_or("manual-record")
                    .to_string(),
                provider: body
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                channel_id: body
                    .get("channelId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                project: body
                    .get("project")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                run: body
                    .get("run")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                action_key: body
                    .get("actionKey")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                op: body
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("approve")
                    .to_string(),
                choice_index: body
                    .get("choiceIndex")
                    .and_then(Value::as_u64)
                    .and_then(|v| u32::try_from(v).ok()),
                choice_key: body
                    .get("choiceKey")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                ttl_ms: body.get("ttlMs").and_then(Value::as_i64),
            };
            let connector_id = body
                .get("connectorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);
            return match run_db(ctx.db, move |db| {
                db.create_channel_ticket_scoped(&input, connector_id.as_deref(), false)
            })
            .await
            {
                Ok(ticket) => with_no_store(json_response_opts(
                    StatusCode::CREATED,
                    &json!({ "ok": true, "ticket": ticket }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )),
                Err(err) => db_error_response(err, &b1),
            };
        }
        BotTicketOp::Dispatch => {
            let kind = body
                .get("kind")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("ticket");
            let reason = body
                .get("reason")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string);

            if kind == "answer" {
                let raw_run_id = body
                    .get("runId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let raw_approval_id = body
                    .get("approvalId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let (run_id, approval_id) = match raw_approval_id
                    .and_then(|aid| aid.strip_prefix("needs_you:"))
                {
                    Some(synthetic_run_id) => {
                        let eff_run = if raw_run_id.is_empty() || raw_run_id == synthetic_run_id {
                            synthetic_run_id.to_string()
                        } else {
                            return ctx.err(
                                StatusCode::NOT_FOUND,
                                "needs_you_run_not_found",
                                "No matching NEEDS_YOU bot run found",
                            );
                        };
                        (eff_run, None)
                    }
                    None => (raw_run_id.to_string(), raw_approval_id.map(str::to_string)),
                };
                let input = AnswerNeedsYouRunInput {
                    bot_id: body
                        .get("botId")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    run_id,
                    selected_option: body
                        .get("selectedOption")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_string(),
                    approval_id,
                    payload_sha256: body
                        .get("payloadSha256")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    policy_epoch: body.get("policyEpoch").and_then(Value::as_i64),
                    actor: ctx.actor.to_string(),
                };
                let ans_host_mode = ctx.host_state.current_mode();
                return match run_db(ctx.db, move |db| {
                    if !input.selected_option.eq_ignore_ascii_case("cancel") {
                        let bot_paused =
                            crate::policy_shadow::is_bot_scope_paused(db, &input.bot_id);
                        if let Err(reason) = crate::policy_shadow::enforce_stop_policy(
                            db,
                            ans_host_mode,
                            bot_paused,
                            false,
                        ) {
                            return Err(crate::policy_shadow::stop_deny_db_error(reason));
                        }
                    }
                    db.answer_needs_you_bot_run(&input)
                })
                .await
                {
                    Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
                    Err(err) => db_error_response(err, &b1),
                };
            }

            if kind != "ticket" {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    "invalid_dispatch_kind",
                    "kind must be 'ticket' or 'answer'",
                );
            }

            if let Some(ticket_obj) = body.get("ticket").and_then(Value::as_object)
                && let Some(ticket_id) = ticket_obj
                    .get("ticketId")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                let presented_mac = ticket_obj
                    .get("mac")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string();
                let tid_owned = ticket_id.to_string();
                let actor_owned = ctx.actor.to_string();
                return match run_db(ctx.db, move |db| {
                    db.consume_bot_action_ticket(
                        &tid_owned,
                        &presented_mac,
                        &actor_owned,
                        reason.as_deref(),
                    )
                })
                .await
                {
                    Ok(mut v) => {
                        sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                        if let Some(aid) = v
                            .get("approvalId")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                        {
                            let dec = if v.get("action").and_then(Value::as_str) == Some("approve")
                            {
                                "approve"
                            } else {
                                "deny"
                            };
                            if let Err(resp) =
                                crate::routes_batch3::bot_genui_skills::handle_genui_approval_outcome(
                                    "",
                                    &aid,
                                    dec,
                                    &mut v,
                                    ctx,
                                )
                                .await
                            {
                                return *resp;
                            }
                        }
                        json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp)
                    }
                    Err(err) => db_error_response(err, &b1),
                };
            }

            if let Some(channel_tid) = body
                .get("ticketId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                if let Err((st, code, msg)) = require_local_owner_ingress(
                    ctx.ingress_mode,
                    ctx.actor,
                    "Channel action ticket dispatch requires a local Nara owner session",
                ) {
                    return ctx.err(st, code, &msg);
                }
                let tid_owned = channel_tid.to_string();
                return match run_db(ctx.db, move |db| db.consume_channel_ticket(&tid_owned)).await {
                    Ok(ticket) => json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true, "ticket": ticket }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ),
                    Err(err) => db_error_response(err, &b1),
                };
            }

            ctx.err(
                StatusCode::BAD_REQUEST,
                "missing_ticket_id",
                "ticket.ticketId or ticketId is required",
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{extract_webhook_body_event_id, is_pre_send_certain_failure};

    #[test]
    fn classifies_pre_send_certain_failures_versus_post_send_indeterminate_errors() {
        for code in [
            "invalid_header_value",
            "ssrf_blocked",
            "egress_check_failed",
            "invalid_url",
            "upstream_resolve_failed",
            "egress_exec_failed",
        ] {
            assert!(
                is_pre_send_certain_failure(code),
                "{code} must classify as pre-send certain failure"
            );
        }
        for code in [
            "upstream_timeout",
            "upstream_disconnected",
            "upstream_response_too_large",
            "upstream_unreachable",
            "upstream_malformed",
            "unknown_transport_error",
        ] {
            assert!(
                !is_pre_send_certain_failure(code),
                "{code} must classify as indeterminate"
            );
        }
    }

    #[test]
    fn webhook_body_event_id_preserves_key_namespace_and_json_type() {
        assert_eq!(
            extract_webhook_body_event_id(br#"{"id": 42}"#).as_deref(),
            Some("id:num:42")
        );
        assert_eq!(
            extract_webhook_body_event_id(br#"{"id": "42"}"#).as_deref(),
            Some("id:str:42")
        );
        assert_eq!(
            extract_webhook_body_event_id(br#"{"event_id": "42"}"#).as_deref(),
            Some("event_id:str:42")
        );
        assert_eq!(
            extract_webhook_body_event_id(br#"{"update_id": 42}"#).as_deref(),
            Some("update_id:num:42")
        );
        assert_eq!(extract_webhook_body_event_id(br#"{"type": "ping"}"#), None);
    }
}
