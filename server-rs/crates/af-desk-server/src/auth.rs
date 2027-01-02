use std::collections::HashSet;
use std::net::IpAddr;
use std::time::Instant;

use bytes::Bytes;
use futures_util::{Stream, StreamExt};
use http::header::{
    ACCEPT, ACCESS_CONTROL_ALLOW_CREDENTIALS, ACCESS_CONTROL_ALLOW_ORIGIN, AUTHORIZATION,
    CACHE_CONTROL, CONTENT_TYPE, COOKIE, HOST, LOCATION, ORIGIN, REFERRER_POLICY, SET_COOKIE,
    UPGRADE,
};
use http::request::Parts;
use http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use subtle::ConstantTimeEq;
use tokio::sync::watch;

use crate::routes_wave0::json_error_opts;

const FORBIDDEN_LOCAL_PROXY_HEADERS: &[&str] = &[
    "tailscale-user-login",
    "tailscale-user-name",
    "tailscale-user-profile-pic",
    "x-forwarded-for",
    "x-forwarded-host",
    "x-forwarded-proto",
];

const PUBLIC_PATHS: &[&str] = &["/api/health", "/mcp", "/.well-known/afdesk/environment"];

const PWA_FILES: &[&str] = &[
    "/manifest.webmanifest",
    "/favicon.svg",
    "/apple-touch-icon.png",
    "/favicon-16x16.png",
    "/favicon-32x32.png",
    "/favicon-48x48.png",
    "/favicon-180x180.png",
    "/icons/icon-192.png",
    "/icons/icon-512.png",
    "/icons/maskable-192.png",
    "/icons/maskable-512.png",
];

const AUTH_PATHS: &[&str] = &[
    "/api/auth/status",
    "/api/auth/sign-out",
    "/api/auth/pair/exchange",
];

const UNAUTHORIZED_PAGE: &str = "<!doctype html><html><head><meta charset=\"utf-8\"><title>Nara</title>\n<style>body{font-family:system-ui,sans-serif;background:#0b0d10;color:#e6e8eb;display:grid;place-items:center;height:100vh;margin:0}\nmain{max-width:28rem;text-align:center}code{background:#1b1f24;padding:.15rem .4rem;border-radius:.3rem}</style></head>\n<body><main><h1>Nara is locked</h1><p>Open Nara from the desktop app or run <code>npx agentflow</code> to get an authenticated link.</p></main></body></html>";

#[derive(Debug, Clone)]
pub struct AuthConfig {
    pub token: String,
    pub port: u16,
    pub ui_host: String,
    pub allowed_origins: HashSet<String>,
}

fn encode_lower_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}

pub fn generate_ui_host() -> String {
    let mut bytes = [0u8; 16];
    if getrandom::fill(&mut bytes).is_ok() {
        return format!("af{}.localhost", encode_lower_hex(&bytes));
    }
    format!("af{}.localhost", uuid::Uuid::new_v4().simple())
}

impl AuthConfig {
    pub fn new(token: String, port: u16, extra_origins: &[String]) -> Self {
        let ui_host = generate_ui_host();
        let mut allowed_origins: HashSet<String> = [
            format!("http://127.0.0.1:{port}"),
            format!("http://localhost:{port}"),
            format!("http://[::1]:{port}"),
            format!("http://{ui_host}:{port}"),
        ]
        .into_iter()
        .collect();
        if port == 80 {
            allowed_origins.insert("http://127.0.0.1".to_string());
            allowed_origins.insert("http://localhost".to_string());
            allowed_origins.insert("http://[::1]".to_string());
            allowed_origins.insert(format!("http://{ui_host}"));
        }
        for origin in extra_origins {
            let trimmed = origin.trim();
            if !trimmed.is_empty() && trimmed != "*" {
                allowed_origins.insert(trimmed.to_string());
            }
        }
        Self {
            token,
            port,
            ui_host,
            allowed_origins,
        }
    }

    pub fn ui_authority(&self) -> String {
        if self.port == 80 {
            self.ui_host.clone()
        } else {
            format!("{}:{}", self.ui_host, self.port)
        }
    }

    pub fn ui_base_url(&self) -> String {
        format!("http://{}:{}", self.ui_host, self.port)
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn ui_launch_url(&self) -> String {
        format!(
            "{}/?token={}",
            self.ui_base_url(),
            encode_uri_component(&self.token)
        )
    }

    pub fn is_active_ui_host(&self, normalized_host: &str) -> bool {
        normalized_host.eq_ignore_ascii_case(&self.ui_authority())
    }

    pub fn cookie_name(&self) -> String {
        format!("codeden_token_{}", self.port)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedAttachSession {
    pub session_id: String,
    pub label: String,
    pub bound_origin: String,
    pub bound_host: String,
    pub expires_at: Instant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CallerIdentity {
    pub permission_scope: String,
    pub device_id: Option<String>,
    pub connection_id: Option<String>,
    pub connection_generation: Option<u64>,
    pub label: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedMobileDevice {
    pub session_id: String,
    pub label: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MobileDeviceVerifyError {
    Unauthorized,
    InvalidScope,
}

pub fn verified_mobile_device_for_caller(
    actor: &str,
    bearer_token: Option<&str>,
    verify: impl FnOnce(&str) -> Option<crate::http_primitives::VerifiedMobileSession>,
) -> Result<Option<VerifiedMobileDevice>, MobileDeviceVerifyError> {
    if !actor.starts_with("mobile:") {
        return Ok(None);
    }
    let token = bearer_token.ok_or(MobileDeviceVerifyError::Unauthorized)?;
    let session = verify(token).ok_or(MobileDeviceVerifyError::Unauthorized)?;
    if !crate::http_primitives::is_valid_mobile_scope(&session.scope) {
        return Err(MobileDeviceVerifyError::InvalidScope);
    }
    Ok(Some(VerifiedMobileDevice {
        session_id: session.session_id,
        label: session.label,
    }))
}

pub fn verified_mobile_device_for_ingress(
    ingress_mode: &IngressMode,
    actor: &str,
    bearer_token: Option<&str>,
    verify: impl FnOnce(&str) -> Option<crate::http_primitives::VerifiedMobileSession>,
) -> Result<Option<VerifiedMobileDevice>, MobileDeviceVerifyError> {
    if !actor.starts_with("mobile:") {
        return Ok(None);
    }
    if let IngressMode::EncryptedRemote { session } = ingress_mode {
        let identity = session.caller_identity();
        if identity.permission_scope != actor
            || !crate::http_primitives::is_valid_mobile_scope(&identity.permission_scope)
        {
            return Err(MobileDeviceVerifyError::InvalidScope);
        }
        let device_id = identity
            .device_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .ok_or(MobileDeviceVerifyError::Unauthorized)?
            .to_owned();
        let label = identity.label.unwrap_or_else(|| device_id.clone());
        return Ok(Some(VerifiedMobileDevice {
            session_id: device_id,
            label,
        }));
    }
    verified_mobile_device_for_caller(actor, bearer_token, verify)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionEndReason {
    Revoked,
    Expired,
}

#[derive(Clone)]
pub struct SessionSubscription {
    active: watch::Receiver<bool>,
    scope_version: Option<watch::Receiver<u64>>,
    expires_at: Instant,
}

impl SessionSubscription {
    pub fn new(active: watch::Receiver<bool>, expires_at: Instant) -> Self {
        Self {
            active,
            scope_version: None,
            expires_at,
        }
    }

    pub fn with_scope_version(mut self, scope_version: watch::Receiver<u64>) -> Self {
        self.scope_version = Some(scope_version);
        self
    }

    pub async fn wait_scope_changed(&mut self) -> bool {
        match self.scope_version.as_mut() {
            Some(rx) => rx.changed().await.is_ok(),
            None => std::future::pending().await,
        }
    }

    pub async fn wait_revoked(&mut self) -> SessionEndReason {
        let deadline = tokio::time::Instant::from_std(self.expires_at);
        tokio::select! {
            _ = self.active.wait_for(|active| !*active) => {
                if self.expires_at <= Instant::now() {
                    SessionEndReason::Expired
                } else {
                    SessionEndReason::Revoked
                }
            }
            _ = tokio::time::sleep_until(deadline) => SessionEndReason::Expired,
        }
    }

    pub fn end_reason(&self) -> Option<SessionEndReason> {
        if self.expires_at <= Instant::now() {
            Some(SessionEndReason::Expired)
        } else if !*self.active.borrow() {
            Some(SessionEndReason::Revoked)
        } else {
            None
        }
    }

    pub fn is_active(&self) -> bool {
        self.end_reason().is_none()
    }

    pub fn guard<S: Stream + Unpin>(self, mut stream: S) -> impl Stream<Item = S::Item> {
        let mut revoked = self.active.clone();
        let deadline = tokio::time::Instant::from_std(self.expires_at);
        futures_util::stream::poll_fn(move |cx| {
            let active = self.active.borrow();
            if !*active || self.expires_at <= Instant::now() {
                return std::task::Poll::Ready(None);
            }
            stream.poll_next_unpin(cx)
        })
        .take_until(async move {
            tokio::select! {
                _ = revoked.wait_for(|active| !*active) => {}
                _ = tokio::time::sleep_until(deadline) => {}
            }
        })
    }
}

#[derive(Clone)]
pub struct ReadonlyMobileDenial;

pub enum AuthDecision {
    Allow {
        set_cookie: Option<String>,
        strip_query_token: bool,
        resolved_path: String,
        decoded_path: String,
        attach_session: Option<VerifiedAttachSession>,
        actor: String,
    },
    ProxyOnly {
        strip_query_token: bool,
        resolved_path: String,
    },
    Respond(Response<Full<Bytes>>),
}

pub fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => {
            v6.is_loopback()
                || v6
                    .to_ipv4_mapped()
                    .is_some_and(|mapped| mapped.is_loopback())
        }
    }
}

pub fn is_valid_csp_host(host: &str) -> bool {
    !host.is_empty()
        && host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'[' | b']' | b':'))
}

pub fn ui_content_security_policy(host: Option<&str>) -> String {
    let sockets = match host {
        Some(h) if is_valid_csp_host(h) => format!(" ws://{h} wss://{h}"),
        _ => String::new(),
    };
    format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; font-src 'self' data:; media-src 'self' data: blob:; connect-src 'self'{sockets}; worker-src 'self' blob:; object-src 'none'; base-uri 'self'; form-action 'self'; frame-ancestors 'none'"
    )
}

fn is_wildcard_origin_value(raw: &str) -> bool {
    raw.split(',').any(|part| part.trim() == "*")
}

pub fn has_wildcard_cors_with_credentials(headers: &HeaderMap) -> bool {
    let has_wildcard_origin = headers
        .get_all(ACCESS_CONTROL_ALLOW_ORIGIN)
        .iter()
        .any(|val| val.to_str().ok().is_some_and(is_wildcard_origin_value));
    if !has_wildcard_origin {
        return false;
    }
    headers
        .get_all(ACCESS_CONTROL_ALLOW_CREDENTIALS)
        .iter()
        .any(|val| {
            val.to_str()
                .ok()
                .is_some_and(|s| s.trim().eq_ignore_ascii_case("true"))
        })
}

pub fn strip_invalid_cors_wildcard_credentials(headers: &mut HeaderMap) -> bool {
    if !has_wildcard_cors_with_credentials(headers) {
        return false;
    }
    headers.remove(ACCESS_CONTROL_ALLOW_CREDENTIALS);
    headers.remove(ACCESS_CONTROL_ALLOW_ORIGIN);
    true
}

pub fn enforce_cors_credentials_guard<B>(mut response: Response<B>) -> Response<B> {
    strip_invalid_cors_wildcard_credentials(response.headers_mut());
    response
}

pub fn with_csp_header<B>(mut response: Response<B>, raw_host: Option<&str>) -> Response<B> {
    strip_invalid_cors_wildcard_credentials(response.headers_mut());
    let csp_name = HeaderName::from_static("content-security-policy");
    if !response.headers().contains_key(&csp_name) {
        let csp = ui_content_security_policy(raw_host);
        if let Ok(val) = HeaderValue::from_str(&csp) {
            response.headers_mut().insert(csp_name, val);
        }
    }
    if !response.headers().contains_key(REFERRER_POLICY) {
        response
            .headers_mut()
            .insert(REFERRER_POLICY, HeaderValue::from_static("no-referrer"));
    }
    response
}

pub fn has_non_empty_upgrade_bytes(val: &[u8]) -> bool {
    val.iter().any(|b| !b.is_ascii_whitespace())
}

pub fn has_upgrade_header_values<'a, I>(values: I) -> bool
where
    I: IntoIterator<Item = &'a [u8]>,
{
    let mut count = 0usize;
    for val in values {
        count += 1;
        if count >= 2 || has_non_empty_upgrade_bytes(val) {
            return true;
        }
    }
    false
}

pub fn has_upgrade_header(parts: &Parts) -> bool {
    has_upgrade_header_values(
        parts
            .headers
            .get_all(UPGRADE)
            .iter()
            .map(HeaderValue::as_bytes),
    )
}

fn trim_http_header_ws(raw: &str) -> &str {
    raw.trim_matches(|c: char| matches!(c, ' ' | '\t' | '\r' | '\n'))
}

pub fn first_host_header(headers: &HeaderMap) -> Option<String> {
    headers
        .get(HOST)
        .and_then(|val| val.to_str().ok())
        .map(|raw| trim_http_header_ws(raw).to_string())
}

pub fn joined_host_header(headers: &HeaderMap) -> Option<String> {
    let mut values = Vec::new();
    for val in headers.get_all(HOST) {
        let Ok(raw) = val.to_str() else {
            return None;
        };
        values.push(trim_http_header_ws(raw));
    }
    if values.is_empty() {
        None
    } else {
        Some(values.join(", "))
    }
}

pub type WsTicketVerifier<'a> = &'a dyn Fn(&str) -> bool;
pub type LiveSurfaceTicketVerifier<'a> =
    &'a dyn Fn(&str, &str, Option<&str>, Option<&str>) -> Option<String>;
pub type CdsBearerVerifier<'a> = &'a dyn Fn(&str, &str) -> Option<String>;
pub type AttachCookieVerifier<'a> = &'a dyn Fn(&str) -> Option<VerifiedAttachSession>;
pub type MobileAccountManagementVerifier<'a> = &'a dyn Fn() -> bool;
pub type EncryptedRemoteCheckVerifier<'a> =
    &'a dyn Fn(
        &crate::encrypted_remote_ingress::VerifiedRemoteSession,
        &Method,
    ) -> Result<(), crate::encrypted_remote_ingress::RemoteIngressError>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum IngressMode {
    #[default]
    Local,
    SshAttach {
        attach_port: u16,
    },
    TailscaleServe {
        host: String,
    },
    EncryptedRemote {
        session: crate::encrypted_remote_ingress::VerifiedRemoteSession,
    },
}

#[derive(Default, Clone, Copy)]
pub struct AuthVerifiers<'a> {
    pub ws_ticket: Option<WsTicketVerifier<'a>>,
    pub live_surface_ticket: Option<LiveSurfaceTicketVerifier<'a>>,
    pub cds_bearer: Option<CdsBearerVerifier<'a>>,
    pub attach_cookie: Option<AttachCookieVerifier<'a>>,
    pub mobile_account_management: Option<MobileAccountManagementVerifier<'a>>,
    pub encrypted_remote_check: Option<EncryptedRemoteCheckVerifier<'a>>,
}

