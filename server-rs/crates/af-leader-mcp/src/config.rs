use std::env;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};

use crate::redact::redact_text;

pub const DEFAULT_CMD_TIMEOUT_SECS: u64 = 30;
pub const DEFAULT_MERGE_TIMEOUT_SECS: u64 = 60;
pub const DEFAULT_MAX_OUTPUT_BYTES: usize = 64 * 1024;
pub const MAX_HANDOVER_WRITE_BYTES: usize = 1024 * 1024;
pub const WORKER_DEFAULT_READ_LINES: usize = 120;
pub const WORKER_MAX_READ_LINES: usize = 500;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BridgeError {
    pub code: &'static str,
    pub message: String,
}

impl BridgeError {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: redact_text(&message.into()),
        }
    }

    pub fn err<T>(code: &'static str, message: impl Into<String>) -> Result<T, Self> {
        Err(Self::new(code, message))
    }

    pub fn to_json_value(&self) -> Value {
        json!({ "error": { "code": self.code, "message": self.message } })
    }
}

impl fmt::Display for BridgeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for BridgeError {}

pub fn err<T>(code: &'static str, message: impl Into<String>) -> Result<T, BridgeError> {
    Err(BridgeError::new(code, message))
}

pub fn map_err<T, E: fmt::Display>(r: Result<T, E>, code: &'static str) -> Result<T, BridgeError> {
    r.map_err(|e| BridgeError::new(code, format!("{e}")))
}

#[derive(Debug, Clone)]
pub struct LeaderBridgeConfig {
    pub git_bin: String,
    pub herdr_bin: String,
    pub gh_bin: String,
    pub tmp_root: PathBuf,
    pub handover_root: PathBuf,
    pub cmd_timeout: Duration,
    pub merge_timeout: Duration,
    pub max_output_bytes: usize,
}

impl LeaderBridgeConfig {
    pub fn from_env() -> Self {
        let env_or = |k: &str, d: &str| {
            env::var(k)
                .ok()
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| d.into())
        };
        Self {
            git_bin: env_or("AF_LEADER_GIT_BIN", "git"),
            herdr_bin: env_or("AF_LEADER_HERDR_BIN", "herdr"),
            gh_bin: env_or("AF_LEADER_GH_BIN", "gh"),
            tmp_root: PathBuf::from("/tmp"),
            handover_root: PathBuf::from("/tmp/af-handover"),
            cmd_timeout: Duration::from_secs(DEFAULT_CMD_TIMEOUT_SECS),
            merge_timeout: Duration::from_secs(DEFAULT_MERGE_TIMEOUT_SECS),
            max_output_bytes: DEFAULT_MAX_OUTPUT_BYTES,
        }
    }
}
