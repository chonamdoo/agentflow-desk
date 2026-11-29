use std::collections::{HashMap, VecDeque};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

const LOG_LIMIT: usize = 200;
const REQUEST_LIMIT: usize = 1024;

#[derive(Default)]
pub(super) struct Diagnostics {
    console: VecDeque<Value>,
    network_errors: VecDeque<Value>,
    requests: HashMap<String, String>,
    pub console_error_count: usize,
    pub network_error_count: usize,
}

impl Diagnostics {
    pub fn event(&mut self, message: &Value) {
        let params = &message["params"];
        match message["method"].as_str() {
            Some("Runtime.consoleAPICalled") => self.console_call(params),
            Some("Runtime.exceptionThrown") => self.exception(params),
            Some("Network.requestWillBeSent") => self.track_request(params),
            Some("Network.responseReceived") => self.response(params),
            Some("Network.loadingFailed") => self.loading_failed(params),
            Some("Network.loadingFinished") => {
                self.requests.remove(field(params, "requestId"));
            }
            _ => {}
        }
    }

    pub fn snapshot(&self, session: Value) -> Value {
        json!({
            "session": session,
            "console": self.console,
            "networkErrors": self.network_errors,
        })
    }

    fn console_call(&mut self, params: &Value) {
        let level = field(params, "type");
        let args = params["args"].as_array().map_or(&[][..], Vec::as_slice);
        let text = args
            .iter()
            .take(32)
            .map(console_arg)
            .collect::<Vec<_>>()
            .join(" ");
        self.record_console(level, &text, timestamp(params));
    }

    fn exception(&mut self, params: &Value) {
        let details = &params["exceptionDetails"];
        let text = details["exception"]["description"]
            .as_str()
            .unwrap_or_else(|| field(details, "text"));
        self.record_console("error", text, timestamp(params));
    }

    fn record_console(&mut self, level: &str, text: &str, ts_ms: i64) {
        if level == "error" || level == "assert" {
            self.console_error_count = self.console_error_count.saturating_add(1);
        }
        push_log(
            &mut self.console,
            json!({
                "level": level, "text": redact(text), "tsMs": ts_ms,
            }),
        );
    }

    fn track_request(&mut self, params: &Value) {
        let id = field(params, "requestId");
        if !id.is_empty() && (self.requests.len() < REQUEST_LIMIT || self.requests.contains_key(id))
        {
            self.requests
                .insert(id.to_owned(), redact_url(field(&params["request"], "url")));
        }
    }

    fn response(&mut self, params: &Value) {
        let response = &params["response"];
        let status = response["status"]
            .as_u64()
            .and_then(|value| u16::try_from(value).ok());
        let Some(status) = status.filter(|status| *status >= 400) else {
            return;
        };
        self.record_network(
            redact_url(field(response, "url")),
            &format!("HTTP {status}"),
            Some(status),
        );
    }

    fn loading_failed(&mut self, params: &Value) {
        let url = self
            .requests
            .remove(field(params, "requestId"))
            .unwrap_or_default();
        self.record_network(url, field(params, "errorText"), None);
    }

    fn record_network(&mut self, url: String, text: &str, status: Option<u16>) {
        self.network_error_count = self.network_error_count.saturating_add(1);
        push_log(
            &mut self.network_errors,
            json!({
                "url": url, "errorText": redact(text), "status": status, "tsMs": now_ms(),
            }),
        );
    }
}

fn push_log(log: &mut VecDeque<Value>, entry: Value) {
    if log.len() == LOG_LIMIT {
        log.pop_front();
    }
    log.push_back(entry);
}

fn console_arg(arg: &Value) -> String {
    if let Some(text) = arg["value"]
        .as_str()
        .or_else(|| arg["description"].as_str())
    {
        return redact(text);
    }
    redact(&arg["value"].to_string())
}

pub(super) fn field<'a>(value: &'a Value, name: &str) -> &'a str {
    value[name].as_str().unwrap_or_default()
}

pub(super) fn redact(text: &str) -> String {
    af_redact::redact_sensitive_text(text)
}

pub(super) fn redact_url(raw: &str) -> String {
    redact(&af_redact::redact_url_value(raw))
}

fn timestamp(params: &Value) -> i64 {
    params["timestamp"]
        .as_f64()
        .map_or_else(now_ms, |value| value as i64)
}

fn now_ms() -> i64 {
    let elapsed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX)
}
