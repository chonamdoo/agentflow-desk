use af_redact::{
    RedactedText, SecretVerdict, inspect_chat_markdown_for_persistence, is_sensitive_key,
    is_sensitive_key_value, redact_sensitive_text_untruncated,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use serde_json::{Map, Value};

fn redact_clean(raw: &str, json_mode: bool) -> String {
    if inspect_chat_markdown_for_persistence(raw) == SecretVerdict::Clean {
        return raw.to_owned();
    }
    let scrubbed = if json_mode {
        redact_text_secrets_untruncated_json(raw)
    } else {
        redact_sensitive_text_untruncated(raw)
    };
    let spanned = RedactedText::redact(&scrubbed).into_inner();
    if inspect_chat_markdown_for_persistence(&spanned) == SecretVerdict::Clean {
        spanned
    } else {
        redacted_marker(raw)
    }
}

pub fn redact_text(raw: &str) -> String {
    redact_clean(raw, false)
}

pub fn redact_json_value(val: Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let sensitive = match &v {
                    Value::String(s) => is_sensitive_key_value(&k, s),
                    _ => is_sensitive_key(&k),
                };
                let non_empty = match &v {
                    Value::Null | Value::Bool(_) => false,
                    Value::String(s) => !s.trim().is_empty(),
                    Value::Number(_) => true,
                    Value::Array(a) => !a.is_empty(),
                    Value::Object(o) => !o.is_empty(),
                };
                if sensitive && non_empty {
                    let s = serde_json::to_string(&v).unwrap_or_default();
                    out.insert(k, Value::String(redacted_marker(&s)));
                } else if sensitive {
                    out.insert(k, v);
                } else {
                    out.insert(k, redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_json_value).collect()),
        Value::String(s) => Value::String(redact_clean(&s, true)),
        other => other,
    }
}
