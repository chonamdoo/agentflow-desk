use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    AnyElement, Div, ElementId, Hsla, InteractiveElement, ParentElement, Stateful, Styled, div, px,
    rgb,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemePalette, border, component_size, nara_layout, radius, space, type_scale, with_alpha,
};

use super::{NaraDisplayLang, render_skeleton_bar};

pub use crate::theme::nara_layout::{
    USAGE_CARD_MIN_WIDTH_PX, USAGE_DAILY_BAR_MAX_WIDTH_PX, USAGE_DAILY_CHART_HEIGHT_PX,
    USAGE_FILTER_MAX_WIDTH_PX, USAGE_FILTER_MENU_WIDTH_PX, USAGE_LIMIT_BAR_HEIGHT_PX,
    USAGE_LIMIT_TICK_HEIGHT_PX, USAGE_LIMIT_TICK_WIDTH_PX, USAGE_OVERLAY_HEIGHT_PX,
    USAGE_OVERLAY_MARGIN_PX, USAGE_OVERLAY_WIDTH_PX,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageOverlayTab {
    Cost,
    Tokens,
    #[default]
    Limits,
}

impl UsageOverlayTab {
    pub const ALL: [Self; 3] = [Self::Limits, Self::Cost, Self::Tokens];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Cost => "cost",
            Self::Tokens => "tokens",
            Self::Limits => "limits",
        }
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Cost, NaraDisplayLang::Ko) => "비용",
            (Self::Cost, NaraDisplayLang::En) => "Cost",
            (Self::Tokens, NaraDisplayLang::Ko) => "토큰",
            (Self::Tokens, NaraDisplayLang::En) => "Tokens",
            (Self::Limits, NaraDisplayLang::Ko) => "한도",
            (Self::Limits, NaraDisplayLang::En) => "Limits",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UsageOverlayRange {
    Day,
    #[default]
    Week,
    Month,
}

