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

/// Codex rollout usage (measured 0.165.0, design §32.x
/// `feat/1b-codex-omp-adapters`): one `token_usage_record` per model
/// response, deduplicated by `response_id` (the last occurrence wins),
/// inside the window by its own timestamp. OpenAI counts cached tokens
/// inside `input_tokens`; the ledger's `input_tokens` is the uncached part
/// (Claude semantics). The model is the window's `turn_context.model` when
/// it is one model. Unpriced models (every OpenAI model today) are `usd:
/// null`.
fn codex_usage(transcript: &[u8], window: Window, pricing: &Pricing) -> TranscriptView {
    let mut order: Vec<String> = Vec::new();
    let mut counted: BTreeMap<String, [Option<u64>; 4]> = BTreeMap::new();
    let mut models: Vec<String> = Vec::new();
    let mut dropped: u64 = 0;
    for (index, line) in transcript.split(|b| *b == b'\n').enumerate() {
        if line.trim_ascii().is_empty() {
            continue;
        }
        let Some(entry) = input::parse_object(line) else {
            dropped += 1;
            continue;
        };
        let kind = entry.get("type").and_then(Value::as_str);
        if !matches!(kind, Some("token_usage_record" | "turn_context")) {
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
        if !window.contains(at) {
            continue;
        }
        let Some(payload) = entry.get("payload").and_then(Value::as_object) else {
            dropped += 1;
            continue;
        };
        if kind == Some("turn_context") {
            if let Some(model) = payload.get("model").and_then(Value::as_str)
                && !models.iter().any(|m| m == model)
            {
                models.push(model.to_owned());
            }
            continue;
        }
        let usage = payload.get("usage").and_then(Value::as_object);
        let field = |key: &str| usage.and_then(|u| u.get(key)).and_then(Value::as_u64);
        let cached = field("cached_input_tokens");
        let row = [
            field("input_tokens")
                .zip(cached)
                .and_then(|(i, c)| i.checked_sub(c)),
            field("cache_write_input_tokens"),
            cached,
            field("output_tokens"),
        ];
        let key = payload
            .get("response_id")
            .and_then(Value::as_str)
            .map_or_else(|| format!("\0line-{index}"), |id| format!("id:{id}"));
        if !counted.contains_key(&key) {
            order.push(key.clone());
        }
        counted.insert(key, row);
    }
    if order.is_empty() {
        return TranscriptView {
            dropped_lines: dropped,
            ..TranscriptView::unobserved()
        };
    }
    let rows: Vec<[Option<u64>; 4]> = order.iter().map(|k| counted[k]).collect();
    let field = |i: usize| sum(rows.iter().map(|r| r[i]));
    let model_observed = (models.len() == 1).then(|| models[0].clone());
    let usd = model_observed
        .as_deref()
        .and_then(|m| pricing.models.get(m))
        .and_then(|price| {
            let cost = |tokens: Option<u64>, rate: f64| Some(tokens? as f64 * rate / 1_000_000.0);
            Some(
                cost(field(0), price.input_usd_per_mtok)?
                    + cost(field(1), price.cache_write_5m_usd_per_mtok)?
                    + cost(field(2), price.cache_read_usd_per_mtok)?
                    + cost(field(3), price.output_usd_per_mtok)?,
            )
        });
    TranscriptView {
        usage: HostUsage {
            kind: CostKind::Host,
            model_requested: None,
            model_observed,
            input_tokens: field(0),
            cache_creation_input_tokens: field(1),
            cache_read_input_tokens: field(2),
            output_tokens: field(3),
            usd,
            status: CostStatus::ObservedFromTranscript,
            messages: u64::try_from(rows.len()).unwrap_or(u64::MAX),
        },
        provider_errors: Vec::new(),
        dropped_lines: dropped,
        too_large: false,
    }
}

/// One agy headless `result.usage` report (documented fields, unmeasured —
/// design §16.2 agy): tokens are cumulative over the conversation, and a
/// subscription host has no USD, so `usd` is always `null`.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct AgyUsage {
    pub input_tokens: Option<u64>,
    pub output_tokens: Option<u64>,
    pub thinking_tokens: Option<u64>,
    pub cache_read_tokens: Option<u64>,
    pub total_tokens: Option<u64>,
    pub usd: Option<f64>,
}

