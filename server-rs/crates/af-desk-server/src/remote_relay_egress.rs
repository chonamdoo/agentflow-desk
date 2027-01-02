use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex};
use std::task::{Context, Poll};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_protocol::{
    REMOTE_AEAD_TAG_LEN, REMOTE_CHALLENGE_LEN, REMOTE_HANDSHAKE_MSG1_MAX_BYTES,
    REMOTE_INNER_CHUNK_MAX_BYTES, REMOTE_INNER_HEADER_LEN, REMOTE_OUTER_FRAME_MAX_BYTES,
    REMOTE_PROTOCOL_NAME, REMOTE_PROTOCOL_VERSION, REMOTE_SESSION_ID_LEN, RemoteAuthOkPayload,
    RemoteFrameKind, RemoteResumeOkPayload, validate_remote_identifier,
};
use bytes::{BufMut, Bytes, BytesMut};
use futures_util::{SinkExt, StreamExt};
use http::header::{HeaderName, HeaderValue};
use http::{HeaderMap, Method, Uri};
use http_body_util::BodyExt;
use rustls::RootCertStore;
use rustls_pki_types::ServerName;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
use tokio::task::{JoinHandle, JoinSet};
use tokio_rustls::TlsConnector;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;
use url::Url;

use crate::config::{HostMode, parse_env_bool_flag};
use crate::encrypted_remote_ingress::{
    ChannelCancellation, ChannelKind, CompletedHandshake, EncryptedRemoteConfig,
    EncryptedRemoteSessionHub, HostRelaySigningKey, PendingRemoteHandshake, RELAY_ED25519_SEED_LEN,
    RemoteChannelHandle, RemoteDeviceApprovalRegistry, RemoteIngressError,
    RemoteNoiseStaticKeypair as NoiseStaticKeypair, RemoteRecallProjectScope, RemoteRekeyPolicy,
    RemoteRelayConnectionState, RemoteRelayStatusHandle, RemoteRelayStatusSnapshot,
    RemoteResumptionTicketIssuer, RemoteResumptionTicketKey, SseResumeCursor, ValidatedTunnelFrame,
    VerifiedRemoteSession, build_relay_host_proof_message, check_host_mode_for_relay_registration,
};
use crate::server::{
    EncryptedRemoteWsEvent, ServerState, dispatch_encrypted_remote_http_request,
    dispatch_encrypted_remote_ws_open,
};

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

enum RelayIo {
    Plain(TcpStream),
    Tls(Box<tokio_rustls::client::TlsStream<TcpStream>>),
}

impl AsyncRead for RelayIo {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for RelayIo {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
        }
    }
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
const MIN_RELAY_MAX_FRAME_BYTES: usize = RELAY_ENVELOPE_HEADER_LEN
    + REMOTE_INNER_HEADER_LEN
    + REMOTE_INNER_CHUNK_MAX_BYTES
    + REMOTE_AEAD_TAG_LEN;
const RELAY_PROTOCOL_BYTE_VERSION: u8 = 1;
const ROUTE_ID_LEN: usize = 16;
const ENVELOPE_DATA: u8 = 0x01;
const ENVELOPE_CLIENT_ATTACHED: u8 = 0x02;
const ENVELOPE_CLIENT_DETACHED: u8 = 0x03;
const ENVELOPE_ERROR: u8 = 0x04;
const ENVELOPE_ACTIVATE_ROUTE: u8 = 0x05;

const MAX_PENDING_HTTP_BODY_BYTES: usize = 256 * 1024;
const MAX_PENDING_ROUTE_BYTES: usize = 1024 * 1024;
const PENDING_HTTP_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_STREAMED_HTTP_RESPONSE_BYTES: usize = 64 * 1024 * 1024;
const MAX_WS_REASSEMBLED_MESSAGE_BYTES: usize = 256 * 1024;
const MAX_CONCURRENT_HTTP_DISPATCH: usize = 16;
const OUTGOING_REPLY_QUEUE_DEPTH: usize = 64;
const WS_INBOUND_QUEUE_DEPTH: usize = 32;
const HTTP_DISPATCH_TIMEOUT: Duration = Duration::from_secs(15);
const STREAM_SEND_IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const DEFAULT_MAX_ROUTES: usize = 64;
const DEFAULT_RECONNECT_INITIAL: Duration = Duration::from_millis(200);
const DEFAULT_RECONNECT_MAX: Duration = Duration::from_secs(5);
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(5);
const WS_IO_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_IDLE_TIMEOUT_SECS: u64 = 60;

type RouteId = [u8; ROUTE_ID_LEN];
type RelayWsStream = WebSocketStream<RelayIo>;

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

fn is_streaming_http_path(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    trimmed.ends_with("/stream")
}

