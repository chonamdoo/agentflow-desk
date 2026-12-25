use af_redact::{
    SecretVerdict, inspect_text_for_persistence, is_sensitive_key, is_sensitive_key_value,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use serde_json::{Map, Value};

pub fn redact_mcp_output(val: Value) -> Value {
    match val {
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let sensitive = match &v {
                    Value::String(s) => is_sensitive_key_value(&k, s),
                    _ => is_sensitive_key(&k),
                };
                if sensitive {
                    let has_secret_val = match &v {
                        Value::Null | Value::Bool(_) => false,
                        Value::String(s) => !s.trim().is_empty(),
                        Value::Number(_) => true,
                        Value::Array(arr) => !arr.is_empty(),
                        Value::Object(obj) => !obj.is_empty(),
                    };
                    if has_secret_val {
                        let serialized = serde_json::to_string(&v).unwrap_or_default();
                        out.insert(k, Value::String(redacted_marker(&serialized)));
                    } else {
                        out.insert(k, v);
                    }
                } else {
                    out.insert(k, redact_mcp_output(v));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(redact_mcp_output).collect()),
        Value::String(s) => {
            let scrubbed = redact_text_secrets_untruncated_json(&s);
            if inspect_text_for_persistence(&scrubbed) == SecretVerdict::Clean {
                Value::String(scrubbed)
            } else {
                Value::String(redacted_marker(&s))
            }
        }
        other => other,
    }
}

#[derive(Debug, Clone)]
pub enum McpCaller {
    HostInstallToken,
    ScopedToken { role: String, session_id: String },
}

impl McpCaller {
    pub fn has_full_desk_scope(&self) -> bool {
        match self {
            Self::HostInstallToken => true,
            Self::ScopedToken { role, .. } => {
                role.eq_ignore_ascii_case("admin") || role.eq_ignore_ascii_case("host")
            }
        }
    }
}
