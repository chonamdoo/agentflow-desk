use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use serde::{Deserialize, Serialize};
use thiserror::Error;
use url::{Host, Url};

use super::sanitizer::has_unsafe_origin_chars;

pub const BOT_BROWSER_READ_CAPABILITY: &str = "browser.read";
pub const BOT_BROWSER_INTERACT_CAPABILITY: &str = "browser.interact";
pub const MAX_ALLOWED_ORIGINS: usize = 32;
pub const MAX_ALLOWED_ORIGIN_LEN: usize = 256;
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
#[serde(rename_all = "camelCase", deny_unknown_fields)]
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
    if !has_read_cap {
        return Err(PolicyError::ReadCapabilityRequired);
    }
    if !config.enabled {
        return Err(PolicyError::BrowserCapabilityDisabled);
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
        if trimmed.is_empty() || trimmed.len() > MAX_ALLOWED_ORIGIN_LEN || trimmed.contains('*') {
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
    let invalid = |reason| PolicyError::InvalidUrl { reason };
    if raw.is_empty() || has_unsafe_origin_chars(raw) {
        return Err(invalid("empty_or_unsafe_characters"));
    }
    let (scheme, rest) = raw
        .split_once("://")
        .ok_or_else(|| invalid("expected_http_or_https_scheme"))?;
    if !(scheme.eq_ignore_ascii_case("http") || scheme.eq_ignore_ascii_case("https")) {
        return Err(invalid("unsupported_scheme"));
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if authority.is_empty() || authority.contains('@') {
        return Err(invalid("invalid_authority_or_userinfo"));
    }
    let parsed = Url::parse(raw).map_err(|_| invalid("url_parse_failed"))?;
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(invalid("userinfo_forbidden"));
    }
    let host_str = parsed
        .host_str()
        .filter(|h| !h.is_empty())
        .ok_or_else(|| invalid("missing_host"))?
        .to_string();
    match parsed.host() {
        Some(Host::Domain(domain)) => check_allowed_hostname(domain)?,
        Some(Host::Ipv4(ip)) => check_ssrf_ip(IpAddr::V4(ip))?,
        Some(Host::Ipv6(ip)) => check_ssrf_ip(IpAddr::V6(ip))?,
        None => return Err(invalid("missing_host")),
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
    if !normalize_allowed_origins(allowed_origins)?.contains(&validated.origin) {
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
    const BLOCKED_HOSTS: [&str; 11] = [
        "localhost",
        "localhost.localdomain",
        "ip6-localhost",
        "ip6-loopback",
        "metadata",
        "instance-data",
        "metadata.google.internal",
        "metadata.goog",
        "metadata.azure.com",
        "metadata.tencentyun.com",
        "metadata.aliyuncs.com",
    ];
    const BLOCKED_SUFFIXES: [&str; 5] = [".localhost", ".local", ".internal", ".ts.net", ".arpa"];
    if BLOCKED_HOSTS.contains(&normalized.as_str())
        || BLOCKED_SUFFIXES.iter().any(|s| normalized.ends_with(s))
    {
        return Err(PolicyError::BlockedSsrf {
            reason: "blocked_local_or_metadata_hostname",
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
    let o = ip.octets();
    let blocked = ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_multicast()
        || ip.is_broadcast()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && (o[1] & 0b1100_0000) == 64)
        || (o[0] == 192 && o[1] == 0 && (o[2] == 0 || o[2] == 2))
        || (o[0] == 198 && (o[1] == 18 || o[1] == 19))
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113);
    if blocked {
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
    let s = ip.segments();
    let blocked = ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || s[0..6] == [0, 0, 0, 0, 0, 0]
        || (s[0..4] == [0, 0, 0, 0] && s[4] == 0xffff && s[5] == 0)
        || (s[0] == 0x0064 && s[1] == 0xff9b && s[2..6] == [0, 0, 0, 0])
        || (s[0] == 0x0064 && s[1] == 0xff9b && s[2] == 0x0001)
        || s[0] == 0x2002
        || (s[0] == 0x2001 && s[1] == 0x0000)
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xffc0) == 0xfec0
        || (s[0] == 0x2001 && s[1] == 0x0db8);
    if blocked {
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
            assert_eq!(BrowserTool::parse(raw).expect("allowlisted").as_str(), raw);
        }
    }
}
