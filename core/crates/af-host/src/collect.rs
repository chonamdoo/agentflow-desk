//! Result and exit collection of a spawned host CLI (design §5
//! `provider.error`·`worker.exited`; product-gaps G-P1·G-P3; ledger #318).
//!
//! `provider.error` observation rules (§5, v2.10.3):
//! (i) only structured fields classify — `error_status`, `error`, the result
//!     `subtype`, the transcript `isApiErrorMessage` + `error`; never numbers
//!     or prose in a body (#318);
//! (ii) an error result (`is_error: true` or an `error_*` subtype) yields a
//!     `provider.error` from its structured fields whatever the subtype; the
//!     turn and budget limit subtypes are `worker.exited.cause` only;
//! (iii) the consuming categories (`context_limit`, `max_output_tokens`,
//!     `invalid_output`) are kept through the adapter's host-value table
//!     ([`CLAUDE_ERROR_KINDS`]) and never fall to `unknown`;
//! (iv) an assistant response that started but ended without a terminal
//!     result (a torn last line included) on an abnormal exit that is not a
//!     controller cancel or timeout (a signal) is `response_incomplete,
//!     observed_from: exit_code`;
//! (v) an exit code alone (no stream observation) makes no `provider.error`
//!     — a crash is not misread as a non-consuming provider outage;
//! (vi) unpaired surrogate escapes are repaired before parsing.

use af_core::record::ObservedFrom;
use af_core::taxonomy::{ProviderCategory, WorkerExitCause};
use serde::Serialize;
use serde_json::{Map, Value};

use crate::Host;
use crate::input;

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
    /// The stream exceeded [`input::MAX_PAYLOAD_BYTES`] and was not read.
    pub too_large: bool,
}

/// How the process ended, as the supervisor saw it. A controller cancel or
/// timeout ends the process group with a signal.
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

/// Limit subtypes: a (consuming) cause of `worker.exited`, never a provider
/// error even with structured fields attached (§5 (ii), b37fa8c).
const LIMIT_SUBTYPES: [&str; 3] = [
    "error_max_turns",
    "error_max_budget_usd",
    "error_max_structured_output_retries",
];

/// `stream_event` kinds that mean an assistant response has started (§5
/// (iv)); others (`ping`, `message_stop`, ...) are not evidence. Adapter
/// table, sorted; hand-written from documented shapes `[추정]`.
pub const CLAUDE_RESPONSE_START_EVENTS: [&str; 3] = [
    "content_block_delta",
    "content_block_start",
    "message_start",
];

/// The response-start table of a 1a adapter (empty for generic).
pub fn response_start_events(host: Host) -> &'static [&'static str] {
    match host {
        Host::Claude => &CLAUDE_RESPONSE_START_EVENTS,
        _ => &[],
    }
}

/// Whether an event's structural types mean a response started.
fn starts_response(top: Option<&str>, event: Option<&str>) -> bool {
    match top {
        Some("assistant") => true,
        Some("stream_event") => event.is_some_and(|e| CLAUDE_RESPONSE_START_EVENTS.contains(&e)),
        _ => false,
    }
}

/// The Claude adapter's host-value table for structured `error` values
/// (rule (iii)). Hand-written from documented shapes `[추정]` — refreshed
/// from captured fixtures in 1b (§32.5). Unlisted values are `unknown`.
pub const CLAUDE_ERROR_KINDS: [(&str, ProviderCategory); 20] = [
    ("api_error", ProviderCategory::ServerError),
    ("authentication_error", ProviderCategory::Auth),
    ("authentication_failed", ProviderCategory::Auth),
    ("billing_error", ProviderCategory::SpendCap),
    ("context_limit", ProviderCategory::ContextLimit),
    ("invalid_output", ProviderCategory::InvalidOutput),
    ("max_output_tokens", ProviderCategory::MaxOutputTokens),
    ("model_not_found", ProviderCategory::ModelNotFound),
    ("not_found_error", ProviderCategory::ModelNotFound),
    ("overloaded", ProviderCategory::Overloaded),
    ("overloaded_error", ProviderCategory::Overloaded),
    ("permission_error", ProviderCategory::Auth),
    ("prompt_too_long", ProviderCategory::ContextLimit),
    ("rate_limit", ProviderCategory::RateLimit),
    ("rate_limit_error", ProviderCategory::RateLimit),
    ("response_incomplete", ProviderCategory::ResponseIncomplete),
    ("server_error", ProviderCategory::ServerError),
    ("spend_cap", ProviderCategory::SpendCap),
    ("timeout", ProviderCategory::Timeout),
    ("timeout_error", ProviderCategory::Timeout),
];