#[cfg(any(test, feature = "test-support"))]
pub fn authorize_request(
    parts: &Parts,
    peer_ip: IpAddr,
    config: &AuthConfig,
    has_upstream: bool,
) -> AuthDecision {
    authorize_request_with_mode(parts, peer_ip, config, has_upstream, &IngressMode::Local)
}

pub fn authorize_request_with_mode(
    parts: &Parts,
    peer_ip: IpAddr,
    config: &AuthConfig,
    has_upstream: bool,
    ingress_mode: &IngressMode,
) -> AuthDecision {
    authorize_request_with_verifiers_and_mode(
        parts,
        Some(peer_ip),
        config,
        has_upstream,
        AuthVerifiers::default(),
        ingress_mode,
    )
}

pub fn authorize_request_with_verifiers_and_mode(
    parts: &Parts,
    peer_ip: Option<IpAddr>,
    config: &AuthConfig,
    has_upstream: bool,
    verifiers: AuthVerifiers<'_>,
    ingress_mode: &IngressMode,
) -> AuthDecision {
    let skip_csp = has_upgrade_header(parts);
    if let IngressMode::EncryptedRemote { session } = ingress_mode {
        return crate::encrypted_remote_ingress::authorize_encrypted_remote_http_request(
            parts,
            session,
            verifiers.encrypted_remote_check,
            skip_csp,
        );
    }

    let is_ws_upgrade = crate::proxy::is_websocket_upgrade(&parts.headers);
    let raw_host_owned = if is_ws_upgrade {
        first_host_header(&parts.headers)
    } else {
        joined_host_header(&parts.headers)
    };
    let raw_host_header = raw_host_owned.as_deref();

    if !peer_ip.is_some_and(is_loopback_ip) {
        return AuthDecision::Respond(text_response(
            StatusCode::FORBIDDEN,
            "Network access is off",
            raw_host_header,
            skip_csp,
        ));
    }

    let standard_ingress = match ingress_mode {
        IngressMode::SshAttach { attach_port } => {
            return authorize_ssh_attach_request(
                parts,
                is_ws_upgrade,
                raw_host_header,
                skip_csp,
                verifiers,
                *attach_port,
            );
        }
        IngressMode::EncryptedRemote { .. } => unreachable!(),
        IngressMode::Local => StandardIngress::Local,
        IngressMode::TailscaleServe { host } => StandardIngress::TailscaleServe { host },
    };

    if matches!(standard_ingress, StandardIngress::Local) {
        for name in FORBIDDEN_LOCAL_PROXY_HEADERS {
            if parts.headers.contains_key(*name) {
                return AuthDecision::Respond(text_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden proxy header",
                    raw_host_header,
                    skip_csp,
                ));
            }
        }
    }

    let raw_host = raw_host_header.unwrap_or("");
    let (normalized_host, is_active_ui_host) = match standard_ingress {
        StandardIngress::Local => {
            let norm = normalize_host_header(raw_host);
            let host_name = hostname_of(&norm);
            let active_ui = config.is_active_ui_host(&norm);
            if norm.is_empty() || (!is_loopback_host(&host_name) && !active_ui) {
                return AuthDecision::Respond(text_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden host",
                    raw_host_header,
                    skip_csp,
                ));
            }
            (norm, active_ui)
        }
        StandardIngress::TailscaleServe {
            host: expected_host,
        } => {
            let norm = normalize_host_header_with_default_port(raw_host, 443);
            let norm_expected = normalize_host_header_with_default_port(expected_host, 443);
            if norm.is_empty() || norm_expected.is_empty() || norm != norm_expected {
                return AuthDecision::Respond(text_response(
                    StatusCode::FORBIDDEN,
                    "Forbidden host",
                    raw_host_header,
                    skip_csp,
                ));
            }
            (norm, false)
        }
    };

    let mut origin_values = Vec::new();
    for origin_val in parts.headers.get_all(ORIGIN) {
        let Ok(origin) = origin_val.to_str() else {
            return AuthDecision::Respond(text_response(
                StatusCode::FORBIDDEN,
                "Forbidden origin",
                raw_host_header,
                skip_csp,
            ));
        };
        origin_values.push(origin);
    }
    if !origin_values.is_empty() {
        let joined = origin_values.join(", ");
        match standard_ingress {
            StandardIngress::Local => {
                if !joined.is_empty()
                    && (is_wildcard_origin_value(&joined)
                        || !config.allowed_origins.contains(&joined))
                {
                    return AuthDecision::Respond(text_response(
                        StatusCode::FORBIDDEN,
                        "Forbidden origin",
                        raw_host_header,
                        skip_csp,
                    ));
                }
            }
            StandardIngress::TailscaleServe {
                host: expected_host,
            } => {
                let norm_expected = normalize_host_header_with_default_port(expected_host, 443);
                let expected_origin = format!("https://{norm_expected}");
                if !joined.eq_ignore_ascii_case(&expected_origin) {
                    return AuthDecision::Respond(text_response(
                        StatusCode::FORBIDDEN,
                        "Forbidden origin",
                        raw_host_header,
                        skip_csp,
                    ));
                }
            }
        }
    }

    let resolved_path = resolve_pathname(parts.uri.path());
    let decoded_path = decode_hono_path(&resolved_path);
    let has_query_token = extract_query_param(parts.uri.query(), "token").is_some();

    if matches!(standard_ingress, StandardIngress::TailscaleServe { .. }) {
        if matches_path_prefix(&decoded_path, "/mcp")
            || matches_path_prefix(&decoded_path, "/runner")
        {
            return AuthDecision::Respond(text_response(
                StatusCode::NOT_FOUND,
                "Not found",
                raw_host_header,
                skip_csp,
            ));
        }
        if decoded_path == "/api/auth/device/issue" {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "local_ingress_required",
                "Device code issuance is restricted to the local ingress.",
                raw_host_header,
                skip_csp,
            ));
        }
        if decoded_path == "/api/auth/device/exchange" {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "ssh_attach_ingress_required",
                "Device code exchange is only accepted on the ssh-attach ingress.",
                raw_host_header,
                skip_csp,
            ));
        }
    }

    let bearer_header = extract_bearer_header(parts, is_ws_upgrade);
    let is_cds_bearer = matches!(
        bearer_header,
        BearerHeader::Present(Some(ref bearer)) if bearer.starts_with("cds_")
    );

    if decoded_path == "/ws/live-surface" {
        if has_upstream {
            return AuthDecision::ProxyOnly {
                strip_query_token: true,
                resolved_path,
            };
        }
        let ticket = extract_query_param(parts.uri.query(), "ticket");
        let surface_id = extract_query_param(parts.uri.query(), "surfaceId");
        let request_host = match standard_ingress {
            StandardIngress::TailscaleServe { .. } => Some(normalized_host.as_str()),
            StandardIngress::Local => raw_host_header,
        };
        let request_origin = origin_values.first().copied();
        if let (Some(ticket), Some(surface_id)) = (ticket, surface_id)
            && let Some(actor) = verifiers
                .live_surface_ticket
                .and_then(|verify| verify(&ticket, &surface_id, request_host, request_origin))
        {
            return AuthDecision::Allow {
                set_cookie: None,
                strip_query_token: true,
                resolved_path,
                decoded_path,
                attach_session: None,
                actor,
            };
        }
        return AuthDecision::Respond(json_error_opts(
            StatusCode::UNAUTHORIZED,
            af_protocol::live_surface::LIVE_SURFACE_ERROR_TICKET_INVALID,
            "Missing or invalid live surface ticket.",
            raw_host_header,
            skip_csp,
        ));
    }

    if decoded_path == "/ws"
        && let Some(ticket) = extract_query_param(parts.uri.query(), "ticket")
    {
        if has_upstream {
            return AuthDecision::ProxyOnly {
                strip_query_token: has_query_token,
                resolved_path,
            };
        }
        if verifiers.ws_ticket.is_some_and(|verify| verify(&ticket)) {
            return AuthDecision::Allow {
                set_cookie: None,
                strip_query_token: true,
                resolved_path,
                decoded_path,
                attach_session: None,
                actor: "ws_ticket:authenticated".to_string(),
            };
        }
        return AuthDecision::Respond(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "sign_in_required",
            "Missing or invalid WebSocket ticket.",
            raw_host_header,
            skip_csp,
        ));
    }

    let is_unauth_allowed_path = match standard_ingress {
        StandardIngress::Local => {
            PUBLIC_PATHS.contains(&decoded_path.as_str())
                || PWA_FILES.contains(&decoded_path.as_str())
                || AUTH_PATHS.contains(&decoded_path.as_str())
        }
        StandardIngress::TailscaleServe { .. } => matches!(
            decoded_path.as_str(),
            "/api/health"
                | "/.well-known/afdesk/environment"
                | "/api/auth/pair/exchange"
                | "/api/auth/status"
        ),
    };

    if is_unauth_allowed_path {
        if is_cds_bearer && has_upstream {
            return AuthDecision::ProxyOnly {
                strip_query_token: has_query_token,
                resolved_path,
            };
        }
        return AuthDecision::Allow {
            set_cookie: None,
            strip_query_token: false,
            resolved_path,
            decoded_path,
            attach_session: None,
            actor: "anonymous".to_string(),
        };
    }

    if matches!(ingress_mode, IngressMode::Local)
        && let Some(query_token) = extract_query_param(parts.uri.query(), "token")
    {
        if !tokens_equal(&query_token, &config.token) {
            return AuthDecision::Respond(text_response(
                StatusCode::UNAUTHORIZED,
                "Invalid token",
                raw_host_header,
                skip_csp,
            ));
        }
        let is_ui_navigation = parts.method == Method::GET
            && !decoded_path.starts_with("/api/")
            && decoded_path != "/ws"
            && !decoded_path.starts_with("/ws/")
            && !is_ws_upgrade;
        if !is_active_ui_host {
            if is_ui_navigation {
                let location = build_ui_redirect_location(
                    &config.ui_authority(),
                    &resolved_path,
                    parts.uri.query(),
                );
                let builder = Response::builder()
                    .status(StatusCode::FOUND)
                    .header(LOCATION, location)
                    .header(CACHE_CONTROL, "no-store");
                if let Ok(resp) = builder.body(Full::new(Bytes::new())) {
                    return AuthDecision::Respond(if skip_csp {
                        enforce_cors_credentials_guard(resp)
                    } else {
                        with_csp_header(resp, raw_host_header)
                    });
                }
                return AuthDecision::Respond(text_response(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Internal server error",
                    raw_host_header,
                    skip_csp,
                ));
            }
            if is_session_todos_request_denied(parts.uri.path(), &decoded_path) {
                return AuthDecision::Respond(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "Malformed session todos path.",
                    raw_host_header,
                    skip_csp,
                ));
            }
            return AuthDecision::Allow {
                set_cookie: None,
                strip_query_token: false,
                resolved_path,
                decoded_path,
                attach_session: None,
                actor: "desktop_owner:local-human".to_string(),
            };
        }
        let cookie_header = format!(
            "{}={}; Path=/; HttpOnly; SameSite=Strict",
            config.cookie_name(),
            encode_uri_component(&config.token)
        );
        if is_ui_navigation {
            let normalized_path = normalize_redirect_path(&resolved_path);
            let location = strip_query_param(&normalized_path, parts.uri.query(), "token");
            let builder = Response::builder()
                .status(StatusCode::FOUND)
                .header(LOCATION, location)
                .header(SET_COOKIE, cookie_header)
                .header(CACHE_CONTROL, "no-store");
            if let Ok(resp) = builder.body(Full::new(Bytes::new())) {
                return AuthDecision::Respond(if skip_csp {
                    enforce_cors_credentials_guard(resp)
                } else {
                    with_csp_header(resp, raw_host_header)
                });
            }
            return AuthDecision::Respond(text_response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Internal server error",
                raw_host_header,
                skip_csp,
            ));
        }
        if is_session_todos_request_denied(parts.uri.path(), &decoded_path) {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Malformed session todos path.",
                raw_host_header,
                skip_csp,
            ));
        }
        return AuthDecision::Allow {
            set_cookie: Some(cookie_header),
            strip_query_token: false,
            resolved_path,
            decoded_path,
            attach_session: None,
            actor: "desktop_owner:local-human".to_string(),
        };
    }

    if is_cds_bearer {
        if has_upstream {
            if matches_path_prefix(&decoded_path, "/ws/pty")
                || is_session_todos_request_denied(parts.uri.path(), &decoded_path)
            {
                return AuthDecision::Respond(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden",
                    "This endpoint is not permitted for this mobile session.",
                    raw_host_header,
                    skip_csp,
                ));
            }
            return AuthDecision::ProxyOnly {
                strip_query_token: false,
                resolved_path,
            };
        }
        if let BearerHeader::Present(Some(ref bearer)) = bearer_header
            && let Some(scope) = verifiers
                .cds_bearer
                .and_then(|verify| verify(bearer, &normalized_host))
        {
            let allow_mobile_account_management = scope == "mobile:standard"
                && matches_path_prefix(&decoded_path, "/api/provider-accounts")
                && verifiers.mobile_account_management.is_some_and(|f| f());
            if is_cds_denied_path_with_flags(
                &parts.method,
                &decoded_path,
                &scope,
                allow_mobile_account_management,
            ) || is_session_todos_request_denied(parts.uri.path(), &decoded_path)
            {
                let (code, message) = if scope == "qa:node" {
                    (
                        "forbidden",
                        "This endpoint is not permitted for a qa:node session.",
                    )
                } else if scope == "mobile:readonly"
                    && is_live_surface_mutation_path(&parts.method, &decoded_path)
                {
                    (
                        "forbidden",
                        "Read-only mobile sessions cannot control live surfaces.",
                    )
                } else if scope == "mobile:readonly"
                    && is_bot_result_checklist_mutation_path(&parts.method, &decoded_path)
                {
                    (
                        "readonly_forbidden",
                        "Read-only mobile sessions cannot modify bot result checklists.",
                    )
                } else if is_provider_account_login_command_path(&decoded_path) {
                    (
                        "forbidden",
                        "Provider login must be started on the host machine.",
                    )
                } else {
                    (
                        "forbidden",
                        "This endpoint is not permitted for this mobile session.",
                    )
                };
                let mut denial = json_error_opts(
                    StatusCode::FORBIDDEN,
                    code,
                    message,
                    raw_host_header,
                    skip_csp,
                );
                if scope == "mobile:readonly" {
                    denial.extensions_mut().insert(ReadonlyMobileDenial);
                }
                return AuthDecision::Respond(denial);
            }
            return AuthDecision::Allow {
                set_cookie: None,
                strip_query_token: false,
                resolved_path,
                decoded_path,
                attach_session: None,
                actor: scope,
            };
        }
        return AuthDecision::Respond(unauthorized_response(parts, raw_host_header, skip_csp));
    }

    if matches!(ingress_mode, IngressMode::TailscaleServe { .. }) {
        return AuthDecision::Respond(unauthorized_response(parts, raw_host_header, skip_csp));
    }

    match bearer_header {
        BearerHeader::Present(Some(bearer)) => {
            if tokens_equal(&bearer, &config.token) {
                if is_session_todos_request_denied(parts.uri.path(), &decoded_path) {
                    return AuthDecision::Respond(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden",
                        "Malformed session todos path.",
                        raw_host_header,
                        skip_csp,
                    ));
                }
                return AuthDecision::Allow {
                    set_cookie: None,
                    strip_query_token: false,
                    resolved_path,
                    decoded_path,
                    attach_session: None,
                    actor: "desktop_owner:local-human".to_string(),
                };
            }
        }
        BearerHeader::Present(None) => {}
        BearerHeader::Absent => {
            if is_active_ui_host
                && let Some(cookie_token) = extract_cookie_token(parts, &config.cookie_name())
                && tokens_equal(&cookie_token, &config.token)
            {
                if is_session_todos_request_denied(parts.uri.path(), &decoded_path) {
                    return AuthDecision::Respond(json_error_opts(
                        StatusCode::FORBIDDEN,
                        "forbidden",
                        "Malformed session todos path.",
                        raw_host_header,
                        skip_csp,
                    ));
                }
                return AuthDecision::Allow {
                    set_cookie: None,
                    strip_query_token: false,
                    resolved_path,
                    decoded_path,
                    attach_session: None,
                    actor: "desktop_owner:local-human".to_string(),
                };
            }
        }
    }

    AuthDecision::Respond(unauthorized_response(parts, raw_host_header, skip_csp))
}

