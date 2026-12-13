use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use chrono::{SecondsFormat, Utc};
use http::StatusCode;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;
use tokio::sync::{broadcast, watch};
use uuid::Uuid;

use crate::auth::VerifiedAttachSession;
use crate::config::HostMode;

pub const SSH_ATTACH_SESSION_TTL_SECS: u64 = 43_200;
pub const DEFAULT_DEVICE_CODE_TTL_SECS: u64 = 120;
const MIN_DEVICE_CODE_TTL_SECS: u64 = 1;
const MAX_DEVICE_CODE_TTL_SECS: u64 = 600;
const DEVICE_CODE_PREFIX: &str = "afd_";
const ATTACH_TOKEN_PREFIX: &str = "cda_";
const MAX_ACTIVE_GRANTS: usize = 16;
const MAX_FAILED_ATTEMPTS: u32 = 5;
const EXCHANGE_WINDOW: Duration = Duration::from_secs(60);
const EXCHANGE_MAX_PER_WINDOW: usize = 10;
const EXCHANGE_GLOBAL_MAX_PER_WINDOW: usize = 60;
const MAX_EXCHANGE_PEER_BUCKETS: usize = 256;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceIssueResponse {
    pub code: String,
    pub expires_at: String,
    pub scope: &'static str,
    pub instance_id: String,
    pub host_mode: &'static str,
    pub version: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceExchangeResponse {
    pub session_id: String,
    pub scope: &'static str,
    pub bound_origin: String,
    pub expires_at: String,
    pub instance_id: String,
    pub server_version: String,
}

pub struct DeviceExchangeInput<'a> {
    pub code: &'a str,
    pub device_label: Option<&'a str>,
    pub instance_id: Option<&'a str>,
    pub origin: Option<&'a str>,
    pub peer_key: Option<&'a str>,
}

pub struct DeviceExchangeSuccess {
    pub set_cookie: String,
    pub response: DeviceExchangeResponse,
}

#[derive(Debug, Clone)]
pub struct SshAttachError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub retry_after_secs: Option<u64>,
}

impl SshAttachError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            retry_after_secs: None,
        }
    }

    fn rate_limited(retry_after_secs: u64) -> Self {
        Self {
            status: StatusCode::TOO_MANY_REQUESTS,
            code: "rate_limited",
            message: "Too many device exchange attempts. Wait before trying again.".to_string(),
            retry_after_secs: Some(retry_after_secs.max(1)),
        }
    }
}

struct ActiveAttachGrant {
    code_digest: [u8; 32],
    default_label: Option<String>,
    expires_at: Instant,
}

struct AttachSessionRecord {
    token_digest: [u8; 32],
    active: watch::Sender<bool>,
    label: String,
    bound_origin: String,
    bound_host: String,
    created_at: String,
    expires_at_iso: String,
    expires_at: Instant,
}

impl Drop for AttachSessionRecord {
    fn drop(&mut self) {
        self.active.send_replace(false);
    }
}

struct ActiveListenerHandle {
    port: u16,
    stop_tx: watch::Sender<bool>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl Drop for ActiveListenerHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(true);
        if let Some(task) = self.task.take() {
            task.abort();
        }
    }
}

struct AttachRuntime {
    listener: Option<ActiveListenerHandle>,
    active_grants: HashMap<String, ActiveAttachGrant>,
    sessions: HashMap<String, AttachSessionRecord>,
    session_ttl: Duration,
    consecutive_failures: u32,
    burned_until: Option<Instant>,
    exchange_timestamps: Vec<Instant>,
    exchange_timestamps_by_peer: HashMap<String, Vec<Instant>>,
}

impl Default for AttachRuntime {
    fn default() -> Self {
        Self {
            listener: None,
            active_grants: HashMap::new(),
            sessions: HashMap::new(),
            session_ttl: Duration::from_secs(SSH_ATTACH_SESSION_TTL_SECS),
            consecutive_failures: 0,
            burned_until: None,
            exchange_timestamps: Vec::new(),
            exchange_timestamps_by_peer: HashMap::new(),
        }
    }
}

