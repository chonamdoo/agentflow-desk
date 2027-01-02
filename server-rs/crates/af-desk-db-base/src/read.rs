use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;

use crate::settings::read_usage_settings_json;
use af_desk_db_core::models::{TokenCountsSummary, UsageBucket, UsageSeriesRecord};
use af_desk_db_core::{DbError, normalize_provider_id, parse_json_opt, validation};
use af_protocol::providers::{
    PRICE_CATALOGS, ProviderId, provider_display_name, usage_token_overlap,
};
use chrono::{DateTime, Duration, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rusqlite::{Connection, params, params_from_iter, types::Value as SqlValue};
use serde_json::{Value, json};

pub const DEFAULT_USAGE_PRICES_AS_OF: &str = "2026-11-26";

pub fn build_search_snippet(text: &str, query: &str, max_chars: usize) -> String {
    validation::build_utf8_safe_snippet(text, query, max_chars)
}

pub const MAX_ITEM_SEARCH_CHARS: usize = 16_000;

pub fn push_clean_search_part(
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
    raw: Option<&str>,
) {
    let Some(text) = raw else {
        return;
    };
    let cleaned = text
        .replace(['\0', '\u{0002}', '\u{0003}'], "")
        .trim()
        .to_string();
    if !cleaned.is_empty() && seen.insert(cleaned.clone()) {
        out.push(cleaned);
    }
}

pub fn push_file_evidence_parts(
    seen: &mut HashSet<String>,
    out: &mut Vec<String>,
    evidence: Option<&Value>,
) {
    let Some(val) = evidence else {
        return;
    };
    if let Some(arr) = val.as_array() {
        for entry in arr {
            if let Some(s) = entry.as_str() {
                push_clean_search_part(seen, out, Some(s));
            } else {
                push_clean_search_part(seen, out, entry.get("path").and_then(Value::as_str));
            }
        }
    } else if let Some(files) = val.get("files").and_then(Value::as_array) {
        for entry in files {
            if let Some(s) = entry.as_str() {
                push_clean_search_part(seen, out, Some(s));
            } else {
                push_clean_search_part(seen, out, entry.get("path").and_then(Value::as_str));
            }
        }
    }
}

pub fn extract_item_search_text(kind: &str, item: &Value) -> String {
    let eff_kind = item
        .get("kind")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(kind);
    let mut seen = HashSet::new();
    let mut parts = Vec::new();

    match eff_kind {
        "user_message" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("input")
                    .and_then(|v| v.get("text"))
                    .and_then(Value::as_str)
                    .or_else(|| item.get("text").and_then(Value::as_str)),
            );
            if let Some(attachments) = item
                .get("input")
                .and_then(|v| v.get("attachments"))
                .or_else(|| item.get("attachments"))
                .and_then(Value::as_array)
            {
                for att in attachments {
                    for key in ["name", "filename", "path", "url"] {
                        push_clean_search_part(
                            &mut seen,
                            &mut parts,
                            att.get(key).and_then(Value::as_str),
                        );
                    }
                }
            }
        }
        "assistant_message" | "plan" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("text").and_then(Value::as_str),
            );
            if parts.is_empty() {
                push_file_evidence_parts(&mut seen, &mut parts, item.get("fileEvidence"));
            }
        }
        "tool_call" => {
            for key in [
                "title", "command", "path", "query", "url", "toolName", "action",
            ] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
            if let (Some(server), Some(tool)) = (
                item.get("server").and_then(Value::as_str),
                item.get("tool").and_then(Value::as_str),
            ) {
                let combined = format!("{server} {tool}");
                push_clean_search_part(&mut seen, &mut parts, Some(combined.as_str()));
            }
            if let Some(changes) = item.get("changes").and_then(Value::as_array) {
                for ch in changes {
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        ch.get("previousPath").and_then(Value::as_str),
                    );
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        ch.get("path").and_then(Value::as_str),
                    );
                }
            }
            if let Some(raw_input) = item.get("rawInput") {
                for key in ["query", "command", "path", "url"] {
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        raw_input.get(key).and_then(Value::as_str),
                    );
                }
            }
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("output")
                    .and_then(|v| v.get("text").and_then(Value::as_str).or_else(|| v.as_str())),
            );
        }
        "subagent" => {
            for key in ["agentType", "description", "prompt", "summary"] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
        }
        "user_question" => {
            if let Some(questions) = item.get("questions").and_then(Value::as_array) {
                for q_obj in questions {
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        q_obj.get("header").and_then(Value::as_str),
                    );
                    push_clean_search_part(
                        &mut seen,
                        &mut parts,
                        q_obj.get("question").and_then(Value::as_str),
                    );
                }
            }
            if let Some(answers) = item.get("answers").and_then(Value::as_object) {
                for val in answers.values() {
                    if let Some(s) = val.as_str() {
                        push_clean_search_part(&mut seen, &mut parts, Some(s));
                    } else if let Some(arr) = val.as_array() {
                        for entry in arr {
                            push_clean_search_part(&mut seen, &mut parts, entry.as_str());
                        }
                    }
                }
            }
        }
        "approval_request" => {
            for key in ["title", "reason", "command"] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
            if let Some(paths) = item.get("paths").and_then(Value::as_array) {
                for p in paths {
                    push_clean_search_part(&mut seen, &mut parts, p.as_str());
                }
            }
        }
        "notice" => {
            if item.get("code").and_then(Value::as_str) == Some("context_handoff")
                && let Some(data) = item.get("data")
                && let (Some(sources), Some(target)) = (
                    data.get("sources").and_then(Value::as_array),
                    data.get("target"),
                )
            {
                let badge = |hop: &Value| {
                    let mut parts = Vec::new();
                    if let Some(p) = hop
                        .get("provider")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        parts.push(p);
                    }
                    if let Some(m) = hop
                        .get("model")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        parts.push(m);
                    }
                    format!("[{}]", parts.join(" · "))
                };
                let joined = sources.iter().map(badge).collect::<Vec<_>>().join(", ");
                let sanitized = format!("⇄ 컨텍스트 인계 {joined} → {}", badge(target));
                push_clean_search_part(&mut seen, &mut parts, Some(sanitized.as_str()));
            } else {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get("message")
                        .and_then(Value::as_str)
                        .or_else(|| item.get("text").and_then(Value::as_str)),
                );
            }
        }
        "hook_run" => {
            if let Some(ev) = item
                .get("event")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let formatted = format!("{ev} hook");
                push_clean_search_part(&mut seen, &mut parts, Some(formatted.as_str()));
            }
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("label").and_then(Value::as_str),
            );
        }
        "error" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("error")
                    .and_then(|v| v.get("message"))
                    .and_then(Value::as_str)
                    .or_else(|| item.get("message").and_then(Value::as_str)),
            );
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("error")
                    .and_then(|v| v.get("code"))
                    .and_then(Value::as_str),
            );
        }
        "reasoning" => {
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("text").and_then(Value::as_str),
            );
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("summary").and_then(Value::as_str),
            );
        }
        "todo_list" | "followups" => {}
        _ => {
            for key in [
                "text",
                "message",
                "title",
                "summary",
                "description",
                "prompt",
            ] {
                push_clean_search_part(
                    &mut seen,
                    &mut parts,
                    item.get(key).and_then(Value::as_str),
                );
            }
            push_clean_search_part(
                &mut seen,
                &mut parts,
                item.get("output")
                    .and_then(|v| v.get("text").and_then(Value::as_str).or_else(|| v.as_str())),
            );
        }
    }

    let joined = parts.join("\n");
    validation::truncate_utf8_chars(&joined, MAX_ITEM_SEARCH_CHARS).to_string()
}

