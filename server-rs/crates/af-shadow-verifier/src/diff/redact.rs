use std::fmt::Write as _;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::diff::JsonDoc;

const MAX_QUERY_REDACT_DEPTH: usize = 8;

fn sha256_short_hex(bytes: &[u8]) -> String {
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
        || lower.ends_with("_key")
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

fn path_has_sensitive_segment(path: &str) -> bool {
    path.split(['.', '[', ']'])
        .map(|seg| seg.trim_matches('"'))
        .any(|seg| !seg.is_empty() && seg != "$" && is_sensitive_json_key(seg))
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

fn redact_subsegment(
    seg: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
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
                out.push_str(&redact_subsegment(&raw_part[start..idx], is_boundary, depth));
                out.push(ch);
                start = idx + ch.len_utf8();
            }
        }
    }
    out.push_str(&redact_subsegment(&raw_part[start..], is_boundary, depth));
    out
}

fn redact_non_sensitive_value(
    raw_v: &str,
    is_boundary: fn(char) -> bool,
    depth: usize,
) -> String {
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
                if encoded_k_assignment || is_sensitive_key_match(&decoded_k) {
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
            let end = after_marker
                .find(|ch| is_boundary(ch) || ch == '#')
                .unwrap_or(after_marker.len());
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

fn redact_bare_query_tokens(
    segment: &str,
    is_boundary: fn(char) -> bool,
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
        while i < bytes.len() {
            let c = segment[i..].chars().next().unwrap_or('\0');
            if is_boundary(c) {
                break;
            }
            i += c.len_utf8();
        }
        let token = &segment[token_start..i];
        if token.contains('=') {
            out.push_str(&redact_query_string_with_depth(token, is_boundary, depth));
        } else {
            out.push_str(&redact_subsegment(token, is_boundary, depth));
        }
    }
    out
}

fn redact_text_secrets_untruncated(text: &str, is_boundary: fn(char) -> bool) -> String {
    let lower = text.to_ascii_lowercase();
    if lower.contains("bearer ") || lower.contains("codeden_token_") {
        return redacted_marker(text);
    }
    redact_embedded_queries_with_depth(text, is_boundary, 0)
}

pub fn redact_location_preview(raw: &str) -> String {
    let cleaned = raw.replace('\0', "");
    truncate_preview(
        &redact_text_secrets_untruncated(&cleaned, is_plain_query_boundary),
        200,
    )
}

pub fn redact_json_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut out = serde_json::Map::new();
            for (k, v) in map {
                if is_sensitive_json_key(k) {
                    let serialized = serde_json::to_string(v).unwrap_or_default();
                    out.insert(k.clone(), Value::String(redacted_marker(&serialized)));
                } else {
                    out.insert(k.clone(), redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.iter().map(redact_json_value).collect()),
        Value::String(s) => Value::String(redact_text_secrets_untruncated(
            s,
            is_json_string_query_boundary,
        )),
        other => other.clone(),
    }
}

pub fn format_json_preview(path: &str, value: &Value) -> String {
    if path_has_sensitive_segment(path) {
        let serialized = serde_json::to_string(value).unwrap_or_default();
        return redacted_marker(&serialized);
    }
    let redacted = redact_json_value(value);
    let serialized =
        serde_json::to_string(&redacted).unwrap_or_else(|_| "<unserializable>".to_string());
    truncate_preview(&serialized, 200)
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

fn push_json_escaped_str(s: &str, out: &mut String) {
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

pub(crate) fn redact_json_doc(doc: &JsonDoc) -> JsonDoc {
    match doc {
        JsonDoc::Object(map) => {
            let mut out = std::collections::BTreeMap::new();
            for (k, v) in map {
                if is_sensitive_json_key(k) {
                    let serialized = serialize_json_doc(v);
                    out.insert(k.clone(), JsonDoc::String(redacted_marker(&serialized)));
                } else {
                    out.insert(k.clone(), redact_json_doc(v));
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
    if name == "set-cookie" {
        return redacted_marker(&cleaned);
    }
    if name == "location" {
        return redact_location_preview(&cleaned);
    }
    redact_sensitive_text(&cleaned)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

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

        let obj = json!({
            "a_safe": "visible",
            "message": "check /ws?%74icket=TKT_VAL&%70assword=PW_VAL",
            "apiKey": "ak_1",
            "token": "tok_1",
            "secret": "sec_1",
            "password": "pw_1",
            "ticket": "tkt_1",
            "value": "val_1",
            "key": "k_1"
        });
        let preview = format_json_preview("$", &obj);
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

        let obj = json!({
            "redirect": "https://cb.example/hook?token=sec)ret]val}tail&ok=1"
        });
        let preview = format_json_preview("$", &obj);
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
        }

        let json_input = json!({
            "a": "err: 'key=mysecret'",
            "b": "url: 'https://host/cb?key=mysecret'",
            "c": "https://host/cb?token=sec'ret_tail&ok=1",
            "d": "https://host/cb?a=1#ticket=mysecret"
        });
        for field in ["a", "b", "c", "d"] {
            let preview = format_json_preview("$", &json!({ "v": json_input[field] }));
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
            ("https://host/cb?key%20=SECRET_SPACE&ok=1", &["SECRET_SPACE"][..]),
            (
                "https://host/cb?redirect=https://example.test/cb?token=SECRET_NESTED&ok=1",
                &["SECRET_NESTED"][..],
            ),
            (
                "https://host/cb?redirect=https%3A%2F%2Fexample.test%2Fcb%3Ftoken%3DSECRET_ENC",
                &["SECRET_ENC"][..],
            ),
            ("api_key=part_secret,tail_secret", &["part_secret", "tail_secret"][..]),
            ("https://host/cb?a=1;token=sec_semi_url", &["sec_semi_url"][..]),
            ("https://host/cb?a=1,code=sec_comma_url", &["sec_comma_url"][..]),
            ("a=1;key=sec_semi_bare", &["sec_semi_bare"][..]),
            ("a=1,code=sec_comma_bare", &["sec_comma_bare"][..]),
            ("https://host/cb?token=part_q?tail_q&ok=1", &["part_q", "tail_q"][..]),
            ("https://host/cb?a=1#ticket=mysecret_frag", &["mysecret_frag"][..]),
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

            let json_out = format_json_preview("$", &json!({ "v": input }));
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

            let json_out = format_json_preview("$", &json!({ "v": input }));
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
            ("https://example.test/?token[]=SECRET_BRK", &["SECRET_BRK"][..]),
            ("https://example.test/?user[token]=SECRET_UT", &["SECRET_UT"][..]),
            ("https://example.test/?user[key]=SECRET_UK", &["SECRET_UK"][..]),
            ("https://example.test/?key[]=SECRET_KB", &["SECRET_KB"][..]),
            ("https://example.test/?code[]=SECRET_CB", &["SECRET_CB"][..]),
            ("https://example.test/?token%5B%5D=SECRET_PCT", &["SECRET_PCT"][..]),
            ("https://example.test/?tokenü=SECRET_UML", &["SECRET_UML"][..]),
            ("https://example.test/?token%3DSECRET_EQ", &["SECRET_EQ"][..]),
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

            let json_out = format_json_preview("$", &json!({ "v": input }));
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

            let json_out = format_json_preview("$", &json!({ "v": input }));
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
}