fn is_event_stream_content_type(headers: &HeaderMap) -> bool {
    headers
        .get(http::header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|raw| {
            raw.split(';')
                .next()
                .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/event-stream"))
        })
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
        if self.kr_only && self.region.as_deref() != Some(SEOUL_REGION) {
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

fn default_tls_crypto_provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn build_tls_client_config(
    custom_roots: Option<&RootCertStore>,
) -> Result<rustls::ClientConfig, &'static str> {
    let roots = match custom_roots {
        Some(store) => store.clone(),
        None => RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned()),
    };
    rustls::ClientConfig::builder_with_provider(default_tls_crypto_provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .map_err(|_| "tls_config_failed")
        .map(|builder| builder.with_root_certificates(roots).with_no_client_auth())
}

fn is_tls_verification_error(err: &io::Error) -> bool {
    err.get_ref()
        .and_then(|inner| inner.downcast_ref::<rustls::Error>())
        .is_some_and(|tls_err| {
            matches!(
                tls_err,
                rustls::Error::InvalidCertificate(_)
                    | rustls::Error::NoCertificatesPresented
                    | rustls::Error::UnsupportedNameType
                    | rustls::Error::InvalidCertRevocationList(_)
            )
        })
}

async fn ws_send_timeout(ws: &mut RelayWsStream, msg: Message) -> bool {
    matches!(
        tokio::time::timeout(WS_IO_TIMEOUT, ws.send(msg)).await,
        Ok(Ok(()))
    )
}

async fn ws_close_timeout(ws: &mut RelayWsStream) {
    let _ = tokio::time::timeout(WS_IO_TIMEOUT, ws.close(None)).await;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SendStatus {
    Sent,
    LocalDrop,
    IoFailed,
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
    #[serde(default)]
    idle_timeout_secs: u64,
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
    created_at: tokio::time::Instant,
}

enum WsInboundCommand {
    Text(String),
    Binary(Vec<u8>),
    Close,
}

struct ActiveWsStream {
    tx: mpsc::Sender<WsInboundCommand>,
    fragment_kind: Option<RemoteFrameKind>,
    fragment_buf: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OutgoingStreamKind {
    Http,
    Ws,
    Sse,
}

enum OutgoingPayload {
    HttpResponseMeta {
        status: u16,
        headers: Vec<(String, String)>,
    },
    HttpResponseChunk(Bytes),
    SseData(Bytes),
    WsAccept,
    WsText {
        flags: u16,
        data: Bytes,
    },
    WsBinary {
        flags: u16,
        data: Bytes,
    },
    WsClose {
        code: Option<u16>,
    },
    StreamEnd,
    Error {
        code: &'static str,
        message: String,
    },
}

struct OutgoingRelayFrame {
    route_id: RouteId,
    connection_id: String,
    stream_id: u32,
    stream_kind: OutgoingStreamKind,
    close_stream: bool,
    payload: OutgoingPayload,
}

struct StreamAbortNotice {
    route_id: RouteId,
    connection_id: String,
    stream_id: u32,
    stream_kind: OutgoingStreamKind,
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
        active_http: BTreeMap<u32, oneshot::Sender<()>>,
        active_ws: BTreeMap<u32, ActiveWsStream>,
        active_sse: BTreeMap<u32, oneshot::Sender<()>>,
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
    custom_tls_roots: Option<Arc<RootCertStore>>,
    dispatch_timeout: Duration,
    rekey_policy: RemoteRekeyPolicy,
}

struct InnerState {
    configured: Option<EgressCredentials>,
    stop_tx: watch::Sender<bool>,
    task: Option<JoinHandle<()>>,
    starting: bool,
    stopped: bool,
}

struct StartingGuard<'a> {
    inner: &'a Mutex<InnerState>,
    armed: bool,
}

impl Drop for StartingGuard<'_> {
    fn drop(&mut self) {
        if self.armed {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.starting = false;
        }
    }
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
                starting: false,
                stopped: false,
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
                    custom_tls_roots: None,
                    dispatch_timeout: HTTP_DISPATCH_TIMEOUT,
                    rekey_policy: RemoteRekeyPolicy::default(),
                }),
                stop_tx,
                task: None,
                starting: false,
                stopped: false,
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
        self.configure_for_test_with_tls(cfg, signing_key, noise_key, None, HTTP_DISPATCH_TIMEOUT);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn configure_for_test_with_tls(
        &self,
        cfg: RemoteRelayEgressConfig,
        signing_key: HostRelaySigningKey,
        noise_key: Arc<NoiseStaticKeypair>,
        custom_tls_roots: Option<Arc<RootCertStore>>,
        dispatch_timeout: Duration,
    ) {
        self.configure_for_test_with_options(
            cfg,
            signing_key,
            noise_key,
            custom_tls_roots,
            dispatch_timeout,
            RemoteRekeyPolicy::default(),
        );
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn configure_for_test_with_options(
        &self,
        cfg: RemoteRelayEgressConfig,
        signing_key: HostRelaySigningKey,
        noise_key: Arc<NoiseStaticKeypair>,
        custom_tls_roots: Option<Arc<RootCertStore>>,
        dispatch_timeout: Duration,
        rekey_policy: RemoteRekeyPolicy,
    ) {
        let kr_only = cfg.kr_only;
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.configured = Some(EgressCredentials {
            cfg,
            signing_key: Arc::new(signing_key),
            noise_key,
            custom_tls_roots,
            dispatch_timeout,
            rekey_policy,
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
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if inner.stopped || inner.starting || inner.task.is_some() {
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
            if let Err(err) = creds.cfg.validate(host_mode, state.upstream.is_some()) {
                self.status.update(|s| {
                    s.enabled = true;
                    s.connected = false;
                    s.state = RemoteRelayConnectionState::Rejected;
                    s.supports_host_mode = true;
                    s.last_error_code = Some(err.code().to_owned());
                });
                return;
            }
            let cloned = EgressCredentials {
                cfg: creds.cfg.clone(),
                signing_key: Arc::clone(&creds.signing_key),
                noise_key: Arc::clone(&creds.noise_key),
                custom_tls_roots: creds.custom_tls_roots.clone(),
                dispatch_timeout: creds.dispatch_timeout,
                rekey_policy: creds.rekey_policy,
            };
            inner.starting = true;
            (cloned, inner.stop_tx.subscribe())
        };
        let mut starting_guard = StartingGuard {
            inner: &self.inner,
            armed: true,
        };

        let hub_result: Result<(), &'static str> = (|| {
            let mut hub = state
                .encrypted_remote_hub
                .lock()
                .map_err(|_| "hub_lock_failed")?;
            let host_id = creds.cfg.host_id.clone();
            let host_key_epoch = creds.cfg.host_key_epoch;
            if hub.is_enabled() {
                if hub.config().host_id != host_id
                    || hub.config().host_key_epoch != host_key_epoch
                    || hub.registry().host_id() != host_id
                    || hub.registry().host_key_epoch() != host_key_epoch
                {
                    return Err("host_identity_mismatch");
                }
                return Ok(());
            }
            let same_registry_identity = hub.registry().host_id() == host_id
                && hub.registry().host_key_epoch() == host_key_epoch;
            let has_existing_records = hub.registry().records().next().is_some();
            if has_existing_records && !same_registry_identity {
                return Err("host_identity_mismatch");
            }
            let next_registry = RemoteDeviceApprovalRegistry::new(host_id.clone(), host_key_epoch)
                .map_err(|_| "invalid_host_id")?;
            let ticket_key =
                RemoteResumptionTicketKey::generate().map_err(|_| "ticket_key_failed")?;
            let issuer = RemoteResumptionTicketIssuer::new(
                host_id.clone(),
                ticket_key,
                af_protocol::REMOTE_RESUMPTION_TICKET_TTL_SECS,
            )
            .map_err(|_| "ticket_issuer_failed")?;
            let mut next = EncryptedRemoteSessionHub::new(
                EncryptedRemoteConfig::opt_in_enabled(host_id, host_key_epoch),
                next_registry,
                issuer,
            );
            if same_registry_identity {
                for rec in hub.registry().records().cloned() {
                    if next.seed_approved_device(rec).is_err() {
                        return Err("seed_device_migration_failed");
                    }
                }
            }
            if let Some(db) = state.db.as_deref()
                && next.hydrate_from_durable_store(db, unix_now_ms()).is_err()
            {
                return Err("durable_store_hydration_failed");
            }
            *hub = next;
            Ok(())
        })();

        if let Err(code) = hub_result {
            self.status.update(|s| {
                s.enabled = true;
                s.connected = false;
                s.state = RemoteRelayConnectionState::Rejected;
                s.supports_host_mode = true;
                s.last_error_code = Some(code.to_owned());
            });
            return;
        }

        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        if inner.stopped || *stop_rx.borrow() {
            return;
        }
        let state_clone = Arc::clone(state);
        let status = self.status.clone();
        let task = tokio::spawn(run_egress_loop(state_clone, creds, status, stop_rx));
        inner.task = Some(task);
        inner.starting = false;
        starting_guard.armed = false;
    }

    pub async fn shutdown(&self) {
        let task = {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.stopped = true;
            let _ = inner.stop_tx.send(true);
            inner.task.take()
        };
        if let Some(mut handle) = task
            && tokio::time::timeout(Duration::from_secs(3), &mut handle)
                .await
                .is_err()
        {
            handle.abort();
            let _ = handle.await;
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
            | "unsupported_subprotocol"
            | "invalid_identifier"
            | "query_parameters_forbidden"
            | "absolute_uri_forbidden"
            | "binary_required"
            | "tls_verification_failed"
            | "tls_config_failed"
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
    let mut force_replace = false;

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
            s.state = if has_connected_once || force_replace {
                RemoteRelayConnectionState::Reconnecting
            } else {
                RemoteRelayConnectionState::Connecting
            };
        });

        let replace_existing = has_connected_once || force_replace;
        match connect_and_serve_once(&state, &creds, &status, &mut stop_rx, replace_existing).await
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
                    force_replace = false;
                    backoff = creds.cfg.reconnect_initial;
                } else if error_code == "host_slot_occupied" {
                    force_replace = true;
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

async fn open_relay_ws(
    creds: &EgressCredentials,
    stop_rx: &mut watch::Receiver<bool>,
) -> Result<(RelayWsStream, http::Response<Option<Vec<u8>>>), SessionOutcome> {
    let parsed = Url::parse(&creds.cfg.url)
        .map_err(|_| SessionOutcome::Rejected("invalid_relay_url".to_owned()))?;
    let host = parsed
        .host_str()
        .ok_or_else(|| SessionOutcome::Rejected("invalid_relay_url".to_owned()))?;
    let port = parsed
        .port_or_known_default()
        .ok_or_else(|| SessionOutcome::Rejected("invalid_relay_url".to_owned()))?;
    let host_clean = host.trim_start_matches('[').trim_end_matches(']');

    let tcp_res = tokio::select! {
        biased;
        _ = wait_for_stop(stop_rx) => return Err(SessionOutcome::Stopped),
        res = tokio::time::timeout(HANDSHAKE_TIMEOUT, TcpStream::connect((host_clean, port))) => res,
    };
    let tcp = match tcp_res {
        Ok(Ok(stream)) => stream,
        Ok(Err(_)) | Err(_) => {
            return Err(SessionOutcome::Disconnected {
                was_connected: false,
                error_code: "relay_unreachable".to_owned(),
            });
        }
    };
    let _ = tcp.set_nodelay(true);

    let io = if parsed.scheme() == "wss" {
        let tls_cfg = build_tls_client_config(creds.custom_tls_roots.as_deref())
            .map_err(|code| SessionOutcome::Rejected(code.to_owned()))?;
        let server_name = ServerName::try_from(host_clean.to_owned())
            .map_err(|_| SessionOutcome::Rejected("tls_verification_failed".to_owned()))?;
        let connector = TlsConnector::from(Arc::new(tls_cfg));
        let tls_res = tokio::select! {
            biased;
            _ = wait_for_stop(stop_rx) => return Err(SessionOutcome::Stopped),
            res = tokio::time::timeout(HANDSHAKE_TIMEOUT, connector.connect(server_name, tcp)) => res,
        };
        match tls_res {
            Ok(Ok(tls_stream)) => RelayIo::Tls(Box::new(tls_stream)),
            Ok(Err(io_err)) if is_tls_verification_error(&io_err) => {
                return Err(SessionOutcome::Rejected(
                    "tls_verification_failed".to_owned(),
                ));
            }
            Ok(Err(_)) => {
                return Err(SessionOutcome::Disconnected {
                    was_connected: false,
                    error_code: "tls_io_error".to_owned(),
                });
            }
            Err(_) => {
                return Err(SessionOutcome::Disconnected {
                    was_connected: false,
                    error_code: "tls_handshake_timeout".to_owned(),
                });
            }
        }
    } else {
        RelayIo::Plain(tcp)
    };

    let mut req = creds
        .cfg
        .url
        .as_str()
        .into_client_request()
        .map_err(|_| SessionOutcome::Rejected("invalid_relay_url".to_owned()))?;
    req.headers_mut().insert(
        http::header::SEC_WEBSOCKET_PROTOCOL,
        HeaderValue::from_static(REMOTE_PROTOCOL_NAME),
    );

    let ws_res = tokio::select! {
        biased;
        _ = wait_for_stop(stop_rx) => return Err(SessionOutcome::Stopped),
        res = tokio::time::timeout(
            HANDSHAKE_TIMEOUT,
            tokio_tungstenite::client_async_with_config(req, io, Some(build_relay_ws_config())),
        ) => res,
    };
    match ws_res {
        Ok(Ok(pair)) => Ok(pair),
        Ok(Err(tokio_tungstenite::tungstenite::Error::Http(http_resp))) => {
            let code = http_resp.status().as_u16();
            if code == 400 || code == 401 || code == 403 || code == 404 || code == 405 {
                Err(SessionOutcome::Rejected(format!("relay_http_{code}")))
            } else {
                Err(SessionOutcome::Disconnected {
                    was_connected: false,
                    error_code: format!("relay_http_{code}"),
                })
            }
        }
        Ok(Err(_)) | Err(_) => Err(SessionOutcome::Disconnected {
            was_connected: false,
            error_code: "relay_unreachable".to_owned(),
        }),
    }
}

enum RelaySelectEvent {
    Stop,
    ModeCheck,
    SessionChange,
    Reply(Option<OutgoingRelayFrame>),
    Incoming(Option<Result<Message, tokio_tungstenite::tungstenite::Error>>),
    IdleCheck,
}

async fn wait_for_mode_change(mode_rx: &mut watch::Receiver<HostMode>) {
    loop {
        if check_host_mode_for_relay_registration(*mode_rx.borrow()).is_err() {
            return;
        }
        if mode_rx.changed().await.is_err() {
            std::future::pending::<()>().await;
        }
    }
}

async fn wait_for_session_change(session_rx: &mut watch::Receiver<u64>) {
    if session_rx.changed().await.is_err() {
        std::future::pending::<()>().await;
    }
}

async fn next_relay_select_event<S>(
    ws: &mut S,
    stop_rx: &mut watch::Receiver<bool>,
    mode_rx: &mut watch::Receiver<HostMode>,
    session_rx: &mut watch::Receiver<u64>,
    reply_rx: &mut mpsc::Receiver<OutgoingRelayFrame>,
    idle_check: &mut tokio::time::Interval,
    prefer_incoming: bool,
) -> RelaySelectEvent
where
    S: futures_util::Stream<Item = Result<Message, tokio_tungstenite::tungstenite::Error>> + Unpin,
{
    if prefer_incoming {
        tokio::select! {
            biased;
            _ = wait_for_stop(stop_rx) => RelaySelectEvent::Stop,
            _ = wait_for_mode_change(mode_rx) => RelaySelectEvent::ModeCheck,
            _ = wait_for_session_change(session_rx) => RelaySelectEvent::SessionChange,
            incoming = ws.next() => RelaySelectEvent::Incoming(incoming),
            reply = reply_rx.recv() => RelaySelectEvent::Reply(reply),
            _ = idle_check.tick() => RelaySelectEvent::IdleCheck,
        }
    } else {
        tokio::select! {
            biased;
            _ = wait_for_stop(stop_rx) => RelaySelectEvent::Stop,
            _ = wait_for_mode_change(mode_rx) => RelaySelectEvent::ModeCheck,
            _ = wait_for_session_change(session_rx) => RelaySelectEvent::SessionChange,
            reply = reply_rx.recv() => RelaySelectEvent::Reply(reply),
            incoming = ws.next() => RelaySelectEvent::Incoming(incoming),
            _ = idle_check.tick() => RelaySelectEvent::IdleCheck,
        }
    }
}

async fn connect_and_serve_once(
    state: &Arc<ServerState>,
    creds: &EgressCredentials,
    status: &RemoteRelayStatusHandle,
    stop_rx: &mut watch::Receiver<bool>,
    replace_existing: bool,
) -> SessionOutcome {
    let (mut ws, resp) = match open_relay_ws(creds, stop_rx).await {
        Ok(pair) => pair,
        Err(outcome) => return outcome,
    };

    let negotiated_proto = resp
        .headers()
        .get(http::header::SEC_WEBSOCKET_PROTOCOL)
        .and_then(|v| v.to_str().ok());
    if negotiated_proto != Some(REMOTE_PROTOCOL_NAME) {
        ws_close_timeout(&mut ws).await;
        return SessionOutcome::Rejected("unsupported_subprotocol".to_owned());
    }

    let (max_frame_bytes, idle_timeout) =
        match authenticate_with_relay(&mut ws, creds, state, replace_existing).await {
            Ok(params) => params,
            Err(AuthFailure::Blocked(code)) => {
                ws_close_timeout(&mut ws).await;
                return SessionOutcome::BlockedHostMode(code);
            }
            Err(AuthFailure::Rejected(code)) => {
                ws_close_timeout(&mut ws).await;
                return SessionOutcome::Rejected(code);
            }
            Err(AuthFailure::Transient(code)) => {
                ws_close_timeout(&mut ws).await;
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
    let mut mode_rx = state.host_state.subscribe_mode();
    let mut session_rx = state
        .encrypted_remote_hub
        .lock()
        .map(|h| h.subscribe_session_changes())
        .unwrap_or_else(|_| watch::channel(0u64).1);
    let mut idle_check = tokio::time::interval(idle_timeout.min(Duration::from_secs(5)));
    idle_check.tick().await;
    let mut last_inbound = tokio::time::Instant::now();
    let (reply_tx, mut reply_rx) = mpsc::channel::<OutgoingRelayFrame>(OUTGOING_REPLY_QUEUE_DEPTH);
    let (abort_tx, mut abort_rx) = mpsc::unbounded_channel::<StreamAbortNotice>();
    let dispatch_sem = Arc::new(Semaphore::new(MAX_CONCURRENT_HTTP_DISPATCH));
    let mut stream_tasks = JoinSet::new();
    let mut prefer_incoming = false;

    let outcome = loop {
        while stream_tasks.try_join_next().is_some() {}
        let mut abort_io_failed = false;
        while let Ok(abort) = abort_rx.try_recv() {
            if handle_stream_abort_notice(state, &mut routes, &mut ws, abort, max_payload).await
                == SendStatus::IoFailed
            {
                abort_io_failed = true;
                break;
            }
        }
        if abort_io_failed {
            break SessionOutcome::Disconnected {
                was_connected: true,
                error_code: "relay_write_timeout".to_owned(),
            };
        }
        sweep_cancelled_routes(state, &mut routes);
        sweep_expired_pending_http(state, &mut routes, tokio::time::Instant::now());
        refresh_active_sessions(state, status);

        match next_relay_select_event(
            &mut ws,
            stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            prefer_incoming,
        )
        .await
        {
            RelaySelectEvent::Stop => {
                ws_close_timeout(&mut ws).await;
                break SessionOutcome::Stopped;
            }
            RelaySelectEvent::ModeCheck => {
                let current_mode = *mode_rx.borrow_and_update();
                if let Err(err) = check_host_mode_for_relay_registration(current_mode) {
                    ws_close_timeout(&mut ws).await;
                    break SessionOutcome::BlockedHostMode(err.error_code());
                }
            }
            RelaySelectEvent::SessionChange => {
                let _ = *session_rx.borrow_and_update();
            }
            RelaySelectEvent::Reply(reply) => {
                prefer_incoming = !prefer_incoming;
                if let Some(reply) = reply
                    && flush_outgoing_relay_frame(state, &mut routes, &mut ws, reply, max_payload)
                        .await
                        == SendStatus::IoFailed
                {
                    break SessionOutcome::Disconnected {
                        was_connected: true,
                        error_code: "relay_write_timeout".to_owned(),
                    };
                }
            }
            RelaySelectEvent::Incoming(incoming) => {
                prefer_incoming = !prefer_incoming;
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
                last_inbound = tokio::time::Instant::now();
                match msg {
                    Message::Binary(raw) => {
                        let Some(env) = decode_relay_envelope(&raw, max_payload) else {
                            ws_close_timeout(&mut ws).await;
                            break SessionOutcome::Disconnected {
                                was_connected: true,
                                error_code: "invalid_envelope".to_owned(),
                            };
                        };
                        let mut loop_ctx = RouteLoopContext {
                            state,
                            creds,
                            routes: &mut routes,
                            ws: &mut ws,
                            max_payload,
                            reply_tx: &reply_tx,
                            abort_tx: &abort_tx,
                            dispatch_sem: &dispatch_sem,
                            stream_tasks: &mut stream_tasks,
                        };
                        if handle_relay_envelope(&mut loop_ctx, env).await == SendStatus::IoFailed {
                            break SessionOutcome::Disconnected {
                                was_connected: true,
                                error_code: "relay_write_timeout".to_owned(),
                            };
                        }
                    }
                    Message::Ping(payload) => {
                        if !ws_send_timeout(&mut ws, Message::Pong(payload)).await {
                            break SessionOutcome::Disconnected {
                                was_connected: true,
                                error_code: "relay_write_timeout".to_owned(),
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
                        ws_close_timeout(&mut ws).await;
                        break SessionOutcome::Rejected("binary_required".to_owned());
                    }
                    Message::Frame(_) => {}
                }
            }
            RelaySelectEvent::IdleCheck => {
                if last_inbound.elapsed() >= idle_timeout {
                    ws_close_timeout(&mut ws).await;
                    break SessionOutcome::Disconnected {
                        was_connected: true,
                        error_code: "relay_idle_timeout".to_owned(),
                    };
                }
            }
        }
    };

    stream_tasks.abort_all();
    while stream_tasks.join_next().await.is_some() {}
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
) -> Result<(usize, Duration), AuthFailure> {
    let challenge_text = match tokio::time::timeout(HANDSHAKE_TIMEOUT, ws.next()).await {
        Ok(Some(Ok(Message::Text(text)))) => text.to_string(),
        _ => return Err(AuthFailure::Transient("challenge_timeout".to_owned())),
    };
    let challenge: RelayChallenge = serde_json::from_str(&challenge_text)
        .map_err(|_| AuthFailure::Rejected("invalid_challenge".to_owned()))?;
    if challenge.protocol != REMOTE_PROTOCOL_NAME || challenge.role != "host" {
        return Err(AuthFailure::Rejected("unsupported_subprotocol".to_owned()));
    }
    if challenge.max_frame_bytes < MIN_RELAY_MAX_FRAME_BYTES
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
    if !ws_send_timeout(ws, Message::Text(hello_json.into())).await {
        return Err(AuthFailure::Transient("relay_write_failed".to_owned()));
    }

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
        if ok.max_frame_bytes < MIN_RELAY_MAX_FRAME_BYTES
            || ok.max_frame_bytes > REMOTE_OUTER_FRAME_MAX_BYTES
        {
            return Err(AuthFailure::Rejected("invalid_max_frame_bytes".to_owned()));
        }
        let idle_secs = if ok.idle_timeout_secs == 0 {
            DEFAULT_IDLE_TIMEOUT_SECS
        } else {
            ok.idle_timeout_secs.clamp(5, 300)
        };
        return Ok((ok.max_frame_bytes, Duration::from_secs(idle_secs)));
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

fn close_tunnel_stream(state: &Arc<ServerState>, connection_id: &str, stream_id: u32) {
    if let Ok(mut hub) = state.encrypted_remote_hub.lock() {
        let _ = hub.close_tunnel_stream(connection_id, stream_id);
    }
}

fn disconnect_active_session(
    state: &Arc<ServerState>,
    handle: &RemoteChannelHandle,
    session: &VerifiedRemoteSession,
) {
    handle.close();
    if let Ok(mut hub) = state.encrypted_remote_hub.lock() {
        let _ = hub.disconnect_transport(session.connection_id());
    }
}

fn disconnect_route(state: &Arc<ServerState>, entry: RouteEntry) {
    if let RouteStage::Authenticated {
        handle, session, ..
    } = entry.stage
    {
        disconnect_active_session(state, &handle, &session);
    }
}

fn disconnect_all_routes(state: &Arc<ServerState>, routes: &mut BTreeMap<RouteId, RouteEntry>) {
    let drained: Vec<_> = std::mem::take(routes).into_values().collect();
    for entry in drained {
        disconnect_route(state, entry);
    }
}

fn sweep_cancelled_routes(state: &Arc<ServerState>, routes: &mut BTreeMap<RouteId, RouteEntry>) {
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
            disconnect_route(state, entry);
        }
    }
}

fn sweep_expired_pending_http(
    state: &Arc<ServerState>,
    routes: &mut BTreeMap<RouteId, RouteEntry>,
    now: tokio::time::Instant,
) {
    for entry in routes.values_mut() {
        if let RouteStage::Authenticated {
            session,
            pending_http,
            ..
        } = &mut entry.stage
        {
            let expired: Vec<u32> = pending_http
                .iter()
                .filter(|(_, s)| {
                    now.saturating_duration_since(s.created_at) >= PENDING_HTTP_IDLE_TIMEOUT
                })
                .map(|(id, _)| *id)
                .collect();
            for stream_id in expired {
                pending_http.remove(&stream_id);
                close_tunnel_stream(state, session.connection_id(), stream_id);
            }
        }
    }
}

async fn send_route_data(
    ws: &mut RelayWsStream,
    route_id: RouteId,
    payload: &[u8],
    max_payload: usize,
) -> SendStatus {
    let Some(env) = encode_relay_envelope(ENVELOPE_DATA, route_id, payload, max_payload) else {
        return SendStatus::LocalDrop;
    };
    if ws_send_timeout(ws, Message::Binary(env)).await {
        SendStatus::Sent
    } else {
        SendStatus::IoFailed
    }
}

fn encrypted_frame_wire_len(payload_len: usize) -> usize {
    REMOTE_INNER_HEADER_LEN
        .saturating_add(payload_len)
        .saturating_add(REMOTE_AEAD_TAG_LEN)
}

struct EncryptedRouteTarget<'a> {
    state: &'a Arc<ServerState>,
    route_id: RouteId,
    handle: &'a RemoteChannelHandle,
    session: &'a VerifiedRemoteSession,
    max_payload: usize,
}

async fn send_encrypted_frame(
    ws: &mut RelayWsStream,
    target: &EncryptedRouteTarget<'_>,
    kind: RemoteFrameKind,
    flags: u16,
    stream_id: u32,
    payload: &[u8],
) -> SendStatus {
    if encrypted_frame_wire_len(payload.len()) > target.max_payload
        || encrypted_frame_wire_len(8) > target.max_payload
    {
        return SendStatus::LocalDrop;
    }
    let Ok((rekey_ct, frame_ct)) =
        target
            .handle
            .encrypt_frame_auto_rekey(kind, flags, stream_id, payload, unix_now_secs())
    else {
        return SendStatus::LocalDrop;
    };
    if let Ok(mut hub) = target.state.encrypted_remote_hub.lock() {
        hub.record_server_frame_sent(target.session);
    }
    if let Some(rekey_bytes) = rekey_ct {
        let rekey_status =
            send_route_data(ws, target.route_id, &rekey_bytes, target.max_payload).await;
        if rekey_status != SendStatus::Sent {
            disconnect_active_session(target.state, target.handle, target.session);
            return rekey_status;
        }
    }
    let status = send_route_data(ws, target.route_id, &frame_ct, target.max_payload).await;
    if status != SendStatus::Sent {
        disconnect_active_session(target.state, target.handle, target.session);
    }
    status
}

async fn send_encrypted_error(
    ws: &mut RelayWsStream,
    target: &EncryptedRouteTarget<'_>,
    stream_id: u32,
    code: &str,
    message: String,
) -> SendStatus {
    if let Ok(payload) = serde_json::to_vec(&TunnelErrorPayload { code, message }) {
        return send_encrypted_frame(ws, target, RemoteFrameKind::Error, 0, stream_id, &payload)
            .await;
    }
    SendStatus::LocalDrop
}

async fn handle_stream_abort_notice(
    state: &Arc<ServerState>,
    routes: &mut BTreeMap<RouteId, RouteEntry>,
    ws: &mut RelayWsStream,
    abort: StreamAbortNotice,
    max_payload: usize,
) -> SendStatus {
    let Some(entry) = routes.get_mut(&abort.route_id) else {
        return SendStatus::LocalDrop;
    };
    let RouteStage::Authenticated {
        handle,
        session,
        cancellation,
        active_http,
        active_ws,
        active_sse,
        ..
    } = &mut entry.stage
    else {
        return SendStatus::LocalDrop;
    };
    if session.connection_id() != abort.connection_id || cancellation.is_cancelled() {
        return SendStatus::LocalDrop;
    }
    let removed = match abort.stream_kind {
        OutgoingStreamKind::Http => active_http.remove(&abort.stream_id).is_some(),
        OutgoingStreamKind::Ws => active_ws.remove(&abort.stream_id).is_some(),
        OutgoingStreamKind::Sse => active_sse.remove(&abort.stream_id).is_some(),
    };
    if !removed {
        return SendStatus::LocalDrop;
    }
    close_tunnel_stream(state, &abort.connection_id, abort.stream_id);
    let trusted = state
        .encrypted_remote_hub
        .lock()
        .is_ok_and(|hub| hub.verify_session_trust(session, unix_now_ms()).is_ok());
    if !trusted {
        return SendStatus::LocalDrop;
    }
    let target = EncryptedRouteTarget {
        state,
        route_id: abort.route_id,
        handle,
        session,
        max_payload,
    };
    send_encrypted_error(
        ws,
        &target,
        abort.stream_id,
        "stream_send_timeout",
        "remote stream send timed out".to_owned(),
    )
    .await
}

async fn flush_outgoing_relay_frame(
    state: &Arc<ServerState>,
    routes: &mut BTreeMap<RouteId, RouteEntry>,
    ws: &mut RelayWsStream,
    reply: OutgoingRelayFrame,
    max_payload: usize,
) -> SendStatus {
    let Some(entry) = routes.get_mut(&reply.route_id) else {
        return SendStatus::LocalDrop;
    };
    let RouteStage::Authenticated {
        handle,
        session,
        cancellation,
        active_http,
        active_ws,
        active_sse,
        ..
    } = &mut entry.stage
    else {
        return SendStatus::LocalDrop;
    };
    if session.connection_id() != reply.connection_id || cancellation.is_cancelled() {
        return SendStatus::LocalDrop;
    }
    let stream_active = match reply.stream_kind {
        OutgoingStreamKind::Http => active_http.contains_key(&reply.stream_id),
        OutgoingStreamKind::Ws => active_ws.contains_key(&reply.stream_id),
        OutgoingStreamKind::Sse => active_sse.contains_key(&reply.stream_id),
    };
    if !stream_active {
        return SendStatus::LocalDrop;
    }
    let trusted = state
        .encrypted_remote_hub
        .lock()
        .is_ok_and(|hub| hub.verify_session_trust(session, unix_now_ms()).is_ok());
    if !trusted {
        return SendStatus::LocalDrop;
    }
    if reply.close_stream {
        match reply.stream_kind {
            OutgoingStreamKind::Http => {
                active_http.remove(&reply.stream_id);
            }
            OutgoingStreamKind::Ws => {
                active_ws.remove(&reply.stream_id);
            }
            OutgoingStreamKind::Sse => {
                active_sse.remove(&reply.stream_id);
            }
        }
        close_tunnel_stream(state, &reply.connection_id, reply.stream_id);
    }
    let handle = handle.clone();
    let session = session.clone();
    let target = EncryptedRouteTarget {
        state,
        route_id: reply.route_id,
        handle: &handle,
        session: &session,
        max_payload,
    };
    let sent = match reply.payload {
        OutgoingPayload::Error { code, message } => {
            send_encrypted_error(ws, &target, reply.stream_id, code, message).await
        }
        OutgoingPayload::HttpResponseMeta { status, headers } => {
            let meta = TunnelHttpResponseMeta { status, headers };
            let encoded = serde_json::to_vec(&meta).ok().filter(|bytes| {
                bytes.len() <= RemoteFrameKind::HttpResponse.max_payload_bytes()
                    && encrypted_frame_wire_len(bytes.len()) <= max_payload
            });
            let Some(meta_bytes) = encoded else {
                active_http.remove(&reply.stream_id);
                close_tunnel_stream(state, &reply.connection_id, reply.stream_id);
                return send_encrypted_error(
                    ws,
                    &target,
                    reply.stream_id,
                    "response_headers_too_large",
                    "response headers exceed tunnel limit".to_owned(),
                )
                .await;
            };
            let meta_sent = send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::HttpResponse,
                0,
                reply.stream_id,
                &meta_bytes,
            )
            .await;
            if meta_sent == SendStatus::LocalDrop {
                active_http.remove(&reply.stream_id);
                close_tunnel_stream(state, &reply.connection_id, reply.stream_id);
                return send_encrypted_error(
                    ws,
                    &target,
                    reply.stream_id,
                    "response_headers_too_large",
                    "response headers exceed tunnel limit".to_owned(),
                )
                .await;
            }
            meta_sent
        }
        OutgoingPayload::HttpResponseChunk(chunk) => {
            send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::HttpDataResponse,
                0,
                reply.stream_id,
                &chunk,
            )
            .await
        }
        OutgoingPayload::SseData(chunk) => {
            send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::SseData,
                0,
                reply.stream_id,
                &chunk,
            )
            .await
        }
        OutgoingPayload::WsAccept => {
            send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::WsAccept,
                0,
                reply.stream_id,
                &[],
            )
            .await
        }
        OutgoingPayload::WsText { flags, data } => {
            send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::WsText,
                flags,
                reply.stream_id,
                &data,
            )
            .await
        }
        OutgoingPayload::WsBinary { flags, data } => {
            send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::WsBinary,
                flags,
                reply.stream_id,
                &data,
            )
            .await
        }
        OutgoingPayload::WsClose { code } => {
            let close_payload = code.map(u16::to_be_bytes);
            let slice = close_payload.as_ref().map_or(&[][..], |b| &b[..]);
            send_encrypted_frame(
                ws,
                &target,
                RemoteFrameKind::WsClose,
                0,
                reply.stream_id,
                slice,
            )
            .await
        }
        OutgoingPayload::StreamEnd => {
            send_encrypted_frame(ws, &target, RemoteFrameKind::End, 0, reply.stream_id, &[]).await
        }
    };
    if sent == SendStatus::LocalDrop
        && let Some(entry) = routes.remove(&reply.route_id)
    {
        disconnect_route(state, entry);
    }
    sent
}