/// agy headless `result.finished_reason` values that are provider errors
/// (documented `print_timeout`; the other documented reasons `interrupted`
/// and `error` carry no cause). Unmeasured — design §8.2 agy column.
pub const AGY_ERROR_KINDS: [(&str, ProviderCategory); 1] =
    [("print_timeout", ProviderCategory::Timeout)];

/// The host-value table of a 1a adapter (empty for generic: no stream).
pub fn error_kinds(host: Host) -> &'static [(&'static str, ProviderCategory)] {
    match host {
        Host::Claude => &CLAUDE_ERROR_KINDS,
        Host::Agy => &AGY_ERROR_KINDS,
        _ => &[],
    }
}

fn agy_result_errors(stream: &[u8]) -> Vec<ProviderObservation> {
    stream
        .split(|b| *b == b'\n')
        .filter_map(input::parse_object)
        .filter(|map| map.get("type").and_then(Value::as_str) == Some("result"))
        .filter_map(|map| {
            let reason = map.get("finished_reason").and_then(Value::as_str)?;
            let (_, category) = AGY_ERROR_KINDS.iter().find(|(kind, _)| *kind == reason)?;
            Some(ProviderObservation {
                category: *category,
                retry_after_s: None,
                request_id: None,
                observed_from: ObservedFrom::Result,
            })
        })
        .collect()
}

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

/// Category from a structured error-kind value, exact match in the table.
pub fn category_from_error_kind(kind: &str) -> Option<ProviderCategory> {
    CLAUDE_ERROR_KINDS
        .iter()
        .find(|(value, _)| *value == kind)
        .map(|(_, category)| *category)
}

/// Whether a map carries a structured diagnostic field (rule (i)).
fn has_structured_fields(map: &Map<String, Value>) -> bool {
    map.get("error_status").is_some_and(Value::is_i64)
        || map.get("error").is_some_and(Value::is_string)
}

