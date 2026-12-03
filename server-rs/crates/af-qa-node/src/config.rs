use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};
use uuid::Uuid;

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("invalid desk url: {0}")]
    InvalidUrl(String),
    #[error("invalid node id: {0}")]
    InvalidNodeId(String),
    #[error("invalid platform: {0}")]
    InvalidPlatform(String),
    #[error("config not found at {0}")]
    NotFound(PathBuf),
    #[error("invalid config file: {0}")]
    InvalidConfig(String),
    #[error("config i/o error: {0}")]
    Io(String),
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NodeConfig {
    pub url: String,
    pub node_id: String,
    pub session_id: String,
    pub bearer_token: String,
    pub device_name: String,
    #[serde(default)]
    pub platforms: Vec<String>,
    #[serde(default)]
    pub project_ids: Vec<String>,
    pub paired_at: String,
}

impl fmt::Debug for NodeConfig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NodeConfig")
            .field("url", &self.url)
            .field("node_id", &self.node_id)
            .field("session_id", &self.session_id)
            .field("bearer_token", &"[REDACTED]")
            .field("device_name", &self.device_name)
            .field("platforms", &self.platforms)
            .field("project_ids", &self.project_ids)
            .field("paired_at", &self.paired_at)
            .finish()
    }
}

impl NodeConfig {
    pub fn to_public(&self) -> PublicNodeConfig {
        PublicNodeConfig {
            url: self.url.clone(),
            node_id: self.node_id.clone(),
            session_id: self.session_id.clone(),
            device_name: self.device_name.clone(),
            platforms: self.platforms.clone(),
            project_ids: self.project_ids.clone(),
            paired_at: self.paired_at.clone(),
            token_configured: !self.bearer_token.trim().is_empty(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublicNodeConfig {
    pub url: String,
    pub node_id: String,
    pub session_id: String,
    pub device_name: String,
    pub platforms: Vec<String>,
    pub project_ids: Vec<String>,
    pub paired_at: String,
    pub token_configured: bool,
}

pub fn default_config_path() -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join(".agentflow-qa-node").join("config.json")
}

pub fn default_journal_dir(config_path: &Path) -> PathBuf {
    config_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("journal")
}

fn is_loopback_host(host: &Host<&str>) -> bool {
    match host {
        Host::Ipv4(v4) => v4.is_loopback(),
        Host::Ipv6(v6) => v6.is_loopback(),
        Host::Domain(dom) => dom.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
    }
}

pub fn contains_forbidden_control_chars(raw: &str) -> bool {
    raw.bytes().any(|b| matches!(b, b'\r' | b'\n' | b'\0'))
}

pub fn validate_desk_url(raw: &str) -> Result<String, ConfigError> {
    if contains_forbidden_control_chars(raw) {
        return Err(ConfigError::InvalidUrl(
            "url must not contain control characters".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(ConfigError::InvalidUrl("url must not be empty".to_string()));
    }
    let parsed = Url::parse(trimmed).map_err(|err| ConfigError::InvalidUrl(err.to_string()))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(ConfigError::InvalidUrl(
            "only http and https schemes are supported".to_string(),
        ));
    }
    let Some(host) = parsed.host() else {
        return Err(ConfigError::InvalidUrl("url missing host".to_string()));
    };
    if parsed.scheme() == "http" && !is_loopback_host(&host) {
        return Err(ConfigError::InvalidUrl(
            "plaintext http:// is only allowed for loopback hosts; use https:// for remote hosts"
                .to_string(),
        ));
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(ConfigError::InvalidUrl(
            "url must not embed credentials".to_string(),
        ));
    }
    let normalized = parsed.as_str().trim_end_matches('/').to_string();
    Ok(normalized)
}

pub fn validate_node_id(raw: &str) -> Result<String, ConfigError> {
    if contains_forbidden_control_chars(raw) {
        return Err(ConfigError::InvalidNodeId(
            "node id contains control characters".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.len() > 64 {
        return Err(ConfigError::InvalidNodeId(
            "node id must be 1..=64 characters".to_string(),
        ));
    }
    if trimmed.contains("..") || trimmed.contains('/') || trimmed.contains('\\') {
        return Err(ConfigError::InvalidNodeId(
            "node id contains forbidden path characters".to_string(),
        ));
    }
    let bytes = trimmed.as_bytes();
    if !bytes[0].is_ascii_alphanumeric() {
        return Err(ConfigError::InvalidNodeId(
            "node id must start with an ascii letter or digit".to_string(),
        ));
    }
    if !bytes
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    {
        return Err(ConfigError::InvalidNodeId(
            "node id contains unsupported characters".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_platforms(raw: &[String]) -> Result<Vec<String>, ConfigError> {
    let mut out = Vec::new();
    for entry in raw {
        let lower = entry.trim().to_ascii_lowercase();
        if !matches!(lower.as_str(), "android" | "ios") {
            return Err(ConfigError::InvalidPlatform(entry.clone()));
        }
        if !out.contains(&lower) {
            out.push(lower);
        }
    }
    Ok(out)
}

pub fn sanitize_secret_text(text: &str, secrets: &[&str]) -> String {
    let mut scrubbed = text.to_string();
    for secret in secrets {
        let trimmed = secret.trim();
        if !trimmed.is_empty() && scrubbed.contains(trimmed) {
            let marker = af_redact::redacted_marker(trimmed);
            scrubbed = scrubbed.replace(trimmed, &marker);
        }
    }
    af_redact::redact_sensitive_text(&scrubbed)
}

pub fn save_config_atomic(path: &Path, config: &NodeConfig) -> Result<(), ConfigError> {
    validate_desk_url(&config.url)?;
    validate_node_id(&config.node_id)?;
    if config.bearer_token.trim().is_empty()
        || contains_forbidden_control_chars(&config.bearer_token)
    {
        return Err(ConfigError::InvalidConfig(
            "bearer token is empty or contains invalid characters".to_string(),
        ));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    let parent_existed = parent.exists();
    fs::create_dir_all(parent).map_err(|err| ConfigError::Io(err.to_string()))?;
    #[cfg(unix)]
    if !parent_existed {
        let _ = fs::set_permissions(parent, fs::Permissions::from_mode(0o700));
    }

    let tmp_name = format!(".qa-node-config.tmp-{}", Uuid::new_v4());
    let tmp_path = parent.join(tmp_name);
    let bytes = serde_json::to_vec_pretty(config)
        .map_err(|err| ConfigError::InvalidConfig(err.to_string()))?;

    let mut opts = OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        opts.mode(0o600);
    }

    let mut file = opts
        .open(&tmp_path)
        .map_err(|err| ConfigError::Io(err.to_string()))?;
    if let Err(err) = file.write_all(&bytes).and_then(|()| file.sync_all()) {
        drop(file);
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Io(err.to_string()));
    }
    #[cfg(unix)]
    {
        if let Err(err) = fs::set_permissions(&tmp_path, fs::Permissions::from_mode(0o600)) {
            drop(file);
            let _ = fs::remove_file(&tmp_path);
            return Err(ConfigError::Io(err.to_string()));
        }
    }
    drop(file);

    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(ConfigError::Io(err.to_string()));
    }
    #[cfg(unix)]
    {
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    if let Ok(dir) = File::open(parent) {
        let _ = dir.sync_all();
    }
    Ok(())
}

pub fn load_config(path: &Path) -> Result<NodeConfig, ConfigError> {
    if !path.exists() {
        return Err(ConfigError::NotFound(path.to_path_buf()));
    }
    let raw = fs::read_to_string(path).map_err(|err| ConfigError::Io(err.to_string()))?;
    let parsed: NodeConfig = serde_json::from_str(&raw).map_err(|err| {
        ConfigError::InvalidConfig(af_redact::redact_sensitive_text(&err.to_string()))
    })?;
    validate_desk_url(&parsed.url)?;
    validate_node_id(&parsed.node_id)?;
    if parsed.bearer_token.trim().is_empty()
        || contains_forbidden_control_chars(&parsed.bearer_token)
    {
        return Err(ConfigError::InvalidConfig(
            "config bearer token is missing or invalid".to_string(),
        ));
    }
    Ok(parsed)
}
