use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;

use sha2::{Digest, Sha256};

use crate::diff::JsonDoc;

const MAX_QUERY_REDACT_DEPTH: usize = 8;

pub(crate) fn sha256_short_hex(bytes: &[u8]) -> String {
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

pub fn truncate_preview(text: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (idx, ch) in text.chars().enumerate() {
        if idx >= max_chars {
            out.push_str("...");
            break;
        }
        out.push(ch);
    }
    out
}

pub fn is_sensitive_json_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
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

fn is_sensitive_query_param(decoded_key: &str) -> bool {
    let lower = decoded_key.trim().to_ascii_lowercase();
    matches!(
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
    ) || lower.contains("token")
        || lower.contains("secret")
        || lower.contains("password")
        || lower.contains("ticket")
}

fn is_exact_redacted_marker(s: &str) -> bool {
    let Some(hex) = s
        .strip_prefix("[REDACTED sha256:")
        .and_then(|rest| rest.strip_suffix(']'))
    else {
        return false;
    };
    hex.len() == 12 && hex.bytes().all(|b| b.is_ascii_hexdigit())
}

fn contains_bearer_scheme(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i + 7 <= bytes.len() {
        if bytes[i..i + 6].eq_ignore_ascii_case(b"bearer") && bytes[i + 6].is_ascii_whitespace() {
            return true;
        }
        i += 1;
    }
    false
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
                let (end_quote, closed, seg) = scan_json_like_quoted_or_eof(path, i + 1);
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
                    is_sensitive_json_key(seg.trim())
                } else {
                    segment_marks_children_sensitive(seg)
                }
        }
        JsonPathSegment::BracketQuoted { decoded } => {
            !decoded.is_empty()
                && if final_direct {
                    is_sensitive_json_key(decoded.trim())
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
                    is_sensitive_json_key(candidate.trim())
                } else {
                    segment_marks_children_sensitive(candidate)
                }
        }
    }
}

pub(crate) fn path_taints_children(path: &str) -> bool {
    let mut tainted = false;
    walk_json_path_segments(path, |segment| {
        if !tainted && segment_is_sensitive(&segment, false) {
            tainted = true;
        }
    });
    tainted
}

pub(crate) fn path_has_sensitive_segment(path: &str) -> bool {
    let mut segments = Vec::new();
    walk_json_path_segments(path, |segment| segments.push(segment));
    let total = segments.len();
    segments
        .iter()
        .enumerate()
        .any(|(idx, segment)| segment_is_sensitive(segment, idx + 1 == total))
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn percent_decode_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2])) {
                out.push((hi << 4) | lo);
                i += 3;
                continue;
            }
        } else if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn is_key_token_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

fn is_sensitive_key_match(decoded_k: &str) -> bool {
    let trimmed = decoded_k.trim();
    if is_sensitive_query_param(trimmed) {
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
        if is_sensitive_query_param(&trimmed[start..i]) {
            return true;
        }
    }
    false
}

fn contains_assignment_hint(s: &str) -> bool {
    s.contains('=') || s.contains("%3d") || s.contains("%3D") || s.contains("%25")
}

fn has_decoded_assignment(raw: &str, on_depth_exhausted: bool) -> bool {
    if raw.contains('=') {
        return true;
    }
    let mut cur = raw.to_string();
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        if !cur.contains('%') {
            return false;
        }
        let next = percent_decode_component(&cur);
        if next.contains('=') {
            return true;
        }
        if next == cur {
            return false;
        }
        cur = next;
    }
    on_depth_exhausted
}

fn segment_has_explicit_assignment(raw: &str) -> bool {
    has_decoded_assignment(raw, false)
}

fn has_encoded_assignment_fail_closed(raw: &str) -> bool {
    has_decoded_assignment(raw, true)
}

fn redact_subsegment(seg: &str, is_boundary: fn(char) -> bool, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return redacted_marker(seg);
    }
    if seg.contains('=') {
        return redact_query_string_with_depth(seg, is_boundary, depth + 1);
    }
    if contains_assignment_hint(seg) {
        let decoded = percent_decode_component(seg);
        if decoded != seg && contains_assignment_hint(&decoded) {
            let redacted_decoded =
                redact_embedded_queries_with_depth(&decoded, is_boundary, depth + 1);
            if redacted_decoded != decoded {
                return redacted_marker(&decoded);
            }
        }
    }
    seg.to_string()
}

fn redact_delimited_subpairs(
    raw_part: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
    let mut out = String::with_capacity(raw_part.len());
    let mut start = 0usize;
    for (idx, ch) in raw_part.char_indices() {
        if matches!(ch, ';' | ',') {
            let after = &raw_part[idx + ch.len_utf8()..];
            let next_end = after.find([';', ',']).unwrap_or(after.len());
            if segment_has_explicit_assignment(&after[..next_end]) {
                out.push_str(&redact_subsegment(
                    &raw_part[start..idx],
                    is_boundary,
                    depth,
                ));
                out.push(ch);
                start = idx + ch.len_utf8();
            }
        }
    }
    out.push_str(&redact_subsegment(&raw_part[start..], is_boundary, depth));
    out
}

fn redact_non_sensitive_value(raw_v: &str, is_boundary: fn(char) -> bool, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return redacted_marker(raw_v);
    }
    if let Some((before_q, after_q)) = raw_v.split_once('?') {
        let redacted_before = redact_delimited_subpairs(before_q, is_boundary, depth);
        let redacted_after = redact_query_string_with_depth(after_q, is_boundary, depth + 1);
        return format!("{redacted_before}?{redacted_after}");
    }
    redact_delimited_subpairs(raw_v, is_boundary, depth)
}

fn redact_query_string_with_depth(
    query: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return redacted_marker(query);
    }
    query
        .split('&')
        .map(|pair| {
            if let Some((raw_k, raw_v)) = pair.split_once('=') {
                let encoded_k_assignment =
                    raw_k.contains('%') && has_encoded_assignment_fail_closed(raw_k);
                let decoded_k = percent_decode_component(raw_k);
                let redacted_k = if encoded_k_assignment {
                    redact_subsegment(raw_k, is_boundary, depth)
                } else {
                    raw_k.to_string()
                };
                if is_exact_redacted_marker(raw_v) {
                    format!("{redacted_k}={raw_v}")
                } else if encoded_k_assignment || is_sensitive_key_match(&decoded_k) {
                    let decoded_v = percent_decode_component(raw_v);
                    format!("{redacted_k}={}", redacted_marker(&decoded_v))
                } else {
                    format!(
                        "{redacted_k}={}",
                        redact_non_sensitive_value(raw_v, is_boundary, depth)
                    )
                }
            } else {
                redact_subsegment(pair, is_boundary, depth)
            }
        })
        .collect::<Vec<String>>()
        .join("&")
}

pub fn redact_query_string(query: &str) -> String {
    redact_query_string_with_depth(query, is_plain_query_boundary, 0)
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
        if let Some(candidate) = text.get(i..i + 30)
            && is_exact_redacted_marker(candidate)
        {
            i += 30;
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

fn redact_embedded_queries_with_depth(
    input: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return redacted_marker(input);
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
            out.push_str(&redact_bare_query_tokens(before, is_boundary, depth));
            out.push_str(marker);
            let end = scan_query_end_preserving_markers(after_marker, 0, is_boundary, true);
            let (query_part, tail) = after_marker.split_at(end);
            if contains_assignment_hint(query_part) {
                out.push_str(&redact_query_string_with_depth(
                    query_part,
                    is_boundary,
                    depth,
                ));
            } else {
                out.push_str(query_part);
            }
            rest = tail;
        } else {
            out.push_str(&redact_bare_query_tokens(rest, is_boundary, depth));
            break;
        }
    }
    out
}

fn redact_bare_query_tokens(segment: &str, is_boundary: fn(char) -> bool, depth: usize) -> String {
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
            out.push_str(&redact_query_string_with_depth(token, is_boundary, depth));
        } else {
            out.push_str(&redact_subsegment(token, is_boundary, depth));
        }
    }
    out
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

fn scan_json_like_quoted_or_eof(text: &str, start: usize) -> (usize, bool, String) {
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

fn is_json_like_ws(ch: char) -> bool {
    ch.is_whitespace() || ch == '\u{feff}'
}

fn skip_json_ws(text: &str, mut pos: usize) -> usize {
    while let Some(ch) = text.get(pos..).and_then(|s| s.chars().next()) {
        if !is_json_like_ws(ch) {
            break;
        }
        pos += ch.len_utf8();
    }
    pos
}

fn consume_quoted_to_end_checked(text: &str, start: usize) -> (usize, bool) {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            i += 1;
            if let Some(ch) = text[i..].chars().next() {
                i += ch.len_utf8();
            }
            continue;
        }
        if b == b'"' {
            return (i + 1, true);
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
    (bytes.len(), false)
}

fn scan_json_number_end(bytes: &[u8], start: usize) -> Option<usize> {
    let mut i = start;
    if bytes.get(i) == Some(&b'-') {
        i += 1;
    }
    match bytes.get(i) {
        Some(b'0') => {
            i += 1;
        }
        Some(b'1'..=b'9') => {
            i += 1;
            while matches!(bytes.get(i), Some(b'0'..=b'9')) {
                i += 1;
            }
        }
        _ => return None,
    }
    if bytes.get(i) == Some(&b'.') {
        i += 1;
        if !matches!(bytes.get(i), Some(b'0'..=b'9')) {
            return None;
        }
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
    }
    if matches!(bytes.get(i), Some(b'e' | b'E')) {
        i += 1;
        if matches!(bytes.get(i), Some(b'+' | b'-')) {
            i += 1;
        }
        if !matches!(bytes.get(i), Some(b'0'..=b'9')) {
            return None;
        }
        while matches!(bytes.get(i), Some(b'0'..=b'9')) {
            i += 1;
        }
    }
    Some(i)
}

fn is_rfc8259_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r' | b'\n')
}