pub struct SshAttachManager {
    feature_enabled: bool,
    instance_id: String,
    version: String,
    runtime: Mutex<AttachRuntime>,
    revoked_tx: broadcast::Sender<String>,
}

impl SshAttachManager {
    pub fn new(feature_enabled: bool, instance_id: String, version: String) -> Self {
        let (revoked_tx, _) = broadcast::channel(64);
        Self {
            feature_enabled,
            instance_id,
            version,
            runtime: Mutex::new(AttachRuntime::default()),
            revoked_tx,
        }
    }

    pub fn feature_enabled(&self) -> bool {
        self.feature_enabled
    }

    pub fn is_enabled(&self) -> bool {
        self.feature_enabled && self.bound_port().is_some()
    }

    pub fn bound_port(&self) -> Option<u16> {
        self.runtime
            .lock()
            .ok()
            .and_then(|rt| rt.listener.as_ref().map(|h| h.port))
    }

    pub fn cookie_name(&self) -> Option<String> {
        self.bound_port().map(ssh_attach_cookie_name)
    }

    pub fn format_clear_cookie(&self) -> Option<String> {
        self.bound_port().map(format_clear_attach_cookie)
    }

    pub fn set_listener_handle(
        &self,
        port: u16,
        stop_tx: watch::Sender<bool>,
        task: tokio::task::JoinHandle<()>,
    ) {
        if let Ok(mut rt) = self.runtime.lock() {
            rt.listener = Some(ActiveListenerHandle {
                port,
                stop_tx,
                task: Some(task),
            });
        }
    }

    pub async fn shutdown(&self) {
        let handle = self.runtime.lock().ok().and_then(|mut rt| {
            rt.active_grants.clear();
            rt.sessions.clear();
            rt.consecutive_failures = 0;
            rt.burned_until = None;
            rt.listener.take()
        });
        let _ = self.revoked_tx.send("*".to_string());
        if let Some(mut handle) = handle {
            let _ = handle.stop_tx.send(true);
            if let Some(task) = handle.task.take() {
                let _ = task.await;
            }
        }
    }

    pub fn subscribe_revocations(&self) -> broadcast::Receiver<String> {
        self.revoked_tx.subscribe()
    }

    pub fn set_session_ttl(&self, ttl: Duration) {
        if let Ok(mut rt) = self.runtime.lock() {
            rt.session_ttl = ttl;
        }
    }

    pub fn issue_code(
        &self,
        host_mode: HostMode,
        label: Option<String>,
        ttl_secs: Option<u64>,
    ) -> Result<DeviceIssueResponse, SshAttachError> {
        if !self.feature_enabled {
            return Err(SshAttachError::new(
                StatusCode::NOT_FOUND,
                "feature_disabled",
                "Headless host desktop attach is disabled.",
            ));
        }
        let ttl = match ttl_secs {
            None => DEFAULT_DEVICE_CODE_TTL_SECS,
            Some(secs) if (MIN_DEVICE_CODE_TTL_SECS..=MAX_DEVICE_CODE_TTL_SECS).contains(&secs) => {
                secs
            }
            Some(_) => {
                return Err(SshAttachError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_ttl",
                    "ttlSeconds must be an integer between 1 and 600.",
                ));
            }
        };

