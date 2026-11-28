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

    pub async fn log_request(
        &self,
        method: &str,
        uri: &http::Uri,
        headers: &HeaderMap,
        body: &[u8],
    ) {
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

fn contains_bearer_scheme(s: &str) -> bool {
    let bytes = s.as_bytes();
    for idx in 0..bytes.len() {
        if bytes.len() - idx > 6
            && bytes[idx..idx + 6].eq_ignore_ascii_case(b"bearer")
            && bytes[idx + 6].is_ascii_whitespace()
        {
            return true;
        }
    }
    false
}

fn contains_bearer_or_cookie_token_with_fallback(raw: &str, fail_closed_on_depth: bool) -> bool {
    let mut cur = std::borrow::Cow::Borrowed(raw);
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        let lower = cur.to_ascii_lowercase();
        let plus_space = cur.replace('+', " ");
        if contains_bearer_scheme(&cur)
            || contains_bearer_scheme(&plus_space)
            || lower.contains("codeden_token_")
        {
            return true;
        }
        if !cur.contains('%') {
            return false;
        }
        let decoded = crate::auth::percent_decode_strict(&cur);
        if decoded == cur {
            return false;
        }
        cur = std::borrow::Cow::Owned(decoded);
    }
    fail_closed_on_depth
}

fn contains_bearer_or_cookie_token(raw: &str) -> bool {
    contains_bearer_or_cookie_token_with_fallback(raw, true)
}

fn redact_url_query_or_frag(segment: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH || contains_bearer_or_cookie_token(segment) {
        return "[REDACTED]".to_string();
    }
    if let Some((before_q, after_q)) = segment.split_once('?')
        && !before_q.contains('=')
        && !has_encoded_assignment_fail_closed(before_q)
    {
        return format!(
            "{}?{}",
            redact_path_portion_fail_closed(before_q, depth + 1),
            redact_query_string_with_depth(after_q, depth + 1)
        );
    }
    if !segment.contains('=') && !has_encoded_assignment_fail_closed(segment) {
        return redact_path_portion_fail_closed(segment, depth + 1);
    }
    redact_query_string_with_depth(segment, depth + 1)
}

fn redact_path_portion_fail_closed(raw: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return "[REDACTED]".to_string();
    }
    if raw.contains('#') {
        return redact_url_value_with_depth(raw, depth + 1);
    }
    let mut cur = redact_url_path_portion(raw);
    let mut any_changed = cur != raw;
    if !cur.contains('%') {
        return cur;
    }
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        if !cur.contains('%') {
            return if any_changed { cur } else { raw.to_string() };
        }
        let decoded = crate::auth::percent_decode_strict(&cur);
        if decoded == cur {
            return if any_changed { cur } else { raw.to_string() };
        }
        if contains_bearer_or_cookie_token(&decoded) {
            return "[REDACTED]".to_string();
        }
        let next = if decoded.contains('#') || decoded.contains('?') {
            redact_url_value_with_depth(&decoded, depth + 1)
        } else {
            redact_url_path_portion(&decoded)
        };
        if next != decoded {
            any_changed = true;
            cur = next;
        } else {
            cur = decoded;
        }
    }
    if cur.contains('%') && crate::auth::percent_decode_strict(&cur) != cur {
        "[REDACTED]".to_string()
    } else if any_changed {
        cur
    } else {
        raw.to_string()
    }
}

fn strip_whatwg_url_ascii_tabs_newlines(raw: &str) -> std::borrow::Cow<'_, str> {
    if raw.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n')) {
        std::borrow::Cow::Owned(
            raw.chars()
                .filter(|&c| !matches!(c, '\t' | '\r' | '\n'))
                .collect(),
        )
    } else {
        std::borrow::Cow::Borrowed(raw)
    }
}

