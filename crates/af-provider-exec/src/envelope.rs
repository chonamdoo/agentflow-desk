use std::borrow::Cow;
use std::collections::BTreeMap;

use crate::error::{self, ExecError, ExecResult};
use crate::json::{self, JsonRef, JsonValue};
use crate::lock;

pub const MAX_ENVELOPE_BYTES: usize = 256 * 1024;

fn invalid_envelope(message: impl Into<String>) -> ExecError {
    ExecError::new("invalid_envelope", message, 2)
}

fn unsupported(message: impl Into<String>) -> ExecError {
    ExecError::new("unsupported", message, 2)
}

fn expected_capability_for_extension(id: &str) -> Option<&'static str> {
    match id {
        "ext-mcp-tasks" => Some("io.modelcontextprotocol/tasks"),
        "ext-mcp-skills" => Some("io.modelcontextprotocol/skills"),
        "ext-mcp-files" => Some("io.modelcontextprotocol/files"),
        _ => None,
    }
}

fn is_valid_subscription_source(source: &str) -> bool {
    matches!(
        source,
        "webhook" | "mcp_event" | "email" | "channel" | "watch" | "schedule" | "manual"
    )
}

struct ValidatedExtension<'a, 'b> {
    id: &'b str,
    capability: &'b str,
    entry: &'b str,
    shims: Vec<&'b str>,
    metadata: Option<&'b JsonRef<'a>>,
}

fn validate_extension_parts<'a, 'b>(
    root: &'b [(Cow<'a, str>, JsonRef<'a>)],
) -> ExecResult<ValidatedExtension<'a, 'b>> {
    for (key, _) in root {
        if !matches!(
            key.as_ref(),
            "schema" | "id" | "capability" | "entry" | "shims" | "metadata" | "trust"
        ) {
            return Err(invalid_envelope(error::concat_parts(&[
                "unexpected extension envelope key '",
                key.as_ref(),
                "'",
            ])));
        }
    }

    if let Some(trust_val) = json::obj_get(root, "trust") {
        let trust = trust_val
            .as_str()
            .ok_or_else(|| invalid_envelope("extension 'trust' must be a string"))?;
        if trust != "trusted" {
            return Err(unsupported(error::concat_parts(&[
                "extension envelope trust '",
                trust,
                "' is unsupported",
            ])));
        }
    }

    let schema_val = json::obj_get(root, "schema")
        .ok_or_else(|| invalid_envelope("extension envelope missing 'schema'"))?;
    let schema = schema_val
        .as_u64()
        .ok_or_else(|| invalid_envelope("extension 'schema' must be an integer"))?;
    if schema != 1 {
        return Err(unsupported(error::msg_with_u64(
            "unsupported extension schema '",
            schema,
            "', expected 1",
        )));
    }

    let id = json::obj_get(root, "id")
        .and_then(JsonRef::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid_envelope("extension envelope missing non-empty string 'id'"))?;
    let expected_cap = expected_capability_for_extension(id).ok_or_else(|| {
        unsupported(error::concat_parts(&[
            "unsupported extension id '",
            id,
            "'",
        ]))
    })?;

    let capability = json::obj_get(root, "capability")
        .and_then(JsonRef::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            invalid_envelope("extension envelope missing non-empty string 'capability'")
        })?;
    if capability != expected_cap {
        return Err(unsupported(error::concat_parts(&[
            "extension '",
            id,
            "' capability '",
            capability,
            "' does not match '",
            expected_cap,
            "'",
        ])));
    }

    let entry = json::obj_get(root, "entry")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| invalid_envelope("extension envelope missing string 'entry'"))?;
    if entry.is_empty()
        || entry.len() > 256
        || lock::has_control_chars(entry)
        || entry.starts_with('/')
        || entry.contains('\\')
        || entry.as_bytes().windows(3).any(|w| w == b"://")
        || entry.split('/').any(|seg| seg == "..")
    {
        return Err(invalid_envelope(error::concat_parts(&[
            "invalid extension entry path '",
            entry,
            "'",
        ])));
    }

    let shims_val = json::obj_get(root, "shims")
        .ok_or_else(|| invalid_envelope("extension envelope missing 'shims'"))?;
    let JsonRef::Array(shims_arr) = shims_val else {
        return Err(invalid_envelope("extension 'shims' must be an array"));
    };
    if shims_arr.is_empty() {
        return Err(invalid_envelope("extension 'shims' must not be empty"));
    }
    let mut shims: Vec<&'b str> = Vec::with_capacity(shims_arr.len());
    for item in shims_arr {
        let shim_id = item
            .as_str()
            .filter(|s| !s.is_empty() && !lock::has_control_chars(s))
            .ok_or_else(|| invalid_envelope("extension shim id must be a non-empty string"))?;
        if shims.contains(&shim_id) {
            return Err(invalid_envelope(error::concat_parts(&[
                "duplicate shim id '",
                shim_id,
                "'",
            ])));
        }
        shims.push(shim_id);
    }

    let metadata = match json::obj_get(root, "metadata") {
        None => None,
        Some(val) if val.is_object() => Some(val),
        Some(_) => {
            return Err(invalid_envelope(
                "extension 'metadata' must be a json object",
            ));
        }
    };

    Ok(ValidatedExtension {
        id,
        capability,
        entry,
        shims,
        metadata,
    })
}