        let code = format!("{DEVICE_CODE_PREFIX}{}", generate_random_b64url(32)?);
        let code_digest = sha256_digest(code.as_bytes());
        let grant_id = Uuid::new_v4().to_string();
        let now = Instant::now();
        let expires_at_inst = now + Duration::from_secs(ttl);
        let expires_at_iso = (Utc::now() + chrono::Duration::seconds(ttl as i64))
            .to_rfc3339_opts(SecondsFormat::Millis, true);

        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        prune_expired_grants(&mut rt, now);
        while rt.active_grants.len() >= MAX_ACTIVE_GRANTS {
            let Some(oldest_key) = rt
                .active_grants
                .iter()
                .min_by_key(|(_, grant)| grant.expires_at)
                .map(|(k, _)| k.clone())
            else {
                break;
            };
            rt.active_grants.remove(&oldest_key);
        }
        rt.burned_until = None;
        rt.consecutive_failures = 0;
        rt.active_grants.insert(
            grant_id,
            ActiveAttachGrant {
                code_digest,
                default_label: label
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty()),
                expires_at: expires_at_inst,
            },
        );

        Ok(DeviceIssueResponse {
            code,
            expires_at: expires_at_iso,
            scope: "desktop:attach",
            instance_id: self.instance_id.clone(),
            host_mode: host_mode.as_str(),
            version: self.version.clone(),
        })
    }

    pub fn exchange_code(
        &self,
        input: DeviceExchangeInput<'_>,
    ) -> Result<DeviceExchangeSuccess, SshAttachError> {
        if !self.feature_enabled {
            return Err(SshAttachError::new(
                StatusCode::NOT_FOUND,
                "feature_disabled",
                "Headless host desktop attach is disabled.",
            ));
        }

        let origin = input.origin.map(str::trim).unwrap_or("");
        let Some(bound_host) = host_of_ssh_attach_origin(origin) else {
            return Err(SshAttachError::new(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Valid loopback Origin is required for desktop attach exchange.",
            ));
        };

        let now = Instant::now();
        let mut rt = self
            .runtime
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let Some(attach_port) = rt.listener.as_ref().map(|h| h.port) else {
            return Err(SshAttachError::new(
                StatusCode::NOT_FOUND,
                "feature_disabled",
                "SSH attach listener is not active.",
            ));
        };

        let peer_key = input
            .peer_key
            .map(|p| p.trim().to_ascii_lowercase())
            .filter(|p| !p.is_empty())
            .map(|p| p.chars().take(160).collect::<String>())
            .unwrap_or_else(|| "default".to_string());

        if let Some(peer_hist) = rt.exchange_timestamps_by_peer.get_mut(&peer_key) {
            peer_hist.retain(|ts| now.saturating_duration_since(*ts) < EXCHANGE_WINDOW);
            if peer_hist.len() >= EXCHANGE_MAX_PER_WINDOW {
                let oldest = peer_hist[0];
                let remaining = EXCHANGE_WINDOW
                    .saturating_sub(now.saturating_duration_since(oldest))
                    .as_secs()
                    .max(1);
                return Err(SshAttachError::rate_limited(remaining));
            }
        }

        rt.exchange_timestamps
            .retain(|ts| now.saturating_duration_since(*ts) < EXCHANGE_WINDOW);
        if rt.exchange_timestamps.len() >= EXCHANGE_GLOBAL_MAX_PER_WINDOW {
            let oldest = rt.exchange_timestamps[0];
            let remaining = EXCHANGE_WINDOW
                .saturating_sub(now.saturating_duration_since(oldest))
                .as_secs()
                .max(1);
            return Err(SshAttachError::rate_limited(remaining));
        }

        prune_exchange_peer_buckets(&mut rt, now);
        rt.exchange_timestamps_by_peer
            .entry(peer_key)
            .or_default()
            .push(now);
        rt.exchange_timestamps.push(now);

        if let Some(req_instance_id) = input.instance_id
            && req_instance_id != self.instance_id
        {
            return Err(SshAttachError::new(
                StatusCode::CONFLICT,
                "instance_mismatch",
                "Target server instanceId does not match the issued attach code.",
            ));
        }

        prune_expired_grants(&mut rt, now);
        if rt.active_grants.is_empty() {
            if rt.burned_until.is_some_and(|until| until > now) {
                return Err(SshAttachError::new(
                    StatusCode::GONE,
                    "device_code_burned",
                    "Attach code was invalidated after too many failed attempts.",
                ));
            }
            return Err(SshAttachError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_device_code",
                "Invalid or expired desktop attach code.",
            ));
        }

        let trimmed_code = input.code.trim();
        let mut matched_id: Option<String> = None;
        if trimmed_code.starts_with(DEVICE_CODE_PREFIX)
            && trimmed_code.len() > DEVICE_CODE_PREFIX.len()
        {
            let candidate_digest = sha256_digest(trimmed_code.as_bytes());
            for (id, grant) in &rt.active_grants {
                if bool::from(grant.code_digest.ct_eq(&candidate_digest)) {
                    matched_id = Some(id.clone());
                }
            }
        }

        let Some(grant_id) = matched_id else {
            rt.consecutive_failures += 1;
            if rt.consecutive_failures >= MAX_FAILED_ATTEMPTS {
                let mut max_expiry = now + Duration::from_secs(DEFAULT_DEVICE_CODE_TTL_SECS);
                for grant in rt.active_grants.values() {
                    if grant.expires_at > max_expiry {
                        max_expiry = grant.expires_at;
                    }
                }
                rt.active_grants.clear();
                rt.burned_until = Some(max_expiry);
                return Err(SshAttachError::new(
                    StatusCode::GONE,
                    "device_code_burned",
                    "Attach code was invalidated after too many failed attempts.",
                ));
            }
            return Err(SshAttachError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_device_code",
                "Invalid or expired desktop attach code.",
            ));
        };

        let Some(grant) = rt.active_grants.remove(&grant_id) else {
            return Err(SshAttachError::new(
                StatusCode::UNAUTHORIZED,
                "invalid_device_code",
                "Invalid or expired desktop attach code.",
            ));
        };
        rt.consecutive_failures = 0;
        rt.burned_until = None;

        let token = format!("{ATTACH_TOKEN_PREFIX}{}", generate_random_b64url(32)?);
        let token_digest = sha256_digest(token.as_bytes());
        let session_id = Uuid::new_v4().to_string();
        let session_ttl = rt.session_ttl;
        let now_utc = Utc::now();
        let created_at = now_utc.to_rfc3339_opts(SecondsFormat::Millis, true);
        let ttl_ms = i64::try_from(session_ttl.as_millis()).unwrap_or(i64::MAX);
        let expires_at_iso = (now_utc + chrono::Duration::milliseconds(ttl_ms))
            .to_rfc3339_opts(SecondsFormat::Millis, true);
        let expires_at_inst = now + session_ttl;
        let label = input
            .device_label
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or(grant.default_label)
            .unwrap_or_else(|| "AgentFlow Desktop".to_string());

        rt.sessions.retain(|_, s| s.expires_at > now);
        rt.sessions.insert(
            session_id.clone(),
            AttachSessionRecord {
                token_digest,
                active: watch::channel(true).0,
                label,
                bound_origin: origin.to_string(),
                bound_host,
                created_at,
                expires_at_iso: expires_at_iso.clone(),
                expires_at: expires_at_inst,
            },
        );

        let set_cookie = format_set_attach_cookie(attach_port, &token);

        Ok(DeviceExchangeSuccess {
            set_cookie,
            response: DeviceExchangeResponse {
                session_id,
                scope: "desktop:attach",
                bound_origin: origin.to_string(),
                expires_at: expires_at_iso,
                instance_id: self.instance_id.clone(),
                server_version: self.version.clone(),
            },
        })
    }

    pub fn verify_cookie_token(&self, token: &str) -> Option<VerifiedAttachSession> {
        if !self.is_enabled() {
            return None;
        }
        let trimmed = token.trim();
        if !trimmed.starts_with(ATTACH_TOKEN_PREFIX) || trimmed.len() <= ATTACH_TOKEN_PREFIX.len() {
            return None;
        }
        let candidate_digest = sha256_digest(trimmed.as_bytes());
        let now = Instant::now();
        let mut rt = self.runtime.lock().ok()?;
        rt.sessions.retain(|_, s| s.expires_at > now);
        let mut matched: Option<VerifiedAttachSession> = None;
        for (id, record) in &rt.sessions {
            if bool::from(record.token_digest.ct_eq(&candidate_digest)) {
                matched = Some(VerifiedAttachSession {
                    session_id: id.clone(),
                    label: record.label.clone(),
                    bound_origin: record.bound_origin.clone(),
                    bound_host: record.bound_host.clone(),
                    expires_at: record.expires_at,
                });
            }
        }
        matched
    }

    pub fn is_session_active(&self, session_id: &str) -> bool {
        if !self.is_enabled() {
            return false;
        }
        let now = Instant::now();
        let Ok(mut rt) = self.runtime.lock() else {
            return false;
        };
        rt.sessions.retain(|_, s| s.expires_at > now);
        rt.sessions.contains_key(session_id)
    }

    pub(crate) fn session_subscription(
        &self,
        session_id: &str,
    ) -> Option<crate::auth::SessionSubscription> {
        if !self.is_enabled() {
            return None;
        }
        let now = Instant::now();
        let mut rt = self.runtime.lock().ok()?;
        rt.sessions.retain(|_, s| s.expires_at > now);
        let record = rt.sessions.get(session_id)?;
        Some(crate::auth::SessionSubscription::new(
            record.active.subscribe(),
            record.expires_at,
        ))
    }

    pub fn revoke_session(&self, session_id: &str) -> bool {
        let removed = self
            .runtime
            .lock()
            .ok()
            .is_some_and(|mut rt| rt.sessions.remove(session_id).is_some());
        if removed {
            let _ = self.revoked_tx.send(session_id.to_string());
        }
        removed
    }

    pub fn revoke_all_sessions(&self) {
        if let Ok(mut rt) = self.runtime.lock() {
            rt.sessions.clear();
        }
        let _ = self.revoked_tx.send("*".to_string());
    }

    pub fn list_active_device_records(&self, current_session_id: Option<&str>) -> Vec<Value> {
        let now = Instant::now();
        let Ok(mut rt) = self.runtime.lock() else {
            return Vec::new();
        };
        rt.sessions.retain(|_, s| s.expires_at > now);
        rt.sessions
            .iter()
            .map(|(id, rec)| {
                let is_current = current_session_id == Some(id.as_str());
                json!({
                    "id": id,
                    "label": rec.label,
                    "scope": "desktop:attach",
                    "boundHost": rec.bound_origin,
                    "createdAt": rec.created_at,
                    "expiresAt": rec.expires_at_iso,
                    "current": is_current,
                    "is_current": is_current,
                })
            })
            .collect()
    }
}

