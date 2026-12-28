use std::collections::{BTreeMap, BTreeSet};

use gpui::{
    AnyElement, Div, ElementId, Hsla, InteractiveElement, ParentElement, Stateful, Styled, div, px,
    rgb,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, border, component_size, nara_layout, radius, space, type_scale,
    with_alpha,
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
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimitAccountInput {
    pub account_id: String,
    pub account_label: String,
    pub provider: String,
    pub provider_label: String,
    pub host_id: String,
    pub host_label: String,
    pub host_disconnected: bool,
    pub billing_inactive: bool,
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
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageLimitAccountView {
    pub accordion_key: String,
    pub account_id: String,
    pub account_label: String,
    pub host_id: String,
    pub host_label: String,
    pub host_disconnected: bool,
    pub status_label: Option<String>,
    pub is_billing_inactive: bool,
    pub is_auth_blocked: bool,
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
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_tokens: i64,
    pub cost_usd: f64,
    pub resolved_cost_usd: Option<f64>,
    pub cost_status: String,
    pub unpriced_turns: i64,
    pub daily_tokens: Vec<i64>,
    pub daily_cost_usd: Vec<f64>,
    pub daily_resolved_cost_usd: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct UsageReportInput {
    pub host_id: String,
    pub host_label: String,
    pub scoped_provider: Option<String>,
    pub days: Vec<String>,
    pub provider_series: Vec<UsageReportSeriesInput>,
    pub model_series: Vec<UsageReportSeriesInput>,
    pub model_provider_hints: BTreeMap<String, String>,
    pub total_tokens: i64,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_tokens: i64,
    pub cost_usd: f64,
    pub resolved_cost_usd: Option<f64>,
    pub cost_status: String,
    pub unpriced_turns: i64,
    pub previous_total_tokens: i64,
    pub previous_cost_usd: f64,
    pub previous_resolved_cost_usd: Option<f64>,
    pub previous_cost_status: String,
    pub previous_unpriced_turns: i64,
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

pub fn is_internal_account_identifier(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.eq_ignore_ascii_case("default")
        || trimmed.starts_with("default:")
        || trimmed.starts_with("host:")
}

pub fn mask_usage_account_label(
    raw_label: Option<&str>,
    account_id: &str,
    lang: NaraDisplayLang,
) -> String {
    let cleaned = raw_label.map(str::trim).filter(|s| !s.is_empty());
    if let Some(label) = cleaned {
        if is_internal_account_identifier(label) {
            return lang.text("내 계정", "My account").to_string();
        }
        return label.to_string();
    }
    if is_internal_account_identifier(account_id) || account_id.trim().is_empty() {
        return lang.text("내 계정", "My account").to_string();
    }
    account_id.to_string()
}

pub fn primary_usable_account_index(accounts: &[UsageLimitAccountView]) -> usize {
    if let Some(idx) = accounts.iter().position(|a| {
        !a.is_billing_inactive
            && !a.is_auth_blocked
            && a.windows.iter().any(|w| !w.expired && !w.stale)
    }) {
        return idx;
    }
    if let Some(idx) = accounts
        .iter()
        .position(|a| !a.is_billing_inactive && !a.is_auth_blocked && !a.windows.is_empty())
    {
        return idx;
    }
    if let Some(idx) = accounts.iter().position(|a| !a.is_billing_inactive) {
        return idx;
    }
    0
}

pub fn map_unavailable_status_label(
    unavailable_reason: Option<&str>,
    state: &str,
    lang: NaraDisplayLang,
) -> &'static str {
    let normalized_state = state.trim().to_ascii_lowercase();
    if normalized_state == "unmetered" {
        return lang.text(
            "한도가 없어요. 쓴 만큼만 잡혀요.",
            "No usage cap. Metered as used.",
        );
    }
    let reason = unavailable_reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase);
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

pub fn previous_calendar_week_dates(
    today_year: i32,
    today_month: u8,
    today_day: u8,
) -> (String, String) {
    let clamped_month = today_month.clamp(1, 12);
    let clamped_day = today_day.clamp(1, days_in_month(today_year, clamped_month));
    let today_days = days_from_civil(today_year, clamped_month, clamped_day);
    let days_since_monday = (today_days + 3).rem_euclid(7);
    let this_monday = today_days - days_since_monday;
    let (py, pm, pd) = civil_from_days(this_monday - 7);
    let (ey, em, ed) = civil_from_days(this_monday - 1);
    (
        format!("{py:04}-{pm:02}-{pd:02}"),
        format!("{ey:04}-{em:02}-{ed:02}"),
    )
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
                let is_past_reset = win.resets_at_ms.is_some_and(|ms| ms <= now_ms);
                let is_expired = win.expired || is_past_reset;
                if !win.stale && !is_expired
                    && let Some(pct) = remaining_percent
                {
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
                    expired: is_expired,
                });
            }

            if acc.windows.is_empty() && lowest.is_none() {
                lowest = acc.remaining_percent;
            }
            let is_billing_inactive = acc.billing_inactive;
            let is_auth_blocked = acc.unavailable_reason.as_deref().is_some_and(|r| {
                matches!(
                    r.to_ascii_lowercase().as_str(),
                    "auth_failed" | "needs_login" | "not_connected"
                )
            }) || matches!(
                acc.state.trim().to_ascii_lowercase().as_str(),
                "auth_failed" | "needs_login" | "not_connected"
            );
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
            } else if is_auth_blocked {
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
                host_disconnected: acc.host_disconnected,
                status_label,
                is_billing_inactive,
                is_auth_blocked,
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

const UNMAPPED_MODELS_KEY: &str = "__other_models__";

fn series_known_cost(item: &UsageReportSeriesInput) -> (Option<f64>, bool) {
    let status = item.cost_status.trim().to_ascii_lowercase();
    let has_unpriced = status == "unknown" || status == "partial" || item.unpriced_turns > 0;
    if status == "unknown" {
        return (None, true);
    }
    if let Some(c) = item.resolved_cost_usd.filter(|c| c.is_finite()) {
        return (Some(c), has_unpriced);
    }
    if item.cost_usd.is_finite() && item.cost_usd > 0.0 {
        return (Some(item.cost_usd), has_unpriced);
    }
    if status == "partial" {
        return (None, true);
    }
    if item.unpriced_turns > 0 && item.tokens > 0 {
        return (None, true);
    }
    if matches!(status.as_str(), "reported" | "estimated" | "known") && item.cost_usd.is_finite() {
        return (Some(item.cost_usd), has_unpriced);
    }
    if item.tokens > 0 && item.resolved_cost_usd.is_none() {
        return (None, true);
    }
    (None, has_unpriced)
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

    let mut provider_totals: BTreeMap<String, (String, i64, f64, bool, bool, i64)> =
        BTreeMap::new();
    let mut model_totals: BTreeMap<(String, String), (String, i64, f64, bool, bool, i64)> =
        BTreeMap::new();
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
    let mut prev_has_activity = false;
    let mut prev_any_priced = false;
    let mut prev_any_unpriced = false;

    for report in &scoped {
        let report_scoped_prov = report
            .scoped_provider
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_ascii_lowercase);
        let report_matches_filter = match (prov_key.as_deref(), report_scoped_prov.as_deref()) {
            (None, None) => true,
            (Some(filter), Some(scoped_p)) => filter == scoped_p,
            _ => false,
        };

        if report_matches_filter {
            total_input = total_input.saturating_add(report.input_tokens.max(0));
            total_output = total_output.saturating_add(report.output_tokens.max(0));
            total_cache = total_cache.saturating_add(report.cache_tokens.max(0));
            prev_tokens = prev_tokens.saturating_add(report.previous_total_tokens.max(0));
            let prev_status = report.previous_cost_status.trim().to_ascii_lowercase();
            let host_prev_active = report.previous_total_tokens > 0
                || report.previous_unpriced_turns > 0
                || matches!(
                    prev_status.as_str(),
                    "unknown" | "partial" | "reported" | "estimated" | "known"
                )
                || (report.previous_cost_usd.is_finite() && report.previous_cost_usd > 0.0);
            if host_prev_active {
                prev_has_activity = true;
            }
            if prev_status == "unknown" {
                prev_any_unpriced = true;
            } else if let Some(c) = report.previous_resolved_cost_usd.filter(|c| c.is_finite()) {
                prev_cost_sum += c;
                prev_any_priced = true;
            } else if prev_status == "partial" {
                prev_any_unpriced = true;
                if report.previous_cost_usd.is_finite() && report.previous_cost_usd > 0.0 {
                    prev_cost_sum += report.previous_cost_usd;
                    prev_any_priced = true;
                }
            } else if report.previous_cost_usd.is_finite() && report.previous_cost_usd > 0.0 {
                prev_cost_sum += report.previous_cost_usd;
                prev_any_priced = true;
            } else if report.previous_unpriced_turns > 0 {
                prev_any_unpriced = true;
            }
        }

        let mut distinct_report_providers: BTreeSet<String> = BTreeSet::new();
        for ps in &report.provider_series {
            let pkey = ps.key.trim().to_ascii_lowercase();
            if !pkey.is_empty() {
                distinct_report_providers.insert(pkey);
            }
        }
        let single_report_provider = if distinct_report_providers.len() == 1 {
            distinct_report_providers.iter().next().cloned()
        } else {
            None
        };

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
            let (known_cost_opt, series_unpriced) = series_known_cost(ps);
            if series_unpriced {
                any_unpriced = true;
            }
            total_tokens = total_tokens.saturating_add(ps.tokens.max(0));
            if !report_matches_filter && prov_key.is_some() {
                total_input = total_input.saturating_add(ps.input_tokens.max(0));
                total_output = total_output.saturating_add(ps.output_tokens.max(0));
                total_cache = total_cache.saturating_add(ps.cache_tokens.max(0));
            }
            let entry = provider_totals
                .entry(pkey.clone())
                .or_insert_with(|| (ps.label.clone(), 0, 0.0, false, false, 0));
            if entry.0.trim().is_empty() {
                entry.0 = ps.label.clone();
            }
            entry.1 = entry.1.saturating_add(ps.tokens.max(0));
            if let Some(c) = known_cost_opt {
                any_priced = true;
                known_cost_sum += c;
                entry.2 += c;
                entry.3 = true;
            }
            if series_unpriced {
                entry.4 = true;
            }
            entry.5 = entry.5.saturating_add(ps.unpriced_turns);

            for (idx, day) in report.days.iter().enumerate() {
                let d_tok = ps.daily_tokens.get(idx).copied().unwrap_or(0).max(0);
                let d_resolved = ps
                    .daily_resolved_cost_usd
                    .get(idx)
                    .copied()
                    .flatten()
                    .filter(|c| c.is_finite());
                let d_known = ps.daily_cost_usd.get(idx).copied().filter(|c| c.is_finite());
                let d_entry = daily_map.entry(day.clone()).or_insert((0, 0.0, false));
                d_entry.0 = d_entry.0.saturating_add(d_tok);
                if let Some(c) = d_resolved {
                    d_entry.1 += c;
                    d_entry.2 = true;
                } else if let Some(c) = d_known
                    && c > 0.0
                {
                    d_entry.1 += c;
                    d_entry.2 = true;
                }
            }
        }

        for ms in &report.model_series {
            let hinted_prov = report
                .model_provider_hints
                .get(&ms.key)
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty());
            let prefix_prov = {
                let p = model_provider_key(&ms.key).to_ascii_lowercase();
                if p.is_empty() { None } else { Some(p) }
            };
            let resolved_prov = if let Some(scoped_p) = report_scoped_prov.as_deref() {
                scoped_p.to_string()
            } else if let Some(h) = hinted_prov {
                h
            } else if let Some(p) = prefix_prov {
                p
            } else if let Some(single) = single_report_provider.as_deref() {
                single.to_string()
            } else {
                UNMAPPED_MODELS_KEY.to_string()
            };
            if let Some(filter) = prov_key.as_deref()
                && resolved_prov != filter
            {
                continue;
            }
            let (known_cost_opt, model_unpriced) = series_known_cost(ms);
            let entry = model_totals
                .entry((resolved_prov, ms.key.clone()))
                .or_insert_with(|| (ms.label.clone(), 0, 0.0, false, false, 0));
            entry.1 = entry.1.saturating_add(ms.tokens.max(0));
            if let Some(c) = known_cost_opt {
                entry.2 += c;
                entry.3 = true;
            }
            if model_unpriced {
                entry.4 = true;
            }
            entry.5 = entry.5.saturating_add(ms.unpriced_turns);
        }

        if report.provider_series.is_empty() && report_matches_filter && report.total_tokens > 0 {
            any_records = true;
            total_tokens = total_tokens.saturating_add(report.total_tokens.max(0));
            let r_status = report.cost_status.trim().to_ascii_lowercase();
            if r_status == "unknown" {
                any_unpriced = true;
            } else if let Some(c) = report.resolved_cost_usd.filter(|c| c.is_finite()) {
                any_priced = true;
                known_cost_sum += c;
                if r_status == "partial" || report.unpriced_turns > 0 {
                    any_unpriced = true;
                }
            } else if report.cost_usd.is_finite() && report.cost_usd > 0.0 {
                any_priced = true;
                known_cost_sum += report.cost_usd;
                if r_status == "partial" || report.unpriced_turns > 0 {
                    any_unpriced = true;
                }
            } else if r_status == "partial" || report.unpriced_turns > 0 {
                any_unpriced = true;
            }
        }
    }

    let prev_all_unpriced = prev_has_activity && !prev_any_priced && prev_any_unpriced;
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

    let comparison_text = if matches!(range, UsageOverlayRange::Month) {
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
    } else if !prev_has_activity || all_unpriced {
        None
    } else {
        let period_word = match range {
            UsageOverlayRange::Day => lang.text("어제", "Yesterday"),
            UsageOverlayRange::Week => lang.text("지난주", "Last week"),
            UsageOverlayRange::Month => lang.text("지난달", "Last month"),
        };
        if is_tokens {
            Some(format!(
                "{period_word} {}",
                format_tokens_display(prev_tokens, lang)
            ))
        } else if prev_all_unpriced {
            Some(format!(
                "{period_word} {}",
                lang.text("가격 모름", "price unknown")
            ))
        } else if prev_any_priced {
            Some(format!(
                "{period_word} {}",
                format_usd_display(prev_cost_sum)
            ))
        } else {
            None
        }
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
    for (prov, (label, tokens, cost, has_priced, has_unpriced_flag, _)) in &provider_totals {
        let hide_cost = !is_tokens && !*has_priced && *has_unpriced_flag;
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
            .filter(|((mp, _), _)| mp == prov)
            .map(
                |((_, mkey), (mlabel, mtok, mcost, m_has_priced, m_unpriced_flag, _))| {
                    let is_m_unpriced = !is_tokens && !*m_has_priced && *m_unpriced_flag;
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

    let unmapped_models: Vec<(&(String, String), &(String, i64, f64, bool, bool, i64))> =
        model_totals
            .iter()
            .filter(|((mp, _), _)| mp == UNMAPPED_MODELS_KEY || !provider_totals.contains_key(mp))
            .collect();
    if !unmapped_models.is_empty() && prov_key.is_none() {
        let mut m_tok_sum: i64 = 0;
        let mut m_cost_sum: f64 = 0.0;
        let mut m_any_priced = false;
        let mut m_any_unpriced = false;
        let mut rows = Vec::with_capacity(unmapped_models.len());
        for ((_, mkey), (mlabel, mtok, mcost, m_has_priced, m_unpriced_flag, _)) in
            unmapped_models
        {
            m_tok_sum = m_tok_sum.saturating_add(*mtok);
            if *m_has_priced {
                m_cost_sum += *mcost;
                m_any_priced = true;
            }
            if *m_unpriced_flag {
                m_any_unpriced = true;
            }
            let is_m_unpriced = !is_tokens && !*m_has_priced && *m_unpriced_flag;
            let mtext = if is_tokens {
                format_tokens_display(*mtok, lang)
            } else if is_m_unpriced {
                lang.text("가격 모름", "Price unknown").to_string()
            } else {
                format_usd_display(*mcost)
            };
            rows.push(UsageModelRowView {
                key: mkey.clone(),
                label: if mlabel.trim().is_empty() {
                    mkey.clone()
                } else {
                    mlabel.clone()
                },
                value_text: mtext,
                is_unpriced: is_m_unpriced,
            });
        }
        let hide_cost = !is_tokens && !m_any_priced && m_any_unpriced;
        let value_text = if is_tokens {
            format_tokens_display(m_tok_sum, lang)
        } else if hide_cost {
            lang.text("가격을 몰라요", "Price unknown").to_string()
        } else {
            format_usd_display(m_cost_sum)
        };
        provider_cards.push(UsageProviderReportCardView {
            provider: UNMAPPED_MODELS_KEY.to_string(),
            provider_label: lang.text("기타 모델", "Other models").to_string(),
            value_text,
            bar_ratio: None,
            is_unpriced: hide_cost,
            models: rows,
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
    let badge_bg = match palette.mode {
        ThemeMode::Light => palette.bg,
        ThemeMode::Dark => palette.sunk,
    };
    div()
        .flex_shrink_0()
        .px(px(space::S2U))
        .h(px(space::S6U))
        .rounded(px(radius::SM))
        .bg(rgb(badge_bg))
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
            expired: false,
        }
    }

    fn base_account(
        account_id: &str,
        account_label: &str,
        state: &str,
        unavailable_reason: Option<&str>,
        windows: Vec<UsageLimitWindowInput>,
    ) -> UsageLimitAccountInput {
        UsageLimitAccountInput {
            account_id: account_id.to_string(),
            account_label: account_label.to_string(),
            provider: "claude".to_string(),
            provider_label: "Claude".to_string(),
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            host_disconnected: false,
            billing_inactive: false,
            state: state.to_string(),
            unavailable_reason: unavailable_reason.map(ToString::to_string),
            remaining_percent: None,
            next_fetch_allowed_at_ms: None,
            windows,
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
    fn unmetered_precedes_not_supported_and_internal_ids_are_masked() {
        assert_eq!(
            map_unavailable_status_label(
                Some("not_supported"),
                "unmetered",
                NaraDisplayLang::Ko
            ),
            "한도가 없어요. 쓴 만큼만 잡혀요."
        );
        assert_eq!(
            map_unavailable_status_label(
                Some("not_supported"),
                "unavailable",
                NaraDisplayLang::Ko
            ),
            "한도 미제공"
        );
        assert_eq!(
            mask_usage_account_label(Some("default"), "default", NaraDisplayLang::Ko),
            "내 계정"
        );
        assert_eq!(
            mask_usage_account_label(Some("default:claude"), "acc-1", NaraDisplayLang::Ko),
            "내 계정"
        );
        assert_eq!(
            mask_usage_account_label(Some("host:mac-mini"), "acc-2", NaraDisplayLang::Ko),
            "내 계정"
        );
        assert_eq!(
            mask_usage_account_label(None, "host:codex", NaraDisplayLang::Ko),
            "내 계정"
        );
        assert_eq!(
            mask_usage_account_label(Some("회사 계정"), "default:claude", NaraDisplayLang::Ko),
            "회사 계정"
        );
    }

    #[test]
    fn group_limit_accounts_picks_usable_primary_and_excludes_stale_expired_from_lowest() {
        let now_ms: i64 = 1_700_000_000_000;
        let mut stale_win = sample_window("a2", "stale", Some(95.0), None, Some(300));
        stale_win.stale = true;
        let expired_win =
            sample_window("a2", "expired", Some(99.0), Some(now_ms - 5_000), Some(300));
        let fresh_win =
            sample_window("a2", "fresh", Some(40.0), Some(now_ms + 60_000), Some(300));

        let mut billing_acc = base_account("a-bill", "결제 중단 계정", "ok", None, Vec::new());
        billing_acc.billing_inactive = true;
        let fallback_only_acc = base_account(
            "a-fallback",
            "폴백 무시 계정",
            "billing_inactive",
            Some("billing_inactive"),
            vec![sample_window("a-fallback", "5시간 세션", Some(20.0), None, None)],
        );
        let accounts = vec![
            billing_acc,
            base_account(
                "a-auth",
                "로그인 끊긴 계정",
                "needs_login",
                Some("auth_failed"),
                vec![sample_window("a-auth", "5시간 세션", Some(10.0), None, None)],
            ),
            base_account(
                "a-empty",
                "창 없는 계정",
                "unknown",
                None,
                Vec::new(),
            ),
            base_account(
                "a2",
                "정상 계정",
                "ok",
                None,
                vec![stale_win, expired_win, fresh_win],
            ),
            fallback_only_acc,
        ];

        let grouped = group_limit_accounts(
            &["claude".to_string()],
            &accounts,
            None,
            None,
            20,
            now_ms,
            NaraDisplayLang::Ko,
        );
        assert_eq!(grouped.len(), 1);
        let views = &grouped[0].accounts;
        assert_eq!(primary_usable_account_index(views), 3);
        assert_eq!(views[3].lowest_remaining_percent, Some(60));
        assert!(views[0].is_billing_inactive);
        assert!(views[1].is_auth_blocked);
        assert!(!views[4].is_billing_inactive);

        let only_blocked = group_limit_accounts(
            &["claude".to_string()],
            &accounts[..2],
            None,
            None,
            20,
            now_ms,
            NaraDisplayLang::Ko,
        );
        assert_eq!(primary_usable_account_index(&only_blocked[0].accounts), 1);
    }

    #[test]
    fn primary_usable_account_prefers_fresh_active_windows_over_expired_or_stale() {
        let now_ms: i64 = 1_700_000_000_000;
        let mut stale_win = sample_window("a0", "stale", Some(50.0), None, Some(300));
        stale_win.stale = true;
        let expired_win =
            sample_window("a0", "expired", Some(80.0), Some(now_ms - 60_000), Some(300));
        let fresh_win =
            sample_window("a1", "fresh", Some(30.0), Some(now_ms + 60_000), Some(300));

        let accounts = vec![
            base_account("a0", "낡은 창 계정", "ok", None, vec![stale_win, expired_win]),
            base_account("a1", "활성 창 계정", "ok", None, vec![fresh_win]),
        ];

        let grouped = group_limit_accounts(
            &["claude".to_string()],
            &accounts,
            None,
            None,
            20,
            now_ms,
            NaraDisplayLang::Ko,
        );
        assert_eq!(primary_usable_account_index(&grouped[0].accounts), 1);
    }

    #[test]
    fn partial_cost_preserves_known_usd_daily_bars_and_model_mapping_uses_real_keys() {
        let mut hints = BTreeMap::new();
        hints.insert("claude-opus-4-6".to_string(), "claude".to_string());
        hints.insert("gpt-5".to_string(), "codex".to_string());

        let reports = vec![UsageReportInput {
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            scoped_provider: None,
            days: vec!["2026-12-27".to_string(), "2026-12-28".to_string()],
            provider_series: vec![
                UsageReportSeriesInput {
                    key: "claude".to_string(),
                    label: "Claude".to_string(),
                    tokens: 1_000,
                    input_tokens: 300,
                    output_tokens: 200,
                    cache_tokens: 500,
                    cost_usd: 9.0,
                    resolved_cost_usd: None,
                    cost_status: "partial".to_string(),
                    unpriced_turns: 1,
                    daily_tokens: vec![400, 600],
                    daily_cost_usd: vec![3.0, 6.0],
                    daily_resolved_cost_usd: vec![Some(3.0), None],
                },
                UsageReportSeriesInput {
                    key: "codex".to_string(),
                    label: "Codex".to_string(),
                    tokens: 3_000,
                    input_tokens: 1_000,
                    output_tokens: 500,
                    cache_tokens: 1_500,
                    cost_usd: 0.0,
                    resolved_cost_usd: None,
                    cost_status: "partial".to_string(),
                    unpriced_turns: 2,
                    daily_tokens: vec![1_000, 2_000],
                    daily_cost_usd: vec![0.0, 0.0],
                    daily_resolved_cost_usd: vec![None, None],
                },
            ],
            model_series: vec![
                UsageReportSeriesInput {
                    key: "claude-opus-4-6".to_string(),
                    label: "claude-opus-4-6".to_string(),
                    tokens: 1_000,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_tokens: 0,
                    cost_usd: 9.0,
                    resolved_cost_usd: None,
                    cost_status: "partial".to_string(),
                    unpriced_turns: 1,
                    daily_tokens: vec![400, 600],
                    daily_cost_usd: vec![3.0, 6.0],
                    daily_resolved_cost_usd: vec![Some(3.0), None],
                },
                UsageReportSeriesInput {
                    key: "gpt-5".to_string(),
                    label: "gpt-5".to_string(),
                    tokens: 2_000,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_tokens: 0,
                    cost_usd: 0.0,
                    resolved_cost_usd: None,
                    cost_status: "unknown".to_string(),
                    unpriced_turns: 2,
                    daily_tokens: vec![800, 1_200],
                    daily_cost_usd: vec![0.0, 0.0],
                    daily_resolved_cost_usd: vec![None, None],
                },
                UsageReportSeriesInput {
                    key: "mystery-model".to_string(),
                    label: "mystery-model".to_string(),
                    tokens: 1_000,
                    input_tokens: 0,
                    output_tokens: 0,
                    cache_tokens: 0,
                    cost_usd: 1.5,
                    resolved_cost_usd: Some(1.5),
                    cost_status: "reported".to_string(),
                    unpriced_turns: 0,
                    daily_tokens: vec![200, 800],
                    daily_cost_usd: vec![0.5, 1.0],
                    daily_resolved_cost_usd: vec![Some(0.5), Some(1.0)],
                },
            ],
            model_provider_hints: hints,
            total_tokens: 4_000,
            input_tokens: 1_300,
            output_tokens: 700,
            cache_tokens: 2_000,
            cost_usd: 9.0,
            resolved_cost_usd: None,
            cost_status: "partial".to_string(),
            unpriced_turns: 3,
            previous_total_tokens: 2_000,
            previous_cost_usd: 4.0,
            previous_resolved_cost_usd: None,
            previous_cost_status: "partial".to_string(),
            previous_unpriced_turns: 1,
        }];

        let cost_view = aggregate_usage_report(
            &reports,
            UsageOverlayTab::Cost,
            UsageOverlayRange::Week,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert!(!cost_view.all_unpriced);
        assert!(cost_view.has_unpriced);
        assert_eq!(cost_view.total_text, "$9.00");
        assert_eq!(cost_view.comparison_text.as_deref(), Some("지난주 $4.00"));
        assert_eq!(cost_view.daily_points.len(), 2);
        assert!((cost_view.daily_points[1].value - 6.0).abs() < 0.001);

        let claude_card = cost_view
            .provider_cards
            .iter()
            .find(|c| c.provider == "claude")
            .unwrap();
        assert!(!claude_card.is_unpriced);
        assert_eq!(claude_card.value_text, "$9.00");
        assert_eq!(claude_card.models[0].key, "claude-opus-4-6");
        assert_eq!(claude_card.models[0].value_text, "$9.00");

        let codex_card = cost_view
            .provider_cards
            .iter()
            .find(|c| c.provider == "codex")
            .unwrap();
        assert!(codex_card.is_unpriced);
        assert_eq!(codex_card.value_text, "가격을 몰라요");
        assert_eq!(codex_card.models[0].key, "gpt-5");
        assert_eq!(codex_card.models[0].value_text, "가격 모름");

        let other_card = cost_view
            .provider_cards
            .iter()
            .find(|c| c.provider == UNMAPPED_MODELS_KEY)
            .unwrap();
        assert_eq!(other_card.provider_label, "기타 모델");
        assert_eq!(other_card.models[0].key, "mystery-model");

        let filtered_tok = aggregate_usage_report(
            &reports,
            UsageOverlayTab::Tokens,
            UsageOverlayRange::Week,
            None,
            Some("claude"),
            NaraDisplayLang::Ko,
        );
        assert_eq!(filtered_tok.token_parts[0].1, "300");
        assert_eq!(filtered_tok.token_parts[1].1, "200");
        assert_eq!(filtered_tok.token_parts[2].1, "500");
        assert_eq!(filtered_tok.comparison_text, None);
        let filtered_claude = filtered_tok
            .provider_cards
            .iter()
            .find(|c| c.provider == "claude")
            .unwrap();
        assert_eq!(filtered_claude.models.len(), 1);
        assert_eq!(filtered_claude.models[0].key, "claude-opus-4-6");
        assert!(
            !filtered_claude
                .models
                .iter()
                .any(|m| m.key == "mystery-model")
        );
    }

    #[test]
    fn identical_model_names_across_providers_do_not_collide() {
        let make_report = |provider: &str, label: &str, tokens: i64, cost: f64| UsageReportInput {
            host_id: "local".to_string(),
            host_label: "이 Mac".to_string(),
            scoped_provider: Some(provider.to_string()),
            days: vec!["2026-12-28".to_string()],
            provider_series: vec![UsageReportSeriesInput {
                key: provider.to_string(),
                label: label.to_string(),
                tokens,
                input_tokens: tokens,
                output_tokens: 0,
                cache_tokens: 0,
                cost_usd: cost,
                resolved_cost_usd: Some(cost),
                cost_status: "reported".to_string(),
                unpriced_turns: 0,
                daily_tokens: vec![tokens],
                daily_cost_usd: vec![cost],
                daily_resolved_cost_usd: vec![Some(cost)],
            }],
            model_series: vec![UsageReportSeriesInput {
                key: "shared-model".to_string(),
                label: "shared-model".to_string(),
                tokens,
                input_tokens: tokens,
                output_tokens: 0,
                cache_tokens: 0,
                cost_usd: cost,
                resolved_cost_usd: Some(cost),
                cost_status: "reported".to_string(),
                unpriced_turns: 0,
                daily_tokens: vec![tokens],
                daily_cost_usd: vec![cost],
                daily_resolved_cost_usd: vec![Some(cost)],
            }],
            model_provider_hints: BTreeMap::new(),
            total_tokens: tokens,
            input_tokens: tokens,
            output_tokens: 0,
            cache_tokens: 0,
            cost_usd: cost,
            resolved_cost_usd: Some(cost),
            cost_status: "reported".to_string(),
            unpriced_turns: 0,
            previous_total_tokens: 0,
            previous_cost_usd: 0.0,
            previous_resolved_cost_usd: None,
            previous_cost_status: "no_data".to_string(),
            previous_unpriced_turns: 0,
        };

        let view = aggregate_usage_report(
            &[
                make_report("claude", "Claude", 1_000, 2.0),
                make_report("codex", "Codex", 3_000, 5.0),
            ],
            UsageOverlayTab::Cost,
            UsageOverlayRange::Day,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        let claude = view
            .provider_cards
            .iter()
            .find(|c| c.provider == "claude")
            .unwrap();
        let codex = view
            .provider_cards
            .iter()
            .find(|c| c.provider == "codex")
            .unwrap();
        assert_eq!(claude.models.len(), 1);
        assert_eq!(claude.models[0].value_text, "$2.00");
        assert_eq!(codex.models.len(), 1);
        assert_eq!(codex.models[0].value_text, "$5.00");
    }

    #[test]
    fn multi_host_previous_totals_distinguishes_mixed_vs_all_unknown() {
        let host_a = UsageReportInput {
            host_id: "mac".to_string(),
            host_label: "Mac".to_string(),
            scoped_provider: None,
            days: vec!["2026-12-28".to_string()],
            provider_series: vec![UsageReportSeriesInput {
                key: "claude".to_string(),
                label: "Claude".to_string(),
                tokens: 1_000,
                input_tokens: 500,
                output_tokens: 500,
                cache_tokens: 0,
                cost_usd: 2.0,
                resolved_cost_usd: Some(2.0),
                cost_status: "reported".to_string(),
                unpriced_turns: 0,
                daily_tokens: vec![1_000],
                daily_cost_usd: vec![2.0],
                daily_resolved_cost_usd: vec![Some(2.0)],
            }],
            model_series: Vec::new(),
            model_provider_hints: BTreeMap::new(),
            total_tokens: 1_000,
            input_tokens: 500,
            output_tokens: 500,
            cache_tokens: 0,
            cost_usd: 2.0,
            resolved_cost_usd: Some(2.0),
            cost_status: "reported".to_string(),
            unpriced_turns: 0,
            previous_total_tokens: 500,
            previous_cost_usd: 4.0,
            previous_resolved_cost_usd: Some(4.0),
            previous_cost_status: "reported".to_string(),
            previous_unpriced_turns: 0,
        };
        let mut host_b = host_a.clone();
        host_b.host_id = "mini".to_string();
        host_b.previous_cost_usd = 0.0;
        host_b.previous_resolved_cost_usd = None;
        host_b.previous_cost_status = "unknown".to_string();
        host_b.previous_unpriced_turns = 2;

        let mixed = aggregate_usage_report(
            &[host_a.clone(), host_b.clone()],
            UsageOverlayTab::Cost,
            UsageOverlayRange::Day,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert_eq!(mixed.comparison_text.as_deref(), Some("어제 $4.00"));

        let mut host_a_unknown = host_a;
        host_a_unknown.previous_cost_usd = 0.0;
        host_a_unknown.previous_resolved_cost_usd = None;
        host_a_unknown.previous_cost_status = "partial".to_string();
        host_a_unknown.previous_unpriced_turns = 1;

        let all_prev_unknown = aggregate_usage_report(
            &[host_a_unknown, host_b],
            UsageOverlayTab::Cost,
            UsageOverlayRange::Day,
            None,
            None,
            NaraDisplayLang::Ko,
        );
        assert_eq!(
            all_prev_unknown.comparison_text.as_deref(),
            Some("어제 가격 모름")
        );
    }

    #[test]
    fn calendar_range_dates_compute_monday_week_previous_week_and_month_start() {
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Day, 2026, 12, 28),
            ("2026-12-28".to_string(), "2026-12-28".to_string())
        );
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Week, 2026, 12, 28),
            ("2026-12-28".to_string(), "2026-12-28".to_string())
        );
        assert_eq!(
            previous_calendar_week_dates(2026, 12, 28),
            ("2026-12-21".to_string(), "2026-12-27".to_string())
        );
        assert_eq!(
            usage_range_dates(UsageOverlayRange::Week, 2026, 12, 27),
            ("2026-12-21".to_string(), "2026-12-27".to_string())
        );
        assert_eq!(
            previous_calendar_week_dates(2026, 12, 27),
            ("2026-12-14".to_string(), "2026-12-20".to_string())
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
