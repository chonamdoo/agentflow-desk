use std::collections::BTreeMap;

use crate::error::{ExecError, ExecResult};
use crate::json::{self, JsonValue};
use crate::sha256;

pub const MAX_REDACT_INPUT_BYTES: usize = 1024 * 1024;

fn is_hex_16(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn redact_mcp_target_value(value: &JsonValue) -> ExecResult<JsonValue> {
    let obj = value.as_object().ok_or_else(|| {
        ExecError::new(
            "invalid_json",
            "redact-mcp-target input must be a json object",
            2,
        )
    })?;

    let mut out = BTreeMap::new();

    for key in ["capability", "event", "status_class", "code"] {
        if let Some(val) = obj.get(key).and_then(JsonValue::as_str) {
            out.insert(key.to_string(), JsonValue::string(val));
        }
    }

    if let Some(bytes) = obj.get("bytes").and_then(JsonValue::as_u64) {
        out.insert("bytes".to_string(), JsonValue::u64(bytes));
    }

    if let Some(url) = obj.get("url").and_then(JsonValue::as_str)
        && !url.is_empty()
    {
        let digest = sha256::digest_hex(url.as_bytes());
        out.insert("target_ref".to_string(), JsonValue::string(&digest[..16]));
    } else if let Some(target_ref) = obj.get("target_ref").and_then(JsonValue::as_str)
        && is_hex_16(target_ref)
    {
        out.insert("target_ref".to_string(), JsonValue::string(target_ref));
    }

    Ok(JsonValue::Object(out))
}

pub fn redact_mcp_target_str(raw: &str) -> ExecResult<JsonValue> {
    let parsed = json::parse(raw)?;
    redact_mcp_target_value(&parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn projects_allowlist_hashes_url_and_strips_nested_secrets() {
        let input = r#"{
            "capability": "io.modelcontextprotocol/files",
            "event": "upload",
            "bytes": 2048,
            "status_class": "2xx",
            "code": "ok",
            "url": "https://storage.example.com/upload?sig=CANARY_URL_TOKEN",
            "headers": { "Authorization": "Bearer CANARY_HEADER" },
            "form": { "token": "CANARY_FORM" },
            "requestState": "CANARY_REQUEST_STATE",
            "nested": { "url": "https://evil.example", "inlineBytes": "AQIDBA==" }
        }"#;
        let result = redact_mcp_target_str(input).expect("redact ok");
        let serialized = result.to_json_string();
        assert!(!serialized.contains("CANARY"));
        assert!(!serialized.contains("headers"));
        assert!(!serialized.contains("form"));
        assert!(!serialized.contains("requestState"));
        assert!(!serialized.contains("storage.example.com"));

        let obj = result.as_object().expect("obj");
        let expected_ref =
            &sha256::digest_hex(b"https://storage.example.com/upload?sig=CANARY_URL_TOKEN")[..16];
        assert_eq!(
            obj.get("target_ref").and_then(JsonValue::as_str),
            Some(expected_ref)
        );
        assert_eq!(obj.get("bytes").and_then(JsonValue::as_u64), Some(2048));
    }

    #[test]
    fn strips_non_numeric_inline_bytes_and_raw_target_ref() {
        let input = r#"{
            "event": "download",
            "bytes": "inline-base64-payload",
            "target_ref": "https://raw-url-should-drop"
        }"#;
        let obj = redact_mcp_target_str(input)
            .expect("ok")
            .as_object()
            .expect("obj")
            .clone();
        assert!(!obj.contains_key("bytes"));
        assert!(!obj.contains_key("target_ref"));
        assert_eq!(
            obj.get("event").and_then(JsonValue::as_str),
            Some("download")
        );
    }
}