pub fn extract_item_search_text_from_raw(kind: &str, raw_data: &str) -> String {
    match serde_json::from_str::<Value>(raw_data) {
        Ok(val) => extract_item_search_text(kind, &val),
        Err(_) => {
            let cleaned = raw_data
                .replace(['\0', '\u{0002}', '\u{0003}'], "")
                .trim()
                .to_string();
            validation::truncate_utf8_chars(&cleaned, MAX_ITEM_SEARCH_CHARS).to_string()
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct UsageReportFilters<'a> {
    pub project_id: Option<&'a str>,
    pub allowed_project_ids: Option<&'a [String]>,
    pub provider: Option<&'a str>,
    pub account_id: Option<&'a str>,
    pub model: Option<&'a str>,
    pub role: Option<&'a str>,
    pub source: Option<&'a str>,
}

pub struct LedgerReportRow {
    pub session_id: String,
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub project_id: Option<String>,
    pub role: String,
    pub source: String,
    pub automation_id: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: Option<f64>,
    pub ts: String,
    pub cache_write_5m_tokens: i64,
    pub cache_write_1h_tokens: i64,
    pub initiator_kind: String,
    pub tokens_observed: bool,
}

#[derive(Debug, Clone, Default)]
pub struct CostBucketAcc {
    pub known_cost_usd: f64,
    pub turns: i64,
    pub unpriced_turns: i64,
    pub has_estimated: bool,
}

impl CostBucketAcc {
    pub fn record(&mut self, turn_cost: Option<f64>, cost_source: &'static str) {
        self.turns += 1;
        match turn_cost {
            Some(cost) => {
                self.known_cost_usd += cost;
                if cost_source == "estimated" {
                    self.has_estimated = true;
                }
            }
            None => self.unpriced_turns += 1,
        }
    }

    pub fn classify(&self) -> (Option<f64>, String) {
        classify_cost_state(
            self.turns,
            self.unpriced_turns,
            self.has_estimated,
            self.known_cost_usd,
        )
    }
}

pub fn classify_cost_state(
    turns: i64,
    unpriced_turns: i64,
    has_estimated: bool,
    known_cost_usd: f64,
) -> (Option<f64>, String) {
    if turns <= 0 {
        return (None, "no_data".to_string());
    }
    if unpriced_turns >= turns {
        return (None, "unknown".to_string());
    }
    if unpriced_turns > 0 {
        return (None, "partial".to_string());
    }
    let resolved = Some(round_usd(known_cost_usd));
    let status = if has_estimated {
        "estimated"
    } else {
        "reported"
    };
    (resolved, status.to_string())
}

pub struct SeriesAccumulator {
    label: String,
    provider: Option<String>,
    account_id: Option<String>,
    account_source: Option<String>,
    cost_usd: f64,
    estimated_cost_usd: f64,
    has_estimated: bool,
    unpriced_turns: i64,
    tokens: i64,
    unknown_token_turns: i64,
    turns: i64,
    sessions: HashSet<String>,
    daily_cost_usd: Vec<f64>,
    daily_turns: Vec<i64>,
    daily_unpriced_turns: Vec<i64>,
    daily_tokens: Vec<i64>,
}

pub struct SeriesSampleInput<'a> {
    pub cost_usd: f64,
    pub estimated_cost_usd: f64,
    pub unpriced: bool,
    pub cost_source: &'static str,
    pub tokens: i64,
    pub tokens_observed: bool,
    pub session_id: &'a str,
    pub day_idx: Option<usize>,
    pub day_len: usize,
}

pub struct SessionRowAccumulator {
    pub project_id: Option<String>,
    pub provider: String,
    pub account_id: String,
    pub model: String,
    pub role: String,
    pub source: String,
    pub cost_usd: f64,
    pub has_estimated: bool,
    pub has_reported: bool,
    pub unpriced_turns: i64,
    pub tokens: i64,
    pub unknown_token_turns: i64,
    pub turns: i64,
    pub last_at: DateTime<Utc>,
}

pub struct SessionReportMetadata {
    pub title: Option<String>,
    pub pr: Option<Value>,
}

pub fn empty_totals() -> TokenCountsSummary {
    TokenCountsSummary {
        input_tokens: 0,
        output_tokens: 0,
        cache_read_tokens: 0,
        cache_write_tokens: 0,
        reasoning_tokens: 0,
        display_output_tokens: 0,
        total_tokens: 0,
        unknown_token_turns: 0,
        cost_usd: 0.0,
        resolved_cost_usd: None,
        cost_status: "no_data".to_string(),
        usage_status: "no_data".to_string(),
        estimated_cost_usd: 0.0,
        unpriced_turns: 0,
        turns: 0,
        sessions: 0,
        cache_hit_rate: None,
    }
}

pub fn uncached_ledger_input(provider: &str, input: i64, cache_writes: i64) -> i64 {
    if usage_token_overlap(provider).input_includes_cache_writes {
        input.saturating_sub(cache_writes).max(0)
    } else {
        input
    }
}

pub fn ledger_context_input_tokens(
    provider: &str,
    input: i64,
    cache_read: i64,
    cache_write: i64,
) -> i64 {
    let input = input.max(0);
    let cache_read = cache_read.max(0);
    let cache_write = cache_write.max(0);
    uncached_ledger_input(provider, input, cache_write)
        .saturating_add(cache_read)
        .saturating_add(cache_write)
}

pub fn additive_reasoning_tokens(provider: &str, reasoning_tokens: i64) -> i64 {
    if usage_token_overlap(provider).reasoning_outside_output {
        reasoning_tokens.max(0)
    } else {
        0
    }
}

pub struct UsageSample<'a> {
    pub provider: &'a str,
    pub inp: i64,
    pub outp: i64,
    pub cr: i64,
    pub cw: i64,
    pub reas: i64,
    pub tokens_observed: bool,
    pub cost: Option<f64>,
    pub cost_source: &'static str,
}

pub fn sample_display_output_tokens(sample: &UsageSample<'_>) -> i64 {
    sample
        .outp
        .saturating_add(additive_reasoning_tokens(sample.provider, sample.reas))
}

pub fn sample_total_tokens(sample: &UsageSample<'_>) -> i64 {
    sample
        .inp
        .saturating_add(sample.cr)
        .saturating_add(sample.cw)
        .saturating_add(sample_display_output_tokens(sample))
}

pub fn add_usage(target: &mut TokenCountsSummary, sample: &UsageSample<'_>) {
    target.input_tokens += sample.inp;
    target.output_tokens += sample.outp;
    target.cache_read_tokens += sample.cr;
    target.cache_write_tokens += sample.cw;
    target.reasoning_tokens += sample.reas;
    target.display_output_tokens += sample_display_output_tokens(sample);
    target.total_tokens += sample_total_tokens(sample);
    target.unknown_token_turns += i64::from(!sample.tokens_observed);
    match sample.cost {
        Some(cost) => {
            target.cost_usd += cost;
            if sample.cost_source == "estimated" {
                target.estimated_cost_usd += cost;
                target.cost_status = "estimated".to_string();
            }
        }
        None => target.unpriced_turns += 1,
    }
    target.turns += 1;
}

pub fn add_bucket_usage(
    target: &mut (TokenCountsSummary, HashSet<String>),
    sample: &UsageSample<'_>,
    session_id: &str,
) {
    add_usage(&mut target.0, sample);
    target.1.insert(session_id.to_string());
}

pub fn round_usd(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        (value * 1e9).round() / 1e9
    }
}

