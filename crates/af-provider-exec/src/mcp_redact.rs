use std::borrow::Cow;

use crate::error::{self, ExecResult};
use crate::json::{self, JsonValue, TopFieldValue};
use crate::sha256;

pub const MAX_REDACT_INPUT_BYTES: usize = 1024 * 1024;
const MAX_SAFE_JSON_INTEGER: u64 = 9_007_199_254_740_991;

#[inline]
fn is_hex_16(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[inline]
fn write_str_field(out: &mut String, first: &mut bool, key: &str, val: Option<&str>) {
    if let Some(v) = val {
        if !*first {
            out.push(',');
        }
        *first = false;
        out.push('"');
        out.push_str(key);
        out.push_str(r#"":"#);
        json::write_escaped_string(v, out);
    }
}

#[inline]
pub fn redact_mcp_target_write_json(raw: &str, out: &mut String) -> ExecResult<()> {
    let mut bytes_val: Option<u64> = None;
    let mut capability: Option<Cow<'_, str>> = None;
    let mut code: Option<Cow<'_, str>> = None;
    let mut event: Option<Cow<'_, str>> = None;
    let mut status_class: Option<Cow<'_, str>> = None;
    let mut url: Option<Cow<'_, str>> = None;
    let mut raw_target_ref: Option<Cow<'_, str>> = None;

    json::visit_top_object_fields(
        raw,
        "redact-mcp-target input must be a json object",
        |key, val| match key {
            "bytes" => {
                bytes_val = match val {
                    TopFieldValue::Number(n) => {
                        json::parse_u64_exact(n).filter(|&b| b <= MAX_SAFE_JSON_INTEGER)
                    }
                    _ => None,
                };
            }
            "capability" => capability = val.into_str(),
            "code" => code = val.into_str(),
            "event" => event = val.into_str(),
            "status_class" => status_class = val.into_str(),
            "url" => url = val.into_str(),
            "target_ref" => raw_target_ref = val.into_str(),
            _ => {}
        },
    )?;

    let mut hex_buf = [0u8; 16];
    let target_ref: Option<&str> = match url.as_deref() {
        Some(url_str) if !url_str.is_empty() => {
            sha256::digest_hex16_into(url_str.as_bytes(), &mut hex_buf);
            std::str::from_utf8(&hex_buf).ok()
        }
        _ => raw_target_ref.as_deref().filter(|s| is_hex_16(s)),
    };

    out.push('{');
    let mut first = true;
    if let Some(b) = bytes_val {
        first = false;
        out.push_str(r#""bytes":"#);
        error::push_u64(out, b);
    }
    write_str_field(out, &mut first, "capability", capability.as_deref());
    write_str_field(out, &mut first, "code", code.as_deref());
    write_str_field(out, &mut first, "event", event.as_deref());
    write_str_field(out, &mut first, "status_class", status_class.as_deref());
    if let Some(tr) = target_ref {
        if !first {
            out.push(',');
        }
        out.push_str(r#""target_ref":""#);
        out.push_str(tr);
        out.push('"');
    }
    out.push('}');
    Ok(())
}

pub fn redact_mcp_target_str(raw: &str) -> ExecResult<JsonValue> {
    let mut out = String::with_capacity(256);
    redact_mcp_target_write_json(raw, &mut out)?;
    json::parse(&out)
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

    #[test]
    fn rejects_malformed_nested_inputs_and_preserves_last_wins_and_escapes() {
        for bad in [
            "",
            "[]",
            "123",
            r#"{"event":"ok"} trailing"#,
            r#"{"event":"ok","headers":{"bad":01}}"#,
            r#"{"event":"ok","nested":[1,2,]}"#,
            r#"{"event":"ok","bad":"unterminated"#,
            r#"{"event":"ok","bad":"\uD800"}"#,
        ] {
            let err = redact_mcp_target_str(bad).expect_err("malformed json must fail");
            assert_eq!(err.code, "invalid_json", "input={bad}");
        }

        let dup = r#"{"bytes":100,"bytes":"bad","event":"a","event":"b\n\"c\""}"#;
        let obj = redact_mcp_target_str(dup)
            .expect("dup ok")
            .as_object()
            .expect("obj")
            .clone();
        assert!(!obj.contains_key("bytes"));
        assert_eq!(
            obj.get("event").and_then(JsonValue::as_str),
            Some("b\n\"c\"")
        );
    }
}
