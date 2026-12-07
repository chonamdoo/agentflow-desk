use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bytes::Bytes;
use chrono::{SecondsFormat, Utc};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::oncall_repro::is_owner_approval_actor;
use crate::routes_batch1::{db_error_response, run_db};
use crate::routes_batch2::network_mobile_config::{read_network_json, sanitize_network_response};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::channels_ops::{BotTicketOp, handle_bot_ticket_route};
use crate::routes_batch3::mobile_crypto::{is_valid_p256_spki_b64, verify_p256_der_signature};
use crate::routes_wave0::json_response_opts;

const CHALLENGE_TTL: Duration = Duration::from_secs(60);
const MAX_ACTIVE_CHALLENGES: usize = 64;
const MAX_TRACKED_TICKET_OWNERS: usize = 512;

#[derive(Debug, Clone)]
struct ChallengeEntry {
    device_id: String,
    subject: String,
    signing_payload: String,
    expires_at: Instant,
}

#[derive(Default)]
struct ChallengeStore {
    entries: HashMap<String, ChallengeEntry>,
    order: VecDeque<String>,
}

enum ConsumeChallengeError {
    MissingOrInvalid,
}

impl ChallengeStore {
    fn issue(
        &mut self,
        device_id: &str,
        subject: String,
        payload_sha256: &str,
        now: Instant,
    ) -> (String, String, String) {
        self.prune_expired(now);
        while self.entries.len() >= MAX_ACTIVE_CHALLENGES {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
        let id = format!("tbc_{}", Uuid::new_v4());
        let payload_hash = if payload_sha256.trim().is_empty() {
            "-"
        } else {
            payload_sha256.trim()
        };
        let signing_payload = format!("agentflow-bio-v1\n{id}\n{subject}\n{payload_hash}");
        let expires_at_iso =
            (Utc::now() + chrono::Duration::seconds(60)).to_rfc3339_opts(SecondsFormat::Secs, true);
        self.entries.insert(
            id.clone(),
            ChallengeEntry {
                device_id: device_id.to_string(),
                subject,
                signing_payload: signing_payload.clone(),
                expires_at: now + CHALLENGE_TTL,
            },
        );
        self.order.push_back(id.clone());
        (id, expires_at_iso, signing_payload)
    }

    fn consume(
        &mut self,
        id: &str,
        device_id: &str,
        expected_subject: &str,
        now: Instant,
    ) -> Result<String, ConsumeChallengeError> {
        self.prune_expired(now);
        let Some(entry) = self.entries.get(id) else {
            return Err(ConsumeChallengeError::MissingOrInvalid);
        };
        if entry.device_id != device_id {
            return Err(ConsumeChallengeError::MissingOrInvalid);
        }
        let entry = self
            .entries
            .remove(id)
            .ok_or(ConsumeChallengeError::MissingOrInvalid)?;
        if entry.expires_at <= now || entry.subject != expected_subject {
            return Err(ConsumeChallengeError::MissingOrInvalid);
        }
        Ok(entry.signing_payload)
    }

    fn prune_expired(&mut self, now: Instant) {
        self.entries.retain(|_, v| v.expires_at > now);
        self.order.retain(|id| self.entries.contains_key(id));
    }
}

#[derive(Default)]
struct TicketOwnerMap {
    owners: HashMap<String, String>,
    order: VecDeque<String>,
}

impl TicketOwnerMap {
    fn insert(&mut self, ticket_id: String, session_id: String) {
        while self.owners.len() >= MAX_TRACKED_TICKET_OWNERS {
            if let Some(oldest) = self.order.pop_front() {
                self.owners.remove(&oldest);
            } else {
                break;
            }
        }
        self.owners.insert(ticket_id.clone(), session_id);
        self.order.push_back(ticket_id);
    }

    fn owner(&self, ticket_id: &str) -> Option<&str> {
        self.owners.get(ticket_id).map(String::as_str)
    }
}

#[derive(Debug, Clone)]
pub struct EstopClearedInfo {
    pub device_id: String,
    pub reason: Option<String>,
    pub at_iso: String,
}

#[derive(Default)]
pub struct MobileParityState {
    challenges: Mutex<ChallengeStore>,
    ticket_owners: Mutex<TicketOwnerMap>,
    last_estop_cleared: Mutex<Option<EstopClearedInfo>>,
}

impl MobileParityState {
    pub fn last_estop_cleared(&self) -> Option<EstopClearedInfo> {
        self.last_estop_cleared
            .lock()
            .ok()
            .and_then(|guard| guard.clone())
    }
}

fn parse_json_or_empty(ctx: &Batch3Context<'_>) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if ctx.body.is_empty() {
        return Ok(json!({}));
    }
    serde_json::from_slice(ctx.body).map_err(|_| {
        Box::new(ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            "Request body must be valid JSON.",
        ))
    })
}

