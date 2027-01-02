use std::fmt;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use af_protocol::{
    REMOTE_CHALLENGE_LEN, REMOTE_INNER_CHUNK_MAX_BYTES, REMOTE_PROTOCOL_VERSION,
    REMOTE_SESSION_ID_LEN, RedactedArray, RedactedBytes, RemoteAuthPayload, RemoteFrameKind,
    RemoteResumePayload, RemoteResumptionTicketEnvelope, RemoteRole, WorkerNodeRole,
    validate_remote_identifier,
};
use af_remote_secure::{
    HostPin, IdentityKeypair, NoiseInitiator, NoiseStaticKeypair, RekeyPolicy, ResumeOkExpectation,
    SecureError, SecureTransport, auth_signing_transcript, resume_signing_transcript,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::sync::Mutex;
use uuid::Uuid;

use crate::client::{
    ArtifactUploadResponse, ClaimJobRequest, ClaimedJob, ClientError, HealthResponse,
    LeaseActionResponse, RegisterNodeRequest, RegisterNodeResponse, ReportAttemptRequest,
    error_cancel_requested, extract_error_fields, job_action_path, validate_content_type,
    validate_url_segment,
};
use crate::hybrid_runtime::HybridTrustStore;
use crate::transport::{
    ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE, QaNodeTransport, TransportFuture, TransportKind,
    is_class_b_disabled,
};

pub const ENCRYPTED_REMOTE_OPT_IN_FLAG: &str = "--encrypted-remote";
pub const UNSHIP_TRIGGER: &str = "Remove Class B encrypted-remote relay adapter opt-in gates once standard outbound relay transport replaces them and passes end-to-end verification.";
pub const REMOTE_QA_RPC_MAX_BYTES: usize = 25 * 1024 * 1024;
pub const REMOTE_QA_AUTH_TTL_MS: u64 = 30_000;
pub const REMOTE_QA_SCOPE: &str = "qa:node";

const FORBIDDEN_TUNNEL_HEADERS: &[&str] = &[
    "host",
    "origin",
    "cookie",
    "authorization",
    "forwarded",
    "connection",
    "transfer-encoding",
];

fn default_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
        .unwrap_or(0)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedLocalQaNodeSession {
    node_id: String,
    coordinator_host_id: String,
    host_key_epoch: u64,
    auth_session_id: String,
    expected_project_id: String,
}

impl VerifiedLocalQaNodeSession {
    pub fn node_id(&self) -> &str {
        &self.node_id
    }

    pub fn coordinator_host_id(&self) -> &str {
        &self.coordinator_host_id
    }

    pub const fn host_key_epoch(&self) -> u64 {
        self.host_key_epoch
    }

    pub fn auth_session_id(&self) -> &str {
        &self.auth_session_id
    }

    pub fn expected_project_id(&self) -> &str {
        &self.expected_project_id
    }
}

pub fn verify_hybrid_trust_store_for_qa_node(
    store: &HybridTrustStore,
    node_id: &str,
    coordinator_host_id: &str,
    configured_project_ids: &[String],
) -> Result<VerifiedLocalQaNodeSession, ClientError> {
    store.validate().map_err(|err| ClientError::Forbidden {
        code: "trust_store_invalid".to_string(),
        message: err.to_string(),
    })?;
    if store.local_node_id != node_id {
        return Err(ClientError::Forbidden {
            code: "node_id_mismatch".to_string(),
            message: "trust store localNodeId does not match configured node_id".to_string(),
        });
    }
    if store.coordinator_host.coordinator_host_id != coordinator_host_id {
        return Err(ClientError::Forbidden {
            code: "coordinator_host_mismatch".to_string(),
            message: "trust store coordinatorHost does not match requested coordinator_host_id"
                .to_string(),
        });
    }
    if store.expected_node_role != WorkerNodeRole::MacQaNode {
        return Err(ClientError::Forbidden {
            code: "invalid_node_role".to_string(),
            message: "encrypted-remote qa-node requires expectedNodeRole mac_qa_node".to_string(),
        });
    }
    if !store.auth_session.active
        || store.auth_session.node_id != node_id
        || store.auth_session.auth_session_id.trim().is_empty()
    {
        return Err(ClientError::Unauthorized {
            code: "verified_session_required".to_string(),
            message: "active verified auth session matching node_id is required".to_string(),
        });
    }
    let Some(entry) = store
        .approved_nodes
        .iter()
        .find(|entry| entry.node_id == node_id)
    else {
        return Err(ClientError::Forbidden {
            code: "device_not_approved".to_string(),
            message: "node_id is not present in approvedNodes".to_string(),
        });
    };
    if !entry.approved {
        return Err(ClientError::Forbidden {
            code: "device_revoked".to_string(),
            message: "node_id is not approved for encrypted-remote transport".to_string(),
        });
    }
    if entry.role != WorkerNodeRole::MacQaNode {
        return Err(ClientError::Forbidden {
            code: "invalid_node_role".to_string(),
            message: "approved node role must be mac_qa_node".to_string(),
        });
    }
    if entry.host_key_epoch != store.coordinator_host.host_key_epoch {
        return Err(ClientError::Forbidden {
            code: "host_key_epoch_mismatch".to_string(),
            message: "approved node hostKeyEpoch does not match coordinator host".to_string(),
        });
    }
    if !entry
        .allowed_permission_scopes
        .iter()
        .any(|scope| scope == REMOTE_QA_SCOPE)
    {
        return Err(ClientError::Forbidden {
            code: "missing_qa_node_scope".to_string(),
            message: "approved node must explicitly grant qa:node permission scope".to_string(),
        });
    }
    if configured_project_ids.is_empty() {
        return Err(ClientError::Forbidden {
            code: "project_scope_required".to_string(),
            message: "encrypted-remote qa-node requires explicit project_ids matching trust store"
                .to_string(),
        });
    }
    if configured_project_ids
        .iter()
        .any(|pid| pid != &store.expected_project_id)
    {
        return Err(ClientError::Forbidden {
            code: "project_scope_mismatch".to_string(),
            message: "configured project_ids must match trust store expectedProjectId".to_string(),
        });
    }
    Ok(VerifiedLocalQaNodeSession {
        node_id: store.local_node_id.clone(),
        coordinator_host_id: store.coordinator_host.coordinator_host_id.clone(),
        host_key_epoch: store.coordinator_host.host_key_epoch,
        auth_session_id: store.auth_session.auth_session_id.clone(),
        expected_project_id: store.expected_project_id.clone(),
    })
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteHandshakeHello {
    pub protocol_version: u8,
    pub msg1: RedactedBytes,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RemoteHandshakeChallenge {
    pub protocol_version: u8,
    pub msg2: RedactedBytes,
    pub session_id: RedactedArray<REMOTE_SESSION_ID_LEN>,
    pub connection_id: String,
    pub session_generation: u64,
    pub challenge: RedactedArray<REMOTE_CHALLENGE_LEN>,
    pub expires_at_ms: u64,
}

pub type ReceiveFrame<'a> = dyn FnMut(&[u8]) -> Result<bool, ClientError> + Send + 'a;

pub trait EncryptedRemoteChannel: Send + Sync {
    fn open_handshake<'a>(
        &'a self,
        hello: RemoteHandshakeHello,
    ) -> TransportFuture<'a, RemoteHandshakeChallenge>;

    fn send_control<'a>(
        &'a self,
        connection_id: &'a str,
        ciphertext: Vec<u8>,
    ) -> TransportFuture<'a, Vec<u8>>;

    fn exchange_encrypted_frames<'a>(
        &'a self,
        connection_id: &'a str,
        request_frames: Vec<Vec<u8>>,
        receive: &'a mut ReceiveFrame<'a>,
    ) -> TransportFuture<'a, ()>;
}

pub enum QaSigningKey {
    InMemory(IdentityKeypair),
    SecureEnclave {
        node_id: String,
        public_key: af_remote_secure::IdentityPublicKey,
    },
}

impl QaSigningKey {
    async fn sign(&self, message: &[u8]) -> Result<Vec<u8>, ClientError> {
        match self {
            Self::InMemory(key) => key
                .sign(message)
                .map(|sig| sig.to_vec())
                .map_err(map_secure_error),
            Self::SecureEnclave {
                node_id,
                public_key,
            } => crate::relay::sign_auth(node_id, public_key, message).await,
        }
    }
}

pub struct EncryptedRemoteIdentity {
    pub device_id: String,
    pub device_key_epoch: u64,
    pub permission_epoch: u64,
    pub signing_key: QaSigningKey,
    pub noise_keypair: NoiseStaticKeypair,
    pub host_pin: HostPin,
}

impl fmt::Debug for EncryptedRemoteIdentity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedRemoteIdentity")
            .field("device_id", &self.device_id)
            .field("device_key_epoch", &self.device_key_epoch)
            .field("permission_epoch", &self.permission_epoch)
            .field("noise_keypair", &self.noise_keypair)
            .field("host_pin", &self.host_pin)
            .finish()
    }
}

#[derive(Clone)]
pub struct EncryptedRemoteTransportConfig {
    pub enabled: bool,
    pub class_b_enabled: bool,
    pub coordinator_host_id: String,
    pub allow_full_reauth_on_reconnect: bool,
    pub now_ms: Arc<dyn Fn() -> u64 + Send + Sync>,
}

impl EncryptedRemoteTransportConfig {
    pub fn disabled(coordinator_host_id: String) -> Self {
        Self {
            enabled: false,
            class_b_enabled: !is_class_b_disabled(),
            coordinator_host_id,
            allow_full_reauth_on_reconnect: false,
            now_ms: Arc::new(default_now_ms),
        }
    }

    pub fn opt_in(coordinator_host_id: String) -> Self {
        Self {
            enabled: true,
            class_b_enabled: !is_class_b_disabled(),
            coordinator_host_id,
            allow_full_reauth_on_reconnect: true,
            now_ms: Arc::new(default_now_ms),
        }
    }

    pub fn with_class_b_enabled(mut self, enabled: bool) -> Self {
        self.class_b_enabled = enabled;
        self
    }

    pub fn with_full_reauth_on_reconnect(mut self, allow: bool) -> Self {
        self.allow_full_reauth_on_reconnect = allow;
        self
    }

    pub fn with_clock(mut self, clock: Arc<dyn Fn() -> u64 + Send + Sync>) -> Self {
        self.now_ms = clock;
        self
    }
}

impl fmt::Debug for EncryptedRemoteTransportConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedRemoteTransportConfig")
            .field("enabled", &self.enabled)
            .field("class_b_enabled", &self.class_b_enabled)
            .field("coordinator_host_id", &self.coordinator_host_id)
            .field(
                "allow_full_reauth_on_reconnect",
                &self.allow_full_reauth_on_reconnect,
            )
            .finish()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelHttpOpen {
    pub method: String,
    pub target: String,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TunnelHttpResponseHeader {
    pub status: u16,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
}

fn is_forbidden_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    FORBIDDEN_TUNNEL_HEADERS.contains(&lower.as_str()) || lower.starts_with("x-forwarded-")
}

fn validate_tunnel_target(method: &str, target: &str) -> Result<(), ClientError> {
    if method == "CONNECT" {
        return Err(ClientError::Forbidden {
            code: "forbidden_remote_method".to_string(),
            message: "CONNECT is forbidden over encrypted-remote tunnel".to_string(),
        });
    }
    if target.is_empty()
        || target.contains('\0')
        || target.bytes().any(|b| b < 0x20 || b == 0x7f)
        || target.contains('\\')
    {
        return Err(ClientError::Forbidden {
            code: "forbidden_remote_target".to_string(),
            message: "invalid tunnel target".to_string(),
        });
    }
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("http://")
        || lower.starts_with("https://")
        || lower.starts_with("ws://")
        || lower.starts_with("wss://")
        || !target.starts_with('/')
        || target.starts_with("//")
    {
        return Err(ClientError::Forbidden {
            code: "forbidden_remote_target".to_string(),
            message: "tunnel target must be an origin-relative path".to_string(),
        });
    }
    Ok(())
}

fn validate_tunnel_headers(headers: &[(String, String)]) -> Result<(), ClientError> {
    for (name, value) in headers {
        let trimmed = name.trim();
        if trimmed.is_empty() || is_forbidden_header_name(trimmed) {
            return Err(ClientError::Forbidden {
                code: "forbidden_remote_header".to_string(),
                message: "forbidden header in encrypted-remote tunnel".to_string(),
            });
        }
        if trimmed.bytes().any(|b| b < 0x20 || b == 0x7f)
            || value.bytes().any(|b| b < 0x20 || b == 0x7f)
        {
            return Err(ClientError::InvalidParameter(
                "tunnel header contains control characters".to_string(),
            ));
        }
    }
    Ok(())
}

pub fn encrypt_tunnel_http_request(
    transport: &mut SecureTransport,
    stream_id: u32,
    open: &TunnelHttpOpen,
    body: &[u8],
    now_secs: u64,
) -> Result<Vec<Vec<u8>>, ClientError> {
    validate_tunnel_target(&open.method, &open.target)?;
    validate_tunnel_headers(&open.headers)?;
    if matches!(open.method.as_str(), "GET" | "HEAD") && !body.is_empty() {
        return Err(ClientError::InvalidParameter(
            "GET and HEAD tunnel requests must not include a body".to_string(),
        ));
    }
    if body.len() > REMOTE_QA_RPC_MAX_BYTES {
        return Err(ClientError::InvalidParameter(
            "tunnel request body exceeds maximum size".to_string(),
        ));
    }
    let open_bytes =
        serde_json::to_vec(open).map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
    if open_bytes.len() > REMOTE_INNER_CHUNK_MAX_BYTES {
        return Err(ClientError::InvalidParameter(
            "tunnel HttpOpen header exceeds frame chunk limit".to_string(),
        ));
    }
    let chunk_count = if body.is_empty() {
        0
    } else {
        body.len().div_ceil(REMOTE_INNER_CHUNK_MAX_BYTES)
    };
    let mut frames = Vec::with_capacity(2 + chunk_count);
    frames.push(
        transport
            .encrypt_frame(
                RemoteFrameKind::HttpOpen,
                0,
                stream_id,
                &open_bytes,
                now_secs,
            )
            .map_err(map_secure_error)?,
    );
    for chunk in body.chunks(REMOTE_INNER_CHUNK_MAX_BYTES) {
        frames.push(
            transport
                .encrypt_frame(RemoteFrameKind::HttpData, 0, stream_id, chunk, now_secs)
                .map_err(map_secure_error)?,
        );
    }
    frames.push(
        transport
            .encrypt_frame(RemoteFrameKind::End, 0, stream_id, &[], now_secs)
            .map_err(map_secure_error)?,
    );
    Ok(frames)
}

enum DecodedTunnelReply {
    Http {
        header: TunnelHttpResponseHeader,
        body: Vec<u8>,
    },
    Error {
        code: String,
        message: String,
    },
}

fn decode_tunnel_error_payload(raw: &[u8]) -> (String, String) {
    if let Ok(val) = serde_json::from_slice::<Value>(raw)
        && let Some(code) = val.get("code").and_then(Value::as_str)
        && !code.trim().is_empty()
    {
        let message = val
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("request failed")
            .to_string();
        return (code.to_string(), message);
    }
    extract_error_fields(raw, "remote_tunnel_error")
}

fn is_tunnel_error_connection_closing(code: &str) -> bool {
    is_revocation_code(code)
        || is_non_revocation_auth_code(code)
        || matches!(
            code,
            "stale_connection_generation" | "invalid_frame" | "host_quarantined" | "host_adopting"
        )
}

fn map_tunnel_error_frame(code: String, message: String) -> ClientError {
    if is_revocation_code(&code) {
        return ClientError::Forbidden { code, message };
    }
    if is_non_revocation_auth_code(&code)
        || matches!(
            code.as_str(),
            "stale_connection_generation" | "invalid_frame"
        )
    {
        return ClientError::Transport(format!(
            "encrypted-remote session reset ({code}): {message}"
        ));
    }
    match code.as_str() {
        "host_quarantined" | "host_adopting" | "host_boot_hold" => ClientError::HttpStatus {
            status: 503,
            code,
            message,
            cancel_requested: false,
        },
        "payload_too_large" => ClientError::HttpStatus {
            status: 413,
            code,
            message,
            cancel_requested: false,
        },
        "rate_limited" => ClientError::HttpStatus {
            status: 429,
            code,
            message,
            cancel_requested: false,
        },
        "project_scope_denied"
        | "unsupported_stream_kind"
        | "streaming_not_supported_over_http" => ClientError::Forbidden { code, message },
        c if c.starts_with("forbidden_") => ClientError::Forbidden { code, message },
        _ => ClientError::HttpStatus {
            status: 502,
            code,
            message,
            cancel_requested: false,
        },
    }
}

fn decode_frames(
    transport: &mut SecureTransport,
    frames: &[Vec<u8>],
) -> Result<Vec<af_protocol::RemoteInnerFrame>, ClientError> {
    frames
        .iter()
        .map(|ct| transport.decrypt_frame(ct).map_err(map_secure_error))
        .collect()
}

