use std::fmt::Write as _;

use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_desk_db::{
    ConfirmChannelPairingInput, ConnectorRuntimeRecord, CreateChannelPairingRequestInput,
    is_valid_connector_id,
};
use bytes::Bytes;
use http::header::{CACHE_CONTROL, HeaderValue};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};

use crate::auth::IngressMode;
use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::{parse_query_map, run_db};
use crate::routes_batch3::Batch3Context;
use crate::routes_batch3::channels_ops;
use crate::routes_batch3::connectors_runtime::{
    self, build_connector_gate_state, check_opt_connector_urls, connector_is_remembered,
    delete_connector_secrets, drop_values_sent_outside_secrets, forget_remembered_secrets,
    hydrate_connector_status, merge_connector_secrets, oauth_configured_providers,
    requested_persistence_mode, require_connector_gate_open, resave_connector_secrets,
    resolve_vault, restore_remembered_secrets,
};
use crate::routes_wave0::json_response_opts;
use crate::send_execute;
use crate::vault::{PersistenceMode, ServerVault};
use crate::workflow_runtime::telegram_receive;

const PAIRING_CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";
const CHANNEL_TOKEN_PREFIX: &str = "cdc_";
const MESSENGER_PROVIDERS: [&str; 4] = ["telegram", "slack", "discord", "whatsapp"];
const CHANNEL_WEBHOOK_SIGNATURE_HEADER: &str = "x-agentflow-signature";
const CHANNEL_WEBHOOK_TIMESTAMP_HEADER: &str = "x-agentflow-timestamp";
const CHANNEL_WEBHOOK_SIGNATURE_ALGORITHM: &str = "HMAC-SHA256 (timestamp + rawBody)";
const FLAT_CHANNEL_SECRET_KEYS: [&str; 9] = [
    "botToken",
    "webhookSecret",
    "webhookSecretToken",
    "signingSecret",
    "appToken",
    "publicKeyHex",
    "accessToken",
    "appSecret",
    "verifyToken",
];

fn default_messenger_mode(provider: &str) -> &'static str {
    match provider {
        "slack" | "discord" => "socket",
        "telegram" => "polling",
        _ => "webhook",
    }
}

fn normalize_messenger_mode(provider: &str, transport_mode: &str) -> &'static str {
    match transport_mode {
        "webhook" => "webhook",
        "polling" => "polling",
        "socket" => "socket",
        _ => default_messenger_mode(provider),
    }
}

fn has_vault_credentials(vault: &ServerVault, connector_id: &str) -> bool {
    connectors_runtime::connector_vault_key(connector_id)
        .ok()
        .is_some_and(|key| vault.get_secret(&key).is_some())
}

fn select_messenger_record<'a>(
    list: &'a [ConnectorRuntimeRecord],
    vault: &ServerVault,
    provider: &str,
) -> Option<&'a ConnectorRuntimeRecord> {
    list.iter()
        .find(|rec| rec.id == provider && rec.kind.eq_ignore_ascii_case(provider))
        .or_else(|| {
            list.iter().find(|rec| {
                rec.kind.eq_ignore_ascii_case(provider) && has_vault_credentials(vault, &rec.id)
            })
        })
        .or_else(|| {
            list.iter()
                .find(|rec| rec.kind.eq_ignore_ascii_case(provider))
        })
}

fn polling_active(status: &Value, rec: &ConnectorRuntimeRecord, receiving: bool) -> bool {
    receiving && status["hasCredentials"] == true && rec.receives_on_its_own()
}

fn connector_list_item(
    vault: &ServerVault,
    rec: &ConnectorRuntimeRecord,
    receiving: bool,
) -> Value {
    let mut status = hydrate_connector_status(vault, rec);
    let polling = status["autoReceive"]
        .is_boolean()
        .then(|| polling_active(&status, rec, receiving));
    status["pollingActive"] = json!(polling);
    status
}

fn build_messenger_adapter_status(
    provider: &str,
    rec: Option<&ConnectorRuntimeRecord>,
    vault: &ServerVault,
    receiving: bool,
) -> Value {
    let webhook_path = format!("/api/channels/connectors/{provider}/webhook");
    let Some(rec) = rec else {
        return json!({
            "provider": provider,
            "connectorId": Value::Null,
            "configured": false,
            "enabled": false,
            "mode": default_messenger_mode(provider),
            "webhookPath": webhook_path,
            "signatureAlgorithm": CHANNEL_WEBHOOK_SIGNATURE_ALGORITHM,
            "signatureHeader": CHANNEL_WEBHOOK_SIGNATURE_HEADER,
            "timestampHeader": CHANNEL_WEBHOOK_TIMESTAMP_HEADER,
            "signatureVerified": false,
            "hasCredentials": false,
            "credentialFingerprint": Value::Null,
            "lastInboundAt": Value::Null,
            "lastOutboundAt": Value::Null,
            "lastError": Value::Null,
            "pollingActive": false,
        });
    };

    let mut status = hydrate_connector_status(vault, rec);
    let has_credentials = status
        .get("hasCredentials")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let configured = has_credentials;
    let enabled = configured && rec.state != "paused";
    let mode = normalize_messenger_mode(provider, &rec.transport_mode);
    let polling = polling_active(&status, rec, receiving);
    if let Some(obj) = status.as_object_mut() {
        obj.insert("provider".to_string(), Value::String(provider.to_string()));
        obj.insert("connectorId".to_string(), Value::String(rec.id.clone()));
        obj.insert("configured".to_string(), Value::Bool(configured));
        obj.insert("enabled".to_string(), Value::Bool(enabled));
        obj.insert("mode".to_string(), Value::String(mode.to_string()));
        obj.insert("webhookPath".to_string(), Value::String(webhook_path));
        obj.insert(
            "signatureAlgorithm".to_string(),
            Value::String(CHANNEL_WEBHOOK_SIGNATURE_ALGORITHM.to_string()),
        );
        obj.insert(
            "signatureHeader".to_string(),
            Value::String(CHANNEL_WEBHOOK_SIGNATURE_HEADER.to_string()),
        );
        obj.insert(
            "timestampHeader".to_string(),
            Value::String(CHANNEL_WEBHOOK_TIMESTAMP_HEADER.to_string()),
        );
        obj.insert("signatureVerified".to_string(), Value::Bool(false));
        obj.insert("pollingActive".to_string(), Value::Bool(polling));
    }
    status
}

fn build_channel_connectors_list(
    list: &[ConnectorRuntimeRecord],
    vault: &ServerVault,
    receiving: bool,
) -> Vec<Value> {
    MESSENGER_PROVIDERS
        .iter()
        .map(|provider| {
            let rec = select_messenger_record(list, vault, provider);
            build_messenger_adapter_status(provider, rec, vault, receiving)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum RequestedConnectorTarget {
    Unspecified,
    ExplicitNull,
    ExplicitId(String),
}

fn validate_path_matching_field(
    obj: &Map<String, Value>,
    field: &str,
    provider: &str,
) -> Result<(), (StatusCode, &'static str, String)> {
    match obj.get(field) {
        None | Some(Value::Null) => Ok(()),
        Some(Value::String(s)) if s.trim() == provider => Ok(()),
        Some(_) => Err((
            StatusCode::BAD_REQUEST,
            "connector_provider_mismatch",
            format!("{field} must match path provider '{provider}'"),
        )),
    }
}

fn validate_connector_id_str(
    field: &str,
    raw: &str,
) -> Result<String, (StatusCode, &'static str, String)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || !is_valid_connector_id(trimmed) {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_connector_id",
            format!("{field} must contain only ASCII letters, digits, '.', '_', or '-'"),
        ));
    }
    Ok(trimmed.to_string())
}