#[derive(Clone, Copy)]
enum StandardIngress<'a> {
    Local,
    TailscaleServe { host: &'a str },
}

fn authorize_ssh_attach_request(
    parts: &Parts,
    is_ws_upgrade: bool,
    raw_host_header: Option<&str>,
    skip_csp: bool,
    verifiers: AuthVerifiers<'_>,
    attach_port: u16,
) -> AuthDecision {
    for name in FORBIDDEN_LOCAL_PROXY_HEADERS {
        if parts.headers.contains_key(*name) {
            return AuthDecision::Respond(text_response(
                StatusCode::FORBIDDEN,
                "Forbidden proxy header",
                raw_host_header,
                skip_csp,
            ));
        }
    }

    let raw_host = raw_host_header.unwrap_or("").trim();
    if !crate::ssh_attach::is_valid_ssh_attach_host(raw_host) {
        return AuthDecision::Respond(text_response(
            StatusCode::FORBIDDEN,
            "Forbidden host",
            raw_host_header,
            skip_csp,
        ));
    }

    let resolved_path = resolve_pathname(parts.uri.path());
    let decoded_path = decode_hono_path(&resolved_path);

    if is_ssh_attach_denied_path(&parts.method, &decoded_path)
        || is_session_todos_request_denied(parts.uri.path(), &decoded_path)
    {
        return AuthDecision::Respond(text_response(
            StatusCode::NOT_FOUND,
            "Not found",
            raw_host_header,
            skip_csp,
        ));
    }

    if decoded_path == "/api/auth/device/issue" {
        return AuthDecision::Respond(json_error_opts(
            StatusCode::FORBIDDEN,
            "local_ingress_required",
            "Device code issuance is restricted to the local ingress.",
            raw_host_header,
            skip_csp,
        ));
    }

    let origin = match extract_origin_header(parts) {
        Ok(val) => val,
        Err(()) => {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Forbidden origin",
                raw_host_header,
                skip_csp,
            ));
        }
    };

    if matches!(parts.method, Method::GET | Method::HEAD) && decoded_path == "/api/health" {
        if let Some(ref orig) = origin
            && !crate::ssh_attach::is_valid_ssh_attach_origin(orig)
        {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Forbidden origin",
                raw_host_header,
                skip_csp,
            ));
        }
        return AuthDecision::Allow {
            set_cookie: None,
            strip_query_token: false,
            resolved_path,
            decoded_path,
            attach_session: None,
            actor: "anonymous".to_string(),
        };
    }

    if parts.method == Method::POST && decoded_path == "/api/auth/device/exchange" {
        if has_install_token_credentials(parts) {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::UNAUTHORIZED,
                "sign_in_required",
                "Install token credentials are not accepted on ssh-attach ingress.",
                raw_host_header,
                skip_csp,
            ));
        }
        let Some(ref orig) = origin else {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Valid loopback Origin is required for desktop attach exchange.",
                raw_host_header,
                skip_csp,
            ));
        };
        if !crate::ssh_attach::is_valid_ssh_attach_origin(orig) {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Valid loopback Origin is required for desktop attach exchange.",
                raw_host_header,
                skip_csp,
            ));
        }
        return AuthDecision::Allow {
            set_cookie: None,
            strip_query_token: false,
            resolved_path,
            decoded_path,
            attach_session: None,
            actor: "anonymous".to_string(),
        };
    }

    if decoded_path == "/ws/live-surface" {
        let Some(ref orig) = origin else {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Origin is required for ssh-attach live surface WebSocket.",
                raw_host_header,
                skip_csp,
            ));
        };
        if !crate::ssh_attach::is_valid_ssh_attach_origin(orig) {
            return AuthDecision::Respond(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_origin",
                "Forbidden origin",
                raw_host_header,
                skip_csp,
            ));
        }
        let ticket = extract_query_param(parts.uri.query(), "ticket");
        let surface_id = extract_query_param(parts.uri.query(), "surfaceId");
        if let (Some(ticket), Some(surface_id)) = (ticket, surface_id)
            && let Some(actor) = verifiers
                .live_surface_ticket
                .and_then(|verify| verify(&ticket, &surface_id, None, Some(orig.as_str())))
        {
            return AuthDecision::Allow {
                set_cookie: None,
                strip_query_token: true,
                resolved_path,
                decoded_path,
                attach_session: None,
                actor,
            };
        }
        return AuthDecision::Respond(json_error_opts(
            StatusCode::UNAUTHORIZED,
            af_protocol::live_surface::LIVE_SURFACE_ERROR_TICKET_INVALID,
            "Missing or invalid live surface ticket.",
            raw_host_header,
            skip_csp,
        ));
    }

    let cookie_name = crate::ssh_attach::ssh_attach_cookie_name(attach_port);
    let session = extract_cookie_token(parts, &cookie_name)
        .and_then(|token| verifiers.attach_cookie.and_then(|verify| verify(&token)));
    let Some(session) = session else {
        return AuthDecision::Respond(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "sign_in_required",
            "Desktop attach session required",
            raw_host_header,
            skip_csp,
        ));
    };

    let is_ws = decoded_path == "/ws"
        || decoded_path.starts_with("/ws/")
        || is_ws_upgrade
        || has_upgrade_header(parts);
    let is_mutating = !matches!(parts.method, Method::GET | Method::HEAD);
    match origin.as_deref() {
        Some(orig) => {
            if orig != session.bound_origin {
                return AuthDecision::Respond(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden_origin",
                    "Origin does not match session bound origin.",
                    raw_host_header,
                    skip_csp,
                ));
            }
        }
        None => {
            if is_ws || is_mutating || raw_host != session.bound_host {
                return AuthDecision::Respond(json_error_opts(
                    StatusCode::FORBIDDEN,
                    "forbidden_origin",
                    "Origin does not match session bound origin.",
                    raw_host_header,
                    skip_csp,
                ));
            }
        }
    }

    let actor = format!("ssh_attach:{}", session.session_id);
    AuthDecision::Allow {
        set_cookie: None,
        strip_query_token: false,
        resolved_path,
        decoded_path,
        attach_session: Some(session),
        actor,
    }
}

fn extract_origin_header(parts: &Parts) -> Result<Option<String>, ()> {
    let mut values = Vec::new();
    for val in parts.headers.get_all(ORIGIN) {
        let s = val.to_str().map_err(|_| ())?;
        values.push(trim_http_header_ws(s));
    }
    if values.is_empty() {
        Ok(None)
    } else {
        Ok(Some(values.join(", ")))
    }
}

fn has_install_token_credentials(parts: &Parts) -> bool {
    if parts.headers.contains_key(AUTHORIZATION) {
        return true;
    }
    if extract_query_param(parts.uri.query(), "token").is_some() {
        return true;
    }
    for value in parts.headers.get_all(COOKIE) {
        for pair in value.as_bytes().split(|&b| b == b';') {
            let trimmed = trim_ascii_cookie_bytes(pair);
            if let Some(eq_idx) = trimmed.iter().position(|&b| b == b'=') {
                let name = trim_ascii_cookie_bytes(&trimmed[..eq_idx]);
                if name.starts_with(b"codeden_token_") {
                    return true;
                }
            }
        }
    }
    false
}

pub fn is_local_only_project_file_viewer_path(path: &str) -> bool {
    let parts: Vec<&str> = path.trim_end_matches('/').split('/').collect();
    matches!(
        parts.as_slice(),
        ["", "api", "projects", id, "files", sub, ..] if !id.is_empty() && !sub.is_empty()
    )
}

