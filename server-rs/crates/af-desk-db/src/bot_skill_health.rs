use std::collections::{BTreeMap, BTreeSet, HashMap};

use af_skill_bundle::registry::reviewed_releases;
use chrono::{DateTime, Duration, NaiveDate, NaiveDateTime, TimeZone, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::migrate::{DbError, DeskDb};
use crate::settings::normalize_provider_id;

pub const BOT_SKILL_HEALTH_SCHEMA_VERSION: &str = "bot-skill-health/1";
pub const DEFAULT_HEALTH_WINDOW_DAYS: u32 = 7;
pub const MIN_HEALTH_WINDOW_DAYS: u32 = 1;
pub const MAX_HEALTH_WINDOW_DAYS: u32 = 90;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BotHealthStatus {
    Healthy,
    Degraded,
    Failing,
    Idle,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotHealthEntry {
    pub bot_id: String,
    pub slug: String,
    pub display_name: String,
    pub state: String,
    pub pinned_skill_count: usize,
    pub total_assistant_messages: u64,
    pub done_count: u64,
    pub failed_count: u64,
    pub open_count: u64,
    pub success_rate: Option<f64>,
    pub usage_turns: u64,
    pub input_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub cache_hit_ratio: Option<f64>,
    pub estimated_cost_usd: f64,
    pub health_status: BotHealthStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SkillHealthEntry {
    pub skill_id: String,
    pub pinned_bot_count: usize,
    pub bundled_present: bool,
    pub active_bots: Vec<String>,
    pub healthy_bots: usize,
    pub failing_bots: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillHealthTotals {
    pub window_days: u32,
    pub total_bots: usize,
    pub healthy_bots: usize,
    pub degraded_bots: usize,
    pub failing_bots: usize,
    pub idle_bots: usize,
    pub total_pinned_skills: usize,
    pub open_orphaned_messages: u64,
    pub overall_cache_hit_ratio: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotSkillHealthSummary {
    pub schema_version: String,
    pub generated_at: String,
    pub window_days: u32,
    pub bundled_skill_count: usize,
    pub summary: BotSkillHealthTotals,
    pub bots: Vec<BotHealthEntry>,
    pub skills: Vec<SkillHealthEntry>,
}

pub fn clamp_health_window_days(window_days: u32) -> u32 {
    window_days.clamp(MIN_HEALTH_WINDOW_DAYS, MAX_HEALTH_WINDOW_DAYS)
}

pub fn classify_bot_health(
    done_count: u64,
    failed_count: u64,
    open_count: u64,
    usage_turns: u64,
) -> BotHealthStatus {
    let terminal_count = done_count.saturating_add(failed_count);
    if terminal_count == 0 {
        if open_count > 0 {
            return BotHealthStatus::Degraded;
        }
        if usage_turns > 0 {
            return BotHealthStatus::Healthy;
        }
        return BotHealthStatus::Idle;
    }
    let rate = done_count as f64 / terminal_count as f64;
    if rate < 0.5 {
        BotHealthStatus::Failing
    } else if rate < 0.9 {
        BotHealthStatus::Degraded
    } else {
        BotHealthStatus::Healthy
    }
}

pub fn compute_cache_hit_ratio(
    uncached_input_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
) -> Option<f64> {
    let uncached = uncached_input_tokens.max(0) as u128;
    let read = cache_read_tokens.max(0) as u128;
    let write = cache_write_tokens.max(0) as u128;
    let denom = uncached.saturating_add(read).saturating_add(write);
    if denom == 0 {
        return None;
    }
    let ratio = (read as f64 / denom as f64).clamp(0.0, 1.0);
    Some(round_ratio(ratio))
}

pub fn load_bundled_skill_ids() -> BTreeSet<String> {
    match reviewed_releases() {
        Ok(releases) => releases
            .iter()
            .filter(|release| !release.release.revoked)
            .map(|release| release.id.clone())
            .collect(),
        Err(_) => BTreeSet::new(),
    }
}

fn round_ratio(value: f64) -> f64 {
    (value * 1_000_000.0).round() / 1_000_000.0
}

fn round_usd(value: f64) -> f64 {
    (value * 1e9).round() / 1e9
}

struct BotIdentityRow {
    bot_id: String,
    slug: String,
    display_name: String,
    state: String,
}

#[derive(Default)]
struct BotMessageCounts {
    done_count: u64,
    failed_count: u64,
    open_count: u64,
}

#[derive(Default)]
struct BotUsageTotals {
    usage_turns: u64,
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    estimated_cost_usd: f64,
}

#[derive(Clone)]
struct PriceEntry {
    provider: String,
    model: String,
    input_per_m_tok: f64,
    output_per_m_tok: f64,
    cache_read_per_m_tok: f64,
    cache_write_per_m_tok: f64,
}

struct PriceCatalog {
    overrides: Vec<PriceEntry>,
    bundled: Vec<PriceEntry>,
}

struct UsageLedgerRow {
    session_id: String,
    role: String,
    provider: String,
    model: String,
    input_tokens: i64,
    output_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    reasoning_tokens: i64,
    reported_cost_usd: Option<f64>,
    ts: String,
    cache_write_5m_tokens: i64,
    cache_write_1h_tokens: i64,
}

fn parse_price_entries(items: &[Value]) -> Vec<PriceEntry> {
    items
        .iter()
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
                .unwrap_or(if provider == "codex" { input } else { 0.0 });
            Some(PriceEntry {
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

fn normalize_price_model(model: &str) -> String {
    let trimmed = model.trim().to_ascii_lowercase();
    if let Some(open) = trimmed.rfind('[')
        && trimmed.ends_with(']')
    {
        return trimmed[..open].trim().to_string();
    }
    trimmed
}

fn match_price_in_list(
    provider: &str,
    normalized_model: &str,
    candidates: &[PriceEntry],
) -> Option<PriceEntry> {
    let mut best_prefix: Option<(usize, &PriceEntry)> = None;
    for entry in candidates {
        if entry.provider != provider {
            continue;
        }
        let key = normalize_price_model(&entry.model);
        if key == normalized_model {
            return Some(entry.clone());
        }
        if normalized_model.starts_with(&format!("{key}-"))
            && best_prefix
                .as_ref()
                .is_none_or(|(best_len, _)| key.len() > *best_len)
        {
            best_prefix = Some((key.len(), entry));
        }
    }
    best_prefix.map(|(_, entry)| entry.clone())
}

impl PriceCatalog {
    fn from_db(db: &DeskDb) -> Self {
        let usage_settings = db.usage_settings(db.data_dir());
        let overrides = usage_settings
            .settings
            .get("prices")
            .and_then(Value::as_array)
            .map(|items| parse_price_entries(items))
            .unwrap_or_default();
        let bundled = parse_price_entries(&usage_settings.bundled_prices);
        Self { overrides, bundled }
    }

    fn find_rate(&self, provider: &str, model: &str) -> Option<PriceEntry> {
        let norm_provider = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_owned();
        let norm_model = normalize_price_model(model);
        for list in [self.overrides.as_slice(), self.bundled.as_slice()] {
            if let Some(found) = match_price_in_list(&norm_provider, &norm_model, list) {
                return Some(found);
            }
            if norm_provider == "agy" {
                for alias_provider in ["gemini", "claude"] {
                    if let Some(found) = match_price_in_list(alias_provider, &norm_model, list) {
                        return Some(found);
                    }
                }
            }
        }
        if let Some((vendor, rest)) = model.split_once('/') {
            let mapped = match vendor.trim().to_ascii_lowercase().as_str() {
                "anthropic" => Some("claude"),
                "openai" => Some("codex"),
                "google" => Some("gemini"),
                _ => None,
            };
            if let Some(target_provider) = mapped
                && target_provider != norm_provider
            {
                return self.find_rate(target_provider, rest);
            }
        }
        if norm_model == "default" {
            let fallback = match norm_provider.as_str() {
                "claude" => Some(("claude", "sonnet")),
                "codex" => Some(("codex", "gpt-5.4")),
                "gemini" | "agy" => Some(("gemini", "gemini-2.5-pro")),
                _ => None,
            };
            if let Some((fallback_provider, fallback_model)) = fallback {
                return match_price_in_list(fallback_provider, fallback_model, &self.bundled);
            }
        }
        None
    }
}

fn uncached_ledger_input(provider: &str, input: i64, cache_writes: i64) -> i64 {
    if normalize_provider_id(&provider.trim().to_ascii_lowercase()) == "codex" {
        input.saturating_sub(cache_writes).max(0)
    } else {
        input.max(0)
    }
}

fn additive_reasoning_tokens(provider: &str, reasoning_tokens: i64) -> i64 {
    match normalize_provider_id(&provider.trim().to_ascii_lowercase()) {
        "agy" | "gemini" => reasoning_tokens.max(0),
        _ => 0,
    }
}

fn estimate_row_cost_usd(row: &UsageLedgerRow, uncached_in: i64, catalog: &PriceCatalog) -> f64 {
    let billable_output =
        row.output_tokens.max(0) + additive_reasoning_tokens(&row.provider, row.reasoning_tokens);
    let cw_1h = row.cache_write_1h_tokens.max(0);
    let cw_total = row.cache_write_tokens.max(0);
    let cw_5m = if cw_1h > 0 {
        cw_total
            .saturating_sub(cw_1h)
            .max(row.cache_write_5m_tokens.max(0))
    } else {
        cw_total
    };
    let effective_cw = if cw_1h > 0 {
        (cw_5m + cw_1h).max(cw_total)
    } else {
        cw_total
    };
    let total_tokens = uncached_in + billable_output + row.cache_read_tokens.max(0) + effective_cw;
    if let Some(reported) = row.reported_cost_usd
        && reported.is_finite()
        && reported >= 0.0
        && (reported > 0.0 || total_tokens == 0)
    {
        return reported;
    }
    let Some(price) = catalog.find_rate(&row.provider, &row.model) else {
        return 0.0;
    };
    let cache_write_cost = if cw_1h > 0 {
        cw_5m as f64 * price.cache_write_per_m_tok + cw_1h as f64 * (price.input_per_m_tok * 2.0)
    } else {
        cw_total as f64 * price.cache_write_per_m_tok
    };
    let usd = (uncached_in as f64 * price.input_per_m_tok
        + billable_output as f64 * price.output_per_m_tok
        + row.cache_read_tokens.max(0) as f64 * price.cache_read_per_m_tok
        + cache_write_cost)
        / 1_000_000.0;
    round_usd(usd)
}

fn parse_ledger_ts_utc(raw: &str) -> Option<DateTime<Utc>> {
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

fn match_prefixed_bot_id<'a>(raw: &'a str, known_bots: &BTreeSet<String>) -> Option<&'a str> {
    let rest = raw.strip_prefix("bot:")?;
    if known_bots.contains(rest) {
        return Some(rest);
    }
    let (candidate, _) = rest.split_once(':')?;
    known_bots.contains(candidate).then_some(candidate)
}

fn resolve_usage_bot_id<'a>(
    session_id: &'a str,
    role: &'a str,
    known_bots: &BTreeSet<String>,
) -> Option<&'a str> {
    match_prefixed_bot_id(session_id, known_bots)
        .or_else(|| match_prefixed_bot_id(role, known_bots))
}

impl DeskDb {
    pub fn bot_skill_health_summary(
        &self,
        window_days: u32,
    ) -> Result<BotSkillHealthSummary, DbError> {
        let bundled_skill_ids = load_bundled_skill_ids();
        self.bot_skill_health_summary_at(window_days, Utc::now(), &bundled_skill_ids)
    }

    pub fn bot_skill_health_summary_at(
        &self,
        window_days: u32,
        now_utc: DateTime<Utc>,
        bundled_skill_ids: &BTreeSet<String>,
    ) -> Result<BotSkillHealthSummary, DbError> {
        let window_days = clamp_health_window_days(window_days);
        let cutoff_utc = now_utc - Duration::days(i64::from(window_days));
        let cutoff_ms = cutoff_utc.timestamp_millis();
        let catalog = PriceCatalog::from_db(self);

        self.with_conn(|conn| {
            let mut bot_stmt = conn.prepare(
                "SELECT bot_id, slug, display_name, state
                 FROM bots
                 ORDER BY created_at ASC, bot_id ASC",
            )?;
            let bot_rows = bot_stmt
                .query_map([], |row| {
                    Ok(BotIdentityRow {
                        bot_id: row.get(0)?,
                        slug: row.get(1)?,
                        display_name: row.get(2)?,
                        state: row.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let known_bot_ids: BTreeSet<String> =
                bot_rows.iter().map(|b| b.bot_id.clone()).collect();

            let mut skill_stmt = conn.prepare(
                "SELECT bot_id, skill_id
                 FROM bot_skills
                 ORDER BY skill_id ASC, bot_id ASC",
            )?;
            let skill_rows = skill_stmt
                .query_map([], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })?
                .collect::<Result<Vec<_>, _>>()?;

            let mut pinned_count_by_bot: HashMap<String, usize> = HashMap::new();
            let mut bots_by_skill: BTreeMap<String, Vec<String>> = BTreeMap::new();
            for (bot_id, skill_id) in skill_rows {
                if !known_bot_ids.contains(&bot_id) {
                    continue;
                }
                *pinned_count_by_bot.entry(bot_id.clone()).or_insert(0) += 1;
                bots_by_skill.entry(skill_id).or_default().push(bot_id);
            }

            let mut msg_stmt = conn.prepare(
                "SELECT bot_id,
                        SUM(CASE WHEN phase = 'done' THEN 1 ELSE 0 END) AS done_cnt,
                        SUM(CASE WHEN phase = 'failed' THEN 1 ELSE 0 END) AS failed_cnt,
                        SUM(CASE WHEN phase IN ('pending', 'pass1', 'pass2') THEN 1 ELSE 0 END) AS open_cnt
                 FROM bot_chat_messages
                 WHERE role = 'assistant' AND created_at >= ?1
                 GROUP BY bot_id",
            )?;
            let mut msg_counts_by_bot: HashMap<String, BotMessageCounts> = HashMap::new();
            let msg_rows = msg_stmt.query_map(params![cutoff_ms], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?;
            for row in msg_rows {
                let (bot_id, done_cnt, failed_cnt, open_cnt) = row?;
                msg_counts_by_bot.insert(
                    bot_id,
                    BotMessageCounts {
                        done_count: done_cnt.max(0) as u64,
                        failed_count: failed_cnt.max(0) as u64,
                        open_count: open_cnt.max(0) as u64,
                    },
                );
            }

            let mut usage_stmt = conn.prepare(
                "SELECT session_id, role, provider, model,
                        input_tokens, output_tokens, cache_read_tokens, cache_write_tokens,
                        reasoning_tokens, reported_cost_usd, ts,
                        cache_write_5m_tokens, cache_write_1h_tokens
                 FROM usage_ledger
                 WHERE session_id LIKE 'bot:%' OR role LIKE 'bot:%'",
            )?;
            let mut usage_by_bot: HashMap<String, BotUsageTotals> = HashMap::new();
            let usage_rows = usage_stmt.query_map([], |row| {
                Ok(UsageLedgerRow {
                    session_id: row.get(0)?,
                    role: row.get(1)?,
                    provider: row.get(2)?,
                    model: row.get(3)?,
                    input_tokens: row.get(4)?,
                    output_tokens: row.get(5)?,
                    cache_read_tokens: row.get(6)?,
                    cache_write_tokens: row.get(7)?,
                    reasoning_tokens: row.get(8)?,
                    reported_cost_usd: row.get(9)?,
                    ts: row.get(10)?,
                    cache_write_5m_tokens: row.get(11)?,
                    cache_write_1h_tokens: row.get(12)?,
                })
            })?;
            for row in usage_rows {
                let row = row?;
                let Some(ts_utc) = parse_ledger_ts_utc(&row.ts) else {
                    continue;
                };
                if ts_utc < cutoff_utc {
                    continue;
                }
                let Some(bot_id) =
                    resolve_usage_bot_id(&row.session_id, &row.role, &known_bot_ids)
                else {
                    continue;
                };
                let uncached_in =
                    uncached_ledger_input(&row.provider, row.input_tokens, row.cache_write_tokens);
                let cache_read = row.cache_read_tokens.max(0);
                let cache_write = row.cache_write_tokens.max(0);
                let cost_usd = estimate_row_cost_usd(&row, uncached_in, &catalog);

                let totals = usage_by_bot.entry(bot_id.to_string()).or_default();
                totals.usage_turns = totals.usage_turns.saturating_add(1);
                totals.input_tokens = totals.input_tokens.saturating_add(uncached_in);
                totals.cache_read_tokens = totals.cache_read_tokens.saturating_add(cache_read);
                totals.cache_write_tokens = totals.cache_write_tokens.saturating_add(cache_write);
                totals.estimated_cost_usd += cost_usd;
            }

            let mut bots = Vec::with_capacity(bot_rows.len());
            let mut status_by_bot: HashMap<String, (String, BotHealthStatus)> =
                HashMap::with_capacity(bot_rows.len());
            let mut healthy_bots = 0usize;
            let mut degraded_bots = 0usize;
            let mut failing_bots = 0usize;
            let mut idle_bots = 0usize;
            let mut total_pinned_skills = 0usize;
            let mut open_orphaned_messages = 0u64;
            let mut overall_input_tokens = 0i64;
            let mut overall_cache_read_tokens = 0i64;
            let mut overall_cache_write_tokens = 0i64;

            for bot in bot_rows {
                let pinned_skill_count = pinned_count_by_bot
                    .get(&bot.bot_id)
                    .copied()
                    .unwrap_or(0);
                let msg = msg_counts_by_bot.get(&bot.bot_id);
                let done_count = msg.map(|m| m.done_count).unwrap_or(0);
                let failed_count = msg.map(|m| m.failed_count).unwrap_or(0);
                let open_count = msg.map(|m| m.open_count).unwrap_or(0);
                let total_assistant_messages = done_count
                    .saturating_add(failed_count)
                    .saturating_add(open_count);
                let terminal_count = done_count.saturating_add(failed_count);
                let success_rate = if terminal_count == 0 {
                    None
                } else {
                    Some(round_ratio(done_count as f64 / terminal_count as f64))
                };

                let usage = usage_by_bot.get(&bot.bot_id);
                let usage_turns = usage.map(|u| u.usage_turns).unwrap_or(0);
                let input_tokens = usage.map(|u| u.input_tokens).unwrap_or(0);
                let cache_read_tokens = usage.map(|u| u.cache_read_tokens).unwrap_or(0);
                let cache_write_tokens = usage.map(|u| u.cache_write_tokens).unwrap_or(0);
                let cache_hit_ratio =
                    compute_cache_hit_ratio(input_tokens, cache_read_tokens, cache_write_tokens);
                let estimated_cost_usd =
                    round_usd(usage.map(|u| u.estimated_cost_usd).unwrap_or(0.0));
                let health_status =
                    classify_bot_health(done_count, failed_count, open_count, usage_turns);

                match health_status {
                    BotHealthStatus::Healthy => healthy_bots += 1,
                    BotHealthStatus::Degraded => degraded_bots += 1,
                    BotHealthStatus::Failing => failing_bots += 1,
                    BotHealthStatus::Idle => idle_bots += 1,
                }
                total_pinned_skills += pinned_skill_count;
                open_orphaned_messages = open_orphaned_messages.saturating_add(open_count);
                overall_input_tokens = overall_input_tokens.saturating_add(input_tokens);
                overall_cache_read_tokens =
                    overall_cache_read_tokens.saturating_add(cache_read_tokens);
                overall_cache_write_tokens =
                    overall_cache_write_tokens.saturating_add(cache_write_tokens);

                status_by_bot.insert(bot.bot_id.clone(), (bot.state.clone(), health_status));
                bots.push(BotHealthEntry {
                    bot_id: bot.bot_id,
                    slug: bot.slug,
                    display_name: bot.display_name,
                    state: bot.state,
                    pinned_skill_count,
                    total_assistant_messages,
                    done_count,
                    failed_count,
                    open_count,
                    success_rate,
                    usage_turns,
                    input_tokens,
                    cache_read_tokens,
                    cache_write_tokens,
                    cache_hit_ratio,
                    estimated_cost_usd,
                    health_status,
                });
            }

            let mut skills = Vec::with_capacity(bots_by_skill.len());
            for (skill_id, bot_ids) in bots_by_skill {
                let mut active_bots = Vec::new();
                let mut skill_healthy_bots = 0usize;
                let mut skill_failing_bots = 0usize;
                for bot_id in &bot_ids {
                    if let Some((state, health)) = status_by_bot.get(bot_id) {
                        if state == "active" {
                            active_bots.push(bot_id.clone());
                        }
                        if *health == BotHealthStatus::Healthy {
                            skill_healthy_bots += 1;
                        } else if *health == BotHealthStatus::Failing {
                            skill_failing_bots += 1;
                        }
                    }
                }
                let bundled_present = bundled_skill_ids.contains(&skill_id);
                skills.push(SkillHealthEntry {
                    skill_id,
                    pinned_bot_count: bot_ids.len(),
                    bundled_present,
                    active_bots,
                    healthy_bots: skill_healthy_bots,
                    failing_bots: skill_failing_bots,
                });
            }

            let overall_cache_hit_ratio = compute_cache_hit_ratio(
                overall_input_tokens,
                overall_cache_read_tokens,
                overall_cache_write_tokens,
            );
            let total_bots = bots.len();

            Ok(BotSkillHealthSummary {
                schema_version: BOT_SKILL_HEALTH_SCHEMA_VERSION.to_string(),
                generated_at: now_utc.to_rfc3339(),
                window_days,
                bundled_skill_count: bundled_skill_ids.len(),
                summary: BotSkillHealthTotals {
                    window_days,
                    total_bots,
                    healthy_bots,
                    degraded_bots,
                    failing_bots,
                    idle_bots,
                    total_pinned_skills,
                    open_orphaned_messages,
                    overall_cache_hit_ratio,
                },
                bots,
                skills,
            })
        })
    }
}