fn validate_response(
    transport: &mut SecureTransport,
    expected_stream_id: u32,
    frames: &[af_protocol::RemoteInnerFrame],
) -> Result<DecodedTunnelReply, ClientError> {
    if frames.is_empty() {
        return Err(ClientError::Transport(
            "empty encrypted tunnel response".to_string(),
        ));
    }
    let header_frame = &frames[0];
    if header_frame.header.kind == RemoteFrameKind::Error {
        if header_frame.header.stream_id != expected_stream_id && header_frame.header.stream_id != 0
        {
            transport.close();
            return Err(ClientError::Transport(
                "unexpected encrypted Error frame stream_id".to_string(),
            ));
        }
        if frames.len() != 1 {
            transport.close();
            return Err(ClientError::Transport(
                "unexpected encrypted frame after Error".to_string(),
            ));
        }
        let (code, message) = decode_tunnel_error_payload(&header_frame.payload);
        return Ok(DecodedTunnelReply::Error { code, message });
    }
    if header_frame.header.kind != RemoteFrameKind::HttpResponse
        || header_frame.header.stream_id != expected_stream_id
    {
        transport.close();
        return Err(ClientError::Transport(
            "unexpected encrypted HttpResponse frame header".to_string(),
        ));
    }
    let header: TunnelHttpResponseHeader = serde_json::from_slice(&header_frame.payload)
        .map_err(|err| ClientError::InvalidResponse(err.to_string()))?;
    let mut body = Vec::new();
    let mut ended = false;
    let remaining = &frames[1..];
    for (idx, frame) in remaining.iter().enumerate() {
        if ended {
            transport.close();
            return Err(ClientError::Transport(
                "unexpected encrypted frame after End".to_string(),
            ));
        }
        if frame.header.stream_id != expected_stream_id {
            transport.close();
            return Err(ClientError::Transport(
                "unexpected encrypted response stream_id".to_string(),
            ));
        }
        if frame.header.kind == RemoteFrameKind::Error {
            if idx + 1 != remaining.len() {
                transport.close();
                return Err(ClientError::Transport(
                    "unexpected encrypted frame after Error".to_string(),
                ));
            }
            let (code, message) = decode_tunnel_error_payload(&frame.payload);
            return Ok(DecodedTunnelReply::Error { code, message });
        }
        if frame.header.kind == RemoteFrameKind::End {
            if !frame.payload.is_empty() {
                transport.close();
                return Err(ClientError::Transport(
                    "encrypted End frame must be empty".to_string(),
                ));
            }
            ended = true;
            continue;
        }
        if frame.header.kind != RemoteFrameKind::HttpDataResponse {
            transport.close();
            return Err(ClientError::Transport(
                "unexpected encrypted HttpDataResponse frame".to_string(),
            ));
        }
        let next_len = body
            .len()
            .checked_add(frame.payload.len())
            .ok_or_else(|| ClientError::InvalidResponse("response size overflow".to_string()))?;
        if next_len > REMOTE_QA_RPC_MAX_BYTES {
            transport.close();
            return Err(ClientError::InvalidResponse(
                "encrypted tunnel response exceeds limit".to_string(),
            ));
        }
        body.extend_from_slice(&frame.payload);
    }
    Ok(DecodedTunnelReply::Http { header, body })
}

pub fn decrypt_tunnel_http_response(
    transport: &mut SecureTransport,
    expected_stream_id: u32,
    ciphertexts: &[Vec<u8>],
) -> Result<(TunnelHttpResponseHeader, Vec<u8>), ClientError> {
    let frames = decode_frames(transport, ciphertexts)?;
    match validate_response(transport, expected_stream_id, &frames)? {
        DecodedTunnelReply::Http { header, body } => Ok((header, body)),
        DecodedTunnelReply::Error { code, message } => {
            if is_tunnel_error_connection_closing(&code) {
                transport.close();
            }
            Err(map_tunnel_error_frame(code, message))
        }
    }
}

struct ActiveSession {
    connection_id: String,
    connection_generation: u64,
    transport: SecureTransport,
    next_stream_id: u32,
}

struct SessionState {
    active: Option<ActiveSession>,
    resumption_ticket: Option<RemoteResumptionTicketEnvelope>,
    last_allowed_project_ids: Vec<String>,
    last_project_scope_restricted: bool,
    last_connection_id: Option<String>,
    last_generation: u64,
    revoked_code: Option<String>,
}

impl SessionState {
    fn new() -> Self {
        Self {
            active: None,
            resumption_ticket: None,
            last_allowed_project_ids: Vec::new(),
            last_project_scope_restricted: true,
            last_connection_id: None,
            last_generation: 0,
            revoked_code: None,
        }
    }

    fn drop_active(&mut self) {
        if let Some(mut active) = self.active.take() {
            active.transport.close();
        }
    }

    fn clear_session_and_ticket(&mut self) {
        self.drop_active();
        self.resumption_ticket = None;
    }

    fn invalidate(&mut self, code: impl Into<String>) {
        self.clear_session_and_ticket();
        self.last_allowed_project_ids.clear();
        self.last_project_scope_restricted = true;
        self.revoked_code = Some(code.into());
    }
}

struct InFlightSessionGuard<'a> {
    state: &'a mut SessionState,
    committed: bool,
}

impl<'a> InFlightSessionGuard<'a> {
    fn new(state: &'a mut SessionState) -> Self {
        Self {
            state,
            committed: false,
        }
    }

    fn commit(mut self) {
        self.committed = true;
    }
}

impl Drop for InFlightSessionGuard<'_> {
    fn drop(&mut self) {
        if !self.committed {
            self.state.drop_active();
        }
    }
}

pub struct EncryptedRemoteTransport<C: EncryptedRemoteChannel> {
    identity: EncryptedRemoteIdentity,
    config: EncryptedRemoteTransportConfig,
    channel: Arc<C>,
    state: Mutex<SessionState>,
}

impl<C: EncryptedRemoteChannel> fmt::Debug for EncryptedRemoteTransport<C> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncryptedRemoteTransport")
            .field("identity", &self.identity)
            .field("config", &self.config)
            .finish()
    }
}

impl<C: EncryptedRemoteChannel> EncryptedRemoteTransport<C> {
    pub fn new(
        identity: EncryptedRemoteIdentity,
        config: EncryptedRemoteTransportConfig,
        channel: Arc<C>,
    ) -> Self {
        Self {
            identity,
            config,
            channel,
            state: Mutex::new(SessionState::new()),
        }
    }

    pub fn coordinator_host_id(&self) -> &str {
        &self.config.coordinator_host_id
    }

    pub async fn active_connection_generation(&self) -> Option<u64> {
        let state = self.state.lock().await;
        state.active.as_ref().map(|a| a.connection_generation)
    }

    pub async fn is_revoked(&self) -> bool {
        let state = self.state.lock().await;
        state.revoked_code.is_some()
    }

    pub async fn simulate_transport_drop(&self) {
        let mut state = self.state.lock().await;
        state.drop_active();
    }

    fn check_enabled(&self) -> Result<(), ClientError> {
        if !self.config.enabled || !self.config.class_b_enabled || is_class_b_disabled() {
            return Err(ClientError::Forbidden {
                code: ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE.to_string(),
                message: "encrypted-remote transport adapter is disabled".to_string(),
            });
        }
        Ok(())
    }

    async fn ensure_connected<'a>(
        &'a self,
        state: &'a mut SessionState,
        next_payload_len: usize,
    ) -> Result<&'a mut ActiveSession, ClientError> {
        self.check_enabled()?;
        if let Some(ref code) = state.revoked_code {
            return Err(ClientError::Forbidden {
                code: code.clone(),
                message: "encrypted-remote device session has been invalidated".to_string(),
            });
        }
        let now_ms = (self.config.now_ms)();
        let now_secs = now_ms / 1_000;
        let active_usable = state.active.as_ref().is_some_and(|active| {
            !active.transport.is_closed()
                && !active
                    .transport
                    .needs_send_rekey(now_secs, next_payload_len)
        });
        if !active_usable {
            state.drop_active();
            self.handshake_and_authenticate(state, now_ms).await?;
        }
        state.active.as_mut().ok_or_else(|| ClientError::Forbidden {
            code: "encrypted_remote_not_connected".to_string(),
            message: "encrypted-remote session failed to initialize".to_string(),
        })
    }

    async fn open_noise_initiator(
        &self,
        state: &mut SessionState,
        now_ms: u64,
    ) -> Result<
        (
            RemoteHandshakeChallenge,
            af_remote_secure::UnauthenticatedTransport,
            [u8; 32],
        ),
        ClientError,
    > {
        if self.identity.host_pin.host_id != self.config.coordinator_host_id {
            state.invalidate("host_key_mismatch");
            return Err(ClientError::Forbidden {
                code: "host_key_mismatch".to_string(),
                message: "pinned host id does not match coordinator host id".to_string(),
            });
        }
        validate_remote_identifier(&self.identity.device_id, "deviceId")
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;

        let mut initiator =
            NoiseInitiator::new(&self.identity.noise_keypair, self.identity.host_pin.clone())
                .map_err(map_secure_error)?;
        let msg1 = initiator.write_msg1().map_err(map_secure_error)?;
        let hello = RemoteHandshakeHello {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            msg1: RedactedBytes(msg1),
        };
        let challenge = match self.channel.open_handshake(hello).await {
            Ok(ch) => ch,
            Err(err) => {
                self.maybe_invalidate_on_error(state, &err);
                return Err(err);
            }
        };
        if challenge.protocol_version != REMOTE_PROTOCOL_VERSION {
            return Err(ClientError::Forbidden {
                code: "unsupported_protocol_version".to_string(),
                message: "coordinator returned unsupported remote protocol version".to_string(),
            });
        }
        if challenge.session_generation == 0
            || state.last_connection_id.as_deref() == Some(challenge.connection_id.as_str())
        {
            return Err(ClientError::Forbidden {
                code: "stale_connection_generation".to_string(),
                message: "coordinator returned stale or zero connection generation".to_string(),
            });
        }
        if !self.config.allow_full_reauth_on_reconnect
            && challenge.session_generation <= state.last_generation
        {
            return Err(ClientError::Forbidden {
                code: "stale_connection_generation".to_string(),
                message: "coordinator returned stale connection generation".to_string(),
            });
        }
        if now_ms >= challenge.expires_at_ms {
            return Err(ClientError::Transport(
                "coordinator auth challenge already expired".to_string(),
            ));
        }
        let now_secs = now_ms / 1_000;
        let (unauth, handshake_hash) = initiator
            .read_msg2(
                challenge.msg2.as_slice(),
                *challenge.session_id.as_bytes(),
                1,
                now_secs,
                RekeyPolicy::default(),
            )
            .map_err(map_secure_error)?;
        Ok((challenge, unauth, handshake_hash))
    }

    async fn handshake_and_authenticate(
        &self,
        state: &mut SessionState,
        now_ms: u64,
    ) -> Result<(), ClientError> {
        let usable_ticket = state.resumption_ticket.take().filter(|ticket| {
            now_ms < ticket.expires_at_ms
                && ticket.host_id == self.identity.host_pin.host_id
                && ticket.host_key_epoch == self.identity.host_pin.host_key_epoch
                && ticket.device_id == self.identity.device_id
                && ticket.device_key_epoch == self.identity.device_key_epoch
                && ticket.permission_epoch == self.identity.permission_epoch
                && ticket.role == RemoteRole::QaNode
        });

        let (challenge, mut unauth, handshake_hash) =
            self.open_noise_initiator(state, now_ms).await?;
        let now_secs = now_ms / 1_000;

        if let Some(ticket) = usable_ticket
            && challenge.session_generation > state.last_generation
        {
            let mut resume_payload = RemoteResumePayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: self.identity.host_pin.host_id.clone(),
                host_key_epoch: self.identity.host_pin.host_key_epoch,
                device_id: self.identity.device_id.clone(),
                device_key_epoch: self.identity.device_key_epoch,
                permission_epoch: self.identity.permission_epoch,
                role: RemoteRole::QaNode,
                ticket,
                last_client_seq: 0,
                last_server_seq: 0,
                noise_handshake_hash: RedactedArray(handshake_hash),
                signature: RedactedBytes(Vec::new()),
            };
            let transcript =
                resume_signing_transcript(&resume_payload).map_err(map_secure_error)?;
            let sig = self.identity.signing_key.sign(&transcript).await?;
            resume_payload.signature = RedactedBytes(sig);
            let encoded = resume_payload
                .encode()
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let ct = unauth
                .encrypt_control_frame(RemoteFrameKind::Resume, &encoded, now_secs)
                .map_err(map_secure_error)?;
            let resume_result = self
                .channel
                .send_control(&challenge.connection_id, ct)
                .await;
            match resume_result {
                Ok(resp_ct) => {
                    let (transport, verified) = unauth
                        .complete_initiator_resume_ok(
                            &resp_ct,
                            &ResumeOkExpectation {
                                host_id: &self.identity.host_pin.host_id,
                                host_key_epoch: self.identity.host_pin.host_key_epoch,
                                device_id: &self.identity.device_id,
                                device_key_epoch: self.identity.device_key_epoch,
                                permission_epoch: self.identity.permission_epoch,
                                role: RemoteRole::QaNode,
                            },
                        )
                        .map_err(map_secure_error)?;
                    let next_gen = verified.payload().connection_generation;
                    if next_gen <= state.last_generation {
                        return Err(ClientError::Forbidden {
                            code: "stale_connection_generation".to_string(),
                            message: "resumed connection generation did not advance".to_string(),
                        });
                    }
                    state.last_generation = next_gen;
                    state.last_connection_id = Some(challenge.connection_id.clone());
                    state.resumption_ticket = Some(verified.payload().next_ticket.clone());
                    state.active = Some(ActiveSession {
                        connection_id: challenge.connection_id,
                        connection_generation: next_gen,
                        transport,
                        next_stream_id: 1,
                    });
                    return Ok(());
                }
                Err(err) => {
                    unauth.close();
                    if is_fatal_revocation_error(&err) {
                        self.maybe_invalidate_on_error(state, &err);
                        return Err(err);
                    }
                    if !is_transient_resume_error(&err) {
                        self.maybe_invalidate_on_error(state, &err);
                        return Err(err);
                    }
                    if !self.config.allow_full_reauth_on_reconnect {
                        return Err(ClientError::Unauthorized {
                            code: "resumption_ticket_unavailable".to_string(),
                            message: "resume rejected and full reauth is disabled".to_string(),
                        });
                    }
                    let (auth_challenge, auth_unauth, auth_hash) =
                        self.open_noise_initiator(state, now_ms).await?;
                    return self
                        .perform_full_auth(state, auth_challenge, auth_unauth, auth_hash, now_ms)
                        .await;
                }
            }
        }

        if state.last_generation > 0 && !self.config.allow_full_reauth_on_reconnect {
            unauth.close();
            return Err(ClientError::Unauthorized {
                code: "resumption_ticket_unavailable".to_string(),
                message: "valid resumption ticket is required to reconnect".to_string(),
            });
        }

        self.perform_full_auth(state, challenge, unauth, handshake_hash, now_ms)
            .await
    }

    async fn perform_full_auth(
        &self,
        state: &mut SessionState,
        challenge: RemoteHandshakeChallenge,
        mut unauth: af_remote_secure::UnauthenticatedTransport,
        handshake_hash: [u8; 32],
        now_ms: u64,
    ) -> Result<(), ClientError> {
        let now_secs = now_ms / 1_000;
        let expires_at_ms = challenge
            .expires_at_ms
            .min(now_ms.saturating_add(REMOTE_QA_AUTH_TTL_MS));
        let mut auth_payload = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: self.identity.host_pin.host_id.clone(),
            host_key_epoch: self.identity.host_pin.host_key_epoch,
            device_id: self.identity.device_id.clone(),
            device_key_epoch: self.identity.device_key_epoch,
            noise_handshake_hash: RedactedArray(handshake_hash),
            connection_id: challenge.connection_id.clone(),
            session_generation: challenge.session_generation,
            challenge: challenge.challenge,
            expires_at_ms,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth_payload).map_err(map_secure_error)?;
        let sig = self.identity.signing_key.sign(&transcript).await?;
        auth_payload.signature = RedactedBytes(sig);
        let encoded = auth_payload
            .encode()
            .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
        let ct = unauth
            .encrypt_control_frame(RemoteFrameKind::Auth, &encoded, now_secs)
            .map_err(map_secure_error)?;
        let resp_ct = match self
            .channel
            .send_control(&challenge.connection_id, ct)
            .await
        {
            Ok(bytes) => bytes,
            Err(err) => {
                unauth.close();
                self.maybe_invalidate_on_error(state, &err);
                return Err(err);
            }
        };
        let (transport, verified) = unauth
            .complete_initiator_auth_ok(
                &resp_ct,
                &self.identity.host_pin.host_id,
                self.identity.host_pin.host_key_epoch,
                &self.identity.device_id,
                self.identity.device_key_epoch,
            )
            .map_err(map_secure_error)?;
        if verified.role() != RemoteRole::QaNode {
            state.invalidate("invalid_remote_role");
            return Err(ClientError::Forbidden {
                code: "invalid_remote_role".to_string(),
                message: "encrypted-remote session role must be qa_node".to_string(),
            });
        }
        let next_gen = verified.connection_generation();
        if next_gen == 0 || next_gen != challenge.session_generation {
            return Err(ClientError::Forbidden {
                code: "stale_connection_generation".to_string(),
                message: "authenticated connection generation mismatch".to_string(),
            });
        }
        if !self.config.allow_full_reauth_on_reconnect && next_gen <= state.last_generation {
            return Err(ClientError::Forbidden {
                code: "stale_connection_generation".to_string(),
                message: "authenticated connection generation did not advance".to_string(),
            });
        }
        state.last_generation = next_gen;
        state.last_connection_id = Some(challenge.connection_id.clone());
        state.resumption_ticket = verified.payload().resumption_ticket.clone();
        state.last_allowed_project_ids = verified.allowed_project_ids().to_vec();
        state.last_project_scope_restricted = verified.project_scope_restricted();
        state.active = Some(ActiveSession {
            connection_id: challenge.connection_id,
            connection_generation: next_gen,
            transport,
            next_stream_id: 1,
        });
        Ok(())
    }

    fn maybe_invalidate_on_error(&self, state: &mut SessionState, err: &ClientError) {
        match err {
            ClientError::Unauthorized { code, .. } => {
                if is_revocation_code(code) {
                    state.invalidate(code.clone());
                } else if is_non_revocation_auth_code(code) {
                    state.clear_session_and_ticket();
                } else {
                    state.invalidate(code.clone());
                }
            }
            ClientError::Forbidden { code, .. } if is_revocation_code(code) => {
                state.invalidate(code.clone());
            }
            _ => {}
        }
    }

    async fn check_claimed_job_scope(&self, job: &ClaimedJob) -> Result<(), ClientError> {
        let (restricted, allowed) = {
            let state = self.state.lock().await;
            (
                state.last_project_scope_restricted,
                state.last_allowed_project_ids.clone(),
            )
        };
        if restricted && !allowed.iter().any(|pid| pid == &job.project_id) {
            let _ = self
                .release(
                    &job.request_id,
                    &job.platform,
                    job.attempt,
                    &job.lease_id,
                    &self.identity.device_id,
                )
                .await;
            return Err(ClientError::Forbidden {
                code: "project_scope_denied".to_string(),
                message: "claimed job projectId is outside approved session scope".to_string(),
            });
        }
        Ok(())
    }

    fn decode_http_json_status(status: u16, raw: &[u8]) -> Result<Value, ClientError> {
        if (200..300).contains(&status) {
            if raw.is_empty() {
                return Ok(Value::Null);
            }
            return serde_json::from_slice(raw)
                .map_err(|err| ClientError::InvalidResponse(err.to_string()));
        }
        let (code, message) = extract_error_fields(raw, "http_error");
        if status == 401 {
            return Err(ClientError::Unauthorized { code, message });
        }
        if status == 403 {
            return Err(ClientError::Forbidden { code, message });
        }
        Err(ClientError::HttpStatus {
            status,
            code,
            message,
            cancel_requested: error_cancel_requested(raw),
        })
    }

    async fn send_http(
        &self,
        method: &str,
        target: &str,
        content_type: Option<&str>,
        body: &[u8],
    ) -> Result<(u16, Vec<u8>), ClientError> {
        self.check_enabled()?;
        let mut headers = Vec::new();
        if let Some(ct) = content_type {
            headers.push(("content-type".to_string(), ct.to_string()));
        }
        let open = TunnelHttpOpen {
            method: method.to_string(),
            target: target.to_string(),
            headers,
        };
        let mut state = self.state.lock().await;
        let now_secs = (self.config.now_ms)() / 1_000;
        let active = self.ensure_connected(&mut state, body.len()).await?;
        let stream_id = active.next_stream_id;
        active.next_stream_id = active.next_stream_id.checked_add(1).unwrap_or(1);
        let conn_id = active.connection_id.clone();
        let req_frames = match encrypt_tunnel_http_request(
            &mut active.transport,
            stream_id,
            &open,
            body,
            now_secs,
        ) {
            Ok(frames) => frames,
            Err(err) => {
                state.drop_active();
                return Err(err);
            }
        };
        let guard = InFlightSessionGuard::new(&mut state);
        let active = guard
            .state
            .active
            .as_mut()
            .ok_or_else(|| ClientError::Transport("encrypted-remote session closed".into()))?;
        let mut resp_frames = Vec::new();
        let mut receive = |ct: &[u8]| {
            let frame = active
                .transport
                .decrypt_frame(ct)
                .map_err(map_secure_error)?;
            let end = matches!(
                frame.header.kind,
                RemoteFrameKind::End | RemoteFrameKind::Error
            );
            resp_frames.push(frame);
            Ok(end)
        };
        if let Err(err) = self
            .channel
            .exchange_encrypted_frames(&conn_id, req_frames, &mut receive)
            .await
        {
            if !is_transport_error(&err) {
                self.maybe_invalidate_on_error(guard.state, &err);
            }
            return Err(err);
        }
        let (resp_header, resp_body) =
            match validate_response(&mut active.transport, stream_id, &resp_frames)? {
                DecodedTunnelReply::Http { header, body } => (header, body),
                DecodedTunnelReply::Error { code, message } => {
                    if is_revocation_code(&code) {
                        guard.state.invalidate(code.clone());
                        return Err(ClientError::Forbidden { code, message });
                    }
                    if is_tunnel_error_connection_closing(&code) {
                        guard.state.clear_session_and_ticket();
                        return Err(map_tunnel_error_frame(code, message));
                    }
                    guard.commit();
                    return Err(map_tunnel_error_frame(code, message));
                }
            };
        guard.commit();
        if resp_header.status == 401 {
            let (code, message) = extract_error_fields(&resp_body, "http_error");
            let client_err = ClientError::Unauthorized {
                code: code.clone(),
                message: message.clone(),
            };
            self.maybe_invalidate_on_error(&mut state, &client_err);
            if is_non_revocation_auth_code(&code) {
                return Err(ClientError::Transport(format!(
                    "encrypted-remote session reset ({code}): {message}"
                )));
            }
            return Err(client_err);
        }
        if resp_header.status == 403 {
            let (code, message) = extract_error_fields(&resp_body, "http_error");
            let client_err = ClientError::Forbidden { code, message };
            self.maybe_invalidate_on_error(&mut state, &client_err);
        }
        Ok((resp_header.status, resp_body))
    }
}

