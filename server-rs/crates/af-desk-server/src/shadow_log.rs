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

const MAX_QUERY_REDACT_DEPTH: usize = 8;

fn token_matches_sensitive(token: &str) -> bool {
    let lower = token.to_ascii_lowercase();
    !lower.is_empty()
        && SENSITIVE_QUERY_TOKENS
            .iter()
            .any(|needle| lower == *needle || lower.contains(needle))
}

fn is_sensitive_query_param(decoded_key: &str) -> bool {
    let trimmed = decoded_key.trim();
    if trimmed.is_empty() {
        return false;
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.' {
            let start = i;
            while i < bytes.len() {
                let nb = bytes[i];
                if nb.is_ascii_alphanumeric() || nb == b'_' || nb == b'-' || nb == b'.' {
                    i += 1;
                } else {
                    break;
                }
            }
            if token_matches_sensitive(&trimmed[start..i]) {
                return true;
            }
        } else {
            i += 1;
        }
    }
    false
}

fn contains_assignment_hint(input: &str) -> bool {
    input.contains('=')
        || input.contains("%3d")
        || input.contains("%3D")
        || input.contains("%25")
}

fn next_subpair_delim(input: &str) -> Option<usize> {
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b';' || bytes[i] == b',' || bytes[i] == b'&' {
            let rest = &input[i + 1..];
            let next_seg = match rest.find([';', ',', '&']) {
                Some(end) => &rest[..end],
                None => rest,
            };
            if contains_assignment_hint(next_seg) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn redact_delimited_subpairs(input: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return "[REDACTED]".to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    loop {
        let (seg, sep) = match next_subpair_delim(rest) {
            Some(pos) => (&rest[..pos], Some(&rest[pos..pos + 1])),
            None => (rest, None),
        };
        if let Some((raw_k, raw_v)) = seg.split_once('=') {
            let decoded_k = crate::auth::percent_decode_strict(raw_k);
            if is_sensitive_query_param(&decoded_k) {
                out.push_str(raw_k);
                out.push_str("=[REDACTED]");
            } else {
                out.push_str(raw_k);
                out.push('=');
                out.push_str(&redact_non_sensitive_value(raw_v, depth + 1));
            }
        } else if contains_assignment_hint(seg) {
            let decoded_seg = crate::auth::percent_decode_strict(seg);
            if decoded_seg != seg {
                let redacted = redact_non_sensitive_value(&decoded_seg, depth + 1);
                if redacted != decoded_seg {
                    out.push_str("[REDACTED]");
                } else {
                    out.push_str(seg);
                }
            } else {
                out.push_str(seg);
            }
        } else {
            out.push_str(seg);
        }
        match sep {
            Some(ch) => {
                out.push_str(ch);
                rest = &rest[seg.len() + 1..];
            }
            None => break,
        }
    }
    out
}

fn redact_non_sensitive_value(raw_v: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return "[REDACTED]".to_string();
    }
    if let Some((prefix, nested_q)) = raw_v.split_once('?') {
        let redacted_prefix = redact_delimited_subpairs(prefix, depth + 1);
        let redacted_nested = redact_query_string_with_depth(nested_q, depth + 1);
        return format!("{redacted_prefix}?{redacted_nested}");
    }
    if raw_v.contains('=') {
        return redact_delimited_subpairs(raw_v, depth + 1);
    }
    if contains_assignment_hint(raw_v) {
        let decoded_v = crate::auth::percent_decode_strict(raw_v);
        if decoded_v != raw_v {
            let redacted = redact_non_sensitive_value(&decoded_v, depth + 1);
            if redacted != decoded_v {
                return "[REDACTED]".to_string();
            }
        }
    }
    raw_v.to_string()
}

fn redact_query_string_with_depth(query: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return "[REDACTED]".to_string();
    }
    let redacted_pairs: Vec<String> = query
        .split('&')
        .map(|pair| {
            let Some((raw_k, raw_v)) = pair.split_once('=') else {
                if contains_assignment_hint(pair) {
                    let decoded_pair = crate::auth::percent_decode_strict(pair);
                    if decoded_pair != pair {
                        let redacted = redact_query_string_with_depth(&decoded_pair, depth + 1);
                        if redacted != decoded_pair {
                            return "[REDACTED]".to_string();
                        }
                    }
                }
                return pair.to_string();
            };
            let decoded_key = crate::auth::percent_decode_strict(raw_k);
            if is_sensitive_query_param(&decoded_key) {
                format!("{raw_k}=[REDACTED]")
            } else {
                let redacted_v = redact_non_sensitive_value(raw_v, depth + 1);
                format!("{raw_k}={redacted_v}")
            }
        })
        .collect();
    redacted_pairs.join("&")
}

pub fn redact_uri_path(uri: &http::Uri) -> String {
    let path = uri.path();
    let Some(query) = uri.query() else {
        return path.to_string();
    };
    format!("{path}?{}", redact_query_string_with_depth(query, 0))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}
