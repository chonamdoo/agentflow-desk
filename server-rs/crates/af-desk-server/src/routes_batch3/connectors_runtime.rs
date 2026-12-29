use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::outbound_send_outcomes::{FailedOutboundSend, OutboundSendKey};
use af_desk_db::telegram_receive::TelegramReceiveStep;
use af_desk_db::write::{new_uuid, now_millis, sha256_lower_hex};
use af_desk_db::{
    CONNECTOR_PLAIN_FIELDS, ClaimOutboundSendInput, ConnectorRuntimePatch, ConnectorRuntimeRecord,
    CreateOutboundSendApprovalInput, DbError, DeskDb, OutboundSendPreviewData, WorkRequest,
    WorkSendOutcome, compute_outbound_send_payload_sha256, default_transport_mode_for_kind,
    is_secret_key_name, is_valid_connector_id, millis_to_iso_utc,
};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use url::Url;

use crate::batch1_context::db_error_response;
use crate::event_hub::sync_db_events_and_notify;
use crate::http_primitives::run_db;
use crate::http_primitives::validate_ssrf_remote_image_url;
use crate::routes_batch3::channels_ops::{IncomingChannelText, hand_over_channel_text};
use crate::routes_batch3::outbound_delivery::GATE_CLOSED;
use crate::routes_batch3::{Batch3Context, Batch3State, messenger_rejection, outbound_delivery};
use crate::routes_wave0::json_response_opts;
use crate::send_execute;
use crate::vault::{
    ForgottenSecret, PersistenceMode, SecretUndo, ServerVault, VaultError, VaultWarning, Zeroizing,
    scrub_child_command_env,
};
use crate::workflow_runtime::channel_text::ChannelHandoff;
use crate::workflow_runtime::telegram_receive;

const CONNECTOR_HTTP_TIMEOUT_SECS: u64 = 15;
const MAX_CONNECTOR_HTTP_BODY_BYTES: usize = 2 * 1024 * 1024;
const TELEGRAM_UPDATES_PER_SYNC: usize = 40;
const WAITING_NOTICE: &str = "봇이 받지 못해 기다리는 글이 있어요";
const TELEGRAM_KEEPS_UPDATES_MS: i64 = 24 * 60 * 60_000;
const OAUTH_SESSION_TTL_MS: i64 = 10 * 60_000;
const MAX_PENDING_OAUTH_SESSIONS: usize = 64;

const OAUTH_ENV_PAIRS: [(&str, &str, &str); 4] = [
    (
        "gmail",
        "AGENTFLOW_GOOGLE_OAUTH_CLIENT_ID",
        "AGENTFLOW_GOOGLE_OAUTH_CLIENT_SECRET",
    ),
    (
        "x",
        "AGENTFLOW_X_OAUTH_CLIENT_ID",
        "AGENTFLOW_X_OAUTH_CLIENT_SECRET",
    ),
    (
        "threads",
        "AGENTFLOW_THREADS_OAUTH_CLIENT_ID",
        "AGENTFLOW_THREADS_OAUTH_CLIENT_SECRET",
    ),
    (
        "linkedin",
        "AGENTFLOW_LINKEDIN_OAUTH_CLIENT_ID",
        "AGENTFLOW_LINKEDIN_OAUTH_CLIENT_SECRET",
    ),
];

pub struct PendingOAuthSession {
    pub connector_id: String,
    pub kind: String,
    pub label: String,
    pub client_id: String,
    pub client_secret: Option<Zeroizing<String>>,
    pub code_verifier: Zeroizing<String>,
    pub redirect_uri: String,
    pub mode: String,
    pub scopes: Vec<String>,
    pub token_endpoint: String,
    pub persistence_mode: PersistenceMode,
    pub expires_at_ms: i64,
}

pub(crate) const WEBHOOK_SIGNING_NAMES: [&str; 3] = ["webhookSecret", "signingSecret", "appSecret"];

pub struct StoredSecretsMeta {
    pub vault_ref: String,
    pub fingerprint: String,
    pub configured_keys: Vec<String>,
    pub warning: Option<VaultWarning>,
    pub undo: SecretUndo,
}

pub(crate) struct ConnectorHttpResponse {
    pub(crate) status: u16,
    pub(crate) headers: HashMap<String, String>,
    pub(crate) body: Vec<u8>,
}

pub(crate) struct ConnectorHttpFailure {
    pub(crate) status: StatusCode,
    pub(crate) code: &'static str,
    pub(crate) message: String,
}

pub(super) struct HttpRequestSpec {
    pub(super) method: &'static str,
    pub(super) url: String,
    pub(super) headers: Vec<(String, String)>,
    pub(super) body: Option<String>,
}

pub use crate::http_primitives::with_no_store;

pub fn connector_vault_key(connector_id: &str) -> Result<String, &'static str> {
    if !is_valid_connector_id(connector_id) {
        return Err("invalid_connector_id");
    }
    let key = format!("connector.{connector_id}");
    if af_vault::is_valid_secret_key(&key) {
        Ok(key)
    } else {
        Err("invalid_connector_id")
    }
}

pub trait ConnectorEgress: Sync {
    fn egress_state(&self) -> &Batch3State;
    fn egress_data_dir(&self) -> &Path;
}

impl ConnectorEgress for Batch3Context<'_> {
    fn egress_state(&self) -> &Batch3State {
        self.state
    }

    fn egress_data_dir(&self) -> &Path {
        self.data_dir
    }
}

struct HostEgress<'a> {
    state: &'a Batch3State,
    data_dir: &'a Path,
}

impl ConnectorEgress for HostEgress<'_> {
    fn egress_state(&self) -> &Batch3State {
        self.state
    }

    fn egress_data_dir(&self) -> &Path {
        self.data_dir
    }
}

pub fn resolve_vault(ctx: &impl ConnectorEgress) -> Arc<ServerVault> {
    ctx.egress_state().vault().unwrap_or_else(|| {
        Arc::new(ServerVault::new_for_runtime(Some(
            ctx.egress_data_dir().to_path_buf(),
        )))
    })
}

pub fn parse_persistence_mode(body: &Value) -> Result<PersistenceMode, String> {
    Ok(requested_persistence_mode(body)?.unwrap_or(PersistenceMode::MemoryOnly))
}

pub(crate) fn requested_persistence_mode(body: &Value) -> Result<Option<PersistenceMode>, String> {
    if let Some(mode_val) = body.get("persistenceMode")
        && !mode_val.is_null()
    {
        return match mode_val.as_str().map(str::trim) {
            Some("memory_only") => Ok(Some(PersistenceMode::MemoryOnly)),
            Some("remember") => Ok(Some(PersistenceMode::Remember)),
            _ => Err("persistenceMode must be 'memory_only' or 'remember'".to_string()),
        };
    }
    if let Some(remember_val) = body.get("rememberSecrets")
        && !remember_val.is_null()
    {
        return match remember_val.as_bool() {
            Some(true) => Ok(Some(PersistenceMode::Remember)),
            Some(false) => Ok(Some(PersistenceMode::MemoryOnly)),
            None => Err("rememberSecrets must be a boolean".to_string()),
        };
    }
    Ok(None)
}

pub(crate) fn connector_is_remembered(vault: &ServerVault, connector_id: &str) -> bool {
    connector_vault_key(connector_id).is_ok_and(|key| vault.is_persisted(&key))
}

fn is_blank_secret(value: &Value) -> bool {
    value.as_str().is_some_and(|text| text.trim().is_empty())
}

pub(crate) fn drop_values_sent_outside_secrets(
    saved: &mut Map<String, Value>,
    body: &Value,
) -> bool {
    let sent_in = |fields: Option<&Value>, name: &str| {
        fields
            .and_then(|fields| fields.get(name))
            .is_some_and(|value| !value.is_null() && !is_blank_secret(value))
    };
    let before = saved.len();
    saved.retain(|name, _| {
        let replaced = (CONNECTOR_PLAIN_FIELDS.contains(&name.as_str())
            && sent_in(Some(body), name))
            || (!is_secret_key_name(name) && sent_in(body.get("config"), name));
        !replaced
    });
    saved.len() != before
}

pub(crate) fn merge_connector_secrets(saved: &Map<String, Value>, sent: &Value) -> Value {
    let Some(sent) = sent.as_object() else {
        return sent.clone();
    };
    let mut sent: Map<String, Value> = sent
        .iter()
        .filter(|(_, value)| !is_blank_secret(value))
        .map(|(name, value)| (name.trim().to_string(), value.clone()))
        .collect();
    if sent.is_empty() {
        return Value::Object(sent);
    }
    if saved.contains_key("webhookSecret")
        && !sent.contains_key("webhookSecret")
        && let Some(token) = sent.get("webhookSecretToken").cloned()
    {
        sent.insert("webhookSecret".to_string(), token);
    }
    let mut merged = saved.clone();
    if WEBHOOK_SIGNING_NAMES
        .iter()
        .any(|name| sent.get(*name).is_some_and(|value| !value.is_null()))
    {
        merged.retain(|name, _| {
            name != "webhookSecretToken" && !WEBHOOK_SIGNING_NAMES.contains(&name.as_str())
        });
    }
    for (name, value) in sent {
        if value.is_null() {
            merged.remove(&name);
        } else {
            merged.insert(name, value);
        }
    }
    Value::Object(merged)
}

pub(crate) fn vault_write_failed(
    err: &crate::vault::VaultError,
) -> (StatusCode, &'static str, String) {
    let message = match err {
        VaultError::ProtectedStorageUnavailable(cause) | VaultError::IoFailure(cause) => format!(
            "비밀 값 파일을 바꾸지 못해 저장하지 않았어요. 열쇠 보관함 잠금과 파일 권한을 확인하고 다시 저장해 주세요. 열쇠를 잃었다면 vault.enc.json을 옮기고 앱을 다시 켠 뒤 비밀 값을 다시 입력해 주세요. 까닭: {cause}"
        ),
        _ => err.to_string(),
    };
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "vault_write_failed",
        af_redact::redact_sensitive_text(&message),
    )
}

pub fn store_connector_secrets(
    vault: &ServerVault,
    connector_id: &str,
    secrets: &Value,
    mode: PersistenceMode,
) -> Result<StoredSecretsMeta, (StatusCode, &'static str, String)> {
    write_connector_secrets(connector_id, secrets, |key, text| {
        vault
            .set_secret_with_undo(key, text, mode)
            .map(|(outcome, undo)| (outcome.warning, undo))
    })
}

pub(crate) fn resave_connector_secrets(
    vault: &ServerVault,
    connector_id: &str,
    secrets: &Value,
    mode: PersistenceMode,
) -> Result<StoredSecretsMeta, (StatusCode, &'static str, String)> {
    write_connector_secrets(connector_id, secrets, |key, text| {
        match (vault.is_persisted(key), mode) {
            (true, PersistenceMode::Remember) => {
                vault.update_persisted(key, text).map(|undo| (None, undo))
            }
            (true, PersistenceMode::MemoryOnly) => {
                vault.replace_in_memory(key, text).map(|undo| (None, undo))
            }
            (false, _) => vault
                .set_secret_with_undo(key, text, mode)
                .map(|(outcome, undo)| (outcome.warning, undo)),
        }
    })
}

pub(crate) fn forget_remembered_secrets(
    vault: &ServerVault,
    connector_id: &str,
) -> Result<Option<ForgottenSecret>, (StatusCode, &'static str, String)> {
    let Ok(key) = connector_vault_key(connector_id) else {
        return Ok(None);
    };
    vault
        .forget_persisted(&key)
        .map_err(|err| vault_write_failed(&err))
}

pub(crate) fn restore_remembered_secrets(vault: &ServerVault, forgotten: Option<ForgottenSecret>) {
    if let Some(forgotten) = forgotten {
        let _ = vault.restore_persisted(forgotten);
    }
}

fn write_connector_secrets(
    connector_id: &str,
    secrets: &Value,
    write: impl FnOnce(
        &str,
        &str,
    ) -> Result<(Option<VaultWarning>, SecretUndo), crate::vault::VaultError>,
) -> Result<StoredSecretsMeta, (StatusCode, &'static str, String)> {
    let Some(obj) = secrets.as_object() else {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_secrets",
            "secrets must be a JSON object".to_string(),
        ));
    };
    let mut cleaned = Map::new();
    let mut keys = BTreeSet::new();
    for (k, v) in obj {
        let key_trimmed = k.trim();
        if key_trimmed.is_empty() || v.is_null() {
            continue;
        }
        if let Some(s) = v.as_str() {
            if s.trim().is_empty() {
                continue;
            }
            cleaned.insert(key_trimmed.to_string(), Value::String(s.trim().to_string()));
        } else {
            cleaned.insert(key_trimmed.to_string(), v.clone());
        }
        keys.insert(key_trimmed.to_string());
    }
    if cleaned.is_empty() {
        return Err((
            StatusCode::BAD_REQUEST,
            "empty_secrets",
            "secrets object must include at least one non-empty credential".to_string(),
        ));
    }
    let vault_key = connector_vault_key(connector_id).map_err(|code| {
        (
            StatusCode::BAD_REQUEST,
            code,
            "Invalid connector id for vault storage".to_string(),
        )
    })?;
    let serialized = serde_json::to_string(&Value::Object(cleaned)).map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "secret_serialize_failed",
            "Failed to serialize connector secrets".to_string(),
        )
    })?;
    let digest = sha256_lower_hex(serialized.as_bytes());
    let fingerprint = digest[..12].to_string();
    let (warning, undo) = write(&vault_key, &serialized).map_err(|err| vault_write_failed(&err))?;
    Ok(StoredSecretsMeta {
        vault_ref: format!("vault:{vault_key}"),
        fingerprint,
        configured_keys: keys.into_iter().collect(),
        warning,
        undo,
    })
}

pub fn load_connector_secrets(
    vault: &ServerVault,
    connector_id: &str,
) -> Option<Map<String, Value>> {
    let vault_key = connector_vault_key(connector_id).ok()?;
    let raw = vault.get_secret(&vault_key)?;
    serde_json::from_str::<Value>(&raw)
        .ok()
        .and_then(|v| v.as_object().cloned())
}

pub fn delete_connector_secrets(vault: &ServerVault, connector_id: &str) {
    let _ = delete_connector_secrets_checked(vault, connector_id);
}