pub fn is_ssh_attach_denied_path(method: &Method, path: &str) -> bool {
    if matches_path_prefix(path, "/mcp")
        || matches_path_prefix(path, "/runner")
        || matches_path_prefix(path, "/ws/browser-host")
        || matches_path_prefix(path, "/api/qa-node")
        || matches_path_prefix(path, "/api/shutdown")
        || matches_path_prefix(path, "/api/secrets")
        || matches_path_prefix(path, "/api/network/password")
        || matches_path_prefix(path, "/api/files")
        || matches_path_prefix(path, "/api/directories")
        || matches_path_prefix(path, "/api/fs")
        || matches_path_prefix(path, "/api/lsp")
        || is_local_only_project_file_viewer_path(path)
    {
        return true;
    }
    (!matches!(*method, Method::GET | Method::HEAD) && path == "/api/network")
        || matches_path_prefix(path, "/api/network/devices")
}

pub fn is_cds_denied_path(method: &Method, path: &str, scope: &str) -> bool {
    is_cds_denied_path_with_flags(method, path, scope, false)
}

pub fn is_cds_denied_path_with_flags(
    method: &Method,
    path: &str,
    scope: &str,
    allow_mobile_account_management: bool,
) -> bool {
    let is_read = *method == Method::GET || *method == Method::HEAD;
    if scope == "qa:node" {
        let allowed =
            matches_path_prefix(path, "/api/qa-node") || (is_read && path == "/api/health");
        return !allowed;
    }
    if matches_path_prefix(path, "/api/qa-node")
        || matches_path_prefix(path, "/api/workers")
        || matches_path_prefix(path, "/api/cloud-web")
        || matches_path_prefix(path, "/api/remote-work")
        || matches_path_prefix(path, "/mcp")
        || matches_path_prefix(path, "/runner")
        || matches_path_prefix(path, "/ws/browser-host")
        || matches_path_prefix(path, "/ws/pty")
        || matches_path_prefix(path, "/api/network")
        || matches_path_prefix(path, "/api/secrets")
        || matches_path_prefix(path, "/api/shutdown")
        || matches_path_prefix(path, "/api/files")
        || is_local_only_project_file_viewer_path(path)
        || matches_path_prefix(path, "/api/agent-config")
        || (path.starts_with("/api/sessions/") && path.ends_with("/agent-config/loaded"))
        || matches_path_prefix(path, "/api/directories")
        || matches_path_prefix(path, "/api/fs")
        || matches_path_prefix(path, "/api/skills/sync/trust-key")
        || matches_path_prefix(path, "/api/bots/backups")
        || matches_path_prefix(path, "/api/external-bots")
        || matches_path_prefix(path, "/api/studios/backup")
        || matches_path_prefix(path, "/api/lsp")
        || matches_path_prefix(path, "/api/diagnostics/harness")
        || matches_path_prefix(path, "/api/updates/deployment")
        || is_provider_update_path(path)
        || is_provider_runtime_settings_path(path)
    {
        return true;
    }
    if !is_read && matches_path_prefix(path, "/api/provider-accounts") {
        let allowed_mgmt = scope == "mobile:standard" && allow_mobile_account_management;
        if !allowed_mgmt {
            return true;
        }
    }
    if is_provider_account_host_only_read_path(path) {
        let allowed_impact = scope == "mobile:standard"
            && allow_mobile_account_management
            && is_provider_account_impact_path(path);
        if !allowed_impact {
            return true;
        }
    }
    if !is_read && matches_path_prefix(path, "/api/setup") {
        return true;
    }
    if !is_read && matches_path_prefix(path, "/api/qa-evidence") {
        return true;
    }
    if !is_read && matches_path_prefix(path, "/api/channels/pairings") {
        return true;
    }
    if !is_read
        && !crate::phone_send::phone_may_send(method, path, scope)
        && (matches_path_prefix(path, "/api/connectors")
            || matches_path_prefix(path, "/api/channels/connectors")
            || matches_path_prefix(path, "/api/channels/tickets")
            || matches_path_prefix(path, "/api/channels/inbound"))
    {
        return true;
    }
    if matches_path_prefix(path, "/api/webhooks") {
        return true;
    }
    if !is_read && matches_path_prefix(path, "/api/mcp-marketplace") {
        return true;
    }
    if !is_read
        && (matches_path_prefix(path, "/api/bots/import")
            || matches_path_prefix(path, "/api/bots/packs")
            || matches_path_prefix(path, "/api/bots/templates"))
    {
        return true;
    }
    if scope == "mobile:readonly" && matches_path_prefix(path, "/ws/browser") {
        return true;
    }
    if scope == "mobile:readonly" && matches_path_prefix(path, "/api/recall/memories") {
        return true;
    }
    if scope == "mobile:readonly" && matches_path_prefix(path, "/api/personal-connections") {
        return true;
    }
    if scope == "mobile:readonly" {
        if is_session_todos_path_denied(path) || is_session_secret_requests_path(path) {
            return true;
        }
        let readonly_action = is_read
            || (*method == Method::POST && path == "/api/policy/evaluate")
            || (*method == Method::POST && is_live_surface_ticket_path(path))
            || (*method == Method::POST && is_session_diff_path(path))
            || matches!(
                path,
                "/api/auth/ws-ticket" | "/api/auth/sign-out" | "/api/auth/pair/exchange"
            )
            || (*method == Method::DELETE && path == "/api/mobile/devices/current")
            || (matches!(*method, Method::POST | Method::DELETE)
                && path == "/api/mobile/push-token");
        return !readonly_action;
    }
    scope != "mobile:standard" && scope != "mobile:readonly"
}

fn is_valid_single_session_segment(seg: &str) -> bool {
    if seg.is_empty() || seg == "." || seg == ".." {
        return false;
    }
    !seg.bytes()
        .any(|b| matches!(b, b'/' | b'\\' | b'?' | b'#' | b'%'))
}

fn is_canonical_session_todos_route(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    matches!(parts.as_slice(), [_, "todos"] | [_, "todos", "history"])
}

fn is_strict_raw_session_todos_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    match parts.as_slice() {
        [sid, "todos"] | [sid, "todos", "history"] => is_valid_single_session_segment(sid),
        _ => false,
    }
}

pub fn is_session_todos_request_denied(raw_path: &str, decoded_path: &str) -> bool {
    if is_canonical_session_todos_route(decoded_path) {
        return !is_strict_raw_session_todos_path(raw_path);
    }
    is_session_todos_path_denied(decoded_path) || is_session_todos_path_denied(raw_path)
}

fn is_todos_route_segment(seg: &str) -> bool {
    let lower = seg.to_ascii_lowercase();
    lower == "todos"
        || lower.starts_with("todos%2f")
        || lower.starts_with("todos%25")
        || lower.starts_with("todos%3f")
        || lower.starts_with("todos%23")
        || lower.starts_with("todos?")
        || lower.starts_with("todos#")
}

fn is_session_secret_requests_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    let lower = rest.to_ascii_lowercase();
    lower.contains("secret-requests")
}

fn is_session_todos_path_denied(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    if let Some(first) = parts.first() {
        let lower = first.to_ascii_lowercase();
        if lower.contains("%2ftodos") || lower.contains("%252ftodos") || lower.contains("%5ctodos")
        {
            return true;
        }
    }
    let matches_todos_route = match parts.as_slice() {
        [_, second, ..] if is_todos_route_segment(second) => true,
        [_, second, third, ..]
            if (second.is_empty() || is_single_dot(second) || is_double_dot(second))
                && is_todos_route_segment(third) =>
        {
            true
        }
        _ => false,
    };
    if !matches_todos_route {
        return false;
    }
    match parts.as_slice() {
        [sid, "todos"] | [sid, "todos", "history"] => !is_valid_single_session_segment(sid),
        _ => true,
    }
}

fn is_live_surface_ticket_path(path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    let Some(rest) = trimmed.strip_prefix("/api/live-surfaces/") else {
        return false;
    };
    let Some(surface_id) = rest.strip_suffix("/ticket") else {
        return false;
    };
    !surface_id.is_empty() && !surface_id.contains('/')
}

fn is_session_diff_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/sessions/") else {
        return false;
    };
    let Some(id) = rest.strip_suffix("/diff") else {
        return false;
    };
    if id.is_empty() || id.contains('/') || id == "." || id == ".." {
        return false;
    }
    let lower = id.to_ascii_lowercase();
    !lower.contains("%2f") && !lower.contains("%252f")
}

fn is_live_surface_mutation_path(method: &Method, path: &str) -> bool {
    let trimmed = path.trim_end_matches('/');
    if *method == Method::POST {
        return trimmed
            .strip_prefix("/api/sessions/")
            .and_then(|rest| rest.strip_suffix("/live-surfaces"))
            .is_some_and(|sid| !sid.is_empty() && !sid.contains('/'));
    }
    if *method == Method::DELETE {
        return trimmed
            .strip_prefix("/api/live-surfaces/")
            .is_some_and(|id| !id.is_empty() && !id.contains('/'));
    }
    false
}

fn is_provider_account_impact_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/provider-accounts/") else {
        return false;
    };
    let mut parts = rest.split('/');
    matches!(parts.next(), Some(id) if !id.is_empty() && id != "active-env")
        && matches!(parts.next(), Some("impact"))
        && parts.next().is_none()
}

fn is_provider_account_host_only_read_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/provider-accounts/") else {
        return false;
    };
    if rest == "active-env" {
        return true;
    }
    let mut parts = rest.split('/');
    matches!(parts.next(), Some(id) if !id.is_empty()) && matches!(parts.next(), Some("impact"))
}

fn is_provider_account_login_command_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/provider-accounts/") else {
        return false;
    };
    let mut parts = rest.split('/');
    matches!(parts.next(), Some(id) if !id.is_empty())
        && matches!(parts.next(), Some("login-command"))
        && parts.next().is_none()
}

pub(crate) fn is_provider_update_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("/api/providers/") else {
        return false;
    };
    let mut parts = rest.split('/');
    matches!(parts.next(), Some(id) if !id.is_empty()) && matches!(parts.next(), Some("update"))
}

pub(crate) fn is_provider_runtime_settings_path(path: &str) -> bool {
    matches_path_prefix(path, "/api/providers/runtime-settings")
}

fn is_bot_result_checklist_mutation_path(method: &Method, path: &str) -> bool {
    if matches!(*method, Method::GET | Method::HEAD) {
        return false;
    }
    let Some(rest) = path.strip_prefix("/api/bots/") else {
        return false;
    };
    let mut parts = rest.split('/');
    matches!(parts.next(), Some(id) if !id.is_empty())
        && matches!(parts.next(), Some("result-checklists"))
}

pub(crate) fn matches_path_prefix(path: &str, prefix: &str) -> bool {
    path == prefix || path.starts_with(&format!("{prefix}/"))
}

fn unauthorized_response(
    parts: &Parts,
    raw_host_header: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    if parts.headers.get_all(ACCEPT).iter().any(|v| {
        v.as_bytes()
            .windows(b"text/html".len())
            .any(|w| w == b"text/html")
    }) {
        return html_response(
            StatusCode::UNAUTHORIZED,
            UNAUTHORIZED_PAGE,
            raw_host_header,
            skip_csp,
        );
    }

    json_error_opts(
        StatusCode::UNAUTHORIZED,
        "unauthorized",
        "Missing or invalid token",
        raw_host_header,
        skip_csp,
    )
}

fn is_loopback_host(host: &str) -> bool {
    matches!(
        host,
        "127.0.0.1" | "localhost" | "[::1]" | "::1" | "10.0.2.2"
    )
}

pub fn has_valid_cds_bearer_for_host(
    parts: &Parts,
    expected_host: &str,
    verify: &dyn Fn(&str, &str) -> Option<String>,
) -> bool {
    let is_ws_upgrade = crate::proxy::is_websocket_upgrade(&parts.headers);
    let BearerHeader::Present(Some(bearer)) = extract_bearer_header(parts, is_ws_upgrade) else {
        return false;
    };
    if !bearer.starts_with("cds_") {
        return false;
    }
    let norm_expected = normalize_host_header_with_default_port(expected_host, 443);
    !norm_expected.is_empty() && verify(&bearer, &norm_expected).is_some()
}

fn normalize_host_header(raw: &str) -> String {
    normalize_host_header_with_default_port(raw, 80)
}

pub fn normalize_host_header_with_default_port(raw: &str, default_port: u16) -> String {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() {
        return String::new();
    }

    let (host_part, mut port_part) = if trimmed.starts_with('[') {
        let Some(close) = trimmed.find(']') else {
            return trimmed;
        };
        let host = &trimmed[..=close];
        let rest = &trimmed[close + 1..];
        if let Some(port) = rest.strip_prefix(':') {
            (host.to_string(), port.to_string())
        } else if !rest.is_empty() {
            return trimmed;
        } else {
            (host.to_string(), String::new())
        }
    } else {
        match (trimmed.find(':'), trimmed.rfind(':')) {
            (None, _) => (trimmed, String::new()),
            (Some(first), Some(last)) if first != last => (format!("[{trimmed}]"), String::new()),
            (Some(colon), _) => (
                trimmed[..colon].to_string(),
                trimmed[colon + 1..].to_string(),
            ),
        }
    };

    if port_part == default_port.to_string() {
        port_part.clear();
    }

    if port_part.is_empty() {
        host_part
    } else {
        format!("{host_part}:{port_part}")
    }
}

