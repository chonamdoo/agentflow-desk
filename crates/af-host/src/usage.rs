//! `collect_usage(transcript, window)` — host-session cost (design §16.2,
//! product-gaps G-P11; ledger #260).
//!
//! The stage-1 worker is the user's host session; the controller does not
//! spawn it, so its `cost.call(kind=host)` comes from the host transcript,
//! read only (never copied). Assistant usage inside the attempt window
//! `[since, until)` (half-open, so adjacent attempts never count a boundary
//! message twice) is deduplicated by message id (the transcript repeats a
//! message per content block; the last occurrence wins). Anything
//! unobserved is `null`, never 0: a field missing on one counted message
//! makes that sum `null`, an unpriced model makes `usd` `null`, and no
//! counted message is `unobserved`. Lines that could not be read are
//! counted in `dropped_lines`. Subagent and session-switch files are PR 11.

use std::collections::BTreeMap;

use af_core::record::{CostKind, CostStatus};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::Host;
use crate::collect::{ProviderObservation, transcript_error};
use crate::input;
use crate::time::{Instant, parse_rfc3339};

/// USD per million tokens of one exact model id, and its retirement date
/// (§16.2 schema 2, product-gaps G-P17).
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ModelPrice {
    pub input_usd_per_mtok: f64,
    pub output_usd_per_mtok: f64,
    pub cache_write_5m_usd_per_mtok: f64,
    pub cache_write_1h_usd_per_mtok: f64,
    pub cache_read_usd_per_mtok: f64,
    /// `YYYY-MM-DD` or `null` — a required key (no default, G-P15).
    #[serde(deserialize_with = "required_nullable")]
    pub retirement_date: Option<String>,
}

/// An `Option` field whose key must be present (`null` is a value).
fn required_nullable<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    Option::<String>::deserialize(d)
}