fn validate_extension_ref<'a>(root: &[(Cow<'a, str>, JsonRef<'a>)]) -> ExecResult<JsonValue> {
    let ext = validate_extension_parts(root)?;
    let shims_out = ext.shims.into_iter().map(JsonValue::string).collect();
    let metadata = match ext.metadata {
        Some(val) => val.clone().into_owned(),
        None => JsonValue::Object(BTreeMap::new()),
    };
    let mut out = BTreeMap::new();
    out.insert("ok".to_string(), JsonValue::Bool(true));
    out.insert("kind".to_string(), JsonValue::string("extension"));
    out.insert("schema".to_string(), JsonValue::u64(1));
    out.insert("id".to_string(), JsonValue::string(ext.id));
    out.insert("capability".to_string(), JsonValue::string(ext.capability));
    out.insert("entry".to_string(), JsonValue::string(ext.entry));
    out.insert("shims".to_string(), JsonValue::Array(shims_out));
    out.insert("metadata".to_string(), metadata);
    Ok(JsonValue::Object(out))
}

pub fn validate_envelope_write_json(
    kind: &str,
    raw_json: &str,
    out: &mut String,
) -> ExecResult<()> {
    if !matches!(kind, "extension" | "subscription") {
        return Err(unsupported(error::concat_parts(&[
            "unsupported envelope kind '",
            kind,
            "'",
        ])));
    }
    if kind == "subscription" {
        return validate_subscription_write_json(raw_json, out);
    }
    if raw_json.len() > MAX_ENVELOPE_BYTES {
        return Err(invalid_envelope(error::msg_with_u64(
            "envelope exceeds ",
            MAX_ENVELOPE_BYTES as u64,
            " bytes",
        )));
    }
    let parsed = json::parse_borrowed(raw_json).map_err(|err| invalid_envelope(err.message))?;
    let root = parsed
        .as_object()
        .ok_or_else(|| invalid_envelope("envelope must be a json object"))?;
    let ext = validate_extension_parts(root)?;
    out.push_str(r#"{"capability":"#);
    json::write_escaped_string(ext.capability, out);
    out.push_str(r#","entry":"#);
    json::write_escaped_string(ext.entry, out);
    out.push_str(r#","id":"#);
    json::write_escaped_string(ext.id, out);
    out.push_str(r#","kind":"extension","metadata":"#);
    match ext.metadata {
        Some(meta) => meta.write_sorted_to(out),
        None => out.push_str("{}"),
    }
    out.push_str(r#","ok":true,"schema":1,"shims":["#);
    for (idx, shim) in ext.shims.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        json::write_escaped_string(shim, out);
    }
    out.push_str("]}");
    Ok(())
}

fn validate_subscription_ref<'a>(
    root: &[(Cow<'a, str>, JsonRef<'a>)],
) -> ExecResult<(&'a str, &'a str, u64, u64)> {
    let source_raw = json::obj_get(root, "source")
        .and_then(JsonRef::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| invalid_envelope("subscription envelope missing string 'source'"))?;
    if !is_valid_subscription_source(source_raw) {
        return Err(unsupported(error::concat_parts(&[
            "unsupported subscription source '",
            source_raw,
            "'",
        ])));
    }
    let source = match source_raw {
        "webhook" => "webhook",
        "mcp_event" => "mcp_event",
        "email" => "email",
        "channel" => "channel",
        "watch" => "watch",
        "schedule" => "schedule",
        _ => "manual",
    };

    let trust_raw = json::obj_get(root, "trust")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| invalid_envelope("subscription envelope missing string 'trust'"))?;
    let trust = match trust_raw {
        "trusted" => "trusted",
        "untrusted" => "untrusted",
        _ => {
            return Err(invalid_envelope(error::concat_parts(&[
                "invalid subscription trust '",
                trust_raw,
                "'",
            ])));
        }
    };
    if source == "email" && trust == "trusted" {
        return Err(invalid_envelope(
            "email subscription trust must be 'untrusted'",
        ));
    }

    let input_taint = match json::obj_get(root, "taint") {
        None => 0u64,
        Some(val) => match val.as_u64() {
            Some(0) => 0,
            Some(1) => 1,
            _ => return Err(invalid_envelope("subscription 'taint' must be 0 or 1")),
        },
    };

    let has_snake_ceiling = json::obj_contains(root, "authority_ceiling");
    let has_camel_ceiling = json::obj_contains(root, "authorityCeiling");
    if has_snake_ceiling && has_camel_ceiling {
        return Err(invalid_envelope(
            "conflicting duplicate keys 'authority_ceiling' and 'authorityCeiling'",
        ));
    }
    let ceiling_val = json::obj_get(root, "authority_ceiling")
        .or_else(|| json::obj_get(root, "authorityCeiling"));
    let input_ceiling = match ceiling_val {
        None => 1u64,
        Some(val) => {
            let n = val
                .as_u64()
                .ok_or_else(|| invalid_envelope("authority_ceiling must be integer 0..=3"))?;
            if n > 3 {
                return Err(invalid_envelope(
                    "authority_ceiling must be between 0 and 3",
                ));
            }
            n
        }
    };

    let effective_taint = if input_taint == 1
        || trust == "untrusted"
        || matches!(source, "watch" | "email" | "webhook")
    {
        1u64
    } else {
        0u64
    };
    let effective_ceiling = if effective_taint == 1 {
        input_ceiling.min(1)
    } else {
        input_ceiling
    };
    Ok((source, trust, effective_taint, effective_ceiling))
}

pub fn validate_subscription_write_json(raw_json: &str, out: &mut String) -> ExecResult<()> {
    if raw_json.len() > MAX_ENVELOPE_BYTES {
        return Err(invalid_envelope(error::msg_with_u64(
            "envelope exceeds ",
            MAX_ENVELOPE_BYTES as u64,
            " bytes",
        )));
    }
    let parsed = json::parse_borrowed(raw_json).map_err(|err| invalid_envelope(err.message))?;
    let root = parsed
        .as_object()
        .ok_or_else(|| invalid_envelope("envelope must be a json object"))?;
    let (source, trust, taint, ceiling) = validate_subscription_ref(root)?;
    out.push_str(r#"{"authority_ceiling":"#);
    out.push((b'0' + ceiling as u8) as char);
    out.push_str(r#","kind":"subscription","ok":true,"source":""#);
    out.push_str(source);
    out.push_str(r#"","taint":"#);
    out.push((b'0' + taint as u8) as char);
    out.push_str(r#","trust":""#);
    out.push_str(trust);
    out.push_str(r#""}"#);
    Ok(())
}

pub fn validate_envelope_str(kind: &str, raw_json: &str) -> ExecResult<JsonValue> {
    if !matches!(kind, "extension" | "subscription") {
        return Err(unsupported(error::concat_parts(&[
            "unsupported envelope kind '",
            kind,
            "'",
        ])));
    }
    if raw_json.len() > MAX_ENVELOPE_BYTES {
        return Err(invalid_envelope(error::msg_with_u64(
            "envelope exceeds ",
            MAX_ENVELOPE_BYTES as u64,
            " bytes",
        )));
    }
    let parsed = json::parse_borrowed(raw_json).map_err(|err| invalid_envelope(err.message))?;
    let root = parsed
        .as_object()
        .ok_or_else(|| invalid_envelope("envelope must be a json object"))?;
    match kind {
        "extension" => validate_extension_ref(root),
        "subscription" => {
            let (source, trust, taint, ceiling) = validate_subscription_ref(root)?;
            let mut out = BTreeMap::new();
            out.insert("ok".to_string(), JsonValue::Bool(true));
            out.insert("kind".to_string(), JsonValue::string("subscription"));
            out.insert("source".to_string(), JsonValue::string(source));
            out.insert("trust".to_string(), JsonValue::string(trust));
            out.insert("taint".to_string(), JsonValue::u64(taint));
            out.insert("authority_ceiling".to_string(), JsonValue::u64(ceiling));
            Ok(JsonValue::Object(out))
        }
        _ => Err(unsupported(error::concat_parts(&[
            "unsupported envelope kind '",
            kind,
            "'",
        ]))),
    }
}

pub fn step_subscription(
    state: &str,
    event: &str,
) -> ExecResult<(&'static str, &'static str, &'static str)> {
    match (state, event) {
        ("open", "push") => Ok(("open", "deliver", "open")),
        ("open", "abort") => Ok(("closing", "close_now", "aborted")),
        ("open", "handler_settled") => Ok(("closed", "noop", "handler_settled")),
        ("closing", "push") => Ok(("closing", "drop_aborted", "closing_aborted")),
        ("closing", "abort") => Ok(("closing", "noop", "already_closing")),
        ("closing", "handler_settled") => Ok(("closed", "noop", "handler_settled")),
        ("closed", "push") => Ok(("closed", "drop_closed", "closed")),
        ("closed", "abort") => Ok(("closed", "noop", "already_closed")),
        ("closed", "handler_settled") => Err(ExecError::new(
            "invalid_transition",
            "cannot settle subscription that is already closed",
            2,
        )),
        _ => Err(invalid_envelope(error::concat_parts(&[
            "invalid subscription state '",
            state,
            "' or event '",
            event,
            "'",
        ]))),
    }
}

fn parse_subscription_step_fields(
    raw_json: &str,
) -> ExecResult<(&'static str, &'static str, &'static str)> {
    if raw_json.len() > MAX_ENVELOPE_BYTES {
        return Err(invalid_envelope(error::msg_with_u64(
            "subscription step input exceeds ",
            MAX_ENVELOPE_BYTES as u64,
            " bytes",
        )));
    }
    let parsed = json::parse_borrowed(raw_json).map_err(|err| invalid_envelope(err.message))?;
    let root = parsed
        .as_object()
        .ok_or_else(|| invalid_envelope("subscription step input must be a json object"))?;
    let state = json::obj_get(root, "state")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| invalid_envelope("subscription step missing string 'state'"))?;
    let event = json::obj_get(root, "event")
        .and_then(JsonRef::as_str)
        .ok_or_else(|| invalid_envelope("subscription step missing string 'event'"))?;
    if !matches!(state, "open" | "closing" | "closed") {
        return Err(invalid_envelope(error::concat_parts(&[
            "invalid subscription state '",
            state,
            "'",
        ])));
    }
    if !matches!(event, "push" | "abort" | "handler_settled") {
        return Err(invalid_envelope(error::concat_parts(&[
            "invalid subscription event '",
            event,
            "'",
        ])));
    }
    step_subscription(state, event)
}

pub fn subscription_step_write_json(raw_json: &str, out: &mut String) -> ExecResult<()> {
    let (next_state, action, reason) = parse_subscription_step_fields(raw_json)?;
    out.push_str(r#"{"action":""#);
    out.push_str(action);
    out.push_str(r#"","next_state":""#);
    out.push_str(next_state);
    out.push_str(r#"","reason":""#);
    out.push_str(reason);
    out.push_str(r#""}"#);
    Ok(())
}

pub fn subscription_step_str(raw_json: &str) -> ExecResult<JsonValue> {
    let (next_state, action, reason) = parse_subscription_step_fields(raw_json)?;
    let mut out = BTreeMap::new();
    out.insert("next_state".to_string(), JsonValue::string(next_state));
    out.insert("action".to_string(), JsonValue::string(action));
    out.insert("reason".to_string(), JsonValue::string(reason));
    Ok(JsonValue::Object(out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_monotonic_taint_and_authority_ceiling() {
        let watch = validate_envelope_str(
            "subscription",
            r#"{"source":"watch","trust":"trusted","taint":0,"authority_ceiling":3}"#,
        )
        .expect("watch ok");
        let obj = watch.as_object().expect("obj");
        assert_eq!(obj.get("taint").and_then(JsonValue::as_u64), Some(1));
        assert_eq!(
            obj.get("authority_ceiling").and_then(JsonValue::as_u64),
            Some(1)
        );

        let sticky = validate_envelope_str(
            "subscription",
            r#"{"source":"manual","trust":"trusted","taint":1,"authority_ceiling":3}"#,
        )
        .expect("sticky ok");
        assert_eq!(
            sticky
                .as_object()
                .and_then(|m| m.get("authority_ceiling"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );

        let clean = validate_envelope_str(
            "subscription",
            r#"{"source":"schedule","trust":"trusted","authority_ceiling":2}"#,
        )
        .expect("clean ok");
        assert_eq!(
            clean
                .as_object()
                .and_then(|m| m.get("taint"))
                .and_then(JsonValue::as_u64),
            Some(0)
        );
        assert_eq!(
            clean
                .as_object()
                .and_then(|m| m.get("authority_ceiling"))
                .and_then(JsonValue::as_u64),
            Some(2)
        );

        let email = validate_envelope_str(
            "subscription",
            r#"{"source":"email","trust":"untrusted","taint":0,"authority_ceiling":3}"#,
        )
        .expect("email untrusted ok");
        assert_eq!(
            email
                .as_object()
                .and_then(|m| m.get("taint"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );
        assert_eq!(
            email
                .as_object()
                .and_then(|m| m.get("authority_ceiling"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );

        let email_escalated = validate_envelope_str(
            "subscription",
            r#"{"source":"email","trust":"trusted","taint":0,"authority_ceiling":1}"#,
        )
        .expect_err("email cannot claim trusted");
        assert_eq!(email_escalated.code, "invalid_envelope");

        let channel_untrusted = validate_envelope_str(
            "subscription",
            r#"{"source":"channel","trust":"untrusted","taint":0,"authority_ceiling":3}"#,
        )
        .expect("channel untrusted ok");
        assert_eq!(
            channel_untrusted
                .as_object()
                .and_then(|m| m.get("taint"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );
        assert_eq!(
            channel_untrusted
                .as_object()
                .and_then(|m| m.get("authority_ceiling"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );

        let webhook_trusted_claim = validate_envelope_str(
            "subscription",
            r#"{"source":"webhook","trust":"trusted","taint":0,"authority_ceiling":3}"#,
        )
        .expect("webhook forced tainted");
        assert_eq!(
            webhook_trusted_claim
                .as_object()
                .and_then(|m| m.get("taint"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );
        assert_eq!(
            webhook_trusted_claim
                .as_object()
                .and_then(|m| m.get("authority_ceiling"))
                .and_then(JsonValue::as_u64),
            Some(1)
        );
    }

    #[test]
    fn validates_extension_envelope_and_subscription_fsm() {
        let ext = validate_envelope_str(
            "extension",
            r#"{"schema":1,"id":"ext-mcp-tasks","capability":"io.modelcontextprotocol/tasks","entry":"./index.mjs","shims":["mcp_tasks_polyfill"],"metadata":{"custom":1}}"#,
        )
        .expect("ext ok");
        assert_eq!(
            ext.as_object()
                .and_then(|m| m.get("id"))
                .and_then(JsonValue::as_str),
            Some("ext-mcp-tasks")
        );

        let untrusted_ext = validate_envelope_str(
            "extension",
            r#"{"schema":1,"id":"ext-mcp-tasks","capability":"io.modelcontextprotocol/tasks","entry":"./index.mjs","shims":["mcp_tasks_polyfill"],"trust":"untrusted"}"#,
        )
        .expect_err("untrusted extension must fail");
        assert_eq!(untrusted_ext.code, "unsupported");

        assert_eq!(
            step_subscription("open", "push").expect("open push"),
            ("open", "deliver", "open")
        );
        assert_eq!(
            step_subscription("open", "abort").expect("open abort"),
            ("closing", "close_now", "aborted")
        );
        assert_eq!(
            step_subscription("closing", "push").expect("closing push"),
            ("closing", "drop_aborted", "closing_aborted")
        );
        assert_eq!(
            step_subscription("closing", "handler_settled").expect("closing settle"),
            ("closed", "noop", "handler_settled")
        );
        assert_eq!(
            step_subscription("closed", "push").expect("closed push"),
            ("closed", "drop_closed", "closed")
        );
        assert_eq!(
            step_subscription("closed", "handler_settled")
                .expect_err("double settle")
                .code,
            "invalid_transition"
        );
    }

    #[test]
    fn validate_envelope_write_json_matches_owned_output() {
        for (kind, payload) in [
            (
                "extension",
                r#"{"schema":1,"id":"ext-mcp-tasks","capability":"io.modelcontextprotocol/tasks","entry":"./index.mjs","shims":["mcp\u005ftasks_polyfill"],"metadata":{"z":2,"a":1}}"#,
            ),
            (
                "extension",
                r#"{"schema":1,"id":"ext-mcp-files","capability":"io.modelcontextprotocol/files","entry":"./index.mjs","shims":["mcp_files_polyfill"]}"#,
            ),
            (
                "subscription",
                r#"{"source":"schedule","trust":"trusted","taint":0,"authority_ceiling":2}"#,
            ),
        ] {
            let expected = validate_envelope_str(kind, payload)
                .expect("owned ok")
                .to_json_string();
            let mut streamed = String::new();
            validate_envelope_write_json(kind, payload, &mut streamed).expect("streamed ok");
            assert_eq!(streamed, expected);
        }
    }
}
