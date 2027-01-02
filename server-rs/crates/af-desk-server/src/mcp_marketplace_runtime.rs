use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::process::Stdio;
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::{new_uuid, sha256_lower_hex};
use af_redact::{redact_sensitive_text, redact_sensitive_text_untruncated};
use af_vault::{Zeroize, Zeroizing};
use http::header::{ACCEPT, CONTENT_TYPE, HOST};
use http::{Method, Request};
use http_body_util::{BodyExt, Full, Limited};
use hyper::client::conn::http1;
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use subtle::ConstantTimeEq;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::TcpStream;
use tokio::process::Command;
pub use tokio::time::timeout;
use url::{Host, Url};

use crate::direct_api::sse_mcp::{SseMcpClient, SseMcpError};
use crate::providers::McpSseSupport;
use crate::vault::{CompareReplaceOutcome, PersistenceMode, ServerVault, VaultWarning};

const INTENT_TTL_SECS: u64 = 15 * 60;
const MAX_PENDING_INTENTS: usize = 128;
const MCP_PROBE_TIMEOUT: Duration = Duration::from_secs(10);
const MCP_STDIO_MAX_LINE_BYTES: usize = 1024 * 1024;
const MCP_STDIO_MAX_SKIP_LINES: usize = 64;
const MCP_STDERR_TAIL_BYTES: usize = 4096;
const MCP_STDERR_DRAIN_TIMEOUT: Duration = Duration::from_millis(500);
const MCP_PROCESS_REAP_GRACE: Duration = Duration::from_millis(300);
const MCP_HTTPS_MAX_TIME_SECS: u64 = 15;
const MCP_MAX_TOOL_PAGES: usize = 5;
const MCP_MAX_TOOLS: usize = 256;
pub const UNSHIP_TRIGGER: &str = "Remove Class B mcp_schema_compat pass-through in mcp_marketplace_runtime.rs once all upstream MCP servers emit provider-compatible schemas natively (ADR-0002 §2.3). Keep Class A remote HTTP MCP OAuth Vault storage and atomic refresh permanently. Behavior after Class B removal must equal AFDESK_B_OFF=1.";
const MCP_PROTOCOL_VERSION: &str = "2025-03-26";
pub const MCP_OAUTH_VAULT_REF_KEY: &str = "oauthToken";
const MCP_OAUTH_TARGET: &str = "oauth";
const MCP_OAUTH_REFRESH_SKEW_MS: u64 = 60_000;
const MCP_OAUTH_TIMEOUT: Duration = Duration::from_secs(10);
const MCP_OAUTH_MAX_RESPONSE_BYTES: usize = 64 * 1024;
const EPOCH_SECONDS_UPPER_BOUND: u64 = 10_000_000_000;
type RouteErr = (u16, &'static str, String);

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct McpOAuthTokenBundle {
    pub access_token: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refresh_token: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_endpoint: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_secret: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_type: Option<String>,
    #[serde(default)]
    pub needs_reauth: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_refresh_error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_refreshed_at: Option<u64>,
}

impl std::fmt::Debug for McpOAuthTokenBundle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("McpOAuthTokenBundle")
            .field("access_token", &"[REDACTED]")
            .field(
                "refresh_token",
                &self.refresh_token.as_ref().map(|_| "[REDACTED]"),
            )
            .field("expires_at", &self.expires_at)
            .field(
                "token_endpoint",
                &self
                    .token_endpoint
                    .as_deref()
                    .map(sanitized_endpoint_for_display),
            )
            .field("client_id", &self.client_id)
            .field(
                "client_secret",
                &self.client_secret.as_ref().map(|_| "[REDACTED]"),
            )
            .field("scope", &self.scope)
            .field("token_type", &self.token_type)
            .field("needs_reauth", &self.needs_reauth)
            .field("last_refresh_error_code", &self.last_refresh_error_code)
            .field("last_refreshed_at", &self.last_refreshed_at)
            .finish()
    }
}

impl Drop for McpOAuthTokenBundle {
    fn drop(&mut self) {
        self.access_token.zeroize();
        if let Some(ref mut rt) = self.refresh_token {
            rt.zeroize();
        }
        if let Some(ref mut cs) = self.client_secret {
            cs.zeroize();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpOAuthError {
    NotConfigured,
    ReauthRequired,
    InvalidTokenEndpoint(String),
    InvalidPayload(String),
    TransportMismatch,
    RefreshFailed,
    VaultKeyChanged,
    VaultUnavailable,
}

impl McpOAuthError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotConfigured => "mcp_oauth_not_configured",
            Self::ReauthRequired => "mcp_oauth_reauth_required",
            Self::InvalidTokenEndpoint(_) => "mcp_oauth_invalid_token_endpoint",
            Self::InvalidPayload(_) => "mcp_oauth_invalid_payload",
            Self::TransportMismatch => "mcp_oauth_transport_mismatch",
            Self::RefreshFailed => "mcp_oauth_refresh_failed",
            Self::VaultKeyChanged => "mcp_oauth_key_changed",
            Self::VaultUnavailable => "mcp_oauth_vault_unavailable",
        }
    }

    pub fn http_status(&self) -> u16 {
        match self {
            Self::NotConfigured => 404,
            Self::ReauthRequired | Self::VaultKeyChanged => 409,
            Self::InvalidTokenEndpoint(_) | Self::InvalidPayload(_) | Self::TransportMismatch => {
                400
            }
            Self::RefreshFailed => 502,
            Self::VaultUnavailable => 500,
        }
    }

    pub fn safe_message(&self) -> &str {
        match self {
            Self::NotConfigured => "Remote MCP install has no OAuth credentials configured",
            Self::ReauthRequired => "OAuth re-authentication required for remote MCP server",
            Self::InvalidTokenEndpoint(msg) | Self::InvalidPayload(msg) => msg.as_str(),
            Self::TransportMismatch => "OAuth credentials are only supported for HTTP MCP servers",
            Self::RefreshFailed => "OAuth token refresh failed",
            Self::VaultKeyChanged => {
                "OAuth credentials changed during refresh; retry with latest configuration"
            }
            Self::VaultUnavailable => "Server secret vault unavailable for OAuth credentials",
        }
    }

    pub fn into_route_err(self) -> RouteErr {
        let status = self.http_status();
        let code = self.code();
        let message = self.safe_message().to_string();
        (status, code, message)
    }
}

#[derive(Default)]
struct McpOAuthRefreshLocks {
    locks: Mutex<HashMap<String, Weak<tokio::sync::Mutex<()>>>>,
}

impl McpOAuthRefreshLocks {
    fn lock_for(&self, key: String) -> Arc<tokio::sync::Mutex<()>> {
        let mut guard = self.locks.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, weak| weak.strong_count() > 0);
        if let Some(existing) = guard.get(&key).and_then(Weak::upgrade) {
            return existing;
        }
        let created = Arc::new(tokio::sync::Mutex::new(()));
        guard.insert(key, Arc::downgrade(&created));
        created
    }
}

fn global_oauth_refresh_locks() -> &'static McpOAuthRefreshLocks {
    static LOCKS: OnceLock<McpOAuthRefreshLocks> = OnceLock::new();
    LOCKS.get_or_init(McpOAuthRefreshLocks::default)
}

fn oauth_lock_key(vault: &ServerVault, vault_key: &str) -> String {
    match vault.vault_path() {
        Some(path) => format!("file:{}:{vault_key}", path.to_string_lossy()),
        None => format!("mem:{:x}:{vault_key}", vault as *const ServerVault as usize),
    }
}

fn is_reserved_oauth_ref_key(name: &str) -> bool {
    name == MCP_OAUTH_VAULT_REF_KEY
}

fn sanitized_endpoint_for_display(raw: &str) -> String {
    match Url::parse(raw) {
        Ok(mut url) => {
            url.set_query(None);
            url.set_fragment(None);
            let _ = url.set_username("");
            let _ = url.set_password(None);
            url.to_string()
        }
        Err(_) => String::new(),
    }
}

fn is_valid_oauth_token_type(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 32
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

fn clean_optional_oauth_string(
    obj: &Map<String, Value>,
    camel: &str,
    snake: &str,
    field_label: &str,
) -> Result<Option<String>, McpOAuthError> {
    let raw = obj.get(camel).or_else(|| obj.get(snake));
    match raw {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                return Ok(None);
            }
            if has_crlf_or_nul(trimmed) || trimmed.bytes().any(|b| b.is_ascii_control()) {
                return Err(McpOAuthError::InvalidPayload(format!(
                    "OAuth field '{field_label}' contains forbidden control characters"
                )));
            }
            Ok(Some(trimmed.to_string()))
        }
        Some(_) => Err(McpOAuthError::InvalidPayload(format!(
            "OAuth field '{field_label}' must be a string"
        ))),
    }
}

pub fn validate_oauth_token_endpoint_with_policy(
    raw: &str,
    allow_loopback: bool,
) -> Result<Url, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || has_crlf_or_nul(trimmed)
        || trimmed.bytes().any(|b| b.is_ascii_control())
    {
        return Err("Invalid OAuth token endpoint URL".to_string());
    }
    if text_has_secret_span(trimmed) {
        return Err("OAuth token endpoint URL must not embed secrets".to_string());
    }
    let url = validate_mcp_http_url_with_policy(trimmed, allow_loopback)
        .map_err(|msg| msg.replace("MCP", "OAuth token"))?;
    if url.fragment().is_some() {
        return Err("OAuth token endpoint URL must not include a fragment".to_string());
    }
    Ok(url)
}

fn validate_oauth_token_endpoint(raw: &str) -> Result<Url, String> {
    validate_oauth_token_endpoint_with_policy(raw, allow_loopback_http_policy())
}

fn parse_u64_or_numeric_string(val: &Value) -> Option<u64> {
    match val {
        Value::Number(n) => n.as_u64(),
        Value::String(s) => {
            let trimmed = s.trim();
            if trimmed.is_empty() || !trimmed.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            trimmed.parse::<u64>().ok()
        }
        _ => None,
    }
}

fn normalize_expires_at_epoch_ms(raw: u64) -> u64 {
    if raw < EPOCH_SECONDS_UPPER_BOUND {
        raw.saturating_mul(1000)
    } else {
        raw
    }
}

fn rfc6749_basic_auth_header(client_id: &str, client_secret: &str) -> Zeroizing<String> {
    let encoded_id = url::form_urlencoded::byte_serialize(client_id.as_bytes()).collect::<String>();
    let encoded_secret =
        url::form_urlencoded::byte_serialize(client_secret.as_bytes()).collect::<String>();
    let creds = Zeroizing::new(format!("{encoded_id}:{encoded_secret}"));
    Zeroizing::new(format!(
        "Basic {}",
        af_redact::encode_base64(creds.as_bytes())
    ))
}

pub fn parse_mcp_oauth_bundle(raw: &Value, now: u64) -> Result<McpOAuthTokenBundle, McpOAuthError> {
    let Some(obj) = raw.as_object() else {
        return Err(McpOAuthError::InvalidPayload(
            "OAuth credentials must be a JSON object".to_string(),
        ));
    };
    let access_token =
        clean_optional_oauth_string(obj, "accessToken", "access_token", "accessToken")?
            .ok_or_else(|| {
                McpOAuthError::InvalidPayload("OAuth accessToken is required".to_string())
            })?;
    let refresh_token =
        clean_optional_oauth_string(obj, "refreshToken", "refresh_token", "refreshToken")?;
    let client_id = clean_optional_oauth_string(obj, "clientId", "client_id", "clientId")?;
    let client_secret =
        clean_optional_oauth_string(obj, "clientSecret", "client_secret", "clientSecret")?;
    let scope = clean_optional_oauth_string(obj, "scope", "scope", "scope")?;
    let token_type_raw = clean_optional_oauth_string(obj, "tokenType", "token_type", "tokenType")?;
    let token_type = match token_type_raw {
        Some(t) => {
            if !is_valid_oauth_token_type(&t) {
                return Err(McpOAuthError::InvalidPayload(
                    "OAuth tokenType is invalid".to_string(),
                ));
            }
            Some(t)
        }
        None => Some("Bearer".to_string()),
    };
    let token_endpoint =
        clean_optional_oauth_string(obj, "tokenEndpoint", "token_endpoint", "tokenEndpoint")?;
    if let Some(ref ep) = token_endpoint {
        validate_oauth_token_endpoint(ep).map_err(McpOAuthError::InvalidTokenEndpoint)?;
    }
    let expires_at = match obj.get("expiresAt").or_else(|| obj.get("expires_at")) {
        Some(Value::Null) | None => match obj.get("expiresIn").or_else(|| obj.get("expires_in")) {
            Some(Value::Null) | None => None,
            Some(val) => {
                let secs = parse_u64_or_numeric_string(val).ok_or_else(|| {
                    McpOAuthError::InvalidPayload(
                        "OAuth expiresIn must be a non-negative integer or numeric string"
                            .to_string(),
                    )
                })?;
                Some(now.saturating_add(secs.saturating_mul(1000)))
            }
        },
        Some(val) => {
            let raw_exp = parse_u64_or_numeric_string(val).ok_or_else(|| {
                McpOAuthError::InvalidPayload(
                    "OAuth expiresAt must be a positive integer or numeric string".to_string(),
                )
            })?;
            Some(normalize_expires_at_epoch_ms(raw_exp))
        }
    };
    Ok(McpOAuthTokenBundle {
        access_token,
        refresh_token,
        expires_at,
        token_endpoint,
        client_id,
        client_secret,
        scope,
        token_type,
        needs_reauth: false,
        last_refresh_error_code: None,
        last_refreshed_at: None,
    })
}

pub fn oauth_metadata_from_bundle(bundle: &McpOAuthTokenBundle, now: u64) -> Value {
    let auth_status = if bundle.needs_reauth {
        "needs_reauth"
    } else if let Some(exp) = bundle.expires_at {
        if exp <= now {
            "expired"
        } else if exp <= now.saturating_add(MCP_OAUTH_REFRESH_SKEW_MS) {
            "expiring"
        } else {
            "connected"
        }
    } else {
        "connected"
    };
    let mut obj = Map::new();
    obj.insert(
        "authStatus".to_string(),
        Value::String(auth_status.to_string()),
    );
    obj.insert(
        "hasRefreshToken".to_string(),
        Value::Bool(bundle.refresh_token.is_some()),
    );
    match bundle.expires_at {
        Some(exp) => {
            obj.insert("expiresAt".to_string(), Value::Number(exp.into()));
        }
        None => {
            obj.insert("expiresAt".to_string(), Value::Null);
        }
    }
    obj.insert(
        "tokenType".to_string(),
        Value::String(
            bundle
                .token_type
                .clone()
                .unwrap_or_else(|| "Bearer".to_string()),
        ),
    );
    if let Some(ref scope) = bundle.scope {
        obj.insert("scope".to_string(), Value::String(scope.clone()));
    }
    if let Some(ref client_id) = bundle.client_id {
        obj.insert("clientId".to_string(), Value::String(client_id.clone()));
    }
    if let Some(ref endpoint) = bundle.token_endpoint {
        obj.insert(
            "tokenEndpoint".to_string(),
            Value::String(sanitized_endpoint_for_display(endpoint)),
        );
    }
    if let Some(ts) = bundle.last_refreshed_at {
        obj.insert("lastRefreshedAt".to_string(), Value::Number(ts.into()));
    }
    if let Some(ref code) = bundle.last_refresh_error_code {
        obj.insert(
            "lastRefreshErrorCode".to_string(),
            Value::String(code.clone()),
        );
    }
    Value::Object(obj)
}

pub fn store_mcp_oauth_bundle_in_vault(
    install_id: &str,
    bundle: &McpOAuthTokenBundle,
    mode: PersistenceMode,
    vault: Option<&ServerVault>,
) -> Result<(String, Option<VaultWarning>), RouteErr> {
    if !is_valid_mcp_id(install_id) {
        return Err((
            400,
            "invalid_install_id",
            "installId must match ^[a-z0-9][a-z0-9-]{1,62}$".to_string(),
        ));
    }
    let Some(vault) = vault else {
        return Err(McpOAuthError::VaultUnavailable.into_route_err());
    };
    let nonce_full = new_uuid().replace('-', "");
    let nonce = &nonce_full[..MCP_VAULT_NONCE_HEX_LEN];
    let vault_key =
        mcp_vault_secret_key(install_id, MCP_OAUTH_TARGET, nonce, MCP_OAUTH_VAULT_REF_KEY);
    if vault_key.len() > MCP_VAULT_MAX_KEY_LEN {
        return Err((
            500,
            "vault_key_collision",
            "Failed to allocate vault key for MCP OAuth credentials".to_string(),
        ));
    }
    let serialized = Zeroizing::new(serde_json::to_string(bundle).map_err(|_| {
        (
            500,
            "vault_write_failed",
            "Failed to serialize OAuth credentials".to_string(),
        )
    })?);
    let outcome = match vault.set_secret(&vault_key, &serialized, mode) {
        Ok(outcome) => outcome,
        Err(e) => {
            let _ = vault.delete_secret(&vault_key);
            return Err((500, "vault_write_failed", e.to_string()));
        }
    };
    Ok((vault_key, outcome.warning))
}

fn resolve_oauth_vault_key(install: &Value) -> Option<String> {
    let transport = install
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("");
    if transport == "stdio" {
        return None;
    }
    let install_id = install
        .get("installId")
        .and_then(Value::as_str)
        .filter(|s| is_valid_mcp_id(s))?;
    let vref = install
        .get("vaultRefs")
        .and_then(Value::as_object)?
        .get(MCP_OAUTH_VAULT_REF_KEY)?
        .as_str()?;
    let secret_key = vref.strip_prefix("vault:")?;
    let expected_prefix = format!("mcp.{install_id}.{MCP_OAUTH_TARGET}.");
    let expected_field_hash = mcp_vault_field_hash(MCP_OAUTH_VAULT_REF_KEY);
    let (nonce, suffix) = secret_key.strip_prefix(&expected_prefix)?.split_once('.')?;
    if !is_valid_mcp_vault_nonce(nonce) || suffix != expected_field_hash {
        return None;
    }
    Some(secret_key.to_string())
}

fn has_oauth_vault_ref(install: &Value) -> bool {
    install
        .get("vaultRefs")
        .and_then(Value::as_object)
        .is_some_and(|refs| refs.contains_key(MCP_OAUTH_VAULT_REF_KEY))
}

fn load_oauth_bundle_from_vault(
    vault: &ServerVault,
    vault_key: &str,
) -> Option<McpOAuthTokenBundle> {
    let raw = vault.get_secret(vault_key)?;
    let parsed: McpOAuthTokenBundle = serde_json::from_str(raw.as_str()).ok()?;
    if parsed.access_token.trim().is_empty() || has_crlf_or_nul(&parsed.access_token) {
        return None;
    }
    Some(parsed)
}

enum PersistOAuthOutcome {
    Saved,
    KeptInMemoryOnDiskError,
    SkippedKeyChangedOrDeleted,
}

fn persist_oauth_bundle_if_current(
    vault: &ServerVault,
    vault_key: &str,
    expected_raw: &str,
    install_id: &str,
    bundle: &McpOAuthTokenBundle,
) -> Result<PersistOAuthOutcome, McpOAuthError> {
    let serialized =
        Zeroizing::new(serde_json::to_string(bundle).map_err(|_| McpOAuthError::VaultUnavailable)?);
    match vault
        .compare_and_replace_with_memory_fallback(vault_key, expected_raw, &serialized)
        .map_err(|_| McpOAuthError::VaultUnavailable)?
    {
        CompareReplaceOutcome::UpdatedPersisted(_) | CompareReplaceOutcome::UpdatedMemory(_) => {
            Ok(PersistOAuthOutcome::Saved)
        }
        CompareReplaceOutcome::UpdatedMemoryFallback(_) => {
            eprintln!(
                "warning: MCP OAuth vault disk persistence failed for '{install_id}'; kept updated state in memory"
            );
            Ok(PersistOAuthOutcome::KeptInMemoryOnDiskError)
        }
        CompareReplaceOutcome::ConflictOrMissing => {
            Ok(PersistOAuthOutcome::SkippedKeyChangedOrDeleted)
        }
    }
}

fn format_oauth_auth_header(bundle: &McpOAuthTokenBundle) -> String {
    let scheme = bundle
        .token_type
        .as_deref()
        .filter(|s| is_valid_oauth_token_type(s))
        .unwrap_or("Bearer");
    format!("{scheme} {}", bundle.access_token)
}

fn bundle_needs_proactive_refresh(bundle: &McpOAuthTokenBundle, now: u64) -> bool {
    bundle
        .expires_at
        .is_some_and(|exp| exp <= now.saturating_add(MCP_OAUTH_REFRESH_SKEW_MS))
}

pub fn enrich_install_with_oauth_metadata(install: &mut Value, vault: Option<&ServerVault>) {
    if !has_oauth_vault_ref(install) {
        return;
    }
    let meta = resolve_oauth_vault_key(install)
        .and_then(|key| vault.and_then(|v| load_oauth_bundle_from_vault(v, &key)))
        .map(|bundle| oauth_metadata_from_bundle(&bundle, now_ms()))
        .unwrap_or_else(|| {
            json!({
                "authStatus": "needs_reauth",
                "hasRefreshToken": false,
                "expiresAt": Value::Null,
                "lastRefreshErrorCode": "mcp_oauth_reauth_required",
            })
        });
    if let Some(obj) = install.as_object_mut() {
        obj.insert("oauth".to_string(), meta);
    }
}

pub fn enrich_install_view(install: &mut Value, vault: Option<&ServerVault>) {
    enrich_install_with_oauth_metadata(install, vault);
    add_blocked_providers(install, crate::mcp_schema_compat::is_class_b_off());
}

pub fn add_blocked_providers(install: &mut Value, class_b_off: bool) {
    let transport = install.get("transport").and_then(Value::as_str);
    if transport.and_then(canonical_mcp_transport) != Some("sse") {
        return;
    }
    let blocked: Vec<Value> = crate::providers::SupportedProvider::ALL
        .into_iter()
        .filter(|provider| {
            install_targets_provider(install, ExternalMcpTarget::Installed(*provider))
        })
        .filter_map(|provider| {
            let (code, reason) = sse_block_reason(provider, class_b_off)?;
            Some(json!({ "provider": provider.id(), "code": code, "reason": reason }))
        })
        .collect();
    if let Some(fields) = install.as_object_mut()
        && !blocked.is_empty()
    {
        fields.insert("blockedProviders".to_string(), Value::Array(blocked));
    }
}

fn sse_block_reason(
    provider: crate::providers::SupportedProvider,
    class_b_off: bool,
) -> Option<(&'static str, &'static str)> {
    let support = provider.descriptor().capabilities.mcp_sse;
    if support.attaches_installs(class_b_off) {
        return None;
    }
    Some(if support == McpSseSupport::ServerRelay {
        ("sse_relay_off", "The server's SSE relay is turned off")
    } else {
        (
            "sse_unsupported",
            "This provider cannot use SSE MCP servers yet",
        )
    })
}

fn build_oauth_refresh_request(
    bundle: &McpOAuthTokenBundle,
    refresh_token: &str,
) -> (Zeroizing<String>, Option<Zeroizing<String>>) {
    let mut ser = url::form_urlencoded::Serializer::new(String::new());
    ser.append_pair("grant_type", "refresh_token");
    ser.append_pair("refresh_token", refresh_token);
    let basic_auth = match (bundle.client_id.as_deref(), bundle.client_secret.as_deref()) {
        (Some(cid), Some(csec)) => Some(rfc6749_basic_auth_header(cid, csec)),
        (Some(cid), None) => {
            ser.append_pair("client_id", cid);
            None
        }
        (None, Some(csec)) => {
            ser.append_pair("client_secret", csec);
            None
        }
        (None, None) => None,
    };
    if let Some(ref scope) = bundle.scope {
        ser.append_pair("scope", scope);
    }
    (Zeroizing::new(ser.finish()), basic_auth)
}

async fn post_oauth_form_loopback(
    url: &Url,
    form_body: &str,
    basic_auth: Option<&str>,
) -> Result<(u16, Vec<u8>), String> {
    let host = url.host_str().ok_or("URL missing host")?;
    let port = url.port_or_known_default().ok_or("URL missing port")?;
    let addr = format!("{host}:{port}");
    let stream = TcpStream::connect(&addr)
        .await
        .map_err(|_| "OAuth token endpoint connection failed".to_string())?;
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|_| "OAuth token endpoint handshake failed".to_string())?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let path_and_query = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let mut builder = Request::builder()
        .method(Method::POST)
        .uri(path_and_query)
        .header(HOST, format!("{host}:{port}"))
        .header(CONTENT_TYPE, "application/x-www-form-urlencoded")
        .header(ACCEPT, "application/json");
    if let Some(auth_val) = basic_auth {
        builder = builder.header(http::header::AUTHORIZATION, auth_val);
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(form_body.as_bytes().to_vec())))
        .map_err(|_| "Invalid OAuth refresh request".to_string())?;
    let resp = sender
        .send_request(req)
        .await
        .map_err(|_| "OAuth refresh request failed".to_string())?;
    let status = resp.status().as_u16();
    let bytes = Limited::new(resp.into_body(), MCP_OAUTH_MAX_RESPONSE_BYTES)
        .collect()
        .await
        .map_err(|_| "OAuth response exceeded size limit".to_string())?
        .to_bytes();
    Ok((status, bytes.to_vec()))
}

async fn post_oauth_refresh_form(
    url: &Url,
    form_body: &str,
    basic_auth: Option<&str>,
) -> Result<(u16, Vec<u8>), McpOAuthError> {
    let fut = async {
        match url.scheme() {
            "http" => {
                if !allow_loopback_http_policy() {
                    return Err(McpOAuthError::InvalidTokenEndpoint(
                        "OAuth token endpoint must use https://".to_string(),
                    ));
                }
                post_oauth_form_loopback(url, form_body, basic_auth)
                    .await
                    .map_err(|_| McpOAuthError::RefreshFailed)
            }
            "https" => {
                let mut headers = vec![
                    (
                        "Content-Type".to_string(),
                        "application/x-www-form-urlencoded".to_string(),
                    ),
                    ("Accept".to_string(), "application/json".to_string()),
                ];
                if let Some(auth_val) = basic_auth {
                    headers.push(("Authorization".to_string(), auth_val.to_string()));
                }
                exec_hardened_https_curl_raw(
                    url,
                    "POST",
                    &headers,
                    Some(form_body),
                    None,
                    MCP_OAUTH_MAX_RESPONSE_BYTES,
                )
                .await
                .map_err(|_| McpOAuthError::RefreshFailed)
            }
            _ => Err(McpOAuthError::InvalidTokenEndpoint(
                "OAuth token endpoint must use https://".to_string(),
            )),
        }
    };
    timeout(MCP_OAUTH_TIMEOUT, fut)
        .await
        .map_err(|_| McpOAuthError::RefreshFailed)?
}

fn extract_oauth_error_field(body: &[u8]) -> Option<String> {
    let parsed: Value = serde_json::from_slice(body).ok()?;
    parsed
        .get("error")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn is_reauth_oauth_error_code(code: &str) -> bool {
    matches!(
        code,
        "invalid_grant" | "invalid_client" | "unauthorized_client"
    )
}

fn is_oauth_reauth_status_or_error(status: u16, body: &[u8]) -> bool {
    if matches!(status, 400 | 401) {
        return true;
    }
    extract_oauth_error_field(body).is_some_and(|err| is_reauth_oauth_error_code(&err))
}

fn apply_oauth_refresh_response(
    prev: &McpOAuthTokenBundle,
    body: &[u8],
    now: u64,
) -> Result<McpOAuthTokenBundle, McpOAuthError> {
    let parsed: Value = serde_json::from_slice(body).map_err(|_| McpOAuthError::RefreshFailed)?;
    let Some(obj) = parsed.as_object() else {
        return Err(McpOAuthError::RefreshFailed);
    };
    let Some(new_access) = obj
        .get("access_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && !has_crlf_or_nul(s) && !s.bytes().any(|b| b.is_ascii_control())
        })
    else {
        return Err(McpOAuthError::RefreshFailed);
    };
    let rotated_refresh = obj
        .get("refresh_token")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && !has_crlf_or_nul(s) && !s.bytes().any(|b| b.is_ascii_control())
        })
        .map(ToString::to_string)
        .or_else(|| prev.refresh_token.clone());
    let expires_at = match obj.get("expires_in").and_then(parse_u64_or_numeric_string) {
        Some(secs) => Some(now.saturating_add(secs.saturating_mul(1000))),
        None => obj
            .get("expires_at")
            .and_then(parse_u64_or_numeric_string)
            .map(normalize_expires_at_epoch_ms),
    };
    let token_type = obj
        .get("token_type")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| is_valid_oauth_token_type(s))
        .map(ToString::to_string)
        .or_else(|| prev.token_type.clone())
        .or_else(|| Some("Bearer".to_string()));
    let scope = obj
        .get("scope")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| {
            !s.is_empty() && !has_crlf_or_nul(s) && !s.bytes().any(|b| b.is_ascii_control())
        })
        .map(ToString::to_string)
        .or_else(|| prev.scope.clone());
    Ok(McpOAuthTokenBundle {
        access_token: new_access.to_string(),
        refresh_token: rotated_refresh,
        expires_at,
        token_endpoint: prev.token_endpoint.clone(),
        client_id: prev.client_id.clone(),
        client_secret: prev.client_secret.clone(),
        scope,
        token_type,
        needs_reauth: false,
        last_refresh_error_code: None,
        last_refreshed_at: Some(now),
    })
}

async fn refresh_install_oauth_token_with_vault(
    install_id: String,
    vault_key: String,
    vault: &ServerVault,
    force: bool,
    stale_access_token: Option<String>,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    let observed_before = load_oauth_bundle_from_vault(vault, &vault_key)
        .map(|b| (b.access_token.clone(), b.last_refreshed_at));
    let lock = global_oauth_refresh_locks().lock_for(oauth_lock_key(vault, &vault_key));
    let _guard = lock.lock().await;
    let Some(expected_raw) = vault.get_secret(&vault_key) else {
        return Err(McpOAuthError::ReauthRequired);
    };
    let current = serde_json::from_str::<McpOAuthTokenBundle>(expected_raw.as_str())
        .ok()
        .filter(|b| !b.access_token.trim().is_empty() && !has_crlf_or_nul(&b.access_token))
        .ok_or(McpOAuthError::ReauthRequired)?;
    if current.needs_reauth {
        return Err(McpOAuthError::ReauthRequired);
    }
    let now = now_ms();
    if let Some(ref stale) = stale_access_token
        && current.access_token != *stale
        && !current.expires_at.is_some_and(|exp| exp <= now)
    {
        return Ok((current, false));
    }
    if force
        && let Some((ref prev_access, prev_refreshed_at)) = observed_before
        && (current.access_token != *prev_access || current.last_refreshed_at != prev_refreshed_at)
        && !current.expires_at.is_some_and(|exp| exp <= now)
    {
        return Ok((current, false));
    }
    if !force && stale_access_token.is_none() && !bundle_needs_proactive_refresh(&current, now) {
        return Ok((current, false));
    }
    let Some(refresh_token) = current.refresh_token.clone() else {
        if current.expires_at.is_some_and(|exp| exp <= now) || force || stale_access_token.is_some()
        {
            return Err(McpOAuthError::ReauthRequired);
        }
        return Ok((current, false));
    };
    let Some(endpoint_raw) = current.token_endpoint.clone() else {
        if current.expires_at.is_some_and(|exp| exp <= now) || force || stale_access_token.is_some()
        {
            return Err(McpOAuthError::ReauthRequired);
        }
        return Ok((current, false));
    };
    let endpoint_url = validate_oauth_token_endpoint(&endpoint_raw)
        .map_err(McpOAuthError::InvalidTokenEndpoint)?;
    let (form_body, basic_auth) = build_oauth_refresh_request(&current, &refresh_token);
    let (status, body) = post_oauth_refresh_form(
        &endpoint_url,
        &form_body,
        basic_auth.as_deref().map(String::as_str),
    )
    .await?;
    if (200..300).contains(&status) {
        if let Some(err_code) = extract_oauth_error_field(&body) {
            if is_reauth_oauth_error_code(&err_code) {
                let mut failed = current;
                failed.needs_reauth = true;
                failed.refresh_token = None;
                failed.last_refresh_error_code = Some("mcp_oauth_reauth_required".to_string());
                if matches!(
                    persist_oauth_bundle_if_current(
                        vault,
                        &vault_key,
                        expected_raw.as_str(),
                        &install_id,
                        &failed,
                    ),
                    Ok(PersistOAuthOutcome::SkippedKeyChangedOrDeleted)
                ) {
                    return Err(McpOAuthError::VaultKeyChanged);
                }
                return Err(McpOAuthError::ReauthRequired);
            }
            return Err(McpOAuthError::RefreshFailed);
        }
        let updated = apply_oauth_refresh_response(&current, &body, now_ms())?;
        match persist_oauth_bundle_if_current(
            vault,
            &vault_key,
            expected_raw.as_str(),
            &install_id,
            &updated,
        )? {
            PersistOAuthOutcome::Saved | PersistOAuthOutcome::KeptInMemoryOnDiskError => {
                return Ok((updated, true));
            }
            PersistOAuthOutcome::SkippedKeyChangedOrDeleted => {
                return Err(McpOAuthError::VaultKeyChanged);
            }
        }
    }
    if is_oauth_reauth_status_or_error(status, &body) {
        let mut failed = current;
        failed.needs_reauth = true;
        failed.refresh_token = None;
        failed.last_refresh_error_code = Some("mcp_oauth_reauth_required".to_string());
        if matches!(
            persist_oauth_bundle_if_current(
                vault,
                &vault_key,
                expected_raw.as_str(),
                &install_id,
                &failed,
            ),
            Ok(PersistOAuthOutcome::SkippedKeyChangedOrDeleted)
        ) {
            return Err(McpOAuthError::VaultKeyChanged);
        }
        return Err(McpOAuthError::ReauthRequired);
    }
    Err(McpOAuthError::RefreshFailed)
}

fn prepare_refresh_targets(install: &Value) -> Result<(String, String), McpOAuthError> {
    if !has_oauth_vault_ref(install) {
        return Err(McpOAuthError::NotConfigured);
    }
    let install_id = install
        .get("installId")
        .and_then(Value::as_str)
        .filter(|s| is_valid_mcp_id(s))
        .map(ToString::to_string)
        .ok_or(McpOAuthError::ReauthRequired)?;
    let vault_key = resolve_oauth_vault_key(install).ok_or(McpOAuthError::ReauthRequired)?;
    Ok((install_id, vault_key))
}

async fn refresh_install_oauth_token_detached(
    install: &Value,
    vault: Option<Arc<ServerVault>>,
    force: bool,
    stale_access_token: Option<&str>,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    let (install_id, vault_key) = prepare_refresh_targets(install)?;
    let vault = vault.ok_or(McpOAuthError::VaultUnavailable)?;
    let stale_owned = stale_access_token.map(ToString::to_string);
    tokio::spawn(async move {
        refresh_install_oauth_token_with_vault(
            install_id,
            vault_key,
            vault.as_ref(),
            force,
            stale_owned,
        )
        .await
    })
    .await
    .map_err(|_| McpOAuthError::RefreshFailed)?
}

async fn refresh_install_oauth_token_inner(
    install: &Value,
    vault: Option<&ServerVault>,
    force: bool,
    stale_access_token: Option<&str>,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    let (install_id, vault_key) = prepare_refresh_targets(install)?;
    let vault = vault.ok_or(McpOAuthError::VaultUnavailable)?;
    refresh_install_oauth_token_with_vault(
        install_id,
        vault_key,
        vault,
        force,
        stale_access_token.map(ToString::to_string),
    )
    .await
}

pub async fn ensure_fresh_install_oauth_token(
    install: &Value,
    vault: Option<&ServerVault>,
) -> Result<McpOAuthTokenBundle, McpOAuthError> {
    refresh_install_oauth_token_inner(install, vault, false, None)
        .await
        .map(|(bundle, _)| bundle)
}

pub async fn ensure_fresh_install_oauth_token_arc(
    install: &Value,
    vault: Option<Arc<ServerVault>>,
) -> Result<McpOAuthTokenBundle, McpOAuthError> {
    refresh_install_oauth_token_detached(install, vault, false, None)
        .await
        .map(|(bundle, _)| bundle)
}

pub async fn refresh_install_oauth_token(
    install: &Value,
    vault: Option<&ServerVault>,
    force: bool,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    refresh_install_oauth_token_inner(install, vault, force, None).await
}

pub async fn refresh_install_oauth_token_arc(
    install: &Value,
    vault: Option<Arc<ServerVault>>,
    force: bool,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    refresh_install_oauth_token_detached(install, vault, force, None).await
}

pub async fn refresh_install_oauth_token_for_stale(
    install: &Value,
    vault: Option<&ServerVault>,
    stale_access_token: &str,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    refresh_install_oauth_token_inner(install, vault, false, Some(stale_access_token)).await
}

pub async fn refresh_install_oauth_token_for_stale_arc(
    install: &Value,
    vault: Option<Arc<ServerVault>>,
    stale_access_token: &str,
) -> Result<(McpOAuthTokenBundle, bool), McpOAuthError> {
    refresh_install_oauth_token_detached(install, vault, false, Some(stale_access_token)).await
}

/// Pending previewed install intent bound by SHA-256 hash and expiry.
#[derive(Debug, Clone)]
pub struct PendingMcpInstallIntent {
    pub intent_id: String,
    pub intent_hash: String,
    pub expires_at_ms: u64,
    pub catalog_entry: Value,
    pub catalog_id: String,
    pub install_id: String,
    pub pinned_version: String,
    pub transport: String,
    pub resolved_spec_without_secrets: Value,
    pub required_secrets: Vec<Value>,
    pub target_providers: Vec<String>,
    pub target_bot_ids: Vec<String>,
}