pub fn finalize_summary(totals: &mut TokenCountsSummary, session_count: usize) {
    totals.cost_usd = round_usd(totals.cost_usd);
    totals.estimated_cost_usd = round_usd(totals.estimated_cost_usd);
    let has_estimated = totals.cost_status == "estimated" || totals.estimated_cost_usd > 0.0;
    let (resolved_cost_usd, cost_status) = classify_cost_state(
        totals.turns,
        totals.unpriced_turns,
        has_estimated,
        totals.cost_usd,
    );
    totals.resolved_cost_usd = resolved_cost_usd;
    totals.cost_status = cost_status;
    totals.usage_status = if totals.turns > 0 {
        "observed".to_string()
    } else {
        "no_data".to_string()
    };
    totals.sessions = session_count as i64;
    let denom = totals
        .cache_read_tokens
        .saturating_add(totals.cache_write_tokens)
        .saturating_add(totals.input_tokens);
    totals.cache_hit_rate = if denom > 0 {
        Some((totals.cache_read_tokens as f64 / denom as f64).clamp(0.0, 1.0))
    } else {
        None
    };
}

pub fn map_session_buckets(
    map: BTreeMap<String, (TokenCountsSummary, HashSet<String>)>,
    labels: Option<&HashMap<String, String>>,
) -> Vec<UsageBucket> {
    map.into_iter()
        .map(|(k, (mut totals, sessions))| {
            finalize_summary(&mut totals, sessions.len());
            let label = labels
                .and_then(|m| m.get(&k).cloned())
                .unwrap_or_else(|| k.clone());
            UsageBucket {
                key: k,
                label,
                totals,
            }
        })
        .collect()
}

pub fn normalize_usage_provider_id(raw: &str) -> String {
    let lower = raw.trim().to_ascii_lowercase();
    let normalized = normalize_provider_id(&lower);
    let mut cleaned = String::new();
    for ch in normalized.chars() {
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' {
            cleaned.push(ch);
            if cleaned.len() >= 40 {
                break;
            }
        }
    }
    if cleaned
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_lowercase)
    {
        cleaned
    } else {
        "unknown".to_string()
    }
}

pub fn normalize_usage_account_id(norm_provider: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("default") {
        return format!("default:{norm_provider}");
    }
    if trimmed.eq_ignore_ascii_case("host") {
        return format!("host:{norm_provider}");
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some(suffix) = lower.strip_prefix("default:") {
        let norm_suffix = normalize_usage_provider_id(suffix);
        if norm_suffix == norm_provider {
            return format!("default:{norm_provider}");
        }
        return format!("default:{norm_suffix}");
    }
    if let Some(suffix) = lower.strip_prefix("host:") {
        let norm_suffix = normalize_usage_provider_id(suffix);
        if norm_suffix == norm_provider {
            return format!("host:{norm_provider}");
        }
        return format!("host:{norm_suffix}");
    }
    trimmed.to_string()
}

pub fn resolve_usage_account_id(
    norm_provider: &str,
    raw: &str,
    registered_exact_match: bool,
) -> String {
    let trimmed = raw.trim();
    if registered_exact_match && !trimmed.is_empty() {
        return trimmed.to_string();
    }
    if af_protocol::providers::ProviderId::resolve(norm_provider).is_some_and(|provider| {
        provider
            .registration()
            .legacy_account_aliases
            .iter()
            .any(|alias| alias.eq_ignore_ascii_case(trimmed))
    }) {
        return format!("default:{norm_provider}");
    }
    normalize_usage_account_id(norm_provider, raw)
}

pub fn usage_account_source(
    norm_provider: &str,
    account_id: &str,
    registered_match: bool,
) -> &'static str {
    if registered_match {
        af_protocol::providers::AccountSource::Registered.as_str()
    } else if account_id == format!("default:{norm_provider}")
        || account_id == format!("host:{norm_provider}")
        || af_protocol::providers::is_host_login_account_id(account_id)
    {
        af_protocol::providers::AccountSource::HostLogin.as_str()
    } else {
        af_protocol::providers::AccountSource::Registered.as_str()
    }
}

pub fn normalize_usage_role(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "orchestrator" => "orchestrator",
        "pm" => "pm",
        _ => "agent",
    }
}

pub fn normalize_usage_source(raw: &str, automation_id: Option<&str>) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "orchestrator" => "orchestrator",
        "pm" => "pm",
        "automation" => "automation",
        "factory" => "factory",
        "utility" => "utility",
        "user" => "user",
        _ if automation_id.map(str::trim).is_some_and(|s| !s.is_empty()) => "automation",
        _ => "user",
    }
}

pub fn usage_provider_label(provider: &str) -> &str {
    provider_display_name(provider)
}

pub fn usage_role_label(role: &str) -> &str {
    match role {
        "orchestrator" => "Orchestrator",
        "pm" => "Project manager",
        _ => "Agent",
    }
}

pub fn usage_source_label(source: &str) -> &str {
    match source {
        "automation" => "Automations",
        "factory" => "Factory",
        "orchestrator" => "Orchestrator",
        "pm" => "Project manager",
        "utility" => "Utility",
        _ => "You",
    }
}

pub fn rate_limit_window_label(window_id: &str) -> String {
    match window_id.trim().to_ascii_lowercase().as_str() {
        "5h" | "five_hour" | "5-hour" => "5-hour window".to_string(),
        "weekly" | "seven_day" | "7d" => "Weekly".to_string(),
        "weekly-opus" | "seven_day_opus" => "Weekly (Opus)".to_string(),
        "weekly-sonnet" | "seven_day_sonnet" => "Weekly (Sonnet)".to_string(),
        "daily" | "1d" => "Daily".to_string(),
        "account" => "Account".to_string(),
        _ => {
            let trimmed = window_id.trim();
            if trimmed.is_empty() {
                "Window".to_string()
            } else {
                trimmed.to_string()
            }
        }
    }
}

pub fn resolve_usage_timezone(data_dir: Option<&Path>, tz_offset_minutes: i32) -> String {
    if let Some(tz) = data_dir
        .map(read_usage_settings_json)
        .and_then(|v| {
            v.get("timezone")
                .and_then(Value::as_str)
                .map(str::trim)
                .map(ToString::to_string)
        })
        .filter(|s| !s.is_empty())
    {
        return tz;
    }
    if tz_offset_minutes == 0 {
        return "UTC".to_string();
    }
    let sign = if tz_offset_minutes >= 0 { '+' } else { '-' };
    let abs_mins = tz_offset_minutes.unsigned_abs();
    format!("UTC{sign}{:02}:{:02}", abs_mins / 60, abs_mins % 60)
}

pub fn resolve_report_calendar_bounds(
    from: &str,
    to: &str,
    range: &UsageDateRange,
) -> (NaiveDate, NaiveDate) {
    let today = Utc::now().with_timezone(&range.offset).date_naive();
    let parse_date_only = |raw: &str| {
        let trimmed = raw.trim();
        (trimmed.len() == 10 && !trimmed.contains(['T', 't', ' ']))
            .then(|| NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok())
            .flatten()
    };
    let from_date = parse_date_only(from)
        .or_else(|| {
            range
                .start_utc
                .map(|dt| dt.with_timezone(&range.offset).date_naive())
        })
        .unwrap_or(today);
    let to_date = parse_date_only(to)
        .or_else(|| {
            range.end_utc.map(|(dt, exclusive)| {
                let d = dt.with_timezone(&range.offset).date_naive();
                if exclusive {
                    d.pred_opt().unwrap_or(d)
                } else {
                    d
                }
            })
        })
        .unwrap_or(from_date);
    if to_date < from_date {
        (from_date, from_date)
    } else {
        (from_date, to_date)
    }
}

pub fn enumerate_report_days(from_date: NaiveDate, to_date: NaiveDate) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = from_date;
    while cur <= to_date && out.len() < 3660 {
        out.push(cur.format("%Y-%m-%d").to_string());
        let Some(next) = cur.succ_opt() else {
            break;
        };
        cur = next;
    }
    out
}

pub fn record_series_sample(
    map: &mut HashMap<String, SeriesAccumulator>,
    key: &str,
    label: &str,
    sample: &SeriesSampleInput<'_>,
) {
    record_series_sample_with_meta(map, key, label, None, None, None, sample);
}

