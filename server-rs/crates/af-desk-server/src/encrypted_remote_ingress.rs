use std::collections::{BTreeMap, VecDeque};
use std::fmt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_protocol::{
    REMOTE_CHALLENGE_LEN, REMOTE_HANDSHAKE_HASH_LEN, REMOTE_SESSION_ID_LEN, REMOTE_TICKET_ID_LEN,
    RemoteAuthPayload, RemoteErrorCode, RemoteFrameKind, RemoteInnerFrame,
    RemoteResumptionTicketEnvelope, RemoteRole, validate_remote_identifier,
};
use af_remote_secure::{
    AuthExpectation, DeviceAllowlist, DeviceApprovalRegistry, DeviceInvalidationEvent,
    HandoverCoordinator, IdentityPublicKey, NoiseResponder, NoiseStaticKeypair, PairedDeviceRecord,
    RekeyPolicy, ResumptionTicketIssuer, ResumptionTicketKey, SecureError, SecureTransport,
    SequenceTracker, TicketIssueRequest, UnauthenticatedTransport, VerifiedPeerStatic,
    VerifiedResumptionTicket,
};
use bytes::Bytes;
use http::header::{AUTHORIZATION, CONNECTION, COOKIE, HOST, ORIGIN, TRANSFER_ENCODING};
use http::request::Parts;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use crate::auth::{
    AuthDecision, decode_hono_path, is_cds_denied_path_with_flags,
    is_local_only_project_file_viewer_path, is_provider_update_path,
    is_session_todos_request_denied, matches_path_prefix, resolve_pathname,
};
use crate::config::HostMode;
use crate::recall_scope::RecallProjectScope;
use crate::routes_wave0::json_error_opts;

pub use crate::recall_scope::RecallProjectScope as RemoteRecallProjectScope;
pub use af_remote_secure::{
    DeviceApprovalRegistry as RemoteDeviceApprovalRegistry, HostPin, HostRelaySigningKey,
    IdentityKeypair, IdentityPublicKey as RemoteIdentityPublicKey, NoiseInitiator,
    NoiseStaticKeypair as RemoteNoiseStaticKeypair, RELAY_ED25519_SEED_LEN,
    RekeyPolicy as RemoteRekeyPolicy, ResumeOkExpectation as RemoteResumeOkExpectation,
    ResumptionTicketIssuer as RemoteResumptionTicketIssuer,
    ResumptionTicketKey as RemoteResumptionTicketKey, SecureTransport as RemoteSecureTransport,
    auth_signing_transcript as remote_auth_signing_transcript, build_relay_host_proof_message,
    resume_signing_transcript as remote_resume_signing_transcript,
};

pub const ENCRYPTED_REMOTE_CAPABILITY_ID: &str = "remote.encrypted";
pub const ENCRYPTED_REMOTE_DISABLED_CODE: &str = "encrypted_remote_disabled";
pub const ENCRYPTED_REMOTE_HOST_QUARANTINED_CODE: &str = "host_quarantined";
pub const ENCRYPTED_REMOTE_HOST_ADOPTING_CODE: &str = "host_adopting";
pub const ENCRYPTED_REMOTE_BOOT_HOLD_CODE: &str = "host_boot_hold";
pub const ENCRYPTED_REMOTE_STALE_GENERATION_CODE: &str = "stale_connection_generation";
pub const ENCRYPTED_REMOTE_DEVICE_REVOKED_CODE: &str = "device_revoked";
pub const ENCRYPTED_REMOTE_DEVICE_NOT_FOUND_CODE: &str = "device_not_found";
pub const ENCRYPTED_REMOTE_HANDSHAKE_FAILED_CODE: &str = "handshake_failed";
pub const ENCRYPTED_REMOTE_FORBIDDEN_METHOD_CODE: &str = "forbidden_remote_method";
pub const ENCRYPTED_REMOTE_FORBIDDEN_TARGET_CODE: &str = "forbidden_remote_target";
pub const ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE: &str = "forbidden_remote_header";
pub const ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE: &str = "forbidden_remote_route";
pub const ENCRYPTED_REMOTE_PROJECT_SCOPE_DENIED_CODE: &str = "project_scope_denied";
pub const ENCRYPTED_REMOTE_INVALID_CURSOR_CODE: &str = "invalid_cursor";
pub const ENCRYPTED_REMOTE_INVALID_FRAME_CODE: &str = "invalid_frame";
pub const ENCRYPTED_REMOTE_SESSION_CLOSED_CODE: &str = "session_closed";

pub const REMOTE_SCOPE_MOBILE_READONLY: &str = "mobile:readonly";
pub const REMOTE_SCOPE_MOBILE_STANDARD: &str = "mobile:standard";
pub const REMOTE_SCOPE_DESKTOP_ATTACH: &str = "desktop:attach";
pub const REMOTE_SCOPE_QA_NODE: &str = "qa:node";
pub const REMOTE_SCOPE_WORKER_BUILD: &str = "worker:build";
pub const REMOTE_SCOPE_CLOUD_WEB_CHECK: &str = "cloud:web_check";

const FORBIDDEN_EXACT_HEADERS: &[&str] = &[
    "host",
    "origin",
    "cookie",
    "authorization",
    "forwarded",
    "connection",
    "transfer-encoding",
];

const MAX_CHANNELS_PER_SESSION: usize = 256;
const MAX_OPEN_STREAMS_PER_SESSION: usize = 256;
const MAX_CLOSED_STREAMS_PER_SESSION: usize = 1024;

const HARD_DENY_PREFIXES: &[&str] = &[
    "/mcp",
    "/runner",
    "/api/shutdown",
    "/api/secrets",
    "/api/network",
    "/api/files",
    "/api/directories",
    "/api/fs",
    "/api/lsp",
    "/ws/pty",
    "/ws/browser-host",
    "/api/webhooks",
    "/api/agent-config",
    "/api/skills/sync/trust-key",
    "/api/bots/backups",
    "/api/studios/backup",
    "/api/diagnostics/harness",
    "/api/updates/deployment",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncryptedRemoteConfig {
    pub enabled: bool,
    pub host_id: String,
    pub host_key_epoch: u64,
    pub max_active_connections: usize,
}

impl Default for EncryptedRemoteConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            host_id: "host-disabled".to_owned(),
            host_key_epoch: 1,
            max_active_connections: 64,
        }
    }
}

impl EncryptedRemoteConfig {
    pub fn disabled(host_id: impl Into<String>, host_key_epoch: u64) -> Self {
        Self {
            enabled: false,
            host_id: host_id.into(),
            host_key_epoch,
            max_active_connections: 64,
        }
    }

    pub fn opt_in_enabled(host_id: impl Into<String>, host_key_epoch: u64) -> Self {
        Self {
            enabled: true,
            host_id: host_id.into(),
            host_key_epoch,
            max_active_connections: 64,
        }
    }
}

pub fn role_from_permission_scope(scope: &str) -> Option<RemoteRole> {
    match scope {
        REMOTE_SCOPE_MOBILE_READONLY => Some(RemoteRole::MobileReadonly),
        REMOTE_SCOPE_MOBILE_STANDARD => Some(RemoteRole::MobileStandard),
        REMOTE_SCOPE_DESKTOP_ATTACH => Some(RemoteRole::DesktopAttach),
        REMOTE_SCOPE_QA_NODE => Some(RemoteRole::QaNode),
        REMOTE_SCOPE_WORKER_BUILD => Some(RemoteRole::WorkerBuild),
        REMOTE_SCOPE_CLOUD_WEB_CHECK => Some(RemoteRole::CloudWebCheck),
        _ => None,
    }
}

pub fn permission_scope_for_role(role: RemoteRole) -> &'static str {
    match role {
        RemoteRole::MobileReadonly => REMOTE_SCOPE_MOBILE_READONLY,
        RemoteRole::MobileStandard => REMOTE_SCOPE_MOBILE_STANDARD,
        RemoteRole::DesktopAttach => REMOTE_SCOPE_DESKTOP_ATTACH,
        RemoteRole::QaNode => REMOTE_SCOPE_QA_NODE,
        RemoteRole::WorkerBuild => REMOTE_SCOPE_WORKER_BUILD,
        RemoteRole::CloudWebCheck => REMOTE_SCOPE_CLOUD_WEB_CHECK,
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct VerifiedRemoteSession {
    device_id: String,
    device_key_epoch: u64,
    permission_epoch: u64,
    host_key_epoch: u64,
    connection_id: String,
    connection_generation: u64,
    permission_scope: String,
    project_scope_restricted: bool,
    allowed_project_ids: Vec<String>,
    noise_handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    role: RemoteRole,
}

impl fmt::Debug for VerifiedRemoteSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifiedRemoteSession")
            .field("device_id", &self.device_id)
            .field("device_key_epoch", &self.device_key_epoch)
            .field("permission_epoch", &self.permission_epoch)
            .field("host_key_epoch", &self.host_key_epoch)
            .field("connection_id", &self.connection_id)
            .field("connection_generation", &self.connection_generation)
            .field("permission_scope", &self.permission_scope)
            .field("project_scope_restricted", &self.project_scope_restricted)
            .field("allowed_project_ids", &self.allowed_project_ids)
            .field("noise_handshake_hash_len", &self.noise_handshake_hash.len())
            .field("role", &self.role)
            .finish()
    }
}

struct VerifiedHandshakeParams {
    device_id: String,
    device_key_epoch: u64,
    permission_epoch: u64,
    host_key_epoch: u64,
    connection_id: String,
    connection_generation: u64,
    permission_scope: String,
    project_scope_restricted: bool,
    allowed_project_ids: Vec<String>,
    noise_handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    role: RemoteRole,
}

impl VerifiedRemoteSession {
    fn from_verified_handshake(params: VerifiedHandshakeParams) -> Self {
        Self {
            device_id: params.device_id,
            device_key_epoch: params.device_key_epoch,
            permission_epoch: params.permission_epoch,
            host_key_epoch: params.host_key_epoch,
            connection_id: params.connection_id,
            connection_generation: params.connection_generation,
            permission_scope: params.permission_scope,
            project_scope_restricted: params.project_scope_restricted,
            allowed_project_ids: params.allowed_project_ids,
            noise_handshake_hash: params.noise_handshake_hash,
            role: params.role,
        }
    }

    pub fn device_id(&self) -> &str {
        &self.device_id
    }

    pub const fn device_key_epoch(&self) -> u64 {
        self.device_key_epoch
    }

    pub const fn permission_epoch(&self) -> u64 {
        self.permission_epoch
    }

    pub const fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }

    pub const fn connection_generation(&self) -> u64 {
        self.connection_generation
    }

    pub fn permission_scope(&self) -> &str {
        &self.permission_scope
    }

    pub const fn project_scope_restricted(&self) -> bool {
        self.project_scope_restricted
    }

    pub fn allowed_project_ids(&self) -> &[String] {
        &self.allowed_project_ids
    }

    pub const fn noise_handshake_hash(&self) -> &[u8; REMOTE_HANDSHAKE_HASH_LEN] {
        &self.noise_handshake_hash
    }

    pub const fn role(&self) -> RemoteRole {
        self.role
    }

    pub fn actor(&self) -> String {
        self.permission_scope.clone()
    }

    pub fn caller_identity(&self) -> crate::auth::CallerIdentity {
        crate::auth::CallerIdentity {
            permission_scope: self.permission_scope.clone(),
            device_id: Some(self.device_id.clone()),
            connection_id: Some(self.connection_id.clone()),
            connection_generation: Some(self.connection_generation),
            label: None,
        }
    }

    pub fn allows_project(&self, project_id: &str) -> bool {
        if project_id.trim().is_empty() {
            return false;
        }
        if !self.project_scope_restricted && self.allowed_project_ids.is_empty() {
            return true;
        }
        self.allowed_project_ids
            .iter()
            .any(|allowed| allowed == project_id)
    }

    pub fn recall_project_scope(&self) -> RecallProjectScope {
        if self.project_scope_restricted && self.allowed_project_ids.is_empty() {
            RecallProjectScope::nothing()
        } else {
            RecallProjectScope::from_allowed(Some(self.allowed_project_ids.clone()))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteIngressError {
    Disabled,
    HostQuarantined,
    HostAdopting,
    HostBootHold,
    ForbiddenMethod,
    ForbiddenTarget,
    ForbiddenHeader(&'static str),
    ForbiddenRoute(&'static str),
    ProjectScopeDenied,
    StaleConnectionGeneration { active: u64, presented: u64 },
    DeviceRevoked,
    DeviceNotFound,
    HandshakeFailed(String),
    InvalidCursor(&'static str),
    UnsupportedFrameKind(RemoteFrameKind),
    InvalidFrame(String),
    SessionClosed,
    ConnectionLimitReached,
    InvalidScope,
}

impl RemoteIngressError {
    pub const fn status_code(&self) -> StatusCode {
        match self {
            Self::Disabled | Self::HostQuarantined | Self::HostAdopting => {
                StatusCode::SERVICE_UNAVAILABLE
            }
            Self::HostBootHold | Self::StaleConnectionGeneration { .. } => StatusCode::CONFLICT,
            Self::ForbiddenMethod
            | Self::ForbiddenTarget
            | Self::ForbiddenHeader(_)
            | Self::ForbiddenRoute(_)
            | Self::ProjectScopeDenied
            | Self::InvalidScope => StatusCode::FORBIDDEN,
            Self::DeviceRevoked
            | Self::DeviceNotFound
            | Self::HandshakeFailed(_)
            | Self::SessionClosed => StatusCode::UNAUTHORIZED,
            Self::InvalidCursor(_) | Self::UnsupportedFrameKind(_) | Self::InvalidFrame(_) => {
                StatusCode::BAD_REQUEST
            }
            Self::ConnectionLimitReached => StatusCode::TOO_MANY_REQUESTS,
        }
    }

    pub const fn error_code(&self) -> &'static str {
        match self {
            Self::Disabled => ENCRYPTED_REMOTE_DISABLED_CODE,
            Self::HostQuarantined => ENCRYPTED_REMOTE_HOST_QUARANTINED_CODE,
            Self::HostAdopting => ENCRYPTED_REMOTE_HOST_ADOPTING_CODE,
            Self::HostBootHold => ENCRYPTED_REMOTE_BOOT_HOLD_CODE,
            Self::ForbiddenMethod => ENCRYPTED_REMOTE_FORBIDDEN_METHOD_CODE,
            Self::ForbiddenTarget => ENCRYPTED_REMOTE_FORBIDDEN_TARGET_CODE,
            Self::ForbiddenHeader(_) => ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE,
            Self::ForbiddenRoute(_) => ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE,
            Self::ProjectScopeDenied => ENCRYPTED_REMOTE_PROJECT_SCOPE_DENIED_CODE,
            Self::StaleConnectionGeneration { .. } => ENCRYPTED_REMOTE_STALE_GENERATION_CODE,
            Self::DeviceRevoked => ENCRYPTED_REMOTE_DEVICE_REVOKED_CODE,
            Self::DeviceNotFound => ENCRYPTED_REMOTE_DEVICE_NOT_FOUND_CODE,
            Self::HandshakeFailed(_) => ENCRYPTED_REMOTE_HANDSHAKE_FAILED_CODE,
            Self::InvalidCursor(_) => ENCRYPTED_REMOTE_INVALID_CURSOR_CODE,
            Self::UnsupportedFrameKind(_) | Self::InvalidFrame(_) => {
                ENCRYPTED_REMOTE_INVALID_FRAME_CODE
            }
            Self::SessionClosed => ENCRYPTED_REMOTE_SESSION_CLOSED_CODE,
            Self::ConnectionLimitReached => "rate_limited",
            Self::InvalidScope => ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE,
        }
    }

    pub const fn remote_error_code(&self) -> RemoteErrorCode {
        match self {
            Self::HostQuarantined | Self::HostAdopting => RemoteErrorCode::HostQuarantined,
            Self::HostBootHold => RemoteErrorCode::HostBootHold,
            Self::StaleConnectionGeneration { .. } => RemoteErrorCode::StaleGeneration,
            Self::DeviceRevoked => RemoteErrorCode::DeviceRevoked,
            Self::SessionClosed => RemoteErrorCode::SessionClosed,
            Self::DeviceNotFound => RemoteErrorCode::AuthFailed,
            Self::HandshakeFailed(_) => RemoteErrorCode::HandshakeFailed,
            Self::InvalidCursor(_) | Self::UnsupportedFrameKind(_) | Self::InvalidFrame(_) => {
                RemoteErrorCode::InvalidFrame
            }
            Self::ConnectionLimitReached => RemoteErrorCode::RateLimited,
            Self::Disabled
            | Self::ForbiddenMethod
            | Self::ForbiddenTarget
            | Self::ForbiddenHeader(_)
            | Self::ForbiddenRoute(_)
            | Self::ProjectScopeDenied
            | Self::InvalidScope => RemoteErrorCode::Forbidden,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Disabled => "Encrypted remote ingress is disabled.".to_owned(),
            Self::HostQuarantined => {
                "Host is in quarantine mode; encrypted remote access is rejected.".to_owned()
            }
            Self::HostAdopting => {
                "Host is in adopting mode; encrypted remote access is rejected.".to_owned()
            }
            Self::HostBootHold => {
                "Host is in boot-hold mode; relay registration and mutations are rejected."
                    .to_owned()
            }
            Self::ForbiddenMethod => "HTTP method is forbidden on encrypted remote ingress.".into(),
            Self::ForbiddenTarget => {
                "Request target is forbidden on encrypted remote ingress.".to_owned()
            }
            Self::ForbiddenHeader(name) => {
                format!("Forbidden client header on encrypted remote ingress: {name}")
            }
            Self::ForbiddenRoute(reason) => {
                format!("Route is not permitted on encrypted remote ingress ({reason}).")
            }
            Self::ProjectScopeDenied => {
                "Requested project is outside this remote device scope.".to_owned()
            }
            Self::StaleConnectionGeneration { active, presented } => {
                format!(
                    "Write rejected from superseded connection generation {presented} (active: {active})."
                )
            }
            Self::DeviceRevoked => "Remote device has been revoked.".to_owned(),
            Self::DeviceNotFound => "Remote device is not registered.".to_owned(),
            Self::HandshakeFailed(detail) => format!("Encrypted handshake failed: {detail}"),
            Self::InvalidCursor(detail) => format!("Invalid stream resume cursor: {detail}"),
            Self::UnsupportedFrameKind(kind) => {
                format!("Unsupported frame kind in authenticated tunnel: {kind:?}")
            }
            Self::InvalidFrame(detail) => format!("Invalid tunnel frame: {detail}"),
            Self::SessionClosed => "Encrypted remote session is closed.".to_owned(),
            Self::ConnectionLimitReached => {
                "Maximum active encrypted remote connections reached.".to_owned()
            }
            Self::InvalidScope => "Remote permission scope is not allowed.".to_owned(),
        }
    }

    pub fn into_response(&self, skip_csp: bool) -> Response<Full<Bytes>> {
        json_error_opts(
            self.status_code(),
            self.error_code(),
            &self.message(),
            None,
            skip_csp,
        )
    }
}

impl From<SecureError> for RemoteIngressError {
    fn from(err: SecureError) -> Self {
        match err {
            SecureError::DeviceRevoked => Self::DeviceRevoked,
            SecureError::DeviceNotFound => Self::DeviceNotFound,
            SecureError::StaleGeneration => Self::StaleConnectionGeneration {
                active: 0,
                presented: 0,
            },
            SecureError::SessionClosed => Self::SessionClosed,
            other => Self::HandshakeFailed(other.to_string()),
        }
    }
}

impl fmt::Display for RemoteIngressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message())
    }
}

impl std::error::Error for RemoteIngressError {}

pub fn check_host_mode_for_relay_registration(mode: HostMode) -> Result<(), RemoteIngressError> {
    match mode {
        HostMode::Normal => Ok(()),
        HostMode::BootHold => Err(RemoteIngressError::HostBootHold),
        HostMode::Quarantine => Err(RemoteIngressError::HostQuarantined),
        HostMode::Adopting => Err(RemoteIngressError::HostAdopting),
    }
}

pub fn check_host_mode_for_tunnel_session(mode: HostMode) -> Result<(), RemoteIngressError> {
    match mode {
        HostMode::Normal | HostMode::BootHold => Ok(()),
        HostMode::Quarantine => Err(RemoteIngressError::HostQuarantined),
        HostMode::Adopting => Err(RemoteIngressError::HostAdopting),
    }
}

pub fn check_host_mode_for_tunnel_request(
    mode: HostMode,
    method: &Method,
) -> Result<(), RemoteIngressError> {
    check_host_mode_for_tunnel_session(mode)?;
    if mode == HostMode::BootHold && !matches!(*method, Method::GET | Method::HEAD) {
        return Err(RemoteIngressError::HostBootHold);
    }
    Ok(())
}

pub fn is_forbidden_remote_header_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.starts_with("x-forwarded-")
        || lower.starts_with("tailscale-user-")
        || FORBIDDEN_EXACT_HEADERS.contains(&lower.as_str())
}

pub fn reject_forbidden_remote_headers(headers: &HeaderMap) -> Result<(), RemoteIngressError> {
    if headers.contains_key(HOST) {
        return Err(RemoteIngressError::ForbiddenHeader("host"));
    }
    if headers.contains_key(ORIGIN) {
        return Err(RemoteIngressError::ForbiddenHeader("origin"));
    }
    if headers.contains_key(COOKIE) {
        return Err(RemoteIngressError::ForbiddenHeader("cookie"));
    }
    if headers.contains_key(AUTHORIZATION) {
        return Err(RemoteIngressError::ForbiddenHeader("authorization"));
    }
    if headers.contains_key(CONNECTION) {
        return Err(RemoteIngressError::ForbiddenHeader("connection"));
    }
    if headers.contains_key(TRANSFER_ENCODING) {
        return Err(RemoteIngressError::ForbiddenHeader("transfer-encoding"));
    }
    for name in headers.keys() {
        if is_forbidden_remote_header_name(name.as_str()) {
            return Err(RemoteIngressError::ForbiddenHeader(forbidden_header_label(
                name.as_str(),
            )));
        }
    }
    Ok(())
}

fn forbidden_header_label(name: &str) -> &'static str {
    let lower = name.to_ascii_lowercase();
    if lower.starts_with("x-forwarded-") {
        return "x-forwarded-*";
    }
    if lower.starts_with("tailscale-user-") {
        return "tailscale-user-*";
    }
    match lower.as_str() {
        "host" => "host",
        "origin" => "origin",
        "cookie" => "cookie",
        "authorization" => "authorization",
        "forwarded" => "forwarded",
        "connection" => "connection",
        "transfer-encoding" => "transfer-encoding",
        _ => "forbidden",
    }
}

pub fn strip_forbidden_remote_headers(headers: &mut HeaderMap) -> Vec<String> {
    let to_remove: Vec<HeaderName> = headers
        .keys()
        .filter(|name| is_forbidden_remote_header_name(name.as_str()))
        .cloned()
        .collect();
    let mut stripped = Vec::with_capacity(to_remove.len());
    for name in to_remove {
        headers.remove(&name);
        stripped.push(name.as_str().to_owned());
    }
    stripped
}

fn build_sanitized_headers_from_pairs(
    raw_headers: &[(String, String)],
) -> Result<HeaderMap, RemoteIngressError> {
    let mut out = HeaderMap::new();
    for (name, value) in raw_headers {
        let trimmed_name = name.trim();
        if trimmed_name.is_empty() {
            return Err(RemoteIngressError::ForbiddenHeader("empty"));
        }
        if is_forbidden_remote_header_name(trimmed_name) {
            return Err(RemoteIngressError::ForbiddenHeader(forbidden_header_label(
                trimmed_name,
            )));
        }
        let header_name = HeaderName::from_bytes(trimmed_name.as_bytes())
            .map_err(|_| RemoteIngressError::ForbiddenHeader("invalid"))?;
        let header_value = HeaderValue::from_str(value)
            .map_err(|_| RemoteIngressError::ForbiddenHeader("invalid"))?;
        out.append(header_name, header_value);
    }
    reject_forbidden_remote_headers(&out)?;
    Ok(out)
}

fn has_install_token_query(query: Option<&str>) -> bool {
    let Some(q) = query else {
        return false;
    };
    url::form_urlencoded::parse(q.as_bytes()).any(|(key, _)| key.eq_ignore_ascii_case("token"))
}

fn has_forbidden_path_encoding(raw_path: &str) -> bool {
    if raw_path.is_empty() || !raw_path.starts_with('/') {
        return true;
    }
    if raw_path.contains("//")
        || raw_path.contains('\\')
        || raw_path.contains('\0')
        || raw_path.contains("://")
        || raw_path.bytes().any(|b| b < 0x20 || b == 0x7f)
    {
        return true;
    }
    let lower = raw_path.to_ascii_lowercase();
    if lower.contains("%2e")
        || lower.contains("%2f")
        || lower.contains("%5c")
        || lower.contains("%00")
        || lower.contains("%252e")
        || lower.contains("%252f")
        || lower.contains("%255c")
    {
        return true;
    }
    for seg in raw_path.split('/') {
        if seg == "." || seg == ".." {
            return true;
        }
    }
    false
}

pub fn validate_and_split_target(
    method: &Method,
    target: &str,
) -> Result<(String, Option<String>), RemoteIngressError> {
    if *method == Method::CONNECT {
        return Err(RemoteIngressError::ForbiddenMethod);
    }
    if target.is_empty()
        || target.contains('\0')
        || target.bytes().any(|b| b < 0x20 || b == 0x7f)
        || target.contains('\\')
    {
        return Err(RemoteIngressError::ForbiddenTarget);
    }
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ws://")
        || lower.starts_with("wss://")
        || !target.starts_with('/')
        || target.starts_with("//")
    {
        return Err(RemoteIngressError::ForbiddenTarget);
    }
    let (raw_path, query) = match target.split_once('?') {
        Some((p, q)) => (p, Some(q.to_owned())),
        None => (target, None),
    };
    if raw_path.contains('#') || query.as_deref().is_some_and(|q| q.contains('#')) {
        return Err(RemoteIngressError::ForbiddenTarget);
    }
    if has_forbidden_path_encoding(raw_path) {
        return Err(RemoteIngressError::ForbiddenTarget);
    }
    if has_install_token_query(query.as_deref()) {
        return Err(RemoteIngressError::ForbiddenHeader("token"));
    }
    let resolved = resolve_pathname(raw_path);
    let decoded = decode_hono_path(&resolved);
    if has_forbidden_path_encoding(&decoded) || is_session_todos_request_denied(raw_path, &decoded)
    {
        return Err(RemoteIngressError::ForbiddenTarget);
    }
    Ok((decoded, query))
}

fn normalize_remote_path(path: &str) -> &str {
    let trimmed = path.trim_end_matches('/');
    if trimmed.is_empty() { "/" } else { trimmed }
}

fn is_hard_denied_remote_path(path: &str) -> bool {
    let norm = normalize_remote_path(path);
    if HARD_DENY_PREFIXES
        .iter()
        .any(|prefix| matches_path_prefix(norm, prefix))
    {
        return true;
    }
    if is_local_only_project_file_viewer_path(norm) || is_provider_update_path(norm) {
        return true;
    }
    norm.starts_with("/api/sessions/") && norm.ends_with("/agent-config/loaded")
}

fn is_safe_single_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && !seg
            .bytes()
            .any(|b| matches!(b, b'/' | b'\\' | b'?' | b'#' | b'%'))
}

fn is_ag_ui_sse_path(path: &str) -> bool {
    let parts: Vec<&str> = normalize_remote_path(path).split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "api", "ag-ui", "bots", bot_id, "stream"] if is_safe_single_segment(bot_id)
    )
}

fn is_computer_sse_path(path: &str) -> bool {
    let parts: Vec<&str> = normalize_remote_path(path).split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "api", "bots", bot_id, "computer", "stream"] if is_safe_single_segment(bot_id)
    )
}

fn is_explicitly_allowlisted_route(method: &Method, path: &str, scope: &str) -> bool {
    let norm = normalize_remote_path(path);
    let parts: Vec<&str> = norm.split('/').collect();
    let is_read = *method == Method::GET || *method == Method::HEAD;
    match scope {
        REMOTE_SCOPE_QA_NODE => is_qa_node_route(method, parts.as_slice()),
        REMOTE_SCOPE_WORKER_BUILD => is_worker_build_route(method, parts.as_slice()),
        REMOTE_SCOPE_CLOUD_WEB_CHECK => is_cloud_web_route(method, parts.as_slice()),
        REMOTE_SCOPE_MOBILE_READONLY
        | REMOTE_SCOPE_MOBILE_STANDARD
        | REMOTE_SCOPE_DESKTOP_ATTACH => {
            if matches_path_prefix(norm, "/api/qa-node")
                || matches_path_prefix(norm, "/api/workers")
                || matches_path_prefix(norm, "/api/cloud-web")
            {
                return false;
            }
            if !is_standard_remote_route(method, parts.as_slice(), is_read) {
                return false;
            }
            let effective_cds_scope = if scope == REMOTE_SCOPE_DESKTOP_ATTACH {
                REMOTE_SCOPE_MOBILE_STANDARD
            } else {
                scope
            };
            !is_cds_denied_path_with_flags(method, norm, effective_cds_scope, false)
        }
        _ => false,
    }
}

fn is_valid_qa_platform_segment(seg: &str) -> bool {
    matches!(seg, "android" | "ios")
}

fn is_valid_qa_attempt_segment(seg: &str) -> bool {
    is_safe_single_segment(seg)
        && !seg.starts_with('0')
        && seg.bytes().all(|b| b.is_ascii_digit())
        && seg.parse::<i64>().is_ok_and(|n| n >= 1)
}

fn is_qa_node_route(method: &Method, parts: &[&str]) -> bool {
    let is_read = *method == Method::GET || *method == Method::HEAD;
    match parts {
        ["", "api", "health"] => is_read,
        ["", "api", "qa-node", "capabilities"] => *method == Method::POST,
        ["", "api", "qa-node", "status" | "leases"] => *method == Method::GET,
        ["", "api", "qa-node", "leases", id] => {
            *method == Method::GET && is_safe_single_segment(id)
        }
        [
            "",
            "api",
            "qa-node",
            "leases",
            id,
            "ack" | "evidence" | "result" | "complete" | "fail",
        ] => *method == Method::POST && is_safe_single_segment(id),
        [
            "",
            "api",
            "qa-node",
            "register" | "heartbeat" | "claim" | "started" | "report" | "cancel-ack" | "release",
        ] => *method == Method::POST,
        [
            "",
            "api",
            "qa-node",
            "jobs",
            request_id,
            platform,
            attempt,
            "heartbeat" | "started" | "report" | "cancel-ack" | "release",
        ] => {
            *method == Method::POST
                && is_safe_single_segment(request_id)
                && is_valid_qa_platform_segment(platform)
                && is_valid_qa_attempt_segment(attempt)
        }
        [
            "",
            "api",
            "qa-node",
            "jobs",
            request_id,
            platform,
            attempt,
            "artifacts",
            artifact_id,
        ] => {
            *method == Method::PUT
                && is_safe_single_segment(request_id)
                && is_valid_qa_platform_segment(platform)
                && is_valid_qa_attempt_segment(attempt)
                && is_safe_single_segment(artifact_id)
        }
        _ => false,
    }
}

fn is_worker_build_route(method: &Method, parts: &[&str]) -> bool {
    let is_read = *method == Method::GET || *method == Method::HEAD;
    let is_rw = is_read || *method == Method::POST;
    let is_item_write = is_rw || *method == Method::PUT;
    match parts {
        ["", "api", "health"] => is_read,
        ["", "api", "workers", "status" | "heartbeat" | "register"] => is_rw,
        ["", "api", "workers", "jobs" | "tasks"] => is_rw,
        ["", "api", "workers", "jobs" | "tasks", id] => is_item_write && is_safe_single_segment(id),
        [
            "",
            "api",
            "workers",
            "jobs" | "tasks",
            id,
            "events" | "artifacts" | "result" | "heartbeat" | "complete" | "fail" | "ack",
        ] => is_item_write && is_safe_single_segment(id),
        _ => false,
    }
}

fn is_cloud_web_route(method: &Method, parts: &[&str]) -> bool {
    let is_read = *method == Method::GET || *method == Method::HEAD;
    let is_rw = is_read || *method == Method::POST;
    let is_item_write = is_rw || *method == Method::PUT;
    match parts {
        ["", "api", "health"] => is_read,
        [
            "",
            "api",
            "cloud-web",
            "status" | "heartbeat" | "capabilities",
        ] => is_rw,
        ["", "api", "cloud-web", "jobs"] => is_rw,
        ["", "api", "cloud-web", "jobs", id] => is_item_write && is_safe_single_segment(id),
        [
            "",
            "api",
            "cloud-web",
            "jobs",
            id,
            "evidence" | "result" | "complete" | "fail" | "ack",
        ] => is_item_write && is_safe_single_segment(id),
        _ => false,
    }
}