pub fn ssh_attach_cookie_name(attach_port: u16) -> String {
    format!("codeden_attach_{attach_port}")
}

pub fn format_set_attach_cookie(attach_port: u16, token: &str) -> String {
    format!(
        "{}={token}; HttpOnly; SameSite=Strict; Path=/; Max-Age={SSH_ATTACH_SESSION_TTL_SECS}",
        ssh_attach_cookie_name(attach_port),
    )
}

pub fn format_clear_attach_cookie(attach_port: u16) -> String {
    format!(
        "{}=; HttpOnly; SameSite=Strict; Path=/; Max-Age=0; Expires=Thu, 01 Jan 1970 00:00:00 GMT",
        ssh_attach_cookie_name(attach_port),
    )
}

pub fn is_valid_ssh_attach_host(host: &str) -> bool {
    parse_ipv4_loopback_host_port(host.trim()).is_some()
}

pub fn is_valid_ssh_attach_origin(origin: &str) -> bool {
    host_of_ssh_attach_origin(origin).is_some()
}

pub fn host_of_ssh_attach_origin(origin: &str) -> Option<String> {
    let trimmed = origin.trim();
    let rest = trimmed.strip_prefix("http://")?;
    let port = parse_ipv4_loopback_host_port(rest)?;
    Some(format!("127.0.0.1:{port}"))
}

