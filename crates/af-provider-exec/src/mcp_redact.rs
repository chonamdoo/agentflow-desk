use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonValue};
use crate::sha256;

pub const MAX_REDACT_INPUT_BYTES: usize = 1024 * 1024;
const MAX_SAFE_JSON_INTEGER: u64 = 9_007_199_254_740_991;

fn is_hex_16(value: &str) -> bool {
    value.len() == 16
        && value
            .bytes()
            .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub fn redact_mcp_target_write_json(raw: &str, out: &mut String) -> ExecResult<()> {
    let parsed = json::parse_borrowed(raw)?;
    let obj = parsed.as_object().ok_or_else(|| {
        ExecError::new(
            "invalid_json",
            "redact-mcp-target input must be a json object",
            2,
        )
    })?;
    let mut bytes_val: Option<u64> = None;
    let mut capability: Option<&str> = None;
    let mut code: Option<&str> = None;
    let mut event: Option<&str> = None;
    let mut status_class: Option<&str> = None;
    let mut url: Option<&str> = None;
    let mut raw_target_ref: Option<&str> = None;
    for (k, v) in obj {
        match k.as_ref() {
            "bytes" => {
                bytes_val = v.as_u64().filter(|&b| b <= MAX_SAFE_JSON_INTEGER);
            }
            "capability" => capability = v.as_str(),
            "code" => code = v.as_str(),
            "event" => event = v.as_str(),
            "status_class" => status_class = v.as_str(),
            "url" => url = v.as_str(),
            "target_ref" => raw_target_ref = v.as_str(),
            _ => {}
        }
    }

    let mut hex_buf = [0u8; 64];
    let target_ref: Option<&str> = match url {
        Some(url_str) if !url_str.is_empty() => {
            sha256::digest_hex_into(url_str.as_bytes(), &mut hex_buf);
            std::str::from_utf8(&hex_buf[..16]).ok()
        }
        _ => raw_target_ref.filter(|s| is_hex_16(s)),
    };

    out.push('{');
    let mut first = true;
    let mut push_comma = |buf: &mut String| {
        if !first {
            buf.push(',');
        }
        first = false;
    };
    if let Some(b) = bytes_val {
        push_comma(out);
        out.push_str(r#""bytes":"#);
        error::push_u64(out, b);
    }
    for (k, v) in [
        ("capability", capability),
        ("code", code),
        ("event", event),
        ("status_class", status_class),
        ("target_ref", target_ref),
    ] {
        if let Some(val) = v {
            push_comma(out);
            json::write_escaped_string(k, out);
            out.push(':');
            json::write_escaped_string(val, out);
        }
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
}