pub fn record_series_sample_with_meta(
    map: &mut HashMap<String, SeriesAccumulator>,
    key: &str,
    label: &str,
    provider: Option<&str>,
    account_id: Option<&str>,
    account_source: Option<&str>,
    sample: &SeriesSampleInput<'_>,
) {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| SeriesAccumulator {
            label: label.to_string(),
            provider: provider.map(ToString::to_string),
            account_id: account_id.map(ToString::to_string),
            account_source: account_source.map(ToString::to_string),
            cost_usd: 0.0,
            estimated_cost_usd: 0.0,
            has_estimated: false,
            unpriced_turns: 0,
            tokens: 0,
            unknown_token_turns: 0,
            turns: 0,
            sessions: HashSet::new(),
            daily_cost_usd: vec![0.0; sample.day_len],
            daily_turns: vec![0; sample.day_len],
            daily_unpriced_turns: vec![0; sample.day_len],
            daily_tokens: vec![0; sample.day_len],
        });
    entry.cost_usd += sample.cost_usd;
    entry.estimated_cost_usd += sample.estimated_cost_usd;
    if sample.unpriced {
        entry.unpriced_turns += 1;
    } else if sample.cost_source == "estimated" {
        entry.has_estimated = true;
    }
    entry.tokens += sample.tokens;
    entry.unknown_token_turns += i64::from(!sample.tokens_observed);
    entry.turns += 1;
    entry.sessions.insert(sample.session_id.to_string());
    if let Some(idx) = sample.day_idx
        && idx < entry.daily_cost_usd.len()
    {
        entry.daily_cost_usd[idx] += sample.cost_usd;
        entry.daily_turns[idx] += 1;
        if sample.unpriced {
            entry.daily_unpriced_turns[idx] += 1;
        }
        entry.daily_tokens[idx] += sample.tokens;
    }
}

pub fn finalize_series(map: HashMap<String, SeriesAccumulator>) -> Vec<UsageSeriesRecord> {
    let mut out: Vec<UsageSeriesRecord> = map
        .into_iter()
        .map(|(key, acc)| {
            let (resolved_cost_usd, cost_status) = classify_cost_state(
                acc.turns,
                acc.unpriced_turns,
                acc.has_estimated,
                acc.cost_usd,
            );
            let daily_resolved_cost_usd = acc
                .daily_cost_usd
                .iter()
                .enumerate()
                .map(|(idx, &cost)| {
                    let turns = acc.daily_turns.get(idx).copied().unwrap_or(0);
                    let unpriced = acc.daily_unpriced_turns.get(idx).copied().unwrap_or(0);
                    if turns == 0 || unpriced > 0 {
                        None
                    } else {
                        Some(round_usd(cost))
                    }
                })
                .collect();
            UsageSeriesRecord {
                key,
                label: acc.label,
                provider: acc.provider,
                account_id: acc.account_id,
                account_source: acc.account_source,
                cost_usd: round_usd(acc.cost_usd),
                resolved_cost_usd,
                cost_status,
                estimated_cost_usd: round_usd(acc.estimated_cost_usd),
                unpriced_turns: acc.unpriced_turns,
                tokens: acc.tokens.max(0),
                unknown_token_turns: acc.unknown_token_turns,
                turns: acc.turns.max(0),
                sessions: acc.sessions.len() as i64,
                daily_cost_usd: acc.daily_cost_usd.into_iter().map(round_usd).collect(),
                daily_resolved_cost_usd,
                daily_tokens: acc.daily_tokens.into_iter().map(|t| t.max(0)).collect(),
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.cost_usd
            .total_cmp(&a.cost_usd)
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

pub fn parse_usage_role_filter(raw: Option<&str>) -> Option<&'static str> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    match trimmed.to_ascii_lowercase().as_str() {
        "orchestrator" => Some("orchestrator"),
        "pm" => Some("pm"),
        "agent" => Some("agent"),
        _ => None,
    }
}

pub fn parse_usage_source_filter(raw: Option<&str>) -> Option<&'static str> {
    let trimmed = raw.map(str::trim).filter(|s| !s.is_empty())?;
    match trimmed.to_ascii_lowercase().as_str() {
        "user" => Some("user"),
        "orchestrator" => Some("orchestrator"),
        "pm" => Some("pm"),
        "automation" => Some("automation"),
        "factory" => Some("factory"),
        "utility" => Some("utility"),
        _ => None,
    }
}

pub fn row_matches_filters(
    row: &LedgerReportRow,
    norm_provider: &str,
    norm_role: &str,
    norm_source: &str,
    filters: &UsageReportFilters<'_>,
) -> bool {
    if let Some(p) = filters.provider.map(str::trim).filter(|s| !s.is_empty()) {
        let want = normalize_usage_provider_id(p);
        if norm_provider != want {
            return false;
        }
    }
    if let Some(account_id) = filters.account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let row_account = resolve_usage_account_id(norm_provider, &row.account_id, false);
        let want_account = resolve_usage_account_id(norm_provider, account_id, false);
        if row_account != want_account {
            return false;
        }
    }
    if let Some(m) = filters.model.map(str::trim).filter(|s| !s.is_empty())
        && row.model != m
    {
        return false;
    }
    if let Some(r) = parse_usage_role_filter(filters.role)
        && norm_role != r
    {
        return false;
    }
    if let Some(s) = parse_usage_source_filter(filters.source)
        && norm_source != s
    {
        return false;
    }
    true
}

pub fn load_ledger_report_rows(
    conn: &Connection,
    range: &UsageDateRange,
    filters: &UsageReportFilters<'_>,
) -> Result<Vec<LedgerReportRow>, DbError> {
    let (where_sql, args) =
        build_usage_where(range, filters.project_id, filters.allowed_project_ids);
    let sql = format!(
        "SELECT session_id, provider, COALESCE(account_id, ''), model, project_id, role, source, automation_id, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, cache_write_5m_tokens, cache_write_1h_tokens, initiator_kind, COALESCE(tokens_observed, 1)
         FROM usage_ledger{where_sql} ORDER BY ts ASC"
    );
    let mut stmt = conn.prepare(&sql)?;
    let rows = stmt.query_map(params_from_iter(args), |r| {
        Ok(LedgerReportRow {
            session_id: r.get(0)?,
            provider: r.get(1)?,
            account_id: r.get(2)?,
            model: r.get(3)?,
            project_id: r.get(4)?,
            role: r.get(5)?,
            source: r.get(6)?,
            automation_id: r.get(7)?,
            input_tokens: r.get(8)?,
            output_tokens: r.get(9)?,
            cache_read_tokens: r.get(10)?,
            cache_write_tokens: r.get(11)?,
            reasoning_tokens: r.get(12)?,
            reported_cost_usd: r.get(13)?,
            ts: r.get(14)?,
            cache_write_5m_tokens: r.get(15)?,
            cache_write_1h_tokens: r.get(16)?,
            initiator_kind: r.get(17)?,
            tokens_observed: r.get::<_, i64>(18)? != 0,
        })
    })?;
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}