fn extract_put_requested_target(
    obj: &mut Map<String, Value>,
    provider: &str,
    raw_query: Option<&str>,
) -> Result<RequestedConnectorTarget, (StatusCode, &'static str, String)> {
    let query_cid = match parse_query_map(raw_query).get("connectorId") {
        None => None,
        Some(raw) => Some(validate_connector_id_str("connectorId", raw)?),
    };
    let body_cid = match obj.remove("connectorId") {
        None => RequestedConnectorTarget::Unspecified,
        Some(Value::Null) => RequestedConnectorTarget::ExplicitNull,
        Some(Value::String(s)) => {
            RequestedConnectorTarget::ExplicitId(validate_connector_id_str("connectorId", &s)?)
        }
        Some(_) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_connector_id",
                "connectorId must be a string or null".to_string(),
            ));
        }
    };
    let body_id = match obj.get("id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(validate_connector_id_str("id", s)?),
        Some(_) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "invalid_connector_id",
                "id must be a string".to_string(),
            ));
        }
    };
    let mut merged = match (body_cid, body_id) {
        (RequestedConnectorTarget::ExplicitId(c), Some(i)) if c != i => {
            return Err((
                StatusCode::BAD_REQUEST,
                "connector_provider_mismatch",
                "id must match connectorId".to_string(),
            ));
        }
        (RequestedConnectorTarget::ExplicitNull, Some(_)) => {
            return Err((
                StatusCode::BAD_REQUEST,
                "connector_provider_mismatch",
                "id conflicts with null connectorId".to_string(),
            ));
        }
        (RequestedConnectorTarget::ExplicitId(c), _) => RequestedConnectorTarget::ExplicitId(c),
        (RequestedConnectorTarget::ExplicitNull, None) => RequestedConnectorTarget::ExplicitNull,
        (RequestedConnectorTarget::Unspecified, Some(i)) => RequestedConnectorTarget::ExplicitId(i),
        (RequestedConnectorTarget::Unspecified, None) => RequestedConnectorTarget::Unspecified,
    };
    if let Some(q) = query_cid {
        match &merged {
            RequestedConnectorTarget::ExplicitId(c) if *c != q => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "connector_provider_mismatch",
                    "connectorId query must match request body".to_string(),
                ));
            }
            RequestedConnectorTarget::ExplicitNull => {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "connector_provider_mismatch",
                    "connectorId query conflicts with null body connectorId".to_string(),
                ));
            }
            _ => {
                merged = RequestedConnectorTarget::ExplicitId(q);
            }
        }
    }
    if let RequestedConnectorTarget::ExplicitId(ref cid) = merged
        && MESSENGER_PROVIDERS.contains(&cid.as_str())
        && cid != provider
    {
        return Err((
            StatusCode::BAD_REQUEST,
            "connector_provider_mismatch",
            format!("connectorId '{cid}' cannot target path provider '{provider}'"),
        ));
    }
    Ok(merged)
}

fn extract_delete_requested_target(
    raw_query: Option<&str>,
    provider: &str,
) -> Result<Option<String>, (StatusCode, &'static str, String)> {
    let q = parse_query_map(raw_query);
    let Some(raw) = q.get("connectorId") else {
        return Ok(None);
    };
    let cid = validate_connector_id_str("connectorId", raw)?;
    if MESSENGER_PROVIDERS.contains(&cid.as_str()) && cid != provider {
        return Err((
            StatusCode::BAD_REQUEST,
            "connector_provider_mismatch",
            format!("connectorId '{cid}' cannot target path provider '{provider}'"),
        ));
    }
    Ok(Some(cid))
}

fn resolve_messenger_put_target(
    list: &[ConnectorRuntimeRecord],
    vault: &ServerVault,
    provider: &str,
    requested: &RequestedConnectorTarget,
) -> Result<String, (StatusCode, &'static str, String)> {
    let selected = select_messenger_record(list, vault, provider);
    let selected_id = selected.map(|rec| rec.id.as_str());
    match requested {
        RequestedConnectorTarget::Unspecified => Ok(selected_id.unwrap_or(provider).to_string()),
        RequestedConnectorTarget::ExplicitNull => {
            if let Some(current) = selected_id {
                return Err((
                    StatusCode::CONFLICT,
                    "connector_target_mismatch",
                    format!(
                        "Provider '{provider}' already has selected connector '{current}'; refresh before configuring"
                    ),
                ));
            }
            Ok(provider.to_string())
        }
        RequestedConnectorTarget::ExplicitId(req_id) => {
            if let Some(existing) = list.iter().find(|rec| rec.id == *req_id)
                && !existing.kind.eq_ignore_ascii_case(provider)
            {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "connector_provider_mismatch",
                    format!(
                        "connectorId '{req_id}' belongs to provider '{}', not '{provider}'",
                        existing.kind
                    ),
                ));
            }
            if selected_id == Some(req_id.as_str()) {
                return Ok(req_id.clone());
            }
            if selected_id.is_none() && req_id == provider {
                return Ok(req_id.clone());
            }
            Err((
                StatusCode::CONFLICT,
                "connector_target_mismatch",
                format!(
                    "Requested connectorId '{req_id}' does not match currently selected '{provider}' connector"
                ),
            ))
        }
    }
}

fn resolve_messenger_delete_target(
    list: &[ConnectorRuntimeRecord],
    vault: &ServerVault,
    provider: &str,
    requested_id: Option<&str>,
) -> Result<Option<String>, (StatusCode, &'static str, String)> {
    let selected = select_messenger_record(list, vault, provider);
    let selected_id = selected.map(|rec| rec.id.as_str());
    match requested_id {
        None => Ok(selected_id.map(str::to_string)),
        Some(req_id) => {
            if let Some(existing) = list.iter().find(|rec| rec.id == req_id)
                && !existing.kind.eq_ignore_ascii_case(provider)
            {
                return Err((
                    StatusCode::BAD_REQUEST,
                    "connector_provider_mismatch",
                    format!(
                        "connectorId '{req_id}' belongs to provider '{}', not '{provider}'",
                        existing.kind
                    ),
                ));
            }
            if selected_id == Some(req_id) {
                return Ok(Some(req_id.to_string()));
            }
            Err((
                StatusCode::CONFLICT,
                "connector_target_mismatch",
                format!(
                    "Requested connectorId '{req_id}' does not match currently selected '{provider}' connector"
                ),
            ))
        }
    }
}

