use std::fmt;

use http::Method;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

fn default_serve_port() -> u16 {
    443
}

/// Permission scope granted to a paired mobile or remote device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MobileScope {
    #[default]
    #[serde(rename = "mobile:standard")]
    MobileStandard,
    #[serde(rename = "mobile:readonly")]
    MobileReadonly,
    #[serde(rename = "qa:node")]
    QaNode,
    #[serde(rename = "desktop:attach")]
    DesktopAttach,
    #[serde(other)]
    Unknown,
}

impl MobileScope {
    /// Canonical wire string for this mobile pairing scope.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::MobileStandard => "mobile:standard",
            Self::MobileReadonly => "mobile:readonly",
            Self::QaNode => "qa:node",
            Self::DesktopAttach => "desktop:attach",
            Self::Unknown => "mobile:standard",
        }
    }

    /// Human-readable Korean label for UI badges and selectors.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::MobileStandard => "표준 접근",
            Self::MobileReadonly => "읽기 전용",
            Self::QaNode => "QA 노드",
            Self::DesktopAttach => "데스크톱 연결",
            Self::Unknown => "알 수 없음",
        }
    }

    /// Plain Korean sentence describing what a phone paired with this scope can do.
    pub fn description_ko(self) -> &'static str {
        match self {
            Self::MobileReadonly => "이 휴대폰에서 조회만 할 수 있어요",
            Self::MobileStandard | Self::Unknown => "이 휴대폰에서 조회·승인할 수 있어요",
            Self::QaNode => "이 기기에서 QA 작업을 실행할 수 있어요",
            Self::DesktopAttach => "이 기기에서 데스크톱에 연결할 수 있어요",
        }
    }

    /// Maps a pairing scope wire string onto the two mobile scopes using the SAS normalization rule.
    pub fn from_pair_scope(raw: Option<&str>) -> Self {
        if normalize_pair_scope(raw) == PAIR_SCOPE_READONLY {
            Self::MobileReadonly
        } else {
            Self::MobileStandard
        }
    }
}

const PAIR_SCOPE_READONLY: &str = "mobile:readonly";
const PAIR_SCOPE_STANDARD: &str = "mobile:standard";
const PAIR_SAS_PREIMAGE_PREFIX: &str = "af-pair-sas-v1";
const PAIR_SAS_SEPARATOR: &str = " \u{2014} ";

/// Normalizes a pairing host to lowercase `scheme://host[:port]` without trailing `/` or default port.
pub fn normalize_pair_host(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(parsed) = Url::parse(trimmed)
        && let Some(host) = parsed.host_str()
    {
        let scheme = parsed.scheme().to_ascii_lowercase();
        let host_lower = host.to_ascii_lowercase();
        return match parsed.port() {
            Some(port) => format!("{scheme}://{host_lower}:{port}"),
            None => format!("{scheme}://{host_lower}"),
        };
    }
    let lowered = trimmed.to_ascii_lowercase();
    let without_slash = lowered.trim_end_matches('/');
    let without_default_port = if without_slash.starts_with("https://") {
        without_slash.strip_suffix(":443")
    } else if without_slash.starts_with("http://") {
        without_slash.strip_suffix(":80")
    } else {
        None
    };
    without_default_port.unwrap_or(without_slash).to_string()
}

/// Normalizes a pairing scope to `mobile:readonly` on exact match, otherwise `mobile:standard`.
pub fn normalize_pair_scope(raw: Option<&str>) -> &'static str {
    match raw {
        Some(PAIR_SCOPE_READONLY) => PAIR_SCOPE_READONLY,
        _ => PAIR_SCOPE_STANDARD,
    }
}

/// Derives the cross-platform 6-character pairing comparison code formatted as `ABC — DEF`.
pub fn pair_verification_code(code: &str, host: &str, env: &str, scope: Option<&str>) -> String {
    let preimage = format!(
        "{PAIR_SAS_PREIMAGE_PREFIX}|{}|{}|{}|{}",
        code.trim(),
        normalize_pair_host(host),
        env.trim(),
        normalize_pair_scope(scope)
    );
    let digest = sha256(preimage.as_bytes());
    let hex = format!("{:02X}{:02X}{:02X}", digest[0], digest[1], digest[2]);
    format!("{}{PAIR_SAS_SEPARATOR}{}", &hex[..3], &hex[3..])
}

/// Pairing fields carried by a server-issued canonical `agentflow://pair` URI.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct PairUriFields {
    pub host: String,
    pub code: String,
    pub env: String,
    pub scope: Option<String>,
    pub expires_at_ms: Option<i64>,
}

impl fmt::Debug for PairUriFields {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PairUriFields")
            .field("host", &self.host)
            .field("code", &"[REDACTED]")
            .field("env", &self.env)
            .field("scope", &self.scope)
            .field("expires_at_ms", &self.expires_at_ms)
            .finish()
    }
}

