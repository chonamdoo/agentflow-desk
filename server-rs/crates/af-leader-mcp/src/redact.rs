use af_redact::{
    RedactedText, SecretVerdict, inspect_text_for_persistence, is_sensitive_key,
    is_sensitive_key_value, redact_sensitive_text_untruncated,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use serde_json::{Map, Value};

pub fn redact_text(raw: &str) -> String {
    let first = redact_sensitive_text_untruncated(raw);
    let spanned = RedactedText::redact(&first).into_inner();
    if inspect_text_for_persistence(&spanned) == SecretVerdict::Clean {
        spanned
    } else {
        redacted_marker(raw)
    }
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
                if sensitive {
                    let has_val = match &v {
                        Value::Null | Value::Bool(_) => false,
                        Value::String(s) => !s.trim().is_empty(),
                        Value::Number(_) => true,
                        Value::Array(arr) => !arr.is_empty(),
                        Value::Object(obj) => !obj.is_empty(),
                    };
                    if has_val {
                        let serialized = serde_json::to_string(&v).unwrap_or_default();
                        out.insert(k, Value::String(redacted_marker(&serialized)));
                    } else {
                        out.insert(k, v);
                    }
                } else {
                    out.insert(k, redact_json_value(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_json_value).collect()),
        Value::String(s) => {
            let scrubbed = redact_text_secrets_untruncated_json(&s);
            let spanned = RedactedText::redact(&scrubbed).into_inner();
            if inspect_text_for_persistence(&spanned) == SecretVerdict::Clean {
                Value::String(spanned)
            } else {
                Value::String(redacted_marker(&s))
            }
        }
        other => other,
    }
}
