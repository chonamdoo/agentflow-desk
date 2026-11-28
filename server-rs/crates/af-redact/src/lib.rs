#![forbid(unsafe_code)]

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write as _;

use http::HeaderMap;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const MAX_REDACT_DEPTH: usize = 8;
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

const SENSITIVE_QUERY_TOKENS: &[&str] = &[
    "token",
    "secret",
    "password",
    "ticket",
    "key",
    "authorization",
    "code",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkerStyle {
    Static,
    Sha256,
}

impl MarkerStyle {
    fn format(self, raw: &str) -> String {
        match self {
            Self::Static => "[REDACTED]".to_string(),
            Self::Sha256 => redacted_marker(raw),
        }
    }
}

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

fn marker_len_at(text: &str, idx: usize) -> Option<usize> {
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
    let lower = key.trim().to_ascii_lowercase();
    lower == "key"
        || lower == "value"
        || lower == "code"
        || lower == "id"
        || lower.ends_with("_key")
        || lower.ends_with("_code")
        || lower.ends_with("key")
        || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("passwd")
        || lower.contains("private_key")
        || lower.contains("authorization")
        || lower.contains("cookie")
        || lower.contains("credential")
        || lower.contains("ticket")
}

pub fn is_sensitive_header_name(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    SENSITIVE_HEADERS.contains(&lower.as_str())
}

fn strip_whatwg_ascii_ws(s: &str) -> Cow<'_, str> {
    if !s.bytes().any(|b| matches!(b, b'\t' | b'\r' | b'\n')) {
        return Cow::Borrowed(s);
    }
    Cow::Owned(
        s.chars()
            .filter(|&ch| !matches!(ch, '\t' | '\r' | '\n'))
            .collect(),
    )
}

