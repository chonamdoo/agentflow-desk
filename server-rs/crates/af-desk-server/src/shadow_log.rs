use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use http::HeaderMap;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tokio::fs::OpenOptions;
use tokio::io::AsyncWriteExt;
use tokio::sync::Mutex;

const REDACTED_HEADERS: &[&str] = &[
    "authorization",
    "cookie",
    "set-cookie",
    "x-api-key",
    "proxy-authorization",
    "x-channel-token",
    "x-telegram-bot-api-secret-token",
    "x-hub-signature-256",
    "x-slack-signature",
    "x-signature-ed25519",
    "x-webhook-signature",
];

const SENSITIVE_QUERY_TOKENS: &[&str] = &[
    "token",
    "secret",
    "password",
    "ticket",
    "key",
    "authorization",
    "code",
];

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct ShadowLogRecord {
    id: String,
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body_sha256: String,
    body_bytes: usize,
}

pub struct ShadowLogger {
    file: Mutex<tokio::fs::File>,
    seq: AtomicU64,
}

impl ShadowLogger {
    pub async fn open(path: &Path) -> std::io::Result<Self> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            tokio::fs::create_dir_all(parent).await?;
        }
        if let Ok(meta) = tokio::fs::symlink_metadata(path).await
            && meta.file_type().is_symlink()
        {
            return Err(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "refusing to open symlinked shadow log path",
            ));
        }
        let mut options = OpenOptions::new();
        options.create(true).append(true);
        #[cfg(unix)]
        {
            options.mode(0o600);
            options.custom_flags(libc::O_NOFOLLOW);
        }
        let file = options.open(path).await?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let perms = std::fs::Permissions::from_mode(0o600);
            file.set_permissions(perms).await?;
        }
        Ok(Self {
            file: Mutex::new(file),
            seq: AtomicU64::new(1),
        })
    }

    pub async fn log_request(&self, method: &str, uri: &http::Uri, headers: &HeaderMap, body: &[u8]) {
        let id_num = self.seq.fetch_add(1, Ordering::Relaxed);
        let record = ShadowLogRecord {
            id: format!("req-{id_num:06}"),
            method: method.to_string(),
            path: redact_uri_path(uri),
            headers: redact_headers(headers),
            body_sha256: sha256_hex(body),
            body_bytes: body.len(),
        };
        let Ok(mut line) = serde_json::to_string(&record) else {
            return;
        };
        line.push('\n');
        let mut guard = self.file.lock().await;
        let _ = guard.write_all(line.as_bytes()).await;
        let _ = guard.flush().await;
    }
}

pub fn redact_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        let val = if REDACTED_HEADERS.contains(&lower.as_str()) {
            "[REDACTED]".to_string()
        } else {
            value.to_str().unwrap_or("").to_string()
        };
        map.entry(lower)
            .and_modify(|existing: &mut String| {
                if existing != "[REDACTED]" {
                    existing.push_str(", ");
                    existing.push_str(&val);
                }
            })
            .or_insert(val);
    }
    map
}

fn is_sensitive_query_param(decoded_key: &str) -> bool {
    let lower = decoded_key.to_ascii_lowercase();
    SENSITIVE_QUERY_TOKENS
        .iter()
        .any(|needle| lower == *needle || lower.contains(needle))
}

pub fn redact_uri_path(uri: &http::Uri) -> String {
    let path = uri.path();
    let Some(query) = uri.query() else {
        return path.to_string();
    };
    let redacted_pairs: Vec<String> = query
        .split('&')
        .map(|pair| {
            let (raw_key, has_eq) = match pair.split_once('=') {
                Some((k, _)) => (k, true),
                None => (pair, false),
            };
            let decoded_key = crate::auth::percent_decode(raw_key);
            if is_sensitive_query_param(&decoded_key) {
                if has_eq {
                    format!("{raw_key}=[REDACTED]")
                } else {
                    raw_key.to_string()
                }
            } else {
                pair.to_string()
            }
        })
        .collect();
    format!("{path}?{}", redacted_pairs.join("&"))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