pub fn delete_connector_secrets_checked(
    vault: &ServerVault,
    connector_id: &str,
) -> Result<bool, crate::vault::VaultError> {
    let vault_key = connector_vault_key(connector_id)
        .map_err(|_| crate::vault::VaultError::DecryptionFailed)?;
    vault.delete_secret(&vault_key)
}

pub(crate) fn require_rememberable(
    vault: &ServerVault,
    mode: PersistenceMode,
) -> Result<(), String> {
    if mode != PersistenceMode::Remember {
        return Ok(());
    }
    vault
        .check_remember_available()
        .map_err(|err| af_redact::redact_sensitive_text(&err.to_string()))
}

pub fn hydrate_connector_status(vault: &ServerVault, rec: &ConnectorRuntimeRecord) -> Value {
    let has_credentials = connector_vault_key(&rec.id)
        .ok()
        .is_some_and(|key| vault.get_secret(&key).is_some());
    rec.to_status_json(has_credentials)
}

pub fn oauth_configured_providers() -> Vec<String> {
    OAUTH_ENV_PAIRS
        .iter()
        .filter_map(|(provider, id_env, _)| {
            std::env::var(id_env)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| v.len() >= 4)
                .map(|_| (*provider).to_string())
        })
        .collect()
}

pub async fn build_connector_gate_state(
    ctx: &Batch3Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    let b1 = ctx.as_batch1();
    let estop = run_db(ctx.db, |db| db.is_estop_active())
        .await
        .map_err(|err| Box::new(db_error_response(err, &b1)))?;
    let host_mode = ctx.host_state.current_mode().as_str();
    let blocked = estop || host_mode != "normal";
    let code = if estop {
        Some("estop_active")
    } else if host_mode != "normal" {
        Some("host_boot_hold")
    } else {
        None
    };
    Ok(json!({
        "blocked": blocked,
        "code": code,
        "hostMode": host_mode,
        "estop": estop,
    }))
}

async fn closed_connector_gate(
    ctx: &Batch3Context<'_>,
) -> Result<Option<(&'static str, &'static str)>, DbError> {
    let host_mode = || ctx.host_state.current_mode();
    connector_gate_block(ctx.db, &host_mode).await
}

pub async fn require_connector_gate_open(
    ctx: &Batch3Context<'_>,
) -> Result<(), Box<Response<Full<Bytes>>>> {
    match closed_connector_gate(ctx).await {
        Ok(None) => Ok(()),
        Ok(Some((code, message))) => Err(Box::new(ctx.err(StatusCode::CONFLICT, code, message))),
        Err(err) => Err(Box::new(db_error_response(err, &ctx.as_batch1()))),
    }
}

fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            v4.is_private()
                || v4.is_loopback()
                || v4.is_link_local()
                || v4.is_broadcast()
                || v4.is_documentation()
                || v4.is_unspecified()
                || v4.is_multicast()
                || (a == 100 && (64..=127).contains(&b))
                || (a == 192 && b == 0)
                || (a == 198 && (b == 18 || b == 19))
                || a >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(mapped));
            }
            let seg0 = v6.segments()[0];
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (seg0 & 0xfe00) == 0xfc00
                || (seg0 & 0xffc0) == 0xfe80
        }
    }
}

fn has_crlf_or_nul(s: &str) -> bool {
    s.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
}

fn validate_host_string_ssrf(host: &str) -> Result<(), String> {
    let trimmed = host
        .trim()
        .trim_start_matches('[')
        .trim_end_matches(']')
        .trim_end_matches('.');
    if trimmed.is_empty() {
        return Err("Host must be non-empty".to_string());
    }
    if let Ok(ip) = trimmed.parse::<IpAddr>() {
        if is_forbidden_ip(ip) {
            return Err("Blocked private/loopback IP host".to_string());
        }
        return Ok(());
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "localhost"
        || lower.ends_with(".localhost")
        || lower.ends_with(".local")
        || lower.ends_with(".internal")
        || lower == "ts.net"
        || lower.ends_with(".ts.net")
    {
        return Err("Blocked local or tailnet hostname".to_string());
    }
    Ok(())
}

pub fn validate_connector_endpoint_url(
    raw: &str,
    ctx: &impl ConnectorEgress,
) -> Result<(), String> {
    if has_crlf_or_nul(raw) {
        return Err("URL must not contain CR, LF, or NUL characters".to_string());
    }
    validate_ssrf_remote_image_url(raw)?;
    let parsed = Url::parse(raw).map_err(|_| "Invalid URL".to_string())?;
    let host = parsed
        .host_str()
        .ok_or_else(|| "URL missing host".to_string())?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| "URL missing port".to_string())?;
    validate_host_string_ssrf(host)?;
    if parsed.scheme() != "https" {
        #[cfg(any(test, feature = "test-support"))]
        let allowed_test_http = parsed.scheme() == "http"
            && ctx
                .egress_state()
                .connector_egress_override(&format!("{host}:{port}"))
                .is_some();
        #[cfg(not(any(test, feature = "test-support")))]
        let allowed_test_http = {
            let _ = (ctx, port);
            false
        };
        if !allowed_test_http {
            return Err("Only https URLs are allowed for connector endpoints".to_string());
        }
    }
    Ok(())
}

pub fn check_opt_connector_urls(
    body: &Value,
    keys: &[&str],
    ctx: &Batch3Context<'_>,
) -> Result<(), String> {
    for key in keys {
        if let Some(url_str) = body.get(*key).and_then(Value::as_str)
            && !url_str.trim().is_empty()
        {
            validate_connector_endpoint_url(url_str, ctx)?;
        }
    }
    Ok(())
}

pub(crate) async fn resolve_safe_connect_addr(
    host: &str,
    port: u16,
    ctx: &impl ConnectorEgress,
) -> Result<SocketAddr, ConnectorHttpFailure> {
    validate_host_string_ssrf(host).map_err(|msg| ConnectorHttpFailure {
        status: StatusCode::FORBIDDEN,
        code: "ssrf_blocked",
        message: msg,
    })?;
    #[cfg(any(test, feature = "test-support"))]
    if let Some(addr) = ctx
        .egress_state()
        .connector_egress_override(&format!("{host}:{port}"))
    {
        return Ok(addr);
    }
    #[cfg(not(any(test, feature = "test-support")))]
    let _ = ctx;

    let candidates: Vec<SocketAddr> = if let Ok(ip) = host.parse::<IpAddr>() {
        vec![SocketAddr::new(ip, port)]
    } else {
        tokio::net::lookup_host((host, port))
            .await
            .map_err(|_| ConnectorHttpFailure {
                status: StatusCode::BAD_GATEWAY,
                code: "upstream_resolve_failed",
                message: format!("Could not resolve host {host}"),
            })?
            .collect()
    };
    if candidates.is_empty() {
        return Err(ConnectorHttpFailure {
            status: StatusCode::BAD_GATEWAY,
            code: "upstream_resolve_failed",
            message: format!("Could not resolve host {host}"),
        });
    }
    if candidates.iter().any(|sa| is_forbidden_ip(sa.ip())) {
        return Err(ConnectorHttpFailure {
            status: StatusCode::FORBIDDEN,
            code: "ssrf_blocked",
            message: format!("Blocked resolved private/loopback IP for {host}"),
        });
    }
    Ok(candidates[0])
}

fn escape_curl_config_value(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len() + 2);
    out.push('"');
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn build_safe_curl_args(allow_http: bool, connect_to: &str) -> Vec<String> {
    let proto_value = if allow_http { "=http,https" } else { "=https" };
    vec![
        "-q".to_string(),
        "--noproxy".to_string(),
        "*".to_string(),
        "--proto".to_string(),
        proto_value.to_string(),
        "--globoff".to_string(),
        "--max-redirs".to_string(),
        "0".to_string(),
        "--max-time".to_string(),
        CONNECTOR_HTTP_TIMEOUT_SECS.to_string(),
        "--max-filesize".to_string(),
        MAX_CONNECTOR_HTTP_BODY_BYTES.to_string(),
        "--connect-to".to_string(),
        connect_to.to_string(),
        "-sS".to_string(),
        "-i".to_string(),
        "--write-out".to_string(),
        "\n%{http_code}".to_string(),
        "--config".to_string(),
        "-".to_string(),
    ]
}

pub(crate) async fn safe_connector_http_request(
    method: &str,
    url_str: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    ctx: &impl ConnectorEgress,
) -> Result<ConnectorHttpResponse, ConnectorHttpFailure> {
    guarded_connector_request(method, url_str, headers, body, ctx, |cmd| {
        cmd.spawn().map_err(|_| ConnectorHttpFailure {
            status: StatusCode::BAD_GATEWAY,
            code: "egress_exec_failed",
            message: "Failed to start outbound HTTP request".to_string(),
        })
    })
    .await
}

pub(crate) async fn guarded_connector_request(
    method: &str,
    url_str: &str,
    headers: &[(String, String)],
    body: Option<&str>,
    ctx: &impl ConnectorEgress,
    launch: impl FnOnce(&mut Command) -> Result<tokio::process::Child, ConnectorHttpFailure>,
) -> Result<ConnectorHttpResponse, ConnectorHttpFailure> {
    if has_crlf_or_nul(method) || has_crlf_or_nul(url_str) {
        return Err(ConnectorHttpFailure {
            status: StatusCode::BAD_REQUEST,
            code: "invalid_header_value",
            message: "HTTP method and URL must not contain CR, LF, or NUL characters".to_string(),
        });
    }
    for (k, v) in headers {
        if has_crlf_or_nul(k) || has_crlf_or_nul(v) {
            return Err(ConnectorHttpFailure {
                status: StatusCode::BAD_REQUEST,
                code: "invalid_header_value",
                message: "HTTP header names and values must not contain CR, LF, or NUL characters"
                    .to_string(),
            });
        }
    }
    validate_connector_endpoint_url(url_str, ctx).map_err(|msg| ConnectorHttpFailure {
        status: StatusCode::FORBIDDEN,
        code: "ssrf_blocked",
        message: msg,
    })?;
    let checked_url = url_str.to_string();
    tokio::task::spawn_blocking(move || validate_ssrf_remote_image_url(&checked_url))
        .await
        .map_err(|_| ConnectorHttpFailure {
            status: StatusCode::BAD_GATEWAY,
            code: "egress_check_failed",
            message: "Failed to run egress check".to_string(),
        })?
        .map_err(|msg| ConnectorHttpFailure {
            status: StatusCode::FORBIDDEN,
            code: "ssrf_blocked",
            message: msg,
        })?;

    let parsed = Url::parse(url_str).map_err(|_| ConnectorHttpFailure {
        status: StatusCode::BAD_REQUEST,
        code: "invalid_url",
        message: "Invalid connector endpoint URL".to_string(),
    })?;
    let host = parsed.host_str().ok_or_else(|| ConnectorHttpFailure {
        status: StatusCode::FORBIDDEN,
        code: "ssrf_blocked",
        message: "URL missing host".to_string(),
    })?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| ConnectorHttpFailure {
            status: StatusCode::FORBIDDEN,
            code: "ssrf_blocked",
            message: "URL missing port".to_string(),
        })?;
    let connect_addr = resolve_safe_connect_addr(host, port, ctx).await?;
    let connect_ip = match connect_addr.ip() {
        IpAddr::V4(v4) => v4.to_string(),
        IpAddr::V6(v6) => format!("[{v6}]"),
    };

    let mut curl_cfg = String::new();
    let _ = writeln!(
        curl_cfg,
        "url = {}",
        escape_curl_config_value(parsed.as_str())
    );
    let _ = writeln!(curl_cfg, "request = {}", escape_curl_config_value(method));
    let _ = writeln!(
        curl_cfg,
        "header = {}",
        escape_curl_config_value("User-Agent: AgentFlow-Desk/1.0")
    );
    for (k, v) in headers {
        let line = format!("{k}: {v}");
        let _ = writeln!(curl_cfg, "header = {}", escape_curl_config_value(&line));
    }
    if let Some(payload) = body {
        let _ = writeln!(curl_cfg, "data-raw = {}", escape_curl_config_value(payload));
    }
    let curl_cfg = Zeroizing::new(curl_cfg);

    let mut cmd = Command::new("curl");
    cmd.env_clear();
    for env_key in [
        "PATH",
        "SYSTEMROOT",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "CURL_CA_BUNDLE",
    ] {
        if let Some(val) = std::env::var_os(env_key) {
            cmd.env(env_key, val);
        }
    }
    scrub_child_command_env(&mut cmd);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    let allow_http = parsed.scheme() == "http";
    let connect_to = format!("{host}:{port}:{connect_ip}:{}", connect_addr.port());
    cmd.args(build_safe_curl_args(allow_http, &connect_to))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);

    let mut child = launch(&mut cmd)?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(curl_cfg.as_bytes())
            .await
            .map_err(|_| ConnectorHttpFailure {
                status: StatusCode::BAD_GATEWAY,
                code: "egress_exec_failed",
                message: "Failed to send outbound request configuration".to_string(),
            })?;
        let _ = stdin.shutdown().await;
    }
    let stdout = child.stdout.take().ok_or_else(|| ConnectorHttpFailure {
        status: StatusCode::BAD_GATEWAY,
        code: "egress_exec_failed",
        message: "Outbound HTTP stream unavailable".to_string(),
    })?;
    let limit = MAX_CONNECTOR_HTTP_BODY_BYTES + 16 * 1024 + 64;
    let mut raw = Vec::new();
    let read_res = tokio::time::timeout(
        Duration::from_secs(CONNECTOR_HTTP_TIMEOUT_SECS + 2),
        stdout.take(limit as u64).read_to_end(&mut raw),
    )
    .await;
    match read_res {
        Ok(Ok(_)) => {}
        Ok(Err(_)) | Err(_) => {
            let _ = child.kill().await;
            return Err(ConnectorHttpFailure {
                status: StatusCode::BAD_GATEWAY,
                code: "upstream_timeout",
                message: format!("Request to {host} timed out"),
            });
        }
    }
    if raw.len() >= limit {
        let _ = child.kill().await;
        return Err(ConnectorHttpFailure {
            status: StatusCode::BAD_GATEWAY,
            code: "upstream_response_too_large",
            message: "Upstream response exceeded size limit".to_string(),
        });
    }
    let exit = child.wait().await.map_err(|_| ConnectorHttpFailure {
        status: StatusCode::BAD_GATEWAY,
        code: "upstream_disconnected",
        message: "Outbound request interrupted".to_string(),
    })?;
    match exit.code() {
        Some(0) => {}
        Some(28) => {
            return Err(ConnectorHttpFailure {
                status: StatusCode::BAD_GATEWAY,
                code: "upstream_timeout",
                message: format!("Request to {host} timed out"),
            });
        }
        _ => {
            return Err(ConnectorHttpFailure {
                status: StatusCode::BAD_GATEWAY,
                code: "upstream_unreachable",
                message: format!("Could not reach {host}"),
            });
        }
    }

    let Some(nl_pos) = raw.iter().rposition(|b| *b == b'\n') else {
        return Err(ConnectorHttpFailure {
            status: StatusCode::BAD_GATEWAY,
            code: "upstream_malformed",
            message: "Malformed upstream HTTP response".to_string(),
        });
    };
    let status_str = std::str::from_utf8(&raw[nl_pos + 1..]).unwrap_or("").trim();
    let status: u16 = status_str.parse().map_err(|_| ConnectorHttpFailure {
        status: StatusCode::BAD_GATEWAY,
        code: "upstream_malformed",
        message: "Malformed upstream HTTP status code".to_string(),
    })?;
    raw.truncate(nl_pos);
    let (headers, body) =
        split_http_response_headers(&raw).ok_or_else(|| ConnectorHttpFailure {
            status: StatusCode::BAD_GATEWAY,
            code: "upstream_malformed",
            message: "Malformed upstream HTTP headers".to_string(),
        })?;
    Ok(ConnectorHttpResponse {
        status,
        headers,
        body,
    })
}