struct RouteLoopContext<'a> {
    state: &'a Arc<ServerState>,
    creds: &'a EgressCredentials,
    routes: &'a mut BTreeMap<RouteId, RouteEntry>,
    ws: &'a mut RelayWsStream,
    max_payload: usize,
    reply_tx: &'a mpsc::Sender<OutgoingRelayFrame>,
    abort_tx: &'a mpsc::UnboundedSender<StreamAbortNotice>,
    dispatch_sem: &'a Arc<Semaphore>,
    stream_tasks: &'a mut JoinSet<()>,
}

async fn handle_relay_envelope(
    ctx: &mut RouteLoopContext<'_>,
    env: DecodedEnvelope<'_>,
) -> SendStatus {
    match env.kind {
        ENVELOPE_CLIENT_ATTACHED => {
            if !ctx.routes.contains_key(&env.route_id)
                && ctx.routes.len() >= ctx.creds.cfg.max_routes
            {
                return SendStatus::LocalDrop;
            }
            let requires_activation = serde_json::from_slice::<ClientAttachedPayload>(env.payload)
                .map(|p| p.requires_activation)
                .unwrap_or(false);
            if let Some(prev) = ctx.routes.insert(
                env.route_id,
                RouteEntry {
                    requires_activation,
                    stage: RouteStage::Unauthenticated,
                },
            ) {
                disconnect_route(ctx.state, prev);
            }
            SendStatus::Sent
        }
        ENVELOPE_CLIENT_DETACHED => {
            if let Some(entry) = ctx.routes.remove(&env.route_id) {
                disconnect_route(ctx.state, entry);
            }
            SendStatus::Sent
        }
        ENVELOPE_DATA => handle_route_data(ctx, env.route_id, env.payload).await,
        _ => SendStatus::LocalDrop,
    }
}