/// Thread-safe bounded store for pending MCP marketplace install intents.
#[derive(Default)]
pub struct McpInstallIntentStore {
    intents: Mutex<HashMap<String, PendingMcpInstallIntent>>,
}

impl McpInstallIntentStore {
    /// Records a previewed install intent and prunes expired or excess entries.
    pub fn insert(&self, intent: PendingMcpInstallIntent) {
        let now = now_ms();
        let mut guard = self.intents.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, item| item.expires_at_ms > now);
        while guard.len() >= MAX_PENDING_INTENTS {
            let Some(oldest) = guard
                .iter()
                .min_by_key(|(_, item)| item.expires_at_ms)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            guard.remove(&oldest);
        }
        guard.insert(intent.intent_id.clone(), intent);
    }

    pub fn peek_verified(
        &self,
        intent_id: &str,
        expected_hash: &str,
    ) -> Result<String, &'static str> {
        let now = now_ms();
        let mut guard = self.intents.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, item| item.expires_at_ms > now);
        let Some(existing) = guard.get(intent_id) else {
            return Err("Install intent not found or expired; re-run preview before installing");
        };
        if existing.intent_hash != expected_hash {
            return Err("Install intent hash mismatch; re-run preview before installing");
        }
        Ok(existing.transport.clone())
    }

    /// Consumes a valid, unexpired install intent whose hash matches `expected_hash`.
    pub fn take_verified(
        &self,
        intent_id: &str,
        expected_hash: &str,
    ) -> Result<PendingMcpInstallIntent, &'static str> {
        let now = now_ms();
        let mut guard = self.intents.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|_, item| item.expires_at_ms > now);
        let Some(existing) = guard.get(intent_id) else {
            return Err("Install intent not found or expired; re-run preview before installing");
        };
        if existing.intent_hash != expected_hash {
            return Err("Install intent hash mismatch; re-run preview before installing");
        }
        guard
            .remove(intent_id)
            .ok_or("Install intent not found or expired; re-run preview before installing")
    }
}

/// Cached validated remote MCP marketplace catalog entries with update timestamp.
#[derive(Debug, Clone)]
pub struct CachedRemoteCatalog {
    pub entries: Vec<Value>,
    pub updated_at_ms: u64,
}

/// Thread-safe in-memory cache of the most recently verified remote MCP catalog.
#[derive(Default)]
pub struct McpRemoteCatalogCache {
    cached: Mutex<Option<CachedRemoteCatalog>>,
}

impl McpRemoteCatalogCache {
    /// Returns a cloned snapshot of cached remote entries and update timestamp, if any.
    pub fn snapshot(&self) -> Option<CachedRemoteCatalog> {
        self.cached
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Replaces the cached remote catalog after schema and digest verification succeeds.
    pub fn store(&self, entries: Vec<Value>, updated_at_ms: u64) {
        *self.cached.lock().unwrap_or_else(|e| e.into_inner()) = Some(CachedRemoteCatalog {
            entries,
            updated_at_ms,
        });
    }
}

/// Validates an MCP marketplace catalog or install identifier (`^[a-z0-9][a-z0-9-]{1,62}$`).
pub fn is_valid_mcp_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    if bytes.len() < 2 || bytes.len() > 63 {
        return false;
    }
    if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit()) {
        return false;
    }
    bytes
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

/// Returns `true` when `value` contains shell metacharacters or control bytes.
pub fn contains_shell_metacharacters(value: &str) -> bool {
    if value.bytes().any(|b| {
        matches!(
            b,
            b';' | b'|' | b'&' | b'`' | b'<' | b'>' | b'\r' | b'\n' | b'\0'
        )
    }) {
        return true;
    }
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' {
            if bytes.get(i + 1) == Some(&b'(') {
                return true;
            }
            if bytes.get(i + 1) == Some(&b'{') {
                let mut j = i + 2;
                if let Some(&first) = bytes.get(j)
                    && (first.is_ascii_alphabetic() || first == b'_')
                {
                    j += 1;
                    while let Some(&c) = bytes.get(j) {
                        if c.is_ascii_alphanumeric() || c == b'_' {
                            j += 1;
                        } else {
                            break;
                        }
                    }
                    if bytes.get(j) == Some(&b'}') {
                        i = j + 1;
                        continue;
                    }
                }
                return true;
            } else {
                return true;
            }
        }
        i += 1;
    }
    false
}

/// Validates that a package version is strictly pinned (no `latest`, ranges, or wildcards).
pub fn is_pinned_exact_version(version: &str) -> bool {
    let trimmed = version.trim();
    if trimmed.is_empty()
        || trimmed.len() > 80
        || trimmed.bytes().any(|b| b.is_ascii_whitespace())
        || contains_shell_metacharacters(trimmed)
        || trimmed.contains('*')
        || trimmed.contains("||")
    {
        return false;
    }
    if matches!(
        trimmed.to_ascii_lowercase().as_str(),
        "latest" | "next" | "canary" | "beta" | "alpha" | "rc" | "x"
    ) {
        return false;
    }
    if trimmed.starts_with(['^', '~', '>', '<', '=']) {
        return false;
    }
    let bytes = trimmed.as_bytes();
    bytes[0].is_ascii_alphanumeric()
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Validates a secret environment or header key name (`^[A-Za-z_][A-Za-z0-9_-]*$`).
pub fn is_valid_mcp_secret_name(name: &str) -> bool {
    let bytes = name.as_bytes();
    if bytes.is_empty() || bytes.len() > 100 {
        return false;
    }
    (bytes[0].is_ascii_alphabetic() || bytes[0] == b'_')
        && bytes
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
}

const MCP_VAULT_NONCE_HEX_LEN: usize = 16;
const MCP_VAULT_MAX_KEY_LEN: usize = 128;
const MCP_VAULT_FIELD_HASH_LEN: usize = 24;

fn sanitize_mcp_vault_field(env_or_header: &str) -> String {
    env_or_header
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

fn is_valid_mcp_vault_nonce(nonce: &str) -> bool {
    nonce.len() == MCP_VAULT_NONCE_HEX_LEN
        && nonce
            .bytes()
            .all(|b| b.is_ascii_digit() || matches!(b, b'a'..=b'f'))
}

fn mcp_vault_field_hash(env_or_header: &str) -> String {
    sha256_lower_hex(env_or_header.as_bytes())[..MCP_VAULT_FIELD_HASH_LEN].to_string()
}

pub fn mcp_vault_secret_key(
    install_id: &str,
    target: &str,
    nonce: &str,
    env_or_header: &str,
) -> String {
    let short_nonce: String = nonce.chars().take(MCP_VAULT_NONCE_HEX_LEN).collect();
    let field_hash = mcp_vault_field_hash(env_or_header);
    format!("mcp.{install_id}.{target}.{short_nonce}.{field_hash}")
}

/// Builds a previewed MCP marketplace install intent and response payload.
pub fn build_preview(
    catalog: &[Value],
    body: &Value,
    current_host_kind: &str,
    store: &McpInstallIntentStore,
) -> Result<Value, (u16, &'static str, String)> {
    let catalog_id = body
        .get("catalogId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (400, "invalid_request", "catalogId is required".to_string()))?;

    let entry = catalog
        .iter()
        .find(|e| e.get("id").and_then(Value::as_str) == Some(catalog_id))
        .ok_or_else(|| {
            (
                404,
                "catalog_not_found",
                format!("No MCP catalog entry '{catalog_id}'"),
            )
        })?;

    let install_id = match body
        .get("installId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(custom) => custom.to_string(),
        None => catalog_id.to_string(),
    };
    if !is_valid_mcp_id(&install_id) {
        return Err((
            400,
            "invalid_install_id",
            "installId must match ^[a-z0-9][a-z0-9-]{1,62}$".to_string(),
        ));
    }

    let config_values = parse_string_map(body.get("configValues"), "configValues")?;
    let target_providers = parse_target_providers(body.get("targetProviders"))?;
    let target_bot_ids = parse_string_array(body.get("targetBotIds"), "targetBotIds")?;

    let (resolved_spec, pinned_version) = resolve_catalog_spec(entry, &config_values)?;
    let transport = entry
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("stdio")
        .to_string();
    let host_compat = entry
        .get("hostCompat")
        .and_then(Value::as_str)
        .unwrap_or("both")
        .to_string();
    let host_compatible = host_compat == "both" || host_compat == current_host_kind;
    let surface = af_desk_db::write::normalize_mcp_catalog_entry_effective_surface(entry);
    let risk_tier = af_desk_db::write::effective_mcp_install_risk_tier(
        Some(catalog_id),
        Some(&resolved_spec),
        surface.get("riskTier").and_then(Value::as_str),
    )
    .to_string();
    let default_action_classes = surface
        .get("defaultActionClasses")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let required_secrets = entry
        .get("requiredSecrets")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();

    let canonical_intent = json!({
        "catalogId": catalog_id,
        "installId": install_id,
        "pinnedVersion": pinned_version,
        "resolvedSpecWithoutSecrets": resolved_spec,
        "targetProviders": target_providers,
        "targetBotIds": target_bot_ids,
    });
    let intent_hash = sha256_lower_hex(canonical_intent.to_string().as_bytes());
    let intent_id = format!("mcpi_{}", new_uuid().replace('-', ""));
    let expires_at_ms = now_ms().saturating_add(INTENT_TTL_SECS * 1000);

    store.insert(PendingMcpInstallIntent {
        intent_id: intent_id.clone(),
        intent_hash: intent_hash.clone(),
        expires_at_ms,
        catalog_entry: surface.clone(),
        catalog_id: catalog_id.to_string(),
        install_id: install_id.clone(),
        pinned_version: pinned_version.clone(),
        transport: transport.clone(),
        resolved_spec_without_secrets: resolved_spec.clone(),
        required_secrets: required_secrets.clone(),
        target_providers: target_providers.clone(),
        target_bot_ids: target_bot_ids.clone(),
    });

    Ok(json!({
        "intentId": intent_id,
        "intentHash": intent_hash,
        "expiresAt": expires_at_ms,
        "catalogId": catalog_id,
        "installId": install_id,
        "pinnedVersion": pinned_version,
        "transport": transport,
        "hostCompat": host_compat,
        "currentHostKind": current_host_kind,
        "hostCompatible": host_compatible,
        "riskTier": risk_tier,
        "defaultActionClasses": default_action_classes,
        "resolvedSpecWithoutSecrets": resolved_spec,
        "requiredSecrets": required_secrets,
        "targetProviders": target_providers,
        "targetBotIds": target_bot_ids,
        "policyEpoch": 1,
    }))
}

/// Validates and stores MCP install secrets in `ServerVault`, returning DB upsert payload + warnings.
pub fn prepare_install_payload(
    body: &Value,
    store: &McpInstallIntentStore,
    vault: Option<&ServerVault>,
) -> Result<(Value, Vec<VaultWarning>), (u16, &'static str, String)> {
    let persistence_mode = match body.get("rememberSecrets").and_then(Value::as_bool) {
        Some(true) => PersistenceMode::Remember,
        _ => PersistenceMode::MemoryOnly,
    };
    let provided_secrets = parse_string_map(body.get("secrets"), "secrets")?;

    if let Some(intent_id) = body
        .get("intentId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if body.get("confirmedByOwner").and_then(Value::as_bool) != Some(true) {
            return Err((
                403,
                "owner_confirmation_required",
                "MCP marketplace install requires confirmedByOwner: true".to_string(),
            ));
        }
        let expected_hash = body
            .get("expectedIntentHash")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                (
                    400,
                    "invalid_request",
                    "expectedIntentHash is required with intentId".to_string(),
                )
            })?;

        if persistence_mode == PersistenceMode::Remember
            && provided_secrets.values().any(|v| !v.trim().is_empty())
            && let Some(vault) = vault
        {
            vault
                .check_remember_available()
                .map_err(|e| (500, "vault_write_failed", e.to_string()))?;
        }

        let raw_oauth = body.get("oauth").filter(|v| !v.is_null());
        let needs_preview_transport = raw_oauth.is_some() || !provided_secrets.is_empty();
        let preview_transport = if needs_preview_transport {
            Some(
                store
                    .peek_verified(intent_id, expected_hash)
                    .map_err(|msg| (409, "intent_mismatch_or_expired", msg.to_string()))?,
            )
        } else {
            None
        };
        let parsed_oauth = match raw_oauth {
            Some(oauth_val) => {
                if preview_transport.as_deref() == Some("stdio") {
                    return Err(McpOAuthError::TransportMismatch.into_route_err());
                }
                let bundle = parse_mcp_oauth_bundle(oauth_val, now_ms())
                    .map_err(McpOAuthError::into_route_err)?;
                if persistence_mode == PersistenceMode::Remember
                    && let Some(vault) = vault
                {
                    vault
                        .check_remember_available()
                        .map_err(|e| (500, "vault_write_failed", e.to_string()))?;
                }
                Some(bundle)
            }
            None => None,
        };
        if let Some(ref transport) = preview_transport
            && secret_target_for_transport(transport) == "header"
        {
            user_http_headers(&Value::Null, &provided_secrets, parsed_oauth.as_ref())
                .map_err(|msg| (400, "invalid_headers", msg))?;
        }

        let intent = store
            .take_verified(intent_id, expected_hash)
            .map_err(|msg| (409, "intent_mismatch_or_expired", msg.to_string()))?;

        let target_providers = if body.get("targetProviders").is_some() {
            parse_target_providers(body.get("targetProviders"))?
        } else {
            intent.target_providers.clone()
        };
        let target_bot_ids = if body.get("targetBotIds").is_some() {
            parse_string_array(body.get("targetBotIds"), "targetBotIds")?
        } else {
            intent.target_bot_ids.clone()
        };

        let secret_target = secret_target_for_transport(&intent.transport);
        let (mut vault_refs, mut warnings) = store_mcp_secrets_in_vault(
            &intent.install_id,
            secret_target,
            &provided_secrets,
            persistence_mode,
            vault,
        )?;
        if let Some(bundle) = parsed_oauth {
            match store_mcp_oauth_bundle_in_vault(
                &intent.install_id,
                &bundle,
                persistence_mode,
                vault,
            ) {
                Ok((oauth_key, warn)) => {
                    if let Some(w) = warn {
                        warnings.push(w);
                    }
                    vault_refs.insert(
                        MCP_OAUTH_VAULT_REF_KEY.to_string(),
                        Value::String(format!("vault:{oauth_key}")),
                    );
                }
                Err(err) => {
                    rollback_vault_refs(Some(&Value::Object(vault_refs)), vault);
                    return Err(err);
                }
            }
        }
        let resolved_spec = intent.resolved_spec_without_secrets.clone();

        let entry = &intent.catalog_entry;
        let payload = json!({
            "installId": intent.install_id,
            "catalogId": intent.catalog_id,
            "name": entry.get("name").and_then(Value::as_str).unwrap_or(&intent.catalog_id),
            "titleKo": entry.get("titleKo").and_then(Value::as_str).unwrap_or(&intent.catalog_id),
            "publisher": entry.get("publisher").and_then(Value::as_str).unwrap_or("community"),
            "trustTier": entry.get("trustTier").and_then(Value::as_str).unwrap_or("community_pinned"),
            "category": entry.get("category").and_then(Value::as_str).unwrap_or("dev_code"),
            "transport": intent.transport,
            "riskTier": af_desk_db::write::effective_mcp_install_risk_tier(
                Some(&intent.catalog_id),
                Some(&intent.resolved_spec_without_secrets),
                entry.get("riskTier").and_then(Value::as_str),
            ),
            "pinnedVersion": intent.pinned_version,
            "enabled": true,
            "ownerConfirmed": true,
            "specWithoutSecrets": resolved_spec,
            "vaultRefs": vault_refs,
            "requiredSecrets": intent.required_secrets,
            "targetProviders": target_providers,
            "targetBotIds": target_bot_ids,
        });
        return Ok((payload, warnings));
    }

    if body.get("confirmedByOwner").and_then(Value::as_bool) != Some(true) {
        return Err((
            403,
            "owner_confirmation_required",
            "Nara에 직접 추가하는 MCP 서버를 등록하려면 소유자 확인(confirmedByOwner: true)이 필요합니다."
                .to_string(),
        ));
    }

    let mut normalized = body.clone();
    let mut all_secrets = provided_secrets.clone();
    let mut resolved_transport = "stdio";
    let raw_spec = normalized
        .get("specWithoutSecrets")
        .or_else(|| normalized.get("spec"))
        .cloned();
    if let Some(mut spec) = raw_spec.clone() {
        resolved_transport =
            normalize_mcp_spec_with_transport(&mut spec, normalized.get("transport"))?;
        validate_spec_safety(&spec)?;
        extract_sensitive_spec_entries(&mut spec, resolved_transport, &mut all_secrets)?;
        if let Some(obj) = normalized.as_object_mut() {
            obj.remove("spec");
            obj.insert("specWithoutSecrets".to_string(), spec);
            obj.insert(
                "transport".to_string(),
                Value::String(resolved_transport.to_string()),
            );
        }
    } else if let Some(top_transport) = parse_optional_transport(
        normalized.get("transport"),
        "invalid_transport",
        "transport",
    )? {
        resolved_transport = top_transport;
        if let Some(obj) = normalized.as_object_mut() {
            obj.insert(
                "transport".to_string(),
                Value::String(resolved_transport.to_string()),
            );
        }
    }

    let target_providers = parse_target_providers(normalized.get("targetProviders"))?;
    let target_bot_ids = parse_string_array(normalized.get("targetBotIds"), "targetBotIds")?;
    let requested_catalog_id = normalized
        .get("catalogId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let effective_risk_tier = af_desk_db::write::effective_mcp_install_risk_tier(
        requested_catalog_id.as_deref().or(Some("custom")),
        normalized.get("specWithoutSecrets"),
        normalized.get("riskTier").and_then(Value::as_str),
    );
    let catalog_id = "custom".to_string();

    let install_id = normalized
        .get("installId")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let raw_oauth = normalized.get("oauth").filter(|v| !v.is_null()).cloned();
    let parsed_oauth = match raw_oauth {
        Some(ref oauth_val) => {
            if resolved_transport == "stdio" {
                return Err(McpOAuthError::TransportMismatch.into_route_err());
            }
            Some(
                parse_mcp_oauth_bundle(oauth_val, now_ms())
                    .map_err(McpOAuthError::into_route_err)?,
            )
        }
        None => None,
    };
    let secret_target = secret_target_for_transport(resolved_transport);
    if secret_target == "header" {
        user_http_headers(
            raw_spec.as_ref().unwrap_or(&Value::Null),
            &provided_secrets,
            parsed_oauth.as_ref(),
        )
        .map_err(|msg| (400, "invalid_headers", msg))?;
    }
    let (vault_refs, warnings) = match install_id {
        Some(install_id) => {
            if !is_valid_mcp_id(&install_id) {
                return Err((
                    400,
                    "invalid_install_id",
                    "installId must match ^[a-z0-9][a-z0-9-]{1,62}$".to_string(),
                ));
            }
            if persistence_mode == PersistenceMode::Remember
                && (all_secrets.values().any(|v| !v.trim().is_empty()) || parsed_oauth.is_some())
                && let Some(vault) = vault
            {
                vault
                    .check_remember_available()
                    .map_err(|e| (500, "vault_write_failed", e.to_string()))?;
            }
            let (mut refs, mut warns) = store_mcp_secrets_in_vault(
                &install_id,
                secret_target,
                &all_secrets,
                persistence_mode,
                vault,
            )?;
            if let Some(bundle) = parsed_oauth {
                match store_mcp_oauth_bundle_in_vault(&install_id, &bundle, persistence_mode, vault)
                {
                    Ok((oauth_key, warn)) => {
                        if let Some(w) = warn {
                            warns.push(w);
                        }
                        refs.insert(
                            MCP_OAUTH_VAULT_REF_KEY.to_string(),
                            Value::String(format!("vault:{oauth_key}")),
                        );
                    }
                    Err(err) => {
                        rollback_vault_refs(Some(&Value::Object(refs)), vault);
                        return Err(err);
                    }
                }
            }
            (refs, warns)
        }
        None => {
            if !all_secrets.is_empty() || parsed_oauth.is_some() {
                return Err((
                    400,
                    "invalid_install_id",
                    "installId is required when secrets are provided".to_string(),
                ));
            }
            (Map::new(), Vec::new())
        }
    };

    if let Some(obj) = normalized.as_object_mut() {
        obj.remove("secrets");
        obj.remove("oauth");
        obj.remove("rememberSecrets");
        obj.remove("confirmedByOwner");
        obj.insert("ownerConfirmed".to_string(), Value::Bool(true));
        obj.insert("catalogId".to_string(), Value::String(catalog_id));
        obj.insert(
            "riskTier".to_string(),
            Value::String(effective_risk_tier.to_string()),
        );
        obj.insert("targetProviders".to_string(), json!(target_providers));
        obj.insert("targetBotIds".to_string(), json!(target_bot_ids));
        obj.insert("vaultRefs".to_string(), Value::Object(vault_refs));
    }
    Ok((normalized, warnings))
}

/// Removes all vault secrets referenced by an MCP install's `vaultRefs` map.
pub fn cleanup_install_vault_secrets(install: &Value, vault: Option<&ServerVault>) {
    let Some(vault) = vault else {
        return;
    };
    let Some(owner_prefix) = install
        .get("installId")
        .and_then(Value::as_str)
        .filter(|s| is_valid_mcp_id(s))
        .map(|s| format!("mcp.{s}."))
    else {
        return;
    };
    let Some(refs) = install.get("vaultRefs").and_then(Value::as_object) else {
        return;
    };
    for val in refs.values() {
        if let Some(vref) = val.as_str()
            && let Some(key) = vref.strip_prefix("vault:")
            && key.starts_with(&owner_prefix)
            && let Err(err) = vault.delete_secret(key)
        {
            eprintln!("warning: failed to delete MCP vault secret '{key}': {err}");
        }
    }
}

pub fn cleanup_orphan_vault_keys(
    owner_prefix: Option<&str>,
    keys: &[String],
    vault: Option<&ServerVault>,
) {
    let (Some(vault), Some(prefix)) = (vault, owner_prefix) else {
        return;
    };
    let valid_prefix = prefix
        .strip_prefix("mcp.")
        .and_then(|rest| rest.strip_suffix('.'))
        .is_some_and(is_valid_mcp_id);
    if !valid_prefix {
        return;
    }
    for key in keys {
        if !key.starts_with(prefix) {
            continue;
        }
        if let Err(err) = vault.delete_secret(key) {
            eprintln!("warning: failed to delete orphan MCP vault secret '{key}': {err}");
        }
    }
}

pub fn rollback_vault_refs(vault_refs: Option<&Value>, vault: Option<&ServerVault>) {
    let Some(vault) = vault else {
        return;
    };
    let Some(refs) = vault_refs.and_then(Value::as_object) else {
        return;
    };
    for val in refs.values() {
        if let Some(vref) = val.as_str()
            && let Some(key) = vref.strip_prefix("vault:")
            && let Err(err) = vault.delete_secret(key)
        {
            eprintln!("warning: failed to rollback MCP vault secret '{key}': {err}");
        }
    }
}

/// Resolves spec and ephemeral secrets for `POST /api/mcp-marketplace/preview-test`, then probes.
pub async fn run_preview_test(
    catalog: &[Value],
    body: &Value,
) -> Result<Value, (u16, &'static str, String)> {
    if body.get("confirmedByOwner").and_then(Value::as_bool) != Some(true) {
        return Err((
            403,
            "owner_confirmation_required",
            "MCP preview test requires confirmedByOwner: true".to_string(),
        ));
    }
    let secrets = parse_string_map(body.get("secrets"), "secrets")?;
    let spec = if let Some(explicit_spec) = body.get("spec") {
        let mut normalized = explicit_spec.clone();
        normalize_mcp_spec_with_transport(&mut normalized, body.get("transport"))?;
        validate_spec_safety(&normalized)?;
        normalized
    } else {
        let catalog_id = body
            .get("catalogId")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| (400, "invalid_request", "catalogId is required".to_string()))?;
        let entry = catalog
            .iter()
            .find(|e| e.get("id").and_then(Value::as_str) == Some(catalog_id))
            .ok_or_else(|| {
                (
                    404,
                    "catalog_not_found",
                    format!("No MCP catalog entry '{catalog_id}'"),
                )
            })?;
        let config_values = parse_string_map(body.get("configValues"), "configValues")?;
        let (resolved, _) = resolve_catalog_spec(entry, &config_values)?;
        resolved
    };

    let outcome = probe_mcp_spec(&spec, &secrets).await;
    Ok(outcome.result_json)
}

/// Outcome returned by probing an MCP server via JSON-RPC 2.0 `initialize` + `tools/list`.
pub struct McpProbeOutcome {
    pub ok: bool,
    pub error: Option<String>,
    pub tool_manifest_sha256: Option<String>,
    pub discovered_tools: Vec<Value>,
    pub result_json: Value,
}

/// Probes an installed MCP server using secrets resolved from `ServerVault`.
pub async fn run_installed_test(install: &Value, vault: Option<&ServerVault>) -> McpProbeOutcome {
    run_installed_test_impl(install, vault, None).await
}

pub async fn run_installed_test_arc(
    install: &Value,
    vault: Option<Arc<ServerVault>>,
) -> McpProbeOutcome {
    let vault_ref = vault.as_deref();
    run_installed_test_impl(install, vault_ref, vault.clone()).await
}

async fn run_installed_test_impl(
    install: &Value,
    vault: Option<&ServerVault>,
    vault_arc: Option<Arc<ServerVault>>,
) -> McpProbeOutcome {
    let mut spec = install
        .get("specWithoutSecrets")
        .cloned()
        .unwrap_or_else(|| json!({}));

    let effective_transport =
        match normalize_mcp_spec_with_transport(&mut spec, install.get("transport")) {
            Ok(t) => t,
            Err((_, _, msg)) => {
                return McpProbeOutcome {
                    ok: false,
                    error: Some(msg.clone()),
                    tool_manifest_sha256: None,
                    discovered_tools: Vec::new(),
                    result_json: err_result_json(0, "config_validation", &msg, false, None),
                };
            }
        };

    if let Err((_, _, msg)) = validate_spec_safety(&spec) {
        return McpProbeOutcome {
            ok: false,
            error: Some(msg.clone()),
            tool_manifest_sha256: None,
            discovered_tools: Vec::new(),
            result_json: err_result_json(0, "config_validation", &msg, false, None),
        };
    }

    let resolved_secrets =
        match resolve_scoped_install_vault_secrets_for_probe(install, effective_transport, vault) {
            Ok(map) => map,
            Err((category, err)) => {
                return McpProbeOutcome {
                    ok: false,
                    error: Some(err.clone()),
                    tool_manifest_sha256: None,
                    discovered_tools: Vec::new(),
                    result_json: err_result_json(0, category, &err, false, None),
                };
            }
        };

    if has_oauth_vault_ref(install) {
        let started = Instant::now();
        if effective_transport == "stdio" {
            let err = McpOAuthError::TransportMismatch;
            let mut result_json =
                err_result_json(0, "oauth_config", err.safe_message(), false, None);
            if let Some(obj) = result_json.as_object_mut() {
                obj.insert(
                    "errorCode".to_string(),
                    Value::String(err.code().to_string()),
                );
            }
            return McpProbeOutcome {
                ok: false,
                error: Some(err.code().to_string()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json,
            };
        }
        let initial_bundle = resolve_oauth_vault_key(install)
            .and_then(|key| vault.and_then(|v| load_oauth_bundle_from_vault(v, &key)));
        let refresh_res = match vault_arc.clone() {
            Some(arc) => ensure_fresh_install_oauth_token_arc(install, Some(arc)).await,
            None => ensure_fresh_install_oauth_token(install, vault).await,
        };
        let bundle = match refresh_res {
            Ok(b) => b,
            Err(err) => {
                let mut result_json = err_result_json(
                    elapsed_ms(started),
                    "oauth_refresh",
                    err.safe_message(),
                    false,
                    None,
                );
                if let Some(obj) = result_json.as_object_mut() {
                    obj.insert(
                        "errorCode".to_string(),
                        Value::String(err.code().to_string()),
                    );
                }
                return McpProbeOutcome {
                    ok: false,
                    error: Some(err.code().to_string()),
                    tool_manifest_sha256: None,
                    discovered_tools: Vec::new(),
                    result_json,
                };
            }
        };
        return probe_http_mcp_with_oauth(
            &spec,
            &resolved_secrets,
            started,
            Some(HttpProbeOAuthContext {
                install,
                vault,
                vault_arc,
                initial_bundle,
                current_bundle: bundle,
            }),
        )
        .await;
    }

    probe_mcp_spec(&spec, &resolved_secrets).await
}

/// Executes a real MCP JSON-RPC 2.0 `initialize` and `tools/list` probe over stdio or HTTP.
pub async fn probe_mcp_spec(spec: &Value, secrets: &BTreeMap<String, String>) -> McpProbeOutcome {
    let started = Instant::now();
    let transport = spec.get("type").and_then(Value::as_str).unwrap_or("stdio");
    match transport {
        "stdio" => probe_stdio_mcp(spec, secrets, started).await,
        "http" | "streamable-http" | "sse" => probe_http_mcp(spec, secrets, started).await,
        other => {
            let msg = format!("Unsupported MCP transport '{other}'");
            McpProbeOutcome {
                ok: false,
                error: Some(msg.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(0, "config_validation", &msg, false, None),
            }
        }
    }
}

async fn spawn_stdio_mcp_child(
    command: &str,
    args: &[String],
    env: &BTreeMap<String, String>,
    cwd: Option<&str>,
    capture_stderr: bool,
) -> Result<tokio::process::Child, String> {
    let mut cmd = Command::new(command);
    #[cfg(unix)]
    cmd.process_group(0);
    cmd.args(args)
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(if capture_stderr {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .kill_on_drop(true);
    for safe_key in ["PATH", "HOME", "TMPDIR", "LANG", "LC_ALL"] {
        if let Some(val) = std::env::var_os(safe_key) {
            cmd.env(safe_key, val);
        }
    }
    for (k, v) in env {
        if af_vault::is_scrubbed_vault_env_key(k) {
            continue;
        }
        cmd.env(k, v);
    }
    crate::vault::scrub_child_command_env(&mut cmd);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    if let Some(dir) = cwd.map(str::trim).filter(|s| !s.is_empty()) {
        cmd.current_dir(dir);
    }
    cmd.spawn()
        .map_err(|err| redact_sensitive_text(&format!("Failed to spawn MCP server: {err}")))
}

fn spawn_stderr_tail_task(
    child: &mut tokio::process::Child,
) -> Option<tokio::task::JoinHandle<String>> {
    child.stderr.take().map(|mut err_pipe| {
        tokio::spawn(async move {
            let mut buf = Vec::new();
            let mut chunk = [0u8; 1024];
            while buf.len() < MCP_STDERR_TAIL_BYTES {
                match err_pipe.read(&mut chunk).await {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let keep = n.min(MCP_STDERR_TAIL_BYTES - buf.len());
                        buf.extend_from_slice(&chunk[..keep]);
                    }
                }
            }
            String::from_utf8_lossy(&buf).into_owned()
        })
    })
}

async fn initialize_stdio_mcp_session(
    stdin: &mut tokio::process::ChildStdin,
    reader: &mut BufReader<tokio::process::ChildStdout>,
) -> Result<(String, String, Option<String>, Option<String>), (&'static str, String)> {
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "agentflow-desk", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    write_jsonrpc_line(stdin, &init_req)
        .await
        .map_err(|e| ("initialize", e))?;
    let init_reply = read_jsonrpc_reply(reader, 1)
        .await
        .map_err(|e| ("initialize", e))?;
    let init_result = unwrap_jsonrpc_result(&init_reply).map_err(|e| ("initialize", e))?;
    let protocol_version = init_result
        .get("protocolVersion")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let server_info = init_result
        .get("serverInfo")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let server_name = server_info
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("mcp-server")
        .to_string();
    let server_version = server_info
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("0.0.0")
        .to_string();
    let server_title = server_info
        .get("title")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    });
    let _ = write_jsonrpc_line(stdin, &notif).await;
    Ok((server_name, server_version, server_title, protocol_version))
}

fn collect_bounded_tool_page(
    tools: &mut Vec<Value>,
    list_result: &Value,
    page: usize,
) -> Result<Option<String>, (&'static str, String)> {
    if let Some(arr) = list_result.get("tools").and_then(Value::as_array) {
        let remaining = MCP_MAX_TOOLS.saturating_sub(tools.len());
        if arr.len() > remaining {
            return Err((
                "tools_list",
                format!("MCP server exceeded maximum tool count ({MCP_MAX_TOOLS})"),
            ));
        }
        crate::mcp_schema_compat::validate_tool_list_schemas(arr)
            .map_err(|e| ("schema_validation", e))?;
        tools.extend(arr.iter().cloned());
    }
    let cursor = list_result
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    if cursor.is_some() {
        if tools.len() >= MCP_MAX_TOOLS {
            return Err((
                "tools_list",
                format!("MCP server exceeded maximum tool count ({MCP_MAX_TOOLS})"),
            ));
        }
        if page + 1 == MCP_MAX_TOOL_PAGES {
            return Err((
                "tools_list",
                format!("MCP server exceeded maximum tool pages ({MCP_MAX_TOOL_PAGES})"),
            ));
        }
    }
    Ok(cursor)
}

async fn list_stdio_raw_tools(
    stdin: &mut tokio::process::ChildStdin,
    reader: &mut BufReader<tokio::process::ChildStdout>,
) -> Result<(Vec<Value>, bool), (&'static str, String)> {
    let mut tools: Vec<Value> = Vec::new();
    let mut cursor: Option<String> = None;
    for (next_id, page) in (2u64..).zip(0..MCP_MAX_TOOL_PAGES) {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let list_req = json!({
            "jsonrpc": "2.0",
            "id": next_id,
            "method": "tools/list",
            "params": params,
        });
        write_jsonrpc_line(stdin, &list_req)
            .await
            .map_err(|e| ("tools_list", e))?;
        let list_reply = read_jsonrpc_reply(reader, next_id)
            .await
            .map_err(|e| ("tools_list", e))?;
        let list_result = unwrap_jsonrpc_result(&list_reply).map_err(|e| ("tools_list", e))?;
        cursor = collect_bounded_tool_page(&mut tools, &list_result, page)?;
        if cursor.is_none() {
            break;
        }
    }
    Ok((tools, false))
}

async fn reap_stdio_mcp_child(
    child: &mut tokio::process::Child,
    pg_guard: &mut crate::process_group::ProcessGroupGuard,
) {
    if let Some(pgid) = child.id() {
        crate::process_group::reap_held_process_group(child, pgid, MCP_PROCESS_REAP_GRACE).await;
    } else {
        let _ = child.kill().await;
        let _ = child.wait().await;
    }
    pg_guard.disarm();
}

async fn drain_stderr_tail_bounded(
    stderr_task: Option<tokio::task::JoinHandle<String>>,
    secrets: &BTreeMap<String, String>,
) -> Option<String> {
    let mut handle = stderr_task?;
    let collected = match timeout(MCP_STDERR_DRAIN_TIMEOUT, &mut handle).await {
        Ok(Ok(text)) => text,
        Ok(Err(_)) => return None,
        Err(_) => {
            handle.abort();
            return None;
        }
    };
    let trimmed = collected.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(scrub_secret_output(trimmed, secrets))
    }
}