impl UsageOverlayRange {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
        }
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Day, NaraDisplayLang::Ko) => "오늘",
            (Self::Day, NaraDisplayLang::En) => "Today",
            (Self::Week, NaraDisplayLang::Ko) => "이번 주",
            (Self::Week, NaraDisplayLang::En) => "This week",
            (Self::Month, NaraDisplayLang::Ko) => "이번 달",
            (Self::Month, NaraDisplayLang::En) => "This month",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UsageFilterOption {
    pub id: String,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimitWindowInput {
    pub account_id: String,
    pub account_label: String,
    pub provider: String,
    pub provider_label: String,
    pub host_id: String,
    pub host_label: String,
    pub window_id: String,
    pub label: String,
    pub used_percent: Option<f64>,
    pub resets_at_ms: Option<i64>,
    pub window_minutes: Option<i64>,
    pub measured_at_label: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimitAccountInput {
    pub account_id: String,
    pub account_label: String,
    pub provider: String,
    pub provider_label: String,
    pub host_id: String,
    pub host_label: String,
    pub state: String,
    pub unavailable_reason: Option<String>,
    pub remaining_percent: Option<u8>,
    pub next_fetch_allowed_at_ms: Option<i64>,
    pub windows: Vec<UsageLimitWindowInput>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimitWindowView {
    pub label: String,
    pub remaining_percent: Option<u8>,
    pub is_exhausted: bool,
    pub is_near_limit: bool,
    pub resets_countdown: Option<String>,
    pub pace_tick_ratio: Option<f32>,
    pub measured_at_label: Option<String>,
    pub stale: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimitAccountView {
    pub accordion_key: String,
    pub account_id: String,
    pub account_label: String,
    pub host_id: String,
    pub host_label: String,
    pub status_label: Option<String>,
    pub is_billing_inactive: bool,
    pub is_near_limit: bool,
    pub is_exhausted: bool,
    pub lowest_remaining_percent: Option<u8>,
    pub windows: Vec<UsageLimitWindowView>,
    pub has_stale_data: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageProviderLimitGroup {
    pub provider: String,
    pub provider_label: String,
    pub accounts: Vec<UsageLimitAccountView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageReportSeriesInput {
    pub key: String,
    pub label: String,
    pub tokens: i64,
    pub resolved_cost_usd: Option<f64>,
    pub cost_status: String,
    pub unpriced_turns: i64,
    pub daily_tokens: Vec<i64>,
    pub daily_resolved_cost_usd: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageReportInput {
    pub host_id: String,
    pub host_label: String,
    pub days: Vec<String>,
    pub provider_series: Vec<UsageReportSeriesInput>,
    pub model_series: Vec<UsageReportSeriesInput>,
    pub total_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_tokens: i64,
    pub resolved_cost_usd: Option<f64>,
    pub cost_status: String,
    pub unpriced_turns: i64,
    pub previous_total_tokens: i64,
    pub previous_resolved_cost_usd: Option<f64>,
    pub previous_cost_status: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageModelRowView {
    pub key: String,
    pub label: String,
    pub value_text: String,
    pub is_unpriced: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageProviderReportCardView {
    pub provider: String,
    pub provider_label: String,
    pub value_text: String,
    pub bar_ratio: Option<f32>,
    pub is_unpriced: bool,
    pub models: Vec<UsageModelRowView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageDailyPointView {
    pub day: String,
    pub label: String,
    pub value: f64,
    pub value_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageReportView {
    pub has_records: bool,
    pub all_unpriced: bool,
    pub has_unpriced: bool,
    pub total_text: String,
    pub comparison_text: Option<String>,
    pub token_parts: Vec<(String, String)>,
    pub daily_points: Vec<UsageDailyPointView>,
    pub peak_caption: Option<String>,
    pub provider_cards: Vec<UsageProviderReportCardView>,
}

pub fn compute_remaining_percent(used_percent: Option<f64>) -> Option<u8> {
    let used = used_percent?;
    if !used.is_finite() {
        return None;
    }
    let clamped = used.clamp(0.0, 100.0);
    if clamped >= 100.0 {
        Some(0)
    } else {
        Some((100.0 - clamped).round().max(1.0) as u8)
    }
}

pub fn is_near_limit(remaining_percent: Option<u8>, warn_remaining_threshold: u8) -> bool {
    match remaining_percent {
        Some(q) => q > 0 && q <= warn_remaining_threshold,
        None => false,
    }
}

pub fn compute_pace_tick_ratio(
    window_minutes: Option<i64>,
    resets_at_ms: Option<i64>,
    now_ms: i64,
) -> Option<f32> {
    let minutes = window_minutes.filter(|m| *m > 0)?;
    let reset_ms = resets_at_ms?;
    let remaining_ms = reset_ms.saturating_sub(now_ms);
    if reset_ms <= now_ms || remaining_ms <= 0 {
        return None;
    }
    let total_ms = (minutes as f64) * 60_000.0;
    if !total_ms.is_finite() || total_ms <= 0.0 {
        return None;
    }
    Some((remaining_ms as f64 / total_ms).clamp(0.0, 1.0) as f32)
}

pub fn format_reset_countdown_from_ms(
    resets_at_ms: Option<i64>,
    now_ms: i64,
    lang: NaraDisplayLang,
) -> Option<String> {
    let reset_ms = resets_at_ms?;
    if reset_ms <= now_ms {
        return None;
    }
    let total_mins = (reset_ms - now_ms) / 60_000;
    if total_mins < 1 {
        return Some(match lang {
            NaraDisplayLang::Ko => "1분 미만 뒤 초기화".to_string(),
            NaraDisplayLang::En => "Resets in <1m".to_string(),
        });
    }
    if total_mins < 60 {
        return Some(match lang {
            NaraDisplayLang::Ko => format!("{total_mins}분 뒤 초기화"),
            NaraDisplayLang::En => format!("Resets in {total_mins}m"),
        });
    }
    let total_hours = total_mins / 60;
    let rem_mins = total_mins % 60;
    if total_hours < 24 {
        return Some(match (lang, rem_mins > 0) {
            (NaraDisplayLang::Ko, true) => format!("{total_hours}시간 {rem_mins}분 뒤 초기화"),
            (NaraDisplayLang::Ko, false) => format!("{total_hours}시간 뒤 초기화"),
            (NaraDisplayLang::En, true) => format!("Resets in {total_hours}h {rem_mins}m"),
            (NaraDisplayLang::En, false) => format!("Resets in {total_hours}h"),
        });
    }
    let days = total_hours / 24;
    let rem_hours = total_hours % 24;
    Some(match (lang, rem_hours > 0) {
        (NaraDisplayLang::Ko, true) => format!("{days}일 {rem_hours}시간 뒤 초기화"),
        (NaraDisplayLang::Ko, false) => format!("{days}일 뒤 초기화"),
        (NaraDisplayLang::En, true) => format!("Resets in {days}d {rem_hours}h"),
        (NaraDisplayLang::En, false) => format!("Resets in {days}d"),
    })
}

pub fn map_unavailable_status_label(
    unavailable_reason: Option<&str>,
    state: &str,
    lang: NaraDisplayLang,
) -> &'static str {
    let reason = unavailable_reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
    let normalized_state = state.trim().to_ascii_lowercase();
    match reason.as_deref() {
        Some("billing_inactive") => return lang.text("결제 중단", "Billing stopped"),
        Some("auth_failed") | Some("needs_login") | Some("not_connected") => {
            return lang.text("로그인 필요", "Sign in required");
        }
        Some("manual_only") => return lang.text("직접 확인", "Manual check"),
        Some("not_supported") => return lang.text("한도 미제공", "Not provided"),
        Some("limit_exhausted") => return lang.text("한도 도달", "Limit reached"),
        Some("stale") | Some("refresh_failed") => {
            return lang.text("확인 필요", "Needs refresh");
        }
        Some(_) => {}
        None => {}
    }
    match normalized_state.as_str() {
        "billing_inactive" => lang.text("결제 중단", "Billing stopped"),
        "needs_login" | "auth_failed" | "not_connected" => {
            lang.text("로그인 필요", "Sign in required")
        }
        "limited" | "exhausted" | "limit_exhausted" => lang.text("한도 도달", "Limit reached"),
        "warning" | "near_limit" => lang.text("곧 차요", "Almost full"),
        "manual_only" => lang.text("직접 확인", "Manual check"),
        "expired" | "stale" => lang.text("확인 필요", "Needs refresh"),
        _ => lang.text("아직 몰라요", "Not measured yet"),
    }
}

pub fn format_tokens_display(tokens: i64, lang: NaraDisplayLang) -> String {
    let n = tokens.max(0);
    if matches!(lang, NaraDisplayLang::En) {
        if n < 1_000 {
            return format_grouped_i64(n);
        }
        if n < 1_000_000 {
            let val = n as f64 / 1_000.0;
            return format!("{}K", trim_dot_zero(&format!("{val:.1}")));
        }
        let val = n as f64 / 1_000_000.0;
        return format!("{}M", trim_dot_zero(&format!("{val:.1}")));
    }
    if n < 10_000 {
        return format_grouped_i64(n);
    }
    if n < 1_000_000 {
        let val = n as f64 / 10_000.0;
        return format!("{}만", trim_dot_zero(&format!("{val:.1}")));
    }
    let val = (n as f64 / 10_000.0).round() as i64;
    format!("{}만", format_grouped_i64(val))
}

pub fn format_usd_display(amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return "$0.00".to_string();
    }
    if amount < 0.01 {
        return format!("${amount:.4}");
    }
    let cents = (amount * 100.0).round() as i64;
    let dollars = cents / 100;
    let rem = cents % 100;
    format!("${}.{rem:02}", format_grouped_i64(dollars))
}

fn trim_dot_zero(s: &str) -> &str {
    s.strip_suffix(".0").unwrap_or(s)
}

fn format_grouped_i64(value: i64) -> String {
    let raw = value.abs().to_string();
    let mut out = String::with_capacity(raw.len() + raw.len() / 3 + 1);
    if value < 0 {
        out.push('-');
    }
    for (idx, ch) in raw.chars().enumerate() {
        if idx > 0 && (raw.len() - idx).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

fn is_leap_year(year: i32) -> bool {
    (year.rem_euclid(4) == 0 && year.rem_euclid(100) != 0) || year.rem_euclid(400) == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => 30,
    }
}

fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let y = i64::from(year) - if month <= 2 { 1 } else { 0 };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = i64::from(month);
    let d = i64::from(day);
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn civil_from_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}

pub fn usage_range_dates(
    range: UsageOverlayRange,
    today_year: i32,
    today_month: u8,
    today_day: u8,
) -> (String, String) {
    let clamped_month = today_month.clamp(1, 12);
    let clamped_day = today_day.clamp(1, days_in_month(today_year, clamped_month));
    let to = format!("{today_year:04}-{clamped_month:02}-{clamped_day:02}");
    let from = match range {
        UsageOverlayRange::Day => to.clone(),
        UsageOverlayRange::Week => {
            let today_days = days_from_civil(today_year, clamped_month, clamped_day);
            let days_since_monday = (today_days + 3).rem_euclid(7);
            let (sy, sm, sd) = civil_from_days(today_days - days_since_monday);
            format!("{sy:04}-{sm:02}-{sd:02}")
        }
        UsageOverlayRange::Month => format!("{today_year:04}-{clamped_month:02}-01"),
    };
    (from, to)
}

pub fn group_limit_accounts(
    provider_order: &[String],
    accounts: &[UsageLimitAccountInput],
    host_filter: Option<&str>,
    provider_filter: Option<&str>,
    warn_remaining_threshold: u8,
    now_ms: i64,
    lang: NaraDisplayLang,
) -> Vec<UsageProviderLimitGroup> {
    let mut order: Vec<String> = Vec::new();
    let mut seen_providers: BTreeSet<String> = BTreeSet::new();
    for id in provider_order {
        let key = id.trim().to_ascii_lowercase();
        if !key.is_empty() && seen_providers.insert(key.clone()) {
            order.push(key);
        }
    }
    for acc in accounts {
        let key = acc.provider.trim().to_ascii_lowercase();
        if !key.is_empty() && seen_providers.insert(key.clone()) {
            order.push(key);
        }
    }

    let host_key = host_filter.map(str::trim).filter(|s| !s.is_empty());
    let prov_key = provider_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let mut groups: Vec<UsageProviderLimitGroup> = Vec::new();
    for provider in order {
        if let Some(filter) = prov_key.as_deref()
            && provider != filter
        {
            continue;
        }
        let matching: Vec<&UsageLimitAccountInput> = accounts
            .iter()
            .filter(|acc| acc.provider.trim().to_ascii_lowercase() == provider)
            .filter(|acc| host_key.is_none_or(|h| acc.host_id == h))
            .collect();
        if matching.is_empty() {
            continue;
        }
        let provider_label = matching
            .iter()
            .map(|a| a.provider_label.trim())
            .find(|l| !l.is_empty())
            .unwrap_or(provider.as_str())
            .to_string();

        let mut account_views: Vec<UsageLimitAccountView> = Vec::with_capacity(matching.len());
        for acc in matching {
            let mut window_views: Vec<UsageLimitWindowView> = Vec::with_capacity(acc.windows.len());
            let mut lowest: Option<u8> = None;
            let mut has_stale_data = false;

            for win in &acc.windows {
                let remaining_percent = compute_remaining_percent(win.used_percent);
                if let Some(pct) = remaining_percent {
                    lowest = Some(lowest.map_or(pct, |cur| cur.min(pct)));
                }
                let resets_countdown =
                    format_reset_countdown_from_ms(win.resets_at_ms, now_ms, lang);
                let pace_tick_ratio =
                    compute_pace_tick_ratio(win.window_minutes, win.resets_at_ms, now_ms);
                let is_exhausted = remaining_percent == Some(0);
                let near = is_near_limit(remaining_percent, warn_remaining_threshold);
                if win.stale {
                    has_stale_data = true;
                }
                window_views.push(UsageLimitWindowView {
                    label: win.label.clone(),
                    remaining_percent,
                    is_exhausted,
                    is_near_limit: near,
                    resets_countdown,
                    pace_tick_ratio,
                    measured_at_label: win.measured_at_label.clone(),
                    stale: win.stale,
                });
            }

            if lowest.is_none() {
                lowest = acc.remaining_percent;
            }
            let is_billing_inactive = acc
                .unavailable_reason
                .as_deref()
                .is_some_and(|r| r.eq_ignore_ascii_case("billing_inactive"))
                || acc.state.eq_ignore_ascii_case("billing_inactive");
            let is_exhausted = lowest == Some(0)
                || acc
                    .unavailable_reason
                    .as_deref()
                    .is_some_and(|r| r.eq_ignore_ascii_case("limit_exhausted"))
                || acc.state.eq_ignore_ascii_case("limited");
            let near = is_near_limit(lowest, warn_remaining_threshold);

            let status_label = if is_billing_inactive {
                Some(lang.text("결제 중단", "Billing stopped").to_string())
            } else if window_views.is_empty() {
                Some(
                    map_unavailable_status_label(
                        acc.unavailable_reason.as_deref(),
                        &acc.state,
                        lang,
                    )
                    .to_string(),
                )
            } else if is_exhausted {
                Some(lang.text("한도 도달", "Limit reached").to_string())
            } else if near {
                Some(lang.text("곧 차요", "Almost full").to_string())
            } else if acc
                .unavailable_reason
                .as_deref()
                .is_some_and(|r| matches!(r, "auth_failed" | "needs_login"))
            {
                Some(lang.text("로그인 필요", "Sign in required").to_string())
            } else if lowest.is_none() {
                Some(
                    map_unavailable_status_label(
                        acc.unavailable_reason.as_deref(),
                        &acc.state,
                        lang,
                    )
                    .to_string(),
                )
            } else {
                None
            };

            let accordion_key = format!("us_{}_{}_{}", acc.host_id, provider, acc.account_id);
            account_views.push(UsageLimitAccountView {
                accordion_key,
                account_id: acc.account_id.clone(),
                account_label: acc.account_label.clone(),
                host_id: acc.host_id.clone(),
                host_label: acc.host_label.clone(),
                status_label,
                is_billing_inactive,
                is_near_limit: near,
                is_exhausted,
                lowest_remaining_percent: lowest,
                windows: window_views,
                has_stale_data,
            });
        }

        groups.push(UsageProviderLimitGroup {
            provider,
            provider_label,
            accounts: account_views,
        });
    }
    groups
}

fn is_series_unpriced(item: &UsageReportSeriesInput) -> bool {
    if item.cost_status.eq_ignore_ascii_case("unknown") {
        return true;
    }
    if item.resolved_cost_usd.is_none() {
        return item.unpriced_turns > 0 || item.tokens > 0;
    }
    false
}

fn model_provider_key(model_key: &str) -> &str {
    model_key
        .split_once('/')
        .or_else(|| model_key.split_once(':'))
        .map(|(p, _)| p)
        .unwrap_or("")
}

fn short_day_label(day: &str, range: UsageOverlayRange, lang: NaraDisplayLang) -> String {
    let parts: Vec<&str> = day.split('-').collect();
    if parts.len() != 3 {
        return day.to_string();
    }
    let Ok(year) = parts[0].parse::<i32>() else {
        return day.to_string();
    };
    let Ok(month) = parts[1].parse::<u8>() else {
        return day.to_string();
    };
    let Ok(d) = parts[2].parse::<u8>() else {
        return day.to_string();
    };
    if matches!(range, UsageOverlayRange::Week) {
        let wd = (days_from_civil(year, month, d) + 3).rem_euclid(7) as usize;
        let labels = match lang {
            NaraDisplayLang::Ko => ["월", "화", "수", "목", "금", "토", "일"],
            NaraDisplayLang::En => ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
        };
        return labels[wd].to_string();
    }
    match lang {
        NaraDisplayLang::Ko => format!("{month}월 {d}일"),
        NaraDisplayLang::En => format!("{month}/{d}"),
    }
}

pub fn aggregate_usage_report(
    reports: &[UsageReportInput],
    tab: UsageOverlayTab,
    range: UsageOverlayRange,
    host_filter: Option<&str>,
    provider_filter: Option<&str>,
    lang: NaraDisplayLang,
) -> UsageReportView {
    let is_tokens = tab == UsageOverlayTab::Tokens;
    let host_key = host_filter.map(str::trim).filter(|s| !s.is_empty());
    let prov_key = provider_filter
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);

    let scoped: Vec<&UsageReportInput> = reports
        .iter()
        .filter(|r| host_key.is_none_or(|h| r.host_id == h))
        .collect();

    if scoped.is_empty() {
        return UsageReportView {
            has_records: false,
            all_unpriced: false,
            has_unpriced: false,
            total_text: if is_tokens {
                format_tokens_display(0, lang)
            } else {
                format_usd_display(0.0)
            },
            comparison_text: None,
            token_parts: Vec::new(),
            daily_points: Vec::new(),
            peak_caption: None,
            provider_cards: Vec::new(),
        };
    }

    let mut provider_totals: BTreeMap<String, (String, i64, f64, bool, i64)> = BTreeMap::new();
    let mut model_totals: BTreeMap<String, (String, String, i64, f64, bool, i64)> = BTreeMap::new();
    let mut daily_map: BTreeMap<String, (i64, f64, bool)> = BTreeMap::new();
    let mut total_tokens: i64 = 0;
    let mut total_input: i64 = 0;
    let mut total_output: i64 = 0;
    let mut total_cache: i64 = 0;
    let mut known_cost_sum: f64 = 0.0;
    let mut any_priced = false;
    let mut any_unpriced = false;
    let mut any_records = false;
    let mut prev_tokens: i64 = 0;
    let mut prev_cost_sum: f64 = 0.0;
    let mut prev_all_unpriced = false;
    let mut has_prev = false;

    for report in &scoped {
        if prov_key.is_none() {
            total_input = total_input.saturating_add(report.input_tokens);
            total_output = total_output.saturating_add(report.output_tokens);
            total_cache = total_cache.saturating_add(report.cache_tokens);
            prev_tokens = prev_tokens.saturating_add(report.previous_total_tokens);
            if report.previous_cost_status.eq_ignore_ascii_case("unknown") {
                prev_all_unpriced = true;
            } else if let Some(c) = report.previous_resolved_cost_usd {
                prev_cost_sum += c;
                has_prev = true;
            }
            if report.previous_total_tokens > 0 {
                has_prev = true;
            }
        }

        for ps in &report.provider_series {
            let pkey = ps.key.trim().to_ascii_lowercase();
            if pkey.is_empty() {
                continue;
            }
            if let Some(filter) = prov_key.as_deref()
                && pkey != filter
            {
                continue;
            }
            any_records = true;
            let unpriced = is_series_unpriced(ps);
            if unpriced {
                any_unpriced = true;
            }
            if ps.unpriced_turns > 0 {
                any_unpriced = true;
            }
            total_tokens = total_tokens.saturating_add(ps.tokens.max(0));
            let cost_val = if unpriced {
                0.0
            } else {
                match ps.resolved_cost_usd {
                    Some(c) if c.is_finite() => {
                        any_priced = true;
                        known_cost_sum += c;
                        c
                    }
                    _ => 0.0,
                }
            };
            let entry = provider_totals
                .entry(pkey.clone())
                .or_insert_with(|| (ps.label.clone(), 0, 0.0, false, 0));
            if entry.0.trim().is_empty() {
                entry.0 = ps.label.clone();
            }
            entry.1 = entry.1.saturating_add(ps.tokens.max(0));
            if !unpriced && ps.resolved_cost_usd.is_some() {
                entry.2 += cost_val;
            } else if unpriced {
                entry.3 = true;
            }
            entry.4 = entry.4.saturating_add(ps.unpriced_turns);

            for (idx, day) in report.days.iter().enumerate() {
                let d_tok = ps.daily_tokens.get(idx).copied().unwrap_or(0).max(0);
                let d_cost_opt = ps.daily_resolved_cost_usd.get(idx).copied().flatten();
                let d_entry = daily_map.entry(day.clone()).or_insert((0, 0.0, false));
                d_entry.0 = d_entry.0.saturating_add(d_tok);
                if let Some(c) = d_cost_opt {
                    if c.is_finite() {
                        d_entry.1 += c;
                        d_entry.2 = true;
                    }
                }
            }
        }

        for ms in &report.model_series {
            let mprov = model_provider_key(&ms.key).to_ascii_lowercase();
            let resolved_prov = if !mprov.is_empty() {
                mprov
            } else if provider_totals.len() == 1 {
                provider_totals.keys().next().cloned().unwrap_or_default()
            } else {
                "other".to_string()
            };
            if let Some(filter) = prov_key.as_deref()
                && resolved_prov != filter
            {
                continue;
            }
            let unpriced = is_series_unpriced(ms);
            let cost_val = if unpriced {
                0.0
            } else {
                ms.resolved_cost_usd
                    .filter(|c| c.is_finite())
                    .unwrap_or(0.0)
            };
            let entry = model_totals
                .entry(ms.key.clone())
                .or_insert_with(|| (resolved_prov, ms.label.clone(), 0, 0.0, false, 0));
            entry.2 = entry.2.saturating_add(ms.tokens.max(0));
            if !unpriced && ms.resolved_cost_usd.is_some() {
                entry.3 += cost_val;
            } else if unpriced {
                entry.4 = true;
            }
            entry.5 = entry.5.saturating_add(ms.unpriced_turns);
        }

        if report.provider_series.is_empty() && prov_key.is_none() && report.total_tokens > 0 {
            any_records = true;
            total_tokens = total_tokens.saturating_add(report.total_tokens.max(0));
            if report.cost_status.eq_ignore_ascii_case("unknown")
                || (report.resolved_cost_usd.is_none() && report.unpriced_turns > 0)
            {
                any_unpriced = true;
            } else if let Some(c) = report.resolved_cost_usd {
                if c.is_finite() {
                    any_priced = true;
                    known_cost_sum += c;
                }
            }
        }
    }

    let all_unpriced = !is_tokens
        && any_records
        && !any_priced
        && (any_unpriced
            || scoped
                .iter()
                .all(|r| r.cost_status.eq_ignore_ascii_case("unknown")));

    let total_text = if is_tokens {
        format_tokens_display(total_tokens, lang)
    } else if all_unpriced {
        lang.text("가격을 몰라요", "Price unknown").to_string()
    } else {
        format_usd_display(known_cost_sum)
    };

    let comparison_text = if !has_prev || all_unpriced || matches!(range, UsageOverlayRange::Month)
    {
        if matches!(range, UsageOverlayRange::Month) {
            scoped.first().and_then(|r| {
                let first = r.days.first()?;
                let last = r.days.last()?;
                Some(match lang {
                    NaraDisplayLang::Ko => format!(
                        "{}부터 {}까지",
                        short_day_label(first, UsageOverlayRange::Month, lang),
                        short_day_label(last, UsageOverlayRange::Month, lang)
                    ),
                    NaraDisplayLang::En => format!("{first} – {last}"),
                })
            })
        } else {
            None
        }
    } else if is_tokens {
        let period_word = match range {
            UsageOverlayRange::Day => lang.text("어제", "Yesterday"),
            UsageOverlayRange::Week => lang.text("지난주", "Last week"),
            UsageOverlayRange::Month => lang.text("지난달", "Last month"),
        };
        Some(format!(
            "{period_word} {}",
            format_tokens_display(prev_tokens, lang)
        ))
    } else if prev_all_unpriced {
        None
    } else {
        let period_word = match range {
            UsageOverlayRange::Day => lang.text("어제", "Yesterday"),
            UsageOverlayRange::Week => lang.text("지난주", "Last week"),
            UsageOverlayRange::Month => lang.text("지난달", "Last month"),
        };
        Some(format!(
            "{period_word} {}",
            format_usd_display(prev_cost_sum)
        ))
    };

    let token_parts = if is_tokens && any_records {
        vec![
            (
                lang.text("입력", "Input").to_string(),
                format_tokens_display(total_input, lang),
            ),
            (
                lang.text("출력", "Output").to_string(),
                format_tokens_display(total_output, lang),
            ),
            (
                lang.text("캐시", "Cache").to_string(),
                format_tokens_display(total_cache, lang),
            ),
        ]
    } else {
        Vec::new()
    };

    let mut daily_points: Vec<UsageDailyPointView> = Vec::new();
    let mut peak_caption = None;
    if !matches!(range, UsageOverlayRange::Day) && !all_unpriced && !daily_map.is_empty() {
        let mut max_val: f64 = 0.0;
        let mut peak_day = String::new();
        for (day, (tok, cost, has_cost)) in &daily_map {
            let value = if is_tokens {
                *tok as f64
            } else if *has_cost {
                *cost
            } else {
                0.0
            };
            if value > max_val {
                max_val = value;
                peak_day = day.clone();
            }
            let value_text = if is_tokens {
                format_tokens_display(*tok, lang)
            } else {
                format_usd_display(*cost)
            };
            daily_points.push(UsageDailyPointView {
                day: day.clone(),
                label: short_day_label(day, range, lang),
                value,
                value_text,
            });
        }
        if max_val > 0.0 {
            let peak_label = short_day_label(&peak_day, UsageOverlayRange::Month, lang);
            let peak_val_text = if is_tokens {
                format_tokens_display(max_val.round() as i64, lang)
            } else {
                format_usd_display(max_val)
            };
            peak_caption = Some(match lang {
                NaraDisplayLang::Ko => {
                    format!("가장 많은 날은 {peak_label}, {peak_val_text}이에요.")
                }
                NaraDisplayLang::En => format!("Peak day: {peak_label} ({peak_val_text})."),
            });
        }
    }

    let mut provider_cards: Vec<UsageProviderReportCardView> = Vec::new();
    for (prov, (label, tokens, cost, unpriced_flag, unpriced_turns)) in &provider_totals {
        let card_unpriced = !is_tokens && *unpriced_flag && *cost <= 0.0;
        let card_has_partial_unknown =
            !is_tokens && (*unpriced_turns > 0 || *unpriced_flag) && *cost <= 0.0;
        let hide_cost = card_unpriced || card_has_partial_unknown;
        let bar_ratio = if is_tokens {
            if total_tokens > 0 {
                Some((*tokens as f64 / total_tokens as f64).clamp(0.0, 1.0) as f32)
            } else {
                Some(0.0)
            }
        } else if hide_cost {
            None
        } else if known_cost_sum > 0.0 {
            Some((*cost / known_cost_sum).clamp(0.0, 1.0) as f32)
        } else {
            None
        };
        let value_text = if is_tokens {
            format_tokens_display(*tokens, lang)
        } else if hide_cost {
            lang.text("가격을 몰라요", "Price unknown").to_string()
        } else {
            format_usd_display(*cost)
        };

        let models: Vec<UsageModelRowView> = model_totals
            .iter()
            .filter(|(_, (mp, _, _, _, _, _))| mp == prov)
            .map(
                |(mkey, (_, mlabel, mtok, mcost, munpriced, munpriced_turns))| {
                    let is_m_unpriced =
                        !is_tokens && (*munpriced || (*munpriced_turns > 0 && *mcost <= 0.0));
                    let mtext = if is_tokens {
                        format_tokens_display(*mtok, lang)
                    } else if is_m_unpriced {
                        lang.text("가격 모름", "Price unknown").to_string()
                    } else {
                        format_usd_display(*mcost)
                    };
                    UsageModelRowView {
                        key: mkey.clone(),
                        label: if mlabel.trim().is_empty() {
                            mkey.clone()
                        } else {
                            mlabel.clone()
                        },
                        value_text: mtext,
                        is_unpriced: is_m_unpriced,
                    }
                },
            )
            .collect();

        provider_cards.push(UsageProviderReportCardView {
            provider: prov.clone(),
            provider_label: if label.trim().is_empty() {
                prov.clone()
            } else {
                label.clone()
            },
            value_text,
            bar_ratio,
            is_unpriced: hide_cost,
            models,
        });
    }

    UsageReportView {
        has_records: any_records,
        all_unpriced,
        has_unpriced: !is_tokens && any_unpriced,
        total_text,
        comparison_text,
        token_parts,
        daily_points,
        peak_caption,
        provider_cards,
    }
}

pub fn render_usage_stale_banner(message: String, palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .px(px(space::S4U))
        .py(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.ambs))
        .text_color(rgb(palette.amb))
        .flex()
        .items_start()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_shrink_0()
                .pt(px(space::legacy::PX1))
                .child(icon_svg(
                    IconName::Alert,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.amb)),
                )),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .child(message),
        )
}

pub fn render_usage_limit_bar(
    remaining_percent: Option<u8>,
    pace_tick_ratio: Option<f32>,
    palette: &ThemePalette,
) -> Option<Div> {
    let pct = remaining_percent?;
    let exhausted = pct == 0;
    let track_bg = if exhausted {
        Hsla::from(with_alpha(palette.failed, 0x26))
    } else {
        Hsla::from(rgb(palette.s3))
    };
    let fill_color = if exhausted {
        palette.failed
    } else {
        palette.fg
    };
    let ratio = (f32::from(pct) / 100.0).clamp(0.0, 1.0);
    let track_top = (nara_layout::USAGE_LIMIT_TICK_HEIGHT_PX
        - nara_layout::USAGE_LIMIT_BAR_HEIGHT_PX)
        * 0.5;

    let mut track = div()
        .relative()
        .w_full()
        .h(px(nara_layout::USAGE_LIMIT_BAR_HEIGHT_PX))
        .rounded(px(radius::PILL))
        .bg(track_bg)
        .overflow_hidden();

    if ratio > 0.0 {
        track = track.child(
            div()
                .h_full()
                .w(gpui::relative(ratio))
                .rounded(px(radius::PILL))
                .bg(rgb(fill_color)),
        );
    }

    let mut bar = div()
        .relative()
        .w_full()
        .h(px(nara_layout::USAGE_LIMIT_TICK_HEIGHT_PX))
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .top(px(track_top))
                .child(track),
        );

    if let Some(tick) = pace_tick_ratio.filter(|v| v.is_finite()) {
        let clamped = tick.clamp(0.0, 1.0);
        bar = bar.child(
            div()
                .absolute()
                .top_0()
                .left(gpui::relative(clamped))
                .ml(px(nara_layout::USAGE_LIMIT_TICK_HALF_OFFSET_PX))
                .w(px(nara_layout::USAGE_LIMIT_TICK_WIDTH_PX))
                .h(px(nara_layout::USAGE_LIMIT_TICK_HEIGHT_PX))
                .rounded(px(radius::XS))
                .bg(rgb(palette.fg))
                .shadow(vec![gpui::BoxShadow {
                    color: Hsla::from(rgb(palette.lift)),
                    offset: gpui::point(px(nara_layout::ZERO_PX), px(nara_layout::ZERO_PX)),
                    blur_radius: px(nara_layout::ZERO_PX),
                    spread_radius: px(border::THICK),
                }]),
        );
    }
    Some(bar)
}

pub fn render_usage_cost_bar(ratio: f32, palette: &ThemePalette) -> Div {
    let clamped = ratio.clamp(0.0, 1.0);
    let mut track = div()
        .w_full()
        .h(px(nara_layout::USAGE_LIMIT_BAR_HEIGHT_PX))
        .rounded(px(radius::PILL))
        .bg(rgb(palette.s3))
        .overflow_hidden();
    if clamped > 0.0 {
        track = track.child(
            div()
                .h_full()
                .w(gpui::relative(clamped))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.fg)),
        );
    }
    track
}

pub fn render_usage_daily_bars(points: &[UsageDailyPointView], palette: &ThemePalette) -> Div {
    let max_val = points.iter().map(|p| p.value).fold(0.0_f64, f64::max);
    let mut bars = div()
        .w_full()
        .h(px(nara_layout::USAGE_DAILY_CHART_HEIGHT_PX))
        .flex()
        .items_end()
        .gap(px(space::legacy::PX3));
    for point in points {
        let ratio = if max_val > 0.0 && point.value > 0.0 {
            (point.value / max_val).clamp(0.03, 1.0) as f32
        } else {
            0.0
        };
        let bar_h = if ratio > 0.0 {
            (nara_layout::USAGE_DAILY_CHART_HEIGHT_PX * ratio).max(border::THICK)
        } else {
            nara_layout::ZERO_PX
        };
        bars = bars.child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .h_full()
                .flex()
                .items_end()
                .justify_center()
                .child(
                    div()
                        .w_full()
                        .max_w(px(nara_layout::USAGE_DAILY_BAR_MAX_WIDTH_PX))
                        .h(px(bar_h))
                        .rounded_t(px(radius::XS))
                        .bg(rgb(palette.fg4)),
                ),
        );
    }
    let show_all_labels = points.len() <= 7;
    let mut labels = div()
        .w_full()
        .mt(px(space::S1U))
        .flex()
        .items_center()
        .justify_between();
    if show_all_labels {
        for point in points {
            labels = labels.child(
                div()
                    .flex_1()
                    .text_center()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(point.label.clone()),
            );
        }
    } else if let (Some(first), Some(last)) = (points.first(), points.last()) {
        labels = labels
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(first.label.clone()),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg3))
                    .child(last.label.clone()),
            );
    }
    div().w_full().flex().flex_col().child(bars).child(labels)
}