fn split_http_response_headers(raw: &[u8]) -> Option<(HashMap<String, String>, Vec<u8>)> {
    let mut slice = raw;
    loop {
        let crlf = slice.windows(4).position(|w| w == b"\r\n\r\n");
        let lf = slice.windows(2).position(|w| w == b"\n\n");
        let (head, rest) = match (crlf, lf) {
            (Some(c), Some(l)) if c <= l => (&slice[..c], &slice[c + 4..]),
            (_, Some(l)) => (&slice[..l], &slice[l + 2..]),
            (Some(c), None) => (&slice[..c], &slice[c + 4..]),
            (None, None) => return None,
        };
        let head_str = std::str::from_utf8(head).ok()?;
        let mut lines = head_str.lines();
        let status_line = lines.next()?;
        let code = status_line
            .split_whitespace()
            .nth(1)
            .and_then(|s| s.parse::<u16>().ok());
        if matches!(code, Some(100..=199)) {
            slice = rest;
            continue;
        }
        let mut headers = HashMap::new();
        for line in lines {
            if let Some((name, val)) = line.split_once(':') {
                let key = name.trim().to_ascii_lowercase();
                if headers.len() >= 256 && !matches!(key.as_str(), "x-oauth-scopes" | "retry-after")
                {
                    continue;
                }
                let value = val.trim().to_string();
                headers
                    .entry(key)
                    .and_modify(|existing: &mut String| {
                        existing.push_str(", ");
                        existing.push_str(&value);
                    })
                    .or_insert(value);
            }
        }
        return Some((headers, rest.to_vec()));
    }
}

pub(crate) fn connector_api_base(rec: &ConnectorRuntimeRecord) -> String {
    nonsecret_base_url(rec).unwrap_or_else(|| default_api_base(&rec.kind).to_string())
}

pub(crate) fn slack_bot_token(
    vault: &ServerVault,
    connector_id: &str,
) -> Option<Zeroizing<String>> {
    let secrets = load_connector_secrets(vault, connector_id)?;
    let token = secret_str(&secrets, "botToken")?;
    if af_redact::is_slack_user_token(token) {
        return None;
    }
    Some(Zeroizing::new(token.to_string()))
}

pub(crate) fn secret_str<'a>(secrets: &'a Map<String, Value>, key: &str) -> Option<&'a str> {
    secrets
        .get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

pub(crate) fn nonsecret_base_url(rec: &ConnectorRuntimeRecord) -> Option<String> {
    rec.config_nonsecret
        .as_object()
        .and_then(|o| {
            o.get("apiBaseUrl")
                .or_else(|| o.get("baseUrl"))
                .or_else(|| o.get("endpoint"))
                .and_then(Value::as_str)
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.trim_end_matches('/').to_string())
}

pub(crate) fn default_api_base(kind: &str) -> &'static str {
    match kind {
        "slack" => "https://slack.com/api",
        "telegram" => "https://api.telegram.org",
        "discord" => "https://discord.com/api/v10",
        "whatsapp" => "https://graph.facebook.com/v20.0",
        "gmail" => "https://gmail.googleapis.com",
        "x" => "https://api.x.com",
        "threads" => "https://graph.threads.net",
        "linkedin" => "https://api.linkedin.com",
        _ => "https://example.invalid",
    }
}

