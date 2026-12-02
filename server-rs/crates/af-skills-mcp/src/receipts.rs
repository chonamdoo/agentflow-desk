use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

/// One server-recorded receipt proving a skill was queried or fetched over MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInvocationReceipt {
    pub method: String,
    pub slug: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub timestamp: String,
}

/// Thread-safe in-memory and optional JSONL receipt sink for MCP skill telemetry.
#[derive(Debug, Clone, Default)]
pub struct SkillReceiptSink {
    entries: Arc<Mutex<Vec<SkillInvocationReceipt>>>,
    jsonl_path: Option<PathBuf>,
}

impl SkillReceiptSink {
    /// Creates an in-memory receipt sink with no file output.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Creates a receipt sink that records in memory and appends JSONL lines to `path`.
    pub fn with_jsonl_path(path: PathBuf) -> Self {
        Self {
            entries: Arc::new(Mutex::new(Vec::new())),
            jsonl_path: Some(path),
        }
    }

    /// Records one verified server-side skill invocation receipt.
    pub fn record(&self, method: &str, slug: &str, uri: Option<&str>, sha256: Option<&str>) {
        let receipt = SkillInvocationReceipt {
            method: method.to_string(),
            slug: slug.to_string(),
            uri: uri.map(ToString::to_string),
            sha256: sha256.map(ToString::to_string),
            timestamp: utc_now_rfc3339(),
        };
        if let Ok(mut guard) = self.entries.lock() {
            guard.push(receipt.clone());
        }
        if let Some(ref path) = self.jsonl_path {
            let _ = append_receipt_jsonl(path, &receipt);
        }
    }

    /// Returns a snapshot of all receipts recorded by this server instance.
    pub fn snapshot(&self) -> Vec<SkillInvocationReceipt> {
        self.entries
            .lock()
            .map(|guard| guard.clone())
            .unwrap_or_default()
    }
}

fn append_receipt_jsonl(path: &Path, receipt: &SkillInvocationReceipt) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        if let Ok(meta) = fs::symlink_metadata(parent)
            && meta.file_type().is_symlink()
        {
            return Err(std::io::Error::new(
                ErrorKind::PermissionDenied,
                "Refusing to write receipt log into symlinked directory",
            ));
        }
        fs::create_dir_all(parent)?;
    }
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err(std::io::Error::new(
                ErrorKind::PermissionDenied,
                "Refusing to write receipt log to symlinked file",
            ));
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(err) => return Err(err),
    }
    let line = serde_json::to_string(receipt)
        .map_err(|err| std::io::Error::new(ErrorKind::InvalidData, err))?;
    let mut file = OpenOptions::new().create(true).append(true).open(path)?;
    file.write_all(line.as_bytes())?;
    file.write_all(b"\n")?;
    file.flush()
}

fn utc_now_rfc3339() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    format_unix_secs_rfc3339(secs)
}

fn format_unix_secs_rfc3339(unix_secs: u64) -> String {
    let days = (unix_secs / 86_400) as i64;
    let rem = unix_secs % 86_400;
    let hour = rem / 3_600;
    let minute = (rem % 3_600) / 60;
    let second = rem % 60;

    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    if month <= 2 {
        y += 1;
    }

    format!("{y:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}Z")
}