fn redact_authority_and_path(scheme_prefix: &str, after_scheme: &str, orig: &str) -> String {
    let leading_slashes_len = after_scheme
        .bytes()
        .take_while(|&b| b == b'/' || b == b'\\')
        .count();
    let (extra_slashes, effective_rest) = if leading_slashes_len > 0 {
        let trimmed = &after_scheme[leading_slashes_len..];
        let trimmed_auth = trimmed
            .find(['/', '\\'])
            .map_or(trimmed, |idx| &trimmed[..idx]);
        if trimmed_auth.contains('@') {
            (&after_scheme[..leading_slashes_len], trimmed)
        } else {
            ("", after_scheme)
        }
    } else {
        ("", after_scheme)
    };
    let (authority, path_opt) = match effective_rest.find(['/', '\\']) {
        Some(slash_idx) => (
            &effective_rest[..slash_idx],
            Some(&effective_rest[slash_idx..]),
        ),
        None => (effective_rest, None),
    };
    let (redacted_auth, auth_changed) = match authority.rsplit_once('@') {
        Some((userinfo, host_part)) if !userinfo.is_empty() && userinfo != "[REDACTED]" => {
            (format!("[REDACTED]@{host_part}"), true)
        }
        _ => (authority.to_string(), false),
    };
    let (redacted_path, path_changed) = match path_opt {
        Some(path_part) => {
            let r = redact_path_segments(path_part);
            let changed = r != path_part;
            (r, changed)
        }
        None => (String::new(), false),
    };
    if auth_changed || path_changed {
        format!("{scheme_prefix}{extra_slashes}{redacted_auth}{redacted_path}")
    } else {
        orig.to_string()
    }
}

const SPECIAL_SCHEMES: &[&str] = &["http", "https", "ws", "wss", "ftp", "file"];

fn redact_url_path_portion(base: &str) -> String {
    let cleaned = strip_whatwg_url_ascii_tabs_newlines(base);
    let target = cleaned.as_ref();
    if let Some(after) = target
        .strip_prefix("//")
        .or_else(|| target.strip_prefix("\\\\"))
        .or_else(|| target.strip_prefix("/\\"))
        .or_else(|| target.strip_prefix("\\/"))
    {
        return redact_authority_and_path(&target[..2], after, base);
    }
    if !target.starts_with(['/', '\\'])
        && let Some(colon_idx) = target.find(':')
        && !target[..colon_idx].contains(['/', '\\', '?', '#'])
    {
        let scheme = &target[..colon_idx];
        let rest_after_colon = &target[colon_idx + 1..];
        if rest_after_colon.starts_with("//")
            || rest_after_colon.starts_with("\\\\")
            || rest_after_colon.starts_with("/\\")
            || rest_after_colon.starts_with("\\/")
        {
            return redact_authority_and_path(
                &target[..colon_idx + 3],
                &rest_after_colon[2..],
                base,
            );
        }
        if SPECIAL_SCHEMES
            .iter()
            .any(|special| special.eq_ignore_ascii_case(scheme))
        {
            return redact_authority_and_path(&target[..colon_idx + 1], rest_after_colon, base);
        }
    }
    let redacted = redact_path_segments(target);
    if redacted != target {
        redacted
    } else {
        base.to_string()
    }
}

fn redact_url_value_with_depth(raw: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH || contains_bearer_or_cookie_token(raw) {
        return "[REDACTED]".to_string();
    }
    let (before_hash, opt_frag) = match raw.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (raw, None),
    };
    let redacted_head = if let Some((base, q)) = before_hash.split_once('?') {
        format!(
            "{}?{}",
            redact_path_portion_fail_closed(base, depth + 1),
            redact_query_string_with_depth(q, depth + 1)
        )
    } else {
        redact_path_portion_fail_closed(before_hash, depth + 1)
    };
    match opt_frag {
        Some(frag) => format!(
            "{redacted_head}#{}",
            redact_url_query_or_frag(frag, depth + 1)
        ),
        None => redacted_head,
    }
}

pub fn redact_url_value(raw: &str) -> String {
    redact_url_value_with_depth(raw, 0)
}

fn is_inline_url_boundary(ch: char) -> bool {
    matches!(ch, ' ' | '<' | '>' | '"' | ',')
}