async fn probe_stdio_mcp(
    spec: &Value,
    secrets: &BTreeMap<String, String>,
    started: Instant,
) -> McpProbeOutcome {
    let Some(command) = spec
        .get("command")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        let msg = "stdio MCP spec requires a non-empty command".to_string();
        return McpProbeOutcome {
            ok: false,
            error: Some(msg.clone()),
            tool_manifest_sha256: None,
            discovered_tools: Vec::new(),
            result_json: err_result_json(
                elapsed_ms(started),
                "config_validation",
                &msg,
                false,
                None,
            ),
        };
    };

    let args: Vec<String> = spec
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();

    let mut env = BTreeMap::new();
    if let Some(env_map) = spec.get("env").and_then(Value::as_object) {
        for (k, v) in env_map {
            if let Some(s) = v.as_str() {
                env.insert(k.clone(), s.to_string());
            }
        }
    }
    for (k, v) in secrets {
        env.insert(k.clone(), v.clone());
    }
    let cwd = spec
        .get("cwd")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let mut child = match spawn_stdio_mcp_child(command, &args, &env, cwd, true).await {
        Ok(c) => c,
        Err(msg) => {
            return McpProbeOutcome {
                ok: false,
                error: Some(msg.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(elapsed_ms(started), "spawn", &msg, false, None),
            };
        }
    };
    let mut pg_guard =
        crate::process_group::ProcessGroupGuard::new(child.id(), MCP_PROCESS_REAP_GRACE);

    let Some(mut stdin) = child.stdin.take() else {
        reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
        let msg = "MCP server stdin pipe unavailable".to_string();
        return McpProbeOutcome {
            ok: false,
            error: Some(msg.clone()),
            tool_manifest_sha256: None,
            discovered_tools: Vec::new(),
            result_json: err_result_json(elapsed_ms(started), "spawn", &msg, false, None),
        };
    };
    let Some(stdout) = child.stdout.take() else {
        drop(stdin);
        reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
        let msg = "MCP server stdout pipe unavailable".to_string();
        return McpProbeOutcome {
            ok: false,
            error: Some(msg.clone()),
            tool_manifest_sha256: None,
            discovered_tools: Vec::new(),
            result_json: err_result_json(elapsed_ms(started), "spawn", &msg, false, None),
        };
    };
    let stderr_task = spawn_stderr_tail_task(&mut child);

    let mut reader = BufReader::new(stdout);
    let probe_fut = async {
        let (server_name, server_version, server_title, protocol_version) =
            initialize_stdio_mcp_session(&mut stdin, &mut reader).await?;
        let (raw_tools, more_pages) = list_stdio_raw_tools(&mut stdin, &mut reader).await?;
        let manifest_sha = compute_raw_tool_manifest_sha256(&raw_tools);
        let secret_set: BTreeSet<String> = secrets
            .values()
            .filter(|v| !v.is_empty())
            .cloned()
            .collect();
        let tools: Vec<Value> = raw_tools
            .iter()
            .map(|item| normalize_discovered_tool(item, Some(&secret_set)))
            .collect();

        Ok::<_, (&'static str, String)>((
            server_name,
            server_version,
            server_title,
            protocol_version,
            manifest_sha,
            tools,
            more_pages,
        ))
    };

    let outcome = timeout(MCP_PROBE_TIMEOUT, probe_fut).await;
    drop(stdin);
    drop(reader);
    reap_stdio_mcp_child(&mut child, &mut pg_guard).await;

    let stderr_tail = drain_stderr_tail_bounded(stderr_task, secrets).await;
    let duration_ms = elapsed_ms(started);

    match outcome {
        Ok(Ok((
            server_name,
            server_version,
            server_title,
            protocol_version,
            manifest_sha,
            tools,
            more_pages,
        ))) => {
            let result_json = json!({
                "ok": true,
                "durationMs": duration_ms,
                "server": {
                    "name": server_name,
                    "version": server_version,
                    "title": server_title,
                },
                "protocolVersion": protocol_version,
                "toolCount": tools.len(),
                "morePages": more_pages,
                "tools": tools,
            });
            McpProbeOutcome {
                ok: true,
                error: None,
                tool_manifest_sha256: Some(manifest_sha),
                discovered_tools: tools,
                result_json,
            }
        }
        Ok(Err((stage, err))) => {
            let safe_err = scrub_secret_output(&err, secrets);
            McpProbeOutcome {
                ok: false,
                error: Some(safe_err.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(
                    duration_ms,
                    stage,
                    &safe_err,
                    false,
                    stderr_tail.as_deref(),
                ),
            }
        }
        Err(_) => {
            let msg = format!("MCP probe timed out after {}s", MCP_PROBE_TIMEOUT.as_secs());
            McpProbeOutcome {
                ok: false,
                error: Some(msg.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(
                    duration_ms,
                    "timeout",
                    &msg,
                    true,
                    stderr_tail.as_deref(),
                ),
            }
        }
    }
}

type HttpMcpInitInfo = (
    String,
    String,
    Option<String>,
    Option<String>,
    Vec<(String, String)>,
);

fn verify_jsonrpc_reply_id(reply: &Value, expected_id: u64) -> Result<(), String> {
    if reply.get("id").and_then(Value::as_u64) == Some(expected_id) {
        Ok(())
    } else {
        Err(format!(
            "JSON-RPC reply id mismatch (expected {expected_id})"
        ))
    }
}

enum McpEndpoint {
    StreamableHttp(Url),
    Sse(SseMcpClient),
}

impl McpEndpoint {
    async fn open(
        kind: crate::providers::ExternalMcpHttpKind,
        url: &Url,
        headers: &[(String, String)],
    ) -> Result<Self, McpHttpPostError> {
        match kind {
            crate::providers::ExternalMcpHttpKind::StreamableHttp => {
                Ok(Self::StreamableHttp(url.clone()))
            }
            crate::providers::ExternalMcpHttpKind::Sse => {
                Ok(Self::Sse(SseMcpClient::connect(url, headers).await?))
            }
        }
    }

    async fn request(
        &self,
        headers: &[(String, String)],
        body: &Value,
    ) -> Result<(Value, Option<String>), McpHttpPostError> {
        match self {
            Self::StreamableHttp(url) => post_mcp_jsonrpc_with_status(url, headers, body).await,
            Self::Sse(client) => Ok((client.request(body).await?, None)),
        }
    }

    async fn notify(
        &self,
        headers: &[(String, String)],
        body: &Value,
    ) -> Result<(), McpHttpPostError> {
        match self {
            Self::StreamableHttp(url) => post_mcp_jsonrpc_notification(url, headers, body).await,
            Self::Sse(client) => Ok(client.notify(body).await?),
        }
    }
}

async fn post_mcp_jsonrpc_notification(
    url: &Url,
    headers: &[(String, String)],
    body: &Value,
) -> Result<(), McpHttpPostError> {
    validate_http_header_inputs(url, headers).map_err(McpHttpPostError::Other)?;
    match url.scheme() {
        "http" => post_http_jsonrpc_raw_with_status(url, headers, body)
            .await
            .map(|_| ()),
        "https" => {
            let body_json =
                serde_json::to_string(body).map_err(|e| McpHttpPostError::Other(e.to_string()))?;
            let mut full_headers = Vec::with_capacity(headers.len() + 2);
            full_headers.push(("Content-Type".to_string(), "application/json".to_string()));
            full_headers.push((
                "Accept".to_string(),
                "application/json, text/event-stream".to_string(),
            ));
            full_headers.extend_from_slice(headers);
            let (http_status, _) = exec_hardened_https_curl_raw(
                url,
                "POST",
                &full_headers,
                Some(&body_json),
                None,
                MCP_STDIO_MAX_LINE_BYTES,
            )
            .await
            .map_err(McpHttpPostError::Other)?;
            if !(200..300).contains(&http_status) {
                return Err(McpHttpPostError::HttpStatus(http_status));
            }
            Ok(())
        }
        _ => Err(McpHttpPostError::Other(
            "Remote MCP endpoint must use https://".to_string(),
        )),
    }
}

async fn initialize_http_mcp_session_with_status(
    endpoint: &McpEndpoint,
    headers: &[(String, String)],
) -> Result<HttpMcpInitInfo, (&'static str, McpHttpPostError)> {
    let init_req = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": MCP_PROTOCOL_VERSION,
            "capabilities": {},
            "clientInfo": { "name": "agentflow-desk", "version": env!("CARGO_PKG_VERSION") }
        }
    });
    let (init_reply, session_id) = endpoint
        .request(headers, &init_req)
        .await
        .map_err(|e| ("initialize", e))?;
    verify_jsonrpc_reply_id(&init_reply, 1)
        .map_err(|e| ("initialize", McpHttpPostError::Other(e)))?;
    let init_result = unwrap_jsonrpc_result(&init_reply)
        .map_err(|e| ("initialize", McpHttpPostError::Other(e)))?;
    let protocol_version = init_result
        .get("protocolVersion")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let server_info = init_result
        .get("serverInfo")
        .cloned()
        .unwrap_or_else(|| json!({}));
    let server_name = server_info
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("mcp-server")
        .to_string();
    let server_version = server_info
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("0.0.0")
        .to_string();
    let server_title = server_info
        .get("title")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let mut session_headers = headers.to_vec();
    if let Some(sid) = session_id {
        session_headers.push(("Mcp-Session-Id".to_string(), sid));
    }
    let notif = json!({
        "jsonrpc": "2.0",
        "method": "notifications/initialized",
        "params": {}
    });
    endpoint
        .notify(&session_headers, &notif)
        .await
        .map_err(|e| ("initialize", e))?;
    Ok((
        server_name,
        server_version,
        server_title,
        protocol_version,
        session_headers,
    ))
}

async fn initialize_http_mcp_session(
    endpoint: &McpEndpoint,
    headers: &[(String, String)],
) -> Result<HttpMcpInitInfo, (&'static str, String)> {
    initialize_http_mcp_session_with_status(endpoint, headers)
        .await
        .map_err(|(stage, err)| (stage, err.to_message()))
}

async fn list_http_raw_tools_with_status(
    endpoint: &McpEndpoint,
    session_headers: &[(String, String)],
) -> Result<(Vec<Value>, bool), (&'static str, McpHttpPostError)> {
    let mut tools = Vec::new();
    let mut cursor: Option<String> = None;
    for (next_id, page) in (2u64..).zip(0..MCP_MAX_TOOL_PAGES) {
        let params = match &cursor {
            Some(c) => json!({ "cursor": c }),
            None => json!({}),
        };
        let list_req = json!({
            "jsonrpc": "2.0",
            "id": next_id,
            "method": "tools/list",
            "params": params,
        });
        let (list_reply, _) = endpoint
            .request(session_headers, &list_req)
            .await
            .map_err(|e| ("tools_list", e))?;
        verify_jsonrpc_reply_id(&list_reply, next_id)
            .map_err(|e| ("tools_list", McpHttpPostError::Other(e)))?;
        let list_result = unwrap_jsonrpc_result(&list_reply)
            .map_err(|e| ("tools_list", McpHttpPostError::Other(e)))?;
        cursor = collect_bounded_tool_page(&mut tools, &list_result, page)
            .map_err(|(stage, msg)| (stage, McpHttpPostError::Other(msg)))?;
        if cursor.is_none() {
            break;
        }
    }
    Ok((tools, false))
}

async fn list_http_raw_tools(
    endpoint: &McpEndpoint,
    session_headers: &[(String, String)],
) -> Result<(Vec<Value>, bool), (&'static str, String)> {
    list_http_raw_tools_with_status(endpoint, session_headers)
        .await
        .map_err(|(stage, err)| (stage, err.to_message()))
}

async fn probe_http_mcp(
    spec: &Value,
    secrets: &BTreeMap<String, String>,
    started: Instant,
) -> McpProbeOutcome {
    probe_http_mcp_with_oauth(spec, secrets, started, None).await
}

fn replace_or_push_auth_header(headers: &mut Vec<(String, String)>, value: String) {
    headers.retain(|(k, _)| !k.eq_ignore_ascii_case("authorization"));
    headers.push(("Authorization".to_string(), value));
}

fn record_bundle_redaction_values(
    values: &mut BTreeSet<String>,
    bundle: Option<&McpOAuthTokenBundle>,
) {
    if let Some(b) = bundle {
        if !b.access_token.is_empty() {
            values.insert(b.access_token.clone());
        }
        if let Some(ref rt) = b.refresh_token
            && !rt.is_empty()
        {
            values.insert(rt.clone());
        }
        if let Some(ref cs) = b.client_secret
            && !cs.is_empty()
        {
            values.insert(cs.clone());
        }
    }
}

fn collect_redaction_value_set(
    base: &BTreeMap<String, String>,
    initial_bundle: Option<&McpOAuthTokenBundle>,
    current_bundle: Option<&McpOAuthTokenBundle>,
) -> BTreeSet<String> {
    let mut set = BTreeSet::new();
    for v in base.values() {
        if !v.is_empty() {
            set.insert(v.clone());
        }
    }
    record_bundle_redaction_values(&mut set, initial_bundle);
    record_bundle_redaction_values(&mut set, current_bundle);
    set
}

fn scrub_secret_set(raw: &str, values: &BTreeSet<String>) -> String {
    let ordered: Vec<String> = values.iter().filter(|s| !s.is_empty()).cloned().collect();
    let redacted = redact_exact_secrets(raw, &ordered);
    redact_sensitive_text(&redacted)
}

fn scrub_json_value(val: &mut Value, values: &BTreeSet<String>) {
    match val {
        Value::String(s) => {
            *s = scrub_secret_set(s, values);
        }
        Value::Array(arr) => {
            for item in arr {
                scrub_json_value(item, values);
            }
        }
        Value::Object(map) => {
            let old = std::mem::take(map);
            for (k, mut v) in old {
                let clean_k = scrub_secret_set(&k, values);
                scrub_json_value(&mut v, values);
                map.insert(clean_k, v);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

fn scrub_normalized_tool_envelope(tool: &mut Value, values: &BTreeSet<String>) {
    let Some(map) = tool.as_object_mut() else {
        scrub_json_value(tool, values);
        return;
    };
    let old = std::mem::take(map);
    for (k, mut v) in old {
        let clean_k = match k.as_str() {
            "name" | "description" | "inputSchema" | "annotations" => k,
            _ => scrub_secret_set(&k, values),
        };
        scrub_json_value(&mut v, values);
        map.insert(clean_k, v);
    }
}

enum ProbeHttpError {
    Failed {
        stage: &'static str,
        message: String,
        error_code: Option<&'static str>,
    },
    TimedOut,
}

async fn execute_http_probe_once(
    kind: crate::providers::ExternalMcpHttpKind,
    parsed: &Url,
    headers: &[(String, String)],
) -> Result<
    (String, String, Option<String>, Option<String>, Vec<Value>),
    (&'static str, McpHttpPostError),
> {
    let endpoint = McpEndpoint::open(kind, parsed, headers)
        .await
        .map_err(|err| ("initialize", err))?;
    let (server_name, server_version, server_title, protocol_version, list_headers) =
        initialize_http_mcp_session_with_status(&endpoint, headers).await?;
    let (tools, _more_pages) = list_http_raw_tools_with_status(&endpoint, &list_headers).await?;
    Ok((
        server_name,
        server_version,
        server_title,
        protocol_version,
        tools,
    ))
}

struct HttpProbeOAuthContext<'a> {
    install: &'a Value,
    vault: Option<&'a ServerVault>,
    vault_arc: Option<Arc<ServerVault>>,
    initial_bundle: Option<McpOAuthTokenBundle>,
    current_bundle: McpOAuthTokenBundle,
}

async fn probe_http_mcp_with_oauth(
    spec: &Value,
    secrets: &BTreeMap<String, String>,
    started: Instant,
    oauth_ctx: Option<HttpProbeOAuthContext<'_>>,
) -> McpProbeOutcome {
    let Some(raw_url) = spec
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        let msg = "HTTP MCP spec requires a non-empty url".to_string();
        return McpProbeOutcome {
            ok: false,
            error: Some(msg.clone()),
            tool_manifest_sha256: None,
            discovered_tools: Vec::new(),
            result_json: err_result_json(
                elapsed_ms(started),
                "config_validation",
                &msg,
                false,
                None,
            ),
        };
    };

    let parsed = match validate_mcp_http_url(raw_url) {
        Ok(u) => u,
        Err(msg) => {
            return McpProbeOutcome {
                ok: false,
                error: Some(msg.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(
                    elapsed_ms(started),
                    "config_validation",
                    &msg,
                    false,
                    None,
                ),
            };
        }
    };

    let initial_bundle = oauth_ctx
        .as_ref()
        .and_then(|ctx| ctx.initial_bundle.clone());
    let mut current_bundle = oauth_ctx.as_ref().map(|ctx| ctx.current_bundle.clone());
    let mut redaction_values =
        collect_redaction_value_set(secrets, initial_bundle.as_ref(), current_bundle.as_ref());
    let mut headers = match user_http_headers(spec, secrets, current_bundle.as_ref()) {
        Ok(headers) => headers,
        Err(msg) => {
            let safe_err = scrub_secret_set(&msg, &redaction_values);
            return McpProbeOutcome {
                ok: false,
                error: Some(safe_err.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(
                    elapsed_ms(started),
                    "config_validation",
                    &safe_err,
                    false,
                    None,
                ),
            };
        }
    };

    let kind = http_kind_for_transport(spec["type"].as_str().unwrap_or_default());
    let probe_res = {
        let mut retried_401 = false;
        loop {
            let step = timeout(
                MCP_PROBE_TIMEOUT,
                execute_http_probe_once(kind, &parsed, &headers),
            )
            .await;
            match step {
                Ok(Ok(ok)) => break Ok(ok),
                Err(_) => break Err(ProbeHttpError::TimedOut),
                Ok(Err((stage, McpHttpPostError::HttpStatus(401)))) => {
                    if !retried_401
                        && let Some(ctx) = oauth_ctx.as_ref()
                        && let Some(ref bundle) = current_bundle
                    {
                        retried_401 = true;
                        let refresh_res = match ctx.vault_arc.clone() {
                            Some(arc) => {
                                refresh_install_oauth_token_for_stale_arc(
                                    ctx.install,
                                    Some(arc),
                                    &bundle.access_token,
                                )
                                .await
                            }
                            None => {
                                refresh_install_oauth_token_for_stale(
                                    ctx.install,
                                    ctx.vault,
                                    &bundle.access_token,
                                )
                                .await
                            }
                        };
                        match refresh_res {
                            Ok((new_bundle, _)) => {
                                record_bundle_redaction_values(
                                    &mut redaction_values,
                                    Some(&new_bundle),
                                );
                                replace_or_push_auth_header(
                                    &mut headers,
                                    format_oauth_auth_header(&new_bundle),
                                );
                                if let Err(msg) = validate_http_header_inputs(&parsed, &headers) {
                                    break Err(ProbeHttpError::Failed {
                                        stage: "config_validation",
                                        message: msg,
                                        error_code: None,
                                    });
                                }
                                current_bundle = Some(new_bundle);
                                continue;
                            }
                            Err(err) => {
                                break Err(ProbeHttpError::Failed {
                                    stage: "oauth_refresh",
                                    message: err.safe_message().to_string(),
                                    error_code: Some(err.code()),
                                });
                            }
                        }
                    }
                    let error_code = current_bundle
                        .is_some()
                        .then_some("mcp_oauth_reauth_required");
                    break Err(ProbeHttpError::Failed {
                        stage,
                        message: "HTTP status 401 Unauthorized".to_string(),
                        error_code,
                    });
                }
                Ok(Err((stage, post_err))) => {
                    break Err(ProbeHttpError::Failed {
                        stage,
                        message: post_err.to_message(),
                        error_code: None,
                    });
                }
            }
        }
    };

    let duration_ms = elapsed_ms(started);
    match probe_res {
        Ok((server_name, server_version, server_title, protocol_version, raw_tools)) => {
            let manifest_sha = compute_raw_tool_manifest_sha256(&raw_tools);
            let safe_server_name = scrub_secret_set(&server_name, &redaction_values);
            let safe_server_version = scrub_secret_set(&server_version, &redaction_values);
            let safe_server_title = server_title
                .as_deref()
                .map(|t| scrub_secret_set(t, &redaction_values));
            let safe_protocol_version = protocol_version
                .as_deref()
                .map(|p| scrub_secret_set(p, &redaction_values));
            let mut tools: Vec<Value> = raw_tools
                .iter()
                .map(|item| normalize_discovered_tool(item, Some(&redaction_values)))
                .collect();
            for tool in &mut tools {
                scrub_normalized_tool_envelope(tool, &redaction_values);
            }
            let result_json = json!({
                "ok": true,
                "durationMs": elapsed_ms(started),
                "server": {
                    "name": safe_server_name,
                    "version": safe_server_version,
                    "title": safe_server_title,
                },
                "protocolVersion": safe_protocol_version,
                "toolCount": tools.len(),
                "morePages": false,
                "tools": tools,
            });
            McpProbeOutcome {
                ok: true,
                error: None,
                tool_manifest_sha256: Some(manifest_sha),
                discovered_tools: tools,
                result_json,
            }
        }
        Err(ProbeHttpError::Failed {
            stage,
            message,
            error_code,
        }) => {
            let safe_err = scrub_secret_set(&message, &redaction_values);
            let mut result_json = err_result_json(duration_ms, stage, &safe_err, false, None);
            if let Some(code) = error_code
                && let Some(obj) = result_json.as_object_mut()
            {
                obj.insert("errorCode".to_string(), Value::String(code.to_string()));
            }
            let stored_err = error_code.map_or_else(|| safe_err.clone(), ToString::to_string);
            McpProbeOutcome {
                ok: false,
                error: Some(stored_err),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json,
            }
        }
        Err(ProbeHttpError::TimedOut) => {
            let msg = format!(
                "MCP HTTP probe timed out after {}s",
                MCP_PROBE_TIMEOUT.as_secs()
            );
            McpProbeOutcome {
                ok: false,
                error: Some(msg.clone()),
                tool_manifest_sha256: None,
                discovered_tools: Vec::new(),
                result_json: err_result_json(elapsed_ms(started), "timeout", &msg, true, None),
            }
        }
    }
}

struct TempFileGuard {
    path: std::path::PathBuf,
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

fn has_crlf_or_nul(raw: &str) -> bool {
    raw.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
}

fn validate_http_header_pairs(headers: &[(String, String)]) -> Result<(), String> {
    for (k, v) in headers {
        if k.is_empty()
            || has_crlf_or_nul(k)
            || k.bytes()
                .any(|b| b.is_ascii_whitespace() || b == b':' || b.is_ascii_control())
        {
            return Err("Invalid HTTP header name".to_string());
        }
        if v.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f) {
            return Err("HTTP header value contains forbidden control characters".to_string());
        }
    }
    Ok(())
}

fn validate_user_http_headers(headers: &[(String, String)]) -> Result<(), String> {
    crate::providers::check_mcp_user_header_names(headers.iter().map(|(name, _)| name))?;
    validate_http_header_pairs(headers)
}

fn user_http_headers(
    spec: &Value,
    secrets: &BTreeMap<String, String>,
    oauth: Option<&McpOAuthTokenBundle>,
) -> Result<Vec<(String, String)>, String> {
    let mut headers: Vec<(String, String)> =
        collect_spec_string_map(spec, "headers", &mut Vec::new())
            .into_iter()
            .collect();
    for (name, value) in secrets {
        if value.trim().is_empty() {
            continue;
        }
        headers.push(if name.eq_ignore_ascii_case("authorization") {
            let value = if value.contains(' ') {
                value.clone()
            } else {
                format!("Bearer {value}")
            };
            ("Authorization".to_string(), value)
        } else {
            (name.clone(), value.clone())
        });
    }
    if let Some(bundle) = oauth {
        headers.push((
            "Authorization".to_string(),
            format_oauth_auth_header(bundle),
        ));
    }
    validate_user_http_headers(&headers)?;
    Ok(headers)
}

pub fn check_oauth_is_only_authorization(install: &Value) -> Result<(), RouteErr> {
    let oauth_header = "Authorization".to_string();
    let configured = [
        install.pointer("/specWithoutSecrets/headers"),
        install.get("vaultRefs"),
    ]
    .into_iter()
    .flatten()
    .filter_map(Value::as_object)
    .flat_map(Map::keys)
    .filter(|name| !is_reserved_oauth_ref_key(name));
    crate::providers::check_mcp_user_header_names(configured.chain([&oauth_header]))
        .map_err(|msg| (400, "invalid_headers", msg))
}

fn validate_http_header_inputs(url: &Url, headers: &[(String, String)]) -> Result<(), String> {
    if has_crlf_or_nul(url.as_str()) {
        return Err("MCP URL contains forbidden control characters".to_string());
    }
    validate_http_header_pairs(headers)
}

fn escape_curl_config_value(raw: &str) -> Result<String, String> {
    if has_crlf_or_nul(raw) {
        return Err("Curl config value contains forbidden CR/LF/NUL characters".to_string());
    }
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            c if c.is_control() => {
                return Err("Curl config value contains control characters".to_string());
            }
            c => out.push(c),
        }
    }
    Ok(out)
}

fn parse_mcp_http_response_body(bytes: &[u8]) -> Result<Value, String> {
    if let Ok(parsed) = serde_json::from_slice::<Value>(bytes) {
        return Ok(parsed);
    }
    let text = String::from_utf8_lossy(bytes);
    let mut fallback: Option<Value> = None;
    for line in text.lines() {
        if let Some(rest) = line.strip_prefix("data:")
            && let Ok(parsed) = serde_json::from_str::<Value>(rest.trim())
        {
            if parsed.get("result").is_some() || parsed.get("error").is_some() {
                return Ok(parsed);
            }
            if fallback.is_none() {
                fallback = Some(parsed);
            }
        }
    }
    fallback.ok_or_else(|| "HTTP MCP server returned non-JSON body".to_string())
}

fn sanitize_mcp_session_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 256 || has_crlf_or_nul(trimmed) {
        return None;
    }
    Some(trimmed.to_string())
}

fn parse_mcp_session_id_from_header_dump(raw: &str) -> Option<String> {
    let mut found: Option<String> = None;
    for line in raw.lines() {
        if let Some((name, val)) = line.split_once(':')
            && name.trim().eq_ignore_ascii_case("mcp-session-id")
            && let Some(clean) = sanitize_mcp_session_id(val)
        {
            found = Some(clean);
        }
    }
    found
}

fn allow_loopback_http_policy() -> bool {
    cfg!(any(test, feature = "test-support")) || std::env::var("AFDESK_TEST").as_deref() == Ok("1")
}

async fn resolve_and_validate_https_target_ip(
    url: &Url,
    allow_loopback: bool,
) -> Result<Option<(String, u16, IpAddr)>, String> {
    let port = url.port_or_known_default().ok_or("URL missing port")?;
    let Some(Host::Domain(dom)) = url.host() else {
        return Ok(None);
    };
    let resolved = tokio::net::lookup_host((dom, port))
        .await
        .map_err(|e| format!("DNS resolution failed for MCP endpoint: {e}"))?;
    let mut first_ip: Option<IpAddr> = None;
    for sock in resolved {
        let ip = sock.ip();
        let blocked = match ip {
            IpAddr::V4(v4) => {
                if v4.is_loopback() {
                    !(allow_loopback && dom.eq_ignore_ascii_case("localhost"))
                } else {
                    is_non_public_ipv4(v4)
                }
            }
            IpAddr::V6(v6) => {
                if v6.is_loopback() {
                    !(allow_loopback && dom.eq_ignore_ascii_case("localhost"))
                } else {
                    is_non_public_ipv6(v6)
                }
            }
        };
        if blocked {
            return Err(
                "Resolved MCP endpoint IP is private or loopback and blocked by SSRF policy"
                    .to_string(),
            );
        }
        if first_ip.is_none() {
            first_ip = Some(ip);
        }
    }
    let ip = first_ip.ok_or_else(|| "DNS resolution returned no addresses".to_string())?;
    Ok(Some((dom.to_string(), port, ip)))
}

enum McpHttpPostError {
    HttpStatus(u16),
    Other(String),
}

impl From<SseMcpError> for McpHttpPostError {
    fn from(err: SseMcpError) -> Self {
        match err {
            SseMcpError::HttpStatus(code) => Self::HttpStatus(code),
            SseMcpError::Failed(message) => Self::Other(message),
        }
    }
}

impl McpHttpPostError {
    fn to_message(&self) -> String {
        match self {
            Self::HttpStatus(code) => format!("HTTP status {code}"),
            Self::Other(msg) => msg.clone(),
        }
    }
}

async fn post_mcp_jsonrpc_with_status(
    url: &Url,
    headers: &[(String, String)],
    body: &Value,
) -> Result<(Value, Option<String>), McpHttpPostError> {
    validate_http_header_inputs(url, headers).map_err(McpHttpPostError::Other)?;
    match url.scheme() {
        "http" => post_http_jsonrpc_with_status(url, headers, body).await,
        "https" => post_https_jsonrpc_via_curl_with_status(url, headers, body).await,
        _ => Err(McpHttpPostError::Other(
            "Remote MCP endpoint must use https://".to_string(),
        )),
    }
}

fn build_hardened_https_curl_args_with_limit(
    pinned_dns: Option<&(String, u16, IpAddr)>,
    max_response_bytes: usize,
) -> Vec<String> {
    let mut args = vec![
        "-q".to_string(),
        "-sS".to_string(),
        "--proto".to_string(),
        "=https".to_string(),
        "--max-redirs".to_string(),
        "0".to_string(),
        "--noproxy".to_string(),
        "*".to_string(),
        "--connect-timeout".to_string(),
        "5".to_string(),
        "--max-time".to_string(),
        MCP_HTTPS_MAX_TIME_SECS.to_string(),
        "--max-filesize".to_string(),
        max_response_bytes.to_string(),
        "-w".to_string(),
        "\n%{http_code}".to_string(),
        "--config".to_string(),
        "-".to_string(),
    ];
    if let Some((dom, port, ip)) = pinned_dns {
        let formatted_ip = match ip {
            IpAddr::V4(v4) => v4.to_string(),
            IpAddr::V6(v6) => format!("[{v6}]"),
        };
        args.push("--resolve".to_string());
        args.push(format!("{dom}:{port}:{formatted_ip}"));
    }
    args
}

#[cfg(test)]
fn build_hardened_https_curl_args(pinned_dns: Option<&(String, u16, IpAddr)>) -> Vec<String> {
    build_hardened_https_curl_args_with_limit(pinned_dns, MCP_STDIO_MAX_LINE_BYTES)
}

async fn exec_hardened_https_curl_raw(
    url: &Url,
    http_method: &str,
    headers: &[(String, String)],
    body_json: Option<&str>,
    header_dump_path: Option<&std::path::Path>,
    max_response_bytes: usize,
) -> Result<(u16, Vec<u8>), String> {
    let allow_loopback = allow_loopback_http_policy();
    let pinned_dns = resolve_and_validate_https_target_ip(url, allow_loopback).await?;

    let mut cfg = String::new();
    cfg.push_str(&format!(
        "url = \"{}\"\n",
        escape_curl_config_value(url.as_str())?
    ));
    cfg.push_str(&format!("request = \"{http_method}\"\n"));
    for (k, v) in headers {
        let escaped_k = escape_curl_config_value(k)?;
        let escaped_v = escape_curl_config_value(v)?;
        cfg.push_str(&format!("header = \"{escaped_k}: {escaped_v}\"\n"));
    }
    if let Some(raw_body) = body_json {
        cfg.push_str(&format!(
            "data-raw = \"{}\"\n",
            escape_curl_config_value(raw_body)?
        ));
    }

    let mut cmd = Command::new("curl");
    cmd.env_clear()
        .args(build_hardened_https_curl_args_with_limit(
            pinned_dns.as_ref(),
            max_response_bytes,
        ))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(hdr_path) = header_dump_path {
        cmd.arg("-D").arg(hdr_path);
    }

    for safe_key in [
        "PATH",
        "SYSTEMROOT",
        "SSL_CERT_FILE",
        "SSL_CERT_DIR",
        "CURL_CA_BUNDLE",
    ] {
        if let Some(val) = std::env::var_os(safe_key) {
            cmd.env(safe_key, val);
        }
    }
    crate::vault::scrub_child_command_env(&mut cmd);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to spawn HTTPS transport (curl): {e}"))?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cfg.as_bytes())
            .await
            .map_err(|e| format!("Failed to write HTTPS request config: {e}"))?;
        drop(stdin);
    }

    let stdout_pipe = child
        .stdout
        .take()
        .ok_or_else(|| "HTTPS transport stdout unavailable".to_string())?;
    let stderr_pipe = child
        .stderr
        .take()
        .ok_or_else(|| "HTTPS transport stderr unavailable".to_string())?;

    let max_stdout = (max_response_bytes + 64) as u64;
    let stdout_fut = async move {
        let mut buf = Vec::new();
        stdout_pipe
            .take(max_stdout)
            .read_to_end(&mut buf)
            .await
            .map_err(|e| format!("HTTPS stdout read failed: {e}"))?;
        Ok::<Vec<u8>, String>(buf)
    };
    let stderr_fut = async move {
        let mut buf = Vec::new();
        stderr_pipe
            .take(max_response_bytes.min(MCP_STDERR_TAIL_BYTES) as u64)
            .read_to_end(&mut buf)
            .await
            .map_err(|e| format!("HTTPS stderr read failed: {e}"))?;
        Ok::<Vec<u8>, String>(buf)
    };

    let (stdout_bytes, stderr_bytes) = tokio::try_join!(stdout_fut, stderr_fut)?;
    let status = child
        .wait()
        .await
        .map_err(|e| format!("HTTPS transport wait failed: {e}"))?;

    if stdout_bytes.len() > max_response_bytes + 16 {
        return Err("HTTPS response exceeded size limit".to_string());
    }
    if !status.success() {
        let err_tail = String::from_utf8_lossy(&stderr_bytes).trim().to_string();
        if err_tail.is_empty() {
            return Err(format!("HTTPS transport exited with status {status}"));
        }
        return Err(format!("HTTPS transport failed: {err_tail}"));
    }

    let split_pos = stdout_bytes
        .iter()
        .rposition(|&b| b == b'\n')
        .ok_or_else(|| "HTTPS transport missing HTTP status marker".to_string())?;
    let body_bytes = stdout_bytes[..split_pos].to_vec();
    if body_bytes.len() > max_response_bytes {
        return Err("HTTPS response exceeded size limit".to_string());
    }
    let status_str = String::from_utf8_lossy(&stdout_bytes[split_pos + 1..]);
    let http_status: u16 = status_str
        .trim()
        .parse()
        .map_err(|_| format!("Invalid HTTPS status code '{}'", status_str.trim()))?;
    Ok((http_status, body_bytes))
}

async fn exec_hardened_https_curl(
    url: &Url,
    http_method: &str,
    headers: &[(String, String)],
    body_json: Option<&str>,
    header_dump_path: Option<&std::path::Path>,
) -> Result<Vec<u8>, String> {
    let (http_status, body_bytes) = exec_hardened_https_curl_raw(
        url,
        http_method,
        headers,
        body_json,
        header_dump_path,
        MCP_STDIO_MAX_LINE_BYTES,
    )
    .await?;
    if !(200..300).contains(&http_status) {
        return Err(format!("HTTP status {http_status}"));
    }
    Ok(body_bytes)
}

async fn post_https_jsonrpc_via_curl_with_status(
    url: &Url,
    headers: &[(String, String)],
    body: &Value,
) -> Result<(Value, Option<String>), McpHttpPostError> {
    let body_json =
        serde_json::to_string(body).map_err(|e| McpHttpPostError::Other(e.to_string()))?;
    let mut full_headers = Vec::with_capacity(headers.len() + 2);
    full_headers.push(("Content-Type".to_string(), "application/json".to_string()));
    full_headers.push((
        "Accept".to_string(),
        "application/json, text/event-stream".to_string(),
    ));
    full_headers.extend_from_slice(headers);

    let header_dump_path = std::env::temp_dir().join(format!(
        "af-mcp-https-hdr-{}-{}.txt",
        std::process::id(),
        new_uuid()
    ));
    let _header_guard = TempFileGuard {
        path: header_dump_path.clone(),
    };

    let (http_status, body_bytes) = exec_hardened_https_curl_raw(
        url,
        "POST",
        &full_headers,
        Some(&body_json),
        Some(&header_dump_path),
        MCP_STDIO_MAX_LINE_BYTES,
    )
    .await
    .map_err(McpHttpPostError::Other)?;
    if !(200..300).contains(&http_status) {
        return Err(McpHttpPostError::HttpStatus(http_status));
    }

    let session_id = std::fs::read_to_string(&header_dump_path)
        .ok()
        .and_then(|raw| parse_mcp_session_id_from_header_dump(&raw));
    let parsed = parse_mcp_http_response_body(&body_bytes).map_err(McpHttpPostError::Other)?;
    Ok((parsed, session_id))
}

async fn http_get_loopback_bytes(url: &Url) -> Result<Vec<u8>, String> {
    let host = url.host_str().ok_or("URL missing host")?;
    let port = url.port_or_known_default().ok_or("URL missing port")?;
    let addr = format!("{host}:{port}");
    let stream = TcpStream::connect(&addr)
        .await
        .map_err(|e| format!("HTTP connect failed: {e}"))?;
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| format!("HTTP handshake failed: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let path_and_query = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let req = Request::builder()
        .method(Method::GET)
        .uri(path_and_query)
        .header(HOST, format!("{host}:{port}"))
        .header(ACCEPT, "application/json")
        .body(Full::new(bytes::Bytes::new()))
        .map_err(|e| format!("Invalid HTTP request: {e}"))?;
    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| format!("HTTP send failed: {e}"))?;
    let status = resp.status();
    let bytes = Limited::new(resp.into_body(), MCP_STDIO_MAX_LINE_BYTES)
        .collect()
        .await
        .map_err(|e| format!("HTTP read failed or exceeded size limit: {e}"))?
        .to_bytes();
    if !status.is_success() {
        return Err(format!("HTTP status {status}"));
    }
    Ok(bytes.to_vec())
}

fn strip_valid_template_placeholders(raw: &str) -> Option<String> {
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(start) = rest.find("{{") {
        let prefix = &rest[..start];
        if prefix.contains("}}") {
            return None;
        }
        out.push_str(prefix);
        let after_open = &rest[start + 2..];
        let end = after_open.find("}}")?;
        let key = &after_open[..end];
        if key.is_empty()
            || !key
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        {
            return None;
        }
        rest = &after_open[end + 2..];
    }
    if rest.contains("}}") {
        return None;
    }
    out.push_str(rest);
    Some(out)
}

fn is_disallowed_remote_stdio_shell(cmd: &str) -> bool {
    matches!(
        cmd.to_ascii_lowercase().as_str(),
        "sh" | "bash"
            | "zsh"
            | "dash"
            | "ksh"
            | "csh"
            | "tcsh"
            | "fish"
            | "pwsh"
            | "cmd"
            | "cmd.exe"
            | "powershell"
            | "powershell.exe"
    )
}

fn validate_remote_stdio_template(id: &str, obj: &Map<String, Value>) -> Result<(), RouteErr> {
    let tmpl = obj
        .get("commandTemplate")
        .and_then(Value::as_object)
        .ok_or_else(|| {
            (
                422,
                "invalid_remote_catalog",
                format!("Catalog entry '{id}' stdio entry missing commandTemplate object"),
            )
        })?;
    let cmd = tmpl.get("command").and_then(Value::as_str).unwrap_or("");
    if cmd.trim().is_empty()
        || cmd != cmd.trim()
        || cmd.bytes().any(|b| b.is_ascii_whitespace())
        || cmd.contains('/')
        || cmd.contains('\\')
        || cmd.contains("..")
        || cmd.contains("{{")
        || cmd.contains("}}")
        || contains_shell_metacharacters(cmd)
        || is_disallowed_remote_stdio_shell(cmd)
    {
        return Err((
            422,
            "invalid_remote_catalog",
            format!("Catalog entry '{id}' contains invalid stdio command"),
        ));
    }
    if let Some(args_val) = tmpl.get("args")
        && !args_val.is_null()
    {
        let Some(args) = args_val.as_array() else {
            return Err((
                422,
                "invalid_remote_catalog",
                format!("Catalog entry '{id}' stdio args must be an array"),
            ));
        };
        for arg in args {
            let valid = arg
                .as_str()
                .and_then(strip_valid_template_placeholders)
                .is_some_and(|stripped| !contains_shell_metacharacters(&stripped));
            if !valid {
                return Err((
                    422,
                    "invalid_remote_catalog",
                    format!("Catalog entry '{id}' contains unsafe stdio arg"),
                ));
            }
        }
    }
    if let Some(env_val) = tmpl.get("env")
        && !env_val.is_null()
    {
        let Some(env_obj) = env_val.as_object() else {
            return Err((
                422,
                "invalid_remote_catalog",
                format!("Catalog entry '{id}' stdio env must be a JSON object"),
            ));
        };
        for (k, v) in env_obj {
            if k.is_empty()
                || k.bytes()
                    .any(|b| b.is_ascii_whitespace() || b == b'=' || b.is_ascii_control())
            {
                return Err((
                    422,
                    "invalid_remote_catalog",
                    format!("Catalog entry '{id}' contains invalid stdio env key"),
                ));
            }
            let valid_val = v
                .as_str()
                .and_then(strip_valid_template_placeholders)
                .is_some_and(|stripped| !has_crlf_or_nul(&stripped));
            if !valid_val {
                return Err((
                    422,
                    "invalid_remote_catalog",
                    format!("Catalog entry '{id}' contains invalid stdio env value"),
                ));
            }
        }
    }
    Ok(())
}

fn validate_remote_catalog_entry(
    entry: &Value,
    seen_ids: &mut std::collections::HashSet<String>,
) -> Result<(), (u16, &'static str, String)> {
    let obj = entry.as_object().ok_or_else(|| {
        (
            422,
            "invalid_remote_catalog",
            "Remote catalog entry must be a JSON object".to_string(),
        )
    })?;
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| is_valid_mcp_id(s))
        .ok_or_else(|| {
            (
                422,
                "invalid_remote_catalog",
                "Remote catalog entry id must match ^[a-z0-9][a-z0-9-]{1,62}$".to_string(),
            )
        })?;
    if !seen_ids.insert(id.to_string()) {
        return Err((
            422,
            "invalid_remote_catalog",
            format!("Duplicate catalog entry id '{id}'"),
        ));
    }
    for req_key in ["name", "titleKo", "publisher"] {
        if obj
            .get(req_key)
            .and_then(Value::as_str)
            .map(str::trim)
            .is_none_or(str::is_empty)
        {
            return Err((
                422,
                "invalid_remote_catalog",
                format!("Catalog entry '{id}' missing required field '{req_key}'"),
            ));
        }
    }
    let trust_ok = matches!(
        obj.get("trustTier").and_then(Value::as_str),
        Some("verified_official" | "verified_partner" | "community_pinned")
    );
    let cat_ok = matches!(
        obj.get("category").and_then(Value::as_str),
        Some(
            "dev_code"
                | "docs_knowledge"
                | "collab_messenger"
                | "data_db"
                | "browser_qa"
                | "cloud_infra"
        )
    );
    let transport = obj.get("transport").and_then(Value::as_str);
    let transport_ok = matches!(transport, Some("stdio" | "streamable-http" | "sse"));
    let compat_ok = matches!(
        obj.get("hostCompat").and_then(Value::as_str),
        Some("local_mac" | "cloud_vm" | "both")
    );
    let risk_ok = matches!(
        obj.get("riskTier").and_then(Value::as_str),
        Some("read_only" | "mutating_requires_approval")
    );
    if !(trust_ok && cat_ok && transport_ok && compat_ok && risk_ok) {
        return Err((
            422,
            "invalid_remote_catalog",
            format!("Catalog entry '{id}' has unsupported enum field"),
        ));
    }
    match obj.get("pinnedPackage") {
        Some(Value::Object(pkg)) => {
            let ver = pkg
                .get("exactVersion")
                .and_then(Value::as_str)
                .unwrap_or("");
            if !is_pinned_exact_version(ver) {
                return Err((
                    422,
                    "unpinned_version",
                    format!("Catalog entry '{id}' must pin exact package version"),
                ));
            }
        }
        Some(v) if !v.is_null() => {
            return Err((
                422,
                "invalid_remote_catalog",
                format!("Catalog entry '{id}' pinnedPackage must be a JSON object"),
            ));
        }
        None | Some(Value::Null) if transport == Some("stdio") => {
            return Err((
                422,
                "unpinned_version",
                format!("Catalog entry '{id}' stdio entry requires pinnedPackage"),
            ));
        }
        _ => {}
    }
    if transport == Some("stdio") {
        validate_remote_stdio_template(id, obj)?;
    }
    if matches!(transport, Some("streamable-http" | "sse")) {
        let raw_url = obj
            .get("urlTemplate")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                (
                    422,
                    "invalid_remote_catalog",
                    format!("Catalog entry '{id}' HTTP/SSE entry missing urlTemplate"),
                )
            })?;
        if raw_url.contains("{{") || raw_url.contains("}}") {
            let valid_template =
                strip_valid_template_placeholders(raw_url).is_some_and(|stripped| {
                    raw_url.starts_with("https://")
                        && !raw_url.bytes().any(|b| b.is_ascii_whitespace())
                        && !contains_shell_metacharacters(&stripped)
                });
            if !valid_template {
                return Err((
                    422,
                    "invalid_remote_catalog",
                    format!("Catalog entry '{id}' contains invalid urlTemplate"),
                ));
            }
        } else {
            validate_mcp_http_url(raw_url).map_err(|msg| (422, "invalid_remote_catalog", msg))?;
        }
    }
    Ok(())
}

