//! `collect_usage(transcript, window)` — host-session cost (design §16.2,
//! product-gaps G-P11; ledger #260).
//!
//! The stage-1 worker is the user's host session; the controller does not
//! spawn it, so its `cost.call(kind=host)` comes from the host transcript,
//! read only (never copied). Assistant usage inside the attempt window is
//! deduplicated by message id (the transcript repeats a message per content
//! block; the last occurrence wins). Anything unobserved is `null`, never 0:
//! a field missing on one counted message makes that sum `null`, an unpriced
//! model makes `usd` `null`, and no counted message is `unobserved`.

use std::collections::BTreeMap;

use af_core::record::{CostKind, CostStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Host;
use crate::collect::{ProviderObservation, transcript_error};
use crate::time::{Instant, parse_rfc3339};

/// USD per million tokens of one model.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelPrice {
    pub input_usd_per_mtok: f64,
    pub output_usd_per_mtok: f64,
    pub cache_creation_usd_per_mtok: f64,
    pub cache_read_usd_per_mtok: f64,
}

/// The kit price table (`assets/pricing.json`, pinned by digest in PR 4).
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Pricing {
    pub version: u64,
    pub models: BTreeMap<String, ModelPrice>,
}

pub const PRICING_VERSION: u64 = 1;

/// Strict read: unknown keys, a different version or a negative or
/// non-finite price are errors, never a default (G-P15).
pub fn parse_pricing(bytes: &[u8]) -> Result<Pricing, String> {
    let pricing: Pricing = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if pricing.version != PRICING_VERSION {
        return Err(format!(
            "pricing version {} is not supported",
            pricing.version
        ));
    }
    for (model, price) in &pricing.models {
        let all = [
            price.input_usd_per_mtok,
            price.output_usd_per_mtok,
            price.cache_creation_usd_per_mtok,
            price.cache_read_usd_per_mtok,
        ];
        if all.iter().any(|p| !p.is_finite() || *p < 0.0) {
            return Err(format!(
                "pricing for {model}: prices must be finite and >= 0"
            ));
        }
    }
    Ok(pricing)
}

/// The observed part of a host `cost.call` (the controller adds `call_id`,
/// `kit_version`, `attempt`, `node_invocation`, `started`, `ended`).
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct HostUsage {
    pub kind: CostKind,
    pub model_requested: Option<String>,
    pub model_observed: Option<String>,
    pub input_tokens: Option<u64>,
    pub cache_creation_input_tokens: Option<u64>,
    pub cache_read_input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub usd: Option<f64>,
    pub status: CostStatus,
    /// Distinct assistant messages counted (diagnostic, not a ledger field).
    pub messages: u64,
}

impl HostUsage {
    pub fn unobserved() -> Self {
        Self {
            kind: CostKind::Host,
            model_requested: None,
            model_observed: None,
            input_tokens: None,
            cache_creation_input_tokens: None,
            cache_read_input_tokens: None,
            output_tokens: None,
            usd: None,
            status: CostStatus::Unobserved,
            messages: 0,
        }
    }
}

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct TranscriptView {
    pub usage: HostUsage,
    pub provider_errors: Vec<ProviderObservation>,
}

impl TranscriptView {
    pub fn unobserved() -> Self {
        Self {
            usage: HostUsage::unobserved(),
            provider_errors: Vec::new(),
        }
    }
}

/// The attribution window, inclusive at both ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub since: Instant,
    pub until: Instant,
}

impl Window {
    /// `None` unless both ends are RFC 3339 and `since <= until`.
    pub fn parse(since: &str, until: &str) -> Option<Self> {
        let since = parse_rfc3339(since)?;
        let until = parse_rfc3339(until)?;
        (since <= until).then_some(Self { since, until })
    }

    fn contains(self, at: Instant) -> bool {
        self.since <= at && at <= self.until
    }
}

#[derive(Default, Clone)]
struct Message {
    model: Option<String>,
    usage: [Option<u64>; 4],
}