fn extract_probe_account_label(kind: &str, body: &Value) -> Option<String> {
    let pick = match kind {
        "slack" => body
            .get("team")
            .and_then(Value::as_str)
            .or_else(|| body.get("user").and_then(Value::as_str)),
        "telegram" => body
            .get("result")
            .and_then(|r| r.get("username").or_else(|| r.get("first_name")))
            .and_then(Value::as_str),
        "discord" => body.get("username").and_then(Value::as_str),
        "whatsapp" => body
            .get("display_phone_number")
            .or_else(|| body.get("verified_name"))
            .and_then(Value::as_str),
        "gmail" => body.get("emailAddress").and_then(Value::as_str),
        "x" => body
            .get("data")
            .and_then(|d| d.get("username").or_else(|| d.get("name")))
            .and_then(Value::as_str),
        "threads" => body.get("username").and_then(Value::as_str),
        "linkedin" => body
            .get("email")
            .or_else(|| body.get("name"))
            .and_then(Value::as_str),
        _ => None,
    };
    pick.map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn build_probe_spec(
    rec: &ConnectorRuntimeRecord,
    secrets: &Map<String, Value>,
) -> Result<HttpRequestSpec, String> {
    let base = nonsecret_base_url(rec).unwrap_or_else(|| default_api_base(&rec.kind).to_string());
    let bearer = |key: &str, name: &str| -> Result<Vec<(String, String)>, String> {
        let token =
            secret_str(secrets, key).ok_or_else(|| format!("Missing {name} {key} in vault"))?;
        Ok(vec![(
            "Authorization".to_string(),
            format!("Bearer {token}"),
        )])
    };
    let (method, url, headers) = match rec.kind.as_str() {
        "slack" => (
            "POST",
            format!("{base}/auth.test"),
            bearer("botToken", "Slack")?,
        ),
        "telegram" => {
            let token = secret_str(secrets, "botToken")
                .ok_or_else(|| "Missing Telegram botToken in vault".to_string())?;
            ("GET", format!("{base}/bot{token}/getMe"), Vec::new())
        }
        "discord" => {
            let token = secret_str(secrets, "botToken")
                .ok_or_else(|| "Missing Discord botToken in vault".to_string())?;
            (
                "GET",
                format!("{base}/users/@me"),
                vec![("Authorization".to_string(), format!("Bot {token}"))],
            )
        }
        "whatsapp" => {
            let phone_id = secret_str(secrets, "phoneNumberId")
                .or_else(|| {
                    rec.config_nonsecret
                        .get("phoneNumberId")
                        .and_then(Value::as_str)
                        .map(str::trim)
                })
                .filter(|s| !s.is_empty())
                .ok_or_else(|| "Missing WhatsApp phoneNumberId".to_string())?;
            (
                "GET",
                format!("{base}/{phone_id}"),
                bearer("accessToken", "WhatsApp")?,
            )
        }
        "gmail" => (
            "GET",
            format!("{base}/gmail/v1/users/me/profile"),
            bearer("accessToken", "Gmail")?,
        ),
        "x" => (
            "GET",
            format!("{base}/2/users/me"),
            bearer("accessToken", "X")?,
        ),
        "threads" => (
            "GET",
            format!("{base}/v1.0/me"),
            bearer("accessToken", "Threads")?,
        ),
        "linkedin" => (
            "GET",
            format!("{base}/v2/userinfo"),
            bearer("accessToken", "LinkedIn")?,
        ),
        other => return Err(format!("Unsupported connector kind '{other}'")),
    };
    Ok(HttpRequestSpec {
        method,
        url,
        headers,
        body: None,
    })
}

async fn record_connector_error(
    ctx: &Batch3Context<'_>,
    connector_id: &str,
    set_error_state: bool,
    err_msg: &str,
    event_kind: &'static str,
) {
    let cid = connector_id.to_string();
    let patch = ConnectorRuntimePatch {
        state: set_error_state.then(|| "error".to_string()),
        last_error: Some(Some(err_msg.to_string())),
        event_kind: Some(event_kind),
        ..Default::default()
    };
    let _ = run_db(ctx.db, move |db| db.update_connector_runtime(&cid, &patch)).await;
}

pub async fn handle_connector_test(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }
    let b1 = ctx.as_batch1();
    let cid = connector_id.to_string();
    let rec = match run_db(ctx.db, move |db| db.get_connector_runtime_record(&cid)).await {
        Ok(Some(r)) => r,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "connector_not_found",
                "Connector not found",
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };

    let vault = resolve_vault(ctx);
    let existing_account = rec
        .config_nonsecret
        .get("accountLabel")
        .and_then(Value::as_str)
        .map(str::to_string);
    let Some(secrets) = load_connector_secrets(&vault, &rec.id) else {
        let cid_err = rec.id.clone();
        let patch = ConnectorRuntimePatch {
            state: Some("error".to_string()),
            last_error: Some(Some("Credentials not loaded in vault".to_string())),
            event_kind: Some("connector.test_failed"),
            ..Default::default()
        };
        let _ = run_db(ctx.db, move |db| {
            db.update_connector_runtime(&cid_err, &patch)
        })
        .await;
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": false,
                "accountLabel": existing_account,
                "error": "Credentials not loaded in vault; save connector credentials first.",
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    if rec.kind == "imap_smtp" {
        let username = secret_str(&secrets, "username")
            .or_else(|| rec.config_nonsecret.get("username").and_then(Value::as_str))
            .map(str::to_string);
        let password = secret_str(&secrets, "password").map(str::to_string);
        let imap_host = secret_str(&secrets, "imapHost")
            .or_else(|| rec.config_nonsecret.get("imapHost").and_then(Value::as_str))
            .unwrap_or("");
        let imap_port = secrets
            .get("imapPort")
            .or_else(|| rec.config_nonsecret.get("imapPort"))
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(993);
        let mailbox = secret_str(&secrets, "mailbox")
            .or_else(|| rec.config_nonsecret.get("mailbox").and_then(Value::as_str))
            .unwrap_or("INBOX")
            .to_string();
        if username.is_none() || password.is_none() || imap_host.is_empty() {
            let err_msg = "Missing IMAP username, password, or imapHost".to_string();
            let cid_err = rec.id.clone();
            let patch = ConnectorRuntimePatch {
                state: Some("error".to_string()),
                last_error: Some(Some(err_msg.clone())),
                event_kind: Some("connector.test_failed"),
                ..Default::default()
            };
            let _ = run_db(ctx.db, move |db| {
                db.update_connector_runtime(&cid_err, &patch)
            })
            .await;
            return json_response_opts(
                StatusCode::OK,
                &json!({
                    "ok": false,
                    "accountLabel": existing_account,
                    "error": err_msg,
                    "failedStage": "host_validation"
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        let creds = crate::personal_connections::imap::ImapCredentials {
            host: imap_host.to_string(),
            port: imap_port,
            username: username.clone().unwrap_or_default(),
            password: af_vault::Zeroizing::new(password.unwrap_or_default()),
            mailbox,
        };
        return match crate::personal_connections::imap::probe_connection(&creds, ctx).await {
            Ok(probe) => {
                let acct = username.or(existing_account);
                let cid_ok = rec.id.clone();
                let patch = ConnectorRuntimePatch {
                    state: Some("connected".to_string()),
                    last_error: Some(None),
                    account_label: acct.clone(),
                    cursor_json: Some(json!({
                        "mailbox": probe.mailbox,
                        "uidValidity": probe.uid_validity,
                        "exists": probe.exists,
                    })),
                    event_kind: Some("connector.tested"),
                    ..Default::default()
                };
                let _ = run_db(ctx.db, move |db| {
                    db.update_connector_runtime(&cid_ok, &patch)
                })
                .await;
                json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": true,
                        "accountLabel": acct,
                        "error": null,
                        "stages": {
                            "tcpConnect": true,
                            "tlsAuth": true,
                            "mailboxSelect": true
                        },
                        "mailbox": probe.mailbox,
                        "uidValidity": probe.uid_validity,
                        "exists": probe.exists
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
            Err(fail) if fail.status == StatusCode::FORBIDDEN => {
                ctx.err(fail.status, fail.code, &fail.message)
            }
            Err(fail) => {
                let err_msg = af_redact::redact_sensitive_text(&fail.message);
                let cid_err = rec.id.clone();
                let patch = ConnectorRuntimePatch {
                    state: Some("error".to_string()),
                    last_error: Some(Some(err_msg.clone())),
                    event_kind: Some("connector.test_failed"),
                    ..Default::default()
                };
                let _ = run_db(ctx.db, move |db| {
                    db.update_connector_runtime(&cid_err, &patch)
                })
                .await;
                json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "ok": false,
                        "accountLabel": username.or(existing_account),
                        "error": err_msg,
                        "errorCode": fail.code,
                        "failedStage": fail.stage.as_str()
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                )
            }
        };
    }

    let spec = match build_probe_spec(&rec, &secrets) {
        Ok(spec) => spec,
        Err(msg) => {
            record_connector_error(ctx, &rec.id, true, &msg, "connector.test_failed").await;
            return json_response_opts(
                StatusCode::OK,
                &json!({ "ok": false, "accountLabel": existing_account, "error": msg }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };

    match safe_connector_http_request(
        spec.method,
        &spec.url,
        &spec.headers,
        spec.body.as_deref(),
        ctx,
    )
    .await
    {
        Ok(resp) => {
            let parsed_body: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
            match messenger_rejection::check(&rec.kind, resp.status, &parsed_body, &secrets) {
                Ok(()) => {
                    let acct =
                        extract_probe_account_label(&rec.kind, &parsed_body).or(existing_account);
                    let cid_ok = rec.id.clone();
                    let patch = ConnectorRuntimePatch {
                        state: Some("connected".to_string()),
                        last_error: Some(None),
                        account_label: acct.clone(),
                        event_kind: Some("connector.tested"),
                        ..Default::default()
                    };
                    let _ = run_db(ctx.db, move |db| {
                        db.update_connector_runtime(&cid_ok, &patch)
                    })
                    .await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": true, "accountLabel": acct, "error": null }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
                Err(rejection) => {
                    let redacted = af_redact::redact_sensitive_text(&rejection.message);
                    let cid_err = rec.id.clone();
                    let patch = ConnectorRuntimePatch {
                        state: Some("error".to_string()),
                        last_error: Some(Some(redacted.clone())),
                        event_kind: Some("connector.test_failed"),
                        ..Default::default()
                    };
                    let _ = run_db(ctx.db, move |db| {
                        db.update_connector_runtime(&cid_err, &patch)
                    })
                    .await;
                    json_response_opts(
                        StatusCode::OK,
                        &json!({ "ok": false, "accountLabel": existing_account, "error": redacted }),
                        ctx.csp_host,
                        ctx.skip_csp,
                    )
                }
            }
        }
        Err(fail)
            if fail.status == StatusCode::FORBIDDEN || fail.status == StatusCode::BAD_REQUEST =>
        {
            let cid_err = rec.id.clone();
            let patch = ConnectorRuntimePatch {
                state: Some("error".to_string()),
                last_error: Some(Some(fail.message.clone())),
                event_kind: Some("connector.test_failed"),
                ..Default::default()
            };
            let _ = run_db(ctx.db, move |db| {
                db.update_connector_runtime(&cid_err, &patch)
            })
            .await;
            ctx.err(fail.status, fail.code, &fail.message)
        }
        Err(fail) => {
            let redacted = af_redact::redact_sensitive_text(&fail.message);
            let cid_err = rec.id.clone();
            let patch = ConnectorRuntimePatch {
                state: Some("error".to_string()),
                last_error: Some(Some(redacted.clone())),
                event_kind: Some("connector.test_failed"),
                ..Default::default()
            };
            let _ = run_db(ctx.db, move |db| {
                db.update_connector_runtime(&cid_err, &patch)
            })
            .await;
            json_response_opts(
                StatusCode::OK,
                &json!({ "ok": false, "accountLabel": existing_account, "error": redacted }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
    }
}

pub(super) fn random_hex(bytes_len: usize) -> Result<String, &'static str> {
    let mut raw = vec![0u8; bytes_len];
    getrandom::fill(&mut raw).map_err(|_| "os_rng_unavailable")?;
    let mut out = String::with_capacity(bytes_len * 2);
    for b in raw {
        let _ = write!(&mut out, "{b:02x}");
    }
    Ok(out)
}

pub(crate) fn base64url_no_pad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        let n = (u32::from(b0) << 16) | (u32::from(b1) << 8) | u32::from(b2);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(n & 63) as usize] as char);
        }
        i += 3;
    }
    out
}

pub(super) const GMAIL_READ_SCOPE: &str = "https://www.googleapis.com/auth/gmail.readonly";
pub(crate) const GMAIL_SEND_SCOPE: &str = "https://www.googleapis.com/auth/gmail.send";
pub(super) const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";

pub(super) fn oauth_provider_defaults(
    kind: &str,
    include_send_scope: bool,
) -> Option<(&'static str, &'static str, Vec<String>)> {
    match kind {
        "gmail" => {
            let mut scopes = vec![GMAIL_READ_SCOPE.to_string()];
            if include_send_scope {
                scopes.push(GMAIL_SEND_SCOPE.to_string());
            }
            Some((
                "https://accounts.google.com/o/oauth2/v2/auth",
                GOOGLE_TOKEN_URL,
                scopes,
            ))
        }
        "x" => {
            let mut scopes = vec![
                "tweet.read".to_string(),
                "users.read".to_string(),
                "offline.access".to_string(),
            ];
            if include_send_scope {
                scopes.push("tweet.write".to_string());
            }
            Some((
                "https://twitter.com/i/oauth2/authorize",
                "https://api.x.com/2/oauth2/token",
                scopes,
            ))
        }
        "threads" => {
            let mut scopes = vec!["threads_basic".to_string()];
            if include_send_scope {
                scopes.push("threads_content_publish".to_string());
            }
            Some((
                "https://threads.net/oauth/authorize",
                "https://graph.threads.net/oauth/access_token",
                scopes,
            ))
        }
        "linkedin" => {
            let mut scopes = vec![
                "openid".to_string(),
                "profile".to_string(),
                "email".to_string(),
            ];
            if include_send_scope {
                scopes.push("w_member_social".to_string());
            }
            Some((
                "https://www.linkedin.com/oauth/v2/authorization",
                "https://www.linkedin.com/oauth/v2/accessToken",
                scopes,
            ))
        }
        _ => None,
    }
}

pub(super) fn env_oauth_client_pair(kind: &str) -> (Option<String>, Option<String>) {
    for (provider, id_env, secret_env) in OAUTH_ENV_PAIRS {
        if provider == kind {
            let cid = std::env::var(id_env)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| v.len() >= 4);
            let csec = std::env::var(secret_env)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty());
            return (cid, csec);
        }
    }
    (None, None)
}

pub(super) fn pkce() -> Result<(Zeroizing<String>, String), ()> {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| ())?;
    let verifier = Zeroizing::new(base64url_no_pad(&bytes));
    let challenge = base64url_no_pad(&Sha256::digest(verifier.as_bytes()));
    Ok((verifier, challenge))
}

pub async fn handle_connector_oauth_start(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }
    if !is_valid_connector_id(connector_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_connector_id",
            "Connector id is invalid",
        );
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let kind = body
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    let include_send_scope = body
        .get("includeSendScope")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let Some((default_auth_url, default_token_url, scopes)) =
        oauth_provider_defaults(kind, include_send_scope)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "unsupported_oauth_kind",
            "OAuth is supported only for gmail, x, threads, and linkedin",
        );
    };
    let mode = body
        .get("mode")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("loopback");
    if !matches!(mode, "loopback" | "paste_code") {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_oauth_mode",
            "mode must be 'loopback' or 'paste_code'",
        );
    }
    let persistence_mode = match parse_persistence_mode(&body) {
        Ok(m) => m,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_persistence_mode", &msg),
    };
    if let Err(msg) = require_rememberable(&resolve_vault(ctx), persistence_mode) {
        return ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "vault_write_failed",
            &msg,
        );
    }

    let (env_cid, env_csec) = env_oauth_client_pair(kind);
    let client_id = body
        .get("clientId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.len() >= 4)
        .map(str::to_string)
        .or(env_cid);
    let Some(client_id) = client_id else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "oauth_client_not_configured",
            "OAuth clientId is required or must be preconfigured via server environment",
        );
    };
    let client_secret = body
        .get("clientSecret")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or(env_csec)
        .map(Zeroizing::new);

    let cid_lookup = connector_id.to_string();
    let existing = run_db(ctx.db, move |db| {
        db.get_connector_runtime_record(&cid_lookup)
    })
    .await
    .ok()
    .flatten();
    let token_endpoint = body
        .get("tokenUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            existing
                .as_ref()
                .and_then(|e| e.config_nonsecret.get("oauthTokenUrl"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(default_token_url)
        .to_string();
    if let Err(msg) = validate_connector_endpoint_url(&token_endpoint, ctx) {
        return ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg);
    }
    let auth_base = body
        .get("authorizeUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            existing
                .as_ref()
                .and_then(|e| e.config_nonsecret.get("oauthAuthorizeUrl"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(default_auth_url);
    if let Err(msg) = validate_connector_endpoint_url(auth_base, ctx) {
        return ctx.err(StatusCode::FORBIDDEN, "ssrf_blocked", &msg);
    }

    let state_token = match random_hex(24) {
        Ok(s) => s,
        Err(code) => {
            return ctx.err(
                StatusCode::INTERNAL_SERVER_ERROR,
                code,
                "Failed to generate OAuth state",
            );
        }
    };
    let Ok((code_verifier, code_challenge)) = pkce() else {
        return ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "os_rng_unavailable",
            "Failed to generate PKCE verifier",
        );
    };

    let redirect_uri = if mode == "loopback" {
        format!(
            "http://127.0.0.1:{}/api/connectors/{connector_id}/oauth/callback",
            ctx.port
        )
    } else {
        "http://127.0.0.1/oauth/callback".to_string()
    };

    let mut auth_url = match Url::parse(auth_base) {
        Ok(u) => u,
        Err(_) => {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "ssrf_blocked",
                "Invalid OAuth authorize URL",
            );
        }
    };
    let scope_param = scopes.join(" ");
    auth_url
        .query_pairs_mut()
        .append_pair("response_type", "code")
        .append_pair("client_id", &client_id)
        .append_pair("redirect_uri", &redirect_uri)
        .append_pair("scope", &scope_param)
        .append_pair("state", &state_token)
        .append_pair("code_challenge", &code_challenge)
        .append_pair("code_challenge_method", "S256");
    if kind == "gmail" {
        auth_url
            .query_pairs_mut()
            .append_pair("access_type", "offline")
            .append_pair("prompt", "consent");
    }

    let now = now_millis();
    let expires_at_ms = now + OAUTH_SESSION_TTL_MS;
    let label = body
        .get("label")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .unwrap_or_else(|| format!("{kind} connector"));

    let session = PendingOAuthSession {
        connector_id: connector_id.to_string(),
        kind: kind.to_string(),
        label,
        client_id,
        client_secret,
        code_verifier,
        redirect_uri: redirect_uri.clone(),
        mode: mode.to_string(),
        scopes: scopes.clone(),
        token_endpoint,
        persistence_mode,
        expires_at_ms,
    };

    {
        let mut guard = ctx
            .state
            .oauth_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.retain(|_, s| s.expires_at_ms > now);
        if guard.len() >= MAX_PENDING_OAUTH_SESSIONS {
            return ctx.err(
                StatusCode::TOO_MANY_REQUESTS,
                "too_many_oauth_sessions",
                "Too many pending OAuth flows; wait for existing flows to complete or expire",
            );
        }
        guard.insert(state_token.clone(), session);
    }

    with_no_store(json_response_opts(
        StatusCode::OK,
        &json!({
            "state": state_token,
            "authorizeUrl": auth_url.as_str(),
            "redirectUri": redirect_uri,
            "expiresAt": millis_to_iso_utc(expires_at_ms),
            "mode": mode,
            "scopes": scopes,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn extract_oauth_code_and_verify_state(
    body: &Value,
    expected_state: &str,
) -> Result<String, (&'static str, String)> {
    if let Some(redirect_url) = body
        .get("redirectUrl")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        let parsed = Url::parse(redirect_url).map_err(|_| {
            (
                "invalid_redirect_url",
                "redirectUrl is not a valid URL".to_string(),
            )
        })?;
        let mut code_found = None;
        let mut state_found = None;
        for (k, v) in parsed.query_pairs() {
            if k == "code" {
                code_found = Some(v.into_owned());
            } else if k == "state" {
                state_found = Some(v.into_owned());
            }
        }
        if let Some(url_state) = state_found
            && url_state != expected_state
        {
            return Err((
                "oauth_state_mismatch",
                "OAuth redirectUrl state does not match expected state".to_string(),
            ));
        }
        if let Some(c) = code_found
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
        {
            return Ok(c);
        }
    }
    body.get("code")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .ok_or_else(|| {
            (
                "missing_oauth_code",
                "Either code or redirectUrl containing a code query parameter is required"
                    .to_string(),
            )
        })
}

pub async fn handle_connector_oauth_complete(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let state_token = match body
        .get("state")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => s.to_string(),
        None => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                "invalid_oauth_state",
                "state must be a non-empty string",
            );
        }
    };
    let code = match extract_oauth_code_and_verify_state(&body, &state_token) {
        Ok(c) => c,
        Err((err_code, msg)) => return ctx.err(StatusCode::BAD_REQUEST, err_code, &msg),
    };
    let persistence_override = if body.get("persistenceMode").is_some()
        || body.get("rememberSecrets").is_some()
    {
        match parse_persistence_mode(&body) {
            Ok(m) => Some(m),
            Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_persistence_mode", &msg),
        }
    } else {
        None
    };

    let requested_mode = persistence_override.or_else(|| {
        ctx.state
            .oauth_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&state_token)
            .map(|pending| pending.persistence_mode)
    });
    if let Some(mode) = requested_mode
        && let Err(msg) = require_rememberable(&resolve_vault(ctx), mode)
    {
        return ctx.err(
            StatusCode::INTERNAL_SERVER_ERROR,
            "vault_write_failed",
            &msg,
        );
    }

    let session = {
        let mut guard = ctx
            .state
            .oauth_sessions
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        guard.remove(&state_token)
    };
    let Some(session) = session else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_oauth_state",
            "OAuth state is unknown or already consumed",
        );
    };
    if session.connector_id != connector_id {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "oauth_state_mismatch",
            "OAuth state belongs to a different connector",
        );
    }
    if now_millis() > session.expires_at_ms {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "oauth_state_expired",
            "OAuth session has expired; start OAuth again",
        );
    }

    let form_body = {
        let mut form = url::form_urlencoded::Serializer::new(String::new());
        form.append_pair("grant_type", "authorization_code")
            .append_pair("code", &code)
            .append_pair("redirect_uri", &session.redirect_uri)
            .append_pair("client_id", &session.client_id)
            .append_pair("code_verifier", &session.code_verifier);
        if let Some(ref csec) = session.client_secret {
            form.append_pair("client_secret", csec);
        }
        Zeroizing::new(form.finish())
    };
    let headers = vec![
        (
            "Content-Type".to_string(),
            "application/x-www-form-urlencoded".to_string(),
        ),
        ("Accept".to_string(), "application/json".to_string()),
    ];

    let resp = match safe_connector_http_request(
        "POST",
        &session.token_endpoint,
        &headers,
        Some(&form_body),
        ctx,
    )
    .await
    {
        Ok(r) => r,
        Err(fail) => {
            return ctx.err(
                fail.status,
                fail.code,
                &af_redact::redact_sensitive_text(&fail.message),
            );
        }
    };
    if !(200..300).contains(&resp.status) {
        return ctx.err(
            StatusCode::BAD_GATEWAY,
            "oauth_token_exchange_failed",
            &format!("OAuth token endpoint returned HTTP {}", resp.status),
        );
    }
    let token_json: Value = match serde_json::from_slice(&resp.body) {
        Ok(v) => v,
        Err(_) => {
            return ctx.err(
                StatusCode::BAD_GATEWAY,
                "oauth_token_exchange_failed",
                "OAuth token endpoint returned non-JSON payload",
            );
        }
    };
    let Some(access_token) = token_json
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return ctx.err(
            StatusCode::BAD_GATEWAY,
            "oauth_token_exchange_failed",
            "OAuth token response missing access_token",
        );
    };

    let mut secret_map = Map::new();
    secret_map.insert(
        "accessToken".to_string(),
        Value::String(access_token.to_string()),
    );
    if let Some(rt) = token_json
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        secret_map.insert("refreshToken".to_string(), Value::String(rt.to_string()));
    }
    if let Some(ref csec) = session.client_secret {
        secret_map.insert("clientSecret".to_string(), Value::String((**csec).clone()));
    }

    let vault = resolve_vault(ctx);
    let persistence_mode = persistence_override.unwrap_or(session.persistence_mode);
    let stored = match store_connector_secrets(
        &vault,
        connector_id,
        &Value::Object(secret_map),
        persistence_mode,
    ) {
        Ok(m) => m,
        Err((st, code, msg)) => return ctx.err(st, code, &msg),
    };

    let account_label = body
        .get("accountLabel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            token_json
                .get("email")
                .or_else(|| token_json.get("account_label"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .map(str::to_string);

    let upsert_body = json!({
        "id": connector_id,
        "kind": session.kind,
        "label": session.label,
        "transportMode": default_transport_mode_for_kind(&session.kind),
        "state": "connected",
        "accountLabel": account_label,
        "scopes": session.scopes,
        "oauthClientId": session.client_id,
        "oauthTokenUrl": session.token_endpoint,
    });
    let vref = stored.vault_ref.clone();
    let fp = stored.fingerprint.clone();
    let keys = stored.configured_keys.clone();
    let rec = match run_db(ctx.db, move |db| {
        db.upsert_connector_with_vault_meta(&upsert_body, Some(&vref), Some(&fp), Some(&keys))
    })
    .await
    {
        Ok(r) => r,
        Err(err) => {
            vault.undo_write(stored.undo);
            return db_error_response(err, &b1);
        }
    };

    let status_json = hydrate_connector_status(&vault, &rec);
    let mut envelope = json!({
        "connector": status_json,
        "id": rec.id,
    });
    if let Some(warning) = stored.warning {
        envelope["vaultWarning"] = serde_json::to_value(warning).unwrap_or(Value::Null);
    }
    with_no_store(json_response_opts(
        StatusCode::OK,
        &envelope,
        ctx.csp_host,
        ctx.skip_csp,
    ))
}

fn telegram_account(secrets: &Map<String, Value>) -> Option<String> {
    let token = secret_str(secrets, "botToken")?;
    Some(match token.split_once(':') {
        Some((id, _)) if !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()) => id.to_string(),
        _ => sha256_lower_hex(token.as_bytes())[..12].to_string(),
    })
}

pub(crate) fn messenger_account(
    vault: &ServerVault,
    rec: &ConnectorRuntimeRecord,
) -> Option<String> {
    if rec.kind != "telegram" {
        return None;
    }
    telegram_account(&load_connector_secrets(vault, &rec.id)?)
}

fn telegram_offset(rec: &ConnectorRuntimeRecord, account: Option<&str>) -> Option<i64> {
    let saved_account = rec.cursor.get("account").and_then(Value::as_str);
    if saved_account.is_some() && saved_account != account {
        return None;
    }
    let last_update_at = rec.cursor.get("lastUpdateAt").and_then(Value::as_i64);
    if last_update_at.is_some_and(|at| now_millis() - at > TELEGRAM_KEEPS_UPDATES_MS) {
        return None;
    }
    rec.cursor
        .get("offset")
        .and_then(Value::as_i64)
        .filter(|offset| *offset > 0)
}

fn telegram_updates_url(
    rec: &ConnectorRuntimeRecord,
    secrets: &Map<String, Value>,
    query: &str,
) -> Result<String, String> {
    let base = nonsecret_base_url(rec).unwrap_or_else(|| default_api_base(&rec.kind).to_string());
    let token = secret_str(secrets, "botToken")
        .ok_or_else(|| "Missing Telegram botToken in vault".to_string())?;
    Ok(format!("{base}/bot{token}/getUpdates?{query}"))
}

pub(crate) fn supports_receive(kind: &str) -> bool {
    matches!(
        kind,
        "gmail" | "slack" | "telegram" | "discord" | "whatsapp" | "threads" | "imap_smtp"
    )
}

fn build_sync_spec(
    rec: &ConnectorRuntimeRecord,
    secrets: &Map<String, Value>,
    telegram_query: &str,
) -> Result<(String, Vec<(String, String)>), String> {
    let base = nonsecret_base_url(rec).unwrap_or_else(|| default_api_base(&rec.kind).to_string());
    match rec.kind.as_str() {
        "gmail" => {
            let token = secret_str(secrets, "accessToken")
                .ok_or_else(|| "Missing Gmail accessToken in vault".to_string())?;
            let page_token = rec
                .cursor
                .get("nextPageToken")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mut url = format!("{base}/gmail/v1/users/me/messages?maxResults=20");
            if let Some(pt) = page_token {
                let encoded: String = url::form_urlencoded::byte_serialize(pt.as_bytes()).collect();
                url.push_str("&pageToken=");
                url.push_str(&encoded);
            }
            Ok((
                url,
                vec![("Authorization".to_string(), format!("Bearer {token}"))],
            ))
        }
        "slack" => {
            let token = secret_str(secrets, "botToken")
                .ok_or_else(|| "Missing Slack botToken in vault".to_string())?;
            Ok((
                format!("{base}/conversations.list?limit=20"),
                vec![("Authorization".to_string(), format!("Bearer {token}"))],
            ))
        }
        "telegram" => Ok((
            telegram_updates_url(rec, secrets, telegram_query)?,
            Vec::new(),
        )),
        "discord" => {
            let token = secret_str(secrets, "botToken")
                .ok_or_else(|| "Missing Discord botToken in vault".to_string())?;
            Ok((
                format!("{base}/users/@me/guilds?limit=20"),
                vec![("Authorization".to_string(), format!("Bot {token}"))],
            ))
        }
        "x" => {
            let token = secret_str(secrets, "accessToken")
                .ok_or_else(|| "Missing X accessToken in vault".to_string())?;
            Ok((
                format!("{base}/2/users/me"),
                vec![("Authorization".to_string(), format!("Bearer {token}"))],
            ))
        }
        "threads" => {
            let token = secret_str(secrets, "accessToken")
                .ok_or_else(|| "Missing Threads accessToken in vault".to_string())?;
            Ok((
                format!("{base}/v1.0/me/threads?limit=20"),
                vec![("Authorization".to_string(), format!("Bearer {token}"))],
            ))
        }
        "linkedin" => {
            let token = secret_str(secrets, "accessToken")
                .ok_or_else(|| "Missing LinkedIn accessToken in vault".to_string())?;
            Ok((
                format!("{base}/v2/userinfo"),
                vec![("Authorization".to_string(), format!("Bearer {token}"))],
            ))
        }
        "whatsapp" => {
            let token = secret_str(secrets, "accessToken")
                .ok_or_else(|| "Missing WhatsApp accessToken in vault".to_string())?;
            let phone_id = secret_str(secrets, "phoneNumberId")
                .or_else(|| {
                    rec.config_nonsecret
                        .get("phoneNumberId")
                        .and_then(Value::as_str)
                })
                .ok_or_else(|| "Missing WhatsApp phoneNumberId".to_string())?;
            Ok((
                format!("{base}/{phone_id}"),
                vec![("Authorization".to_string(), format!("Bearer {token}"))],
            ))
        }
        other => Err(format!("Unsupported connector kind '{other}'")),
    }
}

fn allowlist_entries<'a>(allowlist: &'a Value, key: &str) -> Vec<&'a str> {
    allowlist
        .get(key)
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .collect()
        })
        .unwrap_or_default()
}