fn verified_mobile_session_id(ctx: &Batch3Context<'_>) -> Option<String> {
    ctx.bearer_token
        .and_then(|token| ctx.b2.verify_cds_token(token))
        .map(|session| session.session_id)
}

fn lookup_device_p256_key(
    data_dir: &Path,
    port: u16,
    device_id: &str,
) -> Result<String, &'static str> {
    let net = read_network_json(data_dir, port);
    let Some(devices) = net.get("devices").and_then(Value::as_array) else {
        return Err("biometric_key_missing");
    };
    let Some(key) = devices.iter().find_map(|dev| {
        if dev.get("id").and_then(Value::as_str) == Some(device_id) {
            dev.get("biometricPublicKey")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        } else {
            None
        }
    }) else {
        return Err("biometric_key_missing");
    };
    if !is_valid_p256_spki_b64(key) {
        return Err("biometric_key_missing");
    }
    Ok(key.to_string())
}

async fn handle_get_mobile_devices(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let caller_id = verified_mobile_session_id(ctx);
    let mut net = sanitize_network_response(read_network_json(ctx.data_dir, ctx.port));
    if let Some(arr) = net.get_mut("devices").and_then(Value::as_array_mut) {
        for dev in arr {
            if let Some(obj) = dev.as_object_mut() {
                let is_curr = caller_id
                    .as_deref()
                    .is_some_and(|cid| obj.get("id").and_then(Value::as_str) == Some(cid));
                obj.insert("is_current".to_string(), json!(is_curr));
            }
        }
    }
    json_response_opts(
        StatusCode::OK,
        &json!({
            "devices": net["devices"],
            "push": { "apns": false, "fcm": false }
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_estop_release_challenge(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let Some(device_id) = verified_mobile_session_id(ctx) else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "release_challenge_mobile_only",
            "E-STOP release challenges are only issued to paired mobile sessions.",
        );
    };
    let (active, _updated_at, epoch) = match run_db(ctx.db, |db| db.get_estop_state()).await {
        Ok(state) => state,
        Err(err) => return db_error_response(err, &b1),
    };
    if !active {
        return ctx.err(
            StatusCode::CONFLICT,
            "estop_not_active",
            "Emergency stop is not currently active.",
        );
    }
    if let Err(code) = lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            code,
            "A valid P-256 biometric key must be registered on this device first.",
        );
    }
    let (challenge_id, expires_at, signing_payload) = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.issue(
            &device_id,
            format!("estop-release:{epoch}"),
            "-",
            Instant::now(),
        )
    };
    json_response_opts(
        StatusCode::OK,
        &json!({
            "biometricChallengeId": challenge_id,
            "expiresAt": expires_at,
            "signingPayload": signing_payload,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_estop_post(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let enabled = body
        .get("active")
        .or_else(|| body.get("enabled"))
        .or_else(|| body.get("estop"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    if enabled {
        let res = run_db(ctx.db, move |db| db.set_estop(true)).await;
        ctx.realtime.computer_use.terminate_all_helpers().await;
        return match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        };
    }

    let mobile_device_id = verified_mobile_session_id(ctx);
    if mobile_device_id.is_none() && is_owner_approval_actor(ctx.actor) {
        let res = run_db(ctx.db, move |db| db.set_estop(false)).await;
        if res.is_ok() {
            ctx.realtime.computer_use.clear_estop_state();
        }
        return match res {
            Ok(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            Err(err) => db_error_response(err, &b1),
        };
    }

    let (active, _updated_at, epoch) = match run_db(ctx.db, |db| db.get_estop_state()).await {
        Ok(state) => state,
        Err(err) => return db_error_response(err, &b1),
    };
    if !active {
        return ctx.err(
            StatusCode::CONFLICT,
            "estop_not_active",
            "Emergency stop is not currently active.",
        );
    }
    let Some(device_id) = mobile_device_id else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Releasing the E-STOP requires a verified mobile biometric signature.",
        );
    };
    let challenge_id = body
        .get("biometricChallengeId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let signature_b64 = body
        .get("biometricSignature")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (Some(challenge_id), Some(signature_b64)) = (challenge_id, signature_b64) else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Releasing the E-STOP from mobile requires a signed biometric challenge.",
        );
    };
    if !challenge_id.starts_with("tbc_") {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric challenge could not be verified.",
        );
    }
    let pubkey_b64 = match lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id) {
        Ok(key) => key,
        Err(code) => {
            return ctx.err(
                StatusCode::FORBIDDEN,
                code,
                "This mobile device has no valid P-256 biometric key registered.",
            );
        }
    };
    let signing_payload = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.consume(
            challenge_id,
            &device_id,
            &format!("estop-release:{epoch}"),
            Instant::now(),
        )
    };
    let Ok(signing_payload) = signing_payload else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "release_challenge_invalid",
            "Biometric release challenge is expired, already used, or stale.",
        );
    };
    if verify_p256_der_signature(&pubkey_b64, signing_payload.as_bytes(), signature_b64).is_err() {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric signature verification failed.",
        );
    }

    let reason = body
        .get("reason")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let res = run_db(ctx.db, move |db| db.set_estop(false)).await;
    match res {
        Ok(mut val) => {
            ctx.realtime.computer_use.clear_estop_state();
            let now_iso = Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true);
            if let Ok(mut cleared) = ctx.state.mobile_parity.last_estop_cleared.lock() {
                *cleared = Some(EstopClearedInfo {
                    device_id: device_id.clone(),
                    reason: reason.clone(),
                    at_iso: now_iso.clone(),
                });
            }
            if let Some(obj) = val.as_object_mut() {
                obj.insert("clearedBy".to_string(), json!(device_id));
                obj.insert("clearedAt".to_string(), json!(now_iso));
                if let Some(r) = reason {
                    obj.insert("reason".to_string(), json!(r));
                }
            }
            json_response_opts(StatusCode::OK, &val, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response(err, &b1),
    }
}

