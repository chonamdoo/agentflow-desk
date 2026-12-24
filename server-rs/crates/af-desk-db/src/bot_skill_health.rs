use std::collections::{BTreeMap, BTreeSet, HashMap};

use af_skill_bundle::registry::reviewed_releases;
use chrono::{DateTime, Duration, Utc};
use rusqlite::params;
use serde::{Deserialize, Serialize};

use crate::migrate::{DbError, DeskDb};
use crate::read::{
    TurnCostInput, load_price_overrides, parse_ledger_ts_utc, resolve_turn_cost_details,
    uncached_ledger_input,
};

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
    #[serde(default)]
    pub resolved_cost_usd: Option<f64>,
    #[serde(default)]
    pub unpriced_turns: u64,
    #[serde(default)]
    pub cost_status: String,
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

pub fn load_bundled_skill_ids() -> Result<BTreeSet<String>, DbError> {
    let releases = reviewed_releases().map_err(|err| DbError::InvalidInput {
        code: "skill_registry_unavailable",
        message: err.to_string(),
    })?;
    Ok(releases
        .iter()
        .filter(|release| !release.release.revoked)
        .map(|release| release.id.clone())
        .collect())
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
    unpriced_turns: u64,
    has_estimated: bool,
    input_tokens: i64,
    cache_read_tokens: i64,
    cache_write_tokens: i64,
    estimated_cost_usd: f64,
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
        let bundled_skill_ids = load_bundled_skill_ids()?;
        self.bot_skill_health_summary_at(window_days, Utc::now(), &bundled_skill_ids)
    }

    pub fn bot_skill_health_summary_for_bots(
        &self,
        window_days: u32,
        visible_bot_ids: &BTreeSet<String>,
    ) -> Result<BotSkillHealthSummary, DbError> {
        let bundled_skill_ids = load_bundled_skill_ids()?;
        self.compute_bot_skill_health(
            window_days,
            Utc::now(),
            &bundled_skill_ids,
            Some(visible_bot_ids),
        )
    }

    pub fn bot_skill_health_summary_at(
        &self,
        window_days: u32,
        now_utc: DateTime<Utc>,
        bundled_skill_ids: &BTreeSet<String>,
    ) -> Result<BotSkillHealthSummary, DbError> {
        self.compute_bot_skill_health(window_days, now_utc, bundled_skill_ids, None)
    }

    fn compute_bot_skill_health(
        &self,
        window_days: u32,
        now_utc: DateTime<Utc>,
        bundled_skill_ids: &BTreeSet<String>,
        visible_bot_ids: Option<&BTreeSet<String>>,
    ) -> Result<BotSkillHealthSummary, DbError> {
        let window_days = clamp_health_window_days(window_days);
        let cutoff_utc = now_utc - Duration::days(i64::from(window_days));
        let cutoff_ms = cutoff_utc.timestamp_millis();
        let sql_ts_floor = (cutoff_utc - Duration::days(1))
            .format("%Y-%m-%d")
            .to_string();
        let overrides = load_price_overrides(self.data_dir());

        self.with_conn(|conn| {
            let mut bot_stmt = conn.prepare(
                "SELECT bot_id, slug, display_name, state
                 FROM bots
                 WHERE state != 'archived'
                 ORDER BY created_at ASC, bot_id ASC",
            )?;
            let mut bot_rows = bot_stmt
                .query_map([], |row| {
                    Ok(BotIdentityRow {
                        bot_id: row.get(0)?,
                        slug: row.get(1)?,
                        display_name: row.get(2)?,
                        state: row.get(3)?,
                    })
                })?
                .collect::<Result<Vec<_>, _>>()?;
            if let Some(visible) = visible_bot_ids {
                bot_rows.retain(|bot| visible.contains(&bot.bot_id));
            }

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
                 WHERE (session_id LIKE 'bot:%' OR role LIKE 'bot:%') AND ts >= ?1",
            )?;
            let mut usage_by_bot: HashMap<String, BotUsageTotals> = HashMap::new();
            let usage_rows = usage_stmt.query_map(params![sql_ts_floor], |row| {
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
                let uncached_in = uncached_ledger_input(
                    &row.provider,
                    row.input_tokens,
                    row.cache_write_tokens,
                )
                .max(0);
                let cache_read = row.cache_read_tokens.max(0);
                let cache_write = row.cache_write_tokens.max(0);
                let (cost_usd, cost_source) = resolve_turn_cost_details(
                    &TurnCostInput {
                        provider: &row.provider,
                        model: &row.model,
                        input_tokens: uncached_in,
                        output_tokens: row.output_tokens,
                        cache_read_tokens: cache_read,
                        cache_write_tokens: cache_write,
                        cache_write_5m_tokens: row.cache_write_5m_tokens,
                        cache_write_1h_tokens: row.cache_write_1h_tokens,
                        reasoning_tokens: row.reasoning_tokens,
                        reported_cost_usd: row.reported_cost_usd,
                    },
                    &overrides,
                );

                let totals = usage_by_bot.entry(bot_id.to_string()).or_default();
                totals.usage_turns = totals.usage_turns.saturating_add(1);
                totals.input_tokens = totals.input_tokens.saturating_add(uncached_in);
                totals.cache_read_tokens = totals.cache_read_tokens.saturating_add(cache_read);
                totals.cache_write_tokens = totals.cache_write_tokens.saturating_add(cache_write);
                match cost_usd {
                    Some(usd) => {
                        totals.estimated_cost_usd += usd;
                        if cost_source == "estimated" {
                            totals.has_estimated = true;
                        }
                    }
                    None => {
                        totals.unpriced_turns = totals.unpriced_turns.saturating_add(1);
                    }
                }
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
                let unpriced_turns = usage.map(|u| u.unpriced_turns).unwrap_or(0);
                let has_estimated = usage.is_some_and(|u| u.has_estimated);
                let estimated_cost_usd =
                    round_usd(usage.map(|u| u.estimated_cost_usd).unwrap_or(0.0));
                let (resolved_cost_usd, cost_status) = if usage_turns == 0 {
                    (None, "no_data".to_string())
                } else if unpriced_turns >= usage_turns {
                    (None, "unknown".to_string())
                } else if unpriced_turns > 0 {
                    (None, "partial".to_string())
                } else if has_estimated {
                    (Some(estimated_cost_usd), "estimated".to_string())
                } else {
                    (Some(estimated_cost_usd), "reported".to_string())
                };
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
                    resolved_cost_usd,
                    unpriced_turns,
                    cost_status,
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
