use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use url::Url;

use crate::error::DeskError;

/// Loopback-enforced client configuration for connecting to a local AgentFlow Desk server.
#[derive(Clone, PartialEq, Eq)]
pub struct DeskConfig {
    base_url: Url,
    token: String,
    pty_bindings_path: Option<PathBuf>,
}

impl fmt::Debug for DeskConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeskConfig")
            .field("base_url", &self.base_url.as_str())
            .field("token", &"[REDACTED]")
            .field("pty_bindings_path", &self.pty_bindings_path)
            .finish()
    }
}

impl DeskConfig {
    /// Creates a new configuration after enforcing loopback host and non-empty bearer token.
    pub fn new(base_url: impl AsRef<str>, token: impl Into<String>) -> Result<Self, DeskError> {
        let parsed = parse_loopback_http_url(base_url.as_ref())?;
        let raw_token = token.into();
        let validated_token = validate_token(&raw_token)?;
        Ok(Self {
            base_url: parsed,
            token: validated_token,
            pty_bindings_path: None,
        })
    }

    /// Creates a configuration by reading the bearer token from a file on disk.
    pub fn from_token_file(
        base_url: impl AsRef<str>,
        token_path: impl AsRef<Path>,
    ) -> Result<Self, DeskError> {
        let content = fs::read_to_string(token_path.as_ref())?;
        Self::new(base_url, content.trim())
    }

    /// Configures an optional client-side slot-to-`ptyId` binding file outside any `af` ledger.
    pub fn with_pty_bindings_path(
        mut self,
        path: impl Into<PathBuf>,
    ) -> Result<Self, DeskError> {
        let candidate = path.into();
        validate_binding_path(&candidate)?;
        self.pty_bindings_path = Some(candidate);
        Ok(self)
    }

    /// Validated loopback base URL.
    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// Non-empty bearer token string.
    pub fn token(&self) -> &str {
        &self.token
    }

    /// Optional client-side PTY slot binding file path.
    pub fn pty_bindings_path(&self) -> Option<&Path> {
        self.pty_bindings_path.as_deref()
    }

    /// Formats the `Authorization: Bearer <token>` header value.
    pub fn bearer_header_value(&self) -> String {
        format!("Bearer {}", self.token)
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
    for forbidden in ["ledger.jsonl", "control.jsonl", "abort.intent", "aborted.json"] {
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

fn validate_token(raw: &str) -> Result<String, DeskError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DeskError::InvalidConfig(
            "bearer token must not be empty".to_string(),
        ));
    }
    if trimmed.contains('\r') || trimmed.contains('\n') {
        return Err(DeskError::InvalidConfig(
            "bearer token must not contain CR/LF".to_string(),
        ));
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
    if base.host_str() != target.host_str() || base.port_or_known_default() != target.port_or_known_default() {
        return Err(DeskError::InvalidConfig(
            "resolved URL escaped configured loopback origin".to_string(),
        ));
    }
    Ok(())
}
