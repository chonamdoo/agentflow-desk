//! Result and exit collection of a spawned host CLI (design §5
//! `provider.error`·`worker.exited`; product-gaps G-P1·G-P3; ledger #318).
//!
//! A `provider.error` category comes from a diagnostic **source** — a
//! structured field of an `api_retry` event, the result event, the
//! transcript's error field — never from numbers inside a body (#318). An
//! `is_error` result without a structured status is `unknown`, which is a
//! non-consuming `provider_unavailable` (§32.2), not a guess.

use af_core::record::ObservedFrom;
use af_core::taxonomy::{ProviderCategory, WorkerExitCause};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::Host;

/// The adapter-observed part of `provider.error` (the controller adds
/// `call_id`, `kind` and `observed_at`).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ProviderObservation {
    pub category: ProviderCategory,
    pub retry_after_s: Option<u64>,
    pub request_id: Option<String>,
    pub observed_from: ObservedFrom,
}

/// The adapter-observed part of `worker.exited` (G-P3).
#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Exited {
    pub exit_code: Option<i64>,
    pub cause: WorkerExitCause,
    pub result_subtype: Option<String>,
    pub num_turns: Option<u64>,
    pub duration_api_ms: Option<u64>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Collected {
    pub provider_errors: Vec<ProviderObservation>,
    pub exited: Exited,
}

/// How the process ended, as the supervisor saw it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProcessEnd {
    Exited(i64),
    Signaled(i32),
    Unobserved,
}

/// Claude result subtypes the adapter knows (documented `-p` result
/// messages). Any other value is not copied into the ledger.
pub const RESULT_SUBTYPES: [&str; 5] = [
    "success",
    "error_max_turns",
    "error_during_execution",
    "error_max_budget_usd",
    "error_max_structured_output_retries",
];

/// Category from a structured HTTP status (an integer field, not text).
pub fn category_from_status(status: i64) -> Option<ProviderCategory> {
    use ProviderCategory::*;
    Some(match status {
        429 => RateLimit,
        529 => Overloaded,
        401 | 403 => Auth,
        402 => SpendCap,
        404 => ModelNotFound,
        408 | 504 => Timeout,
        500..=599 => ServerError,
        _ => return None,
    })
}

/// Category from a structured error-kind field (an enum value, not text).
pub fn category_from_error_kind(kind: &str) -> Option<ProviderCategory> {
    use ProviderCategory::*;
    Some(match kind {
        "rate_limit" | "rate_limit_error" => RateLimit,
        "overloaded" | "overloaded_error" => Overloaded,
        "server_error" | "api_error" => ServerError,
        "authentication_failed" | "authentication_error" | "permission_error" => Auth,
        "billing_error" => SpendCap,
        "not_found_error" | "model_not_found" => ModelNotFound,
        "timeout" | "timeout_error" => Timeout,
        "max_output_tokens" => MaxOutputTokens,
        _ => return None,
    })
}

fn structured_category(status: Option<&Value>, kind: Option<&Value>) -> ProviderCategory {
    status
        .and_then(Value::as_i64)
        .and_then(category_from_status)
        .or_else(|| {
            kind.and_then(Value::as_str)
                .and_then(category_from_error_kind)
        })
        .unwrap_or(ProviderCategory::Unknown)
}

fn request_id(map: &Map<String, Value>) -> Option<String> {
    ["request_id", "requestId"]
        .iter()
        .find_map(|key| match map.get(*key) {
            Some(Value::String(s)) if !s.is_empty() && s.len() <= 128 => Some(s.clone()),
            _ => None,
        })
}

fn u64_field(map: &Map<String, Value>, key: &str) -> Option<u64> {
    map.get(key).and_then(Value::as_u64)
}

/// One `api_retry` system event → an observation.
fn api_retry(map: &Map<String, Value>) -> ProviderObservation {
    ProviderObservation {
        category: structured_category(map.get("error_status"), map.get("error")),
        retry_after_s: u64_field(map, "retry_delay_ms").map(|ms| ms.div_ceil(1_000)),
        request_id: request_id(map),
        observed_from: ObservedFrom::ApiRetry,
    }
}

/// A transcript entry that the host marked as an API error → an observation
/// classified by its structured `error` field only.
pub fn transcript_error(map: &Map<String, Value>) -> Option<ProviderObservation> {
    if map.get("isApiErrorMessage") != Some(&Value::Bool(true)) {
        return None;
    }
    Some(ProviderObservation {
        category: structured_category(None, map.get("error")),
        retry_after_s: None,
        request_id: request_id(map),
        observed_from: ObservedFrom::Transcript,
    })
}

struct ResultEvent {
    subtype: Option<String>,
    is_error: bool,
    num_turns: Option<u64>,
    duration_api_ms: Option<u64>,
}

fn result_event(map: &Map<String, Value>) -> ResultEvent {
    let subtype = map
        .get("subtype")
        .and_then(Value::as_str)
        .filter(|s| RESULT_SUBTYPES.contains(s))
        .map(str::to_owned);
    ResultEvent {
        subtype,
        is_error: map.get("is_error") == Some(&Value::Bool(true)),
        num_turns: u64_field(map, "num_turns"),
        duration_api_ms: u64_field(map, "duration_api_ms"),
    }
}