struct TelegramHandover {
    next_offset: Option<i64>,
    queued: u64,
    duplicates: u64,
    skipped: u64,
    not_saved: Option<&'static str>,
    waiting: Option<Value>,
    saw_new: bool,
}

fn json_id(value: Option<&Value>) -> Option<String> {
    match value? {
        Value::Number(n) => Some(n.to_string()),
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

async fn hand_over_telegram_update(
    ctx: &Batch3Context<'_>,
    rec: &ConnectorRuntimeRecord,
    update: &Value,
) -> Result<ChannelHandoff, DbError> {
    let message = &update["message"];
    let (Some(text), Some(sender_id), Some(channel_id)) = (
        message["text"].as_str(),
        json_id(message.pointer("/from/id")),
        json_id(message.pointer("/chat/id")),
    ) else {
        return Ok(ChannelHandoff::NotRun("not_a_message"));
    };
    let Some(sender) = run_db(ctx.db, move |db| {
        db.find_active_channel_pairing("telegram", &sender_id)
    })
    .await?
    else {
        return Ok(ChannelHandoff::NotRun("sender_not_paired"));
    };
    let message_id = json_id(message.get("message_id"));
    let incoming = IncomingChannelText {
        provider: "telegram",
        connector_id: Some(&rec.id),
        channel_id: &channel_id,
        message_id: message_id.as_deref(),
        sender_name: message.pointer("/from/username").and_then(Value::as_str),
        text,
    };
    hand_over_channel_text(ctx, incoming, sender).await
}

async fn hand_over_telegram_updates(
    ctx: &Batch3Context<'_>,
    rec: &ConnectorRuntimeRecord,
    body: &Value,
    offset: Option<i64>,
    skip_before_ms: Option<i64>,
) -> TelegramHandover {
    let mut updates: Vec<(i64, &Value)> = body["result"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|update| Some((update["update_id"].as_i64()?, update)))
        .filter(|(id, _)| offset.is_none_or(|from| *id >= from))
        .collect();
    updates.sort_by_key(|(id, _)| *id);
    let mut done = TelegramHandover {
        next_offset: offset,
        queued: 0,
        duplicates: 0,
        skipped: 0,
        not_saved: None,
        waiting: None,
        saw_new: false,
    };
    for (update_id, update) in updates {
        let sent_at = update.pointer("/message/date").and_then(Value::as_i64);
        let is_old = skip_before_ms
            .zip(sent_at)
            .is_some_and(|(start, sent)| sent < start / 1_000);
        if is_old {
            done.skipped += 1;
            if done.waiting.is_none() {
                done.next_offset = Some(update_id + 1);
            }
            continue;
        }
        done.saw_new |= sent_at.is_some();
        match hand_over_telegram_update(ctx, rec, update).await {
            Ok(handoff) if !handoff.is_settled() => {
                done.waiting
                    .get_or_insert_with(|| handoff.to_json()["reason"].clone());
                if matches!(handoff, ChannelHandoff::RateLimited(_)) {
                    break;
                }
            }
            Ok(ChannelHandoff::Queued(_)) => done.queued += 1,
            Ok(ChannelHandoff::Duplicate) => done.duplicates += 1,
            Ok(ChannelHandoff::NotSaved(reason)) => {
                done.skipped += 1;
                done.not_saved = Some(reason);
            }
            Ok(_) => done.skipped += 1,
            Err(_) => {
                done.waiting.get_or_insert_with(|| json!("delivery_failed"));
            }
        }
        if done.waiting.is_none() {
            done.next_offset = Some(update_id + 1);
        }
    }
    done
}

fn evaluate_sync_items(kind: &str, body: &Value, allowlist: &Value) -> (u64, u64, Value) {
    let allowed_senders = allowlist_entries(allowlist, "allowlistedSenders");
    let allowed_channels = allowlist_entries(allowlist, "allowlistedChannels");

    let items: &[Value] = match kind {
        "gmail" => body
            .get("messages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        "slack" => body
            .get("channels")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        "telegram" => body
            .get("result")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        "discord" => body.as_array().map(Vec::as_slice).unwrap_or(&[]),
        "threads" | "x" => body
            .get("data")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]),
        _ => &[],
    };

    let mut fetched = 0u64;
    let mut rejected = 0u64;
    let mut max_update_id: Option<i64> = None;

    for item in items {
        if let Some(uid) = item.get("update_id").and_then(Value::as_i64) {
            max_update_id = Some(max_update_id.map_or(uid, |prev| prev.max(uid)));
        }
        let sender = item
            .get("sender")
            .or_else(|| item.get("from"))
            .or_else(|| {
                item.get("message")
                    .and_then(|m| m.get("from"))
                    .and_then(|f| f.get("username"))
            })
            .and_then(Value::as_str);
        let channel = item
            .get("channelId")
            .or_else(|| item.get("channel"))
            .or_else(|| item.get("id"))
            .and_then(Value::as_str);

        let sender_id = json_id(item.pointer("/message/from/id"));
        let chat_id = json_id(item.pointer("/message/chat/id"));
        let admits = |allowed: &[&str], found: [Option<&str>; 2]| {
            allowed.is_empty()
                || found.iter().all(Option::is_none)
                || found.iter().flatten().any(|id| allowed.contains(id))
        };

        if admits(&allowed_senders, [sender, sender_id.as_deref()])
            && admits(&allowed_channels, [channel, chat_id.as_deref()])
        {
            fetched += 1;
        } else {
            rejected += 1;
        }
    }

    let mut next_cursor = Map::new();
    if let Some(pt) = body
        .get("nextPageToken")
        .or_else(|| {
            body.get("response_metadata")
                .and_then(|m| m.get("next_cursor"))
        })
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        next_cursor.insert("nextPageToken".to_string(), Value::String(pt.to_string()));
    }
    if let Some(uid) = max_update_id {
        next_cursor.insert("offset".to_string(), Value::Number((uid + 1).into()));
    }
    next_cursor.insert(
        "lastSyncedAt".to_string(),
        Value::String(millis_to_iso_utc(now_millis())),
    );
    (fetched, rejected, Value::Object(next_cursor))
}

async fn record_sync_failure(
    ctx: &Batch3Context<'_>,
    rec: &ConnectorRuntimeRecord,
    message: &str,
    automatic: bool,
) {
    if automatic && rec.state == "error" && rec.last_error.as_deref() == Some(message) {
        return;
    }
    record_connector_error(ctx, &rec.id, true, message, "connector.sync_failed").await;
}