const AGY_FIELDS: [&str; 5] = [
    "input_tokens",
    "output_tokens",
    "thinking_tokens",
    "cache_read_tokens",
    "total_tokens",
];

fn agy_usage(map: &Map<String, Value>) -> Option<AgyUsage> {
    let usage = map.get("usage")?.as_object()?;
    let field = |key: &str| usage.get(key).and_then(Value::as_u64);
    Some(AgyUsage {
        input_tokens: field(AGY_FIELDS[0]),
        output_tokens: field(AGY_FIELDS[1]),
        thinking_tokens: field(AGY_FIELDS[2]),
        cache_read_tokens: field(AGY_FIELDS[3]),
        total_tokens: field(AGY_FIELDS[4]),
        usd: None,
    })
}

/// The last cumulative report of each conversation in an agy `-p
/// --output-format stream-json` stream; a result without a
/// `conversation_id` or a `usage` object counts for nothing.
pub fn agy_headless_usage(stream: &[u8]) -> BTreeMap<String, AgyUsage> {
    let mut last = BTreeMap::new();
    for line in stream.split(|b| *b == b'\n') {
        let Some(map) = input::parse_object(line) else {
            continue;
        };
        if map.get("type").and_then(Value::as_str) != Some("result") {
            continue;
        }
        let Some(id) = map
            .get("conversation_id")
            .and_then(Value::as_str)
            .filter(|id| !id.is_empty())
        else {
            continue;
        };
        if let Some(usage) = agy_usage(&map) {
            last.insert(id.to_owned(), usage);
        }
    }
    last
}

/// The usage of one call: `now` minus the previous cumulative report of the
/// same conversation. A field missing on either side, or a counter that went
/// down, is `null` — never a guess and never 0.
pub fn agy_usage_delta(previous: Option<&AgyUsage>, now: &AgyUsage) -> AgyUsage {
    let diff = |now: Option<u64>, before: fn(&AgyUsage) -> Option<u64>| match previous {
        None => now,
        Some(prev) => now.zip(before(prev)).and_then(|(n, p)| n.checked_sub(p)),
    };
    AgyUsage {
        input_tokens: diff(now.input_tokens, |u| u.input_tokens),
        output_tokens: diff(now.output_tokens, |u| u.output_tokens),
        thinking_tokens: diff(now.thinking_tokens, |u| u.thinking_tokens),
        cache_read_tokens: diff(now.cache_read_tokens, |u| u.cache_read_tokens),
        total_tokens: diff(now.total_tokens, |u| u.total_tokens),
        usd: None,
    }
}