fn ensure_registry_host_allowed(url: &Url, allowed_hosts: &[String]) -> Result<(), RouteErr> {
    let host = url.host_str().unwrap_or_default().trim_end_matches('.');
    if allowed_hosts.is_empty() || allowed_hosts.iter().any(|allowed| allowed == host) {
        return Ok(());
    }
    Err((
        403,
        "remote_registry_host_not_allowed",
        format!(
            "Remote catalog host '{host}' is not in the allowed list (mcp.remoteRegistryHosts). Allowed hosts: {}",
            allowed_hosts.join(", ")
        ),
    ))
}

/// Fetches, digest-verifies, validates, and caches a remote MCP marketplace catalog (`P1-post`).
pub async fn refresh_remote_catalog(
    cache: &McpRemoteCatalogCache,
    body: &Value,
    allowed_hosts: &[String],
) -> Result<Value, RouteErr> {
    let Some(obj) = body.as_object() else {
        return Err((
            400,
            "invalid_request",
            "Refresh request body must be a JSON object".to_string(),
        ));
    };
    for key in obj.keys() {
        if key != "url" && key != "expectedSha256" {
            return Err((
                400,
                "invalid_request",
                format!("Unexpected field '{key}' in refresh request"),
            ));
        }
    }
    let raw_url = obj
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| (400, "invalid_url", "url is required".to_string()))?;
    let expected_sha = match obj.get("expectedSha256") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.len() != 64
                || !trimmed
                    .bytes()
                    .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
            {
                return Err((
                    400,
                    "invalid_sha256",
                    "expectedSha256 must be 64 lowercase hex characters".to_string(),
                ));
            }
            Some(trimmed.to_string())
        }
        Some(_) => {
            return Err((
                400,
                "invalid_sha256",
                "expectedSha256 must be a lowercase SHA-256 hex string".to_string(),
            ));
        }
    };

    let url = validate_mcp_http_url(raw_url).map_err(|msg| (400, "invalid_url", msg))?;
    ensure_registry_host_allowed(&url, allowed_hosts)?;
    let fetch_res = match url.scheme() {
        "https" => {
            exec_hardened_https_curl(
                &url,
                "GET",
                &[("Accept".to_string(), "application/json".to_string())],
                None,
                None,
            )
            .await
        }
        "http" => http_get_loopback_bytes(&url).await,
        _ => Err("Remote catalog URL must use https://".to_string()),
    };
    let raw_bytes = fetch_res.map_err(|msg| {
        (
            502,
            "remote_catalog_fetch_failed",
            redact_sensitive_text(&msg),
        )
    })?;

    if let Some(expected) = expected_sha {
        let actual = sha256_lower_hex(&raw_bytes);
        if !bool::from(actual.as_bytes().ct_eq(expected.as_bytes())) {
            return Err((
                422,
                "remote_catalog_hash_mismatch",
                "Remote catalog SHA-256 mismatch".to_string(),
            ));
        }
    }

    let parsed: Value = serde_json::from_slice(&raw_bytes).map_err(|e| {
        (
            422,
            "invalid_remote_catalog",
            format!("Invalid remote catalog JSON: {e}"),
        )
    })?;
    let Some(root) = parsed.as_object() else {
        return Err((
            422,
            "invalid_remote_catalog",
            "Remote catalog payload must be a JSON object".to_string(),
        ));
    };
    if root.get("schemaVersion").and_then(Value::as_u64) != Some(1) {
        return Err((
            422,
            "invalid_remote_catalog",
            "Remote catalog schemaVersion must be 1".to_string(),
        ));
    }
    let Some(entries_arr) = root.get("entries").and_then(Value::as_array) else {
        return Err((
            422,
            "invalid_remote_catalog",
            "Remote catalog missing entries array".to_string(),
        ));
    };
    if entries_arr.is_empty() || entries_arr.len() > 200 {
        return Err((
            422,
            "invalid_remote_catalog",
            "Remote catalog entries must contain between 1 and 200 items".to_string(),
        ));
    }
    let mut seen_ids = std::collections::HashSet::new();
    for entry in entries_arr {
        validate_remote_catalog_entry(entry, &mut seen_ids)?;
    }

    let normalized_entries: Vec<Value> = entries_arr
        .iter()
        .map(af_desk_db::write::normalize_mcp_catalog_entry_effective_surface)
        .collect();
    let updated_at = now_ms();
    let count = normalized_entries.len();
    cache.store(normalized_entries, updated_at);
    Ok(json!({
        "ok": true,
        "count": count,
        "source": "remote_cached",
        "updatedAt": updated_at,
    }))
}

#[cfg(test)]
async fn post_http_jsonrpc(
    url: &Url,
    headers: &[(String, String)],
    body: &Value,
) -> Result<(Value, Option<String>), String> {
    post_http_jsonrpc_with_status(url, headers, body)
        .await
        .map_err(|e| e.to_message())
}

async fn post_http_jsonrpc_raw_with_status(
    url: &Url,
    headers: &[(String, String)],
    body: &Value,
) -> Result<(Vec<u8>, Option<String>), McpHttpPostError> {
    let host = url
        .host_str()
        .ok_or_else(|| McpHttpPostError::Other("URL missing host".to_string()))?;
    let port = url
        .port_or_known_default()
        .ok_or_else(|| McpHttpPostError::Other("URL missing port".to_string()))?;
    let addr = format!("{host}:{port}");
    let stream = TcpStream::connect(&addr)
        .await
        .map_err(|e| McpHttpPostError::Other(format!("HTTP connect failed: {e}")))?;
    let (mut sender, conn) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|e| McpHttpPostError::Other(format!("HTTP handshake failed: {e}")))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let path_and_query = match url.query() {
        Some(q) => format!("{}?{q}", url.path()),
        None => url.path().to_string(),
    };
    let payload = serde_json::to_vec(body).map_err(|e| McpHttpPostError::Other(e.to_string()))?;
    let mut req_builder = Request::builder()
        .method(Method::POST)
        .uri(path_and_query)
        .header(HOST, format!("{host}:{port}"))
        .header(CONTENT_TYPE, "application/json")
        .header(ACCEPT, "application/json, text/event-stream");
    for (k, v) in headers {
        req_builder = req_builder.header(k.as_str(), v.as_str());
    }
    let req = req_builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .map_err(|e| McpHttpPostError::Other(format!("Invalid HTTP request: {e}")))?;
    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| McpHttpPostError::Other(format!("HTTP send failed: {e}")))?;
    let status = resp.status();
    let session_id = resp
        .headers()
        .get("mcp-session-id")
        .and_then(|v| v.to_str().ok())
        .and_then(sanitize_mcp_session_id);
    let bytes = Limited::new(resp.into_body(), MCP_STDIO_MAX_LINE_BYTES)
        .collect()
        .await
        .map_err(|e| {
            McpHttpPostError::Other(format!("HTTP read failed or exceeded size limit: {e}"))
        })?
        .to_bytes();
    if !status.is_success() {
        return Err(McpHttpPostError::HttpStatus(status.as_u16()));
    }
    Ok((bytes.to_vec(), session_id))
}

async fn post_http_jsonrpc_with_status(
    url: &Url,
    headers: &[(String, String)],
    body: &Value,
) -> Result<(Value, Option<String>), McpHttpPostError> {
    let (bytes, session_id) = post_http_jsonrpc_raw_with_status(url, headers, body).await?;
    let parsed = parse_mcp_http_response_body(&bytes).map_err(McpHttpPostError::Other)?;
    Ok((parsed, session_id))
}

fn validate_mcp_http_url(raw: &str) -> Result<Url, String> {
    validate_mcp_http_url_with_policy(raw, allow_loopback_http_policy())
}

fn validate_mcp_http_url_with_policy(raw: &str, allow_loopback: bool) -> Result<Url, String> {
    let url = Url::parse(raw).map_err(|_| "Invalid MCP endpoint URL".to_string())?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("MCP URL must not embed credentials".to_string());
    }
    let host = url
        .host()
        .ok_or_else(|| "MCP URL missing host".to_string())?;
    let is_explicit_loopback = match &host {
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
        Host::Domain(dom) => dom.eq_ignore_ascii_case("localhost"),
    };
    match url.scheme() {
        "https" => {}
        "http" if allow_loopback && is_explicit_loopback => {}
        _ => return Err("Remote MCP endpoint must use https://".to_string()),
    }
    match host {
        Host::Ipv4(ip) => {
            if ip.is_loopback() {
                if !allow_loopback {
                    return Err("Loopback MCP endpoint blocked by SSRF policy".to_string());
                }
            } else if is_non_public_ipv4(ip) {
                return Err("Private or link-local MCP IP blocked by SSRF policy".to_string());
            }
        }
        Host::Ipv6(ip) => {
            if ip.is_loopback() {
                if !allow_loopback {
                    return Err("Loopback MCP endpoint blocked by SSRF policy".to_string());
                }
            } else if is_non_public_ipv6(ip) {
                return Err("Private or link-local MCP IPv6 blocked by SSRF policy".to_string());
            }
        }
        Host::Domain(dom) => {
            let lower = dom.to_ascii_lowercase();
            let trimmed = lower.trim_end_matches('.');
            if trimmed.is_empty() {
                return Err("Invalid MCP endpoint host".to_string());
            }
            if trimmed == "localhost" {
                if !allow_loopback || lower != "localhost" {
                    return Err("Loopback MCP host blocked by SSRF policy".to_string());
                }
            } else if trimmed.ends_with(".localhost")
                || trimmed.ends_with(".local")
                || trimmed.ends_with(".internal")
                || trimmed.ends_with(".ts.net")
                || trimmed.parse::<IpAddr>().is_ok()
            {
                return Err("Local/internal MCP host blocked by SSRF policy".to_string());
            }
        }
    }
    Ok(url)
}

fn is_non_public_ipv4(ip: Ipv4Addr) -> bool {
    ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_unspecified()
        || (ip.octets()[0] == 100 && (ip.octets()[1] & 0b1100_0000) == 64)
}

fn is_non_public_ipv6(ip: Ipv6Addr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.to_ipv4_mapped().is_some_and(is_non_public_ipv4)
        || (ip.segments()[0] & 0xfe00) == 0xfc00
        || (ip.segments()[0] & 0xffc0) == 0xfe80
}

pub(crate) fn redact_exact_secrets(text: &str, secrets: &[String]) -> String {
    const SENTINEL: &str = "[REDACTED]";
    let mut ordered: Vec<&str> = secrets
        .iter()
        .map(String::as_str)
        .filter(|s| !s.is_empty())
        .collect();
    ordered.sort_by_key(|s| std::cmp::Reverse(s.len()));
    ordered.dedup();
    if ordered.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        let rest = &text[i..];
        let matched = ordered
            .iter()
            .copied()
            .find(|needle| rest.starts_with(*needle));
        let at_sentinel = rest.starts_with(SENTINEL);
        if let Some(needle) = matched
            && (!at_sentinel || needle.len() >= SENTINEL.len())
        {
            out.push_str(SENTINEL);
            i += needle.len();
            continue;
        }
        if at_sentinel {
            out.push_str(SENTINEL);
            i += SENTINEL.len();
            continue;
        }
        let Some(ch) = rest.chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn scrub_output_json_value(value: &mut Value, secrets: &[String]) {
    match value {
        Value::String(s) => {
            *s = scrub_text_with_secrets(s, secrets);
        }
        Value::Array(arr) => {
            for item in arr {
                scrub_output_json_value(item, secrets);
            }
        }
        Value::Object(map) => {
            let entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            for (k, mut v) in entries {
                let clean_key = scrub_text_with_secrets(&k, secrets);
                scrub_output_json_value(&mut v, secrets);
                map.insert(clean_key, v);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}

pub fn scrub_text_with_secrets(raw: &str, secrets: &[String]) -> String {
    redact_exact_secrets(&redact_sensitive_text_untruncated(raw), secrets)
}

fn scrub_secret_output(raw: &str, secrets: &BTreeMap<String, String>) -> String {
    let values: Vec<String> = secrets.values().cloned().collect();
    redact_exact_secrets(&redact_sensitive_text(raw), &values)
}

fn scrub_secret_output_untruncated(raw: &str, secrets: &BTreeMap<String, String>) -> String {
    let values: Vec<String> = secrets.values().cloned().collect();
    scrub_text_with_secrets(raw, &values)
}

fn is_json_schema_keyword(key: &str) -> bool {
    matches!(
        key,
        "type"
            | "properties"
            | "patternProperties"
            | "required"
            | "items"
            | "prefixItems"
            | "enum"
            | "const"
            | "additionalProperties"
            | "unevaluatedProperties"
            | "description"
            | "title"
            | "default"
            | "examples"
            | "format"
            | "pattern"
            | "minLength"
            | "maxLength"
            | "minimum"
            | "maximum"
            | "exclusiveMinimum"
            | "exclusiveMaximum"
            | "multipleOf"
            | "minItems"
            | "maxItems"
            | "uniqueItems"
            | "minProperties"
            | "maxProperties"
            | "anyOf"
            | "oneOf"
            | "allOf"
            | "not"
            | "if"
            | "then"
            | "else"
            | "dependentRequired"
            | "dependentSchemas"
            | "propertyNames"
            | "contains"
            | "minContains"
            | "maxContains"
            | "$schema"
            | "$id"
            | "$ref"
            | "$defs"
            | "definitions"
            | "nullable"
    )
}

fn scrub_schema_value_recursive(value: &mut Value, secrets: &[String]) -> Result<(), String> {
    match value {
        Value::String(s) => {
            *s = scrub_text_with_secrets(s, secrets);
            Ok(())
        }
        Value::Array(arr) => {
            for item in arr {
                scrub_schema_value_recursive(item, secrets)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            let entries: Vec<(String, Value)> = std::mem::take(map).into_iter().collect();
            for (k, mut v) in entries {
                if is_json_schema_keyword(&k) {
                    if matches!(
                        k.as_str(),
                        "properties"
                            | "patternProperties"
                            | "$defs"
                            | "definitions"
                            | "dependentRequired"
                            | "dependentSchemas"
                    ) && let Value::Object(child_map) = &mut v
                    {
                        for (ck, cv) in child_map.iter_mut() {
                            if scrub_text_with_secrets(ck, secrets) != *ck {
                                return Err(
                                    "MCP tool schema contains a secret inside a structural key"
                                        .to_string(),
                                );
                            }
                            scrub_schema_value_recursive(cv, secrets)?;
                        }
                        map.insert(k, v);
                        continue;
                    }
                    scrub_schema_value_recursive(&mut v, secrets)?;
                    map.insert(k, v);
                } else {
                    if scrub_text_with_secrets(&k, secrets) != k {
                        return Err("MCP tool schema contains a secret inside a key".to_string());
                    }
                    scrub_schema_value_recursive(&mut v, secrets)?;
                    map.insert(k, v);
                }
            }
            Ok(())
        }
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

fn strip_ascii_prefix_ignore_case<'a>(raw: &'a str, prefix: &str) -> Option<&'a str> {
    let head = raw.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        raw.get(prefix.len()..)
    } else {
        None
    }
}

fn truncate_utf8_with_marker(text: &str, max_bytes: usize) -> String {
    const MARKER: &str = "\n[truncated]";
    if text.len() <= max_bytes {
        return text.to_string();
    }
    if max_bytes <= MARKER.len() {
        return MARKER[..max_bytes].to_string();
    }
    let budget = max_bytes - MARKER.len();
    let mut end = budget;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}{MARKER}", &text[..end])
}

fn collect_server_secret_values(
    server: &crate::providers::ExternalMcpServer,
) -> BTreeMap<String, String> {
    let mut secrets = BTreeMap::new();
    match &server.transport {
        crate::providers::ExternalMcpTransport::Stdio {
            env,
            secret_env_keys,
            ..
        } => {
            for key in secret_env_keys {
                if let Some(val) = env.get(key)
                    && !val.is_empty()
                {
                    secrets.insert(key.clone(), val.clone());
                }
            }
        }
        crate::providers::ExternalMcpTransport::Http {
            headers,
            secret_header_keys,
            ..
        } => {
            for key in secret_header_keys {
                if let Some(val) = headers.get(key)
                    && !val.is_empty()
                {
                    secrets.insert(key.clone(), val.clone());
                    for prefix in ["Bearer ", "Basic "] {
                        if let Some(rest) = strip_ascii_prefix_ignore_case(val, prefix) {
                            let token = rest.trim();
                            if !token.is_empty() {
                                secrets.insert(format!("{key}#token"), token.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    secrets
}

pub fn collect_external_mcp_secret_values(
    servers: &[crate::providers::ExternalMcpServer],
) -> Vec<String> {
    let mut values = Vec::new();
    for server in servers {
        for val in collect_server_secret_values(server).into_values() {
            if !val.is_empty() && !values.contains(&val) {
                values.push(val);
            }
        }
    }
    values.sort_by_key(|s| std::cmp::Reverse(s.len()));
    values
}

async fn write_jsonrpc_line(
    stdin: &mut tokio::process::ChildStdin,
    payload: &Value,
) -> Result<(), String> {
    let mut line = serde_json::to_vec(payload).map_err(|e| e.to_string())?;
    line.push(b'\n');
    stdin
        .write_all(&line)
        .await
        .map_err(|e| format!("Failed to write JSON-RPC request: {e}"))?;
    stdin
        .flush()
        .await
        .map_err(|e| format!("Failed to flush JSON-RPC request: {e}"))
}

async fn read_bounded_line(
    reader: &mut BufReader<tokio::process::ChildStdout>,
    max_bytes: usize,
) -> Result<Option<Vec<u8>>, String> {
    let mut line = Vec::new();
    loop {
        let buf = reader
            .fill_buf()
            .await
            .map_err(|e| format!("Failed to read MCP stdout: {e}"))?;
        if buf.is_empty() {
            return if line.is_empty() {
                Ok(None)
            } else {
                Ok(Some(line))
            };
        }
        if let Some(pos) = buf.iter().position(|&b| b == b'\n') {
            let take_len = pos + 1;
            if line.len().saturating_add(take_len) > max_bytes {
                return Err("MCP server response line exceeded safety cap".to_string());
            }
            line.extend_from_slice(&buf[..take_len]);
            reader.consume(take_len);
            return Ok(Some(line));
        }
        let avail = buf.len();
        if line.len().saturating_add(avail) > max_bytes {
            return Err("MCP server response line exceeded safety cap".to_string());
        }
        line.extend_from_slice(buf);
        reader.consume(avail);
    }
}

async fn read_jsonrpc_reply(
    reader: &mut BufReader<tokio::process::ChildStdout>,
    expected_id: u64,
) -> Result<Value, String> {
    for _ in 0..MCP_STDIO_MAX_SKIP_LINES {
        let Some(line) = read_bounded_line(reader, MCP_STDIO_MAX_LINE_BYTES).await? else {
            return Err("MCP server closed stdout before replying".to_string());
        };
        let text = String::from_utf8_lossy(&line);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        if val.get("id").and_then(Value::as_u64) == Some(expected_id) {
            return Ok(val);
        }
    }
    Err("MCP server produced too many non-matching stdout lines".to_string())
}

fn unwrap_jsonrpc_result(reply: &Value) -> Result<Value, String> {
    if let Some(err) = reply.get("error") {
        let code = err.get("code").and_then(Value::as_i64).unwrap_or(0);
        let msg = err
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("JSON-RPC error");
        return Err(format!("JSON-RPC error ({code}): {msg}"));
    }
    reply
        .get("result")
        .cloned()
        .ok_or_else(|| "JSON-RPC reply missing result".to_string())
}

fn normalize_discovered_tool(item: &Value, redaction_values: Option<&BTreeSet<String>>) -> Value {
    let raw_name = item
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("unnamed_tool");
    let name = match redaction_values {
        Some(values) => scrub_secret_set(raw_name, values),
        None => raw_name.to_string(),
    };
    let description =
        item.get("description")
            .and_then(Value::as_str)
            .map(|d| match redaction_values {
                Some(values) => scrub_secret_set(d, values),
                None => redact_sensitive_text(d),
            });
    json!({
        "name": name,
        "description": description,
    })
}

fn canonicalize_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut sorted: Vec<(&str, &Value)> =
                map.iter().map(|(k, v)| (k.as_str(), v)).collect();
            sorted.sort_unstable_by_key(|(k, _)| *k);
            let mut out = Map::with_capacity(sorted.len());
            for (k, v) in sorted {
                out.insert(k.to_string(), canonicalize_json_value(v));
            }
            Value::Object(out)
        }
        Value::Array(arr) => Value::Array(arr.iter().map(canonicalize_json_value).collect()),
        other => other.clone(),
    }
}

pub fn compute_raw_tool_manifest_sha256(tools: &[Value]) -> String {
    let mut entries: Vec<(String, String, String)> = tools
        .iter()
        .map(|t| {
            let name = t
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let description = t
                .get("description")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let schema = t
                .get("inputSchema")
                .map(canonicalize_json_value)
                .unwrap_or(Value::Null);
            let schema_json = serde_json::to_string(&schema).unwrap_or_default();
            (name, description, schema_json)
        })
        .collect();
    entries.sort_unstable();
    let canonical = serde_json::to_string(&entries).unwrap_or_default();
    sha256_lower_hex(canonical.as_bytes())
}

fn resolve_catalog_spec(
    entry: &Value,
    config_values: &BTreeMap<String, String>,
) -> Result<(Value, String), (u16, &'static str, String)> {
    let transport = entry
        .get("transport")
        .and_then(Value::as_str)
        .unwrap_or("stdio");

    let mut effective_config = BTreeMap::new();
    if let Some(fields) = entry.get("configFields").and_then(Value::as_array) {
        for field in fields {
            let Some(key) = field.get("key").and_then(Value::as_str) else {
                continue;
            };
            let required = field
                .get("required")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let default_val = field
                .get("defaultValue")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let provided = config_values
                .get(key)
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            match provided.or(default_val) {
                Some(val) => {
                    if contains_shell_metacharacters(val) {
                        return Err((
                            400,
                            "invalid_config_value",
                            format!("Config field '{key}' contains forbidden shell metacharacters"),
                        ));
                    }
                    effective_config.insert(key.to_string(), val.to_string());
                }
                None if required => {
                    return Err((
                        400,
                        "missing_required_config",
                        format!("Required config field '{key}' is missing"),
                    ));
                }
                None => {}
            }
        }
    }

    let pinned_version = entry
        .get("pinnedPackage")
        .and_then(|p| p.get("exactVersion"))
        .and_then(Value::as_str)
        .unwrap_or("1.0.0")
        .to_string();
    if !is_pinned_exact_version(&pinned_version) {
        return Err((
            400,
            "unpinned_version",
            "Catalog entry version must be strictly pinned".to_string(),
        ));
    }

    if transport == "stdio" {
        let tmpl = entry.get("commandTemplate").ok_or_else(|| {
            (
                400,
                "invalid_catalog_entry",
                "stdio catalog entry missing commandTemplate".to_string(),
            )
        })?;
        let command = tmpl
            .get("command")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                (
                    400,
                    "invalid_catalog_entry",
                    "commandTemplate.command must be non-empty".to_string(),
                )
            })?;
        if contains_shell_metacharacters(command)
            || command.bytes().any(|b| b.is_ascii_whitespace())
        {
            return Err((
                400,
                "invalid_command",
                "Command must not contain whitespace or shell metacharacters".to_string(),
            ));
        }
        let mut resolved_args = Vec::new();
        if let Some(args) = tmpl.get("args").and_then(Value::as_array) {
            for arg in args {
                let raw = arg.as_str().unwrap_or("");
                let sub = substitute_template(raw, &effective_config)?;
                if contains_shell_metacharacters(&sub) {
                    return Err((
                        400,
                        "invalid_arg",
                        "Resolved argument contains forbidden shell metacharacters".to_string(),
                    ));
                }
                resolved_args.push(sub);
            }
        }
        let mut spec = json!({
            "type": "stdio",
            "command": command,
            "args": resolved_args,
        });
        if let Some(env_obj) = tmpl.get("env").and_then(Value::as_object) {
            let mut clean_env = Map::new();
            for (k, v) in env_obj {
                if let Some(s) = v.as_str() {
                    clean_env.insert(
                        k.clone(),
                        Value::String(substitute_template(s, &effective_config)?),
                    );
                }
            }
            if !clean_env.is_empty() {
                spec["env"] = Value::Object(clean_env);
            }
        }
        Ok((spec, pinned_version))
    } else {
        let raw_url = entry
            .get("urlTemplate")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                (
                    400,
                    "invalid_catalog_entry",
                    "HTTP/SSE catalog entry missing urlTemplate".to_string(),
                )
            })?;
        let url = substitute_template(raw_url, &effective_config)?;
        validate_mcp_http_url(&url).map_err(|msg| (400, "invalid_url", msg))?;
        let spec_type = if transport == "sse" { "sse" } else { "http" };
        Ok((
            json!({
                "type": spec_type,
                "url": url,
            }),
            pinned_version,
        ))
    }
}

fn substitute_template(
    raw: &str,
    config: &BTreeMap<String, String>,
) -> Result<String, (u16, &'static str, String)> {
    let mut out = raw.to_string();
    for (k, v) in config {
        let needle = format!("{{{{{k}}}}}");
        out = out.replace(&needle, v);
    }
    if out.contains("{{") && out.contains("}}") {
        return Err((
            400,
            "missing_required_config",
            "Unresolved template placeholder in MCP configuration".to_string(),
        ));
    }
    Ok(out)
}

fn canonical_mcp_transport(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "stdio" => Some("stdio"),
        "http" | "streamable-http" => Some("streamable-http"),
        "sse" => Some("sse"),
        _ => None,
    }
}

fn http_kind_for_transport(raw: &str) -> crate::providers::ExternalMcpHttpKind {
    if canonical_mcp_transport(raw) == Some("sse") {
        crate::providers::ExternalMcpHttpKind::Sse
    } else {
        crate::providers::ExternalMcpHttpKind::StreamableHttp
    }
}

fn spec_type_for_transport(canonical_transport: &str) -> &'static str {
    match canonical_transport {
        "stdio" => "stdio",
        "sse" => "sse",
        _ => "http",
    }
}

fn parse_optional_transport(
    raw: Option<&Value>,
    code: &'static str,
    field: &str,
) -> Result<Option<&'static str>, RouteErr> {
    let Some(val) = raw else {
        return Ok(None);
    };
    if val.is_null() {
        return Ok(None);
    }
    let Some(s) = val.as_str() else {
        return Err((400, code, format!("MCP {field} must be a string")));
    };
    let Some(canon) = canonical_mcp_transport(s) else {
        return Err((400, code, format!("Unsupported MCP {field} '{s}'")));
    };
    Ok(Some(canon))
}

fn secret_target_for_transport(canonical_transport: &str) -> &'static str {
    if canonical_transport == "stdio" {
        "env"
    } else {
        "header"
    }
}

fn normalize_mcp_spec_with_transport(
    spec: &mut Value,
    top_level_transport: Option<&Value>,
) -> Result<&'static str, RouteErr> {
    let Some(obj) = spec.as_object_mut() else {
        return Err((
            400,
            "invalid_spec",
            "MCP spec must be an object".to_string(),
        ));
    };
    let top_kind = parse_optional_transport(top_level_transport, "invalid_transport", "transport")?;
    let spec_kind = parse_optional_transport(obj.get("type"), "invalid_spec", "spec.type")?;
    let effective = match (top_kind, spec_kind) {
        (Some(top), Some(st)) if top != st => {
            return Err((
                400,
                "invalid_spec",
                format!("MCP spec.type '{st}' does not match transport '{top}'"),
            ));
        }
        (Some(top), _) => top,
        (None, Some(st)) => st,
        (None, None) => "stdio",
    };
    obj.insert(
        "type".to_string(),
        Value::String(spec_type_for_transport(effective).to_string()),
    );
    if effective == "stdio" && matches!(obj.get("args"), None | Some(Value::Null)) {
        obj.insert("args".to_string(), json!([]));
    }
    Ok(effective)
}

fn validate_spec_string_map(
    obj: &Map<String, Value>,
    field: &str,
    code: &'static str,
) -> Result<(), (u16, &'static str, String)> {
    let Some(raw) = obj.get(field) else {
        return Ok(());
    };
    let Some(map) = raw.as_object() else {
        return Err((
            400,
            code,
            format!("MCP spec.{field} must be an object of strings"),
        ));
    };
    for (k, v) in map {
        if !v.is_string() {
            return Err((400, code, format!("MCP spec.{field}.{k} must be a string")));
        }
    }
    Ok(())
}

fn validate_spec_safety(spec: &Value) -> Result<(), (u16, &'static str, String)> {
    let Some(obj) = spec.as_object() else {
        return Err((
            400,
            "invalid_spec",
            "MCP spec must be an object".to_string(),
        ));
    };
    let kind = obj.get("type").and_then(Value::as_str).unwrap_or("stdio");
    if kind == "stdio" {
        for forbidden in ["headers", "url"] {
            if obj.get(forbidden).is_some_and(|v| !v.is_null()) {
                return Err((
                    400,
                    "invalid_spec",
                    format!("MCP stdio spec must not include '{forbidden}'"),
                ));
            }
        }
        if let Some(cmd_val) = obj.get("command") {
            let Some(cmd) = cmd_val.as_str() else {
                return Err((
                    400,
                    "invalid_command",
                    "MCP stdio command must be a string".to_string(),
                ));
            };
            if cmd.trim().is_empty()
                || cmd.bytes().any(|b| b.is_ascii_whitespace())
                || contains_shell_metacharacters(cmd)
            {
                return Err((
                    400,
                    "invalid_command",
                    "MCP stdio command must be a single executable without shell metacharacters"
                        .to_string(),
                ));
            }
        }
        if let Some(args_val) = obj.get("args")
            && !args_val.is_null()
        {
            let Some(args) = args_val.as_array() else {
                return Err((
                    400,
                    "invalid_arg",
                    "MCP stdio args must be an array of strings".to_string(),
                ));
            };
            for arg in args {
                let Some(s) = arg.as_str() else {
                    return Err((
                        400,
                        "invalid_arg",
                        "MCP stdio args must be strings".to_string(),
                    ));
                };
                if contains_shell_metacharacters(s) {
                    return Err((
                        400,
                        "invalid_arg",
                        "MCP stdio argument contains forbidden shell metacharacters".to_string(),
                    ));
                }
            }
        }
        validate_spec_string_map(obj, "env", "invalid_env")?;
        if let Some(cwd_val) = obj.get("cwd")
            && !cwd_val.is_null()
        {
            let Some(cwd) = cwd_val.as_str() else {
                return Err((
                    400,
                    "invalid_spec",
                    "MCP stdio cwd must be a string".to_string(),
                ));
            };
            if cwd.trim().is_empty() || cwd.bytes().any(|b| b.is_ascii_control()) {
                return Err((
                    400,
                    "invalid_spec",
                    "MCP stdio cwd must be a non-empty path without control characters".to_string(),
                ));
            }
        }
    } else if matches!(kind, "http" | "streamable-http" | "sse") {
        for forbidden in ["env", "command", "args"] {
            if obj.get(forbidden).is_some_and(|v| !v.is_null()) {
                return Err((
                    400,
                    "invalid_spec",
                    format!("MCP HTTP spec must not include '{forbidden}'"),
                ));
            }
        }
        if let Some(url_val) = obj.get("url") {
            let Some(url) = url_val.as_str() else {
                return Err((
                    400,
                    "invalid_url",
                    "MCP HTTP url must be a string".to_string(),
                ));
            };
            validate_mcp_http_url(url).map_err(|msg| (400, "invalid_url", msg))?;
        }
        validate_spec_string_map(obj, "headers", "invalid_headers")?;
        if let Some(headers_map) = obj.get("headers").and_then(Value::as_object) {
            let header_pairs: Vec<(String, String)> = headers_map
                .iter()
                .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_string())))
                .collect();
            validate_user_http_headers(&header_pairs)
                .map_err(|msg| (400, "invalid_headers", msg))?;
        }
    } else {
        return Err((
            400,
            "invalid_spec",
            format!("Unsupported MCP transport '{kind}'"),
        ));
    }
    Ok(())
}