fn parse_ipv4_loopback_host_port(raw: &str) -> Option<u16> {
    let port_str = raw.strip_prefix("127.0.0.1:")?;
    if port_str.is_empty()
        || port_str.len() > 5
        || port_str.starts_with('0')
        || !port_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let port = port_str.parse::<u16>().ok()?;
    (port >= 1).then_some(port)
}

fn prune_expired_grants(rt: &mut AttachRuntime, now: Instant) {
    rt.active_grants.retain(|_, grant| grant.expires_at > now);
    if rt.burned_until.is_some_and(|until| until <= now) {
        rt.burned_until = None;
    }
}

fn prune_exchange_peer_buckets(rt: &mut AttachRuntime, now: Instant) {
    rt.exchange_timestamps_by_peer.retain(|_, list| {
        list.retain(|ts| now.saturating_duration_since(*ts) < EXCHANGE_WINDOW);
        !list.is_empty()
    });
    while rt.exchange_timestamps_by_peer.len() >= MAX_EXCHANGE_PEER_BUCKETS {
        let Some(oldest_key) = rt
            .exchange_timestamps_by_peer
            .iter()
            .min_by_key(|(_, list)| list.last().copied().unwrap_or(now))
            .map(|(k, _)| k.clone())
        else {
            break;
        };
        rt.exchange_timestamps_by_peer.remove(&oldest_key);
    }
}

