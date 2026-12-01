use std::fs;
use std::io::ErrorKind;
use std::net::IpAddr;
use std::path::Path;

use af_skill_bundle::store::paths::validate_channel_name;
use serde::Deserialize;

use crate::error::SyncError;

const DEFAULT_MCP_PATH: &str = "/mcp";
const CONFIG_MAX_BYTES: u64 = 16 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpTarget {
    pub host: String,
    pub port: u16,
    pub path: String,
}

impl HttpTarget {
    pub fn authority(&self) -> String {
        if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        }
    }

    pub fn url(&self) -> String {
        format!("http://{}{}", self.authority(), self.path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TransportConfig {
    Http {
        target: HttpTarget,
        token_env: String,
    },
    Stdio {
        command: String,
        args: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyncConfig {
    pub enabled: bool,
    pub channel: String,
    pub transport: TransportConfig,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigLoad {
    Absent,
    Loaded(SyncConfig),
    Invalid(String),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct RawConfig {
    enabled: Option<bool>,
    transport: String,
    url: Option<String>,
    token_env: Option<String>,
    command: Option<String>,
    args: Option<Vec<String>>,
    channel: String,
}

impl SyncConfig {
    pub fn server_id(&self) -> String {
        match &self.transport {
            TransportConfig::Http { target, .. } => target.url(),
            TransportConfig::Stdio { command, args } => {
                format!("stdio:{command} {}", args.join(" "))
            }
        }
    }

    pub fn parse(bytes: &[u8]) -> Result<Self, SyncError> {
        let raw: RawConfig = serde_json::from_slice(bytes)
            .map_err(|err| SyncError::Config(format!("skills-sync.json is invalid: {err}")))?;
        validate_channel_name(&raw.channel)
            .map_err(|err| SyncError::Config(format!("channel: {err}")))?;
        let transport = match raw.transport.as_str() {
            "http" => http_transport(&raw)?,
            "stdio" => stdio_transport(&raw)?,
            other => {
                return Err(SyncError::Config(format!(
                    "transport must be \"http\" or \"stdio\", got \"{other}\""
                )));
            }
        };
        Ok(Self {
            enabled: raw.enabled.unwrap_or(true),
            channel: raw.channel,
            transport,
        })
    }
}

fn http_transport(raw: &RawConfig) -> Result<TransportConfig, SyncError> {
    if raw.command.is_some() || raw.args.is_some() {
        return Err(SyncError::Config(
            "an http transport takes url and tokenEnv, not command or args".to_string(),
        ));
    }
    let url = raw
        .url
        .as_deref()
        .ok_or_else(|| SyncError::Config("an http transport needs url".to_string()))?;
    let token_env = raw
        .token_env
        .as_deref()
        .ok_or_else(|| SyncError::Config("an http transport needs tokenEnv".to_string()))?;
    if !is_env_name(token_env) {
        return Err(SyncError::Config(format!(
            "tokenEnv \"{token_env}\" is not an environment variable name"
        )));
    }
    Ok(TransportConfig::Http {
        target: parse_loopback_url(url)?,
        token_env: token_env.to_string(),
    })
}

fn stdio_transport(raw: &RawConfig) -> Result<TransportConfig, SyncError> {
    if raw.url.is_some() || raw.token_env.is_some() {
        return Err(SyncError::Config(
            "a stdio transport takes command and args, not url or tokenEnv".to_string(),
        ));
    }
    let command = raw
        .command
        .as_deref()
        .map(str::trim)
        .filter(|command| !command.is_empty())
        .ok_or_else(|| SyncError::Config("a stdio transport needs command".to_string()))?;
    Ok(TransportConfig::Stdio {
        command: command.to_string(),
        args: raw.args.clone().unwrap_or_default(),
    })
}

fn is_env_name(name: &str) -> bool {
    let mut bytes = name.bytes();
    bytes
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn parse_loopback_url(url: &str) -> Result<HttpTarget, SyncError> {
    let rest = url.strip_prefix("http://").ok_or_else(|| {
        SyncError::Config(
            "url must start with http:// (only a loopback desk-skills listener is supported)"
                .to_string(),
        )
    })?;
    let (authority, path) = match rest.find('/') {
        Some(slash) => (&rest[..slash], &rest[slash..]),
        None => (rest, DEFAULT_MCP_PATH),
    };
    let (host, port) = split_authority(authority)?;
    if !host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()) {
        return Err(SyncError::Config(format!(
            "url host \"{host}\" is not a loopback IP literal"
        )));
    }
    if path.bytes().any(|b| !(0x21..=0x7e).contains(&b)) {
        return Err(SyncError::Config(
            "url path contains characters that are not allowed".to_string(),
        ));
    }
    Ok(HttpTarget {
        host: host.to_string(),
        port,
        path: path.to_string(),
    })
}

fn split_authority(authority: &str) -> Result<(&str, u16), SyncError> {
    let invalid = || SyncError::Config(format!("url authority \"{authority}\" is invalid"));
    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => {
            let (host, tail) = bracketed.split_once(']').ok_or_else(invalid)?;
            (host, tail.strip_prefix(':'))
        }
        None => match authority.split_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };
    if host.is_empty() {
        return Err(invalid());
    }
    let port = match port {
        Some(digits) => digits.parse::<u16>().map_err(|_| invalid())?,
        None => 80,
    };
    Ok((host, port))
}

pub fn load(path: &Path) -> ConfigLoad {
    let bytes = match read_bounded(path) {
        Ok(Some(bytes)) => bytes,
        Ok(None) => return ConfigLoad::Absent,
        Err(err) => return ConfigLoad::Invalid(format!("skills-sync.json is unreadable: {err}")),
    };
    match SyncConfig::parse(&bytes) {
        Ok(config) => ConfigLoad::Loaded(config),
        Err(err) => ConfigLoad::Invalid(err.to_string()),
    }
}

fn read_bounded(path: &Path) -> std::io::Result<Option<Vec<u8>>> {
    use std::io::Read;
    let file = match fs::File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };
    let mut bytes = Vec::new();
    file.take(CONFIG_MAX_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > CONFIG_MAX_BYTES {
        return Err(std::io::Error::other("file is larger than 16 KiB"));
    }
    Ok(Some(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<SyncConfig, SyncError> {
        SyncConfig::parse(text.as_bytes())
    }

    #[test]
    fn http_and_stdio_configs_parse() {
        let http = parse(
            r#"{"transport":"http","url":"http://127.0.0.1:4390/mcp","tokenEnv":"DESK_SKILLS_TOKEN","channel":"stable"}"#,
        )
        .expect("http");
        assert!(http.enabled);
        assert_eq!(http.server_id(), "http://127.0.0.1:4390/mcp");
        let stdio = parse(
            r#"{"enabled":false,"transport":"stdio","command":"desk-skills","args":["--store","/s"],"channel":"stable"}"#,
        )
        .expect("stdio");
        assert!(!stdio.enabled);
        assert_eq!(stdio.server_id(), "stdio:desk-skills --store /s");
    }

    #[test]
    fn invalid_configs_are_refused_with_a_reason() {
        for bad in [
            r#"{"transport":"http","url":"https://127.0.0.1:1/mcp","tokenEnv":"T","channel":"stable"}"#,
            r#"{"transport":"http","url":"http://example.com:1/mcp","tokenEnv":"T","channel":"stable"}"#,
            r#"{"transport":"http","url":"http://127.0.0.1:1/mcp","channel":"stable"}"#,
            r#"{"transport":"http","url":"http://127.0.0.1:1/mcp","tokenEnv":"a b","channel":"stable"}"#,
            r#"{"transport":"http","url":"http://127.0.0.1:1/mcp","tokenEnv":"T","command":"x","channel":"stable"}"#,
            r#"{"transport":"stdio","channel":"stable"}"#,
            r#"{"transport":"stdio","command":"x","tokenEnv":"T","channel":"stable"}"#,
            r#"{"transport":"ftp","channel":"stable"}"#,
            r#"{"transport":"stdio","command":"x","channel":"Bad Channel"}"#,
            r#"{"transport":"stdio","command":"x","channel":"stable","extra":1}"#,
            "not json",
        ] {
            assert!(parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn loopback_hosts_are_ip_literals_only() {
        for ok in [
            "http://[::1]:9/mcp",
            "http://127.0.0.2:9",
            "http://127.0.0.1:9/mcp",
        ] {
            let target = parse_loopback_url(ok).expect(ok);
            assert!(target.url().starts_with("http://"));
        }
        for bad in [
            "http://localhost:9/mcp",
            "http://LOCALHOST:9/mcp",
            "http://10.0.0.1:9/mcp",
            "http://[2001:db8::1]:9/mcp",
            "http://0.0.0.0:9/mcp",
        ] {
            assert!(parse_loopback_url(bad).is_err(), "{bad}");
        }
    }
}
