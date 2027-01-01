#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write as _;

use http::HeaderMap;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub mod core_token;
pub mod png;
pub mod spans;
pub mod unicode;

pub use core_token::core_token_pattern;
pub use png::{
    INVALID_IMAGE_MARKER, MAX_PNG_BYTES, MAX_PNG_DIMENSION, PngImageBlock, PngRejection,
    PngVerifyError, VerifiedPngBytes, crc32, decode_strict_base64_bytes, encode_base64,
    gate_image_block,
};
pub use spans::{
    MarkerStyle, SecretKind, SecretSpan, SpanScan, is_sensitive_key, is_sensitive_key_value,
    redact_spans, scan_secret_spans,
};
pub use unicode::{is_bidi_or_invisible_control, strip_untrusted_control_and_bidi_chars};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlaintextSecretPrefixRule {
    pub prefix: &'static str,
    pub runtime_value: bool,
    pub hyphen_min_tail: usize,
}

pub const ANTHROPIC_KEY_PREFIX: &str = "sk-ant-";

pub const KNOWN_PLAINTEXT_SECRET_PREFIX_RULES: &[PlaintextSecretPrefixRule] = &[
    PlaintextSecretPrefixRule {
        prefix: ANTHROPIC_KEY_PREFIX,
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sk-proj-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sk-live-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sk-test-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sk_live_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sk_test_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sk-",
        runtime_value: true,
        hyphen_min_tail: 12,
    },
    PlaintextSecretPrefixRule {
        prefix: "ghp_",
        runtime_value: true,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "gho_",
        runtime_value: true,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "ghu_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "ghs_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "ghr_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "github_pat_",
        runtime_value: true,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "xoxb-",
        runtime_value: true,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "xoxp-",
        runtime_value: true,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "AIza",
        runtime_value: true,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "ya29.",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "xapp-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "lin_api_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "ntn_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "sb_secret_",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "tskey-auth-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "tskey-api-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "tskey-client-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "tskey-scim-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "tskey-webhook-",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
    PlaintextSecretPrefixRule {
        prefix: "ops_eyJ",
        runtime_value: false,
        hyphen_min_tail: 6,
    },
];

pub const RUNTIME_EXTRA_SECRET_VALUE_PREFIXES: &[&str] = &["-----begin ", "bearer ", "xai-"];

pub const HYPHEN_EXTRA_SECRET_PREFIX_RULES: &[PlaintextSecretPrefixRule] =
    &[PlaintextSecretPrefixRule {
        prefix: "cds_",
        runtime_value: false,
        hyphen_min_tail: 6,
    }];

const KNOWN_PLAINTEXT_SECRET_PREFIX_COUNT: usize = KNOWN_PLAINTEXT_SECRET_PREFIX_RULES.len();

const KNOWN_PLAINTEXT_SECRET_PREFIX_ARRAY: [&str; KNOWN_PLAINTEXT_SECRET_PREFIX_COUNT] = {
    let mut out = [""; KNOWN_PLAINTEXT_SECRET_PREFIX_COUNT];
    let mut i = 0;
    while i < KNOWN_PLAINTEXT_SECRET_PREFIX_COUNT {
        out[i] = KNOWN_PLAINTEXT_SECRET_PREFIX_RULES[i].prefix;
        i += 1;
    }
    out
};

pub const KNOWN_PLAINTEXT_SECRET_PREFIXES: &[&str] = &KNOWN_PLAINTEXT_SECRET_PREFIX_ARRAY;

fn starts_with_prefix_ignore_ascii_case(text: &str, prefix: &str) -> bool {
    text.as_bytes()
        .get(..prefix.len())
        .is_some_and(|head| head.eq_ignore_ascii_case(prefix.as_bytes()))
}

fn has_prefix_at_start_or_after_space_ignore_ascii_case(text: &str, prefix: &str) -> bool {
    if starts_with_prefix_ignore_ascii_case(text, prefix) {
        return true;
    }
    let mut offset = 0;
    while let Some(rel) = text[offset..].find(' ') {
        let after_space = offset + rel + 1;
        if starts_with_prefix_ignore_ascii_case(&text[after_space..], prefix) {
            return true;
        }
        offset = after_space;
    }
    false
}

pub fn has_runtime_secret_value_prefix(value: &str) -> bool {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return false;
    }
    KNOWN_PLAINTEXT_SECRET_PREFIX_RULES
        .iter()
        .filter(|rule| rule.runtime_value)
        .map(|rule| rule.prefix)
        .chain(RUNTIME_EXTRA_SECRET_VALUE_PREFIXES.iter().copied())
        .any(|prefix| has_prefix_at_start_or_after_space_ignore_ascii_case(trimmed, prefix))
}

pub fn match_hyphen_joined_secret_prefix(text: &str) -> Option<(&'static str, usize)> {
    KNOWN_PLAINTEXT_SECRET_PREFIX_RULES
        .iter()
        .chain(HYPHEN_EXTRA_SECRET_PREFIX_RULES.iter())
        .filter(|rule| text.starts_with(rule.prefix))
        .max_by_key(|rule| rule.prefix.len())
        .map(|rule| (rule.prefix, rule.hyphen_min_tail))
}

fn has_prefix_at_boundary(text: &str, prefix: &str) -> bool {
    let bytes = text.as_bytes();
    let mut offset = 0;
    while let Some(rel) = text[offset..].find(prefix) {
        let idx = offset + rel;
        if idx == 0 || !bytes[idx - 1].is_ascii_alphanumeric() {
            return true;
        }
        offset = idx + prefix.len().max(1);
    }
    false
}

pub fn contains_known_plaintext_secret_prefix(text: &str) -> bool {
    KNOWN_PLAINTEXT_SECRET_PREFIXES
        .iter()
        .any(|prefix| has_prefix_at_boundary(text, prefix))
}

pub fn is_slack_user_token(token: &str) -> bool {
    token.starts_with("xoxp-") || token.starts_with("xoxe.xoxp-")
}

pub(crate) const MAX_REDACT_DEPTH: usize = 8;
const DEFAULT_PREVIEW_LIMIT: usize = 200;

const SENSITIVE_HEADERS: &[&str] = &[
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

const SPECIAL_SCHEMES: &[&str] = &["http", "https", "ws", "wss", "ftp", "file"];

pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

pub fn sha256_short_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(12);
    for byte in digest.iter().take(6) {
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

pub fn redacted_marker(raw: &str) -> String {
    format!("[REDACTED sha256:{}]", sha256_short_hex(raw.as_bytes()))
}

pub fn is_exact_redacted_marker(s: &str) -> bool {
    let Some(hex) = s
        .strip_prefix("[REDACTED sha256:")
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

pub(crate) fn marker_len_at(text: &str, idx: usize) -> Option<usize> {
    let rest = text.get(idx..)?;
    if rest.starts_with("[REDACTED]") {
        return Some(10);
    }
    if let Some(candidate) = rest.get(..30)
        && is_exact_redacted_marker(candidate)
    {
        return Some(30);
    }
    None
}

pub fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut byte_end = None;
    for (idx, (char_pos, _)) in text.char_indices().enumerate() {
        if idx >= max_chars {
            byte_end = Some(char_pos);
            break;
        }
    }
    let Some(mut cut) = byte_end else {
        return text.to_string();
    };
    let lookback_start = cut.saturating_sub(29);
    for pos in lookback_start..cut {
        if !text.is_char_boundary(pos) {
            continue;
        }
        if let Some(mlen) = marker_len_at(text, pos)
            && pos + mlen > cut
        {
            if pos == 0 {
                return if mlen == 30 {
                    redacted_marker(text)
                } else {
                    "[REDACTED]".to_string()
                };
            }
            cut = pos;
            break;
        }
    }
    let mut out = text[..cut].to_string();
    out.push_str("...");
    out
}

pub fn is_sensitive_json_key(key: &str) -> bool {
    if is_sensitive_key(key) {
        return true;
    }
    let stripped = spans::strip_zero_width_chars(key);
    let lower = stripped.trim().to_ascii_lowercase();
    lower == "value"
        || lower == "code"
        || lower == "id"
        || lower.ends_with("_key")
        || lower.ends_with("_code")
        || lower.ends_with("key")
}

pub fn is_sensitive_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    SENSITIVE_HEADERS.contains(&lower.as_str())
}

pub(crate) fn strip_whatwg_ascii_ws(s: &str) -> Cow<'_, str> {
    if !s.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n')) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.chars()
            .filter(|&ch| !matches!(ch, '\t' | '\r' | '\n'))
            .collect(),
    )
}

pub(crate) fn strip_whatwg_ascii_ws_with_offsets(s: &str) -> (String, Vec<usize>) {
    let mut cleaned = String::with_capacity(s.len());
    let mut offsets = Vec::with_capacity(s.len() + 1);
    for (idx, ch) in s.char_indices() {
        if matches!(ch, '\t' | '\r' | '\n') {
            continue;
        }
        let start = cleaned.len();
        cleaned.push(ch);
        for d in 0..(cleaned.len() - start) {
            offsets.push(idx + d);
        }
    }
    offsets.push(s.len());
    (cleaned, offsets)
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

pub(crate) fn percent_decode_bytes(raw: &str, plus_as_space: bool) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if plus_as_space && bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

pub(crate) fn percent_decode_preserving_plus(raw: &str) -> String {
    percent_decode_bytes(raw, false)
}

fn contains_bearer_scheme(s: &str) -> bool {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes.len() - i > 6
            && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
            && s[i + 6..]
                .chars()
                .next()
                .is_some_and(spans::is_secret_whitespace)
        {
            return true;
        }
    }
    false
}

fn contains_bearer_or_cookie_token_with_fallback(raw: &str, fail_closed_on_depth: bool) -> bool {
    let mut cur = Cow::Borrowed(raw);
    for _ in 0..MAX_REDACT_DEPTH {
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
        let decoded = percent_decode_preserving_plus(&cur);
        if decoded == cur {
            return false;
        }
        cur = Cow::Owned(decoded);
    }
    fail_closed_on_depth
}

fn contains_bearer_or_cookie_token(raw: &str) -> bool {
    contains_bearer_or_cookie_token_with_fallback(raw, true)
}

pub(crate) fn is_url_scheme_delimiter(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(
            ch,
            '"' | '\''
                | '<'
                | '>'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | ','
                | ';'
                | '='
                | '`'
                | ':'
        )
}

fn is_whatwg_special_scheme(scheme: &[u8]) -> bool {
    SPECIAL_SCHEMES
        .iter()
        .any(|s| scheme.eq_ignore_ascii_case(s.as_bytes()))
}

fn find_special_scheme_authority_at_colon(text: &str, colon_idx: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut idx = colon_idx;
    while idx > 0 {
        let b = bytes[idx - 1];
        if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') {
            idx -= 1;
        } else {
            break;
        }
    }
    if idx == colon_idx {
        return None;
    }
    if let Some(prev) = text[..idx].chars().next_back()
        && !is_url_scheme_delimiter(prev)
    {
        return None;
    }
    let scheme = &bytes[idx..colon_idx];
    if !scheme[0].is_ascii_alphabetic() || !is_whatwg_special_scheme(scheme) {
        return None;
    }
    let mut pos = colon_idx + 1;
    while pos < bytes.len() && matches!(bytes[pos], b'/' | b'\\') {
        pos += 1;
    }
    Some(pos)
}

pub(crate) fn find_authority_start_monotonic(cleaned: &str, pos: usize) -> Option<(usize, bool)> {
    let bytes = cleaned.as_bytes();
    if matches!(bytes[pos], b'/' | b'\\') && matches!(bytes.get(pos + 1), Some(b'/' | b'\\')) {
        let mut auth = pos + 2;
        while auth < bytes.len() && matches!(bytes[auth], b'/' | b'\\') {
            auth += 1;
        }
        return Some((auth, true));
    }
    if bytes[pos] == b':' {
        return find_special_scheme_authority_at_colon(cleaned, pos).map(|auth| (auth, false));
    }
    None
}

pub(crate) fn is_authority_terminator(ch: char) -> bool {
    ch.is_control() || matches!(ch, '/' | '\\' | '?' | '#' | '"' | '<' | '>' | '`')
}

fn redact_url_userinfo_with_options(
    text: &str,
    style: MarkerStyle,
    allow_multiline_space: bool,
) -> String {
    let has_at = text.contains('@') || text.contains("%40");
    let has_scheme_or_slash =
        text.contains(':') || text.contains('/') || text.contains('\\') || text.contains('%');
    if !has_at || !has_scheme_or_slash {
        return text.to_string();
    }
    let has_ws = text.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n'));
    let (cleaned_owned, offsets_owned);
    let (cleaned, offsets): (&str, Option<&[usize]>) = if has_ws {
        let (c, o) = strip_whatwg_ascii_ws_with_offsets(text);
        cleaned_owned = c;
        offsets_owned = o;
        (&cleaned_owned, Some(&offsets_owned))
    } else {
        (text, None)
    };
    let bytes = cleaned.as_bytes();
    let mut replacements: Vec<(usize, usize, String)> = Vec::new();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if let Some(mlen) = marker_len_at(cleaned, pos) {
            pos += mlen;
            continue;
        }
        if let Some((auth_start, from_bare_slashes)) = find_authority_start_monotonic(cleaned, pos)
        {
            if from_bare_slashes
                && cleaned.as_bytes().get(auth_start) == Some(&b' ')
                && (pos == 0 || !matches!(bytes[pos - 1], b':' | b'/' | b'\\'))
            {
                pos = (pos + 2).max(pos + 1);
                continue;
            }
            let mut k = auth_start;
            let mut last_at: Option<(usize, usize)> = None;
            while k < bytes.len() {
                if let Some(mlen) = marker_len_at(cleaned, k) {
                    k += mlen;
                    continue;
                }
                if bytes[k] == b'@' {
                    last_at = Some((k, 1));
                    k += 1;
                    continue;
                }
                if bytes
                    .get(k..k + 3)
                    .is_some_and(|s| s.eq_ignore_ascii_case(b"%40"))
                {
                    last_at = Some((k, 3));
                    k += 3;
                    continue;
                }
                let Some(ch) = cleaned[k..].chars().next() else {
                    break;
                };
                if is_authority_terminator(ch) {
                    break;
                }
                k += ch.len_utf8();
            }
            if let Some((at_pos, sep_len)) = last_at
                && at_pos > auth_start
            {
                let userinfo = &cleaned[auth_start..at_pos];
                let (orig_start, orig_end) = match offsets {
                    Some(map) => (map[auth_start], map[at_pos + sep_len]),
                    None => (auth_start, at_pos + sep_len),
                };
                let orig_userinfo = match offsets {
                    Some(map) => &text[orig_start..map[at_pos]],
                    None => userinfo,
                };
                let skip_multiline_prose = !allow_multiline_space
                    && orig_userinfo.contains(['\n', '\r'])
                    && orig_userinfo.contains(' ');
                if !skip_multiline_prose
                    && userinfo != "[REDACTED]"
                    && !is_exact_redacted_marker(userinfo)
                {
                    replacements.push((
                        orig_start,
                        orig_end,
                        format!("{}@", style.format(userinfo)),
                    ));
                }
            }
            pos = k.max(pos + 1);
            continue;
        }
        let Some(ch) = cleaned[pos..].chars().next() else {
            break;
        };
        pos += ch.len_utf8();
    }
    if replacements.is_empty() {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    for (start, end, rep) in replacements {
        out.push_str(&text[copied..start]);
        out.push_str(&rep);
        copied = end;
    }
    out.push_str(&text[copied..]);
    out
}

pub(crate) fn is_pct_url_token_boundary(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(
            ch,
            '<' | '>' | '"' | '\'' | ',' | ';' | '&' | '=' | '(' | ')' | '`'
        )
}

pub(crate) fn redact_percent_encoded_url_token(
    tok: &str,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if !tok.contains('%') {
        return tok.to_string();
    }
    if depth >= MAX_REDACT_DEPTH {
        let decoded = percent_decode_preserving_plus(tok);
        if decoded != tok
            && (decoded.contains('%')
                || redact_url_userinfo_with_options(&decoded, style, true) != decoded)
        {
            return style.format(tok);
        }
        return tok.to_string();
    }
    let mut cur = Cow::Borrowed(tok);
    let mut exhausted = true;
    for _ in 0..MAX_REDACT_DEPTH {
        if !cur.contains('%') {
            exhausted = false;
            break;
        }
        let decoded = percent_decode_preserving_plus(&cur);
        if decoded == cur {
            exhausted = false;
            break;
        }
        let redacted = redact_url_userinfo_with_options(&decoded, style, true);
        if redacted != decoded {
            let next_depth = (depth + 1).min(MAX_REDACT_DEPTH);
            let after_query = redact_embedded_queries_with_depth(
                &redacted,
                is_plain_query_boundary,
                style,
                next_depth,
            );
            return redact_remote_image_paths_with_style(&after_query, style, next_depth);
        }
        cur = Cow::Owned(decoded);
    }
    if exhausted && cur.contains('%') && percent_decode_preserving_plus(&cur) != cur {
        return style.format(tok);
    }
    tok.to_string()
}

fn redact_url_userinfo_deep(
    text: &str,
    style: MarkerStyle,
    allow_multiline_space: bool,
    depth: usize,
) -> String {
    let first = redact_url_userinfo_with_options(text, style, allow_multiline_space);
    if !first.contains('%') {
        return first;
    }
    let bytes = first.as_bytes();
    let mut out = String::with_capacity(first.len());
    let mut i = 0usize;
    let mut changed = false;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(&first, i) {
            out.push_str(&first[i..i + mlen]);
            i += mlen;
            continue;
        }
        let Some(ch) = first[i..].chars().next() else {
            break;
        };
        if is_pct_url_token_boundary(ch) {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() {
            if let Some(mlen) = marker_len_at(&first, i) {
                i += mlen;
                continue;
            }
            let Some(cur_ch) = first[i..].chars().next() else {
                break;
            };
            if is_pct_url_token_boundary(cur_ch) {
                break;
            }
            i += cur_ch.len_utf8();
        }
        let tok = &first[start..i];
        let rep = redact_percent_encoded_url_token(tok, style, depth);
        if rep != tok {
            changed = true;
        }
        out.push_str(&rep);
    }
    if changed { out } else { first }
}

pub fn redact_url_userinfo(text: &str) -> String {
    redact_url_userinfo_deep(text, MarkerStyle::Sha256, false, 0)
}

fn is_key_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