async fn handle_ticket_biometric_challenge(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    let Some(device_id) = verified_mobile_session_id(ctx) else {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_challenge_mobile_only",
            "Ticket biometric challenges require a paired mobile session.",
        );
    };
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(ticket_id) = body
        .get("ticketId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "missing_ticket_id",
            "ticketId is required.",
        );
    };
    if let Err(code) = lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id) {
        return ctx.err(
            StatusCode::FORBIDDEN,
            code,
            "A valid P-256 biometric key must be registered on this device first.",
        );
    }
    let tid = ticket_id.to_string();
    let ticket = match run_db(ctx.db, move |db| db.load_bot_action_ticket(&tid)).await {
        Ok(Some(t)) => t,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "approval_ticket_not_found",
                "Approval action ticket was not found.",
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };
    if ticket.consumed_at.is_some() {
        return ctx.err(
            StatusCode::CONFLICT,
            "ticket_already_consumed",
            "Approval action ticket has already been used.",
        );
    }
    {
        let owners = ctx
            .state
            .mobile_parity
            .ticket_owners
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(owner_session) = owners.owner(&ticket.ticket_id)
            && owner_session != device_id
        {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "approval_ticket_device_mismatch",
                "This ticket belongs to a different paired device.",
            );
        }
    }
    if ticket.device_binding != ctx.actor {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "ticket_actor_mismatch",
            "Ticket actor binding does not match caller session.",
        );
    }
    let (challenge_id, expires_at, signing_payload) = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.issue(
            &device_id,
            format!("ticket:{}", ticket.ticket_id),
            &ticket.payload_sha256,
            Instant::now(),
        )
    };
    json_response_opts(
        StatusCode::OK,
        &json!({
            "biometricChallengeId": challenge_id,
            "expiresAt": expires_at,
            "signingPayload": signing_payload,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn handle_tickets_issue(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let caller_id = verified_mobile_session_id(ctx);
    let resp = handle_bot_ticket_route(BotTicketOp::Issue, ctx).await;
    if resp.status() != StatusCode::CREATED || caller_id.is_none() {
        return resp;
    }
    let (parts, body) = resp.into_parts();
    let bytes = match body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => Bytes::new(),
    };
    if let (Some(session_id), Ok(val)) = (caller_id, serde_json::from_slice::<Value>(&bytes))
        && let Some(ticket_id) = val
            .get("ticket")
            .and_then(|t| t.get("ticketId"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        && let Ok(mut owners) = ctx.state.mobile_parity.ticket_owners.lock()
    {
        owners.insert(ticket_id.to_string(), session_id);
    }
    Response::from_parts(parts, Full::new(bytes))
}

async fn verify_mobile_ticket_dispatch_biometric(
    ctx: &Batch3Context<'_>,
    body: &Value,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    let b1 = ctx.as_batch1();
    let Some(ticket_id) = body
        .get("ticket")
        .and_then(Value::as_object)
        .and_then(|o| o.get("ticketId"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Ok(());
    };
    let mobile_device_id = verified_mobile_session_id(ctx);
    if mobile_device_id.is_none() && is_owner_approval_actor(ctx.actor) {
        return Ok(());
    }
    let tid = ticket_id.to_string();
    let Some(ticket) = run_db(ctx.db, move |db| db.load_bot_action_ticket(&tid))
        .await
        .map_err(|err| Box::new(db_error_response(err, &b1)))?
    else {
        return Ok(());
    };
    if let Some(ref device_id) = mobile_device_id {
        let mismatch = ctx
            .state
            .mobile_parity
            .ticket_owners
            .lock()
            .ok()
            .and_then(|owners| owners.owner(&ticket.ticket_id).map(|o| o != device_id));
        if mismatch == Some(true) {
            return Err(Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                "approval_ticket_device_mismatch",
                "This ticket belongs to a different paired device.",
            )));
        }
    }
    let aid = ticket.approval_id.clone();
    let action_class: Option<String> = run_db(ctx.db, move |db| {
        db.with_conn(|conn| {
            let mut stmt = conn
                .prepare("SELECT action_class FROM bot_approvals WHERE approval_id = ?1 LIMIT 1")?;
            let mut rows = stmt.query([aid.as_str()])?;
            match rows.next()? {
                Some(row) => Ok(Some(row.get::<_, String>(0)?)),
                None => Ok(None),
            }
        })
    })
    .await
    .map_err(|err| Box::new(db_error_response(err, &b1)))?;
    let is_high_risk_approve = ticket.action == "approve"
        && matches!(action_class.as_deref(), Some("financial" | "destructive"));
    let challenge_id = body
        .get("biometricChallengeId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let signature_b64 = body
        .get("biometricSignature")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if !is_high_risk_approve && challenge_id.is_none() && signature_b64.is_none() {
        return Ok(());
    }
    let Some(device_id) = mobile_device_id else {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric approval requires a paired mobile session.",
        )));
    };
    let pubkey_b64 =
        lookup_device_p256_key(ctx.data_dir, ctx.port, &device_id).map_err(|code| {
            Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                code,
                "A valid P-256 biometric key must be registered on this device.",
            ))
        })?;
    let (Some(challenge_id), Some(signature_b64)) = (challenge_id, signature_b64) else {
        return Err(Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Financial and destructive approvals require a verified biometric signature.",
        )));
    };
    let signing_payload = {
        let mut store = ctx
            .state
            .mobile_parity
            .challenges
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        store.consume(
            challenge_id,
            &device_id,
            &format!("ticket:{}", ticket.ticket_id),
            Instant::now(),
        )
    }
    .map_err(|_| {
        Box::new(ctx.err(
            StatusCode::FORBIDDEN,
            "biometric_required",
            "Biometric challenge is missing, expired, or already used.",
        ))
    })?;
    verify_p256_der_signature(&pubkey_b64, signing_payload.as_bytes(), signature_b64).map_err(
        |_| {
            Box::new(ctx.err(
                StatusCode::FORBIDDEN,
                "biometric_required",
                "Biometric signature verification failed.",
            ))
        },
    )?;
    Ok(())
}

