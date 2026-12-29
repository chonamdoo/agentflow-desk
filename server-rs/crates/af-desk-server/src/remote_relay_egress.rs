use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_protocol::{
    REMOTE_CHALLENGE_LEN, REMOTE_HANDSHAKE_MSG1_MAX_BYTES, REMOTE_INNER_CHUNK_MAX_BYTES,
    REMOTE_OUTER_FRAME_MAX_BYTES, REMOTE_PROTOCOL_NAME, REMOTE_PROTOCOL_VERSION,
    REMOTE_SESSION_ID_LEN, RemoteAuthOkPayload, RemoteFrameKind, validate_remote_identifier,
};
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::{SinkExt, StreamExt};
use http::header::HeaderValue;
use http::{HeaderMap, Method, Uri};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio::sync::watch;
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};
use url::Url;

use crate::config::{HostMode, parse_env_bool_flag};
use crate::encrypted_remote_ingress::{
    ChannelCancellation, EncryptedRemoteConfig, EncryptedRemoteSessionHub, HostRelaySigningKey,
    PendingRemoteHandshake, RELAY_ED25519_SEED_LEN, RemoteChannelHandle, RemoteIngressError,
    RemoteNoiseStaticKeypair as NoiseStaticKeypair, RemoteRecallProjectScope, RemoteRekeyPolicy,
    RemoteRelayConnectionState, RemoteRelayStatusHandle, RemoteRelayStatusSnapshot,
    RemoteResumptionTicketIssuer, RemoteResumptionTicketKey, ValidatedTunnelFrame,
    VerifiedRemoteSession, build_relay_host_proof_message, check_host_mode_for_relay_registration,
};
use crate::server::{ServerState, dispatch_encrypted_remote_http_request};

struct ScopedZeroVec(Vec<u8>);

impl ScopedZeroVec {
    fn as_slice(&self) -> &[u8] {
        &self.0
    }

    fn len(&self) -> usize {
        self.0.len()
    }

    fn to_vec(&self) -> Vec<u8> {
        self.0.clone()
    }
}

impl Drop for ScopedZeroVec {
    fn drop(&mut self) {
        self.0.fill(0);
        std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
    }
}

fn clear_string(s: &mut String) {
    s.replace_range(.., "");
    std::sync::atomic::compiler_fence(std::sync::atomic::Ordering::SeqCst);
}

pub const ENABLE_REMOTE_RELAY_ENV_VAR: &str = "AFDESK_ENABLE_REMOTE_RELAY";
pub const REMOTE_RELAY_URL_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_URL";
pub const REMOTE_RELAY_ALLOWED_HOSTS_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_ALLOWED_HOSTS";
pub const REMOTE_RELAY_HOST_ID_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_HOST_ID";
pub const REMOTE_RELAY_AUTH_MODE_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_AUTH_MODE";
pub const REMOTE_RELAY_KEY_FILE_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_KEY_FILE";
pub const REMOTE_RELAY_NOISE_KEY_FILE_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_NOISE_KEY_FILE";
pub const REMOTE_RELAY_HOST_KEY_EPOCH_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_HOST_KEY_EPOCH";
pub const REMOTE_RELAY_KR_ONLY_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_KR_ONLY";
pub const REMOTE_RELAY_REGION_ENV_VAR: &str = "AFDESK_REMOTE_RELAY_REGION";

pub const RELAY_HOST_WS_PATH: &str = "/v1/relay/host";
pub const SEOUL_REGION: &str = "asia-northeast3";
const RELAY_ENVELOPE_HEADER_LEN: usize = 1 + 1 + 16 + 4;
const RELAY_PROTOCOL_BYTE_VERSION: u8 = 1;
const ROUTE_ID_LEN: usize = 16;
const ENVELOPE_DATA: u8 = 0x01;
const ENVELOPE_CLIENT_ATTACHED: u8 = 0x02;
const ENVELOPE_CLIENT_DETACHED: u8 = 0x03;
const ENVELOPE_ERROR: u8 = 0x04;
const ENVELOPE_ACTIVATE_ROUTE: u8 = 0x05;

const MAX_PENDING_HTTP_BODY_BYTES: usize = 256 * 1024;
const MAX_HTTP_RESPONSE_BYTES: usize = 4 * 1024 * 1024;
const DEFAULT_MAX_ROUTES: usize = 64;
const DEFAULT_RECONNECT_INITIAL: Duration = Duration::from_millis(200);
const DEFAULT_RECONNECT_MAX: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);