pub fn compute_previous_totals(
    conn: &Connection,
    from_date: NaiveDate,
    to_date: NaiveDate,
    tz_offset_minutes: i32,
    filters: &UsageReportFilters<'_>,
    overrides: &[ModelPriceRate],
) -> Result<TokenCountsSummary, DbError> {
    let span_days = (to_date - from_date).num_days() + 1;
    if !(1..=3660).contains(&span_days) {
        return Ok(empty_totals());
    }
    let prev_to = from_date - Duration::days(1);
    let prev_from = from_date - Duration::days(span_days);
    let prev_from_str = prev_from.format("%Y-%m-%d").to_string();
    let prev_to_str = prev_to.format("%Y-%m-%d").to_string();
    let prev_range = resolve_usage_date_range(&prev_from_str, &prev_to_str, tz_offset_minutes)?;
    let rows = load_ledger_report_rows(conn, &prev_range, filters)?;
    let mut totals = empty_totals();
    let mut sessions = HashSet::new();
    for row in rows {
        let Some(dt_utc) = parse_ledger_ts_utc(&row.ts) else {
            continue;
        };
        if !prev_range.contains(dt_utc) {
            continue;
        }
        let norm_provider = normalize_usage_provider_id(&row.provider);
        let norm_role = normalize_usage_role(&row.role);
        let norm_source = normalize_usage_source(&row.source, row.automation_id.as_deref());
        if !row_matches_filters(&row, &norm_provider, norm_role, norm_source, filters) {
            continue;
        }
        let inp = uncached_ledger_input(&row.provider, row.input_tokens, row.cache_write_tokens);
        let (cost_val, cost_source) = resolve_turn_cost_details(
            &TurnCostInput {
                provider: &row.provider,
                model: &row.model,
                input_tokens: inp,
                output_tokens: row.output_tokens,
                cache_read_tokens: row.cache_read_tokens,
                cache_write_tokens: row.cache_write_tokens,
                cache_write_5m_tokens: row.cache_write_5m_tokens,
                cache_write_1h_tokens: row.cache_write_1h_tokens,
                reasoning_tokens: row.reasoning_tokens,
                reported_cost_usd: row.reported_cost_usd,
            },
            overrides,
        );
        add_usage(
            &mut totals,
            &UsageSample {
                provider: &row.provider,
                inp,
                outp: row.output_tokens,
                cr: row.cache_read_tokens,
                cw: row.cache_write_tokens,
                reas: row.reasoning_tokens,
                tokens_observed: row.tokens_observed,
                cost: cost_val,
                cost_source,
            },
        );
        sessions.insert(row.session_id);
    }
    finalize_summary(&mut totals, sessions.len());
    Ok(totals)
}

pub struct UsageAccount {
    pub id: String,
    pub provider: String,
    pub label: String,
    pub auth_mode: String,
    pub profile_isolation: String,
    pub active: bool,
}

pub struct AccountScopeInfo {
    pub provider: String,
    pub auth_generation: i64,
    pub archived: bool,
}

pub struct ProviderAccountMetadata {
    pub accounts: Vec<UsageAccount>,
    pub labels: HashMap<String, String>,
    pub billing: BTreeMap<String, String>,
    pub scopes: HashMap<String, AccountScopeInfo>,
}

pub fn load_provider_account_metadata(
    conn: &Connection,
) -> Result<ProviderAccountMetadata, DbError> {
    let mut accounts = Vec::new();
    let mut labels = HashMap::new();
    let mut billing: BTreeMap<String, String> = BTreeMap::new();
    let mut scopes = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, provider_kind, label, auth_mode, enabled, archived_at IS NULL, auth_generation, profile_isolation FROM provider_accounts ORDER BY priority, created_at, id")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, String>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, bool>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, String>(7)?,
        ))
    })?;
    for row in rows {
        let (
            id,
            provider_kind,
            label,
            auth_mode,
            enabled,
            current,
            auth_generation,
            profile_isolation,
        ) = row?;
        let norm_provider = normalize_usage_provider_id(&provider_kind);
        scopes.insert(
            id.clone(),
            AccountScopeInfo {
                provider: norm_provider.clone(),
                auth_generation: auth_generation.max(1),
                archived: !current,
            },
        );
        accounts.push(UsageAccount {
            id: id.clone(),
            provider: normalize_provider_id(&provider_kind.to_ascii_lowercase()).to_owned(),
            label: label.trim().to_string(),
            auth_mode: auth_mode.clone(),
            profile_isolation,
            active: enabled != 0 && current,
        });
        let trimmed_label = label.trim();
        if !trimmed_label.is_empty() {
            labels.insert(id, trimmed_label.to_string());
        }
        if enabled == 0 {
            continue;
        }
        let provider = norm_provider;
        let mode = match auth_mode.trim() {
            "subscription_cli" => "subscription",
            "api_key" => "api",
            _ => "unknown",
        };
        billing
            .entry(provider)
            .and_modify(|existing| {
                if existing != "subscription" && mode == "subscription" {
                    *existing = "subscription".to_string();
                } else if existing == "unknown" && mode == "api" {
                    *existing = "api".to_string();
                }
            })
            .or_insert_with(|| mode.to_string());
    }
    Ok(ProviderAccountMetadata {
        accounts,
        labels,
        billing,
        scopes,
    })
}

pub fn sanitize_github_pr_ref(raw: Option<String>) -> Option<Value> {
    let val = parse_json_opt(raw)?;
    let obj = val.as_object()?;
    let number = obj
        .get("number")
        .and_then(Value::as_i64)
        .filter(|&n| n > 0)?;
    let url = obj
        .get("url")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| s.starts_with("http://") || s.starts_with("https://"))?;
    let state = obj
        .get("state")
        .and_then(Value::as_str)
        .filter(|s| matches!(*s, "draft" | "open" | "closed" | "merged"))?;
    let mut out = serde_json::Map::new();
    out.insert("number".to_string(), json!(number));
    out.insert("url".to_string(), Value::String(url.to_string()));
    out.insert("state".to_string(), Value::String(state.to_string()));
    if let Some(title) = obj
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        out.insert("title".to_string(), Value::String(title.to_string()));
    }
    Some(Value::Object(out))
}

pub fn load_session_report_metadata(
    conn: &Connection,
) -> Result<HashMap<String, SessionReportMetadata>, DbError> {
    let mut out = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, title, purpose, pr FROM sessions")?;
    let rows = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, Option<String>>(1)?,
            r.get::<_, String>(2)?,
            r.get::<_, Option<String>>(3)?,
        ))
    })?;
    for row in rows {
        let (id, title, purpose, pr_raw) = row?;
        let display = title
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                let p = purpose.trim();
                (!p.is_empty()).then_some(p)
            })
            .map(ToString::to_string);
        out.insert(
            id,
            SessionReportMetadata {
                title: display,
                pr: sanitize_github_pr_ref(pr_raw),
            },
        );
    }
    Ok(out)
}

pub fn load_automation_names(conn: &Connection) -> Result<HashMap<String, String>, DbError> {
    let mut out = HashMap::new();
    let mut stmt = conn.prepare("SELECT id, name FROM automations")?;
    let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
    for row in rows {
        let (id, name) = row?;
        let trimmed = name.trim();
        if !trimmed.is_empty() {
            out.insert(id, trimmed.to_string());
        }
    }
    Ok(out)
}

pub struct UsageDateRange {
    pub start_utc: Option<DateTime<Utc>>,
    pub end_utc: Option<(DateTime<Utc>, bool)>,
    pub offset: FixedOffset,
}

impl UsageDateRange {
    pub fn has_bounds(&self) -> bool {
        self.start_utc.is_some() || self.end_utc.is_some()
    }

    pub fn contains(&self, dt_utc: DateTime<Utc>) -> bool {
        if let Some(start) = self.start_utc
            && dt_utc < start
        {
            return false;
        }
        if let Some((end, exclusive)) = self.end_utc {
            if exclusive {
                if dt_utc >= end {
                    return false;
                }
            } else if dt_utc > end {
                return false;
            }
        }
        true
    }
}

pub fn parse_tz_offset(tz_offset_minutes: i32) -> Result<FixedOffset, DbError> {
    if !(-840..=840).contains(&tz_offset_minutes) {
        return Err(DbError::InvalidInput {
            code: "invalid_tz_offset",
            message: "tzOffsetMinutes must be between -840 and 840".to_string(),
        });
    }
    FixedOffset::east_opt(tz_offset_minutes * 60).ok_or_else(|| DbError::InvalidInput {
        code: "invalid_tz_offset",
        message: "Invalid tzOffsetMinutes".to_string(),
    })
}

