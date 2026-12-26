use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use url::Url;

use crate::error::DeskError;

/// Memory-only authentication credential for AgentFlow Desk HTTP and WebSocket calls.
///
/// Intentionally does not derive `Serialize` or `Deserialize` so attach session cookies
/// cannot be serialized to disk.
#[derive(Clone, PartialEq, Eq)]
pub enum AuthCredential {
    /// Local loopback install bearer token (`Authorization: Bearer <token>`).
    InstallToken(String),
    /// Remote SSH-attach session cookie (`Cookie` + bound `Origin`, never `Authorization`).
    AttachSessionCookie {
        cookie_header: String,
        origin: String,
    },
}

impl fmt::Debug for AuthCredential {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InstallToken(_) => f.write_str("AuthCredential::InstallToken([REDACTED])"),
            Self::AttachSessionCookie { origin, .. } => f
                .debug_struct("AuthCredential::AttachSessionCookie")
                .field("cookie_header", &"[REDACTED]")
                .field("origin", origin)
                .finish(),
        }
    }
}

#[derive(Debug, Default)]
struct GateState {
    revoked: AtomicBool,
    connection_cycle: AtomicU64,
}

/// Immediate kill-switch gating all outgoing HTTP and WebSocket requests for a client.
///
/// When the SSH forward child exits, `revoke()` flips the atomic flag with `SeqCst`
/// ordering so no subsequent request or cookie can ever reach another process reusing the port.
#[derive(Clone, Debug)]
pub struct SessionGate(Arc<GateState>);

impl SessionGate {
    pub fn same_connection(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Creates an open gate that permits outgoing requests.
    pub fn open() -> Self {
        Self(Arc::default())
    }

    /// Permanently revokes the gate, immediately rejecting all subsequent requests.
    pub fn revoke(&self) {
        self.0.revoked.store(true, Ordering::SeqCst);
    }

    /// Returns `true` after `revoke()` has been called.
    pub fn is_revoked(&self) -> bool {
        self.0.revoked.load(Ordering::SeqCst)
    }

    pub fn connection_cycle(&self) -> u64 {
        self.0.connection_cycle.load(Ordering::Acquire)
    }

    pub fn advance_connection_cycle(&self) {
        self.0.connection_cycle.fetch_add(1, Ordering::AcqRel);
    }
}

impl Default for SessionGate {
    fn default() -> Self {
        Self::open()
    }
}

/// Loopback-enforced client configuration for connecting to a local or SSH-attached Desk server.
#[derive(Clone, PartialEq, Eq)]
pub struct DeskConfig {
    base_url: Url,
    credential: AuthCredential,
    pty_bindings_path: Option<PathBuf>,
}

impl fmt::Debug for DeskConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeskConfig")
            .field("base_url", &self.base_url.as_str())
            .field("credential", &self.credential)
            .field("pty_bindings_path", &self.pty_bindings_path)
            .finish()
    }
}

impl DeskConfig {
    /// Creates a local loopback configuration using an install bearer token.
    pub fn new(base_url: impl AsRef<str>, token: impl Into<String>) -> Result<Self, DeskError> {
        let parsed = parse_loopback_http_url(base_url.as_ref())?;
        let raw_token = token.into();
        let validated_token = validate_header_secret(&raw_token, "bearer token")?;
        Ok(Self {
            base_url: parsed,
            credential: AuthCredential::InstallToken(validated_token),
            pty_bindings_path: None,
        })
    }

    /// Creates a remote SSH-attach configuration using a memory-only session cookie and bound origin.
    pub fn new_remote_attach(
        base_url: &str,
        cookie_header: String,
        origin: String,
    ) -> Result<Self, DeskError> {
        let parsed = parse_strict_ipv4_loopback_port_url(base_url)?;
        let expected_origin = expected_origin_for_url(&parsed)?;
        let trimmed_origin = origin.trim();
        if trimmed_origin != expected_origin {
            return Err(DeskError::InvalidConfig(format!(
                "remote attach origin '{trimmed_origin}' must exactly match '{expected_origin}'"
            )));
        }
        let validated_cookie = validate_header_secret(&cookie_header, "session cookie")?;
        if !validated_cookie.contains('=') {
            return Err(DeskError::InvalidConfig(
                "session cookie must be in '<name>=<value>' format".to_string(),
            ));
        }
        Ok(Self {
            base_url: parsed,
            credential: AuthCredential::AttachSessionCookie {
                cookie_header: validated_cookie,
                origin: expected_origin,
            },
            pty_bindings_path: None,
        })
    }