impl<C: EncryptedRemoteChannel> QaNodeTransport for EncryptedRemoteTransport<C> {
    fn kind(&self) -> TransportKind {
        TransportKind::EncryptedRemote
    }

    fn health<'a>(&'a self) -> TransportFuture<'a, HealthResponse> {
        Box::pin(async move {
            let (status, raw) = self.send_http("GET", "/api/health", None, &[]).await?;
            let val = Self::decode_http_json_status(status, &raw)?;
            serde_json::from_value(val).map_err(|err| ClientError::InvalidResponse(err.to_string()))
        })
    }

    fn register<'a>(
        &'a self,
        req: &'a RegisterNodeRequest,
    ) -> TransportFuture<'a, RegisterNodeResponse> {
        Box::pin(async move {
            let body = serde_json::to_vec(req)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http(
                    "POST",
                    "/api/qa-node/register",
                    Some("application/json"),
                    &body,
                )
                .await?;
            let val = Self::decode_http_json_status(status, &raw)?;
            serde_json::from_value(val).map_err(|err| ClientError::InvalidResponse(err.to_string()))
        })
    }

    fn claim<'a>(&'a self, req: &'a ClaimJobRequest) -> TransportFuture<'a, Option<ClaimedJob>> {
        Box::pin(async move {
            let body = serde_json::to_vec(req)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http(
                    "POST",
                    "/api/qa-node/claim",
                    Some("application/json"),
                    &body,
                )
                .await?;
            let val = Self::decode_http_json_status(status, &raw)?;
            let Some(job_val) = val.get("job") else {
                return Ok(None);
            };
            if job_val.is_null() {
                return Ok(None);
            }
            let job: ClaimedJob = serde_json::from_value(job_val.clone())
                .map_err(|err| ClientError::InvalidResponse(err.to_string()))?;
            if job.lease_id.trim().is_empty() {
                return Err(ClientError::InvalidResponse(
                    "claimed job missing leaseId".to_string(),
                ));
            }
            self.check_claimed_job_scope(&job).await?;
            if job
                .node_id
                .as_ref()
                .is_some_and(|id| id != &self.identity.device_id)
                || !req.platforms.contains(&job.platform)
            {
                return Err(ClientError::Forbidden {
                    code: "claim_scope_mismatch".into(),
                    message: "Claim does not match requested node or platform".into(),
                });
            }
            Ok(Some(job))
        })
    }

    fn started<'a>(
        &'a self,
        job: &'a ClaimedJob,
        node_id: &'a str,
        device_id: &'a str,
        lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse> {
        Box::pin(async move {
            if job.lease_id.trim().is_empty() || device_id.trim().is_empty() {
                return Err(ClientError::InvalidParameter(
                    "leaseId and deviceId must not be empty".to_string(),
                ));
            }
            let path = job_action_path(&job.request_id, &job.platform, job.attempt, "started")?;
            let payload = json!({
                "leaseId": job.lease_id,
                "nodeId": node_id,
                "deviceId": device_id,
                "leaseTtlMs": lease_ttl_ms,
            });
            let body = serde_json::to_vec(&payload)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http("POST", &path, Some("application/json"), &body)
                .await?;
            let val = Self::decode_http_json_status(status, &raw)?;
            serde_json::from_value(val).map_err(|err| ClientError::InvalidResponse(err.to_string()))
        })
    }

    fn heartbeat<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
        lease_ttl_ms: u64,
    ) -> TransportFuture<'a, LeaseActionResponse> {
        Box::pin(async move {
            if lease_id.trim().is_empty() {
                return Err(ClientError::InvalidParameter(
                    "leaseId must not be empty".to_string(),
                ));
            }
            let path = job_action_path(request_id, platform, attempt, "heartbeat")?;
            let payload = json!({
                "leaseId": lease_id,
                "nodeId": node_id,
                "leaseTtlMs": lease_ttl_ms,
            });
            let body = serde_json::to_vec(&payload)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http("POST", &path, Some("application/json"), &body)
                .await?;
            let val = Self::decode_http_json_status(status, &raw)?;
            serde_json::from_value(val).map_err(|err| ClientError::InvalidResponse(err.to_string()))
        })
    }

    fn cancel_ack<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
    ) -> TransportFuture<'a, Value> {
        Box::pin(async move {
            if lease_id.trim().is_empty() {
                return Err(ClientError::InvalidParameter(
                    "leaseId must not be empty".to_string(),
                ));
            }
            let path = job_action_path(request_id, platform, attempt, "cancel-ack")?;
            let payload = json!({
                "leaseId": lease_id,
                "nodeId": node_id,
            });
            let body = serde_json::to_vec(&payload)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http("POST", &path, Some("application/json"), &body)
                .await?;
            Self::decode_http_json_status(status, &raw)
        })
    }

    fn release<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        lease_id: &'a str,
        node_id: &'a str,
    ) -> TransportFuture<'a, Value> {
        Box::pin(async move {
            if lease_id.trim().is_empty() {
                return Err(ClientError::InvalidParameter(
                    "leaseId must not be empty".to_string(),
                ));
            }
            let path = job_action_path(request_id, platform, attempt, "release")?;
            let payload = json!({
                "leaseId": lease_id,
                "nodeId": node_id,
            });
            let body = serde_json::to_vec(&payload)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http("POST", &path, Some("application/json"), &body)
                .await?;
            Self::decode_http_json_status(status, &raw)
        })
    }

    fn upload_artifact<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        rel_path: &'a str,
        content_type: &'a str,
        bytes: Vec<u8>,
    ) -> TransportFuture<'a, ArtifactUploadResponse> {
        Box::pin(async move {
            validate_url_segment("requestId", request_id)?;
            validate_url_segment("platform", platform)?;
            validate_url_segment("relPath", rel_path)?;
            let safe_ct = validate_content_type(content_type)?;
            if attempt < 1 {
                return Err(ClientError::InvalidParameter(
                    "attempt must be >= 1".to_string(),
                ));
            }
            let expected_sha = af_redact::sha256_hex(&bytes);
            let path =
                format!("/api/qa-node/jobs/{request_id}/{platform}/{attempt}/artifacts/{rel_path}");
            let (status, raw) = self.send_http("PUT", &path, Some(&safe_ct), &bytes).await?;
            if status == 507 {
                let (code, message) = extract_error_fields(&raw, "insufficient_disk_space");
                return Err(ClientError::ArtifactStorageFull {
                    artifact_id: rel_path.to_string(),
                    code,
                    message,
                });
            }
            if status == 409 {
                let (code, message) = extract_error_fields(&raw, "artifact_conflict");
                return Err(ClientError::ArtifactConflict {
                    artifact_id: rel_path.to_string(),
                    code,
                    message,
                });
            }
            let val = Self::decode_http_json_status(status, &raw)?;
            let parsed: ArtifactUploadResponse = serde_json::from_value(val)
                .map_err(|err| ClientError::InvalidResponse(err.to_string()))?;
            if let Some(ref server_sha) = parsed.sha256
                && !server_sha.eq_ignore_ascii_case(&expected_sha)
            {
                return Err(ClientError::ArtifactDigestMismatch {
                    artifact_id: rel_path.to_string(),
                    expected: expected_sha,
                    actual: server_sha.clone(),
                });
            }
            Ok(parsed)
        })
    }

    fn report<'a>(
        &'a self,
        request_id: &'a str,
        platform: &'a str,
        attempt: i64,
        req: &'a ReportAttemptRequest,
    ) -> TransportFuture<'a, Value> {
        Box::pin(async move {
            if req.lease_id.trim().is_empty() {
                return Err(ClientError::InvalidParameter(
                    "leaseId must not be empty".to_string(),
                ));
            }
            let path = job_action_path(request_id, platform, attempt, "report")?;
            let body = serde_json::to_vec(req)
                .map_err(|err| ClientError::InvalidParameter(err.to_string()))?;
            let (status, raw) = self
                .send_http("POST", &path, Some("application/json"), &body)
                .await?;
            Self::decode_http_json_status(status, &raw)
        })
    }
}

fn is_transport_error(err: &ClientError) -> bool {
    matches!(err, ClientError::Transport(_))
}

fn is_revocation_code(code: &str) -> bool {
    matches!(
        code,
        "device_revoked"
            | "device_not_found"
            | "device_not_approved"
            | "device_epoch_mismatch"
            | "permission_epoch_mismatch"
            | "host_key_mismatch"
            | "invalid_remote_role"
            | "session_revoked"
    )
}

fn is_non_revocation_auth_code(code: &str) -> bool {
    matches!(
        code,
        "ticket_invalid"
            | "ticket_expired"
            | "ticket_replayed"
            | "resumption_ticket_unavailable"
            | "auth_challenge_expired"
            | "session_closed"
            | "handshake_failed"
    )
}

fn is_fatal_revocation_error(err: &ClientError) -> bool {
    match err {
        ClientError::Forbidden { code, .. } | ClientError::Unauthorized { code, .. } => {
            is_revocation_code(code)
        }
        _ => false,
    }
}

fn is_transient_resume_error(err: &ClientError) -> bool {
    match err {
        ClientError::Transport(_) => true,
        ClientError::Unauthorized { code, .. } => is_non_revocation_auth_code(code),
        _ => false,
    }
}

fn map_secure_error(err: SecureError) -> ClientError {
    match err {
        SecureError::DeviceRevoked => ClientError::Forbidden {
            code: "device_revoked".to_string(),
            message: err.to_string(),
        },
        SecureError::UnauthorizedPeerKey => ClientError::Forbidden {
            code: "device_not_approved".to_string(),
            message: err.to_string(),
        },
        SecureError::DeviceEpochMismatch => ClientError::Forbidden {
            code: "device_epoch_mismatch".to_string(),
            message: err.to_string(),
        },
        SecureError::PermissionEpochMismatch => ClientError::Forbidden {
            code: "permission_epoch_mismatch".to_string(),
            message: err.to_string(),
        },
        SecureError::HostKeyMismatch | SecureError::HostEpochDowngrade => ClientError::Forbidden {
            code: "host_key_mismatch".to_string(),
            message: err.to_string(),
        },
        SecureError::TicketExpired | SecureError::TicketInvalid | SecureError::TicketReplayed => {
            ClientError::Unauthorized {
                code: "ticket_invalid".to_string(),
                message: err.to_string(),
            }
        }
        SecureError::AuthExpired | SecureError::SignatureInvalid => ClientError::Unauthorized {
            code: "auth_failed".to_string(),
            message: err.to_string(),
        },
        SecureError::SessionClosed
        | SecureError::DecryptFailed
        | SecureError::ReplayDetected
        | SecureError::SequenceOutOfWindow
        | SecureError::RekeyRequired
        | SecureError::CounterExhausted
        | SecureError::EncryptFailed
        | SecureError::FrameTypeMismatch
        | SecureError::Wire(_) => ClientError::Transport(err.to_string()),
        other => ClientError::Forbidden {
            code: "encrypted_remote_security_error".to_string(),
            message: other.to_string(),
        },
    }
}