fn normalize_channel_connector_upsert_body(
    provider: &str,
    body: &mut Value,
    raw_query: Option<&str>,
) -> Result<RequestedConnectorTarget, (StatusCode, &'static str, String)> {
    let Some(obj) = body.as_object_mut() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_body",
            "Request body must be a JSON object".to_string(),
        ));
    };
    validate_path_matching_field(obj, "kind", provider)?;
    let requested = extract_put_requested_target(obj, provider, raw_query)?;
    obj.insert("kind".to_string(), Value::String(provider.to_string()));
    if !MESSENGER_PROVIDERS.contains(&provider) {
        if let RequestedConnectorTarget::ExplicitId(ref cid) = requested
            && cid != provider
        {
            return Err((
                StatusCode::BAD_REQUEST,
                "connector_provider_mismatch",
                format!("id must match path provider '{provider}'"),
            ));
        }
        obj.insert("id".to_string(), Value::String(provider.to_string()));
        return Ok(requested);
    }
    let tentative_id = match &requested {
        RequestedConnectorTarget::ExplicitId(cid) => cid.clone(),
        _ => provider.to_string(),
    };
    obj.insert("id".to_string(), Value::String(tentative_id));
    let missing_transport_mode = match obj.get("transportMode") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(_) => false,
    };
    if missing_transport_mode
        && let Some(mode_str) = obj
            .remove("mode")
            .and_then(|v| v.as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
    {
        obj.insert("transportMode".to_string(), Value::String(mode_str));
    }
    let missing_secrets = matches!(obj.get("secrets"), None | Some(Value::Null));
    if missing_secrets {
        let mut saw_flat_secret_key = false;
        let mut secrets_map = Map::new();
        for key in FLAT_CHANNEL_SECRET_KEYS {
            if let Some(val) = obj.remove(key) {
                saw_flat_secret_key = true;
                if val.is_null() {
                    secrets_map.insert(key.to_string(), Value::Null);
                } else if let Some(trimmed) = val.as_str().map(str::trim).filter(|s| !s.is_empty())
                {
                    secrets_map.insert(key.to_string(), Value::String(trimmed.to_string()));
                }
            }
        }
        if saw_flat_secret_key && secrets_map.is_empty() {
            return Err((
                StatusCode::BAD_REQUEST,
                "empty_secrets",
                "Connector credentials must include at least one non-empty string secret"
                    .to_string(),
            ));
        }
        if let Some(tg_secret) = secrets_map.get("webhookSecretToken").cloned() {
            secrets_map
                .entry("webhookSecret".to_string())
                .or_insert(tg_secret);
        }
        if !secrets_map.is_empty() {
            obj.insert("secrets".to_string(), Value::Object(secrets_map));
        }
    }
    let has_secrets = obj.get("secrets").is_some_and(|v| !v.is_null());
    let missing_state = match obj.get("state") {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.trim().is_empty(),
        Some(_) => false,
    };
    if has_secrets && missing_state {
        obj.insert(
            "state".to_string(),
            Value::String("disconnected".to_string()),
        );
    }
    Ok(requested)
}

fn generate_confirmation_code() -> Result<String, &'static str> {
    let mut raw = [0u8; 8];
    getrandom::fill(&mut raw).map_err(|_| "os_rng_unavailable")?;
    let mut out = String::with_capacity(8);
    for b in raw {
        out.push(PAIRING_CODE_ALPHABET[(b & 31) as usize] as char);
    }
    Ok(out)
}

fn generate_channel_token() -> Result<String, &'static str> {
    let mut raw = [0u8; 32];
    getrandom::fill(&mut raw).map_err(|_| "os_rng_unavailable")?;
    let mut out = String::with_capacity(CHANNEL_TOKEN_PREFIX.len() + 64);
    out.push_str(CHANNEL_TOKEN_PREFIX);
    for b in raw {
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

fn parse_required_string(body: &Value, field: &str) -> Result<String, String> {
    body.get(field)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| format!("{field} must be a non-empty string"))
}

fn parse_required_string_vec(body: &Value, field: &str) -> Result<Vec<String>, String> {
    let arr = body
        .get(field)
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{field} must be an array of strings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str() else {
            return Err(format!("{field} entries must be strings"));
        };
        out.push(s.to_string());
    }
    Ok(out)
}

fn parse_opt_string_vec(body: &Value, field: &str) -> Result<Option<Vec<String>>, String> {
    match body.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(arr)) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                let Some(s) = item.as_str() else {
                    return Err(format!("{field} entries must be strings"));
                };
                out.push(s.to_string());
            }
            Ok(Some(out))
        }
        Some(_) => Err(format!("{field} must be an array of strings")),
    }
}

fn parse_opt_i64(body: &Value, field: &str) -> Result<Option<i64>, String> {
    match body.get(field) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_i64()
            .map(Some)
            .ok_or_else(|| format!("{field} must be an integer")),
    }
}

fn require_local_pairing_ingress(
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

fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    handle_with_headers(method, path, None, ctx).await
}

pub async fn handle_with_headers(
    method: &Method,
    path: &str,
    headers: Option<&http::HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/webhooks" || path.starts_with("/webhooks/") {
        return channels_ops::handle_webhooks(method, path, headers, ctx).await;
    }
    if path.starts_with("/channels") {
        return handle_channels(method, path, headers, ctx).await;
    }
    if path == "/connectors" || path.starts_with("/connectors/") {
        return handle_connectors(method, path, ctx).await;
    }
    None
}

