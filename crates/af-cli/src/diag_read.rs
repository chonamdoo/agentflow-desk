use std::path::Path;

use serde_json::{Map, Value, json};

use crate::diag_store::{
    StreamDiagnostics, UNASSOCIATED_STREAM, diag_root, read_stream_diagnostics, stream_name_for_run,
};

pub const LISTED_EVENTS: usize = 50;

const KEPT_FIELDS: [&str; 8] = [
    "event_seq",
    "ts",
    "hook_name",
    "event_kind",
    "verdict_category",
    "reason_code",
    "task",
    "attempt",
];

fn text<'a>(event: &'a Value, key: &str) -> Option<&'a str> {
    event.get(key).and_then(Value::as_str)
}

fn is_hook_error(event: &Value) -> bool {
    text(event, "verdict_category") == Some("hook_error")
}

fn store_state(common: &Path) -> &'static str {
    if diag_root(common).is_dir() {
        "present"
    } else {
        "absent"
    }
}

fn brief(event: &Value) -> Value {
    let mut out = Map::new();
    for key in KEPT_FIELDS {
        out.insert(
            key.to_owned(),
            event.get(key).cloned().unwrap_or(Value::Null),
        );
    }
    let runtime = event.get("runtime");
    out.insert(
        "outcome".to_owned(),
        runtime
            .and_then(|r| r.get("outcome"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    out.insert(
        "exit_code".to_owned(),
        runtime
            .and_then(|r| r.get("exit_code"))
            .cloned()
            .unwrap_or(Value::Null),
    );
    Value::Object(out)
}

fn last_hook_error(read: &StreamDiagnostics) -> Value {
    read.events
        .iter()
        .rev()
        .find(|e| is_hook_error(e))
        .map_or(Value::Null, |e| {
            json!({
                "reason_code": text(e, "reason_code"),
                "ts": text(e, "ts"),
                "hook_name": text(e, "hook_name"),
                "event_seq": e.get("event_seq"),
            })
        })
}

fn counts(read: &StreamDiagnostics) -> Value {
    json!({
        "events": read.events.len(),
        "hook_errors": read.events.iter().filter(|e| is_hook_error(e)).count(),
        "last_hook_error": last_hook_error(read),
        "lost_count": read.lost_count,
        "lost_count_unknown": read.lost_count_unknown,
        "corrupt_lines": read.error_count,
    })
}

pub fn run_summary(common: &Path, run: &str) -> Value {
    let read = read_stream_diagnostics(common, &stream_name_for_run(Some(run)));
    let mut out = counts(&read);
    out["store"] = json!(store_state(common));
    out
}

fn stream_view(common: &Path, stream: &str) -> Value {
    let read = read_stream_diagnostics(common, stream);
    let skip = read.events.len().saturating_sub(LISTED_EVENTS);
    let mut out = counts(&read);
    out["stream"] = json!(stream);
    out["listed"] = json!(read.events[skip..].iter().map(brief).collect::<Vec<_>>());
    out["dropped_count"] = json!(read.dropped_count);
    out["dropped_count_unknown"] = json!(read.dropped_count_unknown);
    out
}

pub fn show(common: &Path, run: Option<&str>) -> Value {
    let mut streams = Vec::new();
    if let Some(run) = run {
        streams.push(stream_view(common, &stream_name_for_run(Some(run))));
    }
    streams.push(stream_view(common, UNASSOCIATED_STREAM));
    let empty = streams.iter().all(|s| s["events"] == json!(0));
    json!({"diagnostics": {
        "schema": 1,
        "run": run,
        "store": store_state(common),
        "message": empty.then_some("no diagnostics"),
        "streams": streams,
    }})
}