fn token_matches_sensitive_query(token: &str) -> bool {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    trimmed.ends_with("Key")
        || trimmed.ends_with("Code")
        || matches!(
            lower.as_str(),
            "hub.verify_token"
                | "key"
                | "code"
                | "apikey"
                | "accesskey"
                | "privatekey"
                | "secretkey"
                | "signingkey"
                | "authkey"
                | "authcode"
                | "devicecode"
                | "passcode"
                | "clientkey"
                | "masterkey"
                | "sessionkey"
                | "verifycode"
        )
        || lower.ends_with("_key")
        || lower.ends_with("-key")
        || lower.ends_with(".key")
        || lower.ends_with("_code")
        || lower.ends_with("-code")
        || lower.ends_with(".code")
        || lower.contains("_key_")
        || lower.contains("-key-")
        || lower.contains(".key.")
        || lower.contains("_code_")
        || lower.contains("-code-")
        || lower.contains(".code.")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("ticket")
        || lower.contains("authorization")
}

pub(crate) fn is_sensitive_query_param(decoded_k: &str) -> bool {
    let trimmed = decoded_k.trim();
    if token_matches_sensitive_query(trimmed) {
        return true;
    }
    let bytes = trimmed.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if !is_key_token_byte(bytes[i]) {
            i += 1;
            continue;
        }
        let start = i;
        while i < bytes.len() && is_key_token_byte(bytes[i]) {
            i += 1;
        }
        if token_matches_sensitive_query(&trimmed[start..i]) {
            return true;
        }
    }
    false
}

pub(crate) fn contains_assignment_hint(s: &str) -> bool {
    s.contains('=') || s.contains("%3d") || s.contains("%3D") || s.contains("%25")
}

pub(crate) fn has_decoded_assignment(
    raw: &str,
    plus_as_space: bool,
    on_depth_exhausted: bool,
) -> bool {
    if raw.contains('=') {
        return true;
    }
    let mut cur = Cow::Borrowed(raw);
    for _ in 0..MAX_REDACT_DEPTH {
        if !cur.contains('%') {
            return false;
        }
        let next = percent_decode_bytes(&cur, plus_as_space);
        if next.contains('=') {
            return true;
        }
        if next == cur {
            return false;
        }
        cur = Cow::Owned(next);
    }
    on_depth_exhausted
}

pub(crate) fn is_plain_query_boundary(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | '"')
}

fn is_json_string_query_boundary(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control()
}

pub(crate) fn scan_query_end_preserving_markers(
    text: &str,
    start: usize,
    is_boundary: fn(char) -> bool,
    stop_at_hash: bool,
) -> usize {
    let bytes = text.as_bytes();
    let mut i = start;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_boundary(ch) || (stop_at_hash && ch == '#') {
            break;
        }
        i += ch.len_utf8();
    }
    i
}

pub(crate) fn redact_subsegment(
    seg: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(seg);
    }
    if style == MarkerStyle::Static
        && contains_bearer_or_cookie_token_with_fallback(seg, !seg.contains(['?', '=']))
    {
        return "[REDACTED]".to_string();
    }
    if style == MarkerStyle::Static
        && let Some((prefix, nested_q)) = seg.split_once('?')
    {
        let redacted_prefix =
            if !prefix.contains('=') && !has_decoded_assignment(prefix, false, true) {
                redact_path_portion_fail_closed(prefix, style, depth + 1)
            } else {
                redact_delimited_subpairs(prefix, is_boundary, style, depth + 1)
            };
        let redacted_nested =
            redact_query_string_with_depth(nested_q, is_boundary, style, depth + 1);
        return format!("{redacted_prefix}?{redacted_nested}");
    }
    if seg.contains('=') {
        if style == MarkerStyle::Static {
            return redact_delimited_subpairs(seg, is_boundary, style, depth + 1);
        }
        return redact_query_string_with_depth(seg, is_boundary, style, depth + 1);
    }
    if contains_assignment_hint(seg) {
        let plus_as_space = style == MarkerStyle::Sha256;
        let decoded = percent_decode_bytes(seg, plus_as_space);
        if decoded != seg && contains_assignment_hint(&decoded) {
            let decoded_userinfo = redact_url_userinfo_with_options(&decoded, style, true);
            if decoded_userinfo != decoded {
                return style.format(&decoded);
            }
            let redacted_decoded = if style == MarkerStyle::Static {
                redact_subsegment(&decoded, is_boundary, style, depth + 1)
            } else {
                redact_embedded_queries_with_depth(&decoded, is_boundary, style, depth + 1)
            };
            if redacted_decoded != decoded {
                return style.format(&decoded);
            }
        }
    }
    if style == MarkerStyle::Static {
        redact_path_portion_fail_closed(seg, style, depth + 1)
    } else if seg.contains('%') {
        redact_percent_encoded_url_token(seg, style, depth + 1)
    } else {
        seg.to_string()
    }
}

fn redact_delimited_subpairs(
    raw_part: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(raw_part);
    }
    let plus_as_space = style == MarkerStyle::Sha256;
    let mut out = String::with_capacity(raw_part.len());
    let mut start = 0usize;
    for (idx, ch) in raw_part.char_indices() {
        if matches!(ch, ';' | ',') {
            let after = &raw_part[idx + ch.len_utf8()..];
            let next_end = after.find([';', ',']).unwrap_or(after.len());
            if has_decoded_assignment(&after[..next_end], plus_as_space, false) {
                let seg = &raw_part[start..idx];
                if style == MarkerStyle::Static && seg.contains('=') {
                    out.push_str(&redact_query_string_with_depth(
                        seg,
                        is_boundary,
                        style,
                        depth,
                    ));
                } else {
                    out.push_str(&redact_subsegment(seg, is_boundary, style, depth));
                }
                out.push(ch);
                start = idx + ch.len_utf8();
            }
        }
    }
    let tail = &raw_part[start..];
    if style == MarkerStyle::Static && tail.contains('=') {
        out.push_str(&redact_query_string_with_depth(
            tail,
            is_boundary,
            style,
            depth,
        ));
    } else {
        out.push_str(&redact_subsegment(tail, is_boundary, style, depth));
    }
    out
}

pub(crate) fn redact_non_sensitive_value(
    raw_v: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(raw_v);
    }
    if style == MarkerStyle::Static {
        return redact_subsegment(raw_v, is_boundary, style, depth);
    }
    if let Some((before_q, after_q)) = raw_v.split_once('?') {
        let redacted_before = redact_delimited_subpairs(before_q, is_boundary, style, depth);
        let redacted_after = redact_query_string_with_depth(after_q, is_boundary, style, depth + 1);
        return format!("{redacted_before}?{redacted_after}");
    }
    redact_delimited_subpairs(raw_v, is_boundary, style, depth)
}

fn redact_query_string_with_depth(
    query: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(query);
    }
    let plus_as_space = style == MarkerStyle::Sha256;
    query
        .split('&')
        .map(|pair| {
            if let Some((raw_k, raw_v)) = pair.split_once('=') {
                let encoded_k_assignment =
                    raw_k.contains('%') && has_decoded_assignment(raw_k, plus_as_space, true);
                let decoded_k = percent_decode_bytes(raw_k, plus_as_space);
                let redacted_k = if style == MarkerStyle::Static {
                    if contains_bearer_or_cookie_token(raw_k) {
                        "[REDACTED]".to_string()
                    } else if encoded_k_assignment {
                        redact_subsegment(raw_k, is_boundary, style, depth)
                    } else if let Some((kb, ka)) = raw_k.split_once('?') {
                        format!(
                            "{}?{}",
                            redact_path_portion_fail_closed(kb, style, depth + 1),
                            redact_query_string_with_depth(ka, is_boundary, style, depth + 1)
                        )
                    } else {
                        redact_path_portion_fail_closed(raw_k, style, depth + 1)
                    }
                } else if encoded_k_assignment {
                    redact_subsegment(raw_k, is_boundary, style, depth)
                } else {
                    raw_k.to_string()
                };
                if !encoded_k_assignment
                    && (raw_v.is_empty() || marker_len_at(raw_v, 0) == Some(raw_v.len()))
                {
                    format!("{redacted_k}={raw_v}")
                } else if encoded_k_assignment || is_sensitive_query_param(&decoded_k) {
                    let decoded_v = percent_decode_bytes(raw_v, plus_as_space);
                    format!("{redacted_k}={}", style.format(&decoded_v))
                } else {
                    format!(
                        "{redacted_k}={}",
                        redact_non_sensitive_value(raw_v, is_boundary, style, depth)
                    )
                }
            } else {
                if style == MarkerStyle::Static && has_decoded_assignment(pair, false, true) {
                    let decoded_pair = percent_decode_preserving_plus(pair);
                    if decoded_pair != pair {
                        let redacted =
                            redact_static_fragment(&decoded_pair, is_boundary, depth + 1);
                        if redacted != decoded_pair {
                            return "[REDACTED]".to_string();
                        }
                    }
                    return pair.to_string();
                }
                redact_subsegment(pair, is_boundary, style, depth)
            }
        })
        .collect::<Vec<String>>()
        .join("&")
}

pub fn redact_query_string(query: &str) -> String {
    redact_query_string_with_depth(query, is_plain_query_boundary, MarkerStyle::Sha256, 0)
}

fn redact_bare_query_tokens(
    segment: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if !contains_assignment_hint(segment) {
        return segment.to_string();
    }
    let mut out = String::with_capacity(segment.len());
    let mut i = 0;
    let bytes = segment.as_bytes();
    while i < bytes.len() {
        let ch = segment[i..].chars().next().unwrap_or('\0');
        if is_boundary(ch) {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let token_start = i;
        i = scan_query_end_preserving_markers(segment, i, is_boundary, false);
        let token = &segment[token_start..i];
        if token.contains('=') {
            out.push_str(&redact_query_string_with_depth(
                token,
                is_boundary,
                style,
                depth,
            ));
        } else {
            out.push_str(&redact_subsegment(token, is_boundary, style, depth));
        }
    }
    out
}

fn redact_embedded_queries_with_depth(
    input: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(input);
    }
    if !contains_assignment_hint(input) {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        if let Some(q_idx) = rest.find(['?', '#']) {
            let (before, marker_and_after) = rest.split_at(q_idx);
            let marker = &marker_and_after[..1];
            let after_marker = &marker_and_after[1..];
            out.push_str(&redact_bare_query_tokens(before, is_boundary, style, depth));
            out.push_str(marker);
            let end = scan_query_end_preserving_markers(after_marker, 0, is_boundary, true);
            let (query_part, tail) = after_marker.split_at(end);
            if contains_assignment_hint(query_part) {
                if marker == "#" && style == MarkerStyle::Static {
                    out.push_str(&redact_static_fragment(query_part, is_boundary, depth));
                } else {
                    out.push_str(&redact_query_string_with_depth(
                        query_part,
                        is_boundary,
                        style,
                        depth,
                    ));
                }
            } else {
                out.push_str(query_part);
            }
            rest = tail;
        } else {
            out.push_str(&redact_bare_query_tokens(rest, is_boundary, style, depth));
            break;
        }
    }
    out
}

fn redact_static_fragment(segment: &str, is_boundary: fn(char) -> bool, depth: usize) -> String {
    if depth >= MAX_REDACT_DEPTH || contains_bearer_or_cookie_token(segment) {
        return "[REDACTED]".to_string();
    }
    if let Some((before_q, after_q)) = segment.split_once('?')
        && !before_q.contains('=')
        && !has_decoded_assignment(before_q, false, true)
    {
        return format!(
            "{}?{}",
            redact_path_portion_fail_closed(before_q, MarkerStyle::Static, depth + 1),
            redact_query_string_with_depth(after_q, is_boundary, MarkerStyle::Static, depth + 1)
        );
    }
    if !segment.contains('=') && !has_decoded_assignment(segment, false, true) {
        return redact_path_portion_fail_closed(segment, MarkerStyle::Static, depth + 1);
    }
    redact_query_string_with_depth(segment, is_boundary, MarkerStyle::Static, depth + 1)
}

fn is_url_dot_segment(seg: &str) -> bool {
    seg == "."
        || seg == ".."
        || seg.eq_ignore_ascii_case("%2e")
        || seg.eq_ignore_ascii_case("%2e%2e")
        || seg.eq_ignore_ascii_case(".%2e")
        || seg.eq_ignore_ascii_case("%2e.")
}

pub(crate) fn is_remote_image_segment(seg: &str) -> bool {
    let bytes = seg.as_bytes();
    if bytes.len() < 12 || !bytes[bytes.len() - 12..].eq_ignore_ascii_case(b"remote-image") {
        return false;
    }
    if bytes.len() == 12 {
        return true;
    }
    let Some(prev) = seg[..seg.len() - 12].chars().next_back() else {
        return true;
    };
    !prev.is_ascii_alphanumeric() && prev != '-' && prev != '_'
}

fn push_grant_variants(seg: &str, grants: &mut HashSet<String>) {
    let mut cur = strip_whatwg_ascii_ws(seg).into_owned();
    for _ in 0..=MAX_REDACT_DEPTH {
        let prefix = cur.split(['?', '#']).next().unwrap_or(&cur);
        if !prefix.is_empty() {
            grants.insert(prefix.to_string());
        }
        if !cur.is_empty() {
            grants.insert(cur.clone());
        }
        if !cur.contains('%') {
            break;
        }
        let next = strip_whatwg_ascii_ws(&percent_decode_preserving_plus(&cur)).into_owned();
        if next == cur {
            break;
        }
        cur = next;
    }
}

fn redact_path_segments_pass(
    norm_path: &str,
    preserve_leading: bool,
    preserve_trailing: bool,
    grants: &mut HashSet<String>,
) -> (String, bool) {
    let trimmed = if preserve_leading {
        norm_path.strip_prefix('/').unwrap_or(norm_path)
    } else {
        norm_path
    };
    let mut out_segments: Vec<String> = Vec::new();
    let mut changed = false;
    let mut prev_remote_image = false;
    for seg in trimmed.split('/') {
        if seg.is_empty() {
            out_segments.push(String::new());
        } else if prev_remote_image {
            let next_remote_image = if is_exact_redacted_marker(seg) || is_url_dot_segment(seg) {
                out_segments.push(seg.to_string());
                false
            } else {
                push_grant_variants(seg, grants);
                out_segments.push(redacted_marker(seg));
                changed = true;
                is_remote_image_segment(seg)
            };
            prev_remote_image = next_remote_image;
        } else {
            prev_remote_image = is_remote_image_segment(seg);
            out_segments.push(seg.to_string());
        }
    }
    if !changed {
        return (norm_path.to_string(), false);
    }
    let mut out = if preserve_leading {
        format!("/{}", out_segments.join("/"))
    } else {
        out_segments.join("/")
    };
    if preserve_trailing && !out.ends_with('/') {
        out.push('/');
    }
    (out, true)
}

fn resolve_url_dot_segments(norm_path: &str, preserve_leading: bool) -> String {
    let trimmed = if preserve_leading {
        norm_path.strip_prefix('/').unwrap_or(norm_path)
    } else {
        norm_path
    };
    let mut stack: Vec<&str> = Vec::new();
    let mut ended_with_dot = false;
    for seg in trimmed.split('/') {
        if seg == "." || seg.eq_ignore_ascii_case("%2e") {
            ended_with_dot = true;
            continue;
        }
        if is_url_dot_segment(seg) {
            stack.pop();
            ended_with_dot = true;
            continue;
        }
        stack.push(seg);
        ended_with_dot = false;
    }
    if ended_with_dot {
        stack.push("");
    }
    if preserve_leading {
        format!("/{}", stack.join("/"))
    } else {
        stack.join("/")
    }
}

fn redact_path_only(path: &str) -> (String, bool, HashSet<String>) {
    let norm = path.replace('\\', "/");
    let preserve_leading = path.starts_with(['/', '\\']);
    let preserve_trailing = path.ends_with(['/', '\\']);
    let mut grants = HashSet::new();
    let (step1_path, step1_changed) =
        redact_path_segments_pass(&norm, preserve_leading, preserve_trailing, &mut grants);
    let resolved = resolve_url_dot_segments(&step1_path, preserve_leading);
    let (step2_path, step2_changed) = redact_path_segments_pass(
        &resolved,
        preserve_leading,
        resolved.ends_with('/'),
        &mut grants,
    );
    if step2_changed {
        (step2_path, true, grants)
    } else if step1_changed {
        if resolved.contains("[REDACTED sha256:") {
            (resolved, true, grants)
        } else {
            (step1_path, true, grants)
        }
    } else {
        (path.to_string(), false, grants)
    }
}

fn split_url_authority_and_path(base: &str) -> (&str, &str) {
    if base.starts_with("//")
        || base.starts_with("\\\\")
        || base.starts_with("/\\")
        || base.starts_with("\\/")
    {
        let after = &base[2..];
        if let Some(slash_idx) = after.find(['/', '\\']) {
            return (&base[..2 + slash_idx], &after[slash_idx..]);
        }
        return (base, "");
    }
    if !base.starts_with(['/', '\\'])
        && let Some(colon_idx) = base.find(':')
        && !base[..colon_idx].contains(['/', '\\', '?', '#'])
    {
        let after_colon = &base[colon_idx + 1..];
        if after_colon.starts_with("//")
            || after_colon.starts_with("\\\\")
            || after_colon.starts_with("/\\")
            || after_colon.starts_with("\\/")
        {
            let after_slashes = &after_colon[2..];
            if let Some(slash_idx) = after_slashes.find(['/', '\\']) {
                return (
                    &base[..colon_idx + 3 + slash_idx],
                    &after_slashes[slash_idx..],
                );
            }
            return (base, "");
        }
    }
    ("", base)
}

fn redact_path_and_collect_grants(
    candidate: &str,
    depth: usize,
) -> (String, bool, HashSet<String>) {
    let (base, suffix) = match candidate.find(['?', '#']) {
        Some(idx) => (&candidate[..idx], Some(&candidate[idx..])),
        None => (candidate, None),
    };
    let (prefix, path_part) = split_url_authority_and_path(base);
    let (redacted_path, path_changed, grants) = if path_part.is_empty() {
        (String::new(), false, HashSet::new())
    } else {
        redact_path_only(path_part)
    };
    let (redacted_suffix, suffix_changed) = match suffix {
        Some(rest) if depth < MAX_REDACT_DEPTH => {
            let next = redact_remote_image_paths_with_depth(rest, depth + 1);
            let changed = next != rest;
            (Some(next), changed)
        }
        Some(rest) => (Some(rest.to_string()), false),
        None => (None, false),
    };
    if !path_changed && !suffix_changed {
        return (candidate.to_string(), false, grants);
    }
    let mut out = String::with_capacity(candidate.len());
    out.push_str(prefix);
    out.push_str(&redacted_path);
    if let Some(s) = redacted_suffix {
        out.push_str(&s);
    }
    (out, true, grants)
}

fn layer_matches_any_grant(cur: &str, grants: &HashSet<String>) -> bool {
    grants.contains(cur)
        || cur
            .split(['/', '\\', '?', '#'])
            .any(|sub| !sub.is_empty() && grants.contains(sub))
}