fn is_standard_remote_route(method: &Method, parts: &[&str], is_read: bool) -> bool {
    let is_write_verb = matches!(*method, Method::PATCH | Method::PUT | Method::DELETE);
    match parts {
        ["", "api", "health"]
        | ["", "readyz"]
        | ["", ".well-known", "afdesk", "environment"]
        | ["", "api", "host", "status"]
        | ["", "ws"]
        | ["", "ws", "live-surface"]
        | ["", "api", "snapshot"]
        | ["", "api", "activity"]
        | ["", "api", "commands"]
        | ["", "api", "usage"]
        | ["", "api", "usage", "summary"]
        | ["", "api", "search", "transcripts"]
        | ["", "api", "af", "state"]
        | ["", "api", "af", "review", "status"]
        | ["", "api", "af", "diagnostics"]
        | ["", "api", "providers"]
        | ["", "api", "auth", "status"] => is_read,
        ["", "api", "usage", "projects" | "sessions", id]
        | ["", "api", "providers", id]
        | ["", "api", "providers", id, "models" | "history"]
        | ["", "api", "ag-ui", "bots", id, "stream"]
        | ["", "api", "bots", id, "computer", "stream"] => is_read && is_safe_single_segment(id),
        ["", "api", "settings"] => is_read || matches!(*method, Method::PATCH | Method::PUT),
        ["", "api", "policy", "evaluate"]
        | ["", "api", "auth", "sign-out"]
        | ["", "api", "auth", "pair", "exchange"] => *method == Method::POST,
        ["", "api", "mobile", "devices", "current"] => is_read || *method == Method::DELETE,
        ["", "api", "mobile", "push-token"] => matches!(*method, Method::POST | Method::DELETE),
        ["", "api", "live-surfaces", id, "ticket"] => {
            *method == Method::POST && is_safe_single_segment(id)
        }
        ["", "api", "live-surfaces", id] => *method == Method::DELETE && is_safe_single_segment(id),
        ["", "api", "projects"] => is_read || *method == Method::POST,
        ["", "api", "projects", "config-schema"] => is_read,
        ["", "api", "projects", "order"] => *method == Method::PUT,
        ["", "api", "projects", pid] => is_safe_single_segment(pid) && (is_read || is_write_verb),
        [
            "",
            "api",
            "projects",
            pid,
            "sessions" | "checks" | "tasks" | "artifacts",
        ] => is_read && is_safe_single_segment(pid),
        ["", "api", "projects", pid, "factory", "items"] => {
            is_safe_single_segment(pid) && (is_read || *method == Method::POST)
        }
        ["", "api", "sessions"] => is_read || *method == Method::POST,
        ["", "api", "sessions", sid] => is_safe_single_segment(sid) && (is_read || is_write_verb),
        ["", "api", "sessions", sid, "messages"] => {
            is_safe_single_segment(sid) && (is_read || *method == Method::POST)
        }
        ["", "api", "sessions", sid, "diff"] => {
            is_safe_single_segment(sid) && (is_read || *method == Method::POST)
        }
        [
            "",
            "api",
            "sessions",
            sid,
            "items" | "events" | "artifacts" | "agents",
        ]
        | ["", "api", "sessions", sid, "git", "status"] => is_read && is_safe_single_segment(sid),
        [
            "",
            "api",
            "sessions",
            sid,
            "items",
            iid,
            "output" | "source",
        ] => is_read && is_safe_single_segment(sid) && is_safe_single_segment(iid),
        [
            "",
            "api",
            "sessions",
            sid,
            "steer" | "interrupt" | "stop" | "archive" | "resume" | "live-surfaces"
            | "context-handoff",
        ]
        | ["", "api", "sessions", sid, "git", "commit" | "push"]
        | [
            "",
            "api",
            "sessions",
            sid,
            "limit-resume",
            "cancel" | "change",
        ] => *method == Method::POST && is_safe_single_segment(sid),
        ["", "api", "sessions", sid, "schedules"] => is_read && is_safe_single_segment(sid),
        ["", "api", "sessions", sid, "schedules", id, "runs"] => {
            is_read && is_safe_single_segment(sid) && is_safe_single_segment(id)
        }
        ["", "api", "sessions", sid, "schedules", id] => {
            is_safe_single_segment(sid) && is_safe_single_segment(id) && (is_read || is_write_verb)
        }
        ["", "api", "sessions", sid, "schedule-drafts"] => {
            *method == Method::POST && is_safe_single_segment(sid)
        }
        ["", "api", "sessions", sid, "schedule-drafts", id] => {
            is_safe_single_segment(sid) && is_safe_single_segment(id) && is_write_verb
        }
        [
            "",
            "api",
            "sessions",
            sid,
            "schedules",
            id,
            "pause" | "resume" | "run",
        ]
        | ["", "api", "sessions", sid, "schedule-drafts", id, "confirm"] => {
            *method == Method::POST && is_safe_single_segment(sid) && is_safe_single_segment(id)
        }
        ["", "api", "inbox"]
        | ["", "api", "artifacts"]
        | ["", "api", "tool-approvals"]
        | ["", "api", "session-schedules"] => is_read,
        ["", "api", "inbox" | "artifacts" | "tool-approvals", id] => {
            is_read && is_safe_single_segment(id)
        }
        ["", "api", "inbox", id, "ack" | "read"]
        | ["", "api", "tool-approvals", id, "decision"] => {
            *method == Method::POST && is_safe_single_segment(id)
        }
        ["", "api", "bots"] | ["", "api", "bots", "rooms"] => is_read,
        ["", "api", "bots", bid] => is_safe_single_segment(bid) && (is_read || is_write_verb),
        ["", "api", "bots", bid, "memory"] => is_read && is_safe_single_segment(bid),
        ["", "api", "bots", bid, "messages"] => {
            *method == Method::POST && is_safe_single_segment(bid)
        }
        ["", "api", "bots", "rooms", rid]
        | ["", "api", "bots", "rooms", rid, "summary"]
        | ["", "api", "orchestration", "projects", rid, "pm"] => {
            is_read && is_safe_single_segment(rid)
        }
        ["", "api", "orchestration", "orchestrator"] => is_read,
        ["", "api", "rooms"] => is_read || *method == Method::POST,
        ["", "api", "rooms", rid] => is_safe_single_segment(rid) && (is_read || is_write_verb),
        ["", "api", "rooms", rid, "messages"] => {
            is_safe_single_segment(rid) && (is_read || *method == Method::POST)
        }
        ["", "api", "automations"] | ["", "api", "automations", "runs"] => is_read,
        ["", "api", "automations", id] | ["", "api", "automations", "runs", id] => {
            is_read && is_safe_single_segment(id)
        }
        ["", "api", "automations", id, "run"]
        | ["", "api", "automations", "runs", id, "cancel"] => {
            *method == Method::POST && is_safe_single_segment(id)
        }
        ["", "api", "qa", "requests"] => is_read || *method == Method::POST,
        ["", "api", "qa", "nodes"] | ["", "api", "qa-evidence"] => is_read,
        ["", "api", "qa", "requests" | "nodes", id] | ["", "api", "qa-evidence", id] => {
            is_read && is_safe_single_segment(id)
        }
        _ => false,
    }
}

pub fn check_remote_route_policy(
    method: &Method,
    path: &str,
    scope: &str,
) -> Result<(), RemoteIngressError> {
    if is_hard_denied_remote_path(path) {
        return Err(RemoteIngressError::ForbiddenRoute("denied_path"));
    }
    if role_from_permission_scope(scope).is_none() {
        return Err(RemoteIngressError::InvalidScope);
    }
    if !is_explicitly_allowlisted_route(method, path, scope) {
        return Err(RemoteIngressError::ForbiddenRoute("unregistered_route"));
    }
    Ok(())
}

fn extract_project_ids(path: &str, query: Option<&str>) -> Vec<String> {
    let mut ids = Vec::new();
    let norm = normalize_remote_path(path);
    let segments: Vec<&str> = norm.split('/').collect();
    if let ["", "api", "projects", project_id, ..] = segments.as_slice()
        && *project_id != "config-schema"
        && *project_id != "order"
    {
        let trimmed = project_id.trim();
        if !trimmed.is_empty() {
            ids.push(trimmed.to_owned());
        }
    }
    if let [
        "",
        "api",
        "usage" | "orchestration",
        "projects",
        project_id,
        ..,
    ] = segments.as_slice()
    {
        let trimmed = project_id.trim();
        if !trimmed.is_empty() {
            ids.push(trimmed.to_owned());
        }
    }
    if let Some(q) = query {
        for (key, val) in url::form_urlencoded::parse(q.as_bytes()) {
            if matches!(key.as_ref(), "projectId" | "project_id" | "project") {
                let trimmed = val.trim();
                if !trimmed.is_empty() {
                    ids.push(trimmed.to_owned());
                }
            } else if matches!(key.as_ref(), "projectIds" | "project_ids") {
                for item in val.split(',') {
                    let trimmed = item.trim();
                    if !trimmed.is_empty() {
                        ids.push(trimmed.to_owned());
                    }
                }
            }
        }
    }
    ids
}

fn collect_body_project_ids(value: &serde_json::Value, out: &mut Vec<String>) {
    match value {
        serde_json::Value::Array(items) => {
            for item in items {
                collect_body_project_ids(item, out);
            }
        }
        serde_json::Value::Object(map) => {
            for (key, val) in map {
                if matches!(key.as_str(), "projectId" | "project_id" | "project") {
                    if let Some(id) = val.as_str() {
                        let trimmed = id.trim();
                        if !trimmed.is_empty() {
                            out.push(trimmed.to_owned());
                        }
                    } else {
                        collect_body_project_ids(val, out);
                    }
                } else if matches!(key.as_str(), "projectIds" | "project_ids") {
                    if let Some(arr) = val.as_array() {
                        for item in arr {
                            if let Some(id) = item.as_str() {
                                let trimmed = id.trim();
                                if !trimmed.is_empty() {
                                    out.push(trimmed.to_owned());
                                }
                            } else {
                                collect_body_project_ids(item, out);
                            }
                        }
                    } else {
                        collect_body_project_ids(val, out);
                    }
                } else {
                    collect_body_project_ids(val, out);
                }
            }
        }
        _ => {}
    }
}

fn is_allowed_binary_remote_upload(method: &Method, path: &str, scope: &str) -> bool {
    scope == REMOTE_SCOPE_QA_NODE && crate::body_limit::is_qa_artifact_upload_route(method, path)
}

fn is_json_content_type(raw: &http::HeaderValue) -> bool {
    let Ok(header_str) = raw.to_str() else {
        return false;
    };
    let media_type = header_str
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if media_type == "application/json" {
        return true;
    }
    if let Some(subtype) = media_type
        .strip_prefix("application/")
        .and_then(|rest| rest.strip_suffix("+json"))
    {
        return !subtype.is_empty()
            && !subtype.contains('/')
            && !subtype.bytes().any(|b| b.is_ascii_whitespace());
    }
    false
}

fn has_valid_json_content_type_headers(headers: &http::HeaderMap) -> bool {
    let mut values = headers.get_all(http::header::CONTENT_TYPE).iter();
    let Some(first) = values.next() else {
        return true;
    };
    if values.next().is_some() {
        return false;
    }
    is_json_content_type(first)
}

pub fn enforce_body_project_scope(
    session: &VerifiedRemoteSession,
    body: &[u8],
) -> Result<(), RemoteIngressError> {
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(());
    }
    let json = serde_json::from_slice::<serde_json::Value>(body)
        .map_err(|_| RemoteIngressError::InvalidFrame("invalid_json_body".to_owned()))?;
    if !session.project_scope_restricted && session.allowed_project_ids.is_empty() {
        return Ok(());
    }
    let mut ids = Vec::new();
    collect_body_project_ids(&json, &mut ids);
    for project_id in ids {
        if !session.allows_project(&project_id) {
            return Err(RemoteIngressError::ProjectScopeDenied);
        }
    }
    Ok(())
}

pub fn enforce_body_project_scope_for_request(
    session: &VerifiedRemoteSession,
    method: &Method,
    path: &str,
    headers: &http::HeaderMap,
    body: &[u8],
) -> Result<(), RemoteIngressError> {
    if is_allowed_binary_remote_upload(method, path, session.permission_scope()) {
        return Ok(());
    }
    if body.iter().all(u8::is_ascii_whitespace) {
        return Ok(());
    }
    if !has_valid_json_content_type_headers(headers) {
        return Err(RemoteIngressError::InvalidFrame(
            "unsupported_content_type".to_owned(),
        ));
    }
    enforce_body_project_scope(session, body)
}

pub fn enforce_project_scope(
    session: &VerifiedRemoteSession,
    path: &str,
    query: Option<&str>,
) -> Result<(), RemoteIngressError> {
    for project_id in extract_project_ids(path, query) {
        if !session.allows_project(&project_id) {
            return Err(RemoteIngressError::ProjectScopeDenied);
        }
    }
    Ok(())
}