async fn handle_channels(
    method: &Method,
    path: &str,
    headers: Option<&http::HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/channels").unwrap_or("");
    let b1 = ctx.as_batch1();

    if *method == Method::GET && (sub == "/ingress" || sub == "/status") {
        return Some(channels_ops::handle_channel_ingress_or_status(ctx).await);
    }
    if sub == "/tickets" || sub.starts_with("/tickets/") {
        return channels_ops::handle_channel_tickets(method, sub, ctx).await;
    }
    if sub == "/inbound" || sub.starts_with("/inbound/") {
        return channels_ops::handle_channel_inbound_routes(method, sub, ctx).await;
    }

    match (method, sub) {
        (&Method::GET, "/connectors") => {
            let vault = resolve_vault(ctx);
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                channels_ops::visible_connectors(db, &scope)
            })
            .await;
            return Some(match res {
                Ok(list) => {
                    let adapters = build_channel_connectors_list(
                        &list,
                        &vault,
                        telegram_receive::is_on(ctx.state),
                    );
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "connectors": adapters, "recentEvents": [] }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::GET, "/pairings") => {
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                channels_ops::visible_channel_pairings(db, &scope)
            })
            .await;
            return Some(match res {
                Ok(list) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "pairings": list.pairings, "pending": list.pending }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/pairings/request") => {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel pairing request must be initiated via a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let provider = match parse_required_string(&body, "provider") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_provider", &msg));
                }
            };
            let sender_id = match parse_required_string(&body, "senderId") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_sender_id", &msg));
                }
            };
            let display_name = match parse_required_string(&body, "displayName") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_display_name", &msg));
                }
            };
            let requested_scopes = match parse_required_string_vec(&body, "requestedScopes") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "empty_channel_scopes", &msg));
                }
            };
            let allowed_projects = match parse_opt_string_vec(&body, "allowedProjects") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_project_id", &msg));
                }
            };
            let ttl_ms = match parse_opt_i64(&body, "ttlMs") {
                Ok(v) => v,
                Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_ttl", &msg)),
            };
            let confirmation_code = match generate_confirmation_code() {
                Ok(code) => code,
                Err(code) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        code,
                        "Failed to generate pairing confirmation code",
                    ));
                }
            };
            let confirmation_code_hash = sha256_lower_hex(confirmation_code.as_bytes());
            let input = CreateChannelPairingRequestInput {
                provider,
                sender_id,
                display_name,
                requested_scopes,
                allowed_projects,
                confirmation_code_hash,
                ttl_ms,
            };
            let res = run_db(ctx.db, move |db| db.create_channel_pairing_request(&input)).await;
            return Some(match res {
                Ok(pending) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    with_no_store(json_response_opts(
                        StatusCode::CREATED,
                        &json!({
                            "id": pending.pairing_id,
                            "pairingId": pending.pairing_id,
                            "status": "pending",
                            "confirmationCode": confirmation_code,
                            "pending": pending
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ))
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        (&Method::POST, "/pairings/confirm") => {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel pairing must be confirmed interactively via a local Nara session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            if body.get("confirmedHuman") != Some(&Value::Bool(true)) {
                return Some(ctx.err(
                    StatusCode::BAD_REQUEST,
                    "human_confirmation_required",
                    "Explicit confirmedHuman: true is required to confirm channel pairing",
                ));
            }
            let raw_pairing_id = body
                .get("pairingId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let raw_id = body
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let pairing_id = match (raw_pairing_id, raw_id) {
                (Some(a), Some(b)) if a != b => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_pairing_id",
                        "pairingId and id must match when both are provided",
                    ));
                }
                (Some(a), _) => a.to_string(),
                (None, Some(b)) => b.to_string(),
                (None, None) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_pairing_id",
                        "pairingId must be a non-empty string",
                    ));
                }
            };
            let confirmation_code = match parse_required_string(&body, "confirmationCode") {
                Ok(v) if v.len() <= 64 => v,
                _ => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_confirmation_code",
                        "confirmationCode must be a non-empty string up to 64 characters",
                    ));
                }
            };
            let granted_scopes = match parse_opt_string_vec(&body, "grantedScopes") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "empty_channel_scopes", &msg));
                }
            };
            let granted_projects = match parse_opt_string_vec(&body, "grantedProjects") {
                Ok(v) => v,
                Err(msg) => {
                    return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_project_id", &msg));
                }
            };
            let is_owner = match body.get("isOwner") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(v)) => *v,
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_is_owner",
                        "isOwner must be a boolean",
                    ));
                }
            };
            let ttl_ms = match parse_opt_i64(&body, "ttlMs") {
                Ok(v) => v,
                Err(msg) => return Some(ctx.err(StatusCode::BAD_REQUEST, "invalid_ttl", &msg)),
            };
            let candidate_code_hash =
                sha256_lower_hex(confirmation_code.to_ascii_uppercase().as_bytes());
            let token = match generate_channel_token() {
                Ok(t) => t,
                Err(code) => {
                    return Some(ctx.err(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        code,
                        "Failed to mint channel pairing token",
                    ));
                }
            };
            let token_hash = sha256_lower_hex(token.as_bytes());
            let input = ConfirmChannelPairingInput {
                pairing_id,
                candidate_code_hash,
                granted_scopes,
                granted_projects,
                is_owner,
                token_hash,
                ttl_ms,
            };
            let res = run_db(ctx.db, move |db| db.confirm_channel_pairing(&input)).await;
            return Some(match res {
                Ok(record) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    with_no_store(json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "ok": true,
                            "id": record.id,
                            "status": "confirmed",
                            "token": token,
                            "record": record
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ))
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        _ => {}
    }

    if let Some(pid) = sub.strip_prefix("/pairings/")
        && !pid.is_empty()
        && !pid.contains('/')
        && *method == Method::DELETE
    {
        if let Err((st, code, msg)) = require_local_pairing_ingress(
            ctx.ingress_mode,
            ctx.actor,
            "Channel pairing revocation requires a local Nara session",
        ) {
            return Some(ctx.err(st, code, &msg));
        }
        let pid_lookup = pid.to_string();
        let lock_id = match run_db(ctx.db, move |db| {
            db.resolve_channel_pairing_lock_id(&pid_lookup)
        })
        .await
        {
            Ok(id) => id,
            Err(err) => return Some(db_error_response(err, &b1)),
        };
        let pair_lock = ctx.state.card_commit_lock("pairing_lifecycle", &lock_id);
        let pair_guard = pair_lock.lock().await;
        let pid_owned = pid.to_string();
        let res = run_db(ctx.db, move |db| db.revoke_channel_pairing(&pid_owned)).await;
        drop(pair_guard);
        return Some(match res {
            Ok(true) => {
                sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true, "id": pid }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Ok(false) => ctx.err(
                StatusCode::NOT_FOUND,
                "pairing_not_found",
                "Channel pairing not found",
            ),
            Err(err) => db_error_response(err, &b1),
        });
    }

    if let Some(rest) = sub.strip_prefix("/connectors/") {
        let mut parts = rest.splitn(2, '/');
        let provider = parts.next()?.to_string();
        let action = parts.next();
        if action.is_none() && *method == Method::PUT {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel connector configuration requires a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let mut body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let requested_target = match normalize_channel_connector_upsert_body(
                &provider,
                &mut body,
                ctx.raw_query,
            ) {
                Ok(target) => target,
                Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
            };
            let channel_provider = MESSENGER_PROVIDERS
                .contains(&provider.as_str())
                .then_some(provider.as_str());
            let conn_lock = ctx.state.card_commit_lock("connector_lifecycle", &provider);
            let _conn_guard = conn_lock.lock().await;
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            if let Some(prov) = channel_provider {
                let vault = resolve_vault(ctx);
                let list = match run_db(ctx.db, |db| db.list_connectors_rich()).await {
                    Ok(list) => list,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let target_id =
                    match resolve_messenger_put_target(&list, &vault, prov, &requested_target) {
                        Ok(id) => id,
                        Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
                    };
                let extra_lock = (target_id != provider).then(|| {
                    ctx.state
                        .card_commit_lock("connector_lifecycle", &target_id)
                });
                let _extra_guard = match &extra_lock {
                    Some(lock) => {
                        let guard = lock.lock().await;
                        if let Err(resp) = require_connector_gate_open(ctx).await {
                            return Some(*resp);
                        }
                        let list2 = match run_db(ctx.db, |db| db.list_connectors_rich()).await {
                            Ok(list) => list,
                            Err(err) => return Some(db_error_response(err, &b1)),
                        };
                        match resolve_messenger_put_target(&list2, &vault, prov, &requested_target)
                        {
                            Ok(rechecked) if rechecked == target_id => Some(guard),
                            Ok(_) => {
                                return Some(ctx.err(
                                    StatusCode::CONFLICT,
                                    "connector_target_mismatch",
                                    "Selected connector changed concurrently; refresh and retry",
                                ));
                            }
                            Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
                        }
                    }
                    None => None,
                };
                if let Some(obj) = body.as_object_mut() {
                    obj.insert("id".to_string(), Value::String(target_id));
                }
                return Some(
                    upsert_connector_with_vault(body, StatusCode::OK, Some(prov), ctx).await,
                );
            }
            return Some(upsert_connector_with_vault(body, StatusCode::OK, None, ctx).await);
        }
        if action.is_none() && *method == Method::DELETE {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Channel connector removal requires a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            if !crate::personal_access::is_install_owner(&ctx.as_batch2()) {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Local owner required",
                ));
            }
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let is_messenger = MESSENGER_PROVIDERS.contains(&provider.as_str());
            let requested_id = if is_messenger {
                match extract_delete_requested_target(ctx.raw_query, &provider) {
                    Ok(cid) => cid,
                    Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
                }
            } else {
                None
            };
            let conn_lock = ctx.state.card_commit_lock("connector_lifecycle", &provider);
            let _conn_guard = conn_lock.lock().await;
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let vault = resolve_vault(ctx);
            if is_messenger {
                let list = match run_db(ctx.db, |db| db.list_connectors_rich()).await {
                    Ok(list) => list,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let target_id = match resolve_messenger_delete_target(
                    &list,
                    &vault,
                    &provider,
                    requested_id.as_deref(),
                ) {
                    Ok(id) => id,
                    Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
                };
                let Some(target_id) = target_id else {
                    let adapter = build_messenger_adapter_status(&provider, None, &vault, false);
                    return Some(json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": false, "connector": adapter }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let extra_lock = (target_id != provider).then(|| {
                    ctx.state
                        .card_commit_lock("connector_lifecycle", &target_id)
                });
                let _extra_guard = match &extra_lock {
                    Some(lock) => {
                        let guard = lock.lock().await;
                        if let Err(resp) = require_connector_gate_open(ctx).await {
                            return Some(*resp);
                        }
                        let list2 = match run_db(ctx.db, |db| db.list_connectors_rich()).await {
                            Ok(list) => list,
                            Err(err) => return Some(db_error_response(err, &b1)),
                        };
                        match resolve_messenger_delete_target(
                            &list2,
                            &vault,
                            &provider,
                            requested_id.as_deref(),
                        ) {
                            Ok(Some(rechecked)) if rechecked == target_id => Some(guard),
                            Ok(_) => {
                                return Some(ctx.err(
                                    StatusCode::CONFLICT,
                                    "connector_target_mismatch",
                                    "Selected connector changed concurrently; refresh and retry",
                                ));
                            }
                            Err((st, code, msg)) => return Some(ctx.err(st, code, &msg)),
                        }
                    }
                    None => None,
                };
                let cid_del = target_id.clone();
                let prov_hint = provider.clone();
                let deleted = match run_db(ctx.db, move |db| {
                    db.delete_connector_atomic(&cid_del, Some(&prov_hint))
                })
                .await
                {
                    Ok(deleted) => {
                        if deleted {
                            ctx.state.personal_reads.clear_connector(&target_id);
                            delete_connector_secrets(&vault, &target_id);
                        }
                        deleted
                    }
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                drop(_extra_guard);
                let remaining = match run_db(ctx.db, |db| db.list_connectors_rich()).await {
                    Ok(list) => list,
                    Err(err) => return Some(db_error_response(err, &b1)),
                };
                let rec = select_messenger_record(&remaining, &vault, &provider);
                let adapter = build_messenger_adapter_status(
                    &provider,
                    rec,
                    &vault,
                    telegram_receive::is_on(ctx.state),
                );
                return Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": deleted, "connector": adapter }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
            let prov_del = provider.clone();
            let res = run_db(ctx.db, move |db| {
                db.delete_connector_atomic(&prov_del, Some(&prov_del))
            })
            .await;
            return Some(match res {
                Ok(deleted) => {
                    if deleted {
                        ctx.state.personal_reads.clear_connector(&provider);
                        delete_connector_secrets(&vault, &provider);
                    }
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": deleted }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if let Some(act) = action {
            return channels_ops::handle_channel_connector_delivery(
                method, &provider, act, headers, ctx,
            )
            .await;
        }
    }

    None
}

const CONNECTOR_SSRF_KEYS: &[&str] = &[
    "apiBaseUrl",
    "webhookUrl",
    "endpoint",
    "url",
    "baseUrl",
    "oauthAuthorizeUrl",
    "oauthTokenUrl",
];

async fn upsert_connector_with_vault(
    mut body: Value,
    ok_status: StatusCode,
    channel_provider: Option<&str>,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    let b1 = ctx.as_batch1();
    if let Err(msg) = check_opt_connector_urls(&body, CONNECTOR_SSRF_KEYS, ctx) {
        return ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg);
    }
    if let Some(cfg) = body.get("config")
        && let Err(msg) = check_opt_connector_urls(cfg, CONNECTOR_SSRF_KEYS, ctx)
    {
        return ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg);
    }
    let requested_mode = match requested_persistence_mode(&body) {
        Ok(m) => m,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_persistence_mode", &msg),
    };
    let resolved_id = match body.get("id") {
        None | Some(Value::Null) => new_uuid(),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                new_uuid()
            } else {
                trimmed.to_string()
            }
        }
        Some(_) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_connector_id",
                "id must be a string",
            );
        }
    };
    if !is_valid_connector_id(&resolved_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_connector_id",
            "Connector id must contain only ASCII letters, digits, '.', '_', or '-'",
        );
    }
    if let Some(obj) = body.as_object_mut() {
        obj.insert("id".to_string(), Value::String(resolved_id.clone()));
    }

    let vault = resolve_vault(ctx);
    let _ = vault.check_vault_file();
    let had_prior_secret = connectors_runtime::load_connector_secrets(&vault, &resolved_id);
    let was_remembered = connector_is_remembered(&vault, &resolved_id);
    let lookup_id = resolved_id.clone();
    let existing = match run_db(ctx.db, move |db| {
        db.get_connector_runtime_record(&lookup_id)
    })
    .await
    {
        Ok(existing) => existing,
        Err(err) => return db_error_response(err, &b1),
    };
    let existing_kind = existing.map(|rec| rec.kind);
    if body.get("kind").is_none_or(Value::is_null)
        && let (Some(obj), Some(kind)) = (body.as_object_mut(), &existing_kind)
    {
        obj.insert("kind".to_string(), Value::String(kind.clone()));
    }
    let sent_kind = body.get("kind").and_then(Value::as_str).map(str::trim);
    let same_connector = existing_kind.is_some() && existing_kind.as_deref() == sent_kind;
    let changes_kind = existing_kind.is_some() && !same_connector;
    let persistence_mode = requested_mode.unwrap_or(if same_connector && was_remembered {
        PersistenceMode::Remember
    } else {
        PersistenceMode::MemoryOnly
    });
    let mut vault_warning = None;
    let mut secret_undo = None;
    let mut saved = had_prior_secret
        .filter(|_| same_connector)
        .unwrap_or_default();
    let replaced_outside = drop_values_sent_outside_secrets(&mut saved, &body);
    let kept = match body.get("secrets") {
        Some(sent) if !sent.is_null() => Some(merge_connector_secrets(&saved, sent)),
        _ => (replaced_outside && !saved.is_empty()).then_some(Value::Object(saved)),
    };
    let leaves_disk = was_remembered
        && persistence_mode == PersistenceMode::MemoryOnly
        && (kept.is_some() || requested_mode.is_some());
    let drops_secrets = changes_kind && kept.is_none();
    let forgotten = if leaves_disk || (was_remembered && drops_secrets) {
        match forget_remembered_secrets(&vault, &resolved_id) {
            Ok(forgotten) => forgotten,
            Err((st, code, msg)) => return ctx.err(st, code, &msg),
        }
    } else {
        None
    };
    let (vault_ref, fingerprint, configured_keys) = match kept {
        Some(kept) => {
            match resave_connector_secrets(&vault, &resolved_id, &kept, persistence_mode) {
                Ok(meta) => {
                    vault_warning = meta.warning;
                    secret_undo = Some(meta.undo);
                    (
                        Some(meta.vault_ref),
                        Some(meta.fingerprint),
                        Some(meta.configured_keys),
                    )
                }
                Err((st, code, msg)) => {
                    restore_remembered_secrets(&vault, forgotten);
                    return ctx.err(st, code, &msg);
                }
            }
        }
        None => (None, None, None),
    };

    let vref = vault_ref.clone();
    let fp = fingerprint.clone();
    let keys = configured_keys.clone();
    let res = run_db(ctx.db, move |db| {
        db.upsert_connector_with_vault_meta(&body, vref.as_deref(), fp.as_deref(), keys.as_deref())
    })
    .await;

    match res {
        Ok(rec) => {
            ctx.state.personal_reads.clear_connector(&rec.id);
            if drops_secrets {
                delete_connector_secrets(&vault, &resolved_id);
            }
            ctx.state.telegram_receive_notify.notify_one();
            let status_json = match channel_provider {
                Some(provider) => build_messenger_adapter_status(
                    provider,
                    Some(&rec),
                    &vault,
                    telegram_receive::is_on(ctx.state),
                ),
                None => hydrate_connector_status(&vault, &rec),
            };
            let mut envelope = json!({
                "connector": status_json,
                "id": rec.id,
            });
            if let Some(warning) = vault_warning {
                envelope["vaultWarning"] = serde_json::to_value(warning).unwrap_or(Value::Null);
            }
            with_no_store(json_response_opts(
                ok_status,
                &envelope,
                ctx.csp_host,
                ctx.skip_csp,
            ))
        }
        Err(err) => {
            if let Some(undo) = secret_undo {
                vault.undo_write(undo);
            }
            restore_remembered_secrets(&vault, forgotten);
            db_error_response(err, &b1)
        }
    }
}