pub fn local_midnight_utc(date: NaiveDate, offset: FixedOffset) -> Result<DateTime<Utc>, DbError> {
    let ndt = date
        .and_hms_opt(0, 0, 0)
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_datetime",
            message: "Invalid calendar date".to_string(),
        })?;
    offset
        .from_local_datetime(&ndt)
        .earliest()
        .map(|dt| dt.with_timezone(&Utc))
        .ok_or_else(|| DbError::InvalidInput {
            code: "invalid_datetime",
            message: "Invalid local midnight".to_string(),
        })
}

pub fn parse_bound_datetime(
    raw: &str,
    offset: FixedOffset,
    is_end: bool,
) -> Result<(DateTime<Utc>, bool), DbError> {
    let trimmed = raw.trim();
    validation::validate_strict_datetime(trimmed)?;
    if trimmed.len() == 10 && !trimmed.contains(['T', 't', ' ']) {
        let date =
            NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").map_err(|_| DbError::InvalidInput {
                code: "invalid_datetime",
                message: format!("Invalid date '{trimmed}'"),
            })?;
        if is_end {
            let next_date = date.succ_opt().ok_or_else(|| DbError::InvalidInput {
                code: "invalid_datetime",
                message: format!("Date out of range '{trimmed}'"),
            })?;
            return Ok((local_midnight_utc(next_date, offset)?, true));
        }
        return Ok((local_midnight_utc(date, offset)?, false));
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Ok((dt.with_timezone(&Utc), false));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt)
            && let Some(local_dt) = offset.from_local_datetime(&ndt).earliest()
        {
            return Ok((local_dt.with_timezone(&Utc), false));
        }
    }
    Err(DbError::InvalidInput {
        code: "invalid_datetime",
        message: format!("Invalid datetime '{trimmed}'"),
    })
}

pub fn resolve_usage_date_range(
    from: &str,
    to: &str,
    tz_offset_minutes: i32,
) -> Result<UsageDateRange, DbError> {
    let offset = parse_tz_offset(tz_offset_minutes)?;
    let start_utc = if from.trim().is_empty() {
        None
    } else {
        Some(parse_bound_datetime(from, offset, false)?.0)
    };
    let end_utc = if to.trim().is_empty() {
        None
    } else {
        Some(parse_bound_datetime(to, offset, true)?)
    };
    Ok(UsageDateRange {
        start_utc,
        end_utc,
        offset,
    })
}

pub fn parse_ledger_ts_utc(raw: &str) -> Option<DateTime<Utc>> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return Some(dt.with_timezone(&Utc));
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(ndt) = NaiveDateTime::parse_from_str(trimmed, fmt) {
            return Some(Utc.from_utc_datetime(&ndt));
        }
    }
    if let Ok(date) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d") {
        return date
            .and_hms_opt(0, 0, 0)
            .map(|ndt| Utc.from_utc_datetime(&ndt));
    }
    None
}

pub const AUTOMATION_RUN_PROJECTS_SQL: &str = "\
    SELECT TRIM(owner.id) AS id FROM (
      SELECT automation_runs.project_id AS id
      UNION ALL
      SELECT CASE WHEN json_valid(target) THEN json_extract(target, '$.projectId') END
      FROM automations WHERE automations.id = automation_runs.automation_id
      UNION ALL
      SELECT sessions.project_id FROM sessions WHERE sessions.id = automation_runs.session_id
    ) owner WHERE TRIM(owner.id) != ''";

pub use af_desk_db_core::{
    allowed_projects_param, bot_in_allowed_projects, in_allowed_projects,
    inbox_in_allowed_projects, listed_in_param, row_or_session_in_allowed_projects,
    row_or_session_project, session_in_allowed_projects,
};

pub fn usage_owner_project(ledger: &str, allowed_param: usize) -> String {
    format!(
        "COALESCE(\
           NULLIF(NULLIF(TRIM({ledger}.project_id), ''), 'unassigned'), \
           (SELECT NULLIF(TRIM(owner.project_id), '') FROM sessions owner \
            WHERE owner.id = {ledger}.session_id), \
           (SELECT flag.value FROM p4_room_members member \
            JOIN desk_flags flag ON flag.key = 'bot_project_id:' || member.bot_id \
            WHERE {ledger}.session_id = 'room:' || member.room_id \
              AND flag.value NOT IN (SELECT value FROM json_each(?{allowed_param})) LIMIT 1), \
           (SELECT value FROM desk_flags WHERE key = 'bot_project_id:' || CASE \
              WHEN {ledger}.role LIKE 'bot:%' \
                THEN substr({ledger}.role, 5, instr(substr({ledger}.role, 5) || ':', ':') - 1) \
              WHEN {ledger}.session_id LIKE 'bot:%' \
                THEN substr({ledger}.session_id, 5, instr(substr({ledger}.session_id, 5) || ':', ':') - 1) \
              END))"
    )
}

pub fn automation_run_in_allowed_projects(param: usize) -> String {
    format!(
        "(EXISTS (SELECT 1 FROM ({AUTOMATION_RUN_PROJECTS_SQL}))
           OR '' IN (SELECT value FROM json_each(?{param})))
         AND NOT EXISTS (
           SELECT 1 FROM ({AUTOMATION_RUN_PROJECTS_SQL})
           WHERE id NOT IN (SELECT value FROM json_each(?{param}))
         )"
    )
}

pub fn push_allowed_projects_clause(
    clauses: &mut Vec<String>,
    args: &mut Vec<SqlValue>,
    project_expr: impl FnOnce(usize) -> String,
    allowed_project_ids: Option<&[String]>,
) {
    if let Some(allowed) = allowed_projects_param(allowed_project_ids) {
        args.push(SqlValue::Text(allowed));
        clauses.push(in_allowed_projects(&project_expr(args.len()), args.len()));
    }
}

pub fn build_usage_where(
    range: &UsageDateRange,
    project_id: Option<&str>,
    allowed_project_ids: Option<&[String]>,
) -> (String, Vec<SqlValue>) {
    let mut clauses = Vec::new();
    let mut args: Vec<SqlValue> = Vec::new();
    if let Some(start) = range.start_utc {
        let pre = (start - Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("ts >= ?{}", args.len()));
    }
    if let Some((end, _)) = range.end_utc {
        let pre = (end + Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("ts <= ?{}", args.len()));
    }
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        if pid == "unassigned" {
            clauses.push(
                "(project_id IS NULL OR TRIM(project_id) = '' OR project_id = 'unassigned')"
                    .to_string(),
            );
        } else {
            args.push(SqlValue::Text(pid.to_string()));
            clauses.push(format!("project_id = ?{}", args.len()));
        }
    }
    push_allowed_projects_clause(
        &mut clauses,
        &mut args,
        |param| usage_owner_project("usage_ledger", param),
        allowed_project_ids,
    );
    let where_sql = if clauses.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", clauses.join(" AND "))
    };
    (where_sql, args)
}

pub const AF_RUN_SQL_EXPR: &str = "COALESCE(\
    NULLIF(TRIM(COALESCE(s.af_run, '')), ''), \
    CASE WHEN json_valid(s.start_meta) THEN COALESCE(\
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.afRun') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.af_run') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.afRun') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.af_run') AS TEXT), '')), '')\
    ) END\
)";

pub const AF_TASK_SQL_EXPR: &str = "COALESCE(\
    NULLIF(TRIM(COALESCE(s.af_task, '')), ''), \
    CASE WHEN json_valid(s.start_meta) THEN COALESCE(\
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.afTask') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.af_task') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.afScope.task') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.afTask') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.af_task') AS TEXT), '')), ''), \
        NULLIF(TRIM(COALESCE(CAST(json_extract(s.start_meta, '$.meta.afScope.task') AS TEXT), '')), '')\
    ) END\
)";

