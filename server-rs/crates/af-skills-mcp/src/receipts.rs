use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_skill_bundle::fs_no_follow::append_line_no_follow;
use serde::{Deserialize, Serialize};

/// Receipt kind marking an actual skill body fetch (`skills_get`, `skills/get`, `resources/read`).
pub const RECEIPT_KIND_LOAD: &str = "load";
/// Receipt kind marking read-only search/discovery telemetry (`search_skills`), never treated as a loaded skill body.
pub const RECEIPT_KIND_DISCOVERY: &str = "discovery";
/// Maximum number of in-memory receipts retained per server instance.
pub const MAX_IN_MEMORY_RECEIPTS: usize = 1024;

/// One server-recorded receipt proving a skill was discovered or fetched over MCP.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillInvocationReceipt {
    #[serde(default)]
    pub kind: String,
    pub method: String,
    pub slug: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub uri: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
    pub timestamp: String,
}

impl SkillInvocationReceipt {
    /// Returns the effective receipt kind, treating legacy records without `kind` as `"discovery"` when `method` is `search_skills` and `"load"` otherwise.
    pub fn effective_kind(&self) -> &str {
        if !self.kind.is_empty() {
            self.kind.as_str()
        } else if self.method == "search_skills" || self.method.ends_with(":search_skills") {
            RECEIPT_KIND_DISCOVERY
        } else {
            RECEIPT_KIND_LOAD
        }
    }
}

/// Thread-safe bounded in-memory and optional symlink-safe JSONL receipt sink for MCP skill telemetry.
#[derive(Debug, Clone, Default)]
pub struct SkillReceiptSink {
    entries: Arc<Mutex<VecDeque<SkillInvocationReceipt>>>,
    last_error: Arc<Mutex<Option<String>>>,
    jsonl_path: Option<PathBuf>,
}

impl SkillReceiptSink {
    /// Creates a bounded in-memory receipt sink with no file output.
    pub fn in_memory() -> Self {
        Self::default()
    }

    /// Creates a receipt sink that records in memory and appends JSONL lines to `path` using `O_NOFOLLOW` and ancestor symlink verification.
    pub fn with_jsonl_path(path: PathBuf) -> Self {
        Self {
            entries: Arc::new(Mutex::new(VecDeque::new())),
            last_error: Arc::new(Mutex::new(None)),
            jsonl_path: Some(path),
        }
    }

    /// Records one verified server-side skill invocation receipt and returns any JSONL persistence error.
    pub fn try_record(
        &self,
        kind: &str,
        method: &str,
        slug: &str,
        uri: Option<&str>,
        sha256: Option<&str>,
    ) -> Result<(), String> {
        let receipt = SkillInvocationReceipt {
            kind: kind.to_string(),
            method: method.to_string(),
            slug: slug.to_string(),
            uri: uri.map(ToString::to_string),
            sha256: sha256.map(ToString::to_string),
            timestamp: utc_now_rfc3339(),
        };
        {
            let mut guard = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            if guard.len() >= MAX_IN_MEMORY_RECEIPTS {
                guard.pop_front();
            }
            guard.push_back(receipt.clone());
        }
        if let Some(ref path) = self.jsonl_path {
            let encoded = serde_json::to_string(&receipt).map_err(|err| err.to_string())?;
            if let Err(err) = append_line_no_follow(path, encoded.as_bytes()) {
                let message = err.to_string();
                let mut err_guard = self.last_error.lock().unwrap_or_else(|e| e.into_inner());
                *err_guard = Some(message.clone());
                return Err(message);
            }
        }
        Ok(())
    }

    /// Records one receipt, logging any JSONL write failure to stderr and preserving it in `last_write_error()`.
    pub fn record(
        &self,
        kind: &str,
        method: &str,
        slug: &str,
        uri: Option<&str>,
        sha256: Option<&str>,
    ) {
        if let Err(err) = self.try_record(kind, method, slug, uri, sha256) {
            eprintln!("desk-skills receipt log write failed: {err}");
        }
    }

    /// Returns the most recent JSONL write error if any occurred.
    pub fn last_write_error(&self) -> Option<String> {
        self.last_error
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Returns a snapshot of all receipts retained by this server instance.
    pub fn snapshot(&self) -> Vec<SkillInvocationReceipt> {
        self.entries
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .cloned()
            .collect()
    }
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