    /// Creates a local configuration by reading the bearer token from a file on disk.
    pub fn from_token_file(
        base_url: impl AsRef<str>,
        token_path: impl AsRef<Path>,
    ) -> Result<Self, DeskError> {
        let content = fs::read_to_string(token_path.as_ref())?;
        Self::new(base_url, content.trim())
    }

    /// Configures an optional client-side slot-to-`ptyId` binding file outside any `af` ledger.
    pub fn with_pty_bindings_path(mut self, path: impl Into<PathBuf>) -> Result<Self, DeskError> {
        if self.is_remote_attach() {
            return Err(DeskError::InvalidConfig(
                "remote attach mode must not configure a local pty bindings file".to_string(),
            ));
        }
        let candidate = path.into();
        validate_binding_path(&candidate)?;
        self.pty_bindings_path = Some(candidate);
        Ok(self)
    }

    /// Validated loopback base URL.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// Returns the memory-only authentication credential.
    pub fn credential(&self) -> &AuthCredential {
        &self.credential
    }

    /// Returns `true` when configured for remote SSH-attach cookie authentication.
    pub fn is_remote_attach(&self) -> bool {
        matches!(self.credential, AuthCredential::AttachSessionCookie { .. })
    }

    /// Returns the bearer token string for local install-token configs, or an empty string in remote mode.
    pub fn token(&self) -> &str {
        match &self.credential {
            AuthCredential::InstallToken(token) => token,
            AuthCredential::AttachSessionCookie { .. } => "",
        }
    }

    /// Returns the `Cookie` header value when in remote SSH-attach mode.
    pub fn cookie_header(&self) -> Option<&str> {
        match &self.credential {
            AuthCredential::AttachSessionCookie { cookie_header, .. } => Some(cookie_header),
            AuthCredential::InstallToken(_) => None,
        }
    }

    /// Returns the bound `Origin` header value when in remote SSH-attach mode.
    pub fn origin(&self) -> Option<&str> {
        match &self.credential {
            AuthCredential::AttachSessionCookie { origin, .. } => Some(origin),
            AuthCredential::InstallToken(_) => None,
        }
    }

    /// Optional client-side PTY slot binding file path.
    pub fn pty_bindings_path(&self) -> Option<&Path> {
        self.pty_bindings_path.as_deref()
    }

    /// Formats the `Authorization: Bearer <token>` header value for local install-token mode.
    pub fn bearer_header_value(&self) -> String {
        match &self.credential {
            AuthCredential::InstallToken(token) => format!("Bearer {token}"),
            AuthCredential::AttachSessionCookie { .. } => String::new(),
        }
    }

    /// Formats the HTTP `Host` header value matching the configured loopback authority.
    pub fn host_header_value(&self) -> Result<String, DeskError> {
        host_header_for_url(&self.base_url)
    }

    /// Resolves a relative API path against the validated loopback base URL.
    pub fn http_url(&self, path: &str) -> Result<Url, DeskError> {
        let joined = self
            .base_url
            .join(path)
            .map_err(|err| DeskError::InvalidConfig(format!("invalid path '{path}': {err}")))?;
        ensure_same_loopback_origin(&self.base_url, &joined)?;
        Ok(joined)
    }

    /// Resolves a relative WebSocket path (with optional query) using `ws://` on the loopback host.
    pub fn ws_url(&self, path_and_query: &str) -> Result<Url, DeskError> {
        let joined = self.http_url(path_and_query)?;
        let mut ws = joined;
        ws.set_scheme("ws")
            .map_err(|()| DeskError::InvalidConfig("failed to switch scheme to ws".to_string()))?;
        Ok(ws)
    }
}