fn hostname_of(host: &str) -> String {
    if host.starts_with('[') {
        return match host.find(']') {
            Some(close) => host[..=close].to_string(),
            None => host.to_string(),
        };
    }
    match (host.find(':'), host.rfind(':')) {
        (None, _) => host.to_string(),
        (Some(first), Some(last)) if first != last => format!("[{host}]"),
        (Some(_), Some(last)) => host[..last].to_string(),
        _ => host.to_string(),
    }
}

enum BearerHeader {
    Absent,
    Present(Option<String>),
}

pub(crate) fn trim_http_header_bytes(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
        .map_or(start, |idx| idx + 1);
    &bytes[start..end]
}

pub fn presented_bearer(parts: &Parts) -> Option<String> {
    match extract_bearer_header(parts, false) {
        BearerHeader::Present(bearer) => bearer,
        BearerHeader::Absent => None,
    }
}

fn extract_bearer_header(parts: &Parts, is_ws_upgrade: bool) -> BearerHeader {
    let mut joined = Vec::new();
    if is_ws_upgrade {
        let Some(val) = parts.headers.get(AUTHORIZATION) else {
            return BearerHeader::Absent;
        };
        joined.extend_from_slice(trim_http_header_bytes(val.as_bytes()));
    } else {
        let mut any = false;
        for val in parts.headers.get_all(AUTHORIZATION) {
            if any {
                joined.extend_from_slice(b", ");
            }
            any = true;
            joined.extend_from_slice(trim_http_header_bytes(val.as_bytes()));
        }
        if !any {
            return BearerHeader::Absent;
        }
    }
    let decoded: String = joined.iter().map(|&b| char::from(b)).collect();
    if decoded.len() < 7 || !decoded.as_bytes()[..7].eq_ignore_ascii_case(b"bearer ") {
        return BearerHeader::Absent;
    }
    BearerHeader::Present(Some(
        crate::config::trim_ecma_whitespace(&decoded[7..]).to_string(),
    ))
}

pub(crate) fn trim_ascii_cookie_bytes(bytes: &[u8]) -> &[u8] {
    let start = bytes
        .iter()
        .position(|b| !matches!(b, b' ' | b'\t'))
        .unwrap_or(bytes.len());
    let end = bytes
        .iter()
        .rposition(|b| !matches!(b, b' ' | b'\t'))
        .map_or(start, |idx| idx + 1);
    &bytes[start..end]
}

fn is_valid_hono_cookie_value(bytes: &[u8]) -> bool {
    bytes.iter().all(|&b| {
        b == 0x20
            || b == 0x21
            || (0x23..=0x3a).contains(&b)
            || (0x3c..=0x5b).contains(&b)
            || (0x5d..=0x7e).contains(&b)
    })
}

fn extract_cookie_token(parts: &Parts, cookie_name: &str) -> Option<String> {
    for value in parts.headers.get_all(COOKIE) {
        for pair in value.as_bytes().split(|&b| b == b';') {
            let trimmed = trim_ascii_cookie_bytes(pair);
            let Some(eq_idx) = trimmed.iter().position(|&b| b == b'=') else {
                continue;
            };
            let name = trim_ascii_cookie_bytes(&trimmed[..eq_idx]);
            if name != cookie_name.as_bytes() {
                continue;
            }
            let raw_val_bytes = trim_ascii_cookie_bytes(&trimmed[eq_idx + 1..]);
            let unquoted_bytes =
                if raw_val_bytes.starts_with(b"\"") && raw_val_bytes.ends_with(b"\"") {
                    if raw_val_bytes.len() <= 1 {
                        b""
                    } else {
                        &raw_val_bytes[1..raw_val_bytes.len() - 1]
                    }
                } else {
                    raw_val_bytes
                };
            if !is_valid_hono_cookie_value(unquoted_bytes) {
                continue;
            }
            if let Ok(unquoted) = std::str::from_utf8(unquoted_bytes) {
                return Some(try_decode_uri_component(unquoted));
            }
        }
    }
    None
}

fn try_decode_query_component(input: &str) -> String {
    if input.contains('+') {
        let replaced = input.replace('+', " ");
        try_decode_uri_component(&replaced)
    } else {
        try_decode_uri_component(input)
    }
}

fn extract_query_param(query: Option<&str>, target_key: &str) -> Option<String> {
    let query = query?;
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (key, val) = pair.split_once('=').unwrap_or((pair, ""));
        if try_decode_query_component(key) == target_key {
            return Some(try_decode_query_component(val));
        }
    }
    None
}

fn normalize_redirect_path(path: &str) -> String {
    if path.starts_with("//") {
        format!("/{}", path.trim_start_matches('/'))
    } else {
        path.to_string()
    }
}

fn build_ui_redirect_location(authority: &str, resolved_path: &str, query: Option<&str>) -> String {
    let normalized_path = normalize_redirect_path(resolved_path);
    match query {
        Some(q) if !q.is_empty() => format!("http://{authority}{normalized_path}?{q}"),
        _ => format!("http://{authority}{normalized_path}"),
    }
}

pub fn strip_query_param(path: &str, query: Option<&str>, target_key: &str) -> String {
    let Some(query) = query else {
        return path.to_string();
    };
    let mut kept: Vec<String> = Vec::new();
    for pair in query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (raw_key, raw_val) = pair.split_once('=').unwrap_or((pair, ""));
        let decoded_key = percent_decode(raw_key);
        if decoded_key == target_key {
            continue;
        }
        let decoded_val = percent_decode(raw_val);
        kept.push(format!(
            "{}={}",
            form_urlencode(&decoded_key),
            form_urlencode(&decoded_val)
        ));
    }
    if kept.is_empty() {
        path.to_string()
    } else {
        format!("{path}?{}", kept.join("&"))
    }
}

fn push_percent_encoded_byte(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.push('%');
    out.push(HEX[(byte >> 4) as usize] as char);
    out.push(HEX[(byte & 0x0f) as usize] as char);
}

pub fn encode_uri_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(byte as char),
            other => push_percent_encoded_byte(&mut out, other),
        }
    }
    out
}

fn form_urlencode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(byte as char);
            }
            b' ' => out.push('+'),
            other => push_percent_encoded_byte(&mut out, other),
        }
    }
    out
}

pub(crate) fn is_single_dot(seg: &str) -> bool {
    seg == "." || seg.eq_ignore_ascii_case("%2e")
}

pub(crate) fn is_double_dot(seg: &str) -> bool {
    seg == ".."
        || seg.eq_ignore_ascii_case(".%2e")
        || seg.eq_ignore_ascii_case("%2e.")
        || seg.eq_ignore_ascii_case("%2e%2e")
}

pub fn resolve_pathname(raw: &str) -> String {
    let last_seg = raw.rsplit('/').next().unwrap_or("");
    let ends_with_dot = is_single_dot(last_seg) || is_double_dot(last_seg);

    let mut stack: Vec<&str> = Vec::new();
    let trimmed = raw.strip_prefix('/').unwrap_or(raw);
    for seg in trimmed.split('/') {
        if is_single_dot(seg) {
            continue;
        }
        if is_double_dot(seg) {
            stack.pop();
            continue;
        }
        stack.push(seg);
    }

    if stack.is_empty() {
        return "/".to_string();
    }
    let mut out = format!("/{}", stack.join("/"));
    if ends_with_dot {
        out.push('/');
    }
    out
}

pub fn decode_hono_path(resolved: &str) -> String {
    if !resolved.contains('%') {
        return resolved.to_string();
    }
    let segments: Vec<String> = resolved.split('/').map(decode_uri_segment).collect();
    segments.join("/")
}

fn decode_percent_run(bytes: &[u8]) -> Result<String, ()> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2]))
        {
            let decoded = (hi << 4) | lo;
            if is_uri_reserved(decoded) {
                out.extend_from_slice(&bytes[idx..idx + 3]);
            } else {
                out.push(decoded);
            }
            idx += 3;
            continue;
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8(out).map_err(|_| ())
}

fn decode_uri_segment(seg: &str) -> String {
    if !seg.contains('%') {
        return seg.to_string();
    }
    let expanded = if seg.contains("%25") {
        std::borrow::Cow::Owned(seg.replace("%25", "%2525"))
    } else {
        std::borrow::Cow::Borrowed(seg)
    };
    let bytes = expanded.as_bytes();
    if let Ok(valid) = decode_percent_run(bytes) {
        return valid;
    }
    let mut out = String::with_capacity(expanded.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && hex_val(bytes[idx + 1]).is_some()
            && hex_val(bytes[idx + 2]).is_some()
        {
            let run_start = idx;
            while idx + 2 < bytes.len()
                && bytes[idx] == b'%'
                && hex_val(bytes[idx + 1]).is_some()
                && hex_val(bytes[idx + 2]).is_some()
            {
                idx += 3;
            }
            match decode_percent_run(&bytes[run_start..idx]) {
                Ok(decoded) => out.push_str(&decoded),
                Err(()) => out.push_str(&expanded[run_start..idx]),
            }
            continue;
        }
        let ch = expanded[idx..].chars().next().unwrap_or('\0');
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

fn is_uri_reserved(byte: u8) -> bool {
    matches!(
        byte,
        b';' | b',' | b'/' | b'?' | b':' | b'@' | b'&' | b'=' | b'+' | b'$' | b'#'
    )
}

pub fn percent_decode(input: &str) -> String {
    decode_percent_bytes(input, true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidUriEncoding;

pub fn decode_uri_component_strict(bytes: &[u8]) -> Result<String, InvalidUriEncoding> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%' {
            if idx + 2 < bytes.len()
                && let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2]))
            {
                out.push((hi << 4) | lo);
                idx += 3;
                continue;
            }
            return Err(InvalidUriEncoding);
        }
        out.push(bytes[idx]);
        idx += 1;
    }
    String::from_utf8(out).map_err(|_| InvalidUriEncoding)
}

pub fn try_decode_uri_component(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    if let Ok(decoded) = decode_uri_component_strict(bytes) {
        return decoded;
    }
    let mut out = String::with_capacity(input.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && hex_val(bytes[idx + 1]).is_some()
            && hex_val(bytes[idx + 2]).is_some()
        {
            let run_start = idx;
            while idx + 2 < bytes.len()
                && bytes[idx] == b'%'
                && hex_val(bytes[idx + 1]).is_some()
                && hex_val(bytes[idx + 2]).is_some()
            {
                idx += 3;
            }
            match decode_uri_component_strict(&bytes[run_start..idx]) {
                Ok(decoded) => out.push_str(&decoded),
                Err(_) => out.push_str(&input[run_start..idx]),
            }
            continue;
        }
        let ch = input[idx..].chars().next().unwrap_or('\0');
        out.push(ch);
        idx += ch.len_utf8();
    }
    out
}

fn decode_percent_bytes(input: &str, plus_as_space: bool) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut idx = 0;
    while idx < bytes.len() {
        if bytes[idx] == b'%'
            && idx + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[idx + 1]), hex_val(bytes[idx + 2]))
        {
            out.push((hi << 4) | lo);
            idx += 3;
            continue;
        }
        if plus_as_space && bytes[idx] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[idx]);
        }
        idx += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn hex_val(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub fn tokens_equal(candidate: &str, expected: &str) -> bool {
    let a = candidate.as_bytes();
    let b = expected.as_bytes();
    if a.is_empty() || a.len() != b.len() {
        return false;
    }
    bool::from(a.ct_eq(b))
}

pub fn forbidden_network_response() -> Response<Full<Bytes>> {
    text_response(StatusCode::FORBIDDEN, "Network access is off", None, false)
}

fn text_response(
    status: StatusCode,
    body: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let resp = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/plain; charset=UTF-8")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from(body.to_string()))));
    if skip_csp {
        enforce_cors_credentials_guard(resp)
    } else {
        with_csp_header(resp, csp_host)
    }
}

fn html_response(
    status: StatusCode,
    body: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let resp = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "text/html; charset=UTF-8")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::from(body.to_string()))));
    if skip_csp {
        enforce_cors_credentials_guard(resp)
    } else {
        with_csp_header(resp, csp_host)
    }
}

#[cfg(test)]
mod cds_denied_path_tests {
    use std::net::{IpAddr, Ipv4Addr};

    use http::header::{AUTHORIZATION, HOST};
    use http::{Method, StatusCode};

    use super::{
        AuthConfig, AuthDecision, authorize_request, is_cds_denied_path,
        is_session_todos_request_denied, is_ssh_attach_denied_path,
    };