pub fn render_usage_lift_card(id: impl Into<ElementId>, palette: &ThemePalette) -> Stateful<Div> {
    div()
        .id(id)
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S4U))
        .pt(px(space::S3U))
        .pb(px(space::S4U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.lift))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
}

pub fn render_usage_reset_badge(text: String, palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(space::S2U))
        .h(px(space::S6U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.sunk))
        .flex()
        .items_center()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg2))
        .whitespace_nowrap()
        .child(text)
}

pub fn render_usage_overlay_shell(
    header: AnyElement,
    body: AnyElement,
    viewport_width: f32,
    viewport_height: f32,
    palette: &ThemePalette,
) -> Div {
    let w = (viewport_width - USAGE_OVERLAY_MARGIN_PX * 2.0)
        .max(320.0)
        .min(USAGE_OVERLAY_WIDTH_PX);
    let h = (viewport_height - USAGE_OVERLAY_MARGIN_PX * 2.0)
        .max(320.0)
        .min(USAGE_OVERLAY_HEIGHT_PX);
    div()
        .w(px(w))
        .h(px(h))
        .max_w_full()
        .max_h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(radius::XL))
        .bg(rgb(palette.bg))
        .text_color(rgb(palette.fg))
        .shadow(palette.lift_2())
        .pt(px(space::S3U))
        .px(px(space::S2U))
        .child(header)
        .child(body)
}