async fn handle_connectors(
    method: &Method,
    path: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let sub = path.strip_prefix("/connectors").unwrap_or("");
    let b1 = ctx.as_batch1();

    if sub.is_empty() || sub == "/" {
        if *method == Method::GET {
            let vault = resolve_vault(ctx);
            let gate = match build_connector_gate_state(ctx).await {
                Ok(g) => g,
                Err(resp) => return Some(*resp),
            };
            let receiving = telegram_receive::is_on(ctx.state);
            let scope = crate::routes_batch3::request_read_scope(ctx);
            let res = run_db(ctx.db, move |db| {
                let connectors = channels_ops::visible_connectors(db, &scope)?;
                let mut mcp_connectors = db.list_mcp_connector_summaries()?;
                crate::mobile_project_scope::retain_rows_in_scope(db, &scope, &mut mcp_connectors)?;
                Ok((connectors, mcp_connectors))
            })
            .await;
            return Some(match res {
                Ok((list, mcp_connectors)) => {
                    let hydrated: Vec<Value> = list
                        .iter()
                        .map(|rec| connector_list_item(&vault, rec, receiving))
                        .collect();
                    json_response_opts(
                        StatusCode::OK,
                        &json!({
                            "connectors": hydrated,
                            "gate": gate,
                            "mcpConnectors": mcp_connectors,
                            "oauthConfiguredProviders": oauth_configured_providers(),
                        }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let body = match ctx.parse_json() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let named_id = body
                .get("id")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|id| !id.is_empty());
            let conn_lock =
                named_id.map(|id| ctx.state.card_commit_lock("connector_lifecycle", id));
            let _conn_guard = match &conn_lock {
                Some(lock) => {
                    let guard = lock.lock().await;
                    if let Err(resp) = require_connector_gate_open(ctx).await {
                        return Some(*resp);
                    }
                    Some(guard)
                }
                None => None,
            };
            return Some(upsert_connector_with_vault(body, StatusCode::CREATED, None, ctx).await);
        }
    }

    if let Some(rest) = sub.strip_prefix("/bots/") {
        let segs: Vec<&str> = rest.split('/').collect();
        if segs.len() == 2 && segs[1] == "bindings" && *method == Method::GET {
            let bid = segs[0].to_string();
            let bid_resp = bid.clone();
            let res = run_db(ctx.db, move |db| db.list_bot_channel_bindings(&bid)).await;
            return Some(match res {
                Ok(bindings) => json_response_opts(
                    StatusCode::OK,
                    &json!({ "botId": bid_resp, "bindings": bindings }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
        if segs.len() == 3 && segs[1] == "bindings" && *method == Method::PUT {
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let body = match ctx.parse_json_or_empty() {
                Ok(v) => v,
                Err(r) => return Some(*r),
            };
            let bid = segs[0].to_string();
            let cid = segs[2].to_string();
            let mode = body
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("read_only")
                .to_string();
            let explicit_owner_only = match body.get("ownerOnlyChat") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(v)) => Some(*v),
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_owner_only_chat",
                        "ownerOnlyChat must be a boolean",
                    ));
                }
            };
            let allowlist = match body.get("allowlist") {
                None | Some(Value::Null) => json!({}),
                Some(v) if v.is_object() => v.clone(),
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_allowlist",
                        "allowlist must be a JSON object",
                    ));
                }
            };
            let allowlist_owner_only = match allowlist.get("ownerOnlyChat") {
                None | Some(Value::Null) => None,
                Some(Value::Bool(v)) => Some(*v),
                Some(_) => {
                    return Some(ctx.err(
                        StatusCode::BAD_REQUEST,
                        "invalid_allowlist",
                        "allowlist.ownerOnlyChat must be a boolean",
                    ));
                }
            };
            let owner_only = explicit_owner_only.or(allowlist_owner_only).unwrap_or(true);
            let conn_lock = ctx.state.card_commit_lock("connector_lifecycle", &cid);
            let conn_guard = conn_lock.lock().await;
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let res = run_db(ctx.db, move |db| {
                db.upsert_bot_channel_binding_atomic(&bid, &cid, &mode, owner_only, &allowlist)
            })
            .await;
            drop(conn_guard);
            return Some(match res {
                Ok(v) => {
                    ctx.state.telegram_receive_notify.notify_one();
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    let mut resp = v.clone();
                    if let Some(obj) = resp.as_object_mut() {
                        obj.insert("binding".to_string(), v);
                    }
                    json_response_opts(StatusCode::OK, &resp, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if segs.len() == 3 && segs[1] == "bindings" && *method == Method::DELETE {
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let bid = segs[0].to_string();
            let cid = segs[2].to_string();
            let conn_lock = ctx.state.card_commit_lock("connector_lifecycle", &cid);
            let _conn_guard = conn_lock.lock().await;
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let res = run_db(ctx.db, move |db| {
                db.delete_bot_channel_binding_atomic(&bid, &cid)
            })
            .await;
            return Some(match res {
                Ok(true) => {
                    sync_db_events_and_notify(ctx.db, ctx.realtime).await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Ok(false) => ctx.err(
                    StatusCode::NOT_FOUND,
                    "binding_not_found",
                    "Bot channel binding not found",
                ),
                Err(err) => db_error_response(err, &b1),
            });
        }
    }

    if let Some(rest) = sub.strip_prefix('/') {
        let mut parts = rest.splitn(2, '/');
        let cid = parts.next()?.to_string();
        if cid.is_empty() {
            return None;
        }
        let action = parts.next();
        if action.is_none() && *method == Method::DELETE {
            if let Err((st, code, msg)) = require_local_pairing_ingress(
                ctx.ingress_mode,
                ctx.actor,
                "Connector deletion requires a local Nara owner session",
            ) {
                return Some(ctx.err(st, code, &msg));
            }
            if !crate::personal_access::is_install_owner(&ctx.as_batch2()) {
                return Some(ctx.err(
                    StatusCode::FORBIDDEN,
                    "owner_required",
                    "Local owner required",
                ));
            }
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let conn_lock = ctx.state.card_commit_lock("connector_lifecycle", &cid);
            let _conn_guard = conn_lock.lock().await;
            if let Err(resp) = require_connector_gate_open(ctx).await {
                return Some(*resp);
            }
            let vault = resolve_vault(ctx);
            let cid_del = cid.clone();
            let res = run_db(ctx.db, move |db| db.delete_connector_atomic(&cid_del, None)).await;
            return Some(match res {
                Ok(deleted) => {
                    if deleted {
                        ctx.state.personal_reads.clear_connector(&cid);
                        delete_connector_secrets(&vault, &cid);
                    }
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": deleted }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(err) => db_error_response(err, &b1),
            });
        }
        if *method == Method::POST {
            match action {
                Some("test") => {
                    return Some(connectors_runtime::handle_connector_test(&cid, ctx).await);
                }
                Some("sync") => {
                    return Some(connectors_runtime::handle_connector_sync(&cid, ctx).await);
                }
                Some(
                    action @ ("oauth/refresh"
                    | "oauth/revoke-preview"
                    | "oauth/revoke"
                    | "oauth/cancel"),
                ) => {
                    return Some(super::personal_oauth::handle(ctx, &cid, action).await);
                }
                Some(action @ ("oauth/start" | "oauth/complete"))
                    if serde_json::from_slice::<Value>(ctx.body).is_ok_and(|body| {
                        body.get("personal").is_some() || body.get("session").is_some()
                    }) =>
                {
                    return Some(super::personal_oauth::handle(ctx, &cid, action).await);
                }
                Some("oauth/start") => {
                    return Some(connectors_runtime::handle_connector_oauth_start(&cid, ctx).await);
                }
                Some("oauth/complete") => {
                    return Some(
                        connectors_runtime::handle_connector_oauth_complete(&cid, ctx).await,
                    );
                }
                Some("send-request") => {
                    return Some(
                        connectors_runtime::handle_connector_send_request(&cid, ctx).await,
                    );
                }
                Some("send-execute") => {
                    if let Some(resp) = send_execute::refuse_other_projects(ctx, &cid).await {
                        return Some(resp);
                    }
                    let conn_lock = ctx.state.card_commit_lock("connector_lifecycle", &cid);
                    let _conn_guard = conn_lock.lock().await;
                    if let Some(resp) = send_execute::already_started_response(ctx, &cid).await {
                        return Some(resp);
                    }
                    if let Err(resp) = require_connector_gate_open(ctx).await {
                        return Some(*resp);
                    }
                    let cid_personal = cid.clone();
                    match run_db(ctx.db, move |db| db.is_personal_connector(&cid_personal)).await {
                        Ok(true) => {
                            return Some(ctx.err(
                                StatusCode::CONFLICT,
                                "personal_action_approval_required",
                                "Personal connectors must use the unified /api/personal-connections/actions approval path",
                            ));
                        }
                        Ok(false) => {}
                        Err(err) => return Some(db_error_response(err, &b1)),
                    }
                    if let Ok(parsed) = serde_json::from_slice::<Value>(ctx.body) {
                        let has_approval = parsed
                            .get("approvalId")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty());
                        let bot_id = parsed
                            .get("botId")
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string);
                        let has_run = parsed
                            .get("runId")
                            .and_then(Value::as_str)
                            .is_some_and(|s| !s.trim().is_empty());
                        let has_epoch = parsed.get("policyEpoch").and_then(Value::as_i64).is_some();
                        let has_preview = parsed.get("preview").is_some();
                        if has_approval
                            && has_run
                            && has_epoch
                            && has_preview
                            && let Some(bid) = bot_id
                        {
                            let cid_chk = cid.clone();
                            if let Err(err) = run_db(ctx.db, move |db| {
                                db.verify_bot_connector_send_binding(&bid, &cid_chk)
                            })
                            .await
                            {
                                return Some(db_error_response(err, &b1));
                            }
                        }
                    }
                    return Some(
                        connectors_runtime::handle_connector_send_execute(&cid, ctx).await,
                    );
                }
                _ => {}
            }
        }
    }

    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_local_ingress_or_non_owner_actor_rejects_pairing_mutations() {
        assert!(
            require_local_pairing_ingress(
                &IngressMode::Local,
                "desktop_owner:local-human",
                "local"
            )
            .is_ok()
        );
        let remote = IngressMode::TailscaleServe {
            host: "desk.example.ts.net".to_string(),
        };
        let (st, code, _) =
            require_local_pairing_ingress(&remote, "desktop_owner:local-human", "local only")
                .expect_err("must reject remote tailscale");
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(code, "local_confirmation_required");

        let ssh = IngressMode::SshAttach { attach_port: 7777 };
        for actor in ["desktop_owner:local-human", "ssh_attach:sess-1"] {
            let (st, code, _) = require_local_pairing_ingress(&ssh, actor, "local only")
                .expect_err("must reject ssh attach");
            assert_eq!(st, StatusCode::FORBIDDEN);
            assert_eq!(code, "local_confirmation_required");
        }

        for actor in ["mobile:standard", "mobile:readonly", "qa:node", "anonymous"] {
            let (st, code, _) =
                require_local_pairing_ingress(&IngressMode::Local, actor, "owner only")
                    .expect_err("must reject non-owner actor on local ingress");
            assert_eq!(st, StatusCode::FORBIDDEN);
            assert_eq!(code, "local_confirmation_required");
        }
    }

    #[test]
    fn channel_connectors_list_always_emits_four_honest_messenger_adapters() {
        let vault = ServerVault::new_for_runtime(None);
        let adapters = build_channel_connectors_list(&[], &vault, false);
        assert_eq!(adapters.len(), 4);
        let expected = [
            ("telegram", "polling"),
            ("slack", "socket"),
            ("discord", "socket"),
            ("whatsapp", "webhook"),
        ];
        for (item, (provider, mode)) in adapters.iter().zip(expected) {
            assert_eq!(item["provider"], provider);
            assert!(item["connectorId"].is_null());
            assert_eq!(item["configured"], false);
            assert_eq!(item["enabled"], false);
            assert_eq!(item["hasCredentials"], false);
            assert_eq!(item["signatureVerified"], false);
            assert_eq!(item["pollingActive"], false);
            assert_eq!(item["mode"], mode);
            assert_eq!(
                item["webhookPath"],
                format!("/api/channels/connectors/{provider}/webhook")
            );
            assert_eq!(item["signatureHeader"], CHANNEL_WEBHOOK_SIGNATURE_HEADER);
            assert_eq!(
                item["signatureAlgorithm"],
                CHANNEL_WEBHOOK_SIGNATURE_ALGORITHM
            );
        }
    }

    #[test]
    fn normalize_channel_upsert_body_maps_flat_messenger_fields_without_breaking_structured_input()
    {
        let mut flat = json!({
            "botToken": "123456:synthetic-token",
            "mode": "polling",
            "webhookSecretToken": "whsec_tg_synthetic"
        });
        assert_eq!(
            normalize_channel_connector_upsert_body("telegram", &mut flat, None),
            Ok(RequestedConnectorTarget::Unspecified)
        );
        assert_eq!(flat["id"], "telegram");
        assert_eq!(flat["kind"], "telegram");
        assert_eq!(flat["transportMode"], "polling");
        assert_eq!(flat["state"], "disconnected");
        assert!(flat.get("mode").is_none());
        assert!(flat.get("botToken").is_none());
        assert!(flat.get("webhookSecretToken").is_none());
        assert_eq!(flat["secrets"]["botToken"], "123456:synthetic-token");
        assert_eq!(flat["secrets"]["webhookSecretToken"], "whsec_tg_synthetic");
        assert_eq!(flat["secrets"]["webhookSecret"], "whsec_tg_synthetic");

        let mut structured = json!({
            "label": "Slack Structured",
            "transportMode": "webhook",
            "secrets": { "botToken": "xoxb-structured" }
        });
        assert_eq!(
            normalize_channel_connector_upsert_body("slack", &mut structured, None),
            Ok(RequestedConnectorTarget::Unspecified)
        );
        assert_eq!(structured["id"], "slack");
        assert_eq!(structured["kind"], "slack");
        assert_eq!(structured["transportMode"], "webhook");
        assert_eq!(structured["state"], "disconnected");
        assert_eq!(structured["secrets"]["botToken"], "xoxb-structured");

        let mut scoped_custom = json!({
            "connectorId": "slack-team-ops",
            "botToken": "xoxb-scoped"
        });
        assert_eq!(
            normalize_channel_connector_upsert_body("slack", &mut scoped_custom, None),
            Ok(RequestedConnectorTarget::ExplicitId(
                "slack-team-ops".to_string()
            ))
        );
        assert!(scoped_custom.get("connectorId").is_none());
        assert_eq!(scoped_custom["id"], "slack-team-ops");
        assert_eq!(scoped_custom["kind"], "slack");

        let mut pause_only = json!({ "label": "Slack Paused", "state": "paused" });
        assert_eq!(
            normalize_channel_connector_upsert_body("slack", &mut pause_only, None),
            Ok(RequestedConnectorTarget::Unspecified)
        );
        assert!(pause_only.get("secrets").is_none());
        assert_eq!(pause_only["state"], "paused");

        let mut wrong_kind = json!({ "kind": "gmail", "botToken": "123:tok" });
        let (st, code, _) =
            normalize_channel_connector_upsert_body("telegram", &mut wrong_kind, None)
                .expect_err("mismatched kind must be rejected");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "connector_provider_mismatch");

        let mut wrong_id = json!({ "id": "slack", "kind": "slack" });
        let (st, code, _) =
            normalize_channel_connector_upsert_body("telegram", &mut wrong_id, None)
                .expect_err("mismatched id must be rejected");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "connector_provider_mismatch");

        let mut wrong_id_no_kind = json!({ "id": "slack", "botToken": "123:tok" });
        let (st, code, _) =
            normalize_channel_connector_upsert_body("telegram", &mut wrong_id_no_kind, None)
                .expect_err("cross-provider messenger id must be rejected");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "connector_provider_mismatch");

        let mut blank_flat = json!({ "botToken": "   ", "mode": "polling" });
        let (st, code, _) =
            normalize_channel_connector_upsert_body("telegram", &mut blank_flat, None)
                .expect_err("blank flat secret must be rejected");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "empty_secrets");

        let mut non_string_flat = json!({ "botToken": 42 });
        let (st, code, _) =
            normalize_channel_connector_upsert_body("telegram", &mut non_string_flat, None)
                .expect_err("non-string flat secret must be rejected");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "empty_secrets");

        let mut non_object_body = json!(["not", "an", "object"]);
        let (st, code, _) =
            normalize_channel_connector_upsert_body("telegram", &mut non_object_body, None)
                .expect_err("non-object body must be rejected");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "invalid_body");
    }

    #[test]
    fn resolve_messenger_targets_scope_to_single_selected_connector_and_reject_stale_ids() {
        let vault = ServerVault::new_for_runtime(None);
        let mk = |id: &str, kind: &str| ConnectorRuntimeRecord {
            id: id.to_string(),
            kind: kind.to_string(),
            label: id.to_string(),
            transport_mode: "webhook".to_string(),
            state: "disconnected".to_string(),
            vault_ref: None,
            config_nonsecret: json!({}),
            cursor: json!({}),
            allowlist: json!({}),
            bound_bot_count: 0,
            last_inbound_at: None,
            last_outbound_at: None,
            last_error: None,
            created_at: "2026-01-01T00:00:00Z".to_string(),
            updated_at: "2026-01-01T00:00:00Z".to_string(),
        };
        let list = vec![
            mk("slack-a", "slack"),
            mk("slack-b", "slack"),
            mk("gmail-ops", "gmail"),
        ];

        assert_eq!(
            resolve_messenger_put_target(
                &list,
                &vault,
                "slack",
                &RequestedConnectorTarget::ExplicitId("slack-a".to_string()),
            ),
            Ok("slack-a".to_string())
        );
        let (st, code, _) = resolve_messenger_put_target(
            &list,
            &vault,
            "slack",
            &RequestedConnectorTarget::ExplicitId("slack-b".to_string()),
        )
        .expect_err("non-selected sibling must return 409");
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(code, "connector_target_mismatch");

        let (st, code, _) = resolve_messenger_put_target(
            &list,
            &vault,
            "slack",
            &RequestedConnectorTarget::ExplicitNull,
        )
        .expect_err("explicit null when configured must return 409");
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(code, "connector_target_mismatch");

        let (st, code, _) = resolve_messenger_put_target(
            &list,
            &vault,
            "slack",
            &RequestedConnectorTarget::ExplicitId("gmail-ops".to_string()),
        )
        .expect_err("cross-provider connectorId must return 400");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "connector_provider_mismatch");

        assert_eq!(
            resolve_messenger_delete_target(&list, &vault, "slack", Some("slack-a")),
            Ok(Some("slack-a".to_string()))
        );
        let (st, code, _) =
            resolve_messenger_delete_target(&list, &vault, "slack", Some("slack-b"))
                .expect_err("stale sibling delete must return 409");
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(code, "connector_target_mismatch");

        let (st, code, _) =
            resolve_messenger_delete_target(&list, &vault, "slack", Some("gmail-ops"))
                .expect_err("cross-provider delete must return 400");
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(code, "connector_provider_mismatch");

        assert_eq!(
            resolve_messenger_delete_target(&[], &vault, "slack", None),
            Ok(None)
        );
        let (st, code, _) = resolve_messenger_delete_target(&[], &vault, "slack", Some("slack-a"))
            .expect_err("stale delete when unconfigured must return 409");
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(code, "connector_target_mismatch");
    }
}
