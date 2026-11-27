use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use thiserror::Error;

pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_VERSION: &str = "0.7.10";
pub const TOKEN_ENV_VAR: &str = "AFDESK_TOKEN";

static INSTANCE_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum HostMode {
    Normal,
    BootHold,
    Quarantine,
    Adopting,
}

impl HostMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::BootHold => "boot-hold",
            Self::Quarantine => "quarantine",
            Self::Adopting => "adopting",
        }
    }
}

impl FromStr for HostMode {
    type Err = ConfigError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        match raw {
            "normal" => Ok(Self::Normal),
            "boot-hold" => Ok(Self::BootHold),
            "quarantine" => Ok(Self::Quarantine),
            "adopting" => Ok(Self::Adopting),
            other => Err(ConfigError::InvalidHostMode(other.to_string())),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub token: String,
    pub version: String,
    pub host_mode: HostMode,
    pub headless_host: bool,
    pub instance_id: String,
    pub legacy_upstream: Option<String>,
    pub shadow_log: Option<PathBuf>,
    pub allowed_origins: Vec<String>,
    pub resume_cmd: Option<String>,
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("missing required argument: {0}")]
    MissingRequired(&'static str),
    #[error("missing value for flag: {0}")]
    MissingValue(String),
    #[error("unknown argument: {0}")]
    UnknownArgument(String),
    #[error("invalid port: {0}")]
    InvalidPort(String),
    #[error("invalid host mode '{0}': expected normal|boot-hold|quarantine|adopting")]
    InvalidHostMode(String),
    #[error("refusing to start in host mode '{0}'")]
    RefusedHostMode(String),
    #[error("boot-hold mode requires --headless-host")]
    BootHoldRequiresHeadless,
    #[error("failed to read token file '{path}': {source}")]
    TokenFileRead {
        path: String,
        source: std::io::Error,
    },
    #[error("failed to read host mode file '{path}': {source}")]
    ModeFileRead {
        path: String,
        source: std::io::Error,
    },
    #[error("token must not be empty")]
    EmptyToken,
}

impl Config {
    pub fn from_args<I>(args: I) -> Result<Self, ConfigError>
    where
        I: IntoIterator<Item = String>,
    {
        let mut iter = args.into_iter();
        let _program = iter.next();

        let mut host = DEFAULT_HOST.to_string();
        let mut port: Option<u16> = None;
        let mut token: Option<String> = None;
        let mut token_file: Option<PathBuf> = None;
        let mut version = DEFAULT_VERSION.to_string();
        let mut explicit_host_mode: Option<HostMode> = None;
        let mut host_mode_file: Option<PathBuf> = None;
        let mut headless_host = false;
        let mut instance_id: Option<String> = None;
        let mut legacy_upstream: Option<String> = None;
        let mut shadow_log: Option<PathBuf> = None;
        let mut allowed_origins = Vec::new();
        let mut resume_cmd: Option<String> = None;

        while let Some(arg) = iter.next() {
            match arg.as_str() {
                "--host" => host = next_value(&mut iter, &arg)?,
                "--port" => {
                    let raw = next_value(&mut iter, &arg)?;
                    let parsed = raw
                        .parse::<u16>()
                        .map_err(|_| ConfigError::InvalidPort(raw))?;
                    port = Some(parsed);
                }
                "--token" => token = Some(next_value(&mut iter, &arg)?),
                "--token-file" => token_file = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--version" => version = next_value(&mut iter, &arg)?,
                "--host-mode" => {
                    let raw = next_value(&mut iter, &arg)?;
                    explicit_host_mode = Some(HostMode::from_str(&raw)?);
                }
                "--host-mode-file" => {
                    host_mode_file = Some(PathBuf::from(next_value(&mut iter, &arg)?));
                }
                "--headless-host" => headless_host = true,
                "--instance-id" => instance_id = Some(next_value(&mut iter, &arg)?),
                "--legacy-upstream" => legacy_upstream = Some(next_value(&mut iter, &arg)?),
                "--shadow-log" => shadow_log = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                "--allowed-origin" => allowed_origins.push(next_value(&mut iter, &arg)?),
                "--resume-cmd" => resume_cmd = Some(next_value(&mut iter, &arg)?),
                other => return Err(ConfigError::UnknownArgument(other.to_string())),
            }
        }

        let port = port.ok_or(ConfigError::MissingRequired("--port"))?;
        let token = resolve_token(token, token_file.as_deref())?;
        let host_mode = resolve_startup_host_mode(
            headless_host,
            explicit_host_mode,
            host_mode_file.as_deref(),
        )?;

        Ok(Self {
            host,
            port,
            token,
            version,
            host_mode,
            headless_host,
            instance_id: instance_id.unwrap_or_else(generate_instance_id),
            legacy_upstream,
            shadow_log,
            allowed_origins,
            resume_cmd,
        })
    }
}

fn resolve_token(
    cli_token: Option<String>,
    token_file: Option<&Path>,
) -> Result<String, ConfigError> {
    let raw = if let Some(tok) = cli_token {
        tok
    } else if let Some(path) = token_file {
        let contents = fs::read_to_string(path).map_err(|source| ConfigError::TokenFileRead {
            path: path.display().to_string(),
            source,
        })?;
        contents.trim().to_string()
    } else if let Ok(env_tok) = std::env::var(TOKEN_ENV_VAR) {
        env_tok.trim().to_string()
    } else {
        return Err(ConfigError::MissingRequired("--token or --token-file"));
    };

    if raw.is_empty() {
        return Err(ConfigError::EmptyToken);
    }
    Ok(raw)
}

pub fn resolve_startup_host_mode(
    headless_host: bool,
    explicit_mode: Option<HostMode>,
    mode_file: Option<&Path>,
) -> Result<HostMode, ConfigError> {
    let resolved = match (explicit_mode, mode_file, headless_host) {
        (Some(mode), _, _) => mode,
        (None, Some(path), true) => {
            let contents = fs::read_to_string(path).map_err(|source| ConfigError::ModeFileRead {
                path: path.display().to_string(),
                source,
            })?;
            HostMode::from_str(contents.trim())?
        }
        (None, _, _) => HostMode::Normal,
    };

    match resolved {
        HostMode::Normal => Ok(HostMode::Normal),
        HostMode::BootHold => {
            if !headless_host {
                return Err(ConfigError::BootHoldRequiresHeadless);
            }
            Ok(HostMode::BootHold)
        }
        HostMode::Quarantine | HostMode::Adopting => {
            Err(ConfigError::RefusedHostMode(resolved.as_str().to_string()))
        }
    }
}

fn next_value<I>(iter: &mut I, flag: &str) -> Result<String, ConfigError>
where
    I: Iterator<Item = String>,
{
    iter.next()
        .ok_or_else(|| ConfigError::MissingValue(flag.to_string()))
}

pub fn generate_instance_id() -> String {
    let mut bytes = [0u8; 16];
    if let Ok(mut file) = fs::File::open("/dev/urandom")
        && file.read_exact(&mut bytes).is_ok()
    {
        return encode_hex(&bytes);
    }
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = INSTANCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("{:016x}{:08x}{:08x}", nanos as u64, pid, seq)
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &byte in bytes {
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    out
}