impl PairUriFields {
    /// Parses an `agentflow://pair?...` URI, returning `None` unless it carries a host and code.
    pub fn parse(pair_uri: &str) -> Option<Self> {
        let parsed = Url::parse(pair_uri.trim()).ok()?;
        if parsed.scheme() != "agentflow" || parsed.host_str() != Some("pair") {
            return None;
        }
        let mut fields = Self::default();
        for (key, value) in parsed.query_pairs() {
            match key.as_ref() {
                "host" => fields.host = value.into_owned(),
                "code" => fields.code = value.into_owned(),
                "env" => fields.env = value.into_owned(),
                "scope" => fields.scope = Some(value.into_owned()),
                "expiresAt" => fields.expires_at_ms = value.trim().parse().ok(),
                _ => {}
            }
        }
        if fields.host.trim().is_empty() || fields.code.trim().is_empty() {
            return None;
        }
        Some(fields)
    }

    /// Returns the normalized mobile scope encoded in the URI.
    pub fn mobile_scope(&self) -> MobileScope {
        MobileScope::from_pair_scope(self.scope.as_deref())
    }

    /// Returns the server-provided comparison code when present, otherwise derives it locally.
    pub fn resolve_verification_code(&self, server_code: Option<&str>) -> String {
        server_code
            .map(str::trim)
            .filter(|code| !code.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                pair_verification_code(&self.code, &self.host, &self.env, self.scope.as_deref())
            })
    }
}

const SHA256_ROUND_CONSTANTS: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const SHA256_INITIAL_STATE: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

fn sha256(message: &[u8]) -> [u8; 32] {
    let bit_len = (message.len() as u64).wrapping_mul(8);
    let mut padded = message.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let mut state = SHA256_INITIAL_STATE;
    for block in padded.as_chunks::<64>().0 {
        sha256_compress(&mut state, block);
    }
    let mut digest = [0u8; 32];
    for (out, word) in digest.as_chunks_mut::<4>().0.iter_mut().zip(state) {
        out.copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn sha256_compress(state: &mut [u32; 8], block: &[u8]) {
    let mut schedule = [0u32; 64];
    for (word, bytes) in schedule.iter_mut().zip(block.as_chunks::<4>().0) {
        *word = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]);
    }
    for i in 16..64 {
        let s0 = schedule[i - 15].rotate_right(7)
            ^ schedule[i - 15].rotate_right(18)
            ^ (schedule[i - 15] >> 3);
        let s1 = schedule[i - 2].rotate_right(17)
            ^ schedule[i - 2].rotate_right(19)
            ^ (schedule[i - 2] >> 10);
        schedule[i] = schedule[i - 16]
            .wrapping_add(s0)
            .wrapping_add(schedule[i - 7])
            .wrapping_add(s1);
    }

    let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = *state;
    for (round_constant, word) in SHA256_ROUND_CONSTANTS.iter().zip(schedule) {
        let big_s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
        let choose = (e & f) ^ (!e & g);
        let temp1 = h
            .wrapping_add(big_s1)
            .wrapping_add(choose)
            .wrapping_add(*round_constant)
            .wrapping_add(word);
        let big_s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
        let majority = (a & b) ^ (a & c) ^ (b & c);
        let temp2 = big_s0.wrapping_add(majority);
        h = g;
        g = f;
        f = e;
        e = d.wrapping_add(temp1);
        d = c;
        c = b;
        b = a;
        a = temp1.wrapping_add(temp2);
    }
    for (slot, value) in state.iter_mut().zip([a, b, c, d, e, f, g, h]) {
        *slot = slot.wrapping_add(value);
    }
}

/// Network address category advertised by the server.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkAddressKind {
    #[default]
    Local,
    Lan,
    Vpn,
    #[serde(other)]
    Unknown,
}

impl NetworkAddressKind {
    /// Human-readable Korean label for this address category.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Local => "이 컴퓨터",
            Self::Lan => "로컬 네트워크",
            Self::Vpn => "VPN",
            Self::Unknown => "기타",
        }
    }
}

/// Reachable host address candidate returned by `GET /api/network`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkAddress {
    #[serde(default)]
    pub kind: NetworkAddressKind,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub interface_name: Option<String>,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub url: String,
}

/// Paired or signed-in remote device record returned by `GET /api/network`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDevice {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub bound_host: Option<String>,
    #[serde(default)]
    pub address: Option<String>,
    #[serde(default)]
    pub created_at: String,
    #[serde(default, alias = "last_seen_at")]
    pub last_seen_at: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default, alias = "is_current")]
    pub current: bool,
    #[serde(default)]
    pub biometric_key_registered: bool,
}

/// Active HTTP listener binding mode.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkListeningMode {
    #[default]
    Loopback,
    Network,
    #[serde(other)]
    Unknown,
}

/// Network access and paired-device status returned by `GET /api/network`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkStatus {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default, alias = "hasPassword")]
    pub password_set: bool,
    #[serde(default)]
    pub password_set_at: Option<String>,
    #[serde(default)]
    pub listening: NetworkListeningMode,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub addresses: Vec<NetworkAddress>,
    #[serde(default)]
    pub candidates: Vec<NetworkAddress>,
    #[serde(default)]
    pub devices: Vec<RemoteDevice>,
    #[serde(default)]
    pub remote: bool,
}