    #[test]
    fn trust_key_registration_is_never_open_to_a_mobile_session() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/skills/sync/trust-key",
                scope
            ));
            for path in [
                "/api/bots/import/local/preview",
                "/api/bots/import/bundle/preview",
                "/api/bots/templates/link/preview",
                "/api/bots/templates/tpl-researcher/preview",
                "/api/bots/packs/install-approvals",
                "/api/bots/packs/install-approvals/apr-1/approve",
                "/api/bots/packs/commit",
            ] {
                assert!(
                    is_cds_denied_path(&Method::POST, path, scope),
                    "expected POST {path} denied for {scope}"
                );
            }
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/bots/templates",
                scope
            ));
        }
    }

    #[test]
    fn deleting_a_conversation_is_closed_to_read_only_phones() {
        let path = "/api/sessions/s-1";
        assert!(is_cds_denied_path(&Method::DELETE, path, "mobile:readonly"));
        assert!(!is_cds_denied_path(
            &Method::DELETE,
            path,
            "mobile:standard"
        ));
    }

    #[test]
    fn provider_cli_update_is_denied_for_mobile_and_allowed_for_ssh_attach() {
        for provider in ["claude", "codex", "agy"] {
            let path = format!("/api/providers/{provider}/update");
            for scope in ["mobile:standard", "mobile:readonly"] {
                assert!(is_cds_denied_path(&Method::GET, &path, scope));
                assert!(is_cds_denied_path(&Method::POST, &path, scope));
            }
            assert!(!is_ssh_attach_denied_path(&Method::GET, &path));
            assert!(!is_ssh_attach_denied_path(&Method::POST, &path));
        }
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/providers/claude",
            "mobile:standard"
        ));
    }

    #[test]
    fn provider_accounts_host_ops_denied_and_list_readable_on_mobile() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/provider-accounts",
                scope
            ));
            for (method, path) in [
                (Method::POST, "/api/provider-accounts"),
                (Method::PATCH, "/api/provider-accounts/acc-1"),
                (Method::DELETE, "/api/provider-accounts/acc-1"),
                (Method::POST, "/api/provider-accounts/reorder"),
                (Method::POST, "/api/provider-accounts/probe-all"),
                (Method::POST, "/api/provider-accounts/acc-1/probe"),
                (Method::POST, "/api/provider-accounts/acc-1/login-command"),
                (Method::POST, "/api/provider-accounts/acc-1/logout"),
                (Method::GET, "/api/provider-accounts/acc-1/impact"),
                (Method::GET, "/api/provider-accounts/active-env"),
            ] {
                assert!(
                    is_cds_denied_path(&method, path, scope),
                    "expected {method} {path} denied for {scope}"
                );
            }
        }
        assert!(!is_cds_denied_path(
            &Method::POST,
            "/api/sessions/sess-1/switch-account",
            "mobile:standard"
        ));
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/sessions/sess-1/switch-account",
            "mobile:readonly"
        ));
        for path in [
            "/api/sessions/sess-1/limit-resume/cancel",
            "/api/sessions/sess-1/limit-resume/change",
        ] {
            assert!(
                !is_cds_denied_path(&Method::POST, path, "mobile:standard"),
                "expected POST {path} allowed for mobile:standard"
            );
            assert!(
                is_cds_denied_path(&Method::POST, path, "mobile:readonly"),
                "expected POST {path} denied for mobile:readonly"
            );
            assert!(
                is_cds_denied_path(&Method::POST, path, "qa:node"),
                "expected POST {path} denied for qa:node"
            );
            assert!(
                is_cds_denied_path(&Method::POST, path, "remote_browser"),
                "expected POST {path} denied for remote_browser"
            );
        }
        for (method, path) in [
            (Method::POST, "/api/provider-accounts"),
            (Method::PATCH, "/api/provider-accounts/acc-1"),
            (Method::DELETE, "/api/provider-accounts/acc-1"),
            (Method::POST, "/api/provider-accounts/reorder"),
            (Method::POST, "/api/provider-accounts/probe-all"),
            (Method::POST, "/api/provider-accounts/acc-1/probe"),
            (Method::POST, "/api/provider-accounts/acc-1/login-command"),
            (Method::POST, "/api/provider-accounts/acc-1/logout"),
            (Method::GET, "/api/provider-accounts/acc-1/impact"),
            (
                Method::POST,
                "/api/provider-accounts/login-sessions/att-1/callback",
            ),
        ] {
            assert!(
                !super::is_cds_denied_path_with_flags(&method, path, "mobile:standard", true),
                "expected {method} {path} allowed for mobile:standard when opted in"
            );
            assert!(
                super::is_cds_denied_path_with_flags(&method, path, "mobile:readonly", true),
                "expected {method} {path} denied for mobile:readonly even when opted in"
            );
        }
        assert!(super::is_cds_denied_path_with_flags(
            &Method::GET,
            "/api/provider-accounts/active-env",
            "mobile:standard",
            true
        ));
        assert!(super::is_cds_denied_path_with_flags(
            &Method::GET,
            "/api/providers/claude/update",
            "mobile:standard",
            true
        ));
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/provider-accounts/acc-1/login-command",
            "remote_browser"
        ));
        let cfg = AuthConfig {
            token: "test-install-token".to_string(),
            port: 4317,
            ui_host: "ui-test.localhost".to_string(),
            allowed_origins: std::collections::HashSet::new(),
        };
        let rt = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("rt");
        let req = http::Request::builder()
            .method(Method::POST)
            .uri("/api/provider-accounts/acc-1/login-command")
            .header(http::header::HOST, "host.ts.net")
            .header(http::header::AUTHORIZATION, "Bearer cds_mobile_tok")
            .body(())
            .expect("req");
        let (parts, ()) = req.into_parts();
        let peer_ip = std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST);
        for scope in ["mobile:standard", "mobile:readonly", "remote_browser"] {
            let scope_owned = scope.to_string();
            let verify = move |_: &str, _: &str| Some(scope_owned.clone());
            let verifiers = super::AuthVerifiers {
                ws_ticket: None,
                live_surface_ticket: None,
                cds_bearer: Some(&verify),
                attach_cookie: None,
                mobile_account_management: None,
                encrypted_remote_check: None,
            };
            let decision = super::authorize_request_with_verifiers_and_mode(
                &parts,
                Some(peer_ip),
                &cfg,
                false,
                verifiers,
                &super::IngressMode::TailscaleServe {
                    host: "host.ts.net".to_string(),
                },
            );
            let AuthDecision::Respond(resp) = decision else {
                panic!("expected 403 forbidden for {scope}");
            };
            assert_eq!(resp.status(), http::StatusCode::FORBIDDEN);
            let raw = rt
                .block_on(http_body_util::BodyExt::collect(resp.into_body()))
                .expect("body")
                .to_bytes();
            let body: serde_json::Value = serde_json::from_slice(&raw).expect("json body");
            assert_eq!(body["error"]["code"], "forbidden");
            assert_eq!(
                body["error"]["message"],
                "Provider login must be started on the host machine."
            );
            assert!(body.get("deviceUserCode").is_none());
            assert!(body.get("authUrl").is_none());
        }
    }

    #[test]
    fn sync_status_stays_readable_by_a_standard_mobile_session() {
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/skills/sync/status",
            "mobile:standard"
        ));
    }

    #[test]
    fn qa_evidence_writes_are_denied_for_mobile_sessions_while_reads_remain_allowed() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(is_cds_denied_path(&Method::POST, "/api/qa-evidence", scope));
            assert!(is_cds_denied_path(
                &Method::PUT,
                "/api/qa-evidence/qa-1",
                scope
            ));
            assert!(!is_cds_denied_path(&Method::GET, "/api/qa-evidence", scope));
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/qa-evidence/qa-1/image",
                scope
            ));
        }
    }

    #[test]
    fn channel_pairings_mutations_are_denied_for_mobile_sessions() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/channels/pairings/request",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/channels/pairings/confirm",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::DELETE,
                "/api/channels/pairings/rec-1",
                scope
            ));
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/channels/pairings",
                scope
            ));
        }
    }

    #[test]
    fn mcp_marketplace_mutations_are_denied_for_mobile_sessions() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/mcp-marketplace/preview",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/mcp-marketplace/preview-test",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/mcp-marketplace/install",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/mcp-marketplace/installs/inst-1/test",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::PUT,
                "/api/mcp-marketplace/installs/inst-1/oauth/token",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/mcp-marketplace/installs/inst-1/oauth/token",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/mcp-marketplace/installs/inst-1/oauth/refresh",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::PATCH,
                "/api/mcp-marketplace/installs/inst-1",
                scope
            ));
            assert!(is_cds_denied_path(
                &Method::DELETE,
                "/api/mcp-marketplace/installs/inst-1",
                scope
            ));
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/mcp-marketplace/catalog",
                scope
            ));
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/mcp-marketplace/installs",
                scope
            ));
        }
    }

    #[test]
    fn studios_backup_verify_is_denied_for_mobile_sessions() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/studios/backup/verify",
                scope
            ));
        }
    }

    #[test]
    fn bot_backups_are_denied_for_mobile_sessions() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(is_cds_denied_path(
                &Method::POST,
                "/api/bots/backups",
                scope
            ));
            assert!(is_cds_denied_path(&Method::GET, "/api/bots/backups", scope));
        }
    }

    #[test]
    fn approved_recall_memories_are_denied_to_mobile_readonly_even_for_reads() {
        for (method, path) in [
            (Method::GET, "/api/recall/memories"),
            (Method::GET, "/api/recall/memories/mem-1"),
            (Method::POST, "/api/recall/memories"),
            (Method::POST, "/api/recall/memories/mem-1/revoke"),
        ] {
            assert!(
                is_cds_denied_path(&method, path, "mobile:readonly"),
                "{method} {path}"
            );
        }
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/recall/memories",
            "mobile:standard"
        ));
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/search/transcripts",
            "mobile:readonly"
        ));
    }

    #[test]
    fn schedules_and_routines_enforce_mobile_readonly_scope() {
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/schedules/calendar",
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/schedules/parse",
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/schedules/preview",
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/bots/bot-1/routines",
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(
            &Method::PATCH,
            "/api/bots/bot-1/routines/rt-1",
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(
            &Method::DELETE,
            "/api/bots/bot-1/routines/rt-1",
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/bots/bot-1/routines/rt-1/run",
            "mobile:readonly"
        ));
        assert!(!is_cds_denied_path(
            &Method::POST,
            "/api/schedules/parse",
            "mobile:standard"
        ));
        assert!(!is_cds_denied_path(
            &Method::POST,
            "/api/schedules/preview",
            "mobile:standard"
        ));
        assert!(!is_cds_denied_path(
            &Method::POST,
            "/api/bots/bot-1/routines/rt-1/run",
            "mobile:standard"
        ));
    }

    #[test]
    fn qa_node_scope_is_strictly_restricted_to_qa_node_and_health() {
        assert!(!is_cds_denied_path(&Method::GET, "/api/health", "qa:node"));
        assert!(!is_cds_denied_path(&Method::HEAD, "/api/health", "qa:node"));
        assert!(is_cds_denied_path(&Method::POST, "/api/health", "qa:node"));
        assert!(!is_cds_denied_path(
            &Method::POST,
            "/api/qa-node/claim",
            "qa:node"
        ));
        assert!(!is_cds_denied_path(
            &Method::PUT,
            "/api/qa-node/jobs/r1/android/1/artifacts/shot.png",
            "qa:node"
        ));
        for (method, path) in [
            (Method::GET, "/api/projects"),
            (Method::POST, "/api/af/start"),
            (Method::GET, "/api/qa/requests"),
            (Method::POST, "/api/qa/requests/r1/approve"),
            (Method::POST, "/api/auth/ws-ticket"),
            (Method::GET, "/ws"),
            (Method::GET, "/api/bots"),
            (Method::GET, "/api/snapshot"),
            (Method::GET, "/api/network"),
        ] {
            assert!(
                is_cds_denied_path(&method, path, "qa:node"),
                "expected {method} {path} denied for qa:node"
            );
        }
    }

    #[test]
    fn connectors_mutations_are_denied_for_mobile_sessions() {
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(!is_cds_denied_path(&Method::GET, "/api/connectors", scope));
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/connectors/bots/bot-1/bindings",
                scope
            ));
            assert!(!is_cds_denied_path(
                &Method::GET,
                "/api/channels/connectors",
                scope
            ));
            for (method, path) in [
                (Method::POST, "/api/connectors"),
                (Method::DELETE, "/api/connectors/slack-1"),
                (Method::POST, "/api/connectors/slack-1/test"),
                (Method::POST, "/api/connectors/slack-1/sync"),
                (Method::POST, "/api/connectors/gmail-1/oauth/start"),
                (Method::POST, "/api/connectors/gmail-1/oauth/complete"),
                (Method::POST, "/api/connectors/slack-1/send-request"),
                (Method::PUT, "/api/connectors/bots/bot-1/bindings/slack-1"),
                (
                    Method::DELETE,
                    "/api/connectors/bots/bot-1/bindings/slack-1",
                ),
                (Method::PUT, "/api/channels/connectors/slack"),
                (Method::DELETE, "/api/channels/connectors/slack"),
                (Method::POST, "/api/channels/tickets"),
                (Method::DELETE, "/api/channels/tickets/t-1"),
                (Method::POST, "/api/channels/inbound"),
                (Method::POST, "/api/channels/inbound/test"),
                (Method::POST, "/api/channels/inbound/email/preview"),
                (Method::GET, "/api/webhooks/status"),
                (Method::POST, "/api/webhooks/slack"),
            ] {
                assert!(
                    is_cds_denied_path(&method, path, scope),
                    "expected {method} {path} denied for {scope}"
                );
            }
        }
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/connectors/slack-1/send-execute",
            "mobile:readonly"
        ));
        for method in [Method::PUT, Method::DELETE, Method::PATCH] {
            assert!(is_cds_denied_path(
                &method,
                "/api/connectors/slack-1/send-execute",
                "mobile:standard"
            ));
        }
        for (method, path) in [
            (Method::POST, "/api/connectors/slack-1/send-execute"),
            (Method::GET, "/api/channels/tickets"),
            (Method::GET, "/api/channels/ingress"),
            (Method::GET, "/api/channels/status"),
            (Method::POST, "/api/bots/tickets/issue"),
            (Method::POST, "/api/bots/tickets/dispatch"),
        ] {
            assert!(
                !is_cds_denied_path(&method, path, "mobile:standard"),
                "expected {method} {path} allowed for mobile:standard"
            );
        }
        for (method, path) in [
            (Method::POST, "/api/bots/tickets/issue"),
            (Method::POST, "/api/bots/tickets/dispatch"),
        ] {
            assert!(
                is_cds_denied_path(&method, path, "mobile:readonly"),
                "expected {method} {path} denied for mobile:readonly"
            );
        }
    }

    #[test]
    fn network_and_tailscale_auth_matrix_enforces_remote_boundaries() {
        assert!(!is_ssh_attach_denied_path(&Method::GET, "/api/network"));
        assert!(!is_ssh_attach_denied_path(
            &Method::GET,
            "/api/network/tailscale"
        ));
        assert!(!is_ssh_attach_denied_path(
            &Method::GET,
            "/api/network/tailscale/probe"
        ));
        assert!(!is_ssh_attach_denied_path(
            &Method::POST,
            "/api/network/tailscale/enable"
        ));
        assert!(!is_ssh_attach_denied_path(
            &Method::POST,
            "/api/network/tailscale/disable"
        ));
        assert!(!is_ssh_attach_denied_path(
            &Method::POST,
            "/api/network/tailscale/pair"
        ));

        for (method, path) in [
            (Method::PUT, "/api/network"),
            (Method::POST, "/api/network"),
            (Method::PATCH, "/api/network"),
            (Method::DELETE, "/api/network"),
            (Method::POST, "/api/network/password"),
            (Method::DELETE, "/api/network/password"),
            (Method::DELETE, "/api/network/devices"),
            (Method::DELETE, "/api/network/devices/dev-1"),
        ] {
            assert!(
                is_ssh_attach_denied_path(&method, path),
                "ssh-attach must deny {method} {path}"
            );
        }

        for scope in ["mobile:standard", "mobile:readonly", "qa:node"] {
            for (method, path) in [
                (Method::GET, "/api/network"),
                (Method::PUT, "/api/network"),
                (Method::POST, "/api/network/mobile-pair"),
                (Method::GET, "/api/network/tailscale"),
                (Method::GET, "/api/network/tailscale/probe"),
                (Method::POST, "/api/network/tailscale/enable"),
                (Method::POST, "/api/network/tailscale/disable"),
                (Method::POST, "/api/network/tailscale/pair"),
                (Method::POST, "/api/network/password"),
                (Method::DELETE, "/api/network/password"),
                (Method::DELETE, "/api/network/devices"),
            ] {
                assert!(
                    is_cds_denied_path(&method, path, scope),
                    "cds scope {scope} must deny {method} {path}"
                );
            }
        }
    }

    #[test]
    fn server_deployment_is_denied_to_mobile_and_qa_node_but_other_update_reads_stay() {
        for method in [Method::GET, Method::HEAD] {
            for scope in ["mobile:standard", "mobile:readonly", "qa:node"] {
                assert!(is_cds_denied_path(
                    &method,
                    "/api/updates/deployment",
                    scope
                ));
            }
            for scope in ["mobile:standard", "mobile:readonly"] {
                assert!(!is_cds_denied_path(&method, "/api/updates", scope));
            }
        }
        assert!(!is_ssh_attach_denied_path(
            &Method::GET,
            "/api/updates/deployment"
        ));
    }

    #[test]
    fn issue_677_agent_config_denied_for_mobile_and_allowed_for_ssh_attach() {
        let paths = [
            "/api/agent-config",
            "/api/agent-config/files",
            "/api/agent-config/file",
            "/api/agent-config/mcp",
            "/api/agent-config/hooks",
            "/api/agent-config/skills",
            "/api/agent-config/diff",
            "/api/agent-config/sync-cli",
            "/api/sessions/sess-1/agent-config/loaded",
        ];
        let methods = [Method::GET, Method::POST, Method::PUT, Method::DELETE];

        for scope in ["mobile:standard", "mobile:readonly", "qa:node"] {
            for method in &methods {
                for path in paths {
                    assert!(
                        is_cds_denied_path(method, path, scope),
                        "cds scope {scope} must deny {method} {path}"
                    );
                }
            }
        }

        for method in &methods {
            for path in paths {
                assert!(
                    !is_ssh_attach_denied_path(method, path),
                    "ssh-attach must keep allowing {method} {path} for remote GPUI AgentConfigPane"
                );
            }
        }
    }

    #[test]
    fn issue_1194_materials_and_checklists_respect_remote_scopes_and_keep_fs_denied() {
        let material_paths = [
            "/api/projects/proj-1/materials",
            "/api/projects/proj-1/materials/m1_ZG9jcy9kcmFmdC5tZA",
        ];
        for path in material_paths {
            assert!(!is_ssh_attach_denied_path(&Method::GET, path));
            assert!(!is_cds_denied_path(&Method::GET, path, "mobile:standard"));
            assert!(!is_cds_denied_path(&Method::GET, path, "mobile:readonly"));
            assert!(is_cds_denied_path(&Method::GET, path, "qa:node"));
        }

        let denied_fs_paths = [
            "/api/files",
            "/api/files/raw",
            "/api/directories",
            "/api/fs",
            "/api/fs/list",
            "/api/projects/proj-1/files/meta",
            "/api/projects/proj-1/files/raw",
            "/api/projects/proj-1/files/preview",
            "/api/projects/proj-1/files/gallery",
        ];
        for path in denied_fs_paths {
            assert!(is_ssh_attach_denied_path(&Method::GET, path));
            for scope in ["mobile:standard", "mobile:readonly", "qa:node"] {
                assert!(is_cds_denied_path(&Method::GET, path, scope));
            }
        }
        assert!(!is_ssh_attach_denied_path(
            &Method::GET,
            "/api/projects/proj-1/files"
        ));
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/projects/proj-1/files",
            "mobile:standard"
        ));
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/projects/proj-1/files",
            "mobile:readonly"
        ));

        let checklist_get = "/api/bots/bot-1/result-checklists/blk-1";
        let checklist_patch = "/api/bots/bot-1/result-checklists/blk-1/items/item-1";
        assert!(!is_ssh_attach_denied_path(&Method::GET, checklist_get));
        assert!(!is_ssh_attach_denied_path(&Method::PATCH, checklist_patch));
        assert!(!is_cds_denied_path(
            &Method::GET,
            checklist_get,
            "mobile:standard"
        ));
        assert!(!is_cds_denied_path(
            &Method::GET,
            checklist_get,
            "mobile:readonly"
        ));
        assert!(!is_cds_denied_path(
            &Method::PATCH,
            checklist_patch,
            "mobile:standard"
        ));
        assert!(is_cds_denied_path(
            &Method::PATCH,
            checklist_patch,
            "mobile:readonly"
        ));
        assert!(is_cds_denied_path(&Method::GET, checklist_get, "qa:node"));
        assert!(is_cds_denied_path(
            &Method::PATCH,
            checklist_patch,
            "qa:node"
        ));
    }

    #[test]
    fn mobile_and_qa_node_ws_and_internal_endpoint_scope_boundaries() {
        for (method, path) in [
            (Method::GET, "/ws/pty"),
            (Method::HEAD, "/ws/pty"),
            (Method::GET, "/ws/pty/attach"),
            (Method::GET, "/ws/browser"),
            (Method::HEAD, "/ws/browser"),
            (Method::GET, "/ws/browser-host"),
            (Method::GET, "/runner"),
            (Method::GET, "/runner/status"),
            (Method::POST, "/mcp"),
            (Method::GET, "/mcp"),
        ] {
            assert!(
                is_cds_denied_path(&method, path, "mobile:readonly"),
                "mobile:readonly must deny {method} {path}"
            );
            assert!(
                is_cds_denied_path(&method, path, "qa:node"),
                "qa:node must deny {method} {path}"
            );
        }

        for (method, path) in [
            (Method::GET, "/ws/pty"),
            (Method::HEAD, "/ws/pty"),
            (Method::POST, "/ws/pty"),
            (Method::GET, "/ws/pty/attach"),
            (Method::GET, "/ws/browser-host"),
            (Method::GET, "/runner"),
            (Method::GET, "/runner/status"),
            (Method::POST, "/mcp"),
            (Method::GET, "/mcp"),
        ] {
            assert!(
                is_cds_denied_path(&method, path, "mobile:standard"),
                "mobile:standard must deny {method} {path}"
            );
        }

        assert!(!is_cds_denied_path(&Method::GET, "/ws", "mobile:readonly"));
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/api/snapshot",
            "mobile:readonly"
        ));
        assert!(!is_cds_denied_path(
            &Method::POST,
            "/api/auth/ws-ticket",
            "mobile:readonly"
        ));
        assert!(!is_cds_denied_path(&Method::GET, "/ws", "mobile:standard"));
        assert!(!is_cds_denied_path(
            &Method::GET,
            "/ws/browser",
            "mobile:standard"
        ));
        for (method, path) in [
            (Method::POST, "/api/auth/ws-ticket"),
            (Method::POST, "/api/sessions/s-1/git/commit"),
            (Method::POST, "/api/sessions/s-1/git/push"),
            (Method::POST, "/api/prs/p-1:7/merge"),
        ] {
            assert!(
                !is_cds_denied_path(&method, path, "mobile:standard"),
                "mobile:standard must keep {method} {path}"
            );
        }
        assert!(!is_cds_denied_path(&Method::GET, "/api/health", "qa:node"));
        assert!(!is_ssh_attach_denied_path(&Method::GET, "/ws/pty"));
        let (bad_origin_parts, ()) = http::Request::builder()
            .method(Method::GET)
            .uri("/ws/live-surface?surfaceId=surf-1&ticket=lst_test")
            .header(HOST, "127.0.0.1:4311")
            .header(super::ORIGIN, "https://evil.example")
            .body(())
            .expect("request")
            .into_parts();
        let bad_origin_decision = super::authorize_request_with_verifiers_and_mode(
            &bad_origin_parts,
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            &AuthConfig::new("owner-token".to_string(), 4310, &[]),
            false,
            super::AuthVerifiers::default(),
            &super::IngressMode::SshAttach { attach_port: 4311 },
        );
        match bad_origin_decision {
            AuthDecision::Respond(resp) => {
                assert_eq!(resp.status(), StatusCode::FORBIDDEN);
                let rt = tokio::runtime::Runtime::new().expect("rt");
                let raw = rt
                    .block_on(http_body_util::BodyExt::collect(resp.into_body()))
                    .expect("body")
                    .to_bytes();
                let body: serde_json::Value = serde_json::from_slice(&raw).expect("json body");
                assert_eq!(body["error"]["code"].as_str(), Some("forbidden_origin"));
            }
            _ => panic!("expected forbidden_origin rejection on ssh_attach /ws/live-surface"),
        }
    }

    #[test]
    fn mobile_terminal_is_denied_when_requests_are_proxied_upstream() {
        let config = AuthConfig::new("owner-token".to_string(), 4310, &[]);
        let decide = |method: Method, uri: &str, bearer: &str| {
            let (parts, ()) = http::Request::builder()
                .method(method)
                .uri(uri)
                .header(HOST, "127.0.0.1:4310")
                .header(AUTHORIZATION, format!("Bearer {bearer}"))
                .body(())
                .expect("request")
                .into_parts();
            authorize_request(&parts, IpAddr::V4(Ipv4Addr::LOCALHOST), &config, true)
        };
        for (method, uri) in [
            (Method::GET, "/ws/pty?command=/bin/sh"),
            (Method::HEAD, "/ws/pty"),
            (Method::GET, "/ws/%70ty"),
            (Method::GET, "/ws/x/../pty"),
            (Method::GET, "/ws/pty/attach"),
            (Method::GET, "/ws/pty?ticket=any"),
            (Method::GET, "/api/sessions/s1/%74odos"),
            (Method::PUT, "/api/sessions/s1/todos/.."),
            (Method::GET, "/api/sessions/s1%2F..%2Fs2/todos"),
        ] {
            let AuthDecision::Respond(response) = decide(method.clone(), uri, "cds_phone") else {
                panic!("{method} {uri} must be answered locally");
            };
            assert_eq!(response.status(), StatusCode::FORBIDDEN, "{method} {uri}");
        }
        assert!(matches!(
            decide(Method::GET, "/ws", "cds_phone"),
            AuthDecision::ProxyOnly { .. }
        ));
        assert!(matches!(
            decide(Method::GET, "/api/sessions/s1/todos", "cds_phone"),
            AuthDecision::ProxyOnly { .. }
        ));
        assert!(matches!(
            decide(
                Method::PATCH,
                "/api/sessions/s1/work-items/todos",
                "cds_phone"
            ),
            AuthDecision::ProxyOnly { .. }
        ));
        assert!(matches!(
            decide(Method::GET, "/ws/pty", "owner-token"),
            AuthDecision::Allow { .. }
        ));
    }

    #[test]
    fn mobile_readonly_allows_exact_push_token_toggle() {
        for method in [Method::POST, Method::DELETE] {
            for scope in ["mobile:readonly", "mobile:standard"] {
                assert!(
                    !is_cds_denied_path(&method, "/api/mobile/push-token", scope),
                    "{scope} must allow {method} /api/mobile/push-token"
                );
            }
            assert!(is_cds_denied_path(
                &method,
                "/api/mobile/push-token",
                "qa:node"
            ));
            for path in [
                "/api/mobile/push-token/",
                "/api/mobile/push-token/other",
                "/api/mobile/push-token%2Fother",
                "/api/mobile/push-token%252Fother",
            ] {
                assert!(
                    is_cds_denied_path(&method, path, "mobile:readonly"),
                    "mobile:readonly must deny {method} {path}"
                );
            }
        }
        assert!(is_cds_denied_path(
            &Method::PUT,
            "/api/mobile/push-token",
            "mobile:readonly"
        ));
    }

    #[test]
    fn mobile_readonly_allows_single_segment_session_diff_only() {
        for scope in ["mobile:readonly", "mobile:standard"] {
            assert!(
                !is_cds_denied_path(&Method::POST, "/api/sessions/sess-1/diff", scope),
                "{scope} must allow POST /api/sessions/:id/diff"
            );
        }
        assert!(is_cds_denied_path(
            &Method::POST,
            "/api/sessions/sess-1/diff",
            "qa:node"
        ));
        for path in [
            "/api/sessions//diff",
            "/api/sessions/a/b/diff",
            "/api/sessions/sess-1/diff/",
            "/api/sessions/./diff",
            "/api/sessions/../diff",
            "/api/sessions/a%2Fb/diff",
            "/api/sessions/a%2fb/diff",
            "/api/sessions/a%252Fb/diff",
            "/api/sessions/a%252fb/diff",
            "/api/sessions/sess-1/diff/extra",
            "/api/sessions/sess-1/restore",
            "/api/sessions/sess-1/git/commit",
        ] {
            assert!(
                is_cds_denied_path(&Method::POST, path, "mobile:readonly"),
                "mobile:readonly must deny POST {path}"
            );
        }
    }

    #[test]
    fn mobile_readonly_enforces_strict_session_todos_paths_and_denies_writes() {
        for path in [
            "/api/sessions/sess-1/todos",
            "/api/sessions/sess-1/todos/history",
        ] {
            assert!(
                !is_cds_denied_path(&Method::GET, path, "mobile:readonly"),
                "mobile:readonly must allow GET {path}"
            );
            assert!(
                !is_cds_denied_path(&Method::HEAD, path, "mobile:readonly"),
                "mobile:readonly must allow HEAD {path}"
            );
            assert!(
                is_cds_denied_path(&Method::PUT, path, "mobile:readonly"),
                "mobile:readonly must deny PUT {path}"
            );
            assert!(
                is_cds_denied_path(&Method::PATCH, path, "mobile:readonly"),
                "mobile:readonly must deny PATCH {path}"
            );
            assert!(
                is_cds_denied_path(&Method::POST, path, "mobile:readonly"),
                "mobile:readonly must deny POST {path}"
            );
            assert!(
                is_cds_denied_path(&Method::DELETE, path, "mobile:readonly"),
                "mobile:readonly must deny DELETE {path}"
            );
        }
        for bad_path in [
            "/api/sessions/./todos",
            "/api/sessions/../todos",
            "/api/sessions/a%2fb/todos",
            "/api/sessions/a%2Fb/todos/history",
            "/api/sessions/a%252fb/todos",
            "/api/sessions/a%2eb/todos",
            "/api/sessions/a%5cb/todos",
            "/api/sessions/sess-1%3ffoo/todos",
            "/api/sessions/sess-1%23frag/todos",
            "/api/sessions/sess-1?foo/todos",
            "/api/sessions/sess-1#frag/todos",
            "/api/sessions/sess-1/./todos",
            "/api/sessions/sess-1/%2e%2e/todos",
            "/api/sessions/sess-1/todos/",
            "/api/sessions/sess-1/todos/history/",
            "/api/sessions/sess-1/todos/extra",
            "/api/sessions/sess-1/todos/history/extra",
            "/api/sessions/sess-1%2ftodos",
            "/api/sessions/sess-1%252ftodos",
            "/api/sessions/sess-1%5ctodos",
            "/api/sessions/sess-1/todos%2fhistory",
            "/api/sessions/sess-1/todos%252fhistory",
            "/api/sessions/sess-1/todos%3fplanId=1",
            "/api/sessions/sess-1/todos%23frag",
            "/api/sessions/sess-1/todos?planId=1",
            "/api/sessions/sess-1/todos#frag",
        ] {
            assert!(
                is_cds_denied_path(&Method::GET, bad_path, "mobile:readonly"),
                "mobile:readonly must deny GET {bad_path}"
            );
        }
        for (raw, decoded) in [
            ("/api/sessions/sess-1/%74odos", "/api/sessions/sess-1/todos"),
            (
                "/api/sessions/sess-1/todos/%68istory",
                "/api/sessions/sess-1/todos/history",
            ),
            ("/api/sessions/%2e%2e/todos", "/api/sessions/../todos"),
            ("/api/sessions/sess-1/%2e%2e/todos", "/api/sessions/todos"),
            ("/api/sessions/./todos", "/api/sessions/todos"),
            (
                "/api/sessions/other/../sess-1/todos",
                "/api/sessions/sess-1/todos",
            ),
            ("/api/sessions/sess-1/./todos", "/api/sessions/sess-1/todos"),
            ("/api/sessions/a%2eb/todos", "/api/sessions/a.b/todos"),
            ("/api/sessions/sess-1/todos/", "/api/sessions/sess-1/todos/"),
            (
                "/api/sessions/sess-1/todos/history/",
                "/api/sessions/sess-1/todos/history/",
            ),
            (
                "/api/sessions/sess-1/todos/extra",
                "/api/sessions/sess-1/todos/extra",
            ),
        ] {
            assert!(
                is_session_todos_request_denied(raw, decoded),
                "must deny raw={raw} decoded={decoded}"
            );
        }
        for allowed in [
            "/api/sessions/sess-1/todos",
            "/api/sessions/sess-1/todos/history",
            "/api/sessions/sess-1/work-items/todos",
            "/api/sessions/sess-1/work-items/todos/history",
        ] {
            assert!(
                !is_session_todos_request_denied(allowed, allowed),
                "must allow {allowed}"
            );
            assert!(
                !is_cds_denied_path(&Method::GET, allowed, "mobile:readonly"),
                "mobile:readonly must allow GET {allowed}"
            );
            assert!(
                !is_cds_denied_path(&Method::HEAD, allowed, "mobile:readonly"),
                "mobile:readonly must allow HEAD {allowed}"
            );
        }
        assert!(is_cds_denied_path(
            &Method::PATCH,
            "/api/sessions/sess-1/work-items/todos",
            "mobile:readonly"
        ));
    }

    #[test]
    fn verified_mobile_device_for_caller_fails_closed_on_missing_or_invalid_session() {
        use crate::auth::{
            MobileDeviceVerifyError, VerifiedMobileDevice, verified_mobile_device_for_caller,
        };
        let valid = |scope: &str| crate::http_primitives::VerifiedMobileSession {
            session_id: "dev-1".to_string(),
            label: "Phone".to_string(),
            scope: scope.to_string(),
            bound_host: "localhost".to_string(),
            node_id: None,
            allowed_project_ids: vec![],
            project_scope_restricted: false,
            allowed_platforms: vec![],
        };
        assert_eq!(
            verified_mobile_device_for_caller("owner", None, |_| unreachable!()),
            Ok(None)
        );
        assert_eq!(
            verified_mobile_device_for_caller("bot:worker", None, |_| unreachable!()),
            Ok(None)
        );
        assert_eq!(
            verified_mobile_device_for_caller("mobile:standard", None, |_| Some(valid(
                "mobile:standard"
            ))),
            Err(MobileDeviceVerifyError::Unauthorized)
        );
        assert_eq!(
            verified_mobile_device_for_caller("mobile:standard", Some("tok"), |_| None),
            Err(MobileDeviceVerifyError::Unauthorized)
        );
        assert_eq!(
            verified_mobile_device_for_caller("mobile:standard", Some("tok"), |_| Some(valid(
                "invalid:scope"
            ))),
            Err(MobileDeviceVerifyError::InvalidScope)
        );
        assert_eq!(
            verified_mobile_device_for_caller("mobile:standard", Some("tok"), |_| Some(valid(
                "mobile:standard"
            ))),
            Ok(Some(VerifiedMobileDevice {
                session_id: "dev-1".to_string(),
                label: "Phone".to_string(),
            }))
        );
    }

    #[test]
    fn verified_mobile_device_for_ingress_resolves_encrypted_remote_device_without_bearer() {
        use crate::auth::{
            IngressMode, MobileDeviceVerifyError, VerifiedMobileDevice,
            verified_mobile_device_for_ingress,
        };
        use crate::encrypted_remote_ingress::{
            REMOTE_SCOPE_DESKTOP_ATTACH, REMOTE_SCOPE_MOBILE_STANDARD,
            handshake_hub_and_sessions_for_test,
        };

        let (_hub, sessions) = handshake_hub_and_sessions_for_test(
            &[
                ("enc-phone-1", REMOTE_SCOPE_MOBILE_STANDARD, vec![]),
                ("enc-desktop-1", REMOTE_SCOPE_DESKTOP_ATTACH, vec![]),
            ],
            1_000,
        );
        let mobile_session = sessions[0].1.clone();
        let desktop_session = sessions[1].1.clone();
        let identity = mobile_session.caller_identity();
        assert_eq!(identity.permission_scope, REMOTE_SCOPE_MOBILE_STANDARD);
        assert_eq!(identity.device_id.as_deref(), Some("enc-phone-1"));
        assert!(identity.connection_id.is_some());
        assert!(identity.connection_generation.is_some());

        let mode = IngressMode::EncryptedRemote {
            session: mobile_session,
        };
        assert_eq!(
            verified_mobile_device_for_ingress(&mode, "mobile:standard", None, |_| unreachable!()),
            Ok(Some(VerifiedMobileDevice {
                session_id: "enc-phone-1".to_string(),
                label: "enc-phone-1".to_string(),
            }))
        );
        assert_eq!(
            verified_mobile_device_for_ingress(&mode, "mobile:readonly", None, |_| unreachable!()),
            Err(MobileDeviceVerifyError::InvalidScope)
        );

        let desktop_mode = IngressMode::EncryptedRemote {
            session: desktop_session,
        };
        assert_eq!(
            verified_mobile_device_for_ingress(
                &desktop_mode,
                REMOTE_SCOPE_DESKTOP_ATTACH,
                None,
                |_| unreachable!(),
            ),
            Ok(None)
        );
    }

    #[test]
    fn mobile_scopes_cannot_mutate_setup_routes_even_with_account_management_enabled() {
        for path in [
            "/api/setup/complete",
            "/api/setup/login/claude",
            "/api/setup/login/codex",
            "/api/setup/login/agy",
            "/api/setup/login/grok",
            "/api/setup/claude-sdk/install",
        ] {
            for scope in ["mobile:standard", "mobile:readonly", "qa:node"] {
                for allow_mgmt in [false, true] {
                    assert!(
                        super::is_cds_denied_path_with_flags(
                            &Method::POST,
                            path,
                            scope,
                            allow_mgmt
                        ),
                        "POST {path} must be denied for {scope} (allow_mgmt={allow_mgmt})"
                    );
                }
            }
        }
        for scope in ["mobile:standard", "mobile:readonly"] {
            assert!(
                !super::is_cds_denied_path_with_flags(
                    &Method::GET,
                    "/api/setup/status",
                    scope,
                    false
                ),
                "GET /api/setup/status stays readable for {scope}"
            );
            assert!(
                !super::is_cds_denied_path_with_flags(
                    &Method::GET,
                    "/api/setup/claude-sdk",
                    scope,
                    false
                ),
                "GET /api/setup/claude-sdk stays readable for {scope}"
            );
        }
    }
}