fn in_telegram_time(
    at_ms: i64,
    asked_ms: i64,
    answered_ms: i64,
    headers: &HashMap<String, String>,
) -> i64 {
    let Some(telegram_ms) = headers
        .get("date")
        .and_then(|raw| chrono::DateTime::parse_from_rfc2822(raw).ok())
        .map(|at| at.timestamp_millis())
    else {
        return at_ms;
    };
    let ahead_at_least = telegram_ms - answered_ms;
    let ahead_at_most = telegram_ms + 999 - asked_ms;
    if ahead_at_least <= 0 && ahead_at_most >= 0 {
        at_ms
    } else {
        at_ms + ahead_at_least
    }
}

pub async fn handle_connector_sync(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    sync_connector(connector_id, ctx, false).await
}

pub(crate) async fn sync_connector(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
    automatic: bool,
) -> Response<Full<Bytes>> {
    if let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }
    let receive_lock = ctx
        .state
        .card_commit_lock("connector_receive", connector_id);
    let _receive_guard = receive_lock.lock().await;
    let b1 = ctx.as_batch1();
    let cid = connector_id.to_string();
    let rec = match run_db(ctx.db, move |db| db.get_connector_runtime_record(&cid)).await {
        Ok(Some(r)) => r,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "connector_not_found",
                "Connector not found",
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };

    if automatic && !rec.receives_on_its_own() {
        return json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    if rec.kind == "telegram" && rec.state == "paused" {
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "fetchedCount": 0,
                "rejectedCount": 0,
                "cursor": rec.cursor,
                "delivery": {
                    "queued": 0,
                    "duplicates": 0,
                    "skipped": 0,
                    "notSaved": null,
                    "waiting": "connector_paused",
                },
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let vault = resolve_vault(ctx);
    let Some(secrets) = load_connector_secrets(&vault, &rec.id) else {
        return ctx.err(
            StatusCode::CONFLICT,
            "connector_credentials_missing",
            "Connector credentials are not loaded in vault",
        );
    };

    if rec.kind == "imap_smtp" {
        let username = secret_str(&secrets, "username")
            .or_else(|| rec.config_nonsecret.get("username").and_then(Value::as_str))
            .unwrap_or("");
        let password = secret_str(&secrets, "password").unwrap_or("");
        let imap_host = secret_str(&secrets, "imapHost")
            .or_else(|| rec.config_nonsecret.get("imapHost").and_then(Value::as_str))
            .unwrap_or("");
        let imap_port = secrets
            .get("imapPort")
            .or_else(|| rec.config_nonsecret.get("imapPort"))
            .and_then(Value::as_u64)
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(993);
        let mailbox = secret_str(&secrets, "mailbox")
            .or_else(|| rec.config_nonsecret.get("mailbox").and_then(Value::as_str))
            .unwrap_or("INBOX");
        if username.is_empty() || password.is_empty() || imap_host.is_empty() {
            return ctx.err(
                StatusCode::CONFLICT,
                "connector_credentials_missing",
                "Missing IMAP username, password, or imapHost",
            );
        }
        let creds = crate::personal_connections::imap::ImapCredentials {
            host: imap_host.to_string(),
            port: imap_port,
            username: username.to_string(),
            password: af_vault::Zeroizing::new(password.to_string()),
            mailbox: mailbox.to_string(),
        };
        let prior_uv = rec
            .cursor
            .get("uidValidity")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok());
        let prior_last_uid = rec
            .cursor
            .get("lastUid")
            .and_then(Value::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .unwrap_or(0);
        let sync = match crate::personal_connections::imap::sync_mailbox(
            &creds,
            prior_uv,
            prior_last_uid,
            ctx,
        )
        .await
        {
            Ok(s) => s,
            Err(fail) => {
                let redacted = af_redact::redact_sensitive_text(&fail.message);
                let cid_err = rec.id.clone();
                let patch = ConnectorRuntimePatch {
                    state: Some("error".to_string()),
                    last_error: Some(Some(redacted.clone())),
                    event_kind: Some("connector.sync_failed"),
                    ..Default::default()
                };
                let _ = run_db(ctx.db, move |db| {
                    db.update_connector_runtime(&cid_err, &patch)
                })
                .await;
                return ctx.err(fail.status, fail.code, &redacted);
            }
        };
        let now_iso = millis_to_iso_utc(now_millis());
        let cid_ok = rec.id.clone();
        let patch = ConnectorRuntimePatch {
            state: Some("connected".to_string()),
            last_error: Some(None),
            last_inbound_at: Some(now_iso.clone()),
            cursor_json: Some(json!({
                "lastSyncedAt": now_iso,
                "mailbox": sync.mailbox,
                "uidValidity": sync.uid_validity,
                "lastUid": sync.last_uid,
            })),
            event_kind: Some("connector.synced"),
            keep_paused: true,
            ..Default::default()
        };
        let _ = run_db(ctx.db, move |db| {
            db.update_connector_runtime(&cid_ok, &patch)
        })
        .await;
        return json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "fetchedCount": sync.fetched_count,
                "rejectedCount": 0,
                "mailbox": sync.mailbox,
                "uidValidity": sync.uid_validity,
                "exists": sync.exists,
                "cursorReset": sync.cursor_reset
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let account = (rec.kind == "telegram")
        .then(|| telegram_account(&secrets))
        .flatten();
    let receive_step = match account.clone() {
        Some(account) if telegram_receive::is_on(ctx.state) => {
            let connector_id = rec.id.clone();
            match run_db(ctx.db, move |db| {
                db.begin_telegram_receive(&connector_id, &account, now_millis())
            })
            .await
            {
                Ok(step) => step,
                Err(err) => return db_error_response(err, &b1),
            }
        }
        _ => None,
    };
    if automatic && receive_step.is_none() {
        return json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let offset = telegram_offset(&rec, account.as_deref());
    let telegram_query = match offset {
        Some(offset) => format!("limit={TELEGRAM_UPDATES_PER_SYNC}&offset={offset}"),
        None => format!("limit={TELEGRAM_UPDATES_PER_SYNC}"),
    };

    let (url, headers) = match build_sync_spec(&rec, &secrets, &telegram_query) {
        Ok(s) => s,
        Err(msg) => {
            return ctx.err(StatusCode::CONFLICT, "connector_credentials_missing", &msg);
        }
    };

    let asked_ms = now_millis();
    let resp = match safe_connector_http_request("GET", &url, &headers, None, ctx).await {
        Ok(r) => r,
        Err(fail) => {
            let redacted = af_redact::redact_sensitive_text(&fail.message);
            record_sync_failure(ctx, &rec, &redacted, automatic).await;
            return ctx.err(fail.status, fail.code, &redacted);
        }
    };
    let answered_ms = now_millis();
    let parsed_body: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
    if let Err(rejection) =
        messenger_rejection::check(&rec.kind, resp.status, &parsed_body, &secrets)
    {
        let redacted = af_redact::redact_sensitive_text(&rejection.message);
        record_sync_failure(ctx, &rec, &redacted, automatic).await;
        return ctx.err(StatusCode::BAD_GATEWAY, "sync_failed", &redacted);
    }

    let (fetched_count, rejected_count, mut next_cursor) =
        evaluate_sync_items(&rec.kind, &parsed_body, &rec.allowlist);
    let mut delivery = None;
    let mut notice = None;
    let starting_at = match receive_step {
        Some(TelegramReceiveStep::Starting { at_ms }) => Some(at_ms),
        _ => None,
    };
    let page_len = parsed_body["result"].as_array().map_or(0, Vec::len);
    let mut start_is_over = false;
    let mut worth_saving = !automatic || rec.state != "connected";
    if rec.kind == "telegram" {
        let skip_before_ms =
            starting_at.map(|at_ms| in_telegram_time(at_ms, asked_ms, answered_ms, &resp.headers));
        let handed =
            hand_over_telegram_updates(ctx, &rec, &parsed_body, offset, skip_before_ms).await;
        start_is_over = handed.saw_new || page_len < TELEGRAM_UPDATES_PER_SYNC;
        let saved_offset = rec.cursor.get("offset").and_then(Value::as_i64);
        worth_saving |= handed.queued > 0 || handed.next_offset != saved_offset;
        if let Some(cursor) = next_cursor.as_object_mut() {
            cursor.insert("account".to_string(), json!(account));
            cursor.insert(
                "lastUpdateAt".to_string(),
                if page_len > 0 {
                    json!(now_millis())
                } else {
                    rec.cursor["lastUpdateAt"].clone()
                },
            );
            cursor.remove("offset");
            if let Some(offset) = handed.next_offset {
                cursor.insert("offset".to_string(), json!(offset));
            }
        }
        notice = handed
            .waiting
            .as_ref()
            .and_then(Value::as_str)
            .map(|reason| format!("{WAITING_NOTICE} ({reason})"))
            .or_else(|| {
                handed.not_saved.map(|reason| {
                    format!("저장할 수 없는 글이 있어 봇에게 넘기지 않았어요 ({reason})")
                })
            });
        delivery = Some(json!({
            "queued": handed.queued,
            "duplicates": handed.duplicates,
            "skipped": handed.skipped,
            "notSaved": handed.not_saved,
            "waiting": handed.waiting,
        }));
    }
    let saw_texts = !automatic || page_len > 0;
    let told_to_wait = rec
        .last_error
        .as_deref()
        .is_some_and(|told| told.starts_with(WAITING_NOTICE));
    let worth_reporting = saw_texts || told_to_wait || rec.state != "connected";
    let worth_saving = worth_saving || (worth_reporting && notice != rec.last_error);
    let now_iso = millis_to_iso_utc(now_millis());
    let cid_ok = rec.id.clone();
    let patch = ConnectorRuntimePatch {
        state: Some("connected".to_string()),
        last_error: worth_reporting.then_some(notice),
        last_inbound_at: saw_texts.then_some(now_iso),
        cursor_json: Some(next_cursor.clone()),
        event_kind: Some("connector.synced"),
        keep_paused: true,
        ..Default::default()
    };
    let stored = run_db(ctx.db, move |db| {
        if worth_saving {
            db.update_connector_runtime(&cid_ok, &patch)?;
        }
        if let Some(at_ms) = starting_at.filter(|_| start_is_over) {
            db.finish_telegram_receive_start(&cid_ok, at_ms)?;
        }
        Ok(())
    })
    .await;
    if automatic && let Err(err) = stored {
        return db_error_response(err, &b1);
    }
    if starting_at.is_some() && !start_is_over {
        ctx.state.telegram_receive_notify.notify_one();
    }

    let mut synced = json!({
        "ok": true,
        "fetchedCount": fetched_count,
        "rejectedCount": rejected_count,
        "cursor": next_cursor,
    });
    if let Some(delivery) = delivery {
        synced["delivery"] = delivery;
    }
    json_response_opts(StatusCode::OK, &synced, ctx.csp_host, ctx.skip_csp)
}

fn parse_preview_input(
    val: &Value,
    default_connector_id: &str,
    default_kind: &str,
    default_account_label: &str,
) -> Result<OutboundSendPreviewData, String> {
    let connector_id = val
        .get("connectorId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_connector_id)
        .to_string();
    let kind = val
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_kind)
        .to_string();
    let account_label = val
        .get("accountLabel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(default_account_label)
        .to_string();
    let recipients_or_target = val
        .get("recipientsOrTarget")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    if recipients_or_target.is_empty() {
        return Err("recipientsOrTarget must be a non-empty array of strings".to_string());
    }
    if recipients_or_target.iter().any(|r| has_crlf_or_nul(r)) {
        return Err("recipientsOrTarget must not contain CR, LF, or NUL characters".to_string());
    }
    let body_preview = val
        .get("bodyPreview")
        .and_then(Value::as_str)
        .map(str::to_string)
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "bodyPreview must be a non-empty string".to_string())?;
    let subject = val
        .get("subject")
        .and_then(Value::as_str)
        .map(str::to_string);
    if subject.as_deref().is_some_and(has_crlf_or_nul) {
        return Err("subject must not contain CR, LF, or NUL characters".to_string());
    }
    let attachment_sha256s = val
        .get("attachmentSha256s")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    let attachment_count = val
        .get("attachmentCount")
        .and_then(Value::as_u64)
        .unwrap_or(attachment_sha256s.len() as u64);
    let thread_id = val
        .get("threadId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Ok(OutboundSendPreviewData {
        connector_id,
        kind,
        account_label,
        recipients_or_target,
        subject,
        body_preview,
        attachment_count,
        attachment_sha256s,
        thread_id,
    })
}

pub async fn handle_connector_send_request(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if ctx.actor == "mobile:readonly" {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile session cannot request outbound sends",
        );
    }
    if let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let cid = connector_id.to_string();
    let is_personal = match run_db(ctx.db, move |db| db.is_personal_connector(&cid)).await {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };
    if is_personal {
        return ctx.err(
            StatusCode::CONFLICT,
            "personal_action_approval_required",
            "Personal connectors must use the unified /api/personal-connections/actions approval path",
        );
    }
    let cid = connector_id.to_string();
    let rec = match run_db(ctx.db, move |db| db.get_connector_runtime_record(&cid)).await {
        Ok(Some(r)) => r,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "connector_not_found",
                "Connector not found",
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };
    let Some(bot_id) = body
        .get("botId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_bot_id",
            "botId must be a non-empty string",
        );
    };
    let Some(run_id) = body
        .get("runId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_run_id",
            "runId must be a non-empty string",
        );
    };
    let action_class = body
        .get("actionClass")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("send")
        .to_string();
    let action_id = body
        .get("actionId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let default_account = rec
        .config_nonsecret
        .get("accountLabel")
        .and_then(Value::as_str)
        .unwrap_or(&rec.label);
    let preview_src = body.get("preview").unwrap_or(&body);
    let preview = match parse_preview_input(preview_src, &rec.id, &rec.kind, default_account) {
        Ok(p) => p,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_send_preview", &msg),
    };
    if preview.connector_id != connector_id {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "connector_id_mismatch",
            "preview.connectorId must match path connector id",
        );
    }
    if matches!(rec.kind.as_str(), "gmail" | "slack")
        && (preview.attachment_count > 0 || !preview.attachment_sha256s.is_empty())
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "attachments_unsupported",
            "Attachments are not supported for Gmail and Slack outbound sends",
        );
    }
    let ttl_ms = body.get("ttlMs").and_then(Value::as_i64);
    let input = CreateOutboundSendApprovalInput {
        bot_id,
        run_id,
        action_id,
        action_class,
        preview,
        ttl_ms,
    };
    match run_db(ctx.db, move |db| db.create_outbound_send_approval(&input)).await {
        Ok((approval, preview_json)) => json_response_opts(
            StatusCode::CREATED,
            &json!({
                "approvalId": approval.approval_id,
                "botId": approval.bot_id,
                "runId": approval.run_id,
                "actionId": approval.action_id,
                "actionClass": approval.action_class,
                "policyEpoch": approval.policy_epoch,
                "status": approval.send_status,
                "expiresAt": millis_to_iso_utc(approval.expires_at),
                "preview": preview_json,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => db_error_response(err, &b1),
    }
}

pub use crate::mcp_contract::{WorkSendShape, work_send_shape};

pub(crate) fn supports_outbound_send(kind: &str) -> bool {
    matches!(
        kind,
        "gmail" | "slack" | "telegram" | "discord" | "whatsapp" | "x" | "threads" | "linkedin"
    )
}

fn build_outbound_send_spec(
    rec: &ConnectorRuntimeRecord,
    secrets: &Map<String, Value>,
    preview: &OutboundSendPreviewData,
) -> Result<HttpRequestSpec, String> {
    let base = nonsecret_base_url(rec).unwrap_or_else(|| default_api_base(&rec.kind).to_string());
    let target = preview
        .recipients_or_target
        .first()
        .map(String::as_str)
        .unwrap_or("");
    let json_bearer = |key: &str, name: &str| -> Result<Vec<(String, String)>, String> {
        let token =
            secret_str(secrets, key).ok_or_else(|| format!("Missing {name} {key} in vault"))?;
        Ok(vec![
            ("Authorization".to_string(), format!("Bearer {token}")),
            ("Content-Type".to_string(), "application/json".to_string()),
        ])
    };
    let (url, headers, payload_body) = match rec.kind.as_str() {
        "slack" => {
            let mut payload = json!({ "channel": target, "text": preview.body_preview });
            if let Some(ref ts) = preview.thread_id {
                payload["thread_ts"] = Value::String(ts.clone());
            }
            (
                format!("{base}/chat.postMessage"),
                json_bearer("botToken", "Slack")?,
                payload.to_string(),
            )
        }
        "telegram" => {
            let token = secret_str(secrets, "botToken")
                .ok_or_else(|| "Missing Telegram botToken in vault".to_string())?;
            let payload = json!({ "chat_id": target, "text": preview.body_preview });
            (
                format!("{base}/bot{token}/sendMessage"),
                vec![("Content-Type".to_string(), "application/json".to_string())],
                payload.to_string(),
            )
        }
        "discord" => {
            let token = secret_str(secrets, "botToken")
                .ok_or_else(|| "Missing Discord botToken in vault".to_string())?;
            let encoded_target: String =
                url::form_urlencoded::byte_serialize(target.as_bytes()).collect();
            (
                format!("{base}/channels/{encoded_target}/messages"),
                vec![
                    ("Authorization".to_string(), format!("Bot {token}")),
                    ("Content-Type".to_string(), "application/json".to_string()),
                ],
                json!({ "content": preview.body_preview }).to_string(),
            )
        }
        "whatsapp" => {
            let phone_id = secret_str(secrets, "phoneNumberId")
                .or_else(|| {
                    rec.config_nonsecret
                        .get("phoneNumberId")
                        .and_then(Value::as_str)
                })
                .ok_or_else(|| "Missing WhatsApp phoneNumberId".to_string())?;
            let payload = json!({
                "messaging_product": "whatsapp",
                "to": target,
                "type": "text",
                "text": { "body": preview.body_preview },
            });
            (
                format!("{base}/{phone_id}/messages"),
                json_bearer("accessToken", "WhatsApp")?,
                payload.to_string(),
            )
        }
        "gmail" => {
            let subject = preview.subject.as_deref().unwrap_or("(no subject)");
            let to_line = preview.recipients_or_target.join(", ");
            let raw_mime = format!(
                "To: {to_line}\r\nSubject: {subject}\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n{}",
                preview.body_preview
            );
            let mut payload = json!({ "raw": base64url_no_pad(raw_mime.as_bytes()) });
            if let Some(ref tid) = preview.thread_id {
                payload["threadId"] = Value::String(tid.clone());
            }
            (
                format!("{base}/gmail/v1/users/me/messages/send"),
                json_bearer("accessToken", "Gmail")?,
                payload.to_string(),
            )
        }
        "x" => (
            format!("{base}/2/tweets"),
            json_bearer("accessToken", "X")?,
            json!({ "text": preview.body_preview }).to_string(),
        ),
        "threads" => (
            format!("{base}/v1.0/me/threads"),
            vec![
                (
                    "Authorization".to_string(),
                    format!(
                        "Bearer {}",
                        secret_str(secrets, "accessToken")
                            .ok_or_else(|| "Missing Threads accessToken in vault".to_string())?
                    ),
                ),
                (
                    "Content-Type".to_string(),
                    "application/x-www-form-urlencoded".to_string(),
                ),
            ],
            url::form_urlencoded::Serializer::new(String::new())
                .append_pair("media_type", "TEXT")
                .append_pair("text", &preview.body_preview)
                .finish(),
        ),
        "linkedin" => {
            let payload = json!({
                "author": target,
                "lifecycleState": "PUBLISHED",
                "specificContent": {
                    "com.linkedin.ugc.ShareContent": {
                        "shareCommentary": { "text": preview.body_preview },
                        "shareMediaCategory": "NONE"
                    }
                },
                "visibility": { "com.linkedin.ugc.MemberNetworkVisibility": "CONNECTIONS" }
            });
            (
                format!("{base}/v2/ugcPosts"),
                json_bearer("accessToken", "LinkedIn")?,
                payload.to_string(),
            )
        }
        other => {
            return Err(format!(
                "Outbound HTTP delivery not supported for '{other}'"
            ));
        }
    };
    Ok(HttpRequestSpec {
        method: "POST",
        url,
        headers,
        body: Some(payload_body),
    })
}

pub(crate) fn extract_external_message_id(body: &Value) -> Option<String> {
    body.get("id")
        .or_else(|| body.get("ts"))
        .or_else(|| body.get("result").and_then(|r| r.get("message_id")))
        .or_else(|| body.get("data").and_then(|d| d.get("id")))
        .or_else(|| {
            body.get("messages")
                .and_then(|m| m.get(0))
                .and_then(|x| x.get("id"))
        })
        .and_then(|v| match v {
            Value::String(s) => Some(s.clone()),
            Value::Number(n) => Some(n.to_string()),
            _ => None,
        })
}

pub async fn handle_connector_send_execute(
    connector_id: &str,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if ctx.actor == "mobile:readonly" {
        return ctx.err(
            StatusCode::FORBIDDEN,
            "forbidden",
            "Read-only mobile session cannot execute outbound sends",
        );
    }
    if let Err(resp) = require_connector_gate_open(ctx).await {
        return *resp;
    }
    let b1 = ctx.as_batch1();
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return *r,
    };
    let Some(approval_id) = body
        .get("approvalId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_approval_id",
            "approvalId must be a non-empty string",
        );
    };
    let Some(bot_id) = body
        .get("botId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_bot_id",
            "botId must be a non-empty string",
        );
    };
    let Some(run_id) = body
        .get("runId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
    else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_run_id",
            "runId must be a non-empty string",
        );
    };
    let Some(policy_epoch) = body.get("policyEpoch").and_then(Value::as_i64) else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "invalid_policy_epoch",
            "policyEpoch must be an integer",
        );
    };
    let Some(preview_val) = body.get("preview") else {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "missing_send_preview",
            "preview is required for send-execute",
        );
    };

    if approval_id.starts_with("pa_appr_") {
        return ctx.err(
            StatusCode::CONFLICT,
            "personal_action_approval_required",
            "Personal action approvals must be executed via /api/personal-connections/actions",
        );
    }
    let cid_check = connector_id.to_string();
    let is_personal = match run_db(ctx.db, move |db| db.is_personal_connector(&cid_check)).await {
        Ok(v) => v,
        Err(err) => return db_error_response(err, &b1),
    };
    if is_personal {
        return ctx.err(
            StatusCode::CONFLICT,
            "personal_action_approval_required",
            "Personal connectors must use the unified /api/personal-connections/actions approval path",
        );
    }
    let exec_lock = ctx.state.card_commit_lock("outbound_send", &approval_id);
    let _exec_guard = exec_lock.lock().await;

    let send_key = OutboundSendKey {
        approval_id: approval_id.clone(),
        connector_id: connector_id.to_string(),
        bot_id: bot_id.clone(),
        run_id: run_id.clone(),
    };
    if let Some(resp) = send_execute::already_closed_response(ctx, send_key).await {
        return resp;
    }

    let cid = connector_id.to_string();
    let rec = match run_db(ctx.db, move |db| db.get_connector_runtime_record(&cid)).await {
        Ok(Some(r)) => r,
        Ok(None) => {
            return ctx.err(
                StatusCode::NOT_FOUND,
                "connector_not_found",
                "Connector not found",
            );
        }
        Err(err) => return db_error_response(err, &b1),
    };
    let default_account = rec
        .config_nonsecret
        .get("accountLabel")
        .and_then(Value::as_str)
        .unwrap_or(&rec.label);
    let preview = match parse_preview_input(preview_val, &rec.id, &rec.kind, default_account) {
        Ok(p) => p,
        Err(msg) => return ctx.err(StatusCode::BAD_REQUEST, "invalid_send_preview", &msg),
    };
    if preview.connector_id != connector_id {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            "connector_id_mismatch",
            "preview.connectorId must match path connector id",
        );
    }
    if matches!(rec.kind.as_str(), "gmail" | "slack")
        && (preview.attachment_count > 0 || !preview.attachment_sha256s.is_empty())
    {
        return ctx.err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "attachments_unsupported",
            "Attachments are not supported for Gmail and Slack outbound sends",
        );
    }

    let vault = resolve_vault(ctx);
    let Some(secrets) = load_connector_secrets(&vault, &rec.id) else {
        return ctx.err(
            StatusCode::CONFLICT,
            "connector_credentials_missing",
            "Connector credentials are not loaded in vault",
        );
    };

    let spec = match build_outbound_send_spec(&rec, &secrets, &preview) {
        Ok(spec) => spec,
        Err(msg) => {
            return ctx.err(StatusCode::BAD_REQUEST, "outbound_send_unsupported", &msg);
        }
    };

    let effect_id = format!("eff_{}", new_uuid());
    let computed_sha = compute_outbound_send_payload_sha256(&preview);
    let claim_input = ClaimOutboundSendInput {
        approval_id: approval_id.clone(),
        connector_id: rec.id.clone(),
        bot_id,
        run_id,
        policy_epoch,
        estop_epoch: None,
        payload_sha256: computed_sha,
        effect_id: effect_id.clone(),
    };
    let claimed_sha = match run_db(ctx.db, move |db| {
        db.claim_outbound_send_approval(&claim_input)
    })
    .await
    {
        Ok(sha) => sha,
        Err(err) => return db_error_response(err, &b1),
    };
    let request_again = body.get("requestAgainOnFailure") == Some(&Value::Bool(true));
    let failed = |reason_code: &str, reason: &str, nothing_was_sent: bool| FailedOutboundSend {
        approval_id: approval_id.clone(),
        connector_id: rec.id.clone(),
        reason_code: reason_code.to_string(),
        reason: reason.to_string(),
        nothing_was_sent,
        request_again: request_again && reason_code != GATE_CLOSED,
    };

    match closed_connector_gate(ctx).await {
        Ok(None) => {}
        Ok(Some((code, message))) => {
            let delivery =
                send_execute::record_failure(ctx, failed(GATE_CLOSED, message, true)).await;
            return send_execute::failure_response(
                ctx,
                StatusCode::CONFLICT,
                code,
                message,
                &delivery,
            );
        }
        Err(err) => {
            send_execute::record_failure(ctx, failed(GATE_CLOSED, GATE_CLOSED, true)).await;
            return db_error_response(err, &b1);
        }
    }

    let parsed_body = match outbound_delivery::deliver(&rec, &spec, &secrets, ctx).await {
        Ok(answer) => answer,
        Err(failure) => {
            let redacted = af_redact::redact_sensitive_text(&failure.message);
            let delivery = send_execute::record_failure(
                ctx,
                failed(&failure.reason_code, &redacted, failure.nothing_was_sent),
            )
            .await;
            return send_execute::failure_response(
                ctx,
                failure.status,
                failure.code,
                &redacted,
                &delivery,
            );
        }
    };

    let delivered_at = millis_to_iso_utc(now_millis());
    let ext_id = extract_external_message_id(&parsed_body);
    let aid_mark = approval_id.clone();
    let cid_mark = rec.id.clone();
    let eff_mark = effect_id.clone();
    let del_mark = delivered_at.clone();
    if let Err(err) = run_db(ctx.db, move |db| {
        db.finalize_outbound_send_success(&aid_mark, &cid_mark, &eff_mark, &del_mark)
    })
    .await
    {
        return db_error_response(err, &b1);
    }
    sync_db_events_and_notify(ctx.db, ctx.realtime).await;

    json_response_opts(
        StatusCode::OK,
        &json!({
            "ok": true,
            "approvalId": approval_id,
            "connectorId": rec.id,
            "effectId": effect_id,
            "deliveredAt": delivered_at,
            "externalMessageId": ext_id,
            "payloadSha256": claimed_sha,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

struct OutboundClaim {
    approval_id: String,
    bot_id: String,
    run_id: String,
    policy_epoch: i64,
    estop_epoch: Option<i64>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum OutboundOutcome {
    NotSent,
    Uncertain,
    Sent,
}

enum OutboundFailureCause {
    Db(DbError),
    Http(ConnectorHttpFailure),
}

struct OutboundFailure {
    outcome: OutboundOutcome,
    cause: OutboundFailureCause,
}

impl OutboundFailure {
    fn not_sent(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            outcome: OutboundOutcome::NotSent,
            cause: OutboundFailureCause::Http(ConnectorHttpFailure {
                status,
                code,
                message: message.into(),
            }),
        }
    }

    fn db(outcome: OutboundOutcome, err: DbError) -> Self {
        Self {
            outcome,
            cause: OutboundFailureCause::Db(err),
        }
    }

    fn reason(&self) -> String {
        match &self.cause {
            OutboundFailureCause::Http(fail) => format!("{}: {}", fail.code, fail.message),
            OutboundFailureCause::Db(
                DbError::Conflict { code, message }
                | DbError::NotFound { code, message }
                | DbError::Forbidden { code, message }
                | DbError::InvalidInput { code, message },
            ) => format!("{code}: {message}"),
            OutboundFailureCause::Db(_) => "db_error".to_string(),
        }
    }
}

async fn connector_gate_block(
    db: &Arc<DeskDb>,
    host_mode: &(dyn Fn() -> crate::config::HostMode + Sync),
) -> Result<Option<(&'static str, &'static str)>, DbError> {
    if run_db(db, |db| db.is_estop_active()).await? {
        return Ok(Some((
            "estop_active",
            "Global E-Stop is active; connector mutations and deliveries are blocked",
        )));
    }
    Ok((host_mode().as_str() != "normal").then_some((
        "host_boot_hold",
        "Host is in boot hold; connector mutations and deliveries are blocked",
    )))
}

async fn void_outbound_send(db: &Arc<DeskDb>, failed: FailedOutboundSend) {
    let _ = run_db(db, move |db| db.fail_outbound_send(&failed)).await;
}

async fn deliver_outbound_send(
    db: &Arc<DeskDb>,
    egress: &impl ConnectorEgress,
    host_mode: &(dyn Fn() -> crate::config::HostMode + Sync),
    rec: &ConnectorRuntimeRecord,
    preview: &OutboundSendPreviewData,
    claim: OutboundClaim,
) -> Result<(), OutboundFailure> {
    let vault = resolve_vault(egress);
    let Some(secrets) = load_connector_secrets(&vault, &rec.id) else {
        return Err(OutboundFailure::not_sent(
            StatusCode::CONFLICT,
            "connector_credentials_missing",
            "Connector credentials are not loaded in vault",
        ));
    };
    let spec = build_outbound_send_spec(rec, &secrets, preview).map_err(|message| {
        OutboundFailure::not_sent(
            StatusCode::BAD_REQUEST,
            "outbound_send_unsupported",
            message,
        )
    })?;
    let effect_id = format!("eff_{}", new_uuid());
    let approval_id = claim.approval_id.clone();
    let claim_input = ClaimOutboundSendInput {
        approval_id: claim.approval_id,
        connector_id: rec.id.clone(),
        bot_id: claim.bot_id,
        run_id: claim.run_id,
        policy_epoch: claim.policy_epoch,
        estop_epoch: claim.estop_epoch,
        payload_sha256: compute_outbound_send_payload_sha256(preview),
        effect_id: effect_id.clone(),
    };
    run_db(db, move |db| db.claim_outbound_send_approval(&claim_input))
        .await
        .map_err(|err| OutboundFailure::db(OutboundOutcome::NotSent, err))?;
    let failed = |reason_code: &str, reason: &str, nothing_was_sent: bool| FailedOutboundSend {
        approval_id: approval_id.clone(),
        connector_id: rec.id.clone(),
        reason_code: reason_code.to_string(),
        reason: reason.to_string(),
        nothing_was_sent,
        request_again: false,
    };

    match connector_gate_block(db, host_mode).await {
        Ok(None) => {}
        blocked => {
            void_outbound_send(db, failed(GATE_CLOSED, GATE_CLOSED, true)).await;
            return Err(match blocked {
                Err(err) => OutboundFailure::db(OutboundOutcome::NotSent, err),
                Ok(gate) => {
                    let (code, message) = gate.unwrap_or(("host_boot_hold", "Host is on hold"));
                    OutboundFailure::not_sent(StatusCode::CONFLICT, code, message)
                }
            });
        }
    }

    if let Err(failure) = outbound_delivery::request_once(&rec.kind, &spec, &secrets, egress).await
    {
        let message = af_redact::redact_sensitive_text(&failure.message);
        let unsent = failure.nothing_was_sent;
        void_outbound_send(db, failed(&failure.reason_code, &message, unsent)).await;
        return Err(OutboundFailure {
            outcome: if unsent {
                OutboundOutcome::NotSent
            } else {
                OutboundOutcome::Uncertain
            },
            cause: OutboundFailureCause::Http(ConnectorHttpFailure {
                status: failure.status,
                code: failure.code,
                message,
            }),
        });
    }

    let delivered_at = millis_to_iso_utc(now_millis());
    let marks = (approval_id, rec.id.clone(), effect_id, delivered_at);
    run_db(db, move |db| {
        db.finalize_outbound_send_success(&marks.0, &marks.1, &marks.2, &marks.3)
    })
    .await
    .map_err(|err| OutboundFailure::db(OutboundOutcome::Sent, err))
}

pub(crate) async fn send_approved_work_message(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    data_dir: &Path,
    request: &WorkRequest,
) -> WorkSendOutcome {
    let failure = match try_work_message(db, state, data_dir, request).await {
        Ok(()) => return WorkSendOutcome::Sent,
        Err(failure) => failure,
    };
    match failure.outcome {
        OutboundOutcome::Sent => WorkSendOutcome::Sent,
        OutboundOutcome::Uncertain => WorkSendOutcome::Unknown,
        OutboundOutcome::NotSent => WorkSendOutcome::NotSent {
            reason: failure.reason(),
        },
    }
}

async fn try_work_message(
    db: &Arc<DeskDb>,
    state: &Arc<Batch3State>,
    data_dir: &Path,
    request: &WorkRequest,
) -> Result<(), OutboundFailure> {
    let content = &request.content;
    let Some(approved_epoch) = request.approved_epoch else {
        return Err(OutboundFailure::not_sent(
            StatusCode::CONFLICT,
            "approval_not_approved",
            "This send has no owner approval",
        ));
    };
    let host_mode = || state.current_host_mode();
    let refused = |err| OutboundFailure::db(OutboundOutcome::NotSent, err);
    if let Some((code, message)) = connector_gate_block(db, &host_mode)
        .await
        .map_err(refused)?
    {
        return Err(OutboundFailure::not_sent(
            StatusCode::CONFLICT,
            code,
            message,
        ));
    }
    let text = |key: &str| content[key].as_str().unwrap_or_default().to_string();
    let (connector_id, bot_id) = (text("connectorId"), text("botId"));
    let run_id = request.id.clone();
    let lookup = connector_id.clone();
    let rec = run_db(db, move |db| {
        if db.is_personal_connector(&lookup)? {
            return Err(DbError::Conflict {
                code: "personal_action_approval_required",
                message: "Personal connectors use their own approval path".to_string(),
            });
        }
        db.get_connector_runtime_record(&lookup)?
            .ok_or_else(|| DbError::NotFound {
                code: "connector_not_found",
                message: "Connector not found".to_string(),
            })
    })
    .await
    .map_err(refused)?;
    let preview = parse_preview_input(
        &json!({
            "kind": content["kind"],
            "recipientsOrTarget": content["recipients"],
            "subject": content["subject"],
            "bodyPreview": content["body"],
            "threadId": content["threadId"],
        }),
        &rec.id,
        &rec.kind,
        &text("accountLabel"),
    )
    .map_err(|message| {
        OutboundFailure::not_sent(StatusCode::BAD_REQUEST, "invalid_send_preview", message)
    })?;
    let input = CreateOutboundSendApprovalInput {
        bot_id: bot_id.clone(),
        run_id: run_id.clone(),
        action_id: None,
        action_class: "send".to_string(),
        preview: preview.clone(),
        ttl_ms: None,
    };
    let (approval, _) = run_db(db, move |db| db.create_outbound_send_approval(&input))
        .await
        .map_err(refused)?;
    let approval_id = approval.approval_id.clone();
    let owner_choice = (approval.bot_id.clone(), approval.approval_id.clone());
    let approved = run_db(db, move |db| {
        db.approve_bot_approval_only(&owner_choice.0, &owner_choice.1, "owner")
    })
    .await
    .map_err(refused);
    let egress = HostEgress { state, data_dir };
    let delivered = match approved {
        Ok(_) => {
            deliver_outbound_send(
                db,
                &egress,
                &host_mode,
                &rec,
                &preview,
                OutboundClaim {
                    approval_id: approval.approval_id,
                    bot_id: approval.bot_id,
                    run_id,
                    policy_epoch: approval.policy_epoch,
                    estop_epoch: Some(approved_epoch),
                },
            )
            .await
        }
        Err(failure) => Err(failure),
    };
    if delivered.is_err() {
        let _ = run_db(db, move |db| {
            db.withdraw_unsent_outbound_approval(&approval_id)
        })
        .await;
    }
    delivered
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Stdio;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;
    use tokio::process::Command;

    #[test]
    fn a_work_send_shape_names_exactly_what_the_request_carries() {
        let secrets = serde_json::Map::from_iter(
            ["botToken", "accessToken", "phoneNumberId"]
                .map(|key| (key.to_string(), json!("synthetic"))),
        );
        let request = |kind: &str, recipients: &[&str], subject: &str, thread: &str| {
            let rec = ConnectorRuntimeRecord {
                id: "team".to_string(),
                kind: kind.to_string(),
                label: "team".to_string(),
                transport_mode: String::new(),
                state: String::new(),
                vault_ref: None,
                config_nonsecret: json!({}),
                cursor: json!({}),
                allowlist: json!([]),
                bound_bot_count: 0,
                last_inbound_at: None,
                last_outbound_at: None,
                last_error: None,
                created_at: String::new(),
                updated_at: String::new(),
            };
            let preview = OutboundSendPreviewData {
                connector_id: "team".to_string(),
                kind: kind.to_string(),
                account_label: "team".to_string(),
                recipients_or_target: recipients.iter().map(ToString::to_string).collect(),
                subject: Some(subject.to_string()),
                body_preview: "body".to_string(),
                attachment_count: 0,
                attachment_sha256s: Vec::new(),
                thread_id: Some(thread.to_string()),
            };
            let spec = build_outbound_send_spec(&rec, &secrets, &preview).expect(kind);
            (spec.url, spec.body)
        };
        for kind in [
            "slack", "telegram", "discord", "whatsapp", "gmail", "x", "linkedin",
        ] {
            let shape = work_send_shape(kind).expect(kind);
            let base = request(kind, &["a"], "s", "t");
            assert_eq!(
                base != request(kind, &["b"], "s", "t"),
                shape.recipients > 0,
                "{kind} recipient"
            );
            assert_eq!(
                base != request(kind, &["a", "b"], "s", "t"),
                shape.recipients > 1,
                "{kind} recipients"
            );
            assert_eq!(
                base != request(kind, &["a"], "other", "t"),
                shape.subject,
                "{kind} subject"
            );
            assert_eq!(
                base != request(kind, &["a"], "s", "other"),
                shape.thread,
                "{kind} thread"
            );
        }
        for kind in ["threads", "imap_smtp"] {
            assert!(work_send_shape(kind).is_none(), "{kind}");
        }
        for kind in af_desk_db::EXTERNAL_CONNECTOR_KINDS {
            let rec = ConnectorRuntimeRecord {
                id: "cap".to_string(),
                kind: kind.to_string(),
                label: "cap".to_string(),
                transport_mode: String::new(),
                state: String::new(),
                vault_ref: None,
                config_nonsecret: json!({}),
                cursor: json!({}),
                allowlist: json!([]),
                bound_bot_count: 0,
                last_inbound_at: None,
                last_outbound_at: None,
                last_error: None,
                created_at: String::new(),
                updated_at: String::new(),
            };
            let preview = OutboundSendPreviewData {
                connector_id: "cap".to_string(),
                kind: kind.to_string(),
                account_label: "cap".to_string(),
                recipients_or_target: vec!["target".to_string()],
                subject: Some("subject".to_string()),
                body_preview: "body".to_string(),
                attachment_count: 0,
                attachment_sha256s: Vec::new(),
                thread_id: None,
            };
            assert_eq!(
                supports_outbound_send(kind),
                build_outbound_send_spec(&rec, &secrets, &preview).is_ok(),
                "{kind} supports_outbound_send"
            );
        }
    }

    #[test]
    fn safe_curl_args_omit_proto_redir_and_enforce_proto_and_no_redirects() {
        let prod_args = build_safe_curl_args(false, "api.example.com:443:93.184.216.34:443");
        assert!(
            !prod_args
                .iter()
                .any(|a| a == "--proto-redir" || a == "-L" || a == "--location"),
            "prod_args={prod_args:?}"
        );
        assert!(prod_args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(prod_args.windows(2).any(|w| w == ["--max-redirs", "0"]));

        let test_args = build_safe_curl_args(true, "slack.test:80:127.0.0.1:9999");
        assert!(
            !test_args
                .iter()
                .any(|a| a == "--proto-redir" || a == "-L" || a == "--location"),
            "test_args={test_args:?}"
        );
        assert!(
            test_args
                .windows(2)
                .any(|w| w == ["--proto", "=http,https"])
        );
        assert!(test_args.windows(2).any(|w| w == ["--max-redirs", "0"]));
    }

    #[tokio::test]
    async fn host_curl_accepts_safe_args_and_never_follows_redirects() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().expect("addr");
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let mut buf = [0u8; 2048];
                let n = stream.read(&mut buf).await.unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]);
                let resp = if req.contains("GET /redir") {
                    "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:1/forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                } else {
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}"
                };
                let _ = stream.write_all(resp.as_bytes()).await;
            }
        });

        let connect_to = format!("curl-check.test:80:127.0.0.1:{}", addr.port());
        for (path, expected_code) in [("/ok", "200"), ("/redir", "302")] {
            let mut child = Command::new("curl")
                .args(build_safe_curl_args(true, &connect_to))
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn host curl");
            if let Some(mut stdin) = child.stdin.take() {
                let cfg = format!("url = \"http://curl-check.test{path}\"\nrequest = \"GET\"\n");
                stdin.write_all(cfg.as_bytes()).await.expect("write config");
                drop(stdin);
            }
            let out = child.wait_with_output().await.expect("curl output");
            assert!(
                out.status.success(),
                "host curl failed for {path}: status={:?} stderr={}",
                out.status,
                String::from_utf8_lossy(&out.stderr)
            );
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert_eq!(
                stdout.lines().last(),
                Some(expected_code),
                "stdout={stdout:?}"
            );
        }

        let _ = server.await;
    }
}