/// Request payload for `PUT /api/network`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetNetworkAccessRequest {
    pub enabled: bool,
}

/// Request payload for `POST /api/network/password`.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum SetNetworkPasswordRequest {
    Password { password: String },
    Generate { generate: bool },
}

impl fmt::Debug for SetNetworkPasswordRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Password { .. } => f
                .debug_struct("SetNetworkPasswordRequest::Password")
                .field("password", &"[REDACTED]")
                .finish(),
            Self::Generate { generate } => f
                .debug_struct("SetNetworkPasswordRequest::Generate")
                .field("generate", generate)
                .finish(),
        }
    }
}

/// Response payload for `POST /api/network/password`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetNetworkPasswordResponse {
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub has_password: Option<bool>,
    #[serde(default)]
    pub status: Option<NetworkStatus>,
    #[serde(default)]
    pub generated: Option<String>,
}

impl fmt::Debug for SetNetworkPasswordResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SetNetworkPasswordResponse")
            .field("ok", &self.ok)
            .field("has_password", &self.has_password)
            .field("status", &self.status)
            .field("generated", &self.generated.as_ref().map(|_| "[REDACTED]"))
            .finish()
    }
}

/// Request payload for `POST /api/network/mobile-pair`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobilePairRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scope: Option<MobileScope>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub allow_loopback: Option<bool>,
}

/// Candidate ingress URL returned in a mobile pairing response.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobilePairCandidate {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub base_url: String,
}

/// Response payload for `GET` and `POST /api/network/mobile-pair`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MobilePairResponse {
    #[serde(default)]
    pub recommended_base_url: String,
    #[serde(default)]
    pub pair_uri: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub environment_id: String,
    #[serde(default)]
    pub loopback_only: Option<bool>,
    #[serde(default)]
    pub tailscale_https_enabled: Option<bool>,
    #[serde(default)]
    pub tailscale_dns_name: Option<String>,
    #[serde(default)]
    pub candidates: Vec<MobilePairCandidate>,
    #[serde(default)]
    pub verification_code: Option<String>,
    #[serde(default)]
    pub verification_version: Option<u32>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub host: Option<String>,
}

impl fmt::Debug for MobilePairResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("MobilePairResponse")
            .field("recommended_base_url", &self.recommended_base_url)
            .field("pair_uri", &"[REDACTED]")
            .field("code", &"[REDACTED]")
            .field("expires_at", &self.expires_at)
            .field("environment_id", &self.environment_id)
            .field("loopback_only", &self.loopback_only)
            .field("tailscale_https_enabled", &self.tailscale_https_enabled)
            .field("tailscale_dns_name", &self.tailscale_dns_name)
            .field("candidates", &self.candidates)
            .field("verification_code", &self.verification_code)
            .field("verification_version", &self.verification_version)
            .field("scope", &self.scope)
            .field("host", &self.host)
            .finish()
    }
}

/// Operational state of Tailscale Serve mobile ingress.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TailscaleServeState {
    #[default]
    Disabled,
    Checking,
    ServeReady,
    PairingOpen,
    PairedActive,
    Degraded,
    #[serde(other)]
    Unknown,
}

impl TailscaleServeState {
    /// Human-readable Korean status badge label.
    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Disabled => "꺼짐",
            Self::Checking => "확인 중…",
            Self::ServeReady => "Mac에서 Tailscale Serve 실행 중",
            Self::PairingOpen => "QR 스캔 대기 중",
            Self::PairedActive => "휴대폰 연결 확인됨",
            Self::Degraded => "성능 저하",
            Self::Unknown => "상태 미상",
        }
    }
}

/// Active Tailscale pairing grant summary inside [`TailscaleStatus`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleActivePairing {
    #[serde(default)]
    pub pair_id: String,
    #[serde(default)]
    pub scope: MobileScope,
    #[serde(default)]
    pub expires_at: String,
}

/// Structured Tailscale error metadata inside [`TailscaleStatus`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleLastError {
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub message: String,
}

/// Status response returned by `GET /api/network/tailscale` and enable/disable mutations.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleStatus {
    #[serde(default)]
    pub feature_enabled: bool,
    #[serde(default)]
    pub available: Option<bool>,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub state: TailscaleServeState,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub dns_name: Option<String>,
    #[serde(default)]
    pub magic_dns_name: Option<String>,
    #[serde(default = "default_serve_port")]
    pub serve_port: u16,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub ts_ingress_port: Option<u16>,
    #[serde(default)]
    pub tailscale_ips: Vec<String>,
    #[serde(default)]
    pub https_serve_enabled: Option<bool>,
    #[serde(default)]
    pub active_pairing: Option<TailscaleActivePairing>,
    #[serde(default)]
    pub paired_device_count: u32,
    #[serde(default)]
    pub last_error: Option<TailscaleLastError>,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
}

