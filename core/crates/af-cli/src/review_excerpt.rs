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
use af_host::input;
use af_review::launch;
use serde_json::{Map, Value, json};

/// A string field's longest kept prefix.
const FIELD_MAX: usize = 256;
/// The whole file's bound.
const TOTAL_MAX: usize = 4096;
pub(crate) const REDACTED: &str = "<redacted>";

/// The longest prefix of `text` within [`FIELD_MAX`] bytes, secret-checked
/// whole and cut.
pub(crate) fn clean(text: &str) -> String {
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

fn common(
    host: &str,
    call_id: &str,
    obs: &ProviderObservation,
    leaked: bool,
) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert("host".into(), json!(host));
    out.insert("call_id".into(), json!(call_id));
    out.insert("category".into(), json!(obs.category));
    out.insert("observed_from".into(), json!(obs.observed_from));
    out.insert(
        "request_id".into(),
        text(obs.request_id.as_ref().map(|id| json!(id)).as_ref(), leaked),
    );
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
        // The classifier's own parser (a truncated emoji escape is repaired).
        .filter_map(input::parse_object)
        .rfind(|map| match obs.observed_from {
            ObservedFrom::Result => map.get("type") == Some(&json!("result")),
            ObservedFrom::ApiRetry => {
                map.get("type") == Some(&json!("system"))
                    && map.get("subtype") == Some(&json!("api_retry"))
            }
            _ => false,
        })
        .unwrap_or_default();
    let mut out = common("claude", call_id, obs, leaked);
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

/// A Codex reviewer's excerpt: the stderr line the outage was decided from
/// and its class (`launch::codex_outage_line`, the classifier's own rule).
pub fn codex(call_id: &str, stderr: &[u8], obs: &ProviderObservation, leaked: bool) -> Vec<u8> {
    let decided = launch::codex_outage_line(stderr);
    let mut out = common("codex", call_id, obs, leaked);
    out.insert(
        "line_class".into(),
        json!(decided.as_ref().map(|o| o.class)),
    );
    out.insert(
        "line_excerpt".into(),
        text(decided.as_ref().map(|o| json!(o.line)).as_ref(), leaked),
    );
    seal(out, "line_excerpt")
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::taxonomy::ProviderCategory;

    fn obs(
        category: ProviderCategory,
        observed_from: ObservedFrom,
        request_id: Option<&str>,
    ) -> ProviderObservation {
        ProviderObservation {
            category,
            retry_after_s: None,
            request_id: request_id.map(str::to_owned),
            observed_from,
        }
    }

    fn read(bytes: &[u8]) -> Value {
        serde_json::from_slice(bytes).unwrap()
    }

    /// F3: the excerpt names the line the classifier decided from, not the
    /// first `unexpected status` line (`launch::codex_outage` reads a status
    /// that is not 429 or 5xx as no decision and goes on to `too many requests`).
    #[test]
    fn a_codex_excerpt_keeps_the_line_the_category_was_decided_from() {
        let stderr =
            b"ERROR: unexpected status 400 Bad Request\nrate: Too Many Requests, slow down\n";
        let category = launch::codex_outage(stderr).unwrap().0;
        assert_eq!(category, ProviderCategory::RateLimit);
        let out = read(&codex(
            "c1",
            stderr,
            &obs(category, ObservedFrom::Stderr, None),
            false,
        ));
        assert_eq!(out["line_class"], "too_many_requests");
        assert_eq!(out["line_excerpt"], "rate: Too Many Requests, slow down");
        let status = b"noise\nERROR: unexpected status 503 Service Unavailable\n";
        let out = read(&codex(
            "c1",
            status,
            &obs(ProviderCategory::ServerError, ObservedFrom::Stderr, None),
            false,
        ));
        assert_eq!(out["line_class"], "unexpected_status");
        assert_eq!(
            out["line_excerpt"],
            "ERROR: unexpected status 503 Service Unavailable"
        );
    }

    /// F4: a result line the classifier reads (a truncated emoji escape is
    /// repaired by `input::parse_object`) is the line the excerpt reads.
    #[test]
    fn a_claude_excerpt_reads_a_line_with_a_lone_surrogate_like_the_classifier() {
        let stdout =
            br#"{"type":"result","subtype":"success","is_error":true,"result":"cut \ud83d"}"#;
        let out = read(&claude(
            "c1",
            stdout,
            &obs(ProviderCategory::Unknown, ObservedFrom::Result, None),
            false,
        ));
        assert_eq!(out["subtype"], "success");
        assert_eq!(out["is_error"], true);
        assert!(out["message_excerpt"].is_string(), "{out}");
    }

    /// F8: `request_id` is a free string like the others (§35 18).
    #[test]
    fn a_secret_shaped_request_id_is_redacted_and_an_absent_one_stays_null() {
        let secret = "ghp_abcdefghijklmnopqrstuvwxyz0123456789";
        let stdout = br#"{"type":"result","subtype":"success","is_error":true,"result":"x"}"#;
        let out = read(&claude(
            "c1",
            stdout,
            &obs(
                ProviderCategory::Unknown,
                ObservedFrom::Result,
                Some(secret),
            ),
            false,
        ));
        assert_eq!(out["request_id"], REDACTED);
        let out = read(&claude(
            "c1",
            stdout,
            &obs(
                ProviderCategory::Unknown,
                ObservedFrom::Result,
                Some("req_011CS"),
            ),
            false,
        ));
        assert_eq!(out["request_id"], "req_011CS");
        let out = read(&claude(
            "c1",
            stdout,
            &obs(ProviderCategory::Unknown, ObservedFrom::Result, None),
            false,
        ));
        assert!(out["request_id"].is_null());
        // A leaked call keeps no request id either.
        let out = read(&claude(
            "c1",
            stdout,
            &obs(
                ProviderCategory::Unknown,
                ObservedFrom::Result,
                Some("req_011CS"),
            ),
            true,
        ));
        assert!(out["request_id"].is_null());
    }
}