const USAGE_FIELDS: [&str; 4] = [
    "input_tokens",
    "cache_creation_input_tokens",
    "cache_read_input_tokens",
    "output_tokens",
];

const SYNTHETIC_MODEL: &str = "<synthetic>";

fn message(entry: &Map<String, Value>) -> Option<(Option<String>, Message)> {
    let body = entry.get("message")?.as_object()?;
    let model = body.get("model").and_then(Value::as_str).map(str::to_owned);
    if model.as_deref() == Some(SYNTHETIC_MODEL) {
        return None;
    }
    let usage = body.get("usage").and_then(Value::as_object);
    let field = |key: &str| usage.and_then(|u| u.get(key)).and_then(Value::as_u64);
    let id = body.get("id").and_then(Value::as_str).map(str::to_owned);
    Some((
        id,
        Message {
            model,
            usage: USAGE_FIELDS.map(field),
        },
    ))
}

fn sum(mut values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    values.try_fold(0u64, |acc, v| acc.checked_add(v?))
}

fn usd(messages: &[Message], pricing: &Pricing) -> Option<f64> {
    let mut total = 0.0;
    for message in messages {
        let price = pricing.models.get(message.model.as_deref()?)?;
        let [input, creation, read, output] = message.usage;
        let per = |tokens: Option<u64>, rate: f64| -> Option<f64> {
            // Token counts stay far below 2^53; the conversion is exact.
            Some(tokens? as f64 * rate / 1_000_000.0)
        };
        total += per(input, price.input_usd_per_mtok)?
            + per(creation, price.cache_creation_usd_per_mtok)?
            + per(read, price.cache_read_usd_per_mtok)?
            + per(output, price.output_usd_per_mtok)?;
    }
    Some(total)
}