async fn handle_route_data(
    ctx: &mut RouteLoopContext<'_>,
    route_id: RouteId,
    payload: &[u8],
) -> SendStatus {
    let Some(entry) = ctx.routes.remove(&route_id) else {
        return SendStatus::LocalDrop;
    };
    let host_mode = ctx.state.host_state.current_mode();
    let requires_activation = entry.requires_activation;

    match entry.stage {
        RouteStage::Unauthenticated => {
            if payload.is_empty() || payload.len() > REMOTE_HANDSHAKE_MSG1_MAX_BYTES {
                return SendStatus::LocalDrop;
            }
            let mut session_id = [0u8; REMOTE_SESSION_ID_LEN];
            let mut challenge = [0u8; REMOTE_CHALLENGE_LEN];
            if getrandom::fill(&mut session_id).is_err() || getrandom::fill(&mut challenge).is_err()
            {
                return SendStatus::LocalDrop;
            }
            let connection_id = format!("conn-{}", encode_hex(&route_id));
            let now_secs = unix_now_secs();
            let (pending, next_gen) = {
                let Ok(hub) = ctx.state.encrypted_remote_hub.lock() else {
                    return SendStatus::LocalDrop;
                };
                let Ok(pending) = hub.begin_handshake(
                    host_mode,
                    &ctx.creds.noise_key,
                    payload,
                    session_id,
                    connection_id.clone(),
                    now_secs,
                    ctx.creds.rekey_policy,
                ) else {
                    return SendStatus::LocalDrop;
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
                return SendStatus::LocalDrop;
            };
            let sent = send_route_data(ctx.ws, route_id, &encoded, ctx.max_payload).await;
            if sent == SendStatus::Sent {
                ctx.routes.insert(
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
            sent
        }
        RouteStage::AwaitingAuth { pending, challenge } => {
            let now_ms = unix_now_ms();
            let durable_db = match ctx.state.db.as_deref() {
                Some(db) => {
                    match db
                        .get_remote_device_permission(&ctx.creds.cfg.host_id, pending.device_id())
                    {
                        Ok(Some(_)) => Some(db),
                        Ok(None) => None,
                        Err(_) => return SendStatus::LocalDrop,
                    }
                }
                None => None,
            };
            let completed_res = {
                let Ok(mut hub) = ctx.state.encrypted_remote_hub.lock() else {
                    return SendStatus::LocalDrop;
                };
                let cfg_host_id = hub.config().host_id.clone();
                let cfg_host_key_epoch = hub.config().host_key_epoch;
                hub.finish_encrypted_auth_or_resume_frame(
                    durable_db,
                    host_mode,
                    *pending,
                    payload,
                    &challenge,
                    !requires_activation,
                    now_ms,
                )
                .map(|completed| {
                    let ticket = match &completed {
                        CompletedHandshake::Auth {
                            session,
                            server_seq,
                            ..
                        } => {
                            let client_seq = hub.device_cursor(session.device_id()).client_seq;
                            if let Some(db) = durable_db {
                                hub.issue_resume_ticket_durable(
                                    db,
                                    session,
                                    client_seq,
                                    *server_seq,
                                    now_ms,
                                )
                                .ok()
                            } else {
                                hub.issue_resume_ticket(session, client_seq, *server_seq, now_ms)
                                    .ok()
                            }
                        }
                        CompletedHandshake::Resume {
                            session,
                            acked_client_seq,
                            server_seq,
                            ..
                        } => {
                            if let Some(db) = durable_db {
                                hub.issue_resume_ticket_durable(
                                    db,
                                    session,
                                    *acked_client_seq,
                                    *server_seq,
                                    now_ms,
                                )
                                .ok()
                            } else {
                                hub.issue_resume_ticket(
                                    session,
                                    *acked_client_seq,
                                    *server_seq,
                                    now_ms,
                                )
                                .ok()
                            }
                        }
                    };
                    (completed, cfg_host_id, cfg_host_key_epoch, ticket)
                })
            };
            let Ok((completed, canonical_host_id, canonical_host_key_epoch, issued_ticket)) =
                completed_res
            else {
                return SendStatus::LocalDrop;
            };
            let (handle, session, cancellation, reply_kind, encoded_reply, deferred_activation) =
                match completed {
                    CompletedHandshake::Auth {
                        handle,
                        session,
                        server_seq,
                        cancellation,
                    } => {
                        let auth_ok = RemoteAuthOkPayload {
                            protocol_version: REMOTE_PROTOCOL_VERSION,
                            host_id: canonical_host_id,
                            host_key_epoch: canonical_host_key_epoch,
                            device_id: session.device_id().to_owned(),
                            device_key_epoch: session.device_key_epoch(),
                            role: session.role(),
                            allowed_project_ids: session.allowed_project_ids().to_vec(),
                            project_scope_restricted: session.recall_project_scope()
                                != RemoteRecallProjectScope::Unrestricted,
                            connection_generation: session.connection_generation(),
                            server_seq,
                            resumption_ticket: issued_ticket,
                        };
                        let Ok(encoded_ok) = auth_ok.encode() else {
                            disconnect_active_session(ctx.state, &handle, &session);
                            return SendStatus::LocalDrop;
                        };
                        (
                            handle,
                            session,
                            cancellation,
                            RemoteFrameKind::AuthOk,
                            encoded_ok,
                            None,
                        )
                    }
                    CompletedHandshake::Resume {
                        handle,
                        session,
                        acked_client_seq,
                        server_seq,
                        resync_required,
                        previous_generation,
                        cancellation,
                        ..
                    } => {
                        let Some(next_ticket) = issued_ticket else {
                            disconnect_active_session(ctx.state, &handle, &session);
                            return SendStatus::LocalDrop;
                        };
                        let resume_ok = RemoteResumeOkPayload {
                            protocol_version: REMOTE_PROTOCOL_VERSION,
                            connection_generation: session.connection_generation(),
                            acked_client_seq,
                            server_seq,
                            resync_required,
                            next_ticket,
                        };
                        let Ok(encoded_ok) = resume_ok.encode() else {
                            disconnect_active_session(ctx.state, &handle, &session);
                            return SendStatus::LocalDrop;
                        };
                        (
                            handle,
                            session,
                            cancellation,
                            RemoteFrameKind::ResumeOk,
                            encoded_ok,
                            requires_activation.then_some((
                                previous_generation.unwrap_or(0),
                                acked_client_seq,
                                server_seq,
                            )),
                        )
                    }
                };
            let Ok(ct) = handle.encrypt_frame(reply_kind, 0, 0, &encoded_reply, unix_now_secs())
            else {
                disconnect_active_session(ctx.state, &handle, &session);
                return SendStatus::LocalDrop;
            };
            let sent = send_route_data(ctx.ws, route_id, &ct, ctx.max_payload).await;
            if sent != SendStatus::Sent {
                disconnect_active_session(ctx.state, &handle, &session);
                return sent;
            }
            if requires_activation {
                let Some(env) =
                    encode_relay_envelope(ENVELOPE_ACTIVATE_ROUTE, route_id, &[], ctx.max_payload)
                else {
                    disconnect_active_session(ctx.state, &handle, &session);
                    return SendStatus::LocalDrop;
                };
                if !ws_send_timeout(ctx.ws, Message::Binary(env)).await {
                    disconnect_active_session(ctx.state, &handle, &session);
                    return SendStatus::IoFailed;
                }
            }
            if let Some((prev_gen, floor_c, floor_s)) = deferred_activation {
                let activated = ctx.state.encrypted_remote_hub.lock().is_ok_and(|mut hub| {
                    if hub
                        .activate_candidate_generation(&session, prev_gen, unix_now_ms())
                        .is_err()
                    {
                        return false;
                    }
                    hub.seed_device_cursor_floor(&session, floor_c, floor_s);
                    true
                });
                if !activated {
                    disconnect_active_session(ctx.state, &handle, &session);
                    return SendStatus::LocalDrop;
                }
            }
            ctx.routes.insert(
                route_id,
                RouteEntry {
                    requires_activation: false,
                    stage: RouteStage::Authenticated {
                        handle,
                        session,
                        cancellation,
                        pending_http: BTreeMap::new(),
                        active_http: BTreeMap::new(),
                        active_ws: BTreeMap::new(),
                        active_sse: BTreeMap::new(),
                    },
                },
            );
            SendStatus::Sent
        }
        RouteStage::Authenticated {
            handle,
            session,
            cancellation,
            mut pending_http,
            mut active_http,
            mut active_ws,
            mut active_sse,
        } => {
            if cancellation.is_cancelled() {
                disconnect_active_session(ctx.state, &handle, &session);
                return SendStatus::LocalDrop;
            }
            let Ok(inner) = handle.decrypt_frame(payload) else {
                disconnect_active_session(ctx.state, &handle, &session);
                return SendStatus::LocalDrop;
            };
            let validated = {
                let Ok(mut hub) = ctx.state.encrypted_remote_hub.lock() else {
                    return SendStatus::LocalDrop;
                };
                hub.parse_and_validate_inner_frame(&session, host_mode, &inner, unix_now_ms())
            };
            let route_target = EncryptedRouteTarget {
                state: ctx.state,
                route_id,
                handle: &handle,
                session: &session,
                max_payload: ctx.max_payload,
            };
            let frame = match validated {
                Ok(v) => v,
                Err(err) => {
                    let sent = send_encrypted_error(
                        ctx.ws,
                        &route_target,
                        inner.header.stream_id,
                        err.error_code(),
                        err.message(),
                    )
                    .await;
                    if matches!(
                        err,
                        RemoteIngressError::DeviceRevoked
                            | RemoteIngressError::SessionClosed
                            | RemoteIngressError::StaleConnectionGeneration { .. }
                    ) {
                        disconnect_active_session(ctx.state, &handle, &session);
                        return sent;
                    }
                    ctx.routes.insert(
                        route_id,
                        RouteEntry {
                            requires_activation: false,
                            stage: RouteStage::Authenticated {
                                handle,
                                session,
                                cancellation,
                                pending_http,
                                active_http,
                                active_ws,
                                active_sse,
                            },
                        },
                    );
                    return sent;
                }
            };

            let mut send_status = SendStatus::Sent;
            match frame {
                ValidatedTunnelFrame::HttpOpen {
                    stream_id,
                    method,
                    path,
                    query,
                    sanitized_headers,
                } => {
                    if is_streaming_http_path(&path) {
                        close_tunnel_stream(ctx.state, session.connection_id(), stream_id);
                        send_status = send_encrypted_error(
                            ctx.ws,
                            &route_target,
                            stream_id,
                            "streaming_not_supported_over_http",
                            "streaming endpoints are not supported via HttpOpen".to_owned(),
                        )
                        .await;
                    } else {
                        let target = match &query {
                            Some(q) => format!("{path}?{q}"),
                            None => path,
                        };
                        match target.parse::<Uri>() {
                            Err(_) => {
                                close_tunnel_stream(ctx.state, session.connection_id(), stream_id);
                                send_status = send_encrypted_error(
                                    ctx.ws,
                                    &route_target,
                                    stream_id,
                                    "forbidden_remote_target",
                                    "invalid uri".to_owned(),
                                )
                                .await;
                            }
                            Ok(uri) if matches!(method, Method::GET | Method::HEAD) => {
                                send_status = spawn_http_dispatch(
                                    ctx,
                                    HttpDispatchRequest {
                                        route_id,
                                        stream_id,
                                        session: &session,
                                        handle: &handle,
                                        method,
                                        uri,
                                        headers: sanitized_headers,
                                        body: Bytes::new(),
                                    },
                                    &mut active_http,
                                )
                                .await;
                            }
                            Ok(uri) => {
                                pending_http.insert(
                                    stream_id,
                                    PendingHttpStream {
                                        method,
                                        uri,
                                        headers: sanitized_headers,
                                        body: Vec::new(),
                                        created_at: tokio::time::Instant::now(),
                                    },
                                );
                            }
                        }
                    }
                }
                ValidatedTunnelFrame::DataWrite {
                    stream_id,
                    kind: RemoteFrameKind::HttpData,
                    ..
                } => {
                    let chunk = inner.payload.as_slice();
                    let route_bytes: usize = pending_http.values().map(|s| s.body.len()).sum();
                    let mut overflow = false;
                    if let Some(stream) = pending_http.get_mut(&stream_id) {
                        if stream.body.len().saturating_add(chunk.len())
                            > MAX_PENDING_HTTP_BODY_BYTES
                            || route_bytes.saturating_add(chunk.len()) > MAX_PENDING_ROUTE_BYTES
                        {
                            overflow = true;
                        } else {
                            stream.body.extend_from_slice(chunk);
                        }
                    }
                    if overflow {
                        pending_http.remove(&stream_id);
                        close_tunnel_stream(ctx.state, session.connection_id(), stream_id);
                        send_status = send_encrypted_error(
                            ctx.ws,
                            &route_target,
                            stream_id,
                            "payload_too_large",
                            "request body exceeds tunnel limit".to_owned(),
                        )
                        .await;
                    }
                }
                ValidatedTunnelFrame::DataWrite {
                    stream_id,
                    kind: kind @ (RemoteFrameKind::WsText | RemoteFrameKind::WsBinary),
                    ..
                } => {
                    let more = inner.header.flags != 0;
                    let mut error_to_send: Option<(&'static str, String)> = None;
                    if let Some(ws_stream) = active_ws.get_mut(&stream_id) {
                        if let Some(prev_kind) = ws_stream.fragment_kind
                            && prev_kind != kind
                        {
                            error_to_send = Some((
                                "invalid_ws_fragment",
                                "mismatched websocket fragment kind".to_owned(),
                            ));
                        } else {
                            let assembled = if more || ws_stream.fragment_kind.is_some() {
                                if ws_stream
                                    .fragment_buf
                                    .len()
                                    .saturating_add(inner.payload.len())
                                    > MAX_WS_REASSEMBLED_MESSAGE_BYTES
                                {
                                    error_to_send = Some((
                                        "payload_too_large",
                                        "websocket message exceeds tunnel limit".to_owned(),
                                    ));
                                    None
                                } else {
                                    ws_stream.fragment_kind = Some(kind);
                                    ws_stream.fragment_buf.extend_from_slice(&inner.payload);
                                    if more {
                                        None
                                    } else {
                                        ws_stream.fragment_kind = None;
                                        Some(std::mem::take(&mut ws_stream.fragment_buf))
                                    }
                                }
                            } else {
                                Some(inner.payload)
                            };
                            if let Some(full_bytes) = assembled {
                                let cmd = match kind {
                                    RemoteFrameKind::WsText => {
                                        match String::from_utf8(full_bytes) {
                                            Ok(text) => Some(WsInboundCommand::Text(text)),
                                            Err(_) => {
                                                error_to_send = Some((
                                                    "invalid_utf8",
                                                    "websocket text frame is not valid utf-8"
                                                        .to_owned(),
                                                ));
                                                None
                                            }
                                        }
                                    }
                                    RemoteFrameKind::WsBinary => {
                                        Some(WsInboundCommand::Binary(full_bytes))
                                    }
                                    _ => None,
                                };
                                if let Some(cmd) = cmd
                                    && ws_stream.tx.try_send(cmd).is_err()
                                {
                                    error_to_send = Some((
                                        "ws_backpressure",
                                        "websocket inbound buffer full".to_owned(),
                                    ));
                                }
                            }
                        }
                    }
                    if let Some((code, message)) = error_to_send {
                        active_ws.remove(&stream_id);
                        close_tunnel_stream(ctx.state, session.connection_id(), stream_id);
                        send_status =
                            send_encrypted_error(ctx.ws, &route_target, stream_id, code, message)
                                .await;
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: RemoteFrameKind::WsClose,
                } => {
                    if let Some(ws_stream) = active_ws.remove(&stream_id) {
                        let _ = ws_stream.tx.try_send(WsInboundCommand::Close);
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: RemoteFrameKind::End,
                } => {
                    if let Some(stream) = pending_http.remove(&stream_id) {
                        send_status = spawn_http_dispatch(
                            ctx,
                            HttpDispatchRequest {
                                route_id,
                                stream_id,
                                session: &session,
                                handle: &handle,
                                method: stream.method,
                                uri: stream.uri,
                                headers: stream.headers,
                                body: Bytes::from(stream.body),
                            },
                            &mut active_http,
                        )
                        .await;
                    } else if let Some(ws_stream) = active_ws.remove(&stream_id) {
                        let _ = ws_stream.tx.try_send(WsInboundCommand::Close);
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    stream_id,
                    kind: RemoteFrameKind::Cancel,
                } => {
                    pending_http.remove(&stream_id);
                    active_http.remove(&stream_id);
                    active_sse.remove(&stream_id);
                    if let Some(ws_stream) = active_ws.remove(&stream_id) {
                        let _ = ws_stream.tx.try_send(WsInboundCommand::Close);
                    }
                }
                ValidatedTunnelFrame::StreamControl {
                    kind: RemoteFrameKind::Ping,
                    ..
                } => {
                    send_status = send_encrypted_frame(
                        ctx.ws,
                        &route_target,
                        RemoteFrameKind::Pong,
                        0,
                        0,
                        &inner.payload,
                    )
                    .await;
                }
                ValidatedTunnelFrame::StreamControl {
                    kind: RemoteFrameKind::GoAway,
                    ..
                } => {
                    disconnect_active_session(ctx.state, &handle, &session);
                    return SendStatus::Sent;
                }
                ValidatedTunnelFrame::WsOpen {
                    stream_id,
                    path,
                    query,
                    sanitized_headers,
                    from_seq,
                } => {
                    spawn_ws_stream(
                        ctx,
                        route_id,
                        &session,
                        ValidatedTunnelFrame::WsOpen {
                            stream_id,
                            path,
                            query,
                            sanitized_headers,
                            from_seq,
                        },
                        &mut active_ws,
                    );
                }
                ValidatedTunnelFrame::SseOpen {
                    stream_id,
                    path,
                    query,
                    sanitized_headers,
                    cursor,
                } => {
                    spawn_sse_stream(
                        ctx,
                        SseStreamRequest {
                            route_id,
                            stream_id,
                            session: &session,
                            path,
                            query,
                            headers: sanitized_headers,
                            cursor,
                        },
                        &mut active_sse,
                    );
                }
                ValidatedTunnelFrame::DataWrite { .. }
                | ValidatedTunnelFrame::StreamControl { .. } => {}
            }

            ctx.routes.insert(
                route_id,
                RouteEntry {
                    requires_activation: false,
                    stage: RouteStage::Authenticated {
                        handle,
                        session,
                        cancellation,
                        pending_http,
                        active_http,
                        active_ws,
                        active_sse,
                    },
                },
            );
            send_status
        }
    }
}

struct HttpDispatchRequest<'a> {
    route_id: RouteId,
    stream_id: u32,
    session: &'a VerifiedRemoteSession,
    handle: &'a RemoteChannelHandle,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
}

struct StreamHttpTaskParams {
    state: Arc<ServerState>,
    session: VerifiedRemoteSession,
    route_id: RouteId,
    connection_id: String,
    stream_id: u32,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
    dispatch_timeout: Duration,
    cancel_rx: oneshot::Receiver<()>,
    reply_tx: mpsc::Sender<OutgoingRelayFrame>,
    abort_tx: mpsc::UnboundedSender<StreamAbortNotice>,
}

async fn send_reply_with_cancel(
    reply_tx: &mpsc::Sender<OutgoingRelayFrame>,
    abort_tx: &mpsc::UnboundedSender<StreamAbortNotice>,
    cancel_rx: &mut oneshot::Receiver<()>,
    timeout: Duration,
    frame: OutgoingRelayFrame,
) -> bool {
    let abort = StreamAbortNotice {
        route_id: frame.route_id,
        connection_id: frame.connection_id.clone(),
        stream_id: frame.stream_id,
        stream_kind: frame.stream_kind,
    };
    tokio::select! {
        biased;
        _ = &mut *cancel_rx => false,
        res = tokio::time::timeout(timeout, reply_tx.send(frame)) => match res {
            Ok(Ok(())) => true,
            Ok(Err(_)) => false,
            Err(_) => {
                let _ = abort_tx.send(abort);
                false
            }
        },
    }
}

async fn spawn_http_dispatch(
    ctx: &mut RouteLoopContext<'_>,
    req: HttpDispatchRequest<'_>,
    active_http: &mut BTreeMap<u32, oneshot::Sender<()>>,
) -> SendStatus {
    let HttpDispatchRequest {
        route_id,
        stream_id,
        session,
        handle,
        method,
        uri,
        headers,
        body,
    } = req;
    let Ok(permit) = Arc::clone(ctx.dispatch_sem).try_acquire_owned() else {
        close_tunnel_stream(ctx.state, session.connection_id(), stream_id);
        let target = EncryptedRouteTarget {
            state: ctx.state,
            route_id,
            handle,
            session,
            max_payload: ctx.max_payload,
        };
        return send_encrypted_error(
            ctx.ws,
            &target,
            stream_id,
            "dispatch_overloaded",
            "too many concurrent tunnel requests".to_owned(),
        )
        .await;
    };

    let state = Arc::clone(ctx.state);
    let session_owned = session.clone();
    let connection_id = session.connection_id().to_owned();
    let reply_tx = ctx.reply_tx.clone();
    let abort_tx = ctx.abort_tx.clone();
    let dispatch_timeout = ctx.creds.dispatch_timeout;
    let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
    active_http.insert(stream_id, cancel_tx);

    ctx.stream_tasks.spawn(async move {
        let _permit = permit;
        stream_http_dispatch(StreamHttpTaskParams {
            state,
            session: session_owned,
            route_id,
            connection_id,
            stream_id,
            method,
            uri,
            headers,
            body,
            dispatch_timeout,
            cancel_rx,
            reply_tx,
            abort_tx,
        })
        .await;
    });
    SendStatus::Sent
}

async fn stream_http_dispatch(params: StreamHttpTaskParams) {
    let StreamHttpTaskParams {
        state,
        session,
        route_id,
        connection_id,
        stream_id,
        method,
        uri,
        headers,
        body,
        dispatch_timeout,
        mut cancel_rx,
        reply_tx,
        abort_tx,
    } = params;
    let dispatch_res = tokio::select! {
        biased;
        _ = &mut cancel_rx => return,
        res = tokio::time::timeout(
            dispatch_timeout,
            dispatch_encrypted_remote_http_request(state, session, method, uri, headers, body),
        ) => res,
    };
    let resp = match dispatch_res {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => {
            let _ = send_reply_with_cancel(
                &reply_tx,
                &abort_tx,
                &mut cancel_rx,
                STREAM_SEND_IDLE_TIMEOUT,
                OutgoingRelayFrame {
                    route_id,
                    connection_id,
                    stream_id,
                    stream_kind: OutgoingStreamKind::Http,
                    close_stream: true,
                    payload: OutgoingPayload::Error {
                        code: "internal_error",
                        message: "remote dispatch failed".to_owned(),
                    },
                },
            )
            .await;
            return;
        }
        Err(_) => {
            let _ = send_reply_with_cancel(
                &reply_tx,
                &abort_tx,
                &mut cancel_rx,
                STREAM_SEND_IDLE_TIMEOUT,
                OutgoingRelayFrame {
                    route_id,
                    connection_id,
                    stream_id,
                    stream_kind: OutgoingStreamKind::Http,
                    close_stream: true,
                    payload: OutgoingPayload::Error {
                        code: "request_timeout",
                        message: "remote request timed out".to_owned(),
                    },
                },
            )
            .await;
            return;
        }
    };
    if is_event_stream_content_type(resp.headers()) {
        let _ = send_reply_with_cancel(
            &reply_tx,
            &abort_tx,
            &mut cancel_rx,
            STREAM_SEND_IDLE_TIMEOUT,
            OutgoingRelayFrame {
                route_id,
                connection_id,
                stream_id,
                stream_kind: OutgoingStreamKind::Http,
                close_stream: true,
                payload: OutgoingPayload::Error {
                    code: "streaming_not_supported_over_http",
                    message: "streaming response is not supported via HttpOpen".to_owned(),
                },
            },
        )
        .await;
        return;
    }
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
    if !send_reply_with_cancel(
        &reply_tx,
        &abort_tx,
        &mut cancel_rx,
        STREAM_SEND_IDLE_TIMEOUT,
        OutgoingRelayFrame {
            route_id,
            connection_id: connection_id.clone(),
            stream_id,
            stream_kind: OutgoingStreamKind::Http,
            close_stream: false,
            payload: OutgoingPayload::HttpResponseMeta {
                status,
                headers: resp_headers,
            },
        },
    )
    .await
    {
        return;
    }
    let mut resp_body = resp.into_body();
    let mut total_bytes = 0usize;
    loop {
        let next_frame = tokio::select! {
            biased;
            _ = &mut cancel_rx => return,
            res = tokio::time::timeout(dispatch_timeout, resp_body.frame()) => res,
        };
        let frame_res = match next_frame {
            Ok(Some(res)) => res,
            Ok(None) => break,
            Err(_) => {
                let _ = send_reply_with_cancel(
                    &reply_tx,
                    &abort_tx,
                    &mut cancel_rx,
                    STREAM_SEND_IDLE_TIMEOUT,
                    OutgoingRelayFrame {
                        route_id,
                        connection_id,
                        stream_id,
                        stream_kind: OutgoingStreamKind::Http,
                        close_stream: true,
                        payload: OutgoingPayload::Error {
                            code: "request_timeout",
                            message: "remote request timed out".to_owned(),
                        },
                    },
                )
                .await;
                return;
            }
        };
        let Ok(frame) = frame_res else {
            let _ = send_reply_with_cancel(
                &reply_tx,
                &abort_tx,
                &mut cancel_rx,
                STREAM_SEND_IDLE_TIMEOUT,
                OutgoingRelayFrame {
                    route_id,
                    connection_id,
                    stream_id,
                    stream_kind: OutgoingStreamKind::Http,
                    close_stream: true,
                    payload: OutgoingPayload::Error {
                        code: "response_read_failed",
                        message: "response_read_failed".to_owned(),
                    },
                },
            )
            .await;
            return;
        };
        if let Ok(mut data) = frame.into_data() {
            if total_bytes.saturating_add(data.len()) > MAX_STREAMED_HTTP_RESPONSE_BYTES {
                let _ = send_reply_with_cancel(
                    &reply_tx,
                    &abort_tx,
                    &mut cancel_rx,
                    STREAM_SEND_IDLE_TIMEOUT,
                    OutgoingRelayFrame {
                        route_id,
                        connection_id,
                        stream_id,
                        stream_kind: OutgoingStreamKind::Http,
                        close_stream: true,
                        payload: OutgoingPayload::Error {
                            code: "response_too_large",
                            message: "response_too_large".to_owned(),
                        },
                    },
                )
                .await;
                return;
            }
            total_bytes = total_bytes.saturating_add(data.len());
            while !data.is_empty() {
                let take = data.len().min(REMOTE_INNER_CHUNK_MAX_BYTES);
                let piece = data.split_to(take);
                if !send_reply_with_cancel(
                    &reply_tx,
                    &abort_tx,
                    &mut cancel_rx,
                    STREAM_SEND_IDLE_TIMEOUT,
                    OutgoingRelayFrame {
                        route_id,
                        connection_id: connection_id.clone(),
                        stream_id,
                        stream_kind: OutgoingStreamKind::Http,
                        close_stream: false,
                        payload: OutgoingPayload::HttpResponseChunk(piece),
                    },
                )
                .await
                {
                    return;
                }
            }
        }
    }
    let _ = send_reply_with_cancel(
        &reply_tx,
        &abort_tx,
        &mut cancel_rx,
        STREAM_SEND_IDLE_TIMEOUT,
        OutgoingRelayFrame {
            route_id,
            connection_id,
            stream_id,
            stream_kind: OutgoingStreamKind::Http,
            close_stream: true,
            payload: OutgoingPayload::StreamEnd,
        },
    )
    .await;
}

fn spawn_ws_stream(
    ctx: &mut RouteLoopContext<'_>,
    route_id: RouteId,
    session: &VerifiedRemoteSession,
    frame: ValidatedTunnelFrame,
    active_ws: &mut BTreeMap<u32, ActiveWsStream>,
) {
    let ValidatedTunnelFrame::WsOpen { stream_id, .. } = &frame else {
        return;
    };
    let stream_id = *stream_id;
    let state = Arc::clone(ctx.state);
    let session_owned = session.clone();
    let connection_id = session.connection_id().to_owned();
    let reply_tx = ctx.reply_tx.clone();
    let (in_tx, mut in_rx) = mpsc::channel::<WsInboundCommand>(WS_INBOUND_QUEUE_DEPTH);
    active_ws.insert(
        stream_id,
        ActiveWsStream {
            tx: in_tx,
            fragment_kind: None,
            fragment_buf: Vec::new(),
        },
    );

    ctx.stream_tasks.spawn(async move {
        let mut ws_session =
            match dispatch_encrypted_remote_ws_open(state, session_owned, frame).await {
                Ok(s) => s,
                Err(err) => {
                    let _ = reply_tx
                        .send(OutgoingRelayFrame {
                            route_id,
                            connection_id,
                            stream_id,
                            stream_kind: OutgoingStreamKind::Ws,
                            close_stream: true,
                            payload: OutgoingPayload::Error {
                                code: err.error_code(),
                                message: err.message(),
                            },
                        })
                        .await;
                    return;
                }
            };
        if reply_tx
            .send(OutgoingRelayFrame {
                route_id,
                connection_id: connection_id.clone(),
                stream_id,
                stream_kind: OutgoingStreamKind::Ws,
                close_stream: false,
                payload: OutgoingPayload::WsAccept,
            })
            .await
            .is_err()
        {
            ws_session.close().await;
            return;
        }
        let close_code = loop {
            tokio::select! {
                inbound = in_rx.recv() => {
                    match inbound {
                        Some(WsInboundCommand::Text(text)) => {
                            if ws_session.send_text(text).await.is_err() {
                                break ws_session.close_code();
                            }
                        }
                        Some(WsInboundCommand::Binary(bytes)) => {
                            if ws_session.send_binary(bytes).await.is_err() {
                                break ws_session.close_code();
                            }
                        }
                        Some(WsInboundCommand::Close) | None => {
                            ws_session.close().await;
                            return;
                        }
                    }
                }
                ev = ws_session.next_event() => {
                    match ev {
                        Some(EncryptedRemoteWsEvent::Text(text)) => {
                            let mut bytes = Bytes::from(text);
                            if bytes.is_empty() {
                                if reply_tx
                                    .send(OutgoingRelayFrame {
                                        route_id,
                                        connection_id: connection_id.clone(),
                                        stream_id,
                                        stream_kind: OutgoingStreamKind::Ws,
                                        close_stream: false,
                                        payload: OutgoingPayload::WsText {
                                            flags: 0,
                                            data: Bytes::new(),
                                        },
                                    })
                                    .await
                                    .is_err()
                                {
                                    ws_session.close().await;
                                    return;
                                }
                            } else {
                                while !bytes.is_empty() {
                                    let take = bytes.len().min(REMOTE_INNER_CHUNK_MAX_BYTES);
                                    let piece = bytes.split_to(take);
                                    let flags = u16::from(!bytes.is_empty());
                                    if reply_tx
                                        .send(OutgoingRelayFrame {
                                            route_id,
                                            connection_id: connection_id.clone(),
                                            stream_id,
                                            stream_kind: OutgoingStreamKind::Ws,
                                            close_stream: false,
                                            payload: OutgoingPayload::WsText { flags, data: piece },
                                        })
                                        .await
                                        .is_err()
                                    {
                                        ws_session.close().await;
                                        return;
                                    }
                                }
                            }
                        }
                        Some(EncryptedRemoteWsEvent::Binary(bin)) => {
                            let mut bytes = Bytes::from(bin);
                            if bytes.is_empty() {
                                if reply_tx
                                    .send(OutgoingRelayFrame {
                                        route_id,
                                        connection_id: connection_id.clone(),
                                        stream_id,
                                        stream_kind: OutgoingStreamKind::Ws,
                                        close_stream: false,
                                        payload: OutgoingPayload::WsBinary {
                                            flags: 0,
                                            data: Bytes::new(),
                                        },
                                    })
                                    .await
                                    .is_err()
                                {
                                    ws_session.close().await;
                                    return;
                                }
                            } else {
                                while !bytes.is_empty() {
                                    let take = bytes.len().min(REMOTE_INNER_CHUNK_MAX_BYTES);
                                    let piece = bytes.split_to(take);
                                    let flags = u16::from(!bytes.is_empty());
                                    if reply_tx
                                        .send(OutgoingRelayFrame {
                                            route_id,
                                            connection_id: connection_id.clone(),
                                            stream_id,
                                            stream_kind: OutgoingStreamKind::Ws,
                                            close_stream: false,
                                            payload: OutgoingPayload::WsBinary {
                                                flags,
                                                data: piece,
                                            },
                                        })
                                        .await
                                        .is_err()
                                    {
                                        ws_session.close().await;
                                        return;
                                    }
                                }
                            }
                        }
                        Some(EncryptedRemoteWsEvent::Closed(code)) => break code,
                        None => break ws_session.close_code(),
                    }
                }
            }
        };
        ws_session.close().await;
        let _ = reply_tx
            .send(OutgoingRelayFrame {
                route_id,
                connection_id,
                stream_id,
                stream_kind: OutgoingStreamKind::Ws,
                close_stream: true,
                payload: OutgoingPayload::WsClose { code: close_code },
            })
            .await;
    });
}

struct SseStreamRequest<'a> {
    route_id: RouteId,
    stream_id: u32,
    session: &'a VerifiedRemoteSession,
    path: String,
    query: Option<String>,
    headers: HeaderMap,
    cursor: SseResumeCursor,
}

fn spawn_sse_stream(
    ctx: &mut RouteLoopContext<'_>,
    req: SseStreamRequest<'_>,
    active_sse: &mut BTreeMap<u32, oneshot::Sender<()>>,
) {
    let SseStreamRequest {
        route_id,
        stream_id,
        session,
        path,
        query,
        mut headers,
        cursor,
    } = req;
    let state = Arc::clone(ctx.state);
    let session_owned = session.clone();
    let connection_id = session.connection_id().to_owned();
    let reply_tx = ctx.reply_tx.clone();
    let abort_tx = ctx.abort_tx.clone();
    let (cancel_tx, mut cancel_rx) = oneshot::channel::<()>();
    active_sse.insert(stream_id, cancel_tx);

    ctx.stream_tasks.spawn(async move {
        let target = match &query {
            Some(q) => format!("{path}?{q}"),
            None => path,
        };
        let Ok(uri) = target.parse::<Uri>() else {
            let _ = reply_tx
                .send(OutgoingRelayFrame {
                    route_id,
                    connection_id,
                    stream_id,
                    stream_kind: OutgoingStreamKind::Sse,
                    close_stream: true,
                    payload: OutgoingPayload::Error {
                        code: "forbidden_remote_target",
                        message: "invalid sse uri".to_owned(),
                    },
                })
                .await;
            return;
        };
        if !headers.contains_key("last-event-id")
            && let Some(cursor_val) = cursor.to_last_event_id()
            && let Ok(val) = HeaderValue::from_str(&cursor_val)
        {
            headers.insert(HeaderName::from_static("last-event-id"), val);
        }
        let sub_res = {
            match state.encrypted_remote_hub.lock() {
                Ok(mut hub) => hub.register_session_subscription(
                    &session_owned,
                    ChannelKind::Sse,
                    format!("sse-{connection_id}-{stream_id}"),
                    unix_now_ms(),
                ),
                Err(_) => Err(RemoteIngressError::SessionClosed),
            }
        };
        let subscription = match sub_res {
            Ok(sub) => sub,
            Err(err) => {
                let _ = reply_tx
                    .send(OutgoingRelayFrame {
                        route_id,
                        connection_id,
                        stream_id,
                        stream_kind: OutgoingStreamKind::Sse,
                        close_stream: true,
                        payload: OutgoingPayload::Error {
                            code: err.error_code(),
                            message: err.message(),
                        },
                    })
                    .await;
                return;
            }
        };
        if !subscription.is_active() {
            let _ = reply_tx
                .send(OutgoingRelayFrame {
                    route_id,
                    connection_id,
                    stream_id,
                    stream_kind: OutgoingStreamKind::Sse,
                    close_stream: true,
                    payload: OutgoingPayload::Error {
                        code: "session_closed",
                        message: "session closed".to_owned(),
                    },
                })
                .await;
            return;
        }
        let resp = match dispatch_encrypted_remote_http_request(
            state,
            session_owned,
            Method::GET,
            uri,
            headers,
            Bytes::new(),
        )
        .await
        {
            Ok(r) => r,
            Err(_) => {
                let _ = reply_tx
                    .send(OutgoingRelayFrame {
                        route_id,
                        connection_id,
                        stream_id,
                        stream_kind: OutgoingStreamKind::Sse,
                        close_stream: true,
                        payload: OutgoingPayload::Error {
                            code: "internal_error",
                            message: "sse dispatch failed".to_owned(),
                        },
                    })
                    .await;
                return;
            }
        };
        if !resp.status().is_success() || !is_event_stream_content_type(resp.headers()) {
            let _ = reply_tx
                .send(OutgoingRelayFrame {
                    route_id,
                    connection_id,
                    stream_id,
                    stream_kind: OutgoingStreamKind::Sse,
                    close_stream: true,
                    payload: OutgoingPayload::Error {
                        code: "sse_open_rejected",
                        message: format!("unexpected sse status {}", resp.status().as_u16()),
                    },
                })
                .await;
            return;
        }
        let mut resp_body = resp.into_body();
        let mut sub = subscription;
        loop {
            let next_frame = tokio::select! {
                biased;
                _ = &mut cancel_rx => return,
                () = async {
                    if sub.is_active() {
                        let _ = sub.wait_revoked().await;
                    }
                } => {
                    let _ = reply_tx
                        .send(OutgoingRelayFrame {
                            route_id,
                            connection_id,
                            stream_id,
                            stream_kind: OutgoingStreamKind::Sse,
                            close_stream: true,
                            payload: OutgoingPayload::StreamEnd,
                        })
                        .await;
                    return;
                }
                frame = resp_body.frame() => frame,
            };
            let Some(frame_res) = next_frame else {
                break;
            };
            let Ok(frame) = frame_res else {
                let _ = reply_tx
                    .send(OutgoingRelayFrame {
                        route_id,
                        connection_id,
                        stream_id,
                        stream_kind: OutgoingStreamKind::Sse,
                        close_stream: true,
                        payload: OutgoingPayload::Error {
                            code: "sse_read_failed",
                            message: "sse stream read failed".to_owned(),
                        },
                    })
                    .await;
                return;
            };
            if let Ok(mut data) = frame.into_data() {
                while !data.is_empty() {
                    let take = data.len().min(REMOTE_INNER_CHUNK_MAX_BYTES);
                    let piece = data.split_to(take);
                    if !send_reply_with_cancel(
                        &reply_tx,
                        &abort_tx,
                        &mut cancel_rx,
                        STREAM_SEND_IDLE_TIMEOUT,
                        OutgoingRelayFrame {
                            route_id,
                            connection_id: connection_id.clone(),
                            stream_id,
                            stream_kind: OutgoingStreamKind::Sse,
                            close_stream: false,
                            payload: OutgoingPayload::SseData(piece),
                        },
                    )
                    .await
                    {
                        return;
                    }
                }
            }
        }
        let _ = reply_tx
            .send(OutgoingRelayFrame {
                route_id,
                connection_id,
                stream_id,
                stream_kind: OutgoingStreamKind::Sse,
                close_stream: true,
                payload: OutgoingPayload::StreamEnd,
            })
            .await;
    });
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::net::SocketAddr;
    use std::process::Command;

    use af_protocol::{
        ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_P256_PUBKEY_LEN, REMOTE_P256_SIG_LEN,
        REMOTE_X25519_KEY_LEN, RedactedArray, RedactedBytes, RemoteAuthPayload, RemoteInnerFrame,
    };
    use af_remote_relay::{
        ClientTicket, RelayConfig, RelayServer, SecretBytes, client_ticket_message,
    };
    use rustls_pki_types::{CertificateDer, PrivateKeyDer, pem::PemObject};
    use tokio::net::TcpListener;
    use tokio_rustls::TlsAcceptor;

    use super::*;
    use crate::config::Config;
    use crate::encrypted_remote_ingress::{
        HostPin, IdentityKeypair, NoiseInitiator, REMOTE_SCOPE_MOBILE_READONLY,
        RemoteIdentityPublicKey, RemoteSecureTransport,
        remote_auth_signing_transcript as auth_signing_transcript,
    };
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

    fn generate_ca_and_leaf_cert(
        dir: &Path,
        san: &str,
    ) -> (
        CertificateDer<'static>,
        Vec<CertificateDer<'static>>,
        PrivateKeyDer<'static>,
    ) {
        let ca_key = dir.join("ca.key.pem");
        let ca_cert = dir.join("ca.cert.pem");
        let leaf_key = dir.join("leaf.key.pem");
        let leaf_csr = dir.join("leaf.csr.pem");
        let leaf_ext = dir.join("leaf.ext");
        let leaf_cert = dir.join("leaf.cert.pem");

        let s1 = Command::new("openssl")
            .args([
                "req",
                "-x509",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-nodes",
                "-days",
                "1",
                "-subj",
                "/CN=Nara Test Root CA",
                "-addext",
                "basicConstraints=critical,CA:TRUE",
                "-addext",
                "keyUsage=critical,keyCertSign,cRLSign",
                "-keyout",
                ca_key.to_str().unwrap(),
                "-out",
                ca_cert.to_str().unwrap(),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("generate test CA");
        assert!(s1.success(), "openssl CA failed");

        let s2 = Command::new("openssl")
            .args([
                "req",
                "-newkey",
                "ec",
                "-pkeyopt",
                "ec_paramgen_curve:prime256v1",
                "-nodes",
                "-subj",
                "/CN=localhost",
                "-keyout",
                leaf_key.to_str().unwrap(),
                "-out",
                leaf_csr.to_str().unwrap(),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("generate leaf CSR");
        assert!(s2.success(), "openssl CSR failed");

        fs::write(
            &leaf_ext,
            format!(
                "basicConstraints=critical,CA:FALSE\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=serverAuth\nsubjectAltName={san}\n"
            ),
        )
        .expect("write leaf ext");

        let s3 = Command::new("openssl")
            .args([
                "x509",
                "-req",
                "-in",
                leaf_csr.to_str().unwrap(),
                "-CA",
                ca_cert.to_str().unwrap(),
                "-CAkey",
                ca_key.to_str().unwrap(),
                "-CAcreateserial",
                "-days",
                "1",
                "-extfile",
                leaf_ext.to_str().unwrap(),
                "-out",
                leaf_cert.to_str().unwrap(),
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .expect("sign leaf cert");
        assert!(s3.success(), "openssl sign failed");

        let ca_der = CertificateDer::from_pem_file(&ca_cert).expect("read ca cert");
        let leaf_certs: Vec<CertificateDer<'static>> = CertificateDer::pem_file_iter(&leaf_cert)
            .expect("read leaf cert")
            .map(|r| r.expect("parse leaf cert"))
            .collect();
        let key = PrivateKeyDer::from_pem_file(&leaf_key).expect("read leaf key");
        (ca_der, leaf_certs, key)
    }

    enum ServerRelayIo {
        Plain(TcpStream),
        Tls(Box<tokio_rustls::server::TlsStream<TcpStream>>),
    }

    impl AsyncRead for ServerRelayIo {
        fn poll_read(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            match self.get_mut() {
                Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
                Self::Tls(stream) => Pin::new(stream.as_mut()).poll_read(cx, buf),
            }
        }
    }

    impl AsyncWrite for ServerRelayIo {
        fn poll_write(
            self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            match self.get_mut() {
                Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
                Self::Tls(stream) => Pin::new(stream.as_mut()).poll_write(cx, buf),
            }
        }

        fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            match self.get_mut() {
                Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
                Self::Tls(stream) => Pin::new(stream.as_mut()).poll_flush(cx),
            }
        }

        fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            match self.get_mut() {
                Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
                Self::Tls(stream) => Pin::new(stream.as_mut()).poll_shutdown(cx),
            }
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
        spawn_mock_relay_with_mode(bind_addr, accept_host, false, None, expected_host_id).await
    }

    async fn spawn_mock_relay_with_mode(
        bind_addr: SocketAddr,
        accept_host: bool,
        reject_first_slot_occupied: bool,
        tls_acceptor: Option<TlsAcceptor>,
        expected_host_id: String,
    ) -> MockRelayHandle {
        let listener = TcpListener::bind(bind_addr).await.expect("bind mock relay");
        let addr = listener.local_addr().expect("local addr");
        let (to_host_tx, mut to_host_rx) = mpsc::unbounded_channel::<Vec<u8>>();
        let (from_host_tx, from_host_rx) = mpsc::unbounded_channel::<(u8, RouteId, Vec<u8>)>();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        let task = tokio::spawn(async move {
            let mut slot_rejected_once = false;
            loop {
                let accepted = tokio::select! {
                    res = listener.accept() => res,
                    _ = stop_rx.changed() => return,
                };
                let Ok((stream, _)) = accepted else {
                    return;
                };
                let io = if let Some(ref acceptor) = tls_acceptor {
                    let Ok(tls) = acceptor.accept(stream).await else {
                        continue;
                    };
                    ServerRelayIo::Tls(Box::new(tls))
                } else {
                    ServerRelayIo::Plain(stream)
                };
                let mut ws = match tokio_tungstenite::accept_hdr_async(
                    io,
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
                {
                    Ok(ws) => ws,
                    Err(_) => continue,
                };

                let challenge = serde_json::json!({
                    "protocol": REMOTE_PROTOCOL_NAME,
                    "role": "host",
                    "nonce": "aabbccddeeff00112233445566778899",
                    "expiresAtUnixSecs": unix_now_secs() + 30,
                    "maxFrameBytes": REMOTE_OUTER_FRAME_MAX_BYTES,
                });
                if ws
                    .send(Message::Text(challenge.to_string().into()))
                    .await
                    .is_err()
                {
                    continue;
                }

                let Some(Ok(Message::Text(hello_raw))) = ws.next().await else {
                    continue;
                };
                let hello: serde_json::Value =
                    serde_json::from_str(&hello_raw).expect("hello json");
                assert_eq!(hello["hostId"].as_str(), Some(expected_host_id.as_str()));
                assert!(!hello["signature"].as_str().unwrap_or("").is_empty());

                if reject_first_slot_occupied && !slot_rejected_once {
                    slot_rejected_once = true;
                    let err = serde_json::json!({ "error": "host_slot_occupied" });
                    let _ = ws.send(Message::Text(err.to_string().into())).await;
                    let _ = ws
                        .send(Message::Close(Some(
                            tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Policy,
                                reason: "host_slot_occupied".into(),
                            },
                        )))
                        .await;
                    continue;
                }
                if reject_first_slot_occupied && slot_rejected_once {
                    assert_eq!(hello["replaceExisting"].as_bool(), Some(true));
                }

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
                if ws.send(Message::Text(ok.to_string().into())).await.is_err() {
                    continue;
                }

                loop {
                    tokio::select! {
                        _ = stop_rx.changed() => {
                            let _ = ws.send(Message::Close(Some(
                                tokio_tungstenite::tungstenite::protocol::CloseFrame {
                                    code: tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode::Away,
                                    reason: "relay_draining".into(),
                                },
                            ))).await;
                            return;
                        }
                        outgoing = to_host_rx.recv() => {
                            let Some(bytes) = outgoing else { return; };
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

        cfg.region = None;
        assert!(matches!(
            cfg.validate(HostMode::Normal, false),
            Err(RemoteRelayConfigError::NonKoreaRegion)
        ));
        cfg.region = Some(SEOUL_REGION.to_owned());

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
    async fn wss_tls_verifies_certificates_and_rejects_untrusted_or_wrong_host() {
        let dir = make_temp_dir("wss-tls");
        let (ca_cert, certs, key) = generate_ca_and_leaf_cert(&dir, "IP:127.0.0.1");
        let server_cfg = rustls::ServerConfig::builder_with_provider(default_tls_crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(server_cfg));
        let relay = spawn_mock_relay_with_mode(
            "127.0.0.1:0".parse().unwrap(),
            true,
            false,
            Some(acceptor),
            "host-seoul-test".to_owned(),
        )
        .await;
        let addr = relay.addr;

        let state_untrusted = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state"),
        );
        let cfg_untrusted = make_relay_cfg(
            &dir,
            format!("wss://{addr}{RELAY_HOST_WS_PATH}"),
            addr.to_string(),
        );
        state_untrusted.remote_relay_egress.configure_for_test(
            cfg_untrusted,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        state_untrusted.remote_relay_egress.start(&state_untrusted);
        let rejected = wait_for_state(
            &state_untrusted.remote_relay_egress,
            RemoteRelayConnectionState::Rejected,
        )
        .await;
        assert!(!rejected.connected);
        assert_eq!(
            rejected.last_error_code.as_deref(),
            Some("tls_verification_failed")
        );
        state_untrusted.remote_relay_egress.shutdown().await;
        state_untrusted.release_lock();

        let dir_ok = make_temp_dir("wss-tls-ok");
        let mut custom_roots = RootCertStore::empty();
        custom_roots.add(ca_cert).unwrap();
        let state_ok = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir_ok, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state ok"),
        );
        let cfg_ok = make_relay_cfg(
            &dir_ok,
            format!("wss://{addr}{RELAY_HOST_WS_PATH}"),
            addr.to_string(),
        );
        state_ok.remote_relay_egress.configure_for_test_with_tls(
            cfg_ok,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
            Some(Arc::new(custom_roots)),
            HTTP_DISPATCH_TIMEOUT,
        );
        state_ok.remote_relay_egress.start(&state_ok);
        let connected = wait_for_state(
            &state_ok.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        assert!(connected.connected);
        state_ok.remote_relay_egress.shutdown().await;
        state_ok.release_lock();

        let dir_bad_host = make_temp_dir("wss-tls-san");
        let (bad_ca_cert, bad_certs, bad_key) =
            generate_ca_and_leaf_cert(&dir_bad_host, "DNS:wrong.example");
        let bad_server_cfg =
            rustls::ServerConfig::builder_with_provider(default_tls_crypto_provider())
                .with_safe_default_protocol_versions()
                .unwrap()
                .with_no_client_auth()
                .with_single_cert(bad_certs, bad_key)
                .unwrap();
        let bad_relay = spawn_mock_relay_with_mode(
            "127.0.0.1:0".parse().unwrap(),
            true,
            false,
            Some(TlsAcceptor::from(Arc::new(bad_server_cfg))),
            "host-seoul-test".to_owned(),
        )
        .await;
        let mut bad_roots = RootCertStore::empty();
        bad_roots.add(bad_ca_cert).unwrap();
        let state_san = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir_bad_host, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state san"),
        );
        let cfg_san = make_relay_cfg(
            &dir_bad_host,
            format!("wss://{}{RELAY_HOST_WS_PATH}", bad_relay.addr),
            bad_relay.addr.to_string(),
        );
        state_san.remote_relay_egress.configure_for_test_with_tls(
            cfg_san,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
            Some(Arc::new(bad_roots)),
            HTTP_DISPATCH_TIMEOUT,
        );
        state_san.remote_relay_egress.start(&state_san);
        let san_rejected = wait_for_state(
            &state_san.remote_relay_egress,
            RemoteRelayConnectionState::Rejected,
        )
        .await;
        assert_eq!(
            san_rejected.last_error_code.as_deref(),
            Some("tls_verification_failed")
        );

        state_san.remote_relay_egress.shutdown().await;
        bad_relay.stop().await;
        relay.stop().await;
        state_san.release_lock();
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&dir_ok);
        let _ = fs::remove_dir_all(&dir_bad_host);
    }

    #[tokio::test]
    async fn restricted_host_modes_and_hydration_mismatch_fail_closed() {
        let dir_hold = make_temp_dir("boot-hold");
        let hold_state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir_hold, HostMode::BootHold),
                "127.0.0.1:0".parse().unwrap(),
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

        let dir_mismatch = make_temp_dir("hub-mismatch");
        let mismatch_state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir_mismatch, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("mismatch state"),
        );
        {
            let mut hub = mismatch_state.encrypted_remote_hub.lock().unwrap();
            let tk = RemoteResumptionTicketKey::generate().unwrap();
            let issuer =
                RemoteResumptionTicketIssuer::new("other-host".to_owned(), tk, 60).unwrap();
            let reg = af_remote_secure_stub_registry("other-host", 2);
            *hub = EncryptedRemoteSessionHub::new(
                EncryptedRemoteConfig::opt_in_enabled("other-host", 2),
                reg,
                issuer,
            );
        }
        let cfg_mismatch = make_relay_cfg(
            &dir_mismatch,
            "ws://127.0.0.1:4430/v1/relay/host".to_owned(),
            "127.0.0.1:4430".to_owned(),
        );
        mismatch_state.remote_relay_egress.configure_for_test(
            cfg_mismatch,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        mismatch_state.remote_relay_egress.start(&mismatch_state);
        let mm_snap = mismatch_state.remote_relay_egress.status();
        assert_eq!(mm_snap.state, RemoteRelayConnectionState::Rejected);
        assert_eq!(
            mm_snap.last_error_code.as_deref(),
            Some("host_identity_mismatch")
        );
        mismatch_state.remote_relay_egress.shutdown().await;
        mismatch_state.release_lock();

        let dir_hydrate = make_temp_dir("hub-hydrate-fail");
        let hydrate_state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir_hydrate, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("hydrate state"),
        );
        hydrate_state
            .db
            .as_deref()
            .expect("db")
            .ensure_remote_host_identity("host-seoul-test", 2, None, None, unix_now_ms())
            .expect("seed epoch 2");
        let cfg_hydrate = make_relay_cfg(
            &dir_hydrate,
            "ws://127.0.0.1:4430/v1/relay/host".to_owned(),
            "127.0.0.1:4430".to_owned(),
        );
        hydrate_state.remote_relay_egress.configure_for_test(
            cfg_hydrate,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        hydrate_state.remote_relay_egress.start(&hydrate_state);
        let hydrate_snap = hydrate_state.remote_relay_egress.status();
        assert_eq!(hydrate_snap.state, RemoteRelayConnectionState::Rejected);
        assert_eq!(
            hydrate_snap.last_error_code.as_deref(),
            Some("durable_store_hydration_failed")
        );
        assert!(
            !hydrate_state
                .encrypted_remote_hub
                .lock()
                .unwrap()
                .is_enabled()
        );
        hydrate_state.remote_relay_egress.shutdown().await;
        hydrate_state.release_lock();

        let _ = fs::remove_dir_all(&dir_hold);
        let _ = fs::remove_dir_all(&dir_mismatch);
        let _ = fs::remove_dir_all(&dir_hydrate);
    }

    fn af_remote_secure_stub_registry(
        host_id: &str,
        host_key_epoch: u64,
    ) -> crate::encrypted_remote_ingress::RemoteDeviceApprovalRegistry {
        let hub = EncryptedRemoteSessionHub::disabled(host_id, host_key_epoch).unwrap();
        hub.registry().clone()
    }

    #[tokio::test]
    async fn isolated_relay_enforces_auth_read_limits_streams_restart_and_revocation() {
        let dir = make_temp_dir("lifecycle");
        let mut relay = spawn_mock_relay_with_mode(
            "127.0.0.1:0".parse().unwrap(),
            true,
            true,
            None,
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
        assert!(connected_snap.reconnect_count >= 1);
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

        for stream_id in 1..=300u32 {
            let health_frame = send_http_and_read_frame(
                &mut relay,
                &mut client,
                route_id,
                stream_id,
                br#"{"method":"GET","target":"/api/health","headers":[]}"#,
            )
            .await;
            assert_eq!(
                health_frame.header.kind,
                RemoteFrameKind::HttpResponse,
                "failed on stream_id {stream_id}"
            );
            let meta: TunnelHttpResponseMeta =
                serde_json::from_slice(&health_frame.payload).unwrap();
            assert_eq!(meta.status, 200);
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
        }

        let sse_err = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            301,
            br#"{"method":"GET","target":"/api/ag-ui/bots/b1/stream","headers":[]}"#,
        )
        .await;
        assert_eq!(sse_err.header.kind, RemoteFrameKind::Error);
        assert!(
            String::from_utf8_lossy(&sse_err.payload).contains("streaming_not_supported_over_http")
        );

        let write_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            302,
            br#"{"method":"POST","target":"/api/sessions","headers":[]}"#,
        )
        .await;
        assert_eq!(write_frame.header.kind, RemoteFrameKind::Error);

        let secret_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            303,
            br#"{"method":"GET","target":"/api/secrets","headers":[]}"#,
        )
        .await;
        assert_eq!(secret_frame.header.kind, RemoteFrameKind::Error);

        let header_frame = send_http_and_read_frame(
            &mut relay,
            &mut client,
            route_id,
            304,
            br#"{"method":"GET","target":"/api/health","headers":[["authorization","Bearer spoof"]]}"#,
        )
        .await;
        assert_eq!(header_frame.header.kind, RemoteFrameKind::Error);

        let ws_ct = client
            .encrypt_frame(
                RemoteFrameKind::WsOpen,
                0,
                305,
                br#"{"path":"/ws","headers":[]}"#,
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_id,
                    &ws_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, ws_err_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(
            client.decrypt_frame(&ws_err_ct).unwrap().header.kind,
            RemoteFrameKind::Error
        );

        let ping_ct = client
            .encrypt_frame(RemoteFrameKind::Ping, 0, 0, b"hi", unix_now_secs())
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_id,
                    &ping_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, pong_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let pong = client.decrypt_frame(&pong_ct).unwrap();
        assert_eq!(pong.header.kind, RemoteFrameKind::Pong);
        assert_eq!(pong.payload, b"hi");

        let dup_attach = encode_relay_envelope(
            ENVELOPE_CLIENT_ATTACHED,
            route_id,
            br#"{"sessionSlot":"dup","clientConnId":"u2"}"#,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(dup_attach.to_vec()).unwrap();
        let zero_dup_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
        while state.remote_relay_egress.status().active_sessions != 0
            && tokio::time::Instant::now() < zero_dup_deadline
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state.remote_relay_egress.status().active_sessions, 0);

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
        relay2
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_id_2,
                    &revoked_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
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
    async fn real_relay_server_end_to_end_handshake_and_restart() {
        let dir = make_temp_dir("real-relay");
        let signing_key = HostRelaySigningKey::ed25519_seed([0x42u8; 32]);
        let pubkey = signing_key.ed25519_public_key_bytes().unwrap();
        let ticket_secret = [0x77u8; 32];
        let mut allowlist = HashMap::new();
        allowlist.insert("host-seoul-test".to_owned(), pubkey);
        let mut relay_cfg =
            RelayConfig::with_ed25519_allowlist("127.0.0.1:0".parse().unwrap(), allowlist);
        relay_cfg.client_ticket_secret = Some(SecretBytes::new(ticket_secret.to_vec()));
        let relay = RelayServer::start(relay_cfg)
            .await
            .expect("start real relay");
        let relay_addr = relay.local_addr();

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
        let egress_cfg = make_relay_cfg(
            &dir,
            format!("ws://{relay_addr}{RELAY_HOST_WS_PATH}"),
            relay_addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test(
            egress_cfg,
            signing_key,
            Arc::clone(&host_noise),
        );
        state.remote_relay_egress.start(&state);
        seed_device(
            &state,
            "dev-real-1",
            &device_noise,
            &device_identity,
            REMOTE_SCOPE_MOBILE_READONLY,
            vec!["proj-a".to_owned()],
        );
        wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        assert_eq!(relay.metrics().snapshot().active_hosts, 1);

        let mut req = format!("ws://{relay_addr}/v1/relay/client")
            .into_client_request()
            .unwrap();
        req.headers_mut().insert(
            http::header::SEC_WEBSOCKET_PROTOCOL,
            HeaderValue::from_static(REMOTE_PROTOCOL_NAME),
        );
        let (mut client_ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
        let _challenge = client_ws.next().await.unwrap().unwrap();
        let exp = unix_now_secs() + 30;
        let tmsg = client_ticket_message("host-seoul-test", "slot-real", "jti-real-1", exp);
        let mac = encode_hex(
            &HostRelaySigningKey::hmac(ticket_secret.to_vec())
                .unwrap()
                .sign_host_proof(&tmsg)
                .unwrap(),
        );
        let hello = serde_json::json!({
            "hostId": "host-seoul-test",
            "sessionSlot": "slot-real",
            "clientConnId": "conn-real-1",
            "ticket": ClientTicket {
                host_id: "host-seoul-test".to_owned(),
                session_slot: "slot-real".to_owned(),
                jti: "jti-real-1".to_owned(),
                expires_at_unix_secs: exp,
                mac,
            },
        });
        client_ws
            .send(Message::Text(hello.to_string().into()))
            .await
            .unwrap();
        let auth_ok_raw = client_ws
            .next()
            .await
            .unwrap()
            .unwrap()
            .into_text()
            .unwrap();
        let auth_ok: serde_json::Value = serde_json::from_str(&auth_ok_raw).unwrap();
        assert_eq!(auth_ok["status"], "ok");

        let host_pin = HostPin::new(
            "host-seoul-test".to_owned(),
            1,
            RemoteIdentityPublicKey::from_bytes(host_identity.public_key().as_bytes()).unwrap(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut init = NoiseInitiator::new(&device_noise, host_pin).unwrap();
        let msg1 = init.write_msg1().unwrap();
        client_ws.send(Message::Binary(msg1.into())).await.unwrap();
        let reply_bytes = tokio::time::timeout(Duration::from_secs(3), client_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let reply: TunnelHandshakeReply = serde_json::from_slice(&reply_bytes).unwrap();
        let now_ms = unix_now_ms();
        let (mut unauth, hs_hash) = init
            .read_msg2(
                &read_hex_vec(&reply.msg2_hex),
                read_hex_vec(&reply.session_id_hex).try_into().unwrap(),
                1,
                now_ms / 1_000,
                RemoteRekeyPolicy::default(),
            )
            .unwrap();
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-real-1".to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hs_hash),
            connection_id: reply.connection_id,
            session_generation: reply.next_session_generation,
            challenge: RedactedArray(read_hex_vec(&reply.challenge_hex).try_into().unwrap()),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(device_identity.sign(&transcript).unwrap().to_vec());
        let enc_auth = unauth
            .encrypt_control_frame(
                RemoteFrameKind::Auth,
                &auth.encode().unwrap(),
                now_ms / 1_000,
            )
            .unwrap();
        client_ws
            .send(Message::Binary(enc_auth.into()))
            .await
            .unwrap();
        let ok_ct = tokio::time::timeout(Duration::from_secs(3), client_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let (mut client, _) = unauth
            .complete_initiator_auth_ok(&ok_ct, "host-seoul-test", 1, "dev-real-1", 1)
            .unwrap();
        let health_ct = client
            .encrypt_frame(
                RemoteFrameKind::HttpOpen,
                0,
                1,
                br#"{"method":"GET","target":"/api/health","headers":[]}"#,
                unix_now_secs(),
            )
            .unwrap();
        client_ws
            .send(Message::Binary(health_ct.into()))
            .await
            .unwrap();
        let resp_ct = tokio::time::timeout(Duration::from_secs(3), client_ws.next())
            .await
            .unwrap()
            .unwrap()
            .unwrap()
            .into_data();
        let resp_frame = client.decrypt_frame(&resp_ct).unwrap();
        assert_eq!(resp_frame.header.kind, RemoteFrameKind::HttpResponse);
        let meta: TunnelHttpResponseMeta = serde_json::from_slice(&resp_frame.payload).unwrap();
        assert_eq!(meta.status, 200);

        let _ = client_ws.close(None).await;
        relay.shutdown().await;
        let reconn = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Reconnecting,
        )
        .await;
        assert!(reconn.reconnect_count >= 1);

        let mut allowlist2 = HashMap::new();
        allowlist2.insert("host-seoul-test".to_owned(), pubkey);
        let mut relay_cfg2 = RelayConfig::with_ed25519_allowlist(relay_addr, allowlist2);
        relay_cfg2.client_ticket_secret = Some(SecretBytes::new(ticket_secret.to_vec()));
        let relay2 = RelayServer::start(relay_cfg2)
            .await
            .expect("restart real relay");
        wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        assert_eq!(relay2.metrics().snapshot().active_hosts, 1);

        state.remote_relay_egress.shutdown().await;
        relay2.shutdown().await;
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

    #[tokio::test]
    async fn tls_reset_mid_handshake_retries_and_connects() {
        let dir = make_temp_dir("tls-reset");
        let (ca_cert, certs, key) = generate_ca_and_leaf_cert(&dir, "IP:127.0.0.1");
        let server_cfg = rustls::ServerConfig::builder_with_provider(default_tls_crypto_provider())
            .with_safe_default_protocol_versions()
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(server_cfg));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let addr = listener.local_addr().unwrap();
        let (stop_tx, mut stop_rx) = watch::channel(false);

        let relay_task = tokio::spawn(async move {
            let (first_stream, _) = listener.accept().await.unwrap();
            drop(first_stream);

            let accepted = tokio::select! {
                res = listener.accept() => res,
                _ = stop_rx.changed() => return,
            };
            let Ok((second_stream, _)) = accepted else {
                return;
            };
            let tls = acceptor.accept(second_stream).await.expect("tls accept");
            let mut ws = tokio_tungstenite::accept_hdr_async(
                ServerRelayIo::Tls(Box::new(tls)),
                |_req: &http::Request<()>, mut resp: http::Response<()>| {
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
                .unwrap();
            let _hello = ws.next().await.unwrap().unwrap();
            let ok = serde_json::json!({
                "status": "ok",
                "maxFrameBytes": REMOTE_OUTER_FRAME_MAX_BYTES,
                "maxClients": 32,
                "idleTimeoutSecs": 60,
            });
            ws.send(Message::Text(ok.to_string().into())).await.unwrap();
            let _ = stop_rx.changed().await;
            let _ = ws.close(None).await;
        });

        let mut roots = RootCertStore::empty();
        roots.add(ca_cert).unwrap();
        let state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state"),
        );
        let cfg = make_relay_cfg(
            &dir,
            format!("wss://{addr}{RELAY_HOST_WS_PATH}"),
            addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test_with_tls(
            cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
            Some(Arc::new(roots)),
            HTTP_DISPATCH_TIMEOUT,
        );
        state.remote_relay_egress.start(&state);
        let snap = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        assert!(snap.connected);
        assert!(snap.reconnect_count >= 1);

        state.remote_relay_egress.shutdown().await;
        let _ = stop_tx.send(true);
        let _ = tokio::time::timeout(Duration::from_secs(2), relay_task).await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn custom_host_id_and_epoch_align_registry_and_shutdown_prevents_spawn() {
        let dir = make_temp_dir("custom-host");
        let relay = spawn_mock_relay(
            "127.0.0.1:0".parse().unwrap(),
            true,
            "custom-seoul-host".to_owned(),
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
        let mut cfg = make_relay_cfg(
            &dir,
            format!("ws://{}{RELAY_HOST_WS_PATH}", relay.addr),
            relay.addr.to_string(),
        );
        cfg.host_id = "custom-seoul-host".to_owned();
        cfg.host_key_epoch = 2;
        state.remote_relay_egress.configure_for_test(
            cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        state.remote_relay_egress.start(&state);
        wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;
        {
            let hub = state.encrypted_remote_hub.lock().unwrap();
            assert_eq!(hub.config().host_id, "custom-seoul-host");
            assert_eq!(hub.config().host_key_epoch, 2);
            assert_eq!(hub.registry().host_id(), "custom-seoul-host");
            assert_eq!(hub.registry().host_key_epoch(), 2);
        }
        state.remote_relay_egress.shutdown().await;
        state.remote_relay_egress.start(&state);
        assert_eq!(
            state.remote_relay_egress.status().state,
            RemoteRelayConnectionState::Stopped
        );
        relay.stop().await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn pending_http_route_cap_and_oversized_response_headers_return_errors() {
        let dir = make_temp_dir("route-cap");
        let mut relay = spawn_mock_relay(
            "127.0.0.1:0".parse().unwrap(),
            true,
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
        let host_noise = Arc::new(NoiseStaticKeypair::generate().unwrap());
        let host_identity = IdentityKeypair::generate().unwrap();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        let cfg = make_relay_cfg(
            &dir,
            format!("ws://{}{RELAY_HOST_WS_PATH}", relay.addr),
            relay.addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test(
            cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::clone(&host_noise),
        );
        state.remote_relay_egress.start(&state);
        seed_device(
            &state,
            "dev-std-1",
            &device_noise,
            &device_identity,
            crate::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a".to_owned()],
        );
        wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;

        let route_id = [0x33u8; ROUTE_ID_LEN];
        let mut client = open_verified_tunnel(
            &mut relay,
            route_id,
            "host-seoul-test",
            *host_identity.public_key().as_bytes(),
            *host_noise.public_key(),
            "dev-std-1",
            &device_noise,
            &device_identity,
        )
        .await;

        let chunk_16k = vec![b'a'; 16 * 1024];
        for stream_id in 1..=5u32 {
            let open_ct = client
                .encrypt_frame(
                    RemoteFrameKind::HttpOpen,
                    0,
                    stream_id,
                    br#"{"method":"POST","target":"/api/projects/proj-a/factory/items","headers":[]}"#,
                    unix_now_secs(),
                )
                .unwrap();
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(
                        ENVELOPE_DATA,
                        route_id,
                        &open_ct,
                        REMOTE_OUTER_FRAME_MAX_BYTES,
                    )
                    .unwrap()
                    .to_vec(),
                )
                .unwrap();
            let chunks = if stream_id <= 4 { 16 } else { 1 };
            for _ in 0..chunks {
                let data_ct = client
                    .encrypt_frame(
                        RemoteFrameKind::HttpData,
                        0,
                        stream_id,
                        &chunk_16k,
                        unix_now_secs(),
                    )
                    .unwrap();
                relay
                    .to_host_tx
                    .send(
                        encode_relay_envelope(
                            ENVELOPE_DATA,
                            route_id,
                            &data_ct,
                            REMOTE_OUTER_FRAME_MAX_BYTES,
                        )
                        .unwrap()
                        .to_vec(),
                    )
                    .unwrap();
            }
        }
        let (_, _, err_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let err_frame = client.decrypt_frame(&err_ct).unwrap();
        assert_eq!(err_frame.header.kind, RemoteFrameKind::Error);
        assert!(String::from_utf8_lossy(&err_frame.payload).contains("payload_too_large"));

        let huge_headers = vec![("x-pad".to_owned(), "v".repeat(20 * 1024))];
        let reply_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let reply_addr = reply_listener.local_addr().unwrap();
        let reply_accept = tokio::spawn(async move {
            let (stream, _) = reply_listener.accept().await.unwrap();
            let mut srv_ws = tokio_tungstenite::accept_async(stream).await.unwrap();
            let mut frames = Vec::new();
            while let Ok(Some(Ok(msg))) =
                tokio::time::timeout(Duration::from_millis(250), srv_ws.next()).await
            {
                if matches!(msg, Message::Binary(_)) {
                    frames.push(msg);
                }
            }
            frames
        });
        let tcp = TcpStream::connect(reply_addr).await.unwrap();
        let req = format!("ws://{reply_addr}/").into_client_request().unwrap();
        let (mut host_ws, _) =
            tokio_tungstenite::client_async_with_config(req, RelayIo::Plain(tcp), None)
                .await
                .unwrap();

        let direct_route_id = [0x44u8; ROUTE_ID_LEN];
        let direct_device_noise = NoiseStaticKeypair::generate().unwrap();
        let direct_device_identity = IdentityKeypair::generate().unwrap();
        seed_device(
            &state,
            "dev-std-hdr",
            &direct_device_noise,
            &direct_device_identity,
            crate::encrypted_remote_ingress::REMOTE_SCOPE_MOBILE_STANDARD,
            vec!["proj-a".to_owned()],
        );
        let host_pin = HostPin::new(
            "host-seoul-test".to_owned(),
            1,
            RemoteIdentityPublicKey::from_bytes(host_identity.public_key().as_bytes()).unwrap(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut init = NoiseInitiator::new(&direct_device_noise, host_pin).unwrap();
        let msg1 = init.write_msg1().unwrap();
        let session_id = [0x55u8; REMOTE_SESSION_ID_LEN];
        let challenge = [0x66u8; REMOTE_CHALLENGE_LEN];
        let now_ms = unix_now_ms();
        let (pending, next_gen) = {
            let hub = state.encrypted_remote_hub.lock().unwrap();
            let pending = hub
                .begin_handshake(
                    HostMode::Normal,
                    &host_noise,
                    &msg1,
                    session_id,
                    "conn-hdr".to_owned(),
                    now_ms / 1_000,
                    RemoteRekeyPolicy {
                        max_messages: 1,
                        max_bytes: 16 * 1024,
                        max_age_secs: 3600,
                    },
                )
                .unwrap();
            let next_gen = hub.next_expected_generation(pending.device_id());
            (pending, next_gen)
        };
        let (mut unauth, hs_hash) = init
            .read_msg2(
                &pending.msg2,
                session_id,
                1,
                now_ms / 1_000,
                RemoteRekeyPolicy {
                    max_messages: 1,
                    max_bytes: 16 * 1024,
                    max_age_secs: 3600,
                },
            )
            .unwrap();
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-std-hdr".to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hs_hash),
            connection_id: "conn-hdr".to_owned(),
            session_generation: next_gen,
            challenge: RedactedArray(challenge),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let transcript = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(direct_device_identity.sign(&transcript).unwrap().to_vec());
        let enc_auth = unauth
            .encrypt_control_frame(
                RemoteFrameKind::Auth,
                &auth.encode().unwrap(),
                now_ms / 1_000,
            )
            .unwrap();
        let (handle, session, cancellation) = state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .finish_encrypted_auth_frame(HostMode::Normal, pending, &enc_auth, &challenge, now_ms)
            .unwrap();
        let auth_ok = RemoteAuthOkPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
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
        let ok_ct = handle
            .encrypt_frame(
                RemoteFrameKind::AuthOk,
                0,
                0,
                &auth_ok.encode().unwrap(),
                unix_now_secs(),
            )
            .unwrap();
        let (mut direct_client, _) = unauth
            .complete_initiator_auth_ok(&ok_ct, "host-seoul-test", 1, "dev-std-hdr", 1)
            .unwrap();
        let conn_id = session.connection_id().to_owned();
        let (cancel_99_tx, mut cancel_99_rx) = oneshot::channel::<()>();
        let mut active_http = BTreeMap::new();
        active_http.insert(99, cancel_99_tx);
        let mut direct_routes = BTreeMap::new();
        direct_routes.insert(
            direct_route_id,
            RouteEntry {
                requires_activation: false,
                stage: RouteStage::Authenticated {
                    handle,
                    session,
                    cancellation,
                    pending_http: BTreeMap::new(),
                    active_http,
                    active_ws: BTreeMap::new(),
                    active_sse: BTreeMap::new(),
                },
            },
        );
        let send_status = flush_outgoing_relay_frame(
            &state,
            &mut direct_routes,
            &mut host_ws,
            OutgoingRelayFrame {
                route_id: direct_route_id,
                connection_id: conn_id.clone(),
                stream_id: 99,
                stream_kind: OutgoingStreamKind::Http,
                close_stream: false,
                payload: OutgoingPayload::HttpResponseMeta {
                    status: 200,
                    headers: huge_headers,
                },
            },
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .await;
        assert_eq!(send_status, SendStatus::Sent);
        assert!(cancel_99_rx.try_recv().is_err());
        let orphan_status = flush_outgoing_relay_frame(
            &state,
            &mut direct_routes,
            &mut host_ws,
            OutgoingRelayFrame {
                route_id: direct_route_id,
                connection_id: conn_id,
                stream_id: 99,
                stream_kind: OutgoingStreamKind::Http,
                close_stream: true,
                payload: OutgoingPayload::HttpResponseChunk(Bytes::from_static(b"orphan")),
            },
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .await;
        assert_eq!(orphan_status, SendStatus::LocalDrop);
        ws_close_timeout(&mut host_ws).await;
        let raw_msgs = tokio::time::timeout(Duration::from_secs(3), reply_accept)
            .await
            .unwrap()
            .unwrap();
        let mut saw_hdr_err = false;
        for raw_msg in raw_msgs {
            let Message::Binary(env_bytes) = raw_msg else {
                panic!("expected binary envelope");
            };
            let env = decode_relay_envelope(&env_bytes, REMOTE_OUTER_FRAME_MAX_BYTES).unwrap();
            assert_eq!(env.kind, ENVELOPE_DATA);
            assert_eq!(env.route_id, direct_route_id);
            let frame = direct_client.decrypt_frame(env.payload).unwrap();
            if frame.header.kind == RemoteFrameKind::Rekey {
                continue;
            }
            assert_eq!(frame.header.kind, RemoteFrameKind::Error);
            assert!(String::from_utf8_lossy(&frame.payload).contains("response_headers_too_large"));
            saw_hdr_err = true;
        }
        assert!(saw_hdr_err);
        if let Some(entry) = direct_routes.remove(&direct_route_id) {
            disconnect_route(&state, entry);
        }

        state.remote_relay_egress.shutdown().await;
        relay.stop().await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);
    }

    struct ChannelWsStream(mpsc::Receiver<Result<Message, tokio_tungstenite::tungstenite::Error>>);

    impl futures_util::Stream for ChannelWsStream {
        type Item = Result<Message, tokio_tungstenite::tungstenite::Error>;

        fn poll_next(
            mut self: std::pin::Pin<&mut Self>,
            cx: &mut std::task::Context<'_>,
        ) -> std::task::Poll<Option<Self::Item>> {
            self.0.poll_recv(cx)
        }
    }

    #[tokio::test(start_paused = true)]
    async fn select_prefers_buffered_ping_over_overdue_idle_and_still_times_out_when_silent() {
        let idle_timeout = Duration::from_secs(60);
        let (stop_tx, mut stop_rx) = watch::channel(false);
        let (mode_tx, mut mode_rx) = watch::channel(HostMode::Normal);
        let (_session_tx, mut session_rx) = watch::channel(0u64);
        let mut idle_check = tokio::time::interval(Duration::from_secs(5));
        idle_check.tick().await;
        let (reply_tx, mut reply_rx) = mpsc::channel::<OutgoingRelayFrame>(4);
        let (inbound_tx, inbound_rx) = mpsc::channel(4);
        let mut host_ws = ChannelWsStream(inbound_rx);
        let mut last_inbound = tokio::time::Instant::now();

        inbound_tx
            .try_send(Ok(Message::Ping(Bytes::from_static(b"slow-reply-ping"))))
            .unwrap();
        tokio::time::advance(idle_timeout + Duration::from_secs(1)).await;
        assert!(last_inbound.elapsed() >= idle_timeout);

        let event = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            false,
        )
        .await;
        match event {
            RelaySelectEvent::Incoming(Some(Ok(Message::Ping(payload)))) => {
                assert_eq!(payload.as_ref(), b"slow-reply-ping");
                last_inbound = tokio::time::Instant::now();
            }
            _ => panic!("expected buffered ping before overdue idle_check"),
        }
        assert_eq!(last_inbound.elapsed(), Duration::ZERO);

        tokio::time::advance(idle_timeout + Duration::from_secs(1)).await;
        let idle_event = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            false,
        )
        .await;
        assert!(matches!(idle_event, RelaySelectEvent::IdleCheck));
        assert!(last_inbound.elapsed() >= idle_timeout);

        reply_tx
            .try_send(OutgoingRelayFrame {
                route_id: [0x11u8; ROUTE_ID_LEN],
                connection_id: "conn-order".to_owned(),
                stream_id: 1,
                stream_kind: OutgoingStreamKind::Http,
                close_stream: true,
                payload: OutgoingPayload::Error {
                    code: "test",
                    message: "order".to_owned(),
                },
            })
            .unwrap();
        inbound_tx
            .try_send(Ok(Message::Ping(Bytes::from_static(b"order-ping"))))
            .unwrap();
        let reply_event = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            false,
        )
        .await;
        assert!(matches!(reply_event, RelaySelectEvent::Reply(Some(_))));

        reply_tx
            .try_send(OutgoingRelayFrame {
                route_id: [0x11u8; ROUTE_ID_LEN],
                connection_id: "conn-fair".to_owned(),
                stream_id: 2,
                stream_kind: OutgoingStreamKind::Http,
                close_stream: true,
                payload: OutgoingPayload::Error {
                    code: "test",
                    message: "fair".to_owned(),
                },
            })
            .unwrap();
        let fair_incoming = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            true,
        )
        .await;
        assert!(matches!(
            fair_incoming,
            RelaySelectEvent::Incoming(Some(Ok(Message::Ping(_))))
        ));
        let drained_reply = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            true,
        )
        .await;
        assert!(matches!(drained_reply, RelaySelectEvent::Reply(Some(_))));

        mode_tx.send(HostMode::Quarantine).unwrap();
        let mode_event = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            false,
        )
        .await;
        assert!(matches!(mode_event, RelaySelectEvent::ModeCheck));
        mode_tx.send(HostMode::Normal).unwrap();

        stop_tx.send(true).unwrap();
        let stop_event = next_relay_select_event(
            &mut host_ws,
            &mut stop_rx,
            &mut mode_rx,
            &mut session_rx,
            &mut reply_rx,
            &mut idle_check,
            false,
        )
        .await;
        assert!(matches!(stop_event, RelaySelectEvent::Stop));
        inbound_tx
            .try_send(Ok(Message::Ping(Bytes::from_static(b"after-stop"))))
            .unwrap();
        let ping_after_stop_clear = {
            stop_tx.send(false).unwrap();
            next_relay_select_event(
                &mut host_ws,
                &mut stop_rx,
                &mut mode_rx,
                &mut session_rx,
                &mut reply_rx,
                &mut idle_check,
                false,
            )
            .await
        };
        assert!(matches!(
            ping_after_stop_clear,
            RelaySelectEvent::Incoming(Some(Ok(Message::Ping(_))))
        ));
    }

    #[tokio::test]
    async fn tls_1_3_pin_rejects_tls_1_2_only_relay_server() {
        let dir = make_temp_dir("tls13-pin");
        let (ca_cert, certs, key) = generate_ca_and_leaf_cert(&dir, "IP:127.0.0.1");
        let tls12_cfg = rustls::ServerConfig::builder_with_provider(default_tls_crypto_provider())
            .with_protocol_versions(&[&rustls::version::TLS12])
            .unwrap()
            .with_no_client_auth()
            .with_single_cert(certs, key)
            .unwrap();
        let acceptor = TlsAcceptor::from(Arc::new(tls12_cfg));
        let relay = spawn_mock_relay_with_mode(
            "127.0.0.1:0".parse().unwrap(),
            true,
            false,
            Some(acceptor),
            "host-seoul-test".to_owned(),
        )
        .await;
        let addr = relay.addr;

        let mut custom_roots = RootCertStore::empty();
        custom_roots.add(ca_cert).unwrap();
        let state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state"),
        );
        let cfg = make_relay_cfg(
            &dir,
            format!("wss://{addr}{RELAY_HOST_WS_PATH}"),
            addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test_with_tls(
            cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
            Some(Arc::new(custom_roots)),
            HTTP_DISPATCH_TIMEOUT,
        );
        state.remote_relay_egress.start(&state);
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        let mut saw_error = false;
        while tokio::time::Instant::now() < deadline {
            let snap = state.remote_relay_egress.status();
            assert!(!snap.connected);
            if snap.last_error_code.is_some() {
                saw_error = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert!(saw_error);
        state.remote_relay_egress.shutdown().await;
        relay.stop().await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn s2_a3_ws_sse_resume_auto_rekey_and_mode_watch_work_end_to_end() {
        use crate::encrypted_remote_ingress::{
            RemoteResumeOkExpectation, remote_resume_signing_transcript,
        };
        use af_protocol::{RemoteResumePayload, RemoteRole};

        let dir = make_temp_dir("s2a3-e2e");
        let state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("server state"),
        );
        let db = state.db.as_ref().expect("db");
        let created_bot = db
            .create_bot(&serde_json::json!({
                "name": "Bot S2A3",
                "role": "ops",
                "providerKind": "claude",
            }))
            .unwrap();
        let bot_id = created_bot["botId"].as_str().expect("botId").to_owned();
        let big_prompt = "z".repeat(5 * 1024 * 1024 + 128 * 1024);
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET display_name = ?1 WHERE bot_id = ?2",
                [big_prompt.as_str(), bot_id.as_str()],
            )?;
            Ok(())
        })
        .unwrap();

        let standalone_mode = crate::routes_wave0::HostRuntimeState::new(HostMode::BootHold);
        standalone_mode.mark_resumed(HostMode::Quarantine);
        assert_eq!(
            *standalone_mode.subscribe_mode().borrow(),
            HostMode::Quarantine
        );

        let relay = spawn_mock_relay_with_mode(
            "127.0.0.1:0".parse().unwrap(),
            true,
            false,
            None,
            "host-seoul-test".to_owned(),
        )
        .await;
        let host_noise = Arc::new(NoiseStaticKeypair::generate().unwrap());
        let host_identity = IdentityKeypair::generate().unwrap();
        let device_noise = NoiseStaticKeypair::generate().unwrap();
        let device_identity = IdentityKeypair::generate().unwrap();
        let rekey_policy = RemoteRekeyPolicy {
            max_messages: 8,
            max_bytes: 2 * 1024 * 1024,
            max_age_secs: 3600,
        };

        let cfg = make_relay_cfg(
            &dir,
            format!("ws://{}{}", relay.addr, RELAY_HOST_WS_PATH),
            relay.addr.to_string(),
        );
        state.remote_relay_egress.configure_for_test_with_options(
            cfg,
            HostRelaySigningKey::ed25519_seed([0x42u8; 32]),
            Arc::clone(&host_noise),
            None,
            HTTP_DISPATCH_TIMEOUT,
            rekey_policy,
        );
        state.remote_relay_egress.start(&state);
        wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::Connected,
        )
        .await;

        seed_device(
            &state,
            "dev-s2a3",
            &device_noise,
            &device_identity,
            REMOTE_SCOPE_MOBILE_READONLY,
            vec![],
        );

        let mut relay = relay;
        let route1 = [0xA1u8; ROUTE_ID_LEN];
        let attach1 = encode_relay_envelope(
            ENVELOPE_CLIENT_ATTACHED,
            route1,
            br#"{"sessionSlot":"s2a3","clientConnId":"c1"}"#,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(attach1.to_vec()).unwrap();

        let host_pin = HostPin::new(
            "host-seoul-test".to_owned(),
            1,
            host_identity.public_key(),
            *host_noise.public_key(),
        )
        .unwrap();
        let mut init1 = NoiseInitiator::new(&device_noise, host_pin.clone()).unwrap();
        let msg1 = init1.write_msg1().unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(ENVELOPE_DATA, route1, &msg1, REMOTE_OUTER_FRAME_MAX_BYTES)
                    .unwrap()
                    .to_vec(),
            )
            .unwrap();
        let (_, _, reply1_bytes) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let reply1: TunnelHandshakeReply = serde_json::from_slice(&reply1_bytes).unwrap();
        let msg2 = read_hex_vec(&reply1.msg2_hex);
        let sid1: [u8; REMOTE_SESSION_ID_LEN] =
            read_hex_vec(&reply1.session_id_hex).try_into().unwrap();
        let chal1: [u8; REMOTE_CHALLENGE_LEN] =
            read_hex_vec(&reply1.challenge_hex).try_into().unwrap();
        let now_ms = unix_now_ms();
        let (mut unauth1, hs_hash1) = init1
            .read_msg2(&msg2, sid1, 1, now_ms / 1_000, rekey_policy)
            .unwrap();
        let mut auth = RemoteAuthPayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-s2a3".to_owned(),
            device_key_epoch: 1,
            noise_handshake_hash: RedactedArray(hs_hash1),
            connection_id: reply1.connection_id,
            session_generation: reply1.next_session_generation,
            challenge: RedactedArray(chal1),
            expires_at_ms: now_ms + 30_000,
            signature: RedactedBytes(Vec::new()),
        };
        let auth_tx = auth_signing_transcript(&auth).unwrap();
        auth.signature = RedactedBytes(device_identity.sign(&auth_tx).unwrap().to_vec());
        let enc_auth = unauth1
            .encrypt_control_frame(
                RemoteFrameKind::Auth,
                &auth.encode().unwrap(),
                now_ms / 1_000,
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &enc_auth,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, ok_ct) = tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
            .await
            .unwrap()
            .unwrap();
        let (mut client1, verified_auth_ok) = unauth1
            .complete_initiator_auth_ok(&ok_ct, "host-seoul-test", 1, "dev-s2a3", 1)
            .unwrap();
        let ticket1 = verified_auth_ok
            .payload()
            .resumption_ticket
            .clone()
            .expect("AuthOk must include resumption ticket");

        let ws_open_ct = client1
            .encrypt_frame(
                RemoteFrameKind::WsOpen,
                0,
                10,
                br#"{"target":"/ws","headers":[],"fromSeq":0}"#,
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &ws_open_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();

        let mut saw_ws_accept = false;
        let mut saw_ws_text = false;
        let mut saw_host_rekey = false;
        let ws_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !(saw_ws_accept && saw_ws_text) && tokio::time::Instant::now() < ws_deadline {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(2), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client1.decrypt_frame(&ct).unwrap();
            match frame.header.kind {
                RemoteFrameKind::Rekey => saw_host_rekey = true,
                RemoteFrameKind::WsAccept if frame.header.stream_id == 10 => {
                    saw_ws_accept = true;
                }
                RemoteFrameKind::WsText if frame.header.stream_id == 10 => {
                    saw_ws_text = true;
                }
                _ => {}
            }
        }
        assert!(saw_ws_accept);
        assert!(saw_ws_text);

        let large_utf8_text = format!(r#"{{"type":"ping","pad":"{}"}}"#, "한".repeat(6000));
        let utf8_bytes = large_utf8_text.as_bytes();
        assert!(utf8_bytes.len() > REMOTE_INNER_CHUNK_MAX_BYTES);
        let mut offset = 0usize;
        while offset < utf8_bytes.len() {
            let end = (offset + REMOTE_INNER_CHUNK_MAX_BYTES).min(utf8_bytes.len());
            let flags = u16::from(end < utf8_bytes.len());
            let (rk_ct, ws_ct) = client1
                .encrypt_frame_auto_rekey(
                    RemoteFrameKind::WsText,
                    flags,
                    10,
                    &utf8_bytes[offset..end],
                    unix_now_secs(),
                )
                .unwrap();
            if let Some(rk) = rk_ct {
                relay
                    .to_host_tx
                    .send(
                        encode_relay_envelope(
                            ENVELOPE_DATA,
                            route1,
                            &rk,
                            REMOTE_OUTER_FRAME_MAX_BYTES,
                        )
                        .unwrap()
                        .to_vec(),
                    )
                    .unwrap();
            }
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(
                        ENVELOPE_DATA,
                        route1,
                        &ws_ct,
                        REMOTE_OUTER_FRAME_MAX_BYTES,
                    )
                    .unwrap()
                    .to_vec(),
                )
                .unwrap();
            offset = end;
        }
        let (rk_empty, ws_empty_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::WsText, 0, 10, &[], unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_empty {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &ws_empty_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();

        let (rk_ws_sync, ws_sync_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::Ping, 0, 0, b"ws10-ok", unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_ws_sync {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &ws_sync_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        loop {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client1.decrypt_frame(&ct).unwrap();
            match frame.header.kind {
                RemoteFrameKind::Rekey => saw_host_rekey = true,
                RemoteFrameKind::Error if frame.header.stream_id == 10 => {
                    panic!(
                        "fragmented UTF-8 or empty WsText must not error: {}",
                        String::from_utf8_lossy(&frame.payload)
                    );
                }
                RemoteFrameKind::Pong if frame.payload == b"ws10-ok" => break,
                _ => {}
            }
        }

        let (rk_close, ws_close_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::WsClose, 0, 10, &[], unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_close {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &ws_close_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();

        for i in 0u32..20 {
            let sid = 100 + i;
            let (rk1, open_ct) = client1
                .encrypt_frame_auto_rekey(
                    RemoteFrameKind::HttpOpen,
                    0,
                    sid,
                    br#"{"method":"GET","target":"/api/health","headers":[]}"#,
                    unix_now_secs(),
                )
                .unwrap();
            if let Some(rk) = rk1 {
                relay
                    .to_host_tx
                    .send(
                        encode_relay_envelope(
                            ENVELOPE_DATA,
                            route1,
                            &rk,
                            REMOTE_OUTER_FRAME_MAX_BYTES,
                        )
                        .unwrap()
                        .to_vec(),
                    )
                    .unwrap();
            }
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(
                        ENVELOPE_DATA,
                        route1,
                        &open_ct,
                        REMOTE_OUTER_FRAME_MAX_BYTES,
                    )
                    .unwrap()
                    .to_vec(),
                )
                .unwrap();
            let (rk2, end_ct) = client1
                .encrypt_frame_auto_rekey(RemoteFrameKind::End, 0, sid, &[], unix_now_secs())
                .unwrap();
            if let Some(rk) = rk2 {
                relay
                    .to_host_tx
                    .send(
                        encode_relay_envelope(
                            ENVELOPE_DATA,
                            route1,
                            &rk,
                            REMOTE_OUTER_FRAME_MAX_BYTES,
                        )
                        .unwrap()
                        .to_vec(),
                    )
                    .unwrap();
            }
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(
                        ENVELOPE_DATA,
                        route1,
                        &end_ct,
                        REMOTE_OUTER_FRAME_MAX_BYTES,
                    )
                    .unwrap()
                    .to_vec(),
                )
                .unwrap();
            let mut got_resp = false;
            let mut got_end = false;
            while !(got_resp && got_end) {
                let (_, _, ct) =
                    tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                        .await
                        .unwrap()
                        .unwrap();
                let frame = client1.decrypt_frame(&ct).unwrap();
                match frame.header.kind {
                    RemoteFrameKind::Rekey => saw_host_rekey = true,
                    RemoteFrameKind::HttpResponse if frame.header.stream_id == sid => {
                        got_resp = true;
                    }
                    RemoteFrameKind::End if frame.header.stream_id == sid => {
                        got_end = true;
                    }
                    RemoteFrameKind::Error if frame.header.stream_id == sid => {
                        panic!(
                            "unexpected error on GET+End: {}",
                            String::from_utf8_lossy(&frame.payload)
                        );
                    }
                    _ => {}
                }
            }
        }

        let big_req = serde_json::to_vec(&serde_json::json!({
            "method": "GET",
            "target": format!("/api/bots/{bot_id}"),
            "headers": [],
        }))
        .unwrap();
        let (rk_big1, big_open_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::HttpOpen, 0, 200, &big_req, unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_big1 {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &big_open_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (rk_big2, big_end_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::End, 0, 200, &[], unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_big2 {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &big_end_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let mut big_bytes = 0usize;
        let mut big_done = false;
        while !big_done {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(5), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client1.decrypt_frame(&ct).unwrap();
            match frame.header.kind {
                RemoteFrameKind::Rekey => saw_host_rekey = true,
                RemoteFrameKind::HttpDataResponse if frame.header.stream_id == 200 => {
                    big_bytes += frame.payload.len();
                }
                RemoteFrameKind::End if frame.header.stream_id == 200 => {
                    big_done = true;
                }
                RemoteFrameKind::Error if frame.header.stream_id == 200 => {
                    panic!(
                        "unexpected error on 5MiB response: {}",
                        String::from_utf8_lossy(&frame.payload)
                    );
                }
                _ => {}
            }
        }
        assert!(big_bytes > 5 * 1024 * 1024);

        let (client_rekey_ct, new_epoch) = client1.initiate_rekey(unix_now_secs()).unwrap();
        assert!(new_epoch >= 2);
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &client_rekey_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();

        let sse_open_payload = serde_json::to_vec(&serde_json::json!({
            "target": format!("/api/bots/{bot_id}/computer/stream?once=1"),
            "headers": [],
            "lastEventId": "g:0",
        }))
        .unwrap();
        let (rk_sse, sse_open_ct) = client1
            .encrypt_frame_auto_rekey(
                RemoteFrameKind::SseOpen,
                0,
                11,
                &sse_open_payload,
                unix_now_secs(),
            )
            .unwrap();
        if let Some(rk) = rk_sse {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &sse_open_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (rk_sse_end, sse_end_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::End, 0, 11, &[], unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_sse_end {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &sse_end_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();

        let mut saw_sse_data = false;
        let mut saw_sse_end = false;
        let sse_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !(saw_sse_data && saw_sse_end) && tokio::time::Instant::now() < sse_deadline {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(2), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client1.decrypt_frame(&ct).unwrap();
            match frame.header.kind {
                RemoteFrameKind::Rekey => saw_host_rekey = true,
                RemoteFrameKind::SseData if frame.header.stream_id == 11 => {
                    assert!(!frame.payload.is_empty());
                    saw_sse_data = true;
                }
                RemoteFrameKind::End if frame.header.stream_id == 11 => {
                    saw_sse_end = true;
                }
                _ => {}
            }
        }
        assert!(saw_sse_data);
        assert!(saw_sse_end);

        let live_sse_payload = serde_json::to_vec(&serde_json::json!({
            "target": format!("/api/bots/{bot_id}/computer/stream"),
            "headers": [],
            "lastEventId": "g:0",
        }))
        .unwrap();
        let (rk_lsse, live_sse_open_ct) = client1
            .encrypt_frame_auto_rekey(
                RemoteFrameKind::SseOpen,
                0,
                12,
                &live_sse_payload,
                unix_now_secs(),
            )
            .unwrap();
        if let Some(rk) = rk_lsse {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &live_sse_open_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (rk_lsse_c, live_sse_cancel_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::Cancel, 0, 12, &[], unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_lsse_c {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &live_sse_cancel_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();

        let (rk_ping, ping_ct) = client1
            .encrypt_frame_auto_rekey(RemoteFrameKind::Ping, 0, 0, b"sync", unix_now_secs())
            .unwrap();
        if let Some(rk) = rk_ping {
            relay
                .to_host_tx
                .send(
                    encode_relay_envelope(ENVELOPE_DATA, route1, &rk, REMOTE_OUTER_FRAME_MAX_BYTES)
                        .unwrap()
                        .to_vec(),
                )
                .unwrap();
        }
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route1,
                    &ping_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        loop {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(2), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client1.decrypt_frame(&ct).unwrap();
            if frame.header.kind == RemoteFrameKind::Rekey {
                saw_host_rekey = true;
                continue;
            }
            if frame.header.kind == RemoteFrameKind::Pong {
                assert_eq!(frame.payload, b"sync");
                break;
            }
        }
        assert!(saw_host_rekey);
        assert!(client1.recv_epoch() >= 2);

        let cursor_before_resume = state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .device_cursor("dev-s2a3");
        assert!(cursor_before_resume.client_seq > 0);
        assert!(cursor_before_resume.server_seq > 0);

        let detach1 = encode_relay_envelope(
            ENVELOPE_CLIENT_DETACHED,
            route1,
            br#"{"sessionSlot":"s2a3","clientConnId":"c1","reason":"reconnect"}"#,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(detach1.to_vec()).unwrap();

        let route2 = [0xA2u8; ROUTE_ID_LEN];
        let attach2 = encode_relay_envelope(
            ENVELOPE_CLIENT_ATTACHED,
            route2,
            br#"{"sessionSlot":"s2a3","clientConnId":"c2","requiresActivation":true}"#,
            REMOTE_OUTER_FRAME_MAX_BYTES,
        )
        .unwrap();
        relay.to_host_tx.send(attach2.to_vec()).unwrap();

        let mut init2 = NoiseInitiator::new(&device_noise, host_pin.clone()).unwrap();
        let msg1_r2 = init2.write_msg1().unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route2,
                    &msg1_r2,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, reply2_bytes) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let reply2: TunnelHandshakeReply = serde_json::from_slice(&reply2_bytes).unwrap();
        let msg2_r2 = read_hex_vec(&reply2.msg2_hex);
        let sid2: [u8; REMOTE_SESSION_ID_LEN] =
            read_hex_vec(&reply2.session_id_hex).try_into().unwrap();
        let (mut unauth2, hs_hash2) = init2
            .read_msg2(&msg2_r2, sid2, 1, unix_now_secs(), rekey_policy)
            .unwrap();
        let mut resume_payload = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-s2a3".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileReadonly,
            ticket: ticket1.clone(),
            last_client_seq: cursor_before_resume.client_seq,
            last_server_seq: cursor_before_resume.server_seq,
            noise_handshake_hash: RedactedArray(hs_hash2),
            signature: RedactedBytes(Vec::new()),
        };
        let resume_tx = remote_resume_signing_transcript(&resume_payload).unwrap();
        resume_payload.signature =
            RedactedBytes(device_identity.sign(&resume_tx).unwrap().to_vec());
        let enc_resume = unauth2
            .encrypt_control_frame(
                RemoteFrameKind::Resume,
                &resume_payload.encode().unwrap(),
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route2,
                    &enc_resume,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, rx_r2, resume_ok_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(rx_r2, route2);
        let (activate_kind, activate_route, _) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(activate_kind, ENVELOPE_ACTIVATE_ROUTE);
        assert_eq!(activate_route, route2);
        let (client2, verified_resume_ok) = unauth2
            .complete_initiator_resume_ok(
                &resume_ok_ct,
                &RemoteResumeOkExpectation {
                    host_id: "host-seoul-test",
                    host_key_epoch: 1,
                    device_id: "dev-s2a3",
                    device_key_epoch: 1,
                    permission_epoch: 1,
                    role: RemoteRole::MobileReadonly,
                },
            )
            .unwrap();
        let ticket2 = verified_resume_ok.payload().next_ticket.clone();
        assert_ne!(ticket2.ticket_id, ticket1.ticket_id);
        assert_eq!(
            verified_resume_ok.payload().acked_client_seq,
            cursor_before_resume.client_seq
        );
        assert_eq!(
            verified_resume_ok.payload().server_seq,
            cursor_before_resume.server_seq
        );
        assert!(!verified_resume_ok.payload().resync_required);

        let route_replay = [0xA3u8; ROUTE_ID_LEN];
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_CLIENT_ATTACHED,
                    route_replay,
                    br#"{"sessionSlot":"s2a3","clientConnId":"c-replay"}"#,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let mut init_replay = NoiseInitiator::new(&device_noise, host_pin.clone()).unwrap();
        let msg1_replay = init_replay.write_msg1().unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_replay,
                    &msg1_replay,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, reply_replay_bytes) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let reply_replay: TunnelHandshakeReply =
            serde_json::from_slice(&reply_replay_bytes).unwrap();
        let (mut unauth_replay, hs_hash_replay) = init_replay
            .read_msg2(
                &read_hex_vec(&reply_replay.msg2_hex),
                read_hex_vec(&reply_replay.session_id_hex)
                    .try_into()
                    .unwrap(),
                1,
                unix_now_secs(),
                rekey_policy,
            )
            .unwrap();
        let mut replay_resume = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-s2a3".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileReadonly,
            ticket: ticket1.clone(),
            last_client_seq: cursor_before_resume.client_seq,
            last_server_seq: cursor_before_resume.server_seq,
            noise_handshake_hash: RedactedArray(hs_hash_replay),
            signature: RedactedBytes(Vec::new()),
        };
        let replay_tx = remote_resume_signing_transcript(&replay_resume).unwrap();
        replay_resume.signature = RedactedBytes(device_identity.sign(&replay_tx).unwrap().to_vec());
        let enc_replay = unauth_replay
            .encrypt_control_frame(
                RemoteFrameKind::Resume,
                &replay_resume.encode().unwrap(),
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_replay,
                    &enc_replay,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(250), relay.from_host_rx.recv())
                .await
                .is_err()
        );

        let route_resync = [0xA4u8; ROUTE_ID_LEN];
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_CLIENT_ATTACHED,
                    route_resync,
                    br#"{"sessionSlot":"s2a3","clientConnId":"c-resync"}"#,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let mut init_resync = NoiseInitiator::new(&device_noise, host_pin.clone()).unwrap();
        let msg1_resync = init_resync.write_msg1().unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_resync,
                    &msg1_resync,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, reply_resync_bytes) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let reply_resync: TunnelHandshakeReply =
            serde_json::from_slice(&reply_resync_bytes).unwrap();
        let (mut unauth_resync, hs_hash_resync) = init_resync
            .read_msg2(
                &read_hex_vec(&reply_resync.msg2_hex),
                read_hex_vec(&reply_resync.session_id_hex)
                    .try_into()
                    .unwrap(),
                1,
                unix_now_secs(),
                rekey_policy,
            )
            .unwrap();
        let mut stale_resume = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-s2a3".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileReadonly,
            ticket: ticket2,
            last_client_seq: cursor_before_resume.client_seq + 50,
            last_server_seq: cursor_before_resume.server_seq,
            noise_handshake_hash: RedactedArray(hs_hash_resync),
            signature: RedactedBytes(Vec::new()),
        };
        let stale_tx = remote_resume_signing_transcript(&stale_resume).unwrap();
        stale_resume.signature = RedactedBytes(device_identity.sign(&stale_tx).unwrap().to_vec());
        let enc_stale = unauth_resync
            .encrypt_control_frame(
                RemoteFrameKind::Resume,
                &stale_resume.encode().unwrap(),
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_resync,
                    &enc_stale,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, rx_resync, resync_ok_ct) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        assert_eq!(rx_resync, route_resync);
        let (mut client3, verified_resync_ok) = unauth_resync
            .complete_initiator_resume_ok(
                &resync_ok_ct,
                &RemoteResumeOkExpectation {
                    host_id: "host-seoul-test",
                    host_key_epoch: 1,
                    device_id: "dev-s2a3",
                    device_key_epoch: 1,
                    permission_epoch: 1,
                    role: RemoteRole::MobileReadonly,
                },
            )
            .unwrap();
        assert!(verified_resync_ok.payload().resync_required);
        assert_eq!(
            verified_resync_ok.payload().acked_client_seq,
            cursor_before_resume.client_seq
        );
        let ticket3 = verified_resync_ok.payload().next_ticket.clone();

        let route_oow = [0xA5u8; ROUTE_ID_LEN];
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_CLIENT_ATTACHED,
                    route_oow,
                    br#"{"sessionSlot":"s2a3","clientConnId":"c-oow"}"#,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let mut init_oow = NoiseInitiator::new(&device_noise, host_pin).unwrap();
        let msg1_oow = init_oow.write_msg1().unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_oow,
                    &msg1_oow,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let (_, _, reply_oow_bytes) =
            tokio::time::timeout(Duration::from_secs(3), relay.from_host_rx.recv())
                .await
                .unwrap()
                .unwrap();
        let reply_oow: TunnelHandshakeReply = serde_json::from_slice(&reply_oow_bytes).unwrap();
        let (mut unauth_oow, hs_hash_oow) = init_oow
            .read_msg2(
                &read_hex_vec(&reply_oow.msg2_hex),
                read_hex_vec(&reply_oow.session_id_hex).try_into().unwrap(),
                1,
                unix_now_secs(),
                rekey_policy,
            )
            .unwrap();
        let mut oow_resume = RemoteResumePayload {
            protocol_version: REMOTE_PROTOCOL_VERSION,
            host_id: "host-seoul-test".to_owned(),
            host_key_epoch: 1,
            device_id: "dev-s2a3".to_owned(),
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileReadonly,
            ticket: ticket3,
            last_client_seq: cursor_before_resume.client_seq,
            last_server_seq: cursor_before_resume.server_seq + 999,
            noise_handshake_hash: RedactedArray(hs_hash_oow),
            signature: RedactedBytes(Vec::new()),
        };
        let oow_tx = remote_resume_signing_transcript(&oow_resume).unwrap();
        oow_resume.signature = RedactedBytes(device_identity.sign(&oow_tx).unwrap().to_vec());
        let enc_oow = unauth_oow
            .encrypt_control_frame(
                RemoteFrameKind::Resume,
                &oow_resume.encode().unwrap(),
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_oow,
                    &enc_oow,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        assert!(
            tokio::time::timeout(Duration::from_millis(250), relay.from_host_rx.recv())
                .await
                .is_err()
        );

        let health_frame = send_http_and_read_frame(
            &mut relay,
            &mut client3,
            route_resync,
            20,
            br#"{"method":"GET","target":"/api/health","headers":[]}"#,
        )
        .await;
        assert_eq!(health_frame.header.kind, RemoteFrameKind::HttpResponse);
        let _ = client2;

        let live_ws_ct = client3
            .encrypt_frame(
                RemoteFrameKind::WsOpen,
                0,
                30,
                br#"{"target":"/ws","headers":[],"fromSeq":0}"#,
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_resync,
                    &live_ws_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let live_sse_ct = client3
            .encrypt_frame(
                RemoteFrameKind::SseOpen,
                0,
                31,
                &live_sse_payload,
                unix_now_secs(),
            )
            .unwrap();
        relay
            .to_host_tx
            .send(
                encode_relay_envelope(
                    ENVELOPE_DATA,
                    route_resync,
                    &live_sse_ct,
                    REMOTE_OUTER_FRAME_MAX_BYTES,
                )
                .unwrap()
                .to_vec(),
            )
            .unwrap();
        let mut saw_ws30 = false;
        let ws30_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while !saw_ws30 && tokio::time::Instant::now() < ws30_deadline {
            let (_, _, ct) =
                tokio::time::timeout(Duration::from_secs(2), relay.from_host_rx.recv())
                    .await
                    .unwrap()
                    .unwrap();
            let frame = client3.decrypt_frame(&ct).unwrap();
            if frame.header.kind == RemoteFrameKind::WsAccept && frame.header.stream_id == 30 {
                saw_ws30 = true;
            }
        }
        assert!(saw_ws30);

        let rev_report = state
            .encrypted_remote_hub
            .lock()
            .unwrap()
            .revoke_device("dev-s2a3", unix_now_ms())
            .unwrap();
        assert!(rev_report.cancelled_e2ee >= 1);
        let rev_deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while tokio::time::Instant::now() < rev_deadline {
            if state.remote_relay_egress.status().active_sessions == 0 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(state.remote_relay_egress.status().active_sessions, 0);

        state.host_state.mark_resumed(HostMode::Quarantine);
        let blocked = wait_for_state(
            &state.remote_relay_egress,
            RemoteRelayConnectionState::BlockedHostMode,
        )
        .await;
        assert!(!blocked.connected);

        state.remote_relay_egress.shutdown().await;
        relay.stop().await;
        state.release_lock();
        let _ = fs::remove_dir_all(&dir);

        let small_dir = make_temp_dir("small-max-frame");
        let small_signing = HostRelaySigningKey::ed25519_seed([0x49u8; 32]);
        let small_pub = small_signing.ed25519_public_key_bytes().unwrap();
        let mut small_allow = HashMap::new();
        small_allow.insert("host-seoul-test".to_owned(), small_pub);
        let mut small_cfg =
            RelayConfig::with_ed25519_allowlist("127.0.0.1:0".parse().unwrap(), small_allow);
        small_cfg.client_ticket_secret = Some(SecretBytes::new(vec![0x77u8; 32]));
        small_cfg.max_frame_bytes = 8 * 1024;
        let small_relay = RelayServer::start(small_cfg)
            .await
            .expect("start small-frame relay");
        let small_addr = small_relay.local_addr();
        let small_state = Arc::new(
            ServerState::from_config_for_addr(
                isolated_config(&small_dir, HostMode::Normal),
                "127.0.0.1:0".parse().unwrap(),
                None,
            )
            .await
            .expect("small server state"),
        );
        small_state.remote_relay_egress.configure_for_test(
            make_relay_cfg(
                &small_dir,
                format!("ws://{small_addr}{RELAY_HOST_WS_PATH}"),
                small_addr.to_string(),
            ),
            small_signing,
            Arc::new(NoiseStaticKeypair::generate().unwrap()),
        );
        small_state.remote_relay_egress.start(&small_state);
        let rej = wait_for_state(
            &small_state.remote_relay_egress,
            RemoteRelayConnectionState::Rejected,
        )
        .await;
        assert_eq!(
            rej.last_error_code.as_deref(),
            Some("invalid_max_frame_bytes")
        );
        small_state.remote_relay_egress.shutdown().await;
        small_relay.shutdown().await;
        small_state.release_lock();
        let _ = fs::remove_dir_all(&small_dir);
    }
}