pub fn authorize_encrypted_remote_http_request(
    parts: &Parts,
    session: &VerifiedRemoteSession,
    live_check: Option<&dyn Fn(&VerifiedRemoteSession, &Method) -> Result<(), RemoteIngressError>>,
    skip_csp: bool,
) -> AuthDecision {
    let Some(check) = live_check else {
        return AuthDecision::Respond(RemoteIngressError::Disabled.into_response(skip_csp));
    };
    if let Err(err) = check(session, &parts.method) {
        return AuthDecision::Respond(err.into_response(skip_csp));
    }
    if let Err(err) = reject_forbidden_remote_headers(&parts.headers) {
        return AuthDecision::Respond(err.into_response(skip_csp));
    }
    let raw_target = parts
        .uri
        .path_and_query()
        .map(|pq| pq.as_str())
        .unwrap_or_else(|| parts.uri.path());
    let target = if parts.uri.scheme().is_some() || parts.uri.authority().is_some() {
        parts.uri.to_string()
    } else {
        raw_target.to_owned()
    };
    let (decoded_path, query) = match validate_and_split_target(&parts.method, &target) {
        Ok(parsed) => parsed,
        Err(err) => return AuthDecision::Respond(err.into_response(skip_csp)),
    };
    if let Err(err) =
        check_remote_route_policy(&parts.method, &decoded_path, session.permission_scope())
    {
        return AuthDecision::Respond(err.into_response(skip_csp));
    }
    if let Err(err) = enforce_project_scope(session, &decoded_path, query.as_deref()) {
        return AuthDecision::Respond(err.into_response(skip_csp));
    }
    let resolved_path = resolve_pathname(parts.uri.path());
    AuthDecision::Allow {
        set_cookie: None,
        strip_query_token: false,
        resolved_path,
        decoded_path,
        attach_session: None,
        actor: session.actor(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelKind {
    E2ee,
    WebSocket,
    Sse,
    LiveSurface,
}

#[derive(Debug, Clone)]
pub struct ChannelCancellation {
    kind: ChannelKind,
    channel_id: String,
    rx: watch::Receiver<bool>,
}

impl ChannelCancellation {
    pub const fn kind(&self) -> ChannelKind {
        self.kind
    }

    pub fn channel_id(&self) -> &str {
        &self.channel_id
    }

    pub fn is_cancelled(&self) -> bool {
        *self.rx.borrow()
    }

    pub async fn cancelled(&mut self) {
        if *self.rx.borrow() {
            return;
        }
        while self.rx.changed().await.is_ok() {
            if *self.rx.borrow() {
                return;
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisconnectReason {
    TransportLost,
    DeviceRevoked,
    UserAbort,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeviceRevocationReport {
    pub invalidation: DeviceInvalidationEvent,
    pub cancelled_e2ee: usize,
    pub cancelled_ws: usize,
    pub cancelled_sse: usize,
    pub cancelled_live_surface: usize,
    pub invalidated_tickets: usize,
    pub transport_closed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransportLostReport {
    pub connection_id: String,
    pub device_id: String,
    pub reason: DisconnectReason,
    pub dropped_channels: usize,
    pub device_revoked: bool,
    pub server_work_aborted: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UserAbortSignal {
    pub connection_id: String,
    pub device_id: String,
    pub reason: DisconnectReason,
    pub abort_reason: String,
    pub server_abort_requested: bool,
    pub device_revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelHttpOpen {
    pub method: String,
    pub target: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelWsOpen {
    pub target: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub from_seq: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelSseOpen {
    pub target: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    #[serde(default)]
    pub last_event_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SseResumeCursor {
    AgUi {
        run_rowid: Option<u64>,
        global_seq: Option<u64>,
    },
    Global {
        global_seq: u64,
    },
}

impl SseResumeCursor {
    pub fn to_last_event_id(self) -> Option<String> {
        match self {
            Self::Global { global_seq } => (global_seq > 0).then(|| format!("g:{global_seq}")),
            Self::AgUi {
                run_rowid,
                global_seq,
            } => match (run_rowid, global_seq) {
                (Some(r), Some(g)) => Some(format!("r:{r},g:{g}")),
                (Some(r), None) => Some(format!("r:{r}")),
                (None, Some(g)) => Some(format!("g:{g}")),
                (None, None) => None,
            },
        }
    }
}

#[derive(Debug, Clone)]
pub enum ValidatedTunnelFrame {
    HttpOpen {
        stream_id: u32,
        method: Method,
        path: String,
        query: Option<String>,
        sanitized_headers: HeaderMap,
    },
    WsOpen {
        stream_id: u32,
        path: String,
        query: Option<String>,
        sanitized_headers: HeaderMap,
        from_seq: Option<u64>,
    },
    SseOpen {
        stream_id: u32,
        path: String,
        query: Option<String>,
        sanitized_headers: HeaderMap,
        cursor: SseResumeCursor,
    },
    DataWrite {
        stream_id: u32,
        kind: RemoteFrameKind,
        len: usize,
    },
    StreamControl {
        stream_id: u32,
        kind: RemoteFrameKind,
    },
}

fn parse_u64_non_negative(raw: &str, err_label: &'static str) -> Result<u64, RemoteIngressError> {
    if raw.is_empty() || raw.starts_with('-') || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return Err(RemoteIngressError::InvalidCursor(err_label));
    }
    raw.parse::<u64>()
        .map_err(|_| RemoteIngressError::InvalidCursor(err_label))
}

pub fn parse_sse_last_event_id(
    path: &str,
    raw: Option<&str>,
) -> Result<SseResumeCursor, RemoteIngressError> {
    let is_ag_ui = is_ag_ui_sse_path(path);
    let is_computer = is_computer_sse_path(path);
    if !is_ag_ui && !is_computer {
        return Err(RemoteIngressError::ForbiddenRoute("not_an_sse_stream"));
    }
    let Some(raw) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(if is_ag_ui {
            SseResumeCursor::AgUi {
                run_rowid: None,
                global_seq: None,
            }
        } else {
            SseResumeCursor::Global { global_seq: 0 }
        });
    };
    if is_computer {
        let value = raw
            .strip_prefix("g:")
            .or_else(|| raw.strip_prefix("global:"))
            .unwrap_or(raw);
        let global_seq = parse_u64_non_negative(value, "computer_last_event_id")?;
        return Ok(SseResumeCursor::Global { global_seq });
    }
    if !raw.contains(':') {
        let global_seq = parse_u64_non_negative(raw, "ag_ui_last_event_id")?;
        return Ok(SseResumeCursor::AgUi {
            run_rowid: None,
            global_seq: Some(global_seq),
        });
    }
    let mut run_rowid = None;
    let mut global_seq = None;
    for part in raw.split(',') {
        let trimmed = part.trim();
        if let Some(val) = trimmed
            .strip_prefix("r:")
            .or_else(|| trimmed.strip_prefix("run:"))
        {
            if run_rowid.is_some() {
                return Err(RemoteIngressError::InvalidCursor("duplicate_run_cursor"));
            }
            run_rowid = Some(parse_u64_non_negative(val, "ag_ui_run_cursor")?);
        } else if let Some(val) = trimmed
            .strip_prefix("g:")
            .or_else(|| trimmed.strip_prefix("global:"))
        {
            if global_seq.is_some() {
                return Err(RemoteIngressError::InvalidCursor("duplicate_global_cursor"));
            }
            global_seq = Some(parse_u64_non_negative(val, "ag_ui_global_cursor")?);
        } else {
            return Err(RemoteIngressError::InvalidCursor("ag_ui_last_event_id"));
        }
    }
    Ok(SseResumeCursor::AgUi {
        run_rowid,
        global_seq,
    })
}

fn parse_ws_from_seq(
    query: Option<&str>,
    explicit_from_seq: Option<i64>,
) -> Result<Option<u64>, RemoteIngressError> {
    let mut resolved = match explicit_from_seq {
        Some(v) if v < 0 => return Err(RemoteIngressError::InvalidCursor("ws_from_seq_negative")),
        Some(v) => Some(v as u64),
        None => None,
    };
    if let Some(q) = query {
        for (key, val) in url::form_urlencoded::parse(q.as_bytes()) {
            if key.as_ref() == "fromSeq" {
                let parsed = parse_u64_non_negative(val.as_ref(), "ws_from_seq")?;
                if resolved.is_some_and(|prev| prev != parsed) {
                    return Err(RemoteIngressError::InvalidCursor("ws_from_seq_mismatch"));
                }
                resolved = Some(parsed);
            }
        }
    }
    Ok(resolved)
}

#[derive(Clone)]
pub struct RemoteChannelHandle {
    transport: Arc<Mutex<Option<SecureTransport>>>,
}

impl RemoteChannelHandle {
    fn new(transport: SecureTransport) -> Self {
        Self {
            transport: Arc::new(Mutex::new(Some(transport))),
        }
    }

    pub fn encrypt_frame_auto_rekey(
        &self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        now_secs: u64,
    ) -> Result<(Option<Vec<u8>>, Vec<u8>), RemoteIngressError> {
        let mut guard = self
            .transport
            .lock()
            .map_err(|_| RemoteIngressError::SessionClosed)?;
        let transport = guard.as_mut().ok_or(RemoteIngressError::SessionClosed)?;
        transport
            .encrypt_frame_auto_rekey(kind, flags, stream_id, payload, now_secs)
            .map_err(RemoteIngressError::from)
    }

    pub fn encrypt_frame(
        &self,
        kind: RemoteFrameKind,
        flags: u16,
        stream_id: u32,
        payload: &[u8],
        now_secs: u64,
    ) -> Result<Vec<u8>, RemoteIngressError> {
        let mut guard = self
            .transport
            .lock()
            .map_err(|_| RemoteIngressError::SessionClosed)?;
        let transport = guard.as_mut().ok_or(RemoteIngressError::SessionClosed)?;
        transport
            .encrypt_frame(kind, flags, stream_id, payload, now_secs)
            .map_err(RemoteIngressError::from)
    }

    pub fn decrypt_frame(&self, ciphertext: &[u8]) -> Result<RemoteInnerFrame, RemoteIngressError> {
        let mut guard = self
            .transport
            .lock()
            .map_err(|_| RemoteIngressError::SessionClosed)?;
        let transport = guard.as_mut().ok_or(RemoteIngressError::SessionClosed)?;
        transport
            .decrypt_frame(ciphertext)
            .map_err(RemoteIngressError::from)
    }

    pub fn is_closed(&self) -> bool {
        self.transport
            .lock()
            .map(|guard| guard.as_ref().is_none_or(SecureTransport::is_closed))
            .unwrap_or(true)
    }

    pub fn close(&self) -> bool {
        let Ok(mut guard) = self.transport.lock() else {
            return false;
        };
        if let Some(mut transport) = guard.take() {
            transport.close();
        }
        guard.is_none()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamKind {
    Http,
    Ws,
    Sse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StreamState {
    kind: StreamKind,
    allows_body: bool,
    request_ended: bool,
    closed: bool,
    cancelled_by_client: bool,
}

pub enum CompletedHandshake {
    Auth {
        handle: RemoteChannelHandle,
        session: VerifiedRemoteSession,
        server_seq: u64,
        cancellation: ChannelCancellation,
    },
    Resume {
        handle: RemoteChannelHandle,
        session: VerifiedRemoteSession,
        acked_client_seq: u64,
        server_seq: u64,
        resync_required: bool,
        previous_generation: Option<u64>,
        ticket: VerifiedResumptionTicket,
        cancellation: ChannelCancellation,
    },
}

struct ResumeCompletionOutcome {
    handle: RemoteChannelHandle,
    session: VerifiedRemoteSession,
    acked_client_seq: u64,
    server_seq: u64,
    resync_required: bool,
    previous_generation: Option<u64>,
    ticket: VerifiedResumptionTicket,
    cancellation: ChannelCancellation,
}

pub struct PendingRemoteHandshake {
    pub msg2: Vec<u8>,
    transport: UnauthenticatedTransport,
    peer: VerifiedPeerStatic,
    handshake_hash: [u8; REMOTE_HANDSHAKE_HASH_LEN],
    host_key_epoch: u64,
    connection_id: String,
}

impl PendingRemoteHandshake {
    pub fn connection_id(&self) -> &str {
        &self.connection_id
    }

    pub const fn handshake_hash(&self) -> &[u8; REMOTE_HANDSHAKE_HASH_LEN] {
        &self.handshake_hash
    }

    pub fn device_id(&self) -> &str {
        &self.peer.device.device_id
    }
}

struct ActiveChannelEntry {
    kind: ChannelKind,
    tx: watch::Sender<bool>,
    cancel_value: bool,
}

impl ActiveChannelEntry {
    fn cancel(&self) {
        let _ = self.tx.send(self.cancel_value);
    }
}

struct ActiveSessionEntry {
    session: VerifiedRemoteSession,
    transport: RemoteChannelHandle,
    e2ee_tx: watch::Sender<bool>,
    active_tx: watch::Sender<bool>,
    channels: Vec<ActiveChannelEntry>,
    streams: BTreeMap<u32, StreamState>,
    closed_stream_order: VecDeque<u32>,
    seq_tracker: SequenceTracker,
    closed: bool,
}

impl ActiveSessionEntry {
    fn prune_closed_channels(&mut self) {
        self.channels.retain(|ch| !ch.tx.is_closed());
    }

    fn open_stream_count(&self) -> usize {
        self.streams.values().filter(|s| !s.closed).count()
    }

    fn ensure_can_open_stream(&self, stream_id: u32) -> Result<(), RemoteIngressError> {
        if self.streams.contains_key(&stream_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_stream_id".to_owned(),
            ));
        }
        if self.open_stream_count() >= MAX_OPEN_STREAMS_PER_SESSION {
            return Err(RemoteIngressError::InvalidFrame(
                "stream_limit_reached".to_owned(),
            ));
        }
        Ok(())
    }

    fn close_stream(
        &mut self,
        stream_id: u32,
        expected_kind: Option<StreamKind>,
    ) -> Result<(), RemoteIngressError> {
        let Some(state) = self.streams.get_mut(&stream_id) else {
            return Err(RemoteIngressError::InvalidFrame(
                "stream_not_open".to_owned(),
            ));
        };
        if state.closed || expected_kind.is_some_and(|kind| state.kind != kind) {
            return Err(RemoteIngressError::InvalidFrame(
                "invalid_stream_state".to_owned(),
            ));
        }
        state.closed = true;
        self.closed_stream_order.push_back(stream_id);
        while self.closed_stream_order.len() > MAX_CLOSED_STREAMS_PER_SESSION {
            if let Some(evicted) = self.closed_stream_order.pop_front()
                && self.streams.get(&evicted).is_some_and(|s| s.closed)
            {
                self.streams.remove(&evicted);
            }
        }
        Ok(())
    }

    fn cancel_stream(&mut self, stream_id: u32) -> Result<(), RemoteIngressError> {
        self.close_stream(stream_id, None)?;
        if let Some(state) = self.streams.get_mut(&stream_id) {
            state.request_ended = true;
            state.cancelled_by_client = true;
        }
        Ok(())
    }

    fn end_stream_request(&mut self, stream_id: u32) -> Result<(), RemoteIngressError> {
        let Some(state) = self.streams.get_mut(&stream_id) else {
            return Err(RemoteIngressError::InvalidFrame(
                "stream_not_open".to_owned(),
            ));
        };
        match state.kind {
            StreamKind::Ws => self.close_stream(stream_id, Some(StreamKind::Ws)),
            StreamKind::Http | StreamKind::Sse => {
                if state.request_ended
                    || state.cancelled_by_client
                    || (state.closed && state.allows_body)
                {
                    return Err(RemoteIngressError::InvalidFrame(
                        "invalid_stream_state".to_owned(),
                    ));
                }
                state.request_ended = true;
                Ok(())
            }
        }
    }
}

pub const WORKER_HEARTBEAT_TIMEOUT_MS: u64 =
    af_protocol::hybrid_worker::HYBRID_DEFAULT_LEASE_TTL_MS;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredWorkerCapability {
    pub node_id: String,
    pub role: af_protocol::hybrid_worker::WorkerNodeRole,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub host_key_epoch: u64,
    pub capabilities: Vec<af_protocol::hybrid_worker::WorkerCapabilityTag>,
    pub allowed_executors: Vec<af_protocol::hybrid_worker::FixedMacExecutor>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub last_heartbeat_ms: u64,
    pub online: bool,
}

impl RegisteredWorkerCapability {
    pub fn is_online(&self, now_ms: u64) -> bool {
        self.online
            && now_ms >= self.issued_at_ms
            && now_ms < self.expires_at_ms
            && now_ms.saturating_sub(self.last_heartbeat_ms) <= WORKER_HEARTBEAT_TIMEOUT_MS
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RegisteredCloudCapability {
    pub node_id: String,
    pub role: af_protocol::hybrid_worker::WorkerNodeRole,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub host_key_epoch: u64,
    pub capabilities: Vec<af_protocol::hybrid_worker::WorkerCapabilityTag>,
    pub allowed_executors: Vec<af_protocol::hybrid_worker::FixedCloudExecutor>,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub last_heartbeat_ms: u64,
    pub online: bool,
}

impl RegisteredCloudCapability {
    pub fn is_online(&self, now_ms: u64) -> bool {
        self.online
            && now_ms >= self.issued_at_ms
            && now_ms < self.expires_at_ms
            && now_ms.saturating_sub(self.last_heartbeat_ms) <= WORKER_HEARTBEAT_TIMEOUT_MS
    }
}

pub struct EncryptedRemoteSessionHub {
    config: EncryptedRemoteConfig,
    registry: DeviceApprovalRegistry,
    allowlist: DeviceAllowlist,
    ticket_issuer: ResumptionTicketIssuer,
    sessions: BTreeMap<String, ActiveSessionEntry>,
    device_coordinators: BTreeMap<String, HandoverCoordinator>,
    device_permission_epochs: BTreeMap<String, u64>,
    issued_ticket_ids_by_device: BTreeMap<String, Vec<([u8; REMOTE_TICKET_ID_LEN], u64)>>,
    revoked_ticket_ids: BTreeMap<[u8; REMOTE_TICKET_ID_LEN], u64>,
    revoked_ticket_hashes: BTreeMap<String, u64>,
    worker_capabilities: BTreeMap<String, RegisteredWorkerCapability>,
    cloud_capabilities: BTreeMap<String, RegisteredCloudCapability>,
    session_change_tx: watch::Sender<u64>,
}

impl EncryptedRemoteSessionHub {
    pub fn new(
        config: EncryptedRemoteConfig,
        registry: DeviceApprovalRegistry,
        ticket_issuer: ResumptionTicketIssuer,
    ) -> Self {
        let (session_change_tx, _) = watch::channel(0u64);
        Self {
            config,
            registry,
            allowlist: DeviceAllowlist::new(),
            ticket_issuer,
            sessions: BTreeMap::new(),
            device_coordinators: BTreeMap::new(),
            device_permission_epochs: BTreeMap::new(),
            issued_ticket_ids_by_device: BTreeMap::new(),
            revoked_ticket_ids: BTreeMap::new(),
            revoked_ticket_hashes: BTreeMap::new(),
            worker_capabilities: BTreeMap::new(),
            cloud_capabilities: BTreeMap::new(),
            session_change_tx,
        }
    }

    pub fn subscribe_session_changes(&self) -> watch::Receiver<u64> {
        self.session_change_tx.subscribe()
    }

    fn notify_session_change(&self) {
        let next = self.session_change_tx.borrow().wrapping_add(1);
        let _ = self.session_change_tx.send(next);
    }

    fn prune_expired_tickets(&mut self, now_ms: u64) {
        self.revoked_ticket_ids.retain(|_, exp| *exp > now_ms);
        self.revoked_ticket_hashes.retain(|_, exp| *exp > now_ms);
        for issued in self.issued_ticket_ids_by_device.values_mut() {
            issued.retain(|(_, exp)| *exp > now_ms);
        }
        self.issued_ticket_ids_by_device
            .retain(|_, issued| !issued.is_empty());
    }

    fn device_permission_epoch(&self, device_id: &str) -> u64 {
        self.device_permission_epochs
            .get(device_id)
            .copied()
            .unwrap_or(1)
    }

    pub fn disabled(host_id: &str, host_key_epoch: u64) -> Result<Self, RemoteIngressError> {
        let registry = DeviceApprovalRegistry::new(host_id.to_owned(), host_key_epoch)?;
        let ticket_key = ResumptionTicketKey::generate()?;
        let issuer = ResumptionTicketIssuer::new(
            host_id.to_owned(),
            ticket_key,
            af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
        )?;
        Ok(Self::new(
            EncryptedRemoteConfig::disabled(host_id, host_key_epoch),
            registry,
            issuer,
        ))
    }

    pub const fn config(&self) -> &EncryptedRemoteConfig {
        &self.config
    }

    pub const fn is_enabled(&self) -> bool {
        self.config.enabled
    }

    pub const fn registry(&self) -> &DeviceApprovalRegistry {
        &self.registry
    }

    pub fn active_session_count(&self) -> usize {
        self.sessions.values().filter(|entry| !entry.closed).count()
    }

    pub fn active_generation(&self, device_id: &str) -> Option<u64> {
        self.device_coordinators
            .get(device_id)
            .map(HandoverCoordinator::active_generation)
    }

    pub fn device_cursor(&self, device_id: &str) -> af_remote_secure::CursorState {
        self.device_coordinators.get(device_id).map_or(
            af_remote_secure::CursorState {
                client_seq: 0,
                server_seq: 0,
            },
            HandoverCoordinator::cursor,
        )
    }

    pub fn record_server_frame_sent(&mut self, session: &VerifiedRemoteSession) {
        if let Some(coord) = self.device_coordinators.get_mut(session.device_id())
            && coord.is_write_allowed(session.connection_generation())
        {
            let next = coord.cursor().server_seq.saturating_add(1);
            let _ = coord.advance_server_seq(session.connection_generation(), next);
        }
    }

    pub fn seed_device_cursor_floor(
        &mut self,
        session: &VerifiedRemoteSession,
        client_seq: u64,
        server_seq: u64,
    ) {
        if let Some(coord) = self.device_coordinators.get_mut(session.device_id())
            && coord.is_write_allowed(session.connection_generation())
        {
            if client_seq > coord.cursor().client_seq {
                let _ = coord.advance_client_seq(session.connection_generation(), client_seq);
            }
            if server_seq > coord.cursor().server_seq {
                let _ = coord.advance_server_seq(session.connection_generation(), server_seq);
            }
        }
    }

    pub fn next_expected_generation(&self, device_id: &str) -> u64 {
        self.allocate_next_generation(device_id)
    }

    pub fn seed_approved_device(
        &mut self,
        record: af_protocol::ApprovedDeviceRecord,
    ) -> Result<(), RemoteIngressError> {
        self.seed_approved_device_with_permission_epoch(record, 1)
    }

    pub fn seed_approved_device_with_permission_epoch(
        &mut self,
        record: af_protocol::ApprovedDeviceRecord,
        permission_epoch: u64,
    ) -> Result<(), RemoteIngressError> {
        if permission_epoch < 1 {
            return Err(RemoteIngressError::InvalidFrame(
                "invalid_permission_epoch".to_owned(),
            ));
        }
        let role = role_from_permission_scope(&record.permission_scope)
            .ok_or(RemoteIngressError::InvalidScope)?;
        let identity_public_key =
            IdentityPublicKey::from_bytes(record.device_identity_pubkey.as_bytes())?;
        let paired = PairedDeviceRecord {
            device_id: record.device_id.clone(),
            device_key_epoch: record.device_key_epoch,
            permission_epoch,
            identity_public_key,
            noise_static_public_key: *record.device_noise_pubkey.as_bytes(),
            role,
            allowed_project_ids: record.allowed_project_ids.clone(),
            revoked: record.revoked_at_ms.is_some(),
        };
        let device_id = record.device_id.clone();
        self.registry.seed_approved_device(record)?;
        self.allowlist.register(paired)?;
        self.device_permission_epochs
            .insert(device_id, permission_epoch);
        Ok(())
    }

    pub fn hydrate_from_durable_store(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        now_ms: u64,
    ) -> Result<usize, RemoteIngressError> {
        let Some(host_state) = db
            .get_remote_host_identity(&self.config.host_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?
        else {
            return Ok(0);
        };
        if host_state.host_key_epoch != self.config.host_key_epoch {
            return Err(RemoteIngressError::HandshakeFailed(
                "host_key_epoch_mismatch".to_owned(),
            ));
        }
        self.registry
            .set_host_key_epoch(host_state.host_key_epoch)?;
        let mut next_registry =
            DeviceApprovalRegistry::new(self.config.host_id.clone(), host_state.host_key_epoch)?;
        let mut next_allowlist = DeviceAllowlist::new();
        let mut next_permission_epochs = BTreeMap::new();
        let devices = db
            .list_remote_device_permissions(&self.config.host_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        let mut hydrated = 0usize;
        let mut active_devices: BTreeMap<String, (u64, u64)> = BTreeMap::new();
        for row in devices {
            if row.revoked_at_ms.is_none() {
                active_devices.insert(
                    row.device_id.clone(),
                    (row.device_key_epoch, row.permission_epoch),
                );
            }
            let record = row
                .to_approved_device_record()
                .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
            let role = role_from_permission_scope(&record.permission_scope)
                .ok_or(RemoteIngressError::InvalidScope)?;
            let identity_public_key =
                IdentityPublicKey::from_bytes(record.device_identity_pubkey.as_bytes())?;
            let paired = PairedDeviceRecord {
                device_id: record.device_id.clone(),
                device_key_epoch: record.device_key_epoch,
                permission_epoch: row.permission_epoch,
                identity_public_key,
                noise_static_public_key: *record.device_noise_pubkey.as_bytes(),
                role,
                allowed_project_ids: record.allowed_project_ids.clone(),
                revoked: record.revoked_at_ms.is_some(),
            };
            let device_id = record.device_id.clone();
            next_registry.seed_approved_device(record)?;
            next_allowlist.register(paired)?;
            next_permission_epochs.insert(device_id, row.permission_epoch);
            hydrated = hydrated.saturating_add(1);
        }
        let blocked_hashes = db
            .list_revoked_remote_resumption_ticket_hashes(&self.config.host_id, now_ms)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        self.registry = next_registry;
        self.allowlist = next_allowlist;
        self.device_permission_epochs = next_permission_epochs;
        self.worker_capabilities.retain(|node_id, cap| {
            cap.host_key_epoch == host_state.host_key_epoch
                && active_devices
                    .get(node_id)
                    .is_some_and(|&(dev_ep, perm_ep)| {
                        cap.device_key_epoch == dev_ep && cap.permission_epoch == perm_ep
                    })
        });
        self.cloud_capabilities.retain(|node_id, cap| {
            cap.host_key_epoch == host_state.host_key_epoch
                && active_devices
                    .get(node_id)
                    .is_some_and(|&(dev_ep, perm_ep)| {
                        cap.device_key_epoch == dev_ep && cap.permission_epoch == perm_ep
                    })
        });
        for (hash, exp) in blocked_hashes {
            self.revoked_ticket_hashes.insert(hash, exp);
        }
        self.prune_expired_tickets(now_ms);
        Ok(hydrated)
    }

    pub fn begin_handshake(
        &self,
        host_mode: HostMode,
        host_noise_key: &NoiseStaticKeypair,
        msg1: &[u8],
        session_id: [u8; REMOTE_SESSION_ID_LEN],
        connection_id: String,
        now_secs: u64,
        rekey_policy: RekeyPolicy,
    ) -> Result<PendingRemoteHandshake, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_relay_registration(host_mode)?;
        validate_remote_identifier(&connection_id, "connectionId")
            .map_err(|_| RemoteIngressError::InvalidFrame("invalid_connection_id".to_owned()))?;
        if self.sessions.contains_key(&connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        if self.active_session_count() >= self.config.max_active_connections {
            return Err(RemoteIngressError::ConnectionLimitReached);
        }
        let responder = NoiseResponder::new(
            host_noise_key,
            self.config.host_id.clone(),
            self.config.host_key_epoch,
        )?;
        let (verified_responder, peer) = responder.read_msg1(msg1, &self.allowlist)?;
        let (msg2, transport, handshake_hash) =
            verified_responder.write_msg2(session_id, 1, now_secs, rekey_policy)?;
        Ok(PendingRemoteHandshake {
            msg2,
            transport,
            peer,
            handshake_hash,
            host_key_epoch: self.config.host_key_epoch,
            connection_id,
        })
    }

    pub fn finish_encrypted_auth_or_resume_frame(
        &mut self,
        durable_db: Option<&af_desk_db::migrate::DeskDb>,
        host_mode: HostMode,
        mut pending: PendingRemoteHandshake,
        encrypted_frame: &[u8],
        challenge: &[u8; REMOTE_CHALLENGE_LEN],
        activate_immediately: bool,
        now_ms: u64,
    ) -> Result<CompletedHandshake, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_relay_registration(host_mode)?;
        if self.active_session_count() >= self.config.max_active_connections {
            return Err(RemoteIngressError::ConnectionLimitReached);
        }
        if self.sessions.contains_key(&pending.connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        let frame = pending
            .transport
            .decrypt_control_frame(encrypted_frame)
            .map_err(RemoteIngressError::from)?;
        match frame.header.kind {
            RemoteFrameKind::Auth => {
                let auth_payload =
                    RemoteAuthPayload::decode_and_validate(&frame.payload).map_err(|err| {
                        pending.transport.close();
                        RemoteIngressError::InvalidFrame(err.to_string())
                    })?;
                let (handle, session, cancellation) = self.finish_auth_handshake(
                    host_mode,
                    pending,
                    &auth_payload,
                    challenge,
                    now_ms,
                )?;
                let server_seq = self.device_cursor(session.device_id()).server_seq;
                Ok(CompletedHandshake::Auth {
                    handle,
                    session,
                    server_seq,
                    cancellation,
                })
            }
            RemoteFrameKind::Resume => {
                let resume_payload = af_protocol::RemoteResumePayload::decode_and_validate(
                    &frame.payload,
                )
                .map_err(|err| {
                    pending.transport.close();
                    RemoteIngressError::InvalidFrame(err.to_string())
                })?;
                let outcome = self.finish_resume_payload_inner(
                    durable_db,
                    host_mode,
                    pending,
                    resume_payload,
                    activate_immediately,
                    now_ms,
                )?;
                Ok(CompletedHandshake::Resume {
                    handle: outcome.handle,
                    session: outcome.session,
                    acked_client_seq: outcome.acked_client_seq,
                    server_seq: outcome.server_seq,
                    resync_required: outcome.resync_required,
                    previous_generation: outcome.previous_generation,
                    ticket: outcome.ticket,
                    cancellation: outcome.cancellation,
                })
            }
            _ => {
                pending.transport.close();
                Err(RemoteIngressError::HandshakeFailed(
                    "expected_auth_or_resume_frame".to_owned(),
                ))
            }
        }
    }

    pub fn finish_encrypted_auth_frame(
        &mut self,
        host_mode: HostMode,
        mut pending: PendingRemoteHandshake,
        encrypted_frame: &[u8],
        challenge: &[u8; REMOTE_CHALLENGE_LEN],
        now_ms: u64,
    ) -> Result<
        (
            RemoteChannelHandle,
            VerifiedRemoteSession,
            ChannelCancellation,
        ),
        RemoteIngressError,
    > {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_relay_registration(host_mode)?;
        if self.active_session_count() >= self.config.max_active_connections {
            return Err(RemoteIngressError::ConnectionLimitReached);
        }
        if self.sessions.contains_key(&pending.connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        let frame = pending
            .transport
            .decrypt_control_frame(encrypted_frame)
            .map_err(RemoteIngressError::from)?;
        if frame.header.kind != RemoteFrameKind::Auth {
            pending.transport.close();
            return Err(RemoteIngressError::HandshakeFailed(
                "expected_auth_frame".to_owned(),
            ));
        }
        let auth_payload =
            RemoteAuthPayload::decode_and_validate(&frame.payload).map_err(|err| {
                pending.transport.close();
                RemoteIngressError::InvalidFrame(err.to_string())
            })?;
        self.finish_auth_handshake(host_mode, pending, &auth_payload, challenge, now_ms)
    }

    pub fn finish_auth_handshake(
        &mut self,
        host_mode: HostMode,
        pending: PendingRemoteHandshake,
        auth_payload: &RemoteAuthPayload,
        challenge: &[u8; REMOTE_CHALLENGE_LEN],
        now_ms: u64,
    ) -> Result<
        (
            RemoteChannelHandle,
            VerifiedRemoteSession,
            ChannelCancellation,
        ),
        RemoteIngressError,
    > {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_relay_registration(host_mode)?;
        if self.active_session_count() >= self.config.max_active_connections {
            return Err(RemoteIngressError::ConnectionLimitReached);
        }
        if self.sessions.contains_key(&pending.connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        let record = self
            .registry
            .verify_device_binding(
                &pending.peer.device.device_id,
                pending.peer.device.device_key_epoch,
                &pending.peer.device.identity_public_key,
                &pending.peer.noise_static_public_key,
                now_ms,
            )?
            .clone();
        let role = role_from_permission_scope(&record.permission_scope)
            .ok_or(RemoteIngressError::InvalidScope)?;
        let next_generation = self.allocate_next_generation(&record.device_id);
        let session_generation = auth_payload.session_generation;
        if session_generation != next_generation {
            return Err(RemoteIngressError::StaleConnectionGeneration {
                active: self
                    .device_coordinators
                    .get(&record.device_id)
                    .map_or(0, HandoverCoordinator::active_generation),
                presented: session_generation,
            });
        }
        let secure_transport = pending.transport.complete_auth(
            auth_payload,
            &AuthExpectation {
                host_id: &self.config.host_id,
                host_key_epoch: pending.host_key_epoch,
                connection_id: &pending.connection_id,
                session_generation,
                challenge,
                peer_device: &pending.peer.device,
                now_ms,
            },
        )?;
        let session = VerifiedRemoteSession::from_verified_handshake(VerifiedHandshakeParams {
            device_id: record.device_id.clone(),
            device_key_epoch: record.device_key_epoch,
            permission_epoch: self.device_permission_epoch(&record.device_id),
            host_key_epoch: pending.host_key_epoch,
            connection_id: pending.connection_id.clone(),
            connection_generation: session_generation,
            permission_scope: record.permission_scope,
            project_scope_restricted: record.project_scope_restricted,
            allowed_project_ids: record.allowed_project_ids,
            noise_handshake_hash: pending.handshake_hash,
            role,
        });
        let handle = RemoteChannelHandle::new(secure_transport);
        let cancel = self.register_session(session.clone(), handle.clone())?;
        if let Err(err) = self.activate_device_generation(&record.device_id, session_generation) {
            self.sessions.remove(session.connection_id());
            handle.close();
            return Err(err);
        }
        Ok((handle, session, cancel))
    }

    pub fn finish_resume_handshake(
        &mut self,
        host_mode: HostMode,
        pending: PendingRemoteHandshake,
        ciphertext: &[u8],
        activate_immediately: bool,
        now_ms: u64,
    ) -> Result<
        (
            RemoteChannelHandle,
            VerifiedRemoteSession,
            VerifiedResumptionTicket,
            ChannelCancellation,
        ),
        RemoteIngressError,
    > {
        self.finish_resume_handshake_inner(
            None,
            host_mode,
            pending,
            ciphertext,
            activate_immediately,
            now_ms,
        )
    }

    pub fn finish_resume_handshake_durable(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        host_mode: HostMode,
        pending: PendingRemoteHandshake,
        ciphertext: &[u8],
        activate_immediately: bool,
        now_ms: u64,
    ) -> Result<
        (
            RemoteChannelHandle,
            VerifiedRemoteSession,
            VerifiedResumptionTicket,
            ChannelCancellation,
        ),
        RemoteIngressError,
    > {
        self.finish_resume_handshake_inner(
            Some(db),
            host_mode,
            pending,
            ciphertext,
            activate_immediately,
            now_ms,
        )
    }

    fn finish_resume_handshake_inner(
        &mut self,
        durable_db: Option<&af_desk_db::migrate::DeskDb>,
        host_mode: HostMode,
        mut pending: PendingRemoteHandshake,
        ciphertext: &[u8],
        activate_immediately: bool,
        now_ms: u64,
    ) -> Result<
        (
            RemoteChannelHandle,
            VerifiedRemoteSession,
            VerifiedResumptionTicket,
            ChannelCancellation,
        ),
        RemoteIngressError,
    > {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_relay_registration(host_mode)?;
        self.prune_expired_tickets(now_ms);
        if self.active_session_count() >= self.config.max_active_connections {
            return Err(RemoteIngressError::ConnectionLimitReached);
        }
        if self.sessions.contains_key(&pending.connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        let frame = pending
            .transport
            .decrypt_control_frame(ciphertext)
            .map_err(RemoteIngressError::from)?;
        if frame.header.kind != RemoteFrameKind::Resume {
            pending.transport.close();
            return Err(RemoteIngressError::from(
                af_remote_secure::SecureError::FrameTypeMismatch,
            ));
        }
        let resume_payload = af_protocol::RemoteResumePayload::decode_and_validate(&frame.payload)
            .map_err(|err| {
                pending.transport.close();
                RemoteIngressError::from(af_remote_secure::SecureError::Wire(err))
            })?;
        let outcome = self.finish_resume_payload_inner(
            durable_db,
            host_mode,
            pending,
            resume_payload,
            activate_immediately,
            now_ms,
        )?;
        Ok((
            outcome.handle,
            outcome.session,
            outcome.ticket,
            outcome.cancellation,
        ))
    }

    fn finish_resume_payload_inner(
        &mut self,
        durable_db: Option<&af_desk_db::migrate::DeskDb>,
        host_mode: HostMode,
        pending: PendingRemoteHandshake,
        resume_payload: af_protocol::RemoteResumePayload,
        activate_immediately: bool,
        now_ms: u64,
    ) -> Result<ResumeCompletionOutcome, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_relay_registration(host_mode)?;
        self.prune_expired_tickets(now_ms);
        if self.active_session_count() >= self.config.max_active_connections {
            return Err(RemoteIngressError::ConnectionLimitReached);
        }
        if self.sessions.contains_key(&pending.connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        let record = self
            .registry
            .verify_resume_allowed(
                &pending.peer.device.device_id,
                pending.peer.device.device_key_epoch,
                now_ms,
            )?
            .clone();
        let role = role_from_permission_scope(&record.permission_scope)
            .ok_or(RemoteIngressError::InvalidScope)?;
        let claimed_client_seq = resume_payload.last_client_seq;
        let claimed_server_seq = resume_payload.last_server_seq;
        let (secure_transport, _resume_payload, ticket) =
            pending.transport.complete_resume_payload(
                resume_payload,
                &self.config.host_id,
                pending.host_key_epoch,
                &pending.peer.device,
                &mut self.ticket_issuer,
                now_ms,
            )?;
        let (acked_client_seq, server_seq, resync_required, previous_generation) =
            if let Some(coord) = self.device_coordinators.get_mut(&record.device_id) {
                let resync_required =
                    coord.apply_resumed_cursor(&ticket, claimed_client_seq, claimed_server_seq)?;
                let cursor = coord.cursor();
                (
                    cursor.client_seq,
                    cursor.server_seq,
                    resync_required,
                    Some(coord.active_generation()),
                )
            } else {
                if claimed_client_seq < ticket.client_seq || claimed_server_seq < ticket.server_seq
                {
                    return Err(RemoteIngressError::from(
                        af_remote_secure::SecureError::SequenceOutOfWindow,
                    ));
                }
                (ticket.client_seq, ticket.server_seq, true, None)
            };
        let ticket_hash = af_desk_db::remote_trust::ticket_id_sha256_hex(&ticket.ticket_id);
        if self.revoked_ticket_ids.contains_key(&ticket.ticket_id)
            || self.revoked_ticket_hashes.contains_key(&ticket_hash)
        {
            return Err(RemoteIngressError::DeviceRevoked);
        }
        if let Some(db) = durable_db {
            db.consume_remote_resumption_ticket(
                af_desk_db::remote_trust::ConsumeRemoteResumptionTicketInput {
                    host_id: &self.config.host_id,
                    ticket_id: &ticket.ticket_id,
                    host_key_epoch: pending.host_key_epoch,
                    device_id: &record.device_id,
                    device_key_epoch: record.device_key_epoch,
                    permission_epoch: ticket.permission_epoch,
                    role,
                    now_ms,
                },
            )
            .map_err(|err| match err {
                af_desk_db::DbError::Forbidden {
                    code: "device_revoked" | "ticket_revoked",
                    ..
                }
                | af_desk_db::DbError::Conflict {
                    code: "ticket_replayed",
                    ..
                } => RemoteIngressError::DeviceRevoked,
                af_desk_db::DbError::NotFound {
                    code: "device_not_found",
                    ..
                } => RemoteIngressError::DeviceNotFound,
                af_desk_db::DbError::Forbidden { code, .. }
                | af_desk_db::DbError::Gone { code, .. }
                | af_desk_db::DbError::NotFound { code, .. } => {
                    RemoteIngressError::HandshakeFailed(code.to_owned())
                }
                other => RemoteIngressError::HandshakeFailed(other.to_string()),
            })?;
        }
        let candidate_generation = self.allocate_next_generation(&record.device_id);
        let session = VerifiedRemoteSession::from_verified_handshake(VerifiedHandshakeParams {
            device_id: record.device_id.clone(),
            device_key_epoch: record.device_key_epoch,
            permission_epoch: ticket.permission_epoch,
            host_key_epoch: pending.host_key_epoch,
            connection_id: pending.connection_id,
            connection_generation: candidate_generation,
            permission_scope: record.permission_scope,
            project_scope_restricted: record.project_scope_restricted,
            allowed_project_ids: record.allowed_project_ids,
            noise_handshake_hash: pending.handshake_hash,
            role,
        });
        let handle = RemoteChannelHandle::new(secure_transport);
        let cancel = self.register_session(session.clone(), handle.clone())?;
        if activate_immediately {
            if let Err(err) =
                self.activate_device_generation(&record.device_id, candidate_generation)
            {
                self.sessions.remove(session.connection_id());
                handle.close();
                return Err(err);
            }
            self.seed_device_cursor_floor(&session, acked_client_seq, server_seq);
        }
        self.revoked_ticket_hashes
            .insert(ticket_hash, ticket.expires_at_ms);
        if let Some(issued) = self.issued_ticket_ids_by_device.get_mut(&record.device_id) {
            issued.retain(|(id, _)| id != &ticket.ticket_id);
        }
        Ok(ResumeCompletionOutcome {
            handle,
            session,
            acked_client_seq,
            server_seq,
            resync_required,
            previous_generation,
            ticket,
            cancellation: cancel,
        })
    }

    fn cancel_superseded_device_subscriptions(&mut self, device_id: &str, active_generation: u64) {
        for entry in self.sessions.values_mut() {
            if entry.session.device_id() == device_id
                && entry.session.connection_generation() != active_generation
            {
                let _ = entry.active_tx.send(false);
                entry.prune_closed_channels();
                for ch in entry.channels.drain(..) {
                    ch.cancel();
                }
            }
        }
    }

    fn activate_device_generation(
        &mut self,
        device_id: &str,
        candidate_generation: u64,
    ) -> Result<u64, RemoteIngressError> {
        let active = if let Some(coord) = self.device_coordinators.get_mut(device_id) {
            let active = coord.active_generation();
            coord
                .activate_candidate(active, candidate_generation)
                .map_err(|_| RemoteIngressError::StaleConnectionGeneration {
                    active,
                    presented: candidate_generation,
                })?
        } else {
            self.device_coordinators.insert(
                device_id.to_owned(),
                HandoverCoordinator::new(candidate_generation),
            );
            candidate_generation
        };
        self.cancel_superseded_device_subscriptions(device_id, active);
        Ok(active)
    }

    fn allocate_next_generation(&self, device_id: &str) -> u64 {
        let coord_gen = self
            .device_coordinators
            .get(device_id)
            .map_or(0, HandoverCoordinator::active_generation);
        let max_session_gen = self
            .sessions
            .values()
            .filter(|entry| entry.session.device_id() == device_id)
            .map(|entry| entry.session.connection_generation())
            .max()
            .unwrap_or(0);
        coord_gen.max(max_session_gen).saturating_add(1)
    }

    fn register_session(
        &mut self,
        session: VerifiedRemoteSession,
        transport: RemoteChannelHandle,
    ) -> Result<ChannelCancellation, RemoteIngressError> {
        let connection_id = session.connection_id().to_owned();
        if self.sessions.contains_key(&connection_id) {
            return Err(RemoteIngressError::InvalidFrame(
                "duplicate_connection_id".to_owned(),
            ));
        }
        let (e2ee_tx, rx) = watch::channel(false);
        let (active_tx, _active_rx) = watch::channel(true);
        self.sessions.insert(
            connection_id.clone(),
            ActiveSessionEntry {
                session,
                transport,
                e2ee_tx,
                active_tx,
                channels: Vec::new(),
                streams: BTreeMap::new(),
                closed_stream_order: VecDeque::new(),
                seq_tracker: SequenceTracker::new(),
                closed: false,
            },
        );
        Ok(ChannelCancellation {
            kind: ChannelKind::E2ee,
            channel_id: connection_id,
            rx,
        })
    }

    pub fn register_session_subscription(
        &mut self,
        session: &VerifiedRemoteSession,
        kind: ChannelKind,
        channel_id: String,
        now_ms: u64,
    ) -> Result<crate::auth::SessionSubscription, RemoteIngressError> {
        self.verify_session_trust(session, now_ms)?;
        self.check_write_generation(session)?;
        let record_expires = self
            .registry
            .get(session.device_id())
            .and_then(|rec| rec.expires_at_ms);
        let expires_at = match record_expires {
            Some(exp_ms) if exp_ms <= now_ms => return Err(RemoteIngressError::DeviceRevoked),
            Some(exp_ms) => Instant::now() + Duration::from_millis(exp_ms - now_ms),
            None => Instant::now() + Duration::from_secs(365 * 24 * 60 * 60),
        };
        let entry = self
            .sessions
            .get_mut(session.connection_id())
            .ok_or(RemoteIngressError::SessionClosed)?;
        if entry.closed || entry.transport.is_closed() || entry.session != *session {
            return Err(RemoteIngressError::SessionClosed);
        }
        if !*entry.active_tx.borrow() {
            return Err(RemoteIngressError::StaleConnectionGeneration {
                active: 0,
                presented: session.connection_generation(),
            });
        }
        entry.prune_closed_channels();
        if entry.channels.len() >= MAX_CHANNELS_PER_SESSION {
            return Err(RemoteIngressError::InvalidFrame(
                "channel_limit_reached".to_owned(),
            ));
        }
        let (tx, rx) = watch::channel(true);
        entry.channels.push(ActiveChannelEntry {
            kind,
            tx,
            cancel_value: false,
        });
        let _ = channel_id;
        Ok(crate::auth::SessionSubscription::new(rx, expires_at))
    }

    pub fn register_channel(
        &mut self,
        connection_id: &str,
        kind: ChannelKind,
        channel_id: String,
    ) -> Result<ChannelCancellation, RemoteIngressError> {
        let entry = self
            .sessions
            .get(connection_id)
            .ok_or(RemoteIngressError::SessionClosed)?;
        if entry.closed || entry.transport.is_closed() {
            return Err(RemoteIngressError::SessionClosed);
        }
        let device_id = entry.session.device_id().to_owned();
        let presented = entry.session.connection_generation();
        if let Some(coord) = self.device_coordinators.get(&device_id) {
            let active = coord.active_generation();
            if presented != active {
                return Err(RemoteIngressError::StaleConnectionGeneration { active, presented });
            }
        }
        let entry = self
            .sessions
            .get_mut(connection_id)
            .ok_or(RemoteIngressError::SessionClosed)?;
        entry.prune_closed_channels();
        if entry.channels.len() >= MAX_CHANNELS_PER_SESSION {
            return Err(RemoteIngressError::InvalidFrame(
                "channel_limit_reached".to_owned(),
            ));
        }
        let (tx, rx) = watch::channel(false);
        entry.channels.push(ActiveChannelEntry {
            kind,
            tx,
            cancel_value: true,
        });
        Ok(ChannelCancellation {
            kind,
            channel_id,
            rx,
        })
    }

    pub fn activate_candidate_generation(
        &mut self,
        session: &VerifiedRemoteSession,
        previous_generation: u64,
        now_ms: u64,
    ) -> Result<u64, RemoteIngressError> {
        self.verify_session_trust(session, now_ms)?;
        let candidate_generation = session.connection_generation();
        if candidate_generation <= previous_generation {
            let active = self
                .device_coordinators
                .get(session.device_id())
                .map_or(previous_generation, HandoverCoordinator::active_generation);
            return Err(RemoteIngressError::StaleConnectionGeneration {
                active,
                presented: candidate_generation,
            });
        }
        let coord = self
            .device_coordinators
            .entry(session.device_id().to_owned())
            .or_insert_with(|| HandoverCoordinator::new(previous_generation));
        let active = coord
            .activate_candidate(previous_generation, candidate_generation)
            .map_err(|_| RemoteIngressError::StaleConnectionGeneration {
                active: coord.active_generation(),
                presented: candidate_generation,
            })?;
        self.cancel_superseded_device_subscriptions(session.device_id(), active);
        Ok(active)
    }

    pub fn issue_resume_ticket(
        &mut self,
        session: &VerifiedRemoteSession,
        client_seq: u64,
        server_seq: u64,
        now_ms: u64,
    ) -> Result<RemoteResumptionTicketEnvelope, RemoteIngressError> {
        self.prune_expired_tickets(now_ms);
        self.verify_session_trust(session, now_ms)?;
        let permission_epoch = self.device_permission_epoch(session.device_id());
        if let Some(coord) = self.device_coordinators.get_mut(session.device_id())
            && coord.is_write_allowed(session.connection_generation())
        {
            if client_seq > coord.cursor().client_seq {
                let _ = coord.advance_client_seq(session.connection_generation(), client_seq);
            }
            if server_seq > coord.cursor().server_seq {
                let _ = coord.advance_server_seq(session.connection_generation(), server_seq);
            }
        }
        let ticket = self.ticket_issuer.issue_ticket(TicketIssueRequest {
            device_id: session.device_id(),
            host_key_epoch: session.host_key_epoch(),
            device_key_epoch: session.device_key_epoch(),
            permission_epoch,
            role: session.role(),
            client_seq,
            server_seq,
            now_ms,
        })?;
        self.issued_ticket_ids_by_device
            .entry(session.device_id().to_owned())
            .or_default()
            .push((*ticket.ticket_id.as_bytes(), ticket.expires_at_ms));
        Ok(ticket)
    }

    pub fn issue_resume_ticket_durable(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        session: &VerifiedRemoteSession,
        client_seq: u64,
        server_seq: u64,
        now_ms: u64,
    ) -> Result<RemoteResumptionTicketEnvelope, RemoteIngressError> {
        let ticket = self.issue_resume_ticket(session, client_seq, server_seq, now_ms)?;
        db.record_remote_resumption_ticket_issued(
            af_desk_db::remote_trust::RecordRemoteResumptionTicketInput {
                host_id: &self.config.host_id,
                ticket_id: ticket.ticket_id.as_bytes(),
                host_key_epoch: ticket.host_key_epoch,
                device_id: &ticket.device_id,
                device_key_epoch: ticket.device_key_epoch,
                permission_epoch: ticket.permission_epoch,
                role: ticket.role,
                issued_at_ms: now_ms,
                expires_at_ms: ticket.expires_at_ms,
            },
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        Ok(ticket)
    }

    pub fn verify_session_trust(
        &self,
        session: &VerifiedRemoteSession,
        now_ms: u64,
    ) -> Result<(), RemoteIngressError> {
        let entry = self
            .sessions
            .get(session.connection_id())
            .ok_or(RemoteIngressError::SessionClosed)?;
        if entry.closed || entry.transport.is_closed() || entry.session != *session {
            return Err(RemoteIngressError::SessionClosed);
        }
        if session.host_key_epoch() != self.config.host_key_epoch {
            return Err(RemoteIngressError::HandshakeFailed(
                "host_key_epoch_mismatch".to_owned(),
            ));
        }
        if session.permission_epoch() != self.device_permission_epoch(session.device_id()) {
            return Err(RemoteIngressError::DeviceRevoked);
        }
        self.registry.verify_resume_allowed(
            session.device_id(),
            session.device_key_epoch(),
            now_ms,
        )?;
        Ok(())
    }

    pub fn verify_live_http_session(
        &self,
        session: &VerifiedRemoteSession,
        _method: &Method,
        now_ms: u64,
    ) -> Result<(), RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        self.verify_session_trust(session, now_ms)?;
        self.check_write_generation(session)?;
        Ok(())
    }

    pub fn check_write_generation(
        &self,
        session: &VerifiedRemoteSession,
    ) -> Result<(), RemoteIngressError> {
        let Some(coord) = self.device_coordinators.get(session.device_id()) else {
            return Err(RemoteIngressError::StaleConnectionGeneration {
                active: 0,
                presented: session.connection_generation(),
            });
        };
        let active = coord.active_generation();
        if session.connection_generation() != active {
            return Err(RemoteIngressError::StaleConnectionGeneration {
                active,
                presented: session.connection_generation(),
            });
        }
        Ok(())
    }

    pub fn rollback_open_ws_stream(&mut self, session: &VerifiedRemoteSession, stream_id: u32) {
        if let Some(entry) = self.sessions.get_mut(session.connection_id())
            && entry.session == *session
        {
            if entry
                .streams
                .get(&stream_id)
                .is_some_and(|s| !s.closed && s.kind == StreamKind::Ws)
            {
                entry.streams.remove(&stream_id);
            }
            entry.prune_closed_channels();
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn open_stream_count(&self, session: &VerifiedRemoteSession) -> usize {
        self.sessions
            .get(session.connection_id())
            .map_or(0, ActiveSessionEntry::open_stream_count)
    }

    pub fn close_tunnel_stream(&mut self, connection_id: &str, stream_id: u32) -> bool {
        let Some(entry) = self.sessions.get_mut(connection_id) else {
            return false;
        };
        entry.close_stream(stream_id, None).is_ok()
    }

    #[cfg(feature = "test-support")]
    pub fn narrow_session_projects_for_test(
        &mut self,
        connection_id: &str,
        allowed_project_ids: Vec<String>,
    ) -> VerifiedRemoteSession {
        let entry = self
            .sessions
            .get_mut(connection_id)
            .expect("active session");
        entry.session.project_scope_restricted = true;
        entry.session.allowed_project_ids = allowed_project_ids;
        entry.session.clone()
    }

    pub fn authorize_tunnel_http_open(
        &self,
        session: &VerifiedRemoteSession,
        host_mode: HostMode,
        open: &TunnelHttpOpen,
        now_ms: u64,
    ) -> Result<(Method, String, Option<String>, HeaderMap), RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        let method = Method::from_bytes(open.method.as_bytes())
            .map_err(|_| RemoteIngressError::ForbiddenMethod)?;
        check_host_mode_for_tunnel_request(host_mode, &method)?;
        self.verify_session_trust(session, now_ms)?;
        let sanitized_headers = build_sanitized_headers_from_pairs(&open.headers)?;
        let (path, query) = validate_and_split_target(&method, &open.target)?;
        check_remote_route_policy(&method, &path, session.permission_scope())?;
        enforce_project_scope(session, &path, query.as_deref())?;
        if !matches!(method, Method::GET | Method::HEAD) {
            self.check_write_generation(session)?;
        }
        Ok((method, path, query, sanitized_headers))
    }

    pub fn authorize_tunnel_ws_open(
        &self,
        session: &VerifiedRemoteSession,
        host_mode: HostMode,
        open: &TunnelWsOpen,
        now_ms: u64,
    ) -> Result<(String, Option<String>, HeaderMap, Option<u64>), RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_tunnel_session(host_mode)?;
        self.verify_session_trust(session, now_ms)?;
        let sanitized_headers = build_sanitized_headers_from_pairs(&open.headers)?;
        let (path, query) = validate_and_split_target(&Method::GET, &open.target)?;
        let normalized_path = normalize_remote_path(&path).to_owned();
        if normalized_path != "/ws" {
            let reason = if normalized_path == "/ws/live-surface" {
                "ws_path_not_supported_over_tunnel"
            } else {
                "ws_path_not_allowed"
            };
            return Err(RemoteIngressError::ForbiddenRoute(reason));
        }
        check_remote_route_policy(&Method::GET, &normalized_path, session.permission_scope())?;
        enforce_project_scope(session, &normalized_path, query.as_deref())?;
        let from_seq = parse_ws_from_seq(query.as_deref(), open.from_seq)?;
        Ok((normalized_path, query, sanitized_headers, from_seq))
    }

    pub fn authorize_tunnel_sse_open(
        &self,
        session: &VerifiedRemoteSession,
        host_mode: HostMode,
        open: &TunnelSseOpen,
        now_ms: u64,
    ) -> Result<(String, Option<String>, HeaderMap, SseResumeCursor), RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_tunnel_session(host_mode)?;
        self.verify_session_trust(session, now_ms)?;
        let sanitized_headers = build_sanitized_headers_from_pairs(&open.headers)?;
        let (path, query) = validate_and_split_target(&Method::GET, &open.target)?;
        let normalized_path = normalize_remote_path(&path).to_owned();
        check_remote_route_policy(&Method::GET, &normalized_path, session.permission_scope())?;
        enforce_project_scope(session, &normalized_path, query.as_deref())?;
        let mut header_values = sanitized_headers.get_all("last-event-id").iter();
        let header_cursor = match (header_values.next(), header_values.next()) {
            (None, _) => None,
            (Some(_), Some(_)) => {
                return Err(RemoteIngressError::InvalidCursor(
                    "duplicate_last_event_id_header",
                ));
            }
            (Some(val), None) => {
                let raw = val.to_str().map_err(|_| {
                    RemoteIngressError::InvalidCursor("invalid_last_event_id_header")
                })?;
                Some(parse_sse_last_event_id(&normalized_path, Some(raw))?)
            }
        };
        let field_cursor = open
            .last_event_id
            .as_deref()
            .map(|raw| parse_sse_last_event_id(&normalized_path, Some(raw)))
            .transpose()?;
        let cursor = match (header_cursor, field_cursor) {
            (Some(hc), Some(fc)) if hc != fc => {
                return Err(RemoteIngressError::InvalidCursor("last_event_id_mismatch"));
            }
            (Some(hc), _) => hc,
            (None, Some(fc)) => fc,
            (None, None) => parse_sse_last_event_id(&normalized_path, None)?,
        };
        Ok((normalized_path, query, sanitized_headers, cursor))
    }

    pub fn parse_and_validate_inner_frame(
        &mut self,
        session: &VerifiedRemoteSession,
        host_mode: HostMode,
        frame: &RemoteInnerFrame,
        now_ms: u64,
    ) -> Result<ValidatedTunnelFrame, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        check_host_mode_for_tunnel_session(host_mode)?;
        frame
            .header
            .validate()
            .map_err(|err| RemoteIngressError::InvalidFrame(err.to_string()))?;
        if frame.header.payload_length as usize != frame.payload.len() {
            return Err(RemoteIngressError::InvalidFrame(
                "payload_length_mismatch".to_owned(),
            ));
        }
        self.verify_session_trust(session, now_ms)?;
        let entry = self
            .sessions
            .get_mut(session.connection_id())
            .ok_or(RemoteIngressError::SessionClosed)?;
        entry
            .seq_tracker
            .accept(frame.header.sequence)
            .map_err(|err| RemoteIngressError::InvalidFrame(err.to_string()))?;
        let stream_id = frame.header.stream_id;
        let validated = match frame.header.kind {
            RemoteFrameKind::HttpOpen => {
                entry.ensure_can_open_stream(stream_id)?;
                let open: TunnelHttpOpen = serde_json::from_slice(&frame.payload)
                    .map_err(|err| RemoteIngressError::InvalidFrame(err.to_string()))?;
                let (method, path, query, sanitized_headers) =
                    self.authorize_tunnel_http_open(session, host_mode, &open, now_ms)?;
                let allows_body = !matches!(method, Method::GET | Method::HEAD);
                if let Some(entry) = self.sessions.get_mut(session.connection_id()) {
                    entry.streams.insert(
                        stream_id,
                        StreamState {
                            kind: StreamKind::Http,
                            allows_body,
                            request_ended: false,
                            closed: false,
                            cancelled_by_client: false,
                        },
                    );
                }
                ValidatedTunnelFrame::HttpOpen {
                    stream_id,
                    method,
                    path,
                    query,
                    sanitized_headers,
                }
            }
            RemoteFrameKind::WsOpen => {
                entry.ensure_can_open_stream(stream_id)?;
                let open: TunnelWsOpen = serde_json::from_slice(&frame.payload)
                    .map_err(|err| RemoteIngressError::InvalidFrame(err.to_string()))?;
                let (path, query, sanitized_headers, from_seq) =
                    self.authorize_tunnel_ws_open(session, host_mode, &open, now_ms)?;
                if let Some(entry) = self.sessions.get_mut(session.connection_id()) {
                    entry.streams.insert(
                        stream_id,
                        StreamState {
                            kind: StreamKind::Ws,
                            allows_body: false,
                            request_ended: false,
                            closed: false,
                            cancelled_by_client: false,
                        },
                    );
                }
                ValidatedTunnelFrame::WsOpen {
                    stream_id,
                    path,
                    query,
                    sanitized_headers,
                    from_seq,
                }
            }
            RemoteFrameKind::SseOpen => {
                entry.ensure_can_open_stream(stream_id)?;
                let open: TunnelSseOpen = serde_json::from_slice(&frame.payload)
                    .map_err(|err| RemoteIngressError::InvalidFrame(err.to_string()))?;
                let (path, query, sanitized_headers, cursor) =
                    self.authorize_tunnel_sse_open(session, host_mode, &open, now_ms)?;
                if let Some(entry) = self.sessions.get_mut(session.connection_id()) {
                    entry.streams.insert(
                        stream_id,
                        StreamState {
                            kind: StreamKind::Sse,
                            allows_body: false,
                            request_ended: false,
                            closed: false,
                            cancelled_by_client: false,
                        },
                    );
                }
                ValidatedTunnelFrame::SseOpen {
                    stream_id,
                    path,
                    query,
                    sanitized_headers,
                    cursor,
                }
            }
            RemoteFrameKind::HttpData => {
                let Some(state) = entry.streams.get(&stream_id) else {
                    return Err(RemoteIngressError::InvalidFrame(
                        "stream_not_open".to_owned(),
                    ));
                };
                if state.closed
                    || state.request_ended
                    || state.kind != StreamKind::Http
                    || !state.allows_body
                {
                    return Err(RemoteIngressError::InvalidFrame(
                        "invalid_stream_state".to_owned(),
                    ));
                }
                if host_mode == HostMode::BootHold {
                    return Err(RemoteIngressError::HostBootHold);
                }
                self.check_write_generation(session)?;
                ValidatedTunnelFrame::DataWrite {
                    stream_id,
                    kind: frame.header.kind,
                    len: frame.payload.len(),
                }
            }
            RemoteFrameKind::WsText | RemoteFrameKind::WsBinary => {
                let Some(state) = entry.streams.get(&stream_id) else {
                    return Err(RemoteIngressError::InvalidFrame(
                        "stream_not_open".to_owned(),
                    ));
                };
                if state.closed || state.kind != StreamKind::Ws {
                    return Err(RemoteIngressError::InvalidFrame(
                        "invalid_stream_state".to_owned(),
                    ));
                }
                if host_mode == HostMode::BootHold {
                    return Err(RemoteIngressError::HostBootHold);
                }
                self.check_write_generation(session)?;
                ValidatedTunnelFrame::DataWrite {
                    stream_id,
                    kind: frame.header.kind,
                    len: frame.payload.len(),
                }
            }
            RemoteFrameKind::WsClose => {
                entry.close_stream(stream_id, Some(StreamKind::Ws))?;
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: frame.header.kind,
                }
            }
            RemoteFrameKind::End => {
                entry.end_stream_request(stream_id)?;
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: frame.header.kind,
                }
            }
            RemoteFrameKind::Cancel => {
                entry.cancel_stream(stream_id)?;
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: frame.header.kind,
                }
            }
            RemoteFrameKind::Ping | RemoteFrameKind::GoAway | RemoteFrameKind::Rekey => {
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: frame.header.kind,
                }
            }
            RemoteFrameKind::WindowUpdate => {
                if stream_id != 0 {
                    let Some(state) = entry.streams.get(&stream_id) else {
                        return Err(RemoteIngressError::InvalidFrame(
                            "stream_not_open".to_owned(),
                        ));
                    };
                    if state.closed {
                        return Err(RemoteIngressError::InvalidFrame(
                            "invalid_stream_state".to_owned(),
                        ));
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: frame.header.kind,
                }
            }
            other => return Err(RemoteIngressError::UnsupportedFrameKind(other)),
        };
        if frame.header.kind != RemoteFrameKind::Rekey
            && let Some(coord) = self.device_coordinators.get_mut(session.device_id())
            && coord.is_write_allowed(session.connection_generation())
        {
            let next = coord.cursor().client_seq.saturating_add(1);
            let _ = coord.advance_client_seq(session.connection_generation(), next);
        }
        Ok(validated)
    }

    pub fn revoke_device(
        &mut self,
        device_id: &str,
        revoked_at_ms: u64,
    ) -> Result<DeviceRevocationReport, RemoteIngressError> {
        let invalidation = self.registry.revoke_device(device_id, revoked_at_ms)?;
        let _ = self.allowlist.revoke_device(device_id);
        self.device_coordinators.remove(device_id);
        self.worker_capabilities.remove(device_id);
        self.cloud_capabilities.remove(device_id);
        let mut cancelled_e2ee = 0usize;
        let mut cancelled_ws = 0usize;
        let mut cancelled_sse = 0usize;
        let mut cancelled_live_surface = 0usize;
        let mut closed_transports = 0usize;
        let connection_ids: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, entry)| entry.session.device_id() == device_id)
            .map(|(cid, _)| cid.clone())
            .collect();
        let expected_transports = connection_ids.len();
        for cid in connection_ids {
            if let Some(mut entry) = self.sessions.remove(&cid) {
                entry.closed = true;
                for state in entry.streams.values_mut() {
                    state.closed = true;
                }
                if entry.transport.close() {
                    closed_transports = closed_transports.saturating_add(1);
                }
                let _ = entry.active_tx.send(false);
                let _ = entry.e2ee_tx.send(true);
                cancelled_e2ee = cancelled_e2ee.saturating_add(1);
                entry.prune_closed_channels();
                for ch in entry.channels {
                    ch.cancel();
                    match ch.kind {
                        ChannelKind::E2ee => cancelled_e2ee = cancelled_e2ee.saturating_add(1),
                        ChannelKind::WebSocket => cancelled_ws = cancelled_ws.saturating_add(1),
                        ChannelKind::Sse => cancelled_sse = cancelled_sse.saturating_add(1),
                        ChannelKind::LiveSurface => {
                            cancelled_live_surface = cancelled_live_surface.saturating_add(1);
                        }
                    }
                }
            }
        }
        let invalidated_tickets = self
            .issued_ticket_ids_by_device
            .remove(device_id)
            .map(|ids| {
                let count = ids.len();
                for (id, exp) in ids {
                    if exp > revoked_at_ms {
                        self.revoked_ticket_ids.insert(id, exp);
                        self.revoked_ticket_hashes
                            .insert(af_desk_db::remote_trust::ticket_id_sha256_hex(&id), exp);
                    }
                }
                count
            })
            .unwrap_or(0);
        self.prune_expired_tickets(revoked_at_ms);
        self.notify_session_change();
        let transport_closed = expected_transports > 0 && closed_transports == expected_transports;
        Ok(DeviceRevocationReport {
            invalidation,
            cancelled_e2ee,
            cancelled_ws,
            cancelled_sse,
            cancelled_live_surface,
            invalidated_tickets,
            transport_closed,
        })
    }

    pub fn active_mobile_device_sessions(
        &self,
        now_ms: u64,
    ) -> Vec<crate::http_primitives::VerifiedMobileSession> {
        if !self.config.enabled {
            return Vec::new();
        }
        self.registry
            .records()
            .filter(|rec| {
                rec.revoked_at_ms.is_none()
                    && rec.expires_at_ms.is_none_or(|exp| exp > now_ms)
                    && crate::http_primitives::is_valid_mobile_scope(&rec.permission_scope)
            })
            .map(|rec| crate::http_primitives::VerifiedMobileSession {
                session_id: rec.device_id.clone(),
                label: rec.device_id.clone(),
                scope: rec.permission_scope.clone(),
                bound_host: self.config.host_id.clone(),
                node_id: None,
                allowed_project_ids: rec.allowed_project_ids.clone(),
                project_scope_restricted: rec.project_scope_restricted,
                allowed_platforms: Vec::new(),
            })
            .collect()
    }

    pub fn active_mobile_device_session_by_id(
        &self,
        device_id: &str,
        now_ms: u64,
    ) -> Option<crate::http_primitives::VerifiedMobileSession> {
        if !self.config.enabled {
            return None;
        }
        let rec = self.registry.get(device_id)?;
        if rec.revoked_at_ms.is_some()
            || rec.expires_at_ms.is_some_and(|exp| exp <= now_ms)
            || !crate::http_primitives::is_valid_mobile_scope(&rec.permission_scope)
        {
            return None;
        }
        Some(crate::http_primitives::VerifiedMobileSession {
            session_id: rec.device_id.clone(),
            label: rec.device_id.clone(),
            scope: rec.permission_scope.clone(),
            bound_host: self.config.host_id.clone(),
            node_id: None,
            allowed_project_ids: rec.allowed_project_ids.clone(),
            project_scope_restricted: rec.project_scope_restricted,
            allowed_platforms: Vec::new(),
        })
    }

    pub fn revoke_device_durable(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        device_id: &str,
        actor: &str,
        revoked_at_ms: u64,
    ) -> Result<
        (
            af_desk_db::remote_trust::RemoteDeviceRevocationReport,
            DeviceRevocationReport,
        ),
        RemoteIngressError,
    > {
        let db_report = db
            .revoke_remote_device(&self.config.host_id, device_id, actor, revoked_at_ms)
            .map_err(|err| match err {
                af_desk_db::DbError::NotFound {
                    code: "device_not_found",
                    ..
                } => RemoteIngressError::DeviceNotFound,
                other => RemoteIngressError::HandshakeFailed(other.to_string()),
            })?;
        let hub_report = if self
            .registry
            .get(device_id)
            .is_some_and(|rec| rec.revoked_at_ms.is_none())
        {
            self.revoke_device(device_id, revoked_at_ms)?
        } else {
            self.worker_capabilities.remove(device_id);
            self.cloud_capabilities.remove(device_id);
            DeviceRevocationReport {
                invalidation: DeviceInvalidationEvent {
                    device_id: device_id.to_owned(),
                    new_device_key_epoch: db_report.new_device_key_epoch,
                    revoked_at_ms: db_report.revoked_at_ms,
                    registry_revocation_seq: db_report.revocation_seq,
                },
                cancelled_e2ee: 0,
                cancelled_ws: 0,
                cancelled_sse: 0,
                cancelled_live_surface: 0,
                invalidated_tickets: db_report.invalidated_tickets,
                transport_closed: false,
            }
        };
        db.disconnect_mobile_devices_and_hold(&[device_id.to_owned()])
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        db.delete_mobile_push_token(device_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        Ok((db_report, hub_report))
    }

    pub fn update_device_permissions_durable(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        input: af_desk_db::remote_trust::UpdateRemoteDevicePermissionsInput<'_>,
    ) -> Result<(af_desk_db::remote_trust::RemoteDevicePermissionRow, usize), RemoteIngressError>
    {
        if input.host_id != self.config.host_id {
            return Err(RemoteIngressError::HandshakeFailed(
                "host_id_mismatch".to_owned(),
            ));
        }
        let device_id = input.device_id.to_owned();
        let now_ms = input.now_ms;
        let (row, invalidated) =
            db.update_remote_device_permissions(input)
                .map_err(|err| match err {
                    af_desk_db::DbError::NotFound {
                        code: "device_not_found",
                        ..
                    } => RemoteIngressError::DeviceNotFound,
                    af_desk_db::DbError::Forbidden {
                        code: "device_revoked",
                        ..
                    } => RemoteIngressError::DeviceRevoked,
                    other => RemoteIngressError::HandshakeFailed(other.to_string()),
                })?;
        self.device_permission_epochs
            .insert(device_id.clone(), row.permission_epoch);
        self.worker_capabilities.remove(&device_id);
        self.cloud_capabilities.remove(&device_id);
        let stale_cids: Vec<String> = self
            .sessions
            .iter()
            .filter(|(_, entry)| entry.session.device_id() == device_id)
            .map(|(cid, _)| cid.clone())
            .collect();
        for cid in stale_cids {
            if let Some(mut entry) = self.sessions.remove(&cid) {
                entry.closed = true;
                for state in entry.streams.values_mut() {
                    state.closed = true;
                }
                entry.transport.close();
                let _ = entry.active_tx.send(false);
                let _ = entry.e2ee_tx.send(true);
                entry.prune_closed_channels();
                for ch in entry.channels {
                    ch.cancel();
                }
            }
        }
        if let Some(ids) = self.issued_ticket_ids_by_device.remove(&device_id) {
            for (id, exp) in ids {
                if exp > now_ms {
                    self.revoked_ticket_ids.insert(id, exp);
                    self.revoked_ticket_hashes
                        .insert(af_desk_db::remote_trust::ticket_id_sha256_hex(&id), exp);
                }
            }
        }
        self.hydrate_from_durable_store(db, now_ms)?;
        if row.permission_scope != REMOTE_SCOPE_MOBILE_STANDARD {
            db.hold_mobile_device_queued_work(&[device_id])
                .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        }
        self.notify_session_change();
        Ok((row, invalidated))
    }

    pub fn advance_host_key_epoch_durable(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        new_epoch: u64,
        new_identity_pubkey: Option<&[u8; af_protocol::REMOTE_P256_PUBKEY_LEN]>,
        new_noise_pubkey: Option<&[u8; af_protocol::REMOTE_X25519_KEY_LEN]>,
        restore_invalidated: bool,
        now_ms: u64,
    ) -> Result<(af_desk_db::remote_trust::RemoteHostIdentityRow, usize), RemoteIngressError> {
        let (row, invalidated) = db
            .advance_remote_host_key_epoch(
                &self.config.host_id,
                new_epoch,
                new_identity_pubkey,
                new_noise_pubkey,
                restore_invalidated,
                now_ms,
            )
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        self.config.host_key_epoch = row.host_key_epoch;
        let all_cids: Vec<String> = self.sessions.keys().cloned().collect();
        for cid in all_cids {
            if let Some(mut entry) = self.sessions.remove(&cid) {
                entry.closed = true;
                for state in entry.streams.values_mut() {
                    state.closed = true;
                }
                entry.transport.close();
                let _ = entry.active_tx.send(false);
                let _ = entry.e2ee_tx.send(true);
                entry.prune_closed_channels();
                for ch in entry.channels {
                    ch.cancel();
                }
            }
        }
        self.device_coordinators.clear();
        self.worker_capabilities.clear();
        self.cloud_capabilities.clear();
        let all_issued: Vec<_> = self
            .issued_ticket_ids_by_device
            .values()
            .flat_map(|v| v.iter().copied())
            .collect();
        self.issued_ticket_ids_by_device.clear();
        for (id, exp) in all_issued {
            if exp > now_ms {
                self.revoked_ticket_ids.insert(id, exp);
                self.revoked_ticket_hashes
                    .insert(af_desk_db::remote_trust::ticket_id_sha256_hex(&id), exp);
            }
        }
        self.hydrate_from_durable_store(db, now_ms)?;
        self.notify_session_change();
        Ok((row, invalidated))
    }

    fn load_host_and_owner_pubkeys(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        owner_device_id: &str,
    ) -> Result<(IdentityPublicKey, IdentityPublicKey), RemoteIngressError> {
        let host = db
            .get_remote_host_identity(&self.config.host_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?
            .ok_or_else(|| RemoteIngressError::HandshakeFailed("host_not_found".to_owned()))?;
        let host_pub_hex = host
            .host_identity_pubkey_hex
            .as_deref()
            .ok_or_else(|| RemoteIngressError::HandshakeFailed("host_pubkey_missing".to_owned()))?;
        let mut host_pub_bytes = [0u8; af_protocol::REMOTE_P256_PUBKEY_LEN];
        decode_hex_exact_into(host_pub_hex, &mut host_pub_bytes)
            .map_err(|_| RemoteIngressError::HandshakeFailed("host_pubkey_invalid".to_owned()))?;
        let pm_pub = IdentityPublicKey::from_bytes(&host_pub_bytes)?;
        let owner_row = db
            .get_remote_device_permission(&self.config.host_id, owner_device_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?
            .ok_or(RemoteIngressError::DeviceNotFound)?;
        let owner_record = owner_row
            .to_approved_device_record()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        let owner_pub =
            IdentityPublicKey::from_bytes(owner_record.device_identity_pubkey.as_bytes())?;
        Ok((owner_pub, pm_pub))
    }

    pub fn record_approved_plan_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        plan: &af_protocol::hybrid_worker::OwnerApprovedPlan,
        now_ms: u64,
    ) -> Result<af_desk_db::remote_trust::RemoteApprovedPlanRow, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        plan.validate(now_ms)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        if owner_pub.ct_eq(&pm_pub) {
            return Err(RemoteIngressError::HandshakeFailed(
                "owner_equals_host_forbidden".to_owned(),
            ));
        }
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        if plan.estop_epoch != current_estop {
            return Err(RemoteIngressError::HandshakeFailed(
                "estop_epoch_mismatch".to_owned(),
            ));
        }
        let plan_tx = af_protocol::hybrid_worker::owner_approved_plan_signing_transcript(plan)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        owner_pub
            .verify(&plan_tx, plan.signature.as_slice())
            .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.record_remote_approved_plan(&self.config.host_id, plan, now_ms)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn record_approved_plan_and_issue_lease_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        plan: &af_protocol::hybrid_worker::OwnerApprovedPlan,
        lease: &af_protocol::hybrid_worker::WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<
        (
            af_desk_db::remote_trust::RemoteApprovedPlanRow,
            af_desk_db::remote_trust::RemoteWorkLeaseRow,
        ),
        RemoteIngressError,
    > {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        af_remote_secure::verify_dual_signed_plan_and_lease(
            &owner_pub,
            &pm_pub,
            plan,
            lease,
            expected_project_id,
            current_estop,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.record_remote_approved_plan_and_issue_lease(
            &self.config.host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn record_approved_plan_and_issue_lease_with_paths_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        plan: &af_protocol::hybrid_worker::OwnerApprovedPlan,
        lease: &af_protocol::hybrid_worker::WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<
        (
            af_desk_db::remote_trust::RemoteApprovedPlanRow,
            af_desk_db::remote_trust::RemoteWorkLeaseRow,
        ),
        RemoteIngressError,
    > {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        af_remote_secure::verify_dual_signed_plan_and_lease(
            &owner_pub,
            &pm_pub,
            plan,
            lease,
            expected_project_id,
            current_estop,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.record_remote_approved_plan_and_issue_lease_with_paths(
            &self.config.host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn issue_lease_for_existing_plan_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        lease: &af_protocol::hybrid_worker::WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        now_ms: u64,
    ) -> Result<af_desk_db::remote_trust::RemoteWorkLeaseRow, RemoteIngressError> {
        self.issue_lease_for_existing_plan_with_paths_verified(
            db,
            lease,
            expected_project_id,
            session_id,
            &[],
            now_ms,
        )
    }

    pub fn issue_lease_for_existing_plan_with_paths_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        lease: &af_protocol::hybrid_worker::WorkerTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<af_desk_db::remote_trust::RemoteWorkLeaseRow, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        let plan_row = db
            .get_remote_approved_plan(&self.config.host_id, &lease.plan_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?
            .ok_or_else(|| RemoteIngressError::HandshakeFailed("plan_not_found".to_owned()))?;
        if plan_row.status != "active" || plan_row.revoked_at_ms.is_some() {
            return Err(RemoteIngressError::HandshakeFailed(
                "plan_revoked".to_owned(),
            ));
        }
        if now_ms >= plan_row.expires_at_ms {
            return Err(RemoteIngressError::HandshakeFailed(
                "plan_expired".to_owned(),
            ));
        }
        let plan = plan_row
            .to_owner_approved_plan()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        af_remote_secure::verify_dual_signed_plan_and_lease(
            &owner_pub,
            &pm_pub,
            &plan,
            lease,
            expected_project_id,
            current_estop,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.issue_remote_work_lease_with_paths(
            &self.config.host_id,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn record_approved_cloud_plan_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        plan: &af_protocol::hybrid_worker::OwnerApprovedCloudPlan,
        now_ms: u64,
    ) -> Result<af_desk_db::remote_trust::RemoteApprovedPlanRow, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        plan.validate(now_ms)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        if owner_pub.ct_eq(&pm_pub) {
            return Err(RemoteIngressError::HandshakeFailed(
                "owner_equals_host_forbidden".to_owned(),
            ));
        }
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        if plan.estop_epoch != current_estop {
            return Err(RemoteIngressError::HandshakeFailed(
                "estop_epoch_mismatch".to_owned(),
            ));
        }
        let plan_tx =
            af_protocol::hybrid_worker::owner_approved_cloud_plan_signing_transcript(plan)
                .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        owner_pub
            .verify(&plan_tx, plan.signature.as_slice())
            .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.record_remote_approved_cloud_plan(&self.config.host_id, plan, now_ms)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn record_approved_cloud_plan_and_issue_lease_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        plan: &af_protocol::hybrid_worker::OwnerApprovedCloudPlan,
        lease: &af_protocol::hybrid_worker::CloudWebTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<
        (
            af_desk_db::remote_trust::RemoteApprovedPlanRow,
            af_desk_db::remote_trust::RemoteWorkLeaseRow,
        ),
        RemoteIngressError,
    > {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        af_remote_secure::verify_dual_signed_cloud_plan_and_lease(
            &owner_pub,
            &pm_pub,
            plan,
            lease,
            expected_project_id,
            current_estop,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.record_remote_approved_cloud_plan_and_issue_lease(
            &self.config.host_id,
            plan,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn issue_cloud_lease_for_existing_plan_verified(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        lease: &af_protocol::hybrid_worker::CloudWebTaskLease,
        expected_project_id: &str,
        session_id: &str,
        owned_paths: &[String],
        now_ms: u64,
    ) -> Result<af_desk_db::remote_trust::RemoteWorkLeaseRow, RemoteIngressError> {
        if !self.config.enabled {
            return Err(RemoteIngressError::Disabled);
        }
        let plan_row = db
            .get_remote_approved_plan(&self.config.host_id, &lease.plan_id)
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?
            .ok_or_else(|| RemoteIngressError::HandshakeFailed("plan_not_found".to_owned()))?;
        if plan_row.status != "active" || plan_row.revoked_at_ms.is_some() {
            return Err(RemoteIngressError::HandshakeFailed(
                "plan_revoked".to_owned(),
            ));
        }
        if now_ms >= plan_row.expires_at_ms {
            return Err(RemoteIngressError::HandshakeFailed(
                "plan_expired".to_owned(),
            ));
        }
        let plan = plan_row
            .to_owner_approved_cloud_plan()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        let (owner_pub, pm_pub) = self.load_host_and_owner_pubkeys(db, &plan.owner_device_id)?;
        let current_estop = db
            .get_remote_estop_epoch()
            .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))?;
        af_remote_secure::verify_dual_signed_cloud_plan_and_lease(
            &owner_pub,
            &pm_pub,
            &plan,
            lease,
            expected_project_id,
            current_estop,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(format!("{err:?}")))?;
        db.issue_remote_cloud_work_lease(
            &self.config.host_id,
            lease,
            expected_project_id,
            session_id,
            owned_paths,
            now_ms,
        )
        .map_err(|err| RemoteIngressError::HandshakeFailed(err.to_string()))
    }

    pub fn register_worker_capabilities(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        session: &VerifiedRemoteSession,
        caps: &af_protocol::hybrid_worker::SignedWorkerCapabilities,
        now_ms: u64,
    ) -> Result<RegisteredWorkerCapability, (StatusCode, &'static str, String)> {
        if !self.config.enabled {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                ENCRYPTED_REMOTE_DISABLED_CODE,
                "Encrypted remote ingress is disabled.".to_owned(),
            ));
        }
        let expected_role = match session.permission_scope() {
            REMOTE_SCOPE_QA_NODE => af_protocol::hybrid_worker::WorkerNodeRole::MacQaNode,
            REMOTE_SCOPE_WORKER_BUILD => af_protocol::hybrid_worker::WorkerNodeRole::MacWorker,
            _ => {
                return Err((
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Only qa:node or worker:build sessions can register worker capabilities."
                        .to_owned(),
                ));
            }
        };
        if caps.worker_node_id != session.device_id() {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_identity_mismatch",
                "Capabilities workerNodeId must match authenticated device.".to_owned(),
            ));
        }
        if caps.role != expected_role {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_role_mismatch",
                "Capabilities role does not match authenticated device permission scope."
                    .to_owned(),
            ));
        }
        if caps.host_key_epoch != self.config.host_key_epoch {
            return Err((
                StatusCode::FORBIDDEN,
                "host_key_epoch_mismatch",
                "Capabilities hostKeyEpoch does not match canonical host epoch.".to_owned(),
            ));
        }
        caps.validate(now_ms).map_err(|err| {
            (
                StatusCode::BAD_REQUEST,
                "invalid_worker_capabilities",
                err.to_string(),
            )
        })?;
        let device_row = db
            .verify_remote_device_active(
                &self.config.host_id,
                session.device_id(),
                session.device_key_epoch(),
                Some(session.permission_epoch()),
                now_ms,
            )
            .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        let device_rec = device_row.to_approved_device_record().map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "device_record_invalid",
                err.to_string(),
            )
        })?;
        let pubkey = IdentityPublicKey::from_bytes(device_rec.device_identity_pubkey.as_bytes())
            .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        let tx = af_protocol::hybrid_worker::worker_capabilities_signing_transcript(caps).map_err(
            |err| {
                (
                    StatusCode::BAD_REQUEST,
                    "invalid_worker_capabilities",
                    err.to_string(),
                )
            },
        )?;
        pubkey.verify(&tx, caps.signature.as_slice()).map_err(|_| {
            (
                StatusCode::FORBIDDEN,
                "invalid_capabilities_signature",
                "Worker capabilities signature failed verification.".to_owned(),
            )
        })?;
        let entry = RegisteredWorkerCapability {
            node_id: caps.worker_node_id.clone(),
            role: caps.role,
            device_key_epoch: device_row.device_key_epoch,
            permission_epoch: device_row.permission_epoch,
            host_key_epoch: caps.host_key_epoch,
            capabilities: caps.capabilities.clone(),
            allowed_executors: caps.allowed_executors.clone(),
            issued_at_ms: caps.issued_at_ms,
            expires_at_ms: caps.expires_at_ms,
            last_heartbeat_ms: now_ms,
            online: true,
        };
        self.worker_capabilities
            .insert(entry.node_id.clone(), entry.clone());
        Ok(entry)
    }

    pub fn heartbeat_worker(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        session: &VerifiedRemoteSession,
        online: bool,
        now_ms: u64,
    ) -> Result<RegisteredWorkerCapability, (StatusCode, &'static str, String)> {
        if !self.config.enabled {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                ENCRYPTED_REMOTE_DISABLED_CODE,
                "Encrypted remote ingress is disabled.".to_owned(),
            ));
        }
        let device_row = db
            .verify_remote_device_active(
                &self.config.host_id,
                session.device_id(),
                session.device_key_epoch(),
                Some(session.permission_epoch()),
                now_ms,
            )
            .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        let Some(entry) = self.worker_capabilities.get_mut(session.device_id()) else {
            return Err((
                StatusCode::NOT_FOUND,
                "worker_not_registered",
                "Worker capabilities have not been registered.".to_owned(),
            ));
        };
        if entry.host_key_epoch != self.config.host_key_epoch
            || entry.device_key_epoch != device_row.device_key_epoch
            || entry.permission_epoch != device_row.permission_epoch
        {
            self.worker_capabilities.remove(session.device_id());
            return Err((
                StatusCode::CONFLICT,
                "device_epoch_mismatch",
                "Worker registration epoch is stale; re-register capabilities.".to_owned(),
            ));
        }
        if now_ms >= entry.expires_at_ms {
            return Err((
                StatusCode::CONFLICT,
                "worker_capabilities_expired",
                "Worker capabilities have expired; re-register capabilities.".to_owned(),
            ));
        }
        entry.last_heartbeat_ms = now_ms;
        entry.online = online;
        Ok(entry.clone())
    }

    pub fn get_worker_capability(&self, node_id: &str) -> Option<RegisteredWorkerCapability> {
        self.worker_capabilities.get(node_id).cloned()
    }

    pub fn list_worker_capabilities(&self) -> Vec<RegisteredWorkerCapability> {
        self.worker_capabilities.values().cloned().collect()
    }

    pub fn ensure_worker_eligible_for_lease(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        lease: &af_protocol::hybrid_worker::WorkerTaskLease,
        expected_project_id: &str,
        required_capabilities: &[af_protocol::hybrid_worker::WorkerCapabilityTag],
        now_ms: u64,
    ) -> Result<RegisteredWorkerCapability, (StatusCode, &'static str, String)> {
        if !self.config.enabled {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                ENCRYPTED_REMOTE_DISABLED_CODE,
                "Encrypted remote ingress is disabled.".to_owned(),
            ));
        }
        if lease.coordinator_host_id != self.config.host_id {
            return Err((
                StatusCode::FORBIDDEN,
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical host.".to_owned(),
            ));
        }
        if lease.coordinator_key_epoch != self.config.host_key_epoch {
            return Err((
                StatusCode::FORBIDDEN,
                "host_key_epoch_mismatch",
                "Lease coordinatorKeyEpoch does not match canonical host epoch.".to_owned(),
            ));
        }
        let target_row = db
            .get_remote_device_permission(&self.config.host_id, &lease.target_node_id)
            .map_err(|err| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "db_error",
                    err.to_string(),
                )
            })?
            .ok_or_else(|| {
                (
                    StatusCode::NOT_FOUND,
                    "target_node_not_found",
                    "Target worker node is not approved on this host.".to_owned(),
                )
            })?;
        db.verify_remote_device_active(
            &self.config.host_id,
            &lease.target_node_id,
            target_row.device_key_epoch,
            Some(target_row.permission_epoch),
            now_ms,
        )
        .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        if target_row.project_scope_restricted
            && !target_row
                .allowed_project_ids
                .iter()
                .any(|p| p == expected_project_id)
        {
            return Err((
                StatusCode::FORBIDDEN,
                "project_scope_denied",
                "Target worker node is not authorized for this project.".to_owned(),
            ));
        }
        let Some(entry) = self.worker_capabilities.get(&lease.target_node_id) else {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_not_registered",
                "Target worker has not registered signed capabilities.".to_owned(),
            ));
        };
        if entry.host_key_epoch != self.config.host_key_epoch
            || entry.device_key_epoch != target_row.device_key_epoch
            || entry.permission_epoch != target_row.permission_epoch
        {
            return Err((
                StatusCode::CONFLICT,
                "device_epoch_mismatch",
                "Target worker capability registration epoch is stale.".to_owned(),
            ));
        }
        if now_ms >= entry.expires_at_ms {
            return Err((
                StatusCode::CONFLICT,
                "worker_capabilities_expired",
                "Target worker capabilities have expired.".to_owned(),
            ));
        }
        if !entry.is_online(now_ms) {
            return Err((
                StatusCode::CONFLICT,
                "worker_offline",
                "Target worker is offline; silent fallback is forbidden.".to_owned(),
            ));
        }
        if !entry.role.allows_executor(lease.executor)
            || !entry.allowed_executors.contains(&lease.executor)
        {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_capability_mismatch",
                "Target worker is not permitted to run the requested executor.".to_owned(),
            ));
        }
        for cap in required_capabilities {
            if !entry.capabilities.contains(cap) {
                return Err((
                    StatusCode::FORBIDDEN,
                    "worker_capability_mismatch",
                    format!(
                        "Target worker is missing required capability {}.",
                        cap.as_str()
                    ),
                ));
            }
        }
        Ok(entry.clone())
    }

    pub fn register_cloud_capabilities(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        session: &VerifiedRemoteSession,
        caps: &af_protocol::hybrid_worker::SignedCloudCapabilities,
        now_ms: u64,
    ) -> Result<RegisteredCloudCapability, (StatusCode, &'static str, String)> {
        if !self.config.enabled {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                ENCRYPTED_REMOTE_DISABLED_CODE,
                "Encrypted remote ingress is disabled.".to_owned(),
            ));
        }
        if session.permission_scope() != REMOTE_SCOPE_CLOUD_WEB_CHECK {
            return Err((
                StatusCode::FORBIDDEN,
                "forbidden",
                "Only cloud:web_check sessions can register cloud capabilities.".to_owned(),
            ));
        }
        if caps.worker_node_id != session.device_id() {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_identity_mismatch",
                "Capabilities workerNodeId must match authenticated device.".to_owned(),
            ));
        }
        if caps.role != af_protocol::hybrid_worker::WorkerNodeRole::CloudSandbox {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_role_mismatch",
                "Capabilities role must be cloud_sandbox for cloud:web_check.".to_owned(),
            ));
        }
        if caps.host_key_epoch != self.config.host_key_epoch {
            return Err((
                StatusCode::FORBIDDEN,
                "host_key_epoch_mismatch",
                "Capabilities hostKeyEpoch does not match canonical host epoch.".to_owned(),
            ));
        }
        caps.validate(now_ms).map_err(|err| {
            (
                StatusCode::BAD_REQUEST,
                "invalid_worker_capabilities",
                err.to_string(),
            )
        })?;
        let device_row = db
            .verify_remote_device_active(
                &self.config.host_id,
                session.device_id(),
                session.device_key_epoch(),
                Some(session.permission_epoch()),
                now_ms,
            )
            .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        let device_rec = device_row.to_approved_device_record().map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                "device_record_invalid",
                err.to_string(),
            )
        })?;
        let pubkey = IdentityPublicKey::from_bytes(device_rec.device_identity_pubkey.as_bytes())
            .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        let tx = af_protocol::hybrid_worker::cloud_capabilities_signing_transcript(caps).map_err(
            |err| {
                (
                    StatusCode::BAD_REQUEST,
                    "invalid_worker_capabilities",
                    err.to_string(),
                )
            },
        )?;
        pubkey.verify(&tx, caps.signature.as_slice()).map_err(|_| {
            (
                StatusCode::FORBIDDEN,
                "invalid_capabilities_signature",
                "Cloud capabilities signature failed verification.".to_owned(),
            )
        })?;
        let entry = RegisteredCloudCapability {
            node_id: caps.worker_node_id.clone(),
            role: caps.role,
            device_key_epoch: device_row.device_key_epoch,
            permission_epoch: device_row.permission_epoch,
            host_key_epoch: caps.host_key_epoch,
            capabilities: caps.capabilities.clone(),
            allowed_executors: caps.allowed_executors.clone(),
            issued_at_ms: caps.issued_at_ms,
            expires_at_ms: caps.expires_at_ms,
            last_heartbeat_ms: now_ms,
            online: true,
        };
        self.cloud_capabilities
            .insert(entry.node_id.clone(), entry.clone());
        Ok(entry)
    }

    pub fn heartbeat_cloud_worker(
        &mut self,
        db: &af_desk_db::migrate::DeskDb,
        session: &VerifiedRemoteSession,
        online: bool,
        now_ms: u64,
    ) -> Result<RegisteredCloudCapability, (StatusCode, &'static str, String)> {
        if !self.config.enabled {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                ENCRYPTED_REMOTE_DISABLED_CODE,
                "Encrypted remote ingress is disabled.".to_owned(),
            ));
        }
        let device_row = db
            .verify_remote_device_active(
                &self.config.host_id,
                session.device_id(),
                session.device_key_epoch(),
                Some(session.permission_epoch()),
                now_ms,
            )
            .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        let Some(entry) = self.cloud_capabilities.get_mut(session.device_id()) else {
            return Err((
                StatusCode::NOT_FOUND,
                "worker_not_registered",
                "Cloud worker capabilities have not been registered.".to_owned(),
            ));
        };
        if entry.host_key_epoch != self.config.host_key_epoch
            || entry.device_key_epoch != device_row.device_key_epoch
            || entry.permission_epoch != device_row.permission_epoch
        {
            self.cloud_capabilities.remove(session.device_id());
            return Err((
                StatusCode::CONFLICT,
                "device_epoch_mismatch",
                "Cloud worker registration epoch is stale; re-register capabilities.".to_owned(),
            ));
        }
        if now_ms >= entry.expires_at_ms {
            return Err((
                StatusCode::CONFLICT,
                "worker_capabilities_expired",
                "Cloud worker capabilities have expired; re-register capabilities.".to_owned(),
            ));
        }
        entry.last_heartbeat_ms = now_ms;
        entry.online = online;
        Ok(entry.clone())
    }

    pub fn get_cloud_capability(&self, node_id: &str) -> Option<RegisteredCloudCapability> {
        self.cloud_capabilities.get(node_id).cloned()
    }

    pub fn list_cloud_capabilities(&self) -> Vec<RegisteredCloudCapability> {
        self.cloud_capabilities.values().cloned().collect()
    }

    pub fn ensure_cloud_worker_eligible_for_lease(
        &self,
        db: &af_desk_db::migrate::DeskDb,
        lease: &af_protocol::hybrid_worker::CloudWebTaskLease,
        expected_project_id: &str,
        required_capabilities: &[af_protocol::hybrid_worker::WorkerCapabilityTag],
        now_ms: u64,
    ) -> Result<RegisteredCloudCapability, (StatusCode, &'static str, String)> {
        if !self.config.enabled {
            return Err((
                StatusCode::SERVICE_UNAVAILABLE,
                ENCRYPTED_REMOTE_DISABLED_CODE,
                "Encrypted remote ingress is disabled.".to_owned(),
            ));
        }
        if lease.coordinator_host_id != self.config.host_id {
            return Err((
                StatusCode::FORBIDDEN,
                "coordinator_host_mismatch",
                "Lease coordinatorHostId does not match canonical host.".to_owned(),
            ));
        }
        if lease.coordinator_key_epoch != self.config.host_key_epoch {
            return Err((
                StatusCode::FORBIDDEN,
                "host_key_epoch_mismatch",
                "Lease coordinatorKeyEpoch does not match canonical host epoch.".to_owned(),
            ));
        }
        let target_row = db
            .get_remote_device_permission(&self.config.host_id, &lease.target_node_id)
            .map_err(|err| {
                (
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "db_error",
                    err.to_string(),
                )
            })?
            .ok_or_else(|| {
                (
                    StatusCode::NOT_FOUND,
                    "target_node_not_found",
                    "Target cloud worker node is not approved on this host.".to_owned(),
                )
            })?;
        db.verify_remote_device_active(
            &self.config.host_id,
            &lease.target_node_id,
            target_row.device_key_epoch,
            Some(target_row.permission_epoch),
            now_ms,
        )
        .map_err(|err| (StatusCode::FORBIDDEN, "forbidden", err.to_string()))?;
        if target_row.permission_scope != REMOTE_SCOPE_CLOUD_WEB_CHECK {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_capability_mismatch",
                "Target node does not hold cloud:web_check permission.".to_owned(),
            ));
        }
        if target_row.project_scope_restricted
            && !target_row
                .allowed_project_ids
                .iter()
                .any(|p| p == expected_project_id)
        {
            return Err((
                StatusCode::FORBIDDEN,
                "project_scope_denied",
                "Target cloud worker node is not authorized for this project.".to_owned(),
            ));
        }
        let Some(entry) = self.cloud_capabilities.get(&lease.target_node_id) else {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_not_registered",
                "Target cloud worker has not registered signed capabilities.".to_owned(),
            ));
        };
        if entry.host_key_epoch != self.config.host_key_epoch
            || entry.device_key_epoch != target_row.device_key_epoch
            || entry.permission_epoch != target_row.permission_epoch
        {
            return Err((
                StatusCode::CONFLICT,
                "device_epoch_mismatch",
                "Target cloud worker capability registration epoch is stale.".to_owned(),
            ));
        }
        if now_ms >= entry.expires_at_ms {
            return Err((
                StatusCode::CONFLICT,
                "worker_capabilities_expired",
                "Target cloud worker capabilities have expired.".to_owned(),
            ));
        }
        if !entry.is_online(now_ms) {
            return Err((
                StatusCode::CONFLICT,
                "worker_offline",
                "Target cloud worker is offline; silent fallback is forbidden.".to_owned(),
            ));
        }
        if !entry.role.allows_cloud_executor(lease.executor)
            || !entry.allowed_executors.contains(&lease.executor)
        {
            return Err((
                StatusCode::FORBIDDEN,
                "worker_capability_mismatch",
                "Target cloud worker is not permitted to run the requested cloud executor."
                    .to_owned(),
            ));
        }
        for cap in required_capabilities {
            if !entry.capabilities.contains(cap) {
                return Err((
                    StatusCode::FORBIDDEN,
                    "worker_capability_mismatch",
                    format!(
                        "Target cloud worker is missing required capability {}.",
                        cap.as_str()
                    ),
                ));
            }
        }
        Ok(entry.clone())
    }

    pub fn disconnect_transport(
        &mut self,
        connection_id: &str,
    ) -> Result<TransportLostReport, RemoteIngressError> {
        let mut entry = self
            .sessions
            .remove(connection_id)
            .ok_or(RemoteIngressError::SessionClosed)?;
        entry.closed = true;
        for state in entry.streams.values_mut() {
            state.closed = true;
        }
        entry.transport.close();
        let _ = entry.active_tx.send(false);
        let _ = entry.e2ee_tx.send(true);
        let mut dropped_channels = 1usize;
        entry.prune_closed_channels();
        for ch in entry.channels {
            ch.cancel();
            dropped_channels = dropped_channels.saturating_add(1);
        }
        self.notify_session_change();
        Ok(TransportLostReport {
            connection_id: connection_id.to_owned(),
            device_id: entry.session.device_id().to_owned(),
            reason: DisconnectReason::TransportLost,
            dropped_channels,
            device_revoked: false,
            server_work_aborted: false,
        })
    }

    pub fn user_abort_signal(
        &self,
        session: &VerifiedRemoteSession,
        abort_reason: impl Into<String>,
    ) -> UserAbortSignal {
        UserAbortSignal {
            connection_id: session.connection_id().to_owned(),
            device_id: session.device_id().to_owned(),
            reason: DisconnectReason::UserAbort,
            abort_reason: abort_reason.into(),
            server_abort_requested: true,
            device_revoked: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RemoteRelayConnectionState {
    Disabled,
    BlockedHostMode,
    Connecting,
    Connected,
    Reconnecting,
    Rejected,
    Stopped,
}

impl RemoteRelayConnectionState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Disabled => "disabled",
            Self::BlockedHostMode => "blocked_host_mode",
            Self::Connecting => "connecting",
            Self::Connected => "connected",
            Self::Reconnecting => "reconnecting",
            Self::Rejected => "rejected",
            Self::Stopped => "stopped",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteRelayStatusSnapshot {
    pub enabled: bool,
    pub connected: bool,
    pub state: RemoteRelayConnectionState,
    pub active_sessions: usize,
    pub reconnect_count: u64,
    pub supports_host_mode: bool,
    pub kr_only: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error_code: Option<String>,
}

impl RemoteRelayStatusSnapshot {
    pub fn disabled() -> Self {
        Self {
            enabled: false,
            connected: false,
            state: RemoteRelayConnectionState::Disabled,
            active_sessions: 0,
            reconnect_count: 0,
            supports_host_mode: false,
            kr_only: true,
            last_error_code: None,
        }
    }
}

#[derive(Clone)]
pub struct RemoteRelayStatusHandle {
    inner: Arc<Mutex<RemoteRelayStatusSnapshot>>,
}

impl Default for RemoteRelayStatusHandle {
    fn default() -> Self {
        Self::disabled()
    }
}

impl RemoteRelayStatusHandle {
    pub fn disabled() -> Self {
        Self {
            inner: Arc::new(Mutex::new(RemoteRelayStatusSnapshot::disabled())),
        }
    }

    pub fn snapshot(&self) -> RemoteRelayStatusSnapshot {
        self.inner
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone()
    }

    pub fn update<F>(&self, f: F)
    where
        F: FnOnce(&mut RemoteRelayStatusSnapshot),
    {
        let mut guard = self.inner.lock().unwrap_or_else(|err| err.into_inner());
        f(&mut guard);
    }
}

fn decode_hex_exact_into(raw: &str, out: &mut [u8]) -> Result<(), ()> {
    if raw.len() != out.len() * 2 {
        return Err(());
    }
    let bytes = raw.as_bytes();
    for (idx, slot) in out.iter_mut().enumerate() {
        let hi = match bytes[idx * 2] {
            b'0'..=b'9' => bytes[idx * 2] - b'0',
            b'a'..=b'f' => bytes[idx * 2] - b'a' + 10,
            _ => return Err(()),
        };
        let lo = match bytes[idx * 2 + 1] {
            b'0'..=b'9' => bytes[idx * 2 + 1] - b'0',
            b'a'..=b'f' => bytes[idx * 2 + 1] - b'a' + 10,
            _ => return Err(()),
        };
        *slot = (hi << 4) | lo;
    }
    Ok(())
}

#[cfg(feature = "test-support")]
pub struct EncryptedRemoteTestPeer {
    host_id: String,
    device_id: String,
    host_noise: NoiseStaticKeypair,
    host_identity: af_remote_secure::IdentityKeypair,
    device_noise: NoiseStaticKeypair,
    device_identity: af_remote_secure::IdentityKeypair,
}

#[cfg(feature = "test-support")]
impl EncryptedRemoteTestPeer {
    pub fn new(
        host_id: impl Into<String>,
        device_id: impl Into<String>,
        scope: &str,
        allowed_project_ids: Vec<String>,
        now_ms: u64,
    ) -> (Self, EncryptedRemoteSessionHub) {
        use af_protocol::{ApprovedDeviceRecord, KeyProtectionLevel, RedactedArray};
        use af_remote_secure::IdentityKeypair;

        let host_id = host_id.into();
        let device_id = device_id.into();
        let host_noise = NoiseStaticKeypair::generate().unwrap();
        let host_identity = IdentityKeypair::generate().unwrap();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        let registry = DeviceApprovalRegistry::new(host_id.clone(), 1).unwrap();
        let ticket_key = ResumptionTicketKey::generate().unwrap();
        let issuer = ResumptionTicketIssuer::new(
            host_id.clone(),
            ticket_key,
            af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
        )
        .unwrap();
        let mut hub = EncryptedRemoteSessionHub::new(
            EncryptedRemoteConfig::opt_in_enabled(host_id.clone(), 1),
            registry,
            issuer,
        );
        hub.seed_approved_device(ApprovedDeviceRecord {
            device_id: device_id.clone(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*device_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: scope.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: !allowed_project_ids.is_empty(),
            allowed_project_ids,
            approved_by: "qr:test".to_owned(),
            approved_at_ms: now_ms.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();
        (
            Self {
                host_id,
                device_id,
                host_noise,
                host_identity,
                device_noise,
                device_identity,
            },
            hub,
        )
    }

    pub fn connect_encrypted(
        &self,
        hub: &mut EncryptedRemoteSessionHub,
        connection_id: &str,
        generation: u64,
        session_id_byte: u8,
        now_ms: u64,
    ) -> (RemoteChannelHandle, VerifiedRemoteSession) {
        use af_protocol::{REMOTE_PROTOCOL_VERSION, RedactedArray, RedactedBytes};
        use af_remote_secure::{HostPin, NoiseInitiator, auth_signing_transcript};

        let pin = HostPin::new(
            self.host_id.clone(),
            1,
            self.host_identity.public_key(),
            *self.host_noise.public_key(),
        )
        .unwrap();
        let mut initiator = NoiseInitiator::new(&self.device_noise, pin).unwrap();
        let msg1 = initiator.write_msg1().unwrap();
        let session_id = [session_id_byte; REMOTE_SESSION_ID_LEN];
        let pending = hub
            .begin_handshake(
                HostMode::Normal,
                &self.host_noise,
                &msg1,
                session_id,
                connection_id.to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let (mut client_unauth, hash) = initiator
            .read_msg2(
                &pending.msg2,
                session_id,
                1,
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let challenge = [0x55u8; REMOTE_CHALLENGE_LEN];
        let mut auth_payload = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.host_id.clone(),
            host_key_epoch: 1,
            device_id: self.device_id.clone(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hash),
            connection_id: connection_id.to_owned(),
            session_generation: generation,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth_payload).unwrap();
        auth_payload.signature =
            RedactedBytes(self.device_identity.sign(&transcript).unwrap().to_vec());
        let ct = client_unauth
            .encrypt_control_frame(
                RemoteFrameKind::Auth,
                &auth_payload.encode().unwrap(),
                now_ms / 1_000,
            )
            .unwrap();
        let (handle, session, _cancel) = hub
            .finish_encrypted_auth_frame(HostMode::Normal, pending, &ct, &challenge, now_ms)
            .unwrap();
        (handle, session)
    }
}

#[cfg(feature = "test-support")]
pub fn handshake_hub_and_sessions_for_test(
    devices: &[(&str, &str, Vec<String>)],
    now_ms: u64,
) -> (
    EncryptedRemoteSessionHub,
    Vec<(RemoteChannelHandle, VerifiedRemoteSession)>,
) {
    use af_protocol::{
        ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_PROTOCOL_VERSION, RedactedArray,
        RedactedBytes,
    };
    use af_remote_secure::{HostPin, IdentityKeypair, NoiseInitiator, auth_signing_transcript};
    let host_noise = NoiseStaticKeypair::generate().unwrap();
    let host_identity = IdentityKeypair::generate().unwrap();
    let registry = DeviceApprovalRegistry::new("host-test".to_owned(), 1).unwrap();
    let ticket_key = ResumptionTicketKey::generate().unwrap();
    let issuer = ResumptionTicketIssuer::new(
        "host-test".to_owned(),
        ticket_key,
        af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap();
    let mut hub = EncryptedRemoteSessionHub::new(
        EncryptedRemoteConfig::opt_in_enabled("host-test", 1),
        registry,
        issuer,
    );
    let mut out = Vec::with_capacity(devices.len());
    for (idx, (device_id, scope, allowed_project_ids)) in devices.iter().enumerate() {
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        hub.seed_approved_device(ApprovedDeviceRecord {
            device_id: (*device_id).to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*device_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: (*scope).to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: allowed_project_ids.clone(),
            approved_by: "qr:test".to_owned(),
            approved_at_ms: now_ms.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        })
        .unwrap();
        let pin = HostPin::new(
            "host-test".to_owned(),
            1,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut initiator = NoiseInitiator::new(&device_noise, pin).unwrap();
        let msg1 = initiator.write_msg1().unwrap();
        let session_id = [(idx as u8).saturating_add(1); REMOTE_SESSION_ID_LEN];
        let conn_id = if devices.len() == 1 && *device_id == "dev-test" {
            "conn-test".to_owned()
        } else {
            format!("conn-test-{idx}")
        };
        let pending = hub
            .begin_handshake(
                HostMode::Normal,
                &host_noise,
                &msg1,
                session_id,
                conn_id.clone(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let (_ct, hash) = initiator
            .read_msg2(
                &pending.msg2,
                session_id,
                1,
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let challenge = [0x11u8.wrapping_add(idx as u8); REMOTE_CHALLENGE_LEN];
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-test".to_owned(),
            host_key_epoch: 1,
            device_id: (*device_id).to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hash),
            connection_id: conn_id,
            session_generation: 1,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms.saturating_add(30_000),
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(device_identity.sign(&transcript).unwrap().to_vec());
        let (handle, session, _cancel) = hub
            .finish_auth_handshake(HostMode::Normal, pending, &auth, &challenge, now_ms)
            .unwrap();
        out.push((handle, session));
    }
    (hub, out)
}

#[cfg(feature = "test-support")]
pub fn handshake_hub_and_session_for_test(
    scope: &str,
    allowed_project_ids: Vec<String>,
    now_ms: u64,
) -> (
    EncryptedRemoteSessionHub,
    RemoteChannelHandle,
    VerifiedRemoteSession,
) {
    let (hub, mut sessions) =
        handshake_hub_and_sessions_for_test(&[("dev-test", scope, allowed_project_ids)], now_ms);
    let (handle, session) = sessions.pop().unwrap();
    (hub, handle, session)
}

#[cfg(feature = "test-support")]
pub fn handshake_session_for_test(
    scope: &str,
    allowed_project_ids: Vec<String>,
) -> VerifiedRemoteSession {
    handshake_hub_and_session_for_test(scope, allowed_project_ids, 1_000).2
}

#[cfg(feature = "test-support")]
pub fn restarted_hub_for_test(
    db: &af_desk_db::migrate::DeskDb,
    host_id: &str,
    host_key_epoch: u64,
    now_ms: u64,
) -> EncryptedRemoteSessionHub {
    let registry = DeviceApprovalRegistry::new(host_id.to_owned(), host_key_epoch).unwrap();
    let issuer = ResumptionTicketIssuer::new(
        host_id.to_owned(),
        ResumptionTicketKey::generate().unwrap(),
        af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
    )
    .unwrap();
    let mut hub = EncryptedRemoteSessionHub::new(
        EncryptedRemoteConfig::opt_in_enabled(host_id, host_key_epoch),
        registry,
        issuer,
    );
    hub.hydrate_from_durable_store(db, now_ms).unwrap();
    hub
}

#[cfg(feature = "test-support")]
pub struct RemoteWorkTestCluster {
    pub host_id: String,
    pub host_key_epoch: u64,
    pub hub: EncryptedRemoteSessionHub,
    pub qa_session: VerifiedRemoteSession,
    pub worker_session: VerifiedRemoteSession,
    pub cloud_session: VerifiedRemoteSession,
    pub owner_device_id: String,
    pub qa_node_id: String,
    pub worker_node_id: String,
    pub cloud_node_id: String,
    host_identity: af_remote_secure::IdentityKeypair,
    owner_identity: af_remote_secure::IdentityKeypair,
    qa_identity: af_remote_secure::IdentityKeypair,
    worker_identity: af_remote_secure::IdentityKeypair,
    cloud_identity: af_remote_secure::IdentityKeypair,
}

#[cfg(feature = "test-support")]
impl RemoteWorkTestCluster {
    pub fn setup(
        db: &af_desk_db::migrate::DeskDb,
        host_id: &str,
        project_id: &str,
        now_ms: u64,
    ) -> Self {
        use af_protocol::{
            ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_PROTOCOL_VERSION, RedactedArray,
            RedactedBytes,
        };
        use af_remote_secure::{HostPin, IdentityKeypair, NoiseInitiator, auth_signing_transcript};

        let host_noise = NoiseStaticKeypair::generate().unwrap();
        let host_identity = IdentityKeypair::generate().unwrap();
        let owner_noise = NoiseStaticKeypair::generate().unwrap();
        let owner_identity = IdentityKeypair::generate().unwrap();
        let qa_noise = NoiseStaticKeypair::generate().unwrap();
        let qa_identity = IdentityKeypair::generate().unwrap();
        let worker_noise = NoiseStaticKeypair::generate().unwrap();
        let worker_identity = IdentityKeypair::generate().unwrap();
        let cloud_noise = NoiseStaticKeypair::generate().unwrap();
        let cloud_identity = IdentityKeypair::generate().unwrap();

        let owner_device_id = "dev-owner-4291".to_owned();
        let qa_node_id = "dev-mac-qa".to_owned();
        let worker_node_id = "dev-mac-worker".to_owned();
        let cloud_node_id = "dev-cloud-web".to_owned();

        db.ensure_remote_host_identity(
            host_id,
            1,
            Some(host_identity.public_key().as_bytes()),
            Some(host_noise.public_key()),
            now_ms,
        )
        .unwrap();

        let make_rec =
            |device_id: &str,
             scope: &str,
             id_key: &IdentityKeypair,
             noise_key: &NoiseStaticKeypair| ApprovedDeviceRecord {
                device_id: device_id.to_owned(),
                device_key_epoch: 1,
                device_identity_pubkey: RedactedArray(*id_key.public_key().as_bytes()),
                device_noise_pubkey: RedactedArray(*noise_key.public_key()),
                key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
                permission_scope: scope.to_owned(),
                can_approve_enrollments: false,
                project_scope_restricted: true,
                allowed_project_ids: vec![project_id.to_owned()],
                approved_by: "qr:4291".to_owned(),
                approved_at_ms: now_ms.saturating_sub(1_000),
                expires_at_ms: None,
                revoked_at_ms: None,
            };

        db.upsert_approved_remote_device(
            host_id,
            &make_rec(
                &owner_device_id,
                REMOTE_SCOPE_DESKTOP_ATTACH,
                &owner_identity,
                &owner_noise,
            ),
            now_ms,
        )
        .unwrap();
        db.upsert_approved_remote_device(
            host_id,
            &make_rec(&qa_node_id, REMOTE_SCOPE_QA_NODE, &qa_identity, &qa_noise),
            now_ms,
        )
        .unwrap();
        db.upsert_approved_remote_device(
            host_id,
            &make_rec(
                &worker_node_id,
                REMOTE_SCOPE_WORKER_BUILD,
                &worker_identity,
                &worker_noise,
            ),
            now_ms,
        )
        .unwrap();
        db.upsert_approved_remote_device(
            host_id,
            &make_rec(
                &cloud_node_id,
                REMOTE_SCOPE_CLOUD_WEB_CHECK,
                &cloud_identity,
                &cloud_noise,
            ),
            now_ms,
        )
        .unwrap();

        let registry = DeviceApprovalRegistry::new(host_id.to_owned(), 1).unwrap();
        let issuer = ResumptionTicketIssuer::new(
            host_id.to_owned(),
            ResumptionTicketKey::generate().unwrap(),
            af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
        )
        .unwrap();
        let mut hub = EncryptedRemoteSessionHub::new(
            EncryptedRemoteConfig::opt_in_enabled(host_id, 1),
            registry,
            issuer,
        );
        hub.hydrate_from_durable_store(db, now_ms).unwrap();

        let handshake = |hub: &mut EncryptedRemoteSessionHub,
                         dev_id: &str,
                         dev_id_key: &IdentityKeypair,
                         dev_noise_key: &NoiseStaticKeypair,
                         sid_byte: u8,
                         conn_id: &str| {
            let pin = HostPin::new(
                host_id.to_owned(),
                1,
                host_identity.public_key(),
                *host_noise.public_key(),
            )
            .unwrap();
            let mut init = NoiseInitiator::new(dev_noise_key, pin).unwrap();
            let msg1 = init.write_msg1().unwrap();
            let sid = [sid_byte; REMOTE_SESSION_ID_LEN];
            let pending = hub
                .begin_handshake(
                    HostMode::Normal,
                    &host_noise,
                    &msg1,
                    sid,
                    conn_id.to_owned(),
                    now_ms / 1_000,
                    RekeyPolicy::default(),
                )
                .unwrap();
            let (_ct, hash) = init
                .read_msg2(
                    &pending.msg2,
                    sid,
                    1,
                    now_ms / 1_000,
                    RekeyPolicy::default(),
                )
                .unwrap();
            let challenge = [sid_byte.wrapping_add(1); REMOTE_CHALLENGE_LEN];
            let mut auth = RemoteAuthPayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: host_id.to_owned(),
                host_key_epoch: 1,
                device_id: dev_id.to_owned(),
                device_key_epoch: 1,
                noise_handshake_hash: RedactedArray(hash),
                connection_id: conn_id.to_owned(),
                session_generation: 1,
                challenge: RedactedArray(challenge),
                expires_at_ms: now_ms.saturating_add(60_000),
                signature: RedactedBytes(Vec::new()),
            };
            let tx = auth_signing_transcript(&auth).unwrap();
            auth.signature = RedactedBytes(dev_id_key.sign(&tx).unwrap().to_vec());
            hub.finish_auth_handshake(HostMode::Normal, pending, &auth, &challenge, now_ms)
                .unwrap()
                .1
        };

        let qa_session = handshake(
            &mut hub,
            &qa_node_id,
            &qa_identity,
            &qa_noise,
            0x41,
            "conn-qa-4291",
        );
        let worker_session = handshake(
            &mut hub,
            &worker_node_id,
            &worker_identity,
            &worker_noise,
            0x42,
            "conn-worker-4291",
        );
        let cloud_session = handshake(
            &mut hub,
            &cloud_node_id,
            &cloud_identity,
            &cloud_noise,
            0x43,
            "conn-cloud-4291",
        );

        Self {
            host_id: host_id.to_owned(),
            host_key_epoch: 1,
            hub,
            qa_session,
            worker_session,
            cloud_session,
            owner_device_id,
            qa_node_id,
            worker_node_id,
            cloud_node_id,
            host_identity,
            owner_identity,
            qa_identity,
            worker_identity,
            cloud_identity,
        }
    }

    pub fn sign_plan(&self, plan: &mut af_protocol::hybrid_worker::OwnerApprovedPlan) {
        let tx = af_protocol::hybrid_worker::owner_approved_plan_signing_transcript(plan).unwrap();
        plan.signature =
            af_protocol::RedactedBytes(self.owner_identity.sign(&tx).unwrap().to_vec());
    }

    pub fn sign_lease(&self, lease: &mut af_protocol::hybrid_worker::WorkerTaskLease) {
        let tx = af_protocol::hybrid_worker::worker_task_lease_signing_transcript(lease).unwrap();
        lease.pm_host_signature =
            af_protocol::RedactedBytes(self.host_identity.sign(&tx).unwrap().to_vec());
    }

    pub fn sign_qa_caps(&self, caps: &mut af_protocol::hybrid_worker::SignedWorkerCapabilities) {
        let tx = af_protocol::hybrid_worker::worker_capabilities_signing_transcript(caps).unwrap();
        caps.signature = af_protocol::RedactedBytes(self.qa_identity.sign(&tx).unwrap().to_vec());
    }

    pub fn sign_worker_caps(
        &self,
        caps: &mut af_protocol::hybrid_worker::SignedWorkerCapabilities,
    ) {
        let tx = af_protocol::hybrid_worker::worker_capabilities_signing_transcript(caps).unwrap();
        caps.signature =
            af_protocol::RedactedBytes(self.worker_identity.sign(&tx).unwrap().to_vec());
    }

    pub fn sign_cloud_caps(&self, caps: &mut af_protocol::hybrid_worker::SignedCloudCapabilities) {
        let tx = af_protocol::hybrid_worker::cloud_capabilities_signing_transcript(caps).unwrap();
        caps.signature =
            af_protocol::RedactedBytes(self.cloud_identity.sign(&tx).unwrap().to_vec());
    }

    pub fn sign_cloud_plan(&self, plan: &mut af_protocol::hybrid_worker::OwnerApprovedCloudPlan) {
        let tx =
            af_protocol::hybrid_worker::owner_approved_cloud_plan_signing_transcript(plan).unwrap();
        plan.signature =
            af_protocol::RedactedBytes(self.owner_identity.sign(&tx).unwrap().to_vec());
    }

    pub fn sign_cloud_lease(&self, lease: &mut af_protocol::hybrid_worker::CloudWebTaskLease) {
        let tx =
            af_protocol::hybrid_worker::cloud_web_task_lease_signing_transcript(lease).unwrap();
        lease.pm_host_signature =
            af_protocol::RedactedBytes(self.host_identity.sign(&tx).unwrap().to_vec());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::auth::{
        AuthConfig, AuthVerifiers, IngressMode, authorize_request_with_verifiers_and_mode,
    };
    use af_protocol::{
        ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_PROTOCOL_NAME, REMOTE_PROTOCOL_VERSION,
        REMOTE_X25519_KEY_LEN, RedactedArray, RedactedBytes, RemoteResumePayload,
    };
    use af_remote_secure::{
        HostPin, IdentityKeypair, NoiseInitiator, auth_signing_transcript,
        resume_signing_transcript,
    };
    use http::Request;

    struct TestFixture {
        host_noise: NoiseStaticKeypair,
        host_identity: IdentityKeypair,
        device_noise: NoiseStaticKeypair,
        device_identity: IdentityKeypair,
        hub: EncryptedRemoteSessionHub,
    }

    impl TestFixture {
        fn new(enabled: bool, scope: &str, allowed_project_ids: Vec<&str>, now_ms: u64) -> Self {
            let host_noise = NoiseStaticKeypair::generate().unwrap();
            let host_identity = IdentityKeypair::generate().unwrap();
            let device_noise = NoiseStaticKeypair::generate().unwrap();
            let device_identity = IdentityKeypair::generate().unwrap();
            let config = if enabled {
                EncryptedRemoteConfig::opt_in_enabled("host-seoul-1", 1)
            } else {
                EncryptedRemoteConfig::disabled("host-seoul-1", 1)
            };
            let registry = DeviceApprovalRegistry::new("host-seoul-1".to_owned(), 1).unwrap();
            let ticket_key = ResumptionTicketKey::generate().unwrap();
            let issuer = ResumptionTicketIssuer::new(
                "host-seoul-1".to_owned(),
                ticket_key,
                af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
            )
            .unwrap();
            let mut hub = EncryptedRemoteSessionHub::new(config, registry, issuer);
            let record = ApprovedDeviceRecord {
                device_id: "dev-phone-1".to_owned(),
                device_key_epoch: 1,
                device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
                device_noise_pubkey: RedactedArray(*device_noise.public_key()),
                key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
                permission_scope: scope.to_owned(),
                can_approve_enrollments: false,
                project_scope_restricted: !allowed_project_ids.is_empty(),
                allowed_project_ids: allowed_project_ids.into_iter().map(str::to_owned).collect(),
                approved_by: "qr:test-invite".to_owned(),
                approved_at_ms: now_ms,
                expires_at_ms: None,
                revoked_at_ms: None,
            };
            hub.seed_approved_device(record).unwrap();
            Self {
                host_noise,
                host_identity,
                device_noise,
                device_identity,
                hub,
            }
        }

        fn host_pin(&self) -> HostPin {
            HostPin::new(
                "host-seoul-1".to_owned(),
                1,
                self.host_identity.public_key(),
                *self.host_noise.public_key(),
            )
            .unwrap()
        }

        fn new_with_expiry(
            enabled: bool,
            scope: &str,
            allowed_project_ids: Vec<&str>,
            now_ms: u64,
            expires_at_ms: Option<u64>,
            max_active_connections: usize,
        ) -> Self {
            let host_noise = NoiseStaticKeypair::generate().unwrap();
            let host_identity = IdentityKeypair::generate().unwrap();
            let device_noise = NoiseStaticKeypair::generate().unwrap();
            let device_identity = IdentityKeypair::generate().unwrap();
            let mut config = if enabled {
                EncryptedRemoteConfig::opt_in_enabled("host-seoul-1", 1)
            } else {
                EncryptedRemoteConfig::disabled("host-seoul-1", 1)
            };
            config.max_active_connections = max_active_connections;
            let registry = DeviceApprovalRegistry::new("host-seoul-1".to_owned(), 1).unwrap();
            let ticket_key = ResumptionTicketKey::generate().unwrap();
            let issuer = ResumptionTicketIssuer::new(
                "host-seoul-1".to_owned(),
                ticket_key,
                af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
            )
            .unwrap();
            let mut hub = EncryptedRemoteSessionHub::new(config, registry, issuer);
            let record = ApprovedDeviceRecord {
                device_id: "dev-phone-1".to_owned(),
                device_key_epoch: 1,
                device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
                device_noise_pubkey: RedactedArray(*device_noise.public_key()),
                key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
                permission_scope: scope.to_owned(),
                can_approve_enrollments: false,
                project_scope_restricted: !allowed_project_ids.is_empty(),
                allowed_project_ids: allowed_project_ids.into_iter().map(str::to_owned).collect(),
                approved_by: "qr:test-invite".to_owned(),
                approved_at_ms: now_ms,
                expires_at_ms,
                revoked_at_ms: None,
            };
            hub.seed_approved_device(record).unwrap();
            Self {
                host_noise,
                host_identity,
                device_noise,
                device_identity,
                hub,
            }
        }

        fn connect_with_transports(
            &mut self,
            host_mode: HostMode,
            connection_id: &str,
            generation: u64,
            session_id_byte: u8,
            now_ms: u64,
        ) -> Result<
            (
                UnauthenticatedTransport,
                RemoteChannelHandle,
                VerifiedRemoteSession,
                ChannelCancellation,
            ),
            RemoteIngressError,
        > {
            let mut initiator = NoiseInitiator::new(&self.device_noise, self.host_pin()).unwrap();
            let msg1 = initiator.write_msg1().unwrap();
            let session_id = [session_id_byte; REMOTE_SESSION_ID_LEN];
            let pending = self.hub.begin_handshake(
                host_mode,
                &self.host_noise,
                &msg1,
                session_id,
                connection_id.to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )?;
            let (client_transport, client_hash) = initiator
                .read_msg2(
                    &pending.msg2,
                    session_id,
                    1,
                    now_ms / 1_000,
                    RekeyPolicy::default(),
                )
                .unwrap();
            assert_eq!(client_hash, *pending.handshake_hash());
            let challenge = [0x42u8; REMOTE_CHALLENGE_LEN];
            let mut auth_payload = RemoteAuthPayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: "host-seoul-1".to_owned(),
                host_key_epoch: 1,
                device_id: "dev-phone-1".to_owned(),
                device_key_epoch: 1,
                noise_handshake_hash: RedactedArray(client_hash),
                connection_id: connection_id.to_owned(),
                session_generation: generation,
                challenge: RedactedArray(challenge),
                expires_at_ms: now_ms + 30_000,
                signature: RedactedBytes(Vec::new()),
            };
            let transcript = auth_signing_transcript(&auth_payload).unwrap();
            auth_payload.signature =
                RedactedBytes(self.device_identity.sign(&transcript).unwrap().to_vec());
            let (server_handle, session, cancel) = self.hub.finish_auth_handshake(
                host_mode,
                pending,
                &auth_payload,
                &challenge,
                now_ms,
            )?;
            Ok((client_transport, server_handle, session, cancel))
        }

        fn connect(
            &mut self,
            host_mode: HostMode,
            connection_id: &str,
            generation: u64,
            session_id_byte: u8,
            now_ms: u64,
        ) -> Result<(VerifiedRemoteSession, ChannelCancellation), RemoteIngressError> {
            let (_client, _server, session, cancel) = self.connect_with_transports(
                host_mode,
                connection_id,
                generation,
                session_id_byte,
                now_ms,
            )?;
            Ok((session, cancel))
        }

        fn resume(
            &mut self,
            host_mode: HostMode,
            connection_id: &str,
            session_id_byte: u8,
            ticket: RemoteResumptionTicketEnvelope,
            activate_immediately: bool,
            now_ms: u64,
        ) -> Result<(VerifiedRemoteSession, ChannelCancellation), RemoteIngressError> {
            let mut initiator = NoiseInitiator::new(&self.device_noise, self.host_pin()).unwrap();
            let msg1 = initiator.write_msg1().unwrap();
            let session_id = [session_id_byte; REMOTE_SESSION_ID_LEN];
            let pending = self.hub.begin_handshake(
                host_mode,
                &self.host_noise,
                &msg1,
                session_id,
                connection_id.to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )?;
            let (mut client_transport, client_hash) = initiator
                .read_msg2(
                    &pending.msg2,
                    session_id,
                    1,
                    now_ms / 1_000,
                    RekeyPolicy::default(),
                )
                .unwrap();
            let mut payload = RemoteResumePayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: "host-seoul-1".to_owned(),
                host_key_epoch: 1,
                device_id: "dev-phone-1".to_owned(),
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
                ticket,
                last_client_seq: 1,
                last_server_seq: 2,
                noise_handshake_hash: RedactedArray(client_hash),
                signature: RedactedBytes(Vec::new()),
            };
            let transcript = resume_signing_transcript(&payload).unwrap();
            payload.signature =
                RedactedBytes(self.device_identity.sign(&transcript).unwrap().to_vec());
            let encoded = payload.encode().unwrap();
            let ciphertext = client_transport
                .encrypt_control_frame(RemoteFrameKind::Resume, &encoded, now_ms / 1_000)
                .unwrap();
            let (_server_transport, session, _verified_ticket, cancel) =
                self.hub.finish_resume_handshake(
                    host_mode,
                    pending,
                    &ciphertext,
                    activate_immediately,
                    now_ms,
                )?;
            Ok((session, cancel))
        }
    }

    #[test]
    fn disabled_by_default_and_rejects_handshake() {
        let mut fx = TestFixture::new(false, REMOTE_SCOPE_MOBILE_READONLY, vec!["proj-a"], 1_000);
        assert!(!fx.hub.is_enabled());
        let err = fx
            .connect(HostMode::Normal, "conn-1", 1, 1, 1_000)
            .unwrap_err();
        assert_eq!(err, RemoteIngressError::Disabled);
        assert_eq!(err.status_code(), StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(REMOTE_PROTOCOL_NAME, "nara-remote-v1");
    }

    #[test]
    fn quarantine_and_adopting_reject_registration_and_tunnel_requests_fail_closed() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        for mode in [HostMode::Quarantine, HostMode::Adopting] {
            let reg_err = fx.connect(mode, "conn-q", 1, 2, 1_000).unwrap_err();
            assert_eq!(reg_err.status_code(), StatusCode::SERVICE_UNAVAILABLE);
            assert!(matches!(
                reg_err,
                RemoteIngressError::HostQuarantined | RemoteIngressError::HostAdopting
            ));
        }

        let (session, _cancel) = fx
            .connect(HostMode::Normal, "conn-ok", 1, 3, 1_000)
            .unwrap();
        let read_open = TunnelHttpOpen {
            method: "GET".to_owned(),
            target: "/api/health".to_owned(),
            headers: vec![],
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::Quarantine, &read_open, 1_000)
                .unwrap_err(),
            RemoteIngressError::HostQuarantined
        );
        assert_eq!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::Adopting, &read_open, 1_000)
                .unwrap_err(),
            RemoteIngressError::HostAdopting
        );
        assert!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::BootHold, &read_open, 1_000)
                .is_ok()
        );
        let write_open = TunnelHttpOpen {
            method: "POST".to_owned(),
            target: "/api/sessions".to_owned(),
            headers: vec![],
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::BootHold, &write_open, 1_000)
                .unwrap_err(),
            RemoteIngressError::HostBootHold
        );
        assert_eq!(
            fx.connect(HostMode::BootHold, "conn-bh", 2, 4, 1_000)
                .unwrap_err(),
            RemoteIngressError::HostBootHold
        );
    }

    #[test]
    fn rejects_all_denied_routes_unknown_paths_connect_absolute_urls_and_traversal() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _cancel) = fx.connect(HostMode::Normal, "conn-1", 1, 5, 1_000).unwrap();
        for (method, target) in [
            ("GET", "/mcp"),
            ("POST", "/mcp/call"),
            ("GET", "/runner/status"),
            ("POST", "/api/shutdown"),
            ("GET", "/api/secrets"),
            ("GET", "/api/secrets/key-1"),
            ("GET", "/api/network"),
            ("PUT", "/api/network"),
            ("POST", "/api/network/password"),
            ("GET", "/api/files"),
            ("GET", "/api/files/secret"),
            ("GET", "/api/directories"),
            ("GET", "/api/fs/list"),
            ("POST", "/api/lsp/query"),
            ("GET", "/ws/pty"),
            ("GET", "/ws/browser-host"),
            ("GET", "/api/projects/proj-a/files/tree"),
            ("GET", "/api/unknown"),
            ("GET", "/brand-new-unregistered"),
            ("CONNECT", "/api/health"),
            ("GET", "http://127.0.0.1:4317/api/health"),
            ("GET", "https://attacker.example/api/health"),
            ("GET", "/api/sessions/../secrets"),
            ("GET", "/api/sessions/%2e%2e/secrets"),
            ("GET", "/api/sessions/.%2e/secrets"),
            ("GET", "/api/sessions/%252e%252e/secrets"),
            ("GET", "/api/sessions/%2fsecrets"),
            ("GET", "/api/health?token=install-secret"),
        ] {
            let open = TunnelHttpOpen {
                method: method.to_owned(),
                target: target.to_owned(),
                headers: vec![],
            };
            assert!(
                fx.hub
                    .authorize_tunnel_http_open(&session, HostMode::Normal, &open, 1_000)
                    .is_err(),
                "expected {method} {target} to be rejected"
            );
        }
    }

    #[test]
    fn rejects_and_strips_forbidden_headers_and_never_grants_install_token_actor() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _cancel) = fx.connect(HostMode::Normal, "conn-1", 1, 6, 1_000).unwrap();
        assert_ne!(session.actor(), "desktop_owner:local-human");
        assert_eq!(session.actor(), "mobile:standard");

        for (name, value) in [
            ("Host", "127.0.0.1:4317"),
            ("Origin", "https://evil.example"),
            ("Cookie", "codeden_token_4317=secret"),
            ("Authorization", "Bearer install-token"),
            ("Forwarded", "for=1.2.3.4"),
            ("X-Forwarded-For", "127.0.0.1"),
            ("X-Forwarded-Host", "127.0.0.1:4317"),
            ("X-Forwarded-Proto", "https"),
            ("Connection", "keep-alive"),
            ("Transfer-Encoding", "chunked"),
            ("Tailscale-User-Login", "owner@example"),
        ] {
            let open = TunnelHttpOpen {
                method: "GET".to_owned(),
                target: "/api/health".to_owned(),
                headers: vec![(name.to_owned(), value.to_owned())],
            };
            let err = fx
                .hub
                .authorize_tunnel_http_open(&session, HostMode::Normal, &open, 1_000)
                .unwrap_err();
            assert_eq!(
                err.error_code(),
                ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE,
                "header {name} must be rejected"
            );
        }

        let mut map = HeaderMap::new();
        map.insert("x-forwarded-for", HeaderValue::from_static("1.2.3.4"));
        map.insert("cookie", HeaderValue::from_static("a=b"));
        map.insert("accept", HeaderValue::from_static("application/json"));
        let stripped = strip_forbidden_remote_headers(&mut map);
        assert_eq!(stripped.len(), 2);
        assert!(map.contains_key("accept"));
        assert!(!map.contains_key("cookie"));
        assert!(!map.contains_key("x-forwarded-for"));

        let owner_noise = NoiseStaticKeypair::generate().unwrap();
        let owner_identity = IdentityKeypair::generate().unwrap();
        let owner_rec = ApprovedDeviceRecord {
            device_id: "dev-owner-attempt".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*owner_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*owner_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: "owner".to_owned(),
            can_approve_enrollments: false,
            allowed_project_ids: vec![],
            project_scope_restricted: false,
            approved_by: "qr:test".to_owned(),
            approved_at_ms: 1_000,
            expires_at_ms: None,
            revoked_at_ms: None,
        };
        assert_eq!(
            fx.hub.seed_approved_device(owner_rec).unwrap_err(),
            RemoteIngressError::InvalidScope
        );
    }

    #[test]
    fn enforces_project_scope_and_auth_rs_ingress_mode_integration() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_READONLY, vec!["proj-a"], 1_000);
        let (session, _cancel) = fx.connect(HostMode::Normal, "conn-1", 1, 7, 1_000).unwrap();
        assert!(session.allows_project("proj-a"));
        assert!(!session.allows_project("proj-b"));

        let auth_cfg = AuthConfig::new("real-install-token".to_owned(), 4317, &[]);
        let mode = IngressMode::EncryptedRemote {
            session: session.clone(),
        };

        let ok_req = Request::builder()
            .method("GET")
            .uri("/api/projects/proj-a/sessions")
            .body(())
            .unwrap();
        let (ok_parts, _) = ok_req.into_parts();
        let live_check = |sess: &VerifiedRemoteSession, method: &Method| {
            fx.hub.verify_live_http_session(sess, method, 1_000)
        };
        let verifiers = AuthVerifiers {
            encrypted_remote_check: Some(&live_check),
            ..AuthVerifiers::default()
        };
        match authorize_request_with_verifiers_and_mode(
            &ok_parts,
            None,
            &auth_cfg,
            false,
            AuthVerifiers::default(),
            &mode,
        ) {
            AuthDecision::Respond(resp) => {
                assert_eq!(resp.status(), StatusCode::SERVICE_UNAVAILABLE);
            }
            _ => panic!("expected fail-closed without live hub verifier"),
        }
        match authorize_request_with_verifiers_and_mode(
            &ok_parts, None, &auth_cfg, false, verifiers, &mode,
        ) {
            AuthDecision::Allow {
                set_cookie,
                actor,
                decoded_path,
                ..
            } => {
                assert!(set_cookie.is_none());
                assert_eq!(actor, "mobile:readonly");
                assert_eq!(decoded_path, "/api/projects/proj-a/sessions");
            }
            _ => panic!("expected Allow"),
        }

        let denied_proj = Request::builder()
            .method("GET")
            .uri("/api/projects/proj-b/sessions")
            .body(())
            .unwrap();
        let (denied_parts, _) = denied_proj.into_parts();
        match authorize_request_with_verifiers_and_mode(
            &denied_parts,
            None,
            &auth_cfg,
            false,
            verifiers,
            &mode,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
            _ => panic!("expected 403"),
        }

        let mixed_query = Request::builder()
            .method("GET")
            .uri("/api/sessions?projectId=proj-a&projectId=proj-b")
            .body(())
            .unwrap();
        let (mixed_parts, _) = mixed_query.into_parts();
        match authorize_request_with_verifiers_and_mode(
            &mixed_parts,
            None,
            &auth_cfg,
            false,
            verifiers,
            &mode,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
            _ => panic!("expected 403"),
        }

        let auth_hdr_req = Request::builder()
            .method("GET")
            .uri("/api/health")
            .header("authorization", "Bearer real-install-token")
            .body(())
            .unwrap();
        let (auth_hdr_parts, _) = auth_hdr_req.into_parts();
        match authorize_request_with_verifiers_and_mode(
            &auth_hdr_parts,
            None,
            &auth_cfg,
            false,
            verifiers,
            &mode,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::FORBIDDEN),
            _ => panic!("expected 403"),
        }
    }

    #[test]
    fn validates_multiplexed_ws_and_sse_resume_cursors() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_READONLY, vec!["proj-a"], 1_000);
        let (session, _cancel) = fx.connect(HostMode::Normal, "conn-1", 1, 8, 1_000).unwrap();

        let ws_payload = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws?fromSeq=42".to_owned(),
            headers: vec![],
            from_seq: Some(42),
        })
        .unwrap();
        let ws_frame = RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 1, 1, ws_payload).unwrap();
        match fx
            .hub
            .parse_and_validate_inner_frame(&session, HostMode::Normal, &ws_frame, 1_000)
            .unwrap()
        {
            ValidatedTunnelFrame::WsOpen { from_seq, path, .. } => {
                assert_eq!(path, "/ws");
                assert_eq!(from_seq, Some(42));
            }
            other => panic!("expected WsOpen, got {other:?}"),
        }

        let bad_ws = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws/pty".to_owned(),
            headers: vec![],
            from_seq: None,
        })
        .unwrap();
        let bad_ws_frame = RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 2, 2, bad_ws).unwrap();
        assert!(
            fx.hub
                .parse_and_validate_inner_frame(&session, HostMode::Normal, &bad_ws_frame, 1_000)
                .is_err()
        );

        let ag_ui_payload = serde_json::to_vec(&TunnelSseOpen {
            target: "/api/ag-ui/bots/bot-1/stream".to_owned(),
            headers: vec![],
            last_event_id: Some("r:7,g:99".to_owned()),
        })
        .unwrap();
        let ag_ui_frame =
            RemoteInnerFrame::new(RemoteFrameKind::SseOpen, 0, 3, 3, ag_ui_payload).unwrap();
        match fx
            .hub
            .parse_and_validate_inner_frame(&session, HostMode::Normal, &ag_ui_frame, 1_000)
            .unwrap()
        {
            ValidatedTunnelFrame::SseOpen { cursor, .. } => {
                assert_eq!(
                    cursor,
                    SseResumeCursor::AgUi {
                        run_rowid: Some(7),
                        global_seq: Some(99),
                    }
                );
            }
            other => panic!("expected SseOpen, got {other:?}"),
        }

        let comp_payload = serde_json::to_vec(&TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream".to_owned(),
            headers: vec![],
            last_event_id: Some("g:123".to_owned()),
        })
        .unwrap();
        let comp_frame =
            RemoteInnerFrame::new(RemoteFrameKind::SseOpen, 0, 4, 4, comp_payload).unwrap();
        match fx
            .hub
            .parse_and_validate_inner_frame(&session, HostMode::Normal, &comp_frame, 1_000)
            .unwrap()
        {
            ValidatedTunnelFrame::SseOpen { cursor, .. } => {
                assert_eq!(cursor, SseResumeCursor::Global { global_seq: 123 });
            }
            other => panic!("expected SseOpen, got {other:?}"),
        }

        let bad_comp = serde_json::to_vec(&TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream".to_owned(),
            headers: vec![],
            last_event_id: Some("r:5,g:10".to_owned()),
        })
        .unwrap();
        let bad_comp_frame =
            RemoteInnerFrame::new(RemoteFrameKind::SseOpen, 0, 5, 5, bad_comp).unwrap();
        assert_eq!(
            fx.hub
                .parse_and_validate_inner_frame(&session, HostMode::Normal, &bad_comp_frame, 1_000)
                .unwrap_err()
                .error_code(),
            ENCRYPTED_REMOTE_INVALID_CURSOR_CODE
        );
    }

    #[test]
    fn fences_writes_from_superseded_connection_generation_with_409() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (gen1, _c1) = fx
            .connect(HostMode::Normal, "conn-g1", 1, 9, 1_000)
            .unwrap();
        let ws_open = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws".to_owned(),
            headers: vec![],
            from_seq: None,
        })
        .unwrap();
        let ws_open_frame =
            RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 1, 1, ws_open).unwrap();
        fx.hub
            .parse_and_validate_inner_frame(&gen1, HostMode::Normal, &ws_open_frame, 1_000)
            .unwrap();
        let ticket = fx.hub.issue_resume_ticket(&gen1, 1, 2, 1_000).unwrap();
        let (gen2, _c2) = fx
            .resume(HostMode::Normal, "conn-g2", 10, ticket, false, 1_500)
            .unwrap();
        assert_eq!(gen2.connection_generation(), 2);
        let active = fx
            .hub
            .activate_candidate_generation(&gen2, 1, 1_550)
            .unwrap();
        assert_eq!(active, 2);

        let write_open = TunnelHttpOpen {
            method: "POST".to_owned(),
            target: "/api/sessions".to_owned(),
            headers: vec![],
        };
        let stale_err = fx
            .hub
            .authorize_tunnel_http_open(&gen1, HostMode::Normal, &write_open, 1_600)
            .unwrap_err();
        assert_eq!(stale_err.status_code(), StatusCode::CONFLICT);
        assert_eq!(
            stale_err.error_code(),
            ENCRYPTED_REMOTE_STALE_GENERATION_CODE
        );
        let stale_data =
            RemoteInnerFrame::new(RemoteFrameKind::WsText, 0, 1, 2, b"hello".to_vec()).unwrap();
        assert_eq!(
            fx.hub
                .parse_and_validate_inner_frame(&gen1, HostMode::Normal, &stale_data, 1_600)
                .unwrap_err()
                .status_code(),
            StatusCode::CONFLICT
        );
        assert!(
            fx.hub
                .authorize_tunnel_http_open(&gen2, HostMode::Normal, &write_open, 1_600)
                .is_ok()
        );
    }

    #[test]
    fn device_revoked_atomically_tears_down_all_channels_and_tickets_while_transport_lost_preserves_trust()
     {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (s1, e2ee_cancel) = fx
            .connect(HostMode::Normal, "conn-1", 1, 11, 1_000)
            .unwrap();
        let ticket_keep = fx.hub.issue_resume_ticket(&s1, 1, 2, 1_000).unwrap();
        let lost = fx.hub.disconnect_transport("conn-1").unwrap();
        assert_eq!(lost.reason, DisconnectReason::TransportLost);
        assert!(!lost.device_revoked);
        assert!(!lost.server_work_aborted);
        assert!(e2ee_cancel.is_cancelled());
        assert_eq!(
            fx.hub
                .registry()
                .get("dev-phone-1")
                .unwrap()
                .device_key_epoch,
            1
        );

        let (s2, e2ee2) = fx
            .resume(HostMode::Normal, "conn-2", 12, ticket_keep, true, 2_000)
            .unwrap();
        let ws_cancel = fx
            .hub
            .register_channel("conn-2", ChannelKind::WebSocket, "ws-1".to_owned())
            .unwrap();
        let sse_cancel = fx
            .hub
            .register_channel("conn-2", ChannelKind::Sse, "sse-1".to_owned())
            .unwrap();
        let surf_cancel = fx
            .hub
            .register_channel("conn-2", ChannelKind::LiveSurface, "surf-1".to_owned())
            .unwrap();
        let ticket_revoked = fx.hub.issue_resume_ticket(&s2, 2, 3, 2_000).unwrap();
        let abort_sig = fx.hub.user_abort_signal(&s2, "user_pressed_stop");
        assert_eq!(abort_sig.reason, DisconnectReason::UserAbort);
        assert!(abort_sig.server_abort_requested);
        assert!(!abort_sig.device_revoked);

        let report = fx.hub.revoke_device("dev-phone-1", 3_000).unwrap();
        assert_eq!(report.invalidation.new_device_key_epoch, 2);
        assert_eq!(report.cancelled_e2ee, 1);
        assert_eq!(report.cancelled_ws, 1);
        assert_eq!(report.cancelled_sse, 1);
        assert_eq!(report.cancelled_live_surface, 1);
        assert_eq!(report.invalidated_tickets, 1);
        assert!(report.transport_closed);
        assert!(e2ee2.is_cancelled());
        assert!(ws_cancel.is_cancelled());
        assert!(sse_cancel.is_cancelled());
        assert!(surf_cancel.is_cancelled());
        assert_eq!(fx.hub.active_session_count(), 0);
        assert_eq!(
            fx.hub.verify_session_trust(&s2, 3_100).unwrap_err(),
            RemoteIngressError::SessionClosed
        );
        let resume_err = fx
            .resume(HostMode::Normal, "conn-3", 13, ticket_revoked, true, 3_100)
            .unwrap_err();
        assert!(matches!(
            resume_err,
            RemoteIngressError::DeviceRevoked | RemoteIngressError::HandshakeFailed(_)
        ));
        assert_eq!(fx.hub.active_generation("dev-phone-1"), None);
        assert!(fx.hub.check_write_generation(&s2).is_err());
        assert_eq!(REMOTE_X25519_KEY_LEN, 32);
    }

    #[test]
    fn rejects_revoked_expired_stale_gen_and_tampered_http_requests_via_live_hub() {
        let mut fx = TestFixture::new_with_expiry(
            true,
            REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a"],
            1_000,
            Some(5_000),
            64,
        );
        let (gen1, _) = fx
            .connect(HostMode::Normal, "conn-live-1", 1, 21, 1_000)
            .unwrap();
        let auth_cfg = AuthConfig::new("real-install-token".to_owned(), 4317, &[]);
        let req = Request::builder()
            .method("GET")
            .uri("/api/projects/proj-a/sessions")
            .body(())
            .unwrap();
        let (parts, _) = req.into_parts();

        let mode1 = IngressMode::EncryptedRemote {
            session: gen1.clone(),
        };
        let check_ok = |sess: &VerifiedRemoteSession, method: &Method| {
            fx.hub.verify_live_http_session(sess, method, 2_000)
        };
        assert!(matches!(
            authorize_request_with_verifiers_and_mode(
                &parts,
                None,
                &auth_cfg,
                false,
                AuthVerifiers {
                    encrypted_remote_check: Some(&check_ok),
                    ..AuthVerifiers::default()
                },
                &mode1,
            ),
            AuthDecision::Allow { .. }
        ));

        let mut tampered = gen1.clone();
        tampered.noise_handshake_hash[0] ^= 0xff;
        let tampered_mode = IngressMode::EncryptedRemote { session: tampered };
        match authorize_request_with_verifiers_and_mode(
            &parts,
            None,
            &auth_cfg,
            false,
            AuthVerifiers {
                encrypted_remote_check: Some(&check_ok),
                ..AuthVerifiers::default()
            },
            &tampered_mode,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
            _ => panic!("tampered session must be rejected"),
        }

        let check_expired = |sess: &VerifiedRemoteSession, method: &Method| {
            fx.hub.verify_live_http_session(sess, method, 5_000)
        };
        match authorize_request_with_verifiers_and_mode(
            &parts,
            None,
            &auth_cfg,
            false,
            AuthVerifiers {
                encrypted_remote_check: Some(&check_expired),
                ..AuthVerifiers::default()
            },
            &mode1,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
            _ => panic!("expired device must be rejected"),
        }

        let ticket = fx.hub.issue_resume_ticket(&gen1, 1, 2, 2_000).unwrap();
        let (gen2, _) = fx
            .resume(HostMode::Normal, "conn-live-2", 22, ticket, true, 2_500)
            .unwrap();
        let check_stale = |sess: &VerifiedRemoteSession, method: &Method| {
            fx.hub.verify_live_http_session(sess, method, 2_600)
        };
        match authorize_request_with_verifiers_and_mode(
            &parts,
            None,
            &auth_cfg,
            false,
            AuthVerifiers {
                encrypted_remote_check: Some(&check_stale),
                ..AuthVerifiers::default()
            },
            &mode1,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::CONFLICT),
            _ => panic!("superseded generation must be rejected"),
        }

        fx.hub.revoke_device("dev-phone-1", 3_000).unwrap();
        assert_eq!(fx.hub.active_generation("dev-phone-1"), None);
        assert!(fx.hub.check_write_generation(&gen2).is_err());
        let mode2 = IngressMode::EncryptedRemote { session: gen2 };
        let check_revoked = |sess: &VerifiedRemoteSession, method: &Method| {
            fx.hub.verify_live_http_session(sess, method, 3_100)
        };
        match authorize_request_with_verifiers_and_mode(
            &parts,
            None,
            &auth_cfg,
            false,
            AuthVerifiers {
                encrypted_remote_check: Some(&check_revoked),
                ..AuthVerifiers::default()
            },
            &mode2,
        ) {
            AuthDecision::Respond(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
            _ => panic!("revoked device must be rejected"),
        }
    }

    #[test]
    fn propagates_project_scope_for_mobile_and_desktop_attach_and_checks_json_body() {
        let mut mobile_fx =
            TestFixture::new(true, REMOTE_SCOPE_MOBILE_READONLY, vec!["proj-a"], 1_000);
        let (mobile_session, _) = mobile_fx
            .connect(HostMode::Normal, "conn-m", 1, 23, 1_000)
            .unwrap();
        assert_eq!(
            mobile_session.recall_project_scope(),
            RecallProjectScope::Projects(vec!["proj-a".to_owned()])
        );

        let mut desktop_fx =
            TestFixture::new(true, REMOTE_SCOPE_DESKTOP_ATTACH, vec!["proj-a"], 1_000);
        let (desktop_session, _) = desktop_fx
            .connect(HostMode::Normal, "conn-d", 1, 24, 1_000)
            .unwrap();
        assert_eq!(
            desktop_session.recall_project_scope(),
            RecallProjectScope::Projects(vec!["proj-a".to_owned()])
        );

        assert!(enforce_body_project_scope(&desktop_session, br#"{"projectId":"proj-a"}"#).is_ok());
        assert_eq!(
            enforce_body_project_scope(&desktop_session, br#"{"projectId":"proj-b"}"#).unwrap_err(),
            RemoteIngressError::ProjectScopeDenied
        );
        assert_eq!(
            enforce_body_project_scope(
                &desktop_session,
                br#"{"target":{"projectIds":["proj-a","proj-b"]}}"#
            )
            .unwrap_err(),
            RemoteIngressError::ProjectScopeDenied
        );
    }

    #[test]
    fn rejects_double_slash_trailing_slash_percent_query_unregistered_subpaths_and_tailscale_prefix()
     {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _) = fx
            .connect(HostMode::Normal, "conn-1", 1, 25, 1_000)
            .unwrap();

        for (method, target) in [
            ("GET", "/api//health"),
            ("GET", "/api/sessions//s1"),
            ("POST", "/api/shutdown/"),
            ("GET", "/api/secrets/"),
            ("GET", "/api/sessions/s1/agent-config/loaded/"),
            ("GET", "/api/sessions?%70rojectId=proj-b"),
            ("GET", "/api/health?%74oken=install-secret"),
            ("GET", "/api/health/debug"),
            ("GET", "/api/sessions/s1/unknown/deep"),
            ("POST", "/api/health"),
            ("DELETE", "/api/sessions/s1/messages"),
            ("GET", "/api/projects/proj-a/secret-export"),
        ] {
            let open = TunnelHttpOpen {
                method: method.to_owned(),
                target: target.to_owned(),
                headers: vec![],
            };
            assert!(
                fx.hub
                    .authorize_tunnel_http_open(&session, HostMode::Normal, &open, 1_000)
                    .is_err(),
                "expected {method} {target} to be rejected"
            );
        }

        let ws_open = TunnelWsOpen {
            target: "/ws?from%53eq=999".to_owned(),
            headers: vec![],
            from_seq: Some(1),
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_ws_open(&session, HostMode::Normal, &ws_open, 1_000)
                .unwrap_err()
                .error_code(),
            ENCRYPTED_REMOTE_INVALID_CURSOR_CODE
        );

        let ts_hdr = TunnelHttpOpen {
            method: "GET".to_owned(),
            target: "/api/health".to_owned(),
            headers: vec![("Tailscale-User-Id".to_owned(), "12345".to_owned())],
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::Normal, &ts_hdr, 1_000)
                .unwrap_err()
                .error_code(),
            ENCRYPTED_REMOTE_FORBIDDEN_HEADER_CODE
        );
    }

    #[test]
    fn rejects_duplicate_connection_id_and_connection_limit_in_begin_and_finish() {
        let mut fx = TestFixture::new_with_expiry(
            true,
            REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a"],
            1_000,
            None,
            1,
        );
        let (s1, _) = fx
            .connect(HostMode::Normal, "conn-dup", 1, 26, 1_000)
            .unwrap();
        let dup_err = fx
            .connect(HostMode::Normal, "conn-dup", 2, 27, 1_000)
            .unwrap_err();
        assert_eq!(
            dup_err,
            RemoteIngressError::InvalidFrame("duplicate_connection_id".to_owned())
        );
        assert!(fx.hub.verify_session_trust(&s1, 1_000).is_ok());

        let limit_err = fx
            .connect(HostMode::Normal, "conn-second", 2, 28, 1_000)
            .unwrap_err();
        assert_eq!(limit_err, RemoteIngressError::ConnectionLimitReached);

        let (_client, handle, _s1_again, _) = {
            let mut fx2 =
                TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
            let (s_live, _) = fx2
                .connect(HostMode::Normal, "conn-reg-dup", 1, 29, 1_000)
                .unwrap();
            let (_c, h, _s_other, _) = fx2
                .connect_with_transports(HostMode::Normal, "conn-other", 2, 30, 1_000)
                .unwrap();
            assert_eq!(
                fx2.hub.register_session(s_live, h.clone()).unwrap_err(),
                RemoteIngressError::InvalidFrame("duplicate_connection_id".to_owned())
            );
            (_c, h, _s_other, ())
        };
        assert!(!handle.is_closed());
    }

    #[test]
    fn enforces_stream_state_machine_sse_last_event_id_reconciliation_and_replay_rejection() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _) = fx
            .connect(HostMode::Normal, "conn-stream", 1, 31, 1_000)
            .unwrap();

        let unopened_http =
            RemoteInnerFrame::new(RemoteFrameKind::HttpData, 0, 10, 1, b"x".to_vec()).unwrap();
        assert_eq!(
            fx.hub
                .parse_and_validate_inner_frame(&session, HostMode::Normal, &unopened_http, 1_000)
                .unwrap_err(),
            RemoteIngressError::InvalidFrame("stream_not_open".to_owned())
        );

        let http_open = serde_json::to_vec(&TunnelHttpOpen {
            method: "POST".to_owned(),
            target: "/api/sessions".to_owned(),
            headers: vec![],
        })
        .unwrap();
        fx.hub
            .parse_and_validate_inner_frame(
                &session,
                HostMode::Normal,
                &RemoteInnerFrame::new(RemoteFrameKind::HttpOpen, 0, 11, 2, http_open.clone())
                    .unwrap(),
                1_000,
            )
            .unwrap();
        assert!(
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::HttpOpen, 0, 11, 3, http_open).unwrap(),
                    1_000,
                )
                .is_err()
        );
        assert!(
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::WsText, 0, 11, 4, b"bad".to_vec())
                        .unwrap(),
                    1_000,
                )
                .is_err()
        );
        fx.hub
            .parse_and_validate_inner_frame(
                &session,
                HostMode::Normal,
                &RemoteInnerFrame::new(RemoteFrameKind::HttpData, 0, 11, 5, b"{}".to_vec())
                    .unwrap(),
                1_000,
            )
            .unwrap();
        let replay =
            RemoteInnerFrame::new(RemoteFrameKind::HttpData, 0, 11, 5, b"{}".to_vec()).unwrap();
        assert_eq!(
            fx.hub
                .parse_and_validate_inner_frame(&session, HostMode::Normal, &replay, 1_000)
                .unwrap_err(),
            RemoteIngressError::InvalidFrame("replayed or duplicate sequence number".to_owned())
        );
        fx.hub
            .parse_and_validate_inner_frame(
                &session,
                HostMode::Normal,
                &RemoteInnerFrame::new(RemoteFrameKind::End, 0, 11, 6, vec![]).unwrap(),
                1_000,
            )
            .unwrap();
        assert!(
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::HttpData, 0, 11, 7, b"{}".to_vec())
                        .unwrap(),
                    1_000,
                )
                .is_err()
        );

        let sse_match = TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream".to_owned(),
            headers: vec![("Last-Event-ID".to_owned(), "g:42".to_owned())],
            last_event_id: Some("g:42".to_owned()),
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_sse_open(&session, HostMode::Normal, &sse_match, 1_000)
                .unwrap()
                .3,
            SseResumeCursor::Global { global_seq: 42 }
        );
        let sse_mismatch = TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream".to_owned(),
            headers: vec![("Last-Event-ID".to_owned(), "g:99".to_owned())],
            last_event_id: Some("g:42".to_owned()),
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_sse_open(&session, HostMode::Normal, &sse_mismatch, 1_000)
                .unwrap_err()
                .error_code(),
            ENCRYPTED_REMOTE_INVALID_CURSOR_CODE
        );
        let sse_dup_hdr = TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream".to_owned(),
            headers: vec![
                ("Last-Event-ID".to_owned(), "g:42".to_owned()),
                ("Last-Event-ID".to_owned(), "g:42".to_owned()),
            ],
            last_event_id: None,
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_sse_open(&session, HostMode::Normal, &sse_dup_hdr, 1_000)
                .unwrap_err()
                .error_code(),
            ENCRYPTED_REMOTE_INVALID_CURSOR_CODE
        );
        let sse_bad_hdr = TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream".to_owned(),
            headers: vec![("Last-Event-ID".to_owned(), "not-a-cursor".to_owned())],
            last_event_id: None,
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_sse_open(&session, HostMode::Normal, &sse_bad_hdr, 1_000)
                .unwrap_err()
                .error_code(),
            ENCRYPTED_REMOTE_INVALID_CURSOR_CODE
        );
    }

    #[test]
    fn real_transport_handle_tears_down_on_revoke_and_disconnect_and_fails_send_recv() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (mut client_t, server_handle, session, _) = fx
            .connect_with_transports(HostMode::Normal, "conn-tear-1", 1, 32, 1_000)
            .unwrap();
        let ct = client_t
            .encrypt_control_frame(RemoteFrameKind::Auth, b"hi", 1)
            .unwrap();
        assert_eq!(server_handle.decrypt_frame(&ct).unwrap().payload, b"hi");

        let lost = fx.hub.disconnect_transport("conn-tear-1").unwrap();
        assert_eq!(lost.reason, DisconnectReason::TransportLost);
        assert!(server_handle.is_closed());
        assert_eq!(
            server_handle
                .encrypt_frame(RemoteFrameKind::Ping, 0, 0, b"x", 2)
                .unwrap_err(),
            RemoteIngressError::SessionClosed
        );
        assert_eq!(
            server_handle.decrypt_frame(&ct).unwrap_err(),
            RemoteIngressError::SessionClosed
        );

        let ticket_fx = {
            let mut fx2 =
                TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
            let (mut c2, h2, _s2, _) = fx2
                .connect_with_transports(HostMode::Normal, "conn-tear-2", 1, 33, 1_000)
                .unwrap();
            let ct2 = c2
                .encrypt_control_frame(RemoteFrameKind::Auth, b"ok", 1)
                .unwrap();
            assert_eq!(h2.decrypt_frame(&ct2).unwrap().payload, b"ok");
            let report = fx2.hub.revoke_device("dev-phone-1", 2_000).unwrap();
            assert!(report.transport_closed);
            assert!(h2.is_closed());
            assert_eq!(
                h2.encrypt_frame(RemoteFrameKind::Ping, 0, 0, b"x", 2)
                    .unwrap_err(),
                RemoteIngressError::SessionClosed
            );
            assert_eq!(
                h2.decrypt_frame(&ct2).unwrap_err(),
                RemoteIngressError::SessionClosed
            );
            session
        };
        assert_eq!(ticket_fx.device_id(), "dev-phone-1");
    }

    #[test]
    fn closes_switch_account_aligns_projects_order_and_normalizes_trailing_slashes() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _) = fx
            .connect(HostMode::Normal, "conn-route", 1, 40, 1_000)
            .unwrap();

        let switch_open = TunnelHttpOpen {
            method: "POST".to_owned(),
            target: "/api/sessions/s1/switch-account".to_owned(),
            headers: vec![],
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::Normal, &switch_open, 1_000)
                .unwrap_err(),
            RemoteIngressError::ForbiddenRoute("unregistered_route")
        );

        for target in [
            "/api/sessions/s1/limit-resume/cancel",
            "/api/sessions/s1/limit-resume/change",
        ] {
            let allowed_open = TunnelHttpOpen {
                method: "POST".to_owned(),
                target: target.to_owned(),
                headers: vec![],
            };
            assert!(
                fx.hub
                    .authorize_tunnel_http_open(&session, HostMode::Normal, &allowed_open, 1_000)
                    .is_ok(),
                "expected POST {target} allowed for mobile:standard"
            );
            let get_open = TunnelHttpOpen {
                method: "GET".to_owned(),
                target: target.to_owned(),
                headers: vec![],
            };
            assert_eq!(
                fx.hub
                    .authorize_tunnel_http_open(&session, HostMode::Normal, &get_open, 1_000)
                    .unwrap_err(),
                RemoteIngressError::ForbiddenRoute("unregistered_route")
            );
            assert!(
                check_remote_route_policy(&Method::POST, target, REMOTE_SCOPE_MOBILE_READONLY)
                    .is_err()
            );
            assert!(
                check_remote_route_policy(&Method::POST, target, REMOTE_SCOPE_QA_NODE).is_err()
            );
        }
        assert!(
            check_remote_route_policy(
                &Method::POST,
                "/api/sessions/s1/limit-resume/other",
                REMOTE_SCOPE_MOBILE_STANDARD
            )
            .is_err()
        );

        let post_order = TunnelHttpOpen {
            method: "POST".to_owned(),
            target: "/api/projects/order".to_owned(),
            headers: vec![],
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::Normal, &post_order, 1_000)
                .unwrap_err(),
            RemoteIngressError::ForbiddenRoute("unregistered_route")
        );
        let put_order = TunnelHttpOpen {
            method: "PUT".to_owned(),
            target: "/api/projects/order".to_owned(),
            headers: vec![],
        };
        assert!(
            fx.hub
                .authorize_tunnel_http_open(&session, HostMode::Normal, &put_order, 1_000)
                .is_ok()
        );

        assert_eq!(
            parse_sse_last_event_id("/api/ag-ui/bots/bot-1/stream/", Some("g:5")).unwrap(),
            SseResumeCursor::AgUi {
                run_rowid: None,
                global_seq: Some(5)
            }
        );
        assert_eq!(
            parse_sse_last_event_id("/api/bots/bot-1/computer/stream/", Some("g:9")).unwrap(),
            SseResumeCursor::Global { global_seq: 9 }
        );
        let ws_open = TunnelWsOpen {
            target: "/ws/".to_owned(),
            headers: vec![],
            from_seq: None,
        };
        assert!(
            fx.hub
                .authorize_tunnel_ws_open(&session, HostMode::Normal, &ws_open, 1_000)
                .is_ok(),
            "expected /ws/ to be allowed"
        );
        let ws_live_open = TunnelWsOpen {
            target: "/ws/live-surface/".to_owned(),
            headers: vec![],
            from_seq: None,
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_ws_open(&session, HostMode::Normal, &ws_live_open, 1_000)
                .unwrap_err(),
            RemoteIngressError::ForbiddenRoute("ws_path_not_supported_over_tunnel")
        );

        assert_eq!(
            enforce_body_project_scope(&session, br#"{"project":{"projectId":"proj-b"}}"#)
                .unwrap_err(),
            RemoteIngressError::ProjectScopeDenied
        );
        assert_eq!(
            enforce_body_project_scope(&session, br#"{"projectIds":[{"projectId":"proj-b"}]}"#)
                .unwrap_err(),
            RemoteIngressError::ProjectScopeDenied
        );
    }

    #[test]
    fn cancels_superseded_subscriptions_and_rejects_stale_and_invalid_cutovers() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (gen1, _) = fx
            .connect(HostMode::Normal, "conn-sub-g1", 1, 41, 1_000)
            .unwrap();
        let ws_sub = fx
            .hub
            .register_session_subscription(&gen1, ChannelKind::WebSocket, "ws-1".to_owned(), 1_000)
            .unwrap();
        let sse_sub = fx
            .hub
            .register_session_subscription(&gen1, ChannelKind::Sse, "sse-1".to_owned(), 1_000)
            .unwrap();
        let dropped_sub = fx
            .hub
            .register_session_subscription(&gen1, ChannelKind::Sse, "sse-drop".to_owned(), 1_000)
            .unwrap();
        drop(dropped_sub);
        let _live_sub = fx
            .hub
            .register_session_subscription(&gen1, ChannelKind::Sse, "sse-live".to_owned(), 1_000)
            .unwrap();
        assert_eq!(
            fx.hub.sessions.get("conn-sub-g1").unwrap().channels.len(),
            3
        );

        assert!(ws_sub.is_active());
        assert!(sse_sub.is_active());

        let ticket = fx.hub.issue_resume_ticket(&gen1, 1, 2, 1_000).unwrap();
        let (gen2, _) = fx
            .resume(HostMode::Normal, "conn-sub-g2", 42, ticket, false, 1_500)
            .unwrap();

        assert_eq!(
            fx.hub
                .activate_candidate_generation(&gen1, 1, 1_510)
                .unwrap_err()
                .status_code(),
            StatusCode::CONFLICT
        );
        assert_eq!(
            fx.hub
                .activate_candidate_generation(&gen2, 2, 1_520)
                .unwrap_err()
                .status_code(),
            StatusCode::CONFLICT
        );
        fx.hub.device_coordinators.remove("dev-phone-1");
        assert_eq!(
            fx.hub
                .activate_candidate_generation(&gen1, 1, 1_530)
                .unwrap_err()
                .status_code(),
            StatusCode::CONFLICT
        );
        assert_eq!(fx.hub.active_generation("dev-phone-1"), None);

        assert_eq!(
            fx.hub
                .activate_candidate_generation(&gen2, 1, 1_550)
                .unwrap(),
            2
        );
        assert_eq!(
            ws_sub.end_reason(),
            Some(crate::auth::SessionEndReason::Revoked)
        );
        assert_eq!(
            sse_sub.end_reason(),
            Some(crate::auth::SessionEndReason::Revoked)
        );
        assert!(
            fx.hub
                .sessions
                .get("conn-sub-g1")
                .unwrap()
                .channels
                .is_empty()
        );
        assert_eq!(
            fx.hub
                .register_session_subscription(
                    &gen1,
                    ChannelKind::WebSocket,
                    "ws-2".to_owned(),
                    1_600
                )
                .err()
                .unwrap()
                .status_code(),
            StatusCode::CONFLICT
        );
    }

    #[test]
    fn closing_channel_handle_invalidates_session_trust_and_live_http_verification() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (_client, server_handle, session, _) = fx
            .connect_with_transports(HostMode::Normal, "conn-close", 1, 43, 1_000)
            .unwrap();
        assert!(
            fx.hub
                .verify_live_http_session(&session, &Method::GET, 1_000)
                .is_ok()
        );
        assert!(server_handle.close());
        assert_eq!(
            fx.hub.verify_session_trust(&session, 1_000).unwrap_err(),
            RemoteIngressError::SessionClosed
        );
        assert_eq!(
            fx.hub
                .verify_live_http_session(&session, &Method::GET, 1_000)
                .unwrap_err(),
            RemoteIngressError::SessionClosed
        );
    }

    #[test]
    fn rejects_body_on_get_head_and_bounds_open_and_closed_streams() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _) = fx
            .connect(HostMode::Normal, "conn-bounds", 1, 44, 1_000)
            .unwrap();
        let mut seq = 1u64;
        for (stream_id, method) in [(1u32, "GET"), (2u32, "HEAD")] {
            let open = serde_json::to_vec(&TunnelHttpOpen {
                method: method.to_owned(),
                target: "/api/health".to_owned(),
                headers: vec![],
            })
            .unwrap();
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::HttpOpen, 0, stream_id, seq, open)
                        .unwrap(),
                    1_000,
                )
                .unwrap();
            seq += 1;
            assert_eq!(
                fx.hub
                    .parse_and_validate_inner_frame(
                        &session,
                        HostMode::Normal,
                        &RemoteInnerFrame::new(
                            RemoteFrameKind::HttpData,
                            0,
                            stream_id,
                            seq,
                            b"{}".to_vec()
                        )
                        .unwrap(),
                        1_000,
                    )
                    .unwrap_err(),
                RemoteIngressError::InvalidFrame("invalid_stream_state".to_owned())
            );
            seq += 1;
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::End, 0, stream_id, seq, vec![])
                        .unwrap(),
                    1_000,
                )
                .unwrap();
            assert!(fx.hub.close_tunnel_stream("conn-bounds", stream_id));
            seq += 1;
        }

        let open_get = serde_json::to_vec(&TunnelHttpOpen {
            method: "GET".to_owned(),
            target: "/api/health".to_owned(),
            headers: vec![],
        })
        .unwrap();
        for i in 0..(MAX_CLOSED_STREAMS_PER_SESSION as u32 + 25) {
            let stream_id = 100 + i;
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(
                        RemoteFrameKind::HttpOpen,
                        0,
                        stream_id,
                        seq,
                        open_get.clone(),
                    )
                    .unwrap(),
                    1_000,
                )
                .unwrap();
            seq += 1;
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::End, 0, stream_id, seq, vec![])
                        .unwrap(),
                    1_000,
                )
                .unwrap();
            assert!(fx.hub.close_tunnel_stream("conn-bounds", stream_id));
            seq += 1;
        }
        let half_closed_stream = 9_999;
        fx.hub
            .parse_and_validate_inner_frame(
                &session,
                HostMode::Normal,
                &RemoteInnerFrame::new(
                    RemoteFrameKind::HttpOpen,
                    0,
                    half_closed_stream,
                    seq,
                    open_get.clone(),
                )
                .unwrap(),
                1_000,
            )
            .unwrap();
        seq += 1;
        fx.hub
            .parse_and_validate_inner_frame(
                &session,
                HostMode::Normal,
                &RemoteInnerFrame::new(RemoteFrameKind::End, 0, half_closed_stream, seq, vec![])
                    .unwrap(),
                1_000,
            )
            .unwrap();
        seq += 1;
        assert_eq!(fx.hub.open_stream_count(&session), 1);
        assert!(
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(
                        RemoteFrameKind::End,
                        0,
                        half_closed_stream,
                        seq,
                        vec![],
                    )
                    .unwrap(),
                    1_000,
                )
                .is_err()
        );
        seq += 1;
        fx.hub
            .parse_and_validate_inner_frame(
                &session,
                HostMode::Normal,
                &RemoteInnerFrame::new(RemoteFrameKind::Cancel, 0, half_closed_stream, seq, vec![])
                    .unwrap(),
                1_000,
            )
            .unwrap();
        seq += 1;
        let entry = fx.hub.sessions.get("conn-bounds").unwrap();
        assert_eq!(entry.open_stream_count(), 0);
        assert_eq!(entry.streams.len(), MAX_CLOSED_STREAMS_PER_SESSION);
        assert_eq!(
            entry.closed_stream_order.len(),
            MAX_CLOSED_STREAMS_PER_SESSION
        );

        for i in 0..MAX_OPEN_STREAMS_PER_SESSION as u32 {
            let stream_id = 10_000 + i;
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(
                        RemoteFrameKind::HttpOpen,
                        0,
                        stream_id,
                        seq,
                        open_get.clone(),
                    )
                    .unwrap(),
                    1_000,
                )
                .unwrap();
            seq += 1;
        }
        assert_eq!(
            fx.hub
                .parse_and_validate_inner_frame(
                    &session,
                    HostMode::Normal,
                    &RemoteInnerFrame::new(RemoteFrameKind::HttpOpen, 0, 20_000, seq, open_get,)
                        .unwrap(),
                    1_000,
                )
                .unwrap_err(),
            RemoteIngressError::InvalidFrame("stream_limit_reached".to_owned())
        );
    }

    #[test]
    fn normalizes_trailing_slash_on_ws_and_sse_open_paths_and_preserves_query() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _) = fx
            .connect(HostMode::Normal, "conn-norm-path", 1, 41, 1_000)
            .unwrap();

        let ws_open = TunnelWsOpen {
            target: "/ws/?fromSeq=7&client=ios".to_owned(),
            headers: vec![],
            from_seq: None,
        };
        let (ws_path, ws_query, _, ws_from_seq) = fx
            .hub
            .authorize_tunnel_ws_open(&session, HostMode::Normal, &ws_open, 1_000)
            .unwrap();
        assert_eq!(ws_path, "/ws");
        assert_eq!(ws_query.as_deref(), Some("fromSeq=7&client=ios"));
        assert_eq!(ws_from_seq, Some(7));

        let ws_live_open = TunnelWsOpen {
            target: "/ws/live-surface/?surfaceId=s1".to_owned(),
            headers: vec![],
            from_seq: None,
        };
        assert_eq!(
            fx.hub
                .authorize_tunnel_ws_open(&session, HostMode::Normal, &ws_live_open, 1_000)
                .unwrap_err(),
            RemoteIngressError::ForbiddenRoute("ws_path_not_supported_over_tunnel")
        );

        let sse_open = TunnelSseOpen {
            target: "/api/bots/bot-1/computer/stream/?projectId=proj-a".to_owned(),
            headers: vec![("Last-Event-ID".to_owned(), "g:12".to_owned())],
            last_event_id: None,
        };
        let (sse_path, sse_query, _, sse_cursor) = fx
            .hub
            .authorize_tunnel_sse_open(&session, HostMode::Normal, &sse_open, 1_000)
            .unwrap();
        assert_eq!(sse_path, "/api/bots/bot-1/computer/stream");
        assert_eq!(sse_query.as_deref(), Some("projectId=proj-a"));
        assert_eq!(sse_cursor, SseResumeCursor::Global { global_seq: 12 });

        let ws_frame = RemoteInnerFrame::new(
            RemoteFrameKind::WsOpen,
            0,
            101,
            1,
            serde_json::to_vec(&ws_open).unwrap(),
        )
        .unwrap();
        match fx
            .hub
            .parse_and_validate_inner_frame(&session, HostMode::Normal, &ws_frame, 1_000)
            .unwrap()
        {
            ValidatedTunnelFrame::WsOpen { path, query, .. } => {
                assert_eq!(path, "/ws");
                assert_eq!(query.as_deref(), Some("fromSeq=7&client=ios"));
            }
            other => panic!("expected WsOpen, got {other:?}"),
        }

        let sse_frame = RemoteInnerFrame::new(
            RemoteFrameKind::SseOpen,
            0,
            102,
            2,
            serde_json::to_vec(&sse_open).unwrap(),
        )
        .unwrap();
        match fx
            .hub
            .parse_and_validate_inner_frame(&session, HostMode::Normal, &sse_frame, 1_000)
            .unwrap()
        {
            ValidatedTunnelFrame::SseOpen { path, query, .. } => {
                assert_eq!(path, "/api/bots/bot-1/computer/stream");
                assert_eq!(query.as_deref(), Some("projectId=proj-a"));
            }
            other => panic!("expected SseOpen, got {other:?}"),
        }
    }

    #[test]
    fn rejected_ws_live_surface_opens_do_not_consume_stream_quota() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (session, _) = fx
            .connect(HostMode::Normal, "conn-ws-quota", 1, 42, 1_000)
            .unwrap();
        let live_payload = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws/live-surface?surfaceId=s1".to_owned(),
            headers: vec![],
            from_seq: None,
        })
        .unwrap();
        let other_payload = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws/unsupported".to_owned(),
            headers: vec![],
            from_seq: None,
        })
        .unwrap();

        let attempts = MAX_OPEN_STREAMS_PER_SESSION as u32 + 20;
        for i in 0..attempts {
            let payload = if i % 2 == 0 {
                live_payload.clone()
            } else {
                other_payload.clone()
            };
            let frame =
                RemoteInnerFrame::new(RemoteFrameKind::WsOpen, 0, 1 + i, 1 + i as u64, payload)
                    .unwrap();
            let err = fx
                .hub
                .parse_and_validate_inner_frame(&session, HostMode::Normal, &frame, 1_000)
                .unwrap_err();
            assert!(matches!(err, RemoteIngressError::ForbiddenRoute(_)));
        }

        let entry = fx.hub.sessions.get("conn-ws-quota").unwrap();
        assert_eq!(entry.open_stream_count(), 0);
        assert!(entry.streams.is_empty());
        assert!(entry.closed_stream_order.is_empty());

        let valid_payload = serde_json::to_vec(&TunnelWsOpen {
            target: "/ws?fromSeq=0".to_owned(),
            headers: vec![],
            from_seq: Some(0),
        })
        .unwrap();
        let valid_frame = RemoteInnerFrame::new(
            RemoteFrameKind::WsOpen,
            0,
            10_000,
            attempts as u64 + 1,
            valid_payload,
        )
        .unwrap();
        let validated = fx
            .hub
            .parse_and_validate_inner_frame(&session, HostMode::Normal, &valid_frame, 1_000)
            .unwrap();
        assert!(matches!(validated, ValidatedTunnelFrame::WsOpen { .. }));
        assert_eq!(fx.hub.open_stream_count(&session), 1);

        fx.hub.rollback_open_ws_stream(&session, 10_000);
        assert_eq!(fx.hub.open_stream_count(&session), 0);
    }

    #[test]
    fn qa_node_route_allowlist_matches_real_job_lifecycle_and_rejects_speculative_paths() {
        for (method, path) in [
            (Method::GET, "/api/health"),
            (Method::HEAD, "/api/health"),
            (Method::POST, "/api/qa-node/capabilities"),
            (Method::GET, "/api/qa-node/status"),
            (Method::GET, "/api/qa-node/leases"),
            (Method::GET, "/api/qa-node/leases/lease-1"),
            (Method::POST, "/api/qa-node/leases/lease-1/ack"),
            (Method::POST, "/api/qa-node/leases/lease-1/evidence"),
            (Method::POST, "/api/qa-node/leases/lease-1/result"),
            (Method::POST, "/api/qa-node/leases/lease-1/complete"),
            (Method::POST, "/api/qa-node/leases/lease-1/fail"),
            (Method::POST, "/api/qa-node/register"),
            (Method::POST, "/api/qa-node/heartbeat"),
            (Method::POST, "/api/qa-node/claim"),
            (Method::POST, "/api/qa-node/started"),
            (Method::POST, "/api/qa-node/report"),
            (Method::POST, "/api/qa-node/cancel-ack"),
            (Method::POST, "/api/qa-node/release"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/1/heartbeat"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/1/started"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/1/report"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/1/cancel-ack"),
            (Method::POST, "/api/qa-node/jobs/req-1/ios/2/release"),
            (
                Method::PUT,
                "/api/qa-node/jobs/req-1/android/1/artifacts/shot-1.png",
            ),
            (
                Method::PUT,
                "/api/qa-node/jobs/req-1/ios/3/artifacts/summary.json",
            ),
        ] {
            assert!(
                check_remote_route_policy(&method, path, REMOTE_SCOPE_QA_NODE).is_ok(),
                "expected {method} {path} allowed for qa:node"
            );
            for other_scope in [
                REMOTE_SCOPE_MOBILE_READONLY,
                REMOTE_SCOPE_MOBILE_STANDARD,
                REMOTE_SCOPE_DESKTOP_ATTACH,
                REMOTE_SCOPE_WORKER_BUILD,
            ] {
                if path == "/api/health" {
                    continue;
                }
                let err = check_remote_route_policy(&method, path, other_scope).unwrap_err();
                assert_eq!(
                    err.error_code(),
                    ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE,
                    "expected {method} {path} denied for {other_scope}"
                );
            }
        }

        for (method, path) in [
            (Method::POST, "/api/qa-node/status"),
            (Method::GET, "/api/qa-node/capabilities"),
            (Method::GET, "/api/qa-node/register"),
            (Method::GET, "/api/qa-node/heartbeat"),
            (Method::GET, "/api/qa-node/claim"),
            (Method::GET, "/api/qa-node/jobs"),
            (Method::POST, "/api/qa-node/jobs"),
            (Method::POST, "/api/qa-node/leases"),
            (Method::POST, "/api/qa-node/leases/lease-1"),
            (Method::GET, "/api/qa-node/leases/lease-1/result"),
            (Method::PUT, "/api/qa-node/leases/lease-1/evidence"),
            (Method::POST, "/api/qa-node/leases/../ack"),
            (Method::POST, "/api/qa-node/leases/lease-1/other"),
            (Method::GET, "/api/qa-node/requests"),
            (Method::POST, "/api/qa-node/requests"),
            (Method::GET, "/api/qa-node/jobs/req-1"),
            (Method::PUT, "/api/qa-node/jobs/req-1"),
            (Method::POST, "/api/qa-node/jobs/req-1/events"),
            (Method::POST, "/api/qa-node/jobs/req-1/evidence"),
            (Method::POST, "/api/qa-node/jobs/req-1/result"),
            (Method::POST, "/api/qa-node/jobs/req-1/complete"),
            (Method::POST, "/api/qa-node/jobs/req-1/fail"),
            (Method::POST, "/api/qa-node/jobs/req-1/ack"),
            (Method::GET, "/api/qa-node/jobs/req-1/android/1/report"),
            (Method::PUT, "/api/qa-node/jobs/req-1/android/1/report"),
            (
                Method::POST,
                "/api/qa-node/jobs/req-1/android/1/artifacts/shot-1.png",
            ),
            (
                Method::GET,
                "/api/qa-node/jobs/req-1/android/1/artifacts/shot-1.png",
            ),
            (Method::POST, "/api/qa-node/jobs/req-1/linux/1/started"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/0/started"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/01/started"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/+1/started"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/-1/started"),
            (Method::POST, "/api/qa-node/jobs/req-1/android/abc/started"),
            (
                Method::PUT,
                "/api/qa-node/jobs/req-1/android/1/artifacts/sub/nested.png",
            ),
            (Method::POST, "/api/qa-node/jobs/req-1/android/1/unknown"),
            (Method::POST, "/api/health"),
            (Method::GET, "/api/projects"),
            (Method::GET, "/api/qa/requests"),
            (Method::POST, "/api/qa/requests/req-1/approve"),
        ] {
            let err = check_remote_route_policy(&method, path, REMOTE_SCOPE_QA_NODE).unwrap_err();
            assert_eq!(
                err.error_code(),
                ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE,
                "expected {method} {path} denied for qa:node"
            );
        }
    }

    #[test]
    fn ws_ticket_route_is_denied_for_all_encrypted_remote_scopes() {
        for scope in [
            REMOTE_SCOPE_DESKTOP_ATTACH,
            REMOTE_SCOPE_MOBILE_STANDARD,
            REMOTE_SCOPE_MOBILE_READONLY,
            REMOTE_SCOPE_QA_NODE,
            REMOTE_SCOPE_WORKER_BUILD,
        ] {
            let err =
                check_remote_route_policy(&Method::POST, "/api/auth/ws-ticket", scope).unwrap_err();
            assert_eq!(err.status_code(), StatusCode::FORBIDDEN);
            assert_eq!(err.error_code(), ENCRYPTED_REMOTE_FORBIDDEN_ROUTE_CODE);
        }
    }

    #[test]
    fn session_closed_maps_to_non_revoked_remote_error_code() {
        assert_eq!(
            RemoteIngressError::SessionClosed.remote_error_code(),
            RemoteErrorCode::SessionClosed
        );
        assert_ne!(
            RemoteIngressError::SessionClosed.remote_error_code(),
            RemoteErrorCode::DeviceRevoked
        );
        assert_eq!(
            RemoteIngressError::DeviceRevoked.remote_error_code(),
            RemoteErrorCode::DeviceRevoked
        );
    }

    #[test]
    fn remote_channel_handle_is_closed_tracks_inner_transport_error_and_fails_trust() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_MOBILE_STANDARD, vec!["proj-a"], 1_000);
        let (_client, server_handle, session, _cancel) = fx
            .connect_with_transports(HostMode::Normal, "conn-inner-close", 1, 51, 1_000)
            .unwrap();
        assert!(!server_handle.is_closed());
        assert!(fx.hub.verify_session_trust(&session, 1_000).is_ok());

        let err = server_handle.decrypt_frame(b"corrupt").unwrap_err();
        assert!(matches!(err, RemoteIngressError::HandshakeFailed(_)));
        assert!(server_handle.is_closed());
        assert_eq!(
            fx.hub.verify_session_trust(&session, 1_000).unwrap_err(),
            RemoteIngressError::SessionClosed
        );
    }

    #[test]
    fn finish_encrypted_auth_frame_decrypts_verifies_and_rejects_bad_frames() {
        let mut fx = TestFixture::new(true, REMOTE_SCOPE_DESKTOP_ATTACH, vec!["proj-a"], 1_000);
        let now_ms = 1_000u64;
        let challenge = [0x77u8; REMOTE_CHALLENGE_LEN];

        let mut bad_init = NoiseInitiator::new(&fx.device_noise, fx.host_pin()).unwrap();
        let bad_msg1 = bad_init.write_msg1().unwrap();
        let bad_sid = [0x61u8; REMOTE_SESSION_ID_LEN];
        let bad_pending = fx
            .hub
            .begin_handshake(
                HostMode::Normal,
                &fx.host_noise,
                &bad_msg1,
                bad_sid,
                "conn-enc-bad-kind".to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let (mut bad_client, bad_hash) = bad_init
            .read_msg2(
                &bad_pending.msg2,
                bad_sid,
                1,
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let bad_ticket = fx
            .hub
            .ticket_issuer
            .issue_ticket(TicketIssueRequest {
                device_id: "dev-phone-1",
                host_key_epoch: 1,
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::DesktopAttach,
                client_seq: 0,
                server_seq: 0,
                now_ms,
            })
            .unwrap();
        let mut bad_resume = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-phone-1".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::DesktopAttach,
            ticket: bad_ticket,
            last_client_seq: 0,
            last_server_seq: 0,
            noise_handshake_hash: RedactedArray(bad_hash),
            signature: RedactedBytes(Vec::new()),
        };
        let bad_resume_transcript = resume_signing_transcript(&bad_resume).unwrap();
        bad_resume.signature = RedactedBytes(
            fx.device_identity
                .sign(&bad_resume_transcript)
                .unwrap()
                .to_vec(),
        );
        let bad_resume_encoded = bad_resume.encode().unwrap();
        let wrong_kind_frame = bad_client
            .encrypt_control_frame(RemoteFrameKind::Resume, &bad_resume_encoded, now_ms / 1_000)
            .unwrap();
        let wrong_err = match fx.hub.finish_encrypted_auth_frame(
            HostMode::Normal,
            bad_pending,
            &wrong_kind_frame,
            &challenge,
            now_ms,
        ) {
            Ok(_) => panic!("expected wrong frame kind to fail"),
            Err(err) => err,
        };
        assert!(matches!(wrong_err, RemoteIngressError::HandshakeFailed(_)));

        let mut init = NoiseInitiator::new(&fx.device_noise, fx.host_pin()).unwrap();
        let msg1 = init.write_msg1().unwrap();
        let sid = [0x62u8; REMOTE_SESSION_ID_LEN];
        let pending = fx
            .hub
            .begin_handshake(
                HostMode::Normal,
                &fx.host_noise,
                &msg1,
                sid,
                "conn-enc-ok".to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let (mut client_unauth, client_hash) = init
            .read_msg2(
                &pending.msg2,
                sid,
                1,
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        assert_eq!(client_hash, *pending.handshake_hash());
        let mut auth_payload = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-phone-1".to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(client_hash),
            connection_id: "conn-enc-ok".to_owned(),
            session_generation: 1,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth_payload).unwrap();
        auth_payload.signature =
            RedactedBytes(fx.device_identity.sign(&transcript).unwrap().to_vec());
        let encoded = auth_payload.encode().unwrap();
        let encrypted_auth = client_unauth
            .encrypt_control_frame(RemoteFrameKind::Auth, &encoded, now_ms / 1_000)
            .unwrap();
        let (server_handle, session, _cancel) = fx
            .hub
            .finish_encrypted_auth_frame(
                HostMode::Normal,
                pending,
                &encrypted_auth,
                &challenge,
                now_ms,
            )
            .unwrap();
        assert_eq!(session.connection_id(), "conn-enc-ok");
        assert_eq!(session.permission_scope(), REMOTE_SCOPE_DESKTOP_ATTACH);
        assert!(fx.hub.verify_session_trust(&session, now_ms).is_ok());

        let auth_ok = af_protocol::RemoteAuthOkPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-1".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-phone-1".to_owned(),
            device_key_epoch: 1,
            role: RemoteRole::DesktopAttach,
            allowed_project_ids: vec!["proj-a".to_owned()],
            project_scope_restricted: true,
            connection_generation: 1,
            server_seq: 0,
            resumption_ticket: None,
        };
        let encrypted_auth_ok = server_handle
            .encrypt_frame(
                RemoteFrameKind::AuthOk,
                0,
                0,
                &auth_ok.encode().unwrap(),
                now_ms / 1_000,
            )
            .unwrap();
        let (mut client_secure, parsed_ok) = client_unauth
            .complete_initiator_auth_ok(&encrypted_auth_ok, "host-seoul-1", 1, "dev-phone-1", 1)
            .unwrap();
        assert_eq!(parsed_ok.role(), RemoteRole::DesktopAttach);

        let ct = client_secure
            .encrypt_frame(
                RemoteFrameKind::HttpOpen,
                0,
                1,
                br#"{"method":"GET","target":"/api/health","headers":[]}"#,
                now_ms / 1_000,
            )
            .unwrap();
        let decrypted = server_handle.decrypt_frame(&ct).unwrap();
        assert_eq!(decrypted.header.kind, RemoteFrameKind::HttpOpen);
        assert_eq!(decrypted.header.stream_id, 1);
    }

    #[test]
    fn durable_hub_hydration_ticket_replay_and_revocation_survive_restart() {
        use af_desk_db::migrate::DeskDb;
        use af_remote_secure::{NoiseInitiator, resume_signing_transcript};

        let now_ms = 1_700_000_000_000u64;
        let host_id = "host-seoul-durable";
        let device_id = "dev-durable-1";
        let host_noise = NoiseStaticKeypair::generate().unwrap();
        let host_identity = IdentityKeypair::generate().unwrap();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        let ticket_key = ResumptionTicketKey::generate().unwrap();
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");

        db.ensure_remote_host_identity(
            host_id,
            1,
            Some(host_identity.public_key().as_bytes()),
            Some(host_noise.public_key()),
            now_ms,
        )
        .unwrap();
        let record = ApprovedDeviceRecord {
            device_id: device_id.to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*device_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: REMOTE_SCOPE_MOBILE_STANDARD.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: vec!["proj-a".to_owned()],
            approved_by: "qr:durable".to_owned(),
            approved_at_ms: now_ms.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        };
        db.upsert_approved_remote_device(host_id, &record, now_ms)
            .unwrap();

        let mut disabled_hub = EncryptedRemoteSessionHub::disabled(host_id, 1).unwrap();
        assert!(!disabled_hub.is_enabled());
        assert_eq!(
            disabled_hub
                .hydrate_from_durable_store(&db, now_ms)
                .unwrap(),
            1
        );
        assert!(!disabled_hub.is_enabled());

        let make_hub = || {
            let registry = DeviceApprovalRegistry::new(host_id.to_owned(), 1).unwrap();
            let issuer = ResumptionTicketIssuer::new(
                host_id.to_owned(),
                ticket_key.clone(),
                af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
            )
            .unwrap();
            EncryptedRemoteSessionHub::new(
                EncryptedRemoteConfig::opt_in_enabled(host_id, 1),
                registry,
                issuer,
            )
        };

        let pin = HostPin::new(
            host_id.to_owned(),
            1,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();

        let mut hub1 = make_hub();
        assert_eq!(hub1.hydrate_from_durable_store(&db, now_ms).unwrap(), 1);
        let mut init1 = NoiseInitiator::new(&device_noise, pin.clone()).unwrap();
        let msg1 = init1.write_msg1().unwrap();
        let sid1 = [0x41u8; REMOTE_SESSION_ID_LEN];
        let pending1 = hub1
            .begin_handshake(
                HostMode::Normal,
                &host_noise,
                &msg1,
                sid1,
                "conn-d1".to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let (_client1, hash1) = init1
            .read_msg2(
                &pending1.msg2,
                sid1,
                1,
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let challenge = [0x5au8; REMOTE_CHALLENGE_LEN];
        let mut auth_payload = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: host_id.to_owned(),
            host_key_epoch: 1,
            device_id: device_id.to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hash1),
            connection_id: "conn-d1".to_owned(),
            session_generation: 1,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let auth_tx = auth_signing_transcript(&auth_payload).unwrap();
        auth_payload.signature = RedactedBytes(device_identity.sign(&auth_tx).unwrap().to_vec());
        let (_h1, session1, _c1) = hub1
            .finish_auth_handshake(
                HostMode::Normal,
                pending1,
                &auth_payload,
                &challenge,
                now_ms,
            )
            .unwrap();
        let ticket = hub1
            .issue_resume_ticket_durable(&db, &session1, 1, 2, now_ms + 1_000)
            .unwrap();
        let ticket_to_revoke = hub1
            .issue_resume_ticket_durable(&db, &session1, 2, 3, now_ms + 1_100)
            .unwrap();
        let ticket_cold_restart = hub1
            .issue_resume_ticket_durable(&db, &session1, 5, 7, now_ms + 1_200)
            .unwrap();

        let make_resume = |hub: &EncryptedRemoteSessionHub,
                           conn_id: &str,
                           sid_byte: u8,
                           tkt: RemoteResumptionTicketEnvelope,
                           ts: u64| {
            let mut init = NoiseInitiator::new(&device_noise, pin.clone()).unwrap();
            let msg1 = init.write_msg1().unwrap();
            let sid = [sid_byte; REMOTE_SESSION_ID_LEN];
            let pending = hub
                .begin_handshake(
                    HostMode::Normal,
                    &host_noise,
                    &msg1,
                    sid,
                    conn_id.to_owned(),
                    ts / 1_000,
                    RekeyPolicy::default(),
                )
                .unwrap();
            let (mut client, hash) = init
                .read_msg2(&pending.msg2, sid, 1, ts / 1_000, RekeyPolicy::default())
                .unwrap();
            let mut payload = RemoteResumePayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: host_id.to_owned(),
                host_key_epoch: 1,
                device_id: device_id.to_owned(),
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
                ticket: tkt,
                last_client_seq: 1,
                last_server_seq: 2,
                noise_handshake_hash: RedactedArray(hash),
                signature: RedactedBytes(Vec::new()),
            };
            let tx = resume_signing_transcript(&payload).unwrap();
            payload.signature = RedactedBytes(device_identity.sign(&tx).unwrap().to_vec());
            let ct = client
                .encrypt_control_frame(
                    RemoteFrameKind::Resume,
                    &payload.encode().unwrap(),
                    ts / 1_000,
                )
                .unwrap();
            (pending, ct)
        };

        let (r_pending, r_ct) = make_resume(&hub1, "conn-d2", 0x42, ticket.clone(), now_ms + 2_000);
        let (_h2, _s2, _vt2, _c2) = hub1
            .finish_resume_handshake_durable(
                &db,
                HostMode::Normal,
                r_pending,
                &r_ct,
                true,
                now_ms + 2_000,
            )
            .unwrap();

        let mut hub2 = make_hub();
        assert_eq!(
            hub2.hydrate_from_durable_store(&db, now_ms + 3_000)
                .unwrap(),
            1
        );
        let (replay_pending, replay_ct) =
            make_resume(&hub2, "conn-d3", 0x43, ticket, now_ms + 3_000);
        assert!(matches!(
            hub2.finish_resume_handshake_durable(
                &db,
                HostMode::Normal,
                replay_pending,
                &replay_ct,
                true,
                now_ms + 3_000
            ),
            Err(RemoteIngressError::DeviceRevoked)
        ));

        let make_resume_with_cursor = |hub: &EncryptedRemoteSessionHub,
                                       conn_id: &str,
                                       sid_byte: u8,
                                       tkt: RemoteResumptionTicketEnvelope,
                                       c_seq: u64,
                                       s_seq: u64,
                                       ts: u64| {
            let mut init = NoiseInitiator::new(&device_noise, pin.clone()).unwrap();
            let msg1 = init.write_msg1().unwrap();
            let sid = [sid_byte; REMOTE_SESSION_ID_LEN];
            let pending = hub
                .begin_handshake(
                    HostMode::Normal,
                    &host_noise,
                    &msg1,
                    sid,
                    conn_id.to_owned(),
                    ts / 1_000,
                    RekeyPolicy::default(),
                )
                .unwrap();
            let (mut client, hash) = init
                .read_msg2(&pending.msg2, sid, 1, ts / 1_000, RekeyPolicy::default())
                .unwrap();
            let mut payload = RemoteResumePayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: host_id.to_owned(),
                host_key_epoch: 1,
                device_id: device_id.to_owned(),
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
                ticket: tkt,
                last_client_seq: c_seq,
                last_server_seq: s_seq,
                noise_handshake_hash: RedactedArray(hash),
                signature: RedactedBytes(Vec::new()),
            };
            let tx = resume_signing_transcript(&payload).unwrap();
            payload.signature = RedactedBytes(device_identity.sign(&tx).unwrap().to_vec());
            let ct = client
                .encrypt_control_frame(
                    RemoteFrameKind::Resume,
                    &payload.encode().unwrap(),
                    ts / 1_000,
                )
                .unwrap();
            (pending, ct)
        };
        let (cold_pending, cold_ct) = make_resume_with_cursor(
            &hub2,
            "conn-cold-1",
            0x45,
            ticket_cold_restart,
            5,
            7,
            now_ms + 3_100,
        );
        let cold_completed = hub2
            .finish_encrypted_auth_or_resume_frame(
                Some(&db),
                HostMode::Normal,
                cold_pending,
                &cold_ct,
                &challenge,
                false,
                now_ms + 3_100,
            )
            .unwrap();
        let CompletedHandshake::Resume {
            session: cold_sess,
            acked_client_seq: cold_c,
            server_seq: cold_s,
            resync_required: cold_resync,
            previous_generation: cold_prev_gen,
            ..
        } = cold_completed
        else {
            panic!("expected cold Resume completion");
        };
        assert!(cold_resync);
        assert_eq!((cold_c, cold_s), (5, 7));
        assert_eq!(cold_prev_gen, None);
        let next_cold_ticket = hub2
            .issue_resume_ticket_durable(&db, &cold_sess, cold_c, cold_s, now_ms + 3_100)
            .unwrap();
        hub2.activate_candidate_generation(&cold_sess, cold_prev_gen.unwrap_or(0), now_ms + 3_150)
            .unwrap();
        hub2.seed_device_cursor_floor(&cold_sess, cold_c, cold_s);
        assert_eq!(
            hub2.device_cursor(device_id),
            af_remote_secure::CursorState {
                client_seq: 5,
                server_seq: 7,
            }
        );
        let (cold_next_pending, cold_next_ct) = make_resume_with_cursor(
            &hub2,
            "conn-cold-2",
            0x46,
            next_cold_ticket,
            5,
            7,
            now_ms + 3_200,
        );
        let cold_next = hub2
            .finish_encrypted_auth_or_resume_frame(
                Some(&db),
                HostMode::Normal,
                cold_next_pending,
                &cold_next_ct,
                &challenge,
                true,
                now_ms + 3_200,
            )
            .unwrap();
        let CompletedHandshake::Resume {
            acked_client_seq: next_c,
            server_seq: next_s,
            resync_required: next_resync,
            ..
        } = cold_next
        else {
            panic!("expected follow-up Resume after cold restart");
        };
        assert_eq!((next_c, next_s), (5, 7));
        assert!(!next_resync);

        let (db_rev, hub_rev) = hub1
            .revoke_device_durable(&db, device_id, "owner-local", now_ms + 4_000)
            .unwrap();
        assert_eq!(db_rev.new_device_key_epoch, 2);
        assert!(hub_rev.transport_closed);
        assert_eq!(hub_rev.invalidated_tickets, 2);

        let mut hub3 = make_hub();
        assert_eq!(
            hub3.hydrate_from_durable_store(&db, now_ms + 5_000)
                .unwrap(),
            1
        );
        let mut init3 = NoiseInitiator::new(&device_noise, pin).unwrap();
        let msg3 = init3.write_msg1().unwrap();
        assert!(
            hub3.begin_handshake(
                HostMode::Normal,
                &host_noise,
                &msg3,
                [0x44u8; REMOTE_SESSION_ID_LEN],
                "conn-d4".to_owned(),
                (now_ms + 5_000) / 1_000,
                RekeyPolicy::default(),
            )
            .is_err()
        );
        assert_eq!(
            db.get_remote_resumption_ticket(host_id, ticket_to_revoke.ticket_id.as_bytes())
                .unwrap()
                .unwrap()
                .state,
            "revoked"
        );
    }

    #[test]
    fn durable_hub_permission_epoch_unhydrated_revoke_and_dual_signed_plan() {
        use af_desk_db::migrate::DeskDb;
        use af_desk_db::remote_trust::UpdateRemoteDevicePermissionsInput;
        use af_protocol::hybrid_worker::{
            FixedMacExecutor, OwnerApprovedPlan, WorkerTaskLease,
            owner_approved_plan_signing_transcript, worker_task_lease_signing_transcript,
        };
        use af_remote_secure::NoiseInitiator;

        let now_ms = 1_700_000_300_000u64;
        let host_id = "host-seoul-r2";
        let host_noise = NoiseStaticKeypair::generate().unwrap();
        let host_identity = IdentityKeypair::generate().unwrap();
        let owner_noise = NoiseStaticKeypair::generate().unwrap();
        let owner_identity = IdentityKeypair::generate().unwrap();
        let qa_noise = NoiseStaticKeypair::generate().unwrap();
        let qa_identity = IdentityKeypair::generate().unwrap();
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO sessions(
                    id, project_id, role, started_by, purpose, work_key, scope, provider,
                    autonomy, status, cwd, created_at, updated_at
                 ) VALUES ('sess-r2', 'proj-r2', 'pm', 'human', 'r2-test', 'wk-r2', 'project',
                           'claude', 'assisted', 'running', '/tmp/r2', '2026-12-29T00:00:00Z',
                           '2026-12-29T00:00:00Z')",
                [],
            )?;
            Ok(())
        })
        .unwrap();
        db.ensure_remote_host_identity(
            host_id,
            1,
            Some(host_identity.public_key().as_bytes()),
            Some(host_noise.public_key()),
            now_ms,
        )
        .unwrap();
        let owner_rec = ApprovedDeviceRecord {
            device_id: "dev-owner-r2".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*owner_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*owner_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: REMOTE_SCOPE_DESKTOP_ATTACH.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: vec!["proj-r2".to_owned()],
            approved_by: "qr:r2".to_owned(),
            approved_at_ms: now_ms.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        };
        let qa_rec = ApprovedDeviceRecord {
            device_id: "dev-qa-r2".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*qa_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*qa_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: REMOTE_SCOPE_QA_NODE.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: vec!["proj-r2".to_owned()],
            approved_by: "qr:r2".to_owned(),
            approved_at_ms: now_ms.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        };
        db.upsert_approved_remote_device(host_id, &owner_rec, now_ms)
            .unwrap();
        db.upsert_approved_remote_device(host_id, &qa_rec, now_ms)
            .unwrap();

        let registry = DeviceApprovalRegistry::new(host_id.to_owned(), 1).unwrap();
        let issuer = ResumptionTicketIssuer::new(
            host_id.to_owned(),
            ResumptionTicketKey::generate().unwrap(),
            af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
        )
        .unwrap();
        let mut hub = EncryptedRemoteSessionHub::new(
            EncryptedRemoteConfig::opt_in_enabled(host_id, 1),
            registry,
            issuer,
        );
        let (_, unhydrated_rev) = hub
            .revoke_device_durable(&db, "dev-qa-r2", "owner-local", now_ms + 10)
            .unwrap();
        assert_eq!(unhydrated_rev.invalidation.new_device_key_epoch, 2);
        assert!(!unhydrated_rev.transport_closed);

        let qa_rec_2 = ApprovedDeviceRecord {
            device_id: "dev-qa-r2-b".to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray({
                let kp = IdentityKeypair::generate().unwrap();
                *kp.public_key().as_bytes()
            }),
            device_noise_pubkey: RedactedArray(
                *NoiseStaticKeypair::generate().unwrap().public_key(),
            ),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: REMOTE_SCOPE_QA_NODE.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: true,
            allowed_project_ids: vec!["proj-r2".to_owned()],
            approved_by: "qr:r2".to_owned(),
            approved_at_ms: now_ms.saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        };
        db.upsert_approved_remote_device(host_id, &qa_rec_2, now_ms + 20)
            .unwrap();
        hub.hydrate_from_durable_store(&db, now_ms + 30).unwrap();

        let pin = HostPin::new(
            host_id.to_owned(),
            1,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut init = NoiseInitiator::new(&owner_noise, pin).unwrap();
        let msg1 = init.write_msg1().unwrap();
        let sid = [0x61u8; REMOTE_SESSION_ID_LEN];
        let pending = hub
            .begin_handshake(
                HostMode::Normal,
                &host_noise,
                &msg1,
                sid,
                "conn-r2".to_owned(),
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let (_, hash) = init
            .read_msg2(
                &pending.msg2,
                sid,
                1,
                now_ms / 1_000,
                RekeyPolicy::default(),
            )
            .unwrap();
        let challenge = [0x62u8; REMOTE_CHALLENGE_LEN];
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: host_id.to_owned(),
            host_key_epoch: 1,
            device_id: "dev-owner-r2".to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hash),
            connection_id: "conn-r2".to_owned(),
            session_generation: 1,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let auth_tx = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(owner_identity.sign(&auth_tx).unwrap().to_vec());
        let (_h, session, _c) = hub
            .finish_auth_handshake(HostMode::Normal, pending, &auth, &challenge, now_ms + 40)
            .unwrap();
        assert_eq!(session.permission_epoch(), 1);
        assert!(hub.verify_session_trust(&session, now_ms + 50).is_ok());

        let mut plan = OwnerApprovedPlan {
            plan_id: "plan-r2".to_owned(),
            project_id: "proj-r2".to_owned(),
            plan_sha: "a".repeat(64),
            estop_epoch: 0,
            allowed_executors: vec![FixedMacExecutor::IosSimulatorQa],
            allowed_commit_sha: "1".repeat(40),
            owner_device_id: "dev-owner-r2".to_owned(),
            owner_key_epoch: 1,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms + 60_000,
            signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
        };
        let mut lease = WorkerTaskLease {
            lease_id: "lease-r2".to_owned(),
            coordinator_host_id: host_id.to_owned(),
            coordinator_key_epoch: 1,
            target_node_id: "dev-qa-r2-b".to_owned(),
            request_id: "req-r2".to_owned(),
            platform: "ios".to_owned(),
            attempt: 1,
            plan_id: "plan-r2".to_owned(),
            plan_sha: "a".repeat(64),
            slice_id: "slice-r2".to_owned(),
            executor: FixedMacExecutor::IosSimulatorQa,
            commit_sha: "1".repeat(40),
            bundle_sha256: "b".repeat(64),
            bundle_max_bytes: 1_024,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms + 30_000,
            pm_host_signature: RedactedBytes(vec![0u8; af_protocol::REMOTE_P256_SIG_LEN]),
        };
        assert!(
            hub.record_approved_plan_and_issue_lease_verified(
                &db,
                &plan,
                &lease,
                "proj-r2",
                "sess-r2",
                now_ms + 50,
            )
            .is_err()
        );
        let plan_tx = owner_approved_plan_signing_transcript(&plan).unwrap();
        plan.signature = RedactedBytes(owner_identity.sign(&plan_tx).unwrap().to_vec());
        let lease_tx = worker_task_lease_signing_transcript(&lease).unwrap();
        lease.pm_host_signature = RedactedBytes(host_identity.sign(&lease_tx).unwrap().to_vec());
        let (_pr, _lr) = hub
            .record_approved_plan_and_issue_lease_verified(
                &db,
                &plan,
                &lease,
                "proj-r2",
                "sess-r2",
                now_ms + 50,
            )
            .unwrap();

        let mut plan_rollback = plan.clone();
        plan_rollback.plan_id = "plan-r2-rollback".to_owned();
        let ptx_rb = owner_approved_plan_signing_transcript(&plan_rollback).unwrap();
        plan_rollback.signature = RedactedBytes(owner_identity.sign(&ptx_rb).unwrap().to_vec());
        let mut lease_rollback = lease.clone();
        lease_rollback.lease_id = "lease-r2-rollback".to_owned();
        lease_rollback.plan_id = "plan-r2-rollback".to_owned();
        lease_rollback.slice_id = "slice-r2-rollback".to_owned();
        let ltx_rb = worker_task_lease_signing_transcript(&lease_rollback).unwrap();
        lease_rollback.pm_host_signature =
            RedactedBytes(host_identity.sign(&ltx_rb).unwrap().to_vec());
        let disabled_hub = EncryptedRemoteSessionHub::disabled(host_id, 1).unwrap();
        assert!(matches!(
            disabled_hub.record_approved_plan_and_issue_lease_verified(
                &db,
                &plan_rollback,
                &lease_rollback,
                "proj-r2",
                "sess-r2",
                now_ms + 50,
            ),
            Err(RemoteIngressError::Disabled)
        ));
        assert!(
            hub.record_approved_plan_and_issue_lease_verified(
                &db,
                &plan_rollback,
                &lease_rollback,
                "proj-r2",
                "sess-missing",
                now_ms + 50,
            )
            .is_err()
        );
        assert!(
            db.get_remote_approved_plan(host_id, "plan-r2-rollback")
                .unwrap()
                .is_none()
        );

        let rev_repeat = hub
            .revoke_device_durable(&db, "dev-qa-r2", "owner-local", now_ms + 60)
            .unwrap();
        assert_eq!(rev_repeat.0.new_device_key_epoch, 2);
        assert_eq!(rev_repeat.1.invalidation.new_device_key_epoch, 2);

        let wrong_host_update = hub.update_device_permissions_durable(
            &db,
            UpdateRemoteDevicePermissionsInput {
                host_id: "host-other",
                device_id: "dev-owner-r2",
                permission_scope: REMOTE_SCOPE_MOBILE_READONLY,
                allowed_project_ids: &["proj-r2".to_owned()],
                project_scope_restricted: true,
                can_approve_enrollments: false,
                actor: "owner-local",
                now_ms: now_ms + 70,
            },
        );
        assert!(matches!(
            wrong_host_update,
            Err(RemoteIngressError::HandshakeFailed(ref code)) if code == "host_id_mismatch"
        ));
        assert!(hub.verify_session_trust(&session, now_ms + 80).is_ok());

        let (updated, _) = hub
            .update_device_permissions_durable(
                &db,
                UpdateRemoteDevicePermissionsInput {
                    host_id,
                    device_id: "dev-owner-r2",
                    permission_scope: REMOTE_SCOPE_MOBILE_READONLY,
                    allowed_project_ids: &["proj-r2".to_owned()],
                    project_scope_restricted: true,
                    can_approve_enrollments: false,
                    actor: "owner-local",
                    now_ms: now_ms + 100,
                },
            )
            .unwrap();
        assert_eq!(updated.permission_epoch, 2);
        assert!(matches!(
            hub.verify_session_trust(&session, now_ms + 110),
            Err(RemoteIngressError::SessionClosed)
        ));
        assert_eq!(
            db.get_remote_work_lease(host_id, "lease-r2")
                .unwrap()
                .unwrap()
                .state,
            "cancelled"
        );
    }

    #[test]
    fn restricted_empty_project_scope_fails_closed() {
        let now_ms = 1_000u64;
        let (hub, sessions) = handshake_hub_and_sessions_for_test(
            &[
                ("dev-empty-restricted", REMOTE_SCOPE_CLOUD_WEB_CHECK, vec![]),
                (
                    "dev-allowed",
                    REMOTE_SCOPE_CLOUD_WEB_CHECK,
                    vec!["proj-a".to_owned()],
                ),
            ],
            now_ms,
        );
        let empty_sess = &sessions[0].1;
        let allowed_sess = &sessions[1].1;
        assert!(!empty_sess.allows_project("proj-a"));
        assert!(empty_sess.recall_project_scope().is_restricted());
        assert_eq!(
            enforce_body_project_scope(empty_sess, br#"{"projectId":"proj-a"}"#),
            Err(RemoteIngressError::ProjectScopeDenied)
        );
        assert!(allowed_sess.allows_project("proj-a"));
        assert!(!allowed_sess.allows_project("proj-b"));
        let _ = hub;
    }

    #[test]
    fn enforce_body_project_scope_fails_closed_on_non_json_and_allows_qa_binary_upload() {
        let now_ms = 1_000u64;
        let (hub, sessions) = handshake_hub_and_sessions_for_test(
            &[
                (
                    "phone-scoped",
                    REMOTE_SCOPE_MOBILE_STANDARD,
                    vec!["proj-a".to_owned()],
                ),
                ("qa-node-1", REMOTE_SCOPE_QA_NODE, vec!["proj-a".to_owned()]),
            ],
            now_ms,
        );
        let phone = &sessions[0].1;
        let qa = &sessions[1].1;

        assert_eq!(
            enforce_body_project_scope(phone, b"projectId=proj-b"),
            Err(RemoteIngressError::InvalidFrame(
                "invalid_json_body".to_owned()
            ))
        );

        let mut text_plain = http::HeaderMap::new();
        text_plain.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("text/plain"),
        );
        assert_eq!(
            enforce_body_project_scope_for_request(
                phone,
                &Method::POST,
                "/api/sessions",
                &text_plain,
                br#"{"projectId":"proj-a"}"#,
            ),
            Err(RemoteIngressError::InvalidFrame(
                "unsupported_content_type".to_owned()
            ))
        );

        let mut duplicate_ct = http::HeaderMap::new();
        duplicate_ct.append(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("application/json"),
        );
        duplicate_ct.append(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("text/plain"),
        );
        assert_eq!(
            enforce_body_project_scope_for_request(
                phone,
                &Method::POST,
                "/api/sessions",
                &duplicate_ct,
                br#"{"projectId":"proj-a"}"#,
            ),
            Err(RemoteIngressError::InvalidFrame(
                "unsupported_content_type".to_owned()
            ))
        );

        for invalid_ct in [
            http::HeaderValue::from_static("application/+json"),
            http::HeaderValue::from_static("application/a/b+json"),
            http::HeaderValue::from_bytes(b"application/\xff+json").unwrap(),
        ] {
            let mut invalid_headers = http::HeaderMap::new();
            invalid_headers.insert(http::header::CONTENT_TYPE, invalid_ct);
            assert_eq!(
                enforce_body_project_scope_for_request(
                    phone,
                    &Method::POST,
                    "/api/sessions",
                    &invalid_headers,
                    br#"{"projectId":"proj-a"}"#,
                ),
                Err(RemoteIngressError::InvalidFrame(
                    "unsupported_content_type".to_owned()
                ))
            );
        }

        for valid_ct in [
            "application/json; charset=utf-8",
            "APPLICATION/VND.API+JSON; charset=utf-8",
        ] {
            let mut valid_headers = http::HeaderMap::new();
            valid_headers.insert(
                http::header::CONTENT_TYPE,
                http::HeaderValue::from_str(valid_ct).unwrap(),
            );
            assert_eq!(
                enforce_body_project_scope_for_request(
                    phone,
                    &Method::POST,
                    "/api/sessions",
                    &valid_headers,
                    br#"{"projectId":"proj-a"}"#,
                ),
                Ok(())
            );
        }

        let mut png_headers = http::HeaderMap::new();
        png_headers.insert(
            http::header::CONTENT_TYPE,
            http::HeaderValue::from_static("image/png"),
        );
        assert_eq!(
            enforce_body_project_scope_for_request(
                qa,
                &Method::PUT,
                "/api/qa-node/jobs/req-1/ios/1/artifacts/art-1",
                &png_headers,
                b"\x89PNG\r\n\x1a\nraw-bytes",
            ),
            Ok(())
        );
        assert_eq!(
            enforce_body_project_scope_for_request(
                phone,
                &Method::PUT,
                "/api/qa-node/jobs/req-1/ios/1/artifacts/art-1",
                &png_headers,
                b"\x89PNG\r\n\x1a\nraw-bytes",
            ),
            Err(RemoteIngressError::InvalidFrame(
                "unsupported_content_type".to_owned()
            ))
        );
        let _ = hub;
    }
}
