use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};

pub const BOT_BROWSER_READ_CAPABILITY: &str = "browser.read";
pub const BOT_BROWSER_INTERACT_CAPABILITY: &str = "browser.interact";
pub const MAX_ALLOWED_ORIGINS: usize = 32;

pub const BOT_BROWSER_READ_TOOLS: [&str; 5] = [
    "browser_open",
    "browser_snapshot",
    "browser_screenshot",
    "browser_extract",
    "browser_close",
];

pub const BOT_BROWSER_INTERACT_TOOLS: [&str; 2] = ["browser_click", "browser_type"];

pub const BOT_BROWSER_ALL_TOOLS: [&str; 7] = [
    "browser_open",
    "browser_snapshot",
    "browser_screenshot",
    "browser_extract",
    "browser_close",
    "browser_click",
    "browser_type",
];

pub const FORBIDDEN_CREDENTIAL_TOOLS: [&str; 2] = ["credential_fill", "vault_fill"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BrowserTool {
    BrowserOpen,
    BrowserSnapshot,
    BrowserScreenshot,
    BrowserExtract,
    BrowserClose,
    BrowserClick,
    BrowserType,
}

impl BrowserTool {
    pub fn parse(raw: &str) -> Result<Self, PolicyError> {
        let normalized = raw.trim().to_ascii_lowercase();
        if FORBIDDEN_CREDENTIAL_TOOLS.contains(&normalized.as_str()) {
            return Err(PolicyError::CredentialFillForbidden { tool: normalized });
        }
        match normalized.as_str() {
            "browser_open" => Ok(Self::BrowserOpen),
            "browser_snapshot" => Ok(Self::BrowserSnapshot),
            "browser_screenshot" => Ok(Self::BrowserScreenshot),
            "browser_extract" => Ok(Self::BrowserExtract),
            "browser_close" => Ok(Self::BrowserClose),
            "browser_click" => Ok(Self::BrowserClick),
            "browser_type" => Ok(Self::BrowserType),
            _ => Err(PolicyError::UnknownBrowserTool {
                tool: raw.trim().to_string(),
            }),
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BrowserOpen => "browser_open",
            Self::BrowserSnapshot => "browser_snapshot",
            Self::BrowserScreenshot => "browser_screenshot",
            Self::BrowserExtract => "browser_extract",
            Self::BrowserClose => "browser_close",
            Self::BrowserClick => "browser_click",
            Self::BrowserType => "browser_type",
        }
    }

    pub const fn is_interact(self) -> bool {
        matches!(self, Self::BrowserClick | Self::BrowserType)
    }

    pub const fn action_class(self) -> &'static str {
        if self.is_interact() {
            "write_external"
        } else {
            "read_remote"
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotBrowserCapabilityConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub allow_interact: bool,
    #[serde(default)]
    pub dedicated_profile: bool,
    #[serde(default)]
    pub headed: bool,
    #[serde(default)]
    pub allowed_origins: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserToolDecision {
    pub tool: BrowserTool,
    pub action_class: &'static str,
    pub requires_approval: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedBrowserUrl {
    pub url: String,
    pub origin: String,
    pub host: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum PolicyError {
    #[error("credential_fill_headless_forbidden: tool {tool} is permanently disabled")]
    CredentialFillForbidden { tool: String },
    #[error("unknown_browser_tool: {tool}")]
    UnknownBrowserTool { tool: String },
    #[error("browser_capability_disabled")]
    BrowserCapabilityDisabled,
    #[error("browser_read_capability_required")]
    ReadCapabilityRequired,
    #[error("browser_interact_capability_required")]
    InteractCapabilityRequired,
    #[error("too many allowedOrigins (max {MAX_ALLOWED_ORIGINS})")]
    TooManyAllowedOrigins,
    #[error("invalid_allowed_origin: {origin}")]
    InvalidAllowedOrigin { origin: String },
    #[error("invalid_browser_url: {reason}")]
    InvalidUrl { reason: &'static str },
    #[error("blocked_ssrf_destination: {reason}")]
    BlockedSsrf { reason: &'static str },
    #[error("origin_not_allowed: {origin}")]
    OriginNotAllowed { origin: String },
}

impl PolicyError {
    pub const fn code(&self) -> &'static str {
        match self {
            Self::CredentialFillForbidden { .. } => "credential_fill_headless_forbidden",
            Self::UnknownBrowserTool { .. } => "unknown_browser_tool",
            Self::BrowserCapabilityDisabled => "browser_capability_disabled",
            Self::ReadCapabilityRequired => "browser_read_capability_required",
            Self::InteractCapabilityRequired => "browser_interact_capability_required",
            Self::TooManyAllowedOrigins => "too_many_allowed_origins",
            Self::InvalidAllowedOrigin { .. } => "invalid_allowed_origin",
            Self::InvalidUrl { .. } => "invalid_browser_url",
            Self::BlockedSsrf { .. } => "blocked_ssrf_destination",
            Self::OriginNotAllowed { .. } => "origin_not_allowed",
        }
    }
}

pub fn reject_credential_tool(tool_name: &str) -> Result<(), PolicyError> {
    let normalized = tool_name.trim().to_ascii_lowercase();
    if FORBIDDEN_CREDENTIAL_TOOLS.contains(&normalized.as_str()) {
        return Err(PolicyError::CredentialFillForbidden { tool: normalized });
    }
    Ok(())
}

pub fn evaluate_tool_request(
    tool_name: &str,
    config: &BotBrowserCapabilityConfig,
    has_read_cap: bool,
    has_interact_cap: bool,
) -> Result<BrowserToolDecision, PolicyError> {
    let tool = BrowserTool::parse(tool_name)?;
    if has_interact_cap && !has_read_cap {
        return Err(PolicyError::ReadCapabilityRequired);
    }
    if !config.enabled {
        return Err(PolicyError::BrowserCapabilityDisabled);
    }
    if !has_read_cap {
        return Err(PolicyError::ReadCapabilityRequired);
    }
    if tool.is_interact() && (!config.allow_interact || !has_interact_cap) {
        return Err(PolicyError::InteractCapabilityRequired);
    }
    Ok(BrowserToolDecision {
        tool,
        action_class: tool.action_class(),
        requires_approval: tool.is_interact(),
    })
}

pub fn validate_capability_config(
    config: &BotBrowserCapabilityConfig,
) -> Result<Vec<String>, PolicyError> {
    normalize_allowed_origins(&config.allowed_origins)
}

pub fn normalize_allowed_origins(origins: &[String]) -> Result<Vec<String>, PolicyError> {
    if origins.len() > MAX_ALLOWED_ORIGINS {
        return Err(PolicyError::TooManyAllowedOrigins);
    }
    let mut normalized = Vec::with_capacity(origins.len());
    for raw in origins {
        let trimmed = raw.trim();
        let invalid = || PolicyError::InvalidAllowedOrigin {
            origin: raw.clone(),
        };
        if trimmed.is_empty() || trimmed.contains('*') {
            return Err(invalid());
        }
        let validated = validate_ssrf_url(trimmed).map_err(|_| invalid())?;
        let parsed = Url::parse(&validated.url).map_err(|_| invalid())?;
        if (parsed.path() != "/" && !parsed.path().is_empty())
            || parsed.query().is_some()
            || parsed.fragment().is_some()
        {
            return Err(invalid());
        }
        if !normalized.contains(&validated.origin) {
            normalized.push(validated.origin);
        }
    }
    Ok(normalized)
}

pub fn validate_ssrf_url(raw: &str) -> Result<ValidatedBrowserUrl, PolicyError> {
    if raw.is_empty()
        || raw
            .chars()
            .any(|ch| ch.is_control() || ch.is_whitespace() || matches!(ch, '<' | '>' | '\\'))
    {
        return Err(PolicyError::InvalidUrl {
            reason: "empty_or_unsafe_characters",
        });
    }
    let (scheme, rest) = raw.split_once("://").ok_or(PolicyError::InvalidUrl {
        reason: "expected_http_or_https_scheme",
    })?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err(PolicyError::InvalidUrl {
            reason: "unsupported_scheme",
        });
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(PolicyError::InvalidUrl {
            reason: "invalid_authority_or_userinfo",
        });
    }
    let parsed = Url::parse(raw).map_err(|_| PolicyError::InvalidUrl {
        reason: "url_parse_failed",
    })?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(PolicyError::InvalidUrl {
            reason: "userinfo_forbidden",
        });
    }
    let host_str = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or(PolicyError::InvalidUrl {
            reason: "missing_host",
        })?
        .to_string();
    match parsed.host() {
        Some(Host::Domain(domain)) => check_allowed_hostname(domain)?,
        Some(Host::Ipv4(ip)) => check_ssrf_ip(IpAddr::V4(ip))?,
        Some(Host::Ipv6(ip)) => check_ssrf_ip(IpAddr::V6(ip))?,
        None => {
            return Err(PolicyError::InvalidUrl {
                reason: "missing_host",
            });
        }
    }
    let origin = match parsed.port() {
        Some(port) => format!("{}://{host_str}:{port}", parsed.scheme()),
        None => format!("{}://{host_str}", parsed.scheme()),
    };
    Ok(ValidatedBrowserUrl {
        url: parsed.into(),
        origin,
        host: host_str,
    })
}

pub fn validate_bot_navigation_url(
    raw: &str,
    allowed_origins: &[String],
) -> Result<ValidatedBrowserUrl, PolicyError> {
    let validated = validate_ssrf_url(raw)?;
    let normalized = normalize_allowed_origins(allowed_origins)?;
    if !normalized.contains(&validated.origin) {
        return Err(PolicyError::OriginNotAllowed {
            origin: validated.origin,
        });
    }
    Ok(validated)
}

pub fn check_allowed_hostname(host: &str) -> Result<(), PolicyError> {
    let normalized = host.trim_end_matches('.').to_ascii_lowercase();
    if normalized.is_empty() {
        return Err(PolicyError::InvalidUrl {
            reason: "empty_host",
        });
    }
    if matches!(
        normalized.as_str(),
        "metadata.google.internal" | "metadata.goog" | "metadata" | "instance-data"
    ) {
        return Err(PolicyError::BlockedSsrf {
            reason: "cloud_metadata_hostname",
        });
    }
    if let Ok(ip) = normalized.parse::<IpAddr>() {
        check_ssrf_ip(ip)?;
    }
    Ok(())
}

pub fn check_ssrf_ip(ip: IpAddr) -> Result<(), PolicyError> {
    match ip {
        IpAddr::V4(v4) => check_ssrf_ipv4(v4),
        IpAddr::V6(v6) => check_ssrf_ipv6(v6),
    }
}

fn check_ssrf_ipv4(ip: Ipv4Addr) -> Result<(), PolicyError> {
    if ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || ip.octets() == [100, 100, 100, 200]
    {
        return Err(PolicyError::BlockedSsrf {
            reason: "blocked_ipv4_address",
        });
    }
    Ok(())
}

fn check_ssrf_ipv6(ip: Ipv6Addr) -> Result<(), PolicyError> {
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return check_ssrf_ipv4(mapped);
    }
    let segs = ip.segments();
    if segs[0..6] == [0, 0, 0, 0, 0, 0] && !(segs[6] == 0 && (segs[7] == 0 || segs[7] == 1)) {
        return check_ssrf_ipv4(Ipv4Addr::new(
            (segs[6] >> 8) as u8,
            (segs[6] & 0xff) as u8,
            (segs[7] >> 8) as u8,
            (segs[7] & 0xff) as u8,
        ));
    }
    if ip.is_unspecified()
        || ip.is_unicast_link_local()
        || ip.is_multicast()
        || segs == [0xfd00, 0x0ec2, 0, 0, 0, 0, 0, 0x0254]
    {
        return Err(PolicyError::BlockedSsrf {
            reason: "blocked_ipv6_address",
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn browser_tool_as_str_and_allowlist_match() {
        for raw in BOT_BROWSER_ALL_TOOLS {
            let parsed = BrowserTool::parse(raw).expect("allowlisted");
            assert_eq!(parsed.as_str(), raw);
        }
    }
}