fn strip_whatwg_ascii_ws_with_offsets(s: &str) -> (String, Vec<usize>) {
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

fn percent_decode_bytes(raw: &str, plus_as_space: bool) -> String {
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

fn percent_decode_preserving_plus(raw: &str) -> String {
    percent_decode_bytes(raw, false)
}

fn contains_bearer_scheme(s: &str) -> bool {
    let bytes = s.as_bytes();
    for i in 0..bytes.len() {
        if bytes.len() - i > 6
            && bytes[i..i + 6].eq_ignore_ascii_case(b"bearer")
            && bytes[i + 6].is_ascii_whitespace()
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

fn is_url_scheme_delimiter(ch: char) -> bool {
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

fn find_authority_start_monotonic(cleaned: &str, pos: usize) -> Option<usize> {
    let bytes = cleaned.as_bytes();
    if matches!(bytes[pos], b'/' | b'\\') && matches!(bytes.get(pos + 1), Some(b'/' | b'\\')) {
        let mut auth = pos + 2;
        while auth < bytes.len() && matches!(bytes[auth], b'/' | b'\\') {
            auth += 1;
        }
        return Some(auth);
    }
    if bytes[pos] == b':' {
        return find_special_scheme_authority_at_colon(cleaned, pos);
    }
    None
}

fn is_authority_terminator(ch: char) -> bool {
    ch.is_whitespace()
        || ch.is_control()
        || matches!(
            ch,
            '/' | '\\' | '?' | '#' | '"' | '<' | '>' | '`' | '{' | '}' | '[' | ']'
        )
}

fn redact_url_userinfo_with_style(text: &str, style: MarkerStyle) -> String {
    if (!text.contains('@') && !text.contains("%40"))
        || (!text.contains(':') && !text.contains('/') && !text.contains('\\'))
    {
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
        if let Some(auth_start) = find_authority_start_monotonic(cleaned, pos) {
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
                if userinfo != "[REDACTED]" && !is_exact_redacted_marker(userinfo) {
                    let (orig_start, orig_end) = match offsets {
                        Some(map) => (map[auth_start], map[at_pos + sep_len]),
                        None => (auth_start, at_pos + sep_len),
                    };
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

pub fn redact_url_userinfo(text: &str) -> String {
    redact_url_userinfo_with_style(text, MarkerStyle::Sha256)
}

fn is_key_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

fn token_matches_sensitive_query(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    !lower.is_empty()
        && (matches!(
            lower.as_str(),
            "hub.verify_token"
                | "token"
                | "ticket"
                | "key"
                | "secret"
                | "password"
                | "authorization"
                | "api_key"
                | "access_token"
                | "code"
        ) || SENSITIVE_QUERY_TOKENS
            .iter()
            .any(|needle| lower == *needle || lower.contains(needle)))
}

fn is_sensitive_query_param(decoded_k: &str) -> bool {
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

fn contains_assignment_hint(s: &str) -> bool {
    s.contains('=') || s.contains("%3d") || s.contains("%3D") || s.contains("%25")
}

fn has_decoded_assignment(raw: &str, plus_as_space: bool, on_depth_exhausted: bool) -> bool {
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

fn is_plain_query_boundary(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control() || matches!(ch, '<' | '>' | '"')
}

fn is_json_string_query_boundary(ch: char) -> bool {
    ch.is_whitespace() || ch.is_control()
}

fn scan_query_end_preserving_markers(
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

fn redact_subsegment(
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

fn redact_non_sensitive_value(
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
                if marker_len_at(raw_v, 0) == Some(raw_v.len()) {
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

fn is_remote_image_segment(seg: &str) -> bool {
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

fn ascii_contains_ignore_case(haystack: &str, needle_lower: &str) -> bool {
    let h = haystack.as_bytes();
    let n = needle_lower.as_bytes();
    h.len() >= n.len() && h.windows(n.len()).any(|w| w.eq_ignore_ascii_case(n))
}

fn redact_remote_image_token(raw: &str, depth: usize) -> String {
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
        raw_probe = decoded;
        let (dec_out, dec_changed, dec_grants) = redact_path_and_collect_grants(&raw_probe, depth);
        all_grants.extend(dec_grants);
        if dec_changed && first_dec_out.is_none() {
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
    mask_segments_matching_grants(&out, &all_grants)
}

fn is_remote_image_token_boundary(ch: char) -> bool {
    (!matches!(ch, '\t' | '\r' | '\n') && (ch as u32) <= 0x20)
        || ch == '\u{7f}'
        || matches!(ch, '"' | '<' | '>' | '{' | '}' | '?' | '#')
}

fn redact_remote_image_paths_with_depth(text: &str, depth: usize) -> String {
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
        out.push_str(&redact_remote_image_token(&text[start..i], depth));
    }
    out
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
    let userinfo_redacted = redact_url_userinfo_with_style(raw, style);
    let mut cur = redact_remote_image_token(&userinfo_redacted, depth);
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
            let u = redact_url_userinfo_with_style(&decoded, style);
            redact_remote_image_token(&u, depth)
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

pub fn redact_headers(headers: &HeaderMap) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    for (name, value) in headers {
        let lower = name.as_str().to_ascii_lowercase();
        let val = if is_sensitive_header_name(&lower) {
            "[REDACTED]".to_string()
        } else {
            let raw = String::from_utf8_lossy(value.as_bytes());
            if contains_bearer_or_cookie_token(&raw) {
                "[REDACTED]".to_string()
            } else {
                let u = redact_url_userinfo_with_style(&raw, MarkerStyle::Static);
                let q = redact_embedded_queries_with_depth(
                    &u,
                    is_plain_query_boundary,
                    MarkerStyle::Static,
                    0,
                );
                redact_remote_image_paths(&q)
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

const MAX_PLAIN_KEY_SCAN_BYTES: usize = 256;

fn scan_plain_quoted_key(text: &str, quote_pos: usize, escaped: bool) -> Option<(usize, String)> {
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
            let esc = text[i..].chars().next()?;
            i += esc.len_utf8();
            match esc {
                '"' => decoded.push('"'),
                '\\' => decoded.push('\\'),
                '/' => decoded.push('/'),
                'n' => decoded.push('\n'),
                'r' => decoded.push('\r'),
                't' => decoded.push('\t'),
                other => decoded.push(other),
            }
            continue;
        }
        let ch = text[i..].chars().next()?;
        decoded.push(ch);
        i += ch.len_utf8();
    }
    None
}

fn scan_plain_value_end(text: &str, val_start: usize, escaped_quote_mode: bool) -> usize {
    let bytes = text.as_bytes();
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

fn redact_plain_text_quoted_secrets(text: &str) -> String {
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
                    out.push_str(&text[i..val_start]);
                    let val_slice = &text[val_start..val_end];
                    let marker = redacted_marker(val_slice);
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
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn redact_json_value(val: Value, depth: usize) -> Value {
    if depth >= MAX_REDACT_DEPTH {
        let serialized = serde_json::to_string(&val).unwrap_or_default();
        return Value::String(redacted_marker(&serialized));
    }
    match val {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let mut safe_key = redact_json_key_for_display_with_depth(&k, depth + 1);
                if out.contains_key(&safe_key) {
                    let base = safe_key;
                    let mut suffix = 2usize;
                    while out.contains_key(&format!("{base}#{suffix}")) {
                        suffix += 1;
                    }
                    safe_key = format!("{base}#{suffix}");
                }
                if is_sensitive_json_key(&k) {
                    if let Value::String(ref s) = v
                        && is_exact_redacted_marker(s)
                    {
                        out.insert(safe_key, v);
                    } else {
                        let serialized = serde_json::to_string(&v).unwrap_or_default();
                        out.insert(safe_key, Value::String(redacted_marker(&serialized)));
                    }
                } else {
                    out.insert(safe_key, redact_json_value(v, depth + 1));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(
            items
                .into_iter()
                .map(|item| redact_json_value(item, depth + 1))
                .collect(),
        ),
        Value::String(s) => Value::String(redact_text_secrets_untruncated_with_depth(
            &s,
            is_json_string_query_boundary,
            depth + 1,
        )),
        other => other,
    }
}

fn redact_json_like_fail_closed(text: &str, depth: usize) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return redacted_marker(text);
    }
    let trimmed = text.trim();
    match serde_json::from_str::<Value>(trimmed) {
        Ok(val) => {
            let redacted = redact_json_value(val, depth);
            serde_json::to_string(&redacted).unwrap_or_else(|_| redacted_marker(text))
        }
        Err(_) => redacted_marker(text),
    }
}

fn redact_text_secrets_untruncated_with_depth(
    text: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
    if depth >= MAX_REDACT_DEPTH {
        return redacted_marker(text);
    }
    if contains_bearer_scheme(text) || text.to_ascii_lowercase().contains("codeden_token_") {
        return redacted_marker(text);
    }
    if text.trim_start().starts_with(['{', '[']) {
        return redact_json_like_fail_closed(text, depth);
    }
    let quoted_redacted = redact_plain_text_quoted_secrets(text);
    let userinfo_redacted = redact_url_userinfo_with_style(&quoted_redacted, MarkerStyle::Sha256);
    let query_redacted = redact_embedded_queries_with_depth(
        &userinfo_redacted,
        is_boundary,
        MarkerStyle::Sha256,
        depth,
    );
    redact_remote_image_paths_with_depth(&query_redacted, depth)
}

pub fn redact_text_secrets_untruncated_json(text: &str) -> String {
    redact_text_secrets_untruncated_with_depth(text, is_json_string_query_boundary, 0)
}

pub fn redact_location_preview(raw: &str) -> String {
    let cleaned = raw.replace('\0', "");
    truncate_preview(
        &redact_text_secrets_untruncated_with_depth(&cleaned, is_plain_query_boundary, 0),
        DEFAULT_PREVIEW_LIMIT,
    )
}

pub fn redact_sensitive_text(text: &str) -> String {
    truncate_preview(
        &redact_text_secrets_untruncated_with_depth(text, is_plain_query_boundary, 0),
        DEFAULT_PREVIEW_LIMIT,
    )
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
                out.push_str(&redact_json_key_for_display(raw));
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