fn redact_non_url_header_value(raw: &str) -> String {
    if contains_bearer_or_cookie_token(raw) {
        return "[REDACTED]".to_string();
    }
    let mut out = String::with_capacity(raw.len());
    let mut idx = 0usize;
    while idx < raw.len() {
        let rest = &raw[idx..];
        if let Some(ch) = rest.chars().next()
            && is_inline_url_boundary(ch)
        {
            out.push(ch);
            idx += ch.len_utf8();
            continue;
        }
        let end_rel = rest.find(is_inline_url_boundary).unwrap_or(rest.len());
        let tok = &rest[..end_rel];
        out.push_str(&redact_url_value(tok));
        idx += end_rel;
    }
    out
}

pub fn redact_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        let val = if REDACTED_HEADERS.contains(&lower.as_str()) {
            "[REDACTED]".to_string()
        } else {
            let raw = value.to_str().unwrap_or("");
            if matches!(lower.as_str(), "referer" | "location") {
                redact_url_value(raw)
            } else {
                redact_non_url_header_value(raw)
            }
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

fn has_encoded_assignment_with_limit(input: &str, fail_closed: bool) -> bool {
    if input.contains('=') {
        return true;
    }
    let mut cur = std::borrow::Cow::Borrowed(input);
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        if !cur.contains('%') {
            return false;
        }
        let decoded = crate::auth::percent_decode_strict(&cur);
        if decoded.contains('=') {
            return true;
        }
        if decoded == cur {
            return false;
        }
        cur = std::borrow::Cow::Owned(decoded);
    }
    fail_closed
}

fn segment_has_explicit_assignment(input: &str) -> bool {
    has_encoded_assignment_with_limit(input, false)
}

