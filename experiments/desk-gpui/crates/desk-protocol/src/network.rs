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
            Self::ServeReady => "준비됨",
            Self::PairingOpen => "페어링 열림",
            Self::PairedActive => "페어링됨",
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

/// Constructs an `agentflow://pair?...` deep link from a Tailscale pairing response.
pub fn build_mobile_pair_deeplink(
    pairing: &TailscalePairResponse,
    base_url: Option<&str>,
    server_version: &str,
) -> Option<String> {
    if pairing.code.trim().is_empty() || pairing.host.trim().is_empty() {
        return None;
    }
    let host = base_url
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("https://{}", pairing.host));
    let env = Url::parse(&pairing.qr_uri).ok().and_then(|parsed| {
        parsed
            .query_pairs()
            .find(|(k, _)| k == "env")
            .map(|(_, v)| v.into_owned())
    });
    let mut uri = Url::parse("agentflow://pair").ok()?;
    {
        let mut pairs = uri.query_pairs_mut();
        pairs
            .append_pair("host", &host)
            .append_pair("tailscaleHost", &host)
            .append_pair("code", &pairing.code)
            .append_pair("scope", pairing.scope.as_str())
            .append_pair("version", server_version)
            .append_pair("agUiTemplate", "/api/ag-ui/bots/{botId}/stream");
        if let Some(env_id) = env.as_deref().filter(|s| !s.is_empty()) {
            pairs.append_pair("env", env_id);
        }
    }
    Some(uri.to_string())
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
        let body = MobilePairRequest { scope };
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
        assert_eq!(probe.error_code.as_deref(), Some("tailscale_https_disabled"));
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
    fn builds_deeplink_and_validates_device_id() {
        let ts_pair = TailscalePairResponse {
            pair_id: "pair-1".to_string(),
            code: "afp_abc".to_string(),
            qr_uri: "afdesk-pair://v1?url=https%3A%2F%2Fdesk.ts.net&code=afp_abc&env=env-9"
                .to_string(),
            pair_uri: Some("agentflow://pair?host=https%3A%2F%2Fdesk.ts.net&code=afp_abc".to_string()),
            base_url: Some("https://desk.ts.net".to_string()),
            scope: MobileScope::MobileStandard,
            host: "desk.ts.net".to_string(),
            expires_at: "2026-11-30T00:05:00.000Z".to_string(),
            ok: None,
            enabled: None,
        };
        let deeplink = build_mobile_pair_deeplink(
            &ts_pair,
            Some("https://desk.ts.net"),
            "0.7.10",
        )
        .expect("deeplink");
        assert!(deeplink.starts_with("agentflow://pair?"));
        assert!(deeplink.contains("code=afp_abc"));
        assert!(deeplink.contains("env=env-9"));
        assert!(is_valid_device_id("dev_123-abc"));
        assert!(!is_valid_device_id(""));
        assert!(!is_valid_device_id("../etc"));
    }
}
