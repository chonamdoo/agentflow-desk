//! The classification excerpt of a reviewer's `provider.error` (design §35 18).
//!
//! `review/<seq>.provider-error.json` (`seq` = the `provider.error` record)
//! lives outside the ledger so the host error table can later be improved
//! from evidence. A closed object of classification fields only; every free
//! string passes the ledger's secret-shape check before and after it is cut,
//! or is replaced by `<redacted>`. Never a header, an environment, a prompt
//! or review text; a call that `leaked` the session credential keeps no
//! message at all. The file is a diagnostic: its failure changes no fact.

use af_core::record::ObservedFrom;
use af_core::secret::secret_shaped;
use af_host::collect::ProviderObservation;
use serde_json::{Map, Value, json};

/// A string field's longest kept prefix.
const FIELD_MAX: usize = 256;
/// The whole file's bound.
const TOTAL_MAX: usize = 4096;
const REDACTED: &str = "<redacted>";

/// The longest prefix of `text` within [`FIELD_MAX`] bytes, secret-checked
/// whole and cut.
fn clean(text: &str) -> String {
    let mut end = text.len().min(FIELD_MAX);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let cut = &text[..end];
    if secret_shaped(text).is_some() || secret_shaped(cut).is_some() {
        REDACTED.into()
    } else {
        cut.to_owned()
    }
}

fn text(value: Option<&Value>, leaked: bool) -> Value {
    match value {
        Some(Value::String(s)) if !leaked => json!(clean(s)),
        _ => Value::Null,
    }
}

fn common(host: &str, call_id: &str, obs: &ProviderObservation) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("host".into(), json!(host));
    out.insert("call_id".into(), json!(call_id));
    out.insert("category".into(), json!(obs.category));
    out.insert("observed_from".into(), json!(obs.observed_from));
    out.insert("request_id".into(), json!(obs.request_id));
    out
}

fn seal(mut out: Map<String, Value>, message_key: &str) -> Vec<u8> {
    let mut bytes = serde_json::to_vec_pretty(&out).unwrap_or_default();
    if bytes.len() > TOTAL_MAX {
        out.insert(message_key.into(), Value::Null);
        bytes = serde_json::to_vec_pretty(&out).unwrap_or_default();
    }
    bytes.push(b'\n');
    bytes
}

/// A Claude reviewer's excerpt: the last event of the kind the observation
/// came from (`result` or `api_retry`) in its stream.
pub fn claude(call_id: &str, stdout: &[u8], obs: &ProviderObservation, leaked: bool) -> Vec<u8> {
    let event = stdout
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Map<String, Value>>(line).ok())
        .rfind(|map| match obs.observed_from {
            ObservedFrom::Result => map.get("type") == Some(&json!("result")),
            ObservedFrom::ApiRetry => {
                map.get("type") == Some(&json!("system"))
                    && map.get("subtype") == Some(&json!("api_retry"))
            }
            _ => false,
        })
        .unwrap_or_default();
    let mut out = common("claude", call_id, obs);
    out.insert("subtype".into(), text(event.get("subtype"), false));
    out.insert(
        "is_error".into(),
        event
            .get("is_error")
            .cloned()
            .filter(Value::is_boolean)
            .unwrap_or(Value::Null),
    );
    out.insert(
        "error_status".into(),
        event
            .get("error_status")
            .cloned()
            .filter(Value::is_i64)
            .unwrap_or(Value::Null),
    );
    out.insert("error_type".into(), text(event.get("error"), false));
    let message = if obs.observed_from == ObservedFrom::Result {
        event.get("result")
    } else {
        event.get("error_message").or_else(|| event.get("message"))
    };
    out.insert("message_excerpt".into(), text(message, leaked));
    seal(out, "message_excerpt")
}

/// A Codex reviewer's excerpt: the stderr line the outage signature matched
/// (the order of `launch::codex_outage`), and its class.
pub fn codex(call_id: &str, stderr: &[u8], obs: &ProviderObservation, leaked: bool) -> Vec<u8> {
    let text_all = String::from_utf8_lossy(stderr);
    let find = |needle: &str, digit: bool| {
        text_all.lines().find(|line| {
            let lower = line.to_ascii_lowercase();
            match lower.split_once(needle) {
                Some((_, rest)) if digit => rest.starts_with(|c: char| c.is_ascii_digit()),
                Some(_) => true,
                None => false,
            }
        })
    };
    let (class, line) = if let Some(line) = find("unexpected status ", true) {
        (Some("unexpected_status"), Some(line))
    } else if let Some(line) = find("too many requests", false) {
        (Some("too_many_requests"), Some(line))
    } else if let Some(line) = find("overloaded", false) {
        (Some("overloaded"), Some(line))
    } else {
        (None, None)
    };
    let mut out = common("codex", call_id, obs);
    out.insert("line_class".into(), json!(class));
    out.insert(
        "line_excerpt".into(),
        text(line.map(|l| json!(l)).as_ref(), leaked),
    );
    seal(out, "line_excerpt")
}
