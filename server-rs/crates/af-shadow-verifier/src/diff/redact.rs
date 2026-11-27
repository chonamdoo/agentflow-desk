use std::fmt::Write as _;

use serde_json::Value;
use sha2::{Digest, Sha256};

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
        "token" | "ticket" | "code" | "password" | "secret" | "key"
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

pub fn redact_query_string(query: &str) -> String {
    query
        .split('&')
        .map(|pair| {
            if let Some((raw_k, raw_v)) = pair.split_once('=') {
                let decoded_k = percent_decode_component(raw_k);
                if is_sensitive_query_param(&decoded_k) {
                    let decoded_v = percent_decode_component(raw_v);
                    format!("{raw_k}={}", redacted_marker(&decoded_v))
                } else {
                    pair.to_string()
                }
            } else {
                pair.to_string()
            }
        })
        .collect::<Vec<String>>()
        .join("&")
}

pub fn redact_location_preview(raw: &str) -> String {
    let (before_frag, frag) = match raw.split_once('#') {
        Some((b, f)) => (b, Some(f)),
        None => (raw, None),
    };
    let redacted_base = match before_frag.split_once('?') {
        Some((path, query)) => format!("{path}?{}", redact_query_string(query)),
        None => before_frag.to_string(),
    };
    let full = match frag {
        Some(f) => {
            if f.contains('=') {
                format!("{redacted_base}#{}", redact_query_string(f))
            } else {
                format!("{redacted_base}#{f}")
            }
        }
        None => redacted_base,
    };
    truncate_preview(&full, 200)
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
    let lower = text.to_ascii_lowercase();
    if lower.contains("bearer ")
        || lower.contains("token=")
        || lower.contains("ticket=")
        || lower.contains("password=")
        || lower.contains("secret=")
        || lower.contains("codeden_token_")
    {
        return redacted_marker(text);
    }
    truncate_preview(text, 200)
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
    if name == "set-cookie" {
        return redacted_marker(value);
    }
    if name == "location" {
        return redact_location_preview(value);
    }
    truncate_preview(value, 200)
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
    fn redacts_sensitive_json_fields_including_value_and_key() {
        let obj = json!({
            "apiKey": "ak_1",
            "token": "tok_1",
            "secret": "sec_1",
            "password": "pw_1",
            "ticket": "tkt_1",
            "value": "val_1",
            "key": "k_1",
            "safe": "visible"
        });
        let preview = format_json_preview("$", &obj);
        for secret in ["ak_1", "tok_1", "sec_1", "pw_1", "tkt_1", "val_1", "k_1"] {
            assert!(!preview.contains(secret), "leaked {secret} in {preview}");
        }
        assert!(preview.contains("visible"));
    }
}