pub fn usage_row_matches_filters(
    model: &str,
    norm_provider: &str,
    norm_role: &str,
    norm_source: &str,
    filters: &UsageReportFilters<'_>,
) -> bool {
    usage_row_matches_filters_with_account(
        model,
        norm_provider,
        "",
        norm_role,
        norm_source,
        filters,
    )
}

pub fn usage_row_matches_filters_with_account(
    model: &str,
    norm_provider: &str,
    account_id: &str,
    norm_role: &str,
    norm_source: &str,
    filters: &UsageReportFilters<'_>,
) -> bool {
    if let Some(p) = filters.provider.map(str::trim).filter(|s| !s.is_empty()) {
        let want = normalize_usage_provider_id(p);
        if norm_provider != want {
            return false;
        }
    }
    if let Some(want_account) = filters.account_id.map(str::trim).filter(|s| !s.is_empty()) {
        let row_account = resolve_usage_account_id(norm_provider, account_id, false);
        let want_norm = resolve_usage_account_id(norm_provider, want_account, false);
        if row_account != want_norm {
            return false;
        }
    }
    if let Some(m) = filters.model.map(str::trim).filter(|s| !s.is_empty())
        && model != m
    {
        return false;
    }
    if let Some(r) = parse_usage_role_filter(filters.role)
        && norm_role != r
    {
        return false;
    }
    if let Some(s) = parse_usage_source_filter(filters.source)
        && norm_source != s
    {
        return false;
    }
    true
}

pub fn build_af_run_usage_where(
    range: &UsageDateRange,
    project_id: Option<&str>,
    allowed_project_ids: Option<&[String]>,
) -> (String, Vec<SqlValue>) {
    let mut clauses = vec![format!("({AF_RUN_SQL_EXPR}) IS NOT NULL")];
    let mut args: Vec<SqlValue> = Vec::new();
    if let Some(start) = range.start_utc {
        let pre = (start - Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("u.ts >= ?{}", args.len()));
    }
    if let Some((end, _)) = range.end_utc {
        let pre = (end + Duration::days(1)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        args.push(SqlValue::Text(pre));
        clauses.push(format!("u.ts <= ?{}", args.len()));
    }
    if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
        if pid == "unassigned" {
            clauses.push(
                "((u.project_id IS NULL OR TRIM(u.project_id) = '' OR u.project_id = 'unassigned') AND (s.project_id IS NULL OR TRIM(s.project_id) = '' OR s.project_id = 'unassigned'))"
                    .to_string(),
            );
        } else {
            args.push(SqlValue::Text(pid.to_string()));
            clauses.push(format!(
                "COALESCE(NULLIF(TRIM(u.project_id), ''), NULLIF(TRIM(s.project_id), '')) = ?{}",
                args.len()
            ));
        }
    }
    push_allowed_projects_clause(
        &mut clauses,
        &mut args,
        |param| usage_owner_project("u", param),
        allowed_project_ids,
    );
    (format!("WHERE {}", clauses.join(" AND ")), args)
}

pub fn round_two_decimals(value: f64) -> f64 {
    if !value.is_finite() || value <= 0.0 {
        0.0
    } else {
        (value * 100.0).round() / 100.0
    }
}

pub fn csv_cell(raw: &str) -> String {
    if raw.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", raw.replace('"', "\"\""))
    } else {
        raw.to_string()
    }
}

pub struct ModelPriceRate {
    provider: String,
    model: String,
    input_per_m_tok: f64,
    output_per_m_tok: f64,
    cache_read_per_m_tok: f64,
    cache_write_per_m_tok: f64,
}