fn has_encoded_assignment_fail_closed(input: &str) -> bool {
    has_encoded_assignment_with_limit(input, true)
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
            if segment_has_explicit_assignment(next_seg) {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn redact_kv_pair(raw_k: &str, raw_v: &str, depth: usize) -> String {
    if raw_k.contains('%') && has_encoded_assignment_fail_closed(raw_k) {
        let out_k = redact_subsegment(raw_k, depth + 1);
        return format!("{out_k}=[REDACTED]");
    }
    let decoded_key = crate::auth::percent_decode_strict(raw_k);
    let out_v = if is_sensitive_query_param(&decoded_key) {
        "[REDACTED]".to_string()
    } else {
        redact_subsegment(raw_v, depth + 1)
    };
    let out_k = if contains_bearer_or_cookie_token(raw_k) {
        "[REDACTED]".to_string()
    } else if let Some((kb, ka)) = raw_k.split_once('?') {
        format!(
            "{}?{}",
            redact_path_portion_fail_closed(kb, depth + 1),
            redact_query_string_with_depth(ka, depth + 1)
        )
    } else {
        redact_path_portion_fail_closed(raw_k, depth + 1)
    };
    format!("{out_k}={out_v}")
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
            out.push_str(&redact_kv_pair(raw_k, raw_v, depth));
        } else if contains_bearer_or_cookie_token(seg) {
            out.push_str("[REDACTED]");
        } else if has_encoded_assignment_fail_closed(seg) {
            let decoded_seg = crate::auth::percent_decode_strict(seg);
            if decoded_seg != seg {
                let redacted = redact_subsegment(&decoded_seg, depth + 1);
                if redacted != decoded_seg {
                    out.push_str("[REDACTED]");
                } else {
                    out.push_str(seg);
                }
            } else {
                out.push_str(seg);
            }
        } else {
            out.push_str(&redact_path_portion_fail_closed(seg, depth + 1));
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

fn redact_subsegment(raw_v: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return "[REDACTED]".to_string();
    }
    if contains_bearer_or_cookie_token_with_fallback(raw_v, !raw_v.contains(['?', '='])) {
        return "[REDACTED]".to_string();
    }
    if let Some((prefix, nested_q)) = raw_v.split_once('?') {
        let redacted_prefix =
            if !prefix.contains('=') && !has_encoded_assignment_fail_closed(prefix) {
                redact_path_portion_fail_closed(prefix, depth + 1)
            } else {
                redact_delimited_subpairs(prefix, depth + 1)
            };
        let redacted_nested = redact_query_string_with_depth(nested_q, depth + 1);
        return format!("{redacted_prefix}?{redacted_nested}");
    }
    if raw_v.contains('=') {
        return redact_delimited_subpairs(raw_v, depth + 1);
    }
    if has_encoded_assignment_fail_closed(raw_v) {
        let decoded_v = crate::auth::percent_decode_strict(raw_v);
        if decoded_v != raw_v {
            let redacted = redact_subsegment(&decoded_v, depth + 1);
            if redacted != decoded_v {
                return "[REDACTED]".to_string();
            }
        }
    }
    redact_path_portion_fail_closed(raw_v, depth + 1)
}

fn redact_query_string_with_depth(query: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return "[REDACTED]".to_string();
    }
    let redacted_pairs: Vec<String> = query
        .split('&')
        .map(|pair| {
            let Some((raw_k, raw_v)) = pair.split_once('=') else {
                if contains_bearer_or_cookie_token(pair) {
                    return "[REDACTED]".to_string();
                }
                if has_encoded_assignment_fail_closed(pair) {
                    let decoded_pair = crate::auth::percent_decode_strict(pair);
                    if decoded_pair != pair {
                        let redacted = redact_url_query_or_frag(&decoded_pair, depth + 1);
                        if redacted != decoded_pair {
                            return "[REDACTED]".to_string();
                        }
                    }
                    return pair.to_string();
                }
                if pair.contains('?') {
                    return redact_subsegment(pair, depth + 1);
                }
                return redact_path_portion_fail_closed(pair, depth + 1);
            };
            redact_kv_pair(raw_k, raw_v, depth)
        })
        .collect();
    redacted_pairs.join("&")
}

fn is_redacted_sha_marker(seg: &str) -> bool {
    seg.len() == 30
        && seg.starts_with("[REDACTED sha256:")
        && seg.ends_with(']')
        && seg[17..29].bytes().all(|b| b.is_ascii_hexdigit())
}

fn push_grant_variants(seg: &str, grants: &mut Vec<String>) {
    let mut cur = strip_whatwg_url_ascii_tabs_newlines(seg).into_owned();
    for _ in 0..=MAX_QUERY_REDACT_DEPTH {
        let prefix = cur.split(['?', '#']).next().unwrap_or(&cur);
        if !prefix.is_empty() && !grants.iter().any(|g| g == prefix) {
            grants.push(prefix.to_string());
        }
        if !cur.is_empty() && !grants.iter().any(|g| g == &cur) {
            grants.push(cur.clone());
        }
        let next = strip_whatwg_url_ascii_tabs_newlines(&crate::auth::percent_decode_strict(&cur))
            .into_owned();
        if next == cur {
            break;
        }
        cur = next;
    }
}

fn redact_decoded_path_segments_collecting(
    path: &str,
    preserve_leading_slash: bool,
    grants: &mut Vec<String>,
) -> (String, bool) {
    let body = if preserve_leading_slash {
        path.strip_prefix('/').unwrap_or(path)
    } else {
        path
    };
    let mut out_segments: Vec<String> = Vec::new();
    let mut changed = false;
    let mut prev_remote_image = false;
    for seg in body.split('/') {
        if seg.is_empty() {
            out_segments.push(String::new());
            continue;
        }
        if prev_remote_image {
            if is_redacted_sha_marker(seg)
                || crate::auth::is_single_dot(seg)
                || crate::auth::is_double_dot(seg)
            {
                out_segments.push(seg.to_string());
            } else {
                push_grant_variants(seg, grants);
                let digest = sha256_hex(seg.as_bytes());
                out_segments.push(format!("[REDACTED sha256:{}]", &digest[..12]));
                changed = true;
            }
            prev_remote_image = false;
        } else {
            prev_remote_image = seg == "remote-image";
            out_segments.push(seg.to_string());
        }
    }
    if !changed {
        return (path.to_string(), false);
    }
    let out = if preserve_leading_slash {
        format!("/{}", out_segments.join("/"))
    } else {
        out_segments.join("/")
    };
    (out, true)
}

fn resolve_whatwg_dot_segments(norm_path: &str, preserve_leading: bool) -> String {
    let body = if preserve_leading {
        norm_path.strip_prefix('/').unwrap_or(norm_path)
    } else {
        norm_path
    };
    let last_seg = body.rsplit('/').next().unwrap_or("");
    let ends_with_dot =
        crate::auth::is_single_dot(last_seg) || crate::auth::is_double_dot(last_seg);
    let mut stack: Vec<&str> = Vec::new();
    for seg in body.split('/') {
        if crate::auth::is_single_dot(seg) {
            continue;
        }
        if crate::auth::is_double_dot(seg) {
            stack.pop();
            continue;
        }
        stack.push(seg);
    }
    if ends_with_dot {
        stack.push("");
    }
    if preserve_leading {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    }
}

fn run_path_pass(
    norm_path: &str,
    preserve_leading: bool,
    grants: &mut Vec<String>,
) -> (String, bool) {
    let (step1, step1_changed) =
        redact_decoded_path_segments_collecting(norm_path, preserve_leading, grants);
    let resolved = resolve_whatwg_dot_segments(&step1, preserve_leading);
    let resolved_decoded = crate::auth::decode_hono_path(&resolved);
    let (step2, step2_changed) =
        redact_decoded_path_segments_collecting(&resolved_decoded, preserve_leading, grants);
    if step2_changed {
        (step2, true)
    } else if step1_changed {
        if resolved.contains("[REDACTED sha256:") {
            (resolved, true)
        } else {
            (step1, true)
        }
    } else {
        (norm_path.to_string(), false)
    }
}

fn seg_matches_grants(seg: &str, grants: &[String]) -> bool {
    let mut cur = strip_whatwg_url_ascii_tabs_newlines(seg).into_owned();
    for _ in 0..=MAX_QUERY_REDACT_DEPTH {
        if grants.iter().any(|g| g == &cur)
            || cur
                .split(['/', '\\', '?', '#'])
                .any(|sub| !sub.is_empty() && grants.iter().any(|g| g == sub))
        {
            return true;
        }
        let next = strip_whatwg_url_ascii_tabs_newlines(&crate::auth::percent_decode_strict(&cur))
            .into_owned();
        if next == cur {
            break;
        }
        cur = next;
    }
    false
}

fn mask_matching_grants(path: &str, preserve_leading: bool, grants: &[String]) -> String {
    let body = if preserve_leading {
        path.strip_prefix('/').unwrap_or(path)
    } else {
        path
    };
    let mut masked_any = false;
    let out_segments: Vec<String> = body
        .split('/')
        .map(|seg| {
            if !seg.is_empty() && !is_redacted_sha_marker(seg) && seg_matches_grants(seg, grants) {
                masked_any = true;
                let digest = sha256_hex(seg.as_bytes());
                format!("[REDACTED sha256:{}]", &digest[..12])
            } else {
                seg.to_string()
            }
        })
        .collect();
    if !masked_any {
        return path.to_string();
    }
    if preserve_leading {
        format!("/{}", out_segments.join("/"))
    } else {
        out_segments.join("/")
    }
}

fn redact_path_segments(path: &str) -> String {
    let preserve_leading = path.starts_with(['/', '\\']);
    let lit_norm = strip_whatwg_url_ascii_tabs_newlines(path).replace('\\', "/");
    let mut all_grants = Vec::new();
    let (out, a_changed) = run_path_pass(&lit_norm, preserve_leading, &mut all_grants);

    let mut raw_probe = lit_norm;
    let mut dec_out = String::new();
    let mut dec_changed = false;
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        let next =
            strip_whatwg_url_ascii_tabs_newlines(&crate::auth::percent_decode_strict(&raw_probe))
                .replace('\\', "/");
        if next == raw_probe {
            break;
        }
        raw_probe = next;
        let (layer_out, layer_changed) =
            run_path_pass(&raw_probe, preserve_leading, &mut all_grants);
        if layer_changed {
            if !dec_changed {
                dec_out = layer_out;
            }
            dec_changed = true;
        }
    }

    if !a_changed && !dec_changed {
        return path.to_string();
    }
    let base_out = if a_changed { out } else { dec_out };
    mask_matching_grants(&base_out, preserve_leading, &all_grants)
}

pub fn redact_uri_path(uri: &http::Uri) -> String {
    let path = redact_path_portion_fail_closed(uri.path(), 0);
    let Some(query) = uri.query() else {
        return path;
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
