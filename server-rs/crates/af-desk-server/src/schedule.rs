use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_db::UsageInitiatorKind;
use af_desk_db::migrate::DbError;
use af_desk_db::session_schedules::ScheduleQuestion;
use af_desk_db::worktree_claims::WorktreeRetireState;
use af_desk_db::write::{now_millis, sha256_lower_hex};
use af_desk_db::write_bots::RoutinePrecheckConfig;
use af_desk_db::{read_automations_enabled, read_settings_json};
use bytes::Bytes;
use chrono::{DateTime, Datelike, FixedOffset, NaiveDate, TimeZone, Timelike, Utc};
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::sync::{Notify, broadcast, watch};

use crate::bot_chat_runner::{
    BotChatOrigin, BotChatRuntime, BotTurnOutcome, bot_turn_provider_rejection,
    execute_bot_turn_with_gate, prepare_bot_chat_turn,
};
use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::factory::github_gh::GhCli;
use crate::http_primitives::RouteRequest;
use crate::http_primitives::{parse_query_map, run_db};
use crate::lsp_manager::LspManager;
use crate::power_gate::{BeforeDeliveryGate, PowerGate};
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::runtime_state::BotRuntimeState;
use crate::schedule_text::{self, Change, Unreadable};
#[cfg(test)]
use crate::timezone::budget_periods;
pub use crate::timezone::resolve_timezone_offset;
use crate::timezone::{CronTimezone, named_timezone_offset_minutes, parse_utc_offset_minutes};
use crate::worktree_identity::WorktreeIdentity;
use crate::worktree_retirement::{
    SessionCleanupIntent, SessionWorktreeCleanup, WorktreeCleanupPolicy, WorktreeRetirement,
};

const MAX_CALENDAR_WINDOW_MS: i64 = 62 * 86_400_000;
const DEFAULT_CALENDAR_WINDOW_MS: i64 = 7 * 86_400_000;
const MAX_OCCURRENCES_PER_ROUTINE: usize = 500;
const UPCOMING_LOOKAHEAD_MS: i64 = 30 * 86_400_000;
const NEXT_RUN_LOOKAHEAD_MS: i64 = (8 * 365 + 3) * 86_400_000;
const MAX_CRON_EXPAND_STEPS: usize = 200_000;
const SCHEDULER_TICK_SECS: u64 = 30;
const DEFAULT_MISSED_GRACE_MS: i64 = 90_000;
const MAX_CATCH_UP_SLOTS: usize = 5;
const RUN_DEDUP_WINDOW_MS: i64 = 60_000;
const MAX_SCHEDULE_PARSE_TEXT_BYTES: usize = 4096;
const WORKTREE_CLEANUP_INTERVAL_MS: i64 = 3_600_000;

/// Parsed standard 5-field cron expression (`minute hour day-of-month month day-of-week`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedCron {
    minutes: [bool; 60],
    hours: [bool; 24],
    days_of_month: [bool; 32],
    months: [bool; 13],
    days_of_week: [bool; 7],
    dom_restricted: bool,
    dow_restricted: bool,
}

impl ParsedCron {
    /// Parses a standard 5-field cron expression supporting `*`, `*/n`, `a,b`, `a-b`, `a-b/n`, and `0`/`7` for Sunday.
    pub fn parse(expr: &str) -> Result<Self, String> {
        let fields: Vec<&str> = expr.split_whitespace().collect();
        if fields.len() != 5 {
            return Err(format!("Expected 5 cron fields, got {}", fields.len()));
        }

        let mut minutes = [false; 60];
        let mut hours = [false; 24];
        let mut days_of_month = [false; 32];
        let mut months = [false; 13];
        let mut days_of_week = [false; 7];

        parse_cron_field(fields[0], 0, 59, &mut minutes, parse_u32_token)?;
        parse_cron_field(fields[1], 0, 23, &mut hours, parse_u32_token)?;
        let dom_restricted = fields[2] != "*";
        parse_cron_field(fields[2], 1, 31, &mut days_of_month, parse_u32_token)?;
        parse_cron_field(fields[3], 1, 12, &mut months, parse_month_token)?;
        let dow_restricted = fields[4] != "*";
        parse_dow_field(fields[4], &mut days_of_week)?;

        if !minutes.iter().any(|&v| v)
            || !hours.iter().any(|&v| v)
            || !days_of_month.iter().any(|&v| v)
            || !months.iter().any(|&v| v)
            || !days_of_week.iter().any(|&v| v)
        {
            return Err("Cron expression matches zero timestamps".to_string());
        }

        if dom_restricted
            && !dow_restricted
            && !(1u32..=12).any(|m| {
                months[m as usize]
                    && (1u32..=max_days_in_month(m)).any(|d| days_of_month[d as usize])
            })
        {
            return Err("Cron expression has no valid calendar month/day combination".to_string());
        }

        Ok(Self {
            minutes,
            hours,
            days_of_month,
            months,
            days_of_week,
            dom_restricted,
            dow_restricted,
        })
    }

    fn matches_day(&self, day_of_month: u32, weekday_sun0: u32) -> bool {
        let dom_ok = (day_of_month as usize) < self.days_of_month.len()
            && self.days_of_month[day_of_month as usize];
        let dow_ok = (weekday_sun0 as usize) < self.days_of_week.len()
            && self.days_of_week[weekday_sun0 as usize];
        match (self.dom_restricted, self.dow_restricted) {
            (true, true) => dom_ok || dow_ok,
            (true, false) => dom_ok,
            (false, true) => dow_ok,
            (false, false) => true,
        }
    }

    /// Expands matching timestamps (UTC epoch milliseconds) within `[start_ms, end_ms]` evaluated in `offset`.
    pub fn expand_in_range(
        &self,
        start_ms: i64,
        end_ms: i64,
        offset: FixedOffset,
        limit: usize,
    ) -> Vec<i64> {
        if end_ms < start_ms || limit == 0 {
            return Vec::new();
        }
        let Some(start_utc) = DateTime::from_timestamp_millis(start_ms) else {
            return Vec::new();
        };
        let Some(end_utc) = DateTime::from_timestamp_millis(end_ms) else {
            return Vec::new();
        };

        let start_local = start_utc.with_timezone(&offset);
        let end_local = end_utc.with_timezone(&offset);

        let mut cur_naive = start_local.naive_local();
        if cur_naive.second() > 0 || cur_naive.nanosecond() > 0 {
            cur_naive = match cur_naive
                .with_second(0)
                .and_then(|dt| dt.with_nanosecond(0))
            {
                Some(dt) => dt + chrono::Duration::minutes(1),
                None => return Vec::new(),
            };
        }
        let end_naive = end_local.naive_local();
        let max_year = end_naive.year().saturating_add(8);

        let mut out = Vec::new();
        let mut steps = 0usize;
        while cur_naive <= end_naive && out.len() < limit && steps < MAX_CRON_EXPAND_STEPS {
            steps += 1;
            if cur_naive.year() > max_year {
                break;
            }
            let month = cur_naive.month() as usize;
            if !self.months[month] {
                let Some(next) = advance_to_next_month(cur_naive, &self.months) else {
                    break;
                };
                cur_naive = next;
                continue;
            }

            let dom = cur_naive.day();
            let dow = cur_naive.weekday().num_days_from_sunday();
            if !self.matches_day(dom, dow) {
                let Some(next) = advance_to_next_day(cur_naive) else {
                    break;
                };
                cur_naive = next;
                continue;
            }

            let hour = cur_naive.hour() as usize;
            if !self.hours[hour] {
                if let Some(next_h) = ((hour + 1)..24).find(|&h| self.hours[h]) {
                    let Some(next) = cur_naive.date().and_hms_opt(next_h as u32, 0, 0) else {
                        break;
                    };
                    cur_naive = next;
                } else {
                    let Some(next) = advance_to_next_day(cur_naive) else {
                        break;
                    };
                    cur_naive = next;
                }
                continue;
            }

            let minute = cur_naive.minute() as usize;
            if !self.minutes[minute] {
                if let Some(next_m) = ((minute + 1)..60).find(|&m| self.minutes[m]) {
                    let Some(next) = cur_naive.date().and_hms_opt(hour as u32, next_m as u32, 0)
                    else {
                        break;
                    };
                    cur_naive = next;
                } else {
                    cur_naive += chrono::Duration::minutes((60 - minute) as i64);
                }
                continue;
            }

            if let Some(dt) = offset.from_local_datetime(&cur_naive).single() {
                let ts = dt.timestamp_millis();
                if ts >= start_ms && ts <= end_ms {
                    out.push(ts);
                }
            }
            cur_naive += chrono::Duration::minutes(1);
        }
        out
    }

    pub fn latest_in_range(&self, start_ms: i64, end_ms: i64, offset: FixedOffset) -> Option<i64> {
        if end_ms < start_ms {
            return None;
        }
        let start_utc = DateTime::from_timestamp_millis(start_ms)?;
        let end_utc = DateTime::from_timestamp_millis(end_ms)?;
        let start_naive = start_utc.with_timezone(&offset).naive_local();
        let mut cur_naive = end_utc
            .with_timezone(&offset)
            .naive_local()
            .with_second(0)?
            .with_nanosecond(0)?;
        let mut steps = 0usize;
        while cur_naive >= start_naive && steps < MAX_CRON_EXPAND_STEPS {
            steps += 1;
            let month = cur_naive.month() as usize;
            if !self.months[month] {
                cur_naive = retreat_to_prev_month(cur_naive, &self.months)?;
                continue;
            }
            let dom = cur_naive.day();
            let dow = cur_naive.weekday().num_days_from_sunday();
            if !self.matches_day(dom, dow) {
                cur_naive = retreat_to_prev_day(cur_naive)?;
                continue;
            }
            let hour = cur_naive.hour() as usize;
            if !self.hours[hour] {
                if let Some(prev_h) = (0..hour).rev().find(|&h| self.hours[h]) {
                    cur_naive = cur_naive.date().and_hms_opt(prev_h as u32, 59, 0)?;
                } else {
                    cur_naive = retreat_to_prev_day(cur_naive)?;
                }
                continue;
            }
            let minute = cur_naive.minute() as usize;
            if !self.minutes[minute] {
                if let Some(prev_m) = (0..minute).rev().find(|&m| self.minutes[m]) {
                    cur_naive = cur_naive
                        .date()
                        .and_hms_opt(hour as u32, prev_m as u32, 0)?;
                } else if let Some(prev_h) = (0..hour).rev().find(|&h| self.hours[h]) {
                    cur_naive = cur_naive.date().and_hms_opt(prev_h as u32, 59, 0)?;
                } else {
                    cur_naive = retreat_to_prev_day(cur_naive)?;
                }
                continue;
            }
            if let Some(dt) = offset.from_local_datetime(&cur_naive).single() {
                let ts = dt.timestamp_millis();
                if ts >= start_ms && ts <= end_ms {
                    return Some(ts);
                }
            }
            cur_naive -= chrono::Duration::minutes(1);
        }
        None
    }
}

fn retreat_to_prev_day(dt: chrono::NaiveDateTime) -> Option<chrono::NaiveDateTime> {
    dt.date().pred_opt()?.and_hms_opt(23, 59, 0)
}

fn retreat_to_prev_month(
    dt: chrono::NaiveDateTime,
    months: &[bool; 13],
) -> Option<chrono::NaiveDateTime> {
    let mut year = dt.year();
    let mut month = dt.month();
    for _ in 0..96 {
        if month == 1 {
            month = 12;
            year = year.checked_sub(1)?;
        } else {
            month -= 1;
        }
        if months[month as usize] {
            let last_day = last_day_of_month(year, month)?;
            return NaiveDate::from_ymd_opt(year, month, last_day)?.and_hms_opt(23, 59, 0);
        }
    }
    None
}

fn last_day_of_month(year: i32, month: u32) -> Option<u32> {
    let (ny, nm) = if month == 12 {
        (year.checked_add(1)?, 1)
    } else {
        (year, month + 1)
    };
    NaiveDate::from_ymd_opt(ny, nm, 1)?
        .pred_opt()
        .map(|d| d.day())
}

impl ParsedCron {
    pub(crate) fn expand_in_range_tz(
        &self,
        start_ms: i64,
        end_ms: i64,
        tz_name: Option<&str>,
        limit: usize,
    ) -> Vec<i64> {
        self.expand_in_range_with_tz(start_ms, end_ms, CronTimezone::resolve(tz_name), limit)
    }

    pub(crate) fn expand_in_range_tz_local(
        &self,
        start_ms: i64,
        end_ms: i64,
        tz_name: Option<&str>,
        limit: usize,
    ) -> Vec<i64> {
        if end_ms < start_ms || limit == 0 {
            return Vec::new();
        }
        let Some(tz) = CronTimezone::resolve_local(tz_name) else {
            return Vec::new();
        };
        self.expand_local(start_ms, end_ms, tz, limit)
    }

    fn expand_local(&self, start_ms: i64, end_ms: i64, tz: CronTimezone, limit: usize) -> Vec<i64> {
        let mut out = Vec::new();
        self.for_each_local_cron_instant(start_ms, end_ms, tz, |ts| {
            out.push(ts);
            out.len() < limit
        });
        out
    }

    pub fn latest_due_in_range_tz_local(
        &self,
        start_ms_exclusive: i64,
        end_ms_inclusive: i64,
        tz_name: Option<&str>,
    ) -> (Option<i64>, usize) {
        if end_ms_inclusive <= start_ms_exclusive {
            return (None, 0);
        }
        let Some(tz) = CronTimezone::resolve_local(tz_name) else {
            return (None, 0);
        };
        self.latest_local(start_ms_exclusive, end_ms_inclusive, tz)
    }

    fn latest_local(
        &self,
        start_ms_exclusive: i64,
        end_ms_inclusive: i64,
        tz: CronTimezone,
    ) -> (Option<i64>, usize) {
        let start_ms = start_ms_exclusive.saturating_add(1);
        let Some(start_utc) = DateTime::from_timestamp_millis(start_ms) else {
            return (None, 0);
        };
        let Some(end_utc) = DateTime::from_timestamp_millis(end_ms_inclusive) else {
            return (None, 0);
        };
        let start_naive = tz.naive_local(start_utc) - chrono::Duration::hours(3);
        let Some(mut cur_naive) = (tz.naive_local(end_utc) + chrono::Duration::hours(3))
            .with_second(0)
            .and_then(|dt| dt.with_nanosecond(0))
        else {
            return (None, 0);
        };
        let mut latest = None;
        let mut count = 0usize;
        let mut last_ts: Option<i64> = None;
        let mut steps = 0usize;
        while cur_naive >= start_naive && steps < MAX_CRON_EXPAND_STEPS {
            steps += 1;
            let month = cur_naive.month() as usize;
            if !self.months[month] {
                let Some(prev) = retreat_to_prev_month(cur_naive, &self.months) else {
                    break;
                };
                cur_naive = prev;
                continue;
            }
            let dom = cur_naive.day();
            let dow = cur_naive.weekday().num_days_from_sunday();
            if !self.matches_day(dom, dow) {
                let Some(prev) = retreat_to_prev_day(cur_naive) else {
                    break;
                };
                cur_naive = prev;
                continue;
            }
            let hour = cur_naive.hour() as usize;
            if !self.hours[hour] {
                if let Some(prev_h) = (0..hour).rev().find(|&h| self.hours[h]) {
                    let Some(prev) = cur_naive.date().and_hms_opt(prev_h as u32, 59, 0) else {
                        break;
                    };
                    cur_naive = prev;
                } else {
                    let Some(prev) = retreat_to_prev_day(cur_naive) else {
                        break;
                    };
                    cur_naive = prev;
                }
                continue;
            }
            let minute = cur_naive.minute() as usize;
            if !self.minutes[minute] {
                if let Some(prev_m) = (0..minute).rev().find(|&m| self.minutes[m]) {
                    let Some(prev) = cur_naive.date().and_hms_opt(hour as u32, prev_m as u32, 0)
                    else {
                        break;
                    };
                    cur_naive = prev;
                } else if let Some(prev_h) = (0..hour).rev().find(|&h| self.hours[h]) {
                    let Some(prev) = cur_naive.date().and_hms_opt(prev_h as u32, 59, 0) else {
                        break;
                    };
                    cur_naive = prev;
                } else {
                    let Some(prev) = retreat_to_prev_day(cur_naive) else {
                        break;
                    };
                    cur_naive = prev;
                }
                continue;
            }
            if let Some(ts) = resolve_local_cron_instant(tz, cur_naive)
                && ts >= start_ms
                && ts <= end_ms_inclusive
                && last_ts != Some(ts)
            {
                last_ts = Some(ts);
                if latest.is_none() {
                    latest = Some(ts);
                }
                count += 1;
            }
            cur_naive -= chrono::Duration::minutes(1);
        }
        (latest, count)
    }

    fn for_each_local_cron_instant(
        &self,
        start_ms: i64,
        end_ms: i64,
        tz: CronTimezone,
        mut on_match: impl FnMut(i64) -> bool,
    ) {
        let Some(start_utc) = DateTime::from_timestamp_millis(start_ms) else {
            return;
        };
        let Some(end_utc) = DateTime::from_timestamp_millis(end_ms) else {
            return;
        };
        let mut cur_naive = tz.naive_local(start_utc) - chrono::Duration::hours(3);
        if cur_naive.second() > 0 || cur_naive.nanosecond() > 0 {
            cur_naive = match cur_naive
                .with_second(0)
                .and_then(|dt| dt.with_nanosecond(0))
            {
                Some(dt) => dt + chrono::Duration::minutes(1),
                None => return,
            };
        }
        let end_naive = tz.naive_local(end_utc) + chrono::Duration::hours(3);
        let max_year = end_naive.year().saturating_add(8);
        let mut last_ts: Option<i64> = None;
        let mut steps = 0usize;
        while cur_naive <= end_naive && steps < MAX_CRON_EXPAND_STEPS {
            steps += 1;
            if cur_naive.year() > max_year {
                break;
            }
            let month = cur_naive.month() as usize;
            if !self.months[month] {
                let Some(next) = advance_to_next_month(cur_naive, &self.months) else {
                    break;
                };
                cur_naive = next;
                continue;
            }
            let dom = cur_naive.day();
            let dow = cur_naive.weekday().num_days_from_sunday();
            if !self.matches_day(dom, dow) {
                let Some(next) = advance_to_next_day(cur_naive) else {
                    break;
                };
                cur_naive = next;
                continue;
            }
            let hour = cur_naive.hour() as usize;
            if !self.hours[hour] {
                if let Some(next_h) = ((hour + 1)..24).find(|&h| self.hours[h]) {
                    let Some(next) = cur_naive.date().and_hms_opt(next_h as u32, 0, 0) else {
                        break;
                    };
                    cur_naive = next;
                } else {
                    let Some(next) = advance_to_next_day(cur_naive) else {
                        break;
                    };
                    cur_naive = next;
                }
                continue;
            }
            let minute = cur_naive.minute() as usize;
            if !self.minutes[minute] {
                if let Some(next_m) = ((minute + 1)..60).find(|&m| self.minutes[m]) {
                    let Some(next) = cur_naive.date().and_hms_opt(hour as u32, next_m as u32, 0)
                    else {
                        break;
                    };
                    cur_naive = next;
                } else {
                    cur_naive += chrono::Duration::minutes((60 - minute) as i64);
                }
                continue;
            }
            if let Some(ts) = resolve_local_cron_instant(tz, cur_naive)
                && ts >= start_ms
                && ts <= end_ms
                && last_ts != Some(ts)
            {
                last_ts = Some(ts);
                if !on_match(ts) {
                    break;
                }
            }
            cur_naive += chrono::Duration::minutes(1);
        }
    }

    fn expand_in_range_with_tz(
        &self,
        start_ms: i64,
        end_ms: i64,
        tz: CronTimezone,
        limit: usize,
    ) -> Vec<i64> {
        if end_ms < start_ms || limit == 0 {
            return Vec::new();
        }
        let mut cur_ms = start_ms.div_euclid(60_000) * 60_000;
        if cur_ms < start_ms {
            cur_ms += 60_000;
        }
        let end_min = end_ms.div_euclid(60_000) * 60_000;
        if cur_ms > end_min {
            return Vec::new();
        }
        let mut out = Vec::new();
        let mut steps = 0usize;
        let max_steps = 527_040_usize;
        while cur_ms <= end_min && out.len() < limit && steps < max_steps {
            steps += 1;
            let Some(dt_utc) = DateTime::from_timestamp_millis(cur_ms) else {
                cur_ms += 60_000;
                continue;
            };
            let (month, dom, dow, hour, minute) = tz.components(dt_utc);
            if self.months[month]
                && self.matches_day(dom, dow)
                && self.hours[hour]
                && self.minutes[minute]
            {
                out.push(cur_ms);
                cur_ms += 60_000;
            } else if !self.minutes[minute] && minute < 59 {
                if let Some(next_m) = ((minute + 1)..60).find(|&m| self.minutes[m]) {
                    let delta = (next_m - minute) as i64;
                    cur_ms += delta * 60_000;
                } else {
                    cur_ms += ((60 - minute) as i64) * 60_000;
                }
            } else {
                cur_ms += 60_000;
            }
        }
        out
    }

    pub(crate) fn latest_due_in_range_tz(
        &self,
        start_ms_exclusive: i64,
        end_ms_inclusive: i64,
        tz_name: Option<&str>,
    ) -> (Option<i64>, usize) {
        self.latest_due_in_range_with_tz(
            start_ms_exclusive,
            end_ms_inclusive,
            CronTimezone::resolve(tz_name),
        )
    }

    fn latest_due_in_range_with_tz(
        &self,
        start_ms_exclusive: i64,
        end_ms_inclusive: i64,
        tz: CronTimezone,
    ) -> (Option<i64>, usize) {
        if end_ms_inclusive <= start_ms_exclusive {
            return (None, 0);
        }
        let end_min = end_ms_inclusive.div_euclid(60_000) * 60_000;
        let start_min = start_ms_exclusive.div_euclid(60_000) * 60_000 + 60_000;
        if end_min < start_min {
            return (None, 0);
        }

        let mut latest: Option<i64> = None;
        let mut count = 0usize;
        let mut cur_ms = end_min;
        let mut steps = 0usize;
        let max_steps = 527_040_usize;
        while cur_ms >= start_min && steps < max_steps {
            steps += 1;
            let Some(dt_utc) = DateTime::from_timestamp_millis(cur_ms) else {
                cur_ms -= 60_000;
                continue;
            };
            let (month, dom, dow, hour, minute) = tz.components(dt_utc);
            if self.months[month]
                && self.matches_day(dom, dow)
                && self.hours[hour]
                && self.minutes[minute]
            {
                if latest.is_none() {
                    latest = Some(cur_ms);
                }
                count += 1;
            } else if !self.minutes[minute] && minute > 0 {
                if let Some(prev_m) = (0..minute).rev().find(|&m| self.minutes[m]) {
                    let delta = (minute - prev_m) as i64;
                    cur_ms -= delta * 60_000;
                    continue;
                }
                cur_ms -= ((minute + 1) as i64) * 60_000;
                continue;
            }
            cur_ms -= 60_000;
        }
        (latest, count)
    }
}

pub(crate) fn parse_iana_timezone(tz_name: &str) -> Result<chrono_tz::Tz, String> {
    tz_name
        .trim()
        .parse::<chrono_tz::Tz>()
        .map_err(|_| format!("Invalid IANA timezone: {tz_name}"))
}

pub fn validate_quiet_hours_config(quiet: &Value) -> Result<(), String> {
    if quiet.is_null() {
        return Ok(());
    }
    let obj = quiet
        .as_object()
        .ok_or_else(|| "quietHours must be an object or null".to_string())?;
    parse_time_of_day(obj.get("start").and_then(Value::as_str))
        .ok_or_else(|| "quietHours.start must be HH:MM".to_string())?;
    parse_time_of_day(obj.get("end").and_then(Value::as_str))
        .ok_or_else(|| "quietHours.end must be HH:MM".to_string())?;
    if let Some(tz_val) = obj.get("timezone").filter(|v| !v.is_null()) {
        let tz_str = tz_val
            .as_str()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| "quietHours.timezone must be a non-empty IANA string".to_string())?;
        parse_iana_timezone(tz_str)?;
    }
    Ok(())
}

fn local_hour_minute_for_tz(
    ts_ms: i64,
    tz_name: Option<&str>,
) -> Result<(u32, u32, String), String> {
    let dt_utc = DateTime::from_timestamp_millis(ts_ms)
        .ok_or_else(|| format!("Timestamp out of range: {ts_ms}"))?;
    if let Some(name) = tz_name.map(str::trim).filter(|s| !s.is_empty()) {
        let tz = parse_iana_timezone(name)?;
        let local = dt_utc.with_timezone(&tz);
        return Ok((local.hour(), local.minute(), name.to_string()));
    }
    if let Ok(env_tz) = std::env::var("TZ")
        && let Ok(tz) = env_tz.trim().parse::<chrono_tz::Tz>()
    {
        let local = dt_utc.with_timezone(&tz);
        return Ok((local.hour(), local.minute(), env_tz.trim().to_string()));
    }
    let local = dt_utc.with_timezone(&chrono::Local);
    Ok((local.hour(), local.minute(), "local".to_string()))
}

pub fn is_in_quiet_hours_tz(
    now_ms: i64,
    quiet: &Value,
    default_tz: Option<&str>,
) -> Result<bool, String> {
    if quiet.is_null() {
        return Ok(false);
    }
    validate_quiet_hours_config(quiet)?;
    let obj = quiet.as_object().expect("validated object");
    let start = parse_time_of_day(obj.get("start").and_then(Value::as_str)).expect("start");
    let end = parse_time_of_day(obj.get("end").and_then(Value::as_str)).expect("end");
    let start_mins = start.0 * 60 + start.1;
    let end_mins = end.0 * 60 + end.1;
    let tz_name = obj
        .get("timezone")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(default_tz);
    let (h, m, _) = local_hour_minute_for_tz(now_ms, tz_name)?;
    let now_mins = h * 60 + m;
    if start_mins <= end_mins {
        Ok(now_mins >= start_mins && now_mins < end_mins)
    } else {
        Ok(now_mins >= start_mins || now_mins < end_mins)
    }
}

pub(crate) fn next_quiet_hours_exit_rfc3339(
    now_ms: i64,
    quiet: &Value,
    default_tz: Option<&str>,
) -> Option<String> {
    if !is_in_quiet_hours_tz(now_ms, quiet, default_tz).unwrap_or(false) {
        return None;
    }
    let tz_name = quiet
        .get("timezone")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or(default_tz);
    let mut probe = now_ms.div_euclid(60_000) * 60_000 + 60_000;
    for _ in 0..(26 * 60) {
        if !is_in_quiet_hours_tz(probe, quiet, default_tz).unwrap_or(false) {
            let dt_utc = DateTime::from_timestamp_millis(probe)?;
            if let Some(name) = tz_name
                && let Ok(tz) = name.parse::<chrono_tz::Tz>()
            {
                return Some(dt_utc.with_timezone(&tz).to_rfc3339());
            }
            return Some(dt_utc.to_rfc3339());
        }
        probe += 60_000;
    }
    None
}

fn max_days_in_month(month: u32) -> u32 {
    match month {
        2 => 29,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

fn advance_to_next_day(dt: chrono::NaiveDateTime) -> Option<chrono::NaiveDateTime> {
    dt.date().succ_opt()?.and_hms_opt(0, 0, 0)
}

fn advance_to_next_month(
    dt: chrono::NaiveDateTime,
    months: &[bool; 13],
) -> Option<chrono::NaiveDateTime> {
    let mut year = dt.year();
    let mut month = dt.month() + 1;
    for _ in 0..96 {
        if month > 12 {
            month = 1;
            year = year.checked_add(1)?;
        }
        if months[month as usize] {
            return NaiveDate::from_ymd_opt(year, month, 1)?.and_hms_opt(0, 0, 0);
        }
        month += 1;
    }
    None
}

fn parse_u32_token(raw: &str) -> Result<u32, String> {
    raw.trim()
        .parse::<u32>()
        .map_err(|_| format!("Invalid cron numeric value '{raw}'"))
}

fn parse_month_token(raw: &str) -> Result<u32, String> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "JAN" => Ok(1),
        "FEB" => Ok(2),
        "MAR" => Ok(3),
        "APR" => Ok(4),
        "MAY" => Ok(5),
        "JUN" => Ok(6),
        "JUL" => Ok(7),
        "AUG" => Ok(8),
        "SEP" => Ok(9),
        "OCT" => Ok(10),
        "NOV" => Ok(11),
        "DEC" => Ok(12),
        _ => parse_u32_token(&upper),
    }
}

fn parse_dow_token(raw: &str) -> Result<u32, String> {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "SUN" | "SUNDAY" | "일" => Ok(0),
        "MON" | "MONDAY" | "월" => Ok(1),
        "TUE" | "TUESDAY" | "화" => Ok(2),
        "WED" | "WEDNESDAY" | "수" => Ok(3),
        "THU" | "THURSDAY" | "목" => Ok(4),
        "FRI" | "FRIDAY" | "금" => Ok(5),
        "SAT" | "SATURDAY" | "토" => Ok(6),
        _ => {
            let n = parse_u32_token(&upper)?;
            if n <= 7 {
                Ok(n)
            } else {
                Err(format!("Weekday out of range: {n}"))
            }
        }
    }
}

fn parse_cron_field(
    raw: &str,
    min_val: u32,
    max_val: u32,
    slots: &mut [bool],
    parse_val: fn(&str) -> Result<u32, String>,
) -> Result<(), String> {
    for part in raw.split(',') {
        let part = part.trim();
        if part.is_empty() {
            return Err("Empty cron list item".to_string());
        }
        let (range_part, step) = match part.split_once('/') {
            Some((lhs, rhs)) => {
                let s = rhs
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| format!("Invalid cron step '{rhs}'"))?;
                if s == 0 {
                    return Err("Cron step must be >= 1".to_string());
                }
                (lhs.trim(), s)
            }
            None => (part, 1),
        };
        let (start, end) = if range_part == "*" {
            (min_val, max_val)
        } else if let Some((a, b)) = range_part.split_once('-') {
            let lo = parse_val(a)?;
            let hi = parse_val(b)?;
            if lo < min_val || hi > max_val || lo > hi {
                return Err(format!("Cron range out of bounds: {range_part}"));
            }
            (lo, hi)
        } else {
            let single = parse_val(range_part)?;
            if single < min_val || single > max_val {
                return Err(format!("Cron value out of bounds: {single}"));
            }
            if part.contains('/') {
                (single, max_val)
            } else {
                (single, single)
            }
        };
        let mut cur = start;
        while cur <= end {
            slots[cur as usize] = true;
            cur = cur.saturating_add(step);
            if cur == u32::MAX {
                break;
            }
        }
    }
    Ok(())
}

fn parse_dow_field(raw: &str, slots: &mut [bool; 7]) -> Result<(), String> {
    let mut wide = [false; 8];
    parse_cron_field(raw, 0, 7, &mut wide, parse_dow_token)?;
    slots.copy_from_slice(&wide[..7]);
    if wide[7] {
        slots[0] = true;
    }
    Ok(())
}

/// Formats a canonical timezone display label from an east-of-UTC offset in minutes.
pub fn timezone_label_for_offset(tz_offset_minutes: i32) -> String {
    let clamped = tz_offset_minutes.clamp(-720, 840);
    match clamped {
        540 => "Asia/Seoul".to_string(),
        0 => "UTC".to_string(),
        -480 => "America/Los_Angeles".to_string(),
        -300 => "America/New_York".to_string(),
        _ => {
            let sign = if clamped >= 0 { '+' } else { '-' };
            let abs = clamped.abs();
            format!("UTC{sign}{:02}:{:02}", abs / 60, abs % 60)
        }
    }
}

fn parse_time_of_day(raw: Option<&str>) -> Option<(u32, u32)> {
    let trimmed = raw?.trim();
    let (h_str, m_str) = trimmed.split_once(':')?;
    let h: u32 = h_str.trim().parse().ok()?;
    let m: u32 = m_str.trim().parse().ok()?;
    (h <= 23 && m <= 59).then_some((h, m))
}

fn parse_cron_fixed_time(meta: &Value) -> Option<(u32, u32)> {
    let raw = meta.get("cron").and_then(Value::as_str)?.trim();
    let fields: Vec<&str> = raw.split_whitespace().collect();
    if fields.len() != 5 {
        return None;
    }
    let m: u32 = fields[0].parse().ok()?;
    let h: u32 = fields[1].parse().ok()?;
    (h <= 23 && m <= 59).then_some((h, m))
}

fn parse_cron_fixed_dom(meta: &Value) -> Option<u64> {
    let raw = meta.get("cron").and_then(Value::as_str)?.trim();
    let fields: Vec<&str> = raw.split_whitespace().collect();
    if fields.len() != 5 {
        return None;
    }
    let d: u64 = fields[2].parse().ok()?;
    (1..=31).contains(&d).then_some(d)
}

fn resolve_time_of_day(meta: &Value) -> (u32, u32) {
    parse_time_of_day(meta.get("timeOfDay").and_then(Value::as_str))
        .or_else(|| parse_cron_fixed_time(meta))
        .unwrap_or((9, 0))
}

fn resolve_day_of_month(meta: &Value) -> u64 {
    meta.get("dayOfMonth")
        .and_then(Value::as_u64)
        .filter(|&d| (1..=31).contains(&d))
        .or_else(|| parse_cron_fixed_dom(meta))
        .unwrap_or(1)
}

fn parse_days_of_week(meta: &Value) -> Vec<u32> {
    let Some(arr) = meta.get("daysOfWeek").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let parsed = if let Some(s) = item.as_str() {
            parse_dow_token(s).ok().map(|d| if d == 7 { 0 } else { d })
        } else if let Some(n) = item.as_u64() {
            (n <= 7).then_some(if n == 7 { 0 } else { n as u32 })
        } else {
            None
        };
        if let Some(dow) = parsed
            && !out.contains(&dow)
        {
            out.push(dow);
        }
    }
    out.sort_unstable();
    out
}

fn parse_interval_minutes(meta: &Value) -> Option<u32> {
    let mins = meta
        .get("intervalMinutes")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let hours = meta
        .get("intervalHours")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let total = mins.saturating_add(hours.saturating_mul(60));
    if total > 0 {
        return Some(total.min(365 * 24 * 60) as u32);
    }
    None
}

fn resolve_schedule_mode(meta: &Value) -> String {
    af_desk_db::workflow_routine_webhook::resolve_routine_schedule_mode(meta)
}

fn effective_cron_for_preset(mode: &str, meta: &Value) -> Option<String> {
    let explicit_cron = meta
        .get("cron")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let (hour, minute) = resolve_time_of_day(meta);

    match mode {
        "daily" => Some(format!("{minute} {hour} * * *")),
        "weekdays" => Some(format!("{minute} {hour} * * 1-5")),
        "weekly" => {
            let days = parse_days_of_week(meta);
            if days.is_empty() {
                if let Some(c) = explicit_cron {
                    return Some(c.to_string());
                }
                return Some(format!("{minute} {hour} * * 1-5"));
            }
            let list = days
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            Some(format!("{minute} {hour} * * {list}"))
        }
        "monthly" => {
            let dom = resolve_day_of_month(meta);
            Some(format!("{minute} {hour} {dom} * *"))
        }
        "custom" => explicit_cron.map(ToString::to_string),
        _ => None,
    }
}

const ROUTINE_EXECUTION_FALLBACK_MINUTES: i32 = 0;

enum RoutineTimezone {
    Local(CronTimezone),
    Legacy(FixedOffset),
}

impl RoutineTimezone {
    fn resolve(meta: &Value, fallback_minutes: i32) -> Option<Self> {
        let name = meta.get("timezone").and_then(Value::as_str);
        if is_local_routine_timezone_rule(meta) {
            CronTimezone::resolve_local(name).map(Self::Local)
        } else {
            Some(Self::Legacy(resolve_timezone_offset(
                name,
                fallback_minutes,
            )))
        }
    }

    fn interval_offset_ms(&self) -> i64 {
        let seconds = match self {
            Self::Local(tz) => tz.offset_seconds(DateTime::<Utc>::UNIX_EPOCH),
            Self::Legacy(offset) => offset.local_minus_utc(),
        };
        i64::from(seconds) * 1000
    }
}

/// Expands scheduled occurrences (UTC epoch milliseconds) for a routine metadata payload within `[start_ms, end_ms]`.
pub fn expand_routine_occurrences(
    meta: &Value,
    start_ms: i64,
    end_ms: i64,
    fallback_tz_offset_minutes: i32,
    limit: usize,
) -> Vec<i64> {
    if end_ms < start_ms || limit == 0 {
        return Vec::new();
    }
    let capped_limit = limit.min(MAX_OCCURRENCES_PER_ROUTINE);
    let mode = resolve_schedule_mode(meta);
    if mode == "off" || mode == "first_chat" {
        return Vec::new();
    }
    let Some(tz) = RoutineTimezone::resolve(meta, fallback_tz_offset_minutes) else {
        return Vec::new();
    };
    if mode == "interval" {
        let offset_ms = tz.interval_offset_ms();
        let interval_mins = parse_interval_minutes(meta).unwrap_or(60).max(1);
        let step_ms = i64::from(interval_mins) * 60_000;
        let shifted_start = start_ms.saturating_add(offset_ms);
        let rem = shifted_start.rem_euclid(step_ms);
        let first_shifted = if rem == 0 {
            shifted_start
        } else {
            shifted_start.saturating_add(step_ms - rem)
        };
        let mut cur = first_shifted.saturating_sub(offset_ms);
        let mut out = Vec::new();
        while cur <= end_ms && out.len() < capped_limit {
            if cur >= start_ms {
                out.push(cur);
            }
            match cur.checked_add(step_ms) {
                Some(next) => cur = next,
                None => break,
            }
        }
        return out;
    }

    let Some(cron_expr) = effective_cron_for_preset(&mode, meta) else {
        return Vec::new();
    };
    let Ok(parsed) = ParsedCron::parse(&cron_expr) else {
        return Vec::new();
    };
    match tz {
        RoutineTimezone::Local(zone) => parsed.expand_local(start_ms, end_ms, zone, capped_limit),
        RoutineTimezone::Legacy(offset) => {
            parsed.expand_in_range(start_ms, end_ms, offset, capped_limit)
        }
    }
}

pub fn latest_routine_occurrence_in_window(
    meta: &Value,
    start_ms: i64,
    end_ms: i64,
    fallback_tz_offset_minutes: i32,
) -> Option<i64> {
    if end_ms < start_ms {
        return None;
    }
    let mode = resolve_schedule_mode(meta);
    if mode == "off" || mode == "first_chat" {
        return None;
    }
    let tz = RoutineTimezone::resolve(meta, fallback_tz_offset_minutes)?;
    if mode == "interval" {
        let offset_ms = tz.interval_offset_ms();
        let interval_mins = parse_interval_minutes(meta).unwrap_or(60).max(1);
        let step_ms = i64::from(interval_mins) * 60_000;
        let shifted_end = end_ms.saturating_add(offset_ms);
        let rem = shifted_end.rem_euclid(step_ms);
        let slot = shifted_end.saturating_sub(rem).saturating_sub(offset_ms);
        return (slot >= start_ms && slot <= end_ms).then_some(slot);
    }
    let cron_expr = effective_cron_for_preset(&mode, meta)?;
    let parsed = ParsedCron::parse(&cron_expr).ok()?;
    match tz {
        RoutineTimezone::Local(zone) => {
            parsed
                .latest_local(start_ms.saturating_sub(1), end_ms, zone)
                .0
        }
        RoutineTimezone::Legacy(offset) => parsed.latest_in_range(start_ms, end_ms, offset),
    }
}

fn resolve_local_cron_instant(tz: CronTimezone, naive: chrono::NaiveDateTime) -> Option<i64> {
    match tz {
        CronTimezone::Iana(iana) => resolve_tz_local_instant(&iana, naive),
        CronTimezone::Local => resolve_tz_local_instant(&chrono::Local, naive),
        CronTimezone::Fixed(offset) => offset
            .from_local_datetime(&naive)
            .single()
            .map(|dt| dt.timestamp_millis()),
    }
}

fn resolve_tz_local_instant<Tz: TimeZone>(tz: &Tz, naive: chrono::NaiveDateTime) -> Option<i64> {
    match tz.from_local_datetime(&naive) {
        chrono::LocalResult::Single(dt) => Some(dt.timestamp_millis()),
        chrono::LocalResult::Ambiguous(earliest, _) => Some(earliest.timestamp_millis()),
        chrono::LocalResult::None => {
            let mut probe = naive;
            for _ in 0..180 {
                probe += chrono::Duration::minutes(1);
                match tz.from_local_datetime(&probe) {
                    chrono::LocalResult::Single(dt) => return Some(dt.timestamp_millis()),
                    chrono::LocalResult::Ambiguous(earliest, _) => {
                        return Some(earliest.timestamp_millis());
                    }
                    chrono::LocalResult::None => continue,
                }
            }
            None
        }
    }
}

fn routine_timezone_rule(meta: &Value) -> &'static str {
    af_desk_db::workflow_routine_webhook::resolve_routine_timezone_rule(meta)
}

fn is_local_routine_timezone_rule(meta: &Value) -> bool {
    routine_timezone_rule(meta) == af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL
}

fn routine_schedule_version(meta: &Value) -> i64 {
    af_desk_db::workflow_routine_webhook::routine_schedule_version(meta)
}

/// Formats a concise human-readable Korean schedule summary from `routineMeta`.
pub fn format_schedule_summary(meta: &Value) -> String {
    let mode = resolve_schedule_mode(meta);
    let (hour, minute) = resolve_time_of_day(meta);
    let time_label = format!("{hour:02}:{minute:02}");
    match mode.as_str() {
        "daily" => format!("매일 {time_label}"),
        "weekdays" => format!("평일 {time_label}"),
        "weekly" => {
            let days = parse_days_of_week(meta);
            if days.is_empty() || days == vec![1, 2, 3, 4, 5] {
                format!("매주 평일 {time_label}")
            } else {
                let labels: Vec<&str> = days
                    .iter()
                    .filter_map(|&d| match d {
                        0 => Some("일"),
                        1 => Some("월"),
                        2 => Some("화"),
                        3 => Some("수"),
                        4 => Some("목"),
                        5 => Some("금"),
                        6 => Some("토"),
                        _ => None,
                    })
                    .collect();
                format!("매주 {} {time_label}", labels.join("·"))
            }
        }
        "monthly" => {
            let dom = resolve_day_of_month(meta);
            format!("매월 {dom}일 {time_label}")
        }
        "interval" => {
            let mins = parse_interval_minutes(meta).unwrap_or(60);
            if mins >= 60 && mins.is_multiple_of(60) {
                format!("매 {}시간", mins / 60)
            } else {
                format!("매 {mins}분")
            }
        }
        "custom" => meta
            .get("cron")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("직접 입력")
            .to_string(),
        "first_chat" => "첫 대화 시".to_string(),
        _ => "수동만".to_string(),
    }
}

/// Selects which due occurrence slots should trigger while preventing missed-burst replay unless `missed_policy == "catch_up"`.
pub fn select_due_slots(
    occurrences_in_window: &[i64],
    now_ms: i64,
    missed_policy: &str,
    max_catch_up: usize,
) -> Vec<i64> {
    if occurrences_in_window.is_empty() {
        return Vec::new();
    }
    match missed_policy.trim().to_ascii_lowercase().as_str() {
        "catch_up" => {
            let cap = max_catch_up.clamp(1, MAX_CATCH_UP_SLOTS);
            let start = occurrences_in_window.len().saturating_sub(cap);
            occurrences_in_window[start..].to_vec()
        }
        "run_once" => occurrences_in_window.last().copied().into_iter().collect(),
        _ => {
            let latest = *occurrences_in_window.last().expect("non-empty");
            if now_ms.saturating_sub(latest) <= DEFAULT_MISSED_GRACE_MS {
                vec![latest]
            } else {
                Vec::new()
            }
        }
    }
}

fn map_run_state_to_calendar_status(state: &str) -> &'static str {
    match state.trim().to_ascii_uppercase().as_str() {
        "PRECHECK" | "RUNNING" | "WAITING_APPROVAL" | "QUEUED" => "running",
        "NEEDS_YOU" => "needs_you",
        "FAILED" | "CANCELLED" | "ESTOPPED" | "ERROR" => "failed",
        _ => "completed",
    }
}

fn routine_title(routine: &Value) -> String {
    routine
        .get("meta")
        .and_then(|m| m.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| routine.get("routineId").and_then(Value::as_str))
        .unwrap_or("Routine")
        .to_string()
}

/// Parameters for building a schedule calendar payload.
#[derive(Debug, Clone, Copy)]
pub struct ScheduleCalendarQuery {
    pub start_ms: i64,
    pub end_ms: i64,
    pub tz_offset_minutes: i32,
    pub upcoming_limit: usize,
    pub now_ms: i64,
}

/// Builds the complete JSON response payload for `GET /api/schedules/calendar`.
pub(crate) fn build_schedule_calendar(
    db: &DeskDb,
    query: ScheduleCalendarQuery,
    scope: &crate::approved_recall::RecallProjectScope,
) -> Result<Value, DbError> {
    let allowed = scope.allowed_in(db)?;
    let mut routines_raw = db.list_all_bot_routines()?;
    crate::mobile_project_scope::retain_rows_in_scope(db, scope, &mut routines_raw)?;
    let historical_runs = db.list_all_bot_routine_runs_in_projects(
        query.start_ms,
        query.end_ms,
        allowed.as_deref(),
        500,
    )?;
    let active_runs = db.list_active_bot_routine_runs(allowed.as_deref())?;

    let mut routine_index: HashMap<(String, String), (String, String)> = HashMap::new();
    let mut routine_items = Vec::with_capacity(routines_raw.len());

    let mut occurrences: Vec<(i64, String, Value)> = Vec::new();
    let mut historical_slots: Vec<(String, String, i64)> = Vec::new();

    for routine in &routines_raw {
        let bot_id = routine
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let routine_id = routine
            .get("routineId")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
        let title = routine_title(routine);
        let summary = format_schedule_summary(&meta);
        routine_index.insert(
            (bot_id.clone(), routine_id.clone()),
            (title.clone(), summary.clone()),
        );
    }

    for run in &historical_runs {
        let run_id = run.get("runId").and_then(Value::as_str).unwrap_or_default();
        let bot_id = run.get("botId").and_then(Value::as_str).unwrap_or_default();
        let bot_name = run.get("botName").and_then(Value::as_str).unwrap_or(bot_id);
        let bot_avatar_key = run.get("botAvatarKey").cloned().unwrap_or(Value::Null);
        let routine_id = run
            .get("routineId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let created_at = run.get("createdAt").and_then(Value::as_i64).unwrap_or(0);
        let state = run
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("COMPLETED");
        let status = map_run_state_to_calendar_status(state);
        let (title, summary) = routine_index
            .get(&(bot_id.to_string(), routine_id.to_string()))
            .cloned()
            .unwrap_or_else(|| (routine_id.to_string(), String::new()));

        historical_slots.push((bot_id.to_string(), routine_id.to_string(), created_at));
        occurrences.push((
            created_at,
            routine_id.to_string(),
            json!({
                "id": format!("run:{run_id}"),
                "routineId": routine_id,
                "botId": bot_id,
                "botName": bot_name,
                "botAvatarKey": bot_avatar_key,
                "title": title,
                "scheduledAtMs": created_at,
                "status": status,
                "runId": run_id,
                "scheduleSummary": summary,
            }),
        ));
    }

    let projection_start = query.start_ms.max(query.now_ms);
    let mut upcoming_projected: Vec<(i64, String, Value)> = Vec::new();
    let upcoming_end = query.now_ms.saturating_add(UPCOMING_LOOKAHEAD_MS);

    for routine in &routines_raw {
        let bot_id = routine
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let bot_name = routine
            .get("botName")
            .and_then(Value::as_str)
            .unwrap_or(bot_id);
        let bot_avatar_key = routine.get("botAvatarKey").cloned().unwrap_or(Value::Null);
        let routine_id = routine
            .get("routineId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let paused = routine
            .get("paused")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let state = routine
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or(if paused { "paused" } else { "enabled" });
        let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
        let title = routine_title(routine);
        let schedule_mode = resolve_schedule_mode(&meta);
        let cron_val = meta
            .get("cron")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_string()))
            .unwrap_or(Value::Null);
        let schedule_summary = format_schedule_summary(&meta);
        let routine_tz_rule = routine_timezone_rule(&meta);
        let routine_tz = meta
            .get("timezone")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| {
                if routine_tz_rule == af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL {
                    let at_utc =
                        DateTime::from_timestamp_millis(query.now_ms).unwrap_or_else(Utc::now);
                    CronTimezone::resolve_local(None)
                        .map(|tz| tz.display_label(at_utc))
                        .unwrap_or_else(|| {
                            timezone_label_for_offset(ROUTINE_EXECUTION_FALLBACK_MINUTES)
                        })
                } else {
                    timezone_label_for_offset(ROUTINE_EXECUTION_FALLBACK_MINUTES)
                }
            });

        let next_run_at_ms = if paused {
            None
        } else {
            expand_routine_occurrences(
                &meta,
                query.now_ms.saturating_add(1),
                query.now_ms.saturating_add(NEXT_RUN_LOOKAHEAD_MS),
                ROUTINE_EXECUTION_FALLBACK_MINUTES,
                1,
            )
            .into_iter()
            .next()
        };

        let bot_exec_mode = routine
            .get("botExecutionMode")
            .and_then(Value::as_str)
            .unwrap_or("single_pass");
        let deep_drill = routine
            .get("deepDrill")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                if let Some(explicit) = meta.get("deepDrill").and_then(Value::as_bool) {
                    explicit
                } else if let Some(mode) = meta.get("executionMode").and_then(Value::as_str) {
                    mode.eq_ignore_ascii_case("rewrite_and_execute")
                } else {
                    bot_exec_mode == "rewrite_and_execute"
                }
            });
        let prompt_md = meta
            .get("promptMd")
            .or_else(|| meta.get("prompt_md"))
            .or_else(|| meta.get("prompt"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_string()))
            .unwrap_or(Value::Null);
        let time_of_day = meta
            .get("timeOfDay")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| Value::String(s.to_string()))
            .unwrap_or(Value::Null);
        let days_of_week = meta.get("daysOfWeek").cloned().unwrap_or(Value::Null);
        let day_of_month = meta.get("dayOfMonth").cloned().unwrap_or(Value::Null);

        routine_items.push(json!({
            "routineId": routine_id,
            "botId": bot_id,
            "botName": bot_name,
            "botAvatarKey": bot_avatar_key,
            "title": title,
            "promptMd": prompt_md,
            "scheduleMode": schedule_mode,
            "timeOfDay": time_of_day,
            "daysOfWeek": days_of_week,
            "dayOfMonth": day_of_month,
            "cron": cron_val,
            "scheduleSummary": schedule_summary,
            "timezone": routine_tz,
            "timezoneRule": routine_tz_rule,
            "paused": paused,
            "state": state,
            "deepDrill": deep_drill,
            "botExecutionMode": bot_exec_mode,
            "nextRunAtMs": next_run_at_ms,
        }));

        if projection_start <= query.end_ms {
            let slots = expand_routine_occurrences(
                &meta,
                projection_start,
                query.end_ms,
                ROUTINE_EXECUTION_FALLBACK_MINUTES,
                MAX_OCCURRENCES_PER_ROUTINE,
            );
            let occ_status = if paused { "paused" } else { "upcoming" };
            for ts in slots {
                let dup = historical_slots.iter().any(|(b, r, run_ts)| {
                    b == bot_id
                        && r == routine_id
                        && (run_ts.saturating_sub(ts)).abs() <= RUN_DEDUP_WINDOW_MS
                });
                if dup {
                    continue;
                }
                occurrences.push((
                    ts,
                    routine_id.to_string(),
                    json!({
                        "id": format!("occ:{routine_id}:{ts}"),
                        "routineId": routine_id,
                        "botId": bot_id,
                        "botName": bot_name,
                        "botAvatarKey": bot_avatar_key,
                        "title": title,
                        "scheduledAtMs": ts,
                        "status": occ_status,
                        "runId": Value::Null,
                        "scheduleSummary": schedule_summary,
                    }),
                ));
            }
        }

        if !paused {
            let per_routine_cap = query.upcoming_limit.clamp(1, 50);
            let future_slots = expand_routine_occurrences(
                &meta,
                query.now_ms.saturating_add(1),
                upcoming_end,
                ROUTINE_EXECUTION_FALLBACK_MINUTES,
                per_routine_cap,
            );
            for ts in future_slots {
                upcoming_projected.push((
                    ts,
                    routine_id.to_string(),
                    json!({
                        "routineId": routine_id,
                        "botId": bot_id,
                        "botName": bot_name,
                        "botAvatarKey": bot_avatar_key,
                        "title": title,
                        "scheduledAtMs": ts,
                        "status": "upcoming",
                        "scheduleSummary": schedule_summary,
                    }),
                ));
            }
        }
    }

    occurrences.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    let sorted_occurrences: Vec<Value> = occurrences.into_iter().map(|(_, _, v)| v).collect();

    upcoming_projected.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    let mut upcoming: Vec<Value> = Vec::with_capacity(query.upcoming_limit);
    for run in active_runs {
        if upcoming.len() >= query.upcoming_limit {
            break;
        }
        let bot_id = run.get("botId").and_then(Value::as_str).unwrap_or_default();
        let bot_name = run.get("botName").and_then(Value::as_str).unwrap_or(bot_id);
        let bot_avatar_key = run.get("botAvatarKey").cloned().unwrap_or(Value::Null);
        let routine_id = run
            .get("routineId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let created_at = run
            .get("createdAt")
            .and_then(Value::as_i64)
            .unwrap_or(query.now_ms);
        let (title, summary) = routine_index
            .get(&(bot_id.to_string(), routine_id.to_string()))
            .cloned()
            .unwrap_or_else(|| (routine_id.to_string(), String::new()));
        upcoming.push(json!({
            "routineId": routine_id,
            "botId": bot_id,
            "botName": bot_name,
            "botAvatarKey": bot_avatar_key,
            "title": title,
            "scheduledAtMs": created_at,
            "status": "running",
            "scheduleSummary": summary,
        }));
    }
    for (_, _, item) in upcoming_projected {
        if upcoming.len() >= query.upcoming_limit {
            break;
        }
        upcoming.push(item);
    }

    Ok(json!({
        "timezone": timezone_label_for_offset(query.tz_offset_minutes),
        "startMs": query.start_ms,
        "endMs": query.end_ms,
        "routines": routine_items,
        "occurrences": sorted_occurrences,
        "upcoming": upcoming,
    }))
}

/// Handles `GET /api/schedules/calendar` behind the standard API authentication gate.
pub async fn handle_calendar_route(
    method: &Method,
    ctx: &RouteRequest<'_>,
    read_scope: &(dyn Fn() -> crate::approved_recall::RecallProjectScope + Sync),
) -> Option<Response<Full<Bytes>>> {
    if *method != Method::GET {
        return None;
    }
    let q = parse_query_map(ctx.raw_query);
    let now_ms = now_millis();
    let tz_offset_minutes = q
        .get("tzOffsetMinutes")
        .and_then(|v| v.parse::<i32>().ok())
        .unwrap_or(0)
        .clamp(-720, 840);
    let default_start_ms = {
        let offset = resolve_timezone_offset(None, tz_offset_minutes);
        Utc::now()
            .with_timezone(&offset)
            .date_naive()
            .and_hms_opt(0, 0, 0)
            .and_then(|dt| offset.from_local_datetime(&dt).single())
            .map(|dt| dt.timestamp_millis())
            .unwrap_or(now_ms)
    };
    let start_ms = q
        .get("startMs")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or(default_start_ms);
    let raw_end_ms = q
        .get("endMs")
        .and_then(|v| v.parse::<i64>().ok())
        .unwrap_or_else(|| start_ms.saturating_add(DEFAULT_CALENDAR_WINDOW_MS));
    let end_ms = if raw_end_ms <= start_ms {
        start_ms.saturating_add(DEFAULT_CALENDAR_WINDOW_MS)
    } else {
        raw_end_ms.min(start_ms.saturating_add(MAX_CALENDAR_WINDOW_MS))
    };
    let upcoming_limit = q
        .get("upcomingLimit")
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(20)
        .clamp(1, 100);

    let query = ScheduleCalendarQuery {
        start_ms,
        end_ms,
        tz_offset_minutes,
        upcoming_limit,
        now_ms,
    };
    let scope = read_scope();
    let res = run_db(ctx.db, move |db| build_schedule_calendar(db, query, &scope)).await;
    Some(match res {
        Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
        Err(err) => ctx.db_error(err),
    })
}

/// Parses a Korean or English natural-language schedule sentence into structured routine fields.
pub fn parse_natural_language_schedule(
    raw_text: &str,
    tz_offset_minutes: i32,
    now_ms: i64,
) -> Result<Value, String> {
    let text = raw_text.trim();
    let clock = extract_clock_time(text, &text.to_ascii_lowercase());
    let mut parsed = read_schedule_words(text, tz_offset_minutes, now_ms, clock)?;
    if parsed["relativeMinutes"].is_null() {
        revise_from_edge_words(text, &mut parsed, clock)
            .map_err(|reason| reason.message().to_string())?;
    }
    Ok(parsed)
}

pub fn read_repeating_schedule(text: &str, timezone: &str) -> Result<Value, ScheduleQuestion> {
    let text = schedule_text::with_numeric_counts(text.trim());
    let clocks = schedule_text::stated_clocks(&text);
    let clock = clocks.iter().find_map(|clock| *clock);
    let mut parsed =
        read_schedule_words(&text, 0, 0, clock).map_err(|_| ScheduleQuestion::MissingCycle)?;
    if !parsed["relativeMinutes"].is_null() {
        return Err(ScheduleQuestion::OneTime);
    }
    revise_from_edge_words(&text, &mut parsed, clock).map_err(|reason| match reason {
        Unreadable::OneTime => ScheduleQuestion::OneTime,
        Unreadable::CountPerPeriod => ScheduleQuestion::MissingWeekday,
        _ => ScheduleQuestion::UnsupportedCycle,
    })?;
    let named = schedule_text::named_cycle(&text);
    let mode = parsed["scheduleMode"].as_str().unwrap_or_default();
    if mode == "daily" && !named.day {
        return Err(if named.once {
            ScheduleQuestion::OneTime
        } else {
            ScheduleQuestion::MissingCycle
        });
    }
    if mode == "weekly" && parsed["daysOfWeek"] == json!([1]) && !named.monday {
        return Err(ScheduleQuestion::MissingWeekday);
    }
    if mode == "monthly" && parsed["dayOfMonth"] == 1 && !named.first_day {
        return Err(ScheduleQuestion::MissingDay);
    }
    let steps_through_the_day =
        mode == "custom" && parsed["cron"].as_str().is_some_and(runs_without_a_clock);
    match (steps_through_the_day, clocks.as_slice()) {
        (true, []) => {}
        (false, [Some(_)]) if !named.hourly => {}
        (false, []) => return Err(ScheduleQuestion::MissingTime),
        _ => return Err(ScheduleQuestion::UnsupportedCycle),
    }
    let mut schedule =
        json!({ "scheduleMode": mode, "timezone": timezone, "timezoneRule": "local" });
    match mode {
        "custom" => match parsed["cron"].as_str().and_then(uneven_interval_minutes) {
            Some(minutes) => {
                schedule["scheduleMode"] = json!("interval");
                schedule["intervalMinutes"] = json!(minutes);
            }
            None => schedule["cron"] = parsed["cron"].clone(),
        },
        "weekly" => {
            schedule["timeOfDay"] = parsed["timeOfDay"].clone();
            schedule["daysOfWeek"] = parse_days_of_week(&parsed)
                .iter()
                .map(ToString::to_string)
                .collect();
        }
        "monthly" => {
            schedule["timeOfDay"] = parsed["timeOfDay"].clone();
            schedule["dayOfMonth"] = parsed["dayOfMonth"].clone();
        }
        _ => schedule["timeOfDay"] = parsed["timeOfDay"].clone(),
    }
    Ok(schedule)
}

fn runs_without_a_clock(cron: &str) -> bool {
    let fields: Vec<&str> = cron.split_whitespace().collect();
    matches!(fields.as_slice(), [_, _, "*", "*", _])
}

fn uneven_interval_minutes(cron: &str) -> Option<u32> {
    let fields: Vec<&str> = cron.split_whitespace().collect();
    let step = |field: &str| field.strip_prefix("*/")?.parse::<u32>().ok();
    match fields.as_slice() {
        [minute, "*", "*", "*", "*"] => step(minute).filter(|every| 60 % every != 0),
        ["0", hour, "*", "*", "*"] => step(hour)
            .filter(|every| 24 % every != 0)
            .map(|every| every * 60),
        _ => None,
    }
}

fn revise_from_edge_words(
    text: &str,
    parsed: &mut Value,
    clock: Option<(u32, u32)>,
) -> Result<(), Unreadable> {
    let fell_back = clock.is_none() && parsed["scheduleMode"] == "daily";
    let already_monthly = parsed["scheduleMode"] == "monthly";
    let Some(revision) = schedule_text::revise(text, clock.is_some(), fell_back, already_monthly)?
    else {
        return Ok(());
    };
    let (hour, minute) = clock.unwrap_or((9, 0));
    let mut time_of_day = json!(format!("{hour:02}:{minute:02}"));
    let mut days_of_week = Value::Null;
    let mut day_of_month = Value::Null;
    let mut summary = None;
    let (mode, cron) = match revision.change {
        Change::Weekly(days) => {
            let weekdays = days == [1, 2, 3, 4, 5];
            days_of_week = json!(days);
            if weekdays {
                ("weekdays", format!("{minute} {hour} * * 1-5"))
            } else {
                (
                    "weekly",
                    format!("{minute} {hour} * * {}", day_field(&days)),
                )
            }
        }
        Change::Monthly(days) => match days.as_slice() {
            [day] => {
                day_of_month = json!(day);
                ("monthly", format!("{minute} {hour} {day} * *"))
            }
            _ => {
                let labels: Vec<String> = days.iter().map(ToString::to_string).collect();
                summary = Some(format!("매월 {}일 {hour:02}:{minute:02}", labels.join("·")));
                time_of_day = Value::Null;
                (
                    "custom",
                    format!("{minute} {hour} {} * *", day_field(&days)),
                )
            }
        },
        Change::Yearly { month, day } => {
            summary = Some(format!("매년 {month}월 {day}일 {hour:02}:{minute:02}"));
            time_of_day = Value::Null;
            ("custom", format!("{minute} {hour} {day} {month} *"))
        }
        Change::Interval { minute, hour, days } => {
            time_of_day = Value::Null;
            let week = days.map_or_else(|| "*".to_string(), |days| day_field(&days));
            ("custom", format!("{minute} {hour} * * {week}"))
        }
    };
    if parsed["cron"] == cron.as_str() {
        return Ok(());
    }
    let meta = json!({
        "scheduleMode": mode,
        "timeOfDay": time_of_day,
        "daysOfWeek": days_of_week,
        "dayOfMonth": day_of_month,
        "cron": cron,
        "timezone": parsed["timezone"],
        "deepDrill": parsed["deepDrill"],
    });
    let (title, prompt_md) = derive_title_and_prompt(text, &revision.task);
    parsed["title"] = json!(title);
    parsed["promptMd"] = json!(prompt_md);
    parsed["scheduleSummary"] = json!(summary.unwrap_or_else(|| format_schedule_summary(&meta)));
    parsed["scheduleMode"] = json!(mode);
    parsed["timeOfDay"] = time_of_day;
    parsed["daysOfWeek"] = days_of_week;
    parsed["dayOfMonth"] = day_of_month;
    parsed["cron"] = json!(cron);
    Ok(())
}

fn day_field(days: &[u32]) -> String {
    days.iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join(",")
}

fn read_schedule_words(
    raw_text: &str,
    tz_offset_minutes: i32,
    now_ms: i64,
    clock: Option<(u32, u32)>,
) -> Result<Value, String> {
    let text = raw_text.trim();
    if text.is_empty() {
        return Err("스케줄 내용을 입력해 주세요.".to_string());
    }
    if text.len() > MAX_SCHEDULE_PARSE_TEXT_BYTES {
        return Err("스케줄 문장이 너무 깁니다. 4,096바이트 이내로 입력해 주세요.".to_string());
    }
    let lower = text.to_ascii_lowercase();
    let deep_drill = contains_deep_drill_keyword(text, &lower);
    let timezone = timezone_label_for_offset(tz_offset_minutes);

    if let Some((delta_minutes, cleaned_suffix)) = parse_relative_delay(text, &lower) {
        let offset = resolve_timezone_offset(None, tz_offset_minutes);
        let target_ms = now_ms.saturating_add(delta_minutes.saturating_mul(60_000));
        let target_dt = DateTime::<Utc>::from_timestamp_millis(target_ms)
            .unwrap_or_else(Utc::now)
            .with_timezone(&offset);
        let hour = target_dt.hour();
        let minute = target_dt.minute();
        let time_of_day = format!("{hour:02}:{minute:02}");
        let cron = format!("{minute} {hour} * * *");
        let meta = json!({
            "scheduleMode": "daily",
            "timeOfDay": time_of_day,
            "cron": cron,
            "timezone": timezone,
            "deepDrill": deep_drill,
        });
        let (title, prompt_md) = derive_title_and_prompt(text, &cleaned_suffix);
        return Ok(json!({
            "title": title,
            "promptMd": prompt_md,
            "scheduleMode": "daily",
            "timeOfDay": time_of_day,
            "daysOfWeek": Value::Null,
            "dayOfMonth": Value::Null,
            "cron": cron,
            "timezone": timezone,
            "deepDrill": deep_drill,
            "scheduleSummary": format_schedule_summary(&meta),
            "relativeMinutes": delta_minutes,
        }));
    }

    if let Some((cron, cleaned_suffix)) = parse_interval_expression(text, &lower) {
        let meta = json!({
            "scheduleMode": "custom",
            "cron": cron,
            "timezone": timezone,
            "deepDrill": deep_drill,
        });
        let (title, prompt_md) = derive_title_and_prompt(text, &cleaned_suffix);
        return Ok(json!({
            "title": title,
            "promptMd": prompt_md,
            "scheduleMode": "custom",
            "timeOfDay": Value::Null,
            "daysOfWeek": Value::Null,
            "dayOfMonth": Value::Null,
            "cron": cron,
            "timezone": timezone,
            "deepDrill": deep_drill,
            "scheduleSummary": format_schedule_summary(&meta),
            "relativeMinutes": Value::Null,
        }));
    }

    let (hour, minute) = clock.unwrap_or((9, 0));
    let time_of_day = format!("{hour:02}:{minute:02}");

    let (schedule_mode, days_of_week, day_of_month, cron) =
        if let Some(dom) = extract_monthly_day(text, &lower) {
            (
                "monthly",
                Value::Null,
                json!(dom),
                format!("{minute} {hour} {dom} * *"),
            )
        } else if text.contains("평일") || text.contains("주중") || lower.contains("weekday") {
            (
                "weekdays",
                json!([1, 2, 3, 4, 5]),
                Value::Null,
                format!("{minute} {hour} * * 1-5"),
            )
        } else if let Some(days) = extract_weekly_days(text, &lower) {
            let csv = days
                .iter()
                .map(|d| d.to_string())
                .collect::<Vec<_>>()
                .join(",");
            (
                "weekly",
                json!(days),
                Value::Null,
                format!("{minute} {hour} * * {csv}"),
            )
        } else {
            (
                "daily",
                Value::Null,
                Value::Null,
                format!("{minute} {hour} * * *"),
            )
        };

    let meta = json!({
        "scheduleMode": schedule_mode,
        "timeOfDay": time_of_day,
        "daysOfWeek": days_of_week,
        "dayOfMonth": day_of_month,
        "cron": cron,
        "timezone": timezone,
        "deepDrill": deep_drill,
    });
    let cleaned = strip_leading_schedule_tokens(text);
    let (title, prompt_md) = derive_title_and_prompt(text, &cleaned);
    Ok(json!({
        "title": title,
        "promptMd": prompt_md,
        "scheduleMode": schedule_mode,
        "timeOfDay": time_of_day,
        "daysOfWeek": days_of_week,
        "dayOfMonth": day_of_month,
        "cron": cron,
        "timezone": timezone,
        "deepDrill": deep_drill,
        "scheduleSummary": format_schedule_summary(&meta),
        "relativeMinutes": Value::Null,
    }))
}

fn contains_deep_drill_keyword(text: &str, lower: &str) -> bool {
    text.contains("딥드릴")
        || text.contains("딥 드릴")
        || text.contains("심화 분석")
        || text.contains("심층 분석")
        || text.contains("심층 비교")
        || lower.contains("deep drill")
        || lower.contains("deep-drill")
        || lower.contains("rewrite_and_execute")
}

fn parse_relative_delay(text: &str, lower: &str) -> Option<(i64, String)> {
    for suffix in ["분 뒤", "분뒤", "분 후", "분후"] {
        if let Some(pos) = text.find(suffix)
            && let Some((num, num_start)) = trailing_u32_before(&text[..pos])
            && (1..=1440).contains(&num)
        {
            let rest = format!("{}{}", &text[..num_start], &text[pos + suffix.len()..]);
            return Some((i64::from(num), strip_leading_particles(&rest)));
        }
    }
    for suffix in ["시간 뒤", "시간뒤", "시간 후", "시간후"] {
        if let Some(pos) = text.find(suffix)
            && let Some((num, num_start)) = trailing_u32_before(&text[..pos])
            && (1..=24).contains(&num)
        {
            let rest = format!("{}{}", &text[..num_start], &text[pos + suffix.len()..]);
            return Some((i64::from(num) * 60, strip_leading_particles(&rest)));
        }
    }
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    for idx in 0..tokens.len().saturating_sub(2) {
        if tokens[idx] == "in"
            && let Ok(num) = tokens[idx + 1].parse::<u32>()
        {
            let unit = tokens[idx + 2].trim_matches(|c: char| !c.is_ascii_alphabetic());
            if matches!(unit, "min" | "mins" | "minute" | "minutes") && (1..=1440).contains(&num) {
                return Some((i64::from(num), strip_leading_schedule_tokens(text)));
            }
            if matches!(unit, "hr" | "hrs" | "hour" | "hours") && (1..=24).contains(&num) {
                return Some((i64::from(num) * 60, strip_leading_schedule_tokens(text)));
            }
        }
    }
    None
}

fn parse_interval_expression(text: &str, lower: &str) -> Option<(String, String)> {
    for suffix in ["분마다", "분 마다"] {
        if let Some(pos) = text.find(suffix)
            && let Some((num, num_start)) = trailing_u32_before(&text[..pos])
            && (1..=59).contains(&num)
        {
            let rest = format!("{}{}", &text[..num_start], &text[pos + suffix.len()..]);
            return Some((format!("*/{num} * * * *"), strip_leading_particles(&rest)));
        }
    }
    for suffix in ["시간마다", "시간 마다"] {
        if let Some(pos) = text.find(suffix)
            && let Some((num, num_start)) = trailing_u32_before(&text[..pos])
            && (1..=23).contains(&num)
        {
            let rest = format!("{}{}", &text[..num_start], &text[pos + suffix.len()..]);
            return Some((format!("0 */{num} * * *"), strip_leading_particles(&rest)));
        }
    }
    let tokens: Vec<&str> = lower.split_whitespace().collect();
    for idx in 0..tokens.len().saturating_sub(2) {
        if tokens[idx] == "every"
            && let Ok(num) = tokens[idx + 1].parse::<u32>()
        {
            let unit = tokens[idx + 2].trim_matches(|c: char| !c.is_ascii_alphabetic());
            if matches!(unit, "min" | "mins" | "minute" | "minutes") && (1..=59).contains(&num) {
                return Some((
                    format!("*/{num} * * * *"),
                    strip_leading_schedule_tokens(text),
                ));
            }
            if matches!(unit, "hr" | "hrs" | "hour" | "hours") && (1..=23).contains(&num) {
                return Some((
                    format!("0 */{num} * * *"),
                    strip_leading_schedule_tokens(text),
                ));
            }
        }
    }
    None
}

fn trailing_u32_before(prefix: &str) -> Option<(u32, usize)> {
    let trimmed = prefix.trim_end();
    let mut digit_start = trimmed.len();
    for (idx, ch) in trimmed.char_indices().rev() {
        if ch.is_ascii_digit() {
            digit_start = idx;
        } else {
            break;
        }
    }
    if digit_start == trimmed.len() {
        return None;
    }
    let num = trimmed[digit_start..].parse::<u32>().ok()?;
    Some((num, digit_start))
}

fn extract_clock_time(text: &str, lower: &str) -> Option<(u32, u32)> {
    let has_pm = text.contains("오후")
        || text.contains("저녁")
        || text.contains("밤")
        || lower.contains(" pm")
        || lower.ends_with("pm");
    let has_am = text.contains("오전")
        || text.contains("새벽")
        || text.contains("아침")
        || lower.contains(" am")
        || lower.ends_with("am");

    for token in text.split_whitespace() {
        let cleaned = token.trim_matches(|c: char| !c.is_ascii_digit() && c != ':');
        if let Some((h_raw, m_raw)) = cleaned.split_once(':')
            && let (Ok(mut h), Ok(m)) = (h_raw.parse::<u32>(), m_raw.parse::<u32>())
            && h <= 23
            && m <= 59
        {
            let tok_lower = token.to_ascii_lowercase();
            let tok_pm = has_pm || tok_lower.ends_with("pm");
            let tok_am = has_am || tok_lower.ends_with("am");
            if tok_pm && (1..=11).contains(&h) {
                h += 12;
            } else if tok_am && h == 12 {
                h = 0;
            }
            return Some((h, m));
        }
    }

    for (si_pos, _) in text.match_indices('시') {
        if text[si_pos..].starts_with("시간") {
            continue;
        }
        if let Some((mut h, _)) = trailing_u32_before(&text[..si_pos])
            && h <= 23
        {
            let after_si = &text[si_pos + '시'.len_utf8()..];
            let mut minute = 0u32;
            let trimmed_after = after_si.trim_start();
            if trimmed_after.starts_with('반') {
                minute = 30;
            } else if let Some(bun_pos) = trimmed_after.find('분')
                && bun_pos <= 6
                && let Some((m, _)) = trailing_u32_before(&trimmed_after[..bun_pos])
                && m <= 59
            {
                minute = m;
            }
            if has_pm && (1..=11).contains(&h) {
                h += 12;
            } else if (has_am || text.contains("밤 12시")) && h == 12 {
                h = 0;
            }
            return Some((h, minute));
        }
    }

    let tokens: Vec<&str> = lower.split_whitespace().collect();
    for idx in 0..tokens.len() {
        let tok = tokens[idx].trim_matches(|c: char| !c.is_ascii_alphanumeric() && c != ':');
        if let Some(num_str) = tok.strip_suffix("pm").or_else(|| tok.strip_suffix("am"))
            && let Ok(mut h) = num_str.parse::<u32>()
            && (1..=12).contains(&h)
        {
            if tok.ends_with("pm") && h < 12 {
                h += 12;
            } else if tok.ends_with("am") && h == 12 {
                h = 0;
            }
            return Some((h, 0));
        }
        if idx + 1 < tokens.len()
            && matches!(
                tokens[idx + 1].trim_matches(|c: char| !c.is_ascii_alphabetic()),
                "am" | "pm"
            )
            && let Ok(mut h) = tok.parse::<u32>()
            && (1..=12).contains(&h)
        {
            if tokens[idx + 1].starts_with("pm") && h < 12 {
                h += 12;
            } else if tokens[idx + 1].starts_with("am") && h == 12 {
                h = 0;
            }
            return Some((h, 0));
        }
    }

    None
}

fn extract_monthly_day(text: &str, lower: &str) -> Option<u32> {
    for prefix in ["매월", "매달"] {
        if let Some(pos) = text.find(prefix) {
            let after = &text[pos + prefix.len()..];
            for (day_pos, _) in after.match_indices('일') {
                if let Some((day, _)) = trailing_u32_before(&after[..day_pos])
                    && (1..=31).contains(&day)
                {
                    return Some(day);
                }
            }
            return Some(1);
        }
    }
    if lower.contains("monthly") {
        for tok in lower.split_whitespace() {
            let digits = tok.trim_end_matches(|c: char| c.is_ascii_alphabetic() || c == ',');
            if let Ok(day) = digits.parse::<u32>()
                && (1..=31).contains(&day)
            {
                return Some(day);
            }
        }
        return Some(1);
    }
    None
}

fn extract_weekly_days(text: &str, lower: &str) -> Option<Vec<u32>> {
    let mut days = Vec::new();
    let ko_map = [
        ("일요일", 0u32),
        ("월요일", 1),
        ("화요일", 2),
        ("수요일", 3),
        ("목요일", 4),
        ("금요일", 5),
        ("토요일", 6),
    ];
    for (name, num) in ko_map {
        if text.contains(name) && !days.contains(&num) {
            days.push(num);
        }
    }
    if let Some(pos) = text.find("매주") {
        let after = text[pos + "매주".len()..].trim_start();
        let first_chunk = after.split_whitespace().next().unwrap_or("");
        for part in first_chunk.split([',', '/', '·']) {
            let p = part.trim_end_matches("요일");
            let mapped = match p {
                "일" => Some(0u32),
                "월" => Some(1),
                "화" => Some(2),
                "수" => Some(3),
                "목" => Some(4),
                "금" => Some(5),
                "토" => Some(6),
                _ => None,
            };
            if let Some(num) = mapped
                && !days.contains(&num)
            {
                days.push(num);
            }
        }
        if days.is_empty() {
            days.push(1);
        }
    }
    let en_map = [
        ("sunday", 0u32),
        ("monday", 1),
        ("tuesday", 2),
        ("wednesday", 3),
        ("thursday", 4),
        ("friday", 5),
        ("saturday", 6),
    ];
    for (name, num) in en_map {
        if lower.contains(name) && !days.contains(&num) {
            days.push(num);
        }
    }
    if days.is_empty() {
        None
    } else {
        days.sort_unstable();
        Some(days)
    }
}

fn strip_leading_particles(raw: &str) -> String {
    let trimmed = raw.trim();
    let stripped = trimmed
        .strip_prefix("에 ")
        .or_else(|| trimmed.strip_prefix("부터 "))
        .or_else(|| trimmed.strip_prefix("으로 "))
        .or_else(|| trimmed.strip_prefix("로 "))
        .unwrap_or(trimmed);
    stripped.trim().to_string()
}

fn strip_leading_schedule_tokens(text: &str) -> String {
    let mut kept = Vec::new();
    let mut dropping = true;
    for tok in text.split_whitespace() {
        let lower = tok.to_ascii_lowercase();
        let is_sched_tok = matches!(
            tok,
            "매일"
                | "평일"
                | "주중"
                | "매주"
                | "매월"
                | "매달"
                | "오전"
                | "오후"
                | "저녁"
                | "밤"
                | "새벽"
                | "아침"
                | "반"
                | "반에"
        ) || matches!(
            lower.as_str(),
            "every" | "daily" | "weekday" | "weekdays" | "weekly" | "monthly" | "at" | "am" | "pm"
        ) || tok.ends_with("요일")
            || tok.ends_with("요일에")
            || tok.ends_with('시')
            || tok.ends_with("시에")
            || tok.ends_with('분')
            || tok.ends_with("분에")
            || tok.ends_with("일")
            || tok.ends_with("일에")
            || tok.contains(':')
            || tok
                .split([',', '/', '·'])
                .all(|p| matches!(p, "월" | "화" | "수" | "목" | "금" | "토" | "일"));
        if dropping && is_sched_tok {
            continue;
        }
        dropping = false;
        kept.push(tok);
    }
    strip_leading_particles(&kept.join(" "))
}

fn derive_title_and_prompt(original: &str, cleaned: &str) -> (String, String) {
    let base = if cleaned.chars().count() >= 4 {
        cleaned.trim()
    } else {
        original.trim()
    };
    let title: String = base.chars().take(60).collect();
    let prompt_md = original.trim().to_string();
    (title, prompt_md)
}

fn valid_preview_schedule(meta: &Value) -> bool {
    let Some(fields) = meta.as_object() else {
        return false;
    };
    if meta["timezoneRule"] != "local" {
        return false;
    }
    let valid_time = || {
        meta["timeOfDay"].as_str().is_some_and(|time| {
            time.len() == 5
                && time.as_bytes()[2] == b':'
                && time
                    .bytes()
                    .enumerate()
                    .all(|(i, b)| i == 2 || b.is_ascii_digit())
                && parse_time_of_day(Some(time)).is_some()
        })
    };
    match meta["scheduleMode"].as_str() {
        Some("daily" | "weekdays") => fields.len() == 4 && valid_time(),
        Some("weekly") => {
            fields.len() == 5
                && valid_time()
                && meta["daysOfWeek"].as_array().is_some_and(|days| {
                    (1..=7).contains(&days.len())
                        && days.iter().all(|day| {
                            matches!(
                                day.as_str(),
                                Some(
                                    "mon"
                                        | "tue"
                                        | "wed"
                                        | "thu"
                                        | "fri"
                                        | "sat"
                                        | "sun"
                                        | "0"
                                        | "1"
                                        | "2"
                                        | "3"
                                        | "4"
                                        | "5"
                                        | "6"
                                )
                            )
                        })
                })
        }
        Some("monthly") => {
            fields.len() == 5 && valid_time() && matches!(meta["dayOfMonth"].as_u64(), Some(1..=31))
        }
        Some("interval") => {
            fields.len() == 4
                && (matches!(meta["intervalMinutes"].as_u64(), Some(1..=1440))
                    || matches!(meta["intervalHours"].as_u64(), Some(1..=24)))
        }
        Some("custom") => {
            fields.len() == 4
                && meta["cron"]
                    .as_str()
                    .is_some_and(|cron| cron.len() <= 120 && ParsedCron::parse(cron).is_ok())
        }
        _ => false,
    }
}

pub fn preview_schedule_occurrences(
    meta: &Value,
    now_ms: i64,
) -> Result<Vec<i64>, (&'static str, &'static str)> {
    let timezone = meta["timezone"]
        .as_str()
        .filter(|tz| !tz.is_empty() && tz.len() <= 64 && tz.trim() == *tz);
    if !matches!(
        timezone.and_then(|tz| CronTimezone::resolve_local(Some(tz))),
        Some(CronTimezone::Iana(_))
    ) {
        return Err((
            "invalid_timezone",
            crate::timezone::INVALID_TIMEZONE_MESSAGE,
        ));
    }
    if !valid_preview_schedule(meta) {
        return Err(("invalid_schedule", "예약 방식과 시간을 확인해 주세요."));
    }
    const THREE_LEAP_DAYS_WINDOW_MS: i64 = 16 * 366 * 86_400_000;
    Ok(expand_routine_occurrences(
        meta,
        now_ms.saturating_add(1),
        now_ms.saturating_add(THREE_LEAP_DAYS_WINDOW_MS),
        0,
        3,
    ))
}

pub fn handle_preview_schedule_route(
    method: &Method,
    ctx: &RouteRequest<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method != Method::POST {
        return None;
    }
    let meta = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return Some(*r),
    };
    Some(match preview_schedule_occurrences(&meta, now_millis()) {
        Ok(runs) => json_response_opts(
            StatusCode::OK,
            &json!({"timezone":meta["timezone"],"timezoneRule":"local","nextRunsMs":runs}),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err((code, message)) => json_error_opts(
            StatusCode::BAD_REQUEST,
            code,
            message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    })
}

/// Handles `POST /api/schedules/parse` to convert a natural-language schedule sentence into routine fields.
pub async fn handle_parse_schedule_route(
    method: &Method,
    ctx: &RouteRequest<'_>,
) -> Option<Response<Full<Bytes>>> {
    if *method != Method::POST {
        return None;
    }
    let body = match ctx.parse_json() {
        Ok(v) => v,
        Err(r) => return Some(*r),
    };
    let text = body
        .get("text")
        .or_else(|| body.get("input"))
        .and_then(Value::as_str)
        .unwrap_or_default();
    let tz_offset_minutes = body
        .get("tzOffsetMinutes")
        .and_then(Value::as_i64)
        .map(|v| v.clamp(-720, 840) as i32)
        .unwrap_or(540);
    let now_ms = body
        .get("nowMs")
        .and_then(Value::as_i64)
        .unwrap_or_else(now_millis);
    Some(
        match parse_natural_language_schedule(text, tz_offset_minutes, now_ms) {
            Ok(parsed) => json_response_opts(StatusCode::OK, &parsed, ctx.csp_host, ctx.skip_csp),
            Err(msg) => json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_schedule_text",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            ),
        },
    )
}

/// Tracks per-routine dispatch cursors across background scheduler ticks.
#[derive(Debug, Clone)]
pub struct RoutineSchedulerState {
    pub last_tick_ms: i64,
    pub last_dispatched_slot_ms: HashMap<(String, String), i64>,
    pub host_mode: crate::config::HostMode,
}

impl Default for RoutineSchedulerState {
    fn default() -> Self {
        Self::new(0)
    }
}

impl RoutineSchedulerState {
    /// Initializes scheduler state anchored at `now_ms` so pre-existing past windows are not replayed on startup.
    pub fn new(now_ms: i64) -> Self {
        Self {
            last_tick_ms: now_ms,
            last_dispatched_slot_ms: HashMap::new(),
            host_mode: crate::config::HostMode::Normal,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingWakeClaim {
    pub schedule_version: i64,
    pub candidate_slot_ms: Option<i64>,
    pub eval_now_ms: i64,
}

/// Due routine execution slot produced by evaluating scheduler tick windows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DueRoutineSlot {
    pub bot_id: String,
    pub routine_id: String,
    pub prompt: String,
    pub slot_ms: i64,
    pub overlap_policy: String,
    pub workflow_id: Option<String>,
    pub trigger_source: String,
    pub wake_claim: Option<PendingWakeClaim>,
    pub cursor_advance: Option<af_desk_db::RoutineCursorAdvance>,
}

fn routine_queue_notify() -> &'static Notify {
    static NOTIFY: OnceLock<Notify> = OnceLock::new();
    NOTIFY.get_or_init(Notify::new)
}

fn normalize_overlap_policy(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
        Some("queue") => "queue",
        Some("run_anyway" | "allow") => "run_anyway",
        _ => "skip",
    }
}

fn extract_workflow_id(meta: &Value) -> Option<String> {
    meta.get("workflowId")
        .or_else(|| meta.get("workflow_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn extract_routine_critical(routine: &Value, meta: &Value) -> bool {
    routine
        .get("critical")
        .and_then(Value::as_bool)
        .or_else(|| meta.get("critical").and_then(Value::as_bool))
        .unwrap_or(false)
}

pub(crate) fn resolve_routine_prompt(routine_id: &str, meta: &Value) -> String {
    if let Some(prompt) = meta
        .get("promptMd")
        .or_else(|| meta.get("prompt_md"))
        .or_else(|| meta.get("prompt"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return prompt.to_string();
    }
    let title = meta
        .get("title")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let description = meta
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match (title, description) {
        (Some(t), Some(d)) => format!("{t}\n\n{d}"),
        (Some(t), None) => t.to_string(),
        (None, Some(d)) => d.to_string(),
        (None, None) => format!("Run scheduled routine {routine_id}"),
    }
}

fn collect_window_occurrences_tail(
    meta: &Value,
    start_ms: i64,
    end_ms: i64,
    fallback_tz_offset_minutes: i32,
    keep_tail: usize,
) -> (Vec<i64>, Option<i64>) {
    if end_ms < start_ms || keep_tail == 0 {
        return (Vec::new(), None);
    }
    let mut tail = Vec::new();
    let mut last_seen = None;
    let mut cur_start = start_ms;
    while cur_start <= end_ms {
        let batch = expand_routine_occurrences(
            meta,
            cur_start,
            end_ms,
            fallback_tz_offset_minutes,
            MAX_OCCURRENCES_PER_ROUTINE,
        );
        if batch.is_empty() {
            break;
        }
        let batch_len = batch.len();
        let batch_last = *batch.last().expect("non-empty");
        last_seen = Some(batch_last);
        tail.extend(batch);
        if tail.len() > keep_tail {
            let drop_n = tail.len() - keep_tail;
            tail.drain(0..drop_n);
        }
        if batch_len < MAX_OCCURRENCES_PER_ROUTINE || batch_last >= end_ms {
            break;
        }
        match batch_last.checked_add(1) {
            Some(next) => cur_start = next,
            None => break,
        }
    }
    (tail, last_seen)
}

fn is_persisted_missed_policy(missed_policy: &str) -> bool {
    matches!(
        missed_policy.trim().to_ascii_lowercase().as_str(),
        "catch_up" | "run_once"
    )
}

fn uses_persistent_routine_cursor(missed_policy: &str) -> bool {
    missed_policy
        .trim()
        .eq_ignore_ascii_case("run_once_on_wake")
        || is_persisted_missed_policy(missed_policy)
}

fn reset_all_run_once_on_wake_cursors_disabled(db: &DeskDb, now_ms: i64) {
    use af_desk_db::RoutineWakeCursorStore;
    if let Ok(routines) = db.list_all_bot_routines() {
        for routine in routines {
            if let (Some(bot_id), Some(routine_id)) = (
                routine.get("botId").and_then(Value::as_str),
                routine.get("routineId").and_then(Value::as_str),
            ) {
                let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
                let missed_policy = meta
                    .get("missedPolicy")
                    .and_then(Value::as_str)
                    .unwrap_or("skip");
                if uses_persistent_routine_cursor(missed_policy) {
                    let _ = db.load_or_init_routine_wake_cursor(
                        bot_id,
                        routine_id,
                        routine_schedule_version(&meta),
                        false,
                        now_ms,
                    );
                }
            }
        }
    }
}

pub fn restore_pending_run_once_on_wake_slot(
    db: &DeskDb,
    bot_id: &str,
    routine_id: &str,
    schedule_version: i64,
    slot_ms: i64,
    claimed_run_id: &str,
    now_ms: i64,
) -> Result<bool, DbError> {
    db.with_conn(|conn| {
        let changed = conn.execute(
            "UPDATE routine_wake_cursors \
             SET last_claimed_slot_ms = NULL, pending_slot_ms = ?4, \
                 claimed_run_id = NULL, status = 'deferred_quiet', updated_at = ?6 \
             WHERE bot_id = ?1 AND routine_id = ?2 AND schedule_version = ?3 \
               AND last_claimed_slot_ms = ?4 AND claimed_run_id = ?5",
            af_desk_db::rusqlite::params![
                bot_id,
                routine_id,
                schedule_version,
                slot_ms,
                claimed_run_id,
                now_ms
            ],
        )?;
        Ok(changed == 1)
    })
}

/// Collects due routine slots while honoring `settings.automations.enabled`.
pub fn collect_due_routine_slots_in_dir(
    db: &DeskDb,
    data_dir: &Path,
    state: &mut RoutineSchedulerState,
    now_ms: i64,
) -> Result<Vec<DueRoutineSlot>, DbError> {
    if !read_automations_enabled(&read_settings_json(data_dir)) {
        reset_all_run_once_on_wake_cursors_disabled(db, now_ms);
        state.last_tick_ms = now_ms;
        return Ok(Vec::new());
    }
    collect_due_routine_slots(db, state, now_ms)
}

/// Collects due routine slots for a single scheduler tick while advancing cursors and enforcing estop, pause, and overlap guards.
pub fn collect_due_routine_slots(
    db: &DeskDb,
    state: &mut RoutineSchedulerState,
    now_ms: i64,
) -> Result<Vec<DueRoutineSlot>, DbError> {
    let (estop, _) = db.get_estop()?;
    if estop {
        reset_all_run_once_on_wake_cursors_disabled(db, now_ms);
        state.last_tick_ms = now_ms;
        return Ok(Vec::new());
    }

    let routines = db.list_all_bot_routines()?;
    let mut bot_active_cache: HashMap<String, bool> = HashMap::new();
    let mut due = Vec::new();

    for routine in routines {
        let paused = routine
            .get("paused")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let watch_disabled = routine
            .get("watchDisabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let routine_state = routine
            .get("state")
            .and_then(Value::as_str)
            .unwrap_or("enabled");
        let bot_state = routine
            .get("botState")
            .and_then(Value::as_str)
            .unwrap_or("active");
        if paused
            || watch_disabled
            || matches!(routine_state, "paused" | "needs_you")
            || matches!(bot_state, "paused" | "estopped" | "archived")
        {
            if let (Some(bot_id), Some(routine_id)) = (
                routine.get("botId").and_then(Value::as_str),
                routine.get("routineId").and_then(Value::as_str),
            ) {
                let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
                let missed_policy = meta
                    .get("missedPolicy")
                    .and_then(Value::as_str)
                    .unwrap_or("skip");
                if uses_persistent_routine_cursor(missed_policy) {
                    use af_desk_db::RoutineWakeCursorStore;
                    let _ = db.load_or_init_routine_wake_cursor(
                        bot_id,
                        routine_id,
                        routine_schedule_version(&meta),
                        false,
                        now_ms,
                    );
                }
            }
            continue;
        }
        let Some(bot_id) = routine.get("botId").and_then(Value::as_str) else {
            continue;
        };
        let bot_is_active = match bot_active_cache.get(bot_id) {
            Some(&active) => active,
            None => {
                let active = db
                    .get_bot(bot_id)
                    .ok()
                    .and_then(|b| {
                        b.get("state")
                            .and_then(Value::as_str)
                            .map(|s| s.eq_ignore_ascii_case("active"))
                    })
                    .unwrap_or(false);
                bot_active_cache.insert(bot_id.to_string(), active);
                active
            }
        };
        if !bot_is_active {
            if let Some(routine_id) = routine.get("routineId").and_then(Value::as_str) {
                let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
                let missed_policy = meta
                    .get("missedPolicy")
                    .and_then(Value::as_str)
                    .unwrap_or("skip");
                if uses_persistent_routine_cursor(missed_policy) {
                    use af_desk_db::RoutineWakeCursorStore;
                    let _ = db.load_or_init_routine_wake_cursor(
                        bot_id,
                        routine_id,
                        routine_schedule_version(&meta),
                        false,
                        now_ms,
                    );
                }
            }
            continue;
        }
        let Some(routine_id) = routine.get("routineId").and_then(Value::as_str) else {
            continue;
        };
        let cursor_key = (bot_id.to_string(), routine_id.to_string());
        let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
        let schedule_mode = resolve_schedule_mode(&meta);
        let overlap_policy =
            normalize_overlap_policy(meta.get("overlapPolicy").and_then(Value::as_str)).to_string();
        let workflow_id = extract_workflow_id(&meta);
        let critical = extract_routine_critical(&routine, &meta);
        let quiet_hours = normalize_quiet_hours(meta.get("quietHours")).ok().flatten();
        let default_offset = resolve_timezone_offset(
            meta.get("timezone").and_then(Value::as_str),
            ROUTINE_EXECUTION_FALLBACK_MINUTES,
        );
        if schedule_mode == "first_chat" {
            if !db.has_pending_first_chat_trigger(bot_id, routine_id)? {
                continue;
            }
            if !critical
                && quiet_hours.as_ref().is_some_and(|qh| {
                    slot_in_quiet_hours_for_meta(now_ms, qh, &meta, default_offset)
                })
            {
                continue;
            }
            if overlap_policy == "skip" && db.has_active_bot_routine_run(bot_id, routine_id)? {
                continue;
            }
            let prompt = resolve_routine_prompt(routine_id, &meta);
            due.push(DueRoutineSlot {
                bot_id: bot_id.to_string(),
                routine_id: routine_id.to_string(),
                prompt,
                slot_ms: now_ms,
                overlap_policy,
                workflow_id,
                trigger_source: "first_chat".to_string(),
                wake_claim: None,
                cursor_advance: None,
            });
            continue;
        }
        let missed_policy = meta
            .get("missedPolicy")
            .and_then(Value::as_str)
            .unwrap_or("skip");
        if missed_policy
            .trim()
            .eq_ignore_ascii_case("run_once_on_wake")
        {
            use af_desk_db::{ClaimRoutineWakeSlotInput, RoutineWakeCursorStore};
            let sched_ver = routine_schedule_version(&meta);
            let cursor =
                db.load_or_init_routine_wake_cursor(bot_id, routine_id, sched_ver, true, now_ms)?;
            let rule_changed_at = meta.get("timezoneRuleChangedAtMs").and_then(Value::as_i64);
            let eval_from = cursor
                .evaluated_through_ms
                .max(rule_changed_at.unwrap_or(i64::MIN));
            let candidate_slot_ms = if now_ms > eval_from {
                latest_routine_occurrence_in_window(&meta, eval_from.saturating_add(1), now_ms, 0)
            } else {
                None
            };
            let in_quiet = !critical
                && quiet_hours.as_ref().is_some_and(|qh| {
                    slot_in_quiet_hours_for_meta(now_ms, qh, &meta, default_offset)
                });
            if overlap_policy == "skip" && db.has_active_bot_routine_run(bot_id, routine_id)? {
                continue;
            }
            if in_quiet {
                let _ = db.claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: bot_id.to_string(),
                    routine_id: routine_id.to_string(),
                    schedule_version: sched_ver,
                    enabled: true,
                    now_ms,
                    candidate_slot_ms,
                    quiet_hours: true,
                    dark_wake: false,
                    proposed_run_id: None,
                })?;
                continue;
            }
            let fresh_candidate = candidate_slot_ms.filter(|&s| s > eval_from && s <= now_ms);
            let pending_slot = cursor.pending_slot_ms.filter(|&s| s <= now_ms);
            let effective_slot = match (fresh_candidate, pending_slot) {
                (Some(a), Some(b)) => Some(a.max(b)),
                (Some(a), None) => Some(a),
                (None, Some(b)) => Some(b),
                (None, None) => None,
            };
            if let Some(slot_ms) =
                effective_slot.filter(|&s| cursor.last_claimed_slot_ms.is_none_or(|prev| s > prev))
            {
                let prompt = resolve_routine_prompt(routine_id, &meta);
                due.push(DueRoutineSlot {
                    bot_id: bot_id.to_string(),
                    routine_id: routine_id.to_string(),
                    prompt,
                    slot_ms,
                    overlap_policy,
                    workflow_id,
                    trigger_source: "run_once_on_wake".to_string(),
                    wake_claim: Some(PendingWakeClaim {
                        schedule_version: sched_ver,
                        candidate_slot_ms,
                        eval_now_ms: now_ms,
                    }),
                    cursor_advance: None,
                });
            }
            continue;
        }
        let persist_cursor = is_persisted_missed_policy(missed_policy);
        let sched_ver = if persist_cursor {
            routine_schedule_version(&meta)
        } else {
            0
        };
        let mem_since_ms = state
            .last_dispatched_slot_ms
            .get(&cursor_key)
            .copied()
            .unwrap_or(state.last_tick_ms);
        let (since_ms, db_eval_ms) = if persist_cursor {
            use af_desk_db::RoutineWakeCursorStore;
            let cursor = db.load_or_resume_active_routine_cursor(
                bot_id,
                routine_id,
                sched_ver,
                mem_since_ms.max(0),
                now_ms.max(0),
            )?;
            let effective = cursor.evaluated_through_ms.max(
                state
                    .last_dispatched_slot_ms
                    .get(&cursor_key)
                    .copied()
                    .unwrap_or(i64::MIN),
            );
            (effective, cursor.evaluated_through_ms)
        } else {
            (mem_since_ms, mem_since_ms)
        };
        if now_ms <= since_ms {
            continue;
        }
        let max_catch_up = meta.get("maxCatchUp").and_then(Value::as_u64).unwrap_or(1) as usize;
        let lookback_floor = match missed_policy.trim().to_ascii_lowercase().as_str() {
            "catch_up" | "run_once" => now_ms.saturating_sub(86_400_000),
            _ => now_ms.saturating_sub(DEFAULT_MISSED_GRACE_MS),
        };
        let rule_changed_at = meta.get("timezoneRuleChangedAtMs").and_then(Value::as_i64);
        let expand_start = since_ms.saturating_add(1).max(lookback_floor).max(
            rule_changed_at
                .map(|t| t.saturating_add(1))
                .unwrap_or(i64::MIN),
        );
        let (window_occurrences, latest_opt) = if persist_cursor {
            collect_window_occurrences_tail(
                &meta,
                expand_start,
                now_ms,
                ROUTINE_EXECUTION_FALLBACK_MINUTES,
                max_catch_up.clamp(1, MAX_CATCH_UP_SLOTS),
            )
        } else {
            let occ = expand_routine_occurrences(
                &meta,
                expand_start,
                now_ms,
                ROUTINE_EXECUTION_FALLBACK_MINUTES,
                MAX_OCCURRENCES_PER_ROUTINE,
            );
            let last = occ.last().copied();
            (occ, last)
        };
        let Some(latest_window_slot) = latest_opt else {
            if persist_cursor {
                use af_desk_db::RoutineWakeCursorStore;
                db.advance_routine_cursor_evaluated_through(bot_id, routine_id, sched_ver, now_ms)?;
            }
            continue;
        };
        let advance_target = if persist_cursor {
            now_ms
        } else {
            latest_window_slot
        };
        let due_slots = select_due_slots(&window_occurrences, now_ms, missed_policy, max_catch_up);
        if due_slots.is_empty() {
            let advanced = if persist_cursor {
                use af_desk_db::RoutineWakeCursorStore;
                db.advance_routine_cursor_evaluated_through(
                    bot_id,
                    routine_id,
                    sched_ver,
                    advance_target,
                )?
            } else {
                true
            };
            if advanced {
                state
                    .last_dispatched_slot_ms
                    .insert(cursor_key, advance_target);
            }
            continue;
        }
        let due_slots: Vec<i64> = if !critical && let Some(ref qh) = quiet_hours {
            due_slots
                .into_iter()
                .filter(|&slot_ms| {
                    !slot_in_quiet_hours_for_meta(slot_ms, qh, &meta, default_offset)
                })
                .collect()
        } else {
            due_slots
        };
        if due_slots.is_empty() {
            let advanced = if persist_cursor {
                use af_desk_db::RoutineWakeCursorStore;
                db.advance_routine_cursor_evaluated_through(
                    bot_id,
                    routine_id,
                    sched_ver,
                    advance_target,
                )?
            } else {
                true
            };
            if advanced {
                state
                    .last_dispatched_slot_ms
                    .insert(cursor_key, advance_target);
            }
            continue;
        }
        if overlap_policy == "skip" && db.has_active_bot_routine_run(bot_id, routine_id)? {
            let advanced = if persist_cursor {
                use af_desk_db::RoutineWakeCursorStore;
                db.advance_routine_cursor_evaluated_through(
                    bot_id,
                    routine_id,
                    sched_ver,
                    advance_target,
                )?
            } else {
                true
            };
            if advanced {
                state
                    .last_dispatched_slot_ms
                    .insert(cursor_key, advance_target);
            }
            continue;
        }
        let prompt = resolve_routine_prompt(routine_id, &meta);
        let last_idx = due_slots.len().saturating_sub(1);
        let mut prev_expected = db_eval_ms;
        for (idx, slot_ms) in due_slots.into_iter().enumerate() {
            let cursor_advance = if persist_cursor {
                let target = if idx == last_idx {
                    advance_target.max(slot_ms)
                } else {
                    slot_ms
                };
                let advance = af_desk_db::RoutineCursorAdvance {
                    schedule_version: sched_ver,
                    expected_evaluated_through_ms: prev_expected,
                    evaluated_through_ms: target,
                };
                prev_expected = target;
                Some(advance)
            } else {
                None
            };
            due.push(DueRoutineSlot {
                bot_id: bot_id.to_string(),
                routine_id: routine_id.to_string(),
                prompt: prompt.clone(),
                slot_ms,
                overlap_policy: overlap_policy.clone(),
                workflow_id: workflow_id.clone(),
                trigger_source: "schedule".to_string(),
                wake_claim: None,
                cursor_advance,
            });
            if !persist_cursor {
                state
                    .last_dispatched_slot_ms
                    .insert(cursor_key.clone(), slot_ms);
            }
        }
        if !persist_cursor {
            state
                .last_dispatched_slot_ms
                .entry(cursor_key)
                .and_modify(|prev| {
                    if latest_window_slot > *prev {
                        *prev = latest_window_slot;
                    }
                })
                .or_insert(latest_window_slot);
        }
    }

    state.last_tick_ms = now_ms;
    Ok(due)
}

/// Evaluates all enabled bot routines for a single scheduler tick, creating DB run rows synchronously for unit tests.
#[cfg(any(test, feature = "test-support"))]
pub fn run_scheduler_tick_sync(
    db: &DeskDb,
    state: &mut RoutineSchedulerState,
    now_ms: i64,
) -> Result<usize, DbError> {
    if crate::policy_shadow::enforce_stop_policy(db, state.host_mode, false, false).is_err() {
        state.last_tick_ms = now_ms;
        return Ok(0);
    }
    let mut started = 0usize;
    for candidate in db.list_ready_queued_routine_runs_excluding(&HashSet::new())? {
        let (Some(run_id), Some(bot_id), Some(routine_id)) = (
            candidate.get("runId").and_then(Value::as_str),
            candidate.get("botId").and_then(Value::as_str),
            candidate.get("routineId").and_then(Value::as_str),
        ) else {
            continue;
        };
        if db.try_promote_queued_bot_run(bot_id, routine_id, run_id)? {
            started += 1;
        }
    }
    let due_slots = collect_due_routine_slots(db, state, now_ms)?;
    let mut failed_routine_ids: HashSet<(String, String)> = HashSet::new();
    for slot in due_slots {
        let slot_key = (slot.bot_id.clone(), slot.routine_id.clone());
        if failed_routine_ids.contains(&slot_key) {
            continue;
        }
        if slot.overlap_policy == "skip"
            && db.has_active_bot_routine_run(&slot.bot_id, &slot.routine_id)?
        {
            continue;
        }
        let claimed_wake = if let Some(wake_spec) = &slot.wake_claim {
            use af_desk_db::{
                ClaimRoutineWakeSlotInput, RoutineWakeClaimOutcome, RoutineWakeCursorStore,
            };
            match db.claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                bot_id: slot.bot_id.clone(),
                routine_id: slot.routine_id.clone(),
                schedule_version: wake_spec.schedule_version,
                enabled: true,
                now_ms: wake_spec.eval_now_ms,
                candidate_slot_ms: wake_spec.candidate_slot_ms,
                quiet_hours: false,
                dark_wake: false,
                proposed_run_id: None,
            })? {
                RoutineWakeClaimOutcome::Claimed {
                    slot_ms, run_id, ..
                } => Some((wake_spec.schedule_version, slot_ms, run_id)),
                _ => continue,
            }
        } else {
            None
        };
        let run_input = json!({
            "domain": "custom",
            "routineId": slot.routine_id,
            "prompt": slot.prompt,
            "overlapPolicy": slot.overlap_policy,
            "workflowId": slot.workflow_id,
            "triggerSource": slot.trigger_source,
        });
        match db.create_bot_run_with_cursor_advance(
            &slot.bot_id,
            &run_input,
            UsageInitiatorKind::OwnerRoutine,
            slot.cursor_advance,
        ) {
            Ok(_) => {
                if let Some((_, slot_ms, _)) = claimed_wake {
                    state.last_dispatched_slot_ms.insert(slot_key, slot_ms);
                } else if slot.cursor_advance.is_some() {
                    state
                        .last_dispatched_slot_ms
                        .entry(slot_key)
                        .and_modify(|prev| *prev = (*prev).max(slot.slot_ms))
                        .or_insert(slot.slot_ms);
                }
                started += 1;
            }
            Err(err) => {
                failed_routine_ids.insert(slot_key);
                eprintln!(
                    "[schedule] failed to dispatch routine {}:{} (slot={}): {err}",
                    slot.bot_id, slot.routine_id, slot.slot_ms
                );
                if let Some((sched_ver, slot_ms, run_id)) = claimed_wake {
                    let _ = restore_pending_run_once_on_wake_slot(
                        db,
                        &slot.bot_id,
                        &slot.routine_id,
                        sched_ver,
                        slot_ms,
                        &run_id,
                        now_ms,
                    )?;
                }
            }
        }
    }
    Ok(started)
}

pub struct RoutineRunRequestOptions {
    pub dry_run: bool,
    pub prompt_override: Option<String>,
    pub tz_offset_minutes: i32,
}

fn parse_optional_bool_field(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Option<bool>, (&'static str, String)> {
    match obj.get(key) {
        None => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(_) => Err((
            "invalid_dry_run",
            format!("Field '{key}' must be a boolean"),
        )),
    }
}

pub fn parse_routine_run_request(
    body: &Value,
) -> Result<RoutineRunRequestOptions, (&'static str, String)> {
    let Some(obj) = body.as_object() else {
        return Err((
            "invalid_routine_run",
            "Routine run payload must be a JSON object".to_string(),
        ));
    };
    let camel = parse_optional_bool_field(obj, "dryRun")?;
    let snake = parse_optional_bool_field(obj, "dry_run")?;
    let dry_run = match (camel, snake) {
        (Some(a), Some(b)) if a != b => {
            return Err((
                "invalid_dry_run",
                "Conflicting 'dryRun' and 'dry_run' boolean values".to_string(),
            ));
        }
        (Some(a), _) => a,
        (None, Some(b)) => b,
        (None, None) => false,
    };
    let tz_offset_minutes = match obj.get("tzOffsetMinutes") {
        None | Some(Value::Null) => 0,
        Some(val) => val
            .as_i64()
            .map(|n| n.clamp(-720, 840) as i32)
            .ok_or_else(|| {
                (
                    "invalid_tz_offset",
                    "Field 'tzOffsetMinutes' must be an integer".to_string(),
                )
            })?,
    };
    let prompt_override = obj
        .get("prompt")
        .or_else(|| obj.get("promptMd"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    Ok(RoutineRunRequestOptions {
        dry_run,
        prompt_override,
        tz_offset_minutes,
    })
}

fn validate_policy_str(
    meta: &Value,
    key: &str,
    allowed: &[&str],
    err_code: &str,
    errors: &mut Vec<String>,
) -> String {
    match meta.get(key) {
        None | Some(Value::Null) => "skip".to_string(),
        Some(val) => match val.as_str().map(str::trim) {
            Some("") => "skip".to_string(),
            Some(s) => {
                let norm = s.to_ascii_lowercase();
                if !allowed.contains(&norm.as_str()) {
                    push_unique_code(errors, err_code);
                }
                norm
            }
            None => {
                push_unique_code(errors, err_code);
                "invalid".to_string()
            }
        },
    }
}

fn push_unique_code(list: &mut Vec<String>, code: &str) {
    if !list.iter().any(|existing| existing == code) {
        list.push(code.to_string());
    }
}

fn normalize_quiet_hours(raw: Option<&Value>) -> Result<Option<Value>, ()> {
    let Some(val) = raw.filter(|v| !v.is_null()) else {
        return Ok(None);
    };
    let Some(obj) = val.as_object() else {
        return Err(());
    };
    let Some((sh, sm)) = parse_time_of_day(obj.get("start").and_then(Value::as_str)) else {
        return Err(());
    };
    let Some((eh, em)) = parse_time_of_day(obj.get("end").and_then(Value::as_str)) else {
        return Err(());
    };
    let tz = match obj.get("timezone") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        }
        Some(_) => return Err(()),
    };
    let mut normalized = serde_json::Map::new();
    normalized.insert("start".to_string(), json!(format!("{sh:02}:{sm:02}")));
    normalized.insert("end".to_string(), json!(format!("{eh:02}:{em:02}")));
    if let Some(tz_str) = tz {
        normalized.insert("timezone".to_string(), Value::String(tz_str));
    }
    Ok(Some(Value::Object(normalized)))
}

fn validate_days_of_week(
    meta: &Value,
    schedule_mode: &str,
    has_explicit_cron: bool,
    errors: &mut Vec<String>,
    warnings: &mut Vec<String>,
) {
    match meta.get("daysOfWeek") {
        Some(raw) if !raw.is_null() => match raw.as_array() {
            Some(arr) => {
                let all_valid = arr.iter().all(|item| {
                    if let Some(s) = item.as_str() {
                        parse_dow_token(s).is_ok()
                    } else if let Some(n) = item.as_u64() {
                        n <= 7
                    } else {
                        false
                    }
                });
                if !all_valid || (schedule_mode == "weekly" && !has_explicit_cron && arr.is_empty())
                {
                    push_unique_code(errors, "invalid_days_of_week");
                }
            }
            None => push_unique_code(errors, "invalid_days_of_week"),
        },
        _ => {
            if schedule_mode == "weekly" && !has_explicit_cron {
                push_unique_code(warnings, "missing_days_of_week");
            }
        }
    }
}

fn slot_in_quiet_hours_for_meta(
    slot_ms: i64,
    quiet: &Value,
    meta: &Value,
    default_offset: FixedOffset,
) -> bool {
    if !is_local_routine_timezone_rule(meta) {
        return slot_in_quiet_hours(slot_ms, quiet, default_offset);
    }
    let Some(start) = parse_time_of_day(quiet.get("start").and_then(Value::as_str)) else {
        return false;
    };
    let Some(end) = parse_time_of_day(quiet.get("end").and_then(Value::as_str)) else {
        return false;
    };
    let start_mins = start.0 * 60 + start.1;
    let end_mins = end.0 * 60 + end.1;
    if start_mins == end_mins {
        return false;
    }
    let Some(dt_utc) = DateTime::from_timestamp_millis(slot_ms) else {
        return false;
    };
    let tz_str = quiet
        .get("timezone")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            meta.get("timezone")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        });
    let Some(tz) = CronTimezone::resolve_local(tz_str) else {
        return false;
    };
    let local = tz.naive_local(dt_utc);
    let slot_mins = local.hour() * 60 + local.minute();
    if start_mins < end_mins {
        slot_mins >= start_mins && slot_mins < end_mins
    } else {
        slot_mins >= start_mins || slot_mins < end_mins
    }
}

fn slot_in_quiet_hours(slot_ms: i64, quiet: &Value, default_offset: FixedOffset) -> bool {
    let Some(start) = parse_time_of_day(quiet.get("start").and_then(Value::as_str)) else {
        return false;
    };
    let Some(end) = parse_time_of_day(quiet.get("end").and_then(Value::as_str)) else {
        return false;
    };
    let start_mins = start.0 * 60 + start.1;
    let end_mins = end.0 * 60 + end.1;
    if start_mins == end_mins {
        return false;
    }
    let Some(dt_utc) = DateTime::from_timestamp_millis(slot_ms) else {
        return false;
    };
    let tz_str = quiet
        .get("timezone")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let slot_mins = if let Some(tz_name) = tz_str
        && let Ok(tz) = tz_name.parse::<chrono_tz::Tz>()
    {
        let local = dt_utc.with_timezone(&tz);
        local.hour() * 60 + local.minute()
    } else {
        let fallback_mins = default_offset.local_minus_utc() / 60;
        let quiet_offset = tz_str
            .map(|tz| resolve_timezone_offset(Some(tz), fallback_mins))
            .unwrap_or(default_offset);
        let local = dt_utc.with_timezone(&quiet_offset);
        local.hour() * 60 + local.minute()
    };
    if start_mins < end_mins {
        slot_mins >= start_mins && slot_mins < end_mins
    } else {
        slot_mins >= start_mins || slot_mins < end_mins
    }
}

struct DryRunSummaryInput<'a> {
    valid: bool,
    estop_active: bool,
    bot_archived: bool,
    paused: bool,
    active_run_exists: bool,
    schedule_summary: &'a str,
    next_run_label: Option<&'a str>,
    errors: &'a [String],
}

fn format_dry_run_result_label(input: &DryRunSummaryInput<'_>) -> String {
    if !input.valid {
        return format!(
            "점검 실패({}) · 외부 쓰기 0건 · 실행 없음",
            input.errors.join(", ")
        );
    }
    if input.estop_active {
        return "차단(긴급 정지 활성) · 외부 쓰기 0건 · 실행 없음".to_string();
    }
    if input.bot_archived {
        return "차단(보관된 봇) · 외부 쓰기 0건 · 실행 없음".to_string();
    }
    if input.paused {
        let next_part = input
            .next_run_label
            .map(|label| format!(" · 재개 시 다음 예정 {label}"))
            .unwrap_or_default();
        return format!(
            "정상(일시정지 유지 · {}{next_part}) · 외부 쓰기 0건 · 실행 없음",
            input.schedule_summary
        );
    }
    if input.active_run_exists {
        return format!(
            "대기(진행 중인 실행 있음 · {}) · 외부 쓰기 0건 · 실행 없음",
            input.schedule_summary
        );
    }
    let next_part = input
        .next_run_label
        .map(|label| format!(" · 다음 예정 {label}"))
        .unwrap_or_default();
    format!(
        "정상({}{next_part}) · 외부 쓰기 0건 · 실행 없음",
        input.schedule_summary
    )
}

fn find_owned_bot_routine(db: &DeskDb, bid: &str, routine_id: &str) -> Result<Value, DbError> {
    let scoped_alt = if routine_id.starts_with(&format!("{bid}:")) {
        routine_id.to_string()
    } else {
        format!("{bid}:{routine_id}")
    };
    db.list_bot_routines(bid)?
        .into_iter()
        .find(|r| {
            let owner_ok = r.get("botId").and_then(Value::as_str) == Some(bid);
            let r_id = r.get("routineId").and_then(Value::as_str);
            owner_ok && (r_id == Some(routine_id) || r_id == Some(scoped_alt.as_str()))
        })
        .ok_or_else(|| DbError::NotFound {
            code: "routine_not_found",
            message: format!("Routine {routine_id} not found"),
        })
}

pub fn evaluate_bot_routine_dry_run_at(
    db: &DeskDb,
    bot_id: &str,
    routine_id: &str,
    prompt_override: Option<&str>,
    fallback_tz_offset_minutes: i32,
    now_ms: i64,
) -> Result<Value, DbError> {
    let bot = db.get_bot(bot_id)?;
    let bid = bot
        .get("botId")
        .and_then(Value::as_str)
        .unwrap_or(bot_id)
        .to_string();
    let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
    let routine = find_owned_bot_routine(db, &bid, routine_id)?;
    let resolved_rid = routine["routineId"]
        .as_str()
        .unwrap_or(routine_id)
        .to_string();
    let (global_estop, _) = db.get_estop()?;
    let estop_active = global_estop || bot_state == "estopped";
    let bot_archived = bot_state == "archived";
    let bot_paused = bot_state == "paused";
    let paused = routine
        .get("paused")
        .and_then(Value::as_bool)
        .unwrap_or(false)
        || routine
            .get("watchDisabled")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        || routine.get("state").and_then(Value::as_str) == Some("paused");
    let active_run_exists = db.has_active_bot_routine_run(&bid, &resolved_rid)?;
    let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));

    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();

    if estop_active {
        push_unique_code(&mut warnings, "estop_active");
    }
    if bot_archived {
        push_unique_code(&mut warnings, "bot_archived");
    }
    if bot_paused {
        push_unique_code(&mut warnings, "bot_paused");
    }
    if paused {
        push_unique_code(&mut warnings, "routine_paused");
    }
    if active_run_exists {
        push_unique_code(&mut warnings, "routine_run_active");
    }

    if let Some(raw_mode_val) = meta.get("scheduleMode")
        && !raw_mode_val.is_null()
    {
        match raw_mode_val.as_str().map(str::trim) {
            Some("") => {}
            Some(s)
                if matches!(
                    s.to_ascii_lowercase().as_str(),
                    "daily"
                        | "weekdays"
                        | "weekly"
                        | "monthly"
                        | "interval"
                        | "custom"
                        | "off"
                        | "first_chat"
                ) => {}
            _ => push_unique_code(&mut errors, "invalid_schedule_mode"),
        }
    }

    let schedule_mode = resolve_schedule_mode(&meta);

    if let Some(raw_tod) = meta.get("timeOfDay")
        && !raw_tod.is_null()
    {
        let valid_tod = raw_tod
            .as_str()
            .is_some_and(|s| s.trim().is_empty() || parse_time_of_day(Some(s)).is_some());
        if !valid_tod {
            push_unique_code(&mut errors, "invalid_time_of_day");
        }
    }

    if let Some(raw_dom) = meta.get("dayOfMonth")
        && !raw_dom.is_null()
    {
        let valid_dom = raw_dom.as_u64().is_some_and(|d| (1..=31).contains(&d));
        if !valid_dom {
            push_unique_code(&mut errors, "invalid_day_of_month");
        }
    }

    let raw_cron = meta
        .get("cron")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if let Some(cron_val) = meta.get("cron")
        && !cron_val.is_null()
        && !cron_val.is_string()
    {
        push_unique_code(&mut errors, "invalid_cron");
    }
    if let Some(expr) = raw_cron
        && ParsedCron::parse(expr).is_err()
    {
        push_unique_code(&mut errors, "invalid_cron");
    }

    let effective_cron = effective_cron_for_preset(&schedule_mode, &meta);
    if schedule_mode == "custom" {
        match effective_cron.as_deref() {
            None => push_unique_code(&mut errors, "missing_cron"),
            Some(expr) if ParsedCron::parse(expr).is_err() => {
                push_unique_code(&mut errors, "invalid_cron");
            }
            Some(_) => {}
        }
    } else if let Some(expr) = effective_cron.as_deref()
        && ParsedCron::parse(expr).is_err()
    {
        push_unique_code(&mut errors, "invalid_cron");
    }

    if schedule_mode == "interval" && parse_interval_minutes(&meta).is_none() {
        push_unique_code(&mut errors, "invalid_interval");
    }

    validate_days_of_week(
        &meta,
        &schedule_mode,
        raw_cron.is_some(),
        &mut errors,
        &mut warnings,
    );

    let explicit_tz = meta
        .get("timezone")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let tz_rule = routine_timezone_rule(&meta);
    let is_local_rule = tz_rule == af_desk_db::workflow_routine_webhook::TIMEZONE_RULE_LOCAL;
    let fallback_tz_offset_minutes = if is_local_rule {
        fallback_tz_offset_minutes
    } else {
        ROUTINE_EXECUTION_FALLBACK_MINUTES
    };
    let local_tz = match RoutineTimezone::resolve(&meta, fallback_tz_offset_minutes) {
        Some(RoutineTimezone::Local(tz)) => Some(tz),
        _ => None,
    };
    if is_local_rule {
        if local_tz.is_none() {
            push_unique_code(&mut warnings, "unrecognized_timezone");
        }
    } else if let Some(tz) = explicit_tz
        && named_timezone_offset_minutes(tz).is_none()
        && parse_utc_offset_minutes(tz).is_none()
    {
        push_unique_code(&mut warnings, "unrecognized_timezone");
    }
    let offset = resolve_timezone_offset(explicit_tz, fallback_tz_offset_minutes);
    let timezone_label = explicit_tz.map(ToString::to_string).unwrap_or_else(|| {
        if let Some(tz) = local_tz {
            let at_utc = DateTime::from_timestamp_millis(now_ms).unwrap_or_else(Utc::now);
            tz.display_label(at_utc)
        } else {
            timezone_label_for_offset(fallback_tz_offset_minutes)
        }
    });

    let missed_policy = validate_policy_str(
        &meta,
        "missedPolicy",
        &["skip", "run_once", "run_once_on_wake", "catch_up"],
        "invalid_missed_policy",
        &mut errors,
    );
    let overlap_policy = validate_policy_str(
        &meta,
        "overlapPolicy",
        &["skip", "queue", "run_anyway"],
        "invalid_overlap_policy",
        &mut errors,
    );

    if let Some(max_cu) = meta.get("maxCatchUp")
        && !max_cu.is_null()
    {
        let ok = max_cu.as_u64().is_some_and(|n| (1..=100).contains(&n));
        if !ok {
            push_unique_code(&mut errors, "invalid_max_catch_up");
        }
    }

    let (quiet_hours, quiet_hours_valid) = match normalize_quiet_hours(meta.get("quietHours")) {
        Ok(Some(qh)) => {
            if let Some(qh_tz) = qh.get("timezone").and_then(Value::as_str) {
                let recognized = if is_local_rule {
                    CronTimezone::resolve_local(Some(qh_tz)).is_some()
                } else {
                    named_timezone_offset_minutes(qh_tz).is_some()
                        || parse_utc_offset_minutes(qh_tz).is_some()
                };
                if !recognized {
                    push_unique_code(&mut warnings, "unrecognized_timezone");
                }
            }
            (qh, true)
        }
        Ok(None) => (Value::Null, false),
        Err(()) => {
            push_unique_code(&mut errors, "invalid_quiet_hours");
            (Value::Null, false)
        }
    };

    let mut workflow_id = extract_workflow_id(&meta);
    if let Some(raw_wf) = meta.get("workflowId").or_else(|| meta.get("workflow_id"))
        && !raw_wf.is_null()
        && !raw_wf.is_string()
    {
        push_unique_code(&mut errors, "invalid_workflow_id");
        workflow_id = None;
    }

    if af_desk_db::validation::validate_schedule_payload_dates(&meta).is_err()
        && !errors.iter().any(|e| e == "invalid_quiet_hours")
    {
        push_unique_code(&mut errors, "invalid_schedule_dates");
    }

    if matches!(schedule_mode.as_str(), "off" | "first_chat") {
        push_unique_code(&mut warnings, "manual_schedule_only");
    }

    let critical = extract_routine_critical(&routine, &meta);
    let mut valid = errors.is_empty();
    let next_scheduled_slot_ms = if valid && !matches!(schedule_mode.as_str(), "off" | "first_chat")
    {
        expand_routine_occurrences(
            &meta,
            now_ms.saturating_add(1),
            now_ms.saturating_add(NEXT_RUN_LOOKAHEAD_MS),
            fallback_tz_offset_minutes,
            1,
        )
        .into_iter()
        .next()
    } else {
        None
    };
    if valid
        && !matches!(schedule_mode.as_str(), "off" | "first_chat")
        && next_scheduled_slot_ms.is_none()
    {
        push_unique_code(&mut errors, "no_upcoming_occurrence");
        valid = false;
    }

    let in_quiet_hours_now = !critical
        && quiet_hours_valid
        && slot_in_quiet_hours_for_meta(now_ms, &quiet_hours, &meta, offset);
    if in_quiet_hours_now {
        push_unique_code(&mut warnings, "currently_in_quiet_hours");
    }
    if !critical
        && quiet_hours_valid
        && let Some(slot_ms) = next_scheduled_slot_ms
        && slot_in_quiet_hours_for_meta(slot_ms, &quiet_hours, &meta, offset)
    {
        push_unique_code(&mut warnings, "next_slot_in_quiet_hours");
    }

    let (first_chat_pending, first_chat_triggered) = if schedule_mode == "first_chat" {
        let (pending, triggered) = db.get_first_chat_routine_status(&bid, &resolved_rid)?;
        if triggered {
            push_unique_code(&mut warnings, "first_chat_already_triggered");
        } else if !pending {
            push_unique_code(&mut warnings, "awaiting_first_chat");
        }
        (pending, triggered)
    } else {
        (false, false)
    };

    let next_run_at_ms = if paused || bot_paused || estop_active || bot_archived {
        None
    } else {
        next_scheduled_slot_ms
    };
    let next_run_label = next_scheduled_slot_ms.and_then(|ts| {
        DateTime::from_timestamp_millis(ts).map(|dt| {
            let formatted = if let Some(tz) = local_tz {
                tz.format_local(dt, "%Y-%m-%d %H:%M")
            } else {
                dt.with_timezone(&offset)
                    .format("%Y-%m-%d %H:%M")
                    .to_string()
            };
            format!("{formatted} {timezone_label}")
        })
    });

    let deep_drill = routine
        .get("deepDrill")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| {
            if let Some(explicit) = meta.get("deepDrill").and_then(Value::as_bool) {
                explicit
            } else {
                meta.get("executionMode")
                    .and_then(Value::as_str)
                    .is_some_and(|mode| mode.eq_ignore_ascii_case("rewrite_and_execute"))
            }
        });
    let prompt = prompt_override
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| resolve_routine_prompt(&resolved_rid, &meta));
    let prompt_preview = af_desk_db::validation::truncate_preview_ellipsis(&prompt, 240);
    let schedule_summary = format_schedule_summary(&meta);
    let blocked_by_overlap = active_run_exists && overlap_policy == "skip";
    let would_execute =
        valid && !estop_active && !bot_archived && !bot_paused && !paused && !blocked_by_overlap;
    let state = if !valid {
        "FAILED"
    } else if estop_active {
        "ESTOPPED"
    } else if !warnings.is_empty() {
        "NEEDS_YOU"
    } else {
        "DONE"
    };
    let result_label = format_dry_run_result_label(&DryRunSummaryInput {
        valid,
        estop_active,
        bot_archived,
        paused: paused || bot_paused,
        active_run_exists: blocked_by_overlap,
        schedule_summary: &schedule_summary,
        next_run_label: next_run_label.as_deref(),
        errors: &errors,
    });

    Ok(json!({
        "ok": valid,
        "botId": bid,
        "routineId": resolved_rid,
        "routineRemainedPaused": paused || bot_paused,
        "externalWritesAttempted": 0,
        "state": state,
        "summary": result_label,
        "dryRun": {
            "result": result_label,
            "valid": valid,
            "wouldExecute": would_execute,
            "sideEffects": false,
            "botRunCreated": false,
            "providerInvoked": false,
            "estopActive": estop_active,
            "botArchived": bot_archived,
            "botPaused": bot_paused,
            "paused": paused,
            "activeRunExists": active_run_exists,
            "inQuietHoursNow": in_quiet_hours_now,
            "firstChatPending": first_chat_pending,
            "firstChatTriggered": first_chat_triggered,
            "scheduleMode": schedule_mode,
            "scheduleSummary": schedule_summary,
            "cron": effective_cron,
            "timezone": timezone_label,
            "timezoneRule": tz_rule,
            "nextRunAtMs": next_run_at_ms,
            "nextScheduledSlotMs": next_scheduled_slot_ms,
            "nextRunLabel": next_run_label,
            "missedPolicy": missed_policy,
            "overlapPolicy": overlap_policy,
            "quietHours": quiet_hours,
            "critical": critical,
            "workflowId": workflow_id,
            "deepDrill": deep_drill,
            "promptPreview": prompt_preview,
            "warnings": warnings,
            "errors": errors,
        }
    }))
}

pub async fn preview_bot_routine_dry_run(
    db: &Arc<DeskDb>,
    bot_id: String,
    routine_id: String,
    prompt_override: Option<String>,
    fallback_tz_offset_minutes: i32,
) -> Result<Value, DbError> {
    let now_ms = now_millis();
    run_db(db, move |db| {
        evaluate_bot_routine_dry_run_at(
            db,
            &bot_id,
            &routine_id,
            prompt_override.as_deref(),
            fallback_tz_offset_minutes,
            now_ms,
        )
    })
    .await
}

pub async fn dispatch_bot_routine_run(
    runtime: BotChatRuntime,
    bot_id: String,
    routine_id: String,
    prompt_override: Option<String>,
    initiator_kind: UsageInitiatorKind,
) -> Result<Value, DbError> {
    let gate = crate::power_gate::test_power_state_file_from_env()
        .and_then(|_| runtime.state.power_gate())
        .and_then(|pg| {
            pg.power()
                .begin_run(&format!("routine:{bot_id}:{routine_id}"))
                .ok()
                .map(|lease| BeforeDeliveryGate::new(Arc::clone(&pg), lease))
        });
    dispatch_bot_routine_run_inner(
        runtime,
        bot_id,
        routine_id,
        prompt_override,
        gate,
        initiator_kind,
    )
    .await
}

pub async fn dispatch_bot_routine_run_inner(
    runtime: BotChatRuntime,
    bot_id: String,
    routine_id: String,
    prompt_override: Option<String>,
    gate: Option<BeforeDeliveryGate>,
    initiator_kind: UsageInitiatorKind,
) -> Result<Value, DbError> {
    dispatch_bot_routine_run_with_source(
        runtime,
        bot_id,
        routine_id,
        prompt_override,
        gate,
        "manual",
        initiator_kind,
    )
    .await
}

struct RoutineDispatchContext<'a> {
    trigger_source: &'a str,
    initiator_kind: UsageInitiatorKind,
    cursor_advance: Option<af_desk_db::RoutineCursorAdvance>,
}

pub(crate) async fn dispatch_bot_routine_run_with_source(
    runtime: BotChatRuntime,
    bot_id: String,
    routine_id: String,
    prompt_override: Option<String>,
    gate: Option<BeforeDeliveryGate>,
    trigger_source: &str,
    initiator_kind: UsageInitiatorKind,
) -> Result<Value, DbError> {
    dispatch_bot_routine_run_with_context(
        runtime,
        bot_id,
        routine_id,
        prompt_override,
        gate,
        RoutineDispatchContext {
            trigger_source,
            initiator_kind,
            cursor_advance: None,
        },
    )
    .await
}

async fn dispatch_bot_routine_run_with_context(
    runtime: BotChatRuntime,
    bot_id: String,
    routine_id: String,
    prompt_override: Option<String>,
    gate: Option<BeforeDeliveryGate>,
    ctx: RoutineDispatchContext<'_>,
) -> Result<Value, DbError> {
    let trigger_source = ctx.trigger_source;
    let initiator_kind = ctx.initiator_kind;
    let cursor_advance = ctx.cursor_advance;
    let db_ref = Arc::clone(&runtime.db);
    let shadow_data_dir = runtime.data_dir.clone();
    let shadow_host_mode = runtime.state.current_host_mode();
    let bid_req = bot_id.clone();
    let rid_req = routine_id.clone();
    let source_owned = trigger_source.to_string();
    let host_mode_dispatch = runtime.state.current_host_mode();
    let data_dir_dispatch = runtime.data_dir.clone();
    let provider_update_dispatch = Arc::clone(&runtime.state.env.provider_update);
    let (
        run,
        bid,
        resolved_rid,
        prompt,
        deep_drill,
        workflow_id,
        workflow_run_id,
        authorized_estop_epoch,
    ) = run_db(&db_ref, move |db| {
        let (estop_active, _, estop_epoch) = db.get_estop_state()?;
        if let Err(reason) =
            crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
                host_mode: host_mode_dispatch,
                estop: estop_active,
                scope_paused: false,
                project_paused: false,
            })
        {
            return Err(crate::policy_shadow::stop_deny_db_error(reason));
        }
        let bot = db.get_bot(&bid_req)?;
        let bid = bot
            .get("botId")
            .and_then(Value::as_str)
            .unwrap_or(&bid_req)
            .to_string();
        let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, &bid);
        let (req_provider, pref_model, pref_account) =
            crate::bot_chat_runner::resolve_bot_provider_target(db, &bid)?;
        let routine = find_owned_bot_routine(db, &bid, &rid_req)?;
        let resolved_rid = routine["routineId"]
            .as_str()
            .unwrap_or(&rid_req)
            .to_string();
        let settings_dispatch = af_desk_db::read_settings_json(&data_dir_dispatch);
        let routine_autonomy = crate::policy_shadow::autonomy_input_for_kind(
            crate::policy_shadow::ExecutionAutonomyKind::Routine,
            &settings_dispatch,
            af_protocol::policy::ElevationGrant::Absent,
            crate::policy_shadow::is_blackbox_model(
                &settings_dispatch,
                &req_provider,
                pref_model.as_deref(),
            ),
        );
        if let Err(reason) = crate::policy_shadow::enforce_provider_policy(
            crate::policy_shadow::ProviderPolicyParams {
                db,
                data_dir: &data_dir_dispatch,
                host_mode: host_mode_dispatch,
                scope_paused: bot_paused,
                project_paused: false,
                requested_provider: &req_provider,
                requested_model: pref_model.as_deref(),
                requested_account: pref_account.as_deref(),
                account_ready: true,
                backup_accounts: Vec::new(),
                write_targets: crate::policy_shadow::WriteTargetsInput::empty(),
                autonomy: routine_autonomy,
            },
        ) {
            return Err(crate::policy_shadow::stop_deny_db_error_for_account(
                db,
                &req_provider,
                pref_account.as_deref(),
                reason,
            ));
        }
        if provider_update_dispatch.is_provider_id_updating(&req_provider) {
            return Err(crate::provider_update::provider_update_in_progress_db_error());
        }
        let meta = routine.get("meta").cloned().unwrap_or_else(|| json!({}));
        let overlap_policy =
            normalize_overlap_policy(meta.get("overlapPolicy").and_then(Value::as_str));
        if overlap_policy == "skip" && db.has_active_bot_routine_run(&bid, &resolved_rid)? {
            return Err(DbError::Conflict {
                code: "routine_run_active",
                message: format!("Routine {resolved_rid} already has an active run"),
            });
        }
        let workflow_id = extract_workflow_id(&meta);
        let deep_drill = routine
            .get("deepDrill")
            .and_then(Value::as_bool)
            .unwrap_or_else(|| {
                if let Some(explicit) = meta.get("deepDrill").and_then(Value::as_bool) {
                    explicit
                } else {
                    meta.get("executionMode")
                        .and_then(Value::as_str)
                        .is_some_and(|mode| mode.eq_ignore_ascii_case("rewrite_and_execute"))
                }
            });
        let prompt = prompt_override
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| resolve_routine_prompt(&resolved_rid, &meta));
        let run_input = json!({
            "domain": "custom",
            "routineId": resolved_rid,
            "prompt": prompt,
            "deepDrill": deep_drill,
            "overlapPolicy": overlap_policy,
            "workflowId": workflow_id,
            "triggerSource": source_owned,
        });
        let run = db.create_bot_run_with_cursor_advance(
            &bid,
            &run_input,
            initiator_kind,
            cursor_advance,
        )?;
        let wf_run_id = run
            .get("workflowRunId")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        Ok((
            run,
            bid,
            resolved_rid,
            prompt,
            deep_drill,
            workflow_id,
            wf_run_id,
            estop_epoch,
        ))
    })
    .await?;

    {
        let shadow_db = Arc::clone(&runtime.db);
        let shadow_bid = bid.clone();
        let shadow_rid = resolved_rid.clone();
        crate::policy_shadow::spawn_shadow_task("routine_dispatch", move || {
            let Ok((req_provider, pref_model, pref_account, bot_paused)) =
                crate::policy_shadow::bot_requested_provider_target(&shadow_db, Some(&shadow_bid))
            else {
                return;
            };
            let _ = crate::policy_shadow::evaluate_provider_site_shadow(
                crate::policy_shadow::ProviderShadowParams {
                    db: &shadow_db,
                    data_dir: &shadow_data_dir,
                    host_mode: shadow_host_mode,
                    site: "routine_dispatch",
                    session_id: None,
                    ctx: crate::policy_shadow::ShadowContext {
                        bot_id: Some(shadow_bid),
                        project_id: None,
                        reference_id: Some(shadow_rid),
                    },
                    scope_paused: bot_paused,
                    project_paused: false,
                    requested_provider: &req_provider,
                    requested_model: pref_model.as_deref(),
                    requested_account: pref_account.as_deref(),
                    account_ready: true,
                    backup_accounts: Vec::new(),
                    write_target: None,
                    requested_autonomy: af_protocol::policy::AutonomyLevel::ReadOnly,
                    shape_cap: af_protocol::policy::AutonomyLevel::ReadOnly,
                    parent_cap: af_protocol::policy::AutonomyLevel::Full,
                    grant: af_protocol::policy::ElevationGrant::Owner,
                    attended: false,
                    is_blackbox: false,
                    actual: crate::policy_shadow::ActualExecution {
                        will_start: true,
                        deny_reason: None,
                        provider: Some(req_provider.clone()),
                        model: pref_model.clone(),
                        account: pref_account.clone(),
                        autonomy: Some(af_protocol::policy::AutonomyLevel::ReadOnly),
                        ask: Some(af_protocol::policy::ApprovalAskPolicy::Reject),
                    },
                },
            );
        });
    }

    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;

    let run_id = run
        .get("runId")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let initially_queued = run.get("state").and_then(Value::as_str) == Some("QUEUED");
    if !run_id.is_empty()
        && let Some(active_guard) = ActiveRoutineRunGuard::try_register(&runtime.state, &run_id)
    {
        tokio::spawn(execute_dispatched_routine_run(
            DispatchedRoutineRun {
                runtime,
                bot_id: bid,
                routine_id: resolved_rid,
                run_id,
                prompt,
                deep_drill,
                workflow_id,
                workflow_run_id,
                initially_queued,
                authorized_estop_epoch,
                gate,
                initiator_kind,
            },
            active_guard,
        ));
    }

    Ok(run)
}

struct DispatchedRoutineRun {
    runtime: BotChatRuntime,
    bot_id: String,
    routine_id: String,
    run_id: String,
    prompt: String,
    deep_drill: bool,
    workflow_id: Option<String>,
    workflow_run_id: Option<String>,
    initially_queued: bool,
    authorized_estop_epoch: i64,
    gate: Option<BeforeDeliveryGate>,
    initiator_kind: UsageInitiatorKind,
}

async fn finish_routine_run(
    runtime: &BotChatRuntime,
    run_id: &str,
    terminal_state: &str,
    summary: Option<String>,
) {
    let finish_id = run_id.to_string();
    let state = terminal_state.to_string();
    let _ = run_db(&runtime.db, move |db| {
        db.finish_bot_run(&finish_id, &state, summary.as_deref())
    })
    .await;
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    routine_queue_notify().notify_waiters();
}

enum QueuedPromotionStep {
    Promoted,
    Waiting,
    NotQueued,
    Cancel(&'static str, String),
}

async fn wait_for_queued_routine_promotion(
    spec: &DispatchedRoutineRun,
) -> Result<bool, (&'static str, String)> {
    loop {
        if let Some(ref g) = spec.gate
            && let Err(reason) = g.revalidate().await
        {
            return Err(("CANCELLED", format!("power_gate_deferred:{reason}")));
        }
        let notified = routine_queue_notify().notified();
        tokio::pin!(notified);
        notified.as_mut().enable();
        let db = Arc::clone(&spec.runtime.db);
        let bid = spec.bot_id.clone();
        let rid = spec.routine_id.clone();
        let run_id = spec.run_id.clone();
        let expected_estop_epoch = spec.authorized_estop_epoch;
        let host_mode_wait = spec.runtime.state.current_host_mode();
        let step = run_db(&db, move |d| {
            let (estop_now, _, epoch_now) = d.get_estop_state()?;
            if estop_now || epoch_now != expected_estop_epoch {
                return Ok(QueuedPromotionStep::Cancel(
                    "ESTOPPED",
                    "estop_active".to_string(),
                ));
            }
            if host_mode_wait != crate::config::HostMode::Normal {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "host_boot_hold".to_string(),
                ));
            }
            let promoted = d.try_promote_queued_bot_run(&bid, &rid, &run_id)?;
            if promoted {
                return Ok(QueuedPromotionStep::Promoted);
            }
            let cur_state = d.get_bot_run_state(&run_id)?;
            if cur_state.as_deref() != Some("QUEUED") {
                return Ok(QueuedPromotionStep::NotQueued);
            }
            let bot = d.get_bot(&bid)?;
            let bot_state = bot.get("state").and_then(Value::as_str).unwrap_or("active");
            if bot_state == "estopped" {
                return Ok(QueuedPromotionStep::Cancel(
                    "ESTOPPED",
                    "bot_estopped".to_string(),
                ));
            }
            if bot_state == "paused" {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "scope_paused".to_string(),
                ));
            }
            if bot_state == "archived" {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "bot_archived".to_string(),
                ));
            }
            if bot_state != "active" {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "bot_not_active".to_string(),
                ));
            }
            let Ok(routine) = find_owned_bot_routine(d, &bid, &rid) else {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "routine_deleted".to_string(),
                ));
            };
            if routine
                .get("state")
                .and_then(Value::as_str)
                .is_some_and(|s| s.eq_ignore_ascii_case("needs_you"))
            {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "routine_needs_you".to_string(),
                ));
            }
            let paused = routine
                .get("paused")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || routine
                    .get("watchDisabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                || routine.get("state").and_then(Value::as_str) == Some("paused");
            if paused {
                return Ok(QueuedPromotionStep::Cancel(
                    "CANCELLED",
                    "routine_paused".to_string(),
                ));
            }
            Ok(QueuedPromotionStep::Waiting)
        })
        .await;
        match step {
            Ok(QueuedPromotionStep::Promoted) => {
                sync_db_events_and_notify(&spec.runtime.db, &spec.runtime.realtime).await;
                return Ok(true);
            }
            Ok(QueuedPromotionStep::Waiting) => {}
            Ok(QueuedPromotionStep::NotQueued) => {
                return Ok(false);
            }
            Ok(QueuedPromotionStep::Cancel(terminal, reason)) => {
                return Err((terminal, reason));
            }
            Err(err) => {
                let terminal = if matches!(
                    err,
                    DbError::Forbidden {
                        code: "estop_active",
                        ..
                    }
                ) {
                    "ESTOPPED"
                } else {
                    "FAILED"
                };
                return Err((terminal, err.to_string()));
            }
        }
        tokio::select! {
            _ = notified => {}
            _ = tokio::time::sleep(Duration::from_millis(1000)) => {}
        }
    }
}

struct ActiveRoutineRunGuard {
    state: Arc<BotRuntimeState>,
    run_id: String,
}

impl ActiveRoutineRunGuard {
    fn try_register(state: &Arc<BotRuntimeState>, run_id: &str) -> Option<Self> {
        let inserted = state
            .active_routine_run_ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .insert(run_id.to_string());
        inserted.then(|| Self {
            state: Arc::clone(state),
            run_id: run_id.to_string(),
        })
    }
}

impl Drop for ActiveRoutineRunGuard {
    fn drop(&mut self) {
        self.state
            .active_routine_run_ids
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .remove(&self.run_id);
    }
}

const MAX_PRECHECK_STDOUT_BYTES: usize = 1024 * 1024;
const MAX_PRECHECK_STDERR_BYTES: usize = 64 * 1024;
const PRECHECK_REAP_GRACE: Duration = Duration::from_secs(2);
const ALLOWED_PRECHECK_ENV_VARS: [&str; 5] = ["PATH", "LANG", "LC_ALL", "LC_CTYPE", "TMPDIR"];

enum PrecheckReadErr {
    Overflow,
    Io(std::io::Error),
}

async fn read_precheck_stream_capped<R: tokio::io::AsyncRead + Unpin>(
    mut stream: R,
    limit: usize,
) -> Result<Vec<u8>, PrecheckReadErr> {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        let n = stream.read(&mut chunk).await.map_err(PrecheckReadErr::Io)?;
        if n == 0 {
            return Ok(buf);
        }
        if buf.len().saturating_add(n) > limit {
            return Err(PrecheckReadErr::Overflow);
        }
        buf.extend_from_slice(&chunk[..n]);
    }
}

fn precheck_stderr_preview(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    trimmed.chars().take(200).collect()
}

enum PrecheckExecOutcome {
    Ok(String),
    Failed(String),
    Cancelled(&'static str, String),
}

async fn run_routine_precheck(
    config: &RoutinePrecheckConfig,
    estop_rx: &mut watch::Receiver<u64>,
) -> PrecheckExecOutcome {
    use std::process::Stdio;
    let mut cmd = tokio::process::Command::new(&config.command);
    cmd.args(&config.args)
        .current_dir(std::env::temp_dir())
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    for key in ALLOWED_PRECHECK_ENV_VARS {
        if let Some(val) = std::env::var_os(key) {
            cmd.env(key, val);
        }
    }
    crate::vault::scrub_child_command_env(&mut cmd);
    #[cfg(unix)]
    cmd.process_group(0);

    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => return PrecheckExecOutcome::Failed(format!("precheck_spawn_failed: {err}")),
    };
    let pgid = child.id().unwrap_or(0);
    let mut pg_guard = crate::process_group::ProcessGroupGuard::new(
        (pgid > 0).then_some(pgid),
        PRECHECK_REAP_GRACE,
    );
    let Some(stdout) = child.stdout.take() else {
        crate::process_group::reap_held_process_group(&mut child, pgid, PRECHECK_REAP_GRACE).await;
        pg_guard.disarm();
        return PrecheckExecOutcome::Failed("precheck_missing_stdout".to_string());
    };
    let Some(stderr) = child.stderr.take() else {
        crate::process_group::reap_held_process_group(&mut child, pgid, PRECHECK_REAP_GRACE).await;
        pg_guard.disarm();
        return PrecheckExecOutcome::Failed("precheck_missing_stderr".to_string());
    };

    enum WaitErr {
        StdoutOverflow,
        StderrOverflow,
        Io(std::io::Error),
    }

    let timeout = Duration::from_secs(config.timeout_secs);
    let wait_res = tokio::select! {
        res = tokio::time::timeout(timeout, async {
            tokio::try_join!(
                async { child.wait().await.map_err(WaitErr::Io) },
                async {
                    read_precheck_stream_capped(stdout, MAX_PRECHECK_STDOUT_BYTES)
                        .await
                        .map_err(|err| match err {
                            PrecheckReadErr::Overflow => WaitErr::StdoutOverflow,
                            PrecheckReadErr::Io(e) => WaitErr::Io(e),
                        })
                },
                async {
                    read_precheck_stream_capped(stderr, MAX_PRECHECK_STDERR_BYTES)
                        .await
                        .map_err(|err| match err {
                            PrecheckReadErr::Overflow => WaitErr::StderrOverflow,
                            PrecheckReadErr::Io(e) => WaitErr::Io(e),
                        })
                },
            )
        }) => res,
        _ = estop_rx.changed() => {
            crate::process_group::reap_held_process_group(&mut child, pgid, PRECHECK_REAP_GRACE)
                .await;
            pg_guard.disarm();
            return PrecheckExecOutcome::Cancelled("ESTOPPED", "estop_active".to_string());
        }
    };

    crate::process_group::reap_held_process_group(&mut child, pgid, PRECHECK_REAP_GRACE).await;
    pg_guard.disarm();

    let (status, stdout_bytes, stderr_bytes) = match wait_res {
        Ok(Ok(triple)) => triple,
        Ok(Err(WaitErr::StdoutOverflow)) => {
            return PrecheckExecOutcome::Failed("precheck_stdout_overflow".to_string());
        }
        Ok(Err(WaitErr::StderrOverflow)) => {
            return PrecheckExecOutcome::Failed("precheck_stderr_overflow".to_string());
        }
        Ok(Err(WaitErr::Io(err))) => {
            return PrecheckExecOutcome::Failed(format!("precheck_io_failed: {err}"));
        }
        Err(_) => {
            return PrecheckExecOutcome::Failed(format!(
                "precheck_timeout: {}s",
                config.timeout_secs
            ));
        }
    };

    if !status.success() {
        let preview = precheck_stderr_preview(&stderr_bytes);
        let code_label = match status.code() {
            Some(code) => format!("precheck_exit_{code}"),
            None => "precheck_terminated_by_signal".to_string(),
        };
        if preview.is_empty() {
            return PrecheckExecOutcome::Failed(code_label);
        }
        return PrecheckExecOutcome::Failed(format!("{code_label}: {preview}"));
    }

    PrecheckExecOutcome::Ok(sha256_lower_hex(&stdout_bytes))
}

fn check_routine_run_preflight(
    db: &DeskDb,
    bot_id: &str,
    run_id: &str,
    host_mode: crate::config::HostMode,
    authorized_estop_epoch: i64,
) -> Result<(), DbError> {
    if let Some(cur_state) = db.get_bot_run_state(run_id)?
        && matches!(
            cur_state.as_str(),
            "ESTOPPED" | "CANCELLED" | "DONE" | "FAILED" | "QUIET_SKIP" | "NEEDS_YOU"
        )
    {
        return Err(DbError::Conflict {
            code: "routine_run_already_terminal",
            message: format!("Routine run {run_id} is already {cur_state}"),
        });
    }
    let (estop_now, _, epoch_now) = db.get_estop_state()?;
    let bot_paused = crate::policy_shadow::is_bot_scope_paused(db, bot_id);
    if let Err(reason) =
        crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
            host_mode,
            estop: estop_now || epoch_now != authorized_estop_epoch,
            scope_paused: bot_paused,
            project_paused: false,
        })
    {
        return Err(crate::policy_shadow::stop_deny_db_error(reason));
    }
    if let Some(err) = bot_turn_provider_rejection(
        db,
        bot_id,
        None,
        crate::providers::BotTurnContext::Routine,
        None,
    )? {
        return Err(DbError::Conflict {
            code: crate::providers::CAPABILITY_UNAVAILABLE_CODE,
            message: err.message(),
        });
    }
    Ok(())
}

async fn finish_routine_preflight_err(
    runtime: &BotChatRuntime,
    run_id: &str,
    err: DbError,
    gate: Option<BeforeDeliveryGate>,
) {
    drop(gate);
    if matches!(
        err,
        DbError::Conflict {
            code: "routine_run_already_terminal",
            ..
        }
    ) {
        return;
    }
    let state = match err {
        DbError::Forbidden {
            code: "estop_active",
            ..
        } => "ESTOPPED",
        DbError::Conflict {
            code: "scope_paused" | "host_boot_hold",
            ..
        } => "CANCELLED",
        _ => "FAILED",
    };
    finish_routine_run(runtime, run_id, state, Some(err.to_string())).await;
}

pub async fn start_resumed_routine_run(
    runtime: BotChatRuntime,
    cut_run_id: String,
    resumed_run_id: String,
) -> Result<(), DbError> {
    let Some(active_guard) = ActiveRoutineRunGuard::try_register(&runtime.state, &resumed_run_id)
    else {
        return Err(DbError::Conflict {
            code: "restart_continue_gone",
            message: "Resumed routine run is already active".to_string(),
        });
    };
    let claimed = match run_db(&runtime.db, move |db| {
        db.claim_routine_run_continue(&cut_run_id)
    })
    .await
    {
        Ok(claimed) => claimed,
        Err(err) => {
            drop(active_guard);
            return Err(err);
        }
    };
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    let prompt = format!(
        "This is an automatic notice from the server. It is not a message, an answer, or an approval from the user. Approvals given before the server stopped no longer apply.\n\nThe server stopped before the previous run finished. Some of the work may already be done. Check the current state first, then continue without repeating completed work.\n\nLast request:\n{}",
        claimed.prompt
    );
    tokio::spawn(execute_dispatched_routine_run(
        DispatchedRoutineRun {
            runtime,
            bot_id: claimed.bot_id,
            routine_id: claimed.routine_id,
            run_id: claimed.run_id,
            prompt,
            deep_drill: claimed.deep_drill,
            workflow_id: claimed.workflow_id,
            workflow_run_id: claimed.workflow_run_id,
            initially_queued: false,
            authorized_estop_epoch: claimed.estop_epoch,
            gate: None,
            initiator_kind: UsageInitiatorKind::parse(&claimed.initiator_kind),
        },
        active_guard,
    ));
    Ok(())
}

async fn execute_dispatched_routine_run(
    spec: DispatchedRoutineRun,
    _active_run_guard: ActiveRoutineRunGuard,
) {
    if spec.initially_queued {
        match wait_for_queued_routine_promotion(&spec).await {
            Ok(true) => {}
            Ok(false) => {
                drop(spec.gate);
                return;
            }
            Err((terminal, reason)) => {
                drop(spec.gate);
                finish_routine_run(&spec.runtime, &spec.run_id, terminal, Some(reason)).await;
                return;
            }
        }
    }
    let DispatchedRoutineRun {
        runtime,
        bot_id,
        routine_id,
        run_id,
        prompt,
        deep_drill,
        workflow_id,
        workflow_run_id,
        initially_queued: _,
        authorized_estop_epoch,
        gate,
        initiator_kind,
    } = spec;
    if let Some(ref g) = gate
        && let Err(reason) = g.revalidate().await
    {
        drop(gate);
        finish_routine_run(
            &runtime,
            &run_id,
            "CANCELLED",
            Some(format!("power_gate_deferred:{reason}")),
        )
        .await;
        return;
    }
    let mut estop_rx = runtime.state.subscribe_estop_sweep();
    let pre_bot_id = bot_id.clone();
    let pre_routine_id = routine_id.clone();
    let pre_run_id = run_id.clone();
    let pre_host_mode = runtime.state.current_host_mode();
    let precheck_state = run_db(&runtime.db, move |db| {
        check_routine_run_preflight(
            db,
            &pre_bot_id,
            &pre_run_id,
            pre_host_mode,
            authorized_estop_epoch,
        )?;
        let precheck = db.read_routine_precheck_state(&pre_bot_id, &pre_routine_id)?;
        if precheck.is_some() {
            let _ = db.mark_bot_run_precheck(&pre_run_id)?;
        }
        Ok(precheck)
    })
    .await;
    let precheck_info = match precheck_state {
        Ok(info) => info,
        Err(err) => {
            finish_routine_preflight_err(&runtime, &run_id, err, gate).await;
            return;
        }
    };
    let mut pending_precheck_commit: Option<(RoutinePrecheckConfig, String)> = None;
    if let Some((precheck_cfg, last_sha)) = precheck_info {
        let precheck_outcome = run_routine_precheck(&precheck_cfg, &mut estop_rx).await;
        if let PrecheckExecOutcome::Cancelled(terminal, reason) = precheck_outcome {
            drop(gate);
            finish_routine_run(&runtime, &run_id, terminal, Some(reason)).await;
            return;
        }
        if let Some(ref g) = gate
            && let Err(reason) = g.revalidate().await
        {
            drop(gate);
            finish_routine_run(
                &runtime,
                &run_id,
                "CANCELLED",
                Some(format!("power_gate_deferred:{reason}")),
            )
            .await;
            return;
        }
        let post_bot_id = bot_id.clone();
        let post_run_id = run_id.clone();
        let post_host_mode = runtime.state.current_host_mode();
        if let Err(err) = run_db(&runtime.db, move |db| {
            check_routine_run_preflight(
                db,
                &post_bot_id,
                &post_run_id,
                post_host_mode,
                authorized_estop_epoch,
            )
        })
        .await
        {
            finish_routine_preflight_err(&runtime, &run_id, err, gate).await;
            return;
        }
        match precheck_outcome {
            PrecheckExecOutcome::Failed(err_msg) => {
                let bid = bot_id.clone();
                let rid = routine_id.clone();
                let run_id_f = run_id.clone();
                let cfg_f = precheck_cfg.clone();
                let rec_res = run_db(&runtime.db, move |db| {
                    db.record_routine_precheck_failure(&bid, &rid, &run_id_f, &cfg_f, &err_msg)
                })
                .await;
                drop(gate);
                if let Err(err) = rec_res {
                    finish_routine_run(
                        &runtime,
                        &run_id,
                        "FAILED",
                        Some(format!("precheck_record_failed: {err}")),
                    )
                    .await;
                    return;
                }
                sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
                routine_queue_notify().notify_waiters();
                return;
            }
            PrecheckExecOutcome::Ok(sha) if last_sha.as_deref() == Some(sha.as_str()) => {
                let bid = bot_id.clone();
                let rid = routine_id.clone();
                let run_id_s = run_id.clone();
                let cfg_s = precheck_cfg.clone();
                let rec_res = run_db(&runtime.db, move |db| {
                    db.record_routine_precheck_quiet_skip(&bid, &rid, &run_id_s, &cfg_s, &sha)
                })
                .await;
                drop(gate);
                if let Err(err) = rec_res {
                    finish_routine_run(
                        &runtime,
                        &run_id,
                        "FAILED",
                        Some(format!("precheck_record_failed: {err}")),
                    )
                    .await;
                    return;
                }
                sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
                routine_queue_notify().notify_waiters();
                return;
            }
            PrecheckExecOutcome::Ok(sha) => {
                let bid = bot_id.clone();
                let rid = routine_id.clone();
                let run_id_m = run_id.clone();
                let cfg_m = precheck_cfg.clone();
                if let Err(err) = run_db(&runtime.db, move |db| {
                    db.mark_bot_run_running_after_precheck(&bid, &rid, &run_id_m, &cfg_m)
                })
                .await
                {
                    drop(gate);
                    finish_routine_run(
                        &runtime,
                        &run_id,
                        "FAILED",
                        Some(format!("precheck_record_failed: {err}")),
                    )
                    .await;
                    return;
                }
                pending_precheck_commit = Some((precheck_cfg, sha));
            }
            PrecheckExecOutcome::Cancelled(terminal, reason) => {
                drop(gate);
                finish_routine_run(&runtime, &run_id, terminal, Some(reason)).await;
                return;
            }
        }
    }
    let prep_bot_id = bot_id.clone();
    let prep_run_id = run_id.clone();
    let prep_host_mode = runtime.state.current_host_mode();
    let prep_body = json!({
        "content": prompt,
        "clientMessageId": format!("routine:{routine_id}:{run_id}"),
        "deepDrill": deep_drill,
        "workflowId": workflow_id,
        "workflowRunId": workflow_run_id,
    });
    let prepared = run_db(&runtime.db, move |db| {
        check_routine_run_preflight(
            db,
            &prep_bot_id,
            &prep_run_id,
            prep_host_mode,
            authorized_estop_epoch,
        )?;
        prepare_bot_chat_turn(db, &prep_bot_id, &prep_body, BotChatOrigin::Routine)
    })
    .await;

    let turn = match prepared {
        Ok((_, Some(mut turn))) => {
            turn.initiator_kind = initiator_kind;
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            turn
        }
        Ok((_, None)) => {
            finish_routine_run(&runtime, &run_id, "DONE", None).await;
            return;
        }
        Err(err) => {
            finish_routine_preflight_err(&runtime, &run_id, err, gate).await;
            return;
        }
    };

    let _manual_awake_guard = gate
        .is_none()
        .then(|| {
            runtime
                .state
                .power_gate()
                .map(|pg| pg.power().hold_awake("manual-routine-run"))
        })
        .flatten();

    let (_cancel_guard, mut cancel_rx) = crate::bot_chat_runner::register_active_bot_turn(
        &runtime.state,
        turn.conversation_id.clone(),
    );
    let outcome =
        execute_bot_turn_with_gate(&runtime, &turn, Some(&mut cancel_rx), gate.as_ref()).await;
    drop(_cancel_guard);
    drop(_manual_awake_guard);
    drop(gate);
    let (terminal_state, error_summary) = match outcome {
        Ok(BotTurnOutcome::Completed(_)) => {
            if let Some((cfg, sha)) = pending_precheck_commit.take() {
                let bid = bot_id.clone();
                let rid = routine_id.clone();
                let run_id_c = run_id.clone();
                if let Err(err) = run_db(&runtime.db, move |db| {
                    let _ =
                        db.record_routine_precheck_changed(&bid, &rid, &run_id_c, &cfg, &sha)?;
                    Ok(())
                })
                .await
                {
                    eprintln!(
                        "[schedule] failed to commit precheck sha for routine {bot_id}:{routine_id} ({run_id}): {err}"
                    );
                }
            }
            ("DONE", None)
        }
        Ok(BotTurnOutcome::Deferred { reason }) => {
            ("CANCELLED", Some(format!("power_gate_deferred:{reason}")))
        }
        Err(err) => {
            let state = match err.code {
                "estop_active" => "ESTOPPED",
                "turn_cancelled" => "CANCELLED",
                _ => "FAILED",
            };
            (state, Some(format!("{}: {}", err.code, err.message)))
        }
    };
    finish_routine_run(&runtime, &run_id, terminal_state, error_summary).await;
}

pub async fn run_routine_scheduler_tick(
    runtime: &BotChatRuntime,
    power_gate: &Arc<PowerGate>,
    scheduler_state: &mut RoutineSchedulerState,
    tick_now: i64,
    shutdown_rx: &watch::Receiver<bool>,
) {
    power_gate.refresh().await;
    let power = power_gate.power();
    if !power.check_full_wake() {
        return;
    }
    routine_queue_notify().notify_waiters();
    scheduler_state.host_mode = runtime.state.current_host_mode();
    let initial_epoch = power.current_epoch();
    if *shutdown_rx.borrow() {
        return;
    }
    let live_ids: std::collections::HashSet<String> = runtime
        .state
        .active_routine_run_ids
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let promo_db = Arc::clone(&runtime.db);
    let promo_host_mode = scheduler_state.host_mode;
    if let Ok(Ok(ready_runs)) = tokio::task::spawn_blocking(move || {
        if crate::policy_shadow::enforce_stop_policy(&promo_db, promo_host_mode, false, false)
            .is_err()
        {
            return Ok(Vec::new());
        }
        promo_db.list_ready_queued_routine_runs_excluding(&live_ids)
    })
    .await
    {
        for candidate in ready_runs {
            let Some(run_id) = candidate.get("runId").and_then(Value::as_str) else {
                continue;
            };
            let Some(bot_id) = candidate.get("botId").and_then(Value::as_str) else {
                continue;
            };
            let Some(routine_id) = candidate.get("routineId").and_then(Value::as_str) else {
                continue;
            };
            let meta = candidate.get("meta").cloned().unwrap_or_else(|| json!({}));
            let critical = extract_routine_critical(&candidate, &meta);
            let quiet_hours = normalize_quiet_hours(meta.get("quietHours")).ok().flatten();
            let default_offset =
                resolve_timezone_offset(meta.get("timezone").and_then(Value::as_str), 0);
            if !critical
                && quiet_hours.as_ref().is_some_and(|qh| {
                    slot_in_quiet_hours_for_meta(tick_now, qh, &meta, default_offset)
                })
            {
                continue;
            }
            power_gate.refresh().await;
            let current_power = power_gate.power();
            if *shutdown_rx.borrow()
                || !current_power.check_full_wake()
                || current_power.current_epoch() != initial_epoch
            {
                break;
            }
            let reason = format!("routine:{bot_id}:{routine_id}");
            let Ok(lease) = current_power.begin_run(&reason) else {
                break;
            };
            let Some(active_guard) = ActiveRoutineRunGuard::try_register(&runtime.state, run_id)
            else {
                drop(lease);
                continue;
            };
            let p_bid = bot_id.to_string();
            let p_rid = routine_id.to_string();
            let p_run_id = run_id.to_string();
            let promoted_epoch = run_db(&runtime.db, move |db| {
                if db.try_promote_queued_bot_run(&p_bid, &p_rid, &p_run_id)? {
                    Ok(Some(db.get_estop_epoch()?))
                } else {
                    Ok(None)
                }
            })
            .await;
            let Ok(Some(authorized_estop_epoch)) = promoted_epoch else {
                drop(active_guard);
                drop(lease);
                continue;
            };
            sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
            let prompt = candidate
                .get("queuedPrompt")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string)
                .unwrap_or_else(|| resolve_routine_prompt(routine_id, &meta));
            let deep_drill = candidate
                .get("deepDrill")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let workflow_id = candidate
                .get("queuedWorkflowId")
                .and_then(Value::as_str)
                .map(ToString::to_string)
                .or_else(|| extract_workflow_id(&meta));
            let workflow_run_id = candidate
                .get("workflowRunId")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            let rt = BotChatRuntime {
                db: Arc::clone(&runtime.db),
                state: Arc::clone(&runtime.state),
                realtime: Arc::clone(&runtime.realtime),
                data_dir: runtime.data_dir.clone(),
            };
            tokio::spawn(execute_dispatched_routine_run(
                DispatchedRoutineRun {
                    runtime: rt,
                    bot_id: bot_id.to_string(),
                    routine_id: routine_id.to_string(),
                    run_id: run_id.to_string(),
                    prompt,
                    deep_drill,
                    workflow_id,
                    workflow_run_id,
                    initially_queued: false,
                    authorized_estop_epoch,
                    gate: Some(BeforeDeliveryGate::new(Arc::clone(power_gate), lease)),
                    initiator_kind: UsageInitiatorKind::parse(
                        candidate
                            .get("initiatorKind")
                            .and_then(Value::as_str)
                            .unwrap_or_default(),
                    ),
                },
                active_guard,
            ));
        }
    }
    let prev_state = scheduler_state.clone();
    let tick_db = Arc::clone(&runtime.db);
    let tick_data_dir = runtime.data_dir.clone();
    let Ok((mut next_state, due_res)) = tokio::task::spawn_blocking(move || {
        let mut st = prev_state;
        let due = collect_due_routine_slots_in_dir(&tick_db, &tick_data_dir, &mut st, tick_now);
        (st, due)
    })
    .await
    else {
        *scheduler_state = RoutineSchedulerState::new(now_millis());
        return;
    };
    let Some(due_slots) = due_res.ok().filter(|s| !s.is_empty()) else {
        *scheduler_state = next_state;
        return;
    };
    power_gate.refresh().await;
    let current_power = power_gate.power();
    if !current_power.check_full_wake() || current_power.current_epoch() != initial_epoch {
        return;
    }
    let mut interrupted = false;
    let mut failed_routine_ids: HashSet<(String, String)> = HashSet::new();
    for slot in due_slots {
        if *shutdown_rx.borrow()
            || !current_power.check_full_wake()
            || current_power.current_epoch() != initial_epoch
        {
            interrupted = true;
            break;
        }
        let pre_slot_key = (slot.bot_id.clone(), slot.routine_id.clone());
        if failed_routine_ids.contains(&pre_slot_key) {
            continue;
        }
        let reason = format!("routine:{}:{}", slot.bot_id, slot.routine_id);
        let Ok(lease) = current_power.begin_run(&reason) else {
            interrupted = true;
            break;
        };
        let claimed_wake = if let Some(wake_spec) = slot.wake_claim.clone() {
            let db_claim = Arc::clone(&runtime.db);
            let bid_c = slot.bot_id.clone();
            let rid_c = slot.routine_id.clone();
            let claim_res = run_db(&db_claim, move |db| {
                use af_desk_db::{
                    ClaimRoutineWakeSlotInput, RoutineWakeClaimOutcome, RoutineWakeCursorStore,
                };
                match db.claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: bid_c,
                    routine_id: rid_c,
                    schedule_version: wake_spec.schedule_version,
                    enabled: true,
                    now_ms: wake_spec.eval_now_ms,
                    candidate_slot_ms: wake_spec.candidate_slot_ms,
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: None,
                })? {
                    RoutineWakeClaimOutcome::Claimed {
                        slot_ms, run_id, ..
                    } => Ok(Some((wake_spec.schedule_version, slot_ms, run_id))),
                    _ => Ok(None),
                }
            })
            .await;
            match claim_res {
                Ok(Some(claimed)) => Some(claimed),
                Ok(None) => {
                    drop(lease);
                    continue;
                }
                Err(_) => {
                    drop(lease);
                    interrupted = true;
                    break;
                }
            }
        } else {
            None
        };
        let slot_key = (slot.bot_id.clone(), slot.routine_id.clone());
        let cursor_advance = slot.cursor_advance;
        let slot_ms = claimed_wake
            .as_ref()
            .map(|(_, s, _)| *s)
            .unwrap_or(slot.slot_ms);
        let rt = BotChatRuntime {
            db: Arc::clone(&runtime.db),
            state: Arc::clone(&runtime.state),
            realtime: Arc::clone(&runtime.realtime),
            data_dir: runtime.data_dir.clone(),
        };
        match dispatch_bot_routine_run_with_context(
            rt,
            slot.bot_id,
            slot.routine_id,
            Some(slot.prompt),
            Some(BeforeDeliveryGate::new(Arc::clone(power_gate), lease)),
            RoutineDispatchContext {
                trigger_source: &slot.trigger_source,
                initiator_kind: UsageInitiatorKind::OwnerRoutine,
                cursor_advance,
            },
        )
        .await
        {
            Ok(_) => {
                next_state
                    .last_dispatched_slot_ms
                    .entry(slot_key.clone())
                    .and_modify(|prev| *prev = (*prev).max(slot_ms))
                    .or_insert(slot_ms);
                scheduler_state
                    .last_dispatched_slot_ms
                    .entry(slot_key)
                    .and_modify(|prev| *prev = (*prev).max(slot_ms))
                    .or_insert(slot_ms);
            }
            Err(err) => {
                failed_routine_ids.insert(slot_key.clone());
                eprintln!(
                    "[schedule] failed to dispatch routine {}:{} (slot={slot_ms}): {err}",
                    slot_key.0, slot_key.1
                );
                if let Some((sched_ver, claimed_slot_ms, run_id)) = claimed_wake {
                    let db_res = Arc::clone(&runtime.db);
                    let bid_r = slot_key.0;
                    let rid_r = slot_key.1;
                    let restore_now = now_millis();
                    let _ = run_db(&db_res, move |db| {
                        let _ = restore_pending_run_once_on_wake_slot(
                            db,
                            &bid_r,
                            &rid_r,
                            sched_ver,
                            claimed_slot_ms,
                            &run_id,
                            restore_now,
                        )?;
                        Ok(())
                    })
                    .await;
                }
            }
        }
    }
    if !interrupted {
        *scheduler_state = next_state;
    }
}

fn worktree_sweep_lock() -> &'static tokio::sync::Mutex<()> {
    static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(tokio::sync::Mutex::default)
}

pub async fn run_worktree_cleanup_tick(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    now_ms: i64,
    lsp_manager: Option<Arc<LspManager>>,
    realtime: Option<Arc<Batch4State>>,
) -> usize {
    run_worktree_cleanup_tick_with_github(
        db,
        data_dir,
        now_ms,
        lsp_manager,
        realtime,
        &GhCli::new(),
    )
    .await
}

pub async fn run_worktree_cleanup_tick_with_github(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    now_ms: i64,
    lsp_manager: Option<Arc<LspManager>>,
    realtime: Option<Arc<Batch4State>>,
    github: &GhCli,
) -> usize {
    let _sweep_guard = worktree_sweep_lock().lock().await;
    let Some(wt_cfg) = WorktreeCleanupPolicy::load(data_dir) else {
        return 0;
    };
    let cutoff_ms = now_ms.saturating_sub((wt_cfg.after_days() as i64).saturating_mul(86_400_000));
    let cutoff_iso = DateTime::<Utc>::from_timestamp_millis(cutoff_ms)
        .unwrap_or_else(Utc::now)
        .to_rfc3339();
    let cutoff = cutoff_iso.clone();
    match run_db(db, move |d| d.begin_worktree_retirement_sweep(&cutoff)).await {
        Ok(true) => {}
        Ok(false) | Err(_) => return 0,
    }
    let mut removed = 0usize;
    loop {
        let pending = match run_db(db, |d| d.list_pending_worktree_retirements(200)).await {
            Ok(list) if !list.is_empty() => list,
            _ => break,
        };
        let mut progressed = false;
        for item in pending {
            if item.has_open_pr {
                let sid = item.session_id;
                let pid = item.project_id;
                let wt_path = item.worktree_path;
                if run_db(db, move |d| {
                    d.complete_pending_worktree_retirement(
                        &sid,
                        &pid,
                        &wt_path,
                        WorktreeRetireState::Idle,
                    )
                })
                .await
                .is_ok_and(|done| done)
                {
                    progressed = true;
                }
                continue;
            }
            let sid = item.session_id;
            let pid = item.project_id;
            let wt_path = item.worktree_path;
            let wt_c = wt_path.clone();
            let pid_c = pid.clone();
            let Ok((probe, approved_repo)) = run_db(db, move |d| {
                let probe = WorktreeIdentity::capture(Path::new(wt_c.trim()));
                let repo = d.get_project(&pid_c).ok().map(|p| PathBuf::from(p.path));
                Ok((probe, repo))
            })
            .await
            else {
                if run_db(db, move |d| {
                    d.complete_pending_worktree_retirement(
                        &sid,
                        &pid,
                        &wt_path,
                        WorktreeRetireState::Idle,
                    )
                })
                .await
                .is_ok_and(|done| done)
                {
                    progressed = true;
                }
                continue;
            };
            if wt_cfg.recheck().is_err() {
                return removed;
            }
            let sid_done = sid.clone();
            let pid_done = pid.clone();
            let wt_done = wt_path.clone();
            let cleanup = SessionWorktreeCleanup {
                db: Arc::clone(db),
                realtime: realtime.clone(),
                session_id: sid,
                worktree_path: wt_path,
                intent: SessionCleanupIntent::Ttl {
                    policy: wt_cfg.clone(),
                    cutoff: cutoff_iso.clone(),
                },
                retirement: WorktreeRetirement {
                    approved_repo_root: approved_repo,
                    probe,
                    lsp_manager: lsp_manager.clone(),
                },
            }
            .begin_with_github(None, github.clone());
            match cleanup.await {
                Ok(result) if result.outcome.is_removed() && result.session.is_some() => {
                    removed += 1;
                    progressed = true;
                }
                kept => {
                    let log_line = match kept {
                        Ok(result) => result.unfinished_log_line(&sid_done),
                        Err(err) => Some(format!(
                            "worktree cleanup: session {sid_done} stopped before it finished: {err}"
                        )),
                    };
                    if let Some(line) = log_line {
                        eprintln!("{line}");
                    }
                    let sid_check = sid_done.clone();
                    let completed = run_db(db, move |d| {
                        let done = d.complete_pending_worktree_retirement(
                            &sid_done,
                            &pid_done,
                            &wt_done,
                            WorktreeRetireState::Idle,
                        )?;
                        if done {
                            return Ok(true);
                        }
                        Ok(d.get_session_worktree_retire_state(&sid_check)?
                            != WorktreeRetireState::Pending)
                    })
                    .await;
                    if completed.is_ok_and(|done| done) {
                        progressed = true;
                    }
                }
            }
        }
        if !progressed {
            break;
        }
    }
    removed
}

struct WorktreeCleanupTimer {
    last_started_ms: i64,
    running: Option<tokio::task::JoinHandle<()>>,
}

impl WorktreeCleanupTimer {
    pub fn new(now_ms: i64) -> Self {
        Self {
            last_started_ms: now_ms,
            running: None,
        }
    }

    fn is_running(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|task| !task.is_finished())
    }

    fn start_if_due(
        &mut self,
        now_ms: i64,
        cleanup: impl Future<Output = ()> + Send + 'static,
    ) -> bool {
        let is_due = now_ms.saturating_sub(self.last_started_ms) >= WORKTREE_CLEANUP_INTERVAL_MS;
        if !is_due || self.is_running() {
            return false;
        }
        self.last_started_ms = now_ms;
        self.running = Some(tokio::spawn(cleanup));
        true
    }
}

pub fn spawn_routine_scheduler(
    db: Arc<DeskDb>,
    state: Arc<BotRuntimeState>,
    realtime: Arc<Batch4State>,
    data_dir: PathBuf,
    power_gate: Arc<PowerGate>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut event_rx = realtime.subscribe();
    let runtime = BotChatRuntime {
        db,
        state,
        realtime,
        data_dir,
    };
    tokio::spawn(async move {
        let mut sched_state = RoutineSchedulerState::new(now_millis());
        let mut worktree_cleanup = WorktreeCleanupTimer::new(now_millis());
        let mut ticker = tokio::time::interval(Duration::from_secs(SCHEDULER_TICK_SECS));
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        let mut events_open = true;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    let tick_now = now_millis();
                    run_routine_scheduler_tick(&runtime, &power_gate, &mut sched_state, tick_now, &shutdown_rx).await;
                    let db = Arc::clone(&runtime.db);
                    let realtime = Arc::clone(&runtime.realtime);
                    let data_dir = runtime.data_dir.clone();
                    let lsp_manager = runtime.state.lsp_manager();
                    worktree_cleanup.start_if_due(tick_now, async move {
                        let _ = run_worktree_cleanup_tick(&db, &data_dir, tick_now, lsp_manager, Some(Arc::clone(&realtime))).await;
                        sync_db_events_and_notify(&db, &realtime).await;
                    });
                }
                ev_res = event_rx.recv(), if events_open => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    match ev_res {
                        Ok(ev) => {
                            if matches!(
                                ev.event_type.as_str(),
                                "bot.chat.message"
                                    | "bot.routine.updated"
                                    | "bot.updated"
                                    | "bots.estop.updated"
                                    | "estop.cleared"
                            ) {
                                run_routine_scheduler_tick(&runtime, &power_gate, &mut sched_state, now_millis(), &shutdown_rx).await;
                            } else if matches!(ev.event_type.as_str(), "bot.run.completed" | "bot.run.failed" | "bot.run.cancelled") {
                                routine_queue_notify().notify_waiters();
                            }
                        }
                        Err(broadcast::error::RecvError::Lagged(_)) => {
                            run_routine_scheduler_tick(&runtime, &power_gate, &mut sched_state, now_millis(), &shutdown_rx).await;
                        }
                        Err(broadcast::error::RecvError::Closed) => {
                            events_open = false;
                        }
                    }
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use af_desk_db::DeskDb;
    use af_desk_db::write::now_millis;
    use chrono::DateTime;
    use serde_json::json;

    use super::{
        ActiveRoutineRunGuard, Batch4State, BotChatRuntime, ParsedCron, ScheduleCalendarQuery,
        WORKTREE_CLEANUP_INTERVAL_MS, WorktreeCleanupTimer, build_schedule_calendar,
        dispatch_bot_routine_run, expand_routine_occurrences, format_schedule_summary,
        parse_natural_language_schedule, resolve_timezone_offset, select_due_slots,
    };

    #[tokio::test]
    async fn worktree_retirement_sweep_waits_for_the_running_one_and_starts_after_it() {
        let hour = WORKTREE_CLEANUP_INTERVAL_MS;
        let finish = Arc::new(tokio::sync::Semaphore::new(0));
        let cleanup = || {
            let finish = Arc::clone(&finish);
            async move {
                let _ = finish.acquire().await;
            }
        };
        let mut timer = WorktreeCleanupTimer::new(0);
        assert!(!timer.start_if_due(hour - 1, cleanup()));
        assert!(timer.start_if_due(hour, cleanup()));
        assert!(!timer.start_if_due(2 * hour, cleanup()));

        finish.add_permits(1);
        tokio::time::timeout(Duration::from_secs(10), async {
            while timer.is_running() {
                tokio::task::yield_now().await;
            }
        })
        .await
        .expect("cleanup finished");
        assert!(timer.start_if_due(2 * hour + 1, cleanup()));
        assert!(!timer.start_if_due(3 * hour, cleanup()));
    }

    fn ts_ms(iso: &str) -> i64 {
        DateTime::parse_from_rfc3339(iso)
            .expect("valid rfc3339")
            .timestamp_millis()
    }

    #[test]
    fn cron_parser_handles_wildcards_steps_ranges_lists_and_sunday_0_or_7() {
        let offset = resolve_timezone_offset(Some("Asia/Seoul"), 540);
        let cron = ParsedCron::parse("*/15 9-10 * * 0,7").expect("parse cron");
        let start = ts_ms("2026-11-29T08:00:00+09:00");
        let end = ts_ms("2026-11-29T11:00:00+09:00");
        let occ = cron.expand_in_range(start, end, offset, 50);
        assert_eq!(
            occ,
            vec![
                ts_ms("2026-11-29T09:00:00+09:00"),
                ts_ms("2026-11-29T09:15:00+09:00"),
                ts_ms("2026-11-29T09:30:00+09:00"),
                ts_ms("2026-11-29T09:45:00+09:00"),
                ts_ms("2026-11-29T10:00:00+09:00"),
                ts_ms("2026-11-29T10:15:00+09:00"),
                ts_ms("2026-11-29T10:30:00+09:00"),
                ts_ms("2026-11-29T10:45:00+09:00"),
            ]
        );

        let range_step = ParsedCron::parse("10-40/15 8 * * 1-5").expect("range step");
        let mon_start = ts_ms("2026-11-30T00:00:00+09:00");
        let mon_end = ts_ms("2026-11-30T23:59:00+09:00");
        assert_eq!(
            range_step.expand_in_range(mon_start, mon_end, offset, 20),
            vec![
                ts_ms("2026-11-30T08:10:00+09:00"),
                ts_ms("2026-11-30T08:25:00+09:00"),
                ts_ms("2026-11-30T08:40:00+09:00"),
            ]
        );

        assert!(ParsedCron::parse("0 9 * *").is_err());
        assert!(ParsedCron::parse("60 9 * * *").is_err());
        assert!(ParsedCron::parse("*/0 9 * * *").is_err());
    }

    #[test]
    fn cron_parser_rejects_impossible_calendar_dates_preserves_or_semantics_and_handles_8y_leap_day()
     {
        for bad in [
            "0 9 30 2 *",
            "0 9 31 2 *",
            "0 9 31 4 *",
            "0 9 31 4,6,9,11 *",
        ] {
            assert!(
                ParsedCron::parse(bad).is_err(),
                "impossible calendar cron {bad} must fail parse upfront"
            );
        }

        let offset = resolve_timezone_offset(Some("UTC"), 0);

        let mar_fallback = ParsedCron::parse("0 9 31 2,3 *").expect("Mar 31 valid");
        let occ_mar = mar_fallback.expand_in_range(
            ts_ms("2026-02-01T00:00:00Z"),
            ts_ms("2026-04-01T00:00:00Z"),
            offset,
            5,
        );
        assert_eq!(occ_mar, vec![ts_ms("2026-03-31T09:00:00Z")]);

        let or_semantics = ParsedCron::parse("0 9 31 2 1").expect("DOM/DOW OR keeps Mondays");
        let occ_or = or_semantics.expand_in_range(
            ts_ms("2026-02-01T00:00:00Z"),
            ts_ms("2026-02-10T00:00:00Z"),
            offset,
            5,
        );
        assert_eq!(
            occ_or,
            vec![ts_ms("2026-02-02T09:00:00Z"), ts_ms("2026-02-09T09:00:00Z"),]
        );

        let leap_cron = ParsedCron::parse("0 9 29 2 *").expect("Feb 29 valid");
        let occ_4y = leap_cron.expand_in_range(
            ts_ms("2024-03-01T00:00:00Z"),
            ts_ms("2024-03-01T00:00:00Z") + super::NEXT_RUN_LOOKAHEAD_MS,
            offset,
            1,
        );
        assert_eq!(occ_4y, vec![ts_ms("2028-02-29T09:00:00Z")]);

        let century_start = ts_ms("2096-02-29T09:00:01Z");
        let occ_8y = leap_cron.expand_in_range(
            century_start,
            century_start.saturating_add(super::NEXT_RUN_LOOKAHEAD_MS),
            offset,
            1,
        );
        assert_eq!(occ_8y, vec![ts_ms("2104-02-29T09:00:00Z")]);
    }

    #[test]
    fn expand_routine_occurrences_covers_all_presets_and_custom_cron() {
        let week_start = ts_ms("2026-11-23T00:00:00+09:00");
        let week_end = ts_ms("2026-11-29T23:59:59+09:00");

        let daily = json!({
            "scheduleMode": "daily",
            "timeOfDay": "09:30",
            "timezone": "Asia/Seoul"
        });
        let daily_occ = expand_routine_occurrences(&daily, week_start, week_end, 540, 100);
        assert_eq!(daily_occ.len(), 7);
        assert_eq!(daily_occ[0], ts_ms("2026-11-23T09:30:00+09:00"));
        assert_eq!(daily_occ[6], ts_ms("2026-11-29T09:30:00+09:00"));
        assert_eq!(format_schedule_summary(&daily), "매일 09:30");

        let weekdays = json!({
            "scheduleMode": "weekdays",
            "timeOfDay": "08:00",
            "timezone": "Asia/Seoul"
        });
        let wd_occ = expand_routine_occurrences(&weekdays, week_start, week_end, 540, 100);
        assert_eq!(wd_occ.len(), 5);
        assert_eq!(wd_occ[0], ts_ms("2026-11-23T08:00:00+09:00"));
        assert_eq!(wd_occ[4], ts_ms("2026-11-27T08:00:00+09:00"));
        assert_eq!(format_schedule_summary(&weekdays), "평일 08:00");

        let weekly = json!({
            "scheduleMode": "weekly",
            "timeOfDay": "14:00",
            "daysOfWeek": ["mon", "wed", "fri"],
            "timezone": "Asia/Seoul"
        });
        let wk_occ = expand_routine_occurrences(&weekly, week_start, week_end, 540, 100);
        assert_eq!(
            wk_occ,
            vec![
                ts_ms("2026-11-23T14:00:00+09:00"),
                ts_ms("2026-11-25T14:00:00+09:00"),
                ts_ms("2026-11-27T14:00:00+09:00"),
            ]
        );
        assert_eq!(format_schedule_summary(&weekly), "매주 월·수·금 14:00");

        let monthly = json!({
            "scheduleMode": "monthly",
            "dayOfMonth": 25,
            "timeOfDay": "10:15",
            "timezone": "Asia/Seoul"
        });
        let mo_occ = expand_routine_occurrences(&monthly, week_start, week_end, 540, 100);
        assert_eq!(mo_occ, vec![ts_ms("2026-11-25T10:15:00+09:00")]);
        assert_eq!(format_schedule_summary(&monthly), "매월 25일 10:15");

        let monthly_cron_only_time = json!({
            "scheduleMode": "monthly",
            "dayOfMonth": 15,
            "cron": "30 14 15 * *",
            "timeOfDay": null,
            "timezone": "Asia/Seoul"
        });
        let mo_cron_start = ts_ms("2026-11-01T00:00:00+09:00");
        let mo_cron_end = ts_ms("2026-11-30T23:59:59+09:00");
        assert_eq!(
            expand_routine_occurrences(
                &monthly_cron_only_time,
                mo_cron_start,
                mo_cron_end,
                540,
                10
            ),
            vec![ts_ms("2026-11-15T14:30:00+09:00")]
        );
        assert_eq!(
            format_schedule_summary(&monthly_cron_only_time),
            "매월 15일 14:30"
        );

        let interval = json!({
            "scheduleMode": "interval",
            "intervalMinutes": 30,
            "timezone": "Asia/Seoul"
        });
        let int_start = ts_ms("2026-11-29T10:05:00+09:00");
        let int_end = ts_ms("2026-11-29T12:00:00+09:00");
        let int_occ = expand_routine_occurrences(&interval, int_start, int_end, 540, 100);
        assert_eq!(
            int_occ,
            vec![
                ts_ms("2026-11-29T10:30:00+09:00"),
                ts_ms("2026-11-29T11:00:00+09:00"),
                ts_ms("2026-11-29T11:30:00+09:00"),
                ts_ms("2026-11-29T12:00:00+09:00"),
            ]
        );
        assert_eq!(format_schedule_summary(&interval), "매 30분");

        let interval_hours = json!({
            "scheduleMode": "interval",
            "intervalHours": 2,
            "timezone": "Asia/Seoul"
        });
        assert_eq!(format_schedule_summary(&interval_hours), "매 2시간");

        let custom = json!({
            "scheduleMode": "custom",
            "cron": "0 18 * * 2,4",
            "timezone": "Asia/Seoul"
        });
        let custom_occ = expand_routine_occurrences(&custom, week_start, week_end, 540, 100);
        assert_eq!(
            custom_occ,
            vec![
                ts_ms("2026-11-24T18:00:00+09:00"),
                ts_ms("2026-11-26T18:00:00+09:00"),
            ]
        );
    }

    #[test]
    fn select_due_slots_advances_safely_without_burst_unless_catch_up() {
        let slots = vec![1_000_000, 1_060_000, 1_120_000, 1_180_000];
        let now_stale = 1_500_000;
        assert!(select_due_slots(&slots, now_stale, "skip", 3).is_empty());

        let now_fresh = 1_200_000;
        assert_eq!(
            select_due_slots(&slots, now_fresh, "skip", 3),
            vec![1_180_000]
        );
        assert_eq!(
            select_due_slots(&slots, now_stale, "run_once", 3),
            vec![1_180_000]
        );
        assert_eq!(
            select_due_slots(&slots, now_stale, "catch_up", 2),
            vec![1_120_000, 1_180_000]
        );
    }

    #[test]
    fn resolve_routine_prompt_prefers_prompt_md_and_falls_back_to_title_and_description() {
        assert_eq!(
            super::resolve_routine_prompt(
                "rt-1",
                &json!({
                    "promptMd": "  Run audit  ",
                    "title": "Audit",
                    "description": "Details"
                })
            ),
            "Run audit"
        );
        assert_eq!(
            super::resolve_routine_prompt(
                "rt-1",
                &json!({
                    "promptMd": "   ",
                    "title": "Daily Digest",
                    "description": "Summarize metrics"
                })
            ),
            "Daily Digest\n\nSummarize metrics"
        );
        assert_eq!(
            super::resolve_routine_prompt(
                "rt-1",
                &json!({
                    "title": "Only Title"
                })
            ),
            "Only Title"
        );
        assert_eq!(
            super::resolve_routine_prompt("rt-1", &json!({})),
            "Run scheduled routine rt-1"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn scheduler_due_slots_dispatch_executes_deep_drill_bot_and_respects_estop() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Arc;
        use std::time::Duration;

        use af_desk_db::DeskDb;

        use super::{
            BotChatRuntime, RoutineSchedulerState, collect_due_routine_slots,
            dispatch_bot_routine_run,
        };
        use crate::event_hub::Batch4State;

        let dir = std::env::temp_dir().join(format!("sched-dispatch-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"));
        let state = Arc::new(crate::runtime_state::BotRuntimeState::new(Arc::new(
            crate::runtime_state::ExecEnvState::default(),
        )));
        let realtime = Arc::new(Batch4State::default());

        let count_file = dir.join("cli-count.txt");
        let cli = dir.join("deep-drill-cli.sh");
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\n\
                 set -eu\n\
                 printf 'call\\n' >> \"{}\"\n\
                 printf '%s\\n' '{{\"thread_id\":\"dd-sched\",\"last_agent_message\":\"<rewritten_prompt>Check ledger</rewritten_prompt>\"}}'\n",
                count_file.display()
            ),
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *state.env.test_provider_bin.lock().expect("lock") = Some(cli);

        let bot = db
            .create_bot(&json!({
                "displayName": "Deep Drill Sched",
                "role": "analyst",
                "agentHarness": "codex",
                "executionMode": "rewrite_and_execute"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        let rt = db
            .create_bot_routine(
                &bot_id,
                &json!({
                    "routineId": "every-15m",
                    "title": "15m Deep Check",
                    "scheduleMode": "interval",
                    "intervalMinutes": 15,
                    "timezone": "UTC",
                    "paused": false,
                    "promptMd": "Inspect scheduled metrics"
                }),
            )
            .expect("create routine");
        let routine_id = rt["routineId"].as_str().expect("routineId").to_string();

        let t0 = 1_764_000_000_000i64;
        let mut sched_state = RoutineSchedulerState::new(t0 - 10_000);
        let due =
            collect_due_routine_slots(&db, &mut sched_state, t0 + 905_000).expect("collect due");
        assert_eq!(due.len(), 1);

        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };
        let run = dispatch_bot_routine_run(
            runtime,
            due[0].bot_id.clone(),
            due[0].routine_id.clone(),
            Some(due[0].prompt.clone()),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .await
        .expect("dispatch run");
        let run_id = run["runId"].as_str().expect("runId").to_string();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let runs = db.list_bot_runs(&bot_id).expect("list runs");
            if runs
                .iter()
                .any(|r| r["runId"] == run_id && r["state"] == "DONE")
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for dispatched deep drill routine run"
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }

        assert!(
            !db.has_active_bot_routine_run(&bot_id, &routine_id)
                .expect("overlap cleared")
        );
        let cli_calls = fs::read_to_string(&count_file)
            .expect("count file")
            .lines()
            .count();
        assert_eq!(cli_calls, 2, "expected 2 passes for deep drill bot");
        let msgs = db
            .list_bot_chat_messages(&bot_id, None)
            .expect("list messages");
        assert!(
            msgs.iter().any(|m| m["role"] == "assistant"
                && m["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("2단계 · 자동 실행 결과"))),
            "expected deep drill combined result in bot messages"
        );

        let estop_run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": routine_id }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create run for estop check");
        let estop_run_id = estop_run["runId"].as_str().expect("estop runId");
        db.set_estop(true).expect("enable estop");
        let finish_after_estop = db
            .finish_bot_run(estop_run_id, "FAILED", Some("late error"))
            .expect("idempotent finish after estop");
        assert_eq!(finish_after_estop["state"], "ESTOPPED");
        assert_eq!(finish_after_estop["alreadyTerminal"], true);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn scheduled_routine_run_rejects_unexpected_permissions_without_blocking() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Arc;
        use std::time::Duration;

        use af_desk_db::DeskDb;

        use super::{BotChatRuntime, dispatch_bot_routine_run};
        use crate::event_hub::Batch4State;

        let dir = std::env::temp_dir().join(format!("sched-perm-deny-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"));
        let state = Arc::new(crate::runtime_state::BotRuntimeState::new(Arc::new(
            crate::runtime_state::ExecEnvState::default(),
        )));
        let realtime = Arc::new(Batch4State::default());

        let log = dir.join("sched-agy.log");
        let cli = dir.join("sched-agy-cli.sh");
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\n\
                 LOG='{}'\n\
                 while IFS= read -r line; do\n\
                   id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
                   case \"$line\" in\n\
                     *'\"method\":\"initialize\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"sessionCapabilities\":{{\"close\":{{}}}}}}}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/new\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"sched-acp-1\",\"modes\":{{\"currentModeId\":\"default\",\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}}}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/set_mode\"'*|*'\"method\":\"session/set_config_option\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"currentModeId\":\"plan\"}}}}\\n' \"$id\" ;;\n\
                     *'\"method\":\"session/prompt\"'*)\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"id\":801,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"sched-acp-1\",\"toolCall\":{{\"toolCallId\":\"exec_1\",\"kind\":\"execute\"}},\"options\":[{{\"optionId\":\"allow\",\"kind\":\"allow_once\"}},{{\"optionId\":\"deny\",\"kind\":\"reject_once\"}}]}}}}\\n'\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"id\":802,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"sched-acp-1\",\"toolCall\":{{\"toolCallId\":\"interaction_confirm\",\"kind\":\"other\"}},\"options\":[{{\"optionId\":\"always\",\"kind\":\"allow_always\"}}]}}}}\\n'\n\
                       IFS= read -r r1\n\
                       IFS= read -r r2\n\
                       printf 'PERM1 %s\\nPERM2 %s\\n' \"$r1\" \"$r2\" >> \"$LOG\"\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"sched-acp-1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"scheduled audit ok\"}}}}}}}}\\n'\n\
                       printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$id\"\n\
                       ;;\n\
                     *'\"method\":\"session/close\"'*) printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ; exit 0 ;;\n\
                   esac\n\
                 done\n",
                log.display()
            ),
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *state.env.test_provider_bin.lock().expect("lock") = Some(cli);

        let bot = db
            .create_bot(&json!({
                "displayName": "Unattended Guard Bot",
                "role": "ops",
                "agentHarness": "agy",
                "executionMode": "single_pass"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-perm-guard",
                "title": "Nightly Guard",
                "scheduleMode": "interval",
                "intervalMinutes": 15,
                "timezone": "UTC",
                "paused": false,
                "promptMd": "Check telemetry only"
            }),
        )
        .expect("create routine");

        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };
        let run = dispatch_bot_routine_run(
            runtime,
            bot_id.clone(),
            "rt-perm-guard".to_string(),
            None,
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .await
        .expect("dispatch routine run");
        let run_id = run["runId"].as_str().expect("runId").to_string();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let failed_run = loop {
            let runs = db.list_bot_runs(&bot_id).expect("list runs");
            if let Some(found) = runs.iter().find(|r| r["runId"] == run_id) {
                if found["state"] == "FAILED" {
                    break found.clone();
                }
                if found["state"] == "DONE" {
                    panic!("unattended agy routine run must fail closed: {found}");
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "scheduled routine run hung: {:?}",
                runs
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        assert_eq!(failed_run["state"], "FAILED");
        assert!(
            !log.exists(),
            "unattended agy routine must never spawn ACP CLI"
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn parse_natural_language_schedule_handles_korean_english_relative_and_deep_drill() {
        let now = ts_ms("2026-12-04T00:10:00+09:00");

        let daily = parse_natural_language_schedule(
            "매일 밤 10시 딥드릴로 업스트림 기능 비교 분석",
            540,
            now,
        )
        .expect("parse daily");
        assert_eq!(daily["scheduleMode"], "daily");
        assert_eq!(daily["timeOfDay"], "22:00");
        assert_eq!(daily["cron"], "0 22 * * *");
        assert_eq!(daily["deepDrill"], true);

        let weekdays = parse_natural_language_schedule("평일 오전 9시 30분 PR 요약", 540, now)
            .expect("parse weekdays");
        assert_eq!(weekdays["scheduleMode"], "weekdays");
        assert_eq!(weekdays["timeOfDay"], "09:30");
        assert_eq!(weekdays["cron"], "30 9 * * 1-5");
        assert_eq!(weekdays["deepDrill"], false);

        let weekly =
            parse_natural_language_schedule("매주 월,수,금 오후 2시 반 주간 리포트", 540, now)
                .expect("parse weekly");
        assert_eq!(weekly["scheduleMode"], "weekly");
        assert_eq!(weekly["timeOfDay"], "14:30");
        assert_eq!(weekly["cron"], "30 14 * * 1,3,5");

        let monthly = parse_natural_language_schedule("매월 15일 오전 8시 비용 점검", 540, now)
            .expect("parse monthly");
        assert_eq!(monthly["scheduleMode"], "monthly");
        assert_eq!(monthly["dayOfMonth"], 15);
        assert_eq!(monthly["cron"], "0 8 15 * *");

        let interval = parse_natural_language_schedule("30분마다 서버 상태 확인", 540, now)
            .expect("parse interval");
        assert_eq!(interval["scheduleMode"], "custom");
        assert_eq!(interval["cron"], "*/30 * * * *");

        let relative =
            parse_natural_language_schedule("1분 뒤에 딥드릴로 경쟁 제품 비교 조사", 540, now)
                .expect("parse relative");
        assert_eq!(relative["scheduleMode"], "daily");
        assert_eq!(relative["timeOfDay"], "00:11");
        assert_eq!(relative["cron"], "11 0 * * *");
        assert_eq!(relative["deepDrill"], true);
        assert_eq!(relative["relativeMinutes"], 1);

        let english =
            parse_natural_language_schedule("Every weekday at 9:30 am deep drill check", 540, now)
                .expect("parse english");
        assert_eq!(english["scheduleMode"], "weekdays");
        assert_eq!(english["timeOfDay"], "09:30");
        assert_eq!(english["deepDrill"], true);

        let mid_sentence_si =
            parse_natural_language_schedule("시장 동향 매일 밤 10시 보고", 540, now)
                .expect("parse mid-sentence si");
        assert_eq!(mid_sentence_si["timeOfDay"], "22:00");

        let mid_sentence_il =
            parse_natural_language_schedule("매월 작업일 제외 15일 오전 8시 리포트", 540, now)
                .expect("parse mid-sentence il");
        assert_eq!(mid_sentence_il["dayOfMonth"], 15);
        assert_eq!(mid_sentence_il["cron"], "0 8 15 * *");

        assert!(parse_natural_language_schedule("   ", 540, now).is_err());
        assert!(parse_natural_language_schedule(&"a".repeat(4097), 540, now).is_err());
    }

    #[test]
    fn parse_natural_language_schedule_reads_day_lists_ranges_and_yearly_dates() {
        let now = ts_ms("2026-12-04T00:10:00+09:00");
        let cases = [
            ("월수금 7시 운동", "weekly", "0 7 * * 1,3,5"),
            ("월수금마다 7시 운동", "weekly", "0 7 * * 1,3,5"),
            ("화목 저녁 8시 영어 공부", "weekly", "0 20 * * 2,4"),
            ("매주 월수금 7시 운동", "weekly", "0 7 * * 1,3,5"),
            ("매주 화목 저녁 8시 영어 공부", "weekly", "0 20 * * 2,4"),
            ("매주 화목 영어 공부", "weekly", "0 9 * * 2,4"),
            ("매주 월수금마다 7시 운동", "weekly", "0 7 * * 1,3,5"),
            ("매월 15일 한 번 9시 정산", "monthly", "0 9 15 * *"),
            ("월, 수, 금 9시 점검", "weekly", "0 9 * * 1,3,5"),
            ("월·수·금 9시 점검", "weekly", "0 9 * * 1,3,5"),
            ("월~금 9시 출근 알림", "weekdays", "0 9 * * 1-5"),
            ("월요일부터 금요일까지 9시 점검", "weekdays", "0 9 * * 1-5"),
            ("월부터 수까지 9시 점검", "weekly", "0 9 * * 1,2,3"),
            ("주말 10시 청소", "weekly", "0 10 * * 0,6"),
            ("매주 주말 10시 청소", "weekly", "0 10 * * 0,6"),
            ("주말 제외 9시 점검", "weekdays", "0 9 * * 1-5"),
            ("매일 평일 9시 점검", "weekdays", "0 9 * * 1-5"),
            ("월요일 9시와 목요일 9시 점검", "weekly", "0 9 * * 1,4"),
            ("일주일에 한 번 9시 정리", "weekly", "0 9 * * 1"),
            ("매월 1일과 15일 9시 정산", "custom", "0 9 1,15 * *"),
            ("매년 12월 25일 9시 인사", "custom", "0 9 25 12 *"),
            ("12월25일마다 9시 인사", "custom", "0 9 25 12 *"),
            ("매시간 서버 확인", "custom", "0 * * * *"),
            ("매시 30분 서버 확인", "custom", "30 * * * *"),
            ("평일 30분마다 서버 확인", "custom", "*/30 * * * 1,2,3,4,5"),
            ("mon-fri at 9am standup", "weekdays", "0 9 * * 1-5"),
            ("monday to friday at 9am standup", "weekdays", "0 9 * * 1-5"),
            ("every mon, wed, fri at 7am gym", "weekly", "0 7 * * 1,3,5"),
            ("weekends at 10am cleanup", "weekly", "0 10 * * 0,6"),
            ("every week at 9am review", "weekly", "0 9 * * 1"),
            (
                "yearly on december 25 at 9am greet",
                "custom",
                "0 9 25 12 *",
            ),
            ("every december 25 at 9am greet", "custom", "0 9 25 12 *"),
            (
                "every month on the 5th at 9am billing",
                "monthly",
                "0 9 5 * *",
            ),
            ("hourly server check", "custom", "0 * * * *"),
            ("월요일과 수요일 9시 점검", "weekly", "0 9 * * 1,3"),
            ("화요일과 목요일 8시 영어 공부", "weekly", "0 8 * * 2,4"),
            ("월요일, 수요일, 금요일 9시 회의", "weekly", "0 9 * * 1,3,5"),
            ("월요일 수요일 9시 점검", "weekly", "0 9 * * 1,3"),
            ("월요일 및 수요일 9시 점검", "weekly", "0 9 * * 1,3"),
            ("월요일 · 수요일 9시 점검", "weekly", "0 9 * * 1,3"),
            ("월과 수 9시 점검", "weekly", "0 9 * * 1,3"),
            ("월 수 금 9시 운동", "weekly", "0 9 * * 1,3,5"),
            ("월 · 수 · 금 9시 운동", "weekly", "0 9 * * 1,3,5"),
            ("매주 일,월 9시 정리", "weekly", "0 9 * * 0,1"),
            ("매주 수,월 9시 정리", "weekly", "0 9 * * 1,3"),
            ("일, 수, 금 9시 점검", "weekly", "0 9 * * 0,3,5"),
            ("매주 월,수,금요일 9시 회의", "weekly", "0 9 * * 1,3,5"),
            ("월, 수, 금요일 9시 점검", "weekly", "0 9 * * 1,3,5"),
            ("monday and wednesday at 9am sync", "weekly", "0 9 * * 1,3"),
            (
                "monday, wednesday, friday at 7am gym",
                "weekly",
                "0 7 * * 1,3,5",
            ),
            ("mon and wed at 9am sync", "weekly", "0 9 * * 1,3"),
            ("mon/wed/fri at 9am sync", "weekly", "0 9 * * 1,3,5"),
            ("tue & thu at 9am sync", "weekly", "0 9 * * 2,4"),
            ("매월 1,15일 9시 정산", "custom", "0 9 1,15 * *"),
            ("매월 1, 15일 9시 정산", "custom", "0 9 1,15 * *"),
            ("매월 1~5일 9시 점검", "custom", "0 9 1,2,3,4,5 * *"),
            ("60분마다 점검", "custom", "0 * * * *"),
            ("30분마다 평일 서버 확인", "custom", "*/30 * * * 1,2,3,4,5"),
            ("24시간마다 점검", "daily", "0 9 * * *"),
        ];
        for (text, mode, cron) in cases {
            let parsed = parse_natural_language_schedule(text, 540, now)
                .unwrap_or_else(|err| panic!("{text}: {err}"));
            assert_eq!(parsed["scheduleMode"], mode, "{text}");
            assert_eq!(parsed["cron"], cron, "{text}");
            assert!(ParsedCron::parse(cron).is_ok(), "{text}");
        }
        let yearly = parse_natural_language_schedule("매년 12월 25일 9시 성탄 인사", 540, now)
            .expect("parse yearly");
        assert_eq!(yearly["scheduleSummary"], "매년 12월 25일 09:00");
        assert_eq!(yearly["title"], "성탄 인사");
        let listed = parse_natural_language_schedule("월수금 7시 운동 기록", 540, now)
            .expect("parse compact days");
        assert_eq!(listed["daysOfWeek"], serde_json::json!([1, 3, 5]));
        assert_eq!(listed["scheduleSummary"], "매주 월·수·금 07:00");
        assert_eq!(listed["title"], "운동 기록");
    }

    #[test]
    fn parse_natural_language_schedule_rejects_what_it_cannot_repeat() {
        let now = ts_ms("2026-12-04T00:10:00+09:00");
        let cases = [
            ("내일 오후 3시에 회의 준비", "한 번만"),
            ("내일 오후3시 회의 준비", "한 번만"),
            ("내일오후3시 회의 준비", "한 번만"),
            ("모레 아침 9시 보고", "한 번만"),
            ("오늘 저녁 7시 장보기", "한 번만"),
            ("금일 9시 마감 확인", "한 번만"),
            ("12월 25일 9시 인사", "한 번만"),
            ("12월25일 9시 인사", "한 번만"),
            ("12/25 9시 인사", "한 번만"),
            ("2027-01-05 9시 점검", "한 번만"),
            ("25일 9시 정산", "한 번만"),
            ("다음 주 월요일 10시 발표", "한 번만"),
            ("이번 주 금요일 5시 마감", "한 번만"),
            ("3일 뒤 9시 확인", "한 번만"),
            ("일주일 후에 확인", "한 번만"),
            ("9시에 한 번만 알려 줘", "한 번만"),
            ("tomorrow at 3pm prepare the meeting", "한 번만"),
            ("remind me tomorrow", "한 번만"),
            ("on december 25 at 9am greet", "한 번만"),
            ("dec 25 9am greet", "한 번만"),
            ("next monday at 10am demo", "한 번만"),
            ("in 3 days check the build", "한 번만"),
            ("격주 월요일 10시 정리", "격주"),
            ("매주 월요일 격주로 10시 정리", "격주"),
            ("격일 9시 점검", "격주"),
            ("2주마다 월요일 10시 정리", "격주"),
            ("두 주에 한 번 10시 정리", "격주"),
            ("3일마다 9시 점검", "격주"),
            ("이틀에 한 번 9시 점검", "격주"),
            ("3개월마다 9시 정산", "격주"),
            ("분기마다 9시 정산", "격주"),
            ("90분마다 점검", "격주"),
            ("48시간마다 점검", "격주"),
            ("every other monday at 10am sync", "격주"),
            ("every 2 weeks at 10am sync", "격주"),
            ("biweekly monday 10am sync", "격주"),
            ("매월 말일 9시 정산", "말일"),
            ("매월 마지막 날 9시 정산", "말일"),
            ("매월 첫째 주 월요일 9시 회의", "말일"),
            ("매월 마지막 주 금요일 9시 회의", "말일"),
            ("first monday of every month at 9am", "말일"),
            ("last day of every month at 9am", "말일"),
            ("평일 9시 공휴일 제외 점검", "공휴일"),
            ("영업일마다 9시 점검", "공휴일"),
            ("every business day at 9am check", "공휴일"),
            ("12월 25일부터 매일 9시 점검", "시작하는 날"),
            ("월요일 제외 매일 9시 점검", "빼는 요일"),
            ("일주일에 세 번 9시 운동", "몇 번만"),
            ("주 3회 9시 운동", "몇 번만"),
            ("매년 9시 점검", "매년"),
            ("매년 2월 30일 9시 점검", "매년"),
            ("매년 12월 25일과 1월 1일 9시 인사", "매년"),
            ("두 시간마다 서버 확인", "간격"),
            ("한 시간마다 점검", "간격"),
            ("두시간마다 점검", "간격"),
            ("매분 확인", "간격"),
            ("시간마다 확인", "간격"),
            ("30분에 한 번 점검", "간격"),
            ("10분 간격으로 확인", "간격"),
            ("every 90 minutes check", "간격"),
            ("every minute check", "간격"),
            ("내일부터 2시간마다 서버 확인", "시작하는 날"),
            ("12월 25일부터 평일 30분마다 서버 확인", "시작하는 날"),
            ("9시부터 18시까지 매시간 확인", "시작하는 날"),
            ("공휴일 제외 평일 30분마다 서버 확인", "공휴일"),
            ("내일 30분마다 확인", "한 번만"),
            ("말일 9시 정산", "말일"),
            ("월말에 정산", "말일"),
            ("매월말 9시 정산", "말일"),
            ("매월말일 9시 정산", "말일"),
            ("12월 25일 금요일 9시 인사", "한 번만"),
            ("12월 25일(금) 9시 인사", "한 번만"),
            ("내일 월요일 9시 회의", "한 번만"),
            ("내일(금) 9시 회의", "한 번만"),
            ("내일오후3시🎉 회의 준비", "한 번만"),
        ];
        for (text, reason) in cases {
            match parse_natural_language_schedule(text, 540, now) {
                Ok(parsed) => panic!("{text}: accepted as {}", parsed["cron"]),
                Err(err) => assert!(err.contains(reason), "{text}: {err}"),
            }
        }
    }

    #[test]
    fn parse_natural_language_schedule_keeps_task_words_out_of_the_cycle() {
        let now = ts_ms("2026-12-04T00:10:00+09:00");
        let cases = [
            ("9시 PR 요약", "daily", "0 9 * * *"),
            ("아무거나", "daily", "0 9 * * *"),
            ("매일 9시 🚀 배포 점검", "daily", "0 9 * * *"),
            ("2027-🚀1-05 9시 점검", "daily", "0 9 * * *"),
            ("월(수)금🔥 7시 운동", "daily", "0 7 * * *"),
            ("매일 9시 12월 매출 요약", "daily", "0 9 * * *"),
            ("매일 9시 12월 25일 행사 준비물 점검", "daily", "0 9 * * *"),
            ("내일 할 일 정리 매일 밤 10시", "daily", "0 22 * * *"),
            ("밤 10시에 내일 할 일 정리", "daily", "0 22 * * *"),
            ("내일 할 일 정리 밤 10시", "daily", "0 22 * * *"),
            ("9시 오늘의 매출 요약", "daily", "0 9 * * *"),
            ("매일 9시 격주 회의록 정리", "daily", "0 9 * * *"),
            ("매일 9시 주말 행사 정리", "daily", "0 9 * * *"),
            ("매일 9시 월말 정산 준비", "daily", "0 9 * * *"),
            ("매일 9시 3일 뒤 만료되는 계정 확인", "daily", "0 9 * * *"),
            ("수금 내역 9시 정리", "daily", "0 9 * * *"),
            ("9시 토목 공사 일지", "daily", "0 9 * * *"),
            ("매일 9시 매시간 매출 집계 정리", "daily", "0 9 * * *"),
            (
                "every day at 9am check the hourly report",
                "daily",
                "0 9 * * *",
            ),
            (
                "every monday at 9am review hourly metrics",
                "weekly",
                "0 9 * * 1",
            ),
            ("every hour check weekday traffic", "custom", "0 * * * *"),
            ("매일 9시 2주마다 바뀌는 당번 알려 줘", "daily", "0 9 * * *"),
            ("9시 3일 뒤 만료되는 계정 확인", "daily", "0 9 * * *"),
            ("9시 나중에 읽을 글 정리", "daily", "0 9 * * *"),
            ("매일 9시 이따 할 일 정리", "daily", "0 9 * * *"),
            ("9시 곧 만료될 인증서 확인", "daily", "0 9 * * *"),
            ("9시에 한 일 후속 정리", "daily", "0 9 * * *"),
            (
                "check invoices due in 3 days every monday 9am",
                "weekly",
                "0 9 * * 1",
            ),
            (
                "매일 9시 3개월마다 갱신하는 인증서 확인",
                "daily",
                "0 9 * * *",
            ),
            ("금일 매출 요약 9시", "daily", "0 9 * * *"),
            ("월요일 9시 일 정리", "weekly", "0 9 * * 1"),
            ("매일 9시 화목한 팀 소식", "daily", "0 9 * * *"),
            (
                "매월 작업일 제외 15일 오전 8시 리포트",
                "monthly",
                "0 8 15 * *",
            ),
            ("매주 월요일 9시 매일 매출 취합", "weekly", "0 9 * * 1"),
            (
                "every day at 9am summarize tomorrow's tasks",
                "daily",
                "0 9 * * *",
            ),
            ("at 9am send today's report", "daily", "0 9 * * *"),
            (
                "every monday at 9am summarize the daily standup",
                "weekly",
                "0 9 * * 1",
            ),
            (
                "every day at 9am review the next week's plan",
                "daily",
                "0 9 * * *",
            ),
            (
                "every day at 9am check biweekly report",
                "daily",
                "0 9 * * *",
            ),
        ];
        for (text, mode, cron) in cases {
            let parsed = parse_natural_language_schedule(text, 540, now)
                .unwrap_or_else(|err| panic!("{text}: {err}"));
            assert_eq!(parsed["scheduleMode"], mode, "{text}");
            assert_eq!(parsed["cron"], cron, "{text}");
            assert_eq!(parsed["relativeMinutes"], serde_json::Value::Null, "{text}");
        }
        let delayed = parse_natural_language_schedule("30분 뒤에 매일 보고 확인", 540, now)
            .expect("parse delay before task words");
        assert_eq!(delayed["relativeMinutes"], 30);
    }

    fn schedule_reading(text: &str) -> String {
        let now = ts_ms("2026-12-04T00:10:00+09:00");
        parse_natural_language_schedule(text, 540, now).map_or_else(
            |_| "refused".to_string(),
            |parsed| match parsed["relativeMinutes"].as_i64() {
                Some(minutes) => format!("delayed {minutes}"),
                None => parsed["cron"].as_str().unwrap_or_default().to_string(),
            },
        )
    }

    #[test]
    fn parse_natural_language_schedule_keeps_the_readings_it_already_had() {
        let korean_times = [
            ("9시", "0 9"),
            ("9시 30분", "30 9"),
            ("오후 2시 30분", "30 14"),
            ("아침 9시", "0 9"),
        ];
        let korean_tasks = [
            "PR 요약",
            "오늘까지 해야 할 일 알려 줘",
            "내일까지 보내야 할 메일 정리",
            "한 번 확인해 줘",
            "매시간 집계 정리",
            "월말 정산 준비",
            "평일 매출 요약",
            "3일 뒤 만료되는 계정 확인",
            "하루 뒤 만료될 계정 확인",
            "후속 조치 확인",
        ];
        let english_times = [
            ("9am", "0 9"),
            ("9 am", "0 9"),
            ("9:30am", "30 9"),
            ("9:30 pm", "30 21"),
        ];
        let english_tasks = [
            "check build",
            "review the hourly report",
            "send today's report",
            "list certificates expiring in 30 days",
            "write standup notes",
            "check the weekday report",
        ];
        let misread = std::collections::HashMap::from([
            ("매일 9시 평일 매출 요약", "0 9 * * 1-5"),
            ("매일 9시 30분 평일 매출 요약", "30 9 * * 1-5"),
            ("매일 9시 30분 후속 조치 확인", "delayed 30"),
            ("매일 오후 2시 30분 평일 매출 요약", "30 14 * * 1-5"),
            ("매일 오후 2시 30분 후속 조치 확인", "delayed 30"),
            ("매일 아침 9시 평일 매출 요약", "0 9 * * 1-5"),
            ("매주 월요일 9시 평일 매출 요약", "0 9 * * 1-5"),
            ("매주 월요일 9시 30분 평일 매출 요약", "30 9 * * 1-5"),
            ("매주 월요일 9시 30분 후속 조치 확인", "delayed 30"),
            ("매주 월요일 오후 2시 30분 평일 매출 요약", "30 14 * * 1-5"),
            ("매주 월요일 오후 2시 30분 후속 조치 확인", "delayed 30"),
            ("매주 월요일 아침 9시 평일 매출 요약", "0 9 * * 1-5"),
            ("평일 9시 30분 후속 조치 확인", "delayed 30"),
            ("평일 오후 2시 30분 후속 조치 확인", "delayed 30"),
            ("월요일 9시와 목요일 9시 평일 매출 요약", "0 9 * * 1-5"),
            (
                "월요일 9시 30분과 목요일 9시 30분 평일 매출 요약",
                "30 9 * * 1-5",
            ),
            (
                "월요일 9시 30분과 목요일 9시 30분 후속 조치 확인",
                "delayed 30",
            ),
            (
                "월요일 오후 2시 30분과 목요일 오후 2시 30분 평일 매출 요약",
                "30 14 * * 1-5",
            ),
            (
                "월요일 오후 2시 30분과 목요일 오후 2시 30분 후속 조치 확인",
                "delayed 30",
            ),
            (
                "월요일 아침 9시와 목요일 아침 9시 평일 매출 요약",
                "0 9 * * 1-5",
            ),
            ("매월 15일 9시 30분 후속 조치 확인", "delayed 30"),
            ("매월 15일 오후 2시 30분 후속 조치 확인", "delayed 30"),
            ("every day at 9am check the weekday report", "0 9 * * 1-5"),
            ("every day at 9 am check the weekday report", "0 9 * * 1-5"),
            (
                "every day at 9:30am check the weekday report",
                "30 9 * * 1-5",
            ),
            (
                "every day at 9:30 pm check the weekday report",
                "30 21 * * 1-5",
            ),
            (
                "every monday at 9am check the weekday report",
                "0 9 * * 1-5",
            ),
            (
                "every monday at 9 am check the weekday report",
                "0 9 * * 1-5",
            ),
            (
                "every monday at 9:30am check the weekday report",
                "30 9 * * 1-5",
            ),
            (
                "every monday at 9:30 pm check the weekday report",
                "30 21 * * 1-5",
            ),
            (
                "monday at 9am and thursday at 9am check the weekday report",
                "0 9 * * 1-5",
            ),
            (
                "monday at 9 am and thursday at 9 am check the weekday report",
                "0 9 * * 1-5",
            ),
            (
                "monday at 9:30am and thursday at 9:30am check the weekday report",
                "30 9 * * 1-5",
            ),
            (
                "monday at 9:30 pm and thursday at 9:30 pm check the weekday report",
                "30 21 * * 1-5",
            ),
        ]);
        let mut cases = Vec::new();
        for (time, at) in korean_times {
            let and = if time.ends_with('시') { "와" } else { "과" };
            for task in korean_tasks {
                cases.push((format!("매일 {time} {task}"), format!("{at} * * *")));
                cases.push((format!("매주 월요일 {time} {task}"), format!("{at} * * 1")));
                cases.push((format!("평일 {time} {task}"), format!("{at} * * 1-5")));
                cases.push((
                    format!("월요일 {time}{and} 목요일 {time} {task}"),
                    format!("{at} * * 1,4"),
                ));
                cases.push((format!("매월 15일 {time} {task}"), format!("{at} 15 * *")));
            }
        }
        for (time, at) in english_times {
            for task in english_tasks {
                cases.push((format!("every day at {time} {task}"), format!("{at} * * *")));
                cases.push((
                    format!("every monday at {time} {task}"),
                    format!("{at} * * 1"),
                ));
                cases.push((
                    format!("every weekday at {time} {task}"),
                    format!("{at} * * 1-5"),
                ));
                cases.push((
                    format!("monday at {time} and thursday at {time} {task}"),
                    format!("{at} * * 1,4"),
                ));
            }
        }
        assert_eq!(cases.len(), 296);
        let changed: Vec<String> = cases
            .iter()
            .filter_map(|(text, cron)| {
                let want = misread.get(text.as_str()).copied().unwrap_or(cron);
                let got = schedule_reading(text);
                (got != want).then(|| format!("{text}: want {want}, got {got}"))
            })
            .collect();
        assert!(
            changed.is_empty(),
            "{} readings changed\n{}",
            changed.len(),
            changed.join("\n")
        );
    }

    #[test]
    fn parse_natural_language_schedule_reads_the_reviewed_sentences() {
        let cases = [
            (
                "월요일 9시 30분과 목요일 9시 30분 회의",
                "30 9 * * 1,4",
                "30 9 * * 1,4",
            ),
            (
                "monday at 9 am and thursday at 9 am sync",
                "0 9 * * 1,4",
                "0 9 * * 1,4",
            ),
            (
                "hourly metrics report every monday at 9am",
                "0 9 * * 1",
                "0 9 * * 1",
            ),
            ("매시간 매출 집계 매일 9시 정리", "0 9 * * *", "0 9 * * *"),
            ("send the hourly report at 9am", "0 9 * * *", "0 9 * * *"),
            (
                "daily standup every weekday at 9am",
                "0 9 * * 1-5",
                "0 9 * * 1-5",
            ),
            (
                "daily standup every monday at 9am",
                "0 9 * * 1",
                "0 9 * * 1",
            ),
            ("매일 9시 평일만 실행해 줘", "0 9 * * 1-5", "0 9 * * 1-5"),
            ("매일 9시 주말 제외하고 점검", "0 9 * * *", "0 9 * * 1-5"),
            (
                "every day at 9am except weekends",
                "0 9 * * *",
                "0 9 * * 1-5",
            ),
            (
                "매일 9시 30분에 한 번 확인해 줘",
                "30 9 * * *",
                "30 9 * * *",
            ),
            (
                "매주 월요일 오후 2시 30분에 한번 점검",
                "30 14 * * 1",
                "30 14 * * 1",
            ),
            (
                "매일 9시 오늘까지 해야 할 일 알려 줘",
                "0 9 * * *",
                "0 9 * * *",
            ),
            (
                "매주 월요일 9시 내일까지 해야 할 일 정리",
                "0 9 * * 1",
                "0 9 * * 1",
            ),
            (
                "매일 9시 오늘까지 보내야 할 메일 정리",
                "0 9 * * *",
                "0 9 * * *",
            ),
            ("9시 하루 뒤 만료될 계정 확인", "0 9 * * *", "0 9 * * *"),
            (
                "at 9am list certificates expiring in 30 days",
                "0 9 * * *",
                "0 9 * * *",
            ),
            ("매 30분 서버 확인", "0 9 * * *", "0 9 * * *"),
            ("every half hour check the server", "0 9 * * *", "0 9 * * *"),
            ("every 30m check", "0 9 * * *", "0 9 * * *"),
            (
                "every 30 minutes on weekdays check",
                "*/30 * * * *",
                "*/30 * * * 1,2,3,4,5",
            ),
            ("내일 오후 3시 평일 매출 요약", "0 15 * * 1-5", "refused"),
            ("12월 25일 9시 평일 일정 확인", "0 9 * * 1-5", "refused"),
            (
                "tomorrow at 3pm check the weekday report",
                "0 15 * * 1-5",
                "refused",
            ),
            ("30분 뒤에 서버 평일 매출 확인", "delayed 30", "delayed 30"),
            (
                "in 30 minutes check the weekday dashboard",
                "delayed 30",
                "delayed 30",
            ),
            ("30분 뒤 끝나는 작업 매일 확인", "delayed 30", "delayed 30"),
            (
                "30분 뒤에 매일 공휴일 제외 점검",
                "delayed 30",
                "delayed 30",
            ),
            (
                "30분 뒤에 매일 월요일 제외 점검",
                "delayed 30",
                "delayed 30",
            ),
            (
                "30분 뒤에 매일 12월 25일까지 점검",
                "delayed 30",
                "delayed 30",
            ),
            ("30분 뒤에 매일 격주로 점검", "delayed 30", "delayed 30"),
            ("30분 뒤에 매일 평일 점검", "delayed 30", "delayed 30"),
            ("30분 뒤에 매일 2시간마다 점검", "delayed 30", "delayed 30"),
            ("월, 수, 금마다 9시 점검", "0 9 * * *", "0 9 * * 1,3,5"),
            ("매주 월, 수, 금마다 9시 점검", "0 9 * * 1", "0 9 * * 1,3,5"),
            ("월, 수, 금에 9시 점검", "0 9 * * *", "0 9 * * 1,3,5"),
            ("월, 수, 금과 일 9시 점검", "0 9 * * *", "0 9 * * 0,1,3,5"),
            ("주말 30분마다 서버 확인", "*/30 * * * *", "*/30 * * * 0,6"),
            ("월요일 30분마다 서버 확인", "*/30 * * * *", "*/30 * * * 1"),
            ("화목 30분마다 서버 확인", "*/30 * * * *", "*/30 * * * 2,4"),
            (
                "monday every 30 minutes check",
                "*/30 * * * *",
                "*/30 * * * 1",
            ),
            (
                "매주 월요일 9시 2시간마다 갱신되는 지표 확인",
                "0 */2 * * *",
                "0 */2 * * *",
            ),
            (
                "every day at 9am check reports updated every 15 minutes",
                "*/15 * * * *",
                "*/15 * * * *",
            ),
            ("9시 발주중인 품목 확인", "0 9 * * 1-5", "0 9 * * 1-5"),
            ("9시 외주중인 디자인 검토", "0 9 * * 1-5", "0 9 * * 1-5"),
            ("9시 천장에 매달린 센서 점검", "0 9 1 * *", "0 9 1 * *"),
            ("매주말 10시 청소", "0 10 * * 1", "0 10 * * 0,6"),
            ("every day at 9am until december 25", "0 9 * * *", "refused"),
            (
                "from december 25 every day at 9am check",
                "0 9 * * *",
                "refused",
            ),
            ("월요일부터 매일 9시 점검", "0 9 * * 1", "refused"),
            ("금요일까지 매일 9시 점검", "0 9 * * 5", "refused"),
            ("금요일까지 9시 점검", "0 9 * * 5", "refused"),
            ("매시, 30분 서버 확인", "0 9 * * *", "30 * * * *"),
            ("60분마다 10분 보고 정리", "0 9 * * *", "0 * * * *"),
            ("매월 1일 · 15일 9시 정산", "0 9 1 * *", "0 9 1,15 * *"),
            ("월요일과 수요일 9시 점검", "0 9 * * 1,3", "0 9 * * 1,3"),
            (
                "월요일, 수요일, 금요일 9시 회의",
                "0 9 * * 1,3,5",
                "0 9 * * 1,3,5",
            ),
            ("monday and wednesday at 9am", "0 9 * * 1,3", "0 9 * * 1,3"),
            (
                "매주 월,수,금요일 9시 회의",
                "0 9 * * 1,3,5",
                "0 9 * * 1,3,5",
            ),
            ("매주 월,수요일 9시", "0 9 * * 1,3", "0 9 * * 1,3"),
            ("매주 일,월 9시 정리", "0 9 * * 0,1", "0 9 * * 0,1"),
            ("매주 수,월 9시", "0 9 * * 1,3", "0 9 * * 1,3"),
            ("매일 9시 매시간 매출 집계 정리", "0 9 * * *", "0 9 * * *"),
            (
                "every day at 9am check the hourly report",
                "0 9 * * *",
                "0 9 * * *",
            ),
            (
                "every monday at 9am review hourly metrics",
                "0 9 * * 1",
                "0 9 * * 1",
            ),
            ("두 시간마다 서버 확인", "0 9 * * *", "refused"),
            ("한 시간마다 점검", "0 9 * * *", "refused"),
            ("60분마다 점검", "0 9 * * *", "0 * * * *"),
            ("매분 확인", "0 9 * * *", "refused"),
            ("시간마다 확인", "0 9 * * *", "refused"),
            ("두시간마다 점검", "0 9 * * *", "refused"),
            ("30분에 한 번 점검", "0 9 * * *", "refused"),
            ("10분 간격으로 확인", "0 9 * * *", "refused"),
            ("every 90 minutes check", "0 9 * * *", "refused"),
            ("every minute check", "0 9 * * *", "refused"),
            ("내일부터 2시간마다 서버 확인", "0 */2 * * *", "refused"),
            ("말일 9시 정산", "0 9 * * *", "refused"),
            ("매월말 9시 정산", "0 9 1 * *", "refused"),
            ("매월말일 9시 정산", "0 9 1 * *", "refused"),
            ("매월 1,15일 9시 정산", "0 9 15 * *", "0 9 1,15 * *"),
            ("매월 1~5일 9시 점검", "0 9 5 * *", "0 9 1,2,3,4,5 * *"),
            ("매년 12월 25일과 1월 1일 9시 인사", "0 9 * * *", "refused"),
            (
                "매일 9시 2주마다 바뀌는 당번 알려 줘",
                "0 9 * * *",
                "0 9 * * *",
            ),
            (
                "매일 9시 3개월마다 갱신하는 인증서 확인",
                "0 9 * * *",
                "0 9 * * *",
            ),
            ("30분 뒤 확인", "delayed 30", "delayed 30"),
            (
                "화요일과 목요일 8시 영어 공부",
                "0 8 * * 2,4",
                "0 8 * * 2,4",
            ),
            (
                "monday, wednesday, friday at 7am gym",
                "0 7 * * 1,3,5",
                "0 7 * * 1,3,5",
            ),
            (
                "monday and thursday at 9am sync",
                "0 9 * * 1,4",
                "0 9 * * 1,4",
            ),
            ("매주 일,수,금 9시 점검", "0 9 * * 0,3,5", "0 9 * * 0,3,5"),
            ("매주 금,월 9시 점검", "0 9 * * 1,5", "0 9 * * 1,5"),
            ("일, 수, 금 9시 점검", "0 9 * * *", "0 9 * * 0,3,5"),
            ("월,수,금요일 9시 점검", "0 9 * * 5", "0 9 * * 1,3,5"),
            ("내일 30분마다 확인", "*/30 * * * *", "refused"),
            (
                "공휴일 제외 평일 30분마다 서버 확인",
                "*/30 * * * *",
                "refused",
            ),
            (
                "12월 25일부터 평일 30분마다 서버 확인",
                "*/30 * * * *",
                "refused",
            ),
            ("매일 9시 매시간 매출 요약", "0 9 * * *", "0 9 * * *"),
            (
                "every day at 9am check hourly logs",
                "0 9 * * *",
                "0 9 * * *",
            ),
            (
                "every hour check weekday traffic",
                "0 9 * * 1-5",
                "0 * * * *",
            ),
            ("매시30분 서버 확인", "0 9 * * *", "30 * * * *"),
            ("hourly, server check", "0 9 * * *", "0 * * * *"),
            ("every 48 hours check", "0 9 * * *", "refused"),
            (
                "every day at 9am check build in 30 minutes",
                "delayed 30",
                "delayed 30",
            ),
            (
                "every monday at 9am verify deploy in 2 hours",
                "delayed 120",
                "delayed 120",
            ),
            ("12월 25일 금요일 9시 인사", "0 9 * * 5", "refused"),
            ("내일 월요일 9시 회의", "0 9 * * 1", "refused"),
            ("12월 25일(금) 9시 인사", "0 9 * * *", "refused"),
            ("내일(금) 9시 회의", "0 9 * * *", "refused"),
            ("매출을 두 시간마다 확인해 줘", "0 9 * * *", "refused"),
            (
                "please check the server every two hours",
                "0 9 * * *",
                "refused",
            ),
            ("30분 뒤에 알려 줘", "delayed 30", "delayed 30"),
            ("in 30 minutes check the server", "delayed 30", "delayed 30"),
            ("월~금 9시 출근 알림", "0 9 * * *", "0 9 * * 1-5"),
            ("오늘 할 일 정리", "0 9 * * *", "0 9 * * *"),
            ("내일 회의 알려 줘", "0 9 * * *", "0 9 * * *"),
            ("25일 급여 정산", "0 9 * * *", "0 9 * * *"),
            ("주말 행사 정리", "0 9 * * *", "0 9 * * *"),
            ("분기 보고서 정리", "0 9 * * *", "0 9 * * *"),
            ("수금 내역 9시 정리", "0 9 * * *", "0 9 * * *"),
            ("9시 토목 공사 일지", "0 9 * * *", "0 9 * * *"),
        ];
        let wrong: Vec<String> = cases
            .iter()
            .filter_map(|(text, before, want)| {
                let got = schedule_reading(text);
                (got != *want).then(|| format!("{text}: want {want}, got {got}, was {before}"))
            })
            .collect();
        assert!(
            wrong.is_empty(),
            "{} readings wrong\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn parse_natural_language_schedule_reads_everyday_sentences() {
        let cases = [
            ("내일 할 일 매일 저녁 9시에 알려 줘", "0 21 * * *"),
            ("오늘 할 일 매일 아침 9시에 알려 줘", "0 9 * * *"),
            ("오늘 일정 9시에 알려 줘", "0 9 * * *"),
            ("오늘 일정 매일 아침 8시 알림", "0 8 * * *"),
            ("내일 날씨 저녁 9시에 알려 줘", "0 21 * * *"),
            ("내일 날씨 밤 10시", "0 22 * * *"),
            ("내일 회의 자료 평일 오후 6시에 정리", "0 18 * * 1-5"),
            ("내일 배포할 것 매일 오후 5시 확인", "0 17 * * *"),
            ("오늘 매출 밤 11시 정리", "0 23 * * *"),
            ("오늘 커밋 요약 매일 밤 11시", "0 23 * * *"),
            ("금일 매출 매일 오후 6시 보고", "0 18 * * *"),
            ("금일 실적 오후 6시에 보고", "0 18 * * *"),
            ("이번 주 매출 매주 금요일 5시 정리", "0 5 * * 5"),
            ("다음 주 일정 매주 금요일 5시에 정리", "0 5 * * 5"),
            ("이번 주 할 일 매주 월요일 9시 정리", "0 9 * * 1"),
            ("지난주 매출 매주 월요일 9시 요약", "0 9 * * 1"),
            ("다음 주 회의 준비 금요일마다 4시", "0 4 * * 5"),
            ("25일 급여 확인 매월 20일 9시", "0 9 20 * *"),
            ("말일 정산 준비 매월 25일 10시", "0 10 25 * *"),
            ("첫째 주 보고서 매월 5일 9시", "0 9 5 * *"),
            ("월말 정산 매월 28일 9시", "0 9 28 * *"),
            ("격주 회의록 매주 월요일 9시 정리", "0 9 * * 1"),
            ("분기 실적 매월 1일 9시 확인", "0 9 1 * *"),
            ("공휴일 목록 매월 1일 9시 확인", "0 9 1 * *"),
            ("매일 9시에 한 번 확인", "0 9 * * *"),
            ("하루에 한 번 9시 점검", "0 9 * * *"),
            ("매일 한 번 9시 점검", "0 9 * * *"),
            ("하루 한 번 점검", "0 9 * * *"),
            ("한 번에 하나씩 매일 9시 정리", "0 9 * * *"),
            ("30분에 한 번씩 확인", "refused"),
            ("매일 아침 9시 30분 회의록 정리", "30 9 * * *"),
            ("월 매출 9시 정리", "0 9 * * *"),
            ("월 매출 매일 9시 정리", "0 9 * * *"),
            ("일 매출 9시 정리", "0 9 * * *"),
            ("수 많은 메일 9시 정리", "0 9 * * *"),
            ("금 시세 9시 확인", "0 9 * * *"),
            ("금 시세 매일 9시 확인", "0 9 * * *"),
            ("금 가격 매시간 확인", "0 9 * * *"),
            ("토 일 10시 청소", "0 10 * * 0,6"),
            ("화 목 8시 영어", "0 8 * * 2,4"),
            ("일일 보고 9시", "0 9 * * *"),
            ("일일 매출 보고 매일 18시", "0 18 * * *"),
            ("일간 보고 9시 정리", "0 9 * * *"),
            ("주간 보고 매주 금요일 17시", "0 17 * * 5"),
            ("주간 보고 금요일 17시", "0 17 * * 5"),
            ("월간 보고 매월 1일 9시", "0 9 1 * *"),
            ("월간 보고 9시 정리", "0 9 * * *"),
            ("12월 매출 매일 9시 정리", "0 9 * * *"),
            ("12월 25일 행사 준비 매일 9시 확인", "0 9 * * *"),
            ("12/25 행사 매일 9시 확인", "0 9 * * *"),
            ("2027-01-05 배포 준비 매일 9시 확인", "0 9 * * *"),
            ("today's tasks every day at 9am", "0 9 * * *"),
            ("tomorrow's meetings every day at 6pm", "0 18 * * *"),
            ("send tomorrow's agenda daily at 6pm", "0 18 * * *"),
            ("next week's plan every friday at 4pm", "0 16 * * 5"),
            (
                "summarize this week's PRs every friday at 5pm",
                "0 17 * * 5",
            ),
            ("first thing every morning at 8am check mail", "0 8 * * *"),
            ("last week's sales every monday at 9am", "0 9 * * 1"),
            ("once a day at 9am check", "0 9 * * *"),
            ("once a week on monday at 9am check", "0 9 * * 1"),
            ("every day at 9am check the build once", "0 9 * * *"),
            ("at 9am every day", "0 9 * * *"),
            ("every morning at 7am", "0 7 * * *"),
            ("9am standup", "0 9 * * *"),
            ("every 2 hours check", "0 */2 * * *"),
            ("every hour", "0 * * * *"),
            ("매일 9시부터 18시까지 매시간 확인", "refused"),
            ("평일 9시부터 회의 준비", "0 9 * * 1-5"),
            ("9시부터 매일 점검", "0 9 * * *"),
            ("매주 월요일부터 금요일까지 9시 점검", "0 9 * * 1-5"),
            ("매일 오전 9시와 오후 6시 점검", "0 21 * * *"),
            ("평일 오전 9시 30분 PR 요약", "30 9 * * 1-5"),
            (
                "매일 밤 10시 딥드릴로 업스트림 기능 비교 분석",
                "0 22 * * *",
            ),
            ("매일 자정 백업", "0 9 * * *"),
            ("매일 정오 점검", "0 9 * * *"),
            ("매월 첫날 9시 정산", "0 9 1 * *"),
            ("2시간마다 바뀌는 환율 확인", "0 */2 * * *"),
            ("매일 24시간 지난 이슈 정리", "0 9 * * *"),
            ("3일 지난 PR 매일 9시 정리", "0 9 * * *"),
            ("3일마다 바뀌는 비밀번호 확인 매일 9시", "0 9 * * *"),
            ("일주일 지난 브랜치 매주 월요일 9시 정리", "0 9 * * 1"),
            ("일주일 동안 쌓인 메일 매주 월요일 9시 정리", "0 9 * * 1"),
            ("한 달 지난 파일 매월 1일 9시 정리", "0 9 1 * *"),
            ("12/25 행사 준비 9시 확인", "0 9 * * *"),
            ("12월 25일 행사 준비 9시 확인", "0 9 * * *"),
            ("2027-01-05 배포 준비 9시 확인", "0 9 * * *"),
            ("2027년 1월 5일 배포 준비 매일 9시 확인", "0 9 * * *"),
            ("1/4 분기 매출 매일 9시 정리", "0 9 * * *"),
            ("3/4 분기 실적 매월 1일 9시 확인", "0 9 1 * *"),
            ("4/4 분기 실적 매주 월요일 9시 확인", "0 9 * * 1"),
            ("1/3 지점 매출 9시 정리", "0 9 * * *"),
            ("2/3 정족수 9시 확인", "0 9 * * *"),
            ("12/25 release check every day at 9am", "0 9 * * *"),
            ("2027-01-05 release check every day at 9am", "0 9 * * *"),
            ("dec 25 release check every day at 9am", "0 9 * * *"),
            ("9시 12/25 행사 확인", "0 9 * * *"),
            ("매일 9시 12/25 행사 확인", "0 9 * * *"),
            ("매일 9시 2027-01-05 배포 확인", "0 9 * * *"),
            ("25일 급여 매일 9시 확인", "0 9 * * *"),
            ("3일 뒤 마감 매일 9시 확인", "0 9 * * *"),
            ("일주일 후 배포 매일 9시 확인", "0 9 * * *"),
            ("월요일 배포 매일 9시 확인", "0 9 * * 1"),
            ("월수금 운동 기록 매일 9시 정리", "0 9 * * *"),
            ("화목 수업 자료 매일 9시 정리", "0 9 * * *"),
            ("주말 매출 매일 9시 정리", "0 9 * * *"),
            ("토 일 매출 매주 월요일 9시 정리", "0 9 * * 1"),
            ("월 수 금 수업 매일 9시 확인", "0 9 * * *"),
            ("매출 정리 9시 월수금", "0 9 * * 1,3,5"),
            ("회의록 정리 9시 12/25", "refused"),
            ("점검 9시 내일", "refused"),
        ];
        let wrong: Vec<String> = cases
            .iter()
            .filter_map(|(text, want)| {
                let got = schedule_reading(text);
                (got != *want).then(|| format!("{text}: want {want}, got {got}"))
            })
            .collect();
        assert!(
            wrong.is_empty(),
            "{} readings wrong\n{}",
            wrong.len(),
            wrong.join("\n")
        );
    }

    #[test]
    fn parse_natural_language_schedule_round1_review_hardening() {
        let now = ts_ms("2026-12-04T00:10:00+09:00");

        for pathological in [
            "at ".repeat(1365),
            "from ".repeat(819),
            format!("a {}z", "on ".repeat(1363)),
        ] {
            let _ = parse_natural_language_schedule(&pathological, 540, now);
        }

        for (text, mode, cron) in [
            ("every month at 9am check", "monthly", "0 9 1 * *"),
            ("every 1 month at 9am check", "monthly", "0 9 1 * *"),
            ("1개월마다 9시 점검", "monthly", "0 9 1 * *"),
            ("1개월마다 점검", "monthly", "0 9 1 * *"),
            ("1달마다 점검", "monthly", "0 9 1 * *"),
            ("every 1 month check", "monthly", "0 9 1 * *"),
            ("every 1 day check", "daily", "0 9 * * *"),
            ("1:100 check", "daily", "0 9 * * *"),
            ("99:99 check", "daily", "0 9 * * *"),
            ("99am check", "daily", "0 9 * * *"),
        ] {
            let parsed = parse_natural_language_schedule(text, 540, now)
                .unwrap_or_else(|err| panic!("{text}: {err}"));
            assert_eq!(parsed["scheduleMode"], mode, "{text}");
            assert_eq!(parsed["cron"], cron, "{text}");
        }

        for (text, reason) in [
            ("점검 every other", "격주"),
            ("점검 이틀에 한", "격주"),
            ("매월 5~1일 9시 정산", "매월 며칠"),
            ("매월 5~ 9시 정산", "매월 며칠"),
            ("매월 5 ~ 1일 9시 정산", "매월 며칠"),
            ("매월 5 ~ 9시 정산", "매월 며칠"),
        ] {
            match parse_natural_language_schedule(text, 540, now) {
                Ok(parsed) => panic!("{text}: accepted as {}", parsed["cron"]),
                Err(err) => assert!(err.contains(reason), "{text}: {err}"),
            }
        }
    }

    #[tokio::test]
    async fn routine_level_deep_drill_executes_two_pass_even_on_single_pass_bot() {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "af-sched-rt-dd-{}-{}",
            std::process::id(),
            now_millis()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        let counter = dir.join("calls.txt");
        let fake_codex = dir.join("fake-codex.sh");
        let script = format!(
            "#!/bin/sh\n\
             printf 'call\\n' >> '{}'\n\
             count=$(wc -l < '{}')\n\
             if [ \"$count\" -eq 1 ]; then\n\
               printf '%s\\n' '{{\"thread_id\":\"dd-rt\",\"last_agent_message\":\"<rewritten_prompt>Compare added features and propose concrete AgentFlow actions</rewritten_prompt>\"}}'\n\
             else\n\
               printf '%s\\n' '{{\"thread_id\":\"dd-rt-2\",\"last_agent_message\":\"Deep drill feature comparison complete\"}}'\n\
             fi\n",
            counter.display(),
            counter.display()
        );
        fs::write(&fake_codex, script).expect("write fake codex");
        let mut perms = fs::metadata(&fake_codex).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&fake_codex, perms).expect("chmod");

        let db = Arc::new(DeskDb::open(&dir.join("desk.db"), None).expect("open db"));
        let state = Arc::new(crate::runtime_state::BotRuntimeState::new(Arc::new(
            crate::runtime_state::ExecEnvState::default(),
        )));
        let realtime = Arc::new(Batch4State::default());
        *state.env.test_provider_bin.lock().expect("lock") = Some(fake_codex);

        let bot = db
            .create_bot(&json!({
                "displayName": "Feature Watch Bot",
                "slug": "feature-watch",
                "role": "Compare upstream feature additions",
                "soul": "Compare upstream feature additions against AgentFlow.",
                "agentHarness": "codex",
                "executionMode": "single_pass"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-deep-compare",
                "title": "Deep Feature Comparison",
                "scheduleMode": "daily",
                "timeOfDay": "22:00",
                "cron": "0 22 * * *",
                "timezone": "Asia/Seoul",
                "paused": false,
                "deepDrill": true,
                "promptMd": "Compare new features added in target repos and propose AgentFlow upgrades."
            }),
        )
        .expect("create routine");

        let cal = build_schedule_calendar(
            &db,
            ScheduleCalendarQuery {
                start_ms: ts_ms("2026-12-04T00:00:00+09:00"),
                end_ms: ts_ms("2026-12-05T00:00:00+09:00"),
                tz_offset_minutes: 540,
                upcoming_limit: 10,
                now_ms: ts_ms("2026-12-04T00:10:00+09:00"),
            },
            &crate::approved_recall::RecallProjectScope::Unrestricted,
        )
        .expect("build calendar");
        let rt_item = cal["routines"]
            .as_array()
            .and_then(|arr| arr.first())
            .expect("routine item");
        assert_eq!(rt_item["deepDrill"], true);
        assert_eq!(rt_item["botExecutionMode"], "single_pass");
        assert_eq!(rt_item["timeOfDay"], "22:00");
        assert!(
            rt_item["promptMd"]
                .as_str()
                .unwrap_or_default()
                .contains("Compare new features")
        );

        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };
        let run = dispatch_bot_routine_run(
            runtime,
            bot_id.clone(),
            "rt-deep-compare".to_string(),
            None,
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .await
        .expect("dispatch");
        let run_id = run["runId"].as_str().expect("runId").to_string();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let runs = db.list_bot_runs(&bot_id).expect("list runs");
            if let Some(found) = runs.iter().find(|r| r["runId"] == run_id)
                && found["state"] == "DONE"
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for deep drill routine"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let call_count = fs::read_to_string(&counter)
            .expect("read counter")
            .lines()
            .count();
        assert_eq!(
            call_count, 2,
            "routine deepDrill must execute both Pass 1 and Pass 2"
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn parse_routine_run_request_enforces_boolean_dry_run_and_defaults_to_live() {
        use super::parse_routine_run_request;

        let empty = parse_routine_run_request(&json!({})).expect("empty object");
        assert!(!empty.dry_run);
        assert!(empty.prompt_override.is_none());
        assert_eq!(empty.tz_offset_minutes, 0);

        let dry_camel = parse_routine_run_request(&json!({
            "dryRun": true,
            "prompt": "  Check now  ",
            "tzOffsetMinutes": 540
        }))
        .expect("camel dryRun");
        assert!(dry_camel.dry_run);
        assert_eq!(dry_camel.prompt_override.as_deref(), Some("Check now"));
        assert_eq!(dry_camel.tz_offset_minutes, 540);

        let dry_snake = parse_routine_run_request(&json!({ "dry_run": true })).expect("snake");
        assert!(dry_snake.dry_run);

        let dry_both_agree =
            parse_routine_run_request(&json!({ "dryRun": false, "dry_run": false }))
                .expect("agreeing false");
        assert!(!dry_both_agree.dry_run);

        assert_eq!(
            parse_routine_run_request(&json!(["bad"]))
                .err()
                .map(|e| e.0),
            Some("invalid_routine_run")
        );
        for bad in [
            json!({ "dryRun": "true" }),
            json!({ "dryRun": 1 }),
            json!({ "dryRun": null }),
            json!({ "dry_run": "false" }),
            json!({ "dryRun": true, "dry_run": false }),
        ] {
            assert_eq!(
                parse_routine_run_request(&bad).err().map(|e| e.0),
                Some("invalid_dry_run"),
                "payload={bad}"
            );
        }
        assert_eq!(
            parse_routine_run_request(&json!({ "tzOffsetMinutes": "KST" }))
                .err()
                .map(|e| e.0),
            Some("invalid_tz_offset")
        );
    }

    #[test]
    fn evaluate_bot_routine_dry_run_at_computes_slot_warnings_and_errors_without_db_writes() {
        use std::fs;

        use af_desk_db::DeskDb;
        use serde_json::Value;

        use super::evaluate_bot_routine_dry_run_at;

        let dir = std::env::temp_dir().join(format!("sched-dry-unit-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Dry Unit Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "morning-kst",
                "title": "아침 점검",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "Asia/Seoul",
                "paused": false,
                "promptMd": "Check morning metrics"
            }),
        )
        .expect("create daily");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "manual-only",
                "title": "수동 점검",
                "scheduleMode": "off",
                "timezone": "Mars/Olympus",
                "paused": false
            }),
        )
        .expect("create manual");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "bad-fields",
                "title": "잘못된 설정",
                "scheduleMode": "bogus_mode",
                "timeOfDay": "99:99",
                "maxCatchUp": 0,
                "quietHours": "not-an-object",
                "missedPolicy": "bogus",
                "overlapPolicy": "bogus",
                "paused": false
            }),
        )
        .expect("create bad");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "bad-interval",
                "title": "간격 누락",
                "scheduleMode": "interval",
                "paused": false
            }),
        )
        .expect("create bad interval");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "bad-qh-tz",
                "title": "잘못된 방해금지 시간대",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "quietHours": { "start": "09:00", "end": "18:00", "timezone": 123 },
                "paused": false
            }),
        )
        .expect("create bad qh tz");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "norm-qh",
                "title": "정규화 방해금지",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "Asia/Seoul",
                "quietHours": { "start": "09:00", "end": "18:00", "timezone": " Asia/Seoul ", "extra": true },
                "paused": false
            }),
        )
        .expect("create norm qh");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "weekly-missing-dow",
                "title": "요일 누락 주간",
                "scheduleMode": "weekly",
                "timeOfDay": "09:00",
                "paused": false
            }),
        )
        .expect("create weekly missing dow");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "weekly-bad-dow",
                "title": "잘못된 요일",
                "scheduleMode": "weekly",
                "daysOfWeek": ["funday"],
                "timeOfDay": "09:00",
                "paused": false
            }),
        )
        .expect("create weekly bad dow");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "weekly-empty-dow",
                "title": "빈 요일",
                "scheduleMode": "weekly",
                "daysOfWeek": [],
                "timeOfDay": "09:00",
                "paused": false
            }),
        )
        .expect("create weekly empty dow");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "feb-31-cron",
                "title": "2월 31일 크론",
                "scheduleMode": "custom",
                "cron": "0 9 31 2 *",
                "timezone": "Asia/Seoul",
                "paused": false
            }),
        )
        .expect("create feb 31 cron");

        let now = ts_ms("2026-12-06T08:30:00+09:00");
        let expected_slot = ts_ms("2026-12-06T09:00:00+09:00");

        let events_before = db.list_events_after(0, 500).expect("events before").len();

        let has_code = |v: &Value, field: &str, code: &str| {
            v["dryRun"][field]
                .as_array()
                .is_some_and(|arr| arr.iter().any(|item| item == code))
        };

        let preview = evaluate_bot_routine_dry_run_at(&db, &bot_id, "morning-kst", None, 540, now)
            .expect("evaluate daily");
        assert_eq!(preview["ok"], true);
        assert_eq!(preview["state"], "DONE");
        assert_eq!(preview["externalWritesAttempted"], 0);
        assert_eq!(preview["routineRemainedPaused"], false);
        let d = &preview["dryRun"];
        assert_eq!(d["valid"], true);
        assert_eq!(d["wouldExecute"], true);
        assert_eq!(d["botRunCreated"], false);
        assert_eq!(d["providerInvoked"], false);
        assert_eq!(d["nextRunAtMs"], expected_slot);
        assert_eq!(d["nextScheduledSlotMs"], expected_slot);
        assert_eq!(d["nextRunLabel"], "2026-12-06 09:00 Asia/Seoul");

        let manual = evaluate_bot_routine_dry_run_at(&db, &bot_id, "manual-only", None, 0, now)
            .expect("evaluate manual");
        assert_eq!(manual["ok"], true);
        assert_eq!(manual["state"], "NEEDS_YOU");
        assert!(manual["dryRun"]["nextScheduledSlotMs"].is_null());
        assert!(has_code(&manual, "warnings", "manual_schedule_only"));
        assert!(has_code(&manual, "warnings", "unrecognized_timezone"));

        let bad = evaluate_bot_routine_dry_run_at(&db, &bot_id, "bad-fields", None, 0, now)
            .expect("evaluate bad");
        assert_eq!(bad["ok"], false);
        assert_eq!(bad["state"], "FAILED");
        assert_eq!(bad["dryRun"]["valid"], false);
        assert_eq!(bad["dryRun"]["wouldExecute"], false);
        assert!(bad["dryRun"]["quietHours"].is_null());
        for code in [
            "invalid_schedule_mode",
            "invalid_time_of_day",
            "invalid_max_catch_up",
            "invalid_quiet_hours",
            "invalid_missed_policy",
            "invalid_overlap_policy",
        ] {
            assert!(has_code(&bad, "errors", code), "missing {code}");
        }

        let bad_int = evaluate_bot_routine_dry_run_at(&db, &bot_id, "bad-interval", None, 0, now)
            .expect("evaluate bad interval");
        assert_eq!(bad_int["ok"], false);
        assert_eq!(bad_int["state"], "FAILED");
        assert!(has_code(&bad_int, "errors", "invalid_interval"));

        let bad_qh_tz = evaluate_bot_routine_dry_run_at(&db, &bot_id, "bad-qh-tz", None, 540, now)
            .expect("evaluate bad qh tz");
        assert_eq!(bad_qh_tz["ok"], false);
        assert_eq!(bad_qh_tz["state"], "FAILED");
        assert!(bad_qh_tz["dryRun"]["quietHours"].is_null());
        assert!(has_code(&bad_qh_tz, "errors", "invalid_quiet_hours"));

        let norm_qh = evaluate_bot_routine_dry_run_at(&db, &bot_id, "norm-qh", None, 540, now)
            .expect("evaluate norm qh");
        assert_eq!(norm_qh["ok"], true);
        assert_eq!(
            norm_qh["dryRun"]["quietHours"],
            json!({ "start": "09:00", "end": "18:00", "timezone": "Asia/Seoul" })
        );
        assert!(has_code(&norm_qh, "warnings", "next_slot_in_quiet_hours"));

        let missing_dow =
            evaluate_bot_routine_dry_run_at(&db, &bot_id, "weekly-missing-dow", None, 540, now)
                .expect("evaluate weekly missing dow");
        assert_eq!(missing_dow["ok"], true);
        assert_eq!(missing_dow["state"], "NEEDS_YOU");
        assert!(has_code(&missing_dow, "warnings", "missing_days_of_week"));

        let bad_dow =
            evaluate_bot_routine_dry_run_at(&db, &bot_id, "weekly-bad-dow", None, 540, now)
                .expect("evaluate weekly bad dow");
        assert_eq!(bad_dow["ok"], false);
        assert_eq!(bad_dow["state"], "FAILED");
        assert_eq!(bad_dow["dryRun"]["valid"], false);
        assert_eq!(bad_dow["dryRun"]["wouldExecute"], false);
        assert!(has_code(&bad_dow, "errors", "invalid_days_of_week"));

        let empty_dow =
            evaluate_bot_routine_dry_run_at(&db, &bot_id, "weekly-empty-dow", None, 540, now)
                .expect("evaluate weekly empty dow");
        assert_eq!(empty_dow["ok"], false);
        assert_eq!(empty_dow["state"], "FAILED");
        assert!(has_code(&empty_dow, "errors", "invalid_days_of_week"));

        let empty_slots =
            evaluate_bot_routine_dry_run_at(&db, &bot_id, "feb-31-cron", None, 540, now)
                .expect("evaluate feb 31 cron");
        assert_eq!(empty_slots["ok"], false);
        assert_eq!(empty_slots["state"], "FAILED");
        assert_eq!(empty_slots["dryRun"]["valid"], false);
        assert_eq!(empty_slots["dryRun"]["wouldExecute"], false);
        assert!(empty_slots["dryRun"]["nextScheduledSlotMs"].is_null());
        assert!(has_code(&empty_slots, "errors", "invalid_cron"));

        assert!(db.list_bot_runs(&bot_id).expect("runs").is_empty());
        assert_eq!(
            events_before,
            db.list_events_after(0, 500).expect("events").len()
        );

        db.archive_bot(&bot_id).expect("archive bot");
        let archived = evaluate_bot_routine_dry_run_at(&db, &bot_id, "morning-kst", None, 540, now)
            .expect("evaluate archived");
        assert_eq!(archived["dryRun"]["botArchived"], true);
        assert_eq!(archived["dryRun"]["wouldExecute"], false);
        assert!(archived["dryRun"]["nextRunAtMs"].is_null());
        assert!(has_code(&archived, "warnings", "bot_archived"));

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn routine_scheduler_tick_defers_dark_wake_holds_awake_and_aborts_before_delivery_on_epoch_flip()
     {
        use std::fs;
        use std::os::unix::fs::PermissionsExt;
        use std::sync::Arc;
        use std::time::Duration;

        use af_desk_db::DeskDb;
        use tokio::sync::watch;

        use super::{
            BotChatRuntime, RoutineSchedulerState, dispatch_bot_routine_run_inner,
            run_routine_scheduler_tick,
        };
        use crate::event_hub::Batch4State;
        use crate::power_gate::{
            BeforeDeliveryGate, FakePowerStateProvider, PowerGate, PowerStateProvider,
        };

        let dir = std::env::temp_dir().join(format!("sched-power-gate-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"));
        let state = Arc::new(crate::runtime_state::BotRuntimeState::new(Arc::new(
            crate::runtime_state::ExecEnvState::default(),
        )));
        let realtime = Arc::new(Batch4State::default());

        let count_file = dir.join("cli-calls.txt");
        let cli = dir.join("fake-codex.sh");
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\n\
                 set -eu\n\
                 printf 'call\\n' >> \"{}\"\n\
                 printf '%s\\n' '{{\"thread_id\":\"pg-1\",\"last_agent_message\":\"ok\"}}'\n",
                count_file.display()
            ),
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *state.env.test_provider_bin.lock().expect("lock") = Some(cli);

        let bot = db
            .create_bot(&json!({
                "displayName": "Power Gate Bot",
                "role": "assistant",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "every-15m",
                "title": "Power Gate Routine",
                "scheduleMode": "interval",
                "intervalMinutes": 15,
                "timezone": "UTC",
                "paused": false,
                "promptMd": "Check status"
            }),
        )
        .expect("create routine");

        let fake = FakePowerStateProvider::new(true, true, 1);
        let power_gate = Arc::new(PowerGate::from_provider(
            Arc::clone(&fake) as Arc<dyn PowerStateProvider>
        ));
        let (_tx, shutdown_rx) = watch::channel(false);

        let tick_runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };
        let t0 = 1_764_000_000_000i64;
        let mut sched_state = RoutineSchedulerState::new(t0 - 10_000);
        run_routine_scheduler_tick(
            &tick_runtime,
            &power_gate,
            &mut sched_state,
            t0 + 905_000,
            &shutdown_rx,
        )
        .await;
        assert!(db.list_bot_runs(&bot_id).expect("runs").is_empty());
        assert_eq!(fake.stats().total_holds_acquired, 0);
        assert_eq!(sched_state.last_tick_ms, t0 - 10_000);

        fake.set_dark_wake(false);
        fake.set_settled(false);
        run_routine_scheduler_tick(
            &tick_runtime,
            &power_gate,
            &mut sched_state,
            t0 + 905_000,
            &shutdown_rx,
        )
        .await;
        assert!(db.list_bot_runs(&bot_id).expect("runs").is_empty());
        assert_eq!(fake.stats().total_holds_acquired, 0);

        fake.set_settled(true);
        run_routine_scheduler_tick(
            &tick_runtime,
            &power_gate,
            &mut sched_state,
            t0 + 905_000,
            &shutdown_rx,
        )
        .await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let runs = db.list_bot_runs(&bot_id).expect("list runs");
            if runs.iter().any(|r| r["state"] == "DONE") {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for full-wake scheduled run"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(fake.stats().total_holds_acquired, 1);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 1);
        assert_eq!(
            fs::read_to_string(&count_file)
                .expect("count")
                .lines()
                .count(),
            1
        );

        let lease = power_gate
            .power()
            .begin_run("epoch-flip-test")
            .expect("begin run");
        fake.bump_epoch();
        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };
        let aborted_run = dispatch_bot_routine_run_inner(
            runtime,
            bot_id.clone(),
            "every-15m".to_string(),
            Some("Should defer".to_string()),
            Some(BeforeDeliveryGate::new(Arc::clone(&power_gate), lease)),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .await
        .expect("dispatch gated run");
        let aborted_id = aborted_run["runId"].as_str().expect("runId").to_string();

        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            let runs = db.list_bot_runs(&bot_id).expect("list runs");
            if let Some(run) = runs.iter().find(|r| r["runId"] == aborted_id)
                && run["state"] == "CANCELLED"
            {
                let events = db
                    .list_bot_run_events_after(&bot_id, 0)
                    .expect("list run events");
                assert!(
                    events.iter().any(|ev| ev["type"] == "bot.run.cancelled"
                        && ev["runId"] == aborted_id
                        && ev["payload"]["error"]
                            .as_str()
                            .is_some_and(|s| s.contains("power_epoch_changed"))),
                    "expected bot.run.cancelled event with power_epoch_changed: {events:?}"
                );
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for epoch-deferred run cancellation"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 2);
        assert_eq!(
            fs::read_to_string(&count_file)
                .expect("count")
                .lines()
                .count(),
            1,
            "deferred run must not invoke provider CLI"
        );
        let msgs = db
            .list_bot_chat_messages(&bot_id, None)
            .expect("list chat messages");
        assert!(
            !msgs.iter().any(|m| {
                let text = m["content"].as_str().unwrap_or("");
                text.contains("생각 중") || text.contains("실행 실패")
            }),
            "deferred run must never persist pending placeholder or abandoned failure: {msgs:?}"
        );

        let (_shutdown_tx, shutdown_active) = watch::channel(true);
        let mut cursor_state = RoutineSchedulerState::new(t0 - 10_000);
        run_routine_scheduler_tick(
            &tick_runtime,
            &power_gate,
            &mut cursor_state,
            t0 + 905_000,
            &shutdown_active,
        )
        .await;
        assert_eq!(
            cursor_state.last_tick_ms,
            t0 - 10_000,
            "interrupted dispatch loop must not advance scheduler cursor"
        );
        assert!(
            cursor_state.last_dispatched_slot_ms.is_empty(),
            "interrupted dispatch loop must not mark undispatched slots as dispatched"
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn scheduler_enforces_quiet_hours_overlap_policy_first_chat_and_workflow_id() {
        use std::fs;

        use af_desk_db::DeskDb;

        use super::{
            RoutineSchedulerState, collect_due_routine_slots, evaluate_bot_routine_dry_run_at,
            run_scheduler_tick_sync,
        };

        let dir = std::env::temp_dir().join(format!("sched-g27-unit-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "G27 Unit Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "quiet-normal",
                "title": "Quiet Normal",
                "scheduleMode": "daily",
                "timeOfDay": "23:00",
                "timezone": "Asia/Seoul",
                "quietHours": { "start": "22:00", "end": "07:00" },
                "critical": false,
                "paused": false
            }),
        )
        .expect("create quiet normal");

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "quiet-critical",
                "title": "Quiet Critical",
                "scheduleMode": "daily",
                "timeOfDay": "23:00",
                "timezone": "Asia/Seoul",
                "quietHours": { "start": "22:00", "end": "07:00" },
                "critical": true,
                "paused": false
            }),
        )
        .expect("create quiet critical");

        let dry_crit = evaluate_bot_routine_dry_run_at(
            &db,
            &bot_id,
            "quiet-critical",
            None,
            540,
            ts_ms("2026-12-06T22:30:00+09:00"),
        )
        .expect("dry run critical");
        assert!(
            !dry_crit["dryRun"]["warnings"]
                .as_array()
                .expect("warnings")
                .iter()
                .any(|w| w == "next_slot_in_quiet_hours"),
            "critical routine must bypass quiet hours warning"
        );

        let before_quiet = ts_ms("2026-12-06T22:59:00+09:00");
        let at_quiet_slot = ts_ms("2026-12-06T23:00:30+09:00");
        let mut q_state = RoutineSchedulerState::new(before_quiet);
        let due_quiet = collect_due_routine_slots(&db, &mut q_state, at_quiet_slot).expect("due");
        assert_eq!(due_quiet.len(), 1);
        assert_eq!(due_quiet[0].routine_id, format!("{bot_id}:quiet-critical"));

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "fc-unit",
                "title": "First Chat Unit",
                "scheduleMode": "first_chat",
                "workflowId": "wf-fc-1",
                "paused": false
            }),
        )
        .expect("create first_chat");

        let mut fc_state = RoutineSchedulerState::new(at_quiet_slot);
        assert!(
            collect_due_routine_slots(&db, &mut fc_state, at_quiet_slot + 1_000)
                .expect("before chat")
                .is_empty()
        );

        db.upsert_bot_chat_turn_with_initial_content(
            &bot_id,
            &json!({ "conversationId": "conv-fc", "content": "hi" }),
            Some("ok"),
        )
        .expect("user chat");
        let started_fc = run_scheduler_tick_sync(&db, &mut fc_state, at_quiet_slot + 2_000)
            .expect("first_chat tick");
        assert_eq!(started_fc, 1);
        let wf_runs = db.list_workflow_runs(Some(&bot_id)).expect("wf runs");
        assert!(wf_runs.iter().any(|w| w["workflowId"] == "wf-fc-1"));

        let mut fresh_state = RoutineSchedulerState::new(at_quiet_slot + 3_000);
        assert!(
            collect_due_routine_slots(&db, &mut fresh_state, at_quiet_slot + 4_000)
                .expect("fresh state must not re-fire first_chat")
                .is_empty()
        );

        db.patch_bot_routine(
            &bot_id,
            "fc-unit",
            &json!({ "scheduleMode": "daily", "timeOfDay": "09:00" }),
        )
        .expect("switch first_chat to daily");
        db.patch_bot_routine(&bot_id, "fc-unit", &json!({ "scheduleMode": "first_chat" }))
            .expect("re-arm first_chat");
        db.upsert_bot_chat_turn_with_initial_content(
            &bot_id,
            &json!({ "conversationId": "conv-fc-rearm", "content": "hi again" }),
            Some("ok"),
        )
        .expect("second user chat after re-arm");
        db.set_estop(true).expect("estop on");
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut fc_state, at_quiet_slot + 5_000).expect("estop tick"),
            0
        );
        db.set_estop(false).expect("estop off");
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut fc_state, at_quiet_slot + 6_000)
                .expect("same scheduler state must fire re-armed first_chat after estop recovery"),
            1
        );
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut fc_state, at_quiet_slot + 7_000)
                .expect("re-armed first_chat must not fire twice"),
            0
        );

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "ov-queue",
                "title": "Overlap Queue",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "overlapPolicy": "queue",
                "workflowId": "wf-ov-q",
                "paused": false
            }),
        )
        .expect("create ov-queue");

        let m0 = ts_ms("2026-12-07T08:00:00Z");
        let mut ov_state = RoutineSchedulerState::new(m0 - 5_000);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut ov_state, m0 + 5_000).expect("ov tick 1"),
            1
        );
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut ov_state, m0 + 65_000).expect("ov tick 2 queued"),
            1
        );
        let ov_runs = db.list_bot_runs(&bot_id).expect("list ov runs");
        let queued_run = ov_runs
            .iter()
            .find(|r| r["routineId"] == format!("{bot_id}:ov-queue") && r["state"] == "QUEUED")
            .expect("queued run created");
        let running_run = ov_runs
            .iter()
            .find(|r| r["routineId"] == format!("{bot_id}:ov-queue") && r["state"] == "RUNNING")
            .expect("running run exists");
        let dry_q = evaluate_bot_routine_dry_run_at(&db, &bot_id, "ov-queue", None, 0, m0 + 70_000)
            .expect("dry run queue");
        assert_eq!(dry_q["dryRun"]["wouldExecute"], true);
        assert_eq!(dry_q["dryRun"]["workflowId"], "wf-ov-q");

        db.finish_bot_run(running_run["runId"].as_str().expect("runId"), "DONE", None)
            .expect("finish running");
        run_scheduler_tick_sync(&db, &mut ov_state, m0 + 80_000).expect("promote tick");
        assert_eq!(
            db.get_bot_run_state(queued_run["runId"].as_str().expect("q runId"))
                .expect("state")
                .as_deref(),
            Some("RUNNING")
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn queued_routine_cancels_and_releases_awake_hold_when_paused_or_archived() {
        use std::fs;
        use std::sync::Arc;
        use std::time::Duration;

        use af_desk_db::DeskDb;

        use super::{BotChatRuntime, DispatchedRoutineRun, execute_dispatched_routine_run};
        use crate::event_hub::Batch4State;
        use crate::power_gate::{
            BeforeDeliveryGate, FakePowerStateProvider, PowerGate, PowerStateProvider,
        };

        let dir = std::env::temp_dir().join(format!("sched-q-cancel-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = Arc::new(DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"));
        let state = Arc::new(crate::runtime_state::BotRuntimeState::new(Arc::new(
            crate::runtime_state::ExecEnvState::default(),
        )));
        let realtime = Arc::new(Batch4State::default());

        let bot = db
            .create_bot(&json!({
                "displayName": "Queue Cancel Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-pause-cancel",
                "title": "Pause Cancel",
                "scheduleMode": "interval",
                "intervalMinutes": 5,
                "overlapPolicy": "queue",
                "paused": false
            }),
        )
        .expect("create routine");
        let rid = format!("{bot_id}:rt-pause-cancel");
        let r1 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": rid, "overlapPolicy": "queue" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("run 1");
        let r2 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": rid, "overlapPolicy": "queue" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("run 2 queued");
        assert_eq!(r1["state"], "RUNNING");
        assert_eq!(r2["state"], "QUEUED");
        let r2_id = r2["runId"].as_str().expect("r2 id").to_string();

        let fake = FakePowerStateProvider::new(false, true, 1);
        let power_gate = Arc::new(PowerGate::from_provider(
            Arc::clone(&fake) as Arc<dyn PowerStateProvider>
        ));
        let lease = power_gate.power().begin_run("queued-pause").expect("lease");
        assert_eq!(fake.stats().active_holds, 1);

        db.patch_bot_routine(&bot_id, "rt-pause-cancel", &json!({ "paused": true }))
            .expect("pause routine");

        let guard1 = ActiveRoutineRunGuard::try_register(&state, &r2_id).expect("register guard1");
        execute_dispatched_routine_run(
            DispatchedRoutineRun {
                runtime: BotChatRuntime {
                    db: Arc::clone(&db),
                    state: Arc::clone(&state),
                    realtime: Arc::clone(&realtime),
                    data_dir: dir.clone(),
                },
                bot_id: bot_id.clone(),
                routine_id: rid.clone(),
                run_id: r2_id.clone(),
                prompt: "queued".to_string(),
                deep_drill: false,
                workflow_id: None,
                workflow_run_id: None,
                initially_queued: true,
                authorized_estop_epoch: db.get_estop_epoch().expect("estop epoch"),
                gate: Some(BeforeDeliveryGate::new(Arc::clone(&power_gate), lease)),
                initiator_kind: af_desk_db::UsageInitiatorKind::OwnerRoutine,
            },
            guard1,
        )
        .await;

        assert_eq!(
            db.get_bot_run_state(&r2_id).expect("r2 state").as_deref(),
            Some("CANCELLED")
        );
        assert_eq!(fake.stats().active_holds, 0);

        db.patch_bot_routine(&bot_id, "rt-pause-cancel", &json!({ "paused": false }))
            .expect("resume routine");
        let r3 = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "routineId": rid, "overlapPolicy": "queue" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("run 3 queued");
        assert_eq!(r3["state"], "QUEUED");
        let r3_id = r3["runId"].as_str().expect("r3 id").to_string();

        let lease2 = power_gate
            .power()
            .begin_run("queued-archive")
            .expect("lease2");
        assert_eq!(fake.stats().active_holds, 1);
        db.archive_bot(&bot_id).expect("archive bot");

        let guard2 = ActiveRoutineRunGuard::try_register(&state, &r3_id).expect("register guard2");
        let wait_fut = execute_dispatched_routine_run(
            DispatchedRoutineRun {
                runtime: BotChatRuntime {
                    db: Arc::clone(&db),
                    state: Arc::clone(&state),
                    realtime: Arc::clone(&realtime),
                    data_dir: dir.clone(),
                },
                bot_id: bot_id.clone(),
                routine_id: rid,
                run_id: r3_id.clone(),
                prompt: "queued".to_string(),
                deep_drill: false,
                workflow_id: None,
                workflow_run_id: None,
                initially_queued: true,
                authorized_estop_epoch: db.get_estop_epoch().expect("estop epoch"),
                gate: Some(BeforeDeliveryGate::new(Arc::clone(&power_gate), lease2)),
                initiator_kind: af_desk_db::UsageInitiatorKind::OwnerRoutine,
            },
            guard2,
        );
        tokio::time::timeout(Duration::from_secs(2), wait_fut)
            .await
            .expect("archived bot queued run must cancel immediately");

        assert_eq!(
            db.get_bot_run_state(&r3_id).expect("r3 state").as_deref(),
            Some("CANCELLED")
        );
        assert_eq!(fake.stats().active_holds, 0);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn workflow_routine_run_once_on_wake_survives_restart() {
        use super::{ParsedCron, RoutineSchedulerState, collect_due_routine_slots};
        use chrono::FixedOffset;
        use std::fs;

        let dir = std::env::temp_dir().join(format!(
            "af-sched-wake-once-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let bot = db
            .create_bot(&json!({ "displayName": "Wake Bot", "role": "assistant" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let start_ms = DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z")
            .expect("parse")
            .timestamp_millis();
        let after_100_missed = start_ms + 100 * 60_000;
        let meta = json!({
            "routineId": "rt-wake",
            "title": "Wake Ping",
            "scheduleMode": "interval",
            "intervalMinutes": 1,
            "missedPolicy": "run_once_on_wake",
            "timezone": "UTC",
            "paused": false,
            "promptMd": "wake ping",
        });
        let rt = db
            .create_bot_routine(&bot_id, &meta)
            .expect("create routine");
        let routine_id = rt["routineId"].as_str().expect("routineId").to_string();

        let mut s1 = RoutineSchedulerState::new(start_ms);
        let first = collect_due_routine_slots(&db, &mut s1, start_ms).expect("init tick");
        assert!(
            first.is_empty(),
            "initial registration must not fire retroactively"
        );

        let mut s2 = RoutineSchedulerState::new(after_100_missed);
        let wake = collect_due_routine_slots(&db, &mut s2, after_100_missed).expect("wake tick");
        assert_eq!(
            wake.len(),
            1,
            "100 missed slots must collapse to exactly 1 run"
        );
        assert_eq!(wake[0].slot_ms, after_100_missed);
        assert_eq!(wake[0].trigger_source, "run_once_on_wake");
        let wake_spec = wake[0].wake_claim.clone().expect("pending wake claim");

        let cursor_before_claim = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT last_claimed_slot_ms FROM routine_wake_cursors WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, routine_id],
                    |r| r.get::<_, Option<i64>>(0),
                )
                .map_err(af_desk_db::migrate::DbError::from)
            })
            .expect("read cursor before claim");
        assert_eq!(
            cursor_before_claim, None,
            "collect must not commit claim upfront"
        );

        use af_desk_db::{
            ClaimRoutineWakeSlotInput, RoutineWakeClaimOutcome, RoutineWakeCursorStore,
        };
        let claimed = db
            .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                bot_id: bot_id.clone(),
                routine_id: routine_id.clone(),
                schedule_version: wake_spec.schedule_version,
                enabled: true,
                now_ms: wake_spec.eval_now_ms,
                candidate_slot_ms: wake_spec.candidate_slot_ms,
                quiet_hours: false,
                dark_wake: false,
                proposed_run_id: None,
            })
            .expect("claim slot");
        let run_id_1 = match claimed {
            RoutineWakeClaimOutcome::Claimed { run_id, .. } => run_id,
            other => panic!("expected Claimed, got {other:?}"),
        };

        let dup_claim = db
            .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                bot_id: bot_id.clone(),
                routine_id: routine_id.clone(),
                schedule_version: wake_spec.schedule_version,
                enabled: true,
                now_ms: wake_spec.eval_now_ms,
                candidate_slot_ms: wake_spec.candidate_slot_ms,
                quiet_hours: false,
                dark_wake: false,
                proposed_run_id: None,
            })
            .expect("dup claim");
        assert!(
            matches!(dup_claim, RoutineWakeClaimOutcome::NoDueSlot { .. }),
            "duplicate claim race must have exactly 1 winner"
        );

        let mut s3 = RoutineSchedulerState::new(after_100_missed);
        let after_restart =
            collect_due_routine_slots(&db, &mut s3, after_100_missed).expect("restart tick");
        assert!(
            after_restart.is_empty(),
            "restart at same time must execute 0 times"
        );

        let stale_restored = super::restore_pending_run_once_on_wake_slot(
            &db,
            &bot_id,
            &routine_id,
            wake_spec.schedule_version,
            after_100_missed,
            "stale-run-id-mismatch",
            after_100_missed + 1_000,
        )
        .expect("stale restore query ok");
        assert!(
            !stale_restored,
            "stale restore must not clobber a newer claim"
        );

        let restored = super::restore_pending_run_once_on_wake_slot(
            &db,
            &bot_id,
            &routine_id,
            wake_spec.schedule_version,
            after_100_missed,
            &run_id_1,
            after_100_missed + 1_000,
        )
        .expect("restore query ok");
        assert!(restored);
        drop(db);

        let db_reopen = DeskDb::open(
            &dir.join("desk.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("reopen db");
        let mut s_retry = RoutineSchedulerState::new(after_100_missed + 2_000);
        let retried = collect_due_routine_slots(&db_reopen, &mut s_retry, after_100_missed + 2_000)
            .expect("retry wake tick");
        assert_eq!(retried.len(), 1, "restored pending slot must re-fire once");
        assert_eq!(retried[0].slot_ms, after_100_missed);

        let mut qh_meta = meta.clone();
        qh_meta["quietHours"] = json!({ "start": "00:00", "end": "23:59", "timezone": "UTC" });
        let qh_ms = after_100_missed + 5 * 60_000;
        db_reopen
            .patch_bot_routine(&bot_id, &routine_id, &qh_meta)
            .expect("patch quiet hours");
        let mut s4 = RoutineSchedulerState::new(qh_ms);
        assert!(
            collect_due_routine_slots(&db_reopen, &mut s4, qh_ms)
                .expect("quiet init")
                .is_empty()
        );

        let cron = ParsedCron::parse("*/15 * * * *").expect("parse cron");
        let offset = FixedOffset::east_opt(0).expect("utc");
        let latest = cron.latest_in_range(start_ms, start_ms + 30 * 24 * 3_600_000, offset);
        assert_eq!(latest, Some(start_ms + 30 * 24 * 3_600_000));

        drop(db_reopen);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[tokio::test]
    async fn run_once_on_wake_multi_routine_lease_failure_preserves_remaining_slots() {
        use std::fs;
        use std::sync::Arc;

        use tokio::sync::watch;

        use super::{BotChatRuntime, RoutineSchedulerState, run_routine_scheduler_tick};
        use crate::event_hub::Batch4State;
        use crate::power_gate::{FakePowerStateProvider, PowerGate, PowerStateProvider};

        let dir = std::env::temp_dir().join(format!(
            "af-sched-multi-wake-{}-{}",
            std::process::id(),
            now_millis()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        let db_path = dir.join("desk.db");
        let db = Arc::new(
            DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let state = Arc::new(crate::runtime_state::BotRuntimeState::new(Arc::new(
            crate::runtime_state::ExecEnvState::default(),
        )));
        let realtime = Arc::new(Batch4State::default());
        let bot = db
            .create_bot(&json!({ "displayName": "Multi Wake Bot", "role": "assistant" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        let mut rids = Vec::new();
        for name in ["A", "B", "C"] {
            let rt = db
                .create_bot_routine(
                    &bot_id,
                    &json!({
                        "title": format!("Wake {name}"),
                        "scheduleMode": "interval",
                        "intervalMinutes": 1,
                        "missedPolicy": "run_once_on_wake",
                        "timezone": "UTC",
                        "paused": false,
                        "promptMd": format!("ping {name}")
                    }),
                )
                .expect("create routine");
            rids.push(rt["routineId"].as_str().expect("rid").to_string());
        }

        let start_ms = DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z")
            .expect("parse")
            .timestamp_millis();
        let wake_ms = start_ms + 10 * 60_000;
        let awake_fake = FakePowerStateProvider::new(false, true, 1);
        let awake_gate = Arc::new(PowerGate::from_provider(
            Arc::clone(&awake_fake) as Arc<dyn PowerStateProvider>
        ));
        let (_tx, rx) = watch::channel(false);
        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };
        let mut init_state = RoutineSchedulerState::new(start_ms);
        run_routine_scheduler_tick(&runtime, &awake_gate, &mut init_state, start_ms, &rx).await;

        struct FlipAfterFirstHoldProvider {
            inner: Arc<FakePowerStateProvider>,
            hold_calls: std::sync::atomic::AtomicUsize,
        }
        impl PowerStateProvider for FlipAfterFirstHoldProvider {
            fn state(&self) -> (bool, bool, u64) {
                self.inner.state()
            }
            fn hold_awake(&self, reason: &str) -> crate::power_gate::AwakeHoldGuard {
                let n = self
                    .hold_calls
                    .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                let guard = self.inner.hold_awake(reason);
                if n == 0 {
                    self.inner.set_dark_wake(true);
                    self.inner.bump_epoch();
                }
                guard
            }
            fn awake_now_ms(&self) -> u64 {
                self.inner.awake_now_ms()
            }
            fn wall_now_ms(&self) -> u64 {
                self.inner.wall_now_ms()
            }
        }

        let flip_inner = FakePowerStateProvider::new(false, true, 1);
        let flip_provider = Arc::new(FlipAfterFirstHoldProvider {
            inner: Arc::clone(&flip_inner),
            hold_calls: std::sync::atomic::AtomicUsize::new(0),
        });
        let flip_gate = Arc::new(PowerGate::from_provider(
            Arc::clone(&flip_provider) as Arc<dyn PowerStateProvider>
        ));
        let mut wake_state = RoutineSchedulerState::new(wake_ms);
        run_routine_scheduler_tick(&runtime, &flip_gate, &mut wake_state, wake_ms, &rx).await;

        assert_eq!(
            flip_provider
                .hold_calls
                .load(std::sync::atomic::Ordering::SeqCst),
            1,
            "tick must enter loop and invoke begin_run/hold_awake on routine A before flipping to dark wake"
        );
        let claimed_count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM routine_wake_cursors WHERE bot_id = ?1 AND last_claimed_slot_ms IS NOT NULL",
                    [bot_id.as_str()],
                    |r| r.get(0),
                )
                .map_err(af_desk_db::migrate::DbError::from)
            })
            .expect("count claimed");
        assert_eq!(
            claimed_count, 1,
            "only routine A may claim before dark wake; B and C must remain unclaimed"
        );

        drop(runtime);
        drop(db);
        let db2 = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
            .expect("reopen db");
        let mut recover_state = RoutineSchedulerState::new(wake_ms);
        let due_after_reopen = super::collect_due_routine_slots(&db2, &mut recover_state, wake_ms)
            .expect("collect after reopen");
        assert_eq!(
            due_after_reopen.len(),
            2,
            "routines B and C must remain preserved across reopen"
        );

        drop(db2);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn cron_preview_and_scheduler_share_iana_dst_timezone() {
        let parsed = ParsedCron::parse("0 9 * * *").expect("parse cron");
        let summer_start = DateTime::parse_from_rfc3339("2026-07-15T00:00:00Z")
            .unwrap()
            .timestamp_millis();
        let summer_end = DateTime::parse_from_rfc3339("2026-07-16T00:00:00Z")
            .unwrap()
            .timestamp_millis();
        let expected_summer_edt = DateTime::parse_from_rfc3339("2026-07-15T13:00:00Z")
            .unwrap()
            .timestamp_millis();
        let preview_summer =
            parsed.expand_in_range_tz(summer_start, summer_end, Some("America/New_York"), 1);
        let (sched_summer, summer_count) =
            parsed.latest_due_in_range_tz(summer_start, summer_end, Some("America/New_York"));
        assert_eq!(preview_summer, vec![expected_summer_edt]);
        assert_eq!(sched_summer, Some(expected_summer_edt));
        assert_eq!(summer_count, 1);

        let winter_start = DateTime::parse_from_rfc3339("2026-01-15T00:00:00Z")
            .unwrap()
            .timestamp_millis();
        let winter_end = DateTime::parse_from_rfc3339("2026-01-16T00:00:00Z")
            .unwrap()
            .timestamp_millis();
        let expected_winter_est = DateTime::parse_from_rfc3339("2026-01-15T14:00:00Z")
            .unwrap()
            .timestamp_millis();
        let preview_winter =
            parsed.expand_in_range_tz(winter_start, winter_end, Some("America/New_York"), 1);
        let (sched_winter, winter_count) =
            parsed.latest_due_in_range_tz(winter_start, winter_end, Some("America/New_York"));
        assert_eq!(preview_winter, vec![expected_winter_est]);
        assert_eq!(sched_winter, Some(expected_winter_est));
        assert_eq!(winter_count, 1);

        let hourly = ParsedCron::parse("0 * * * *").expect("parse hourly");
        let (latest_hourly, hourly_count) = hourly.latest_due_in_range_tz(
            DateTime::parse_from_rfc3339("2026-06-10T00:00:00Z")
                .unwrap()
                .timestamp_millis(),
            DateTime::parse_from_rfc3339("2026-06-10T05:30:00Z")
                .unwrap()
                .timestamp_millis(),
            Some("UTC"),
        );
        assert_eq!(
            latest_hourly,
            Some(
                DateTime::parse_from_rfc3339("2026-06-10T05:00:00Z")
                    .unwrap()
                    .timestamp_millis()
            )
        );
        assert_eq!(hourly_count, 5);
    }

    #[test]
    fn calendar_and_scheduler_candidates_preserve_existing_timezone_differences() {
        use super::latest_routine_occurrence_in_window;

        fn compare(
            after: &str,
            preset: serde_json::Value,
            cron: &str,
            calendar: [i64; 3],
            bot: [i64; 3],
            automation: Option<[i64; 3]>,
        ) {
            let after = ts_ms(after);
            let end = after + super::UPCOMING_LOOKAHEAD_MS;
            let timezone = preset["timezone"].as_str();
            let custom = json!({"cron": cron, "timezone": timezone});
            for meta in [&preset, &custom] {
                let upcoming = |offset| expand_routine_occurrences(meta, after + 1, end, offset, 3);
                assert_eq!(upcoming(540), calendar, "calendar {meta}");
                assert_eq!(upcoming(0), bot, "bot {meta}");
                let latest = |start, end| latest_routine_occurrence_in_window(meta, start, end, 0);
                let mut start = after + 1;
                for slot in bot {
                    assert_eq!(latest(start, slot - 1), None, "before {slot} {meta}");
                    assert_eq!(latest(start, slot), Some(slot), "at {slot} {meta}");
                    start = slot + 1;
                }
            }

            let parsed = ParsedCron::parse(cron).expect("valid cron");
            let preview = parsed.expand_in_range_tz(after + 1, end, timezone, 3);
            if let Some(expected) = automation {
                assert_eq!(preview, expected, "automation preview {custom}");
            } else {
                assert_eq!(preview.len(), 3);
                for &slot in &preview {
                    let (hour, minute, _) = super::local_hour_minute_for_tz(slot, None).unwrap();
                    assert_eq!((hour, minute), (9, 0), "local automation {slot}");
                }
            }
            for (index, slot) in preview.into_iter().enumerate() {
                let due = parsed.latest_due_in_range_tz(after, slot, timezone);
                assert_eq!(due, (Some(slot), index + 1), "automation due {custom}");
            }
        }

        let slots =
            |days: [&str; 3], time: &str| days.map(|day| ts_ms(&format!("2026-{day}T{time}:00Z")));
        let july = ["07-15", "07-16", "07-17"];
        let seoul = slots(july, "00:00");
        let india = slots(july, "03:30");
        let utc = slots(july, "09:00");
        for (zone, calendar, bot, automation) in [
            (Some("Asia/Seoul"), seoul, seoul, Some(seoul)),
            (Some("Asia/Kolkata"), seoul, utc, Some(india)),
            (Some("UTC+05:30"), india, india, Some(india)),
            (None, seoul, utc, None),
            (Some("Missing/Zone"), seoul, utc, Some(utc)),
        ] {
            let mut preset = json!({"timeOfDay": "09:00"});
            if let Some(zone) = zone {
                preset["timezone"] = json!(zone);
            }
            compare(
                "2026-07-14T23:59:00Z",
                preset,
                "0 9 * * *",
                calendar,
                bot,
                automation,
            );
        }

        let ny = "America/New_York";
        let weekdays = ["07-17", "07-20", "07-21"];
        let summer = slots(weekdays, "14:00");
        compare(
            "2026-07-16T23:59:00Z",
            json!({"scheduleMode": "weekdays", "timeOfDay": "09:00", "timezone": ny}),
            "0 9 * * 1-5",
            summer,
            summer,
            Some(slots(weekdays, "13:00")),
        );
        let after_midnight = ["07-18", "07-21", "07-25"];
        let weekly = slots(after_midnight, "01:30");
        compare(
            "2026-07-16T23:59:00Z",
            json!({"daysOfWeek": ["mon", "fri"], "timeOfDay": "20:30", "timezone": ny}),
            "30 20 * * 1,5",
            weekly,
            weekly,
            Some(slots(after_midnight, "00:30")),
        );
        let spring = slots(["03-08", "03-09", "03-10"], "07:30");
        compare(
            "2026-03-07T23:59:00Z",
            json!({"timeOfDay": "02:30", "timezone": ny}),
            "30 2 * * *",
            spring,
            spring,
            Some(slots(["03-09", "03-10", "03-11"], "06:30")),
        );
        let fall = slots(["11-01", "11-02", "11-03"], "06:30");
        compare(
            "2026-10-31T23:59:00Z",
            json!({"timeOfDay": "01:30", "timezone": ny}),
            "30 1 * * *",
            fall,
            fall,
            Some([ts_ms("2026-11-01T05:30:00Z"), fall[0], fall[1]]),
        );
    }

    #[test]
    fn local_timezone_rule_unifies_calendar_bot_and_automation_candidates() {
        use super::latest_routine_occurrence_in_window;

        fn compare_local(
            after: &str,
            preset: serde_json::Value,
            cron: &str,
            expected: Option<[i64; 3]>,
        ) {
            let after = ts_ms(after);
            let end = after + super::UPCOMING_LOOKAHEAD_MS;
            let timezone = preset["timezone"].as_str();
            let mut custom = json!({"cron": cron, "timezoneRule": "local"});
            if let Some(tz) = timezone {
                custom["timezone"] = json!(tz);
            }
            for meta in [&preset, &custom] {
                let cal = expand_routine_occurrences(meta, after + 1, end, 540, 3);
                let bot = expand_routine_occurrences(meta, after + 1, end, 0, 3);
                assert_eq!(cal, bot, "cal == bot for {meta}");
                match expected {
                    Some(exp) => {
                        assert_eq!(cal, exp, "local expected for {meta}");
                        let mut start = after + 1;
                        for slot in exp {
                            assert_eq!(
                                latest_routine_occurrence_in_window(meta, start, slot - 1, 0),
                                None,
                                "before {slot} {meta}"
                            );
                            assert_eq!(
                                latest_routine_occurrence_in_window(meta, start, slot, 0),
                                Some(slot),
                                "at {slot} {meta}"
                            );
                            start = slot + 1;
                        }
                    }
                    None if timezone.is_none() => {
                        assert_eq!(cal.len(), 3, "unset local len for {meta}");
                        for &slot in &cal {
                            let (h, m, _) = super::local_hour_minute_for_tz(slot, None).unwrap();
                            assert_eq!((h, m), (9, 0), "unset local clock {slot}");
                        }
                    }
                    None => {
                        assert!(cal.is_empty(), "unknown zone fail-closed {meta}");
                        assert_eq!(
                            latest_routine_occurrence_in_window(meta, after + 1, end, 0),
                            None,
                            "unknown zone latest fail-closed {meta}"
                        );
                    }
                }
            }

            let parsed = ParsedCron::parse(cron).expect("valid cron");
            let aut = parsed.expand_in_range_tz_local(after + 1, end, timezone, 3);
            match expected {
                Some(exp) => {
                    assert_eq!(aut, exp, "aut == local for {custom}");
                    for (index, slot) in aut.into_iter().enumerate() {
                        assert_eq!(
                            parsed.latest_due_in_range_tz_local(after, slot, timezone),
                            (Some(slot), index + 1),
                            "aut due {custom}"
                        );
                    }
                }
                None if timezone.is_none() => {
                    let cal = expand_routine_occurrences(&custom, after + 1, end, 540, 3);
                    assert_eq!(aut, cal, "aut == cal for unset local");
                }
                None => {
                    assert!(aut.is_empty(), "aut fail-closed unknown zone");
                    assert_eq!(
                        parsed.latest_due_in_range_tz_local(after, end, timezone),
                        (None, 0)
                    );
                }
            }
        }

        let slots =
            |days: [&str; 3], time: &str| days.map(|day| ts_ms(&format!("2026-{day}T{time}:00Z")));
        let july = ["07-15", "07-16", "07-17"];
        let seoul = slots(july, "00:00");
        let india = slots(july, "03:30");
        for (zone, expected) in [
            (Some("Asia/Seoul"), Some(seoul)),
            (Some("Asia/Kolkata"), Some(india)),
            (Some("UTC+05:30"), Some(india)),
            (None, None),
            (Some("Missing/Zone"), None),
        ] {
            let mut preset = json!({"timeOfDay": "09:00", "timezoneRule": "local"});
            if let Some(z) = zone {
                preset["timezone"] = json!(z);
            }
            compare_local("2026-07-14T23:59:00Z", preset, "0 9 * * *", expected);
        }

        let ny = "America/New_York";
        let weekdays = ["07-17", "07-20", "07-21"];
        compare_local(
            "2026-07-16T23:59:00Z",
            json!({"scheduleMode": "weekdays", "timeOfDay": "09:00", "timezone": ny, "timezoneRule": "local"}),
            "0 9 * * 1-5",
            Some(slots(weekdays, "13:00")),
        );
        compare_local(
            "2026-03-07T23:59:00Z",
            json!({"timeOfDay": "02:30", "timezone": ny, "timezoneRule": "local"}),
            "30 2 * * *",
            Some([
                ts_ms("2026-03-08T07:00:00Z"),
                ts_ms("2026-03-09T06:30:00Z"),
                ts_ms("2026-03-10T06:30:00Z"),
            ]),
        );
        compare_local(
            "2026-10-31T23:59:00Z",
            json!({"timeOfDay": "01:30", "timezone": ny, "timezoneRule": "local"}),
            "30 1 * * *",
            Some([
                ts_ms("2026-11-01T05:30:00Z"),
                ts_ms("2026-11-02T06:30:00Z"),
                ts_ms("2026-11-03T06:30:00Z"),
            ]),
        );

        let gap_cron = ParsedCron::parse("*/15 2 * * *").expect("gap cron");
        let gap_hits = gap_cron.expand_in_range_tz_local(
            ts_ms("2026-03-08T06:00:00Z"),
            ts_ms("2026-03-08T08:00:00Z"),
            Some(ny),
            10,
        );
        assert_eq!(gap_hits, vec![ts_ms("2026-03-08T07:00:00Z")]);

        let preview = |meta: serde_json::Value, after: &str| {
            super::preview_schedule_occurrences(&meta, ts_ms(after)).expect("valid preview")
        };
        for (zone, expected) in [("Asia/Seoul", seoul), ("Asia/Kolkata", india)] {
            assert_eq!(
                preview(
                    json!({"scheduleMode":"daily","timezoneRule":"local","timezone":zone,"timeOfDay":"09:00"}),
                    "2026-07-14T23:59:00Z"
                ),
                expected
            );
        }
        assert_eq!(
            preview(
                json!({"scheduleMode":"custom","timezoneRule":"local","timezone":ny,"cron":"*/15 2 * * *"}),
                "2026-03-08T06:00:00Z"
            ),
            [
                ts_ms("2026-03-08T07:00:00Z"),
                ts_ms("2026-03-09T06:00:00Z"),
                ts_ms("2026-03-09T06:15:00Z")
            ]
        );
        assert_eq!(
            preview(
                json!({"scheduleMode":"daily","timezoneRule":"local","timezone":ny,"timeOfDay":"01:30"}),
                "2026-11-01T05:30:00Z"
            ),
            slots(["11-02", "11-03", "11-04"], "06:30")
        );
        assert_eq!(
            preview(
                json!({"scheduleMode":"custom","timezoneRule":"local","timezone":"UTC","cron":"0 0 29 2 *"}),
                "2096-02-29T00:00:00Z"
            ),
            [
                ts_ms("2104-02-29T00:00:00Z"),
                ts_ms("2108-02-29T00:00:00Z"),
                ts_ms("2112-02-29T00:00:00Z")
            ]
        );

        let spring_cron = ParsedCron::parse("30 2 * * *").expect("spring cron");
        assert_eq!(
            spring_cron.latest_due_in_range_tz_local(
                ts_ms("2026-03-07T23:59:00Z"),
                ts_ms("2026-03-08T06:59:00Z"),
                Some(ny),
            ),
            (None, 0)
        );
        assert_eq!(
            spring_cron.latest_due_in_range_tz_local(
                ts_ms("2026-03-07T23:59:00Z"),
                ts_ms("2026-03-08T07:00:00Z"),
                Some(ny),
            ),
            (Some(ts_ms("2026-03-08T07:00:00Z")), 1)
        );

        let fall_cron = ParsedCron::parse("30 1 * * *").expect("fall cron");
        assert_eq!(
            fall_cron.latest_due_in_range_tz_local(
                ts_ms("2026-10-31T23:59:00Z"),
                ts_ms("2026-11-01T06:30:00Z"),
                Some(ny),
            ),
            (Some(ts_ms("2026-11-01T05:30:00Z")), 1)
        );

        let calcutta =
            json!({"timeOfDay": "09:00", "timezone": "Asia/Calcutta", "timezoneRule": "local"});
        assert_eq!(
            expand_routine_occurrences(
                &calcutta,
                ts_ms("2026-07-14T23:59:00Z") + 1,
                ts_ms("2026-07-18T00:00:00Z"),
                540,
                3,
            ),
            india
        );
    }

    #[test]
    fn timezone_rule_opt_in_defaults_switches_and_reverts_without_replay() {
        use af_desk_db::RoutineWakeCursorStore;

        let dir = std::env::temp_dir().join(format!(
            "af-tz-rule-opt-in-{}-{}",
            std::process::id(),
            af_desk_db::write::now_millis()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = DeskDb::open(&dir.join("desk.db"), None).expect("open db");
        let bot = db
            .create_bot(&json!({ "displayName": "시간대 봇", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        let created = db
            .create_bot_routine(
                &bot_id,
                &json!({
                    "routineId": "new-kolkata",
                    "title": "새 콜카타 루틴",
                    "scheduleMode": "daily",
                    "timeOfDay": "09:00",
                    "timezone": "Asia/Kolkata",
                    "missedPolicy": "run_once_on_wake",
                    "paused": false
                }),
            )
            .expect("create routine");
        assert_eq!(created["timezoneRule"], "local");

        let err = db
            .create_bot_routine(
                &bot_id,
                &json!({
                    "routineId": "bad-rule",
                    "title": "잘못된 규칙",
                    "scheduleMode": "daily",
                    "timeOfDay": "09:00",
                    "timezone": "Asia/Seoul",
                    "timezoneRule": "invalid",
                    "paused": true
                }),
            )
            .expect_err("reject invalid rule");
        assert!(err.to_string().contains("timezoneRule"));

        let legacy_meta = json!({
            "title": "기존 콜카타 루틴",
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Kolkata",
            "missedPolicy": "run_once_on_wake",
            "quietHours": { "start": "22:00", "end": "07:00", "timezone": "Asia/Seoul" }
        });
        let legacy_ver = super::routine_schedule_version(&legacy_meta);
        let legacy_wm = serde_json::to_string(&json!({ "routineMeta": legacy_meta })).unwrap();
        let t_seed = ts_ms("2026-07-14T23:59:00Z");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_watch_cursors \
                 (watch_id, bot_id, routine_id, baseline_recorded, change_seq, last_digest_sha256, \
                  watermark_json, consecutive_errors, needs_you_card_id, watch_disabled, updated_at) \
                 VALUES ('rt_legacy_kolkata', ?1, 'legacy-kolkata', 0, 0, NULL, ?2, 0, NULL, 0, ?3)",
                af_desk_db::rusqlite::params![bot_id, legacy_wm, t_seed],
            )?;
            conn.execute(
                "INSERT INTO trigger_routine_state (routine_id, bot_id, state) VALUES ('legacy-kolkata', ?1, 'enabled')",
                af_desk_db::rusqlite::params![bot_id],
            )?;
            Ok(())
        })
        .expect("seed legacy routine");
        db.load_or_init_routine_wake_cursor(&bot_id, "legacy-kolkata", legacy_ver, true, t_seed)
            .expect("seed cursor");

        let renamed = db
            .patch_bot_routine(&bot_id, "legacy-kolkata", &json!({ "title": "제목 수정" }))
            .expect("patch title");
        assert!(renamed["meta"].get("timezoneRule").is_none());
        assert_eq!(
            super::routine_schedule_version(&renamed["meta"]),
            legacy_ver
        );
        assert_eq!(renamed["meta"]["timezone"], "Asia/Kolkata");
        assert_eq!(renamed["meta"]["quietHours"]["timezone"], "Asia/Seoul");

        let switched = db
            .patch_bot_routine(
                &bot_id,
                "legacy-kolkata",
                &json!({ "timezoneRule": "local" }),
            )
            .expect("switch to local");
        let local_ver = super::routine_schedule_version(&switched["meta"]);
        assert_eq!(switched["timezoneRule"], "local");
        assert_ne!(local_ver, legacy_ver);
        assert_eq!(switched["meta"]["timezone"], "Asia/Kolkata");
        assert_eq!(switched["meta"]["quietHours"]["timezone"], "Asia/Seoul");

        let switched_at = switched["meta"]["timezoneRuleChangedAtMs"]
            .as_i64()
            .expect("timezoneRuleChangedAtMs");
        let t_switch = switched_at.saturating_sub(60_000);
        let cursor_after_switch = db
            .load_or_init_routine_wake_cursor(&bot_id, "legacy-kolkata", local_ver, true, t_switch)
            .expect("cursor reset");
        assert_eq!(cursor_after_switch.schedule_version, local_ver);
        assert_eq!(cursor_after_switch.evaluated_through_ms, switched_at);
        assert!(cursor_after_switch.pending_slot_ms.is_none());

        let reverted = db
            .patch_bot_routine(
                &bot_id,
                "legacy-kolkata",
                &json!({ "timezoneRule": "legacy" }),
            )
            .expect("revert to legacy");
        assert_eq!(reverted["timezoneRule"], "legacy");
        assert_eq!(
            super::routine_schedule_version(&reverted["meta"]),
            legacy_ver
        );

        let now_ms = ts_ms("2026-07-14T23:59:00Z");
        let local_dry =
            super::evaluate_bot_routine_dry_run_at(&db, &bot_id, "new-kolkata", None, 540, now_ms)
                .expect("kolkata local dry run");
        assert_eq!(local_dry["dryRun"]["valid"], true);
        assert_eq!(local_dry["dryRun"]["timezoneRule"], "local");
        assert_eq!(
            local_dry["dryRun"]["nextRunAtMs"],
            ts_ms("2026-07-15T03:30:00Z")
        );
        assert!(
            !local_dry["dryRun"]["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w == "unrecognized_timezone")
        );

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "unknown-local",
                "title": "알 수 없는 지역",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "Missing/Zone",
                "paused": false
            }),
        )
        .expect("create unknown zone routine");
        let unknown_dry = super::evaluate_bot_routine_dry_run_at(
            &db,
            &bot_id,
            "unknown-local",
            None,
            540,
            now_ms,
        )
        .expect("unknown local dry run");
        assert_eq!(unknown_dry["dryRun"]["valid"], false);
        assert_eq!(unknown_dry["dryRun"]["timezoneRule"], "local");
        assert!(unknown_dry["dryRun"]["nextRunAtMs"].is_null());
        assert!(
            unknown_dry["dryRun"]["warnings"]
                .as_array()
                .unwrap()
                .iter()
                .any(|w| w == "unrecognized_timezone")
        );
        assert!(
            unknown_dry["dryRun"]["errors"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e == "no_upcoming_occurrence")
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn local_rule_quiet_hours_interval_long_gap_and_switch_floor() {
        let kolkata_meta = json!({
            "scheduleMode": "daily",
            "timeOfDay": "09:00",
            "timezone": "Asia/Kolkata",
            "timezoneRule": "local",
            "quietHours": { "start": "22:00", "end": "07:00" }
        });
        let legacy_offset = resolve_timezone_offset(Some("Asia/Kolkata"), 0);
        let ist_9am = ts_ms("2026-07-15T03:30:00Z");
        assert!(super::slot_in_quiet_hours(
            ist_9am,
            &kolkata_meta["quietHours"],
            legacy_offset
        ));
        assert!(!super::slot_in_quiet_hours_for_meta(
            ist_9am,
            &kolkata_meta["quietHours"],
            &kolkata_meta,
            legacy_offset
        ));
        let ist_11pm = ts_ms("2026-07-15T17:30:00Z");
        assert!(super::slot_in_quiet_hours_for_meta(
            ist_11pm,
            &kolkata_meta["quietHours"],
            &kolkata_meta,
            legacy_offset
        ));

        let interval_meta = json!({
            "scheduleMode": "interval",
            "intervalHours": 2,
            "timezone": "America/New_York",
            "timezoneRule": "local"
        });
        let dst_start = ts_ms("2026-03-08T00:00:00Z");
        let dst_end = ts_ms("2026-03-09T00:00:00Z");
        let expanded = expand_routine_occurrences(&interval_meta, dst_start, dst_end, 0, 50);
        let latest =
            super::latest_routine_occurrence_in_window(&interval_meta, dst_start, dst_end, 0);
        assert_eq!(expanded.last().copied(), latest);

        let every_min = ParsedCron::parse("* * * * *").expect("every minute");
        let long_start = ts_ms("2026-01-01T00:00:00Z");
        let long_end = ts_ms("2026-07-01T12:34:00Z");
        let (latest_long, _) =
            every_min.latest_due_in_range_tz_local(long_start, long_end, Some("Asia/Seoul"));
        assert_eq!(latest_long, Some(long_end));

        let dir = std::env::temp_dir().join(format!(
            "af-tz-switch-floor-{}-{}",
            std::process::id(),
            af_desk_db::write::now_millis()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = DeskDb::open(&dir.join("desk.db"), None).expect("open db");
        let bot = db
            .create_bot(&json!({ "displayName": "전환 봇", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "skip-switch",
                "title": "스킵 전환",
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "timezone": "America/New_York",
                "timezoneRule": "legacy",
                "missedPolicy": "skip",
                "paused": false
            }),
        )
        .expect("create routine");
        let switched = db
            .patch_bot_routine(&bot_id, "skip-switch", &json!({ "timezoneRule": "local" }))
            .expect("switch to local");
        let routine_id = switched["routineId"]
            .as_str()
            .expect("routineId")
            .to_string();
        assert!(
            switched["meta"]["timezoneRuleChangedAtMs"]
                .as_i64()
                .is_some()
        );
        let set_changed_at = |ts: i64| {
            let mut wm = json!({ "routineMeta": switched["meta"].clone() });
            wm["routineMeta"]["timezoneRuleChangedAtMs"] = json!(ts);
            let wm_str = serde_json::to_string(&wm).expect("serialize wm");
            let updated = db
                .with_conn(|conn| {
                    Ok(conn.execute(
                        "UPDATE bot_watch_cursors SET watermark_json = ?3 WHERE bot_id = ?1 AND routine_id = ?2",
                        af_desk_db::rusqlite::params![bot_id, routine_id, wm_str],
                    )?)
                })
                .expect("update changed_at");
            assert_eq!(updated, 1);
        };
        let slot_1300 = ts_ms("2026-07-15T13:00:00Z");
        let after_slot_switch = ts_ms("2026-07-15T13:00:40Z");
        set_changed_at(after_slot_switch);
        let mut state_after = super::RoutineSchedulerState::new(ts_ms("2026-07-15T12:59:30Z"));
        let due_after =
            super::collect_due_routine_slots(&db, &mut state_after, ts_ms("2026-07-15T13:00:50Z"))
                .expect("collect due after slot switch");
        assert!(
            due_after.is_empty(),
            "must not replay 13:00 slot when switched at 13:00:40"
        );

        let before_slot_switch = ts_ms("2026-07-15T12:59:50Z");
        set_changed_at(before_slot_switch);
        let mut state_before = super::RoutineSchedulerState::new(ts_ms("2026-07-15T12:59:30Z"));
        let due_before =
            super::collect_due_routine_slots(&db, &mut state_before, ts_ms("2026-07-15T13:00:10Z"))
                .expect("collect due before slot switch");
        assert_eq!(
            due_before.iter().map(|s| s.slot_ms).collect::<Vec<_>>(),
            vec![slot_1300]
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn budget_days_follow_the_zone_across_midnight_and_clock_changes() {
        let utc = |raw: &str| {
            DateTime::parse_from_rfc3339(raw)
                .expect("time")
                .with_timezone(&chrono::Utc)
        };
        let seoul = |raw: &str| super::budget_periods(Some("Asia/Seoul"), utc(raw)).expect("seoul");
        let eight = seoul("2026-11-10T08:00:00+09:00");
        assert_eq!(eight.day.to_string(), "2026-11-10");
        assert_eq!(eight.day_start, utc("2026-11-10T00:00:00+09:00"));
        assert_eq!(eight.month_start, utc("2026-11-01T00:00:00+09:00"));
        assert_eq!(seoul("2026-11-10T09:00:00+09:00"), eight);
        assert_eq!(seoul("2026-11-10T23:59:59+09:00"), eight);
        assert_eq!(
            seoul("2026-11-11T00:00:00+09:00").day_start,
            eight.next_day_start
        );
        assert_eq!(
            seoul("2026-11-30T23:59:59+09:00").month.to_string(),
            "2026-11-01"
        );
        assert_eq!(
            seoul("2026-12-01T00:00:00+09:00").month.to_string(),
            "2026-12-01"
        );

        let new_york =
            |raw: &str| super::budget_periods(Some("America/New_York"), utc(raw)).expect("ny");
        let spring = new_york("2026-03-08T12:00:00-04:00");
        assert_eq!(spring.day_start, utc("2026-03-08T00:00:00-05:00"));
        assert_eq!(spring.next_day_start, utc("2026-03-09T00:00:00-04:00"));
        assert_eq!(spring.month_start, utc("2026-03-01T00:00:00-05:00"));
        let autumn = new_york("2026-11-01T12:00:00-05:00");
        assert_eq!(autumn.day_start, utc("2026-11-01T00:00:00-04:00"));
        assert_eq!(autumn.next_day_start, utc("2026-11-02T00:00:00-05:00"));

        let no_midnight =
            super::budget_periods(Some("America/Santiago"), utc("2026-09-06T12:00:00-03:00"))
                .expect("santiago");
        assert_eq!(no_midnight.day_start, utc("2026-09-06T01:00:00-03:00"));
    }

    #[test]
    fn persisted_missed_policy_cursors_survive_restart_and_boot_reconciles_human_wall() {
        use std::fs;

        use super::{RoutineSchedulerState, run_scheduler_tick_sync};

        let dir = std::env::temp_dir().join(format!("sched-3381-6-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Restart Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-catchup",
                "title": "Catch Up",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "maxCatchUp": 2,
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create catch_up routine");
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-runonce",
                "title": "Run Once",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "run_once",
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create run_once routine");

        let t0 = DateTime::parse_from_rfc3339("2026-12-07T08:00:00Z")
            .expect("t0")
            .timestamp_millis();
        let mut before_restart = RoutineSchedulerState::new(t0 - 10_000);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut before_restart, t0 + 5_000).expect("initial tick"),
            2
        );

        let after_downtime = t0 + 185_000;
        let mut after_restart = RoutineSchedulerState::new(after_downtime);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut after_restart, after_downtime + 5_000)
                .expect("post-restart catch_up/run_once tick"),
            3
        );
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut after_restart, after_downtime + 10_000)
                .expect("no duplicate dispatch after cursor advance"),
            0
        );

        let wall_run = db
            .create_bot_run(
                &bot_id,
                &json!({
                    "domain": "custom",
                    "routineId": format!("{bot_id}:rt-catchup"),
                    "overlapPolicy": "run_anyway"
                }),
                af_desk_db::UsageInitiatorKind::OwnerRoutine,
            )
            .expect("create wall run");
        let wall_run_id = wall_run["runId"].as_str().expect("wall run id").to_string();
        db.pause_bot_run_for_human_wall(
            &bot_id,
            &wall_run_id,
            af_desk_db::bot_browser_db::BotHumanWallDetails {
                wall_kind: "captcha",
                signal: "verify",
                url: "https://example.com",
                origin: "https://example.com",
                site_etld1: "example.com",
                message: "captcha verification required",
            },
        )
        .expect("pause for human wall");
        assert_eq!(
            db.get_bot_run_state(&wall_run_id)
                .expect("wall state")
                .as_deref(),
            Some("WAITING_HUMAN_WALL")
        );
        let queued_run = db
            .create_bot_run(
                &bot_id,
                &json!({
                    "domain": "custom",
                    "routineId": format!("{bot_id}:rt-runonce"),
                    "overlapPolicy": "queue"
                }),
                af_desk_db::UsageInitiatorKind::OwnerRoutine,
            )
            .expect("create queued run");
        let queued_run_id = queued_run["runId"]
            .as_str()
            .expect("queued run id")
            .to_string();
        assert_eq!(queued_run["state"], "QUEUED");

        let reconciled = db
            .reconcile_orphaned_bot_routine_runs_on_boot()
            .expect("reconcile on boot");
        assert!(reconciled >= 1);
        assert_eq!(
            db.get_bot_run_state(&wall_run_id)
                .expect("reconciled wall state")
                .as_deref(),
            Some("FAILED")
        );
        assert_eq!(
            db.get_bot_run_state(&queued_run_id)
                .expect("queued state preserved")
                .as_deref(),
            Some("QUEUED")
        );

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn paused_routine_reenable_skips_paused_window_and_long_downtime_caps_run_once_and_catch_up() {
        use std::fs;

        use super::{RoutineSchedulerState, run_scheduler_tick_sync};

        let dir = std::env::temp_dir().join(format!("sched-3381-r2-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Downtime Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();

        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-long-catchup",
                "title": "Long Catch Up",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "maxCatchUp": 2,
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create long catchup routine");
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-long-runonce",
                "title": "Long Run Once",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "run_once",
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create long run_once routine");

        let t0 = DateTime::parse_from_rfc3339("2026-12-07T00:00:00Z")
            .expect("t0")
            .timestamp_millis();
        let mut st = RoutineSchedulerState::new(t0 - 10_000);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut st, t0 + 5_000).unwrap(),
            2
        );

        let after_12h = t0 + 12 * 3_600_000;
        let mut after_restart = RoutineSchedulerState::new(after_12h);
        let recovered = run_scheduler_tick_sync(&db, &mut after_restart, after_12h).unwrap();
        assert_eq!(
            recovered, 3,
            "catch_up(maxCatchUp=2) + run_once(1) must fire exactly 3 runs across 12h downtime"
        );
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut after_restart, after_12h + 10_000).unwrap(),
            0,
            "cursor must advance to now so next tick does not repeat run_once or exceed maxCatchUp"
        );

        drop(db);
        let pause_db =
            DeskDb::open(&dir.join("pause-between-ticks.sqlite"), Some(&migrations)).expect("db2");
        let pause_bot = pause_db
            .create_bot(&json!({
                "displayName": "Pause Between Ticks Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create pause bot");
        let pause_bot_id = pause_bot["botId"]
            .as_str()
            .expect("pause botId")
            .to_string();
        pause_db
            .create_bot_routine(
                &pause_bot_id,
                &json!({
                    "routineId": "rt-pause-between-ticks",
                    "title": "Pause Between Ticks",
                    "scheduleMode": "interval",
                    "intervalMinutes": 1,
                    "missedPolicy": "catch_up",
                    "maxCatchUp": 3,
                    "overlapPolicy": "run_anyway",
                    "paused": false
                }),
            )
            .expect("create pause-between-ticks routine");
        let wall_now = now_millis();
        let before_pause = wall_now - 10 * 60_000;
        let mut pause_st = RoutineSchedulerState::new(before_pause - 60_000);
        assert_eq!(
            run_scheduler_tick_sync(&pause_db, &mut pause_st, before_pause).unwrap(),
            1
        );
        pause_db
            .patch_bot_routine(
                &pause_bot_id,
                "rt-pause-between-ticks",
                &json!({ "paused": true }),
            )
            .expect("pause routine between ticks");
        pause_db
            .patch_bot_routine(
                &pause_bot_id,
                "rt-pause-between-ticks",
                &json!({ "paused": false }),
            )
            .expect("resume routine between ticks");
        let scoped_pause_rid = format!("{pause_bot_id}:rt-pause-between-ticks");
        let resume_eval_ms: i64 = pause_db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT evaluated_through_ms FROM routine_wake_cursors \
                     WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![pause_bot_id, scoped_pause_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read resumed cursor");
        let next_tick_before_resume_floor = resume_eval_ms.saturating_sub(5_000);
        assert_eq!(
            run_scheduler_tick_sync(&pause_db, &mut pause_st, next_tick_before_resume_floor)
                .unwrap(),
            0,
            "schedules inside paused interval must not fire even when pause+resume happened between ticks"
        );
        let after_resume_minute = resume_eval_ms - resume_eval_ms.rem_euclid(60_000) + 65_000;
        assert_eq!(
            run_scheduler_tick_sync(&pause_db, &mut pause_st, after_resume_minute).unwrap(),
            1,
            "routine must resume firing slots after the resume timestamp"
        );

        drop(pause_db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn repeated_pause_noop_preserves_pending_slot_and_cursor_until_real_transition() {
        use std::fs;

        use af_desk_db::RoutineWakeCursorStore;

        let dir = std::env::temp_dir().join(format!("sched-3508b-m1-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("noop-pause.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Noop Pause Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-noop-pause",
                "title": "Noop Pause",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "run_once_on_wake",
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create routine");
        let scoped_rid = format!("{bot_id}:rt-noop-pause");
        let saved_eval_ms = 1_700_000_000_000_i64;
        let saved_pending_ms = 1_700_000_060_000_i64;
        let watch_id: String = db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT OR REPLACE INTO routine_wake_cursors \
                     (bot_id, routine_id, schedule_version, evaluated_through_ms, \
                      last_claimed_slot_ms, pending_slot_ms, claimed_run_id, status, updated_at) \
                     VALUES (?1, ?2, 1, ?3, NULL, ?4, NULL, 'idle', ?3)",
                    af_desk_db::rusqlite::params![
                        bot_id,
                        scoped_rid,
                        saved_eval_ms,
                        saved_pending_ms
                    ],
                )?;
                conn.query_row(
                    "SELECT watch_id FROM bot_watch_cursors WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("seed cursor and load watch_id");

        db.patch_bot_routine(&bot_id, "rt-noop-pause", &json!({ "paused": false }))
            .expect("noop patch paused=false");
        let after_noop_patch = db
            .load_or_resume_active_routine_cursor(&bot_id, &scoped_rid, 1, 0, now_millis())
            .expect("cursor after noop patch");
        assert_eq!(after_noop_patch.status, "idle");
        assert_eq!(after_noop_patch.evaluated_through_ms, saved_eval_ms);
        assert_eq!(after_noop_patch.pending_slot_ms, Some(saved_pending_ms));

        db.upsert_bot_watch_cursor(&json!({
            "action": "set_disabled",
            "watchId": watch_id,
            "disabled": false
        }))
        .expect("noop watch set_disabled=false");
        let after_noop_watch = db
            .load_or_resume_active_routine_cursor(&bot_id, &scoped_rid, 1, 0, now_millis())
            .expect("cursor after noop watch");
        assert_eq!(after_noop_watch.status, "idle");
        assert_eq!(after_noop_watch.evaluated_through_ms, saved_eval_ms);
        assert_eq!(after_noop_watch.pending_slot_ms, Some(saved_pending_ms));

        db.patch_bot_routine(&bot_id, "rt-noop-pause", &json!({ "paused": true }))
            .expect("real pause transition");
        let after_pause = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, evaluated_through_ms, pending_slot_ms \
                     FROM routine_wake_cursors WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, Option<i64>>(2)?,
                        ))
                    },
                )
                .map_err(Into::into)
            })
            .expect("read paused cursor");
        assert_eq!(after_pause.0, "disabled");
        assert!(after_pause.1 > saved_eval_ms);
        assert_eq!(after_pause.2, None);

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE routine_wake_cursors \
                 SET evaluated_through_ms = ?3, pending_slot_ms = ?4 \
                 WHERE bot_id = ?1 AND routine_id = ?2",
                af_desk_db::rusqlite::params![bot_id, scoped_rid, saved_eval_ms, saved_pending_ms],
            )
            .map_err(Into::into)
        })
        .expect("rewind disabled cursor to check noop paused=true");
        db.patch_bot_routine(&bot_id, "rt-noop-pause", &json!({ "paused": true }))
            .expect("noop patch paused=true");
        let after_noop_pause = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, evaluated_through_ms, pending_slot_ms \
                     FROM routine_wake_cursors WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, i64>(1)?,
                            r.get::<_, Option<i64>>(2)?,
                        ))
                    },
                )
                .map_err(Into::into)
            })
            .expect("read cursor after noop paused=true");
        assert_eq!(after_noop_pause.0, "disabled");
        assert_eq!(after_noop_pause.1, saved_eval_ms);
        assert_eq!(after_noop_pause.2, Some(saved_pending_ms));

        let expected_sched_ver: i64 = db
            .list_all_bot_routines()
            .expect("list routines")
            .into_iter()
            .find(|r| r.get("routineId").and_then(serde_json::Value::as_str) == Some(&scoped_rid))
            .and_then(|r| r.get("meta").cloned())
            .map(|m| super::routine_schedule_version(&m))
            .expect("expected schedule version");
        db.upsert_bot_watch_cursor(&json!({
            "action": "set_disabled",
            "watchId": watch_id,
            "disabled": false
        }))
        .expect("real resume via watch set_disabled=false");
        let (raw_status, raw_ver, raw_eval, raw_pending): (String, i64, i64, Option<i64>) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status, schedule_version, evaluated_through_ms, pending_slot_ms \
                     FROM routine_wake_cursors WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .map_err(Into::into)
            })
            .expect("read resumed cursor directly from db");
        assert_eq!(raw_status, "idle");
        assert_eq!(raw_ver, expected_sched_ver);
        assert!(raw_eval > saved_eval_ms);
        assert_eq!(raw_pending, None);
        let after_watch_resume = db
            .load_or_resume_active_routine_cursor(
                &bot_id,
                &scoped_rid,
                expected_sched_ver,
                0,
                now_millis(),
            )
            .expect("cursor after watch resume");
        assert_eq!(after_watch_resume.status, "idle");
        assert_eq!(after_watch_resume.schedule_version, expected_sched_ver);
        assert!(after_watch_resume.evaluated_through_ms > saved_eval_ms);
        assert_eq!(after_watch_resume.pending_slot_ms, None);

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn pre_first_tick_pause_resume_preserves_schedule_version_and_clamps_catch_up_tail() {
        use std::fs;

        use super::{RoutineSchedulerState, run_scheduler_tick_sync};

        let dir = std::env::temp_dir().join(format!("sched-3508b-r2-m1-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("pre-tick-pause.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Pre Tick Pause Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-pre-tick",
                "title": "Pre Tick",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "maxCatchUp": 99,
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create routine");
        let scoped_rid = format!("{bot_id}:rt-pre-tick");
        let meta = db
            .list_all_bot_routines()
            .expect("list routines")
            .into_iter()
            .find(|r| r.get("routineId").and_then(serde_json::Value::as_str) == Some(&scoped_rid))
            .and_then(|r| r.get("meta").cloned())
            .expect("meta");
        let expected_ver = super::routine_schedule_version(&meta);

        db.patch_bot_routine(&bot_id, "rt-pre-tick", &json!({ "paused": true }))
            .expect("pause before first tick");
        db.patch_bot_routine(&bot_id, "rt-pre-tick", &json!({ "paused": false }))
            .expect("resume before first tick");

        let (stored_ver, stored_status, resume_eval_ms): (i64, String, i64) = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT schedule_version, status, evaluated_through_ms \
                     FROM routine_wake_cursors WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
                )
                .map_err(Into::into)
            })
            .expect("read cursor created before first tick");
        assert_eq!(stored_ver, expected_ver);
        assert_eq!(stored_status, "idle");

        let first_due_after_resume = resume_eval_ms - resume_eval_ms.rem_euclid(60_000) + 65_000;
        let first_tick_late = first_due_after_resume + 60_000;
        let mut st = RoutineSchedulerState::new(first_tick_late);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut st, first_tick_late).expect("first tick"),
            2,
            "slots between pre-tick resume and first tick must not be dropped by schedule_version mismatch"
        );

        let after_20m = first_tick_late + 20 * 60_000;
        let clamped_runs =
            run_scheduler_tick_sync(&db, &mut st, after_20m).expect("clamped catch_up tick");
        assert_eq!(clamped_runs, super::MAX_CATCH_UP_SLOTS);

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn cursor_persist_failure_aborts_run_and_keeps_memory_cursor_unadvanced() {
        use std::fs;

        use super::{RoutineSchedulerState, run_scheduler_tick_sync};

        let dir = std::env::temp_dir().join(format!("sched-3508b-r2-m3-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("cursor-fail.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Cursor Fail Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-cursor-fail",
                "title": "Cursor Fail",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "maxCatchUp": 2,
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create routine");
        let scoped_rid = format!("{bot_id}:rt-cursor-fail");
        let cursor_key = (bot_id.clone(), scoped_rid.clone());

        let t0 = DateTime::parse_from_rfc3339("2026-12-07T08:00:00Z")
            .expect("t0")
            .timestamp_millis();
        let mut st = RoutineSchedulerState::new(t0 - 10_000);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut st, t0 + 5_000).expect("initial tick"),
            1
        );
        let eval_after_init: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT evaluated_through_ms FROM routine_wake_cursors \
                     WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("eval after init");
        let mem_after_init = st.last_dispatched_slot_ms.get(&cursor_key).copied();
        assert_eq!(eval_after_init, t0 + 5_000);

        db.with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_cursor_update \
                 BEFORE UPDATE ON routine_wake_cursors \
                 BEGIN SELECT RAISE(ABORT, 'forced_cursor_fail'); END;",
            )
            .map_err(Into::into)
        })
        .expect("install cursor failure trigger");

        let next_tick = t0 + 65_000;
        let err_or_zero = run_scheduler_tick_sync(&db, &mut st, next_tick);
        let total_runs_during_fail: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count runs during fail");
        let eval_during_fail: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT evaluated_through_ms FROM routine_wake_cursors \
                     WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("eval during fail");
        assert!(matches!(err_or_zero, Ok(0) | Err(_)));
        assert_eq!(total_runs_during_fail, 1);
        assert_eq!(eval_during_fail, eval_after_init);
        assert_eq!(
            st.last_dispatched_slot_ms.get(&cursor_key).copied(),
            mem_after_init
        );

        db.with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER fail_cursor_update;")
                .map_err(Into::into)
        })
        .expect("drop cursor failure trigger");

        let mut restarted_st = RoutineSchedulerState::new(next_tick);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut restarted_st, next_tick)
                .expect("recovery tick after restart"),
            1
        );
        let total_runs_after_recover: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count runs after recover");
        assert_eq!(total_runs_after_recover, 2);

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn forged_cursor_advance_in_create_bot_run_json_is_ignored() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("sched-3508b-r3-m1-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("forged-cursor.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "Trust Boundary Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-forged",
                "title": "Forged",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create routine");
        let scoped_rid = format!("{bot_id}:rt-forged");
        let meta = db
            .list_all_bot_routines()
            .expect("list routines")
            .into_iter()
            .find(|r| r.get("routineId").and_then(serde_json::Value::as_str) == Some(&scoped_rid))
            .and_then(|r| r.get("meta").cloned())
            .expect("meta");
        let sched_ver = super::routine_schedule_version(&meta);
        let orig_eval = 1_700_000_000_000_i64;
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO routine_wake_cursors \
                 (bot_id, routine_id, schedule_version, evaluated_through_ms, \
                  last_claimed_slot_ms, pending_slot_ms, claimed_run_id, status, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, 'idle', ?4)",
                af_desk_db::rusqlite::params![bot_id, scoped_rid, sched_ver, orig_eval],
            )
            .map_err(Into::into)
        })
        .expect("seed cursor");

        db.create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": scoped_rid,
                "overlapPolicy": "run_anyway",
                "cursorAdvance": {
                    "scheduleVersion": sched_ver,
                    "evaluatedThroughMs": i64::MAX
                }
            }),
            af_desk_db::UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create_bot_run ignores forged cursorAdvance");

        let eval_after: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT evaluated_through_ms FROM routine_wake_cursors \
                     WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read cursor");
        assert_eq!(eval_after, orig_eval);

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn stale_cursor_advance_cas_rejects_duplicate_run_after_concurrent_change() {
        use std::fs;

        let dir = std::env::temp_dir().join(format!("sched-3508b-r3-m5-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("cas-cursor.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "CAS Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-cas",
                "title": "CAS",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create routine");
        let scoped_rid = format!("{bot_id}:rt-cas");
        let meta = db
            .list_all_bot_routines()
            .expect("list routines")
            .into_iter()
            .find(|r| r.get("routineId").and_then(serde_json::Value::as_str) == Some(&scoped_rid))
            .and_then(|r| r.get("meta").cloned())
            .expect("meta");
        let sched_ver = super::routine_schedule_version(&meta);
        let base_eval = 1_700_000_000_000_i64;
        let concurrent_eval = base_eval + 120_000;
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO routine_wake_cursors \
                 (bot_id, routine_id, schedule_version, evaluated_through_ms, \
                  last_claimed_slot_ms, pending_slot_ms, claimed_run_id, status, updated_at) \
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL, 'idle', ?4)",
                af_desk_db::rusqlite::params![bot_id, scoped_rid, sched_ver, concurrent_eval],
            )
            .map_err(Into::into)
        })
        .expect("seed concurrently advanced cursor");

        let err = db
            .create_bot_run_with_cursor_advance(
                &bot_id,
                &json!({
                    "domain": "custom",
                    "routineId": scoped_rid,
                    "overlapPolicy": "run_anyway"
                }),
                af_desk_db::UsageInitiatorKind::OwnerRoutine,
                Some(af_desk_db::RoutineCursorAdvance {
                    schedule_version: sched_ver,
                    expected_evaluated_through_ms: base_eval,
                    evaluated_through_ms: base_eval + 60_000,
                }),
            )
            .expect_err("stale expected cursor must fail CAS");
        assert!(matches!(
            err,
            af_desk_db::DbError::Conflict {
                code: "routine_cursor_changed",
                ..
            }
        ));
        let count: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count runs");
        assert_eq!(count, 0);

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn catch_up_failure_aborts_remaining_slots_for_same_routine_in_tick() {
        use std::fs;

        use super::{RoutineSchedulerState, run_scheduler_tick_sync};

        let dir = std::env::temp_dir().join(format!("sched-3508b-r3-m4-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("abort-remaining.sqlite"), Some(&migrations)).expect("db");

        let bot = db
            .create_bot(&json!({
                "displayName": "CatchUp Abort Bot",
                "role": "ops",
                "agentHarness": "codex"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("botId").to_string();
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": "rt-abort",
                "title": "Abort",
                "scheduleMode": "interval",
                "intervalMinutes": 1,
                "missedPolicy": "catch_up",
                "maxCatchUp": 3,
                "overlapPolicy": "run_anyway",
                "paused": false
            }),
        )
        .expect("create routine");
        let scoped_rid = format!("{bot_id}:rt-abort");
        let cursor_key = (bot_id.clone(), scoped_rid.clone());

        let t0 = DateTime::parse_from_rfc3339("2026-12-07T08:00:00Z")
            .expect("t0")
            .timestamp_millis();
        let mut st = RoutineSchedulerState::new(t0 - 10_000);
        assert_eq!(
            run_scheduler_tick_sync(&db, &mut st, t0 + 5_000).expect("initial tick"),
            1
        );
        let init_eval = t0 + 5_000;
        let first_missed_slot = t0 + 60_000;
        db.with_conn(|conn| {
            conn.execute_batch(&format!(
                "CREATE TRIGGER fail_only_first_slot \
                 BEFORE UPDATE ON routine_wake_cursors \
                 WHEN NEW.evaluated_through_ms = {first_missed_slot} \
                 BEGIN SELECT RAISE(ABORT, 'first_slot_failed'); END;"
            ))
            .map_err(Into::into)
        })
        .expect("install first-slot-only failure trigger");

        let tick_after_two = t0 + 125_000;
        let started = run_scheduler_tick_sync(&db, &mut st, tick_after_two).expect("tick");
        assert_eq!(started, 0);
        let total_runs: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND routine_id = ?2",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("count runs");
        let eval_after: i64 = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT evaluated_through_ms FROM routine_wake_cursors \
                     WHERE bot_id = ?1 AND routine_id = ?2 LIMIT 1",
                    af_desk_db::rusqlite::params![bot_id, scoped_rid],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read cursor");
        assert_eq!(total_runs, 1);
        assert_eq!(eval_after, init_eval);
        assert_eq!(
            st.last_dispatched_slot_ms.get(&cursor_key).copied(),
            Some(t0)
        );

        drop(db);
        let _ = fs::remove_dir_all(dir);
    }
}