pub fn generate_connection_id() -> String {
    format!("conn-{}", Uuid::new_v4())
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet, VecDeque};
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::time::Duration;

    use af_protocol::{RemoteAuthOkPayload, RemoteAuthPayload, RemoteResumeOkPayload};
    use af_remote_secure::{
        AuthExpectation, DeviceAllowlist, NoiseResponder, PairedDeviceRecord,
        ResumptionTicketIssuer, ResumptionTicketKey, TicketIssueRequest,
    };

    use super::*;
    use crate::config::NodeConfig;
    use crate::executor::{
        ExecutionHandle, ExecutionOutput, ProducedArtifact, QaExecutor, QaJobContext, QaVerdict,
    };
    use crate::hybrid_runtime::{
        LocalAuthSessionState, TrustedCoordinatorHostEntry, TrustedNodeEntry,
        TrustedOwnerDeviceEntry,
    };
    use crate::journal::{JobJournal, JournalEntry, JournalState};
    use crate::probe::{DeviceProbe, DeviceProbeResult, HygieneReport, ProbedDevice};
    use crate::runner::{QaNodeRunner, RunOnceOutcome, RunOptions, RunnerError};

    struct TestDir {
        path: PathBuf,
    }

    impl TestDir {
        fn new(prefix: &str) -> Self {
            let path = std::env::temp_dir().join(format!("{prefix}-{}", Uuid::new_v4()));
            fs::create_dir_all(&path).expect("create temp test dir");
            Self { path }
        }

        fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    struct FakeProbe {
        device_id: String,
    }

    impl DeviceProbe for FakeProbe {
        fn probe_devices<'a>(
            &'a self,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = DeviceProbeResult> + Send + 'a>>
        {
            let device = ProbedDevice {
                id: self.device_id.clone(),
                name: format!("Emulator {}", self.device_id),
                platform: "android".to_string(),
                state: "booted".to_string(),
                os_version: Some("14".to_string()),
            };
            Box::pin(async move {
                DeviceProbeResult {
                    android: vec![device],
                    ios: Vec::new(),
                    warnings: Vec::new(),
                }
            })
        }

        fn probe_hygiene<'a>(
            &'a self,
        ) -> std::pin::Pin<Box<dyn std::future::Future<Output = HygieneReport> + Send + 'a>>
        {
            Box::pin(async move {
                HygieneReport {
                    clean: true,
                    findings: Vec::new(),
                }
            })
        }
    }

    struct FakeExecutor {
        calls: Arc<AtomicUsize>,
        artifact_bytes: Vec<u8>,
        exec_delay: Duration,
    }

    impl QaExecutor for FakeExecutor {
        fn start(&self, ctx: QaJobContext) -> ExecutionHandle {
            let calls = Arc::clone(&self.calls);
            let artifact_bytes = self.artifact_bytes.clone();
            let exec_delay = self.exec_delay;
            let (tx, rx) = tokio::sync::oneshot::channel();
            let (cancel_tx, mut cancel_rx) = tokio::sync::oneshot::channel::<()>();
            tokio::spawn(async move {
                calls.fetch_add(1, Ordering::SeqCst);
                tokio::select! {
                    _ = tokio::time::sleep(exec_delay) => {}
                    _ = &mut cancel_rx => {}
                }
                let artifact_sha = af_redact::sha256_hex(&artifact_bytes);
                let out = ExecutionOutput {
                    verdict: QaVerdict::Pass,
                    code: None,
                    built_commit_sha: Some(ctx.commit_sha.clone()),
                    checkout_sha: Some(ctx.commit_sha.clone()),
                    artifact_sha256: Some(artifact_sha.clone()),
                    installed_sha256: Some(artifact_sha),
                    app_qa_run_id: Some(ctx.app_qa_run_id.clone()),
                    device_id: Some(ctx.device_id.clone()),
                    device_name: Some(ctx.device_name.clone()),
                    os_version: ctx.os_version.clone(),
                    devices: vec![json!({ "id": ctx.device_id, "platform": ctx.platform })],
                    required_test_ids: ctx.required_test_ids.clone(),
                    tests: Vec::new(),
                    failed_step: None,
                    artifacts: if artifact_bytes.is_empty() {
                        Vec::new()
                    } else {
                        vec![ProducedArtifact {
                            rel_path: "shot-1.png".to_string(),
                            content_type: "image/png".to_string(),
                            bytes: artifact_bytes,
                        }]
                    },
                };
                let _ = tx.send(out);
            });
            ExecutionHandle::new(
                None,
                None,
                move || {
                    let _ = cancel_tx.send(());
                    Box::pin(async {})
                },
                Box::pin(async move {
                    rx.await.unwrap_or_else(|_| ExecutionOutput {
                        verdict: QaVerdict::Blocked,
                        code: Some("cancelled".to_string()),
                        built_commit_sha: None,
                        checkout_sha: None,
                        artifact_sha256: None,
                        installed_sha256: None,
                        app_qa_run_id: None,
                        device_id: None,
                        device_name: None,
                        os_version: None,
                        devices: Vec::new(),
                        required_test_ids: Vec::new(),
                        tests: Vec::new(),
                        failed_step: Some("cancelled".to_string()),
                        artifacts: Vec::new(),
                    })
                }),
            )
        }
    }

    struct PendingConnection {
        unauth: af_remote_secure::UnauthenticatedTransport,
        peer: PairedDeviceRecord,
        session_generation: u64,
        challenge: [u8; REMOTE_CHALLENGE_LEN],
    }

    const MOCK_MAX_OPEN_STREAMS: usize = 256;
    const MOCK_MAX_CLOSED_STREAMS: usize = 1024;

    struct ActiveServerConnection {
        device_id: String,
        transport: SecureTransport,
        open_streams: BTreeSet<u32>,
        closed_streams: BTreeSet<u32>,
        closed_stream_order: VecDeque<u32>,
    }

    impl ActiveServerConnection {
        fn new(device_id: String, transport: SecureTransport) -> Self {
            Self {
                device_id,
                transport,
                open_streams: BTreeSet::new(),
                closed_streams: BTreeSet::new(),
                closed_stream_order: VecDeque::new(),
            }
        }

        fn open_stream(&mut self, stream_id: u32) -> Result<(), ClientError> {
            if self.open_streams.contains(&stream_id) || self.closed_streams.contains(&stream_id) {
                return Err(ClientError::HttpStatus {
                    status: 400,
                    code: "invalid_frame".to_string(),
                    message: "duplicate_stream_id".to_string(),
                    cancel_requested: false,
                });
            }
            if self.open_streams.len() >= MOCK_MAX_OPEN_STREAMS {
                return Err(ClientError::HttpStatus {
                    status: 400,
                    code: "invalid_frame".to_string(),
                    message: "stream_limit_reached".to_string(),
                    cancel_requested: false,
                });
            }
            self.open_streams.insert(stream_id);
            Ok(())
        }

        fn close_stream(&mut self, stream_id: u32) -> Result<(), ClientError> {
            if !self.open_streams.remove(&stream_id) {
                return Err(ClientError::HttpStatus {
                    status: 400,
                    code: "invalid_frame".to_string(),
                    message: "stream_not_open".to_string(),
                    cancel_requested: false,
                });
            }
            self.closed_streams.insert(stream_id);
            self.closed_stream_order.push_back(stream_id);
            while self.closed_stream_order.len() > MOCK_MAX_CLOSED_STREAMS {
                if let Some(evicted) = self.closed_stream_order.pop_front() {
                    self.closed_streams.remove(&evicted);
                }
            }
            Ok(())
        }
    }

    #[derive(Clone)]
    struct StoredReport {
        result_sha256: String,
        verdict: String,
        is_af_run_done: bool,
    }

    fn server_closes_route_on_error(code: &str) -> bool {
        matches!(
            code,
            "device_revoked" | "session_closed" | "stale_connection_generation" | "invalid_frame"
        )
    }

    struct MockErrorFrame {
        target_suffix: Option<&'static str>,
        stream_id: Option<u32>,
        code: String,
        message: String,
        mid_stream: bool,
        trailing_end: bool,
    }

    struct CoordinatorState {
        host_id: String,
        host_key_epoch: u64,
        host_identity: IdentityKeypair,
        host_noise: NoiseStaticKeypair,
        allowlist: DeviceAllowlist,
        ticket_issuer: ResumptionTicketIssuer,
        next_generation: u64,
        force_stale_generation: Option<u64>,
        pending: BTreeMap<String, PendingConnection>,
        active: BTreeMap<String, ActiveServerConnection>,
        registered_nodes: Vec<String>,
        queued_jobs: VecDeque<ClaimedJob>,
        active_leases: BTreeMap<String, String>,
        started_leases: Vec<String>,
        heartbeats: Vec<(String, String)>,
        artifacts: BTreeMap<(String, String), Vec<u8>>,
        reports: BTreeMap<(String, String, i64), StoredReport>,
        drop_next_report: bool,
        fail_next_resume_with_ticket_invalid: bool,
        fail_next_exchange_with_session_closed: bool,
        next_error_frame: Option<MockErrorFrame>,
        delay_next_resume_ms: Option<u64>,
        delay_next_exchange_ms: Option<u64>,
        corrupt_next_response: bool,
        send_response_end: bool,
        handshake_count: usize,
        auth_count: usize,
        resume_count: usize,
        exchange_count: usize,
        authenticated_devices: BTreeSet<String>,
        device_ticket_expiry_ms: BTreeMap<String, u64>,
        clock_ms: u64,
    }

    struct MockCoordinator {
        state: Mutex<CoordinatorState>,
    }

    impl MockCoordinator {
        fn new(host_id: &str, clock_ms: u64) -> Arc<Self> {
            let host_identity = IdentityKeypair::generate().expect("host identity");
            let host_noise = NoiseStaticKeypair::generate().expect("host noise");
            let ticket_key = ResumptionTicketKey::generate().expect("ticket key");
            let ticket_issuer =
                ResumptionTicketIssuer::new(host_id.to_string(), ticket_key, 60).expect("issuer");
            Arc::new(Self {
                state: Mutex::new(CoordinatorState {
                    host_id: host_id.to_string(),
                    host_key_epoch: 1,
                    host_identity,
                    host_noise,
                    allowlist: DeviceAllowlist::new(),
                    ticket_issuer,
                    next_generation: 0,
                    force_stale_generation: None,
                    pending: BTreeMap::new(),
                    active: BTreeMap::new(),
                    registered_nodes: Vec::new(),
                    queued_jobs: VecDeque::new(),
                    active_leases: BTreeMap::new(),
                    started_leases: Vec::new(),
                    heartbeats: Vec::new(),
                    artifacts: BTreeMap::new(),
                    reports: BTreeMap::new(),
                    drop_next_report: false,
                    fail_next_resume_with_ticket_invalid: false,
                    fail_next_exchange_with_session_closed: false,
                    next_error_frame: None,
                    delay_next_resume_ms: None,
                    delay_next_exchange_ms: None,
                    corrupt_next_response: false,
                    send_response_end: true,
                    handshake_count: 0,
                    auth_count: 0,
                    resume_count: 0,
                    exchange_count: 0,
                    authenticated_devices: BTreeSet::new(),
                    device_ticket_expiry_ms: BTreeMap::new(),
                    clock_ms,
                }),
            })
        }

        async fn enroll_device(
            &self,
            device_id: &str,
            role: RemoteRole,
            projects: Vec<String>,
        ) -> EncryptedRemoteIdentity {
            let id_kp = IdentityKeypair::generate().expect("device identity");
            let noise_kp = NoiseStaticKeypair::generate().expect("device noise");
            let mut st = self.state.lock().await;
            let host_pin = HostPin::new(
                st.host_id.clone(),
                st.host_key_epoch,
                st.host_identity.public_key(),
                *st.host_noise.public_key(),
            )
            .expect("host pin");
            st.allowlist
                .register(PairedDeviceRecord {
                    device_id: device_id.to_string(),
                    device_key_epoch: 1,
                    permission_epoch: 1,
                    identity_public_key: id_kp.public_key(),
                    noise_static_public_key: *noise_kp.public_key(),
                    role,
                    allowed_project_ids: projects,
                    revoked: false,
                })
                .expect("register device");
            EncryptedRemoteIdentity {
                device_id: device_id.to_string(),
                device_key_epoch: 1,
                permission_epoch: 1,
                signing_key: QaSigningKey::InMemory(id_kp),
                noise_keypair: noise_kp,
                host_pin,
            }
        }

        async fn simulate_server_restart(&self) {
            let mut st = self.state.lock().await;
            let host_id = st.host_id.clone();
            st.pending.clear();
            for (_, mut conn) in std::mem::take(&mut st.active) {
                conn.transport.close();
            }
            st.device_ticket_expiry_ms.clear();
            st.next_generation = 0;
            let new_key = ResumptionTicketKey::generate().expect("new ticket key");
            st.ticket_issuer =
                ResumptionTicketIssuer::new(host_id, new_key, 60).expect("new issuer");
        }

        async fn revoke_device(&self, device_id: &str) {
            let mut st = self.state.lock().await;
            st.allowlist.revoke_device(device_id);
            let stale_conns: Vec<String> = st
                .active
                .iter()
                .filter(|(_, conn)| conn.device_id == device_id)
                .map(|(id, _)| id.clone())
                .collect();
            for conn_id in stale_conns {
                if let Some(mut conn) = st.active.remove(&conn_id) {
                    conn.transport.close();
                }
            }
        }

        async fn enqueue_job(&self, job: ClaimedJob) {
            self.state.lock().await.queued_jobs.push_back(job);
        }

        fn json_response(status: u16, value: Value) -> (u16, Vec<u8>) {
            (status, serde_json::to_vec(&value).expect("serialize json"))
        }

        fn handle_http(
            st: &mut CoordinatorState,
            device_id: &str,
            open: &TunnelHttpOpen,
            body: &[u8],
        ) -> (u16, Vec<u8>) {
            validate_tunnel_target(&open.method, &open.target).expect("valid tunnel target");
            validate_tunnel_headers(&open.headers).expect("valid tunnel headers");
            let parts: Vec<&str> = open.target.split('/').collect();
            match (open.method.as_str(), parts.as_slice()) {
                ("GET", ["", "api", "health"]) => {
                    assert!(body.is_empty());
                    Self::json_response(
                        200,
                        json!({
                            "status": "ok",
                            "ok": true,
                            "version": "test",
                            "instanceId": st.host_id,
                            "hostMode": "normal",
                        }),
                    )
                }
                ("POST", ["", "api", "qa-node", "register"]) => {
                    let req: RegisterNodeRequest = serde_json::from_slice(body).expect("register");
                    if req.node_id != device_id {
                        return Self::json_response(
                            403,
                            json!({ "error": { "code": "node_id_mismatch", "message": "node_id mismatch" } }),
                        );
                    }
                    st.registered_nodes.push(req.node_id.clone());
                    Self::json_response(
                        200,
                        json!({
                            "ok": true,
                            "nodeId": req.node_id,
                            "sessionId": "sess-1",
                            "state": "online",
                            "online": true,
                        }),
                    )
                }
                ("POST", ["", "api", "qa-node", "claim"]) => {
                    let req: ClaimJobRequest = serde_json::from_slice(body).expect("claim");
                    if let Some(mut job) = st.queued_jobs.pop_front() {
                        job.node_id = Some(req.node_id.clone());
                        st.active_leases.insert(job.lease_id.clone(), req.node_id);
                        Self::json_response(200, json!({ "job": job }))
                    } else {
                        Self::json_response(200, json!({ "job": Value::Null }))
                    }
                }
                (
                    "POST",
                    [
                        "",
                        "api",
                        "qa-node",
                        "jobs",
                        _req_id,
                        _plat,
                        _att,
                        "started",
                    ],
                ) => {
                    let v: Value = serde_json::from_slice(body).expect("started");
                    let lease_id = v["leaseId"].as_str().unwrap_or_default().to_string();
                    let node_id = v["nodeId"].as_str().unwrap_or_default();
                    if st.active_leases.get(&lease_id).map(String::as_str) != Some(node_id) {
                        return Self::json_response(
                            409,
                            json!({ "error": { "code": "stale_lease", "message": "lease owner mismatch" } }),
                        );
                    }
                    st.started_leases.push(lease_id);
                    Self::json_response(
                        200,
                        json!({
                            "ok": true,
                            "state": "running",
                            "cancelRequested": false,
                            "cancel": false,
                            "leaseExpiresInMs": 60000,
                        }),
                    )
                }
                (
                    "POST",
                    [
                        "",
                        "api",
                        "qa-node",
                        "jobs",
                        _req_id,
                        _plat,
                        _att,
                        "heartbeat",
                    ],
                ) => {
                    let v: Value = serde_json::from_slice(body).expect("heartbeat");
                    let lease_id = v["leaseId"].as_str().unwrap_or_default().to_string();
                    let node_id = v["nodeId"].as_str().unwrap_or_default().to_string();
                    if st.active_leases.get(&lease_id).map(String::as_str) != Some(node_id.as_str())
                    {
                        return Self::json_response(
                            409,
                            json!({ "error": { "code": "stale_lease", "message": "lease owner mismatch" } }),
                        );
                    }
                    st.heartbeats.push((lease_id, node_id));
                    Self::json_response(
                        200,
                        json!({
                            "ok": true,
                            "state": "running",
                            "cancelRequested": false,
                            "cancel": false,
                            "leaseExpiresInMs": 60000,
                        }),
                    )
                }
                (
                    "POST",
                    [
                        "",
                        "api",
                        "qa-node",
                        "jobs",
                        _req_id,
                        _plat,
                        _att,
                        "cancel-ack",
                    ],
                ) => {
                    let v: Value = serde_json::from_slice(body).expect("cancel-ack");
                    if let Some(lease_id) = v["leaseId"].as_str() {
                        st.active_leases.remove(lease_id);
                    }
                    Self::json_response(200, json!({ "ok": true }))
                }
                (
                    "POST",
                    [
                        "",
                        "api",
                        "qa-node",
                        "jobs",
                        _req_id,
                        _plat,
                        _att,
                        "release",
                    ],
                ) => {
                    let v: Value = serde_json::from_slice(body).expect("release");
                    if let Some(lease_id) = v["leaseId"].as_str() {
                        st.active_leases.remove(lease_id);
                    }
                    Self::json_response(200, json!({ "ok": true }))
                }
                (
                    "PUT",
                    [
                        "",
                        "api",
                        "qa-node",
                        "jobs",
                        req_id,
                        _plat,
                        _att,
                        "artifacts",
                        rel_path @ ..,
                    ],
                ) => {
                    let joined = rel_path.join("/");
                    let sha = af_redact::sha256_hex(body);
                    let key = ((*req_id).to_string(), joined.clone());
                    let idempotent = st.artifacts.contains_key(&key);
                    st.artifacts.entry(key).or_insert_with(|| body.to_vec());
                    Self::json_response(
                        200,
                        json!({
                            "artifactId": joined,
                            "relativePath": joined,
                            "sha256": sha,
                            "bytes": body.len() as i64,
                            "idempotent": idempotent,
                        }),
                    )
                }
                ("POST", ["", "api", "qa-node", "jobs", req_id, plat, att, "report"]) => {
                    let attempt: i64 = att.parse().expect("attempt");
                    let req: ReportAttemptRequest = serde_json::from_slice(body).expect("report");
                    let key = ((*req_id).to_string(), (*plat).to_string(), attempt);
                    let incoming_sha = req.result_sha256.clone().unwrap_or_default();
                    if let Some(existing) = st.reports.get(&key) {
                        if existing.result_sha256 == incoming_sha {
                            return Self::json_response(
                                200,
                                json!({
                                    "ok": true,
                                    "verdict": existing.verdict,
                                    "idempotent": true,
                                    "isAfRunDone": existing.is_af_run_done,
                                }),
                            );
                        }
                        return Self::json_response(
                            409,
                            json!({ "error": { "code": "result_conflict", "message": "conflicting report result_sha256" } }),
                        );
                    }
                    st.reports.insert(
                        key,
                        StoredReport {
                            result_sha256: incoming_sha,
                            verdict: req.verdict.clone(),
                            is_af_run_done: false,
                        },
                    );
                    st.active_leases.remove(&req.lease_id);
                    Self::json_response(
                        200,
                        json!({
                            "ok": true,
                            "verdict": req.verdict,
                            "idempotent": false,
                            "isAfRunDone": false,
                        }),
                    )
                }
                _ => Self::json_response(
                    404,
                    json!({ "error": { "code": "not_found", "message": open.target } }),
                ),
            }
        }
    }

    impl EncryptedRemoteChannel for MockCoordinator {
        fn open_handshake<'a>(
            &'a self,
            hello: RemoteHandshakeHello,
        ) -> TransportFuture<'a, RemoteHandshakeChallenge> {
            Box::pin(async move {
                let mut st = self.state.lock().await;
                st.handshake_count += 1;
                let responder =
                    NoiseResponder::new(&st.host_noise, st.host_id.clone(), st.host_key_epoch)
                        .map_err(map_secure_error)?;
                let (verified, peer_static) = responder
                    .read_msg1(hello.msg1.as_slice(), &st.allowlist)
                    .map_err(map_secure_error)?;
                let session_id = [0x42u8; REMOTE_SESSION_ID_LEN];
                let challenge = [0x77u8; REMOTE_CHALLENGE_LEN];
                let now_ms = st.clock_ms;
                let (msg2, unauth, _) = verified
                    .write_msg2(session_id, 1, now_ms / 1_000, RekeyPolicy::default())
                    .map_err(map_secure_error)?;
                st.next_generation += 1;
                let session_generation = st
                    .force_stale_generation
                    .take()
                    .unwrap_or(st.next_generation);
                let connection_id = generate_connection_id();
                st.pending.insert(
                    connection_id.clone(),
                    PendingConnection {
                        unauth,
                        peer: peer_static.device,
                        session_generation,
                        challenge,
                    },
                );
                Ok(RemoteHandshakeChallenge {
                    protocol_version: REMOTE_PROTOCOL_VERSION,
                    msg2: RedactedBytes(msg2),
                    session_id: RedactedArray(session_id),
                    connection_id,
                    session_generation,
                    challenge: RedactedArray(challenge),
                    expires_at_ms: now_ms + 30_000,
                })
            })
        }

        fn send_control<'a>(
            &'a self,
            connection_id: &'a str,
            ciphertext: Vec<u8>,
        ) -> TransportFuture<'a, Vec<u8>> {
            Box::pin(async move {
                let mut st = self.state.lock().await;
                let mut pending =
                    st.pending
                        .remove(connection_id)
                        .ok_or_else(|| ClientError::Unauthorized {
                            code: "session_closed".to_string(),
                            message: "pending connection not found".to_string(),
                        })?;
                let live_peer = st
                    .allowlist
                    .get(&pending.peer.device_id)
                    .cloned()
                    .ok_or_else(|| ClientError::Forbidden {
                        code: "device_not_found".to_string(),
                        message: "device missing".to_string(),
                    })?;
                if live_peer.revoked {
                    pending.unauth.close();
                    return Err(ClientError::Forbidden {
                        code: "device_revoked".to_string(),
                        message: "device revoked".to_string(),
                    });
                }
                let now_ms = st.clock_ms;
                let now_secs = now_ms / 1_000;
                let expect_resume = st.authenticated_devices.contains(&live_peer.device_id)
                    && st
                        .device_ticket_expiry_ms
                        .get(&live_peer.device_id)
                        .is_some_and(|exp| now_ms < *exp);
                if expect_resume {
                    if let Some(delay_ms) = st.delay_next_resume_ms.take() {
                        st.device_ticket_expiry_ms.remove(&live_peer.device_id);
                        pending.unauth.close();
                        drop(st);
                        tokio::time::sleep(Duration::from_millis(delay_ms)).await;
                        return Err(ClientError::Transport(
                            "delayed resume response".to_string(),
                        ));
                    }
                    if st.fail_next_resume_with_ticket_invalid {
                        st.fail_next_resume_with_ticket_invalid = false;
                        st.device_ticket_expiry_ms.remove(&live_peer.device_id);
                        pending.unauth.close();
                        return Err(ClientError::Unauthorized {
                            code: "ticket_invalid".to_string(),
                            message: "simulated server restart ticket rejection".to_string(),
                        });
                    }
                    let host_id = st.host_id.clone();
                    let host_key_epoch = st.host_key_epoch;
                    let (mut transport, _payload, _ticket) = pending
                        .unauth
                        .complete_resume(
                            &ciphertext,
                            &host_id,
                            host_key_epoch,
                            &live_peer,
                            &mut st.ticket_issuer,
                            now_ms,
                        )
                        .map_err(map_secure_error)?;
                    let next_ticket = st
                        .ticket_issuer
                        .issue_ticket(TicketIssueRequest {
                            device_id: &live_peer.device_id,
                            host_key_epoch,
                            device_key_epoch: live_peer.device_key_epoch,
                            permission_epoch: live_peer.permission_epoch,
                            role: live_peer.role,
                            client_seq: 0,
                            server_seq: 0,
                            now_ms,
                        })
                        .map_err(map_secure_error)?;
                    let next_exp = next_ticket.expires_at_ms;
                    let resume_ok = RemoteResumeOkPayload {
                        protocol_version: REMOTE_PROTOCOL_VERSION,
                        connection_generation: pending.session_generation,
                        acked_client_seq: 0,
                        server_seq: 0,
                        resync_required: false,
                        next_ticket,
                    };
                    let encoded = resume_ok
                        .encode()
                        .map_err(|err| ClientError::InvalidResponse(err.to_string()))?;
                    let resp_ct = transport
                        .encrypt_frame(RemoteFrameKind::ResumeOk, 0, 0, &encoded, now_secs)
                        .map_err(map_secure_error)?;
                    st.resume_count += 1;
                    st.device_ticket_expiry_ms
                        .insert(live_peer.device_id.clone(), next_exp);
                    st.active.insert(
                        connection_id.to_string(),
                        ActiveServerConnection::new(live_peer.device_id, transport),
                    );
                    return Ok(resp_ct);
                }
                let frame = pending
                    .unauth
                    .decrypt_control_frame(&ciphertext)
                    .map_err(map_secure_error)?;
                if frame.header.kind != RemoteFrameKind::Auth {
                    pending.unauth.close();
                    return Err(ClientError::Forbidden {
                        code: "invalid_control_frame".to_string(),
                        message: "expected auth control frame".to_string(),
                    });
                }
                let payload =
                    RemoteAuthPayload::decode_and_validate(&frame.payload).map_err(|err| {
                        ClientError::Forbidden {
                            code: "invalid_auth_payload".to_string(),
                            message: err.to_string(),
                        }
                    })?;
                let mut transport = pending
                    .unauth
                    .complete_auth(
                        &payload,
                        &AuthExpectation {
                            host_id: &st.host_id,
                            host_key_epoch: st.host_key_epoch,
                            connection_id,
                            session_generation: pending.session_generation,
                            challenge: &pending.challenge,
                            peer_device: &live_peer,
                            now_ms,
                        },
                    )
                    .map_err(map_secure_error)?;
                let ticket = st
                    .ticket_issuer
                    .issue_ticket(TicketIssueRequest {
                        device_id: &live_peer.device_id,
                        host_key_epoch: st.host_key_epoch,
                        device_key_epoch: live_peer.device_key_epoch,
                        permission_epoch: live_peer.permission_epoch,
                        role: live_peer.role,
                        client_seq: 0,
                        server_seq: 0,
                        now_ms,
                    })
                    .map_err(map_secure_error)?;
                let ticket_exp = ticket.expires_at_ms;
                let auth_ok = RemoteAuthOkPayload {
                    protocol_version: REMOTE_PROTOCOL_VERSION,
                    host_id: st.host_id.clone(),
                    host_key_epoch: st.host_key_epoch,
                    device_id: live_peer.device_id.clone(),
                    device_key_epoch: live_peer.device_key_epoch,
                    role: live_peer.role,
                    allowed_project_ids: live_peer.allowed_project_ids.clone(),
                    project_scope_restricted: true,
                    connection_generation: pending.session_generation,
                    server_seq: 0,
                    resumption_ticket: Some(ticket),
                };
                let encoded = auth_ok
                    .encode()
                    .map_err(|err| ClientError::InvalidResponse(err.to_string()))?;
                let resp_ct = transport
                    .encrypt_frame(RemoteFrameKind::AuthOk, 0, 0, &encoded, now_secs)
                    .map_err(map_secure_error)?;
                st.auth_count += 1;
                st.authenticated_devices.insert(live_peer.device_id.clone());
                st.device_ticket_expiry_ms
                    .insert(live_peer.device_id.clone(), ticket_exp);
                st.active.insert(
                    connection_id.to_string(),
                    ActiveServerConnection::new(live_peer.device_id, transport),
                );
                Ok(resp_ct)
            })
        }

        fn exchange_encrypted_frames<'a>(
            &'a self,
            connection_id: &'a str,
            request_frames: Vec<Vec<u8>>,
            receive: &'a mut ReceiveFrame<'a>,
        ) -> TransportFuture<'a, ()> {
            Box::pin(async move {
                let mut st = self.state.lock().await;
                st.exchange_count += 1;
                let device_id = st
                    .active
                    .get(connection_id)
                    .map(|c| c.device_id.clone())
                    .ok_or_else(|| ClientError::Forbidden {
                        code: "device_revoked".to_string(),
                        message: "active connection revoked or closed".to_string(),
                    })?;
                if st
                    .allowlist
                    .get(&device_id)
                    .is_none_or(|record| record.revoked)
                {
                    if let Some(mut conn) = st.active.remove(connection_id) {
                        conn.transport.close();
                    }
                    return Err(ClientError::Forbidden {
                        code: "device_revoked".to_string(),
                        message: "device has been revoked".to_string(),
                    });
                }
                let (stream_id, open, body) = {
                    let conn = st.active.get_mut(connection_id).expect("active conn");
                    let open_frame = conn
                        .transport
                        .decrypt_frame(&request_frames[0])
                        .map_err(map_secure_error)?;
                    assert_eq!(open_frame.header.kind, RemoteFrameKind::HttpOpen);
                    let sid = open_frame.header.stream_id;
                    conn.open_stream(sid)?;
                    let open: TunnelHttpOpen =
                        serde_json::from_slice(&open_frame.payload).expect("valid TunnelHttpOpen");
                    let mut body = Vec::new();
                    let mut closed = false;
                    for ct in &request_frames[1..] {
                        let frame = conn.transport.decrypt_frame(ct).map_err(map_secure_error)?;
                        assert_eq!(frame.header.stream_id, sid);
                        assert!(!closed, "unexpected frame after End");
                        match frame.header.kind {
                            RemoteFrameKind::HttpData => {
                                body.extend_from_slice(&frame.payload);
                            }
                            RemoteFrameKind::End => {
                                assert!(frame.payload.is_empty(), "End payload must be empty");
                                conn.close_stream(sid)?;
                                closed = true;
                            }
                            other => panic!("unexpected request frame kind: {other:?}"),
                        }
                    }
                    (sid, open, body)
                };
                if open.target.ends_with("/report") && st.drop_next_report {
                    st.drop_next_report = false;
                    if let Some(mut conn) = st.active.remove(connection_id) {
                        conn.transport.close();
                    }
                    return Err(ClientError::Transport(
                        "simulated mid-report drop".to_string(),
                    ));
                }
                let now_secs = st.clock_ms / 1_000;
                if let Some(err_spec) = st.next_error_frame.take() {
                    if err_spec
                        .target_suffix
                        .is_some_and(|suffix| !open.target.ends_with(suffix))
                    {
                        st.next_error_frame = Some(err_spec);
                    } else {
                        if server_closes_route_on_error(&err_spec.code) {
                            st.device_ticket_expiry_ms.remove(&device_id);
                        }
                        let err_stream_id = err_spec.stream_id.unwrap_or(stream_id);
                        let err_payload = serde_json::to_vec(&json!({
                            "code": err_spec.code,
                            "message": err_spec.message,
                        }))
                        .unwrap();
                        let conn = st.active.get_mut(connection_id).expect("active conn");
                        let mut frames = Vec::new();
                        if err_spec.mid_stream {
                            let header_bytes = serde_json::to_vec(&TunnelHttpResponseHeader {
                                status: 200,
                                headers: Vec::new(),
                            })
                            .unwrap();
                            frames.push(
                                conn.transport
                                    .encrypt_frame(
                                        RemoteFrameKind::HttpResponse,
                                        0,
                                        stream_id,
                                        &header_bytes,
                                        now_secs,
                                    )
                                    .map_err(map_secure_error)?,
                            );
                        }
                        frames.push(
                            conn.transport
                                .encrypt_frame(
                                    RemoteFrameKind::Error,
                                    0,
                                    err_stream_id,
                                    &err_payload,
                                    now_secs,
                                )
                                .map_err(map_secure_error)?,
                        );
                        if err_spec.trailing_end {
                            frames.push(
                                conn.transport
                                    .encrypt_frame(
                                        RemoteFrameKind::End,
                                        0,
                                        err_stream_id,
                                        &[],
                                        now_secs,
                                    )
                                    .map_err(map_secure_error)?,
                            );
                        }
                        if server_closes_route_on_error(&err_spec.code)
                            && let Some(mut closed_conn) = st.active.remove(connection_id)
                        {
                            closed_conn.transport.close();
                        }
                        return frames.iter().try_for_each(|ct| receive(ct).map(|_| ()));
                    }
                }
                if st.fail_next_exchange_with_session_closed {
                    st.fail_next_exchange_with_session_closed = false;
                    st.device_ticket_expiry_ms.remove(&device_id);
                    let header_bytes = serde_json::to_vec(&TunnelHttpResponseHeader {
                        status: 401,
                        headers: Vec::new(),
                    })
                    .unwrap();
                    let err_body = serde_json::to_vec(&json!({
                        "error": { "code": "session_closed", "message": "server restarted" }
                    }))
                    .unwrap();
                    let conn = st.active.get_mut(connection_id).expect("active conn");
                    let frames = vec![
                        conn.transport
                            .encrypt_frame(
                                RemoteFrameKind::HttpResponse,
                                0,
                                stream_id,
                                &header_bytes,
                                now_secs,
                            )
                            .map_err(map_secure_error)?,
                        conn.transport
                            .encrypt_frame(
                                RemoteFrameKind::HttpDataResponse,
                                0,
                                stream_id,
                                &err_body,
                                now_secs,
                            )
                            .map_err(map_secure_error)?,
                    ];
                    return frames.iter().try_for_each(|ct| receive(ct).map(|_| ()));
                }
                let delay_ms = st.delay_next_exchange_ms.take();
                let corrupt = st.corrupt_next_response;
                st.corrupt_next_response = false;
                let (status, resp_bytes) = Self::handle_http(&mut st, &device_id, &open, &body);
                let header_bytes = serde_json::to_vec(&TunnelHttpResponseHeader {
                    status,
                    headers: vec![("content-type".to_string(), "application/json".to_string())],
                })
                .unwrap();
                let send_response_end = st.send_response_end;
                let conn = st.active.get_mut(connection_id).expect("active conn");
                let mut frames = Vec::new();
                frames.push(
                    conn.transport
                        .encrypt_frame(
                            RemoteFrameKind::HttpResponse,
                            0,
                            stream_id,
                            &header_bytes,
                            now_secs,
                        )
                        .map_err(map_secure_error)?,
                );
                for chunk in resp_bytes.chunks(REMOTE_INNER_CHUNK_MAX_BYTES) {
                    frames.push(
                        conn.transport
                            .encrypt_frame(
                                RemoteFrameKind::HttpDataResponse,
                                0,
                                stream_id,
                                chunk,
                                now_secs,
                            )
                            .map_err(map_secure_error)?,
                    );
                }
                if send_response_end {
                    frames.push(
                        conn.transport
                            .encrypt_frame(RemoteFrameKind::End, 0, stream_id, &[], now_secs)
                            .map_err(map_secure_error)?,
                    );
                }
                if corrupt
                    && let Some(first) = frames.first_mut()
                    && let Some(b) = first.last_mut()
                {
                    *b ^= 0xff;
                }
                drop(st);
                if let Some(ms) = delay_ms {
                    tokio::time::sleep(Duration::from_millis(ms)).await;
                }
                frames.iter().try_for_each(|ct| receive(ct).map(|_| ()))
            })
        }
    }

    fn make_node_config(node_id: &str) -> NodeConfig {
        NodeConfig {
            url: "http://127.0.0.1:4317".to_string(),
            node_id: node_id.to_string(),
            session_id: format!("sess-{node_id}"),
            bearer_token: "unused-in-remote-mode".to_string(),
            device_name: format!("Mac {node_id}"),
            platforms: vec!["android".to_string()],
            project_ids: vec!["proj-1".to_string()],
            paired_at: "2026-12-29T00:00:00.000Z".to_string(),
        }
    }

    fn make_sample_job(request_id: &str, lease_id: &str) -> ClaimedJob {
        ClaimedJob {
            request_id: request_id.to_string(),
            platform: "android".to_string(),
            attempt: 1,
            lease_id: lease_id.to_string(),
            node_id: None,
            project_id: "proj-1".to_string(),
            af_run: "run-1".to_string(),
            commit_sha: "abc123def456".to_string(),
            suite_id: "smoke".to_string(),
            suite_version: "1".to_string(),
            lease_expires_in_ms: Some(60_000),
            expected_artifact_sha256: None,
            required_test_ids: vec!["t1".to_string()],
        }
    }

    fn hex_pubkey(bytes: &[u8]) -> String {
        let mut out = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write as _;
            let _ = write!(out, "{b:02x}");
        }
        out
    }

    fn make_valid_trust_store(node_id: &str, coordinator_host_id: &str) -> HybridTrustStore {
        let owner_kp = IdentityKeypair::generate().expect("owner kp");
        let coord_kp = IdentityKeypair::generate().expect("coord kp");
        let node_kp = IdentityKeypair::generate().expect("node kp");
        HybridTrustStore {
            local_node_id: node_id.to_string(),
            expected_node_role: WorkerNodeRole::MacQaNode,
            expected_project_id: "proj-1".to_string(),
            current_estop_epoch: 1,
            owner_device: TrustedOwnerDeviceEntry {
                owner_device_id: "owner-iphone-1".to_string(),
                owner_key_epoch: 1,
                public_key_hex: hex_pubkey(owner_kp.public_key().as_bytes()),
            },
            coordinator_host: TrustedCoordinatorHostEntry {
                coordinator_host_id: coordinator_host_id.to_string(),
                host_key_epoch: 2,
                public_key_hex: hex_pubkey(coord_kp.public_key().as_bytes()),
            },
            approved_nodes: vec![TrustedNodeEntry {
                node_id: node_id.to_string(),
                role: WorkerNodeRole::MacQaNode,
                host_key_epoch: 2,
                public_key_hex: hex_pubkey(node_kp.public_key().as_bytes()),
                approved: true,
                allowed_permission_scopes: vec![REMOTE_QA_SCOPE.to_string()],
                approved_model: None,
                sandbox_level: crate::hybrid_executor::SandboxLevel::Strict,
            }],
            expected_suite_versions: BTreeMap::new(),
            auth_session: LocalAuthSessionState {
                auth_session_id: "auth-sess-1".to_string(),
                node_id: node_id.to_string(),
                active: true,
            },
        }
    }

    #[test]
    fn verify_trust_store_requires_active_approved_qa_node() {
        let valid = make_valid_trust_store("mac-qa-a", "gcp-pm-seoul");
        let projects = vec!["proj-1".to_string()];
        let session =
            verify_hybrid_trust_store_for_qa_node(&valid, "mac-qa-a", "gcp-pm-seoul", &projects)
                .expect("valid trust store");
        assert_eq!(session.node_id(), "mac-qa-a");
        assert_eq!(session.coordinator_host_id(), "gcp-pm-seoul");
        assert_eq!(session.host_key_epoch(), 2);
        assert_eq!(session.auth_session_id(), "auth-sess-1");
        assert_eq!(session.expected_project_id(), "proj-1");

        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(&valid, "mac-qa-b", "gcp-pm-seoul", &projects),
            Err(ClientError::Forbidden { ref code, .. }) if code == "node_id_mismatch"
        ));
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(&valid, "mac-qa-a", "other-host", &projects),
            Err(ClientError::Forbidden { ref code, .. }) if code == "coordinator_host_mismatch"
        ));
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(&valid, "mac-qa-a", "gcp-pm-seoul", &[]),
            Err(ClientError::Forbidden { ref code, .. }) if code == "project_scope_required"
        ));
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &valid,
                "mac-qa-a",
                "gcp-pm-seoul",
                &["proj-other".to_string()]
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "project_scope_mismatch"
        ));

        let mut inactive = valid.clone();
        inactive.auth_session.active = false;
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(&inactive, "mac-qa-a", "gcp-pm-seoul", &projects),
            Err(ClientError::Unauthorized { ref code, .. }) if code == "verified_session_required"
        ));

        let mut unapproved = valid.clone();
        unapproved.approved_nodes[0].approved = false;
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &unapproved,
                "mac-qa-a",
                "gcp-pm-seoul",
                &projects
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "device_revoked"
        ));

        let mut missing_node = valid.clone();
        missing_node.approved_nodes.clear();
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &missing_node,
                "mac-qa-a",
                "gcp-pm-seoul",
                &projects
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "device_not_approved"
        ));

        let mut wrong_role = valid.clone();
        wrong_role.approved_nodes[0].role = WorkerNodeRole::MacWorker;
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &wrong_role,
                "mac-qa-a",
                "gcp-pm-seoul",
                &projects
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "invalid_node_role"
        ));

        let mut wrong_epoch = valid.clone();
        wrong_epoch.approved_nodes[0].host_key_epoch = 1;
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &wrong_epoch,
                "mac-qa-a",
                "gcp-pm-seoul",
                &projects
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "host_key_epoch_mismatch"
        ));

        let mut missing_scope = valid.clone();
        missing_scope.approved_nodes[0].allowed_permission_scopes =
            vec!["mobile:readonly".to_string()];
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &missing_scope,
                "mac-qa-a",
                "gcp-pm-seoul",
                &projects
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "missing_qa_node_scope"
        ));

        let mut empty_scopes = valid;
        empty_scopes.approved_nodes[0]
            .allowed_permission_scopes
            .clear();
        assert!(matches!(
            verify_hybrid_trust_store_for_qa_node(
                &empty_scopes,
                "mac-qa-a",
                "gcp-pm-seoul",
                &projects
            ),
            Err(ClientError::Forbidden { ref code, .. }) if code == "missing_qa_node_scope"
        ));
    }

    #[tokio::test]
    async fn disabled_and_class_b_off_fail_closed_without_channel_calls() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device("mac-qa-a", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;

        let disabled = EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::disabled("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        );
        assert!(matches!(
            disabled.health().await,
            Err(ClientError::Forbidden { ref code, .. })
                if code == ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE
        ));
        assert_eq!(coord.state.lock().await.handshake_count, 0);

        let id2 = coord
            .enroll_device("mac-qa-b", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let class_b_off = EncryptedRemoteTransport::new(
            id2,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_class_b_enabled(false)
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        );
        assert!(matches!(
            class_b_off.health().await,
            Err(ClientError::Forbidden { ref code, .. })
                if code == ENCRYPTED_REMOTE_TRANSPORT_DISABLED_CODE
        ));
        assert_eq!(coord.state.lock().await.handshake_count, 0);
    }

    #[tokio::test]
    async fn wrong_host_pin_non_qa_role_and_stale_generation_fail_closed() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let mut wrong_pin_id = coord
            .enroll_device(
                "mac-qa-bad-pin",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let fake_host_noise = NoiseStaticKeypair::generate().expect("fake host noise");
        wrong_pin_id.host_pin.noise_static_public_key = *fake_host_noise.public_key();
        let bad_pin_transport = EncryptedRemoteTransport::new(
            wrong_pin_id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        );
        assert!(matches!(
            bad_pin_transport.health().await,
            Err(ClientError::Forbidden { .. })
        ));
        assert_eq!(coord.state.lock().await.exchange_count, 0);

        let wrong_role_id = coord
            .enroll_device(
                "mac-mobile-only",
                RemoteRole::MobileReadonly,
                vec!["proj-1".to_string()],
            )
            .await;
        let wrong_role_transport = EncryptedRemoteTransport::new(
            wrong_role_id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        );
        assert!(matches!(
            wrong_role_transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "invalid_remote_role"
        ));
        assert!(wrong_role_transport.is_revoked().await);

        let stale_id = coord
            .enroll_device(
                "mac-qa-stale",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        coord.state.lock().await.force_stale_generation = Some(0);
        let stale_transport = EncryptedRemoteTransport::new(
            stale_id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        );
        assert!(matches!(
            stale_transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "stale_connection_generation"
        ));
        assert_eq!(coord.state.lock().await.exchange_count, 0);
    }

    #[tokio::test]
    async fn two_isolated_runners_full_lifecycle_chunked_artifact_and_dedup() {
        let dir_a = TestDir::new("af-qa-node-a");
        let dir_b = TestDir::new("af-qa-node-b");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id_a = coord
            .enroll_device("mac-qa-a", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let id_b = coord
            .enroll_device("mac-qa-b", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;

        let transport_a = Arc::new(EncryptedRemoteTransport::new(
            id_a,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));
        let transport_b = Arc::new(EncryptedRemoteTransport::new(
            id_b,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        let artifact_bytes = vec![0x5a; REMOTE_INNER_CHUNK_MAX_BYTES * 2 + 1024];
        let calls_a = Arc::new(AtomicUsize::new(0));
        let calls_b = Arc::new(AtomicUsize::new(0));

        let mut opts_a = RunOptions::from_config_path(&dir_a.path().join("config.json"));
        opts_a.heartbeat_interval = Duration::from_millis(25);
        opts_a.enforce_hygiene = true;
        let runner_a = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-a"),
            "gcp-pm-seoul",
            transport_a.clone(),
            Arc::new(FakeProbe {
                device_id: "emulator-a".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls_a),
                artifact_bytes: artifact_bytes.clone(),
                exec_delay: Duration::from_millis(90),
            }),
            opts_a,
        )
        .expect("runner a");

        let mut opts_b = RunOptions::from_config_path(&dir_b.path().join("config.json"));
        opts_b.heartbeat_interval = Duration::from_millis(25);
        opts_b.enforce_hygiene = true;
        let runner_b = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-b"),
            "gcp-pm-seoul",
            transport_b.clone(),
            Arc::new(FakeProbe {
                device_id: "emulator-b".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls_b),
                artifact_bytes: artifact_bytes.clone(),
                exec_delay: Duration::from_millis(90),
            }),
            opts_b,
        )
        .expect("runner b");

        assert_eq!(runner_a.transport_kind(), TransportKind::EncryptedRemote);
        assert_eq!(runner_b.transport_kind(), TransportKind::EncryptedRemote);
        assert_ne!(runner_a.journal_dir(), runner_b.journal_dir());

        coord.enqueue_job(make_sample_job("req-1", "lease-1")).await;

        let out_a = runner_a.run_once().await.expect("runner a run_once");
        let out_b = runner_b.run_once().await.expect("runner b run_once");

        assert!(matches!(
            out_a,
            RunOnceOutcome::Reported {
                ref request_id,
                ref verdict,
                artifacts_uploaded: 1,
                ..
            } if request_id == "req-1" && verdict == "PASS"
        ));
        assert_eq!(out_b, RunOnceOutcome::Idle);
        assert_eq!(calls_a.load(Ordering::SeqCst), 1);
        assert_eq!(calls_b.load(Ordering::SeqCst), 0);

        let health = transport_a.health().await.expect("health");
        assert_eq!(health.ok, Some(true));

        let (stored_artifact, report_count, started_count, hb_count, report_is_done, report_sha) = {
            let st = coord.state.lock().await;
            let key = ("req-1".to_string(), "android".to_string(), 1);
            let rep = st.reports.get(&key).expect("stored report");
            (
                st.artifacts
                    .get(&("req-1".to_string(), "shot-1.png".to_string()))
                    .cloned()
                    .expect("stored artifact"),
                st.reports.len(),
                st.started_leases.len(),
                st.heartbeats.len(),
                rep.is_af_run_done,
                rep.result_sha256.clone(),
            )
        };
        assert_eq!(stored_artifact, artifact_bytes);
        assert_eq!(report_count, 1);
        assert_eq!(started_count, 1);
        assert!(hb_count >= 2);
        assert!(!report_is_done);

        let dup_req = crate::client::ReportAttemptRequest {
            lease_id: "lease-1".to_string(),
            node_id: "mac-qa-a".to_string(),
            af_run: Some("run-1".to_string()),
            verdict: "PASS".to_string(),
            code: None,
            reason_code: None,
            built_commit_sha: None,
            checkout_sha: None,
            artifact_sha256: None,
            installed_sha256: None,
            app_qa_run_id: None,
            device_id: None,
            device_name: None,
            os_version: None,
            devices: Vec::new(),
            required_test_ids: Vec::new(),
            tests: Vec::new(),
            failed_step: None,
            result_sha256: Some(report_sha),
        };
        let dup_resp = transport_a
            .report("req-1", "android", 1, &dup_req)
            .await
            .expect("idempotent duplicate report");
        assert_eq!(dup_resp["idempotent"], json!(true));
        assert_eq!(coord.state.lock().await.reports.len(), 1);

        let mut conflict_req = dup_req;
        conflict_req.result_sha256 = Some("f".repeat(64));
        assert!(matches!(
            transport_a.report("req-1", "android", 1, &conflict_req).await,
            Err(ClientError::HttpStatus { status: 409, ref code, .. }) if code == "result_conflict"
        ));
        assert_eq!(coord.state.lock().await.reports.len(), 1);

        assert_eq!(
            runner_a.run_once().await.expect("second run_once"),
            RunOnceOutcome::Idle
        );
        assert_eq!(calls_a.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn connection_drop_recovers_journaled_report_via_resumption_ticket_without_reexec() {
        let dir = TestDir::new("af-qa-resume");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device("mac-qa-r", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let clock = Arc::new(AtomicU64::new(10_000));
        let clock_clone = Arc::clone(&clock);
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(move || clock_clone.load(Ordering::SeqCst))),
            Arc::clone(&coord),
        ));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut opts = RunOptions::from_config_path(&dir.path().join("config.json"));
        opts.heartbeat_interval = Duration::from_millis(50);
        let runner = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-r"),
            "gcp-pm-seoul",
            transport.clone(),
            Arc::new(FakeProbe {
                device_id: "emulator-r".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(10),
            }),
            opts,
        )
        .expect("runner");

        coord
            .enqueue_job(make_sample_job("req-rec", "lease-rec"))
            .await;
        coord.state.lock().await.drop_next_report = true;

        let first = runner.run_once().await;
        assert!(matches!(
            first,
            Err(RunnerError::Client(ClientError::Transport(_)))
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(coord.state.lock().await.reports.len(), 0);
        assert_eq!(transport.active_connection_generation().await, None);

        clock.store(15_000, Ordering::SeqCst);
        coord.state.lock().await.clock_ms = 15_000;
        let second = runner.run_once().await.expect("recovery run_once");
        assert_eq!(second, RunOnceOutcome::Idle);
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let st = coord.state.lock().await;
        assert_eq!(st.reports.len(), 1);
        assert_eq!(st.auth_count, 1);
        assert_eq!(st.resume_count, 1);
        assert!(transport.active_connection_generation().await.unwrap() > 1);
    }

    #[tokio::test]
    async fn resume_ticket_rejected_401_and_server_restart_recover_via_full_reauth() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device("mac-qa-rst", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        assert!(transport.health().await.is_ok());
        assert_eq!(coord.state.lock().await.auth_count, 1);

        coord
            .state
            .lock()
            .await
            .fail_next_resume_with_ticket_invalid = true;
        transport.simulate_transport_drop().await;
        assert!(transport.health().await.is_ok());
        assert!(!transport.is_revoked().await);
        assert_eq!(coord.state.lock().await.auth_count, 2);

        coord
            .state
            .lock()
            .await
            .fail_next_exchange_with_session_closed = true;
        let reset_err = transport.health().await.unwrap_err();
        assert!(matches!(reset_err, ClientError::Transport(_)));
        assert!(!transport.is_revoked().await);
        assert!(transport.health().await.is_ok());
        assert_eq!(coord.state.lock().await.auth_count, 3);

        coord.state.lock().await.delay_next_resume_ms = Some(200);
        transport.simulate_transport_drop().await;
        let timed_out = tokio::time::timeout(Duration::from_millis(30), transport.health()).await;
        assert!(timed_out.is_err());
        assert!(!transport.is_revoked().await);
        assert!(transport.health().await.is_ok());
        assert_eq!(coord.state.lock().await.auth_count, 4);

        coord.revoke_device("mac-qa-rst").await;
        transport.simulate_transport_drop().await;
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "device_revoked"
        ));
        assert!(transport.is_revoked().await);
    }

    #[tokio::test]
    async fn revocation_rejects_and_isolates_peer_without_fallback() {
        let dir_a = TestDir::new("af-qa-revoke-a");
        let dir_b = TestDir::new("af-qa-revoke-b");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id_a = coord
            .enroll_device("mac-qa-a", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let id_b = coord
            .enroll_device("mac-qa-b", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;

        let transport_a = Arc::new(EncryptedRemoteTransport::new(
            id_a,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));
        let transport_b = Arc::new(EncryptedRemoteTransport::new(
            id_b,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        assert!(transport_a.health().await.is_ok());
        assert!(transport_b.health().await.is_ok());

        coord.revoke_device("mac-qa-a").await;
        let before_exchanges = coord.state.lock().await.exchange_count;

        let err_1 = transport_a.health().await.unwrap_err();
        assert!(matches!(
            err_1,
            ClientError::Forbidden { ref code, .. } if code == "device_revoked"
        ));
        assert!(transport_a.is_revoked().await);

        let after_first = coord.state.lock().await.exchange_count;
        assert_eq!(after_first, before_exchanges + 1);

        let err_2 = transport_a.health().await.unwrap_err();
        assert!(matches!(
            err_2,
            ClientError::Forbidden { ref code, .. } if code == "device_revoked"
        ));
        assert_eq!(coord.state.lock().await.exchange_count, after_first);

        let calls_b = Arc::new(AtomicUsize::new(0));
        let opts_b = RunOptions::from_config_path(&dir_b.path().join("config.json"));
        let runner_b = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-b"),
            "gcp-pm-seoul",
            transport_b,
            Arc::new(FakeProbe {
                device_id: "emulator-b".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls_b),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(10),
            }),
            opts_b,
        )
        .expect("runner b");

        coord.enqueue_job(make_sample_job("req-b", "lease-b")).await;
        let outcome_b = runner_b.run_once().await.expect("peer b continues");
        assert!(matches!(outcome_b, RunOnceOutcome::Reported { .. }));
        assert_eq!(calls_b.load(Ordering::SeqCst), 1);

        let opts_a = RunOptions::from_config_path(&dir_a.path().join("config.json"));
        let calls_a = Arc::new(AtomicUsize::new(0));
        let runner_a = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-a"),
            "gcp-pm-seoul",
            transport_a,
            Arc::new(FakeProbe {
                device_id: "emulator-a".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls_a),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(10),
            }),
            opts_a,
        )
        .expect("runner a");
        coord
            .enqueue_job(make_sample_job("req-a-revoked", "lease-a-revoked"))
            .await;
        assert!(matches!(
            runner_a.run_once().await,
            Err(RunnerError::Client(ClientError::Forbidden { ref code, .. }))
                if code == "device_revoked"
        ));
        assert_eq!(calls_a.load(Ordering::SeqCst), 0);
        assert_eq!(coord.state.lock().await.reports.len(), 1);
    }

    #[tokio::test]
    async fn coordinator_journal_isolation_separates_same_request_id() {
        let base_dir = TestDir::new("af-qa-journal-iso");
        let coord_a = MockCoordinator::new("coord-seoul-a", 10_000);
        let coord_b = MockCoordinator::new("coord-seoul-b", 10_000);
        let id_a = coord_a
            .enroll_device(
                "mac-qa-shared",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let id_b = coord_b
            .enroll_device(
                "mac-qa-shared",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;

        let make_runner =
            |coord_id: &str, id: EncryptedRemoteIdentity, coord: Arc<MockCoordinator>| {
                let calls = Arc::new(AtomicUsize::new(0));
                let mut opts = RunOptions::from_config_path(&base_dir.path().join("config.json"));
                opts.journal_dir = base_dir.path().join("journal");
                let transport = Arc::new(EncryptedRemoteTransport::new(
                    id,
                    EncryptedRemoteTransportConfig::opt_in(coord_id.to_string())
                        .with_clock(Arc::new(|| 10_000)),
                    coord,
                ));
                let runner = QaNodeRunner::with_coordinator_transport(
                    make_node_config("mac-qa-shared"),
                    coord_id,
                    transport,
                    Arc::new(FakeProbe {
                        device_id: "emulator-1".to_string(),
                    }),
                    Arc::new(FakeExecutor {
                        calls: Arc::clone(&calls),
                        artifact_bytes: Vec::new(),
                        exec_delay: Duration::from_millis(5),
                    }),
                    opts,
                )
                .expect("runner");
                (runner, calls)
            };

        let (runner_a, calls_a) = make_runner("coord-seoul-a", id_a, Arc::clone(&coord_a));
        let (runner_b, calls_b) = make_runner("coord-seoul-b", id_b, Arc::clone(&coord_b));
        assert_ne!(runner_a.journal_dir(), runner_b.journal_dir());

        coord_a
            .enqueue_job(make_sample_job("req-same", "lease-a"))
            .await;
        coord_b
            .enqueue_job(make_sample_job("req-same", "lease-b"))
            .await;

        assert!(matches!(
            runner_a.run_once().await.expect("coord a"),
            RunOnceOutcome::Reported { .. }
        ));
        assert!(matches!(
            runner_b.run_once().await.expect("coord b"),
            RunOnceOutcome::Reported { .. }
        ));
        assert_eq!(calls_a.load(Ordering::SeqCst), 1);
        assert_eq!(calls_b.load(Ordering::SeqCst), 1);
        assert_eq!(coord_a.state.lock().await.reports.len(), 1);
        assert_eq!(coord_b.state.lock().await.reports.len(), 1);
    }

    #[tokio::test]
    async fn gate_heartbeat_timeout_and_decrypt_error_drop_session_and_recover() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device("mac-qa-tmo", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        assert!(transport.health().await.is_ok());
        let gen_1 = transport.active_connection_generation().await.unwrap();
        coord
            .state
            .lock()
            .await
            .active_leases
            .insert("lease-tmo".to_string(), "mac-qa-tmo".to_string());
        coord.state.lock().await.delay_next_exchange_ms = Some(250);

        let timed_out = tokio::time::timeout(
            Duration::from_millis(30),
            transport.heartbeat("req-tmo", "android", 1, "lease-tmo", "mac-qa-tmo", 60_000),
        )
        .await;
        assert!(timed_out.is_err());
        assert_eq!(transport.active_connection_generation().await, None);
        assert!(!transport.is_revoked().await);

        let hb_ok = transport
            .heartbeat("req-tmo", "android", 1, "lease-tmo", "mac-qa-tmo", 60_000)
            .await
            .expect("reconnect heartbeat succeeds");
        assert!(hb_ok.confirms_running_lease());
        let gen_2 = transport.active_connection_generation().await.unwrap();
        assert!(gen_2 > gen_1);

        coord.state.lock().await.corrupt_next_response = true;
        let decrypt_err = transport
            .heartbeat("req-tmo", "android", 1, "lease-tmo", "mac-qa-tmo", 60_000)
            .await
            .unwrap_err();
        assert!(matches!(decrypt_err, ClientError::Transport(_)));
        assert_eq!(transport.active_connection_generation().await, None);
        assert!(!transport.is_revoked().await);

        let hb_after_corrupt = transport
            .heartbeat("req-tmo", "android", 1, "lease-tmo", "mac-qa-tmo", 60_000)
            .await
            .expect("fresh handshake recovers after decrypt failure");
        assert!(hb_after_corrupt.confirms_running_lease());
        assert!(transport.active_connection_generation().await.unwrap() > gen_2);
    }

    #[tokio::test]
    async fn reconnect_after_60s_ticket_expiry_performs_full_reauth_and_respects_revocation() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device("mac-qa-60s", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let clock = Arc::new(AtomicU64::new(10_000));
        let clock_clone = Arc::clone(&clock);
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(move || clock_clone.load(Ordering::SeqCst))),
            Arc::clone(&coord),
        ));

        assert!(transport.health().await.is_ok());
        let gen_1 = transport.active_connection_generation().await.unwrap();
        assert_eq!(coord.state.lock().await.auth_count, 1);

        clock.store(75_000, Ordering::SeqCst);
        coord.state.lock().await.clock_ms = 75_000;
        transport.simulate_transport_drop().await;

        assert!(transport.health().await.is_ok());
        let gen_2 = transport.active_connection_generation().await.unwrap();
        assert!(gen_2 > gen_1);
        assert_eq!(coord.state.lock().await.auth_count, 2);
        assert_eq!(coord.state.lock().await.resume_count, 0);
        assert!(!transport.is_revoked().await);

        let id_strict = coord
            .enroll_device(
                "mac-qa-strict-resume",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let strict_clock = Arc::new(AtomicU64::new(75_000));
        let strict_clock_clone = Arc::clone(&strict_clock);
        let strict_transport = EncryptedRemoteTransport::new(
            id_strict,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_full_reauth_on_reconnect(false)
                .with_clock(Arc::new(move || strict_clock_clone.load(Ordering::SeqCst))),
            Arc::clone(&coord),
        );
        assert!(strict_transport.health().await.is_ok());
        strict_clock.store(140_000, Ordering::SeqCst);
        coord.state.lock().await.clock_ms = 140_000;
        strict_transport.simulate_transport_drop().await;
        assert!(matches!(
            strict_transport.health().await,
            Err(ClientError::Unauthorized { ref code, .. })
                if code == "resumption_ticket_unavailable"
        ));

        coord.revoke_device("mac-qa-60s").await;
        clock.store(145_000, Ordering::SeqCst);
        coord.state.lock().await.clock_ms = 145_000;
        transport.simulate_transport_drop().await;
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "device_revoked"
        ));
        assert!(transport.is_revoked().await);
    }

    #[tokio::test]
    async fn project_scope_violation_rejected_at_transport_and_runner_without_affecting_session() {
        let dir = TestDir::new("af-qa-project-scope");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device(
                "mac-qa-scope",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        let mut wrong_project_job = make_sample_job("req-wrong-proj", "lease-wrong-proj");
        wrong_project_job.project_id = "proj-forbidden".to_string();
        coord.enqueue_job(wrong_project_job).await;

        let claim_err = transport
            .claim(&ClaimJobRequest {
                node_id: "mac-qa-scope".to_string(),
                platforms: vec!["android".to_string()],
                project_ids: vec!["proj-1".to_string()],
                lease_ttl_ms: 60_000,
            })
            .await
            .unwrap_err();
        assert!(matches!(
            claim_err,
            ClientError::Forbidden { ref code, .. } if code == "project_scope_denied"
        ));
        assert!(!transport.is_revoked().await);
        assert!(
            !coord
                .state
                .lock()
                .await
                .active_leases
                .contains_key("lease-wrong-proj")
        );

        let calls = Arc::new(AtomicUsize::new(0));
        let opts = RunOptions::from_config_path(&dir.path().join("config.json"));
        let runner = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-scope"),
            "gcp-pm-seoul",
            transport,
            Arc::new(FakeProbe {
                device_id: "emulator-scope".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(5),
            }),
            opts,
        )
        .expect("runner");

        coord
            .enqueue_job(make_sample_job("req-allowed", "lease-allowed"))
            .await;
        assert!(matches!(
            runner.run_once().await.expect("allowed project succeeds"),
            RunOnceOutcome::Reported { .. }
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let dir_runner = TestDir::new("af-qa-runner-scope");
        let calls_r = Arc::new(AtomicUsize::new(0));
        let id_broad = coord
            .enroll_device(
                "mac-qa-runner-only",
                RemoteRole::QaNode,
                vec!["proj-1".to_string(), "proj-forbidden".to_string()],
            )
            .await;
        let transport_broad = Arc::new(EncryptedRemoteTransport::new(
            id_broad,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));
        let mut wrong_runner_job = make_sample_job("req-runner-wrong", "lease-runner-wrong");
        wrong_runner_job.project_id = "proj-forbidden".to_string();
        coord.enqueue_job(wrong_runner_job).await;
        let runner_scoped = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-runner-only"),
            "gcp-pm-seoul",
            transport_broad,
            Arc::new(FakeProbe {
                device_id: "emulator-r".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls_r),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(5),
            }),
            RunOptions::from_config_path(&dir_runner.path().join("config.json")),
        )
        .expect("runner scoped");
        assert!(matches!(
            runner_scoped.run_once().await,
            Err(RunnerError::Client(ClientError::Forbidden { ref code, .. }))
                if code == "project_scope_denied"
        ));
        assert_eq!(calls_r.load(Ordering::SeqCst), 0);
        assert!(
            !coord
                .state
                .lock()
                .await
                .active_leases
                .contains_key("lease-runner-wrong")
        );
    }

    #[tokio::test]
    async fn runner_with_coordinator_transport_rejects_empty_project_ids() {
        let dir = TestDir::new("af-qa-empty-projects");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let identity = coord
            .enroll_device(
                "mac-qa-empty",
                RemoteRole::QaNode,
                vec!["proj-1".to_owned()],
            )
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            identity,
            EncryptedRemoteTransportConfig::disabled("gcp-pm-seoul".to_owned()),
            coord,
        ));
        let mut cfg = make_node_config("mac-qa-empty");
        cfg.project_ids.clear();
        let res = QaNodeRunner::with_coordinator_transport(
            cfg,
            "gcp-pm-seoul",
            transport,
            Arc::new(FakeProbe {
                device_id: "emulator-e".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::new(AtomicUsize::new(0)),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(5),
            }),
            RunOptions::from_config_path(&dir.path().join("config.json")),
        );
        assert!(matches!(res, Err(RunnerError::Config(_))));
    }

    #[tokio::test]
    async fn execution_heartbeat_timeout_does_not_hang_or_abort_job() {
        let dir = TestDir::new("af-qa-exec-hb-tmo");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device(
                "mac-qa-exec-hb",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));
        let calls = Arc::new(AtomicUsize::new(0));
        let mut opts = RunOptions::from_config_path(&dir.path().join("config.json"));
        opts.lease_ttl_ms = 200;
        opts.heartbeat_interval = Duration::from_millis(20);
        let runner = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-exec-hb"),
            "gcp-pm-seoul",
            transport,
            Arc::new(FakeProbe {
                device_id: "emulator-hb".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(220),
            }),
            opts,
        )
        .expect("runner");

        coord
            .enqueue_job(make_sample_job("req-exec-hb", "lease-exec-hb"))
            .await;
        coord.state.lock().await.delay_next_exchange_ms = Some(500);
        let outcome = tokio::time::timeout(Duration::from_secs(3), runner.run_once())
            .await
            .expect("run_once must not hang")
            .expect("run_once succeeds");
        assert!(matches!(outcome, RunOnceOutcome::Reported { .. }));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn sequential_257_requests_close_streams_and_accept_response_end() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device("mac-qa-257", RemoteRole::QaNode, vec!["proj-1".to_string()])
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        for idx in 0..257u32 {
            if idx == 100 {
                coord.state.lock().await.send_response_end = false;
            } else if idx == 150 {
                coord.state.lock().await.send_response_end = true;
            }
            let h = transport.health().await.expect("health request succeeds");
            assert_eq!(h.ok, Some(true));
        }

        let st = coord.state.lock().await;
        assert_eq!(st.auth_count, 1);
        assert_eq!(st.handshake_count, 1);
        assert_eq!(st.exchange_count, 257);
        assert!(st.active.values().all(|conn| conn.open_streams.is_empty()));
        drop(st);

        let id_bad = coord
            .enroll_device(
                "mac-qa-bad-end",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let mut init =
            NoiseInitiator::new(&id_bad.noise_keypair, id_bad.host_pin.clone()).expect("init");
        let msg1 = init.write_msg1().expect("msg1");
        let ch = coord
            .open_handshake(RemoteHandshakeHello {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                msg1: RedactedBytes(msg1),
            })
            .await
            .expect("open");
        let (unauth_c, hh) = init
            .read_msg2(
                ch.msg2.as_slice(),
                *ch.session_id.as_bytes(),
                1,
                10,
                RekeyPolicy::default(),
            )
            .expect("read_msg2");
        let mut auth_payload = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: id_bad.host_pin.host_id.clone(),
            host_key_epoch: id_bad.host_pin.host_key_epoch,
            device_id: id_bad.device_id.clone(),
            device_key_epoch: id_bad.device_key_epoch,
            noise_handshake_hash: RedactedArray(hh),
            connection_id: ch.connection_id.clone(),
            session_generation: ch.session_generation,
            challenge: ch.challenge,
            expires_at_ms: ch.expires_at_ms,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth_payload).expect("tx");
        auth_payload.signature = RedactedBytes(id_bad.signing_key.sign(&transcript).await.unwrap());
        let mut unauth_c = unauth_c;
        let auth_ct = unauth_c
            .encrypt_control_frame(RemoteFrameKind::Auth, &auth_payload.encode().unwrap(), 10)
            .expect("enc auth");
        let auth_ok_ct = coord
            .send_control(&ch.connection_id, auth_ct)
            .await
            .expect("send auth");
        let (mut client_t, _) = unauth_c
            .complete_initiator_auth_ok(
                &auth_ok_ct,
                &id_bad.host_pin.host_id,
                id_bad.host_pin.host_key_epoch,
                &id_bad.device_id,
                id_bad.device_key_epoch,
            )
            .expect("auth ok");
        let hdr = serde_json::to_vec(&TunnelHttpResponseHeader {
            status: 200,
            headers: Vec::new(),
        })
        .unwrap();
        let bad_frames = {
            let mut st = coord.state.lock().await;
            let conn = st.active.get_mut(&ch.connection_id).unwrap();
            vec![
                conn.transport
                    .encrypt_frame(RemoteFrameKind::HttpResponse, 0, 1, &hdr, 10)
                    .unwrap(),
                conn.transport
                    .encrypt_frame(RemoteFrameKind::End, 0, 1, b"nonempty", 10)
                    .unwrap(),
            ]
        };
        assert!(matches!(
            decrypt_tunnel_http_response(&mut client_t, 1, &bad_frames),
            Err(ClientError::Transport(_))
        ));

        let mut client_t2 = {
            let id_bad2 = coord
                .enroll_device(
                    "mac-qa-bad-trail",
                    RemoteRole::QaNode,
                    vec!["proj-1".to_string()],
                )
                .await;
            let mut init2 =
                NoiseInitiator::new(&id_bad2.noise_keypair, id_bad2.host_pin.clone()).unwrap();
            let msg1 = init2.write_msg1().unwrap();
            let ch2 = coord
                .open_handshake(RemoteHandshakeHello {
                    protocol_version: REMOTE_PROTOCOL_VERSION,
                    msg1: RedactedBytes(msg1),
                })
                .await
                .unwrap();
            let (mut unauth2, hh2) = init2
                .read_msg2(
                    ch2.msg2.as_slice(),
                    *ch2.session_id.as_bytes(),
                    1,
                    10,
                    RekeyPolicy::default(),
                )
                .unwrap();
            let mut ap2 = RemoteAuthPayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: id_bad2.host_pin.host_id.clone(),
                host_key_epoch: id_bad2.host_pin.host_key_epoch,
                device_id: id_bad2.device_id.clone(),
                device_key_epoch: id_bad2.device_key_epoch,
                noise_handshake_hash: RedactedArray(hh2),
                connection_id: ch2.connection_id.clone(),
                session_generation: ch2.session_generation,
                challenge: ch2.challenge,
                expires_at_ms: ch2.expires_at_ms,
                signature: RedactedBytes(Vec::new()),
            };
            let tx2 = auth_signing_transcript(&ap2).unwrap();
            ap2.signature = RedactedBytes(id_bad2.signing_key.sign(&tx2).await.unwrap());
            let ct2 = unauth2
                .encrypt_control_frame(RemoteFrameKind::Auth, &ap2.encode().unwrap(), 10)
                .unwrap();
            let ok2 = coord.send_control(&ch2.connection_id, ct2).await.unwrap();
            let (ct_out, _) = unauth2
                .complete_initiator_auth_ok(
                    &ok2,
                    &id_bad2.host_pin.host_id,
                    id_bad2.host_pin.host_key_epoch,
                    &id_bad2.device_id,
                    id_bad2.device_key_epoch,
                )
                .unwrap();
            (ch2.connection_id, ct_out)
        };
        let bad_trail = {
            let mut st = coord.state.lock().await;
            let conn = st.active.get_mut(&client_t2.0).unwrap();
            vec![
                conn.transport
                    .encrypt_frame(RemoteFrameKind::HttpResponse, 0, 1, &hdr, 10)
                    .unwrap(),
                conn.transport
                    .encrypt_frame(RemoteFrameKind::End, 0, 1, &[], 10)
                    .unwrap(),
                conn.transport
                    .encrypt_frame(RemoteFrameKind::HttpDataResponse, 0, 1, b"late", 10)
                    .unwrap(),
            ]
        };
        assert!(matches!(
            decrypt_tunnel_http_response(&mut client_t2.1, 1, &bad_trail),
            Err(ClientError::Transport(_))
        ));
    }

    #[tokio::test]
    async fn server_restart_resets_generation_to_1_and_recovers_via_full_reauth() {
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device(
                "mac-qa-restart-gen",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        assert!(transport.health().await.is_ok());
        assert_eq!(transport.active_connection_generation().await, Some(1));

        transport.simulate_transport_drop().await;
        assert!(transport.health().await.is_ok());
        assert_eq!(transport.active_connection_generation().await, Some(2));
        assert_eq!(coord.state.lock().await.auth_count, 1);
        assert_eq!(coord.state.lock().await.resume_count, 1);

        coord.simulate_server_restart().await;
        transport.simulate_transport_drop().await;
        assert!(transport.health().await.is_ok());
        assert_eq!(transport.active_connection_generation().await, Some(1));
        assert!(!transport.is_revoked().await);
        assert_eq!(coord.state.lock().await.auth_count, 2);

        assert!(transport.health().await.is_ok());
        assert_eq!(transport.active_connection_generation().await, Some(1));

        let id_strict = coord
            .enroll_device(
                "mac-qa-restart-strict",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let strict_transport = Arc::new(EncryptedRemoteTransport::new(
            id_strict,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_full_reauth_on_reconnect(false)
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));
        assert!(strict_transport.health().await.is_ok());
        strict_transport.simulate_transport_drop().await;
        assert!(strict_transport.health().await.is_ok());
        let strict_gen_before = strict_transport
            .active_connection_generation()
            .await
            .unwrap();
        assert!(strict_gen_before >= 2);
        coord.simulate_server_restart().await;
        strict_transport.simulate_transport_drop().await;
        assert!(matches!(
            strict_transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "stale_connection_generation"
        ));

        coord.revoke_device("mac-qa-restart-gen").await;
        coord.simulate_server_restart().await;
        transport.simulate_transport_drop().await;
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "device_revoked"
        ));
        assert!(transport.is_revoked().await);
    }

    #[tokio::test]
    async fn encrypted_error_frame_handles_revocation_reset_and_stream_errors() {
        let dir = TestDir::new("af-qa-err-frame");
        let coord = MockCoordinator::new("gcp-pm-seoul", 10_000);
        let id = coord
            .enroll_device(
                "mac-qa-err-frame",
                RemoteRole::QaNode,
                vec!["proj-1".to_string()],
            )
            .await;
        let transport = Arc::new(EncryptedRemoteTransport::new(
            id,
            EncryptedRemoteTransportConfig::opt_in("gcp-pm-seoul".to_string())
                .with_clock(Arc::new(|| 10_000)),
            Arc::clone(&coord),
        ));

        assert!(transport.health().await.is_ok());
        let gen_before = transport.active_connection_generation().await.unwrap();

        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: None,
            code: "project_scope_denied".to_string(),
            message: "outside scope".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "project_scope_denied"
        ));
        assert!(!transport.is_revoked().await);
        assert_eq!(
            transport.active_connection_generation().await,
            Some(gen_before)
        );
        assert!(transport.health().await.is_ok());

        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: Some(0),
            code: "payload_too_large".to_string(),
            message: "too big".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::HttpStatus { status: 413, ref code, .. }) if code == "payload_too_large"
        ));
        assert_eq!(
            transport.active_connection_generation().await,
            Some(gen_before)
        );

        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: None,
            code: "response_encrypt_failed".to_string(),
            message: "chunk failed".to_string(),
            mid_stream: true,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::HttpStatus { status: 502, ref code, .. })
                if code == "response_encrypt_failed"
        ));
        assert_eq!(
            transport.active_connection_generation().await,
            Some(gen_before)
        );

        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: None,
            code: "payload_too_large".to_string(),
            message: "trailing".to_string(),
            mid_stream: false,
            trailing_end: true,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Transport(_))
        ));
        assert!(transport.health().await.is_ok());

        let auth_before_reset = coord.state.lock().await.auth_count;
        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: Some(0),
            code: "session_closed".to_string(),
            message: "closed".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Transport(ref msg)) if msg.contains("session_closed")
        ));
        assert!(!transport.is_revoked().await);
        assert_eq!(transport.active_connection_generation().await, None);
        assert!(transport.health().await.is_ok());
        assert_eq!(coord.state.lock().await.auth_count, auth_before_reset + 1);

        let auth_before_invalid = coord.state.lock().await.auth_count;
        let gen_before_invalid = transport.active_connection_generation().await.unwrap();
        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: None,
            code: "invalid_frame".to_string(),
            message: "malformed frame".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Transport(ref msg)) if msg.contains("invalid_frame")
        ));
        assert!(!transport.is_revoked().await);
        assert_eq!(transport.active_connection_generation().await, None);
        assert!(transport.health().await.is_ok());
        assert_eq!(coord.state.lock().await.auth_count, auth_before_invalid + 1);
        assert!(transport.active_connection_generation().await.unwrap() > gen_before_invalid);

        let gen_before_boot_hold = transport.active_connection_generation().await.unwrap();
        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: None,
            code: "host_boot_hold".to_string(),
            message: "boot hold".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::HttpStatus { status: 503, ref code, .. }) if code == "host_boot_hold"
        ));
        assert_eq!(
            transport.active_connection_generation().await,
            Some(gen_before_boot_hold)
        );

        let wrong_sid = 999;
        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: Some(wrong_sid),
            code: "payload_too_large".to_string(),
            message: "wrong stream".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Transport(ref msg)) if msg.contains("stream_id")
        ));
        assert!(transport.health().await.is_ok());

        let calls = Arc::new(AtomicUsize::new(0));
        let opts = RunOptions::from_config_path(&dir.path().join("config.json"));
        let runner = QaNodeRunner::with_coordinator_transport(
            make_node_config("mac-qa-err-frame"),
            "gcp-pm-seoul",
            transport.clone(),
            Arc::new(FakeProbe {
                device_id: "emulator-err".to_string(),
            }),
            Arc::new(FakeExecutor {
                calls: Arc::clone(&calls),
                artifact_bytes: Vec::new(),
                exec_delay: Duration::from_millis(10),
            }),
            opts,
        )
        .expect("runner");
        let journal = JobJournal::new_strict(runner.journal_dir().to_path_buf());

        let cancel_entry = JournalEntry::new_reserved(
            "req-err-cancel".to_string(),
            "android".to_string(),
            1,
            "dq-err-cancel-1".to_string(),
            "lease-err-cancel".to_string(),
        )
        .with_cancel_acking("lease-err-cancel".to_string());
        journal
            .reserve_exclusive(&cancel_entry)
            .expect("reserve cancel");
        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: Some("/cancel-ack"),
            stream_id: None,
            code: "host_boot_hold".to_string(),
            message: "boot hold".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert_eq!(
            runner
                .recover_stale_journals()
                .await
                .expect("cancel boot hold"),
            0
        );
        assert!(matches!(
            journal.list_entries().unwrap()[0].state,
            JournalState::CancelAcking { .. }
        ));
        assert_eq!(
            runner
                .recover_stale_journals()
                .await
                .expect("cancel retry ok"),
            1
        );
        assert!(matches!(
            &journal.list_entries().unwrap()[0].state,
            JournalState::Completed { outcome, .. } if outcome == "cancelled"
        ));

        let report_body = ReportAttemptRequest {
            lease_id: "lease-err-report".to_string(),
            node_id: "mac-qa-err-frame".to_string(),
            af_run: Some("run-err-report".to_string()),
            verdict: QaVerdict::Pass.as_str().to_string(),
            code: None,
            reason_code: None,
            built_commit_sha: None,
            checkout_sha: None,
            artifact_sha256: None,
            installed_sha256: None,
            app_qa_run_id: Some("dq-err-report-1".to_string()),
            device_id: Some("emulator-err".to_string()),
            device_name: Some("Emulator emulator-err".to_string()),
            os_version: Some("14".to_string()),
            devices: Vec::new(),
            required_test_ids: Vec::new(),
            tests: Vec::new(),
            failed_step: None,
            result_sha256: Some("a".repeat(64)),
        };
        let report_entry = JournalEntry::new_reserved(
            "req-err-report".to_string(),
            "android".to_string(),
            1,
            "dq-err-report-1".to_string(),
            "lease-err-report".to_string(),
        )
        .with_reporting("lease-err-report".to_string(), report_body, "a".repeat(64));
        journal
            .reserve_exclusive(&report_entry)
            .expect("reserve report");
        for _ in 0..3 {
            coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
                target_suffix: Some("/report"),
                stream_id: None,
                code: "host_boot_hold".to_string(),
                message: "boot hold".to_string(),
                mid_stream: false,
                trailing_end: false,
            });
            assert_eq!(
                runner
                    .recover_stale_journals()
                    .await
                    .expect("report boot hold"),
                0
            );
            let entries = journal.list_entries().unwrap();
            let rep = entries
                .iter()
                .find(|e| e.request_id == "req-err-report")
                .expect("report entry");
            assert!(matches!(
                rep.state,
                JournalState::Reporting {
                    client_error_retries: 0,
                    ..
                }
            ));
        }
        assert_eq!(
            runner
                .recover_stale_journals()
                .await
                .expect("report retry ok"),
            1
        );
        let entries = journal.list_entries().unwrap();
        let rep = entries
            .iter()
            .find(|e| e.request_id == "req-err-report")
            .expect("report entry");
        assert!(matches!(
            &rep.state,
            JournalState::Completed { outcome, .. } if outcome == "reported"
        ));
        assert_eq!(coord.state.lock().await.reports.len(), 1);

        coord
            .state
            .lock()
            .await
            .active_leases
            .insert("lease-err-hb".to_string(), "mac-qa-err-frame".to_string());
        let gated_entry = JournalEntry::new_reserved(
            "req-err-hb".to_string(),
            "android".to_string(),
            1,
            "dq-err-hb-1".to_string(),
            "lease-err-hb".to_string(),
        )
        .with_gated("lease-err-hb".to_string(), None);
        journal
            .reserve_exclusive(&gated_entry)
            .expect("reserve gated");
        let auth_before_stale = coord.state.lock().await.auth_count;
        let gen_before_stale = transport.active_connection_generation().await.unwrap();
        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: Some("/heartbeat"),
            stream_id: None,
            code: "stale_connection_generation".to_string(),
            message: "stale".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        assert_eq!(runner.recover_stale_journals().await.expect("hb stale"), 0);
        assert!(!transport.is_revoked().await);
        assert_eq!(transport.active_connection_generation().await, None);
        let entries = journal.list_entries().unwrap();
        let hb_entry = entries
            .iter()
            .find(|e| e.request_id == "req-err-hb")
            .expect("hb entry");
        assert!(matches!(hb_entry.state, JournalState::Gated { .. }));
        assert_eq!(
            runner.recover_stale_journals().await.expect("hb recovered"),
            1
        );
        assert_eq!(coord.state.lock().await.auth_count, auth_before_stale + 1);
        assert!(transport.active_connection_generation().await.unwrap() > gen_before_stale);
        let entries = journal.list_entries().unwrap();
        let hb_entry = entries
            .iter()
            .find(|e| e.request_id == "req-err-hb")
            .expect("hb entry");
        assert!(matches!(
            &hb_entry.state,
            JournalState::Completed { outcome, .. } if outcome == "reported"
        ));

        coord.state.lock().await.next_error_frame = Some(MockErrorFrame {
            target_suffix: None,
            stream_id: None,
            code: "device_revoked".to_string(),
            message: "revoked".to_string(),
            mid_stream: false,
            trailing_end: false,
        });
        let before_revoke = coord.state.lock().await.exchange_count;
        assert!(matches!(
            transport.health().await,
            Err(ClientError::Forbidden { ref code, .. }) if code == "device_revoked"
        ));
        assert!(transport.is_revoked().await);
        let after_revoke = coord.state.lock().await.exchange_count;
        assert_eq!(after_revoke, before_revoke + 1);
        assert!(matches!(
            runner.run_once().await,
            Err(RunnerError::Client(ClientError::Forbidden { ref code, .. }))
                if code == "device_revoked"
        ));
        assert_eq!(coord.state.lock().await.exchange_count, after_revoke);
        assert_eq!(calls.load(Ordering::SeqCst), 0);
    }
}