fn structured_category(map: &Map<String, Value>) -> ProviderCategory {
    map.get("error_status")
        .and_then(Value::as_i64)
        .and_then(category_from_status)
        .or_else(|| {
            map.get("error")
                .and_then(Value::as_str)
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

/// One `api_retry` system event → an observation. `retry_delay_ms` is the
/// CLI's backoff in milliseconds; `retry_after_s` is it rounded *up* to
/// whole seconds (never the millisecond count read as seconds).
fn api_retry(map: &Map<String, Value>) -> ProviderObservation {
    ProviderObservation {
        category: structured_category(map),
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
        category: map
            .get("error")
            .and_then(Value::as_str)
            .and_then(category_from_error_kind)
            .unwrap_or(ProviderCategory::Unknown),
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

/// Rule (ii): the observation an error result makes, if any.
fn result_error(map: &Map<String, Value>) -> Option<ProviderObservation> {
    let subtype = map.get("subtype").and_then(Value::as_str).unwrap_or("");
    if LIMIT_SUBTYPES.contains(&subtype) {
        return None;
    }
    let is_error = map.get("is_error") == Some(&Value::Bool(true));
    if !(is_error || subtype.starts_with("error_")) {
        return None;
    }
    let category = if has_structured_fields(map) {
        structured_category(map)
    } else if is_error && subtype == "success" {
        // The host says the call failed and gives no cause: `unknown`, the
        // non-consuming outage (§32.2), not a guess from the body.
        ProviderCategory::Unknown
    } else {
        // `error_during_execution` without a diagnostic may be a crash (v).
        return None;
    };
    Some(ProviderObservation {
        category,
        retry_after_s: None,
        request_id: request_id(map),
        observed_from: ObservedFrom::Result,
    })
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
        // The process observation outranks the host's own report: success
        // is `completed` only with an observed exit 0 (v2.10.3).
        (Some("success"), false) if end == ProcessEnd::Exited(0) => WorkerExitCause::Completed,
        (Some("success"), false) => WorkerExitCause::Unknown,
        (Some("error_max_turns"), _) => WorkerExitCause::MaxTurns,
        (Some("error_max_budget_usd"), _) => WorkerExitCause::Budget,
        (Some("error_max_structured_output_retries"), _) => {
            WorkerExitCause::StructuredOutputMissing
        }
        _ if !errors.is_empty() => provider(),
        _ => WorkerExitCause::Unknown,
    }
}

/// A torn last line (no trailing newline) whose structural types — found by
/// a token scan, never by searching the text — began a response.
fn torn_response_tail(stream: &[u8]) -> bool {
    if stream.ends_with(b"\n") {
        return false;
    }
    let tail = stream.rsplit(|b| *b == b'\n').next().unwrap_or(&[]);
    let tail = tail.trim_ascii();
    if input::parse(tail).is_some() {
        return false; // complete: already read as an event
    }
    let types = crate::prefix::types(&input::replace_lone_surrogates(tail));
    starts_response(types.top.as_deref(), types.event.as_deref())
}

/// The outcome when the stream was too large to read: process end only.
pub fn oversized(end: ProcessEnd) -> Collected {
    let mut out = collect(Host::Generic, b"", end);
    out.too_large = true;
    out
}

/// Collect a spawned CLI's output stream (one JSON event per line; other
/// lines are body text and are ignored) and its process end.
pub fn collect(host: Host, stream: &[u8], end: ProcessEnd) -> Collected {
    let mut errors = Vec::new();
    let mut result: Option<ResultEvent> = None;
    let mut response_started = false;
    if host == Host::Agy {
        errors.extend(agy_result_errors(stream));
    }
    if host == Host::Claude {
        for line in stream.split(|b| *b == b'\n') {
            let Some(map) = input::parse_object(line) else {
                continue;
            };
            match (map.get("type").and_then(Value::as_str), map.get("subtype")) {
                (Some("system"), Some(Value::String(s))) if s == "api_retry" => {
                    errors.push(api_retry(&map));
                }
                (top @ Some("assistant" | "stream_event"), _) => {
                    let event = map
                        .get("event")
                        .and_then(|e| e.get("type"))
                        .and_then(Value::as_str);
                    response_started |= starts_response(top, event);
                }
                (Some("result"), _) => {
                    errors.extend(result_error(&map));
                    result = Some(result_event(&map));
                }
                _ => {}
            }
        }
        response_started |= torn_response_tail(stream);
        let abnormal = matches!(end, ProcessEnd::Exited(code) if code != 0);
        if response_started && result.is_none() && abnormal {
            errors.push(ProviderObservation {
                category: ProviderCategory::ResponseIncomplete,
                retry_after_s: None,
                request_id: None,
                observed_from: ObservedFrom::ExitCode,
            });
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
        too_large: false,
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
    fn agy_headless_reads_only_the_documented_finished_reason() {
        let stream = lines(&[
            json!({"type": "result", "status": "ERROR", "finished_reason": "print_timeout"}),
            json!({"type": "result", "status": "ERROR", "finished_reason": "interrupted"}),
            json!({"type": "assistant", "finished_reason": "print_timeout"}),
            json!({"type": "result", "error": "rate_limit_error", "error_status": 429}),
        ]);
        let out = collect(Host::Agy, &stream, ProcessEnd::Exited(1));
        assert_eq!(out.provider_errors.len(), 1);
        assert_eq!(out.provider_errors[0].category, ProviderCategory::Timeout);
        assert_eq!(out.provider_errors[0].observed_from, ObservedFrom::Result);
        let claude_shaped =
            lines(&[json!({"type": "system", "subtype": "api_retry", "error_status": 429})]);
        assert!(
            collect(Host::Agy, &claude_shaped, ProcessEnd::Exited(1))
                .provider_errors
                .is_empty()
        );
        assert!(response_start_events(Host::Agy).is_empty());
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
        let category = |v: Value| structured_category(v.as_object().unwrap());
        assert_eq!(
            category(json!({"error_status": 529, "error": "rate_limit"})),
            ProviderCategory::Overloaded
        );
        assert_eq!(
            category(json!({"error_status": 400, "error": "rate_limit"})),
            ProviderCategory::RateLimit
        );
        assert_eq!(
            category(json!({"error_status": 400, "error": "invalid_request"})),
            ProviderCategory::Unknown
        );
        assert_eq!(
            category(json!({"error_status": 429.0})),
            ProviderCategory::Unknown
        );
    }

    #[test]
    fn every_consuming_category_has_a_host_value() {
        for category in [
            ProviderCategory::ContextLimit,
            ProviderCategory::MaxOutputTokens,
            ProviderCategory::InvalidOutput,
        ] {
            assert!(category.consumes_attempt());
            assert!(CLAUDE_ERROR_KINDS.iter().any(|(_, c)| *c == category));
        }
        assert!(CLAUDE_ERROR_KINDS.windows(2).all(|w| w[0].0 < w[1].0));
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

    #[test]
    fn oversized_streams_keep_only_the_process_end() {
        let out = oversized(ProcessEnd::Signaled(9));
        assert!(out.too_large && out.provider_errors.is_empty());
        assert_eq!(out.exited.cause, WorkerExitCause::Signal);
    }
}