impl TailscaleStatus {
    /// Returns whether Tailscale mobile ingress is available on this host.
    pub fn is_available(&self) -> bool {
        self.available.unwrap_or(self.feature_enabled)
    }
}

/// Local Tailscale VPN CLI probe returned by `GET /api/network/tailscale/probe`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleVpnProbe {
    #[serde(default)]
    pub installed: bool,
    #[serde(default)]
    pub connected: bool,
    #[serde(default)]
    pub running: Option<bool>,
    #[serde(default)]
    pub available: Option<bool>,
    #[serde(default)]
    pub host: Option<String>,
    #[serde(default)]
    pub dns_name: Option<String>,
    #[serde(default)]
    pub backend_state: String,
    #[serde(default)]
    pub magic_dns_name: Option<String>,
    #[serde(default)]
    pub tailscale_ipv4: Option<String>,
    #[serde(default)]
    pub tailscale_ips: Vec<String>,
    #[serde(default)]
    pub tailnet_name: Option<String>,
    #[serde(default)]
    pub https_serve_enabled: bool,
    #[serde(default)]
    pub peer_count: u32,
    #[serde(default)]
    pub online_peer_count: u32,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_code: Option<String>,
    #[serde(default)]
    pub error_message: Option<String>,
}

/// Request payload for `POST /api/network/tailscale/enable`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscaleEnableRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub serve_port: Option<u16>,
}

/// Request payload for `POST /api/network/tailscale/pair`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscalePairRequest {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub scope: MobileScope,
}

/// Response payload for `POST /api/network/tailscale/pair`.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TailscalePairResponse {
    #[serde(default)]
    pub pair_id: String,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub qr_uri: String,
    #[serde(default)]
    pub pair_uri: Option<String>,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub scope: MobileScope,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub ok: Option<bool>,
    #[serde(default)]
    pub enabled: Option<bool>,
    #[serde(default)]
    pub verification_code: Option<String>,
    #[serde(default)]
    pub verification_version: Option<u32>,
}

impl fmt::Debug for TailscalePairResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TailscalePairResponse")
            .field("pair_id", &self.pair_id)
            .field("code", &"[REDACTED]")
            .field("qr_uri", &"[REDACTED]")
            .field("pair_uri", &self.pair_uri.as_ref().map(|_| "[REDACTED]"))
            .field("base_url", &self.base_url)
            .field("scope", &self.scope)
            .field("host", &self.host)
            .field("expires_at", &self.expires_at)
            .field("ok", &self.ok)
            .field("enabled", &self.enabled)
            .field("verification_code", &self.verification_code)
            .field("verification_version", &self.verification_version)
            .finish()
    }
}

/// Response returned by `DELETE /api/network/devices` and `DELETE /api/network/devices/{id}`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceRevokeResponse {
    #[serde(default)]
    pub ok: bool,
    #[serde(default)]
    pub revoked: Option<bool>,
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub devices: Option<Vec<RemoteDevice>>,
}

/// Returns the server-issued canonical `agentflow://pair` URI of a Tailscale pairing response.
///
/// The URI is never reassembled on the desktop: the QR payload and the copied link must be
/// byte-identical to what the server issued, so a missing or malformed `pairUri` yields `None`.
pub fn build_mobile_pair_deeplink(pairing: &TailscalePairResponse) -> Option<String> {
    let pair_uri = pairing.pair_uri.as_deref()?.trim();
    PairUriFields::parse(pair_uri)?;
    Some(pair_uri.to_string())
}

fn is_valid_device_id(device_id: &str) -> bool {
    !device_id.is_empty()
        && device_id != "."
        && device_id != ".."
        && device_id.len() <= 128
        && device_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
}

impl DeskClient {
    async fn network_send_json<B, T>(
        &self,
        method: Method,
        url: Url,
        body: Option<&B>,
    ) -> Result<T, DeskError>
    where
        B: Serialize + ?Sized,
        T: serde::de::DeserializeOwned,
    {
        let mut req = self.authorized_request(method, url)?;
        if let Some(payload) = body {
            req = req.json(payload);
        }
        let resp = req
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(resp).await
    }