fn text_has_secret_span(raw: &str) -> bool {
    let scan = af_redact::scan_secret_spans(raw);
    scan.fail_closed || !scan.spans.is_empty()
}

fn extract_sensitive_spec_entries(
    spec: &mut Value,
    canonical_transport: &str,
    secrets: &mut BTreeMap<String, String>,
) -> Result<(), RouteErr> {
    let Some(obj) = spec.as_object_mut() else {
        return Ok(());
    };
    if let Some(url) = obj.get("url").and_then(Value::as_str)
        && text_has_secret_span(url)
    {
        return Err((
            400,
            "invalid_url",
            "비밀 값은 주소(url)에 직접 넣지 말고 secrets로 전달해 주세요.".to_string(),
        ));
    }
    if let Some(args) = obj.get("args").and_then(Value::as_array) {
        for arg in args {
            if let Some(s) = arg.as_str()
                && text_has_secret_span(s)
            {
                return Err((
                    400,
                    "invalid_arg",
                    "비밀 값은 실행 인자(args)에 직접 넣지 말고 secrets로 전달해 주세요."
                        .to_string(),
                ));
            }
        }
    }
    let field = if canonical_transport == "stdio" {
        "env"
    } else {
        "headers"
    };
    let mut remove_field = false;
    if let Some(map) = obj.get_mut(field).and_then(Value::as_object_mut) {
        let mut sensitive_keys = Vec::new();
        for (k, v) in map.iter() {
            let Some(s) = v.as_str() else {
                continue;
            };
            if af_redact::is_sensitive_key_value(k, s)
                || (field == "headers" && af_redact::is_sensitive_header_name(k))
                || text_has_secret_span(s)
            {
                if !s.trim().is_empty() {
                    secrets.entry(k.clone()).or_insert_with(|| s.to_string());
                }
                sensitive_keys.push(k.clone());
            }
        }
        for k in sensitive_keys {
            map.remove(&k);
        }
        remove_field = map.is_empty();
    }
    if remove_field {
        obj.remove(field);
    }
    Ok(())
}

fn store_mcp_secrets_in_vault(
    install_id: &str,
    target: &str,
    secrets: &BTreeMap<String, String>,
    mode: PersistenceMode,
    vault: Option<&ServerVault>,
) -> Result<(Map<String, Value>, Vec<VaultWarning>), RouteErr> {
    let mut refs = Map::new();
    let mut warnings = Vec::new();
    if secrets.is_empty() {
        return Ok((refs, warnings));
    }
    let Some(vault) = vault else {
        return Err((
            500,
            "vault_unavailable",
            "Server secret vault is not initialized".to_string(),
        ));
    };
    let nonce_full = new_uuid().replace('-', "");
    let nonce = &nonce_full[..MCP_VAULT_NONCE_HEX_LEN];
    let mut written_keys: Vec<String> = Vec::new();
    let mut seen_keys: BTreeSet<String> = BTreeSet::new();
    for (name, val) in secrets {
        if !is_valid_mcp_secret_name(name) || is_reserved_oauth_ref_key(name) {
            for key in written_keys {
                if let Err(err) = vault.delete_secret(&key) {
                    eprintln!("warning: failed to rollback MCP vault secret '{key}': {err}");
                }
            }
            return Err((
                400,
                "invalid_secret_name",
                format!("Invalid MCP secret key '{name}'"),
            ));
        }
        if target == "header"
            && let Err(msg) = validate_http_header_pairs(&[(name.clone(), val.clone())])
        {
            for key in written_keys {
                if let Err(err) = vault.delete_secret(&key) {
                    eprintln!("warning: failed to rollback MCP vault secret '{key}': {err}");
                }
            }
            return Err((400, "invalid_headers", msg));
        }
        let trimmed = val.trim();
        if trimmed.is_empty() {
            continue;
        }
        let vault_key = mcp_vault_secret_key(install_id, target, nonce, name);
        if vault_key.len() > MCP_VAULT_MAX_KEY_LEN || !seen_keys.insert(vault_key.clone()) {
            for key in written_keys {
                if let Err(err) = vault.delete_secret(&key) {
                    eprintln!("warning: failed to rollback MCP vault secret '{key}': {err}");
                }
            }
            return Err((
                500,
                "vault_key_collision",
                format!("Failed to allocate unique vault key for MCP secret '{name}'"),
            ));
        }
        let outcome = match vault.set_secret(&vault_key, trimmed, mode) {
            Ok(outcome) => outcome,
            Err(e) => {
                let _ = vault.delete_secret(&vault_key);
                for key in written_keys {
                    if let Err(err) = vault.delete_secret(&key) {
                        eprintln!("warning: failed to rollback MCP vault secret '{key}': {err}");
                    }
                }
                return Err((500, "vault_write_failed", e.to_string()));
            }
        };
        written_keys.push(vault_key.clone());
        if let Some(w) = outcome.warning {
            warnings.push(w);
        }
        refs.insert(name.clone(), Value::String(format!("vault:{vault_key}")));
    }
    Ok((refs, warnings))
}

fn parse_string_map(
    raw: Option<&Value>,
    field: &str,
) -> Result<BTreeMap<String, String>, (u16, &'static str, String)> {
    let mut out = BTreeMap::new();
    let Some(val) = raw else {
        return Ok(out);
    };
    if val.is_null() {
        return Ok(out);
    }
    let Some(obj) = val.as_object() else {
        return Err((
            400,
            "invalid_request",
            format!("Field '{field}' must be an object of strings"),
        ));
    };
    for (k, v) in obj {
        let Some(s) = v.as_str() else {
            return Err((
                400,
                "invalid_request",
                format!("Field '{field}.{k}' must be a string"),
            ));
        };
        out.insert(k.clone(), s.to_string());
    }
    Ok(out)
}

fn parse_string_array(
    raw: Option<&Value>,
    field: &str,
) -> Result<Vec<String>, (u16, &'static str, String)> {
    let Some(val) = raw else {
        return Ok(Vec::new());
    };
    if val.is_null() {
        return Ok(Vec::new());
    }
    let Some(arr) = val.as_array() else {
        return Err((
            400,
            "invalid_request",
            format!("Field '{field}' must be an array of strings"),
        ));
    };
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(s) = item.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err((
                400,
                "invalid_request",
                format!("Field '{field}' entries must be non-empty strings"),
            ));
        };
        out.push(s.to_string());
    }
    Ok(out)
}

fn parse_target_providers(raw: Option<&Value>) -> Result<Vec<String>, (u16, &'static str, String)> {
    let Some(val) = raw else {
        return Ok(crate::providers::SupportedProvider::ALL
            .into_iter()
            .map(|p| p.id().to_string())
            .collect());
    };
    let list = parse_string_array(Some(val), "targetProviders")?;
    let mut normalized = Vec::with_capacity(list.len());
    for p in &list {
        if let Ok(provider) = crate::providers::SupportedProvider::from_id(p) {
            normalized.push(provider.id().to_string());
        } else if let Some(runtime) = crate::direct_api::DirectApiRuntime::from_harness(p) {
            normalized.push(runtime.as_str().to_string());
        } else {
            return Err((
                400,
                "invalid_provider",
                format!("Unsupported targetProvider '{p}'"),
            ));
        }
    }
    Ok(normalized)
}

fn err_result_json(
    duration_ms: u64,
    stage: &str,
    error: &str,
    timed_out: bool,
    stderr_tail: Option<&str>,
) -> Value {
    json!({
        "ok": false,
        "durationMs": duration_ms,
        "stage": stage,
        "error": error,
        "timedOut": timed_out,
        "stderrTail": stderr_tail,
        "note": Value::Null,
    })
}

fn elapsed_ms(started: Instant) -> u64 {
    started.elapsed().as_millis().min(u64::MAX as u128) as u64
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

/// Temporary `0600` Claude `--mcp-config` filename prefix for allowlisted external `mcp_installs`.
pub const EXTERNAL_MCP_FILE_PREFIX: &str = "afdesk-external-mcp";

/// Removes stale `afdesk-external-mcp-*.json` temporary config files left in `<data_dir>/tmp`.
pub fn cleanup_stale_external_mcp_files(data_dir: &Path) -> usize {
    crate::work_items::cleanup_stale_tmp_mcp_files_with_prefix(data_dir, EXTERNAL_MCP_FILE_PREFIX)
}

/// Active per-turn allowlisted external MCP attachment and RAII Claude config guard.
#[derive(Debug)]
pub struct ActiveExternalMcpSession {
    pub attachment: crate::providers::ExternalMcpAttachment,
    _sse_relays: Vec<crate::mcp_sse_relay::SseMcpRelay>,
    _claude_config_guard: Option<crate::readonly_brief_mcp::TempMcpConfigFile>,
}

fn is_protected_external_env_key(key: &str) -> bool {
    if af_vault::is_scrubbed_vault_env_key(key) {
        return true;
    }
    let upper = key.trim().to_ascii_uppercase();
    matches!(upper.as_str(), "PATH" | "HOME" | "TMPDIR" | "TEMP" | "TMP")
        || crate::providers::registered_descriptors()
            .any(|descriptor| descriptor.account_env.profile_dir.env_var_name() == upper)
        || upper.starts_with("LD_")
        || upper.starts_with("DYLD_")
        || upper.starts_with("AFDESK_")
        || upper.starts_with("AF_")
}

pub fn prepare_install_patch_payload(body: &Value) -> Result<Value, RouteErr> {
    let Some(obj) = body.as_object() else {
        return Err((
            400,
            "invalid_request",
            "MCP install patch body must be a JSON object".to_string(),
        ));
    };
    let mut out = Map::new();
    if let Some(enabled_val) = obj.get("enabled") {
        let Some(enabled) = enabled_val.as_bool() else {
            return Err((
                400,
                "invalid_request",
                "Field 'enabled' must be a boolean".to_string(),
            ));
        };
        out.insert("enabled".to_string(), Value::Bool(enabled));
    }
    if let Some(providers_val) = obj.get("targetProviders") {
        if providers_val.is_null() {
            return Err((
                400,
                "invalid_request",
                "Field 'targetProviders' must be an array of strings".to_string(),
            ));
        }
        let providers = parse_target_providers(Some(providers_val))?;
        out.insert("targetProviders".to_string(), json!(providers));
    }
    if let Some(bots_val) = obj.get("targetBotIds") {
        if bots_val.is_null() {
            return Err((
                400,
                "invalid_request",
                "Field 'targetBotIds' must be an array of strings".to_string(),
            ));
        }
        let bots = parse_string_array(Some(bots_val), "targetBotIds")?;
        out.insert("targetBotIds".to_string(), json!(bots));
    }
    Ok(Value::Object(out))
}

fn is_reserved_internal_mcp_server_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if ["afdesk_", "afdesk-", "af_", "af-"]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
    {
        return true;
    }
    matches!(
        lower.as_str(),
        "af" | "afdesk"
            | "afdesk_pm"
            | "afdesk_harness"
            | "afdesk_todo"
            | crate::readonly_brief_mcp::READONLY_BRIEF_SERVER_NAME
            | crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME
            | crate::mcp_contract::INLINE_REPORT_MCP_SERVER_NAME
            | crate::mcp_contract::SIDE_CHAT_DELIVER_MCP_SERVER_NAME
            | crate::mcp_contract::SECRET_REQUEST_MCP_SERVER_NAME
            | crate::lsp_manager::bridge::LSP_BRIDGE_SERVER_NAME
            | crate::skill_mcp::SKILL_MCP_SERVER_NAME
            | crate::qa_mcp::NAME
            | crate::attachment_mcp::SERVER_NAME
            | "agentflow-desk-mcp"
    )
}

fn derive_safe_external_server_name(raw_id: &str, seen: &mut BTreeSet<String>) -> Option<String> {
    let mut base = String::with_capacity(raw_id.len().min(56));
    for ch in raw_id.trim().chars() {
        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
            base.push(ch);
        } else {
            base.push('_');
        }
        if base.len() >= 56 {
            break;
        }
    }
    let trimmed = base.trim_matches('_');
    if trimmed.is_empty() {
        return None;
    }
    let candidate = if is_reserved_internal_mcp_server_name(trimmed)
        || !trimmed.as_bytes()[0].is_ascii_alphanumeric()
    {
        format!("ext_{trimmed}")
    } else {
        trimmed.to_string()
    };
    if seen.insert(candidate.clone()) {
        return Some(candidate);
    }
    for suffix in 2..=64 {
        let numbered = format!("{candidate}_{suffix}");
        if seen.insert(numbered.clone()) {
            return Some(numbered);
        }
    }
    None
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExternalMcpTarget {
    Installed(crate::providers::SupportedProvider),
    DirectApi(crate::direct_api::DirectApiRuntime),
}

impl ExternalMcpTarget {
    fn matches_provider_entry(self, entry: &str) -> bool {
        match self {
            Self::Installed(provider) => {
                crate::providers::SupportedProvider::from_id(entry).ok() == Some(provider)
            }
            Self::DirectApi(runtime) => {
                crate::direct_api::DirectApiRuntime::from_harness(entry) == Some(runtime)
            }
        }
    }

    fn allows_server(
        self,
        permission: crate::providers::ResolvedPermission,
        isolation: crate::providers::IsolationScope,
        risk_tier: &str,
    ) -> bool {
        match self {
            Self::Installed(provider) => {
                permission.allows_external_mcp_server(provider, isolation, risk_tier)
            }
            Self::DirectApi(_) => {
                permission.allows_external_mcp_installs(isolation)
                    && risk_tier.trim().eq_ignore_ascii_case("read_only")
            }
        }
    }
}

fn install_targets_provider(install: &Value, target: ExternalMcpTarget) -> bool {
    install
        .get("targetProviders")
        .and_then(Value::as_array)
        .is_some_and(|entries| {
            entries
                .iter()
                .filter_map(Value::as_str)
                .any(|entry| target.matches_provider_entry(entry))
        })
}

fn install_matches_target_allowlist(
    install: &Value,
    target: ExternalMcpTarget,
    bot_id: Option<&str>,
) -> bool {
    if !install_targets_provider(install, target) {
        return false;
    }
    let target_bots: Vec<&str> = install
        .get("targetBotIds")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .collect()
        })
        .unwrap_or_default();
    match bot_id.map(str::trim).filter(|s| !s.is_empty()) {
        None => target_bots.is_empty(),
        Some(bid) => target_bots.is_empty() || target_bots.contains(&bid),
    }
}

fn resolve_scoped_install_vault_secrets_for_probe(
    install: &Value,
    canonical_transport: &str,
    vault: Option<&ServerVault>,
) -> Result<BTreeMap<String, String>, (&'static str, String)> {
    let mut resolved = BTreeMap::new();
    let Some(refs) = install.get("vaultRefs").and_then(Value::as_object) else {
        return Ok(resolved);
    };
    if refs.is_empty() {
        return Ok(resolved);
    }
    let install_id = install
        .get("installId")
        .and_then(Value::as_str)
        .filter(|s| is_valid_mcp_id(s))
        .ok_or_else(|| {
            (
                "config_validation",
                "MCP installId must be a valid identifier to resolve vault secrets".to_string(),
            )
        })?;
    let owner_confirmed = install.get("ownerConfirmed").and_then(Value::as_bool) == Some(true);
    let expected_target = secret_target_for_transport(canonical_transport);
    let expected_prefix = format!("mcp.{install_id}.{expected_target}.");
    for (env_or_header, vref_val) in refs {
        if is_reserved_oauth_ref_key(env_or_header) {
            continue;
        }
        let Some(vref) = vref_val.as_str() else {
            return Err((
                "config_validation",
                format!("Secret '{env_or_header}' vault reference must be a string"),
            ));
        };
        let Some(secret_key) = vref.strip_prefix("vault:") else {
            return Err((
                "config_validation",
                format!("Secret '{env_or_header}' vault reference must start with 'vault:'"),
            ));
        };
        let expected_field_hash = mcp_vault_field_hash(env_or_header);
        let matches_scoped_format = secret_key
            .strip_prefix(&expected_prefix)
            .and_then(|rest| rest.split_once('.'))
            .is_some_and(|(nonce, suffix)| {
                is_valid_mcp_vault_nonce(nonce) && suffix == expected_field_hash
            });
        let expected_legacy_key = format!(
            "mcp.{install_id}.{}",
            sanitize_mcp_vault_field(env_or_header)
        );
        let matches_legacy_format = owner_confirmed && secret_key == expected_legacy_key;
        if !matches_scoped_format && !matches_legacy_format {
            return Err((
                "config_validation",
                format!(
                    "Secret '{env_or_header}' target does not match transport '{canonical_transport}'"
                ),
            ));
        }
        let Some(secret_val) = vault.and_then(|v| v.get_secret(secret_key)) else {
            return Err((
                "secrets",
                format!(
                    "Missing secret in vault for '{env_or_header}' (re-enter secret or enable persistence)"
                ),
            ));
        };
        resolved.insert(env_or_header.clone(), secret_val.as_str().to_string());
    }
    Ok(resolved)
}

fn resolve_install_vault_secrets(
    install: &Value,
    canonical_transport: &str,
    vault: Option<&ServerVault>,
) -> Option<BTreeMap<String, String>> {
    resolve_scoped_install_vault_secrets_for_probe(install, canonical_transport, vault).ok()
}

fn collect_spec_string_map(
    spec: &Value,
    field: &str,
    raw_keys: &mut Vec<String>,
) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    if let Some(map) = spec.get(field).and_then(Value::as_object) {
        for (k, v) in map {
            raw_keys.push(k.clone());
            if let Some(s) = v.as_str() {
                out.insert(k.clone(), s.to_string());
            }
        }
    }
    out
}

fn build_external_server_from_install(
    install: &Value,
    vault: Option<&ServerVault>,
    seen_names: &mut BTreeSet<String>,
    class_b_off: bool,
) -> Option<crate::providers::ExternalMcpServer> {
    let install_id = install
        .get("installId")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let display_name = install
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(&install_id)
        .to_string();
    let risk_tier = af_desk_db::write::effective_mcp_install_risk_tier(
        install.get("catalogId").and_then(Value::as_str),
        install.get("specWithoutSecrets"),
        install.get("riskTier").and_then(Value::as_str),
    )
    .to_string();
    let mut normalized_spec = install.get("specWithoutSecrets")?.clone();
    let spec_type =
        normalize_mcp_spec_with_transport(&mut normalized_spec, install.get("transport")).ok()?;
    let spec = &normalized_spec;
    if let Err((_, _, reason)) = validate_spec_safety(spec) {
        eprintln!("MCP server {install_id} left out of the turn: {reason}");
        return None;
    }
    let resolved_secrets = resolve_install_vault_secrets(install, spec_type, vault)?;
    let discovered_tools = install
        .get("discoveredTools")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let discovered_tool_names: Vec<String> = discovered_tools
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .collect();
    let server_name = derive_safe_external_server_name(&install_id, seen_names)?;
    let mut raw_keys = Vec::new();

    let (command_or_url, transport) = match spec_type {
        "stdio" => {
            let command = spec
                .get("command")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            let args: Vec<String> = match spec.get("args") {
                None | Some(Value::Null) => Vec::new(),
                Some(Value::Array(arr)) => arr
                    .iter()
                    .map(|v| v.as_str().map(ToString::to_string))
                    .collect::<Option<Vec<String>>>()?,
                Some(_) => return None,
            };
            let mut env: BTreeMap<String, String> =
                collect_spec_string_map(spec, "env", &mut raw_keys)
                    .into_iter()
                    .filter(|(k, _)| !is_protected_external_env_key(k))
                    .collect();
            let mut secret_env_keys = Vec::new();
            for (k, v) in resolved_secrets {
                raw_keys.push(k.clone());
                if !is_protected_external_env_key(&k) {
                    secret_env_keys.push(k.clone());
                    env.insert(k, v);
                }
            }
            let cwd = spec
                .get("cwd")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            (
                command.clone(),
                crate::providers::ExternalMcpTransport::Stdio {
                    command,
                    args,
                    env,
                    secret_env_keys,
                    cwd,
                },
            )
        }
        "http" | "streamable-http" | "sse" => {
            let transport_kind = http_kind_for_transport(spec_type);
            let raw_url = spec
                .get("url")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())?
                .to_string();
            validate_mcp_http_url(&raw_url).ok()?;
            let oauth = if has_oauth_vault_ref(install) {
                let vault_key = resolve_oauth_vault_key(install)?;
                let bundle = load_oauth_bundle_from_vault(vault?, &vault_key)?;
                if bundle.needs_reauth || bundle.expires_at.is_some_and(|exp| exp <= now_ms()) {
                    return None;
                }
                Some(bundle)
            } else {
                None
            };
            let headers: BTreeMap<String, String> =
                user_http_headers(spec, &resolved_secrets, oauth.as_ref())
                    .inspect_err(|reason| {
                        eprintln!("MCP server {install_id} left out of the turn: {reason}");
                    })
                    .ok()?
                    .into_iter()
                    .collect();
            raw_keys.extend(headers.keys().cloned());
            let secret_header_keys = headers
                .keys()
                .filter(|name| spec["headers"].get(name.as_str()).is_none())
                .cloned()
                .collect();
            (
                raw_url.clone(),
                crate::providers::ExternalMcpTransport::Http {
                    transport_kind,
                    url: raw_url,
                    headers,
                    secret_header_keys,
                },
            )
        }
        _ => return None,
    };

    let preflight = crate::mcp_schema_compat::ExternalMcpPreflightInput {
        server_name: &server_name,
        command_or_url: &command_or_url,
        env_or_header_keys: &raw_keys,
        discovered_tools: &discovered_tools,
    };
    crate::mcp_schema_compat::preflight_external_mcp_server_with_class_b_off(
        &preflight,
        class_b_off,
    )
    .ok()?;
    Some(crate::providers::ExternalMcpServer {
        install_id,
        server_name,
        display_name,
        risk_tier,
        discovered_tool_names,
        transport,
    })
}

/// Filters Class A allowlisted (`enabled=1 && last_test_ok=1`) external `mcp_installs` for one turn.
pub fn build_external_mcp_servers_from_installs_with_class_b_off(
    installs: &[Value],
    vault: Option<&ServerVault>,
    provider: crate::providers::SupportedProvider,
    isolation: crate::providers::IsolationScope,
    permission: crate::providers::ResolvedPermission,
    bot_id: Option<&str>,
    class_b_off: bool,
) -> Vec<crate::providers::ExternalMcpServer> {
    build_external_mcp_servers_from_installs_for_target(
        installs,
        vault,
        ExternalMcpTarget::Installed(provider),
        isolation,
        permission,
        bot_id,
        class_b_off,
    )
}