fn segment_matches_any_grant(seg: &str, grants: &HashSet<String>) -> bool {
    if seg.is_empty() || is_exact_redacted_marker(seg) || grants.is_empty() {
        return false;
    }
    let cleaned_seg = strip_whatwg_ascii_ws(seg);
    if layer_matches_any_grant(&cleaned_seg, grants) {
        return true;
    }
    let mut cur = cleaned_seg.into_owned();
    for _ in 0..MAX_REDACT_DEPTH {
        if !cur.contains('%') {
            break;
        }
        let next = strip_whatwg_ascii_ws(&percent_decode_preserving_plus(&cur)).into_owned();
        if next == cur {
            break;
        }
        if layer_matches_any_grant(&next, grants) {
            return true;
        }
        cur = next;
    }
    false
}

fn mask_segments_matching_grants(url_or_path: &str, grants: &HashSet<String>) -> String {
    if grants.is_empty() {
        return url_or_path.to_string();
    }
    let (base, suffix) = match url_or_path.find(['?', '#']) {
        Some(idx) => (&url_or_path[..idx], Some(&url_or_path[idx..])),
        None => (url_or_path, None),
    };
    let (prefix, path_part) = split_url_authority_and_path(base);
    if path_part.is_empty() {
        return url_or_path.to_string();
    }
    let norm = path_part.replace('\\', "/");
    let preserve_leading = path_part.starts_with(['/', '\\']);
    let trimmed = if preserve_leading {
        norm.strip_prefix('/').unwrap_or(&norm)
    } else {
        &norm
    };
    let mut any_masked = false;
    let mut masked_segs = Vec::new();
    for seg in trimmed.split('/') {
        if segment_matches_any_grant(seg, grants) {
            masked_segs.push(redacted_marker(seg));
            any_masked = true;
        } else {
            masked_segs.push(seg.to_string());
        }
    }
    if !any_masked {
        return url_or_path.to_string();
    }
    let rebuilt_path = if preserve_leading {
        format!("/{}", masked_segs.join("/"))
    } else {
        masked_segs.join("/")
    };
    let mut out = String::with_capacity(url_or_path.len());
    out.push_str(prefix);
    out.push_str(&rebuilt_path);
    if let Some(s) = suffix {
        out.push_str(s);
    }
    out
}

pub(crate) fn ascii_contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

pub(crate) fn redact_remote_image_token_with_style(
    raw: &str,
    style: MarkerStyle,
    depth: usize,
) -> String {
    let cleaned = strip_whatwg_ascii_ws(raw);
    if !cleaned.contains('%') && !ascii_contains_ignore_case(&cleaned, "remote-image") {
        return raw.to_string();
    }
    let (a_out, a_changed, a_grants) = redact_path_and_collect_grants(&cleaned, depth);
    let mut all_grants = a_grants;
    let mut first_dec_out: Option<String> = None;
    let mut raw_probe = cleaned.into_owned();
    for _ in 0..MAX_REDACT_DEPTH {
        if !raw_probe.contains('%') {
            break;
        }
        let decoded_raw = percent_decode_preserving_plus(&raw_probe);
        let decoded = strip_whatwg_ascii_ws(&decoded_raw).into_owned();
        if decoded == raw_probe {
            break;
        }
        raw_probe = redact_url_userinfo_with_options(&decoded, style, true);
        let (dec_out, dec_changed, dec_grants) = redact_path_and_collect_grants(&raw_probe, depth);
        all_grants.extend(dec_grants);
        if (dec_changed || raw_probe != decoded) && first_dec_out.is_none() {
            first_dec_out = Some(dec_out);
        }
    }
    let out = if a_changed {
        a_out
    } else if let Some(dec_out) = first_dec_out {
        dec_out
    } else {
        return raw.to_string();
    };
    let masked = mask_segments_matching_grants(&out, &all_grants);
    redact_url_userinfo_deep(&masked, style, true, depth + 1)
}

pub(crate) fn is_remote_image_token_boundary(ch: char) -> bool {
    (!matches!(ch, '\t' | '\r' | '\n') && (ch as u32) <= 0x20)
        || ch == '\u{7f}'
        || matches!(ch, '"' | '<' | '>' | '{' | '}' | '?' | '#')
}

fn redact_remote_image_paths_with_style(text: &str, style: MarkerStyle, depth: usize) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return text.to_string();
    }
    let quick_cleaned = strip_whatwg_ascii_ws(text);
    if !quick_cleaned.contains('%') && !ascii_contains_ignore_case(&quick_cleaned, "remote-image") {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            out.push_str(&text[i..i + mlen]);
            i += mlen;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if is_remote_image_token_boundary(ch) {
            out.push(ch);
            i += ch.len_utf8();
            continue;
        }
        let start = i;
        while i < bytes.len() {
            if let Some(mlen) = marker_len_at(text, i) {
                i += mlen;
                continue;
            }
            let Some(cur_ch) = text[i..].chars().next() else {
                break;
            };
            if is_remote_image_token_boundary(cur_ch) {
                break;
            }
            i += cur_ch.len_utf8();
        }
        out.push_str(&redact_remote_image_token_with_style(
            &text[start..i],
            style,
            depth,
        ));
    }
    out
}

fn redact_remote_image_paths_with_depth(text: &str, depth: usize) -> String {
    redact_remote_image_paths_with_style(text, MarkerStyle::Sha256, depth)
}

pub fn redact_remote_image_paths(text: &str) -> String {
    redact_remote_image_paths_with_depth(text, 0)
}

fn redact_path_portion_fail_closed(raw: &str, style: MarkerStyle, depth: usize) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(raw);
    }
    if raw.contains('#') {
        return redact_url_value_with_depth(raw, style, depth + 1);
    }
    let userinfo_redacted = redact_url_userinfo_deep(raw, style, true, depth);
    let mut cur = redact_remote_image_token_with_style(&userinfo_redacted, style, depth);
    let mut any_changed = cur != raw;
    if !cur.contains('%') {
        return cur;
    }
    for _ in 0..MAX_REDACT_DEPTH {
        if !cur.contains('%') {
            return if any_changed { cur } else { raw.to_string() };
        }
        let decoded = percent_decode_preserving_plus(&cur);
        if decoded == cur {
            return if any_changed { cur } else { raw.to_string() };
        }
        if contains_bearer_or_cookie_token(&decoded) {
            return style.format(&decoded);
        }
        let next = if decoded.contains('#') || decoded.contains('?') {
            redact_url_value_with_depth(&decoded, style, depth + 1)
        } else {
            let u = redact_url_userinfo_deep(&decoded, style, true, depth + 1);
            redact_remote_image_token_with_style(&u, style, depth + 1)
        };
        if next != decoded {
            any_changed = true;
            cur = next;
        } else {
            cur = decoded;
        }
    }
    if cur.contains('%') && percent_decode_preserving_plus(&cur) != cur {
        style.format(&cur)
    } else if any_changed {
        cur
    } else {
        raw.to_string()
    }
}

fn redact_url_value_with_depth(raw: &str, style: MarkerStyle, depth: usize) -> String {
    if depth >= MAX_REDACT_DEPTH || contains_bearer_or_cookie_token(raw) {
        return style.format(raw);
    }
    let (before_hash, opt_frag) = match raw.split_once('#') {
        Some((before, frag)) => (before, Some(frag)),
        None => (raw, None),
    };
    let redacted_head = if let Some((base, q)) = before_hash.split_once('?') {
        format!(
            "{}?{}",
            redact_path_portion_fail_closed(base, style, depth + 1),
            redact_query_string_with_depth(q, is_plain_query_boundary, style, depth + 1)
        )
    } else {
        redact_path_portion_fail_closed(before_hash, style, depth + 1)
    };
    match opt_frag {
        Some(frag) => {
            let r_frag = if style == MarkerStyle::Static {
                redact_static_fragment(frag, is_plain_query_boundary, depth)
            } else {
                redact_embedded_queries_with_depth(frag, is_plain_query_boundary, style, depth + 1)
            };
            format!("{redacted_head}#{r_frag}")
        }
        None => redacted_head,
    }
}

pub fn redact_url_value(raw: &str) -> String {
    redact_url_value_with_depth(raw, MarkerStyle::Static, 0)
}

pub fn redact_uri_path(uri: &http::Uri) -> String {
    let path = redact_path_portion_fail_closed(uri.path(), MarkerStyle::Static, 0);
    let Some(query) = uri.query() else {
        return path;
    };
    format!(
        "{path}?{}",
        redact_query_string_with_depth(query, is_plain_query_boundary, MarkerStyle::Static, 0)
    )
}

fn prefix_ends_with_sensitive_key(prefix: &str) -> bool {
    let trimmed = prefix.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let Some(before_sep) = trimmed.strip_suffix(['=', ':']) else {
        return false;
    };
    let key_slice = before_sep.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
    let token = key_slice
        .rsplit(|c: char| {
            c.is_whitespace()
                || matches!(
                    c,
                    '&' | ';' | ',' | '?' | '#' | '(' | '[' | '{' | '"' | '\''
                )
        })
        .next()
        .unwrap_or(key_slice);
    if token.is_empty() {
        return false;
    }
    let decoded = percent_decode_preserving_plus(token);
    is_sensitive_query_param(&decoded)
        || is_sensitive_json_key(&decoded)
        || is_sensitive_header_name(&decoded.to_ascii_lowercase())
}

pub fn redact_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        let val = if is_sensitive_header_name(&lower) {
            "[REDACTED]".to_string()
        } else if let Ok(raw) = value.to_str() {
            if contains_bearer_or_cookie_token(raw) {
                "[REDACTED]".to_string()
            } else if trim_json_prefix(raw).starts_with(['{', '[']) {
                redact_json_like_fail_closed_with_style(raw, MarkerStyle::Static, 0)
            } else if let Some(json_start) = find_prefixed_json_start(raw) {
                let prefix = &raw[..json_start];
                let u = redact_url_userinfo_deep(prefix, MarkerStyle::Static, true, 1);
                let q = redact_embedded_queries_with_depth(
                    &u,
                    is_plain_query_boundary,
                    MarkerStyle::Static,
                    1,
                );
                let prefix_redacted =
                    redact_remote_image_paths_with_style(&q, MarkerStyle::Static, 1);
                if prefix_ends_with_sensitive_key(prefix) {
                    if prefix_redacted.ends_with("[REDACTED]") {
                        prefix_redacted
                    } else {
                        format!("{prefix_redacted}[REDACTED]")
                    }
                } else {
                    let json_slice = trim_json_both(&raw[json_start..]);
                    if let Ok(val) = serde_json::from_str::<Value>(json_slice) {
                        let redacted_val =
                            redact_json_value_with_style(val, MarkerStyle::Static, 1);
                        match serde_json::to_string(&redacted_val) {
                            Ok(serialized) => format!("{prefix_redacted}{serialized}"),
                            Err(_) => "[REDACTED]".to_string(),
                        }
                    } else {
                        "[REDACTED]".to_string()
                    }
                }
            } else {
                let u = redact_url_userinfo_deep(raw, MarkerStyle::Static, true, 0);
                let q = redact_embedded_queries_with_depth(
                    &u,
                    is_plain_query_boundary,
                    MarkerStyle::Static,
                    0,
                );
                redact_remote_image_paths_with_style(&q, MarkerStyle::Static, 0)
            }
        } else {
            "[REDACTED]".to_string()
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

const MAX_PLAIN_KEY_SCAN_BYTES: usize = 256;

fn decode_plain_escape_char(
    text: &str,
    bytes: &[u8],
    i: &mut usize,
    decoded: &mut String,
) -> Option<()> {
    let esc = text[*i..].chars().next()?;
    *i += esc.len_utf8();
    match esc {
        '"' => decoded.push('"'),
        '\\' => decoded.push('\\'),
        '/' => decoded.push('/'),
        'b' => decoded.push('\u{0008}'),
        'f' => decoded.push('\u{000c}'),
        'n' => decoded.push('\n'),
        'r' => decoded.push('\r'),
        't' => decoded.push('\t'),
        'u' => {
            if let Some(code) = bytes.get(*i..*i + 4).and_then(parse_hex4_bytes) {
                *i += 4;
                if (0xD800..=0xDBFF).contains(&code)
                    && bytes.get(*i..*i + 2) == Some(b"\\u")
                    && let Some(low) = bytes.get(*i + 2..*i + 6).and_then(parse_hex4_bytes)
                    && (0xDC00..=0xDFFF).contains(&low)
                {
                    *i += 6;
                    let cp = 0x10000 + ((u32::from(code - 0xD800) << 10) | u32::from(low - 0xDC00));
                    decoded.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                } else {
                    decoded.push(char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}'));
                }
            } else {
                decoded.push('u');
            }
        }
        other => decoded.push(other),
    }
    Some(())
}

pub(crate) fn scan_plain_quoted_key(
    text: &str,
    quote_pos: usize,
    escaped: bool,
) -> Option<(usize, String)> {
    let bytes = text.as_bytes();
    let mut i = if escaped {
        quote_pos + 2
    } else {
        quote_pos + 1
    };
    let limit = bytes.len().min(i + MAX_PLAIN_KEY_SCAN_BYTES);
    let mut decoded = String::new();
    while i < limit {
        let b = bytes[i];
        if escaped {
            if b == b'\\' && bytes.get(i + 1) == Some(&b'"') {
                return Some((i + 2, decoded));
            }
            if b == b'"' || b == b'\n' || b == b'\r' {
                return None;
            }
        } else {
            if b == b'"' {
                return Some((i + 1, decoded));
            }
            if b == b'\n' || b == b'\r' {
                return None;
            }
        }
        if b == b'\\' {
            i += 1;
            decode_plain_escape_char(text, bytes, &mut i, &mut decoded)?;
            continue;
        }
        let ch = text[i..].chars().next()?;
        decoded.push(ch);
        i += ch.len_utf8();
    }
    None
}

pub(crate) fn scan_plain_structured_value_end(
    text: &str,
    val_start: usize,
    escaped_quote_mode: bool,
) -> usize {
    let bytes = text.as_bytes();
    let mut stack: Vec<u8> = Vec::new();
    let mut i = val_start;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            if bytes.get(i + 1) == Some(&b'"') {
                i += 2;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        if bytes.get(i + 1) == Some(&b'"') {
                            i += 2;
                            break;
                        }
                        i += 1;
                        if let Some(ch) = text[i..].chars().next() {
                            i += ch.len_utf8();
                        }
                        continue;
                    }
                    if bytes[i] == b'"' {
                        return i;
                    }
                    let Some(ch) = text[i..].chars().next() else {
                        break;
                    };
                    i += ch.len_utf8();
                }
                continue;
            }
            i += 1;
            if let Some(ch) = text[i..].chars().next() {
                i += ch.len_utf8();
            }
            continue;
        }
        if b == b'"' {
            if escaped_quote_mode {
                return i;
            }
            i += 1;
            while i < bytes.len() {
                if bytes[i] == b'\\' {
                    i += 1;
                    if let Some(ch) = text[i..].chars().next() {
                        i += ch.len_utf8();
                    }
                    continue;
                }
                if bytes[i] == b'"' {
                    i += 1;
                    break;
                }
                let Some(ch) = text[i..].chars().next() else {
                    break;
                };
                i += ch.len_utf8();
            }
            continue;
        }
        match b {
            b'{' => {
                stack.push(b'}');
                i += 1;
            }
            b'[' => {
                stack.push(b']');
                i += 1;
            }
            b'}' | b']' => {
                if stack.last() == Some(&b) {
                    stack.pop();
                    i += 1;
                    if stack.is_empty() {
                        return i;
                    }
                } else {
                    return bytes.len();
                }
            }
            _ => {
                let Some(ch) = text[i..].chars().next() else {
                    break;
                };
                i += ch.len_utf8();
            }
        }
    }
    bytes.len()
}

pub(crate) fn scan_plain_value_end(
    text: &str,
    val_start: usize,
    escaped_quote_mode: bool,
) -> usize {
    let bytes = text.as_bytes();
    if matches!(bytes.get(val_start), Some(b'{' | b'[')) {
        return scan_plain_structured_value_end(text, val_start, escaped_quote_mode);
    }
    if bytes.get(val_start) == Some(&b'"') {
        let mut i = val_start + 1;
        while i < bytes.len() {
            if bytes[i] == b'\\' {
                i += 1;
                if let Some(ch) = text[i..].chars().next() {
                    i += ch.len_utf8();
                }
                continue;
            }
            if bytes[i] == b'"' {
                return i + 1;
            }
            let Some(ch) = text[i..].chars().next() else {
                break;
            };
            i += ch.len_utf8();
        }
        return bytes.len();
    }
    if escaped_quote_mode
        && bytes.get(val_start) == Some(&b'\\')
        && bytes.get(val_start + 1) == Some(&b'"')
    {
        let mut i = val_start + 2;
        while i < bytes.len() {
            if bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'"') {
                return i + 2;
            }
            if bytes[i] == b'"' {
                return i;
            }
            let Some(ch) = text[i..].chars().next() else {
                break;
            };
            i += ch.len_utf8();
        }
        return bytes.len();
    }
    let mut i = val_start;
    while i < bytes.len() {
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        if ch.is_whitespace() || matches!(ch, ',' | '}' | ']' | '"') {
            break;
        }
        i += ch.len_utf8();
    }
    i
}