fn skip_rfc8259_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && is_rfc8259_ws(bytes[pos]) {
        pos += 1;
    }
    pos
}

fn scan_strict_json_string(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'"') {
        return None;
    }
    let mut i = start + 1;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'"' {
            return Some(i + 1);
        }
        if b == b'\\' {
            i += 1;
            let esc = *bytes.get(i)?;
            match esc {
                b'"' | b'\\' | b'/' | b'b' | b'f' | b'n' | b'r' | b't' => {
                    i += 1;
                }
                b'u' => {
                    if i + 4 >= bytes.len() {
                        return None;
                    }
                    if !bytes[i + 1..i + 5].iter().all(|h| h.is_ascii_hexdigit()) {
                        return None;
                    }
                    i += 5;
                }
                _ => return None,
            }
            continue;
        }
        if b < 0x20 {
            return None;
        }
        i += 1;
    }
    None
}

enum ContainerFrame {
    ObjExpectKeyOrClose { start: usize },
    ObjExpectKey { start: usize },
    ObjExpectCommaOrClose { start: usize },
    ArrExpectElemOrClose { start: usize },
    ArrExpectElem { start: usize },
    ArrExpectCommaOrClose { start: usize },
}

enum ValueStep {
    Complete(usize),
    Push(ContainerFrame, usize),
    Invalid,
}

struct JsonTailValidator<'a> {
    bytes: &'a [u8],
    tail_cache: Vec<u8>,
    container_end_cache: HashMap<usize, Option<usize>>,
}

impl<'a> JsonTailValidator<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            bytes: text.as_bytes(),
            tail_cache: vec![0u8; text.len() + 1],
            container_end_cache: HashMap::new(),
        }
    }

    fn slot_shift(expected_closer: Option<u8>) -> u8 {
        match expected_closer {
            None => 0,
            Some(b'}') => 2,
            Some(b']') => 4,
            Some(_) => 0,
        }
    }

    fn get_tail_cache(&self, pos: usize, expected_closer: Option<u8>) -> u8 {
        let shift = Self::slot_shift(expected_closer);
        (self.tail_cache[pos] >> shift) & 0b11
    }

    fn set_tail_cache(&mut self, pos: usize, expected_closer: Option<u8>, valid: bool) {
        let shift = Self::slot_shift(expected_closer);
        let code = if valid { 1u8 } else { 2u8 };
        self.tail_cache[pos] = (self.tail_cache[pos] & !(0b11 << shift)) | (code << shift);
    }

    fn record_tail_results(&mut self, visited: &[(usize, Option<u8>)], valid: bool) {
        for &(pos, expected) in visited {
            self.set_tail_cache(pos, expected, valid);
        }
    }

    fn scan_strict_primitive(&self, pos: usize) -> Option<usize> {
        match self.bytes.get(pos) {
            Some(b'"') => scan_strict_json_string(self.bytes, pos),
            Some(b't') if self.bytes[pos..].starts_with(b"true") => Some(pos + 4),
            Some(b'f') if self.bytes[pos..].starts_with(b"false") => Some(pos + 5),
            Some(b'n') if self.bytes[pos..].starts_with(b"null") => Some(pos + 4),
            Some(b'-' | b'0'..=b'9') => scan_json_number_end(self.bytes, pos),
            _ => None,
        }
    }

    fn scan_strict_value_step(&self, val_pos: usize) -> ValueStep {
        match self.bytes.get(val_pos) {
            Some(b'{' | b'[') => {
                if let Some(&cached) = self.container_end_cache.get(&val_pos) {
                    return match cached {
                        Some(end) => ValueStep::Complete(end),
                        None => ValueStep::Invalid,
                    };
                }
                let frame = if self.bytes[val_pos] == b'{' {
                    ContainerFrame::ObjExpectKeyOrClose { start: val_pos }
                } else {
                    ContainerFrame::ArrExpectElemOrClose { start: val_pos }
                };
                ValueStep::Push(frame, val_pos + 1)
            }
            _ => match self.scan_strict_primitive(val_pos) {
                Some(end) => ValueStep::Complete(end),
                None => ValueStep::Invalid,
            },
        }
    }

    fn scan_object_member_step(
        &self,
        cur: usize,
        f_start: usize,
        frames: &mut [ContainerFrame],
        last_idx: usize,
    ) -> ValueStep {
        if self.bytes.get(cur) != Some(&b'"') {
            return ValueStep::Invalid;
        }
        let Some(key_end) = scan_strict_json_string(self.bytes, cur) else {
            return ValueStep::Invalid;
        };
        let colon = skip_rfc8259_ws(self.bytes, key_end);
        if self.bytes.get(colon) != Some(&b':') {
            return ValueStep::Invalid;
        }
        let val_pos = skip_rfc8259_ws(self.bytes, colon + 1);
        frames[last_idx] = ContainerFrame::ObjExpectCommaOrClose { start: f_start };
        self.scan_strict_value_step(val_pos)
    }

    fn scan_strict_json_container(&mut self, start: usize) -> Option<usize> {
        if let Some(&cached) = self.container_end_cache.get(&start) {
            return cached;
        }
        let first_frame = match self.bytes.get(start) {
            Some(b'{') => ContainerFrame::ObjExpectKeyOrClose { start },
            Some(b'[') => ContainerFrame::ArrExpectElemOrClose { start },
            _ => return None,
        };
        let mut frames = vec![first_frame];
        let mut cur = start + 1;
        while !frames.is_empty() {
            cur = skip_rfc8259_ws(self.bytes, cur);
            let last_idx = frames.len() - 1;
            let mut pop_done: Option<(usize, usize)> = None;
            let mut step = ValueStep::Complete(cur);
            match frames[last_idx] {
                ContainerFrame::ObjExpectKeyOrClose { start: f_start } => {
                    if self.bytes.get(cur) == Some(&b'}') {
                        cur += 1;
                        pop_done = Some((f_start, cur));
                    } else {
                        step = self.scan_object_member_step(cur, f_start, &mut frames, last_idx);
                    }
                }
                ContainerFrame::ObjExpectKey { start: f_start } => {
                    step = self.scan_object_member_step(cur, f_start, &mut frames, last_idx);
                }
                ContainerFrame::ObjExpectCommaOrClose { start: f_start } => {
                    match self.bytes.get(cur) {
                        Some(b'}') => {
                            cur += 1;
                            pop_done = Some((f_start, cur));
                        }
                        Some(b',') => {
                            cur += 1;
                            frames[last_idx] = ContainerFrame::ObjExpectKey { start: f_start };
                            step = ValueStep::Complete(cur);
                        }
                        _ => {
                            step = ValueStep::Invalid;
                        }
                    }
                }
                ContainerFrame::ArrExpectElemOrClose { start: f_start } => {
                    if self.bytes.get(cur) == Some(&b']') {
                        cur += 1;
                        pop_done = Some((f_start, cur));
                    } else {
                        frames[last_idx] = ContainerFrame::ArrExpectCommaOrClose { start: f_start };
                        step = self.scan_strict_value_step(cur);
                    }
                }
                ContainerFrame::ArrExpectElem { start: f_start } => {
                    frames[last_idx] = ContainerFrame::ArrExpectCommaOrClose { start: f_start };
                    step = self.scan_strict_value_step(cur);
                }
                ContainerFrame::ArrExpectCommaOrClose { start: f_start } => {
                    match self.bytes.get(cur) {
                        Some(b']') => {
                            cur += 1;
                            pop_done = Some((f_start, cur));
                        }
                        Some(b',') => {
                            cur += 1;
                            frames[last_idx] = ContainerFrame::ArrExpectElem { start: f_start };
                            step = ValueStep::Complete(cur);
                        }
                        _ => {
                            step = ValueStep::Invalid;
                        }
                    }
                }
            }
            if let Some((f_start, end)) = pop_done {
                frames.pop();
                self.container_end_cache.insert(f_start, Some(end));
                if frames.is_empty() {
                    return Some(end);
                }
                continue;
            }
            match step {
                ValueStep::Complete(next_cur) => {
                    cur = next_cur;
                }
                ValueStep::Push(frame, next_cur) => {
                    frames.push(frame);
                    cur = next_cur;
                }
                ValueStep::Invalid => {
                    for frame in frames {
                        let f_start = match frame {
                            ContainerFrame::ObjExpectKeyOrClose { start }
                            | ContainerFrame::ObjExpectKey { start }
                            | ContainerFrame::ObjExpectCommaOrClose { start }
                            | ContainerFrame::ArrExpectElemOrClose { start }
                            | ContainerFrame::ArrExpectElem { start }
                            | ContainerFrame::ArrExpectCommaOrClose { start } => start,
                        };
                        self.container_end_cache.insert(f_start, None);
                    }
                    return None;
                }
            }
        }
        None
    }

    fn scan_strict_json_value(&mut self, pos: usize) -> Option<usize> {
        match self.bytes.get(pos) {
            Some(b'{' | b'[') => self.scan_strict_json_container(pos),
            _ => self.scan_strict_primitive(pos),
        }
    }

    fn is_valid_tail_from(
        &mut self,
        start_pos: usize,
        initial_expected_closer: Option<u8>,
    ) -> bool {
        let mut cur = skip_rfc8259_ws(self.bytes, start_pos);
        let mut expected_closer = initial_expected_closer;
        let mut visited: Vec<(usize, Option<u8>)> = Vec::new();
        let ok = 'tail: loop {
            let cached = self.get_tail_cache(cur, expected_closer);
            if cached != 0 {
                break 'tail cached == 1;
            }
            visited.push((cur, expected_closer));
            match self.bytes.get(cur) {
                None => break 'tail expected_closer.is_none(),
                Some(b'}') => {
                    if expected_closer == Some(b']') {
                        break 'tail false;
                    }
                    cur = skip_rfc8259_ws(self.bytes, cur + 1);
                    expected_closer = None;
                }
                Some(b']') => {
                    if expected_closer == Some(b'}') {
                        break 'tail false;
                    }
                    cur = skip_rfc8259_ws(self.bytes, cur + 1);
                    expected_closer = None;
                }
                Some(b',') => {
                    let next = skip_rfc8259_ws(self.bytes, cur + 1);
                    if self.bytes.get(next) == Some(&b'"') {
                        let Some(str_end) = scan_strict_json_string(self.bytes, next) else {
                            break 'tail false;
                        };
                        let after_str = skip_rfc8259_ws(self.bytes, str_end);
                        if self.bytes.get(after_str) == Some(&b':') {
                            if expected_closer == Some(b']') {
                                break 'tail false;
                            }
                            let val_pos = skip_rfc8259_ws(self.bytes, after_str + 1);
                            let Some(val_end) = self.scan_strict_json_value(val_pos) else {
                                break 'tail false;
                            };
                            cur = skip_rfc8259_ws(self.bytes, val_end);
                            expected_closer = Some(b'}');
                            continue;
                        }
                        if expected_closer == Some(b'}') {
                            break 'tail false;
                        }
                        cur = after_str;
                        expected_closer = Some(b']');
                        continue;
                    }
                    if expected_closer == Some(b'}') {
                        break 'tail false;
                    }
                    let Some(val_end) = self.scan_strict_json_value(next) else {
                        break 'tail false;
                    };
                    cur = skip_rfc8259_ws(self.bytes, val_end);
                    expected_closer = Some(b']');
                }
                Some(_) => break 'tail false,
            }
        };
        self.record_tail_results(&visited, ok);
        ok
    }

    fn is_valid_after_object_close(&mut self, close_brace_idx: usize) -> bool {
        self.is_valid_tail_from(close_brace_idx + 1, None)
    }
}