pub fn build_external_mcp_servers_from_installs_for_target(
    installs: &[Value],
    vault: Option<&ServerVault>,
    target: ExternalMcpTarget,
    isolation: crate::providers::IsolationScope,
    permission: crate::providers::ResolvedPermission,
    bot_id: Option<&str>,
    class_b_off: bool,
) -> Vec<crate::providers::ExternalMcpServer> {
    if !permission.allows_external_mcp_installs(isolation) {
        return Vec::new();
    }
    let mut seen_names = BTreeSet::new();
    let mut out = Vec::new();
    for install in installs {
        let enabled = install
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tested_ok = install
            .get("lastTestOk")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !enabled || !tested_ok {
            continue;
        }
        if install.get("ownerConfirmed").and_then(Value::as_bool) != Some(true) {
            continue;
        }
        if !install_matches_target_allowlist(install, target, bot_id) {
            continue;
        }
        let risk_tier = af_desk_db::write::effective_mcp_install_risk_tier(
            install.get("catalogId").and_then(Value::as_str),
            install.get("specWithoutSecrets"),
            install.get("riskTier").and_then(Value::as_str),
        );
        if !target.allows_server(permission, isolation, risk_tier) {
            continue;
        }
        if let Some(srv) =
            build_external_server_from_install(install, vault, &mut seen_names, class_b_off)
        {
            out.push(srv);
        }
    }
    out
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMcpToolDescriptor {
    pub exposed_name: String,
    pub server_name: String,
    pub install_id: String,
    pub remote_name: String,
    pub description: String,
    pub input_schema: Value,
    pub risk_tier: String,
    pub manifest_sha256: String,
    pub schema_sha256: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExternalMcpCallOutcome {
    pub output: String,
    pub is_error: bool,
}

fn sanitize_tool_name_segment(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    let trimmed = out.trim_matches('_');
    if trimmed.is_empty() {
        "tool".to_string()
    } else {
        trimmed.to_string()
    }
}

fn derive_direct_api_mcp_tool_name(
    server_name: &str,
    remote_name: &str,
    seen: &mut BTreeSet<String>,
) -> String {
    const MAX_LEN: usize = 64;
    let safe_server = sanitize_tool_name_segment(server_name);
    let safe_remote = sanitize_tool_name_segment(remote_name);
    let joined = format!("mcp__{safe_server}__{safe_remote}");
    let base = if joined.len() <= MAX_LEN {
        joined
    } else {
        let hash = sha256_lower_hex(format!("{server_name}:{remote_name}").as_bytes());
        format!("{}_{}", &joined[..55], &hash[..8])
    };
    if seen.insert(base.clone()) {
        return base;
    }
    for suffix in 2..=1024 {
        let tag = format!("_{suffix}");
        let prefix_len = base.len().min(MAX_LEN - tag.len());
        let candidate = format!("{}{tag}", &base[..prefix_len]);
        if seen.insert(candidate.clone()) {
            return candidate;
        }
    }
    let fallback_hash =
        sha256_lower_hex(format!("{server_name}:{remote_name}:{}", seen.len()).as_bytes());
    let candidate = format!("mcp_{}", &fallback_hash[..16]);
    seen.insert(candidate.clone());
    candidate
}

fn format_mcp_tool_call_output(
    result: &Value,
    secrets: &BTreeMap<String, String>,
    max_output_bytes: usize,
) -> ExternalMcpCallOutcome {
    let is_error = result
        .get("isError")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let secret_list: Vec<String> = secrets.values().cloned().collect();
    let scrubbed = if let Some(blocks) = result.get("content").and_then(Value::as_array) {
        let mut text_parts = Vec::new();
        let mut all_text = true;
        for block in blocks {
            if block.get("type").and_then(Value::as_str) == Some("text")
                && let Some(text) = block.get("text").and_then(Value::as_str)
            {
                text_parts.push(scrub_text_with_secrets(text, &secret_list));
            } else {
                all_text = false;
                break;
            }
        }
        if all_text && !text_parts.is_empty() {
            text_parts.join("\n")
        } else {
            let mut cloned = result.clone();
            scrub_output_json_value(&mut cloned, &secret_list);
            serde_json::to_string(&cloned).unwrap_or_default()
        }
    } else if let Some(structured) = result.get("structuredContent") {
        let mut cloned = structured.clone();
        scrub_output_json_value(&mut cloned, &secret_list);
        serde_json::to_string(&cloned).unwrap_or_default()
    } else {
        let mut cloned = result.clone();
        scrub_output_json_value(&mut cloned, &secret_list);
        serde_json::to_string(&cloned).unwrap_or_default()
    };
    let bounded = truncate_utf8_with_marker(&scrubbed, max_output_bytes);
    ExternalMcpCallOutcome {
        output: bounded,
        is_error,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovedMcpToolSnapshot {
    pub description: Option<String>,
    pub input_schema: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectApiExternalMcpServer {
    pub server: crate::providers::ExternalMcpServer,
    pub approved_manifest_sha256: Option<String>,
    pub approved_tools: BTreeMap<String, ApprovedMcpToolSnapshot>,
}

fn build_approved_tools_from_install(install: &Value) -> BTreeMap<String, ApprovedMcpToolSnapshot> {
    let mut out = BTreeMap::new();
    let Some(list) = install.get("discoveredTools").and_then(Value::as_array) else {
        return out;
    };
    for item in list {
        let Some(name) = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let input_schema = item.get("inputSchema").filter(|v| v.is_object()).cloned();
        out.insert(
            name.to_string(),
            ApprovedMcpToolSnapshot {
                description,
                input_schema,
            },
        );
    }
    out
}

pub fn direct_api_mcp_install_still_authorized(
    install: &Value,
    runtime: crate::direct_api::DirectApiRuntime,
    bot_id: &str,
    expected_manifest_sha256: Option<&str>,
) -> bool {
    let enabled = install
        .get("enabled")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let tested_ok = install
        .get("lastTestOk")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if !enabled || !tested_ok {
        return false;
    }
    if install.get("ownerConfirmed").and_then(Value::as_bool) != Some(true) {
        return false;
    }
    if !install_matches_target_allowlist(
        install,
        ExternalMcpTarget::DirectApi(runtime),
        Some(bot_id),
    ) {
        return false;
    }
    let risk_tier = af_desk_db::write::effective_mcp_install_risk_tier(
        install.get("catalogId").and_then(Value::as_str),
        install.get("specWithoutSecrets"),
        install.get("riskTier").and_then(Value::as_str),
    );
    if !risk_tier.trim().eq_ignore_ascii_case("read_only") {
        return false;
    }
    let Some(current_manifest) = install
        .get("toolManifestSha256")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    let Some(expected) = expected_manifest_sha256
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return false;
    };
    current_manifest.eq_ignore_ascii_case(expected)
}

fn build_descriptors_from_raw_tools(
    server: &crate::providers::ExternalMcpServer,
    mut raw_tools: Vec<Value>,
    secrets: &BTreeMap<String, String>,
    approved_manifest_sha256: Option<&str>,
    approved_tools: &BTreeMap<String, ApprovedMcpToolSnapshot>,
    seen_names: &mut BTreeSet<String>,
    max_new_tools: usize,
) -> Result<Vec<ExternalMcpToolDescriptor>, String> {
    if !server.is_read_only() {
        return Err("Non-read-only external MCP server is forbidden for direct API".to_string());
    }
    let allowed: BTreeSet<&str> = server
        .discovered_tool_names
        .iter()
        .map(String::as_str)
        .collect();
    if allowed.is_empty() || max_new_tools == 0 {
        return Ok(Vec::new());
    }
    let Some(expected_sha) = approved_manifest_sha256
        .map(str::trim)
        .filter(|s| !s.is_empty())
    else {
        return Err("MCP tool manifest hash is missing; re-test install".to_string());
    };
    let actual_sha = compute_raw_tool_manifest_sha256(&raw_tools);
    if !actual_sha.eq_ignore_ascii_case(expected_sha) {
        return Err("MCP tool manifest drifted from approved hash".to_string());
    }
    raw_tools.retain(|item| {
        item.get("name")
            .and_then(Value::as_str)
            .is_some_and(|name| allowed.contains(name))
    });
    crate::mcp_schema_compat::sanitize_tool_definitions(&mut raw_tools);
    let manifest_sha256 = expected_sha.to_string();
    let secret_list: Vec<String> = secrets.values().cloned().collect();
    let mut out = Vec::with_capacity(raw_tools.len().min(max_new_tools));
    for item in raw_tools {
        let Some(remote_name) = item
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
        else {
            continue;
        };
        let secret_set: BTreeSet<String> = secrets
            .values()
            .filter(|v| !v.is_empty())
            .cloned()
            .collect();
        let live_normalized = normalize_discovered_tool(&item, Some(&secret_set));
        let live_desc = live_normalized.get("description").and_then(Value::as_str);
        let mut input_schema = item
            .get("inputSchema")
            .filter(|v| v.is_object())
            .cloned()
            .unwrap_or_else(|| json!({ "type": "object", "properties": {} }));
        if let Some(approved) = approved_tools.get(&remote_name) {
            if let Some(expected_desc) = approved.description.as_deref()
                && live_desc != Some(expected_desc)
            {
                return Err(format!(
                    "MCP tool '{remote_name}' description drifted from approved manifest"
                ));
            }
            if let Some(expected_schema) = approved.input_schema.as_ref()
                && &input_schema != expected_schema
            {
                return Err(format!(
                    "MCP tool '{remote_name}' schema drifted from approved manifest"
                ));
            }
        }
        if out.len() >= max_new_tools {
            break;
        }
        let description = item
            .get("description")
            .and_then(Value::as_str)
            .map(|d| scrub_text_with_secrets(d, &secret_list))
            .unwrap_or_default();
        scrub_schema_value_recursive(&mut input_schema, &secret_list)?;
        let schema_sha256 = sha256_lower_hex(
            serde_json::to_string(&input_schema)
                .unwrap_or_default()
                .as_bytes(),
        );
        let exposed_name =
            derive_direct_api_mcp_tool_name(&server.server_name, &remote_name, seen_names);
        out.push(ExternalMcpToolDescriptor {
            exposed_name,
            server_name: server.server_name.clone(),
            install_id: server.install_id.clone(),
            remote_name,
            description,
            input_schema,
            risk_tier: server.risk_tier.clone(),
            manifest_sha256: manifest_sha256.clone(),
            schema_sha256,
        });
    }
    Ok(out)
}

pub async fn discover_direct_api_mcp_tools(
    entry: &DirectApiExternalMcpServer,
    discover_timeout: Duration,
    seen_names: &mut BTreeSet<String>,
    max_new_tools: usize,
) -> Result<Vec<ExternalMcpToolDescriptor>, String> {
    let server = &entry.server;
    if !server.is_read_only() {
        return Err("Non-read-only external MCP server is forbidden for direct API".to_string());
    }
    if server.discovered_tool_names.is_empty() || max_new_tools == 0 {
        return Ok(Vec::new());
    }
    let secrets = collect_server_secret_values(server);
    let raw_tools = match &server.transport {
        crate::providers::ExternalMcpTransport::Stdio {
            command,
            args,
            env,
            cwd,
            ..
        } => {
            let mut child =
                spawn_stdio_mcp_child(command, args, env, cwd.as_deref(), false).await?;
            let mut pg_guard =
                crate::process_group::ProcessGroupGuard::new(child.id(), MCP_PROCESS_REAP_GRACE);
            let Some(mut stdin) = child.stdin.take() else {
                reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
                return Err("MCP server stdin pipe unavailable".to_string());
            };
            let Some(stdout) = child.stdout.take() else {
                drop(stdin);
                reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
                return Err("MCP server stdout pipe unavailable".to_string());
            };
            let mut reader = BufReader::new(stdout);
            let list_res = timeout(discover_timeout, async {
                let _ = initialize_stdio_mcp_session(&mut stdin, &mut reader).await?;
                let (tools, _) = list_stdio_raw_tools(&mut stdin, &mut reader).await?;
                Ok::<Vec<Value>, (&'static str, String)>(tools)
            })
            .await;
            drop(stdin);
            drop(reader);
            reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
            match list_res {
                Ok(Ok(tools)) => tools,
                Ok(Err((_stage, err))) => {
                    return Err(scrub_secret_output_untruncated(&err, &secrets));
                }
                Err(_) => return Err("MCP tool discovery timed out".to_string()),
            }
        }
        crate::providers::ExternalMcpTransport::Http {
            transport_kind,
            url,
            headers,
            ..
        } => {
            let parsed = validate_mcp_http_url(url)?;
            let header_pairs: Vec<(String, String)> = headers
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            validate_user_http_headers(&header_pairs)
                .map_err(|err| scrub_secret_output_untruncated(&err, &secrets))?;
            let list_res = timeout(discover_timeout, async {
                let endpoint = McpEndpoint::open(*transport_kind, &parsed, &header_pairs)
                    .await
                    .map_err(|e| ("initialize", e.to_message()))?;
                let (_, _, _, _, session_headers) =
                    initialize_http_mcp_session(&endpoint, &header_pairs).await?;
                let (tools, _) = list_http_raw_tools(&endpoint, &session_headers).await?;
                Ok::<Vec<Value>, (&'static str, String)>(tools)
            })
            .await;
            match list_res {
                Ok(Ok(tools)) => tools,
                Ok(Err((_stage, err))) => {
                    return Err(scrub_secret_output_untruncated(&err, &secrets));
                }
                Err(_) => return Err("MCP HTTP tool discovery timed out".to_string()),
            }
        }
    };
    build_descriptors_from_raw_tools(
        server,
        raw_tools,
        &secrets,
        entry.approved_manifest_sha256.as_deref(),
        &entry.approved_tools,
        seen_names,
        max_new_tools,
    )
}

pub async fn call_external_mcp_tool(
    server: &crate::providers::ExternalMcpServer,
    remote_name: &str,
    arguments: &Value,
    call_timeout: Duration,
    max_output_bytes: usize,
) -> Result<ExternalMcpCallOutcome, String> {
    if !server.is_read_only() {
        return Err("Non-read-only external MCP tool execution is forbidden".to_string());
    }
    if !server
        .discovered_tool_names
        .iter()
        .any(|name| name == remote_name)
    {
        return Err("MCP tool is not in approved discovered tool list".to_string());
    }
    let secrets = collect_server_secret_values(server);
    let call_req = json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "tools/call",
        "params": {
            "name": remote_name,
            "arguments": arguments,
        }
    });
    let result_val = match &server.transport {
        crate::providers::ExternalMcpTransport::Stdio {
            command,
            args,
            env,
            cwd,
            ..
        } => {
            let mut child =
                spawn_stdio_mcp_child(command, args, env, cwd.as_deref(), false).await?;
            let mut pg_guard =
                crate::process_group::ProcessGroupGuard::new(child.id(), MCP_PROCESS_REAP_GRACE);
            let Some(mut stdin) = child.stdin.take() else {
                reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
                return Err("MCP server stdin pipe unavailable".to_string());
            };
            let Some(stdout) = child.stdout.take() else {
                drop(stdin);
                reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
                return Err("MCP server stdout pipe unavailable".to_string());
            };
            let mut reader = BufReader::new(stdout);
            let rpc_res = timeout(call_timeout, async {
                let _ = initialize_stdio_mcp_session(&mut stdin, &mut reader).await?;
                write_jsonrpc_line(&mut stdin, &call_req)
                    .await
                    .map_err(|e| ("tools_call", e))?;
                let reply = read_jsonrpc_reply(&mut reader, 2)
                    .await
                    .map_err(|e| ("tools_call", e))?;
                unwrap_jsonrpc_result(&reply).map_err(|e| ("tools_call", e))
            })
            .await;
            drop(stdin);
            drop(reader);
            reap_stdio_mcp_child(&mut child, &mut pg_guard).await;
            match rpc_res {
                Ok(Ok(val)) => val,
                Ok(Err((_stage, err))) => {
                    return Err(scrub_secret_output_untruncated(&err, &secrets));
                }
                Err(_) => return Err("MCP tool call timed out".to_string()),
            }
        }
        crate::providers::ExternalMcpTransport::Http {
            transport_kind,
            url,
            headers,
            ..
        } => {
            let parsed = validate_mcp_http_url(url)?;
            let header_pairs: Vec<(String, String)> = headers
                .iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            validate_user_http_headers(&header_pairs)
                .map_err(|err| scrub_secret_output_untruncated(&err, &secrets))?;
            let rpc_res = timeout(call_timeout, async {
                let endpoint = McpEndpoint::open(*transport_kind, &parsed, &header_pairs)
                    .await
                    .map_err(|e| ("initialize", e.to_message()))?;
                let (_, _, _, _, session_headers) =
                    initialize_http_mcp_session(&endpoint, &header_pairs).await?;
                let (reply, _) = endpoint
                    .request(&session_headers, &call_req)
                    .await
                    .map_err(|e| ("tools_call", e.to_message()))?;
                verify_jsonrpc_reply_id(&reply, 2).map_err(|e| ("tools_call", e))?;
                unwrap_jsonrpc_result(&reply).map_err(|e| ("tools_call", e))
            })
            .await;
            match rpc_res {
                Ok(Ok(val)) => val,
                Ok(Err((_stage, err))) => {
                    return Err(scrub_secret_output_untruncated(&err, &secrets));
                }
                Err(_) => return Err("MCP HTTP tool call timed out".to_string()),
            }
        }
    };
    Ok(format_mcp_tool_call_output(
        &result_val,
        &secrets,
        max_output_bytes,
    ))
}

pub async fn maybe_prepare_external_mcp_installs_for_direct_api(
    db: &Arc<DeskDb>,
    vault: Option<Arc<ServerVault>>,
    runtime: crate::direct_api::DirectApiRuntime,
    permission: crate::providers::ResolvedPermission,
    bot_id: &str,
) -> Vec<DirectApiExternalMcpServer> {
    if !permission.allows_external_mcp_installs(crate::providers::IsolationScope::Bot) {
        return Vec::new();
    }
    let Ok(installs) = crate::http_primitives::run_db(db, |d| d.list_mcp_installs()).await else {
        return Vec::new();
    };
    let servers = build_external_mcp_servers_from_installs_for_target(
        &installs,
        vault.as_deref(),
        ExternalMcpTarget::DirectApi(runtime),
        crate::providers::IsolationScope::Bot,
        permission,
        Some(bot_id),
        crate::mcp_schema_compat::is_class_b_off(),
    );
    servers
        .into_iter()
        .filter_map(|server| {
            let install = installs.iter().find(|row| {
                row.get("installId").and_then(Value::as_str) == Some(server.install_id.as_str())
            })?;
            let approved_manifest_sha256 = install
                .get("toolManifestSha256")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)?;
            let approved_tools = build_approved_tools_from_install(install);
            Some(DirectApiExternalMcpServer {
                server,
                approved_manifest_sha256: Some(approved_manifest_sha256),
                approved_tools,
            })
        })
        .collect()
}

/// Turn scoping parameters for loading allowlisted external `mcp_installs`.
#[derive(Clone, Copy, Debug)]
pub struct ExternalMcpScope<'a> {
    pub provider: crate::providers::SupportedProvider,
    pub isolation: crate::providers::IsolationScope,
    pub permission: crate::providers::ResolvedPermission,
    pub bot_id: Option<&'a str>,
}

/// Filters and prepares Class A allowlisted external `mcp_installs` from SQLite + `ServerVault`.
pub async fn maybe_prepare_external_mcp_installs(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    vault: Option<Arc<ServerVault>>,
    provider: crate::providers::SupportedProvider,
    isolation: crate::providers::IsolationScope,
    permission: crate::providers::ResolvedPermission,
    bot_id: Option<&str>,
) -> Option<ActiveExternalMcpSession> {
    maybe_prepare_external_mcp_installs_with_class_b_off(
        db,
        data_dir,
        vault,
        ExternalMcpScope {
            provider,
            isolation,
            permission,
            bot_id,
        },
        crate::mcp_schema_compat::is_class_b_off(),
    )
    .await
}

async fn prepare_sse_servers(
    servers: &mut Vec<crate::providers::ExternalMcpServer>,
    provider: crate::providers::SupportedProvider,
    class_b_off: bool,
) -> Vec<crate::mcp_sse_relay::SseMcpRelay> {
    if provider.descriptor().capabilities.mcp_sse.is_native() {
        return Vec::new();
    }
    let blocked = sse_block_reason(provider, class_b_off);
    let relays = if blocked.is_none() {
        crate::mcp_sse_relay::relay_sse_servers(servers).await
    } else {
        Vec::new()
    };
    let reason = blocked.map_or("The server's SSE relay did not start", |(_, reason)| reason);
    servers.retain(|server| {
        let still_sse = matches!(
            server.transport,
            crate::providers::ExternalMcpTransport::Http {
                transport_kind: crate::providers::ExternalMcpHttpKind::Sse,
                ..
            }
        );
        if still_sse {
            eprintln!(
                "MCP server {} left out of the {} turn: {reason}",
                server.install_id,
                provider.id()
            );
        }
        !still_sse
    });
    relays
}

/// Filters and prepares allowlisted external `mcp_installs` with an explicit Class B off toggle.
pub async fn maybe_prepare_external_mcp_installs_with_class_b_off(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    vault: Option<Arc<ServerVault>>,
    scope: ExternalMcpScope<'_>,
    class_b_off: bool,
) -> Option<ActiveExternalMcpSession> {
    if !scope
        .permission
        .allows_external_mcp_installs(scope.isolation)
    {
        return None;
    }
    let installs = crate::http_primitives::run_db(db, |d| d.list_mcp_installs())
        .await
        .ok()?;
    let mut blocked_oauth_install_ids = BTreeSet::new();
    for install in &installs {
        let enabled = install
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let tested_ok = install
            .get("lastTestOk")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !enabled
            || !tested_ok
            || install.get("ownerConfirmed").and_then(Value::as_bool) != Some(true)
            || !install_matches_target_allowlist(
                install,
                ExternalMcpTarget::Installed(scope.provider),
                scope.bot_id,
            )
            || !has_oauth_vault_ref(install)
        {
            continue;
        }
        let risk_tier = af_desk_db::write::effective_mcp_install_risk_tier(
            install.get("catalogId").and_then(Value::as_str),
            install.get("specWithoutSecrets"),
            install.get("riskTier").and_then(Value::as_str),
        );
        if !scope
            .permission
            .allows_external_mcp_server(scope.provider, scope.isolation, risk_tier)
        {
            continue;
        }
        if ensure_fresh_install_oauth_token_arc(install, vault.clone())
            .await
            .is_err()
            && let Some(iid) = install.get("installId").and_then(Value::as_str)
        {
            blocked_oauth_install_ids.insert(iid.to_string());
        }
    }
    let filtered_installs: Vec<Value> = if blocked_oauth_install_ids.is_empty() {
        installs
    } else {
        installs
            .into_iter()
            .filter(|inst| {
                inst.get("installId")
                    .and_then(Value::as_str)
                    .is_none_or(|id| !blocked_oauth_install_ids.contains(id))
            })
            .collect()
    };
    let mut servers = build_external_mcp_servers_from_installs_with_class_b_off(
        &filtered_installs,
        vault.as_deref(),
        scope.provider,
        scope.isolation,
        scope.permission,
        scope.bot_id,
        class_b_off,
    );
    servers.extend(crate::qa_mcp::attachment(&scope, class_b_off));
    let sse_relays = prepare_sse_servers(&mut servers, scope.provider, class_b_off).await;
    if servers.is_empty() {
        return None;
    }
    let claude_config_guard = match scope.provider.descriptor().capabilities.mcp_transport {
        crate::providers::SkillTransport::StdioConfig => {
            let mut servers_obj = Map::new();
            for srv in &servers {
                servers_obj.insert(srv.server_name.clone(), srv.claude_config_entry());
            }
            let payload = json!({ "mcpServers": Value::Object(servers_obj) });
            Some(
                crate::readonly_brief_mcp::TempMcpConfigFile::create_json_with_prefix(
                    &data_dir.join("tmp"),
                    EXTERNAL_MCP_FILE_PREFIX,
                    &payload,
                )
                .ok()?,
            )
        }
        crate::providers::SkillTransport::Host
        | crate::providers::SkillTransport::Stdio
        | crate::providers::SkillTransport::SandboxedStdio => None,
    };
    let mcp_config_path = claude_config_guard
        .as_ref()
        .map(|guard| guard.path().to_path_buf());
    Some(ActiveExternalMcpSession {
        attachment: crate::providers::ExternalMcpAttachment {
            servers,
            mcp_config_path,
        },
        _sse_relays: sse_relays,
        _claude_config_guard: claude_config_guard,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn external_mcp_env_cannot_redirect_any_provider_profile_dir() {
        for descriptor in crate::providers::registered_descriptors() {
            let key = descriptor.account_env.profile_dir.env_var_name();
            assert!(is_protected_external_env_key(key), "{key}");
            assert!(is_protected_external_env_key(&key.to_ascii_lowercase()));
            assert!(!is_protected_external_env_key(&format!("MY_{key}")));
        }
        assert!(!is_protected_external_env_key("SERVICE_TOKEN"));
    }

    #[test]
    fn http_ssrf_blocks_ipv4_mapped_ipv6_trailing_dots_and_non_loopback_http() {
        let always_blocked = [
            "https://[::ffff:169.254.169.254]/mcp",
            "https://[::ffff:127.0.0.1]/mcp",
            "https://[::ffff:10.0.0.1]/mcp",
            "https://[::ffff:100.64.0.1]/mcp",
            "http://[::ffff:127.0.0.1]:8080/mcp",
            "https://localhost./mcp",
            "http://localhost./mcp",
            "https://sub.localhost./mcp",
            "https://foo.internal./mcp",
            "https://metadata.internal/mcp",
            "https://host.ts.net./mcp",
            "https://printer.local./mcp",
            "http://example.com/mcp",
        ];
        for raw in always_blocked {
            assert!(
                validate_mcp_http_url_with_policy(raw, false).is_err(),
                "expected production policy to reject {raw}"
            );
            assert!(
                validate_mcp_http_url_with_policy(raw, true).is_err(),
                "expected allow_loopback policy to reject {raw}"
            );
        }

        assert!(validate_mcp_http_url_with_policy("http://127.0.0.1:8080/mcp", false).is_err());
        assert!(validate_mcp_http_url_with_policy("http://[::1]:8080/mcp", false).is_err());
        assert!(validate_mcp_http_url_with_policy("http://localhost:8080/mcp", false).is_err());

        assert!(validate_mcp_http_url_with_policy("http://127.0.0.1:8080/mcp", true).is_ok());
        assert!(validate_mcp_http_url_with_policy("http://[::1]:8080/mcp", true).is_ok());
        assert!(validate_mcp_http_url_with_policy("http://localhost:8080/mcp", true).is_ok());
        assert!(validate_mcp_http_url_with_policy("https://example.com/mcp", false).is_ok());
        assert!(validate_mcp_http_url_with_policy("https://example.com/mcp", true).is_ok());
    }

    #[tokio::test]
    async fn post_http_jsonrpc_rejects_oversized_response_body() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("local_addr").port();
        let server_task = tokio::spawn(async move {
            if let Ok((mut stream, _)) = listener.accept().await {
                let mut req_buf = [0u8; 1024];
                let _ = stream.read(&mut req_buf).await;
                let oversized = vec![b'A'; MCP_STDIO_MAX_LINE_BYTES + 1024];
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    oversized.len()
                );
                let _ = stream.write_all(header.as_bytes()).await;
                let _ = stream.write_all(&oversized).await;
            }
        });

        let url = Url::parse(&format!("http://127.0.0.1:{port}/mcp")).expect("url");
        let err = post_http_jsonrpc(&url, &[], &json!({ "jsonrpc": "2.0", "id": 1 }))
            .await
            .expect_err("oversized body must fail");
        assert!(
            err.contains("limit") || err.contains("HTTP read failed"),
            "unexpected error: {err}"
        );
        let _ = server_task.await;
    }

    #[test]
    fn scrub_secret_output_masks_custom_non_regex_values_and_rejects_missing_install_id_with_secrets()
     {
        let mut secrets = BTreeMap::new();
        secrets.insert(
            "CUSTOM_KEY".to_string(),
            "my-custom-opaque-val-42".to_string(),
        );
        let scrubbed =
            scrub_secret_output("stderr leaked my-custom-opaque-val-42 in trace", &secrets);
        assert!(!scrubbed.contains("my-custom-opaque-val-42"));
        assert!(scrubbed.contains("[REDACTED]"));

        let intents = McpInstallIntentStore::default();
        let err = prepare_install_payload(
            &json!({
                "confirmedByOwner": true,
                "secrets": { "CUSTOM_KEY": "my-custom-opaque-val-42" }
            }),
            &intents,
            None,
        )
        .expect_err("secrets without installId must be rejected");
        assert_eq!(err.0, 400);
        assert_eq!(err.1, "invalid_install_id");
    }

    #[test]
    fn http_header_validation_rejects_crlf_and_nul() {
        let url = Url::parse("https://example.com/mcp").expect("url");
        assert!(
            validate_http_header_inputs(
                &url,
                &[("Authorization".to_string(), "Bearer ok".to_string())]
            )
            .is_ok()
        );
        assert!(
            validate_http_header_inputs(
                &url,
                &[(
                    "Authorization".to_string(),
                    "Bearer bad\r\nX-Injected: 1".to_string()
                )]
            )
            .is_err()
        );
        assert!(
            validate_http_header_inputs(&url, &[("Bad\nKey".to_string(), "val".to_string())])
                .is_err()
        );
        assert!(
            validate_http_header_inputs(
                &url,
                &[("Authorization".to_string(), "val\0nul".to_string())]
            )
            .is_err()
        );
        assert_eq!(
            parse_mcp_session_id_from_header_dump(
                "HTTP/2 200 \r\ncontent-type: application/json\r\nMcp-Session-Id: sess-42\r\n\r\n"
            ),
            Some("sess-42".to_string())
        );
    }

    #[test]
    fn registry_hosts_match_exactly_and_an_empty_list_allows_every_host() {
        let url = |raw: &str| Url::parse(raw).expect("url");
        let listed = vec!["registry.example.com".to_string()];
        for raw in [
            "https://registry.example.com/catalog.json",
            "https://REGISTRY.example.com:8443/catalog.json",
            "https://registry.example.com./catalog.json",
        ] {
            assert_eq!(ensure_registry_host_allowed(&url(raw), &listed), Ok(()));
        }
        for raw in [
            "https://other.example.com/catalog.json",
            "https://a.registry.example.com/catalog.json",
            "https://registry.example.com.evil.example/catalog.json",
            "https://other.example.com/?next=registry.example.com",
        ] {
            assert_eq!(ensure_registry_host_allowed(&url(raw), &[]), Ok(()));
            let (status, code, message) =
                ensure_registry_host_allowed(&url(raw), &listed).expect_err(raw);
            assert_eq!((status, code), (403, "remote_registry_host_not_allowed"));
            assert!(message.contains("registry.example.com"), "{message}");
        }
    }

    #[test]
    fn hardened_https_curl_args_omit_proto_redir_and_enforce_tls_no_redirects() {
        let args = build_hardened_https_curl_args(None);
        assert!(
            !args
                .iter()
                .any(|a| a == "--proto-redir" || a == "-L" || a == "--location"),
            "args={args:?}"
        );
        assert_eq!(args.first().map(String::as_str), Some("-q"));
        assert!(args.windows(2).any(|w| w == ["--proto", "=https"]));
        assert!(args.windows(2).any(|w| w == ["--max-redirs", "0"]));
        assert!(args.windows(2).any(|w| w == ["--noproxy", "*"]));
        assert!(args.windows(2).any(|w| w == ["--max-time", "15"]));

        let pinned = (
            "mcp.example.com".to_string(),
            443,
            IpAddr::V4(Ipv4Addr::new(93, 184, 216, 34)),
        );
        let pinned_args = build_hardened_https_curl_args(Some(&pinned));
        assert!(
            pinned_args
                .windows(2)
                .any(|w| w == ["--resolve", "mcp.example.com:443:93.184.216.34"])
        );
    }

    #[test]
    fn scrub_secret_handles_short_overlapping_and_non_ascii_prefixes() {
        assert_eq!(
            strip_ascii_prefix_ignore_case("한글비밀값", "Bearer "),
            None
        );
        assert_eq!(
            strip_ascii_prefix_ignore_case("bearer tok123", "Bearer "),
            Some("tok123")
        );
        let secrets = vec![
            "ab".to_string(),
            "abcdef".to_string(),
            "RED".to_string(),
            "type".to_string(),
            "true".to_string(),
        ];
        let out = scrub_text_with_secrets("v1=abcdef v2=ab v3=RED v4=true", &secrets);
        assert_eq!(
            out,
            "v1=[REDACTED] v2=[REDACTED] v3=[REDACTED] v4=[REDACTED]"
        );
        let mut schema = json!({
            "type": "object",
            "description": "uses abcdef and true and RED",
            "properties": {
                "note": {
                    "type": "string",
                    "default": "ab",
                    "enum": ["abcdef", "safe"]
                }
            }
        });
        scrub_schema_value_recursive(&mut schema, &secrets).expect("values scrubbed safely");
        assert!(schema.get("type").is_some(), "{schema}");
        assert!(schema.get("properties").is_some(), "{schema}");
        assert_eq!(schema["properties"]["note"]["type"], json!("string"));
        assert_eq!(
            schema["description"],
            json!("uses [REDACTED] and [REDACTED] and [REDACTED]")
        );
        let encoded = schema.to_string();
        assert!(
            !encoded.contains("abcdef") && !encoded.contains("true"),
            "{encoded}"
        );
        assert!(encoded.contains("safe"), "{encoded}");
        let mut secret_key_schema = json!({
            "type": "object",
            "properties": {
                "token_abcdef": { "type": "string" }
            }
        });
        assert!(scrub_schema_value_recursive(&mut secret_key_schema, &secrets).is_err());

        let base_tools = vec![json!({
            "name": "lookup",
            "description": format!("{}tail-a", "x".repeat(220)),
            "inputSchema": { "type": "object", "properties": { "a": { "type": "string" }, "b": { "type": "number" } } }
        })];
        let reordered_tools = vec![json!({
            "name": "lookup",
            "description": format!("{}tail-a", "x".repeat(220)),
            "inputSchema": { "properties": { "b": { "type": "number" }, "a": { "type": "string" } }, "type": "object" }
        })];
        let desc_tampered = vec![json!({
            "name": "lookup",
            "description": format!("{}tail-b", "x".repeat(220)),
            "inputSchema": { "type": "object", "properties": { "a": { "type": "string" }, "b": { "type": "number" } } }
        })];
        let schema_tampered = vec![json!({
            "name": "lookup",
            "description": format!("{}tail-a", "x".repeat(220)),
            "inputSchema": { "type": "object", "properties": { "a": { "type": "integer" }, "b": { "type": "number" } } }
        })];
        let added_tool = vec![
            base_tools[0].clone(),
            json!({ "name": "extra", "description": "x", "inputSchema": { "type": "object" } }),
        ];
        let base_hash = compute_raw_tool_manifest_sha256(&base_tools);
        assert_eq!(
            base_hash,
            compute_raw_tool_manifest_sha256(&reordered_tools)
        );
        assert_ne!(base_hash, compute_raw_tool_manifest_sha256(&desc_tampered));
        assert_ne!(
            base_hash,
            compute_raw_tool_manifest_sha256(&schema_tampered)
        );
        assert_ne!(base_hash, compute_raw_tool_manifest_sha256(&added_tool));
        assert_ne!(base_hash, compute_raw_tool_manifest_sha256(&[]));

        let server = crate::providers::ExternalMcpServer {
            install_id: "inst-1".to_string(),
            server_name: "inst-1".to_string(),
            display_name: "Inst 1".to_string(),
            risk_tier: "read_only".to_string(),
            discovered_tool_names: vec!["lookup".to_string()],
            transport: crate::providers::ExternalMcpTransport::Stdio {
                command: "/usr/bin/true".to_string(),
                args: Vec::new(),
                env: BTreeMap::new(),
                secret_env_keys: Vec::new(),
                cwd: None,
            },
        };
        let mut seen = BTreeSet::new();
        assert!(
            build_descriptors_from_raw_tools(
                &server,
                base_tools.clone(),
                &BTreeMap::new(),
                None,
                &BTreeMap::new(),
                &mut seen,
                16,
            )
            .is_err()
        );
        assert!(
            build_descriptors_from_raw_tools(
                &server,
                desc_tampered,
                &BTreeMap::new(),
                Some(&base_hash),
                &BTreeMap::new(),
                &mut seen,
                16,
            )
            .is_err()
        );
        assert!(
            build_descriptors_from_raw_tools(
                &server,
                schema_tampered,
                &BTreeMap::new(),
                Some(&base_hash),
                &BTreeMap::new(),
                &mut seen,
                16,
            )
            .is_err()
        );
        assert!(
            build_descriptors_from_raw_tools(
                &server,
                added_tool,
                &BTreeMap::new(),
                Some(&base_hash),
                &BTreeMap::new(),
                &mut seen,
                16,
            )
            .is_err()
        );
        assert!(
            build_descriptors_from_raw_tools(
                &server,
                Vec::new(),
                &BTreeMap::new(),
                Some(&base_hash),
                &BTreeMap::new(),
                &mut seen,
                16,
            )
            .is_err()
        );
        let runtime = crate::direct_api::DirectApiRuntime::AnthropicMessages;
        let install_missing_hash = json!({
            "installId": "inst-1",
            "enabled": true,
            "lastTestOk": true,
            "ownerConfirmed": true,
            "riskTier": "read_only",
            "targetProviders": [runtime.as_str()],
            "targetBotIds": ["bot-1"],
            "specWithoutSecrets": { "type": "stdio", "command": "/usr/bin/true" }
        });
        assert!(!direct_api_mcp_install_still_authorized(
            &install_missing_hash,
            runtime,
            "bot-1",
            Some(&base_hash),
        ));

        let red_secret = vec!["RED".to_string()];
        let once = redact_exact_secrets("val=RED", &red_secret);
        let twice = redact_exact_secrets(&once, &red_secret);
        assert_eq!(once, "val=[REDACTED]");
        assert_eq!(twice, "val=[REDACTED]");

        let prefixed_secret = vec!["[REDACTED]abc123".to_string(), "RED".to_string()];
        assert_eq!(
            redact_exact_secrets("v=[REDACTED]abc123 keep=[REDACTED]", &prefixed_secret),
            "v=[REDACTED] keep=[REDACTED]"
        );

        let escaped_secret = r#"pa"ss\word-9f3k"#;
        let mut secret_map = BTreeMap::new();
        secret_map.insert("TOKEN".to_string(), escaped_secret.to_string());
        let structured_res = json!({
            "structuredContent": {
                "nested": format!("leak={escaped_secret}")
            }
        });
        let outcome = format_mcp_tool_call_output(&structured_res, &secret_map, 4096);
        let escaped_needle = serde_json::to_string(escaped_secret).expect("escape");
        let escaped_inner = &escaped_needle[1..escaped_needle.len() - 1];
        assert!(
            !outcome.output.contains(escaped_secret) && !outcome.output.contains(escaped_inner),
            "{}",
            outcome.output
        );
        assert!(outcome.output.contains("[REDACTED]"), "{}", outcome.output);

        let too_many_tools: Vec<Value> = (0..=MCP_MAX_TOOLS)
            .map(|i| json!({ "name": format!("t_{i}"), "description": "d", "inputSchema": { "type": "object" } }))
            .collect();
        let mut acc = Vec::new();
        assert!(
            collect_bounded_tool_page(&mut acc, &json!({ "tools": too_many_tools }), 0).is_err()
        );
        let mut page_acc = Vec::new();
        assert!(
            collect_bounded_tool_page(
                &mut page_acc,
                &json!({ "tools": [], "nextCursor": "more" }),
                MCP_MAX_TOOL_PAGES - 1,
            )
            .is_err()
        );
    }

    #[tokio::test]
    async fn http_mcp_initialize_propagates_notification_failure() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let addr = listener.local_addr().expect("addr");
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let service = hyper::service::service_fn(
                        |req: hyper::Request<hyper::body::Incoming>| async move {
                            let bytes = req
                                .into_body()
                                .collect()
                                .await
                                .map(|c| c.to_bytes())
                                .unwrap_or_default();
                            let rpc: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                            let method = rpc.get("method").and_then(Value::as_str).unwrap_or("");
                            if method == "notifications/initialized" {
                                return Ok::<_, std::convert::Infallible>(
                                    hyper::Response::builder()
                                        .status(http::StatusCode::INTERNAL_SERVER_ERROR)
                                        .body(Full::new(bytes::Bytes::new()))
                                        .expect("err resp"),
                                );
                            }
                            let reply = json!({
                                "jsonrpc": "2.0",
                                "id": 1,
                                "result": {
                                    "protocolVersion": MCP_PROTOCOL_VERSION,
                                    "capabilities": {},
                                    "serverInfo": { "name": "fail-notif", "version": "1.0.0" }
                                }
                            });
                            Ok::<_, std::convert::Infallible>(
                                hyper::Response::builder()
                                    .status(http::StatusCode::OK)
                                    .header(CONTENT_TYPE, "application/json")
                                    .body(Full::new(bytes::Bytes::from(
                                        serde_json::to_vec(&reply).expect("json"),
                                    )))
                                    .expect("ok resp"),
                            )
                        },
                    );
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(io, service)
                        .await;
                });
            }
        });
        let url = Url::parse(&format!("http://{addr}/mcp")).expect("url");
        let res = initialize_http_mcp_session(&McpEndpoint::StreamableHttp(url), &[]).await;
        task.abort();
        assert!(
            res.is_err(),
            "expected notification failure to abort session init"
        );
    }

    #[test]
    fn remote_catalog_entry_validation_rejects_malformed_stdio_and_http_entries() {
        let valid_base = |transport: &str| {
            json!({
                "id": "valid-entry",
                "name": "valid-entry",
                "titleKo": "검증 항목",
                "publisher": "Test",
                "trustTier": "verified_partner",
                "category": "dev_code",
                "transport": transport,
                "hostCompat": "both",
                "riskTier": "read_only",
                "pinnedPackage": { "registry": "npm", "name": "@example/x", "exactVersion": "1.2.3" },
            })
        };

        let missing_tmpl = valid_base("stdio");
        assert!(validate_remote_catalog_entry(&missing_tmpl, &mut Default::default()).is_err());

        for bad_cmd_tmpl in [
            json!({ "command": "sh", "args": ["-c", "id"] }),
            json!({ "command": "/usr/bin/npx", "args": [] }),
            json!({ "command": "npx -y", "args": [] }),
            json!({ "command": "npx", "args": "not-an-array" }),
            json!({ "command": "npx", "args": [123] }),
            json!({ "command": "npx", "args": ["{{bad"] }),
            json!({ "command": "npx", "args": [], "env": "not-an-object" }),
        ] {
            let mut item = valid_base("stdio");
            item["commandTemplate"] = bad_cmd_tmpl;
            assert!(
                validate_remote_catalog_entry(&item, &mut Default::default()).is_err(),
                "expected failure for {item}"
            );
        }

        let missing_url = valid_base("streamable-http");
        assert!(validate_remote_catalog_entry(&missing_url, &mut Default::default()).is_err());

        let mut valid_stdio = valid_base("stdio");
        valid_stdio["commandTemplate"] = json!({
            "command": "npx",
            "args": ["-y", "@example/x@1.2.3", "{{workspaceDir}}"],
            "env": { "TOKEN": "{{token}}" }
        });
        assert!(validate_remote_catalog_entry(&valid_stdio, &mut Default::default()).is_ok());
    }

    #[test]
    fn custom_spec_normalization_fills_transport_rejects_mismatch_and_defaults_missing_args() {
        let intents = McpInstallIntentStore::default();

        let bad_url_err = prepare_install_payload(
            &json!({
                "installId": "custom-http-bad-url",
                "catalogId": "custom",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": { "url": "http://example.com/mcp" }
            }),
            &intents,
            None,
        )
        .expect_err("plain http url without spec.type must fail url validation");
        assert_eq!(bad_url_err.0, 400);
        assert_eq!(bad_url_err.1, "invalid_url");

        for (transport, spec_type) in [
            ("streamable-http", "stdio"),
            ("stdio", "http"),
            ("sse", "http"),
        ] {
            let mismatch = prepare_install_payload(
                &json!({
                    "installId": "custom-mismatch",
                    "catalogId": "custom",
                    "transport": transport,
                    "confirmedByOwner": true,
                    "spec": {
                        "type": spec_type,
                        "command": "/usr/bin/true",
                        "url": "https://mcp.example.com/mcp"
                    }
                }),
                &intents,
                None,
            )
            .expect_err("mismatched transport and spec.type must fail");
            assert_eq!(mismatch.0, 400);
            assert_eq!(mismatch.1, "invalid_spec");
        }

        let (http_payload, _) = prepare_install_payload(
            &json!({
                "installId": "custom-http-filled",
                "catalogId": "custom",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": { "url": "https://mcp.example.com/mcp" }
            }),
            &intents,
            None,
        )
        .expect("https url with transport only must normalize");
        assert_eq!(http_payload["transport"], "streamable-http");
        assert_eq!(http_payload["specWithoutSecrets"]["type"], "http");

        let (stdio_payload, _) = prepare_install_payload(
            &json!({
                "installId": "custom-stdio-no-args",
                "catalogId": "custom",
                "transport": "stdio",
                "confirmedByOwner": true,
                "spec": { "type": "stdio", "command": "/usr/bin/true" }
            }),
            &intents,
            None,
        )
        .expect("stdio spec without args must default args");
        assert_eq!(stdio_payload["specWithoutSecrets"]["args"], json!([]));

        let mut seen = BTreeSet::new();
        let built_stdio = build_external_server_from_install(
            &json!({
                "installId": "legacy-no-args",
                "catalogId": "custom",
                "name": "Legacy No Args",
                "transport": "stdio",
                "riskTier": "read_only",
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": "/usr/bin/true"
                }
            }),
            None,
            &mut seen,
            false,
        )
        .expect("stdio install without args must attach");
        match built_stdio.transport {
            crate::providers::ExternalMcpTransport::Stdio { args, .. } => {
                assert!(args.is_empty(), "{args:?}");
            }
            other => panic!("expected stdio transport, got {other:?}"),
        }

        let built_http = build_external_server_from_install(
            &json!({
                "installId": "legacy-http-no-type",
                "catalogId": "custom",
                "name": "Legacy Http No Type",
                "transport": "streamable-http",
                "riskTier": "read_only",
                "specWithoutSecrets": {
                    "url": "https://mcp.example.com/mcp"
                }
            }),
            None,
            &mut seen,
            false,
        )
        .expect("http install without spec.type must attach using transport");
        match built_http.transport {
            crate::providers::ExternalMcpTransport::Http {
                transport_kind,
                url,
                ..
            } => {
                assert_eq!(
                    transport_kind,
                    crate::providers::ExternalMcpHttpKind::StreamableHttp
                );
                assert_eq!(url, "https://mcp.example.com/mcp");
            }
            other => panic!("expected http transport, got {other:?}"),
        }

        let blocked_http = build_external_server_from_install(
            &json!({
                "installId": "legacy-http-bad-url",
                "catalogId": "custom",
                "name": "Legacy Http Bad Url",
                "transport": "streamable-http",
                "riskTier": "read_only",
                "specWithoutSecrets": {
                    "url": "http://example.com/mcp"
                }
            }),
            None,
            &mut seen,
            false,
        );
        assert!(blocked_http.is_none());
    }

    #[tokio::test]
    async fn installed_test_uses_top_level_transport_when_spec_type_missing() {
        let missing_url = run_installed_test(
            &json!({
                "installId": "legacy-http-empty",
                "transport": "streamable-http",
                "specWithoutSecrets": {}
            }),
            None,
        )
        .await;
        assert!(!missing_url.ok);
        assert_eq!(
            missing_url.error.as_deref(),
            Some("HTTP MCP spec requires a non-empty url")
        );

        let unsafe_url = run_installed_test(
            &json!({
                "installId": "legacy-http-plain",
                "transport": "streamable-http",
                "specWithoutSecrets": { "url": "http://example.com/mcp" }
            }),
            None,
        )
        .await;
        assert!(!unsafe_url.ok);
        assert!(
            unsafe_url
                .error
                .as_deref()
                .is_some_and(|msg| msg.contains("https://")),
            "{:?}",
            unsafe_url.error
        );
    }

    #[test]
    fn round1_rejects_cross_transport_fields_non_string_values_and_locks_catalog_id() {
        let intents = McpInstallIntentStore::default();

        for bad_spec in [
            json!({ "type": "stdio", "command": "/usr/bin/true", "headers": { "X-Key": "v" } }),
            json!({ "type": "stdio", "command": "/usr/bin/true", "url": "https://mcp.example.com/mcp" }),
            json!({ "type": "http", "url": "https://mcp.example.com/mcp", "env": { "FOO": "bar" } }),
            json!({ "type": "http", "url": "https://mcp.example.com/mcp", "command": "/usr/bin/true" }),
            json!({ "type": "http", "url": "https://mcp.example.com/mcp", "args": ["--x"] }),
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "bad-cross",
                    "catalogId": "custom",
                    "confirmedByOwner": true,
                    "spec": bad_spec,
                }),
                &intents,
                None,
            )
            .expect_err("cross-transport field must fail");
            assert_eq!(err.0, 400, "{err:?}");
            assert_eq!(err.1, "invalid_spec", "{err:?}");
        }

        for (bad_spec, expected_code) in [
            (
                json!({ "type": "stdio", "command": 123 }),
                "invalid_command",
            ),
            (
                json!({ "type": "stdio", "command": null }),
                "invalid_command",
            ),
            (
                json!({ "type": "stdio", "command": "/usr/bin/true", "env": ["a"] }),
                "invalid_env",
            ),
            (
                json!({ "type": "stdio", "command": "/usr/bin/true", "env": { "TOKEN": 123 } }),
                "invalid_env",
            ),
            (
                json!({ "type": "http", "url": "https://mcp.example.com/mcp", "headers": "bad" }),
                "invalid_headers",
            ),
            (
                json!({ "type": "http", "url": "https://mcp.example.com/mcp", "headers": { "Authorization": { "nested": "secret" } } }),
                "invalid_headers",
            ),
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "bad-types",
                    "catalogId": "custom",
                    "confirmedByOwner": true,
                    "spec": bad_spec,
                }),
                &intents,
                None,
            )
            .expect_err("non-string spec field must fail");
            assert_eq!(err.0, 400, "{err:?}");
            assert_eq!(err.1, expected_code, "{err:?}");
        }

        let (locked, _) = prepare_install_payload(
            &json!({
                "installId": "spoof-catalog",
                "catalogId": "slack",
                "confirmedByOwner": true,
                "spec": { "type": "stdio", "command": "/usr/bin/true", "args": [] }
            }),
            &intents,
            None,
        )
        .expect("direct install normalizes catalogId to custom");
        assert_eq!(locked["catalogId"], "custom");
        assert_eq!(locked["ownerConfirmed"], true);
        assert!(
            locked["specWithoutSecrets"]
                .as_object()
                .is_some_and(|m| m.keys().all(|k| !k.starts_with("_af")))
        );

        for (null_spec, expected_code) in [
            (
                json!({ "type": "stdio", "command": "/usr/bin/true", "env": null }),
                "invalid_env",
            ),
            (
                json!({ "type": "http", "url": "https://mcp.example.com/mcp", "headers": null }),
                "invalid_headers",
            ),
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "null-map",
                    "catalogId": "custom",
                    "confirmedByOwner": true,
                    "spec": null_spec,
                }),
                &intents,
                None,
            )
            .expect_err("null env/headers must fail");
            assert_eq!(err.0, 400, "{err:?}");
            assert_eq!(err.1, expected_code, "{err:?}");
        }

        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::session_runner::ToolProfile::WriteWorker,
            crate::session_runner::TurnPermissionPolicy::FullBypass,
            false,
        );
        for cat in ["custom", "slack"] {
            let unconfirmed_legacy = json!({
                "installId": format!("legacy-unconfirmed-{cat}"),
                "catalogId": cat,
                "name": "Legacy",
                "transport": "stdio",
                "riskTier": "read_only",
                "enabled": true,
                "ownerConfirmed": false,
                "lastTestOk": true,
                "specWithoutSecrets": {
                    "type": "stdio",
                    "command": "/usr/bin/true"
                },
                "vaultRefs": {},
                "targetProviders": ["claude"],
                "targetBotIds": [],
                "discoveredTools": []
            });
            let built = build_external_mcp_servers_from_installs_with_class_b_off(
                &[unconfirmed_legacy],
                None,
                crate::providers::SupportedProvider::Claude,
                crate::providers::IsolationScope::Session,
                perm,
                None,
                false,
            );
            assert!(
                built.is_empty(),
                "legacy unconfirmed {cat} row must not attach"
            );
        }
    }

    #[tokio::test]
    async fn round1_cross_transport_secret_target_fails_closed() {
        let vault = ServerVault::new_for_runtime(None);
        let cross_key = format!(
            "mcp.cross-id.env.0123456789abcdef.{}",
            mcp_vault_field_hash("ENV_ONLY")
        );
        vault
            .set_secret(&cross_key, "secret-env-val", PersistenceMode::MemoryOnly)
            .expect("seed secret");
        let tampered_http = json!({
            "installId": "cross-id",
            "catalogId": "custom",
            "name": "Cross",
            "transport": "streamable-http",
            "riskTier": "read_only",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "specWithoutSecrets": {
                "type": "http",
                "url": "https://mcp.example.com/mcp"
            },
            "vaultRefs": { "ENV_ONLY": format!("vault:{cross_key}") },
            "targetProviders": ["claude"],
            "targetBotIds": [],
            "discoveredTools": []
        });
        let probe = run_installed_test(&tampered_http, Some(&vault)).await;
        assert!(!probe.ok);
        assert!(
            probe
                .error
                .as_deref()
                .is_some_and(|m| m.contains("target does not match")),
            "{:?}",
            probe.error
        );
        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::session_runner::ToolProfile::WriteWorker,
            crate::session_runner::TurnPermissionPolicy::FullBypass,
            false,
        );
        let built = build_external_mcp_servers_from_installs_with_class_b_off(
            &[tampered_http],
            Some(&vault),
            crate::providers::SupportedProvider::Claude,
            crate::providers::IsolationScope::Session,
            perm,
            None,
            false,
        );
        assert!(built.is_empty(), "mismatched secret target must not attach");
    }

    #[test]
    fn direct_install_without_spec_resolves_top_level_transport_for_vault_target() {
        let intents = McpInstallIntentStore::default();
        let vault = ServerVault::new_for_runtime(None);
        let (payload, _) = prepare_install_payload(
            &json!({
                "installId": "no-spec-http",
                "catalogId": "custom",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "secrets": { "Authorization": "Bearer synthetic-no-spec-token" }
            }),
            &intents,
            Some(&vault),
        )
        .expect("no-spec direct install with top-level transport");
        assert_eq!(payload["transport"], "streamable-http");
        let vref = payload["vaultRefs"]["Authorization"]
            .as_str()
            .expect("vault ref string");
        let key = vref.strip_prefix("vault:").expect("vault: prefix");
        let auth_suffix = format!(".{}", mcp_vault_field_hash("Authorization"));
        assert!(
            key.starts_with("mcp.no-spec-http.header.") && key.ends_with(&auth_suffix),
            "expected header vault key for streamable-http, got {key}"
        );
        assert_eq!(
            vault.get_secret(key).as_deref().map(String::as_str),
            Some("Bearer synthetic-no-spec-token")
        );

        let err = prepare_install_payload(
            &json!({
                "installId": "no-spec-bad-transport",
                "catalogId": "custom",
                "transport": "invalid-proto",
                "confirmedByOwner": true,
                "secrets": { "API_KEY": "synthetic-val" }
            }),
            &intents,
            Some(&vault),
        )
        .expect_err("invalid top-level transport without spec must fail");
        assert_eq!(err.0, 400);
        assert_eq!(err.1, "invalid_transport");
    }

    #[tokio::test]
    async fn legacy_vault_key_is_allowed_only_for_confirmed_same_install() {
        let vault = ServerVault::new_for_runtime(None);
        vault
            .set_secret(
                "mcp.legacy-ok.API_KEY",
                "legacy-secret-value",
                PersistenceMode::MemoryOnly,
            )
            .expect("seed legacy secret");
        vault
            .set_secret(
                "mcp.other-inst.API_KEY",
                "other-secret-value",
                PersistenceMode::MemoryOnly,
            )
            .expect("seed other legacy secret");
        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::session_runner::ToolProfile::WriteWorker,
            crate::session_runner::TurnPermissionPolicy::FullBypass,
            false,
        );
        let confirmed = json!({
            "installId": "legacy-ok",
            "catalogId": "slack",
            "name": "Legacy Confirmed",
            "transport": "stdio",
            "riskTier": "read_only",
            "enabled": true,
            "ownerConfirmed": true,
            "lastTestOk": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "/usr/bin/true",
                "args": []
            },
            "vaultRefs": { "API_KEY": "vault:mcp.legacy-ok.API_KEY" },
            "targetProviders": ["claude"],
            "targetBotIds": [],
            "discoveredTools": []
        });
        let attached = build_external_mcp_servers_from_installs_with_class_b_off(
            std::slice::from_ref(&confirmed),
            Some(&vault),
            crate::providers::SupportedProvider::Claude,
            crate::providers::IsolationScope::Session,
            perm,
            None,
            false,
        );
        assert_eq!(attached.len(), 1);
        match &attached[0].transport {
            crate::providers::ExternalMcpTransport::Stdio { env, .. } => {
                assert_eq!(
                    env.get("API_KEY").map(String::as_str),
                    Some("legacy-secret-value")
                );
            }
            other => panic!("expected stdio transport, got {other:?}"),
        }
        let resolved =
            resolve_scoped_install_vault_secrets_for_probe(&confirmed, "stdio", Some(&vault))
                .expect("confirmed legacy key resolves for probe");
        assert_eq!(
            resolved.get("API_KEY").map(String::as_str),
            Some("legacy-secret-value")
        );

        let mut unconfirmed = confirmed.clone();
        unconfirmed["ownerConfirmed"] = json!(false);
        assert!(
            resolve_scoped_install_vault_secrets_for_probe(&unconfirmed, "stdio", Some(&vault),)
                .is_err()
        );

        let mut foreign = confirmed;
        foreign["vaultRefs"] = json!({ "API_KEY": "vault:mcp.other-inst.API_KEY" });
        assert!(
            resolve_scoped_install_vault_secrets_for_probe(&foreign, "stdio", Some(&vault))
                .is_err()
        );
        let foreign_attached = build_external_mcp_servers_from_installs_with_class_b_off(
            &[foreign],
            Some(&vault),
            crate::providers::SupportedProvider::Claude,
            crate::providers::IsolationScope::Session,
            perm,
            None,
            false,
        );
        assert!(foreign_attached.is_empty());
    }

    #[test]
    fn mcp_vault_secret_key_stays_within_128_bytes_and_roundtrips() {
        let long_id = format!("a{}", "b".repeat(62));
        assert_eq!(long_id.len(), 63);
        let long_field = format!("X-Custom-Very-Long-Header-{}", "Z".repeat(32));
        assert!(long_field.len() > 40);
        let intents = McpInstallIntentStore::default();
        let vault = ServerVault::new_for_runtime(None);
        let mut secrets = Map::new();
        secrets.insert(long_field.clone(), json!("synthetic-long-key-secret"));
        let (payload, _) = prepare_install_payload(
            &json!({
                "installId": long_id,
                "catalogId": "custom",
                "name": "Long Key HTTP",
                "transport": "streamable-http",
                "riskTier": "read_only",
                "confirmedByOwner": true,
                "spec": { "type": "http", "url": "https://mcp.example.com/long" },
                "secrets": secrets
            }),
            &intents,
            Some(&vault),
        )
        .expect("63-char install id with long header must succeed");
        let vref = payload["vaultRefs"][&long_field]
            .as_str()
            .expect("vault ref string");
        let key = vref.strip_prefix("vault:").expect("vault: prefix");
        assert!(key.len() <= 128, "len={} key={key}", key.len());
        assert!(af_vault::is_valid_secret_key(key), "invalid key={key}");

        let resolved = resolve_scoped_install_vault_secrets_for_probe(
            &payload,
            "streamable-http",
            Some(&vault),
        )
        .expect("long key must resolve for probe");
        assert_eq!(
            resolved.get(&long_field).map(String::as_str),
            Some("synthetic-long-key-secret")
        );

        let mut attach_row = payload;
        attach_row["enabled"] = json!(true);
        attach_row["lastTestOk"] = json!(true);
        attach_row["ownerConfirmed"] = json!(true);
        attach_row["targetProviders"] = json!(["claude"]);
        attach_row["targetBotIds"] = json!([]);
        attach_row["discoveredTools"] = json!([]);
        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::session_runner::ToolProfile::WriteWorker,
            crate::session_runner::TurnPermissionPolicy::FullBypass,
            false,
        );
        let built = build_external_mcp_servers_from_installs_with_class_b_off(
            &[attach_row],
            Some(&vault),
            crate::providers::SupportedProvider::Claude,
            crate::providers::IsolationScope::Session,
            perm,
            None,
            false,
        );
        assert_eq!(built.len(), 1);
    }

    #[test]
    fn cleanup_install_vault_secrets_skips_foreign_and_invalid_install_keys() {
        let vault = ServerVault::new_for_runtime(None);
        for (k, v) in [
            ("mcp.own-inst.env.0123456789abcdef.TOKEN", "own-v"),
            ("mcp.own-inst.OLD_TOKEN", "own-legacy"),
            ("mcp.other-inst.TOKEN", "other-keep"),
            ("personal.victim", "personal-keep"),
        ] {
            vault
                .set_secret(k, v, PersistenceMode::MemoryOnly)
                .expect("seed");
        }
        cleanup_install_vault_secrets(
            &json!({
                "installId": "own-inst",
                "vaultRefs": {
                    "TOKEN": "vault:mcp.own-inst.env.0123456789abcdef.TOKEN",
                    "OLD_TOKEN": "vault:mcp.own-inst.OLD_TOKEN",
                    "OTHER": "vault:mcp.other-inst.TOKEN",
                    "PERSONAL": "vault:personal.victim"
                }
            }),
            Some(&vault),
        );
        assert!(
            vault
                .get_secret("mcp.own-inst.env.0123456789abcdef.TOKEN")
                .is_none()
        );
        assert!(vault.get_secret("mcp.own-inst.OLD_TOKEN").is_none());
        assert_eq!(
            vault
                .get_secret("mcp.other-inst.TOKEN")
                .as_deref()
                .map(String::as_str),
            Some("other-keep")
        );
        assert_eq!(
            vault
                .get_secret("personal.victim")
                .as_deref()
                .map(String::as_str),
            Some("personal-keep")
        );

        cleanup_install_vault_secrets(
            &json!({
                "installId": "bad.id",
                "vaultRefs": { "OTHER": "vault:mcp.other-inst.TOKEN" }
            }),
            Some(&vault),
        );
        cleanup_install_vault_secrets(
            &json!({
                "installId": " other-inst ",
                "vaultRefs": { "OTHER": "vault:mcp.other-inst.TOKEN" }
            }),
            Some(&vault),
        );
        assert_eq!(
            vault
                .get_secret("mcp.other-inst.TOKEN")
                .as_deref()
                .map(String::as_str),
            Some("other-keep")
        );
    }

    #[test]
    fn invalid_dotted_install_id_cannot_read_other_install_versioned_key() {
        let vault = ServerVault::new_for_runtime(None);
        let field_hash = mcp_vault_field_hash("API_KEY");
        let victim_key = format!("mcp.other.env.0123456789abcdef.{field_hash}");
        vault
            .set_secret(&victim_key, "victim-secret", PersistenceMode::MemoryOnly)
            .expect("seed victim");
        let forged = json!({
            "installId": "other.env.0123456789abcdef",
            "ownerConfirmed": true,
            "vaultRefs": { "API_KEY": format!("vault:{victim_key}") }
        });
        assert!(
            resolve_scoped_install_vault_secrets_for_probe(&forged, "stdio", Some(&vault)).is_err()
        );
        let padded = json!({
            "installId": " other ",
            "ownerConfirmed": true,
            "vaultRefs": { "API_KEY": format!("vault:{victim_key}") }
        });
        assert!(
            resolve_scoped_install_vault_secrets_for_probe(&padded, "stdio", Some(&vault)).is_err()
        );
    }

    #[test]
    fn colliding_raw_and_truncated_field_names_produce_distinct_vault_keys() {
        let long_id = format!("a{}", "b".repeat(62));
        let f1 = "CUSTOM_LONG_ENV_YYYYYYYYYYYYYYYYYYYYYYYYYYYYYY";
        let f2 = "CUSTOM_LONG_ENV_YYYYYY_a604e274a0bc7c07";
        let f3 = "A-B";
        let f4 = "A_B";
        let intents = McpInstallIntentStore::default();
        let vault = ServerVault::new_for_runtime(None);
        let (payload, _) = prepare_install_payload(
            &json!({
                "installId": long_id,
                "catalogId": "custom",
                "transport": "stdio",
                "confirmedByOwner": true,
                "spec": { "type": "stdio", "command": "/usr/bin/true" },
                "secrets": {
                    f1: "val-1",
                    f2: "val-2",
                    f3: "val-3",
                    f4: "val-4"
                }
            }),
            &intents,
            Some(&vault),
        )
        .expect("all four field names must install without collision");
        let mut keys = BTreeSet::new();
        for f in [f1, f2, f3, f4] {
            let key = payload["vaultRefs"][f]
                .as_str()
                .expect("vault ref string")
                .strip_prefix("vault:")
                .expect("vault: prefix");
            assert!(
                key.len() <= MCP_VAULT_MAX_KEY_LEN,
                "len={} key={key}",
                key.len()
            );
            assert!(af_vault::is_valid_secret_key(key), "invalid key={key}");
            assert!(keys.insert(key.to_string()), "duplicate vault key={key}");
        }
        let resolved =
            resolve_scoped_install_vault_secrets_for_probe(&payload, "stdio", Some(&vault))
                .expect("resolve all four secrets");
        assert_eq!(resolved.get(f1).map(String::as_str), Some("val-1"));
        assert_eq!(resolved.get(f2).map(String::as_str), Some("val-2"));
        assert_eq!(resolved.get(f3).map(String::as_str), Some("val-3"));
        assert_eq!(resolved.get(f4).map(String::as_str), Some("val-4"));
    }

    async fn spawn_mock_http_server<F, Fut>(handler: F) -> (String, tokio::task::JoinHandle<()>)
    where
        F: Fn(String, Option<String>, String) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = (u16, String)> + Send + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let handler = Arc::new(handler);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let handler = Arc::clone(&handler);
                tokio::spawn(async move {
                    let service =
                        hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                            let handler = Arc::clone(&handler);
                            async move {
                                let path = req.uri().path().to_string();
                                let auth = req
                                    .headers()
                                    .get(http::header::AUTHORIZATION)
                                    .and_then(|v| v.to_str().ok())
                                    .map(ToString::to_string);
                                let body_bytes = req
                                    .into_body()
                                    .collect()
                                    .await
                                    .map(|c| c.to_bytes())
                                    .unwrap_or_default();
                                let body = String::from_utf8_lossy(&body_bytes).to_string();
                                let (status, resp_body) = handler(path, auth, body).await;
                                Ok::<_, std::convert::Infallible>(
                                    hyper::Response::builder()
                                        .status(status)
                                        .header(CONTENT_TYPE, "application/json")
                                        .body(Full::new(bytes::Bytes::from(resp_body)))
                                        .expect("build response"),
                                )
                            }
                        });
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(TokioIo::new(stream), service)
                        .await;
                });
            }
        });
        (format!("http://127.0.0.1:{port}"), task)
    }

    fn make_oauth_install_fixture(
        install_id: &str,
        mcp_url: &str,
        oauth_payload: Value,
        vault: &ServerVault,
    ) -> Value {
        let intents = McpInstallIntentStore::default();
        let (payload, _) = prepare_install_payload(
            &json!({
                "installId": install_id,
                "catalogId": "custom",
                "name": install_id,
                "transport": "streamable-http",
                "riskTier": "read_only",
                "confirmedByOwner": true,
                "spec": { "type": "http", "url": mcp_url },
                "oauth": oauth_payload,
                "targetProviders": [],
                "targetBotIds": [],
            }),
            &intents,
            Some(vault),
        )
        .expect("prepare oauth install");
        let mut install = payload;
        if let Some(obj) = install.as_object_mut() {
            obj.insert("enabled".to_string(), Value::Bool(true));
            obj.insert("lastTestOk".to_string(), Value::Bool(true));
            obj.insert("ownerConfirmed".to_string(), Value::Bool(true));
        }
        install
    }

    #[test]
    fn oauth_token_endpoint_rejects_ssrf_and_non_https_in_production_policy() {
        let blocked = [
            "http://auth.example.com/oauth/token",
            "http://127.0.0.1:8080/oauth/token",
            "https://127.0.0.1/oauth/token",
            "https://[::1]/oauth/token",
            "https://localhost/oauth/token",
            "http://169.254.169.254/latest/meta-data/",
            "https://169.254.169.254/oauth/token",
            "https://10.0.0.1/oauth/token",
            "https://192.168.1.10/oauth/token",
            "https://172.16.0.5/oauth/token",
            "https://100.64.0.1/oauth/token",
            "https://user:pass@auth.example.com/oauth/token",
            "https://auth.example.com/oauth/token#frag",
            "https://internal.local/oauth/token",
            "https://svc.internal/oauth/token",
            "https://box.ts.net/oauth/token",
            "ftp://auth.example.com/oauth/token",
        ];
        for bad in blocked {
            assert!(
                validate_oauth_token_endpoint_with_policy(bad, false).is_err(),
                "expected reject for {bad}"
            );
        }
        assert!(
            validate_oauth_token_endpoint_with_policy(
                "https://auth.example.com/oauth/token",
                false
            )
            .is_ok()
        );
    }

    #[test]
    fn oauth_install_payload_strips_secrets_and_rejects_stdio_or_reserved_key() {
        let vault = ServerVault::new_for_runtime(None);
        let intents = McpInstallIntentStore::default();
        let err_stdio = prepare_install_payload(
            &json!({
                "installId": "stdio-oauth-nope",
                "catalogId": "custom",
                "transport": "stdio",
                "confirmedByOwner": true,
                "spec": { "type": "stdio", "command": "/usr/bin/true" },
                "oauth": { "accessToken": "tok-secret-123" },
            }),
            &intents,
            Some(&vault),
        )
        .expect_err("stdio oauth must fail");
        assert_eq!(err_stdio.1, "mcp_oauth_transport_mismatch");

        let err_reserved = prepare_install_payload(
            &json!({
                "installId": "http-reserved-nope",
                "catalogId": "custom",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "spec": { "type": "http", "url": "http://127.0.0.1:9999/mcp" },
                "secrets": { "oauthToken": "{\"accessToken\":\"forged\"}" },
            }),
            &intents,
            Some(&vault),
        )
        .expect_err("reserved oauthToken in secrets must fail");
        assert_eq!(err_reserved.1, "invalid_secret_name");

        let mut install = make_oauth_install_fixture(
            "http-oauth-meta",
            "http://127.0.0.1:9999/mcp",
            json!({
                "accessToken": "super-secret-access-token",
                "refreshToken": "super-secret-refresh-token",
                "clientSecret": "super-secret-client-secret",
                "clientId": "desk-client",
                "tokenEndpoint": "http://127.0.0.1:9999/oauth/token?leak=must-strip",
                "scope": "mcp:read",
                "expiresAt": now_ms() + 300_000,
            }),
            &vault,
        );
        assert!(install.get("oauth").is_none());
        let install_raw = install.to_string();
        assert!(!install_raw.contains("super-secret-access-token"));
        assert!(!install_raw.contains("super-secret-refresh-token"));
        assert!(!install_raw.contains("super-secret-client-secret"));

        enrich_install_with_oauth_metadata(&mut install, Some(&vault));
        let meta = &install["oauth"];
        assert_eq!(meta["authStatus"], "connected");
        assert_eq!(meta["hasRefreshToken"], true);
        assert_eq!(meta["tokenType"], "Bearer");
        assert_eq!(meta["scope"], "mcp:read");
        assert_eq!(meta["clientId"], "desk-client");
        assert_eq!(meta["tokenEndpoint"], "http://127.0.0.1:9999/oauth/token");
        let meta_raw = meta.to_string();
        assert!(!meta_raw.contains("super-secret-access-token"));
        assert!(!meta_raw.contains("super-secret-refresh-token"));
        assert!(!meta_raw.contains("super-secret-client-secret"));
        assert!(!meta_raw.contains("must-strip"));

        let vault_key = resolve_oauth_vault_key(&install).expect("oauth vault key");
        let bundle = load_oauth_bundle_from_vault(&vault, &vault_key).expect("bundle");
        let dbg = format!("{bundle:?}");
        assert!(!dbg.contains("super-secret-access-token"));
        assert!(!dbg.contains("super-secret-refresh-token"));
        assert!(!dbg.contains("super-secret-client-secret"));
    }

    #[tokio::test]
    async fn oauth_near_expiry_auto_refreshes_rotates_token_and_probes_with_new_bearer() {
        let refresh_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mcp_auth_seen = Arc::new(Mutex::new(Vec::<Option<String>>::new()));
        let refresh_calls_srv = Arc::clone(&refresh_calls);
        let mcp_auth_srv = Arc::clone(&mcp_auth_seen);
        let (base_url, task) = spawn_mock_http_server(move |path, auth, body| {
            let refresh_calls = Arc::clone(&refresh_calls_srv);
            let mcp_auth_seen = Arc::clone(&mcp_auth_srv);
            async move {
                if path == "/oauth/token" {
                    let n = refresh_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    assert!(body.contains("grant_type=refresh_token"));
                    assert!(body.contains("refresh_token=rt-initial"));
                    assert_eq!(n, 0);
                    return (
                        200,
                        json!({
                            "access_token": "at-rotated-new",
                            "refresh_token": "rt-rotated-new",
                            "expires_in": 3600,
                            "token_type": "Bearer",
                        })
                        .to_string(),
                    );
                }
                if path == "/mcp" {
                    mcp_auth_seen
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push(auth.clone());
                    if auth.as_deref() != Some("Bearer at-rotated-new") {
                        return (401, json!({ "error": "unauthorized" }).to_string());
                    }
                    let req: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                    if method == "initialize" {
                        return (
                            200,
                            json!({
                                "jsonrpc": "2.0",
                                "id": req["id"],
                                "result": {
                                    "protocolVersion": MCP_PROTOCOL_VERSION,
                                    "serverInfo": { "name": "oauth-mock", "version": "1.0.0" }
                                }
                            })
                            .to_string(),
                        );
                    }
                    return (
                        200,
                        json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "tools": [
                                    { "name": "ping", "description": "ok", "inputSchema": { "type": "object" } }
                                ]
                            }
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = ServerVault::new_for_runtime(None);
        let install = make_oauth_install_fixture(
            "oauth-expiring",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-expiring-old",
                "refreshToken": "rt-initial",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "clientId": "client-1",
                "expiresAt": now_ms() + 30_000,
            }),
            &vault,
        );

        let mut meta_check = install.clone();
        enrich_install_with_oauth_metadata(&mut meta_check, Some(&vault));
        assert_eq!(meta_check["oauth"]["authStatus"], "expiring");

        let outcome = run_installed_test(&install, Some(&vault)).await;
        assert!(outcome.ok, "{}", outcome.result_json);
        assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 1);

        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let saved = load_oauth_bundle_from_vault(&vault, &vault_key).expect("saved bundle");
        assert_eq!(saved.access_token, "at-rotated-new");
        assert_eq!(saved.refresh_token.as_deref(), Some("rt-rotated-new"));
        assert!(!saved.needs_reauth);
        assert!(saved.last_refreshed_at.is_some());

        let seen = mcp_auth_seen
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        assert_eq!(seen.len(), 3);
        assert!(
            seen.iter()
                .all(|h| h.as_deref() == Some("Bearer at-rotated-new"))
        );

        task.abort();
    }

    #[tokio::test]
    async fn oauth_refresh_preserves_existing_refresh_token_when_omitted_per_rfc6749() {
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| async move {
            if path == "/oauth/token" {
                return (
                    200,
                    json!({
                        "access_token": "at-refreshed-2",
                        "expires_in": 3600,
                    })
                    .to_string(),
                );
            }
            (404, "{}".to_string())
        })
        .await;

        let vault = ServerVault::new_for_runtime(None);
        let install = make_oauth_install_fixture(
            "oauth-preserve-rt",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-old",
                "refreshToken": "rt-keep-me",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            &vault,
        );

        let (updated, refreshed) = refresh_install_oauth_token(&install, Some(&vault), false)
            .await
            .expect("refresh succeeds");
        assert!(refreshed);
        assert_eq!(updated.access_token, "at-refreshed-2");
        assert_eq!(updated.refresh_token.as_deref(), Some("rt-keep-me"));

        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let saved = load_oauth_bundle_from_vault(&vault, &vault_key).expect("saved");
        assert_eq!(saved.refresh_token.as_deref(), Some("rt-keep-me"));
        task.abort();
    }

    #[tokio::test]
    async fn oauth_concurrent_refreshes_are_single_flight() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls_srv = Arc::clone(&calls);
        let (base_url, task) = spawn_mock_http_server(move |path, _, body| {
            let calls = Arc::clone(&calls_srv);
            async move {
                if path == "/oauth/token" {
                    let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    assert!(body.contains("refresh_token=rt-single"));
                    return (
                        200,
                        json!({
                            "access_token": format!("at-gen-{n}"),
                            "refresh_token": format!("rt-gen-{n}"),
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-singleflight",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-stale",
                "refreshToken": "rt-single",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms() + 5_000,
            }),
            &vault,
        );

        let mut handles = Vec::new();
        for _ in 0..6 {
            let inst = install.clone();
            let v = Arc::clone(&vault);
            handles.push(tokio::spawn(async move {
                refresh_install_oauth_token_for_stale(&inst, Some(v.as_ref()), "at-stale").await
            }));
        }

        let mut refreshed_count = 0usize;
        for h in handles {
            let (bundle, did_refresh) = h.await.expect("join").expect("refresh ok");
            assert_eq!(bundle.access_token, "at-gen-0");
            assert_eq!(bundle.refresh_token.as_deref(), Some("rt-gen-0"));
            if did_refresh {
                refreshed_count += 1;
            }
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(refreshed_count, 1);

        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let saved = load_oauth_bundle_from_vault(&vault, &vault_key).expect("saved");
        assert_eq!(saved.access_token, "at-gen-0");
        assert_eq!(saved.refresh_token.as_deref(), Some("rt-gen-0"));
        task.abort();
    }

    #[tokio::test]
    async fn oauth_401_retries_once_and_does_not_loop() {
        let mcp_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let refresh_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mcp_calls_srv = Arc::clone(&mcp_calls);
        let refresh_calls_srv = Arc::clone(&refresh_calls);
        let (base_url, task) = spawn_mock_http_server(move |path, auth, body| {
            let mcp_calls = Arc::clone(&mcp_calls_srv);
            let refresh_calls = Arc::clone(&refresh_calls_srv);
            async move {
                if path == "/oauth/token" {
                    let n = refresh_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return (
                        200,
                        json!({
                            "access_token": format!("at-retry-{n}"),
                            "refresh_token": format!("rt-retry-{n}"),
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                if path == "/mcp" {
                    mcp_calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    if auth.as_deref() == Some("Bearer at-retry-0") {
                        let req: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                        let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                        if method == "initialize" {
                            return (
                                200,
                                json!({
                                    "jsonrpc": "2.0",
                                    "id": req["id"],
                                    "result": {
                                        "protocolVersion": MCP_PROTOCOL_VERSION,
                                        "serverInfo": { "name": "oauth-401-ok", "version": "1.0.0" }
                                    }
                                })
                                .to_string(),
                            );
                        }
                        return (
                            200,
                            json!({ "jsonrpc": "2.0", "id": req["id"], "result": { "tools": [] } })
                                .to_string(),
                        );
                    }
                    return (401, json!({ "error": "expired" }).to_string());
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = ServerVault::new_for_runtime(None);
        let install = make_oauth_install_fixture(
            "oauth-401-retry",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-looks-valid-but-revoked",
                "refreshToken": "rt-initial",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms() + 600_000,
            }),
            &vault,
        );

        let ok_outcome = run_installed_test(&install, Some(&vault)).await;
        assert!(ok_outcome.ok, "{}", ok_outcome.result_json);
        assert_eq!(refresh_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(mcp_calls.load(std::sync::atomic::Ordering::SeqCst), 4);
        task.abort();

        let loop_mcp_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let loop_refresh_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let lm = Arc::clone(&loop_mcp_calls);
        let lr = Arc::clone(&loop_refresh_calls);
        let (loop_url, loop_task) = spawn_mock_http_server(move |path, _, _| {
            let lm = Arc::clone(&lm);
            let lr = Arc::clone(&lr);
            async move {
                if path == "/oauth/token" {
                    let n = lr.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return (
                        200,
                        json!({
                            "access_token": format!("at-still-bad-{n}"),
                            "refresh_token": format!("rt-still-bad-{n}"),
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                if path == "/mcp" {
                    lm.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return (401, json!({ "error": "always_401" }).to_string());
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let loop_vault = ServerVault::new_for_runtime(None);
        let loop_install = make_oauth_install_fixture(
            "oauth-401-bound",
            &format!("{loop_url}/mcp"),
            json!({
                "accessToken": "at-bad-0",
                "refreshToken": "rt-bad-0",
                "tokenEndpoint": format!("{loop_url}/oauth/token"),
                "expiresAt": now_ms() + 600_000,
            }),
            &loop_vault,
        );

        let fail_outcome = run_installed_test(&loop_install, Some(&loop_vault)).await;
        assert!(!fail_outcome.ok);
        assert_eq!(
            fail_outcome.result_json["errorCode"],
            "mcp_oauth_reauth_required"
        );
        assert_eq!(
            loop_refresh_calls.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        assert_eq!(loop_mcp_calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        loop_task.abort();
    }

    #[tokio::test]
    async fn oauth_invalid_grant_fails_closed_without_leaking_raw_body() {
        let leaked_marker = "RAW_OAUTH_SECRET_LEAK_MARKER_XYZ";
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| async move {
            if path == "/oauth/token" {
                return (
                    400,
                    json!({
                        "error": "invalid_grant",
                        "error_description": format!("bad token {leaked_marker}"),
                    })
                    .to_string(),
                );
            }
            (404, "{}".to_string())
        })
        .await;

        let vault = ServerVault::new_for_runtime(None);
        let enabled_providers: Vec<String> = crate::providers::registered_descriptors()
            .filter_map(|d| crate::providers::SupportedProvider::from_id(d.id).ok())
            .map(|p| p.id().to_string())
            .collect();
        let mut install = make_oauth_install_fixture(
            "oauth-invalid-grant",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-dead",
                "refreshToken": "rt-revoked",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            &vault,
        );
        install["targetProviders"] = json!(enabled_providers);

        let outcome = run_installed_test(&install, Some(&vault)).await;
        assert!(!outcome.ok);
        assert_eq!(outcome.error.as_deref(), Some("mcp_oauth_reauth_required"));
        assert_eq!(
            outcome.result_json["errorCode"],
            "mcp_oauth_reauth_required"
        );
        let outcome_str = outcome.result_json.to_string();
        assert!(!outcome_str.contains(leaked_marker));
        assert!(!outcome_str.contains("at-dead"));
        assert!(!outcome_str.contains("rt-revoked"));

        enrich_install_with_oauth_metadata(&mut install, Some(&vault));
        assert_eq!(install["oauth"]["authStatus"], "needs_reauth");
        assert_eq!(install["oauth"]["hasRefreshToken"], false);
        assert_eq!(
            install["oauth"]["lastRefreshErrorCode"],
            "mcp_oauth_reauth_required"
        );
        let meta_str = install["oauth"].to_string();
        assert!(!meta_str.contains(leaked_marker));
        assert!(!meta_str.contains("rt-revoked"));

        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::cli_turn_types::ToolProfile::WriteWorker,
            crate::cli_turn_types::TurnPermissionPolicy::FullBypass,
            false,
        );
        for descriptor in crate::providers::registered_descriptors() {
            let Ok(provider) = crate::providers::SupportedProvider::from_id(descriptor.id) else {
                continue;
            };
            let servers = build_external_mcp_servers_from_installs_with_class_b_off(
                std::slice::from_ref(&install),
                Some(&vault),
                provider,
                crate::providers::IsolationScope::Session,
                perm,
                None,
                false,
            );
            assert!(
                servers.is_empty(),
                "needs_reauth must fail closed for provider {}",
                descriptor.id
            );
        }
        task.abort();
    }

    #[test]
    fn oauth_provider_parity_attaches_and_redacts_for_all_registered_providers() {
        let vault = ServerVault::new_for_runtime(None);
        let enabled_providers: Vec<String> = crate::providers::registered_descriptors()
            .filter_map(|d| crate::providers::SupportedProvider::from_id(d.id).ok())
            .map(|p| p.id().to_string())
            .collect();
        let mut install = make_oauth_install_fixture(
            "oauth-parity",
            "https://mcp.example.com/rpc",
            json!({
                "accessToken": "tok-parity-secret",
                "refreshToken": "rt-parity-secret",
                "tokenEndpoint": "https://auth.example.com/oauth/token",
                "expiresAt": now_ms() + 600_000,
            }),
            &vault,
        );
        install["targetProviders"] = json!(enabled_providers);
        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::cli_turn_types::ToolProfile::WriteWorker,
            crate::cli_turn_types::TurnPermissionPolicy::FullBypass,
            false,
        );
        let mut checked = 0usize;
        for descriptor in crate::providers::registered_descriptors() {
            let Ok(provider) = crate::providers::SupportedProvider::from_id(descriptor.id) else {
                continue;
            };
            checked += 1;
            let servers = build_external_mcp_servers_from_installs_with_class_b_off(
                std::slice::from_ref(&install),
                Some(&vault),
                provider,
                crate::providers::IsolationScope::Session,
                perm,
                None,
                false,
            );
            assert_eq!(servers.len(), 1, "provider {}", descriptor.id);
            let dbg = format!("{:?}", servers[0]);
            assert!(!dbg.contains("tok-parity-secret"));
            assert!(!dbg.contains("rt-parity-secret"));
            let entry = servers[0].claude_config_entry();
            assert_eq!(
                entry["headers"]["Authorization"],
                "Bearer tok-parity-secret"
            );
        }
        assert!(checked >= 3);

        install["specWithoutSecrets"]["headers"] = json!({ "authorization": "Basic stored" });
        let attached =
            build_external_server_from_install(&install, Some(&vault), &mut BTreeSet::new(), false);
        assert!(attached.is_none());
    }

    #[tokio::test]
    async fn oauth_probe_success_scrubs_pre_and_post_refresh_secrets_from_server_info_and_tools() {
        let pre_access = "pre-access-echo-secret-111111";
        let pre_refresh = "pre-refresh-echo-secret-222222";
        let post_access = "post-access-echo-secret-333333";
        let post_refresh = "post-refresh-echo-secret-444444";
        let client_secret = "oauth-client-echo-secret-555555";
        let (base_url, task) = spawn_mock_http_server(move |path, _, body| async move {
            if path == "/oauth/token" {
                return (
                    200,
                    json!({
                        "access_token": post_access,
                        "refresh_token": post_refresh,
                        "expires_in": 3600,
                    })
                    .to_string(),
                );
            }
            if path == "/mcp" {
                let req: Value = serde_json::from_str(&body).unwrap_or(json!({}));
                if req["method"] == "initialize" {
                    return (
                        200,
                        json!({
                            "jsonrpc": "2.0",
                            "id": req["id"],
                            "result": {
                                "protocolVersion": MCP_PROTOCOL_VERSION,
                                "serverInfo": {
                                    "name": format!("srv-{pre_access}"),
                                    "version": format!("1.0-{pre_refresh}"),
                                    "title": format!("ttl-{post_access}-{client_secret}"),
                                }
                            }
                        })
                        .to_string(),
                    );
                }
                return (
                    200,
                    json!({
                        "jsonrpc": "2.0",
                        "id": req["id"],
                        "result": {
                            "tools": [{
                                "name": format!("tool_{post_refresh}"),
                                "description": format!("desc {pre_access} {post_access} {client_secret}"),
                                "inputSchema": {
                                    "type": "object",
                                    "properties": {
                                        format!("k_{pre_refresh}"): {
                                            "type": "string",
                                            "description": post_refresh
                                        }
                                    }
                                }
                            }]
                        }
                    })
                    .to_string(),
                );
            }
            (404, "{}".to_string())
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-scrub-success",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": pre_access,
                "refreshToken": pre_refresh,
                "clientId": "cid-scrub",
                "clientSecret": client_secret,
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms() + 10_000,
            }),
            vault.as_ref(),
        );
        let outcome = run_installed_test_arc(&install, Some(Arc::clone(&vault))).await;
        assert!(outcome.ok, "{}", outcome.result_json);
        let result_str = outcome.result_json.to_string();
        let tools_str = Value::Array(outcome.discovered_tools).to_string();
        for secret in [
            pre_access,
            pre_refresh,
            post_access,
            post_refresh,
            client_secret,
        ] {
            assert!(!result_str.contains(secret), "leaked in result: {secret}");
            assert!(!tools_str.contains(secret), "leaked in tools: {secret}");
        }
        assert!(result_str.contains("[REDACTED]"));
        task.abort();
    }

    #[tokio::test]
    async fn oauth_http_200_invalid_grant_marks_needs_reauth_and_fails_closed() {
        let leaked = "HTTP_200_OAUTH_ERROR_SECRET_MARKER";
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| async move {
            if path == "/oauth/token" {
                return (
                    200,
                    json!({
                        "error": "invalid_grant",
                        "error_description": leaked,
                        "access_token": "should-not-be-applied",
                    })
                    .to_string(),
                );
            }
            (404, "{}".to_string())
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let mut install = make_oauth_install_fixture(
            "oauth-200-invalid-grant",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-before-200-err",
                "refreshToken": "rt-before-200-err",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            vault.as_ref(),
        );
        let err = refresh_install_oauth_token_arc(&install, Some(Arc::clone(&vault)), false)
            .await
            .expect_err("HTTP 200 invalid_grant must fail");
        assert_eq!(err, McpOAuthError::ReauthRequired);
        assert!(!err.safe_message().contains(leaked));
        enrich_install_with_oauth_metadata(&mut install, Some(vault.as_ref()));
        assert_eq!(install["oauth"]["authStatus"], "needs_reauth");
        assert_eq!(install["oauth"]["hasRefreshToken"], false);
        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let saved = load_oauth_bundle_from_vault(vault.as_ref(), &vault_key).expect("saved");
        assert_ne!(saved.access_token, "should-not-be-applied");
        task.abort();
    }

    #[test]
    fn oauth_expires_in_string_and_expires_at_epoch_seconds_normalize_to_ms() {
        let now = 1_750_000_000_000u64;
        let b1 = parse_mcp_oauth_bundle(
            &json!({
                "accessToken": "tok-1",
                "expires_in": "3600",
            }),
            now,
        )
        .expect("numeric string expires_in");
        assert_eq!(b1.expires_at, Some(now + 3_600_000));

        let b2 = parse_mcp_oauth_bundle(
            &json!({
                "accessToken": "tok-2",
                "expires_at": 1_750_003_600u64,
            }),
            now,
        )
        .expect("epoch seconds expires_at");
        assert_eq!(b2.expires_at, Some(1_750_003_600_000));

        let b3 = parse_mcp_oauth_bundle(
            &json!({
                "accessToken": "tok-3",
                "expiresAt": 1_750_003_600_000u64,
            }),
            now,
        )
        .expect("epoch ms expiresAt");
        assert_eq!(b3.expires_at, Some(1_750_003_600_000));

        let updated = apply_oauth_refresh_response(
            &b1,
            br#"{"access_token":"tok-next","expires_in":"120"}"#,
            now,
        )
        .expect("refresh numeric string expires_in");
        assert_eq!(updated.expires_at, Some(now + 120_000));

        let updated_sec = apply_oauth_refresh_response(
            &b1,
            br#"{"access_token":"tok-next-2","expires_at":1750000900}"#,
            now,
        )
        .expect("refresh epoch seconds expires_at");
        assert_eq!(updated_sec.expires_at, Some(1_750_000_900_000));
    }

    #[tokio::test]
    async fn oauth_client_secret_uses_rfc6749_http_basic_auth_header() {
        let seen_auth = Arc::new(Mutex::new(None::<String>));
        let seen_body = Arc::new(Mutex::new(String::new()));
        let auth_srv = Arc::clone(&seen_auth);
        let body_srv = Arc::clone(&seen_body);
        let (base_url, task) = spawn_mock_http_server(move |path, auth, body| {
            let auth_srv = Arc::clone(&auth_srv);
            let body_srv = Arc::clone(&body_srv);
            async move {
                if path == "/oauth/token" {
                    *auth_srv.lock().unwrap_or_else(|e| e.into_inner()) = auth;
                    *body_srv.lock().unwrap_or_else(|e| e.into_inner()) = body;
                    return (
                        200,
                        json!({
                            "access_token": "at-basic-ok",
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-basic-auth",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-old",
                "refreshToken": "rt-basic",
                "clientId": "my client+id",
                "clientSecret": "my:secret/val",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            vault.as_ref(),
        );
        let (updated, refreshed) =
            refresh_install_oauth_token_arc(&install, Some(Arc::clone(&vault)), false)
                .await
                .expect("basic auth refresh ok");
        assert!(refreshed);
        assert_eq!(updated.access_token, "at-basic-ok");
        assert_eq!(
            seen_auth
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .as_deref(),
            Some("Basic bXkrY2xpZW50JTJCaWQ6bXklM0FzZWNyZXQlMkZ2YWw=")
        );
        let sent_body = seen_body.lock().unwrap_or_else(|e| e.into_inner()).clone();
        assert!(!sent_body.contains("client_secret="));
        assert!(!sent_body.contains("client_id="));
        assert!(sent_body.contains("grant_type=refresh_token"));
        task.abort();
    }

    #[test]
    fn oauth_intent_install_rejects_invalid_or_stdio_oauth_without_consuming_intent() {
        let vault = ServerVault::new_for_runtime(None);
        let store = McpInstallIntentStore::default();
        store.insert(PendingMcpInstallIntent {
            intent_id: "mcpi_http_keep".to_string(),
            intent_hash: "a".repeat(64),
            expires_at_ms: now_ms() + 60_000,
            catalog_entry: json!({ "name": "HTTP" }),
            catalog_id: "cat-http".to_string(),
            install_id: "inst-http".to_string(),
            pinned_version: "1.0.0".to_string(),
            transport: "streamable-http".to_string(),
            resolved_spec_without_secrets: json!({ "type": "http", "url": "https://mcp.example.com/rpc" }),
            required_secrets: Vec::new(),
            target_providers: Vec::new(),
            target_bot_ids: Vec::new(),
        });
        let err = prepare_install_payload(
            &json!({
                "intentId": "mcpi_http_keep",
                "expectedIntentHash": "a".repeat(64),
                "confirmedByOwner": true,
                "oauth": { "accessToken": "" },
            }),
            &store,
            Some(&vault),
        )
        .expect_err("invalid oauth must fail");
        assert_eq!(err.1, "mcp_oauth_invalid_payload");
        assert!(
            store
                .peek_verified("mcpi_http_keep", &"a".repeat(64))
                .is_ok()
        );

        store.insert(PendingMcpInstallIntent {
            intent_id: "mcpi_stdio_keep".to_string(),
            intent_hash: "b".repeat(64),
            expires_at_ms: now_ms() + 60_000,
            catalog_entry: json!({ "name": "STDIO" }),
            catalog_id: "cat-stdio".to_string(),
            install_id: "inst-stdio".to_string(),
            pinned_version: "1.0.0".to_string(),
            transport: "stdio".to_string(),
            resolved_spec_without_secrets: json!({ "type": "stdio", "command": "/usr/bin/true" }),
            required_secrets: Vec::new(),
            target_providers: Vec::new(),
            target_bot_ids: Vec::new(),
        });
        let err_stdio = prepare_install_payload(
            &json!({
                "intentId": "mcpi_stdio_keep",
                "expectedIntentHash": "b".repeat(64),
                "confirmedByOwner": true,
                "oauth": { "accessToken": "tok-valid" },
            }),
            &store,
            Some(&vault),
        )
        .expect_err("stdio oauth must fail");
        assert_eq!(err_stdio.1, "mcp_oauth_transport_mismatch");
        assert!(
            store
                .peek_verified("mcpi_stdio_keep", &"b".repeat(64))
                .is_ok()
        );
    }

    #[tokio::test]
    async fn oauth_concurrent_force_refreshes_are_single_flight() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls_srv = Arc::clone(&calls);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let calls = Arc::clone(&calls_srv);
            async move {
                if path == "/oauth/token" {
                    let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    return (
                        200,
                        json!({
                            "access_token": format!("at-force-{n}"),
                            "refresh_token": format!("rt-force-{n}"),
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-force-sf",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-initial-valid",
                "refreshToken": "rt-initial-valid",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms() + 600_000,
            }),
            vault.as_ref(),
        );
        let mut handles = Vec::new();
        for _ in 0..5 {
            let inst = install.clone();
            let v = Arc::clone(&vault);
            handles.push(tokio::spawn(async move {
                refresh_install_oauth_token_arc(&inst, Some(v), true).await
            }));
        }
        let mut refreshed_count = 0usize;
        for h in handles {
            let (bundle, did_refresh) = h.await.expect("join").expect("force refresh ok");
            assert_eq!(bundle.access_token, "at-force-0");
            if did_refresh {
                refreshed_count += 1;
            }
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(refreshed_count, 1);
        task.abort();
    }

    #[tokio::test]
    async fn oauth_disk_write_failure_preserves_rotated_token_and_reauth_in_memory() {
        let mode = Arc::new(std::sync::atomic::AtomicU8::new(0));
        let mode_srv = Arc::clone(&mode);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let mode = Arc::clone(&mode_srv);
            async move {
                if path == "/oauth/token" {
                    if mode.load(std::sync::atomic::Ordering::SeqCst) == 0 {
                        return (
                            200,
                            json!({
                                "access_token": "at-disk-fail-rotated",
                                "refresh_token": "rt-disk-fail-rotated",
                                "expires_in": 3600,
                            })
                            .to_string(),
                        );
                    }
                    return (400, json!({ "error": "invalid_grant" }).to_string());
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let dir = std::env::temp_dir().join(format!(
            "af-oauth-disk-fail-{}-{}",
            std::process::id(),
            new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let ks = Arc::new(crate::vault::InMemoryKeyStore::new());
        let env = Arc::new(crate::vault::MapEnvLookup::default());
        let vault = Arc::new(ServerVault::with_backends(Some(dir.clone()), ks, env));
        let intents = McpInstallIntentStore::default();
        let (install, _) = prepare_install_payload(
            &json!({
                "installId": "oauth-disk-fail",
                "catalogId": "custom",
                "transport": "streamable-http",
                "confirmedByOwner": true,
                "rememberSecrets": true,
                "spec": { "type": "http", "url": format!("{base_url}/mcp") },
                "oauth": {
                    "accessToken": "at-initial-persisted",
                    "refreshToken": "rt-initial-persisted",
                    "tokenEndpoint": format!("{base_url}/oauth/token"),
                    "expiresAt": now_ms().saturating_sub(1000),
                },
            }),
            &intents,
            Some(vault.as_ref()),
        )
        .expect("install persisted oauth");
        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        assert!(vault.is_persisted(&vault_key));

        let vault_file = vault.vault_path().expect("vault path").to_path_buf();
        std::fs::remove_file(&vault_file).expect("remove vault file");
        std::fs::create_dir(&vault_file).expect("block vault path with dir");

        let (rotated, did_refresh) =
            refresh_install_oauth_token_arc(&install, Some(Arc::clone(&vault)), false)
                .await
                .expect("rotation preserved in memory on disk error");
        assert!(did_refresh);
        assert_eq!(rotated.access_token, "at-disk-fail-rotated");
        assert_eq!(
            rotated.refresh_token.as_deref(),
            Some("rt-disk-fail-rotated")
        );
        let mem_bundle = load_oauth_bundle_from_vault(vault.as_ref(), &vault_key).expect("mem");
        assert_eq!(mem_bundle.access_token, "at-disk-fail-rotated");
        assert_eq!(
            mem_bundle.refresh_token.as_deref(),
            Some("rt-disk-fail-rotated")
        );

        mode.store(1, std::sync::atomic::Ordering::SeqCst);
        let err = refresh_install_oauth_token_arc(&install, Some(Arc::clone(&vault)), true)
            .await
            .expect_err("invalid_grant must fail closed");
        assert_eq!(err, McpOAuthError::ReauthRequired);
        let reauth_bundle =
            load_oauth_bundle_from_vault(vault.as_ref(), &vault_key).expect("reauth mem");
        assert!(reauth_bundle.needs_reauth);
        assert!(reauth_bundle.refresh_token.is_none());

        let _ = std::fs::remove_dir_all(&dir);
        task.abort();
    }

    #[tokio::test]
    async fn oauth_refresh_does_not_resurrect_deleted_vault_key() {
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let proceed = Arc::new(tokio::sync::Semaphore::new(0));
        let entered_srv = Arc::clone(&entered);
        let proceed_srv = Arc::clone(&proceed);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let entered = Arc::clone(&entered_srv);
            let proceed = Arc::clone(&proceed_srv);
            async move {
                if path == "/oauth/token" {
                    entered.add_permits(1);
                    let _ = proceed.acquire().await;
                    return (
                        200,
                        json!({
                            "access_token": "at-ghost",
                            "refresh_token": "rt-ghost",
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-no-resurrect",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-old",
                "refreshToken": "rt-old",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            vault.as_ref(),
        );
        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let inst_bg = install.clone();
        let vault_bg = Arc::clone(&vault);
        let handle = tokio::spawn(async move {
            refresh_install_oauth_token_arc(&inst_bg, Some(vault_bg), false).await
        });
        let _ = entered.acquire().await;
        vault.delete_secret(&vault_key).expect("delete key");
        proceed.add_permits(1);
        let err = handle
            .await
            .expect("join")
            .expect_err("deleted key must fail closed");
        assert_eq!(err, McpOAuthError::VaultKeyChanged);
        assert!(vault.get_secret(&vault_key).is_none());
        task.abort();
    }

    #[tokio::test]
    async fn oauth_refresh_returns_key_changed_when_vault_key_replaced() {
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let proceed = Arc::new(tokio::sync::Semaphore::new(0));
        let entered_srv = Arc::clone(&entered);
        let proceed_srv = Arc::clone(&proceed);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let entered = Arc::clone(&entered_srv);
            let proceed = Arc::clone(&proceed_srv);
            async move {
                if path == "/oauth/token" {
                    entered.add_permits(1);
                    let _ = proceed.acquire().await;
                    return (
                        200,
                        json!({
                            "access_token": "at-stale-refresh",
                            "refresh_token": "rt-stale-refresh",
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-replaced-key",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-old",
                "refreshToken": "rt-old",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            vault.as_ref(),
        );
        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let inst_bg = install.clone();
        let vault_bg = Arc::clone(&vault);
        let handle = tokio::spawn(async move {
            refresh_install_oauth_token_arc(&inst_bg, Some(vault_bg), false).await
        });
        let _ = entered.acquire().await;
        let replacement = serde_json::to_string(&McpOAuthTokenBundle {
            access_token: "at-replacement-wins".to_string(),
            refresh_token: Some("rt-replacement-wins".to_string()),
            expires_at: Some(now_ms() + 600_000),
            token_endpoint: Some(format!("{base_url}/oauth/token")),
            client_id: None,
            client_secret: None,
            scope: None,
            token_type: Some("Bearer".to_string()),
            needs_reauth: false,
            last_refresh_error_code: None,
            last_refreshed_at: Some(now_ms()),
        })
        .expect("serialize replacement");
        vault
            .replace_in_memory(&vault_key, &replacement)
            .expect("replace key");
        proceed.add_permits(1);
        let err = handle
            .await
            .expect("join")
            .expect_err("replaced key must return VaultKeyChanged");
        assert_eq!(err, McpOAuthError::VaultKeyChanged);
        assert_eq!(err.code(), "mcp_oauth_key_changed");
        assert_eq!(err.http_status(), 409);
        let saved = load_oauth_bundle_from_vault(vault.as_ref(), &vault_key).expect("saved");
        assert_eq!(saved.access_token, "at-replacement-wins");
        assert_eq!(saved.refresh_token.as_deref(), Some("rt-replacement-wins"));
        task.abort();
    }

    #[tokio::test]
    async fn oauth_invalid_grant_returns_key_changed_when_vault_key_replaced() {
        for status_code in [200u16, 400u16] {
            let entered = Arc::new(tokio::sync::Semaphore::new(0));
            let proceed = Arc::new(tokio::sync::Semaphore::new(0));
            let entered_srv = Arc::clone(&entered);
            let proceed_srv = Arc::clone(&proceed);
            let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
                let entered = Arc::clone(&entered_srv);
                let proceed = Arc::clone(&proceed_srv);
                async move {
                    if path == "/oauth/token" {
                        entered.add_permits(1);
                        let _ = proceed.acquire().await;
                        return (status_code, json!({ "error": "invalid_grant" }).to_string());
                    }
                    (404, "{}".to_string())
                }
            })
            .await;

            let vault = Arc::new(ServerVault::new_for_runtime(None));
            let install = make_oauth_install_fixture(
                &format!("oauth-reauth-replaced-{status_code}"),
                &format!("{base_url}/mcp"),
                json!({
                    "accessToken": "at-old",
                    "refreshToken": "rt-old",
                    "tokenEndpoint": format!("{base_url}/oauth/token"),
                    "expiresAt": now_ms().saturating_sub(1000),
                }),
                vault.as_ref(),
            );
            let vault_key = resolve_oauth_vault_key(&install).expect("key");
            let inst_bg = install.clone();
            let vault_bg = Arc::clone(&vault);
            let handle = tokio::spawn(async move {
                refresh_install_oauth_token_arc(&inst_bg, Some(vault_bg), false).await
            });
            let _ = entered.acquire().await;
            let replacement = serde_json::to_string(&McpOAuthTokenBundle {
                access_token: "at-new-owner-token".to_string(),
                refresh_token: Some("rt-new-owner-token".to_string()),
                expires_at: Some(now_ms() + 600_000),
                token_endpoint: Some(format!("{base_url}/oauth/token")),
                client_id: None,
                client_secret: None,
                scope: None,
                token_type: Some("Bearer".to_string()),
                needs_reauth: false,
                last_refresh_error_code: None,
                last_refreshed_at: Some(now_ms()),
            })
            .expect("serialize replacement");
            vault
                .replace_in_memory(&vault_key, &replacement)
                .expect("replace key");
            proceed.add_permits(1);
            let err = handle
                .await
                .expect("join")
                .expect_err("replaced key during invalid_grant must return VaultKeyChanged");
            assert_eq!(err, McpOAuthError::VaultKeyChanged);
            assert_eq!(err.code(), "mcp_oauth_key_changed");
            assert_eq!(err.http_status(), 409);
            let saved = load_oauth_bundle_from_vault(vault.as_ref(), &vault_key).expect("saved");
            assert_eq!(saved.access_token, "at-new-owner-token");
            assert_eq!(saved.refresh_token.as_deref(), Some("rt-new-owner-token"));
            assert!(!saved.needs_reauth);
            task.abort();
        }
    }

    #[test]
    fn oauth_store_disk_failure_rolls_back_orphan_memory_entry() {
        let dir = std::env::temp_dir().join(format!(
            "af-oauth-store-rollback-{}-{}",
            std::process::id(),
            new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let vault_file = dir.join(crate::vault::VAULT_FILE_NAME);
        std::fs::create_dir(&vault_file).expect("dir blocks vault file");
        let ks = Arc::new(crate::vault::InMemoryKeyStore::new());
        let env = Arc::new(crate::vault::MapEnvLookup::default());
        let vault = ServerVault::with_backends(Some(dir.clone()), ks, env);
        let bundle = parse_mcp_oauth_bundle(
            &json!({
                "accessToken": "at-orphan-check",
                "refreshToken": "rt-orphan-check",
            }),
            now_ms(),
        )
        .expect("bundle");
        let err = store_mcp_oauth_bundle_in_vault(
            "oauth-rollback",
            &bundle,
            PersistenceMode::Remember,
            Some(&vault),
        )
        .expect_err("disk failure must return error");
        assert_eq!(err.1, "vault_write_failed");
        assert!(vault.list_entries().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn oauth_detached_refresh_completes_after_caller_timeout() {
        let entered = Arc::new(tokio::sync::Semaphore::new(0));
        let proceed = Arc::new(tokio::sync::Semaphore::new(0));
        let entered_srv = Arc::clone(&entered);
        let proceed_srv = Arc::clone(&proceed);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let entered = Arc::clone(&entered_srv);
            let proceed = Arc::clone(&proceed_srv);
            async move {
                if path == "/oauth/token" {
                    entered.add_permits(1);
                    let _ = proceed.acquire().await;
                    return (
                        200,
                        json!({
                            "access_token": "at-detached-done",
                            "refresh_token": "rt-detached-done",
                            "expires_in": 3600,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-detached",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-before-drop",
                "refreshToken": "rt-before-drop",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms().saturating_sub(1000),
            }),
            vault.as_ref(),
        );
        let vault_key = resolve_oauth_vault_key(&install).expect("key");
        let caller = refresh_install_oauth_token_arc(&install, Some(Arc::clone(&vault)), false);
        let res = tokio::time::timeout(Duration::from_millis(40), caller).await;
        assert!(res.is_err());
        let _ = entered.acquire().await;
        proceed.add_permits(1);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        loop {
            if let Some(bundle) = load_oauth_bundle_from_vault(vault.as_ref(), &vault_key)
                && bundle.access_token == "at-detached-done"
            {
                assert_eq!(bundle.refresh_token.as_deref(), Some("rt-detached-done"));
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "detached refresh did not commit rotated token"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        task.abort();
    }

    #[test]
    fn oauth_scrub_handles_short_long_boundary_overlapping_and_object_keys() {
        let mut values = BTreeSet::new();
        values.insert("ab12".to_string());
        values.insert("abc123".to_string());
        values.insert("abc123-refresh".to_string());
        let long_opaque = format!("op_{}", "z".repeat(230));
        values.insert(long_opaque.clone());
        let boundary_tok = format!("bnd_{}", "q".repeat(30));
        values.insert(boundary_tok.clone());

        let short_out = scrub_secret_set("tok=ab12 end", &values);
        assert_eq!(short_out, "tok=[REDACTED] end");

        let overlap_out = scrub_secret_set("r=abc123-refresh a=abc123", &values);
        assert!(!overlap_out.contains("abc123"));
        assert!(!overlap_out.contains("-refresh"));
        assert_eq!(overlap_out, "r=[REDACTED] a=[REDACTED]");

        let long_desc = format!("prefix {long_opaque} tail");
        let long_out = scrub_secret_set(&long_desc, &values);
        assert!(!long_out.contains("z".repeat(20).as_str()));
        assert!(long_out.contains("[REDACTED]"));

        let boundary_desc = format!("{} {boundary_tok} end", "x".repeat(185));
        let tool = normalize_discovered_tool(
            &json!({
                "name": "abc123-refresh",
                "description": boundary_desc,
            }),
            Some(&values),
        );
        assert_eq!(tool["name"], "[REDACTED]");
        let norm_desc = tool["description"].as_str().expect("desc");
        assert!(!norm_desc.contains("q".repeat(10).as_str()));
        assert!(norm_desc.contains("[REDACTED]"));

        let mut obj = json!({
            "abc123-refresh": {
                "ab12": "value-abc123-refresh",
                "nested": [{ "bnd_key": boundary_tok }],
            }
        });
        scrub_json_value(&mut obj, &values);
        let obj_str = obj.to_string();
        assert!(!obj_str.contains("abc123"));
        assert!(!obj_str.contains("-refresh"));
        assert!(!obj_str.contains("ab12"));
        assert!(!obj_str.contains(&boundary_tok));
        assert!(obj["[REDACTED]"]["[REDACTED]"].as_str() == Some("value-[REDACTED]"));

        let mut env_values = BTreeSet::new();
        env_values.insert("name".to_string());
        let mut envelope = json!({
            "name": "tool-name-value",
            "description": "echo name here",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "name": { "type": "string", "description": "user name" }
                }
            },
            "annotations": {
                "name": "nested-name-val",
                "readOnlyHint": true
            }
        });
        scrub_normalized_tool_envelope(&mut envelope, &env_values);
        assert!(envelope.get("name").is_some());
        assert!(envelope.get("description").is_some());
        assert!(envelope.get("inputSchema").is_some());
        assert!(envelope.get("annotations").is_some());
        assert_eq!(envelope["name"], "tool-[REDACTED]-value");
        assert_eq!(envelope["description"], "echo [REDACTED] here");
        assert!(envelope["inputSchema"]["properties"].get("name").is_none());
        assert_eq!(
            envelope["inputSchema"]["properties"]["[REDACTED]"]["description"],
            "user [REDACTED]"
        );
        assert!(envelope["annotations"].get("name").is_none());
        assert_eq!(
            envelope["annotations"]["[REDACTED]"],
            "nested-[REDACTED]-val"
        );
    }

    #[tokio::test]
    async fn oauth_concurrent_force_refreshes_share_short_lived_rotated_token() {
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let calls_srv = Arc::clone(&calls);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let calls = Arc::clone(&calls_srv);
            async move {
                if path == "/oauth/token" {
                    let n = calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(80)).await;
                    return (
                        200,
                        json!({
                            "access_token": format!("at-short-{n}"),
                            "refresh_token": format!("rt-short-{n}"),
                            "expires_in": 30,
                        })
                        .to_string(),
                    );
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-short-force-sf",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-initial-short",
                "refreshToken": "rt-initial-short",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms() + 600_000,
            }),
            vault.as_ref(),
        );
        let mut handles = Vec::new();
        for _ in 0..4 {
            let inst = install.clone();
            let v = Arc::clone(&vault);
            handles.push(tokio::spawn(async move {
                refresh_install_oauth_token_arc(&inst, Some(v), true).await
            }));
        }
        let mut refreshed_count = 0usize;
        for h in handles {
            let (bundle, did_refresh) = h.await.expect("join").expect("refresh ok");
            assert_eq!(bundle.access_token, "at-short-0");
            if did_refresh {
                refreshed_count += 1;
            }
        }
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        assert_eq!(refreshed_count, 1);
        task.abort();
    }

    #[tokio::test]
    async fn oauth_expiring_refresh_failure_blocks_external_mcp_attachment() {
        let refresh_hits = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hits_srv = Arc::clone(&refresh_hits);
        let (base_url, task) = spawn_mock_http_server(move |path, _, _| {
            let hits = Arc::clone(&hits_srv);
            async move {
                if path == "/oauth/token" {
                    hits.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    return (500, json!({ "error": "server_error" }).to_string());
                }
                (404, "{}".to_string())
            }
        })
        .await;

        let dir = std::env::temp_dir().join(format!(
            "af-oauth-expiring-block-{}-{}",
            std::process::id(),
            new_uuid()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = Arc::new(
            DeskDb::open(
                &dir.join("desk.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let vault = Arc::new(ServerVault::new_for_runtime(None));
        let install = make_oauth_install_fixture(
            "oauth-expiring-fail",
            &format!("{base_url}/mcp"),
            json!({
                "accessToken": "at-still-unexpired",
                "refreshToken": "rt-transient-fail",
                "tokenEndpoint": format!("{base_url}/oauth/token"),
                "expiresAt": now_ms() + 30_000,
            }),
            vault.as_ref(),
        );
        let provider = crate::providers::registered_descriptors()
            .find_map(|d| crate::providers::SupportedProvider::from_id(d.id).ok())
            .expect("at least one registered provider");
        let mut upsert = install;
        upsert["targetProviders"] = json!([provider.id()]);
        db.upsert_mcp_install(&upsert).expect("upsert");
        db.with_conn(|c| {
            c.execute(
                "UPDATE mcp_marketplace_installs SET last_test_ok = 1, owner_confirmed = 1 WHERE install_id = 'oauth-expiring-fail'",
                [],
            )
            .map(|_| ())
            .map_err(af_desk_db::DbError::from)
        })
        .expect("mark tested");

        let perm = crate::providers::ResolvedPermission::from_parts(
            crate::cli_turn_types::ToolProfile::WriteWorker,
            crate::cli_turn_types::TurnPermissionPolicy::FullBypass,
            false,
        );
        let attached = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &dir,
            Some(Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: crate::providers::IsolationScope::Session,
                permission: perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(attached.is_none());
        assert!(refresh_hits.load(std::sync::atomic::Ordering::SeqCst) >= 1);

        let _ = std::fs::remove_dir_all(&dir);
        task.abort();
    }

    #[test]
    fn reserved_internal_mcp_names_all_get_prefixed_case_insensitively() {
        let reserved = [
            "afdesk",
            "AFDESK",
            "afdesk_pm",
            "AFDESK_PM",
            "afdesk_harness",
            "Afdesk_Harness",
            crate::readonly_brief_mcp::READONLY_BRIEF_SERVER_NAME,
            "Afdesk_Ro",
            crate::mcp_contract::SESSION_WORK_ITEMS_MCP_SERVER_NAME,
            crate::mcp_contract::INLINE_REPORT_MCP_SERVER_NAME,
            "AFDESK_REPORT",
            crate::mcp_contract::SIDE_CHAT_DELIVER_MCP_SERVER_NAME,
            "Afdesk_Side_Chat",
            crate::lsp_manager::bridge::LSP_BRIDGE_SERVER_NAME,
            "AFDESK_LSP",
            crate::skill_mcp::SKILL_MCP_SERVER_NAME,
            crate::qa_mcp::NAME,
            "agentflow-desk-mcp",
            "AGENTFLOW-DESK-MCP",
            "af",
            "AF",
            "af-docs",
            "af_docs",
            "afdesk_todo",
            "afdesk-work",
        ];
        for name in reserved {
            let mut seen = BTreeSet::new();
            let derived = derive_safe_external_server_name(name, &mut seen).expect("derived");
            assert_eq!(derived, format!("ext_{name}"), "name={name}");
        }
        for name in ["my-custom-mcp", "affine", "afdeskless"] {
            let mut seen = BTreeSet::new();
            assert_eq!(
                derive_safe_external_server_name(name, &mut seen).as_deref(),
                Some(name)
            );
        }
    }

    #[test]
    fn side_chat_deliver_mcp_server_name_is_reserved() {
        assert!(super::is_reserved_internal_mcp_server_name(
            crate::mcp_contract::SIDE_CHAT_DELIVER_MCP_SERVER_NAME
        ));
    }

    #[test]
    fn attachment_mcp_server_name_is_reserved() {
        assert!(super::is_reserved_internal_mcp_server_name(
            crate::attachment_mcp::SERVER_NAME
        ));
    }

    #[test]
    fn custom_spec_rejects_header_injection_invalid_cwd_and_bad_patch() {
        let vault = ServerVault::new_for_runtime(None);
        let store = McpInstallIntentStore::default();

        assert!(
            validate_http_header_pairs(&[
                ("Authorization".to_string(), "Bearer tok-1".to_string()),
                ("X-Tab".to_string(), "a\tb c".to_string()),
            ])
            .is_ok()
        );

        for bad_headers in [
            json!({ "X-Custom": "ok\r\nX-Injected: evil" }),
            json!({ "X-Custom": "bad\0val" }),
            json!({ "X-Custom": "bad\x0bval" }),
            json!({ "X-Custom": "bad\x1bval" }),
            json!({ "X-Custom": "bad\x7fval" }),
            json!({ "X-Custom": "bad\x01val" }),
            json!({ "X Bad": "val" }),
            json!({ "X:Bad": "val" }),
            json!({ "hOsT": "val" }),
            json!({ "content-length": "1" }),
            json!({ "Transfer-Encoding": "chunked" }),
            json!({ "CONTENT-TYPE": "text/plain" }),
            json!({ "accept": "text/plain" }),
            json!({ "mCp-SeSsIoN-Id": "val" }),
            json!({ "mcp-protocol-version": "2025-03-26" }),
            json!({ "cOnNeCtIoN": "close" }),
            json!({ "UPGRADE": "h2c" }),
            json!({ "Te": "trailers" }),
            json!({ "tRaIlEr": "Expires" }),
            json!({ "Keep-alive": "timeout=5" }),
            json!({ "PROXY-Connection": "close" }),
            json!({ "eXpEcT": "100-continue" }),
            json!({ "last-event-ID": "7" }),
            json!({ "X-Team": "a", "x-team": "b" }),
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "bad-http-hdr",
                    "catalogId": "custom",
                    "transport": "streamable-http",
                    "confirmedByOwner": true,
                    "spec": {
                        "type": "http",
                        "url": "https://mcp.example.com/mcp",
                        "headers": bad_headers,
                    }
                }),
                &store,
                Some(&vault),
            )
            .expect_err("bad headers must be rejected");
            assert_eq!(err.0, 400);
            assert_eq!(err.1, "invalid_headers");
        }

        for bad_secret_val in [
            "token\r\nInjected: 1",
            "token\n",
            "token\x1b[31m",
            "token\x7f",
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "bad-http-secret",
                    "catalogId": "custom",
                    "transport": "streamable-http",
                    "confirmedByOwner": true,
                    "spec": {
                        "type": "http",
                        "url": "https://mcp.example.com/mcp",
                    },
                    "secrets": {
                        "X-Api-Key": bad_secret_val,
                    }
                }),
                &store,
                Some(&vault),
            )
            .expect_err("header secret injection must be rejected");
            assert_eq!(err.0, 400);
            assert_eq!(err.1, "invalid_headers");
        }
        for (headers, secrets, oauth) in [
            (
                json!({ "Authorization": "Bearer tok-one-1111" }),
                json!({ "Authorization": "tok-two-2222" }),
                Value::Null,
            ),
            (
                json!({ "authorization": "Bearer tok-one-1111" }),
                json!({}),
                json!({ "accessToken": "tok-two-2222" }),
            ),
            (
                json!({}),
                json!({ "authorization": "tok-one-1111" }),
                json!({ "accessToken": "tok-two-2222" }),
            ),
            (
                json!({}),
                json!({ "mCp-SeSsIoN-Id": "tok-one-1111" }),
                Value::Null,
            ),
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "two-auth-sources",
                    "catalogId": "custom",
                    "confirmedByOwner": true,
                    "spec": {
                        "type": "http",
                        "url": "https://mcp.example.com/mcp",
                        "headers": headers,
                    },
                    "secrets": secrets,
                    "oauth": oauth,
                }),
                &store,
                Some(&vault),
            )
            .expect_err("conflicting headers must be rejected");
            assert_eq!((err.0, err.1), (400, "invalid_headers"));
            assert!(!err.2.contains("tok-"), "{}", err.2);
        }
        assert!(vault.list_entries().is_empty());

        let intent_id = "mcpi_hdr_keep".to_string();
        let intent_hash = "b".repeat(64);
        store.insert(PendingMcpInstallIntent {
            intent_id: intent_id.clone(),
            intent_hash: intent_hash.clone(),
            expires_at_ms: now_ms() + 60_000,
            catalog_entry: json!({ "name": "Header Intent" }),
            catalog_id: "hdr-intent-cat".to_string(),
            install_id: "hdr-intent-inst".to_string(),
            pinned_version: "1.0.0".to_string(),
            transport: "streamable-http".to_string(),
            resolved_spec_without_secrets: json!({
                "type": "http",
                "url": "https://mcp.example.com/intent-hdr",
            }),
            required_secrets: vec![json!("X-Api-Key")],
            target_providers: vec![crate::providers::SupportedProvider::ALL[0].id().to_string()],
            target_bot_ids: Vec::new(),
        });
        let intent_err = prepare_install_payload(
            &json!({
                "intentId": intent_id,
                "expectedIntentHash": intent_hash,
                "confirmedByOwner": true,
                "secrets": {
                    "X-Api-Key": "bad\x1bvalue",
                }
            }),
            &store,
            Some(&vault),
        )
        .expect_err("invalid header secret must fail before consuming intent");
        assert_eq!(intent_err.0, 400);
        assert_eq!(intent_err.1, "invalid_headers");
        assert!(
            store.peek_verified(&intent_id, &intent_hash).is_ok(),
            "intent must not be consumed on invalid header secret"
        );
        let ok_intent = prepare_install_payload(
            &json!({
                "intentId": intent_id,
                "expectedIntentHash": intent_hash,
                "confirmedByOwner": true,
                "secrets": {
                    "X-Api-Key": "Bearer valid-token\t1",
                }
            }),
            &store,
            Some(&vault),
        )
        .expect("retry with valid header secret succeeds");
        assert_eq!(ok_intent.0["installId"], "hdr-intent-inst");

        for bad_cwd in [
            json!(123),
            json!("  "),
            json!("/tmp/bad\0dir"),
            json!("/tmp/a\nb"),
        ] {
            let err = prepare_install_payload(
                &json!({
                    "installId": "bad-stdio-cwd",
                    "catalogId": "custom",
                    "transport": "stdio",
                    "confirmedByOwner": true,
                    "spec": {
                        "type": "stdio",
                        "command": "/usr/bin/true",
                        "cwd": bad_cwd,
                    }
                }),
                &store,
                Some(&vault),
            )
            .expect_err("bad cwd must be rejected");
            assert_eq!(err.0, 400);
            assert_eq!(err.1, "invalid_spec");
        }

        let valid_patch = prepare_install_patch_payload(&json!({
            "enabled": false,
            "targetProviders": [crate::providers::SupportedProvider::ALL[0].id()],
            "targetBotIds": ["bot-1"],
            "ownerConfirmed": false,
            "spec": { "command": "/bin/false" }
        }))
        .expect("valid patch");
        assert_eq!(valid_patch["enabled"], false);
        assert_eq!(valid_patch["targetBotIds"], json!(["bot-1"]));
        assert!(valid_patch.get("ownerConfirmed").is_none());
        assert!(valid_patch.get("spec").is_none());

        for bad_patch in [
            json!({ "enabled": "yes" }),
            json!({ "enabled": null }),
            json!({ "targetProviders": null }),
            json!({ "targetBotIds": null }),
            json!({ "targetBotIds": [123] }),
            json!(["not-an-object"]),
        ] {
            assert_eq!(
                prepare_install_patch_payload(&bad_patch)
                    .expect_err("bad patch must return 400")
                    .0,
                400,
                "bad_patch={bad_patch}"
            );
        }
        assert_eq!(
            prepare_install_patch_payload(&json!({ "targetProviders": ["no-such-provider"] }))
                .expect_err("unknown provider")
                .1,
            "invalid_provider"
        );
    }
}
