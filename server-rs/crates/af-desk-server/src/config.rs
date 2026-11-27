use std::path::PathBuf;
use std::str::FromStr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use thiserror::Error;

pub const DEFAULT_HOST: &str = "127.0.0.1";
pub const DEFAULT_VERSION: &str = "0.7.10";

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
        let mut version = DEFAULT_VERSION.to_string();
        let mut host_mode = HostMode::Normal;
        let mut headless_host = false;
        let mut instance_id: Option<String> = None;
        let mut legacy_upstream: Option<String> = None;
        let mut shadow_log: Option<PathBuf> = None;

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
                "--version" => version = next_value(&mut iter, &arg)?,
                "--host-mode" => {
                    let raw = next_value(&mut iter, &arg)?;
                    host_mode = HostMode::from_str(&raw)?;
                }
                "--headless-host" => headless_host = true,
                "--instance-id" => instance_id = Some(next_value(&mut iter, &arg)?),
                "--legacy-upstream" => legacy_upstream = Some(next_value(&mut iter, &arg)?),
                "--shadow-log" => shadow_log = Some(PathBuf::from(next_value(&mut iter, &arg)?)),
                other => return Err(ConfigError::UnknownArgument(other.to_string())),
            }
        }

        let port = port.ok_or(ConfigError::MissingRequired("--port"))?;
        let token = token.ok_or(ConfigError::MissingRequired("--token"))?;
        if token.is_empty() {
            return Err(ConfigError::EmptyToken);
        }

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
        })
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
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = INSTANCE_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = u64::from(std::process::id());
    format!("{:016x}{:08x}{:08x}", nanos as u64, pid, seq)
}