/// Read a host transcript (bytes the caller loaded) for one window.
/// Claude and Codex transcripts are read; OMP and Pi usage is unobserved
/// (no captured transcript — its shape is not guessed), generic has none.
pub fn collect_usage(
    host: Host,
    transcript: &[u8],
    window: Window,
    pricing: &Pricing,
) -> TranscriptView {
    if !matches!(host, Host::Claude | Host::Codex) {
        return TranscriptView::unobserved();
    }
    if u64::try_from(transcript.len()).unwrap_or(u64::MAX) > input::MAX_TRANSCRIPT_BYTES {
        return TranscriptView::oversized();
    }
    if host == Host::Codex {
        return codex_usage(transcript, window, pricing);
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
    fn codex_records_are_deduplicated_by_response_and_cached_tokens_split_out() {
        let rec = |ts: &str, id: &str, input: u64, cached: u64, out: u64| {
            format!(
                "{}\n",
                json!({"timestamp": ts, "type": "token_usage_record", "payload": {"response_id": id,
                       "usage": {"input_tokens": input, "cached_input_tokens": cached,
                                 "cache_write_input_tokens": 0, "output_tokens": out}}})
            )
        };
        let ctx = |ts: &str, model: &str| {
            format!(
                "{}\n",
                json!({"timestamp": ts, "type": "turn_context", "payload": {"model": model}})
            )
        };
        let t = ctx("2026-10-27T10:01:00Z", "gpt-x")
            + &rec("2026-10-27T10:02:00Z", "r1", 10, 2, 5)
            + &rec("2026-10-27T10:03:00Z", "r1", 12, 2, 6)
            + &rec("2026-10-27T10:04:00Z", "r2", 10, 4, 1)
            + &rec("2026-10-27T11:30:00Z", "r3", 999, 0, 999)
            + "torn\n";
        let view = collect_usage(Host::Codex, t.as_bytes(), window(), &priced());
        assert_eq!(view.usage.status, CostStatus::ObservedFromTranscript);
        assert_eq!(view.usage.input_tokens, Some(10 + 6));
        assert_eq!(view.usage.cache_read_input_tokens, Some(6));
        assert_eq!(view.usage.output_tokens, Some(7));
        assert_eq!(view.usage.model_observed.as_deref(), Some("gpt-x"));
        assert_eq!(view.usage.usd, None, "unpriced model");
        assert_eq!(view.dropped_lines, 1);
        let empty = collect_usage(Host::Codex, b"", window(), &priced());
        assert_eq!(empty.usage.status, CostStatus::Unobserved);
        for host in [Host::Omp, Host::Pi, Host::Agy, Host::Generic] {
            assert_eq!(
                collect_usage(host, t.as_bytes(), window(), &priced()).usage,
                HostUsage::unobserved()
            );
        }
    }

    #[test]
    fn agy_headless_usage_is_cumulative_per_conversation_and_never_priced() {
        let result = |id: Value, usage: Value| {
            json!({"type": "result", "conversation_id": id, "usage": usage}).to_string() + "\n"
        };
        let stream = result(
            json!("c1"),
            json!({"input_tokens": 10, "output_tokens": 4,
                                                  "thinking_tokens": 1, "cache_read_tokens": 0, "total_tokens": 15}),
        ) + &result(
            json!("c1"),
            json!({"input_tokens": 25, "output_tokens": 9,
                                           "thinking_tokens": 3, "cache_read_tokens": 5, "total_tokens": 42}),
        ) + &result(json!("c2"), json!({"input_tokens": 7}))
            + &result(json!(null), json!({"input_tokens": 99}))
            + "{\"type\":\"assistant\",\"usage\":{\"input_tokens\":1}}\ntorn";
        let reports = agy_headless_usage(stream.as_bytes());
        assert_eq!(reports.len(), 2);
        let c1 = &reports["c1"];
        assert_eq!(
            (c1.input_tokens, c1.total_tokens, c1.usd),
            (Some(25), Some(42), None)
        );
        assert_eq!(reports["c2"].output_tokens, None);
        let first = AgyUsage {
            input_tokens: Some(10),
            output_tokens: Some(4),
            thinking_tokens: Some(1),
            cache_read_tokens: Some(0),
            total_tokens: Some(15),
            usd: None,
        };
        let delta = agy_usage_delta(Some(&first), c1);
        assert_eq!(
            (
                delta.input_tokens,
                delta.output_tokens,
                delta.cache_read_tokens,
                delta.total_tokens
            ),
            (Some(15), Some(5), Some(5), Some(27))
        );
        assert_eq!(agy_usage_delta(None, c1).input_tokens, Some(25));
        let down = agy_usage_delta(Some(c1), &first);
        assert_eq!((down.input_tokens, down.total_tokens), (None, None));
        let partial = agy_usage_delta(Some(&first), &reports["c2"]);
        assert_eq!((partial.input_tokens, partial.output_tokens), (None, None));
    }

    #[test]
    fn overflowing_sums_are_null_not_wrapped() {
        let big = entry("a", "m", json!({"input_tokens": u64::MAX}))
            + &entry("b", "m", json!({"input_tokens": 1}));
        let view = collect_usage(Host::Claude, big.as_bytes(), window(), &Pricing::default());
        assert_eq!(view.usage.input_tokens, None);
    }
}