fn sha256_digest(bytes: &[u8]) -> [u8; 32] {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hasher.finalize().into()
}

fn generate_random_b64url(len: usize) -> Result<String, SshAttachError> {
    let mut bytes = vec![0u8; len];
    getrandom::fill(&mut bytes).map_err(|err| {
        SshAttachError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "entropy_unavailable",
            format!("Failed to generate cryptographic random bytes: {err}"),
        )
    })?;
    Ok(base64url_encode(&bytes))
}

fn base64url_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut chunks = input.chunks_exact(3);
    for chunk in &mut chunks {
        let n = (u32::from(chunk[0]) << 16) | (u32::from(chunk[1]) << 8) | u32::from(chunk[2]);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
        out.push(TABLE[(n & 0x3f) as usize] as char);
    }
    let rem = chunks.remainder();
    if rem.len() == 1 {
        let n = u32::from(rem[0]) << 16;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
    } else if rem.len() == 2 {
        let n = (u32::from(rem[0]) << 16) | (u32::from(rem[1]) << 8);
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 6) & 0x3f) as usize] as char);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_and_origin_validators_accept_strict_ipv4_loopback_ports() {
        assert!(is_valid_ssh_attach_host("127.0.0.1:4327"));
        assert!(is_valid_ssh_attach_host("127.0.0.1:1"));
        assert!(is_valid_ssh_attach_host("127.0.0.1:65535"));
        assert!(!is_valid_ssh_attach_host("127.0.0.1:0"));
        assert!(!is_valid_ssh_attach_host("127.0.0.1:65536"));
        assert!(!is_valid_ssh_attach_host("localhost:4327"));
        assert!(!is_valid_ssh_attach_host("evil.example:4327"));

        assert!(is_valid_ssh_attach_origin("http://127.0.0.1:54327"));
        assert_eq!(
            host_of_ssh_attach_origin("http://127.0.0.1:54327"),
            Some("127.0.0.1:54327".to_string())
        );
        assert!(!is_valid_ssh_attach_origin("https://127.0.0.1:54327"));
        assert!(!is_valid_ssh_attach_origin("http://localhost:54327"));
        assert!(!is_valid_ssh_attach_origin("http://evil.example:54327"));
        assert!(!is_valid_ssh_attach_origin("null"));
    }

    #[test]
    fn base64url_encodes_without_padding() {
        assert_eq!(base64url_encode(b""), "");
        assert_eq!(base64url_encode(b"f"), "Zg");
        assert_eq!(base64url_encode(b"fo"), "Zm8");
        assert_eq!(base64url_encode(b"foo"), "Zm9v");
        assert_eq!(base64url_encode(&[0xfb, 0xff, 0xfe]), "-__-");
    }
}