pub fn load_price_overrides(data_dir: Option<&Path>) -> Vec<ModelPriceRate> {
    let Some(dir) = data_dir else {
        return Vec::new();
    };
    let settings = read_usage_settings_json(dir);
    let Some(arr) = settings.get("prices").and_then(Value::as_array) else {
        return Vec::new();
    };
    arr.iter()
        .filter_map(|entry| {
            let provider = entry.get("provider").and_then(Value::as_str)?.trim();
            let model = entry.get("model").and_then(Value::as_str)?.trim();
            if provider.is_empty() || model.is_empty() {
                return None;
            }
            let provider = normalize_provider_id(&provider.to_ascii_lowercase()).to_owned();
            let input = entry
                .get("inputPerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)?;
            let output = entry
                .get("outputPerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)?;
            let cache_read = entry
                .get("cacheReadPerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(0.0);
            let cache_write = entry
                .get("cacheWritePerMTok")
                .and_then(Value::as_f64)
                .filter(|v| v.is_finite() && *v >= 0.0)
                .unwrap_or(
                    if usage_token_overlap(&provider).input_includes_cache_writes {
                        input
                    } else {
                        0.0
                    },
                );
            Some(ModelPriceRate {
                provider,
                model: model.to_string(),
                input_per_m_tok: input,
                output_per_m_tok: output,
                cache_read_per_m_tok: cache_read,
                cache_write_per_m_tok: cache_write,
            })
        })
        .collect()
}

pub fn normalize_price_model(model: &str) -> String {
    let trimmed = model.trim().to_ascii_lowercase();
    if let Some(open) = trimmed.rfind('[')
        && trimmed.ends_with(']')
    {
        return trimmed[..open].trim().to_string();
    }
    trimmed
}

pub fn match_price_in_list(
    provider: &str,
    normalized_model: &str,
    candidates: &[ModelPriceRate],
) -> Option<ModelPriceRate> {
    let mut best_prefix: Option<(usize, &ModelPriceRate)> = None;
    for entry in candidates {
        if entry.provider != provider {
            continue;
        }
        let key = normalize_price_model(&entry.model);
        if key == normalized_model {
            return Some(ModelPriceRate {
                provider: entry.provider.clone(),
                model: entry.model.clone(),
                input_per_m_tok: entry.input_per_m_tok,
                output_per_m_tok: entry.output_per_m_tok,
                cache_read_per_m_tok: entry.cache_read_per_m_tok,
                cache_write_per_m_tok: entry.cache_write_per_m_tok,
            });
        }
        if normalized_model.starts_with(&format!("{key}-"))
            && best_prefix
                .as_ref()
                .is_none_or(|(best_len, _)| key.len() > *best_len)
        {
            best_prefix = Some((key.len(), entry));
        }
    }
    best_prefix.map(|(_, entry)| ModelPriceRate {
        provider: entry.provider.clone(),
        model: entry.model.clone(),
        input_per_m_tok: entry.input_per_m_tok,
        output_per_m_tok: entry.output_per_m_tok,
        cache_read_per_m_tok: entry.cache_read_per_m_tok,
        cache_write_per_m_tok: entry.cache_write_per_m_tok,
    })
}

pub fn price_lookup_keys(provider: &str) -> Vec<&str> {
    let mut keys = vec![provider];
    if let Some(known) = ProviderId::resolve(provider) {
        for catalog in known.registration().price_catalogs {
            if !keys.contains(&catalog.key) {
                keys.push(catalog.key);
            }
        }
    }
    keys
}

pub fn bundled_price_models_for_provider(provider: &str) -> Vec<String> {
    let norm = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string();
    let keys = price_lookup_keys(&norm);
    let suffixes =
        ProviderId::resolve(&norm).map_or(&[][..], |known| known.registration().effort_suffixes);
    let mut out = Vec::new();
    for catalog in PRICE_CATALOGS {
        if !keys.contains(&catalog.key) {
            continue;
        }
        for price in catalog.models {
            let m = price.model.to_string();
            if !out.contains(&m) {
                out.push(m.clone());
            }
            for suffix in suffixes {
                let combined = format!("{m}-{suffix}");
                if !out.contains(&combined) {
                    out.push(combined);
                }
            }
        }
    }
    out
}

pub fn bundled_price_rates() -> Vec<ModelPriceRate> {
    PRICE_CATALOGS
        .iter()
        .flat_map(|catalog| {
            catalog.models.iter().map(|price| ModelPriceRate {
                provider: catalog.key.to_string(),
                model: price.model.to_string(),
                input_per_m_tok: price.input_per_m_tok,
                output_per_m_tok: price.output_per_m_tok,
                cache_read_per_m_tok: price.cache_read_per_m_tok,
                cache_write_per_m_tok: price.cache_write_per_m_tok,
            })
        })
        .collect()
}

pub fn find_price_rate(
    provider: &str,
    model: &str,
    overrides: &[ModelPriceRate],
) -> Option<ModelPriceRate> {
    let norm_provider = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string();
    let norm_model = normalize_price_model(model);
    let bundled = bundled_price_rates();
    let keys = price_lookup_keys(&norm_provider);

    for list in [overrides, bundled.as_slice()] {
        for key in &keys {
            if let Some(found) = match_price_in_list(key, &norm_model, list) {
                return Some(found);
            }
        }
    }

    if let Some((vendor, rest)) = model.split_once('/') {
        let vendor = vendor.trim();
        if let Some(catalog) = PRICE_CATALOGS
            .iter()
            .find(|catalog| catalog.vendor.eq_ignore_ascii_case(vendor))
            && catalog.key != norm_provider
        {
            return find_price_rate(catalog.key, rest, overrides);
        }
    }

    None
}

pub struct TurnCostInput<'a> {
    pub provider: &'a str,
    pub model: &'a str,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cache_write_5m_tokens: i64,
    pub cache_write_1h_tokens: i64,
    pub reasoning_tokens: i64,
    pub reported_cost_usd: Option<f64>,
}

pub fn resolve_turn_cost_details(
    input: &TurnCostInput<'_>,
    overrides: &[ModelPriceRate],
) -> (Option<f64>, &'static str) {
    let billable_output = input.output_tokens.max(0)
        + additive_reasoning_tokens(input.provider, input.reasoning_tokens);
    let cw_1h = input.cache_write_1h_tokens.max(0);
    let cw_total = input.cache_write_tokens.max(0);
    let cw_5m = if cw_1h > 0 {
        let explicit_5m = input.cache_write_5m_tokens.max(0);
        if cw_total >= cw_1h && explicit_5m.saturating_add(cw_1h) > cw_total {
            cw_total.saturating_sub(cw_1h)
        } else {
            cw_total.saturating_sub(cw_1h).max(explicit_5m)
        }
    } else {
        cw_total
    };
    let effective_cw_tokens = if cw_1h > 0 {
        (cw_5m + cw_1h).max(cw_total)
    } else {
        cw_total
    };
    let total_tokens = input.input_tokens.max(0)
        + billable_output
        + input.cache_read_tokens.max(0)
        + effective_cw_tokens;
    if let Some(reported) = input.reported_cost_usd
        && reported.is_finite()
        && reported >= 0.0
        && (reported > 0.0 || total_tokens == 0)
    {
        return (Some(reported), "reported");
    }
    let Some(price) = find_price_rate(input.provider, input.model, overrides) else {
        return (None, "unpriced");
    };
    let cache_write_cost = if cw_1h > 0 {
        cw_5m as f64 * price.cache_write_per_m_tok + cw_1h as f64 * (price.input_per_m_tok * 2.0)
    } else {
        cw_total as f64 * price.cache_write_per_m_tok
    };
    let usd = (input.input_tokens.max(0) as f64 * price.input_per_m_tok
        + billable_output as f64 * price.output_per_m_tok
        + input.cache_read_tokens.max(0) as f64 * price.cache_read_per_m_tok
        + cache_write_cost)
        / 1_000_000.0;
    (Some((usd * 1e9).round() / 1e9), "estimated")
}

pub struct SessionKeyCost {
    pub total_usd: f64,
    pub estimated_usd: f64,
    pub unpriced_turns: i64,
}

pub struct ProjectEffectiveCostBreakdown {
    pub total_usd: f64,
    pub by_session_keys: BTreeMap<(Option<String>, Option<String>), SessionKeyCost>,
}

pub fn sum_project_effective_cost_since_breakdown(
    conn: &Connection,
    data_dir: Option<&Path>,
    project_id: &str,
    since_iso: &str,
) -> Result<ProjectEffectiveCostBreakdown, DbError> {
    let overrides = load_price_overrides(data_dir);
    let mut stmt = conn.prepare(
        "SELECT u.provider, u.model, u.input_tokens, u.output_tokens, u.cache_read_tokens, u.cache_write_tokens, u.reasoning_tokens, u.reported_cost_usd, u.cache_write_5m_tokens, u.cache_write_1h_tokens, s.work_key, s.af_run
         FROM usage_ledger u
         LEFT JOIN sessions s ON s.id = u.session_id
         WHERE u.project_id = ?1 AND u.ts >= ?2",
    )?;
    let rows = stmt.query_map(params![project_id, since_iso], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
            r.get::<_, i64>(4)?,
            r.get::<_, i64>(5)?,
            r.get::<_, i64>(6)?,
            r.get::<_, Option<f64>>(7)?,
            r.get::<_, i64>(8)?,
            r.get::<_, i64>(9)?,
            r.get::<_, Option<String>>(10)?,
            r.get::<_, Option<String>>(11)?,
        ))
    })?;
    let mut total = 0.0f64;
    let mut by_session_keys: BTreeMap<(Option<String>, Option<String>), SessionKeyCost> =
        BTreeMap::new();
    for row in rows {
        let (provider, model, inp, outp, cr, cw, reas, reported, cw5m, cw1h, work_key, af_run) =
            row?;
        let inp = uncached_ledger_input(&provider, inp, cw);
        let (turn_cost, cost_kind) = resolve_turn_cost_details(
            &TurnCostInput {
                provider: &provider,
                model: &model,
                input_tokens: inp,
                output_tokens: outp,
                cache_read_tokens: cr,
                cache_write_tokens: cw,
                cache_write_5m_tokens: cw5m,
                cache_write_1h_tokens: cw1h,
                reasoning_tokens: reas,
                reported_cost_usd: reported,
            },
            &overrides,
        );
        let known_cost = turn_cost.unwrap_or_default();
        total += known_cost;
        let norm_wk = work_key
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let norm_run = af_run
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        if norm_wk.is_some() || norm_run.is_some() {
            let entry = by_session_keys
                .entry((norm_wk, norm_run))
                .or_insert(SessionKeyCost {
                    total_usd: 0.0,
                    estimated_usd: 0.0,
                    unpriced_turns: 0,
                });
            entry.total_usd += known_cost;
            match turn_cost {
                Some(cost) if cost_kind == "estimated" => entry.estimated_usd += cost,
                Some(_) => {}
                None => entry.unpriced_turns += 1,
            }
        }
    }
    Ok(ProjectEffectiveCostBreakdown {
        total_usd: (total * 1e9).round() / 1e9,
        by_session_keys,
    })
}

pub fn bundled_prices_json() -> Vec<Value> {
    PRICE_CATALOGS
        .iter()
        .flat_map(|catalog| {
            catalog.models.iter().map(|price| {
                json!({
                    "provider": catalog.key,
                    "model": price.model,
                    "label": price.label,
                    "inputPerMTok": price.input_per_m_tok,
                    "outputPerMTok": price.output_per_m_tok,
                    "cacheReadPerMTok": price.cache_read_per_m_tok,
                    "cacheWritePerMTok": price.cache_write_per_m_tok,
                    "asOf": DEFAULT_USAGE_PRICES_AS_OF
                })
            })
        })
        .collect()
}