pub(crate) fn validate_binding_path(path: &Path) -> Result<(), DeskError> {
    let text = path.to_string_lossy();
    let lower = text.to_ascii_lowercase();
    for forbidden in [
        "ledger.jsonl",
        "control.jsonl",
        "abort.intent",
        "aborted.json",
    ] {
        if path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|name| name.eq_ignore_ascii_case(forbidden))
        {
            return Err(DeskError::InvalidConfig(format!(
                "pty bindings path cannot target af ledger file '{forbidden}'"
            )));
        }
    }
    if lower.contains("/agent-flow/") || lower.contains("\\agent-flow\\") {
        return Err(DeskError::InvalidConfig(
            "pty bindings path must not reside inside an agent-flow ledger directory".to_string(),
        ));
    }
    Ok(())
}

fn validate_header_secret(raw: &str, label: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must not be empty"
        )));
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(DeskError::InvalidConfig(format!(
            "{label} must not contain CR/LF"
        )));
    }
    Ok(trimmed.to_string())
}

pub(crate) fn host_header_for_url(url: &Url) -> Result<String, DeskError> {
    let host = url
        .host_str()
        .ok_or_else(|| DeskError::InvalidConfig("missing host".to_string()))?;
    match url.port() {
        Some(port) => Ok(format!("{host}:{port}")),
        None => Ok(host.to_string()),
    }
}

pub(crate) fn expected_origin_for_url(url: &Url) -> Result<String, DeskError> {
    let host_port = host_header_for_url(url)?;
    Ok(format!("{}://{host_port}", url.scheme()))
}

pub(crate) fn parse_strict_ipv4_loopback_port_url(raw: &str) -> Result<Url, DeskError> {
    let parsed = parse_loopback_http_url(raw)?;
    if parsed.host_str() != Some("127.0.0.1") {
        return Err(DeskError::InvalidConfig(format!(
            "remote attach URL must use 127.0.0.1, got '{:?}'",
            parsed.host_str()
        )));
    }
    match parsed.port() {
        Some(port) if port > 0 => Ok(parsed),
        _ => Err(DeskError::InvalidConfig(
            "remote attach URL must specify an explicit non-zero local port".to_string(),
        )),
    }
}

pub(crate) fn parse_loopback_http_url(raw: &str) -> Result<Url, DeskError> {
    let mut url = Url::parse(raw.trim())
        .map_err(|err| DeskError::InvalidConfig(format!("invalid base_url: {err}")))?;
    if url.scheme() != "http" {
        return Err(DeskError::InvalidConfig(format!(
            "base_url scheme must be 'http' for loopback connection, got '{}'",
            url.scheme()
        )));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(DeskError::InvalidConfig(
            "base_url must not contain userinfo".to_string(),
        ));
    }
    let host = url
        .host_str()
        .ok_or_else(|| DeskError::InvalidConfig("base_url must specify a host".to_string()))?;
    if !is_allowed_loopback_host(host) {
        return Err(DeskError::InvalidConfig(format!(
            "non-loopback host '{host}' is forbidden; only 127.0.0.1, localhost, and [::1] are allowed"
        )));
    }
    url.set_fragment(None);
    url.set_query(None);
    if !url.path().ends_with('/') {
        let normalized = if url.path().is_empty() {
            "/".to_string()
        } else {
            format!("{}/", url.path())
        };
        url.set_path(&normalized);
    }
    Ok(url)
}

fn is_allowed_loopback_host(host: &str) -> bool {
    matches!(
        host.to_ascii_lowercase().as_str(),
        "127.0.0.1" | "localhost" | "[::1]" | "::1"
    )
}

fn ensure_same_loopback_origin(base: &Url, target: &Url) -> Result<(), DeskError> {
    if base.host_str() != target.host_str()
        || base.port_or_known_default() != target.port_or_known_default()
    {
        return Err(DeskError::InvalidConfig(
            "resolved URL escaped configured loopback origin".to_string(),
        ));
    }
    Ok(())
}