/// Days since 1970-01-01 of a real calendar date `YYYY-MM-DD` (`None` for
/// anything else, including 2026-02-30).
pub fn civil_days(text: &str) -> Option<i64> {
    let b = text.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let digits = |r: std::ops::Range<usize>| -> Option<i64> {
        let part = text.get(r)?;
        part.bytes()
            .all(|c| c.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (y, m, d) = (digits(0..4)?, digits(5..7)?, digits(8..10)?);
    let leap = (y % 4 == 0 && y % 100 != 0) || y % 400 == 0;
    let month_days = [
        31,
        if leap { 29 } else { 28 },
        31,
        30,
        31,
        30,
        31,
        31,
        30,
        31,
        30,
        31,
    ];
    if !(1..=12).contains(&m) || d < 1 || d > month_days[(m - 1) as usize] {
        return None;
    }
    // Days from civil (Howard Hinnant).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some(era * 146_097 + doe - 719_468)
}

/// The kit price table (`assets/pricing.json`, pinned by digest in PR 4):
/// first-party list prices, an *estimate* for subscription host sessions.
#[derive(Deserialize, Clone, Debug, PartialEq, Default)]
#[serde(deny_unknown_fields)]
pub struct Pricing {
    pub version: u64,
    pub source: String,
    pub as_of: String,
    pub models: BTreeMap<String, ModelPrice>,
}

pub const PRICING_VERSION: u64 = 2;

/// Strict read: unknown keys, a different version, an empty source or date,
/// a negative or non-finite price, a missing or malformed `retirement_date`
/// are errors, never a default (G-P15·G-P17).
pub fn parse_pricing(bytes: &[u8]) -> Result<Pricing, String> {
    let pricing: Pricing = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if pricing.version != PRICING_VERSION {
        return Err(format!(
            "pricing version {} is not supported",
            pricing.version
        ));
    }
    if pricing.source.is_empty() || pricing.as_of.is_empty() {
        return Err("pricing source and as_of are required".to_owned());
    }
    for (model, price) in &pricing.models {
        let all = [
            price.input_usd_per_mtok,
            price.output_usd_per_mtok,
            price.cache_write_5m_usd_per_mtok,
            price.cache_write_1h_usd_per_mtok,
            price.cache_read_usd_per_mtok,
        ];
        if all.iter().any(|p| !p.is_finite() || *p < 0.0) {
            return Err(format!(
                "pricing for {model}: prices must be finite and >= 0"
            ));
        }
        if let Some(date) = &price.retirement_date
            && civil_days(date).is_none()
        {
            return Err(format!(
                "pricing for {model}: retirement_date must be a YYYY-MM-DD date or null"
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
    /// Non-empty lines that were not a JSON object, and assistant entries
    /// without a readable timestamp.
    pub dropped_lines: u64,
    /// The transcript exceeded [`input::MAX_TRANSCRIPT_BYTES`] and was not read.
    pub too_large: bool,
}

impl TranscriptView {
    pub fn unobserved() -> Self {
        Self {
            usage: HostUsage::unobserved(),
            provider_errors: Vec::new(),
            dropped_lines: 0,
            too_large: false,
        }
    }

    pub fn oversized() -> Self {
        Self {
            too_large: true,
            ..Self::unobserved()
        }
    }
}

/// The attribution window `[since, until)`.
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
        self.since <= at && at < self.until
    }
}

#[derive(Default, Clone)]
struct Message {
    model: Option<String>,
    usage: [Option<u64>; 4],
    /// `usage.cache_creation{ephemeral_5m_input_tokens, ephemeral_1h_input_tokens}`.
    cache_split: Option<(u64, u64)>,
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
    let split = usage
        .and_then(|u| u.get("cache_creation"))
        .and_then(Value::as_object)
        .and_then(|c| {
            Some((
                c.get("ephemeral_5m_input_tokens")?.as_u64()?,
                c.get("ephemeral_1h_input_tokens")?.as_u64()?,
            ))
        });
    let id = body.get("id").and_then(Value::as_str).map(str::to_owned);
    Some((
        id,
        Message {
            model,
            usage: USAGE_FIELDS.map(field),
            cache_split: split,
        },
    ))
}

fn sum(mut values: impl Iterator<Item = Option<u64>>) -> Option<u64> {
    values.try_fold(0u64, |acc, v| acc.checked_add(v?))
}

fn usd(messages: &[Message], pricing: &Pricing) -> Option<f64> {
    // Token counts stay far below 2^53, so the f64 conversion is exact.
    let cost = |tokens: u64, rate: f64| tokens as f64 * rate / 1_000_000.0;
    let mut total = 0.0;
    for message in messages {
        let price = pricing.models.get(message.model.as_deref()?)?;
        let [input, creation, read, output] = message.usage;
        // Cache writes: when the transcript splits them by TTL the split is
        // priced exactly; the flat `cache_creation_input_tokens` alone does
        // not say the TTL, so it is priced at the 5-minute rate (the
        // default TTL). This understates 1-hour writes reported without a
        // split — a documented estimate, like the whole table (§16.2).
        let writes = match message.cache_split {
            Some((five_minutes, one_hour)) => {
                cost(five_minutes, price.cache_write_5m_usd_per_mtok)
                    + cost(one_hour, price.cache_write_1h_usd_per_mtok)
            }
            None => cost(creation?, price.cache_write_5m_usd_per_mtok),
        };
        total += cost(input?, price.input_usd_per_mtok)
            + writes
            + cost(read?, price.cache_read_usd_per_mtok)
            + cost(output?, price.output_usd_per_mtok);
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
    if u64::try_from(transcript.len()).unwrap_or(u64::MAX) > input::MAX_TRANSCRIPT_BYTES {
        return TranscriptView::oversized();
    }
    // Every message id is attributed to one instant — its earliest
    // timestamp — *before* windows are applied, so a message whose content
    // blocks straddle a cut belongs to exactly one window (the usage of its
    // last occurrence is the one counted).
    let mut order: Vec<String> = Vec::new();
    let mut messages: BTreeMap<String, (Instant, Message)> = BTreeMap::new();
    let mut errors = Vec::new();
    let mut dropped: u64 = 0;
    for (index, line) in transcript.split(|b| *b == b'\n').enumerate() {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let Some(entry) = input::parse_object(line) else {
            dropped += 1; // torn or foreign line
            continue;
        };
        if entry.get("type").and_then(Value::as_str) != Some("assistant") {
            continue;
        }
        let Some(at) = entry
            .get("timestamp")
            .and_then(Value::as_str)
            .and_then(parse_rfc3339)
        else {
            dropped += 1;
            continue;
        };
        if let Some(error) = transcript_error(&entry) {
            if window.contains(at) {
                errors.push(error);
            }
            continue;
        }
        let Some((id, message)) = message(&entry) else {
            continue;
        };
        // A message without an id cannot be deduplicated: it counts once.
        let key = id.map_or_else(|| format!("\0line-{index}"), |id| format!("id:{id}"));
        let first = match messages.get(&key) {
            Some((seen, _)) => (*seen).min(at),
            None => {
                order.push(key.clone());
                at
            }
        };
        messages.insert(key, (first, message));
    }
    order.retain(|key| window.contains(messages[key].0));
    if order.is_empty() {
        return TranscriptView {
            usage: HostUsage::unobserved(),
            provider_errors: errors,
            dropped_lines: dropped,
            too_large: false,
        };
    }
    let counted: Vec<Message> = order.iter().map(|key| messages[key].1.clone()).collect();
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
        dropped_lines: dropped,
        too_large: false,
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
            br#"{"version": 2, "source": "test", "as_of": "2026-10-06", "models": {"m": {
                 "input_usd_per_mtok": 3.0, "output_usd_per_mtok": 15.0,
                 "cache_write_5m_usd_per_mtok": 3.75, "cache_write_1h_usd_per_mtok": 6.0,
                 "cache_read_usd_per_mtok": 0.3, "retirement_date": null}}}"#,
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
    fn cache_writes_use_the_ttl_split_or_the_five_minute_rate() {
        let split = json!({"input_tokens": 0, "cache_creation_input_tokens": 2_000_000,
                           "cache_read_input_tokens": 0, "output_tokens": 0,
                           "cache_creation": {"ephemeral_5m_input_tokens": 1_000_000,
                                              "ephemeral_1h_input_tokens": 1_000_000}});
        let view = collect_usage(
            Host::Claude,
            entry("a", "m", split).as_bytes(),
            window(),
            &priced(),
        );
        assert!((view.usage.usd.unwrap() - (3.75 + 6.0)).abs() < 1e-9);
        let flat = json!({"input_tokens": 0, "cache_creation_input_tokens": 2_000_000,
                          "cache_read_input_tokens": 0, "output_tokens": 0});
        let view = collect_usage(
            Host::Claude,
            entry("a", "m", flat).as_bytes(),
            window(),
            &priced(),
        );
        assert!((view.usage.usd.unwrap() - 7.5).abs() < 1e-9);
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
    fn civil_days_reads_only_real_dates() {
        assert_eq!(civil_days("1970-01-01"), Some(0));
        assert_eq!(civil_days("2000-03-01"), Some(11_017));
        assert_eq!(civil_days("2026-10-29"), Some(20_755));
        for bad in [
            "2026-02-29",
            "2026-00-10",
            "2026-04-31",
            "26-10-29",
            "2026-10-29Z",
            "+026-10-29",
        ] {
            assert_eq!(civil_days(bad), None, "{bad}");
        }
    }

    #[test]
    fn pricing_is_strict() {
        let price = r#"{"input_usd_per_mtok": 1, "output_usd_per_mtok": 1, "cache_write_5m_usd_per_mtok": 1,
                        "cache_write_1h_usd_per_mtok": 1, "cache_read_usd_per_mtok": 1, "retirement_date": null}"#;
        let good =
            format!(r#"{{"version": 2, "source": "s", "as_of": "d", "models": {{"m": {price}}}}}"#);
        assert_eq!(parse_pricing(good.as_bytes()).unwrap().models.len(), 1);
        let dated = good.replace(
            r#""retirement_date": null"#,
            r#""retirement_date": "2028-02-29""#,
        );
        assert_eq!(
            parse_pricing(dated.as_bytes()).unwrap().models["m"]
                .retirement_date
                .as_deref(),
            Some("2028-02-29")
        );
        for bad in [
            good.replace(r#""version": 2"#, r#""version": 1"#),
            good.replace(r#", "retirement_date": null"#, ""),
            good.replace(
                r#""retirement_date": null"#,
                r#""retirement_date": "2027-02-29""#,
            ),
            good.replace(
                r#""retirement_date": null"#,
                r#""retirement_date": "2027-1-01""#,
            ),
            good.replace(
                r#""retirement_date": null"#,
                r#""retirement_date": 20270101"#,
            ),
            good.replace(
                r#""retirement_date": null"#,
                r#""retirement_date": "2027-13-01""#,
            ),
            good.replace(r#""source": "s""#, r#""source": """#),
            good.replace(r#""as_of": "d", "#, ""),
            good.replace(r#""models""#, r#""extra": 1, "models""#),
            good.replace(
                r#""cache_read_usd_per_mtok": 1"#,
                r#""cache_read_usd_per_mtok": 1, "x": 1"#,
            ),
            good.replace(r#""cache_write_1h_usd_per_mtok": 1, "#, ""),
            good.replace(r#""input_usd_per_mtok": 1"#, r#""input_usd_per_mtok": -1"#),
            r#"{"version": 2, "models": {}}"#.to_owned(),
        ] {
            assert!(parse_pricing(bad.as_bytes()).is_err(), "{bad}");
        }
    }

    #[test]
    fn overflowing_sums_are_null_not_wrapped() {
        let big = entry("a", "m", json!({"input_tokens": u64::MAX}))
            + &entry("b", "m", json!({"input_tokens": 1}));
        let view = collect_usage(Host::Claude, big.as_bytes(), window(), &Pricing::default());
        assert_eq!(view.usage.input_tokens, None);
    }
}