/// Read a host transcript (bytes the caller loaded) for one window.
pub fn collect_usage(
    host: Host,
    transcript: &[u8],
    window: Window,
    pricing: &Pricing,
) -> TranscriptView {
    if host != Host::Claude {
        return TranscriptView::unobserved();
    }
    let mut order: Vec<String> = Vec::new();
    let mut messages: BTreeMap<String, Message> = BTreeMap::new();
    let mut errors = Vec::new();
    for (index, line) in transcript.split(|b| *b == b'\n').enumerate() {
        let Ok(Value::Object(entry)) = serde_json::from_slice::<Value>(line) else {
            continue; // torn or foreign line
        };
        if entry.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(at) = entry
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339)
        else {
            continue;
        };
        if !window.contains(at) {
            continue;
        }
        if let Some(error) = transcript_error(&entry) {
            errors.push(error);
            continue;
        }
        let Some((id, message)) = message(&entry) else {
            continue;
        };
        // A message without an id cannot be deduplicated: it counts once.
        let key = id.map_or_else(|| format!("\0line-{index}"), |id| format!("id:{id}"));
        if !messages.contains_key(&key) {
            order.push(key.clone());
        }
        messages.insert(key, message);
    }
    if order.is_empty() {
        return TranscriptView {
            usage: HostUsage::unobserved(),
            provider_errors: errors,
        };
    }
    let counted: Vec<Message> = order.iter().map(|key| messages[key].clone()).collect();
    let field = |i: usize| sum(counted.iter().map(|m| m.usage[i]));
    let first_model = counted[0].model.clone();
    let model_observed =
        first_model.filter(|m| counted.iter().all(|c| c.model.as_deref() == Some(m)));
    TranscriptView {
        usage: HostUsage {
            kind: CostKind::Host,
            model_requested: None,
            model_observed,
            input_tokens: field(0),
            cache_creation_input_tokens: field(1),
            cache_read_input_tokens: field(2),
            output_tokens: field(3),
            usd: usd(&counted, pricing),
            status: CostStatus::ObservedFromTranscript,
            messages: u64::try_from(counted.len()).unwrap_or(u64::MAX),
        },
        provider_errors: errors,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_core::record::CostCall;
    use serde_json::json;

    fn window() -> Window {
        Window::parse("2026-10-27T10:00:00Z", "2026-10-27T11:00:00Z").unwrap()
    }

    fn entry(id: &str, model: &str, usage: Value) -> String {
        format!(
            "{}\n",
            json!({"type": "assistant", "timestamp": "2026-10-27T10:05:00Z",
                   "message": {"id": id, "model": model, "usage": usage}})
        )
    }

    fn priced() -> Pricing {
        parse_pricing(
            br#"{"version": 1, "models": {"m": {"input_usd_per_mtok": 3.0, "output_usd_per_mtok": 15.0,
                 "cache_creation_usd_per_mtok": 3.75, "cache_read_usd_per_mtok": 0.3}}}"#,
        )
        .unwrap()
    }

    #[test]
    fn usd_is_computed_only_when_every_message_is_priced_and_complete() {
        let full = json!({"input_tokens": 1_000_000, "cache_creation_input_tokens": 0,
                          "cache_read_input_tokens": 1_000_000, "output_tokens": 100_000});
        let view = collect_usage(
            Host::Claude,
            entry("a", "m", full.clone()).as_bytes(),
            window(),
            &priced(),
        );
        let usd = view.usage.usd.unwrap();
        assert!((usd - (3.0 + 0.3 + 1.5)).abs() < 1e-9, "{usd}");

        let unpriced = entry("a", "m", full.clone()) + &entry("b", "other", full.clone());
        let view = collect_usage(Host::Claude, unpriced.as_bytes(), window(), &priced());
        assert_eq!(view.usage.usd, None);
        assert_eq!(view.usage.input_tokens, Some(2_000_000));

        let partial = entry("a", "m", json!({"input_tokens": 5}));
        let view = collect_usage(Host::Claude, partial.as_bytes(), window(), &priced());
        assert_eq!(view.usage.usd, None);
        assert_eq!(view.usage.output_tokens, None);
        assert_eq!(view.usage.input_tokens, Some(5));
    }

    #[test]
    fn usage_fits_the_ledger_cost_call() {
        let view = collect_usage(
            Host::Claude,
            entry("a", "m", json!({"input_tokens": 1, "output_tokens": 2})).as_bytes(),
            window(),
            &Pricing::default(),
        );
        for usage in [view.usage, HostUsage::unobserved()] {
            let mut payload = serde_json::to_value(&usage)
                .unwrap()
                .as_object()
                .unwrap()
                .clone();
            payload.remove("messages");
            payload.insert("call_id".into(), json!("c1"));
            payload.insert("kit_version".into(), json!("2.0.0-alpha.0"));
            let call: CostCall = serde_json::from_value(Value::Object(payload)).unwrap();
            assert_eq!(call.kind, CostKind::Host);
            assert_eq!(call.model_requested, None);
        }
    }

    #[test]
    fn pricing_is_strict() {
        for bad in [
            r#"{"version": 2, "models": {}}"#,
            r#"{"version": 1, "models": {}, "extra": 1}"#,
            r#"{"version": 1}"#,
            r#"{"version": 1, "models": {"m": {"input_usd_per_mtok": 1}}}"#,
            r#"{"version": 1, "models": {"m": {"input_usd_per_mtok": -1, "output_usd_per_mtok": 1,
                 "cache_creation_usd_per_mtok": 1, "cache_read_usd_per_mtok": 1}}}"#,
        ] {
            assert!(parse_pricing(bad.as_bytes()).is_err(), "{bad}");
        }
        assert_eq!(
            parse_pricing(br#"{"version": 1, "models": {}}"#)
                .unwrap()
                .models
                .len(),
            0
        );
    }

    #[test]
    fn overflowing_sums_are_null_not_wrapped() {
        let big = entry("a", "m", json!({"input_tokens": u64::MAX}))
            + &entry("b", "m", json!({"input_tokens": 1}));
        let view = collect_usage(Host::Claude, big.as_bytes(), window(), &Pricing::default());
        assert_eq!(view.usage.input_tokens, None);
    }
}