async fn handle_tickets_dispatch(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let body = match parse_json_or_empty(ctx) {
        Ok(v) => v,
        Err(r) => return *r,
    };
    if let Err(resp) = verify_mobile_ticket_dispatch_biometric(ctx, &body).await {
        return *resp;
    }
    let kind = body
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("ticket")
        .to_string();
    let resp = handle_bot_ticket_route(BotTicketOp::Dispatch, ctx).await;
    if !resp.status().is_success() {
        return resp;
    }
    let (parts, resp_body) = resp.into_parts();
    let bytes = match resp_body.collect().await {
        Ok(collected) => collected.to_bytes(),
        Err(_) => return Response::from_parts(parts, Full::new(Bytes::new())),
    };
    if let Ok(mut val) = serde_json::from_slice::<Value>(&bytes)
        && let Some(obj) = val.as_object_mut()
    {
        obj.entry("dispatched".to_string())
            .or_insert_with(|| json!(true));
        obj.entry("kind".to_string()).or_insert_with(|| json!(kind));
        if let Ok(updated) = serde_json::to_vec(&val) {
            return Response::from_parts(parts, Full::new(Bytes::from(updated)));
        }
    }
    Response::from_parts(parts, Full::new(bytes))
}

pub async fn handle(
    method: &Method,
    trimmed: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    match (method, trimmed) {
        (&Method::GET, "/mobile/devices") => Some(handle_get_mobile_devices(ctx).await),
        (&Method::POST, "/bots/estop/release-challenge") => {
            Some(handle_estop_release_challenge(ctx).await)
        }
        (_, "/bots/estop/release-challenge") => Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/bots/estop/release-challenge.",
        )),
        (&Method::POST, "/bots/estop") => Some(handle_estop_post(ctx).await),
        (&Method::POST, "/bots/tickets/biometric-challenge") => {
            Some(handle_ticket_biometric_challenge(ctx).await)
        }
        (_, "/bots/tickets/biometric-challenge") => Some(ctx.err(
            StatusCode::METHOD_NOT_ALLOWED,
            "method_not_allowed",
            "POST is required for /api/bots/tickets/biometric-challenge.",
        )),
        (&Method::POST, "/bots/tickets/issue") => Some(handle_tickets_issue(ctx).await),
        (&Method::POST, "/bots/tickets/dispatch") => Some(handle_tickets_dispatch(ctx).await),
        _ => None,
    }
}