fn exit_cause(
    end: ProcessEnd,
    result: Option<&ResultEvent>,
    errors: &[ProviderObservation],
) -> WorkerExitCause {
    let provider = || {
        if errors
            .iter()
            .any(|e| e.category == ProviderCategory::ContextLimit)
        {
            WorkerExitCause::ContextLimit
        } else {
            WorkerExitCause::ProviderError
        }
    };
    if matches!(end, ProcessEnd::Signaled(_)) {
        return WorkerExitCause::Signal;
    }
    let Some(result) = result else {
        return if errors.is_empty() {
            WorkerExitCause::Unknown
        } else {
            provider()
        };
    };
    match (result.subtype.as_deref(), result.is_error) {
        (Some("success"), false) => WorkerExitCause::Completed,
        (Some("success"), true) => provider(),
        (Some("error_max_turns"), _) => WorkerExitCause::MaxTurns,
        (Some("error_max_budget_usd"), _) => WorkerExitCause::Budget,
        (Some("error_max_structured_output_retries"), _) => {
            WorkerExitCause::StructuredOutputMissing
        }
        (Some("error_during_execution"), _) if !errors.is_empty() => provider(),
        _ => WorkerExitCause::Unknown,
    }
}

/// Collect a spawned CLI's output stream (one JSON event per line; other
/// lines are body text and are ignored) and its process end.
pub fn collect(host: Host, stream: &[u8], end: ProcessEnd) -> Collected {
    let mut errors = Vec::new();
    let mut result: Option<ResultEvent> = None;
    if host == Host::Claude {
        for line in stream.split(|b| *b == b'\n') {
            let Ok(Value::Object(map)) = serde_json::from_slice::<Value>(line) else {
                continue;
            };
            match (map.get("type").and_then(Value::as_str), map.get("subtype")) {
                (Some("system"), Some(Value::String(s))) if s == "api_retry" => {
                    errors.push(api_retry(&map));
                }
                (Some("result"), _) => {
                    let event = result_event(&map);
                    if event.is_error && event.subtype.as_deref() == Some("success") {
                        errors.push(ProviderObservation {
                            category: ProviderCategory::Unknown,
                            retry_after_s: None,
                            request_id: request_id(&map),
                            observed_from: ObservedFrom::Result,
                        });
                    }
                    result = Some(event);
                }
                _ => {}
            }
        }
    }
    let cause = exit_cause(end, result.as_ref(), &errors);
    let exit_code = match end {
        ProcessEnd::Exited(code) => Some(code),
        ProcessEnd::Signaled(_) | ProcessEnd::Unobserved => None,
    };
    Collected {
        exited: Exited {
            exit_code,
            cause,
            result_subtype: result.as_ref().and_then(|r| r.subtype.clone()),
            num_turns: result.as_ref().and_then(|r| r.num_turns),
            duration_api_ms: result.as_ref().and_then(|r| r.duration_api_ms),
        },
        provider_errors: errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::record::{ProviderError, WorkerExited};
    use serde_json::json;

    fn lines(events: &[Value]) -> Vec<u8> {
        events
            .iter()
            .map(|e| format!("{e}\n"))
            .collect::<String>()
            .into_bytes()
    }

    #[test]
    fn observations_fit_the_ledger_record() {
        let out = collect(
            Host::Claude,
            &lines(&[
                json!({"type": "system", "subtype": "api_retry", "error_status": 429,
                            "retry_delay_ms": 30_001, "request_id": "req_1"}),
            ]),
            ProcessEnd::Exited(1),
        );
        let observation = serde_json::to_value(&out.provider_errors[0]).unwrap();
        let mut payload = observation.as_object().unwrap().clone();
        payload.insert("call_id".into(), json!("c1"));
        payload.insert("kind".into(), json!("reviewer"));
        payload.insert("observed_at".into(), json!("2026-10-27T10:00:00Z"));
        let record: ProviderError = serde_json::from_value(Value::Object(payload)).unwrap();
        assert_eq!(record.category, ProviderCategory::RateLimit);
        assert_eq!(record.retry_after_s, Some(31));

        let mut exited = serde_json::to_value(&out.exited)
            .unwrap()
            .as_object()
            .unwrap()
            .clone();
        exited.insert("compactions".into(), json!(0));
        exited.insert(
            "spool".into(),
            json!({"records": 0, "torn": 0, "dup": 0, "late": 0}),
        );
        let record: WorkerExited = serde_json::from_value(Value::Object(exited)).unwrap();
        assert_eq!(record.cause, WorkerExitCause::ProviderError);
    }

    #[test]
    fn status_wins_over_the_error_kind_and_unknown_statuses_fall_through() {
        assert_eq!(
            structured_category(Some(&json!(529)), Some(&json!("rate_limit"))),
            ProviderCategory::Overloaded
        );
        assert_eq!(
            structured_category(Some(&json!(400)), Some(&json!("rate_limit"))),
            ProviderCategory::RateLimit
        );
        assert_eq!(
            structured_category(Some(&json!(400)), Some(&json!("invalid_request"))),
            ProviderCategory::Unknown
        );
        assert_eq!(
            structured_category(Some(&json!(429.0)), None),
            ProviderCategory::Unknown
        );
    }

    #[test]
    fn a_context_limit_observation_names_the_exit_cause() {
        let errors = [ProviderObservation {
            category: ProviderCategory::ContextLimit,
            retry_after_s: None,
            request_id: None,
            observed_from: ObservedFrom::Transcript,
        }];
        assert_eq!(
            exit_cause(ProcessEnd::Exited(1), None, &errors),
            WorkerExitCause::ContextLimit
        );
    }

    #[test]
    fn generic_reads_no_stream() {
        let out = collect(
            Host::Generic,
            &lines(&[json!({"type": "system", "subtype": "api_retry", "error_status": 429})]),
            ProcessEnd::Exited(0),
        );
        assert!(out.provider_errors.is_empty());
        assert_eq!(out.exited.cause, WorkerExitCause::Unknown);
    }
}