    /// Fetches network access status and paired remote devices (`GET /api/network`).
    pub async fn get_network_status(&self) -> Result<NetworkStatus, DeskError> {
        let url = self.config().http_url("api/network")?;
        self.network_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Enables or disables network access (`PUT /api/network`).
    pub async fn set_network_enabled(&self, enabled: bool) -> Result<NetworkStatus, DeskError> {
        let url = self.config().http_url("api/network")?;
        let body = SetNetworkAccessRequest { enabled };
        self.network_send_json(Method::PUT, url, Some(&body)).await
    }

    /// Sets or generates the network access password (`POST /api/network/password`).
    pub async fn set_network_password(
        &self,
        req: &SetNetworkPasswordRequest,
    ) -> Result<SetNetworkPasswordResponse, DeskError> {
        let url = self.config().http_url("api/network/password")?;
        self.network_send_json(Method::POST, url, Some(req)).await
    }

    /// Issues a single-use mobile pairing code and QR URI (`POST /api/network/mobile-pair`).
    pub async fn issue_mobile_pair(
        &self,
        scope: Option<MobileScope>,
    ) -> Result<MobilePairResponse, DeskError> {
        let url = self.config().http_url("api/network/mobile-pair")?;
        let body = MobilePairRequest {
            scope,
            allow_loopback: None,
        };
        self.network_send_json(Method::POST, url, Some(&body)).await
    }

    pub async fn issue_mobile_pair_with_loopback(
        &self,
        scope: Option<MobileScope>,
        allow_loopback: bool,
    ) -> Result<MobilePairResponse, DeskError> {
        let url = self.config().http_url("api/network/mobile-pair")?;
        let body = MobilePairRequest {
            scope,
            allow_loopback: Some(allow_loopback),
        };
        self.network_send_json(Method::POST, url, Some(&body)).await
    }

    /// Fetches Tailscale mobile ingress status (`GET /api/network/tailscale`).
    pub async fn get_tailscale_status(&self) -> Result<TailscaleStatus, DeskError> {
        let url = self.config().http_url("api/network/tailscale")?;
        self.network_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Probes local Tailscale VPN status (`GET /api/network/tailscale/probe`).
    pub async fn probe_tailscale_vpn(&self) -> Result<TailscaleVpnProbe, DeskError> {
        let url = self.config().http_url("api/network/tailscale/probe")?;
        self.network_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }

    /// Enables Tailscale mobile ingress (`POST /api/network/tailscale/enable`).
    pub async fn enable_tailscale(
        &self,
        req: Option<&TailscaleEnableRequest>,
    ) -> Result<TailscaleStatus, DeskError> {
        let url = self.config().http_url("api/network/tailscale/enable")?;
        let fallback = TailscaleEnableRequest::default();
        self.network_send_json(Method::POST, url, Some(req.unwrap_or(&fallback)))
            .await
    }

    /// Disables Tailscale mobile ingress (`POST /api/network/tailscale/disable`).
    pub async fn disable_tailscale(&self) -> Result<TailscaleStatus, DeskError> {
        let url = self.config().http_url("api/network/tailscale/disable")?;
        let empty = serde_json::json!({});
        self.network_send_json(Method::POST, url, Some(&empty))
            .await
    }

    /// Issues a Tailscale mobile pairing QR payload (`POST /api/network/tailscale/pair`).
    pub async fn pair_tailscale(
        &self,
        req: &TailscalePairRequest,
    ) -> Result<TailscalePairResponse, DeskError> {
        let url = self.config().http_url("api/network/tailscale/pair")?;
        self.network_send_json(Method::POST, url, Some(req)).await
    }

    /// Revokes one paired remote device (`DELETE /api/network/devices/{id}`).
    pub async fn revoke_network_device(
        &self,
        device_id: &str,
    ) -> Result<DeviceRevokeResponse, DeskError> {
        let trimmed = device_id.trim();
        if !is_valid_device_id(trimmed) {
            return Err(DeskError::InvalidConfig(
                "invalid network device id".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/network/devices")?;
        url.path_segments_mut()
            .map_err(|_| DeskError::InvalidConfig("invalid devices url".to_string()))?
            .push(trimmed);
        self.network_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }

    /// Revokes all paired remote devices (`DELETE /api/network/devices`).
    pub async fn revoke_all_network_devices(&self) -> Result<DeviceRevokeResponse, DeskError> {
        let url = self.config().http_url("api/network/devices")?;
        self.network_send_json(Method::DELETE, url, Option::<&()>::None)
            .await
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn deserializes_af_desk_server_network_and_device_payloads() {
        let raw = json!({
            "enabled": false,
            "port": 4317,
            "hasPassword": true,
            "devices": [
                {
                    "id": "dev-1",
                    "label": "My iPhone",
                    "platform": "ios",
                    "scope": "mobile:standard",
                    "boundHost": "127.0.0.1:4317",
                    "createdAt": "2026-11-30T00:00:00.000Z",
                    "last_seen_at": "2026-11-30T00:05:00.000Z",
                    "expiresAt": "2026-12-30T00:00:00.000Z",
                    "is_current": false,
                    "biometricKeyRegistered": true
                }
            ]
        });
        let status: NetworkStatus = serde_json::from_value(raw).expect("parse network status");
        assert!(!status.enabled);
        assert!(status.password_set);
        assert_eq!(status.port, 4317);
        assert_eq!(status.devices.len(), 1);
        assert_eq!(status.devices[0].id, "dev-1");
        assert_eq!(status.devices[0].last_seen_at, "2026-11-30T00:05:00.000Z");
        assert!(status.devices[0].biometric_key_registered);
        assert!(!status.devices[0].current);
    }

    #[test]
    fn deserializes_full_network_and_tailscale_contract_payloads() {
        let raw = json!({
            "enabled": true,
            "passwordSet": true,
            "passwordSetAt": "2026-11-29T12:00:00.000Z",
            "listening": "network",
            "port": 4317,
            "addresses": [
                {
                    "kind": "lan",
                    "label": "Wi-Fi",
                    "interfaceName": "en0",
                    "host": "192.168.1.20",
                    "url": "http://192.168.1.20:4317"
                }
            ],
            "candidates": [],
            "devices": [
                {
                    "id": "dev-web",
                    "label": "Mozilla/5.0 (iPhone)",
                    "address": "tailscale-serve",
                    "createdAt": "2026-11-29T10:00:00.000Z",
                    "lastSeenAt": "2026-11-29T11:00:00.000Z",
                    "expiresAt": "2027-02-27T10:00:00.000Z",
                    "current": true
                }
            ],
            "remote": false
        });
        let status: NetworkStatus = serde_json::from_value(raw).expect("parse full status");
        assert!(status.enabled);
        assert_eq!(status.listening, NetworkListeningMode::Network);
        assert_eq!(status.addresses[0].kind, NetworkAddressKind::Lan);
        assert!(status.devices[0].current);

        let ts_raw = json!({
            "featureEnabled": true,
            "state": "pairing_open",
            "enabled": true,
            "host": "desk.tailnet.ts.net",
            "dnsName": "desk.tailnet.ts.net",
            "magicDnsName": "desk.tailnet.ts.net",
            "servePort": 443,
            "baseUrl": "https://desk.tailnet.ts.net",
            "tsIngressPort": 4319,
            "tailscaleIps": ["100.64.0.9"],
            "httpsServeEnabled": true,
            "activePairing": {
                "pairId": "pair-1",
                "scope": "mobile:readonly",
                "expiresAt": "2026-11-30T00:02:00.000Z"
            },
            "pairedDeviceCount": 1,
            "lastError": null
        });
        let ts: TailscaleStatus = serde_json::from_value(ts_raw).expect("parse tailscale status");
        assert!(ts.is_available());
        assert_eq!(ts.state, TailscaleServeState::PairingOpen);
        assert_eq!(ts.host.as_deref(), Some("desk.tailnet.ts.net"));
        assert_eq!(ts.dns_name.as_deref(), Some("desk.tailnet.ts.net"));
        assert_eq!(ts.https_serve_enabled, Some(true));
        assert_eq!(ts.tailscale_ips, vec!["100.64.0.9".to_string()]);
        assert_eq!(
            ts.active_pairing.as_ref().map(|p| p.scope),
            Some(MobileScope::MobileReadonly)
        );
    }

    #[test]
    fn deserializes_af_desk_server_tailscale_stub_probe_and_mobile_pair_response() {
        let ts_stub: TailscaleStatus =
            serde_json::from_value(json!({ "enabled": false, "available": false }))
                .expect("parse af-desk-server tailscale stub");
        assert!(!ts_stub.enabled);
        assert!(!ts_stub.is_available());
        assert_eq!(ts_stub.serve_port, 443);
        assert_eq!(ts_stub.https_serve_enabled, None);

        let probe_raw = json!({
            "available": true,
            "running": false,
            "dnsName": "desk.tailnet.ts.net",
            "host": "desk.tailnet.ts.net",
            "tailscaleIps": ["100.64.0.9"],
            "httpsServeEnabled": false,
            "errorCode": "tailscale_https_disabled",
            "errorMessage": "HTTPS certificates disabled"
        });
        let probe: TailscaleVpnProbe =
            serde_json::from_value(probe_raw).expect("parse tailscale probe");
        assert_eq!(probe.available, Some(true));
        assert_eq!(probe.running, Some(false));
        assert_eq!(probe.dns_name.as_deref(), Some("desk.tailnet.ts.net"));
        assert!(!probe.https_serve_enabled);
        assert_eq!(
            probe.error_code.as_deref(),
            Some("tailscale_https_disabled")
        );
        assert_eq!(
            probe.error_message.as_deref(),
            Some("HTTPS certificates disabled")
        );

        let pair_raw = json!({
            "recommendedBaseUrl": "http://127.0.0.1:4317",
            "pairUri": "agentflow://pair?host=http%3A%2F%2F127.0.0.1%3A4317&code=afp_secret&env=env-1&version=0.7.10",
            "code": "afp_secret",
            "expiresAt": "2026-11-30T00:05:00.000Z",
            "environmentId": "env-1",
            "loopbackOnly": true,
            "tailscaleHttpsEnabled": false,
            "tailscaleDnsName": "desk.tailnet.ts.net",
            "candidates": [{ "kind": "local", "baseUrl": "http://127.0.0.1:4317" }]
        });
        let pair: MobilePairResponse =
            serde_json::from_value(pair_raw).expect("parse mobile pair response");
        assert_eq!(pair.recommended_base_url, "http://127.0.0.1:4317");
        assert_eq!(pair.environment_id, "env-1");
        assert_eq!(pair.loopback_only, Some(true));
        assert_eq!(pair.tailscale_https_enabled, Some(false));
        assert_eq!(
            pair.tailscale_dns_name.as_deref(),
            Some("desk.tailnet.ts.net")
        );
        assert_eq!(pair.candidates.len(), 1);
        let debug_str = format!("{pair:?}");
        assert!(!debug_str.contains("afp_secret"));
        assert!(debug_str.contains("[REDACTED]"));
    }

    #[test]
    fn mobile_pairing_deeplink_is_server_canonical_and_device_id_is_validated() {
        let canonical = "agentflow://pair?host=https%3A%2F%2Fdesk.ts.net&code=afp_abc&env=env-9&version=0.1.0&scope=mobile%3Astandard&expiresAt=1764460800000";
        let mut ts_pair = TailscalePairResponse {
            pair_id: "pair-1".to_string(),
            code: "afp_abc".to_string(),
            qr_uri: "afdesk-pair://v1?url=https%3A%2F%2Fdesk.ts.net&code=afp_abc&env=env-9"
                .to_string(),
            pair_uri: Some(format!("  {canonical} ")),
            base_url: Some("https://desk.ts.net".to_string()),
            scope: MobileScope::MobileStandard,
            host: "desk.ts.net".to_string(),
            expires_at: "2026-11-30T00:05:00.000Z".to_string(),
            ..TailscalePairResponse::default()
        };
        assert_eq!(
            build_mobile_pair_deeplink(&ts_pair).as_deref(),
            Some(canonical)
        );
        ts_pair.pair_uri = None;
        assert_eq!(build_mobile_pair_deeplink(&ts_pair), None);
        ts_pair.pair_uri = Some(ts_pair.qr_uri.clone());
        assert_eq!(build_mobile_pair_deeplink(&ts_pair), None);
        assert!(is_valid_device_id("dev_123-abc"));
        assert!(!is_valid_device_id(""));
        assert!(!is_valid_device_id("../etc"));
    }

    #[test]
    fn mobile_pairing_sha256_matches_fips_180_4_reference_vectors() {
        let hex = |bytes: [u8; 32]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        assert_eq!(
            hex(sha256(b"")),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            hex(sha256(b"abc")),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            hex(sha256(
                b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq"
            )),
            "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
        );
        assert_eq!(
            hex(sha256(&[b'a'; 1000])),
            "41edece42d63e8d9bf515a9ba6932e1c20cbc9f5a5d134645adb5db1b9737ea3"
        );
    }

    #[test]
    fn mobile_pairing_sas_matches_cross_platform_golden_vector() {
        assert_eq!(
            pair_verification_code(
                "afp_test_0123456789abcdef",
                "https://macbookpro.tail64535c.ts.net",
                "env-test-1",
                Some("mobile:standard"),
            ),
            "9ED \u{2014} CA4"
        );
        for host in [
            "HTTPS://MacBookPro.tail64535c.ts.net/",
            "https://macbookpro.tail64535c.ts.net:443",
            " https://macbookpro.tail64535c.ts.net:443/ ",
        ] {
            assert_eq!(
                pair_verification_code("  afp_test_0123456789abcdef ", host, " env-test-1 ", None,),
                "9ED \u{2014} CA4",
                "host variant {host} must normalize to the golden preimage"
            );
        }
        assert_eq!(
            pair_verification_code(
                "afp_test_0123456789abcdef",
                "https://macbookpro.tail64535c.ts.net",
                "env-test-1",
                Some("mobile:rw"),
            ),
            "9ED \u{2014} CA4"
        );
        assert_ne!(
            pair_verification_code(
                "afp_test_0123456789abcdef",
                "https://macbookpro.tail64535c.ts.net",
                "env-test-1",
                Some("mobile:readonly"),
            ),
            "9ED \u{2014} CA4"
        );
        assert_eq!(
            normalize_pair_host("http://127.0.0.1:80/"),
            "http://127.0.0.1"
        );
        assert_eq!(
            normalize_pair_host("http://127.0.0.1:4317"),
            "http://127.0.0.1:4317"
        );
        assert_eq!(
            normalize_pair_host("https://desk.ts.net:80"),
            "https://desk.ts.net:80"
        );
        assert_eq!(
            normalize_pair_scope(Some("mobile:readonly")),
            "mobile:readonly"
        );
        assert_eq!(
            normalize_pair_scope(Some("MOBILE:READONLY")),
            "mobile:standard"
        );
        assert_eq!(normalize_pair_scope(None), "mobile:standard");
    }

    #[test]
    fn mobile_pairing_uri_fields_parse_and_prefer_server_verification_code() {
        let uri = "agentflow://pair?host=https%3A%2F%2Fmacbookpro.tail64535c.ts.net&code=afp_test_0123456789abcdef&env=env-test-1&version=0.1.0&scope=mobile%3Astandard&expiresAt=1764460800000";
        let fields = PairUriFields::parse(uri).expect("parse canonical pair uri");
        assert_eq!(fields.host, "https://macbookpro.tail64535c.ts.net");
        assert_eq!(fields.env, "env-test-1");
        assert_eq!(fields.scope.as_deref(), Some("mobile:standard"));
        assert_eq!(fields.expires_at_ms, Some(1_764_460_800_000));
        assert_eq!(fields.mobile_scope(), MobileScope::MobileStandard);
        assert_eq!(fields.resolve_verification_code(None), "9ED \u{2014} CA4");
        assert_eq!(
            fields.resolve_verification_code(Some("   ")),
            "9ED \u{2014} CA4"
        );
        assert_eq!(
            fields.resolve_verification_code(Some(" 0AB \u{2014} CDE ")),
            "0AB \u{2014} CDE"
        );
        assert!(!format!("{fields:?}").contains("afp_test"));

        assert!(PairUriFields::parse("afdesk-pair://v1?url=https%3A%2F%2Fx&code=afp_x").is_none());
        assert!(PairUriFields::parse("agentflow://pair?host=https%3A%2F%2Fx").is_none());
        assert!(PairUriFields::parse("agentflow://pair?code=afp_x").is_none());
        assert_eq!(
            PairUriFields::parse("agentflow://pair?host=h&code=c&scope=mobile%3Areadonly")
                .map(|f| f.mobile_scope()),
            Some(MobileScope::MobileReadonly)
        );
    }

    #[test]
    fn mobile_pairing_responses_deserialize_verification_code_and_request_omits_loopback() {
        let pair: MobilePairResponse = serde_json::from_value(json!({
            "pairUri": "agentflow://pair?host=https%3A%2F%2Fd.ts.net&code=afp_x&env=e",
            "code": "afp_x",
            "verificationCode": "1A2 \u{2014} B3C",
            "verificationVersion": 1,
            "scope": "mobile:standard",
            "host": "https://d.ts.net"
        }))
        .expect("parse mobile pair with verification code");
        assert_eq!(pair.verification_code.as_deref(), Some("1A2 \u{2014} B3C"));
        assert_eq!(pair.verification_version, Some(1));
        assert_eq!(pair.scope.as_deref(), Some("mobile:standard"));
        let legacy: MobilePairResponse =
            serde_json::from_value(json!({ "code": "afp_x" })).expect("parse legacy");
        assert_eq!(legacy.verification_code, None);

        let ts: TailscalePairResponse = serde_json::from_value(json!({
            "code": "afp_y",
            "verificationCode": "DEF \u{2014} 012"
        }))
        .expect("parse tailscale pair with verification code");
        assert_eq!(ts.verification_code.as_deref(), Some("DEF \u{2014} 012"));

        let default_body = serde_json::to_value(MobilePairRequest {
            scope: Some(MobileScope::MobileStandard),
            allow_loopback: None,
        })
        .expect("serialize default request");
        assert_eq!(default_body, json!({ "scope": "mobile:standard" }));
        let simulator_body = serde_json::to_value(MobilePairRequest {
            scope: None,
            allow_loopback: Some(true),
        })
        .expect("serialize simulator request");
        assert_eq!(simulator_body, json!({ "allowLoopback": true }));
    }

    #[test]
    fn mobile_pairing_serve_state_labels_never_claim_phone_connection_before_pairing() {
        assert_eq!(
            TailscaleServeState::ServeReady.label_ko(),
            "Mac에서 Tailscale Serve 실행 중"
        );
        assert_eq!(
            TailscaleServeState::PairedActive.label_ko(),
            "휴대폰 연결 확인됨"
        );
        for state in [
            TailscaleServeState::ServeReady,
            TailscaleServeState::PairingOpen,
        ] {
            assert!(!state.label_ko().contains("휴대폰 연결"));
            assert!(!state.label_ko().contains("연결 준비됨"));
        }
        assert_eq!(
            MobileScope::MobileStandard.description_ko(),
            "이 휴대폰에서 조회·승인할 수 있어요"
        );
    }

    #[test]
    fn network_status_roundtrips_remote_listening_addresses_and_candidates() {
        let raw = json!({
            "enabled": false,
            "port": 4317,
            "hasPassword": false,
            "listening": "loopback",
            "addresses": [
                {
                    "kind": "local",
                    "label": "이 컴퓨터",
                    "interfaceName": null,
                    "host": "127.0.0.1",
                    "url": "http://127.0.0.1:4317"
                }
            ],
            "candidates": [
                {
                    "kind": "local",
                    "label": "이 컴퓨터",
                    "interfaceName": null,
                    "host": "127.0.0.1",
                    "url": "http://127.0.0.1:4317"
                },
                {
                    "kind": "vpn",
                    "label": "Tailscale Serve",
                    "interfaceName": "tailscale",
                    "host": "desk.tailnet.ts.net",
                    "url": "https://desk.tailnet.ts.net"
                }
            ],
            "devices": [],
            "remote": true
        });
        let status: NetworkStatus = serde_json::from_value(raw).expect("parse network status");
        assert!(status.remote);
        assert_eq!(status.listening, NetworkListeningMode::Loopback);
        assert_eq!(status.addresses.len(), 1);
        assert_eq!(status.candidates.len(), 2);
        assert_eq!(status.candidates[1].kind, NetworkAddressKind::Vpn);
    }
}