pub fn render_usage_loading_skeleton(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .px(px(space::S2U))
        .py(px(space::S3U))
        .child(render_skeleton_bar(palette))
        .child(render_skeleton_bar(palette))
        .child(render_skeleton_bar(palette))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_window(
        account_id: &str,
        label: &str,
        used: Option<f64>,
        resets_at_ms: Option<i64>,
        window_minutes: Option<i64>,
    ) -> UsageLimitWindowInput {
        UsageLimitWindowInput {
            account_id: account_id.to_string(),
            account_label: "내 계정".to_string(),
            provider: "claude".to_string(),
            provider_label: "Claude".to_string(),
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            window_id: "w".to_string(),
            label: label.to_string(),
            used_percent: used,
            resets_at_ms,
            window_minutes,
            measured_at_label: Some("14:00에 잼".to_string()),
            stale: false,
        }
    }

    #[test]
    fn pace_tick_requires_both_positive_window_minutes_and_future_reset() {
        let now_ms: i64 = 1_700_000_000_000;
        let two_hours_ms = 120 * 60_000;

        let tick = compute_pace_tick_ratio(Some(300), Some(now_ms + two_hours_ms), now_ms)
            .expect("pace tick should exist");
        assert!((tick - 0.4).abs() < 0.001);

        assert_eq!(
            compute_pace_tick_ratio(Some(300), Some(now_ms - 1_000), now_ms),
            None
        );
        assert_eq!(
            compute_pace_tick_ratio(Some(300), Some(now_ms), now_ms),
            None
        );
        assert_eq!(
            compute_pace_tick_ratio(None, Some(now_ms + two_hours_ms), now_ms),
            None
        );
        assert_eq!(
            compute_pace_tick_ratio(Some(0), Some(now_ms + two_hours_ms), now_ms),
            None
        );
        assert_eq!(
            compute_pace_tick_ratio(Some(-60), Some(now_ms + two_hours_ms), now_ms),
            None
        );
        assert_eq!(compute_pace_tick_ratio(Some(300), None, now_ms), None);

        assert_eq!(
            format_reset_countdown_from_ms(Some(now_ms - 10_000), now_ms, NaraDisplayLang::Ko),
            None
        );
        assert_eq!(
            format_reset_countdown_from_ms(None, now_ms, NaraDisplayLang::Ko),
            None
        );
    }

    #[test]
    fn group_limit_accounts_handles_zero_one_many_and_zero_window_auth_failed() {
        let now_ms: i64 = 1_700_000_000_000;
        let empty = group_limit_accounts(
            &["claude".to_string()],
            &[],
            None,
            None,
            20,
            now_ms,
            NaraDisplayLang::Ko,
        );
        assert!(empty.is_empty());

        let one_account = vec![UsageLimitAccountInput {
            account_id: "a1".to_string(),
            account_label: "내 계정".to_string(),
            provider: "claude".to_string(),
            provider_label: "Claude".to_string(),
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            state: "ok".to_string(),
            unavailable_reason: None,
            remaining_percent: Some(72),
            next_fetch_allowed_at_ms: None,
            windows: vec![sample_window(
                "a1",
                "5시간 세션",
                Some(28.0),
                Some(now_ms + 90 * 60_000),
                None,
            )],
        }];
        let grouped_one = group_limit_accounts(
            &["claude".to_string()],
            &one_account,
            None,
            None,
            20,
            now_ms,
            NaraDisplayLang::Ko,
        );
        assert_eq!(grouped_one.len(), 1);
        assert_eq!(grouped_one[0].accounts.len(), 1);
        assert_eq!(grouped_one[0].accounts[0].windows[0].pace_tick_ratio, None);

        let mixed_accounts = vec![
            one_account[0].clone(),
            UsageLimitAccountInput {
                account_id: "a2".to_string(),
                account_label: "회사 계정".to_string(),
                provider: "claude".to_string(),
                provider_label: "Claude".to_string(),
                host_id: "local".to_string(),
                host_label: "이 Mac".to_string(),
                state: "ok".to_string(),
                unavailable_reason: None,
                remaining_percent: Some(12),
                next_fetch_allowed_at_ms: None,
                windows: vec![
                    sample_window("a2", "이번 주", Some(88.0), None, Some(10_080)),
                    sample_window("a2", "5시간 세션", Some(40.0), None, Some(300)),
                ],
            },
            UsageLimitAccountInput {
                account_id: "a3".to_string(),
                account_label: "보조 계정".to_string(),
                provider: "claude".to_string(),
                provider_label: "Claude".to_string(),
                host_id: "local".to_string(),
                host_label: "이 Mac".to_string(),
                state: "needs_login".to_string(),
                unavailable_reason: Some("auth_failed".to_string()),
                remaining_percent: None,
                next_fetch_allowed_at_ms: None,
                windows: Vec::new(),
            },
        ];
        let grouped_many = group_limit_accounts(
            &["claude".to_string()],
            &mixed_accounts,
            None,
            None,
            20,
            now_ms,
            NaraDisplayLang::Ko,
        );
        assert_eq!(grouped_many[0].accounts.len(), 3);
        assert_eq!(
            grouped_many[0].accounts[1].lowest_remaining_percent,
            Some(12)
        );
        assert!(grouped_many[0].accounts[1].is_near_limit);
        assert_eq!(
            grouped_many[0].accounts[1].status_label.as_deref(),
            Some("곧 차요")
        );
        assert_eq!(grouped_many[0].accounts[2].account_label, "보조 계정");
        assert!(grouped_many[0].accounts[2].windows.is_empty());
        assert_eq!(
            grouped_many[0].accounts[2].status_label.as_deref(),
            Some("로그인 필요")
        );
    }

    #[test]
    fn token_bars_use_token_ratios_and_unpriced_cost_never_shows_zero() {
        let reports = vec![UsageReportInput {
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            days: vec!["2026-12-27".to_string(), "2026-12-28".to_string()],
            provider_series: vec![
                UsageReportSeriesInput {
                    key: "alpha".to_string(),
                    label: "Alpha".to_string(),
                    tokens: 1_000,
                    resolved_cost_usd: Some(9.0),
                    cost_status: "known".to_string(),
                    unpriced_turns: 0,
                    daily_tokens: vec![400, 600],
                    daily_resolved_cost_usd: vec![Some(3.0), Some(6.0)],
                },
                UsageReportSeriesInput {
                    key: "beta".to_string(),
                    label: "Beta".to_string(),
                    tokens: 3_000,
                    resolved_cost_usd: None,
                    cost_status: "unknown".to_string(),
                    unpriced_turns: 2,
                    daily_tokens: vec![1_000, 2_000],
                    daily_resolved_cost_usd: vec![None, None],
                },
            ],
            model_series: vec![
                UsageReportSeriesInput {
                    key: "alpha/m1".to_string(),
                    label: "m1".to_string(),
                    tokens: 1_000,
                    resolved_cost_usd: Some(9.0),
                    cost_status: "known".to_string(),
                    unpriced_turns: 0,
                    daily_tokens: vec![400, 600],
                    daily_resolved_cost_usd: vec![Some(3.0), Some(6.0)],
                },
                UsageReportSeriesInput {
                    key: "beta/m2".to_string(),
                    label: "m2".to_string(),
                    tokens: 3_000,
                    resolved_cost_usd: None,
                    cost_status: "unknown".to_string(),
                    unpriced_turns: 2,
                    daily_tokens: vec![1_000, 2_000],
                    daily_resolved_cost_usd: vec![None, None],
                },
            ],
            total_tokens: 4_000,
            input_tokens: 1_000,
            output_tokens: 500,
            cache_tokens: 2_500,
            resolved_cost_usd: Some(9.0),
            cost_status: "partial".to_string(),
            unpriced_turns: 2,
            previous_total_tokens: 2_000,
            previous_resolved_cost_usd: Some(4.0),
            previous_cost_status: "known".to_string(),
        }];

        let tok_view = aggregate_usage_report(
            &reports,
            UsageOverlayTab::Tokens,
            UsageOverlayRange::Week,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert!(!tok_view.has_unpriced);
        let alpha_tok = tok_view
            .provider_cards
            .iter()
            .find(|c| c.provider == "alpha")
            .unwrap();
        let beta_tok = tok_view
            .provider_cards
            .iter()
            .find(|c| c.provider == "beta")
            .unwrap();
        assert!((alpha_tok.bar_ratio.unwrap() - 0.25).abs() < 0.001);
        assert!((beta_tok.bar_ratio.unwrap() - 0.75).abs() < 0.001);

        let cost_view = aggregate_usage_report(
            &reports,
            UsageOverlayTab::Cost,
            UsageOverlayRange::Week,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert!(cost_view.has_unpriced);
        let beta_cost = cost_view
            .provider_cards
            .iter()
            .find(|c| c.provider == "beta")
            .unwrap();
        assert!(beta_cost.is_unpriced);
        assert_eq!(beta_cost.bar_ratio, None);
        assert_eq!(beta_cost.value_text, "가격을 몰라요");
        assert_eq!(beta_cost.models[0].value_text, "가격 모름");
        assert!(!beta_cost.models[0].value_text.contains("$0.00"));

        let all_unknown_reports = vec![UsageReportInput {
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            days: vec!["2026-12-28".to_string()],
            provider_series: vec![UsageReportSeriesInput {
                key: "beta".to_string(),
                label: "Beta".to_string(),
                tokens: 2_000,
                resolved_cost_usd: None,
                cost_status: "unknown".to_string(),
                unpriced_turns: 3,
                daily_tokens: vec![2_000],
                daily_resolved_cost_usd: vec![None],
            }],
            model_series: Vec::new(),
            total_tokens: 2_000,
            input_tokens: 1_000,
            output_tokens: 1_000,
            cache_tokens: 0,
            resolved_cost_usd: None,
            cost_status: "unknown".to_string(),
            unpriced_turns: 3,
            previous_total_tokens: 0,
            previous_resolved_cost_usd: None,
            previous_cost_status: "unknown".to_string(),
        }];
        let all_unknown = aggregate_usage_report(
            &all_unknown_reports,
            UsageOverlayTab::Cost,
            UsageOverlayRange::Week,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert!(all_unknown.all_unpriced);
        assert_eq!(all_unknown.total_text, "가격을 몰라요");
        assert_eq!(all_unknown.comparison_text, None);
        assert!(all_unknown.daily_points.is_empty());
    }

    #[test]
    fn calendar_range_dates_compute_monday_week_and_month_start() {
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Day, 2026, 12, 28),
            ("2026-12-28".to_string(), "2026-12-28".to_string())
        );
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Week, 2026, 12, 28),
            ("2026-12-28".to_string(), "2026-12-28".to_string())
        );
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Week, 2026, 12, 27),
            ("2026-12-21".to_string(), "2026-12-27".to_string())
        );
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Week, 2027, 1, 1),
            ("2026-12-28".to_string(), "2027-01-01".to_string())
        );
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Month, 2026, 12, 28),
            ("2026-12-01".to_string(), "2026-12-28".to_string())
        );
    }
}