fn is_sensitive_member_at_eof(text: &str, pos: usize) -> bool {
    let bytes = text.as_bytes();
    let key_start = skip_json_ws(text, pos);
    if bytes.get(key_start) != Some(&b'"') {
        return false;
    }
    let (key_end, key_closed, key_decoded) = scan_json_like_quoted_or_eof(text, key_start);
    if !key_closed || !is_sensitive_json_key(key_decoded.trim()) {
        return false;
    }
    let colon = skip_json_ws(text, key_end);
    if bytes.get(colon) != Some(&b':') {
        return false;
    }
    let val_start = skip_json_ws(text, colon + 1);
    let Some(val_end) = scan_strict_json_string(bytes, val_start) else {
        return false;
    };
    skip_rfc8259_ws(bytes, val_end) == bytes.len()
}

fn consume_json_like_value<'a>(
    text: &'a str,
    val_start: usize,
    validator: &mut Option<JsonTailValidator<'a>>,
) -> usize {
    let bytes = text.as_bytes();
    let mut i = val_start;
    let mut trimmed_end = val_start;
    let mut stack: Vec<u8> = Vec::new();
    while i < bytes.len() {
        match bytes[i] {
            b'"' => {
                let (q_end, closed) = consume_quoted_to_end_checked(text, i);
                if closed {
                    i = q_end;
                    trimmed_end = i;
                } else {
                    let mut j = i;
                    while let Some(ch) = text[j..q_end].chars().next() {
                        j += ch.len_utf8();
                        if !is_json_like_ws(ch) {
                            trimmed_end = j;
                        }
                    }
                    i = q_end;
                }
            }
            b'{' => {
                stack.push(b'}');
                i += 1;
                trimmed_end = i;
            }
            b'[' => {
                stack.push(b']');
                i += 1;
                trimmed_end = i;
            }
            b'}' => {
                if stack.is_empty() {
                    let tv = validator.get_or_insert_with(|| JsonTailValidator::new(text));
                    if tv.is_valid_after_object_close(i) {
                        break;
                    }
                    i += 1;
                    trimmed_end = i;
                    continue;
                }
                if stack.last() == Some(&b'}') {
                    stack.pop();
                }
                i += 1;
                trimmed_end = i;
            }
            b']' => {
                if stack.last() == Some(&b']') {
                    stack.pop();
                }
                i += 1;
                trimmed_end = i;
            }
            b',' if stack.is_empty() => {
                let tv = validator.get_or_insert_with(|| JsonTailValidator::new(text));
                if tv.is_valid_tail_from(i, Some(b'}')) || is_sensitive_member_at_eof(text, i + 1) {
                    break;
                }
                i += 1;
                trimmed_end = i;
            }
            _ => {
                let Some(ch) = text[i..].chars().next() else {
                    break;
                };
                i += ch.len_utf8();
                if !is_json_like_ws(ch) {
                    trimmed_end = i;
                }
            }
        }
    }
    trimmed_end
}

fn maybe_redact_decoded_string(decoded: &str, depth: usize) -> Option<String> {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return Some(redacted_marker(decoded));
    }
    if contains_bearer_scheme(decoded) || decoded.to_ascii_lowercase().contains("codeden_token_") {
        return Some(redacted_marker(decoded));
    }
    let step1 = if decoded.contains('"') {
        redact_json_like_secrets_with_depth(decoded, depth + 1)
    } else {
        decoded.to_string()
    };
    let step2 = redact_url_userinfo(&step1);
    let step3 =
        redact_embedded_queries_with_depth(&step2, is_json_string_query_boundary, depth + 1);
    let step4 = redact_remote_image_paths(&step3);
    (step4 != decoded).then_some(step4)
}

fn redact_json_like_secrets_with_depth(text: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return redacted_marker(text);
    }
    if !text.contains('"') {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut validator: Option<JsonTailValidator> = None;
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            let (str_end, closed, decoded) = scan_json_like_quoted_or_eof(text, i);
            if !closed {
                if let Some(inner) = maybe_redact_decoded_string(&decoded, depth) {
                    out.push('"');
                    push_json_escaped_inner(&inner, &mut out);
                    break;
                }
                out.push_str(&text[i..]);
                break;
            }
            let colon_pos = skip_json_ws(text, str_end);
            if bytes.get(colon_pos) == Some(&b':') {
                let rewritten_key = maybe_redact_decoded_string(&decoded, depth);
                if is_sensitive_json_key(decoded.trim()) {
                    let val_start = skip_json_ws(text, colon_pos + 1);
                    let val_end = consume_json_like_value(text, val_start, &mut validator);
                    if val_end > val_start {
                        if let Some(inner) = rewritten_key {
                            push_json_escaped_str(&inner, &mut out);
                            out.push_str(&text[str_end..val_start]);
                        } else {
                            out.push_str(&text[i..val_start]);
                        }
                        let val_slice = &text[val_start..val_end];
                        if bytes.get(val_start) == Some(&b'"') {
                            let (quoted_end, quoted_closed, decoded_val) =
                                scan_json_like_quoted_or_eof(text, val_start);
                            if quoted_closed
                                && quoted_end == val_end
                                && is_exact_redacted_marker(&decoded_val)
                            {
                                out.push_str(val_slice);
                                i = val_end;
                                continue;
                            }
                        }
                        let _ = write!(out, "\"{}\"", redacted_marker(val_slice));
                        i = val_end;
                        continue;
                    }
                }
                if let Some(inner) = rewritten_key {
                    push_json_escaped_str(&inner, &mut out);
                } else {
                    out.push_str(&text[i..str_end]);
                }
                i = str_end;
                continue;
            }
            let rewritten_inner = maybe_redact_decoded_string(&decoded, depth);
            let q = str_end - 1;
            let (next_end, next_closed, _) = scan_json_like_quoted_or_eof(text, q);
            if next_closed && bytes.get(skip_json_ws(text, next_end)) == Some(&b':') {
                if let Some(inner) = rewritten_inner {
                    out.push('"');
                    push_json_escaped_inner(&inner, &mut out);
                } else {
                    out.push_str(&text[i..q]);
                }
                i = q;
                continue;
            }
            if let Some(inner) = rewritten_inner {
                push_json_escaped_str(&inner, &mut out);
            } else {
                out.push_str(&text[i..str_end]);
            }
            i = str_end;
            continue;
        }
        if let Some(ch) = text[i..].chars().next() {
            out.push(ch);
            i += ch.len_utf8();
        } else {
            break;
        }
    }
    out
}

fn redact_json_like_secrets(text: &str) -> String {
    redact_json_like_secrets_with_depth(text, 0)
}

fn contains_ascii_case_insensitive_ignoring_whatwg_ws(text: &str, needle: &[u8]) -> bool {
    let bytes = text.as_bytes();
    for start in 0..bytes.len() {
        if matches!(bytes[start], b'\t' | b'\r' | b'\n') {
            continue;
        }
        let mut ni = 0;
        let mut bi = start;
        while bi < bytes.len() && ni < needle.len() {
            let b = bytes[bi];
            if matches!(b, b'\t' | b'\r' | b'\n') {
                bi += 1;
                continue;
            }
            if !b.eq_ignore_ascii_case(&needle[ni]) {
                break;
            }
            bi += 1;
            ni += 1;
        }
        if ni == needle.len() {
            return true;
        }
    }
    false
}