fn redact_plain_text_quoted_secrets(text: &str, style: MarkerStyle) -> String {
    if !text.contains('"') || !text.contains(':') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let is_escaped_quote = bytes[i] == b'\\' && bytes.get(i + 1) == Some(&b'"');
        let is_plain_quote = bytes[i] == b'"';
        if (is_escaped_quote || is_plain_quote)
            && let Some((after_key, key_decoded)) = scan_plain_quoted_key(text, i, is_escaped_quote)
        {
            let mut colon = after_key;
            while colon < bytes.len() && bytes[colon].is_ascii_whitespace() {
                colon += 1;
            }
            if bytes.get(colon) == Some(&b':') && is_sensitive_json_key(&key_decoded) {
                let mut val_start = colon + 1;
                while val_start < bytes.len() && bytes[val_start].is_ascii_whitespace() {
                    val_start += 1;
                }
                let val_end = scan_plain_value_end(text, val_start, is_escaped_quote);
                if val_end > val_start {
                    let val_slice = &text[val_start..val_end];
                    let unquoted = val_slice
                        .strip_prefix("\\\"")
                        .and_then(|s| s.strip_suffix("\\\""))
                        .or_else(|| {
                            val_slice
                                .strip_prefix('"')
                                .and_then(|s| s.strip_suffix('"'))
                        })
                        .unwrap_or(val_slice)
                        .trim();
                    let exempt_pwd = matches!(key_decoded.trim(), "PWD" | "OLDPWD")
                        && !is_sensitive_key_value(&key_decoded, unquoted);
                    if !exempt_pwd {
                        out.push_str(&text[i..val_start]);
                        let marker = style.format(val_slice);
                        if is_escaped_quote {
                            let _ = write!(out, "\\\"{marker}\\\"");
                        } else {
                            let _ = write!(out, "\"{marker}\"");
                        }
                        i = val_end;
                        continue;
                    }
                }
            }
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

pub(crate) fn trim_json_prefix(s: &str) -> &str {
    s.trim_start_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

pub(crate) fn trim_json_both(s: &str) -> &str {
    s.trim_matches(|c: char| c.is_whitespace() || c == '\u{feff}')
}

pub(crate) fn find_prefixed_json_start(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(mlen) = marker_len_at(text, i) {
            i += mlen;
            continue;
        }
        let b = bytes[i];
        if b == b'{' {
            let before = &text[..i];
            let before_trimmed =
                before.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            let after_raw = &text[i + 1..];
            let after = trim_json_prefix(after_raw);
            let after_is_unescaped_json = after.starts_with(['"', '{', '}']);
            let prefixed_kv =
                before_trimmed.ends_with([':', '=']) && !after_raw.starts_with("\\\"");
            if (after_is_unescaped_json || prefixed_kv)
                && (i == 0
                    || before.ends_with(|c: char| {
                        c.is_whitespace() || c == '\u{feff}' || matches!(c, ':' | '=' | '(' | ',')
                    }))
            {
                return Some(i);
            }
        } else if b == b'[' {
            let before = &text[..i];
            let before_trimmed =
                before.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            let after = trim_json_prefix(&text[i + 1..]);
            let after_is_json_arr = after.starts_with(['"', '{', '}', '[', ']'])
                || after.starts_with(|c: char| c.is_ascii_digit() || c == '-')
                || after.starts_with("true")
                || after.starts_with("false")
                || after.starts_with("null");
            if after_is_json_arr
                && (before_trimmed.is_empty() || before_trimmed.ends_with([':', '=']))
            {
                return Some(i);
            }
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
    None
}

fn redact_json_value_with_style(val: Value, style: MarkerStyle, depth: usize) -> Value {
    if depth >= MAX_REDACT_DEPTH {
        let serialized = serde_json::to_string(&val).unwrap_or_default();
        return Value::String(style.format(&serialized));
    }
    match val {
        Value::Object(map) => {
            let mut out = Map::new();
            let mut next_suffix: HashMap<String, usize> = HashMap::new();
            for (k, v) in map {
                let mut safe_key = redact_json_key_for_display_with_depth(&k, depth + 1);
                if out.contains_key(&safe_key) {
                    let base = safe_key;
                    let counter = next_suffix.entry(base.clone()).or_insert(2);
                    loop {
                        let candidate = format!("{base}#{}", *counter);
                        *counter += 1;
                        if !out.contains_key(&candidate) {
                            safe_key = candidate;
                            break;
                        }
                    }
                }
                let key_sensitive = match &v {
                    Value::String(s) if matches!(k.trim(), "PWD" | "OLDPWD") => {
                        is_sensitive_key_value(&k, s.trim())
                    }
                    _ => is_sensitive_json_key(&k),
                };
                if key_sensitive {
                    if let Value::String(ref s) = v
                        && (s == "[REDACTED]" || is_exact_redacted_marker(s))
                    {
                        out.insert(safe_key, v);
                    } else {
                        let serialized = serde_json::to_string(&v).unwrap_or_default();
                        out.insert(safe_key, Value::String(style.format(&serialized)));
                    }
                } else {
                    out.insert(safe_key, redact_json_value_with_style(v, style, depth + 1));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| redact_json_value_with_style(item, style, depth + 1))
                .collect(),
        ),
        Value::String(s) => Value::String(redact_text_secrets_untruncated_with_style(
            &s,
            is_json_string_query_boundary,
            style,
            depth + 1,
        )),
        other => other,
    }
}

fn redact_json_like_fail_closed_with_style(text: &str, style: MarkerStyle, depth: usize) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(text);
    }
    let trimmed = trim_json_both(text);
    match serde_json::from_str::<Value>(trimmed) {
        Ok(val) => {
            let redacted = redact_json_value_with_style(val, style, depth);
            serde_json::to_string(&redacted).unwrap_or_else(|_| style.format(text))
        }
        Err(_) => style.format(text),
    }
}

fn redact_text_secrets_untruncated_with_style(
    text: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return style.format(text);
    }
    let trimmed_start = trim_json_prefix(text);
    if marker_len_at(trimmed_start, 0) == Some(trimmed_start.trim_end().len()) {
        return text.to_string();
    }
    if trimmed_start.starts_with(['{', '[']) {
        return redact_json_like_fail_closed_with_style(text, style, depth);
    }
    if let Some(json_start) = find_prefixed_json_start(text) {
        let json_slice = trim_json_both(&text[json_start..]);
        if let Ok(val) = serde_json::from_str::<Value>(json_slice) {
            let prefix_redacted = redact_plain_segments_with_style(
                &text[..json_start],
                is_boundary,
                style,
                depth + 1,
            );
            let redacted_val = redact_json_value_with_style(val, style, depth + 1);
            if let Ok(serialized) = serde_json::to_string(&redacted_val) {
                return format!("{prefix_redacted}{serialized}");
            }
        }
        return style.format(text);
    }
    redact_plain_segments_with_style(text, is_boundary, style, depth)
}

fn redact_plain_segments_with_style(
    text: &str,
    is_boundary: fn(char) -> bool,
    style: MarkerStyle,
    depth: usize,
) -> String {
    let quoted_redacted = redact_plain_text_quoted_secrets(text, style);
    let userinfo_redacted = redact_url_userinfo_deep(&quoted_redacted, style, false, depth);
    let query_redacted =
        redact_embedded_queries_with_depth(&userinfo_redacted, is_boundary, style, depth);
    let remote_redacted = redact_remote_image_paths_with_style(&query_redacted, style, depth);
    let extra_spans = spans::scan_plain_text_spans(&remote_redacted);
    let masked = spans::apply_markers(&remote_redacted, &extra_spans, style);
    if !spans::scan_plain_text_spans(&masked).is_empty()
        || spans::detect_obfuscated_plain_secret(&masked).is_some()
    {
        return style.format(text);
    }
    masked
}

fn redact_text_secrets_untruncated_with_depth(
    text: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
    redact_text_secrets_untruncated_with_style(text, is_boundary, MarkerStyle::Sha256, depth)
}

pub fn redact_text_secrets_untruncated_json(text: &str) -> String {
    redact_text_secrets_untruncated_with_depth(text, is_json_string_query_boundary, 0)
}

pub fn redact_location_preview(raw: &str) -> String {
    let cleaned = raw.replace('\0', "");
    let trimmed = trim_json_prefix(&cleaned);
    let out = if trimmed.starts_with(['{', '[']) || find_prefixed_json_start(&cleaned).is_some() {
        redact_text_secrets_untruncated_with_depth(&cleaned, is_plain_query_boundary, 0)
    } else if contains_bearer_scheme(&cleaned)
        || cleaned.to_ascii_lowercase().contains("codeden_token_")
    {
        redacted_marker(&cleaned)
    } else {
        let quoted_redacted = redact_plain_text_quoted_secrets(&cleaned, MarkerStyle::Sha256);
        let userinfo_redacted =
            redact_url_userinfo_deep(&quoted_redacted, MarkerStyle::Sha256, true, 0);
        let query_redacted = redact_embedded_queries_with_depth(
            &userinfo_redacted,
            is_plain_query_boundary,
            MarkerStyle::Sha256,
            0,
        );
        redact_remote_image_paths_with_depth(&query_redacted, 0)
    };
    truncate_preview(&out, DEFAULT_PREVIEW_LIMIT)
}

pub fn redact_sensitive_text(text: &str) -> String {
    truncate_preview(
        &redact_text_secrets_untruncated_with_depth(text, is_plain_query_boundary, 0),
        DEFAULT_PREVIEW_LIMIT,
    )
}

pub fn redact_sensitive_text_untruncated(text: &str) -> String {
    redact_text_secrets_untruncated_with_depth(text, is_plain_query_boundary, 0)
}

pub fn format_bytes_preview(bytes: &[u8]) -> String {
    if bytes.is_empty() {
        return "<empty>".to_string();
    }
    match std::str::from_utf8(bytes) {
        Ok(s) => redact_sensitive_text(s),
        Err(_) => format!("<{} bytes sha256:{}>", bytes.len(), sha256_short_hex(bytes)),
    }
}

pub fn redact_header_preview(name: &str, value: &str) -> String {
    let cleaned = value.replace('\0', "");
    if is_sensitive_header_name(name) {
        return redacted_marker(&cleaned);
    }
    if name.eq_ignore_ascii_case("location") || name.eq_ignore_ascii_case("referer") {
        return redact_location_preview(&cleaned);
    }
    redact_sensitive_text(&cleaned)
}

pub fn push_json_escaped_str(s: &str, out: &mut String) {
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{0008}' => out.push_str("\\b"),
            '\u{000c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

fn segment_marks_children_sensitive(seg: &str) -> bool {
    let trimmed = seg.trim();
    !(trimmed.contains("://") || (trimmed.contains('?') && trimmed.contains('=')))
        && is_sensitive_json_key(trimmed)
}

enum JsonPathSegment<'a> {
    Root,
    Dot(&'a str),
    BracketQuoted {
        decoded: String,
    },
    BracketOther {
        raw: &'a str,
        inner: Option<&'a str>,
    },
    Bare(&'a str),
}

fn parse_hex4_bytes(bytes: &[u8]) -> Option<u16> {
    if bytes.len() < 4 {
        return None;
    }
    let mut val = 0u16;
    for &b in &bytes[..4] {
        val = (val << 4) | u16::from(hex_val(b)?);
    }
    Some(val)
}

fn scan_json_quoted_or_eof(text: &str, start: usize) -> (usize, bool, String) {
    let bytes = text.as_bytes();
    if bytes.get(start) != Some(&b'"') {
        return (start, false, String::new());
    }
    let mut i = start + 1;
    let mut out = String::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return (i + 1, true, out);
        }
        if b == b'\\' {
            i += 1;
            let Some(esc) = text[i..].chars().next() else {
                break;
            };
            i += esc.len_utf8();
            match esc {
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                '/' => out.push('/'),
                'b' => out.push('\u{0008}'),
                'f' => out.push('\u{000c}'),
                'n' => out.push('\n'),
                'r' => out.push('\r'),
                't' => out.push('\t'),
                'u' => {
                    if let Some(code) = bytes.get(i..i + 4).and_then(parse_hex4_bytes) {
                        i += 4;
                        if (0xD800..=0xDBFF).contains(&code)
                            && bytes.get(i..i + 2) == Some(b"\\u")
                            && let Some(low) = bytes.get(i + 2..i + 6).and_then(parse_hex4_bytes)
                            && (0xDC00..=0xDFFF).contains(&low)
                        {
                            i += 6;
                            let cp = 0x10000
                                + ((u32::from(code - 0xD800) << 10) | u32::from(low - 0xDC00));
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        } else {
                            out.push(char::from_u32(u32::from(code)).unwrap_or('\u{FFFD}'));
                        }
                    }
                }
                other => out.push(other),
            }
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    (bytes.len(), false, out)
}

fn walk_json_path_segments<'a>(path: &'a str, mut visit: impl FnMut(JsonPathSegment<'a>)) {
    let bytes = path.as_bytes();
    let mut i = 0;
    if bytes.first() == Some(&b'$') {
        visit(JsonPathSegment::Root);
        i = 1;
    }
    while i < bytes.len() {
        if bytes[i] == b'.' {
            i += 1;
            let seg_start = i;
            while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'[' {
                i += 1;
            }
            visit(JsonPathSegment::Dot(&path[seg_start..i]));
            continue;
        }
        if bytes[i] == b'[' {
            if bytes.get(i + 1) == Some(&b'"') {
                let (end_quote, closed, seg) = scan_json_quoted_or_eof(path, i + 1);
                if closed && bytes.get(end_quote) == Some(&b']') {
                    visit(JsonPathSegment::BracketQuoted { decoded: seg });
                    i = end_quote + 1;
                    continue;
                }
            }
            let start = i;
            i += 1;
            while i < bytes.len() && bytes[i] != b']' {
                i += 1;
            }
            if i < bytes.len() {
                i += 1;
            }
            let raw = &path[start..i];
            let inner = raw.strip_prefix('[').and_then(|s| s.strip_suffix(']'));
            visit(JsonPathSegment::BracketOther { raw, inner });
            continue;
        }
        let seg_start = i;
        while i < bytes.len() && bytes[i] != b'.' && bytes[i] != b'[' {
            i += 1;
        }
        visit(JsonPathSegment::Bare(&path[seg_start..i]));
    }
}

fn segment_is_sensitive(segment: &JsonPathSegment<'_>, final_direct: bool) -> bool {
    match segment {
        JsonPathSegment::Root => false,
        JsonPathSegment::Dot(seg) | JsonPathSegment::Bare(seg) => {
            !seg.is_empty()
                && if final_direct {
                    is_sensitive_json_key(seg)
                } else {
                    segment_marks_children_sensitive(seg)
                }
        }
        JsonPathSegment::BracketQuoted { decoded } => {
            !decoded.is_empty()
                && if final_direct {
                    is_sensitive_json_key(decoded)
                } else {
                    segment_marks_children_sensitive(decoded)
                }
        }
        JsonPathSegment::BracketOther { raw, inner } => {
            let candidate = inner.unwrap_or(raw);
            !candidate.is_empty()
                && candidate != "*"
                && !candidate.bytes().all(|b| b.is_ascii_digit())
                && if final_direct {
                    is_sensitive_json_key(candidate)
                } else {
                    segment_marks_children_sensitive(candidate)
                }
        }
    }
}

pub fn path_taints_children(path: &str) -> bool {
    let mut tainted = false;
    walk_json_path_segments(path, |segment| {
        if !tainted && segment_is_sensitive(&segment, false) {
            tainted = true;
        }
    });
    tainted
}

pub fn path_has_sensitive_segment(path: &str) -> bool {
    let mut segments = Vec::new();
    walk_json_path_segments(path, |segment| segments.push(segment));
    let total = segments.len();
    segments
        .iter()
        .enumerate()
        .any(|(idx, segment)| segment_is_sensitive(segment, idx + 1 == total))
}

fn redact_json_key_for_display_with_depth(key: &str, depth: usize) -> String {
    redact_text_secrets_untruncated_with_depth(key, is_json_string_query_boundary, depth)
}

pub fn redact_json_key_for_display(key: &str) -> String {
    redact_json_key_for_display_with_depth(key, 0)
}

pub fn redact_json_path_for_display(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    let mut under_sensitive = false;
    walk_json_path_segments(path, |segment| match segment {
        JsonPathSegment::Root => out.push('$'),
        JsonPathSegment::Dot(seg) => {
            if seg.is_empty() {
                out.push('.');
            } else if under_sensitive {
                out.push('[');
                push_json_escaped_str(&redacted_marker(seg), &mut out);
                out.push(']');
            } else {
                out.push('.');
                out.push_str(&redact_json_key_for_display(seg));
                if segment_marks_children_sensitive(seg) {
                    under_sensitive = true;
                }
            }
        }
        JsonPathSegment::BracketQuoted { decoded } => {
            let inner = if under_sensitive {
                redacted_marker(&decoded)
            } else {
                redact_json_key_for_display(&decoded)
            };
            if !under_sensitive && segment_marks_children_sensitive(&decoded) {
                under_sensitive = true;
            }
            out.push('[');
            push_json_escaped_str(&inner, &mut out);
            out.push(']');
        }
        JsonPathSegment::BracketOther { raw, inner } => {
            if let Some(inner_text) = inner
                && !inner_text.is_empty()
                && (inner_text == "*" || inner_text.bytes().all(|b| b.is_ascii_digit()))
            {
                out.push_str(raw);
            } else if under_sensitive {
                out.push('[');
                push_json_escaped_str(&redacted_marker(inner.unwrap_or(raw)), &mut out);
                out.push(']');
            } else {
                let candidate = inner.unwrap_or(raw);
                if let Some(inner_text) = inner {
                    out.push('[');
                    out.push_str(&redact_json_key_for_display(inner_text));
                    out.push(']');
                } else {
                    out.push_str(&redact_json_key_for_display(raw));
                }
                if segment_marks_children_sensitive(candidate) {
                    under_sensitive = true;
                }
            }
        }
        JsonPathSegment::Bare(seg) => {
            if under_sensitive {
                out.push('[');
                push_json_escaped_str(&redacted_marker(seg), &mut out);
                out.push(']');
            } else {
                out.push_str(&redact_json_key_for_display(seg));
                if segment_marks_children_sensitive(seg) {
                    under_sensitive = true;
                }
            }
        }
    });
    out
}

pub fn format_raw_number_preview_str(path: &str, raw: &str) -> String {
    if path_has_sensitive_segment(path) {
        return redacted_marker(raw);
    }
    truncate_preview(raw, DEFAULT_PREVIEW_LIMIT)
}

pub(crate) const MAX_PERSISTENCE_INSPECT_BYTES: usize = 1024 * 1024;
pub(crate) const MAX_PERSISTENCE_JSON_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SecretVerdict {
    Clean,
    Sensitive { reason: &'static str },
    Indeterminate { reason: &'static str },
}

pub(crate) fn contains_lone_surrogate_escape(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i + 5 < bytes.len() {
        if bytes[i] == b'\\'
            && bytes[i + 1] == b'u'
            && let Some(code) = bytes.get(i + 2..i + 6).and_then(parse_hex4_bytes)
        {
            if (0xD800..=0xDBFF).contains(&code) {
                let has_low = bytes.get(i + 6..i + 8) == Some(b"\\u")
                    && bytes
                        .get(i + 8..i + 12)
                        .and_then(parse_hex4_bytes)
                        .is_some_and(|low| (0xDC00..=0xDFFF).contains(&low));
                if !has_low {
                    return true;
                }
                i += 12;
                continue;
            }
            if (0xDC00..=0xDFFF).contains(&code) {
                return true;
            }
            i += 6;
            continue;
        }
        i += 1;
    }
    false
}

pub(crate) fn looks_like_json_root_start(trimmed: &str) -> bool {
    if trimmed.starts_with('{') {
        return true;
    }
    if let Some(after_bracket) = trimmed.strip_prefix('[') {
        let after = trim_json_prefix(after_bracket);
        return after.starts_with(['{', '"', '[']);
    }
    false
}

fn classify_json_error(err: &serde_json::Error, input: &str) -> &'static str {
    let msg = err.to_string();
    let lower = msg.to_ascii_lowercase();
    if lower.contains("surrogate") || contains_lone_surrogate_escape(input) {
        "lone_surrogate"
    } else if lower.contains("recursion") {
        "json_nesting_exceeded"
    } else {
        "json_parse_error"
    }
}

fn inspect_plain_text_segment(text: &str) -> SecretVerdict {
    spans::verdict_from_plain_text_scan(text)
}

fn inspect_json_value(val: &Value, depth: usize) -> SecretVerdict {
    if depth > MAX_PERSISTENCE_JSON_DEPTH {
        return SecretVerdict::Indeterminate {
            reason: "json_nesting_exceeded",
        };
    }
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let key_verdict = inspect_text_inner(k, depth + 1);
                if key_verdict != SecretVerdict::Clean {
                    return key_verdict;
                }
                if is_sensitive_key(k) {
                    let has_secret_value = match v {
                        Value::Null | Value::Bool(_) => false,
                        Value::String(s) => {
                            let trimmed = s.trim();
                            !trimmed.is_empty()
                                && trimmed != "[REDACTED]"
                                && !is_exact_redacted_marker(trimmed)
                                && is_sensitive_key_value(k, trimmed)
                        }
                        Value::Number(n) => {
                            !(n.is_u64()
                                && spans::is_numeric_token_count_key_value(k, &n.to_string()))
                        }
                        Value::Array(arr) => !arr.is_empty(),
                        Value::Object(obj) => !obj.is_empty(),
                    };
                    if has_secret_value {
                        let reason = if spans::is_debug_endpoint_key(k) {
                            "debug_endpoint"
                        } else {
                            "sensitive_json_key"
                        };
                        return SecretVerdict::Sensitive { reason };
                    }
                }
                let val_verdict = inspect_json_value(v, depth + 1);
                if val_verdict != SecretVerdict::Clean {
                    return val_verdict;
                }
            }
            SecretVerdict::Clean
        }
        Value::Array(items) => {
            for item in items {
                let item_verdict = inspect_json_value(item, depth + 1);
                if item_verdict != SecretVerdict::Clean {
                    return item_verdict;
                }
            }
            SecretVerdict::Clean
        }
        Value::String(s) => inspect_text_inner(s, depth + 1),
        Value::Null | Value::Bool(_) | Value::Number(_) => SecretVerdict::Clean,
    }
}

fn inspect_text_inner(text: &str, depth: usize) -> SecretVerdict {
    if depth > MAX_PERSISTENCE_JSON_DEPTH {
        return SecretVerdict::Indeterminate {
            reason: "json_nesting_exceeded",
        };
    }
    if text.len() > MAX_PERSISTENCE_INSPECT_BYTES {
        return SecretVerdict::Indeterminate {
            reason: "input_size_exceeded",
        };
    }
    if text.is_empty() {
        return SecretVerdict::Clean;
    }
    let trimmed_start = trim_json_prefix(text);
    if marker_len_at(trimmed_start, 0) == Some(trimmed_start.trim_end().len()) {
        return SecretVerdict::Clean;
    }
    if looks_like_json_root_start(trimmed_start) {
        let trimmed = trim_json_both(text);
        return match serde_json::from_str::<Value>(trimmed) {
            Ok(val) => inspect_json_value(&val, depth + 1),
            Err(err) => SecretVerdict::Indeterminate {
                reason: classify_json_error(&err, trimmed),
            },
        };
    }
    if let Some(json_start) = find_prefixed_json_start(text)
        && json_start > 0
    {
        let prefix = &text[..json_start];
        let prefix_verdict = inspect_plain_text_segment(prefix);
        if prefix_verdict != SecretVerdict::Clean {
            return prefix_verdict;
        }
        let json_slice = trim_json_both(&text[json_start..]);
        let parsed = match serde_json::from_str::<Value>(json_slice) {
            Ok(val) => val,
            Err(err) => {
                return SecretVerdict::Indeterminate {
                    reason: classify_json_error(&err, json_slice),
                };
            }
        };
        if prefix_ends_with_sensitive_key(prefix) {
            let trimmed_prefix =
                prefix.trim_end_matches(|c: char| c.is_whitespace() || c == '\u{feff}');
            if let Some(before_sep) = trimmed_prefix.strip_suffix(['=', ':']) {
                let key_tok = before_sep
                    .trim_end()
                    .rsplit(|c: char| c.is_whitespace() || matches!(c, '&' | ';' | ',' | '?' | '#'))
                    .next()
                    .unwrap_or("");
                if is_sensitive_key(key_tok) {
                    return SecretVerdict::Sensitive {
                        reason: "sensitive_prefixed_json_key",
                    };
                }
            }
        }
        return inspect_json_value(&parsed, depth + 1);
    }
    inspect_plain_text_segment(text)
}

pub fn inspect_text_for_persistence(text: &str) -> SecretVerdict {
    inspect_text_inner(text, 0)
}

pub fn inspect_chat_markdown_for_persistence(text: &str) -> SecretVerdict {
    let verdict = inspect_text_for_persistence(text);
    if verdict
        != (SecretVerdict::Indeterminate {
            reason: "json_parse_error",
        })
    {
        return verdict;
    }

    let mut remaining = text;
    while let Some(start) = find_prefixed_json_start(remaining) {
        let mut values =
            serde_json::Deserializer::from_str(&remaining[start..]).into_iter::<Value>();
        if !matches!(values.next(), Some(Ok(Value::Object(_) | Value::Array(_)))) {
            return verdict;
        }
        let (segment, suffix) = remaining.split_at(start + values.byte_offset());
        let segment_verdict = inspect_text_for_persistence(segment);
        if segment_verdict != SecretVerdict::Clean {
            return segment_verdict;
        }
        remaining = suffix;
    }
    inspect_text_for_persistence(remaining)
}

pub fn inspect_json_for_persistence(text: &str) -> SecretVerdict {
    if text.len() > MAX_PERSISTENCE_INSPECT_BYTES {
        return SecretVerdict::Indeterminate {
            reason: "input_size_exceeded",
        };
    }
    let trimmed = trim_json_both(text);
    if trimmed.is_empty() {
        return SecretVerdict::Indeterminate {
            reason: "json_parse_error",
        };
    }
    match serde_json::from_str::<Value>(trimmed) {
        Ok(val) => inspect_json_value(&val, 0),
        Err(err) => SecretVerdict::Indeterminate {
            reason: classify_json_error(&err, trimmed),
        },
    }
}

/// Checks whether `text` passes persistence secret inspection without sensitive findings.
pub fn inspect_text_clean(text: &str) -> Result<(), SecretVerdict> {
    match inspect_chat_markdown_for_persistence(text) {
        SecretVerdict::Clean => Ok(()),
        verdict => Err(verdict),
    }
}

pub fn inspect_plain_text_clean(text: &str) -> Result<(), SecretVerdict> {
    match spans::verdict_from_plain_text_scan(text) {
        SecretVerdict::Clean => Ok(()),
        verdict => Err(verdict),
    }
}

/// Compile-time redacted text wrapper guaranteed to pass `inspect_text_clean`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RedactedText(String);

impl RedactedText {
    pub fn redact(raw: &str) -> Self {
        redact_spans(raw, MarkerStyle::Sha256)
    }

    pub fn redact_with_style(raw: &str, style: MarkerStyle) -> Self {
        redact_spans(raw, style)
    }

    pub fn whole(raw: &str) -> Self {
        Self(redacted_marker(raw))
    }

    pub(crate) fn whole_with_style(raw: &str, style: MarkerStyle) -> Self {
        Self(style.format(raw))
    }

    pub(crate) fn from_masked(masked: String) -> Self {
        Self(masked)
    }

    /// Constructs a `RedactedText` only when `raw` already passes `inspect_text_clean`.
    pub fn try_from_clean(raw: &str) -> Result<Self, SecretVerdict> {
        inspect_text_clean(raw)?;
        Ok(Self(raw.to_string()))
    }

    /// Returns the clean redacted string slice.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Consumes the wrapper and returns the inner redacted `String`.
    pub fn into_inner(self) -> String {
        self.0
    }

    /// Returns the UTF-8 byte length of the redacted text.
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// Returns `true` when the redacted text is empty.
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use http::header::HeaderValue;

    use super::*;

    #[test]
    fn chat_markdown_checks_each_json_document_and_surrounding_text() {
        let safe = "Result:\n```json\n{\"count\":2}\n```\nValidated with {\"total\":2} records.";
        assert_eq!(
            inspect_chat_markdown_for_persistence(safe),
            SecretVerdict::Clean
        );
        for unsafe_text in [
            r#"Report {"token":"test-only-value"} rest."#,
            r#"Report {"count":2}, authorization: {"field":"test-only-value"} rest."#,
            r#"Report {"count":2}. Bearer test_only_credential"#,
            r#"Report {"count":2}. Malformed {"next":"unfinished"#,
        ] {
            assert_ne!(
                inspect_chat_markdown_for_persistence(unsafe_text),
                SecretVerdict::Clean,
                "{unsafe_text}"
            );
        }
    }

    #[test]
    fn redacts_percent_encoded_and_case_insensitive_location_params() {
        let raw = "/callback?safe=ok&%74oken=RAW_TOK&Code=AUTH_CODE&Ticket=WS_TKT&PASSWORD=PW&Secret=SEC&Key=K";
        let preview = redact_location_preview(raw);
        for secret in ["RAW_TOK", "AUTH_CODE", "WS_TKT", "PW", "SEC", "=K"] {
            assert!(!preview.contains(secret), "leaked {secret} in {preview}");
        }
        assert!(preview.contains("safe=ok"));
        assert!(preview.contains("[REDACTED sha256:"));
    }

    #[test]
    fn redacts_percent_encoded_secret_queries_in_plain_text_and_json_strings() {
        let plain = "redirect to https://cb.example/hook?ok=1&%68ub.verify_token=WA_VERIFY&%61ccess_token=ACC_TOK&api_key=AK_1&authorization=AUTH_1";
        let redacted_plain = redact_sensitive_text(plain);
        for secret in ["WA_VERIFY", "ACC_TOK", "AK_1", "AUTH_1"] {
            assert!(
                !redacted_plain.contains(secret),
                "leaked {secret} in {redacted_plain}"
            );
        }
        assert!(redacted_plain.contains("ok=1"));

        let json_payload = r#"{
            "a_safe": "visible",
            "message": "check /ws?%74icket=TKT_VAL&%70assword=PW_VAL",
            "apiKey": "ak_1",
            "token": "tok_1",
            "secret": "sec_1",
            "password": "pw_1",
            "ticket": "tkt_1",
            "value": "val_1",
            "key": "k_1"
        }"#;
        let preview = redact_sensitive_text(json_payload);
        for secret in [
            "TKT_VAL", "PW_VAL", "ak_1", "tok_1", "sec_1", "pw_1", "tkt_1", "val_1", "k_1",
        ] {
            assert!(!preview.contains(secret), "leaked {secret} in {preview}");
        }
        assert!(preview.contains("visible"));
    }

    #[test]
    fn redacts_query_values_containing_parens_brackets_braces_and_apostrophes() {
        let plain = "https://cb.example/hook?token=sec)ret]val}tail&ok=1";
        let redacted_plain = redact_sensitive_text(plain);
        for leak in ["sec)", "ret]", "val}", "tail"] {
            assert!(
                !redacted_plain.contains(leak),
                "leaked {leak} in {redacted_plain}"
            );
        }
        assert!(redacted_plain.contains("ok=1"));

        let apos_plain = "https://cb.example/hook?token=sec'ret_tail&ok=1";
        let redacted_apos = redact_sensitive_text(apos_plain);
        for leak in ["sec'", "ret_tail"] {
            assert!(
                !redacted_apos.contains(leak),
                "leaked {leak} in {redacted_apos}"
            );
        }
        assert!(redacted_apos.contains("ok=1"));
    }

    #[test]
    fn redacts_single_quoted_keys_urls_and_fragment_queries() {
        for input in [
            "err: 'key=mysecret'",
            "url: 'https://host/cb?key=mysecret'",
            "https://host/cb?token=sec'ret_tail&ok=1",
            "https://host/cb?a=1#ticket=mysecret",
        ] {
            let out = redact_sensitive_text(input);
            for leak in ["mysecret", "sec'ret_tail", "ret_tail"] {
                assert!(!out.contains(leak), "leaked {leak} in {out} from {input}");
            }
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing redaction marker in {out} from {input}"
            );
        }
    }

    #[test]
    fn redacts_nested_queries_encoded_keys_commas_and_delimiters() {
        let cases = [
            (
                "https://host/cb?key%20=SECRET_SPACE&ok=1",
                &["SECRET_SPACE"][..],
            ),
            (
                "https://host/cb?redirect=https://example.test/cb?token=SECRET_NESTED&ok=1",
                &["SECRET_NESTED"][..],
            ),
            (
                "https://host/cb?redirect=https%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DSECRET_ENC",
                &["SECRET_ENC"][..],
            ),
            (
                "api_key=part_secret,tail_secret",
                &["part_secret", "tail_secret"][..],
            ),
            (
                "https://host/cb?a=1;token=sec_semi_url",
                &["sec_semi_url"][..],
            ),
            (
                "https://host/cb?a=1,code=sec_comma_url",
                &["sec_comma_url"][..],
            ),
            ("a=1;key=sec_semi_bare", &["sec_semi_bare"][..]),
            ("a=1,code=sec_comma_bare", &["sec_comma_bare"][..]),
            (
                "https://host/cb?token=part_q?tail_q&ok=1",
                &["part_q", "tail_q"][..],
            ),
            (
                "https://host/cb?a=1#ticket=mysecret_frag",
                &["mysecret_frag"][..],
            ),
            ("`key=sec_bt`", &["sec_bt"][..]),
            ("<key=sec_lt", &["sec_lt"][..]),
            ("err:key=sec_colon", &["sec_colon"][..]),
        ];
        for (input, forbidden) in cases {
            let plain_out = redact_sensitive_text(input);
            for leak in forbidden {
                assert!(
                    !plain_out.contains(leak),
                    "plain leaked {leak} in {plain_out} from {input}"
                );
            }
            assert!(
                plain_out.contains("[REDACTED sha256:"),
                "plain missing redaction marker in {plain_out} from {input}"
            );
        }
    }

    #[test]
    fn redacts_nested_comma_semicolon_values_and_deep_nesting_fail_closed() {
        let cases = [
            (
                "https://host/cb?a=1,token=part_c,tail_c",
                &["part_c", "tail_c"][..],
            ),
            (
                "https://host/cb?a=1;token=part_s;tail_s",
                &["part_s", "tail_s"][..],
            ),
            (
                "https://host/cb?redirect=https://example.test/cb?token=part_r,tail_r",
                &["part_r", "tail_r"][..],
            ),
            (
                "https://host/cb?redirect=https://example.test/cb?token=SECRET_RN,next=1",
                &["SECRET_RN"][..],
            ),
            (
                "https://h/cb?a=1?b=1?c=1?d=1?e=1?f=1?g=1?h=1?i=1?token=SECRET_DEEP",
                &["SECRET_DEEP"][..],
            ),
        ];
        for (input, forbidden) in cases {
            let plain_out = redact_sensitive_text(input);
            for leak in forbidden {
                assert!(
                    !plain_out.contains(leak),
                    "plain leaked {leak} in {plain_out} from {input}"
                );
            }
            assert!(
                plain_out.contains("[REDACTED sha256:"),
                "plain missing redaction marker in {plain_out} from {input}"
            );
        }
    }

    #[test]
    fn redacts_bracketed_non_ascii_and_multi_encoded_queries() {
        let cases = [
            (
                "https://example.test/?token[]=SECRET_BRK",
                &["SECRET_BRK"][..],
            ),
            (
                "https://example.test/?user[token]=SECRET_UT",
                &["SECRET_UT"][..],
            ),
            (
                "https://example.test/?user[key]=SECRET_UK",
                &["SECRET_UK"][..],
            ),
            ("https://example.test/?key[]=SECRET_KB", &["SECRET_KB"][..]),
            ("https://example.test/?code[]=SECRET_CB", &["SECRET_CB"][..]),
            (
                "https://example.test/?token%5B%5D=SECRET_PCT",
                &["SECRET_PCT"][..],
            ),
            (
                "https://example.test/?tokenü=SECRET_UML",
                &["SECRET_UML"][..],
            ),
            (
                "https://example.test/?token%3DSECRET_EQ",
                &["SECRET_EQ"][..],
            ),
            (
                "https://example.test/?redirect=https%253A%252F%252Fh%252Fcb%253Ftoken%253DSECRET_2X",
                &["SECRET_2X"][..],
            ),
            (
                "https://example.test/?redirect=https%2525252525252525253A%2525252525252525252F%2525252525252525252Fh%2525252525252525252Fcb%2525252525252525253Ftoken%2525252525252525253DSECRET_10X",
                &["SECRET_10X"][..],
            ),
            (
                "https://example.test/?token%2525252525252525253DSECRET_10X_DIR",
                &["SECRET_10X_DIR"][..],
            ),
        ];
        for (input, forbidden) in cases {
            let plain_out = redact_sensitive_text(input);
            for leak in forbidden {
                assert!(
                    !plain_out.contains(leak),
                    "plain leaked {leak} in {plain_out} from {input}"
                );
            }
            assert!(
                plain_out.contains("[REDACTED sha256:"),
                "plain missing redaction marker in {plain_out} from {input}"
            );
        }

        assert_eq!(
            redact_sensitive_text("https://example.test/?monkey=VISIBLE&ok=1"),
            "https://example.test/?monkey=VISIBLE&ok=1"
        );
        assert_eq!(redact_sensitive_text("100%25 ok"), "100%25 ok");
        assert_eq!(
            redact_sensitive_text("https://example.test/?a=1,b=100%25"),
            "https://example.test/?a=1,b=100%25"
        );
    }

    #[test]
    fn redacts_delimited_percent_values_and_encoded_assignments_in_keys() {
        let cases = [
            (
                "https://example.test/?a=1,token=part,100%25",
                &["part", "100%25"][..],
            ),
            (
                "https://example.test/?a=1;token=part;100%25",
                &["part", "100%25"][..],
            ),
            (
                "https://example.test/?redirect%3Dhttps%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DSECRET=ignored",
                &["SECRET", "redirect%3D"][..],
            ),
            (
                "https://example.test/?token%3DSEC1=SEC2",
                &["SEC1", "SEC2"][..],
            ),
            (
                "https://example.test/?%2563ode%253DSEC1=SEC2",
                &["SEC1", "SEC2"][..],
            ),
            (
                "https://example.test/?a=1,token=part,%252525252525252525tail",
                &["part", "tail", "%25"][..],
            ),
            (
                "https://example.test/?a=1,%252525252525252525tail",
                &["tail", "%25"][..],
            ),
        ];
        for (input, forbidden) in cases {
            let plain_out = redact_sensitive_text(input);
            for leak in forbidden {
                assert!(
                    !plain_out.contains(leak),
                    "plain leaked {leak} in {plain_out} from {input}"
                );
            }
            assert!(
                plain_out.contains("[REDACTED sha256:"),
                "plain missing redaction marker in {plain_out} from {input}"
            );
        }
    }

    #[test]
    fn redacts_fail_closed_json_prefixed_bom_and_plain_vectors() {
        let deep = format!(
            "{{\"token\":1e400,\"nested\":{}1{}}}",
            "[".repeat(140),
            "]".repeat(140)
        );
        let fail_closed_cases = [
            (deep.as_str(), &["1e400"][..]),
            (r#"{"token":"S3CRET","s":"\ud800"}"#, &["S3CRET"][..]),
            (r#"{"token":12345,"s":"\ud800"}"#, &["12345"][..]),
            (r#"{"secret":987654,}"#, &["987654"][..]),
            (r#"{"token":"UNCLOSED_SECRET"#, &["UNCLOSED_SECRET"][..]),
            (r#"{"tok\u0065n":987654,"s":"\ud800"}"#, &["987654"][..]),
            (
                r#"{"msg":"{\"token\":\"NESTED_S3CRET\"}","s":"\ud800"}"#,
                &["NESTED_S3CRET"][..],
            ),
            (
                r#"{"msg":"{\"token\":\"UNCLOSED_NEST_S3CRET\""#,
                &["UNCLOSED_NEST_S3CRET"][..],
            ),
            (
                r#"{"{\"code\":\"KEY_S3CRET\"}":1,"s":"\ud800"}"#,
                &["KEY_S3CRET"][..],
            ),
            (
                r#"{"{\"token\":\"KEY_S3CRET\"}":{"secret":"INNER_S3CRET"},"s":"\ud800"}"#,
                &["KEY_S3CRET", "INNER_S3CRET"][..],
            ),
            (
                r#"{"https://x\u003ftoken\u003dESC_S3CRET":1,"s":"\ud800""#,
                &["ESC_S3CRET"][..],
            ),
            (
                r#"{"u":"https://x\u003ftoken\u003dVAL_S3CRET","s":"\ud800""#,
                &["VAL_S3CRET"][..],
            ),
            (
                r#"{"u":"Bearer\u0020ESC_BEARER","s":"\ud800""#,
                &["ESC_BEARER"][..],
            ),
            (
                r#"["Bearer\u0020NO_COLON_S3CRET""#,
                &["NO_COLON_S3CRET"][..],
            ),
            (
                r#"["/cb\u003ftoken\u003dNO_COLON_TOK""#,
                &["NO_COLON_TOK"][..],
            ),
            (
                r#"{"id":"grant_secret_1","instanceId":"inst-42","s":"\ud800"}"#,
                &["grant_secret_1"][..],
            ),
            ("{\"id\"\x0c:\"grant_ff_secret\"}", &["grant_ff_secret"][..]),
            ("{\"id\"\x0b:\"grant_vt_secret\"}", &["grant_vt_secret"][..]),
            (
                "{\"id\"\u{00a0}:\"grant_nbsp_secret\"}",
                &["grant_nbsp_secret"][..],
            ),
            (
                "{\"id\"\u{feff}:\"grant_bom_secret\"}",
                &["grant_bom_secret"][..],
            ),
            ("{\"id\":\x0c123456\u{00a0},\"ok\":true}", &["123456"][..]),
            ("{\"id\":\u{feff}987654\u{00a0}}", &["987654"][..]),
            ("{\"id\":grant\u{00a0}secret}", &["grant", "secret"][..]),
            (r#"{"id":grant secret, "ok":1}"#, &["grant", "secret"][..]),
            (r#"{"token":S3"CRET"}"#, &["CRET"][..]),
            (r#"{"token":abc"SECRET"#, &["SECRET"][..]),
            (r#"{"token":"S3"CRET"}"#, &["CRET"][..]),
            (r#"{"token":[1]SECRET}"#, &["SECRET"][..]),
            (r#"{"token":{"a":1}SECRET}"#, &["SECRET"][..]),
            (r#"{"token":S3"C,RET"}"#, &["RET"][..]),
            (
                r#"{"token":"[REDACTED sha256:0123456789ab]"SECRET}"#,
                &["SECRET"][..],
            ),
            (
                r#"{"token":[1}first,fixture-tail]}"#,
                &["first", "fixture-tail"][..],
            ),
            (r#"{"token":"S3"]CRET"}"#, &["CRET"][..]),
            (r#"{"token":S3]CRET}"#, &["CRET"][..]),
            ("{\"token\":\"S3\"CRET\"}   ", &["CRET"][..]),
            (r#"{"token":"S3"}CRET"}"#, &["CRET"][..]),
            (r#"{"token":S3}CRET}"#, &["CRET"][..]),
            (r#"{"token":"S3"}}SECRET"#, &["SECRET"][..]),
            (r#"{"token":S3,CRET}"#, &["CRET"][..]),
            (r#"{"token":"S3",CRET}"#, &["CRET"][..]),
            (r#"{"token":S3,"CRET"}"#, &["CRET"][..]),
            (r#"{"token":1},true_SECRET"#, &["SECRET"][..]),
            (r#"{"token":1},falseHOOD"#, &["falseHOOD"][..]),
            (r#"{"token":1},nullify"#, &["nullify"][..]),
            (r#"{"token":1},123SECRET"#, &["SECRET"][..]),
            (r#"{"token":S3},"CRET"}"#, &["CRET"][..]),
            (r#"{"token":1}}}}}}}}}}SECRET"#, &["SECRET"][..]),
            (r#"{"token":1},]SECRET"#, &["SECRET"][..]),
            (r#"{"token":1},{SECRET"#, &["SECRET"][..]),
            (r#"{"token":1},123,SECRET"#, &["SECRET"][..]),
            (r#"{"token":1},true,SECRET"#, &["SECRET"][..]),
            (r#"{"token":1},"ok",SECRET"#, &["SECRET"][..]),
            (
                r#"[{"token":1},{SYNTHETIC_PRIVATE}]"#,
                &["SYNTHETIC_PRIVATE"][..],
            ),
            (
                r#"{"a":{"token":"x"},"b":{SYNTHETIC_PRIVATE}}"#,
                &["SYNTHETIC_PRIVATE"][..],
            ),
            (
                r#"{"token":"x","b":{SYNTHETIC_PRIVATE}}"#,
                &["SYNTHETIC_PRIVATE"][..],
            ),
            (
                r#"{"a":{"token":"x"},"b":"SYNTHETIC_TAIL"#,
                &["SYNTHETIC_TAIL"][..],
            ),
            (
                r#"{"token":"x","b":"SYNTHETIC_TAIL"#,
                &["SYNTHETIC_TAIL"][..],
            ),
            (
                r#"{"a":{"token":"x"},"b":"SYNTHETIC_TAIL""#,
                &["SYNTHETIC_TAIL"][..],
            ),
            (r#"{"token":"x","secret":"S3C_EOF"  "#, &["S3C_EOF"][..]),
            (r#"{"token":"x","secret":"S3C_TRUNC"#, &["S3C_TRUNC"][..]),
            (
                r#"{"token":"x","secret":"S3C_1" "TRAILING""#,
                &["TRAILING", "S3C_1"][..],
            ),
            (r#"{"token":"x","secret":12345"#, &["12345"][..]),
            (
                "{\"token\":\"x\",\"secret\":\"S3C_1\"\u{00a0}",
                &["S3C_1"][..],
            ),
            (r#"{"token":"s","bad":"\uD800"}"#, &["\"s\""][..]),
            (r#"{"token":"s","n":1e400}"#, &["\"s\""][..]),
            (
                r#"[{"token":"s"},{"bad":"\uD800","n":1e400}]"#,
                &["\"s\""][..],
            ),
            ("\u{feff}{\"token\":\"BOM_S3CRET\"", &["BOM_S3CRET"][..]),
            ("\u{feff}[{\"secret\":\"BOM_ARR\"", &["BOM_ARR"][..]),
            ("data: {\"\\u0074oken\":\"SSE_BROKEN\"", &["SSE_BROKEN"][..]),
            (
                "err: {\"secret\":{\"nested\":\"ERR_BROKEN\"",
                &["ERR_BROKEN"][..],
            ),
            ("data: {secret: \"UNQUOTED\"}", &["UNQUOTED"][..]),
        ];
        for (input, forbidden) in fail_closed_cases {
            let out = format_bytes_preview(input.as_bytes());
            assert_eq!(
                out,
                redacted_marker(input),
                "expected fail-closed for {input}"
            );
            for leak in forbidden {
                assert!(!out.contains(leak), "leaked {leak} in {out} from {input}");
            }
        }

        for (input, forbidden) in [
            (r#"x" {"token":"STRAY_S3CRET"}"#, &["STRAY_S3CRET"][..]),
            (
                r#"{"secret":{"nested":"OBJ_SECRET"},"ok":true}"#,
                &["OBJ_SECRET"][..],
            ),
            (r#"{"pairing":{"code":"PAIR-1234"}}"#, &["PAIR-1234"][..]),
            (
                r#"{"code":"dc_secret_xyz","exitCode":42}"#,
                &["dc_secret_xyz"][..],
            ),
            (
                r#"x" a," token":"STRAY_SP_S3CRET""#,
                &["STRAY_SP_S3CRET"][..],
            ),
            (r#"fn("{\"token\":\"FN_S3CRET\"}")"#, &["FN_S3CRET"][..]),
            (r#"x="{\"token\":\"SEMI_S3CRET\"}";"#, &["SEMI_S3CRET"][..]),
            ("\"token\":\"\\é", &["\\é"][..]),
            (
                r#"x" {\"token\":\"A\"} a,\" token\":\"B\""#,
                &["\\\"A\\\"", "\\\"B\\\""][..],
            ),
            (
                r#"x" {\"token\":\"A\"} a," token":"B""#,
                &["\\\"A\\\"", "\"B\""][..],
            ),
            (
                r#"x"{\"token\":\"A\"}" secret":"LEAK""#,
                &["\\\"A\\\"", "\"LEAK\"", "LEAK"][..],
            ),
            (
                r#"x" {\"token\":\"S3C_A\"} a," token":"S3C_B""#,
                &["S3C_A", "S3C_B"][..],
            ),
            ("Bearer\tTAB_S3CRET", &["TAB_S3CRET"][..]),
            ("Bearer\nNL_S3CRET", &["NL_S3CRET"][..]),
            ("\u{feff}{\"token\":\"BOM_OK\",\"ok\":1}", &["BOM_OK"][..]),
            (
                "data: {\"\\u0074oken\":\"SSE_S3C\",\"ok\":1}",
                &["SSE_S3C"][..],
            ),
            (
                "fn(\"{\\\"\\u0074oken\\\":{\\\"nested\\\":\\\"PLAIN_NEST_S3C\\\"}}\")",
                &["PLAIN_NEST_S3C"][..],
            ),
        ] {
            let out = format_bytes_preview(input.as_bytes());
            for leak in forbidden {
                assert!(!out.contains(leak), "leaked {leak} in {out} from {input}");
            }
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing marker in {out} from {input}"
            );
        }

        let sse_valid = redact_sensitive_text("data: {\"\\u0074oken\":\"SSE_S3C\",\"ok\":1}");
        assert!(sse_valid.starts_with("data: {"));
        assert!(sse_valid.contains("\"ok\":1"));
        assert!(!sse_valid.contains("SSE_S3C"));

        assert_eq!(
            redact_sensitive_text(r#"{"a_safe":"visible","ok":true}"#),
            r#"{"a_safe":"visible","ok":true}"#
        );
        assert_eq!(redact_sensitive_text(r#""\é": "ok""#), r#""\é": "ok""#);
        let win_path = r#"{"e":"open \"C:\\Users\\Éric\": x"}"#;
        assert!(!redact_sensitive_text(win_path).is_empty());

        let token_path = redact_json_path_for_display("$.error.token.CHILD_S3CRET");
        assert!(!token_path.contains("CHILD_S3CRET"));
        assert!(token_path.starts_with("$.error.token["));
        let bracket_token_path = redact_json_path_for_display("$.error[token].CHILD_S3CRET");
        assert!(!bracket_token_path.contains("CHILD_S3CRET"));
        assert!(bracket_token_path.starts_with("$.error[token]["));
        let token_url_path =
            redact_json_path_for_display(r#"$.error["https://x?token=CASSETTE_S3CRET"].ts"#);
        assert!(!token_url_path.contains("CASSETTE_S3CRET"));
        assert!(token_url_path.ends_with("].ts"));
        let key_url_path =
            redact_json_path_for_display(r#"$.error["https://x?key=CASSETTE_S3CRET"].ts"#);
        assert!(!key_url_path.contains("CASSETTE_S3CRET"));
        assert!(key_url_path.ends_with("].ts"));
        assert!(!path_has_sensitive_segment(r#"$["x.key.y"]"#));
        assert_eq!(
            redact_json_path_for_display(r#"$["x.key.y"].child"#),
            r#"$["x.key.y"].child"#
        );

        let existing_marker_json = r#"{"token":"[REDACTED sha256:0123456789ab]"}"#;
        assert_eq!(
            redact_sensitive_text(existing_marker_json),
            existing_marker_json
        );
        let upper_marker_json = r#"{"token":"[REDACTED sha256:0123456789AB]"}"#;
        assert_eq!(redact_sensitive_text(upper_marker_json), upper_marker_json);
    }

    fn assert_linear_scaling(
        build: impl Fn(usize) -> String,
        run: impl Fn(&str) -> String,
        n: usize,
    ) -> String {
        let small_n = n / 16;
        let small_input = build(small_n);
        let large_input = build(n);
        let mut small_min = Duration::MAX;
        let mut large_min = Duration::MAX;
        let mut last_out = String::new();
        for _ in 0..3 {
            let small_start = Instant::now();
            let small_out = std::hint::black_box(run(&small_input));
            small_min = small_min.min(small_start.elapsed());
            drop(small_out);

            let large_start = Instant::now();
            let large_out = std::hint::black_box(run(&large_input));
            large_min = large_min.min(large_start.elapsed());
            last_out = large_out;
        }
        assert!(
            large_min < Duration::from_secs(5),
            "absolute latency bound exceeded: n={n} took {large_min:?}"
        );
        assert!(
            large_min < small_min.saturating_mul(64),
            "expected linear scaling: n={small_n} took {small_min:?}, n={n} took {large_min:?}"
        );
        last_out
    }

    #[test]
    fn remote_image_grants_urls_linear_bounds_and_colliding_keys() {
        let _ = assert_linear_scaling(
            |count| {
                let mut big_inner = String::from("{");
                for idx in 0..count {
                    if idx > 0 {
                        big_inner.push(',');
                    }
                    let _ = write!(big_inner, "\\\"k{idx}\\\":{idx}");
                }
                big_inner.push('}');
                format!("JSON.parse(\"{big_inner}\")")
            },
            redact_sensitive_text,
            2400,
        );

        let arr_out = assert_linear_scaling(
            |count| {
                let mut large_arr = String::from(r#"[{"token":1,"nested":{"a":[1,2]}}"#);
                for _ in 0..count {
                    large_arr.push_str(r#",{"token":1,"nested":{"a":[1,2]}}"#);
                }
                large_arr.push(']');
                large_arr
            },
            redact_text_secrets_untruncated_json,
            5000,
        );
        assert_eq!(arr_out.matches("[REDACTED sha256:").count(), 5001);
        assert!(!arr_out.contains(r#""token":1"#));

        let mut deep_chain = String::from(r#"[{"token":1}]"#);
        for _ in 0..399 {
            deep_chain = format!(r#"[{{"token":1}},{{"k":{deep_chain}}}]"#);
        }
        let deep_chain_out = redact_text_secrets_untruncated_json(&deep_chain);
        assert_eq!(deep_chain_out, redacted_marker(&deep_chain));

        let col_out = assert_linear_scaling(
            |count| {
                let mut colliding_obj = String::from("{");
                for idx in 0..count {
                    if idx > 0 {
                        colliding_obj.push(',');
                    }
                    let dots: String = (0..13)
                        .map(|bit| if idx >> bit & 1 == 0 { "./" } else { "%2e/" })
                        .collect();
                    let _ = write!(
                        colliding_obj,
                        "\"/api/remote-image/{dots}grant-same\":{idx}"
                    );
                }
                colliding_obj.push('}');
                colliding_obj
            },
            redact_text_secrets_untruncated_json,
            2500,
        );
        assert!(!col_out.contains("grant-same"));
        assert_eq!(col_out.matches("]#").count(), 2499);

        let deep_repeat = format!("{{\"token\":1}}{}", ",}".repeat(20_000));
        let deep_out = redact_sensitive_text(&deep_repeat);
        assert_eq!(deep_out, redacted_marker(&deep_repeat));

        assert_eq!(resolve_url_dot_segments("/a///..", true), "/a//");
        let idempotent = "/api/remote-image/[REDACTED sha256:0123456789ab]";
        assert_eq!(redact_remote_image_paths(idempotent), idempotent);
        assert_eq!(redact_location_preview(idempotent), idempotent);
        let untouched = "/api/sessions/abc%2Fdef?ok=1";
        assert_eq!(redact_remote_image_paths(untouched), untouched);

        for (raw, leaks) in [
            ("/api/remote-image/grant-loc-123", vec!["grant-loc-123"]),
            (
                "http://127.0.0.1:4317/api/remote-image/grant-loc-124",
                vec!["grant-loc-124"],
            ),
            ("/api/re\tmote-image/grant-loc-125", vec!["grant-loc-125"]),
            ("/api/remote-image%2Fgrant-loc-126", vec!["grant-loc-126"]),
            (
                "http://127.0.0.1:4317\\api\\re\tmote-image\\grant-tab-3",
                vec!["grant-tab-3"],
            ),
            ("/api/re%09mote-image/grant-tab-4", vec!["grant-tab-4"]),
            ("/api/remote-image/./grant-dot-1", vec!["grant-dot-1"]),
            (
                "/api/remote-image/../remote-image/grant-dot-2",
                vec!["grant-dot-2"],
            ),
            ("/api/remote-image/foo/../grant-dot-3", vec!["grant-dot-3"]),
            (
                "/api/remote-image%252Fgrant-double-1",
                vec!["grant-double-1"],
            ),
            (
                "/api/remote-image//../grant-empty-seg",
                vec!["grant-empty-seg"],
            ),
            (
                "/api/remote-image/grant-a/foo//../remote-image//../grant-b",
                vec!["grant-a", "grant-b"],
            ),
            ("/api/remote-image/a;b/../grant-semi", vec!["grant-semi"]),
            (
                "/api/remote-image/foo%5Cbar/../grant-bs-enc",
                vec!["grant-bs-enc"],
            ),
            ("/api/remote-image/a&b=1/../grant-eq", vec!["grant-eq"]),
            ("/api/remote-image/a,b/../grant-comma", vec!["grant-comma"]),
            ("/api/remote-image/(a)/../grant-paren", vec!["grant-paren"]),
            ("/api/remote-image/a'b/../grant-apos", vec!["grant-apos"]),
            ("'remote-image/secret-q'", vec!["secret-q"]),
            ("(remote-image/secret-p)", vec!["secret-p"]),
            ("next=remote-image/secret-k", vec!["secret-k"]),
            (
                "/api/remote-image/secret-1&y=remote-image/secret-2",
                vec!["secret-2"],
            ),
            (
                "/api/remote-image/./g1/remote-image%5Cfoo/../grant-2",
                vec!["g1", "grant-2"],
            ),
            (
                "/api/remote-image/./g1/remote-image%255Cfoo/../grant-2",
                vec!["g1", "grant-2"],
            ),
            (
                "/api/remote-image/grant-a/%2Fremote-image%2Fgrant-b",
                vec!["grant-a", "grant-b"],
            ),
            (
                "/api/remote-image/g1/remote-image%5Csecret",
                vec!["g1", "secret"],
            ),
            (
                "/api/remote-image/x/..%2Fremote-image%2Fsecret",
                vec!["x", "secret"],
            ),
            ("/api/remote-image%2Fgrant-a/other/grant-a", vec!["grant-a"]),
            (
                "/api/remote-image%2Fgrant-a/other/grant-a%5Cx",
                vec!["grant-a"],
            ),
            (
                "/api/remote-image%2Fgrant-a/%252Fremote-image%252Fgrant-b",
                vec!["grant-a", "grant-b"],
            ),
            (
                "/api/remote-image/grant-a/other/grant-a%3Ffoo",
                vec!["grant-a"],
            ),
            (
                "/api/remote-image/grant-a/other/grant-a%23frag",
                vec!["grant-a"],
            ),
            (
                "/api/remote-image/grant-a/other/grant-a%253Ffoo",
                vec!["grant-a"],
            ),
            (
                "/api/remote-image/grant-a%3Ffoo/other/grant-a",
                vec!["grant-a"],
            ),
            (
                "/api/remote-image/grant%09-a/other/grant-a%3Ffoo",
                vec!["grant-a", "grant%09-a"],
            ),
            (
                "/api/remote-image/grant-a/other/grant%09-a%3Ffoo",
                vec!["grant-a", "grant%09-a"],
            ),
            (
                "/api/remote-image/[tmp]/../grant-synthetic",
                vec!["grant-synthetic"],
            ),
            ("|remote-image/secret|", vec!["secret"]),
            ("**remote-image/secret**", vec!["secret"]),
            ("[remote-image/secret]", vec!["secret"]),
        ] {
            let loc_out = redact_location_preview(raw);
            let txt_out = redact_sensitive_text(raw);
            for leak in leaks {
                assert!(!loc_out.contains(leak), "leaked {leak} in {loc_out}");
                assert!(!txt_out.contains(leak), "leaked {leak} in {txt_out}");
            }
            assert!(loc_out.contains("[REDACTED sha256:"));
            assert!(txt_out.contains("[REDACTED sha256:"));
        }

        for (raw_url, leaks) in [
            (
                "https://alice:s3cret_pw@example.com/api/health?ok=1",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "http://user:p@ss@127.0.0.1:4317/api/remote-image/grant-1?token=TOK_S#frag=1",
                vec!["user", "p@ss", "grant-1", "TOK_S"],
            ),
            (
                "//alice:s3cret_pw@example.com/cb?ok=1",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "https://alice:s3cret_pw@[::1]:4317/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "https://alice:p'ass@example.com/api",
                vec!["alice", "p'ass"],
            ),
            (
                "https://alice:p[1]{2} w@example.com/api",
                vec!["alice", "p[1]{2} w"],
            ),
            (
                "https%3A%2F%2Falice%3As3cret_pw%40example.com%2Fp",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "/api/remote-image/g1/https%3A%2F%2Falice%3As3cret_pw%40example.com%2Fpic",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "http:///alice:s3cret_pw@example.com/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "http:/alice:s3cret_pw@example.com/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "http:alice:s3cret_pw@example.com/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "https:alice:s3cret_pw@example.com/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "ws:alice:s3cret_pw@example.com/ws",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "wss:/alice:s3cret_pw@example.com/ws",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "ftp:alice:s3cret_pw@example.com/pub",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "file://alice:s3cret_pw@example.com/tmp",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "http:/\t/alice:s3cret_pw@example.com/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "ht\ttp:/\t/alice:s3\ncret_pw@example.com/api",
                vec!["alice", "s3\ncret_pw"],
            ),
            ("//alice:p\tw@example.com/api", vec!["alice", "p\tw"]),
            ("/\t/alice:p\nw@example.com/api", vec!["alice", "p\nw"]),
            (
                "http://alice:s3cret_pw%40example.com/api",
                vec!["alice", "s3cret_pw"],
            ),
            (
                "url='https://example.com',next='https://alice:s3cret_pw@example.com/api'",
                vec!["alice", "s3cret_pw"],
            ),
        ] {
            let plain_out = redact_sensitive_text(raw_url);
            let hdr_loc = redact_header_preview("location", raw_url);
            let hdr_ref = redact_header_preview("referer", raw_url);
            let hdr_custom = redact_header_preview("x-origin-url", raw_url);
            let url_out = redact_url_value(raw_url);
            for out in [&plain_out, &hdr_loc, &hdr_ref, &hdr_custom, &url_out] {
                for leak in &leaks {
                    assert!(!out.contains(leak), "leaked {leak} in {out}");
                }
                assert!(out.contains("[REDACTED"));
            }
            if let Ok(hv) = HeaderValue::from_str(raw_url) {
                let mut hmap = HeaderMap::new();
                hmap.insert("x-forwarded-url", hv);
                let hmap_out = redact_headers(&hmap);
                let hmap_val = hmap_out.get("x-forwarded-url").expect("hdr entry");
                for leak in &leaks {
                    assert!(!hmap_val.contains(leak), "leaked {leak} in {hmap_val}");
                }
                assert!(hmap_val.contains("[REDACTED"));
            }
            assert_eq!(redact_sensitive_text(&plain_out), plain_out);
        }

        let mut non_ascii_hdrs = HeaderMap::new();
        non_ascii_hdrs.insert(
            "x-forwarded-url",
            HeaderValue::from_bytes(b"https://alice:s3cret@example.com/\xff").expect("hdr bytes"),
        );
        let non_ascii_redacted = redact_headers(&non_ascii_hdrs);
        assert_eq!(
            non_ascii_redacted
                .get("x-forwarded-url")
                .map(String::as_str),
            Some("[REDACTED]")
        );

        for safe_url in [
            "https://example.com/@alice/profile",
            "https://example.com/path?email=alice@example.com",
            "contact alice@example.com",
            "// comment @bob",
            "https://example.com\nping @bob",
            "mailto:alice@example.com",
            "file:/Users/alice/@notes",
        ] {
            assert_eq!(redact_sensitive_text(safe_url), safe_url);
        }
    }

    #[test]
    fn redacts_compound_key_code_queries_and_preserves_monkey() {
        for param in [
            "apiKey",
            "api-key",
            "x-api-key",
            "accessKey",
            "access-key",
            "private-key",
            "secretKey",
            "signingKey",
            "deviceCode",
            "authcode",
            "auth_code",
        ] {
            let secret = "S3CR3T_VAL_99";
            let url = format!("https://example.test/auth?{param}={secret}&ok=1");
            let uri_path: http::Uri = format!("/auth?{param}={secret}&ok=1")
                .parse()
                .expect("uri path");

            let text_out = redact_sensitive_text(&url);
            let hdr_preview_out = redact_header_preview("x-origin-url", &url);
            let url_out = redact_url_value(&url);
            let uri_out = redact_uri_path(&uri_path);

            for out in [&text_out, &hdr_preview_out, &url_out, &uri_out] {
                assert!(!out.contains(secret), "leaked secret for {param} in {out}");
                assert!(out.contains("ok=1"), "lost safe param for {param} in {out}");
                assert!(
                    out.contains("[REDACTED"),
                    "missing redaction marker for {param} in {out}"
                );
            }

            let mut hdrs = HeaderMap::new();
            hdrs.insert(
                "x-origin-url",
                HeaderValue::from_str(&url).expect("header value"),
            );
            let hdrs_out = redact_headers(&hdrs);
            let hdr_val = hdrs_out.get("x-origin-url").expect("hdr entry");
            assert!(
                !hdr_val.contains(secret),
                "leaked secret in redact_headers for {param}: {hdr_val}"
            );
            assert!(hdr_val.contains("[REDACTED]"));
        }

        let safe_url = "https://example.test/?monkey=VISIBLE&ok=1";
        assert_eq!(redact_sensitive_text(safe_url), safe_url);
        assert_eq!(redact_url_value(safe_url), safe_url);
        assert_eq!(redact_header_preview("referer", safe_url), safe_url);
    }

    #[test]
    fn bounds_alternating_percent_and_grant_recursion_depth() {
        let mut payload = "secret-grant-token".to_string();
        for layer in 0..10 {
            if layer % 2 == 0 {
                payload = format!("https://cdn.example.com/remote-image?grant={payload}");
            } else {
                payload = payload
                    .replace('%', "%25")
                    .replace(':', "%3A")
                    .replace('/', "%2F")
                    .replace('?', "%3F")
                    .replace('=', "%3D");
                payload = format!("https://proxy.example.com/?next={payload}");
            }
        }
        let out = redact_url_value(&payload);
        assert!(
            !out.contains("secret-grant-token"),
            "leaked deep grant: {out}"
        );
        assert!(
            out.contains("[REDACTED"),
            "missing fail-closed marker: {out}"
        );
    }

    #[test]
    fn redacts_prefixed_json_in_headers_and_fails_closed() {
        let mut hdrs = HeaderMap::new();
        hdrs.insert(
            "x-event",
            HeaderValue::from_static(r#"data: {"token":"S3CRET","ok":1}"#),
        );
        hdrs.insert(
            "x-event-broken",
            HeaderValue::from_static(r#"data: {"token":"S3CRET""#),
        );
        let out = redact_headers(&hdrs);
        let valid = out.get("x-event").expect("x-event");
        assert!(!valid.contains("S3CRET"), "leaked token in header: {valid}");
        assert!(valid.contains(r#""ok":1"#), "lost safe field: {valid}");
        assert!(valid.contains("[REDACTED]"), "missing marker: {valid}");

        assert_eq!(
            out.get("x-event-broken").map(String::as_str),
            Some("[REDACTED]")
        );
    }

    #[test]
    fn redacts_multi_encoded_url_userinfo_at_nested_json_depth() {
        let payload = serde_json::json!({
            "a": { "b": { "c": { "d": { "e": { "f": {
                "url": "https%3A%2F%2Fuser%253Apass%2540host.example/cb"
            }}}}}}
        });
        let redacted = redact_json_value_with_style(payload, MarkerStyle::Static, 0);
        let serialized = serde_json::to_string(&redacted).expect("serialize");
        assert!(
            !serialized.contains("pass"),
            "leaked password at nested JSON depth: {serialized}"
        );
        assert!(
            serialized.contains("[REDACTED"),
            "missing redaction marker at nested JSON depth: {serialized}"
        );
    }

    #[test]
    fn redacts_over_depth_percent_encoded_url_fail_closed_and_preserves_benign() {
        let mut encoded = "https://user:pass@host.example/path".to_string();
        for _ in 0..10 {
            encoded = encoded
                .replace('%', "%25")
                .replace(':', "%3A")
                .replace('/', "%2F")
                .replace('@', "%40");
        }
        let redacted = redact_sensitive_text(&format!("next={encoded} note=foo%20bar"));
        assert!(
            !redacted.contains("pass"),
            "leaked secret across 10 percent-decode layers: {redacted}"
        );
        assert!(
            !redacted.contains(&encoded),
            "left 10-layer encoded secret token unredacted: {redacted}"
        );
        assert!(
            redacted.contains("[REDACTED"),
            "missing fail-closed marker on over-depth url token: {redacted}"
        );
        assert!(
            redacted.contains("note=foo%20bar"),
            "over-redacted benign percent token: {redacted}"
        );
    }

    #[test]
    fn redacts_sensitive_key_prefixed_json_in_headers_and_preserves_safe_payload_fields() {
        let mut hdrs = HeaderMap::new();
        hdrs.insert("x-custom", HeaderValue::from_static("token=[123456]"));
        hdrs.insert(
            "x-custom-colon",
            HeaderValue::from_static("api_key: [123456]"),
        );
        hdrs.insert(
            "x-custom-obj",
            HeaderValue::from_static(r#"api_key={"k":999}"#),
        );
        hdrs.insert(
            "x-payload",
            HeaderValue::from_static(r#"payload={"token":"S3CRET","ok":1}"#),
        );
        let out = redact_headers(&hdrs);
        assert_eq!(
            out.get("x-custom").map(String::as_str),
            Some("token=[REDACTED]")
        );
        assert_eq!(
            out.get("x-custom-colon").map(String::as_str),
            Some("api_key: [REDACTED]")
        );
        assert_eq!(
            out.get("x-custom-obj").map(String::as_str),
            Some("api_key=[REDACTED]")
        );
        let payload = out.get("x-payload").expect("x-payload");
        assert!(
            !payload.contains("S3CRET"),
            "leaked token in payload header: {payload}"
        );
        assert!(
            payload.contains(r#""ok":1"#),
            "lost safe field in payload header: {payload}"
        );
        assert!(
            payload.contains("[REDACTED]"),
            "missing redaction marker in payload header: {payload}"
        );
    }

    #[test]
    fn persistence_inspection_allows_clean_text_and_clean_json() {
        for clean_text in [
            "",
            "Plain meeting notes for tomorrow.",
            "[2026-11-28] Sprint planning and review notes",
            "Contact alice@example.com for design feedback",
            "https://example.com/docs?monkey=VISIBLE&page=2",
            "progress=100%25&status=ok",
            "password: must be at least 12 characters long",
            "Authorization: [REDACTED]",
            "token=[REDACTED sha256:0123456789ab]",
            "\"id\": \"note-1\", \"value\": \"hello\", \"code\": 200",
        ] {
            assert_eq!(
                inspect_text_for_persistence(clean_text),
                SecretVerdict::Clean,
                "false positive on clean text: {clean_text}"
            );
        }

        let clean_json = r#"{
            "id": "note_42",
            "title": "[P1] Weekly architecture summary",
            "value": "all green",
            "code": "ok",
            "monkey": "visible",
            "inputTokens": 1200,
            "outputTokens": 450,
            "tokenBudget": 8192,
            "has_token": true,
            "password": null,
            "apiKey": "",
            "tags": ["rust", "policy", "sqlite"],
            "nested": {
                "emoji": "\ud83d\ude00",
                "metrics": { "total_tokens": 1650, "redacted": "[REDACTED]" }
            }
        }"#;
        assert_eq!(
            inspect_json_for_persistence(clean_json),
            SecretVerdict::Clean
        );
        assert_eq!(
            inspect_text_for_persistence(clean_json),
            SecretVerdict::Clean
        );
    }

    #[test]
    fn persistence_inspection_scans_full_long_string_to_canary_at_end() {
        let unit = "clean sentence without secrets. ";
        let padding = unit.repeat(16_384);
        assert!(padding.len() > 500_000);
        assert_eq!(inspect_text_for_persistence(&padding), SecretVerdict::Clean);

        for tail_canary in [
            "Authorization: Bearer CANARY_TAIL_SECRET",
            "https://alice:CANARY_PW@example.com/api",
            "https://example.com/cb?ok=1&api_key=CANARY_QUERY",
            "sk-proj-canary1234567890abcdef",
            "x-api-key: CANARY_HDR_END",
            "\"secret\": \"CANARY_QUOTED_END\"",
            "deploy --token CANARY_FLAG_END",
            "ya29.a1b2c3d4e5f6g7h8",
        ] {
            let small_input = format!("{}{tail_canary}", unit.repeat(1_024));
            let mid_input = format!("{}{tail_canary}", unit.repeat(8_192));
            let large_input = format!("{padding}{tail_canary}");
            let mut small_min = Duration::MAX;
            let mut mid_min = Duration::MAX;
            let mut large_min = Duration::MAX;
            for _ in 0..5 {
                let small_start = Instant::now();
                let small_verdict =
                    std::hint::black_box(inspect_text_for_persistence(&small_input));
                small_min = small_min.min(small_start.elapsed());
                assert!(
                    matches!(small_verdict, SecretVerdict::Sensitive { .. }),
                    "missed tail canary '{tail_canary}': got {small_verdict:?}"
                );

                let mid_start = Instant::now();
                let mid_verdict = std::hint::black_box(inspect_text_for_persistence(&mid_input));
                mid_min = mid_min.min(mid_start.elapsed());
                assert!(
                    matches!(mid_verdict, SecretVerdict::Sensitive { .. }),
                    "missed tail canary '{tail_canary}': got {mid_verdict:?}"
                );

                let large_start = Instant::now();
                let large_verdict =
                    std::hint::black_box(inspect_text_for_persistence(&large_input));
                large_min = large_min.min(large_start.elapsed());
                assert!(
                    matches!(large_verdict, SecretVerdict::Sensitive { .. }),
                    "missed tail canary '{tail_canary}': got {large_verdict:?}"
                );
            }
            let ratio_2x = large_min.as_secs_f64() / mid_min.as_secs_f64().max(1e-9);
            eprintln!(
                "linear_check canary={tail_canary:?} 32K={small_min:?} 256K={mid_min:?} 512K={large_min:?} ratio_2x={ratio_2x:.2}"
            );
            assert!(
                ratio_2x < 3.5,
                "non-linear 2x scaling for '{tail_canary}': 256K={mid_min:?}, 512K={large_min:?}, ratio_2x={ratio_2x:.2}"
            );
            assert!(
                large_min < Duration::from_secs(5),
                "absolute latency bound exceeded for '{tail_canary}': took {large_min:?}"
            );
            assert!(
                large_min < small_min.saturating_mul(64),
                "expected linear scaling for '{tail_canary}': small={small_min:?}, large={large_min:?}"
            );
        }

        for (label, piece, mid_reps, large_reps, expected_clean) in [
            ("quoted_env_flag", "--token \"$A\" ", 4_096, 8_192, true),
            ("xai_dot_repeat", "xai-a.", 8_192, 16_384, true),
            ("flag_zwsp_repeat", "--a\u{200B}", 8_192, 16_384, true),
            ("flag_eq_paren_num", "--a=1(", 8_192, 16_384, false),
            ("flag_eq_paren", "--a=(", 8_192, 16_384, false),
            ("token_eq_comma", "--token=a,", 4_096, 8_192, false),
            ("unclosed_cmd_sub", "--token $(a ", 4_096, 8_192, false),
            ("flag_eq_squote", "--a=1'", 8_192, 16_384, false),
            ("flag_eq_dquote", "--a=1\"", 8_192, 16_384, true),
            ("token_eq_dash_comma", "--token=-,", 4_096, 8_192, false),
            (
                "token_eq_dquote_comma",
                "--token=\"a\",",
                4_096,
                8_192,
                false,
            ),
            ("token_eq_squote_comma", "--token='a',", 4_096, 8_192, false),
            ("secret_eq_id_comma", "--secret=id=,", 4_096, 8_192, false),
            (
                "json_colon_line",
                "\"t\":\"2027-01-01T12:00:00Z\",\"u\":\"https://x.invalid/a\",",
                4_096,
                8_192,
                true,
            ),
            ("token_colon_comma", "token:a,", 4_096, 8_192, false),
            (
                "escaped_dquote_flag",
                "\"a \\\"--token=\\\\\\\"a,",
                4_096,
                8_192,
                false,
            ),
            ("single_escape_flag", ",--token='\\''a", 4_096, 8_192, false),
            (
                "nested_opener_without_its_closer",
                "--token '\\''x '\" ",
                4_096,
                8_192,
                false,
            ),
            (
                "buildkit_single_escape_cmd_sub",
                "[--secret id='\\''$(x'\\''",
                4_096,
                8_192,
                true,
            ),
        ] {
            let mid_in = piece.repeat(mid_reps);
            let large_in = piece.repeat(large_reps);
            let mut mid_min = Duration::MAX;
            let mut large_min = Duration::MAX;
            for _ in 0..5 {
                let t_mid = Instant::now();
                let v_mid = std::hint::black_box(inspect_text_for_persistence(&mid_in));
                mid_min = mid_min.min(t_mid.elapsed());
                assert_eq!(
                    v_mid == SecretVerdict::Clean,
                    expected_clean,
                    "{label}: got {v_mid:?}"
                );

                let t_large = Instant::now();
                let v_large = std::hint::black_box(inspect_text_for_persistence(&large_in));
                large_min = large_min.min(t_large.elapsed());
                assert_eq!(
                    v_large == SecretVerdict::Clean,
                    expected_clean,
                    "{label}: got {v_large:?}"
                );
            }
            let ratio_2x = large_min.as_secs_f64() / mid_min.as_secs_f64().max(1e-9);
            eprintln!(
                "linear_check adversarial={label} mid={mid_min:?} large={large_min:?} ratio_2x={ratio_2x:.2}"
            );
            assert!(
                ratio_2x < 3.5,
                "non-linear 2x scaling for adversarial '{label}': mid={mid_min:?}, large={large_min:?}, ratio_2x={ratio_2x:.2}"
            );
        }

        for (label, open, mid_body, close, mid_reps, large_reps) in [
            ("nested_flag_cmd_sub", "--a $( ", "", ")", 4_096, 8_192),
            ("nested_token_cmd_sub", "--token $( ", "", ")", 4_096, 8_192),
            (
                "nested_output_cmd_sub",
                "--output $(",
                "a",
                ")$(x)",
                4_096,
                8_192,
            ),
        ] {
            let mid_in = format!(
                "{}{}{}",
                open.repeat(mid_reps),
                mid_body,
                close.repeat(mid_reps)
            );
            let large_in = format!(
                "{}{}{}",
                open.repeat(large_reps),
                mid_body,
                close.repeat(large_reps)
            );
            let mut mid_min = Duration::MAX;
            let mut large_min = Duration::MAX;
            for _ in 0..5 {
                let t_mid = Instant::now();
                let _ = std::hint::black_box(inspect_text_for_persistence(&mid_in));
                mid_min = mid_min.min(t_mid.elapsed());
                let t_large = Instant::now();
                let _ = std::hint::black_box(inspect_text_for_persistence(&large_in));
                large_min = large_min.min(t_large.elapsed());
            }
            let ratio_2x = large_min.as_secs_f64() / mid_min.as_secs_f64().max(1e-9);
            eprintln!(
                "linear_check adversarial={label} mid={mid_min:?} large={large_min:?} ratio_2x={ratio_2x:.2}"
            );
            assert!(
                ratio_2x < 3.5,
                "non-linear 2x scaling for adversarial '{label}': mid={mid_min:?}, large={large_min:?}, ratio_2x={ratio_2x:.2}"
            );
        }

        let xai_small = "xai-".repeat(4_096);
        let xai_large = "xai-".repeat(8_192);
        let mut d1 = Duration::MAX;
        let mut d2 = Duration::MAX;
        for _ in 0..5 {
            let t1 = Instant::now();
            assert!(!core_token_pattern(&xai_small));
            d1 = d1.min(t1.elapsed());
            let t2 = Instant::now();
            assert!(!core_token_pattern(&xai_large));
            d2 = d2.min(t2.elapsed());
        }
        let xai_ratio = d2.as_secs_f64() / d1.as_secs_f64().max(1e-9);
        eprintln!("linear_check core_token_xai 16K={d1:?} 32K={d2:?} ratio_2x={xai_ratio:.2}");
        assert!(
            xai_ratio < 3.5,
            "non-linear 2x scaling for core_token_xai: 16K={d1:?}, 32K={d2:?}, ratio_2x={xai_ratio:.2}"
        );

        let oversized = "a".repeat(MAX_PERSISTENCE_INSPECT_BYTES + 1);
        assert_eq!(
            inspect_text_for_persistence(&oversized),
            SecretVerdict::Indeterminate {
                reason: "input_size_exceeded"
            }
        );
        let oversized_json = format!(
            "{{\"k\":\"{}\"}}",
            "a".repeat(MAX_PERSISTENCE_INSPECT_BYTES)
        );
        assert_eq!(
            inspect_json_for_persistence(&oversized_json),
            SecretVerdict::Indeterminate {
                reason: "input_size_exceeded"
            }
        );
    }

    #[test]
    fn persistence_inspection_catches_nested_json_queries_tokens_and_headers() {
        let sensitive_json_cases = [
            r#"{"outer":{"inner":{"deep":{"token":"CANARY_NESTED"}}}}"#,
            r#"{"msg":"{\"api_key\":\"CANARY_ESCAPED_JSON\"}"}"#,
            r#"{"headers":{"X-Api-Key":"CANARY_HEADER"}}"#,
            r#"{"headers":{"cookie":"sid=CANARY_COOKIE"}}"#,
            r#"{"url":"https://user:CANARY_PASS@service.example.com/hook"}"#,
            r#"{"items":[{"url":"https://cb.example/?redirect=https%3A%2F%2Fx%2F%3Fsecret%3DCANARY_Q"}]}"#,
            r#"{"https://u:CANARY_KEY_USER@host.example":true}"#,
            r#"{"note":"prefix sk-live-1234567890abcdef suffix"}"#,
            r#"{"note":"cds_0123456789abcdef0123456789abcdef"}"#,
            r#"{"note":"ghp_1234567890abcdef123456"}"#,
            r#"{"note":"AKIAIOSFODNN7EXAMPLE"}"#,
            r#"{"note":"eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.dozjgNryP4J3jVmNHl0w5N_XgL0n3I9PlFUP0THsR8U"}"#,
            r#"{"note":"-----BEGIN PRIVATE KEY-----\nMIIE\n-----END PRIVATE KEY-----"}"#,
        ];
        for case in sensitive_json_cases {
            assert!(
                matches!(
                    inspect_json_for_persistence(case),
                    SecretVerdict::Sensitive { .. }
                ),
                "expected Sensitive for json: {case}"
            );
            assert!(
                matches!(
                    inspect_text_for_persistence(case),
                    SecretVerdict::Sensitive { .. }
                ),
                "expected Sensitive for text: {case}"
            );
        }

        let sntrys_sample = format!("sntrys_{}_{}", "a".repeat(12), "B".repeat(43));
        let dp_pt_sample = format!("dp.pt.{}", "a1".repeat(20));
        let dp_st_sample = format!("dp.st.prd.{}", "a1".repeat(20));
        for plain_secret in [
            "Bearer abcdef123456",
            "Authorization: Basic dXNlcjpwYXNz",
            "x-telegram-bot-api-secret-token: tg_secret",
            "https://example.com/cb?%74oken=RAW_TOK",
            "https://example.com/api/remote-image/grant-secret-1",
            "codeden_token_live_xyz",
            "xoxb-1234567890-abcdefghij",
            "password: hunter2",
            "ya29.a1a1a1a1a1a1a1a1",
            "xapp-1234567890",
            "lin_api_a1a1a1a1a1a1a1a1",
            "xai-a1a1a1a1a1a1a1a1",
            "ntn_a1a1a1a1a1a1a1a1",
            "sb_secret_a1a1a1a1a1a1a1a1",
            "tskey-auth-1234567890",
            "ops_eyJa1a1a1a1a1a1a1a1a1a1",
            "curl -H 'Authorization: ya29.a1a1a1a1a1a1a1a1' https://example.com",
            "deploy --token myfakevalue123",
            "deploy --app AbCdEf1234567890",
            "deploy --pass=mySecretPass123",
            "deploy --app=AbCdEf1234567890",
            r#"deploy --token=\"mySecret123\""#,
            "deploy --password '$uperSecret99'",
            "deploy --token \"$USER:realSecretValue1\"",
            "deploy --token '${X:-realSecret}'",
            "deploy --password \"abc$(id)realSecret\"",
            "deploy --password Ab1,restOfSecret",
            "deploy --token 'abc\\' --api-key 'REAL_SECRET_2'",
            "API_KEY='fake value with space'",
            sntrys_sample.as_str(),
            dp_pt_sample.as_str(),
            dp_st_sample.as_str(),
        ] {
            assert!(
                matches!(
                    inspect_text_for_persistence(plain_secret),
                    SecretVerdict::Sensitive { .. }
                ),
                "expected Sensitive for plain text: {plain_secret}"
            );
        }
    }

    #[test]
    fn persistence_inspection_fails_closed_on_malformed_surrogate_and_deep_nesting() {
        for bad_json in [
            "",
            "   ",
            "not json",
            r#"{"ok":1,"#,
            r#"{"a":1} trailing"#,
            r#"{"n":1e400}"#,
        ] {
            assert!(
                matches!(
                    inspect_json_for_persistence(bad_json),
                    SecretVerdict::Indeterminate { .. }
                ),
                "expected Indeterminate for malformed json: {bad_json}"
            );
        }

        for surrogate in [
            r#"{"s":"\ud800"}"#,
            r#"{"s":"\udfff"}"#,
            r#"{"ok":"hi","bad":"\uD83D"}"#,
        ] {
            assert_eq!(
                inspect_json_for_persistence(surrogate),
                SecretVerdict::Indeterminate {
                    reason: "lone_surrogate"
                }
            );
            assert_eq!(
                inspect_text_for_persistence(surrogate),
                SecretVerdict::Indeterminate {
                    reason: "lone_surrogate"
                }
            );
        }

        assert!(matches!(
            inspect_text_for_persistence(r#"{"token":"S3CRET""#),
            SecretVerdict::Indeterminate { .. }
        ));
        assert!(matches!(
            inspect_text_for_persistence(r#"data: {"token":"S3CRET""#),
            SecretVerdict::Indeterminate { .. }
        ));
        assert_eq!(
            inspect_text_for_persistence(r#"partial escape \ud800 here"#),
            SecretVerdict::Indeterminate {
                reason: "lone_surrogate"
            }
        );

        let depth_66 = format!("{}1{}", "[".repeat(66), "]".repeat(66));
        assert_eq!(
            inspect_json_for_persistence(&depth_66),
            SecretVerdict::Indeterminate {
                reason: "json_nesting_exceeded"
            }
        );

        let depth_150 = format!("{}1{}", "[".repeat(150), "]".repeat(150));
        assert_eq!(
            inspect_json_for_persistence(&depth_150),
            SecretVerdict::Indeterminate {
                reason: "json_nesting_exceeded"
            }
        );
    }

    #[test]
    fn redacted_text_newtype_enforces_clean_redaction_and_rejects_raw_secrets() {
        let secret = "api_key=sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF";
        assert!(inspect_text_clean(secret).is_err());
        assert!(RedactedText::try_from_clean(secret).is_err());

        let safe = RedactedText::redact(secret);
        assert!(!safe.as_str().contains("sk-ant-api03"));
        assert!(!safe.as_str().contains("abcdefghijklmnopqrstuvwxyz"));
        assert!(inspect_text_clean(safe.as_str()).is_ok());

        let clean_input = "Normal architectural decision summary with no credentials.";
        let clean = RedactedText::try_from_clean(clean_input).expect("clean text accepted");
        assert_eq!(clean.as_str(), clean_input);

        for (input, hidden, kept) in [
            (
                r#"bash -lc "mysql --password=\"&x9Kfoo7\" -e 1""#,
                "x9Kfoo7",
                r#"\" -e 1""#,
            ),
            (
                r#"bash -lc "deploy --password=\" realSecret123\"""#,
                "realSecret123",
                r#"\"""#,
            ),
            (
                r#"bash -lc "deploy --password \";Ab1secret\" && make""#,
                "Ab1secret",
                r#"\" && make""#,
            ),
            (
                r#"sh -c "deploy --password \" realSecret123\"""#,
                "realSecret123",
                r#"\"""#,
            ),
            (
                r"bash -lc 'mysql --password='\''&x9Kfoo7'\'' -e 1'",
                "x9Kfoo7",
                " -e 1'",
            ),
            (
                r#"bash -lc 'mysql --password='"'"'&x9Kfoo7'"'"' -e 1'"#,
                "x9Kfoo7",
                " -e 1'",
            ),
            (
                r#"{"command": "sh -c \"deploy --password mySecret123\" && echo \"ok\""}"#,
                "mySecret123",
                r#"\" && echo \"ok\""}"#,
            ),
            (
                r#"bash -lc 'bash -lc "bash -lc '\''run --password '\''\\'\'''\'',Zq7x4'\''\\'\'''\'' -v'\''"'"#,
                "Zq7x4",
                r#" -v'\''"'"#,
            ),
            (
                r#"bash -lc 'bash -lc "bash -lc '\''run --password '\''\\'\'''\'']Zq7x4'\''\\'\'''\'' -v'\''"'"#,
                "Zq7x4",
                r#" -v'\''"'"#,
            ),
            (
                r#"bash -lc 'bash -lc "bash -lc '\''run --password '\''\\'\'''\''}Zq7x4'\''\\'\'''\'' -v'\''"'"#,
                "Zq7x4",
                r#" -v'\''"'"#,
            ),
            (
                r#"bash -lc 'sh -c '"'"'sh -c '"'"'"'"'"'"'"'"'run --token='"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'&Zq7x4'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"'"' -v'"'"'"'"'"'"'"'"''"'"''"#,
                "Zq7x4",
                r#"] -v'"'"'"'"'"'"'"'"''"'"''"#,
            ),
            (
                r#"{"command": "bash -lc 'mysql --password='\\''&Zq7x4'\\'' -e 1'"}"#,
                "Zq7x4",
                r#" -e 1'"}"#,
            ),
            (
                r#"bash -lc 'run --password='\''Zq'\''\'\'''\''7x4'\'' -e 1'"#,
                "7x4",
                r#" -e 1'"#,
            ),
        ] {
            let shown = RedactedText::redact(input);
            assert!(!shown.as_str().contains(hidden), "{}", shown.as_str());
            assert!(shown.as_str().ends_with(kept), "{}", shown.as_str());
            assert_eq!(
                RedactedText::redact(shown.as_str()).as_str(),
                shown.as_str()
            );
        }

        let token_budget_json =
            r#"{"command": "deploy --app AbCdEf1234567890", "max_output_tokens": 4096}"#;
        let redacted_budget = RedactedText::redact(token_budget_json);
        assert!(!redacted_budget.as_str().contains("AbCdEf1234567890"));
        assert!(redacted_budget.as_str().contains("4096"));
        assert!(inspect_text_clean(redacted_budget.as_str()).is_ok());
        assert_eq!(
            inspect_json_for_persistence(redacted_budget.as_str()),
            SecretVerdict::Clean
        );
    }

    #[test]
    fn persistence_inspection_detects_slack_xoxe_tokens() {
        let token = "xoxe-1-My0yLTMtNC01LTYtNy04LTktMC";
        assert_eq!(
            inspect_text_for_persistence(token),
            SecretVerdict::Sensitive {
                reason: "api_token_prefix"
            }
        );
        let safe = RedactedText::redact(token);
        assert!(!safe.as_str().contains("xoxe-1-My0y"));
        assert!(inspect_text_clean(safe.as_str()).is_ok());
    }

    #[test]
    fn redacts_afdesk_vault_key_in_env_json_and_query_forms() {
        let raw_key = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let samples = [
            format!("AFDESK_VAULT_KEY={raw_key}"),
            format!("export AFDESK_VAULT_KEY=\"{raw_key}\""),
            format!(r#"{{"AFDESK_VAULT_KEY":"{raw_key}"}}"#),
            format!(r#"{{"vault_key":"{raw_key}"}}"#),
            format!("https://localhost:8080/health?afdesk_vault_key={raw_key}"),
        ];
        for sample in &samples {
            assert!(
                matches!(
                    inspect_text_for_persistence(sample),
                    SecretVerdict::Sensitive { .. }
                ),
                "expected sensitive verdict for {sample}"
            );
            let safe = RedactedText::redact(sample);
            assert!(
                !safe.as_str().contains(raw_key),
                "leaked raw AFDESK_VAULT_KEY in {}",
                safe.as_str()
            );
            assert!(
                inspect_text_clean(safe.as_str()).is_ok(),
                "redacted text must pass clean inspection: {}",
                safe.as_str()
            );
        }
    }

    #[test]
    fn runtime_and_hyphen_prefix_rules_preserve_scope_and_longest_match() {
        for rule in KNOWN_PLAINTEXT_SECRET_PREFIX_RULES {
            let short = format!("note {}ab", rule.prefix);
            let covered_by_runtime_prefix = KNOWN_PLAINTEXT_SECRET_PREFIX_RULES
                .iter()
                .any(|other| other.runtime_value && rule.prefix.starts_with(other.prefix));
            assert_eq!(
                has_runtime_secret_value_prefix(&short),
                covered_by_runtime_prefix,
                "prefix={}",
                rule.prefix
            );
            if rule.runtime_value {
                assert!(has_runtime_secret_value_prefix(&format!(
                    "{}ab",
                    rule.prefix
                )));
                assert!(has_runtime_secret_value_prefix(&format!(
                    "note {}ab",
                    rule.prefix.to_ascii_lowercase()
                )));
                assert!(has_runtime_secret_value_prefix(&format!(
                    "note {}ab",
                    rule.prefix.to_ascii_uppercase()
                )));
            }
        }
        assert!(!has_runtime_secret_value_prefix("note ghs_ab"));
        assert!(!has_runtime_secret_value_prefix("enabled"));
        assert!(has_runtime_secret_value_prefix("-----BEGIN key"));
        assert!(has_runtime_secret_value_prefix("note bearer tok"));
        assert!(has_runtime_secret_value_prefix("note XAI-ab"));
        assert_eq!(
            match_hyphen_joined_secret_prefix(&format!("{ANTHROPIC_KEY_PREFIX}123456")),
            Some((ANTHROPIC_KEY_PREFIX, 6))
        );
        assert_eq!(
            match_hyphen_joined_secret_prefix("sk-123456789012"),
            Some(("sk-", 12))
        );
        assert_eq!(
            match_hyphen_joined_secret_prefix("cds_123456"),
            Some(("cds_", 6))
        );
    }
}