type RouteId = [u8; ROUTE_ID_LEN];
type RelayWsStream = WebSocketStream<MaybeTlsStream<TcpStream>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteRelayAuthMode {
    Ed25519,
    Hmac,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRelayEgressConfig {
    pub enabled: bool,
    pub url: String,
    pub allowed_hosts: BTreeSet<String>,
    pub host_id: String,
    pub auth_mode: RemoteRelayAuthMode,
    pub key_file: PathBuf,
    pub noise_key_file: PathBuf,
    pub host_key_epoch: u64,
    pub kr_only: bool,
    pub region: Option<String>,
    pub reconnect_initial: Duration,
    pub reconnect_max: Duration,
    pub max_routes: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteRelayConfigError {
    InvalidFlag(&'static str),
    MissingRequired(&'static str),
    InvalidUrl(&'static str),
    HostNotAllowed,
    InsecureRemoteScheme,
    InvalidHostId,
    InvalidAuthMode,
    InvalidHostKeyEpoch,
    NonKoreaRegion,
    RefusedHostMode(HostMode),
    LegacyUpstreamUnsupported,
    KeyFileNotRegular(&'static str),
    KeyFilePermissions(&'static str),
    KeyFileRead(&'static str),
    InvalidKeyMaterial(&'static str),
}

impl RemoteRelayConfigError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::InvalidFlag(_) => "invalid_relay_config",
            Self::MissingRequired(_) => "missing_relay_config",
            Self::InvalidUrl(_) => "invalid_relay_url",
            Self::HostNotAllowed => "relay_host_not_allowed",
            Self::InsecureRemoteScheme => "insecure_relay_scheme",
            Self::InvalidHostId => "invalid_host_id",
            Self::InvalidAuthMode => "invalid_relay_auth_mode",
            Self::InvalidHostKeyEpoch => "invalid_host_key_epoch",
            Self::NonKoreaRegion => "relay_region_not_allowed",
            Self::RefusedHostMode(HostMode::BootHold) => "host_boot_hold",
            Self::RefusedHostMode(HostMode::Quarantine) => "host_quarantined",
            Self::RefusedHostMode(HostMode::Adopting) => "host_adopting",
            Self::RefusedHostMode(HostMode::Normal) => "host_mode_blocked",
            Self::LegacyUpstreamUnsupported => "legacy_upstream_unsupported",
            Self::KeyFileNotRegular(_) => "invalid_key_file",
            Self::KeyFilePermissions(_) => "insecure_key_file_permissions",
            Self::KeyFileRead(_) => "key_file_read_failed",
            Self::InvalidKeyMaterial(_) => "invalid_key_material",
        }
    }
}

impl std::fmt::Display for RemoteRelayConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidFlag(name) => write!(f, "invalid flag value for {name}"),
            Self::MissingRequired(name) => write!(f, "missing required setting {name}"),
            Self::InvalidUrl(reason) => write!(f, "invalid remote relay url: {reason}"),
            Self::HostNotAllowed => f.write_str("remote relay host is not in allowlist"),
            Self::InsecureRemoteScheme => {
                f.write_str("plain ws:// is only allowed for literal loopback hosts")
            }
            Self::InvalidHostId => f.write_str("invalid remote relay host id"),
            Self::InvalidAuthMode => f.write_str("remote relay auth mode must be ed25519 or hmac"),
            Self::InvalidHostKeyEpoch => f.write_str("remote relay host key epoch must be >= 1"),
            Self::NonKoreaRegion => f.write_str("kr_only requires asia-northeast3 region"),
            Self::RefusedHostMode(mode) => {
                write!(f, "remote relay refused in host mode {}", mode.as_str())
            }
            Self::LegacyUpstreamUnsupported => {
                f.write_str("remote relay cannot run with legacy upstream proxy")
            }
            Self::KeyFileNotRegular(name) => write!(f, "{name} must be a regular non-symlink file"),
            Self::KeyFilePermissions(name) => write!(f, "{name} permissions must be 0600"),
            Self::KeyFileRead(name) => write!(f, "failed to read {name}"),
            Self::InvalidKeyMaterial(name) => write!(f, "invalid key material in {name}"),
        }
    }
}

impl std::error::Error for RemoteRelayConfigError {}

fn is_loopback_host(host: &str) -> bool {
    let trimmed = host.trim_start_matches('[').trim_end_matches(']');
    if trimmed.eq_ignore_ascii_case("localhost") {
        return true;
    }
    trimmed.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback())
}

fn normalized_host_variants(parsed: &Url) -> Vec<String> {
    let Some(host) = parsed.host_str() else {
        return Vec::new();
    };
    let lower_host = host.to_ascii_lowercase();
    let mut out = vec![lower_host.clone()];
    if let Some(port) = parsed.port() {
        out.push(format!("{lower_host}:{port}"));
    }
    out
}

pub fn parse_allowed_hosts(raw: &str) -> BTreeSet<String> {
    raw.split(',')
        .map(|part| part.trim().to_ascii_lowercase())
        .filter(|part| !part.is_empty())
        .collect()
}

impl RemoteRelayEgressConfig {
    pub fn from_env(
        default_host_id: &str,
        host_mode: HostMode,
        has_legacy_upstream: bool,
    ) -> Result<Option<Self>, RemoteRelayConfigError> {
        Self::from_lookup(
            |name| env::var(name).ok(),
            default_host_id,
            host_mode,
            has_legacy_upstream,
        )
    }

    pub fn from_lookup<F>(
        get_var: F,
        default_host_id: &str,
        host_mode: HostMode,
        has_legacy_upstream: bool,
    ) -> Result<Option<Self>, RemoteRelayConfigError>
    where
        F: Fn(&str) -> Option<String>,
    {
        let enabled = match get_var(ENABLE_REMOTE_RELAY_ENV_VAR) {
            None => false,
            Some(raw) if raw.trim().is_empty() => false,
            Some(raw) => parse_env_bool_flag(&raw).ok_or(RemoteRelayConfigError::InvalidFlag(
                ENABLE_REMOTE_RELAY_ENV_VAR,
            ))?,
        };
        if !enabled {
            return Ok(None);
        }

        let url = get_var(REMOTE_RELAY_URL_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .ok_or(RemoteRelayConfigError::MissingRequired(
                REMOTE_RELAY_URL_ENV_VAR,
            ))?;
        let allowed_raw = get_var(REMOTE_RELAY_ALLOWED_HOSTS_ENV_VAR).ok_or(
            RemoteRelayConfigError::MissingRequired(REMOTE_RELAY_ALLOWED_HOSTS_ENV_VAR),
        )?;
        let allowed_hosts = parse_allowed_hosts(&allowed_raw);
        let host_id = get_var(REMOTE_RELAY_HOST_ID_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| default_host_id.to_owned());
        let auth_mode = match get_var(REMOTE_RELAY_AUTH_MODE_ENV_VAR)
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .as_deref()
        {
            None | Some("ed25519") => RemoteRelayAuthMode::Ed25519,
            Some("hmac") => RemoteRelayAuthMode::Hmac,
            Some(_) => return Err(RemoteRelayConfigError::InvalidAuthMode),
        };
        let key_file = get_var(REMOTE_RELAY_KEY_FILE_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .ok_or(RemoteRelayConfigError::MissingRequired(
                REMOTE_RELAY_KEY_FILE_ENV_VAR,
            ))?;
        let noise_key_file = get_var(REMOTE_RELAY_NOISE_KEY_FILE_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .ok_or(RemoteRelayConfigError::MissingRequired(
                REMOTE_RELAY_NOISE_KEY_FILE_ENV_VAR,
            ))?;
        let host_key_epoch = match get_var(REMOTE_RELAY_HOST_KEY_EPOCH_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            None => 1,
            Some(raw) => raw
                .parse::<u64>()
                .map_err(|_| RemoteRelayConfigError::InvalidHostKeyEpoch)?,
        };
        let kr_only = match get_var(REMOTE_RELAY_KR_ONLY_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
        {
            None => true,
            Some(raw) => parse_env_bool_flag(&raw).ok_or(RemoteRelayConfigError::InvalidFlag(
                REMOTE_RELAY_KR_ONLY_ENV_VAR,
            ))?,
        };
        let region = get_var(REMOTE_RELAY_REGION_ENV_VAR)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());

        let cfg = Self {
            enabled: true,
            url,
            allowed_hosts,
            host_id,
            auth_mode,
            key_file,
            noise_key_file,
            host_key_epoch,
            kr_only,
            region,
            reconnect_initial: DEFAULT_RECONNECT_INITIAL,
            reconnect_max: DEFAULT_RECONNECT_MAX,
            max_routes: DEFAULT_MAX_ROUTES,
        };
        cfg.validate(host_mode, has_legacy_upstream)?;
        Ok(Some(cfg))
    }

    pub fn validate(
        &self,
        host_mode: HostMode,
        has_legacy_upstream: bool,
    ) -> Result<Url, RemoteRelayConfigError> {
        if has_legacy_upstream {
            return Err(RemoteRelayConfigError::LegacyUpstreamUnsupported);
        }
        if matches!(host_mode, HostMode::Quarantine | HostMode::Adopting) {
            return Err(RemoteRelayConfigError::RefusedHostMode(host_mode));
        }
        validate_remote_identifier(&self.host_id, "hostId")
            .map_err(|_| RemoteRelayConfigError::InvalidHostId)?;
        if self.host_key_epoch == 0 {
            return Err(RemoteRelayConfigError::InvalidHostKeyEpoch);
        }
        if self.kr_only
            && self
                .region
                .as_deref()
                .is_some_and(|region| region != SEOUL_REGION)
        {
            return Err(RemoteRelayConfigError::NonKoreaRegion);
        }
        if self.allowed_hosts.is_empty() {
            return Err(RemoteRelayConfigError::MissingRequired(
                REMOTE_RELAY_ALLOWED_HOSTS_ENV_VAR,
            ));
        }
        let parsed = Url::parse(&self.url)
            .map_err(|_| RemoteRelayConfigError::InvalidUrl("parse_failed"))?;
        if !parsed.username().is_empty() || parsed.password().is_some() {
            return Err(RemoteRelayConfigError::InvalidUrl("userinfo_forbidden"));
        }
        if parsed.query().is_some() {
            return Err(RemoteRelayConfigError::InvalidUrl("query_forbidden"));
        }
        if parsed.fragment().is_some() {
            return Err(RemoteRelayConfigError::InvalidUrl("fragment_forbidden"));
        }
        if parsed.path() != RELAY_HOST_WS_PATH {
            return Err(RemoteRelayConfigError::InvalidUrl(
                "path_must_be_relay_host",
            ));
        }
        let host = parsed
            .host_str()
            .ok_or(RemoteRelayConfigError::InvalidUrl("missing_host"))?;
        match parsed.scheme() {
            "wss" => {}
            "ws" => {
                if !is_loopback_host(host) {
                    return Err(RemoteRelayConfigError::InsecureRemoteScheme);
                }
            }
            _ => {
                return Err(RemoteRelayConfigError::InvalidUrl(
                    "scheme_must_be_ws_or_wss",
                ));
            }
        }
        let variants = normalized_host_variants(&parsed);
        if !variants.iter().any(|v| self.allowed_hosts.contains(v)) {
            return Err(RemoteRelayConfigError::HostNotAllowed);
        }
        Ok(parsed)
    }
}

fn read_secure_hex_file(
    path: &Path,
    label: &'static str,
) -> Result<ScopedZeroVec, RemoteRelayConfigError> {
    let meta =
        fs::symlink_metadata(path).map_err(|_| RemoteRelayConfigError::KeyFileRead(label))?;
    if !meta.file_type().is_file() {
        return Err(RemoteRelayConfigError::KeyFileNotRegular(label));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(RemoteRelayConfigError::KeyFilePermissions(label));
        }
    }
    let mut raw =
        fs::read_to_string(path).map_err(|_| RemoteRelayConfigError::KeyFileRead(label))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() || !trimmed.len().is_multiple_of(2) {
        clear_string(&mut raw);
        return Err(RemoteRelayConfigError::InvalidKeyMaterial(label));
    }
    let mut out = Vec::with_capacity(trimmed.len() / 2);
    let bytes = trimmed.as_bytes();
    for pair in bytes.chunks_exact(2) {
        let Some(hi) = decode_hex_nibble(pair[0]) else {
            clear_string(&mut raw);
            return Err(RemoteRelayConfigError::InvalidKeyMaterial(label));
        };
        let Some(lo) = decode_hex_nibble(pair[1]) else {
            clear_string(&mut raw);
            return Err(RemoteRelayConfigError::InvalidKeyMaterial(label));
        };
        out.push((hi << 4) | lo);
    }
    clear_string(&mut raw);
    Ok(ScopedZeroVec(out))
}

fn decode_hex_nibble(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn load_signing_key(
    cfg: &RemoteRelayEgressConfig,
) -> Result<HostRelaySigningKey, RemoteRelayConfigError> {
    let bytes = read_secure_hex_file(&cfg.key_file, REMOTE_RELAY_KEY_FILE_ENV_VAR)?;
    match cfg.auth_mode {
        RemoteRelayAuthMode::Ed25519 => {
            if bytes.len() == RELAY_ED25519_SEED_LEN {
                let mut seed = [0u8; RELAY_ED25519_SEED_LEN];
                seed.copy_from_slice(bytes.as_slice());
                Ok(HostRelaySigningKey::ed25519_seed(seed))
            } else {
                HostRelaySigningKey::ed25519_pkcs8(bytes.to_vec()).map_err(|_| {
                    RemoteRelayConfigError::InvalidKeyMaterial(REMOTE_RELAY_KEY_FILE_ENV_VAR)
                })
            }
        }
        RemoteRelayAuthMode::Hmac => HostRelaySigningKey::hmac(bytes.to_vec())
            .map_err(|_| RemoteRelayConfigError::InvalidKeyMaterial(REMOTE_RELAY_KEY_FILE_ENV_VAR)),
    }
}

fn load_noise_keypair(
    cfg: &RemoteRelayEgressConfig,
) -> Result<NoiseStaticKeypair, RemoteRelayConfigError> {
    let bytes = read_secure_hex_file(&cfg.noise_key_file, REMOTE_RELAY_NOISE_KEY_FILE_ENV_VAR)?;
    if bytes.len() != 64 {
        return Err(RemoteRelayConfigError::InvalidKeyMaterial(
            REMOTE_RELAY_NOISE_KEY_FILE_ENV_VAR,
        ));
    }
    let mut private = [0u8; 32];
    let mut public = [0u8; 32];
    private.copy_from_slice(&bytes.as_slice()[..32]);
    public.copy_from_slice(&bytes.as_slice()[32..64]);
    NoiseStaticKeypair::from_parts(private, public).map_err(|_| {
        RemoteRelayConfigError::InvalidKeyMaterial(REMOTE_RELAY_NOISE_KEY_FILE_ENV_VAR)
    })
}

fn unix_now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn unix_now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64
}

fn encode_relay_envelope(
    kind: u8,
    route_id: RouteId,
    payload: &[u8],
    max_payload: usize,
) -> Option<Bytes> {
    if payload.len() > max_payload {
        return None;
    }
    let len = u32::try_from(payload.len()).ok()?;
    let mut buf = BytesMut::with_capacity(RELAY_ENVELOPE_HEADER_LEN + payload.len());
    buf.put_u8(RELAY_PROTOCOL_BYTE_VERSION);
    buf.put_u8(kind);
    buf.put_slice(&route_id);
    buf.put_u32(len);
    buf.put_slice(payload);
    Some(buf.freeze())
}

struct DecodedEnvelope<'a> {
    kind: u8,
    route_id: RouteId,
    payload: &'a [u8],
}

fn decode_relay_envelope(raw: &[u8], max_payload: usize) -> Option<DecodedEnvelope<'_>> {
    if raw.len() < RELAY_ENVELOPE_HEADER_LEN || raw[0] != RELAY_PROTOCOL_BYTE_VERSION {
        return None;
    }
    let kind = raw[1];
    if !matches!(
        kind,
        ENVELOPE_DATA
            | ENVELOPE_CLIENT_ATTACHED
            | ENVELOPE_CLIENT_DETACHED
            | ENVELOPE_ERROR
            | ENVELOPE_ACTIVATE_ROUTE
    ) {
        return None;
    }
    let mut route_id = [0u8; ROUTE_ID_LEN];
    route_id.copy_from_slice(&raw[2..2 + ROUTE_ID_LEN]);
    let len_bytes: [u8; 4] = raw[2 + ROUTE_ID_LEN..RELAY_ENVELOPE_HEADER_LEN]
        .try_into()
        .ok()?;
    let payload_len = u32::from_be_bytes(len_bytes) as usize;
    if payload_len > max_payload || raw.len() - RELAY_ENVELOPE_HEADER_LEN != payload_len {
        return None;
    }
    Some(DecodedEnvelope {
        kind,
        route_id,
        payload: &raw[RELAY_ENVELOPE_HEADER_LEN..],
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayChallenge {
    protocol: String,
    role: String,
    nonce: String,
    expires_at_unix_secs: u64,
    max_frame_bytes: usize,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostHello {
    host_id: String,
    timestamp_unix_secs: u64,
    expires_at_unix_secs: u64,
    signature: String,
    replace_existing: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HostAuthOk {
    status: String,
    max_frame_bytes: usize,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RelayErrorFrame {
    error: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientAttachedPayload {
    #[serde(default)]
    requires_activation: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TunnelHandshakeReply {
    protocol_version: u8,
    connection_id: String,
    msg2_hex: String,
    session_id_hex: String,
    challenge_hex: String,
    next_session_generation: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct TunnelHttpResponseMeta {
    status: u16,
    headers: Vec<(String, String)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TunnelErrorPayload<'a> {
    code: &'a str,
    message: String,
}

struct PendingHttpStream {
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Vec<u8>,
}

enum RouteStage {
    Unauthenticated,
    AwaitingAuth {
        pending: Box<PendingRemoteHandshake>,
        challenge: [u8; REMOTE_CHALLENGE_LEN],
    },
    Authenticated {
        handle: RemoteChannelHandle,
        session: VerifiedRemoteSession,
        cancellation: ChannelCancellation,
        pending_http: BTreeMap<u32, PendingHttpStream>,
    },
}

struct RouteEntry {
    requires_activation: bool,
    stage: RouteStage,
}

struct EgressCredentials {
    cfg: RemoteRelayEgressConfig,
    signing_key: Arc<HostRelaySigningKey>,
    noise_key: Arc<NoiseStaticKeypair>,
}

struct InnerState {
    configured: Option<EgressCredentials>,
    stop_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
}

pub struct RemoteRelayEgressManager {
    status: RemoteRelayStatusHandle,
    inner: Mutex<InnerState>,
}

impl RemoteRelayEgressManager {
    pub fn disabled(status: RemoteRelayStatusHandle) -> Self {
        status.update(|s| {
            *s = RemoteRelayStatusSnapshot::disabled();
        });
        let (stop_tx, _) = watch::channel(false);
        Self {
            status,
            inner: Mutex::new(InnerState {
                configured: None,
                stop_tx,
                task: None,
            }),
        }
    }

    pub fn from_env(
        status: RemoteRelayStatusHandle,
        default_host_id: &str,
        host_mode: HostMode,
        has_legacy_upstream: bool,
    ) -> Self {
        match RemoteRelayEgressConfig::from_env(default_host_id, host_mode, has_legacy_upstream) {
            Ok(None) => Self::disabled(status),
            Ok(Some(cfg)) => match (load_signing_key(&cfg), load_noise_keypair(&cfg)) {
                (Ok(signing_key), Ok(noise_key)) => {
                    Self::configured(status, cfg, signing_key, noise_key)
                }
                (Err(err), _) | (_, Err(err)) => {
                    let mgr = Self::disabled(status);
                    mgr.status.update(|s| {
                        s.enabled = true;
                        s.connected = false;
                        s.state = RemoteRelayConnectionState::Rejected;
                        s.kr_only = cfg.kr_only;
                        s.last_error_code = Some(err.code().to_owned());
                    });
                    mgr
                }
            },
            Err(err) => {
                let mgr = Self::disabled(status);
                mgr.status.update(|s| {
                    s.enabled = true;
                    s.connected = false;
                    s.state = RemoteRelayConnectionState::Rejected;
                    s.last_error_code = Some(err.code().to_owned());
                });
                mgr
            }
        }
    }

    fn configured(
        status: RemoteRelayStatusHandle,
        cfg: RemoteRelayEgressConfig,
        signing_key: HostRelaySigningKey,
        noise_key: NoiseStaticKeypair,
    ) -> Self {
        let kr_only = cfg.kr_only;
        status.update(|s| {
            s.enabled = true;
            s.connected = false;
            s.state = RemoteRelayConnectionState::Connecting;
            s.active_sessions = 0;
            s.reconnect_count = 0;
            s.supports_host_mode = false;
            s.kr_only = kr_only;
            s.last_error_code = None;
        });
        let (stop_tx, _) = watch::channel(false);
        Self {
            status,
            inner: Mutex::new(InnerState {
                configured: Some(EgressCredentials {
                    cfg,
                    signing_key: Arc::new(signing_key),
                    noise_key: Arc::new(noise_key),
                }),
                stop_tx,
                task: None,
            }),
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn configure_for_test(
        &self,
        cfg: RemoteRelayEgressConfig,
        signing_key: HostRelaySigningKey,
        noise_key: Arc<NoiseStaticKeypair>,
    ) {
        let kr_only = cfg.kr_only;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.configured = Some(EgressCredentials {
            cfg,
            signing_key: Arc::new(signing_key),
            noise_key,
        });
        self.status.update(|s| {
            s.enabled = true;
            s.connected = false;
            s.state = RemoteRelayConnectionState::Connecting;
            s.active_sessions = 0;
            s.reconnect_count = 0;
            s.supports_host_mode = false;
            s.kr_only = kr_only;
            s.last_error_code = None;
        });
    }

    pub fn status(&self) -> RemoteRelayStatusSnapshot {
        self.status.snapshot()
    }

    pub fn status_handle(&self) -> RemoteRelayStatusHandle {
        self.status.clone()
    }

    pub fn start(&self, state: &Arc<ServerState>) {
        let (creds, stop_rx) = {
            let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.task.is_some() {
                return;
            }
            let Some(creds) = inner.configured.as_ref() else {
                return;
            };
            let host_mode = state.host_state.current_mode();
            if let Err(err) = check_host_mode_for_relay_registration(host_mode) {
                self.status.update(|s| {
                    s.enabled = true;
                    s.connected = false;
                    s.state = RemoteRelayConnectionState::BlockedHostMode;
                    s.supports_host_mode = false;
                    s.last_error_code = Some(err.error_code().to_owned());
                });
                return;
            }
            let parsed = match creds.cfg.validate(host_mode, state.upstream.is_some()) {
                Ok(url) => url,
                Err(err) => {
                    self.status.update(|s| {
                        s.enabled = true;
                        s.connected = false;
                        s.state = RemoteRelayConnectionState::Rejected;
                        s.supports_host_mode = true;
                        s.last_error_code = Some(err.code().to_owned());
                    });
                    return;
                }
            };
            if parsed.scheme() == "wss" {
                self.status.update(|s| {
                    s.enabled = true;
                    s.connected = false;
                    s.state = RemoteRelayConnectionState::Rejected;
                    s.supports_host_mode = true;
                    s.last_error_code = Some("wss_tls_not_wired".to_owned());
                });
                return;
            }
            let cloned = EgressCredentials {
                cfg: creds.cfg.clone(),
                signing_key: Arc::clone(&creds.signing_key),
                noise_key: Arc::clone(&creds.noise_key),
            };
            (cloned, inner.stop_tx.subscribe())
        };

        if let Ok(mut hub) = state.encrypted_remote_hub.lock()
            && !hub.is_enabled()
        {
            let existing_devices = hub.registry().clone();
            let host_id = creds.cfg.host_id.clone();
            let host_key_epoch = creds.cfg.host_key_epoch;
            if let Ok(ticket_key) = RemoteResumptionTicketKey::generate()
                && let Ok(issuer) = RemoteResumptionTicketIssuer::new(
                    host_id.clone(),
                    ticket_key,
                    af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
                )
            {
                let mut next = EncryptedRemoteSessionHub::new(
                    EncryptedRemoteConfig::opt_in_enabled(host_id, host_key_epoch),
                    existing_devices,
                    issuer,
                );
                if let Some(db) = state.db.as_deref() {
                    let _ = next.hydrate_from_durable_store(db, unix_now_ms());
                }
                *hub = next;
            }
        }

        let state_clone = Arc::clone(state);
        let status = self.status.clone();
        let task = tokio::spawn(run_egress_loop(state_clone, creds, status, stop_rx));
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.task = Some(task);
    }

    pub async fn shutdown(&self) {
        let task = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let _ = inner.stop_tx.send(true);
            inner.task.take()
        };
        if let Some(handle) = task {
            let _ = tokio::time::timeout(Duration::from_secs(3), handle).await;
        }
        self.status.update(|s| {
            if s.enabled && s.state != RemoteRelayConnectionState::Rejected {
                s.state = RemoteRelayConnectionState::Stopped;
            }
            s.connected = false;
            s.active_sessions = 0;
        });
    }
}

fn is_permanent_relay_error(code: &str) -> bool {
    matches!(
        code,
        "unauthorized"
            | "invalid_host_proof"
            | "invalid_host_hello"
            | "host_slot_occupied"
            | "unsupported_subprotocol"
            | "invalid_identifier"
            | "query_parameters_forbidden"
            | "absolute_uri_forbidden"
            | "binary_required"
    )
}

async fn run_egress_loop(
    state: Arc<ServerState>,
    creds: EgressCredentials,
    status: RemoteRelayStatusHandle,
    mut stop_rx: watch::Receiver<bool>,
) {
    let mut backoff = creds.cfg.reconnect_initial;
    let mut has_connected_once = false;

    loop {
        if *stop_rx.borrow() {
            break;
        }
        let host_mode = state.host_state.current_mode();
        if let Err(err) = check_host_mode_for_relay_registration(host_mode) {
            status.update(|s| {
                s.connected = false;
                s.active_sessions = 0;
                s.state = RemoteRelayConnectionState::BlockedHostMode;
                s.supports_host_mode = false;
                s.last_error_code = Some(err.error_code().to_owned());
            });
            break;
        }

        status.update(|s| {
            s.connected = false;
            s.supports_host_mode = true;
            s.state = if has_connected_once {
                RemoteRelayConnectionState::Reconnecting
            } else {
                RemoteRelayConnectionState::Connecting
            };
        });

        match connect_and_serve_once(&state, &creds, &status, &mut stop_rx, has_connected_once)
            .await
        {
            SessionOutcome::Stopped => break,
            SessionOutcome::BlockedHostMode(code) => {
                status.update(|s| {
                    s.connected = false;
                    s.active_sessions = 0;
                    s.state = RemoteRelayConnectionState::BlockedHostMode;
                    s.supports_host_mode = false;
                    s.last_error_code = Some(code.to_owned());
                });
                break;
            }
            SessionOutcome::Rejected(code) => {
                status.update(|s| {
                    s.connected = false;
                    s.active_sessions = 0;
                    s.state = RemoteRelayConnectionState::Rejected;
                    s.last_error_code = Some(code);
                });
                break;
            }
            SessionOutcome::Disconnected {
                was_connected,
                error_code,
            } => {
                if was_connected {
                    has_connected_once = true;
                    backoff = creds.cfg.reconnect_initial;
                }
                status.update(|s| {
                    s.connected = false;
                    s.active_sessions = 0;
                    s.state = RemoteRelayConnectionState::Reconnecting;
                    s.reconnect_count = s.reconnect_count.saturating_add(1);
                    s.last_error_code = Some(error_code);
                });
                tokio::select! {
                    _ = stop_rx.changed() => {
                        if *stop_rx.borrow() {
                            break;
                        }
                    }
                    _ = tokio::time::sleep(backoff) => {}
                }
                backoff = backoff.saturating_mul(2).min(creds.cfg.reconnect_max);
            }
        }
    }
}

enum SessionOutcome {
    Stopped,
    BlockedHostMode(&'static str),
    Rejected(String),
    Disconnected {
        was_connected: bool,
        error_code: String,
    },
}

fn build_relay_ws_config() -> WebSocketConfig {
    WebSocketConfig::default()
        .max_message_size(Some(REMOTE_OUTER_FRAME_MAX_BYTES))
        .max_frame_size(Some(REMOTE_OUTER_FRAME_MAX_BYTES))
}

async fn wait_for_stop(stop_rx: &mut watch::Receiver<bool>) {
    if *stop_rx.borrow_and_update() {
        return;
    }
    loop {
        if stop_rx.changed().await.is_err() || *stop_rx.borrow_and_update() {
            return;
        }
    }
}

fn classify_auth_error(text: &str) -> String {
    if let Ok(frame) = serde_json::from_str::<RelayErrorFrame>(text) {
        return frame.error;
    }
    "relay_auth_failed".to_owned()
}

async fn connect_and_serve_once(
    state: &Arc<ServerState>,
    creds: &EgressCredentials,
    status: &RemoteRelayStatusHandle,
    stop_rx: &mut watch::Receiver<bool>,
    replace_existing: bool,
) -> SessionOutcome {
    let mut req = match creds.cfg.url.as_str().into_client_request() {
        Ok(r) => r,
        Err(_) => return SessionOutcome::Rejected("invalid_relay_url".to_owned()),
    };
    req.headers_mut().insert(
        http::header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_static(REMOTE_PROTOCOL_NAME),
    );

    let connect_res = tokio::select! {
        biased;
        _ = wait_for_stop(stop_rx) => return SessionOutcome::Stopped,
        res = tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            tokio_tungstenite::connect_async_with_config(req, Some(build_relay_ws_config()), false),
        ) => res,
    };
    let (mut ws, resp) = match connect_res {
        Ok(Ok(pair)) => pair,
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(http_resp))) => {
            let code = http_resp.status().as_u16();
            if code == 400 || code == 401 || code == 403 || code == 404 || code == 405 {
                return SessionOutcome::Rejected(format!("relay_http_{code}"));
            }
            return SessionOutcome::Disconnected {
                was_connected: false,
                error_code: format!("relay_http_{code}"),
            };
        }
        Ok(Err(_)) | Err(_) => {
            return SessionOutcome::Disconnected {
                was_connected: false,
                error_code: "relay_unreachable".to_owned(),
            };
        }
    };

    let negotiated_proto = resp
        .headers()
        .get(http::header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok());
    if negotiated_proto != Some(REMOTE_PROTOCOL_NAME) {
        let _ = ws.close(None).await;
        return SessionOutcome::Rejected("unsupported_subprotocol".to_owned());
    }

    let max_frame_bytes =
        match authenticate_with_relay(&mut ws, creds, state, replace_existing).await {
            Ok(max_bytes) => max_bytes,
            Err(AuthFailure::Blocked(code)) => {
                let _ = ws.close(None).await;
                return SessionOutcome::BlockedHostMode(code);
            }
            Err(AuthFailure::Rejected(code)) => {
                let _ = ws.close(None).await;
                return SessionOutcome::Rejected(code);
            }
            Err(AuthFailure::Transient(code)) => {
                let _ = ws.close(None).await;
                return SessionOutcome::Disconnected {
                    was_connected: false,
                    error_code: code,
                };
            }
        };

    let max_payload = max_frame_bytes.saturating_sub(RELAY_ENVELOPE_HEADER_LEN);
    status.update(|s| {
        s.connected = true;
        s.state = RemoteRelayConnectionState::Connected;
        s.supports_host_mode = true;
        s.last_error_code = None;
    });

    let mut routes: BTreeMap<RouteId, RouteEntry> = BTreeMap::new();
    let mut mode_check = tokio::time::interval(Duration::from_millis(200));
    mode_check.tick().await;

    let outcome = loop {
        sweep_cancelled_routes(state, &mut routes, &mut ws, max_payload).await;
        refresh_active_sessions(state, status);

        tokio::select! {
            biased;
            _ = wait_for_stop(stop_rx) => {
                let _ = ws.close(None).await;
                break SessionOutcome::Stopped;
            }
            _ = mode_check.tick() => {
                if let Err(err) = check_host_mode_for_relay_registration(state.host_state.current_mode()) {
                    let _ = ws.close(None).await;
                    break SessionOutcome::BlockedHostMode(err.error_code());
                }
            }
            incoming = ws.next() => {
                let Some(msg_res) = incoming else {
                    break SessionOutcome::Disconnected {
                        was_connected: true,
                        error_code: "relay_closed".to_owned(),
                    };
                };
                let msg = match msg_res {
                    Ok(m) => m,
                    Err(_) => {
                        break SessionOutcome::Disconnected {
                            was_connected: true,
                            error_code: "relay_io_error".to_owned(),
                        };
                    }
                };
                match msg {
                    Message::Binary(raw) => {
                        let Some(env) = decode_relay_envelope(&raw, max_payload) else {
                            let _ = ws.close(None).await;
                            break SessionOutcome::Disconnected {
                                was_connected: true,
                                error_code: "invalid_envelope".to_owned(),
                            };
                        };
                        handle_relay_envelope(
                            state,
                            creds,
                            env,
                            &mut routes,
                            &mut ws,
                            max_payload,
                        )
                        .await;
                    }
                    Message::Ping(payload) => {
                        if ws.send(Message::Pong(payload)).await.is_err() {
                            break SessionOutcome::Disconnected {
                                was_connected: true,
                                error_code: "relay_write_failed".to_owned(),
                            };
                        }
                    }
                    Message::Pong(_) => {}
                    Message::Close(frame) => {
                        let reason = frame
                            .as_ref()
                            .map(|f| f.reason.to_string())
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "relay_closed".to_owned());
                        if is_permanent_relay_error(&reason) {
                            break SessionOutcome::Rejected(reason);
                        }
                        break SessionOutcome::Disconnected {
                            was_connected: true,
                            error_code: reason,
                        };
                    }
                    Message::Text(_) => {
                        let _ = ws.close(None).await;
                        break SessionOutcome::Rejected("binary_required".to_owned());
                    }
                    Message::Frame(_) => {}
                }
            }
        }
    };

    disconnect_all_routes(state, &mut routes);
    refresh_active_sessions(state, status);
    outcome
}

enum AuthFailure {
    Blocked(&'static str),
    Rejected(String),
    Transient(String),
}

async fn authenticate_with_relay(
    ws: &mut RelayWsStream,
    creds: &EgressCredentials,
    state: &Arc<ServerState>,
    replace_existing: bool,
) -> Result<usize, AuthFailure> {
    let challenge_text = match tokio::time::timeout(HANDSHAKE_TIMEOUT, ws.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => text.to_string(),
        _ => return Err(AuthFailure::Transient("challenge_timeout".to_owned())),
    };
    let challenge: RelayChallenge = serde_json::from_str(&challenge_text)
        .map_err(|_| AuthFailure::Rejected("invalid_challenge".to_owned()))?;
    if challenge.protocol != REMOTE_PROTOCOL_NAME || challenge.role != "host" {
        return Err(AuthFailure::Rejected("unsupported_subprotocol".to_owned()));
    }
    if challenge.max_frame_bytes <= RELAY_ENVELOPE_HEADER_LEN
        || challenge.max_frame_bytes > REMOTE_OUTER_FRAME_MAX_BYTES
    {
        return Err(AuthFailure::Rejected("invalid_max_frame_bytes".to_owned()));
    }
    let now = unix_now_secs();
    if challenge.expires_at_unix_secs < now || challenge.nonce.is_empty() {
        return Err(AuthFailure::Transient("expired_challenge".to_owned()));
    }
    if let Err(err) = check_host_mode_for_relay_registration(state.host_state.current_mode()) {
        return Err(AuthFailure::Blocked(err.error_code()));
    }
    let expires_at = now.saturating_add(30);
    let proof_msg = build_relay_host_proof_message(
        &creds.cfg.host_id,
        &challenge.nonce,
        now,
        expires_at,
        replace_existing,
    );
    let sig_bytes = creds
        .signing_key
        .sign_host_proof(&proof_msg)
        .map_err(|_| AuthFailure::Rejected("signing_failed".to_owned()))?;
    let hello = HostHello {
        host_id: creds.cfg.host_id.clone(),
        timestamp_unix_secs: now,
        expires_at_unix_secs: expires_at,
        signature: encode_hex(&sig_bytes),
        replace_existing,
    };
    let hello_json = serde_json::to_string(&hello)
        .map_err(|_| AuthFailure::Rejected("hello_encode_failed".to_owned()))?;
    ws.send(Message::Text(hello_json.into()))
        .await
        .map_err(|_| AuthFailure::Transient("relay_write_failed".to_owned()))?;

    let reply = match tokio::time::timeout(HANDSHAKE_TIMEOUT, ws.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => text.to_string(),
        Ok(Some(Ok(Message::Close(frame)))) => {
            let reason = frame
                .as_ref()
                .map(|f| f.reason.to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "relay_closed".to_owned());
            if is_permanent_relay_error(&reason) {
                return Err(AuthFailure::Rejected(reason));
            }
            return Err(AuthFailure::Transient(reason));
        }
        _ => return Err(AuthFailure::Transient("auth_timeout".to_owned())),
    };

    if let Ok(ok) = serde_json::from_str::<HostAuthOk>(&reply)
        && ok.status == "ok"
    {
        if ok.max_frame_bytes <= RELAY_ENVELOPE_HEADER_LEN
            || ok.max_frame_bytes > REMOTE_OUTER_FRAME_MAX_BYTES
        {
            return Err(AuthFailure::Rejected("invalid_max_frame_bytes".to_owned()));
        }
        return Ok(ok.max_frame_bytes);
    }
    let code = classify_auth_error(&reply);
    if is_permanent_relay_error(&code) {
        Err(AuthFailure::Rejected(code))
    } else {
        Err(AuthFailure::Transient(code))
    }
}

fn refresh_active_sessions(state: &Arc<ServerState>, status: &RemoteRelayStatusHandle) {
    let active = state
        .encrypted_remote_hub
        .lock()
        .map(|hub| hub.active_session_count())
        .unwrap_or(0);
    status.update(|s| {
        s.active_sessions = active;
    });
}

fn disconnect_route(state: &Arc<ServerState>, entry: RouteEntry) {
    if let RouteStage::Authenticated {
        handle, session, ..
    } = entry.stage
    {
        handle.close();
        if let Ok(mut hub) = state.encrypted_remote_hub.lock() {
            let _ = hub.disconnect_transport(session.connection_id());
        }
    }
}

fn disconnect_all_routes(state: &Arc<ServerState>, routes: &mut BTreeMap<RouteId, RouteEntry>) {
    let drained: Vec<_> = std::mem::take(routes).into_values().collect();
    for entry in drained {
        disconnect_route(state, entry);
    }
}

async fn sweep_cancelled_routes(
    state: &Arc<ServerState>,
    routes: &mut BTreeMap<RouteId, RouteEntry>,
    ws: &mut RelayWsStream,
    max_payload: usize,
) {
    let mut dead = Vec::new();
    for (route_id, entry) in routes.iter() {
        if let RouteStage::Authenticated {
            cancellation,
            session,
            ..
        } = &entry.stage
        {
            let revoked = state
                .encrypted_remote_hub
                .lock()
                .map(|hub| hub.verify_session_trust(session, unix_now_ms()).is_err())
                .unwrap_or(true);
            if cancellation.is_cancelled() || revoked {
                dead.push(*route_id);
            }
        }
    }
    for route_id in dead {
        if let Some(entry) = routes.remove(&route_id) {
            if let RouteStage::Authenticated { handle, .. } = &entry.stage
                && let Ok(payload) = serde_json::to_vec(&TunnelErrorPayload {
                    code: "device_revoked",
                    message: "remote session revoked".to_owned(),
                })
                && let Ok(ct) =
                    handle.encrypt_frame(RemoteFrameKind::GoAway, 0, 0, &payload, unix_now_secs())
                && let Some(env) = encode_relay_envelope(ENVELOPE_DATA, route_id, &ct, max_payload)
            {
                let _ = ws.send(Message::Binary(env)).await;
            }
            disconnect_route(state, entry);
        }
    }
}

async fn send_route_data(
    ws: &mut RelayWsStream,
    route_id: RouteId,
    payload: &[u8],
    max_payload: usize,
) -> bool {
    let Some(env) = encode_relay_envelope(ENVELOPE_DATA, route_id, payload, max_payload) else {
        return false;
    };
    ws.send(Message::Binary(env)).await.is_ok()
}

async fn send_encrypted_error(
    ws: &mut RelayWsStream,
    route_id: RouteId,
    handle: &RemoteChannelHandle,
    stream_id: u32,
    code: &str,
    message: String,
    max_payload: usize,
) {
    if let Ok(payload) = serde_json::to_vec(&TunnelErrorPayload { code, message })
        && let Ok(ct) = handle.encrypt_frame(
            RemoteFrameKind::Error,
            0,
            stream_id,
            &payload,
            unix_now_secs(),
        )
    {
        let _ = send_route_data(ws, route_id, &ct, max_payload).await;
    }
}

async fn handle_relay_envelope(
    state: &Arc<ServerState>,
    creds: &EgressCredentials,
    env: DecodedEnvelope<'_>,
    routes: &mut BTreeMap<RouteId, RouteEntry>,
    ws: &mut RelayWsStream,
    max_payload: usize,
) {
    match env.kind {
        ENVELOPE_CLIENT_ATTACHED => {
            if routes.len() >= creds.cfg.max_routes {
                return;
            }
            let requires_activation = serde_json::from_slice::<ClientAttachedPayload>(env.payload)
                .map(|p| p.requires_activation)
                .unwrap_or(false);
            routes.insert(
                env.route_id,
                RouteEntry {
                    requires_activation,
                    stage: RouteStage::Unauthenticated,
                },
            );
        }
        ENVELOPE_CLIENT_DETACHED => {
            if let Some(entry) = routes.remove(&env.route_id) {
                disconnect_route(state, entry);
            }
        }
        ENVELOPE_DATA => {
            handle_route_data(
                state,
                creds,
                env.route_id,
                env.payload,
                routes,
                ws,
                max_payload,
            )
            .await;
        }
        _ => {}
    }
}

async fn handle_route_data(
    state: &Arc<ServerState>,
    creds: &EgressCredentials,
    route_id: RouteId,
    payload: &[u8],
    routes: &mut BTreeMap<RouteId, RouteEntry>,
    ws: &mut RelayWsStream,
    max_payload: usize,
) {
    let Some(entry) = routes.remove(&route_id) else {
        return;
    };
    let host_mode = state.host_state.current_mode();
    let requires_activation = entry.requires_activation;

    match entry.stage {
        RouteStage::Unauthenticated => {
            if payload.is_empty() || payload.len() > REMOTE_HANDSHAKE_MSG1_MAX_BYTES {
                return;
            }
            let mut session_id = [0u8; REMOTE_SESSION_ID_LEN];
            let mut challenge = [0u8; REMOTE_CHALLENGE_LEN];
            if getrandom::fill(&mut session_id).is_err() || getrandom::fill(&mut challenge).is_err()
            {
                return;
            }
            let connection_id = format!("conn-{}", encode_hex(&route_id));
            let now_secs = unix_now_secs();
            let (pending, next_gen) = {
                let Ok(hub) = state.encrypted_remote_hub.lock() else {
                    return;
                };
                let Ok(pending) = hub.begin_handshake(
                    host_mode,
                    &creds.noise_key,
                    payload,
                    session_id,
                    connection_id.clone(),
                    now_secs,
                    RemoteRekeyPolicy::default(),
                ) else {
                    return;
                };
                let next_gen = hub.next_expected_generation(pending.device_id());
                (pending, next_gen)
            };
            let reply = TunnelHandshakeReply {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                connection_id,
                msg2_hex: encode_hex(&pending.msg2),
                session_id_hex: encode_hex(&session_id),
                challenge_hex: encode_hex(&challenge),
                next_session_generation: next_gen,
            };
            let Ok(encoded) = serde_json::to_vec(&reply) else {
                return;
            };
            if send_route_data(ws, route_id, &encoded, max_payload).await {
                routes.insert(
                    route_id,
                    RouteEntry {
                        requires_activation,
                        stage: RouteStage::AwaitingAuth {
                            pending: Box::new(pending),
                            challenge,
                        },
                    },
                );
            }
        }
        RouteStage::AwaitingAuth { pending, challenge } => {
            let now_ms = unix_now_ms();
            let auth_res = {
                let Ok(mut hub) = state.encrypted_remote_hub.lock() else {
                    return;
                };
                hub.finish_encrypted_auth_frame(host_mode, *pending, payload, &challenge, now_ms)
            };
            let Ok((handle, session, cancellation)) = auth_res else {
                return;
            };
            let auth_ok = RemoteAuthOkPayload {
                protocol_version: REMOTE_PROTOCOL_VERSION,
                host_id: creds.cfg.host_id.clone(),
                host_key_epoch: session.host_key_epoch(),
                device_id: session.device_id().to_owned(),
                device_key_epoch: session.device_key_epoch(),
                role: session.role(),
                allowed_project_ids: session.allowed_project_ids().to_vec(),
                project_scope_restricted: session.recall_project_scope()
                    != RemoteRecallProjectScope::Unrestricted,
                connection_generation: session.connection_generation(),
                server_seq: 0,
                resumption_ticket: None,
            };
            let Ok(encoded_ok) = auth_ok.encode() else {
                handle.close();
                return;
            };
            let Ok(ct) =
                handle.encrypt_frame(RemoteFrameKind::AuthOk, 0, 0, &encoded_ok, unix_now_secs())
            else {
                handle.close();
                return;
            };
            if !send_route_data(ws, route_id, &ct, max_payload).await {
                handle.close();
                return;
            }
            if requires_activation
                && let Some(env) =
                    encode_relay_envelope(ENVELOPE_ACTIVATE_ROUTE, route_id, &[], max_payload)
            {
                let _ = ws.send(Message::Binary(env)).await;
            }
            routes.insert(
                route_id,
                RouteEntry {
                    requires_activation: false,
                    stage: RouteStage::Authenticated {
                        handle,
                        session,
                        cancellation,
                        pending_http: BTreeMap::new(),
                    },
                },
            );
        }
        RouteStage::Authenticated {
            handle,
            session,
            cancellation,
            mut pending_http,
        } => {
            if cancellation.is_cancelled() {
                disconnect_route(
                    state,
                    RouteEntry {
                        requires_activation: false,
                        stage: RouteStage::Authenticated {
                            handle,
                            session,
                            cancellation,
                            pending_http,
                        },
                    },
                );
                return;
            }
            let Ok(inner) = handle.decrypt_frame(payload) else {
                disconnect_route(
                    state,
                    RouteEntry {
                        requires_activation: false,
                        stage: RouteStage::Authenticated {
                            handle,
                            session,
                            cancellation,
                            pending_http,
                        },
                    },
                );
                return;
            };
            let validated = {
                let Ok(mut hub) = state.encrypted_remote_hub.lock() else {
                    return;
                };
                hub.parse_and_validate_inner_frame(&session, host_mode, &inner, unix_now_ms())
            };
            let frame = match validated {
                Ok(v) => v,
                Err(err) => {
                    send_encrypted_error(
                        ws,
                        route_id,
                        &handle,
                        inner.header.stream_id,
                        err.error_code(),
                        err.message(),
                        max_payload,
                    )
                    .await;
                    if matches!(
                        err,
                        RemoteIngressError::DeviceRevoked
                            | RemoteIngressError::SessionClosed
                            | RemoteIngressError::StaleConnectionGeneration { .. }
                    ) {
                        disconnect_route(
                            state,
                            RouteEntry {
                                requires_activation: false,
                                stage: RouteStage::Authenticated {
                                    handle,
                                    session,
                                    cancellation,
                                    pending_http,
                                },
                            },
                        );
                        return;
                    }
                    routes.insert(
                        route_id,
                        RouteEntry {
                            requires_activation: false,
                            stage: RouteStage::Authenticated {
                                handle,
                                session,
                                cancellation,
                                pending_http,
                            },
                        },
                    );
                    return;
                }
            };

            match frame {
                ValidatedTunnelFrame::HttpOpen {
                    stream_id,
                    method,
                    path,
                    query,
                    sanitized_headers,
                } => {
                    let target = match &query {
                        Some(q) => format!("{path}?{q}"),
                        None => path,
                    };
                    let Ok(uri) = target.parse::<Uri>() else {
                        send_encrypted_error(
                            ws,
                            route_id,
                            &handle,
                            stream_id,
                            "forbidden_remote_target",
                            "invalid uri".to_owned(),
                            max_payload,
                        )
                        .await;
                        routes.insert(
                            route_id,
                            RouteEntry {
                                requires_activation: false,
                                stage: RouteStage::Authenticated {
                                    handle,
                                    session,
                                    cancellation,
                                    pending_http,
                                },
                            },
                        );
                        return;
                    };
                    if matches!(method, Method::GET | Method::HEAD) {
                        let ctx = HttpReplyContext {
                            state,
                            session: &session,
                            handle: &handle,
                            ws,
                            route_id,
                            stream_id,
                            max_payload,
                        };
                        let _ =
                            dispatch_and_reply(ctx, method, uri, sanitized_headers, Bytes::new())
                                .await;
                    } else {
                        pending_http.insert(
                            stream_id,
                            PendingHttpStream {
                                method,
                                uri,
                                headers: sanitized_headers,
                                body: Vec::new(),
                            },
                        );
                    }
                }
                ValidatedTunnelFrame::DataWrite {
                    stream_id,
                    kind: RemoteFrameKind::HttpData,
                    ..
                } => {
                    let chunk = inner.payload.as_slice();
                    let mut overflow = false;
                    if let Some(stream) = pending_http.get_mut(&stream_id) {
                        if stream.body.len().saturating_add(chunk.len())
                            > MAX_PENDING_HTTP_BODY_BYTES
                        {
                            overflow = true;
                        } else {
                            stream.body.extend_from_slice(chunk);
                        }
                    }
                    if overflow {
                        pending_http.remove(&stream_id);
                        send_encrypted_error(
                            ws,
                            route_id,
                            &handle,
                            stream_id,
                            "payload_too_large",
                            "request body exceeds tunnel limit".to_owned(),
                            max_payload,
                        )
                        .await;
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: RemoteFrameKind::End,
                } => {
                    if let Some(stream) = pending_http.remove(&stream_id) {
                        let ctx = HttpReplyContext {
                            state,
                            session: &session,
                            handle: &handle,
                            ws,
                            route_id,
                            stream_id,
                            max_payload,
                        };
                        let _ = dispatch_and_reply(
                            ctx,
                            stream.method,
                            stream.uri,
                            stream.headers,
                            Bytes::from(stream.body),
                        )
                        .await;
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: RemoteFrameKind::Cancel,
                } => {
                    pending_http.remove(&stream_id);
                }
                ValidatedTunnelFrame::StreamControl {
                    kind: RemoteFrameKind::Ping,
                    ..
                } => {
                    if let Ok(ct) = handle.encrypt_frame(
                        RemoteFrameKind::Pong,
                        0,
                        0,
                        &inner.payload,
                        unix_now_secs(),
                    ) {
                        let _ = send_route_data(ws, route_id, &ct, max_payload).await;
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    kind: RemoteFrameKind::GoAway,
                    ..
                } => {
                    disconnect_route(
                        state,
                        RouteEntry {
                            requires_activation: false,
                            stage: RouteStage::Authenticated {
                                handle,
                                session,
                                cancellation,
                                pending_http,
                            },
                        },
                    );
                    return;
                }
                ValidatedTunnelFrame::WsOpen { stream_id, .. }
                | ValidatedTunnelFrame::SseOpen { stream_id, .. } => {
                    send_encrypted_error(
                        ws,
                        route_id,
                        &handle,
                        stream_id,
                        "unsupported_stream_kind",
                        "stream kind not wired on relay egress".to_owned(),
                        max_payload,
                    )
                    .await;
                }
                ValidatedTunnelFrame::DataWrite { .. }
                | ValidatedTunnelFrame::StreamControl { .. } => {}
            }

            routes.insert(
                route_id,
                RouteEntry {
                    requires_activation: false,
                    stage: RouteStage::Authenticated {
                        handle,
                        session,
                        cancellation,
                        pending_http,
                    },
                },
            );
        }
    }
}

struct HttpReplyContext<'a> {
    state: &'a Arc<ServerState>,
    session: &'a VerifiedRemoteSession,
    handle: &'a RemoteChannelHandle,
    ws: &'a mut RelayWsStream,
    route_id: RouteId,
    stream_id: u32,
    max_payload: usize,
}

async fn collect_bounded_response_body<B>(mut body: B, limit: usize) -> Result<Bytes, &'static str>
where
    B: http_body_util::BodyExt<Data = Bytes> + Unpin,
{
    let mut out = Vec::new();
    while let Some(frame_res) = body.frame().await {
        let frame = frame_res.map_err(|_| "response_read_failed")?;
        if let Ok(data) = frame.into_data() {
            if out.len().saturating_add(data.len()) > limit {
                return Err("response_too_large");
            }
            out.extend_from_slice(&data);
        }
    }
    Ok(Bytes::from(out))
}

async fn dispatch_and_reply(
    ctx: HttpReplyContext<'_>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
) -> bool {
    let resp = match dispatch_encrypted_remote_http_request(
        Arc::clone(ctx.state),
        ctx.session.clone(),
        method,
        uri,
        headers,
        body,
    )
    .await
    {
        Ok(r) => r,
        Err(_) => {
            send_encrypted_error(
                ctx.ws,
                ctx.route_id,
                ctx.handle,
                ctx.stream_id,
                "internal_error",
                "remote dispatch failed".to_owned(),
                ctx.max_payload,
            )
            .await;
            return false;
        }
    };
    let status = resp.status().as_u16();
    let resp_headers: Vec<(String, String)> = resp
        .headers()
        .iter()
        .filter_map(|(k, v)| {
            v.to_str()
                .ok()
                .map(|s| (k.as_str().to_owned(), s.to_owned()))
        })
        .collect();
    let collected =
        match collect_bounded_response_body(resp.into_body(), MAX_HTTP_RESPONSE_BYTES).await {
            Ok(c) => c,
            Err(code) => {
                send_encrypted_error(
                    ctx.ws,
                    ctx.route_id,
                    ctx.handle,
                    ctx.stream_id,
                    code,
                    code.to_owned(),
                    ctx.max_payload,
                )
                .await;
                return false;
            }
        };
    let meta = TunnelHttpResponseMeta {
        status,
        headers: resp_headers,
    };
    let Ok(meta_bytes) = serde_json::to_vec(&meta) else {
        return false;
    };
    let Ok(ct) = ctx.handle.encrypt_frame(
        RemoteFrameKind::HttpResponse,
        0,
        ctx.stream_id,
        &meta_bytes,
        unix_now_secs(),
    ) else {
        return false;
    };
    if !send_route_data(ctx.ws, ctx.route_id, &ct, ctx.max_payload).await {
        return false;
    }
    for chunk in collected.chunks(REMOTE_INNER_CHUNK_MAX_BYTES) {
        let Ok(ct) = ctx.handle.encrypt_frame(
            RemoteFrameKind::HttpDataResponse,
            0,
            ctx.stream_id,
            chunk,
            unix_now_secs(),
        ) else {
            return false;
        };
        if !send_route_data(ctx.ws, ctx.route_id, &ct, ctx.max_payload).await {
            return false;
        }
    }
    let Ok(ct) =
        ctx.handle
            .encrypt_frame(RemoteFrameKind::End, 0, ctx.stream_id, &[], unix_now_secs())
    else {
        return false;
    };
    send_route_data(ctx.ws, ctx.route_id, &ct, ctx.max_payload).await
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::net::SocketAddr;

    use crate::encrypted_remote_ingress::{
        HostPin, IdentityKeypair, NoiseInitiator, RemoteIdentityPublicKey, RemoteSecureTransport,
        remote_auth_signing_transcript as auth_signing_transcript,
    };
    use af_protocol::{
        ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_P256_PUBKEY_LEN, REMOTE_P256_SIG_LEN,
        REMOTE_X25519_KEY_LEN, RedactedArray, RedactedBytes, RemoteAuthPayload, RemoteInnerFrame,
    };
    use tokio::net::TcpListener;
    use tokio::sync::mpsc;

    use super::*;
    use crate::config::Config;
    use crate::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_READONLY;
    use crate::routes_batch3::connections_capabilities::build_connections_capabilities_with_relay;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "af-relay-egress-{label}-{}-{}",
            std::process::id(),
            unix_now_ms()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    fn write_mode_0600(path: &Path, content: &str) {
        let mut f = OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .open(path)
            .expect("open key file");
        f.write_all(content.as_bytes()).expect("write key file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(path).expect("meta").permissions();
            perms.set_mode(0o600);
            fs::set_permissions(path, perms).expect("chmod 0600");
        }
    }

    fn isolated_config(dir: &Path, host_mode: HostMode) -> Config {
        let token_file = dir.join("token");
        write_mode_0600(&token_file, "relay-egress-test-token-0123456789abcdef");
        Config {
            host: "127.0.0.1".to_owned(),
            port: 0,
            attach_port: None,
            token: "relay-egress-test-token-0123456789abcdef".to_owned(),
            version: "0.7.14".to_owned(),
            host_mode,
            headless_host: host_mode == HostMode::BootHold,
            enable_ssh_attach: false,
            instance_id: "host-seoul-test".to_owned(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: dir.to_path_buf(),
            data_dir: Some(dir.to_path_buf()),
            web_dir: None,
            migrations_dir: None,
        }
    }

    fn make_relay_cfg(dir: &Path, url: String, allowed_host: String) -> RemoteRelayEgressConfig {
        let key_file = dir.join("relay.key");
        let noise_file = dir.join("noise.key");
        write_mode_0600(&key_file, &encode_hex(&[0x42u8; 32]));
        write_mode_0600(&noise_file, &encode_hex(&[0x11u8; 64]));
        let mut allowed_hosts = BTreeSet::new();
        allowed_hosts.insert(allowed_host);
        RemoteRelayEgressConfig {
            enabled: true,
            url,
            allowed_hosts,
            host_id: "host-seoul-test".to_owned(),
            auth_mode: RemoteRelayAuthMode::Ed25519,
            key_file,
            noise_key_file: noise_file,
            host_key_epoch: 1,
            kr_only: true,
            region: Some(SEOUL_REGION.to_owned()),
            reconnect_initial: Duration::from_millis(50),
            reconnect_max: Duration::from_millis(150),
            max_routes: 8,
        }
    }

    async fn wait_for_state(
        mgr: &RemoteRelayEgressManager,
        expected: RemoteRelayConnectionState,
    ) -> RemoteRelayStatusSnapshot {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let snap = mgr.status();
            if snap.state == expected {
                return snap;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {expected:?}, last={snap:?}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    struct MockRelayHandle {
        addr: SocketAddr,
        to_host_tx: mpsc::UnboundedSender<Vec<u8>>,
        from_host_rx: mpsc::UnboundedReceiver<(u8, RouteId, Vec<u8>)>,
        stop_tx: watch::Sender<bool>,
        task: JoinHandle<()>,
    }

    impl MockRelayHandle {
        async fn stop(self) {
            let _ = self.stop_tx.send(true);
            let _ = tokio::time::timeout(Duration::from_secs(2), self.task).await;
        }
    }

    async fn spawn_mock_relay(
        bind_addr: SocketAddr,
        accept_host: bool,
        expected_host_id: String,
    ) -> MockRelayHandle {
        let listener = TcpListener::bind(bind_addr).await.expect("bind mock relay");
        let addr = listener.local_addr().expect("local addr");
        let (to_host_tx, mut to_host_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (from_host_tx, from_host_rx) = mpsc::unbounded_channel::<(u8, RouteId, Vec<u8>)>();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        let task = tokio::spawn(async move {
            let accepted = tokio::select! {
                res = listener.accept() => res,
                _ = stop_rx.changed() => return,
            };
            let Ok((stream, _)) = accepted else {
                return;
            };
            let mut ws = tokio_tungstenite::accept_hdr_async(
                stream,
                |req: &http::Request<()>, mut resp: http::Response<()>| {
                    assert_eq!(req.uri().path(), RELAY_HOST_WS_PATH);
                    let proto = req
                        .headers()
                        .get(http::header::SEC_WEBSOCKET_PROTOCOL)
                        .and_then(|v| v.to_str().ok());
                    assert_eq!(proto, Some(REMOTE_PROTOCOL_NAME));
                    resp.headers_mut().insert(
                        http::header::SEC_WEBSOCKET_PROTOCOL,
                        HeaderValue::from_static(REMOTE_PROTOCOL_NAME),
                    );
                    Ok(resp)
                },
            )
            .await
            .expect("accept ws");

            let challenge = serde_json::json!({
                "protocol": REMOTE_PROTOCOL_NAME,
                "role": "host",
                "nonce": "aabbccddeeff00112233445566778899",
                "expiresAtUnixSecs": unix_now_secs() + 30,
                "maxFrameBytes": REMOTE_OUTER_FRAME_MAX_BYTES,
            });
            ws.send(Message::Text(challenge.to_string().into()))
                .await
                .expect("send challenge");

            let Some(Ok(Message::Text(hello_raw))) = ws.next().await else {
                return;
            };
            let hello: serde_json::Value = serde_json::from_str(&hello_raw).expect("hello json");
            assert_eq!(hello["hostId"].as_str(), Some(expected_host_id.as_str()));
            assert!(!hello["signature"].as_str().unwrap_or("").is_empty());

            if !accept_host {
                let err = serde_json::json!({ "error": "unauthorized" });
                let _ = ws.send(Message::Text(err.to_string().into())).await;
                let _ = ws
                    .send(Message::Close(Some(
                        tokio_tungstenite::tungstenite::protocol::CloseFrame {
                            code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Policy,
                            reason: "unauthorized".into(),
                        },
                    )))
                    .await;
                return;
            }

            let ok = serde_json::json!({
                "status": "ok",
                "maxFrameBytes": REMOTE_OUTER_FRAME_MAX_BYTES,
                "maxClients": 32,
                "idleTimeoutSecs": 60,
            });
            ws.send(Message::Text(ok.to_string().into()))
                .await
                .expect("send auth ok");

            loop {
                tokio::select! {
                    _ = stop_rx.changed() => {
                        let _ = ws.send(Message::Close(Some(
                            tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Away,
                                reason: "relay_draining".into(),
                            },
                        ))).await;
                        break;
                    }
                    outgoing = to_host_rx.recv() => {
                        let Some(bytes) = outgoing else { break; };
                        if ws.send(Message::Binary(bytes.into())).await.is_err() {
                            break;
                        }
                    }
                    incoming = ws.next() => {
                        match incoming {
                            Some(Ok(Message::Binary(data))) => {
                                if let Some(env) = decode_relay_envelope(&data, REMOTE_OUTER_FRAME_MAX_BYTES) {
                                    let _ = from_host_tx.send((env.kind, env.route_id, env.payload.to_vec()));
                                }
                            }
                            Some(Ok(Message::Ping(p))) => {
                                let _ = ws.send(Message::Pong(p)).await;
                            }
                            Some(Ok(Message::Close(_))) | Some(Err(_)) | None => break,
                            _ => {}
                        }
                    }
                }
            }
        });

        MockRelayHandle {
            addr,
            to_host_tx,
            from_host_rx,
            stop_tx,
            task,
        }
    }

    async fn open_verified_tunnel(
        relay: &mut MockRelayHandle,
        route_id: RouteId,
        host_id: &str,
        host_identity_pub: [u8; REMOTE_P256_PUBKEY_LEN],
        host_noise_pub: [u8; REMOTE_X25519_KEY_LEN],
        device_id: &str,
        device_noise: &NoiseStaticKeypair,
        device_identity: &IdentityKeypair,
    ) -> RemoteSecureTransport {
        let attached = serde_json::json!({
            "sessionSlot": "slot-1",
            "clientConnId": "conn-1",
            "handover": false,
            "requiresActivation": false,
        });
        let env = encode_relay_envelope(
            ENVELOPE_CLIENT_ATTACHED,
            route_id,
            attached.to_string().as_bytes(),
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(env.to_vec()).unwrap();

        let host_pin = HostPin::new(
            host_id.to_owned(),
            1,
            RemoteIdentityPublicKey::from_bytes(&host_identity_pub).unwrap(),
            host_noise_pub,
        )
        .unwrap();
        let mut init = NoiseInitiator::new(device_noise, host_pin).unwrap();
        let msg1 = init.write_msg1().unwrap();
        let msg1_env =
            encode_relay_envelope(ENVELOPE_DATA, route_id, &msg1, REMOTE_OUTER_FRAME_MAX_BYTES)
                .unwrap();
        relay.to_host_tx.send(msg1_env.to_vec()).unwrap();

        let (kind, rx_route, reply_bytes) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(kind, ENVELOPE_DATA);
        assert_eq!(rx_route, route_id);
        let reply: TunnelHandshakeReply = serde_json::from_slice(&reply_bytes).unwrap();
        let msg2 = read_hex_vec(&reply.msg2_hex);
        let session_id: [u8; REMOTE_SESSION_ID_LEN] =
            read_hex_vec(&reply.session_id_hex).try_into().unwrap();
        let challenge: [u8; REMOTE_CHALLENGE_LEN] =
            read_hex_vec(&reply.challenge_hex).try_into().unwrap();

        let now_ms = unix_now_ms();
        let (mut unauth, hs_hash) = init
            .read_msg2(
                &msg2,
                session_id,
                1,
                now_ms / 1_000,
                RemoteRekeyPolicy::default(),
            )
            .unwrap();
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: host_id.to_owned(),
            host_key_epoch: 1,
            device_id: device_id.to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hs_hash),
            connection_id: reply.connection_id,
            session_generation: reply.next_session_generation,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth).unwrap();
        let sig: [u8; REMOTE_P256_SIG_LEN] = device_identity.sign(&transcript).unwrap();
        auth.signature = RedactedBytes(sig.to_vec());
        let enc_auth = unauth
            .encrypt_control_frame(
                RemoteFrameKind::Auth,
                &auth.encode().unwrap(),
                now_ms / 1_000,
            )
            .unwrap();
        let auth_env = encode_relay_envelope(
            ENVELOPE_DATA,
            route_id,
            &enc_auth,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(auth_env.to_vec()).unwrap();

        let (kind, _, ok_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(kind, ENVELOPE_DATA);
        let (client_secure, _verified_ok) = unauth
            .complete_initiator_auth_ok(&ok_ct, host_id, 1, device_id, 1)
            .unwrap();
        client_secure
    }

    fn read_hex_vec(raw: &str) -> Vec<u8> {
        let bytes = raw.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.chunks_exact(2) {
            let hi = decode_hex_nibble(pair[0]).unwrap();
            let lo = decode_hex_nibble(pair[1]).unwrap();
            out.push((hi << 4) | lo);
        }
        out
    }

    fn seed_device(
        state: &ServerState,
        device_id: &str,
        device_noise: &NoiseStaticKeypair,
        device_identity: &IdentityKeypair,
        scope: &str,
        projects: Vec<String>,
    ) {
        let record = ApprovedDeviceRecord {
            device_id: device_id.to_owned(),
            device_key_epoch: 1,
            device_identity_pubkey: RedactedArray(*device_identity.public_key().as_bytes()),
            device_noise_pubkey: RedactedArray(*device_noise.public_key()),
            key_protection_level: KeyProtectionLevel::HardwareSecureEnclave,
            permission_scope: scope.to_owned(),
            can_approve_enrollments: false,
            project_scope_restricted: !projects.is_empty(),
            allowed_project_ids: projects,
            approved_by: "qr:test".to_owned(),
            approved_at_ms: unix_now_ms().saturating_sub(1_000),
            expires_at_ms: None,
            revoked_at_ms: None,
        };
        state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .seed_approved_device(record)
            .unwrap();
    }

    #[test]
    fn default_config_is_disabled_and_validation_is_fail_closed() {
        let dir = make_temp_dir("cfg");
        let key_file = dir.join("relay.key");
        let noise_file = dir.join("noise.key");
        write_mode_0600(&key_file, &encode_hex(&[0x42u8; 32]));
        write_mode_0600(&noise_file, &encode_hex(&[0x11u8; 64]));

        assert!(
            RemoteRelayEgressConfig::from_lookup(|_| None, "host-1", HostMode::Normal, false)
                .unwrap()
                .is_none()
        );

        let mut cfg = make_relay_cfg(
            &dir,
            "ws://127.0.0.1:4430/v1/relay/host".to_owned(),
            "127.0.0.1:4430".to_owned(),
        );
        assert!(cfg.validate(HostMode::Normal, false).is_ok());

        assert!(matches!(
            cfg.validate(HostMode::Quarantine, false),
            Err(RemoteRelayConfigError::RefusedHostMode(
                HostMode::Quarantine
            ))
        ));
        assert!(matches!(
            cfg.validate(HostMode::Adopting, false),
            Err(RemoteRelayConfigError::RefusedHostMode(HostMode::Adopting))
        ));
        assert!(matches!(
            cfg.validate(HostMode::Normal, true),
            Err(RemoteRelayConfigError::LegacyUpstreamUnsupported)
        ));

        cfg.url = "ws://relay.example.com/v1/relay/host".to_owned();
        cfg.allowed_hosts = parse_allowed_hosts("relay.example.com");
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::InsecureRemoteScheme)
        ));

        cfg.url = "wss://other.example.com/v1/relay/host".to_owned();
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::HostNotAllowed)
        ));

        cfg.url = "wss://relay.example.com/v1/relay/host?token=bad".to_owned();
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::InvalidUrl("query_forbidden"))
        ));

        cfg.url = "wss://user:pass@relay.example.com/v1/relay/host".to_owned();
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::InvalidUrl("userinfo_forbidden"))
        ));

        cfg.url = "wss://relay.example.com/wrong".to_owned();
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::InvalidUrl(
                "path_must_be_relay_host"
            ))
        ));

        cfg.url = "wss://relay.example.com/v1/relay/host".to_owned();
        cfg.region = Some("us-central1".to_owned());
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::NonKoreaRegion)
        ));

        cfg.region = Some(SEOUL_REGION.to_owned());
        cfg.host_key_epoch = 0;
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::InvalidHostKeyEpoch)
        ));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut perms = fs::metadata(&key_file).unwrap().permissions();
            perms.set_mode(0o644);
            fs::set_permissions(&key_file, perms).unwrap();
            assert!(matches!(
                read_secure_hex_file(&key_file, REMOTE_RELAY_KEY_FILE_ENV_VAR),
                Err(RemoteRelayConfigError::KeyFilePermissions(_))
            ));
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn wss_and_restricted_host_modes_fail_closed() {
        let dir = make_temp_dir("fail-closed");
        let addr: SocketAddr = "127.0.0.1:0".parse().unwrap();
        let state = Arc::new(
            ServerState::from_config_for_addr(isolated_config(&dir, HostMode::Normal), addr, None)
                .await
                .expect("server state"),
        );

        let default_caps = build_connections_capabilities_with_relay(
            false,
            Some(&state.remote_relay_egress.status()),
        );
        assert!(default_caps.remote_relay.is_none());
        assert!(!state.encrypted_remote_hub.lock().unwrap().is_enabled());

        let wss_cfg = make_relay_cfg(
            &dir,
            "wss://relay.example.com/v1/relay/host".to_owned(),
            "relay.example.com".to_owned(),
        );
        state.remote_relay_egress.configure_for_test(
            wss_cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        state.remote_relay_egress.start(&state);
        let wss_snap = state.remote_relay_egress.status();
        assert!(wss_snap.enabled);
        assert!(!wss_snap.connected);
        assert_eq!(wss_snap.state, RemoteRelayConnectionState::Rejected);
        assert_eq!(
            wss_snap.last_error_code.as_deref(),
            Some("wss_tls_not_wired")
        );
        assert!(!state.encrypted_remote_hub.lock().unwrap().is_enabled());
        state.remote_relay_egress.shutdown().await;
        state.release_lock();

        let dir_hold = make_temp_dir("boot-hold");
        let hold_state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir_hold, HostMode::BootHold),
                addr,
                None,
            )
            .await
            .expect("boot hold server state"),
        );
        let hold_cfg = make_relay_cfg(
            &dir_hold,
            "ws://127.0.0.1:4430/v1/relay/host".to_owned(),
            "127.0.0.1:4430".to_owned(),
        );
        hold_state.remote_relay_egress.configure_for_test(
            hold_cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        hold_state.remote_relay_egress.start(&hold_state);
        let hold_snap = hold_state.remote_relay_egress.status();
        assert_eq!(hold_snap.state, RemoteRelayConnectionState::BlockedHostMode);
        assert!(!hold_snap.supports_host_mode);
        assert_eq!(hold_snap.last_error_code.as_deref(), Some("host_boot_hold"));
        hold_state.remote_relay_egress.shutdown().await;
        hold_state.release_lock();

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir_hold);
    }

    async fn send_http_and_read_frame(
        relay: &mut MockRelayHandle,
        client: &mut RemoteSecureTransport,
        route_id: RouteId,
        stream_id: u32,
        json_open: &[u8],
    ) -> RemoteInnerFrame {
        let ct = client
            .encrypt_frame(
                RemoteFrameKind::HttpOpen,
                0,
                stream_id,
                json_open,
                unix_now_secs(),
            )
            .unwrap();
        let env = encode_relay_envelope(ENVELOPE_DATA, route_id, &ct, REMOTE_OUTER_FRAME_MAX_BYTES)
            .unwrap();
        relay.to_host_tx.send(env.to_vec()).unwrap();
        let (kind, rx_route, resp_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(kind, ENVELOPE_DATA);
        assert_eq!(rx_route, route_id);
        client.decrypt_frame(&resp_ct).unwrap()
    }

    #[tokio::test]
    async fn isolated_relay_enforces_auth_read_limits_restart_and_revocation() {
        let dir = make_temp_dir("lifecycle");
        let mut relay = spawn_mock_relay(
            "127.0.0.1:0".parse().unwrap(),
            true,
            "host-seoul-test".to_owned(),
        )
        .await;
        let relay_addr = relay.addr;

        let state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state"),
        );
        let host_noise = Arc::new(NoiseStaticKeypair::generate().unwrap());
        let host_identity = IdentityKeypair::generate().unwrap();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        let relay_cfg = make_relay_cfg(
            &dir,
            format!("ws://{relay_addr}{RELAY_HOST_WS_PATH}"),
            relay_addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test(
            relay_cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::clone(&host_noise),
        );
        state.remote_relay_egress.start(&state);
        seed_device(
            &state,
            "dev-ro-1",
            &device_noise,
            &device_identity,
            REMOTE_SCOPE_MOBILE_READONLY,
            vec!["proj-a".to_owned()],
        );

        let connected_snap = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        assert!(connected_snap.connected);
        assert_eq!(connected_snap.active_sessions, 0);
        let caps = build_connections_capabilities_with_relay(false, Some(&connected_snap));
        let rr = caps.remote_relay.expect("remoteRelay");
        assert!(rr.enabled && rr.connected);
        assert_eq!(rr.default_scope, "mobile:readonly");
        assert!(rr.read_only_default && rr.opt_in_default_off && rr.requires_verified_session);

        let unauth_route = [0x99u8; ROUTE_ID_LEN];
        let attach_env = encode_relay_envelope(
            ENVELOPE_CLIENT_ATTACHED,
            unauth_route,
            br#"{"sessionSlot":"unauth","clientConnId":"u1"}"#,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(attach_env.to_vec()).unwrap();
        let plain_http = encode_relay_envelope(
            ENVELOPE_DATA,
            unauth_route,
            br#"{"method":"GET","target":"/api/health","headers":[]}"#,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(plain_http.to_vec()).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(150), relay.from_host_rx.recv())
                .await
                .is_err()
        );

        let route_id = [0x11u8; ROUTE_ID_LEN];
        let mut client = open_verified_tunnel(
            &mut relay,
            route_id,
            "host-seoul-test",
            *host_identity.public_key().as_bytes(),
            *host_noise.public_key(),
            "dev-ro-1",
            &device_noise,
            &device_identity,
        )
        .await;

        let health_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            1,
            br#"{"method":"GET","target":"/api/health","headers":[]}"#,
        )
        .await;
        assert_eq!(health_frame.header.kind, RemoteFrameKind::HttpResponse);
        let meta: TunnelHttpResponseMeta = serde_json::from_slice(&health_frame.payload).unwrap();
        assert_eq!(meta.status, 200);
        let mut saw_end = false;
        while !saw_end {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client.decrypt_frame(&ct).unwrap();
            if frame.header.kind == RemoteFrameKind::End {
                saw_end = true;
            }
        }

        let write_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            2,
            br#"{"method":"POST","target":"/api/sessions","headers":[]}"#,
        )
        .await;
        assert_eq!(write_frame.header.kind, RemoteFrameKind::Error);

        let secret_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            3,
            br#"{"method":"GET","target":"/api/secrets","headers":[]}"#,
        )
        .await;
        assert_eq!(secret_frame.header.kind, RemoteFrameKind::Error);

        let header_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            4,
            br#"{"method":"GET","target":"/api/health","headers":[["authorization","Bearer spoof"]]}"#,
        )
        .await;
        assert_eq!(header_frame.header.kind, RemoteFrameKind::Error);

        let get_body_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            5,
            br#"{"method":"GET","target":"/api/health","headers":[]}"#,
        )
        .await;
        assert_eq!(get_body_frame.header.kind, RemoteFrameKind::HttpResponse);
        loop {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            if client.decrypt_frame(&ct).unwrap().header.kind == RemoteFrameKind::End {
                break;
            }
        }
        let body_ct = client
            .encrypt_frame(RemoteFrameKind::HttpData, 0, 5, b"bad", unix_now_secs())
            .unwrap();
        let body_env = encode_relay_envelope(
            ENVELOPE_DATA,
            route_id,
            &body_ct,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(body_env.to_vec()).unwrap();
        let (_, _, err_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(
            client.decrypt_frame(&err_ct).unwrap().header.kind,
            RemoteFrameKind::Error
        );

        let active_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while state.remote_relay_egress.status().active_sessions != 1
            && tokio::time::Instant::now() < active_deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state.remote_relay_egress.status().active_sessions, 1);

        relay.stop().await;
        let reconn_snap = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Reconnecting,
        )
        .await;
        assert!(!reconn_snap.connected);
        assert!(reconn_snap.reconnect_count >= 1);

        let mut relay2 = spawn_mock_relay(relay_addr, true, "host-seoul-test".to_owned()).await;
        let reconnected_snap = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        assert!(reconnected_snap.connected);
        assert!(reconnected_snap.reconnect_count >= 1);

        let route_id_2 = [0x22u8; ROUTE_ID_LEN];
        let mut client2 = open_verified_tunnel(
            &mut relay2,
            route_id_2,
            "host-seoul-test",
            *host_identity.public_key().as_bytes(),
            *host_noise.public_key(),
            "dev-ro-1",
            &device_noise,
            &device_identity,
        )
        .await;

        state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .revoke_device("dev-ro-1", unix_now_ms())
            .unwrap();

        let zero_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while state.remote_relay_egress.status().active_sessions != 0
            && tokio::time::Instant::now() < zero_deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state.remote_relay_egress.status().active_sessions, 0);

        let revoked_ct = client2
            .encrypt_frame(
                RemoteFrameKind::HttpOpen,
                0,
                1,
                br#"{"method":"GET","target":"/api/health","headers":[]}"#,
                unix_now_secs(),
            )
            .unwrap();
        let revoked_env = encode_relay_envelope(
            ENVELOPE_DATA,
            route_id_2,
            &revoked_ct,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay2.to_host_tx.send(revoked_env.to_vec()).unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(200), relay2.from_host_rx.recv())
                .await
                .is_err()
        );

        state.remote_relay_egress.shutdown().await;
        let stopped = state.remote_relay_egress.status();
        assert_eq!(stopped.state, RemoteRelayConnectionState::Stopped);
        assert!(!stopped.connected);
        relay2.stop().await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn unsupported_host_transitions_to_rejected_and_surfaces_error_code() {
        let dir = make_temp_dir("unsupported");
        let relay = spawn_mock_relay(
            "127.0.0.1:0".parse().unwrap(),
            false,
            "host-seoul-test".to_owned(),
        )
        .await;
        let state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state"),
        );
        let relay_cfg = make_relay_cfg(
            &dir,
            format!("ws://{}{RELAY_HOST_WS_PATH}", relay.addr),
            relay.addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test(
            relay_cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        state.remote_relay_egress.start(&state);
        let snap = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Rejected,
        )
        .await;
        assert!(!snap.connected);
        assert_eq!(snap.last_error_code.as_deref(), Some("unauthorized"));
        let caps = build_connections_capabilities_with_relay(false, Some(&snap));
        let rr = caps.remote_relay.expect("remoteRelay");
        assert!(!rr.connected);
        assert_eq!(rr.state, "rejected");
        assert_eq!(rr.last_error_code.as_deref(), Some("unauthorized"));

        state.remote_relay_egress.shutdown().await;
        relay.stop().await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);
    }
}