fn strip_whatwg_ascii_ws(s: &str) -> String {
    if !s.contains(['\t', '\r', '\n']) {
        return s.to_string();
    }
    s.chars()
        .filter(|ch| !matches!(ch, '\t' | '\r' | '\n'))
        .collect()
}

fn percent_decode_url_preserving_plus(raw: &str) -> String {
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
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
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

fn redact_path_segments_pass(
    norm_path: &str,
    preserve_leading: bool,
    preserve_trailing: bool,
    grants: &mut BTreeSet<String>,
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
                grants.insert(seg.to_string());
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
        if seg == ".."
            || seg.eq_ignore_ascii_case("%2e%2e")
            || seg.eq_ignore_ascii_case(".%2e")
            || seg.eq_ignore_ascii_case("%2e.")
        {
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

fn redact_path_only(path: &str) -> (String, bool, BTreeSet<String>) {
    let norm = path.replace('\\', "/");
    let preserve_leading = path.starts_with(['/', '\\']);
    let preserve_trailing = path.ends_with(['/', '\\']);
    let mut grants = BTreeSet::new();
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
) -> (String, bool, BTreeSet<String>) {
    let (base, suffix) = match candidate.find(['?', '#']) {
        Some(idx) => (&candidate[..idx], Some(&candidate[idx..])),
        None => (candidate, None),
    };
    let (prefix, path_part) = split_url_authority_and_path(base);
    let (redacted_path, path_changed, grants) = if path_part.is_empty() {
        (String::new(), false, BTreeSet::new())
    } else {
        redact_path_only(path_part)
    };
    let (redacted_suffix, suffix_changed) = match suffix {
        Some(rest) if depth < MAX_QUERY_REDACT_DEPTH => {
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

fn layer_matches_any_grant(cur: &str, grants: &BTreeSet<String>) -> bool {
    grants.contains(cur)
        || cur
            .split(['/', '\\', '?', '#'])
            .any(|sub| !sub.is_empty() && grants.contains(sub))
}

fn segment_matches_any_grant(seg: &str, grants: &BTreeSet<String>) -> bool {
    if seg.is_empty() || is_exact_redacted_marker(seg) || grants.is_empty() {
        return false;
    }
    let cleaned_seg = strip_whatwg_ascii_ws(seg);
    if layer_matches_any_grant(&cleaned_seg, grants) {
        return true;
    }
    let mut cur = cleaned_seg;
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        if !cur.contains('%') {
            break;
        }
        let next = strip_whatwg_ascii_ws(&percent_decode_url_preserving_plus(&cur));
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

fn mask_segments_matching_grants(url_or_path: &str, grants: &BTreeSet<String>) -> String {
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

fn redact_remote_image_token(raw: &str, depth: usize) -> String {
    if !raw.contains('%')
        && !contains_ascii_case_insensitive_ignoring_whatwg_ws(raw, b"remote-image")
    {
        return raw.to_string();
    }
    let cleaned = strip_whatwg_ascii_ws(raw);
    let (a_out, a_changed, a_grants) = redact_path_and_collect_grants(&cleaned, depth);
    let mut all_grants = a_grants;
    let mut first_dec_out: Option<String> = None;
    let mut raw_probe = cleaned;
    for _ in 0..MAX_QUERY_REDACT_DEPTH {
        if !raw_probe.contains('%') {
            break;
        }
        let decoded_raw = percent_decode_url_preserving_plus(&raw_probe);
        let decoded = strip_whatwg_ascii_ws(&decoded_raw);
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
    let mut out = if a_changed {
        a_out
    } else if let Some(dec_out) = first_dec_out {
        dec_out
    } else {
        return raw.to_string();
    };
    out = mask_segments_matching_grants(&out, &all_grants);
    out
}

fn is_remote_image_token_boundary(ch: char) -> bool {
    (!matches!(ch, '\t' | '\r' | '\n') && (ch as u32) <= 0x20)
        || ch == '\u{7f}'
        || matches!(ch, '"' | '<' | '>' | '{' | '}' | '?' | '#')
}

fn redact_remote_image_paths_with_depth(text: &str, depth: usize) -> String {
    if depth >= MAX_QUERY_REDACT_DEPTH {
        return text.to_string();
    }
    if !text.contains('%')
        && !contains_ascii_case_insensitive_ignoring_whatwg_ws(text, b"remote-image")
    {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < bytes.len() {
        if let Some(candidate) = text.get(i..i + 30)
            && is_exact_redacted_marker(candidate)
        {
            out.push_str(candidate);
            i += 30;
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
            if let Some(candidate) = text.get(i..i + 30)
                && is_exact_redacted_marker(candidate)
            {
                i += 30;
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

pub(crate) fn redact_remote_image_paths(text: &str) -> String {
    redact_remote_image_paths_with_depth(text, 0)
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
    scheme.eq_ignore_ascii_case(b"http")
        || scheme.eq_ignore_ascii_case(b"https")
        || scheme.eq_ignore_ascii_case(b"ws")
        || scheme.eq_ignore_ascii_case(b"wss")
        || scheme.eq_ignore_ascii_case(b"ftp")
        || scheme.eq_ignore_ascii_case(b"file")
}

fn collect_scheme_before_colon(text: &str, colon_idx: usize) -> Option<Vec<u8>> {
    let bytes = text.as_bytes();
    let mut rev = Vec::new();
    let mut idx = colon_idx;
    while idx > 0 {
        let b = bytes[idx - 1];
        if matches!(b, b'\t' | b'\r' | b'\n') {
            idx -= 1;
            continue;
        }
        if b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.') {
            rev.push(b);
            idx -= 1;
            continue;
        }
        break;
    }
    if rev.is_empty() {
        return None;
    }
    if let Some(prev) = text[..idx].chars().next_back()
        && !is_url_scheme_delimiter(prev)
    {
        return None;
    }
    rev.reverse();
    rev[0].is_ascii_alphabetic().then_some(rev)
}

fn skip_whatwg_ws_bytes(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && matches!(bytes[pos], b'\t' | b'\r' | b'\n') {
        pos += 1;
    }
    pos
}

fn find_url_authority_start(text: &str, i: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if bytes[i] == b':' {
        let scheme = collect_scheme_before_colon(text, i)?;
        let mut pos = skip_whatwg_ws_bytes(bytes, i + 1);
        if is_whatwg_special_scheme(&scheme) {
            while pos < bytes.len() && matches!(bytes[pos], b'/' | b'\\' | b'\t' | b'\r' | b'\n') {
                pos += 1;
            }
            return Some(pos);
        }
        if matches!(bytes.get(pos), Some(b'/' | b'\\')) {
            pos = skip_whatwg_ws_bytes(bytes, pos + 1);
            if matches!(bytes.get(pos), Some(b'/' | b'\\')) {
                return Some(skip_whatwg_ws_bytes(bytes, pos + 1));
            }
        }
        return None;
    }
    if bytes[i] == b'/' {
        if let Some(prev) = text[..i].chars().next_back()
            && (!is_url_scheme_delimiter(prev) || prev == ':')
        {
            return None;
        }
        let next = skip_whatwg_ws_bytes(bytes, i + 1);
        if bytes.get(next) == Some(&b'/') {
            return Some(skip_whatwg_ws_bytes(bytes, next + 1));
        }
    }
    None
}

fn redact_url_userinfo(text: &str) -> String {
    if (!text.contains('@') && !text.contains("%40"))
        || (!text.contains(':') && !text.contains('/'))
    {
        return text.to_string();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut copied = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(candidate) = text.get(i..i + 30)
            && is_exact_redacted_marker(candidate)
        {
            i += 30;
            continue;
        }
        if let Some(auth_start) = find_url_authority_start(text, i) {
            let mut k = auth_start;
            let mut last_at: Option<(usize, usize)> = None;
            while k < bytes.len() {
                if let Some(candidate) = text.get(k..k + 30)
                    && is_exact_redacted_marker(candidate)
                {
                    k += 30;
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
                let Some(ch) = text[k..].chars().next() else {
                    break;
                };
                if matches!(ch, '\t' | '\r' | '\n') {
                    k += 1;
                    continue;
                }
                if ch.is_whitespace()
                    || ch.is_control()
                    || matches!(
                        ch,
                        '/' | '\\' | '?' | '#' | '"' | '<' | '>' | '`' | '{' | '}' | '[' | ']'
                    )
                {
                    break;
                }
                k += ch.len_utf8();
            }
            if let Some((at_pos, sep_len)) = last_at
                && at_pos > auth_start
            {
                let userinfo = &text[auth_start..at_pos];
                let cleaned_userinfo = strip_whatwg_ascii_ws(userinfo);
                if !cleaned_userinfo.is_empty() {
                    out.push_str(&text[copied..auth_start]);
                    if is_exact_redacted_marker(&cleaned_userinfo) {
                        out.push_str(userinfo);
                    } else {
                        out.push_str(&redacted_marker(&cleaned_userinfo));
                    }
                    out.push_str(&text[at_pos..at_pos + sep_len]);
                    i = at_pos + sep_len;
                    copied = i;
                    continue;
                }
            }
            i = auth_start;
            continue;
        }
        let Some(ch) = text[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
    }
    if copied == 0 {
        return text.to_string();
    }
    out.push_str(&text[copied..]);
    out
}

fn redact_text_secrets_untruncated(text: &str, is_boundary: fn(char) -> bool) -> String {
    if contains_bearer_scheme(text) || text.to_ascii_lowercase().contains("codeden_token_") {
        return redacted_marker(text);
    }
    let json_redacted = redact_json_like_secrets(text);
    let userinfo_redacted = redact_url_userinfo(&json_redacted);
    let query_redacted = redact_embedded_queries_with_depth(&userinfo_redacted, is_boundary, 0);
    redact_remote_image_paths(&query_redacted)
}

pub fn redact_location_preview(raw: &str) -> String {
    let cleaned = raw.replace('\0', "");
    truncate_preview(
        &redact_text_secrets_untruncated(&cleaned, is_plain_query_boundary),
        200,
    )
}

pub fn redact_sensitive_text(text: &str) -> String {
    truncate_preview(
        &redact_text_secrets_untruncated(text, is_plain_query_boundary),
        200,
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

fn push_json_escaped_inner(s: &str, out: &mut String) {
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
}

fn push_json_escaped_str(s: &str, out: &mut String) {
    out.push('"');
    push_json_escaped_inner(s, out);
    out.push('"');
}

fn write_json_doc(doc: &JsonDoc, out: &mut String) {
    match doc {
        JsonDoc::Null => out.push_str("null"),
        JsonDoc::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        JsonDoc::Number(raw) => out.push_str(raw),
        JsonDoc::String(s) => push_json_escaped_str(s, out),
        JsonDoc::Array(items) => {
            out.push('[');
            for (idx, item) in items.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                write_json_doc(item, out);
            }
            out.push(']');
        }
        JsonDoc::Object(map) => {
            out.push('{');
            for (idx, (k, v)) in map.iter().enumerate() {
                if idx > 0 {
                    out.push(',');
                }
                push_json_escaped_str(k, out);
                out.push(':');
                write_json_doc(v, out);
            }
            out.push('}');
        }
    }
}

pub(crate) fn serialize_json_doc(doc: &JsonDoc) -> String {
    let mut out = String::new();
    write_json_doc(doc, &mut out);
    out
}

pub(crate) fn redact_json_key_for_display(key: &str) -> String {
    redact_text_secrets_untruncated(key, is_json_string_query_boundary)
}

pub(crate) fn redact_json_path_for_display(path: &str) -> String {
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

pub(crate) fn redact_json_doc(doc: &JsonDoc) -> JsonDoc {
    match doc {
        JsonDoc::Object(map) => {
            let mut out = std::collections::BTreeMap::new();
            for (k, v) in map {
                let mut safe_key = redact_json_key_for_display(k);
                if out.contains_key(&safe_key) {
                    let base = safe_key;
                    let mut suffix = 2usize;
                    while out.contains_key(&format!("{base}#{suffix}")) {
                        suffix += 1;
                    }
                    safe_key = format!("{base}#{suffix}");
                }
                if is_sensitive_json_key(k.trim()) {
                    if let JsonDoc::String(s) = v
                        && is_exact_redacted_marker(s)
                    {
                        out.insert(safe_key, v.clone());
                    } else {
                        let serialized = serialize_json_doc(v);
                        out.insert(safe_key, JsonDoc::String(redacted_marker(&serialized)));
                    }
                } else {
                    out.insert(safe_key, redact_json_doc(v));
                }
            }
            JsonDoc::Object(out)
        }
        JsonDoc::Array(items) => JsonDoc::Array(items.iter().map(redact_json_doc).collect()),
        JsonDoc::String(s) => JsonDoc::String(redact_text_secrets_untruncated(
            s,
            is_json_string_query_boundary,
        )),
        other => other.clone(),
    }
}

pub(crate) fn format_json_doc_preview(path: &str, doc: &JsonDoc) -> String {
    if path_has_sensitive_segment(path) {
        if let JsonDoc::String(s) = doc
            && is_exact_redacted_marker(s)
        {
            return s.clone();
        }
        let serialized = serialize_json_doc(doc);
        return redacted_marker(&serialized);
    }
    let redacted = redact_json_doc(doc);
    let serialized = serialize_json_doc(&redacted);
    truncate_preview(&serialized, 200)
}

pub fn format_raw_number_preview_str(path: &str, raw: &str) -> String {
    if path_has_sensitive_segment(path) {
        return redacted_marker(raw);
    }
    truncate_preview(raw, 200)
}

pub fn redact_header_preview(name: &str, value: &str) -> String {
    let cleaned = value.replace('\0', "");
    if name.eq_ignore_ascii_case("set-cookie") {
        return redacted_marker(&cleaned);
    }
    if name.eq_ignore_ascii_case("location") || name.eq_ignore_ascii_case("referer") {
        return redact_location_preview(&cleaned);
    }
    redact_sensitive_text(&cleaned)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use crate::diff::parse_json_doc;

    use super::*;

    fn single_field_doc_preview(value: &str) -> String {
        let doc = JsonDoc::Object(BTreeMap::from([(
            "v".to_string(),
            JsonDoc::String(value.to_string()),
        )]));
        format_json_doc_preview("$", &doc)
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

        let doc = parse_json_doc(
            br#"{
                "a_safe": "visible",
                "message": "check /ws?%74icket=TKT_VAL&%70assword=PW_VAL",
                "apiKey": "ak_1",
                "token": "tok_1",
                "secret": "sec_1",
                "password": "pw_1",
                "ticket": "tkt_1",
                "value": "val_1",
                "key": "k_1"
            }"#,
        )
        .unwrap();
        let preview = format_json_doc_preview("$", &doc);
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

        let doc = parse_json_doc(
            br#"{"redirect":"https://cb.example/hook?token=sec)ret]val}tail&ok=1"}"#,
        )
        .unwrap();
        let preview = format_json_doc_preview("$", &doc);
        for leak in ["sec)", "ret]", "val}", "tail"] {
            assert!(!preview.contains(leak), "leaked {leak} in {preview}");
        }
        assert!(preview.contains("ok=1"));
    }

    #[test]
    fn redacts_single_quoted_keys_urls_and_fragment_queries_in_plain_and_json() {
        let plain_cases = [
            "err: 'key=mysecret'",
            "url: 'https://host/cb?key=mysecret'",
            "https://host/cb?token=sec'ret_tail&ok=1",
            "https://host/cb?a=1#ticket=mysecret",
        ];
        for input in plain_cases {
            let out = redact_sensitive_text(input);
            for leak in ["mysecret", "sec'ret_tail", "ret_tail"] {
                assert!(!out.contains(leak), "leaked {leak} in {out} from {input}");
            }
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing redaction marker in {out} from {input}"
            );

            let preview = single_field_doc_preview(input);
            for leak in ["mysecret", "sec'ret_tail", "ret_tail"] {
                assert!(!preview.contains(leak), "leaked {leak} in {preview}");
            }
            assert!(
                preview.contains("[REDACTED sha256:"),
                "missing redaction marker in {preview}"
            );
        }
    }

    #[test]
    fn redacts_nested_queries_encoded_keys_commas_and_delimiters_in_plain_and_json() {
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

            let json_out = single_field_doc_preview(input);
            for leak in forbidden {
                assert!(
                    !json_out.contains(leak),
                    "json leaked {leak} in {json_out} from {input}"
                );
            }
            assert!(
                json_out.contains("[REDACTED sha256:"),
                "json missing redaction marker in {json_out} from {input}"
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

            let json_out = single_field_doc_preview(input);
            for leak in forbidden {
                assert!(
                    !json_out.contains(leak),
                    "json leaked {leak} in {json_out} from {input}"
                );
            }
            assert!(
                json_out.contains("[REDACTED sha256:"),
                "json missing redaction marker in {json_out} from {input}"
            );
        }
    }

    #[test]
    fn redacts_bracketed_non_ascii_and_multi_encoded_queries_in_plain_and_json() {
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

            let json_out = single_field_doc_preview(input);
            for leak in forbidden {
                assert!(
                    !json_out.contains(leak),
                    "json leaked {leak} in {json_out} from {input}"
                );
            }
            assert!(
                json_out.contains("[REDACTED sha256:"),
                "json missing redaction marker in {json_out} from {input}"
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

            let json_out = single_field_doc_preview(input);
            for leak in forbidden {
                assert!(
                    !json_out.contains(leak),
                    "json leaked {leak} in {json_out} from {input}"
                );
            }
            assert!(
                json_out.contains("[REDACTED sha256:"),
                "json missing redaction marker in {json_out} from {input}"
            );
        }
    }

    #[test]
    fn redacts_json_like_secrets_in_unparseable_text_and_bytes_previews() {
        let deep = format!(
            "{{\"token\":1e400,\"nested\":{}1{}}}",
            "[".repeat(140),
            "]".repeat(140)
        );
        let cases = [
            (deep.as_str(), &["1e400"][..]),
            (r#"{"token":"S3CRET","s":"\ud800"}"#, &["S3CRET"][..]),
            (r#"{"token":12345,"s":"\ud800"}"#, &["12345"][..]),
            (r#"{"secret":987654,}"#, &["987654"][..]),
            (r#"{"token":"UNCLOSED_SECRET"#, &["UNCLOSED_SECRET"][..]),
            (r#"{"tok\u0065n":987654,"s":"\ud800"}"#, &["987654"][..]),
            (
                r#"{"secret":{"nested":"OBJ_SECRET"},"ok":true}"#,
                &["OBJ_SECRET"][..],
            ),
            (
                r#"{"msg":"{\"token\":\"NESTED_S3CRET\"}","s":"\ud800"}"#,
                &["NESTED_S3CRET"][..],
            ),
            (r#"x" {"token":"STRAY_S3CRET"}"#, &["STRAY_S3CRET"][..]),
            (
                r#"x" a," token":"STRAY_SP_S3CRET""#,
                &["STRAY_SP_S3CRET"][..],
            ),
            (r#"fn("{\"token\":\"FN_S3CRET\"}")"#, &["FN_S3CRET"][..]),
            (r#"x="{\"token\":\"SEMI_S3CRET\"}";"#, &["SEMI_S3CRET"][..]),
            (
                r#"{"msg":"{\"token\":\"UNCLOSED_NEST_S3CRET\""#,
                &["UNCLOSED_NEST_S3CRET"][..],
            ),
            (r#"{"pairing":{"code":"PAIR-1234"}}"#, &["PAIR-1234"][..]),
            (
                r#"{"code":"dc_secret_xyz","exitCode":42}"#,
                &["dc_secret_xyz"][..],
            ),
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
            (
                r#"{"{\"code\":\"KEY_S3CRET\"}":1,"s":"\ud800"}"#,
                &["KEY_S3CRET"][..],
            ),
            (
                r#"{"{\"token\":\"KEY_S3CRET\"}":{"secret":"INNER_S3CRET"},"s":"\ud800"}"#,
                &["KEY_S3CRET", "INNER_S3CRET"][..],
            ),
        ];
        for (input, forbidden) in cases {
            let out = format_bytes_preview(input.as_bytes());
            for leak in forbidden {
                assert!(!out.contains(leak), "leaked {leak} in {out} from {input}");
            }
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing redaction marker in {out} from {input}"
            );
        }
        let valid_key_doc = crate::diff::parse_json_doc(
            br#"{"{\"code\":\"KEY_S3CRET\"}":1,"{\"token\":\"TOK_KEY\"}":{"secret":"INNER_S3CRET"}}"#,
        )
        .unwrap();
        let valid_key_preview = format_json_doc_preview("$", &valid_key_doc);
        assert!(!valid_key_preview.contains("KEY_S3CRET"));
        assert!(!valid_key_preview.contains("TOK_KEY"));
        assert!(!valid_key_preview.contains("INNER_S3CRET"));
        assert_eq!(valid_key_preview.matches("[REDACTED sha256:").count(), 3);

        let trimmed_doc = crate::diff::parse_json_doc(br#"{"code ":"dc_secret"}"#).unwrap();
        let trimmed_preview = format_json_doc_preview("$", &trimmed_doc);
        assert!(!trimmed_preview.contains("dc_secret"));
        assert!(trimmed_preview.contains("[REDACTED sha256:"));

        let colliding_doc =
            crate::diff::parse_json_doc(br#"{"x?token=A":"first","x?token=%41":"second"}"#)
                .unwrap();
        let JsonDoc::Object(colliding_map) = redact_json_doc(&colliding_doc) else {
            panic!("expected redacted object");
        };
        assert_eq!(colliding_map.len(), 2);
        let vals: Vec<_> = colliding_map.values().collect();
        assert_ne!(vals[0], vals[1]);
        assert!(
            colliding_map
                .keys()
                .all(|k| !k.contains("token=A") && !k.contains("%41"))
        );
        assert!(colliding_map.keys().any(|k| k.ends_with("#2")));

        let colliding_nonsens_doc =
            crate::diff::parse_json_doc(br#"{"x?key=A":"first","x?key=%41":"second"}"#).unwrap();
        let JsonDoc::Object(colliding_nonsens_map) = redact_json_doc(&colliding_nonsens_doc) else {
            panic!("expected redacted object");
        };
        assert_eq!(colliding_nonsens_map.len(), 2);
        let nonsens_vals: Vec<_> = colliding_nonsens_map.values().collect();
        assert!(nonsens_vals.contains(&&JsonDoc::String("first".to_string())));
        assert!(nonsens_vals.contains(&&JsonDoc::String("second".to_string())));
        assert!(colliding_nonsens_map.keys().any(|k| k.ends_with("#2")));

        for escaped_input in [
            r#"{"https://x\u003ftoken\u003dESC_S3CRET":1,"s":"\ud800""#,
            r#"{"u":"https://x\u003ftoken\u003dVAL_S3CRET","s":"\ud800""#,
            r#"{"u":"Bearer\u0020ESC_BEARER","s":"\ud800""#,
        ] {
            let out = format_bytes_preview(escaped_input.as_bytes());
            assert!(!out.contains("ESC_S3CRET"), "leaked in {out}");
            assert!(!out.contains("VAL_S3CRET"), "leaked in {out}");
            assert!(!out.contains("ESC_BEARER"), "leaked in {out}");
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing redaction in {out}"
            );
        }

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

        for colonless_input in [
            r#"["Bearer\u0020NO_COLON_S3CRET""#,
            r#"["/cb\u003ftoken\u003dNO_COLON_TOK""#,
            "Bearer\tTAB_S3CRET",
            "Bearer\nNL_S3CRET",
        ] {
            let out = format_bytes_preview(colonless_input.as_bytes());
            assert!(!out.contains("NO_COLON_S3CRET"), "leaked in {out}");
            assert!(!out.contains("NO_COLON_TOK"), "leaked in {out}");
            assert!(!out.contains("TAB_S3CRET"), "leaked in {out}");
            assert!(!out.contains("NL_S3CRET"), "leaked in {out}");
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing redaction in {out}"
            );
        }

        let no_double = redact_sensitive_text(r#"{"u":"https://x?token=S"}"#);
        assert_eq!(no_double.matches("[REDACTED sha256:").count(), 1);
        assert!(no_double.contains(&redacted_marker("S")));

        let existing_marker_json = r#"{"token":"[REDACTED sha256:0123456789ab]"}"#;
        let existing_doc = crate::diff::parse_json_doc(existing_marker_json.as_bytes()).unwrap();
        assert_eq!(
            serialize_json_doc(&redact_json_doc(&existing_doc)),
            existing_marker_json
        );
        assert_eq!(
            format_json_doc_preview("$", &existing_doc),
            existing_marker_json
        );
        assert_eq!(
            format_json_doc_preview(
                "$.token",
                &JsonDoc::String("[REDACTED sha256:0123456789ab]".to_string())
            ),
            "[REDACTED sha256:0123456789ab]"
        );
        assert_eq!(
            redact_sensitive_text(existing_marker_json),
            existing_marker_json
        );
        assert!(path_has_sensitive_segment(r#"$["credential?"]"#));
        assert!(path_has_sensitive_segment(r#"$["password?"]"#));
        assert!(path_has_sensitive_segment(r#"$["https://x?token=S"]"#));
        assert!(!path_has_sensitive_segment(r#"$["https://x?token=S"].ts"#));
        assert!(!path_taints_children(r#"$["https://x?token=S"]"#));
        assert!(path_taints_children(r#"$["credential?"]"#));

        let upper_marker_json = r#"{"token":"[REDACTED sha256:0123456789AB]"}"#;
        let upper_doc = crate::diff::parse_json_doc(upper_marker_json.as_bytes()).unwrap();
        assert_eq!(
            serialize_json_doc(&redact_json_doc(&upper_doc)),
            upper_marker_json
        );
        assert_eq!(redact_sensitive_text(upper_marker_json), upper_marker_json);

        let id_bad = r#"{"id":"grant_secret_1","instanceId":"inst-42","s":"\ud800"}"#;
        let id_out = format_bytes_preview(id_bad.as_bytes());
        assert!(!id_out.contains("grant_secret_1"));
        assert!(id_out.contains("inst-42"));
        assert!(id_out.contains("[REDACTED sha256:"));

        for ws_input in [
            "{\"id\"\x0c:\"grant_ff_secret\"}",
            "{\"id\"\x0b:\"grant_vt_secret\"}",
            "{\"id\"\u{00a0}:\"grant_nbsp_secret\"}",
            "{\"id\"\u{feff}:\"grant_bom_secret\"}",
            "{\"id\":\x0c123456\u{00a0},\"ok\":true}",
            "{\"id\":\u{feff}987654\u{00a0}}",
        ] {
            let out = format_bytes_preview(ws_input.as_bytes());
            assert!(!out.contains("grant_"), "leaked in {out}");
            assert!(!out.contains("123456"), "leaked in {out}");
            assert!(!out.contains("987654"), "leaked in {out}");
            assert!(
                out.contains("[REDACTED sha256:"),
                "missing redaction in {out}"
            );
        }

        let prim_unicode = format_bytes_preview("{\"id\":grant\u{00a0}secret}".as_bytes());
        assert!(!prim_unicode.contains("grant"), "leaked in {prim_unicode}");
        assert!(!prim_unicode.contains("secret"), "leaked in {prim_unicode}");
        assert!(prim_unicode.contains("[REDACTED sha256:"));

        let prim_space = redact_sensitive_text(r#"{"id":grant secret, "ok":1}"#);
        assert!(!prim_space.contains("grant"));
        assert!(!prim_space.contains("secret"));
        assert!(prim_space.ends_with(r#", "ok":1}"#));

        let prim_trailing_ws = redact_sensitive_text(r#"{"id": true  , "ok": 1}"#);
        assert!(prim_trailing_ws.ends_with(r#"  , "ok": 1}"#));
        assert!(!prim_trailing_ws.contains("true"));

        for (raw, leak) in [
            (r#"{"token":S3"CRET"}"#, "CRET"),
            (r#"{"token":abc"SECRET"#, "SECRET"),
            (r#"{"token":"S3"CRET"}"#, "CRET"),
            (r#"{"token":[1]SECRET}"#, "SECRET"),
            (r#"{"token":{"a":1}SECRET}"#, "SECRET"),
            (r#"{"token":S3"C,RET"}"#, "RET"),
            (
                r#"{"token":"[REDACTED sha256:0123456789ab]"SECRET}"#,
                "SECRET",
            ),
        ] {
            let plain = format_bytes_preview(raw.as_bytes());
            assert!(!plain.contains(leak), "leaked {leak} in {plain}");
            assert!(plain.contains("[REDACTED sha256:"));
        }
        let exit_out = redact_sensitive_text(r#"{"code":"dc_secret_xyz","exitCode":42}"#);
        assert!(exit_out.contains("\"exitCode\":42"));
        assert!(!exit_out.contains("dc_secret_xyz"));

        assert_eq!(
            redact_sensitive_text(r#"{"a_safe":"visible","ok":true}"#),
            r#"{"a_safe":"visible","ok":true}"#
        );
        assert_eq!(redact_sensitive_text(r#""\é": "ok""#), r#""\é": "ok""#);
        let win_path = r#"{"e":"open \"C:\\Users\\Éric\": x"}"#;
        assert!(!redact_sensitive_text(win_path).is_empty());

        let mut big_inner = String::from("{");
        for idx in 0..1200 {
            if idx > 0 {
                big_inner.push(',');
            }
            let _ = write!(big_inner, "\\\"k{idx}\\\":{idx}");
        }
        big_inner.push('}');
        let large_js = format!("JSON.parse(\"{big_inner}\")");
        let start = std::time::Instant::now();
        let _ = redact_sensitive_text(&large_js);
        assert!(
            start.elapsed() < std::time::Duration::from_millis(500),
            "non-linear slowdown on escaped JSON string"
        );

        let mixed_close = redact_sensitive_text(r#"{"token":[1}first,fixture-tail]}"#);
        assert!(!mixed_close.contains("first"), "leaked in {mixed_close}");
        assert!(
            !mixed_close.contains("fixture-tail"),
            "leaked in {mixed_close}"
        );
        assert!(mixed_close.ends_with('}'));

        for raw in [r#"{"token":"S3"]CRET"}"#, r#"{"token":S3]CRET}"#] {
            let out = format_bytes_preview(raw.as_bytes());
            assert!(!out.contains("CRET"), "leaked in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        let unclosed_ws = redact_sensitive_text("{\"token\":\"S3\"CRET\"}   ");
        assert!(!unclosed_ws.contains("CRET"), "leaked in {unclosed_ws}");
        assert!(
            unclosed_ws.ends_with("   "),
            "missing trailing ws in {unclosed_ws:?}"
        );

        for (raw, leak) in [
            ("/api/remote-image/grant-loc-123", "grant-loc-123"),
            (
                "http://127.0.0.1:4317/api/remote-image/grant-loc-124",
                "grant-loc-124",
            ),
            ("/api/re\tmote-image/grant-loc-125", "grant-loc-125"),
            ("/api/remote-image%2Fgrant-loc-126", "grant-loc-126"),
            (
                "http://127.0.0.1:4317\\api\\re\tmote-image\\grant-tab-3",
                "grant-tab-3",
            ),
            ("/api/re%09mote-image/grant-tab-4", "grant-tab-4"),
            ("/api/remote-image/./grant-dot-1", "grant-dot-1"),
            (
                "/api/remote-image/../remote-image/grant-dot-2",
                "grant-dot-2",
            ),
            ("/api/remote-image/foo/../grant-dot-3", "grant-dot-3"),
            ("/api/remote-image%252Fgrant-double-1", "grant-double-1"),
        ] {
            let loc_out = redact_location_preview(raw);
            assert!(!loc_out.contains(leak), "leaked {leak} in {loc_out}");
            assert!(loc_out.contains("[REDACTED sha256:"));

            let hdr_loc = redact_header_preview("location", raw);
            assert!(!hdr_loc.contains(leak), "leaked {leak} in {hdr_loc}");
            assert!(hdr_loc.contains("[REDACTED sha256:"));

            let hdr_ref = redact_header_preview("referer", raw);
            assert!(!hdr_ref.contains(leak), "leaked {leak} in {hdr_ref}");
            assert!(hdr_ref.contains("[REDACTED sha256:"));

            let plain_out = redact_sensitive_text(&format!("Location: {raw}"));
            assert!(!plain_out.contains(leak), "leaked {leak} in {plain_out}");
            assert!(plain_out.contains("[REDACTED sha256:"));

            let bytes_out = format_bytes_preview(raw.as_bytes());
            assert!(!bytes_out.contains(leak), "leaked {leak} in {bytes_out}");
            assert!(bytes_out.contains("[REDACTED sha256:"));
        }

        let idempotent = "/api/remote-image/[REDACTED sha256:0123456789ab]";
        assert_eq!(redact_remote_image_paths(idempotent), idempotent);
        assert_eq!(redact_location_preview(idempotent), idempotent);

        let untouched = "/api/sessions/abc%2Fdef?ok=1";
        assert_eq!(redact_remote_image_paths(untouched), untouched);

        let empty_seg_1 = redact_location_preview("/api/remote-image//../grant-empty-seg");
        assert!(
            !empty_seg_1.contains("grant-empty-seg"),
            "leaked in {empty_seg_1}"
        );
        assert!(empty_seg_1.contains("[REDACTED sha256:"));

        let empty_seg_2 =
            redact_location_preview("/api/remote-image/grant-a/foo//../remote-image//../grant-b");
        assert!(!empty_seg_2.contains("grant-a"), "leaked in {empty_seg_2}");
        assert!(!empty_seg_2.contains("grant-b"), "leaked in {empty_seg_2}");
        assert!(empty_seg_2.contains("[REDACTED sha256:"));

        for (raw, leak) in [
            (r#"{"token":"S3"}CRET"}"#, "CRET"),
            (r#"{"token":S3}CRET}"#, "CRET"),
            (r#"{"token":"S3"}}SECRET"#, "SECRET"),
            (r#"{"token":S3,CRET}"#, "CRET"),
            (r#"{"token":"S3",CRET}"#, "CRET"),
            (r#"{"token":S3,"CRET"}"#, "CRET"),
        ] {
            let out = format_bytes_preview(raw.as_bytes());
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        let valid_obj = redact_sensitive_text(r#"{"token":"abc","ok":1}"#);
        assert!(valid_obj.ends_with(r#","ok":1}"#), "got {valid_obj}");
        assert!(!valid_obj.contains("abc"));

        let valid_nested = redact_sensitive_text(r#"{"a":{"token":"abc"},"b":1}"#);
        assert!(valid_nested.ends_with(r#"},"b":1}"#), "got {valid_nested}");
        assert!(!valid_nested.contains("abc"));

        let valid_arr = redact_sensitive_text(r#"[{"token":"abc"},1]"#);
        assert!(valid_arr.ends_with(r#"},1]"#), "got {valid_arr}");
        assert!(!valid_arr.contains("abc"));

        let valid_double_close = redact_sensitive_text(r#"{"a":{"token":"abc"}}"#);
        assert!(
            valid_double_close.ends_with("}}"),
            "got {valid_double_close}"
        );
        assert!(!valid_double_close.contains("abc"));

        for (raw, leak) in [
            (r#"{"token":1},true_SECRET"#, "SECRET"),
            (r#"{"token":1},falseHOOD"#, "falseHOOD"),
            (r#"{"token":1},nullify"#, "nullify"),
            (r#"{"token":1},123SECRET"#, "SECRET"),
            (r#"{"token":S3},"CRET"}"#, "CRET"),
            (r#"{"token":1}}}}}}}}}}SECRET"#, "SECRET"),
        ] {
            let out = format_bytes_preview(raw.as_bytes());
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        for (valid, expected_suffix) in [
            (r#"{"a":{"token":"x"},"b":1}"#, r#"},"b":1}"#),
            (r#"[{"token":"x"},"ok"]"#, r#"},"ok"]"#),
            (r#"[{"token":"x"},true]"#, r#"},true]"#),
            (r#"[{"token":"x"},123]"#, r#"},123]"#),
            (r#"[{"token":"x"},{"ok":1}]"#, r#"},{"ok":1}]"#),
        ] {
            let out = redact_sensitive_text(valid);
            assert!(out.ends_with(expected_suffix), "got {out}");
            assert!(!out.contains("\"x\""));
        }

        let semi = redact_location_preview("/api/remote-image/a;b/../grant-semi");
        assert!(!semi.contains("grant-semi"), "leaked in {semi}");
        assert!(semi.contains("[REDACTED sha256:"));

        let bs_enc = redact_location_preview("/api/remote-image/foo%5Cbar/../grant-bs-enc");
        assert!(!bs_enc.contains("grant-bs-enc"), "leaked in {bs_enc}");
        assert!(bs_enc.contains("[REDACTED sha256:"));

        assert_eq!(resolve_url_dot_segments("/a///..", true), "/a//");

        for (raw, leak) in [
            ("/api/remote-image/a&b=1/../grant-eq", "grant-eq"),
            ("/api/remote-image/a,b/../grant-comma", "grant-comma"),
            ("/api/remote-image/(a)/../grant-paren", "grant-paren"),
            ("/api/remote-image/a'b/../grant-apos", "grant-apos"),
        ] {
            let out = redact_location_preview(raw);
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        let deep_repeat = format!("{{\"token\":1}}{}", ",}".repeat(20_000));
        let deep_out = redact_sensitive_text(&deep_repeat);
        assert!(deep_out.contains("[REDACTED sha256:"));

        for (raw, leak) in [
            (r#"{"token":1},]SECRET"#, "SECRET"),
            (r#"{"token":1},{SECRET"#, "SECRET"),
            (r#"{"token":1},123,SECRET"#, "SECRET"),
            (r#"{"token":1},true,SECRET"#, "SECRET"),
            (r#"{"token":1},"ok",SECRET"#, "SECRET"),
        ] {
            let out = format_bytes_preview(raw.as_bytes());
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        for (valid, expected_suffix) in [
            (r#"{"a":{"token":"x"},"b":1}"#, r#"},"b":1}"#),
            (
                r#"[{"token":"x"},1,true,"ok",{"a":1}]"#,
                r#"},1,true,"ok",{"a":1}]"#,
            ),
            (r#"[{"token":"x"},123]"#, r#"},123]"#),
        ] {
            let out = redact_sensitive_text(valid);
            assert!(out.ends_with(expected_suffix), "got {out}");
            assert!(!out.contains("\"x\""));
        }

        let body_eq = format_bytes_preview(b"go to /api/remote-image/a&b=1/../grant-eq");
        assert!(!body_eq.contains("grant-eq"), "leaked in {body_eq}");
        assert!(body_eq.contains("[REDACTED sha256:"));
        let ws_eq = redact_sensitive_text("ws msg /api/remote-image/a&b=1/../grant-eq");
        assert!(!ws_eq.contains("grant-eq"), "leaked in {ws_eq}");
        assert!(ws_eq.contains("[REDACTED sha256:"));

        for (raw, leak) in [
            ("'remote-image/secret-q'", "secret-q"),
            ("(remote-image/secret-p)", "secret-p"),
            ("next=remote-image/secret-k", "secret-k"),
            (
                "/api/remote-image/secret-1&y=remote-image/secret-2",
                "secret-2",
            ),
        ] {
            let out = redact_sensitive_text(raw);
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        for raw in [
            "/api/remote-image/./g1/remote-image%5Cfoo/../grant-2",
            "/api/remote-image/./g1/remote-image%255Cfoo/../grant-2",
        ] {
            let out = redact_location_preview(raw);
            assert!(!out.contains("g1"), "leaked g1 in {out}");
            assert!(!out.contains("grant-2"), "leaked grant-2 in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        let bad_obj_elem = format_bytes_preview(br#"[{"token":1},{SYNTHETIC_PRIVATE}]"#);
        assert!(
            !bad_obj_elem.contains("SYNTHETIC_PRIVATE"),
            "leaked in {bad_obj_elem}"
        );
        assert!(bad_obj_elem.contains("[REDACTED sha256:"));

        let mut large_arr = String::from(r#"[{"token":1,"nested":{"a":[1,2]}}"#);
        for _ in 0..5000 {
            large_arr.push_str(r#",{"token":1,"nested":{"a":[1,2]}}"#);
        }
        large_arr.push(']');
        let arr_start = std::time::Instant::now();
        let arr_out = redact_text_secrets_untruncated(&large_arr, is_plain_query_boundary);
        assert!(
            arr_start.elapsed() < std::time::Duration::from_millis(500),
            "non-linear slowdown on 5001-element nested JSON array"
        );
        assert_eq!(arr_out.matches("[REDACTED sha256:").count(), 5001);
        assert_eq!(arr_out.matches(r#","nested":{"a":[1,2]}}"#).count(), 5001);
        assert!(!arr_out.contains(r#""token":1"#));
        let mut arr_tv = JsonTailValidator::new(&large_arr);
        let first_arr_close = large_arr.find('}').unwrap();
        let second_arr_close =
            large_arr[first_arr_close + 1..].find('}').unwrap() + first_arr_close + 1;
        let third_arr_close =
            large_arr[second_arr_close + 1..].find('}').unwrap() + second_arr_close + 1;
        assert!(arr_tv.is_valid_after_object_close(first_arr_close));
        let arr_cache_len_after_first = arr_tv.container_end_cache.len();
        assert!(arr_cache_len_after_first >= 10_000);
        assert!(arr_tv.is_valid_after_object_close(third_arr_close));
        assert_eq!(arr_tv.container_end_cache.len(), arr_cache_len_after_first);
        assert_ne!(arr_tv.get_tail_cache(third_arr_close + 1, None), 0);

        let mut deep_chain = String::from(r#"[{"token":1}]"#);
        for _ in 0..399 {
            deep_chain = format!(r#"[{{"token":1}},{{"k":{deep_chain}}}]"#);
        }
        let deep_chain_out = redact_text_secrets_untruncated(&deep_chain, is_plain_query_boundary);
        let token_marker = redacted_marker("1");
        let mut expected_deep_chain = format!(r#"[{{"token":"{token_marker}"}}]"#);
        for _ in 0..399 {
            expected_deep_chain =
                format!(r#"[{{"token":"{token_marker}"}},{{"k":{expected_deep_chain}}}]"#);
        }
        assert_eq!(deep_chain_out.matches("[REDACTED sha256:").count(), 400);
        assert!(!deep_chain_out.contains(r#""token":1"#));
        assert_eq!(deep_chain_out, expected_deep_chain);
        let mut chain_tv = JsonTailValidator::new(&deep_chain);
        let chain_first_close = deep_chain.find('}').unwrap();
        let chain_second_close =
            deep_chain[chain_first_close + 1..].find('}').unwrap() + chain_first_close + 1;
        assert!(chain_tv.is_valid_after_object_close(chain_first_close));
        let chain_cache_len_after_first = chain_tv.container_end_cache.len();
        assert!(chain_cache_len_after_first >= 798);
        assert!(chain_tv.is_valid_after_object_close(chain_second_close));
        assert_eq!(
            chain_tv.container_end_cache.len(),
            chain_cache_len_after_first
        );
        assert_ne!(chain_tv.get_tail_cache(chain_second_close + 1, None), 0);

        for valid_edge in [
            r#"{"token":"s","bad":"\uD800"}"#,
            r#"{"token":"s","n":1e400}"#,
            r#"[{"token":"s"},{"bad":"\uD800","n":1e400}]"#,
        ] {
            let out = redact_sensitive_text(valid_edge);
            assert!(!out.contains("\"s\""), "leaked token in {out}");
            assert!(out.contains("[REDACTED sha256:"));
            assert!(out.ends_with('}') || out.ends_with(']'));
        }

        for (raw, leaks) in [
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

        for (raw, leak) in [
            (
                r#"{"a":{"token":"x"},"b":{SYNTHETIC_PRIVATE}}"#,
                "SYNTHETIC_PRIVATE",
            ),
            (
                r#"{"token":"x","b":{SYNTHETIC_PRIVATE}}"#,
                "SYNTHETIC_PRIVATE",
            ),
            (
                r#"{"a":{"token":"x"},"b":"SYNTHETIC_TAIL"#,
                "SYNTHETIC_TAIL",
            ),
            (r#"{"token":"x","b":"SYNTHETIC_TAIL"#, "SYNTHETIC_TAIL"),
            (
                r#"{"a":{"token":"x"},"b":"SYNTHETIC_TAIL""#,
                "SYNTHETIC_TAIL",
            ),
        ] {
            let out = format_bytes_preview(raw.as_bytes());
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(out.contains("[REDACTED sha256:"));
        }

        let valid_pair = redact_sensitive_text(r#"{"a":{"token":"x"},"b":"ok"}"#);
        assert!(valid_pair.ends_with(r#"},"b":"ok"}"#), "got {valid_pair}");
        assert!(!valid_pair.contains("\"x\""));

        let sens_eof_ok = r#"{"token":"x","secret":"S3C_EOF"  "#;
        let sens_eof_comma = sens_eof_ok.find(',').unwrap();
        assert!(is_sensitive_member_at_eof(sens_eof_ok, sens_eof_comma + 1));
        let sens_eof_out = redact_text_secrets_untruncated(sens_eof_ok, is_plain_query_boundary);
        assert!(!sens_eof_out.contains("S3C_EOF"));
        assert!(!sens_eof_out.contains("\"x\""));
        assert_eq!(sens_eof_out.matches("[REDACTED sha256:").count(), 2);
        assert_eq!(
            sens_eof_out,
            format!(
                r#"{{"token":"{}","secret":"{}"  "#,
                redacted_marker("\"x\""),
                redacted_marker("\"S3C_EOF\"")
            )
        );

        for (sens_eof_bad, leak) in [
            (r#"{"token":"x","secret":"S3C_TRUNC"#, "S3C_TRUNC"),
            (r#"{"token":"x","secret":"S3C_1" "TRAILING""#, "TRAILING"),
            (r#"{"token":"x","secret":12345"#, "12345"),
            ("{\"token\":\"x\",\"secret\":\"S3C_1\"\u{00a0}", "S3C_1"),
        ] {
            let comma = sens_eof_bad.find(',').unwrap();
            assert!(!is_sensitive_member_at_eof(sens_eof_bad, comma + 1));
            let out = format_bytes_preview(sens_eof_bad.as_bytes());
            assert!(!out.contains(leak), "leaked {leak} in {out}");
            assert!(!out.contains("S3C_1"), "leaked S3C_1 in {out}");
            assert_eq!(out.matches("[REDACTED sha256:").count(), 1);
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
            let json_out = single_field_doc_preview(raw_url);
            let bad_json = format!(r#"{{"u":"{raw_url}","s":"\ud800""#);
            let bad_json_out = format_bytes_preview(bad_json.as_bytes());
            for out in [
                &plain_out,
                &hdr_loc,
                &hdr_ref,
                &hdr_custom,
                &json_out,
                &bad_json_out,
            ] {
                for leak in &leaks {
                    assert!(!out.contains(leak), "leaked {leak} in {out}");
                }
                assert!(out.contains("[REDACTED sha256:"));
            }
            assert_eq!(redact_sensitive_text(&plain_out), plain_out);
        }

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
}
