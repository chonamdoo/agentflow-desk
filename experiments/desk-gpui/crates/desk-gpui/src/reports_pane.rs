use crate::theme::{border, dim};
use crate::ui_components::{
    render_column_tight_clamped, render_mono_label_strong, render_sunk_chip_bar,
    render_sunk_compact_card, render_wrap_row, render_wrap_row_between_fit, render_wrap_row_tight,
};
use crate::usage_settings_save::usage_save_reason_copy;
use desk_ui_kit::lang_format;
use std::collections::BTreeMap;
use std::ops::Range;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    AfRunUsageRow, AfRunUsageSummary, AfTaskUsageRow, ProviderRegistry, TokenCountsSummary,
    UsageBreakdownDimension, UsageBreakdownRequest, UsageBreakdownResponse, UsageBucket,
    UsageBudget, UsageBudgetEntry, UsageBudgetsResponse, UsageLimitsResponse, UsageModelPrice,
    UsageProjectSummary, UsageRateLimitWindowRecord, UsageReportQuery, UsageReportResponse,
    UsageSessionSummary, UsageSettingsResponse, usage_edit::UsageSettingsEdit,
};
use gpui::{
    AnyElement, App, Bounds, ClipboardItem, Context, Div, ElementId, ElementInputHandler, Entity,
    EntityInputHandler, FocusHandle, Focusable, FontWeight, Hsla, InteractiveElement, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle,
    SharedString, Stateful, Styled, TextRun, UTF16Selection, UnderlineStyle, Window, actions, div,
    prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::schedule_pane::{
    CivilDate, add_days, days_from_civil, local_date_time_from_utc_ms, parse_utc_offset_hhmm,
};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, is_primary_shortcut_modifier,
    neutral_chip, primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::nara::{
    NaraDisplayLang, NaraHistRow, NaraNumCard, PartState, nara_hist_with_actions,
    nara_num_with_body,
};
use crate::ui_components::{
    format_provider_display_name, quota_measured_at_label_at, quota_meter_color_hex,
    quota_period_label, quota_period_name, quota_reading, quota_reset_countdown,
    quota_reset_label_at, quota_reset_passed, render_block_scroll_viewport, render_quota_meter,
    truncate_utf8_preview,
};

actions!(desk_reports, [ReportsPaste]);

const DEFAULT_RATE_WARN: i64 = 85;

const REPORTS_MAX_WIDTH_PX: f32 = dim::legacy::D1040;
const DAILY_BAR_MAX_WIDTH_PX: f32 = space::S8U;
const MS_PER_SECOND: i64 = 1_000;
const TZ_OFFSET_CACHE_TTL: Duration = Duration::from_secs(60);
const REPORTS_CACHE_TTL: Duration = Duration::from_secs(30);

fn compute_local_tz_offset_minutes() -> i32 {
    std::process::Command::new("date")
        .arg("+%z")
        .output()
        .ok()
        .filter(|out| out.status.success())
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|s| parse_utc_offset_hhmm(&s))
        .unwrap_or(0)
        .clamp(-840, 840)
}

fn refresh_tz_cache_if_expired(
    entry: &mut (Instant, i32),
    now: Instant,
    ttl: Duration,
    compute: impl FnOnce() -> i32,
) -> i32 {
    if now.duration_since(entry.0) >= ttl {
        entry.0 = now;
        entry.1 = compute().clamp(-840, 840);
    }
    entry.1
}

/// Returns the system local UTC offset in minutes (clamped to `-840..=840`).
pub fn local_tz_offset_minutes() -> i32 {
    static CACHE: OnceLock<Mutex<(Instant, i32)>> = OnceLock::new();
    let cache =
        CACHE.get_or_init(|| Mutex::new((Instant::now(), compute_local_tz_offset_minutes())));
    if let Ok(mut guard) = cache.lock() {
        return refresh_tz_cache_if_expired(
            &mut guard,
            Instant::now(),
            TZ_OFFSET_CACHE_TTL,
            compute_local_tz_offset_minutes,
        );
    }
    compute_local_tz_offset_minutes()
}

/// Preset date range windows matching Web reports range picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReportRangePreset {
    Today,
    SevenDays,
    #[default]
    ThirtyDays,
    NinetyDays,
}

impl ReportRangePreset {
    /// All selectable preset ranges in display order.
    pub const ALL: [Self; 4] = [
        Self::Today,
        Self::SevenDays,
        Self::ThirtyDays,
        Self::NinetyDays,
    ];

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Today => lang.text("오늘", "Today"),
            Self::SevenDays => lang.text("7일", "7 days"),
            Self::ThirtyDays => lang.text("30일", "30 days"),
            Self::NinetyDays => lang.text("90일", "90 days"),
        }
    }

    /// Number of inclusive calendar days covered by this preset.
    pub const fn days(self) -> i64 {
        match self {
            Self::Today => 1,
            Self::SevenDays => 7,
            Self::ThirtyDays => 30,
            Self::NinetyDays => 90,
        }
    }
}

/// Primary metric shown in the daily chart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReportChartMetric {
    #[default]
    Cost,
    Tokens,
}

impl ReportChartMetric {
    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Cost => lang.text("비용 ($)", "Cost ($)"),
            Self::Tokens => lang.text("토큰", "Tokens"),
        }
    }
}

/// Active numeric input field inside the budget/settings editor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BudgetInputField {
    #[default]
    LimitUsd,
    WarnPercent,
    RateLimitWarnPercent,
}

/// Project metadata summary passed from snapshot into [`ReportsPane`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportProjectOption {
    pub id: String,
    pub name: String,
}

/// Session metadata summary passed from snapshot into [`ReportsPane`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSessionOption {
    pub id: String,
    pub title: String,
    pub project_id: Option<String>,
    pub provider: String,
    pub model: Option<String>,
}

/// Async action callbacks triggered by [`ReportsPane`].
#[derive(Clone)]
pub struct ReportsPaneCallbacks {
    pub on_load_report: Arc<dyn Fn(u64, UsageReportQuery) + Send + Sync>,
    pub on_load_breakdown: Arc<dyn Fn(u64, UsageBreakdownRequest) + Send + Sync>,
    pub on_load_limits: Arc<dyn Fn() + Send + Sync>,
    pub on_load_budgets: Arc<dyn Fn(u64, i32) + Send + Sync>,
    pub on_load_settings: Arc<dyn Fn(u64) + Send + Sync>,
    pub on_save_settings: Arc<dyn Fn(u64, Vec<UsageSettingsEdit>) + Send + Sync>,
    pub on_load_session: Arc<dyn Fn(u64, String, UsageReportQuery) + Send + Sync>,
    pub on_load_project: Arc<dyn Fn(u64, String) + Send + Sync>,
    pub on_export_csv: Arc<dyn Fn(UsageReportQuery) + Send + Sync>,
    pub on_open_session: Arc<dyn Fn(String) + Send + Sync>,
    pub on_back_to_settings: Arc<dyn Fn() + Send + Sync>,
}

/// Returns today's local civil date using the system clock and local UTC offset.
pub fn local_today_civil() -> CivilDate {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let (date, _, _) = local_date_time_from_utc_ms(
        now_secs.saturating_mul(MS_PER_SECOND),
        local_tz_offset_minutes(),
    );
    date
}

/// Parses a `YYYY-MM-DD` date string into a [`CivilDate`].
pub fn parse_ymd_civil(raw: &str) -> Option<CivilDate> {
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.len() < 10 || bytes[4] != b'-' || bytes[7] != b'-' {
        return None;
    }
    let year: i32 = trimmed[0..4].parse().ok()?;
    let month: u8 = trimmed[5..7].parse().ok()?;
    let day: u8 = trimmed[8..10].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    Some(CivilDate::new(year, month, day))
}

/// Computes the inclusive number of calendar days between `from_ymd` and `to_ymd`.
pub fn inclusive_calendar_days(from_ymd: &str, to_ymd: &str) -> Option<usize> {
    let from = parse_ymd_civil(from_ymd)?;
    let to = parse_ymd_civil(to_ymd)?;
    let diff = days_from_civil(to) - days_from_civil(from) + 1;
    usize::try_from(diff.max(1)).ok()
}

/// Formats a [`CivilDate`] as `YYYY-MM-DD`.
pub fn format_ymd(date: CivilDate) -> String {
    format!("{:04}-{:02}-{:02}", date.year, date.month, date.day)
}

/// Computes `(from, to)` `YYYY-MM-DD` strings for a preset relative to `today`.
pub fn preset_date_range(preset: ReportRangePreset, today: CivilDate) -> (String, String) {
    let start = add_days(today, -(preset.days() - 1));
    (format_ymd(start), format_ymd(today))
}

/// Formats USD currency values cleanly (`$0.00`, `$0.042`, `$1,284.50`).
pub fn format_usd(amount: f64) -> String {
    if !amount.is_finite() || amount <= 0.0 {
        return "$0.00".to_string();
    }
    if amount < 0.01 {
        return format!("${amount:.4}");
    }
    if amount < 0.1 {
        return format!("${amount:.3}");
    }
    if amount < 1000.0 {
        return format!("${amount:.2}");
    }
    let rounded = amount.round() as i64;
    format!("${}", format_grouped_int(rounded))
}

pub fn format_nullable_cost(
    cost_usd: Option<f64>,
    known_cost_usd: f64,
    unpriced_turns: i64,
    lang: NaraDisplayLang,
) -> String {
    if unpriced_turns > 0 || cost_usd.is_none() {
        if known_cost_usd > 0.0 {
            match lang {
                NaraDisplayLang::Ko => format!("미책정 (확인 {})", format_usd(known_cost_usd)),
                NaraDisplayLang::En => format!("Unpriced (known {})", format_usd(known_cost_usd)),
            }
        } else {
            lang.text("미책정", "Unpriced").to_string()
        }
    } else {
        format_usd(cost_usd.unwrap_or(0.0))
    }
}

/// Formats large integers with comma grouping.
pub fn format_grouped_int(value: i64) -> String {
    let neg = value < 0;
    let digits = value.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    for (ix, ch) in digits.chars().rev().enumerate() {
        if ix > 0 && ix % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    if neg {
        out.push('-');
    }
    out.chars().rev().collect()
}

/// Formats token counts compactly (`12.4M`, `860k`, `42`).
pub fn format_tokens_compact(tokens: i64) -> String {
    let v = tokens.max(0) as f64;
    if v >= 1e9 {
        format!("{:.1}B", v / 1e9)
    } else if v >= 1e6 {
        if v >= 1e7 {
            format!("{:.0}M", v / 1e6)
        } else {
            format!("{:.1}M", v / 1e6)
        }
    } else if v >= 1e3 {
        format!("{:.0}k", v / 1e3)
    } else {
        tokens.max(0).to_string()
    }
}

pub fn format_tokens_compact_or_unknown(
    tokens: i64,
    unknown_token_turns: i64,
    lang: NaraDisplayLang,
) -> String {
    if tokens <= 0 && unknown_token_turns > 0 {
        return lang.text("모름", "Unknown").to_string();
    }
    format_tokens_compact(tokens)
}

fn tokens_not_reported_copy(lang: NaraDisplayLang) -> String {
    lang.text("토큰 수를 받지 못했어요", "Token counts not reported")
        .to_string()
}

/// Formats a `0.0..=1.0` ratio as a human-readable percentage (`—`, `<1%`, `64%`).
pub fn format_fraction_percent(fraction: Option<f64>) -> String {
    let Some(f) = fraction.filter(|v| v.is_finite()) else {
        return "—".to_string();
    };
    let pct = (f * 100.0).clamp(0.0, 999.0);
    if pct > 0.0 && pct < 1.0 {
        "<1%".to_string()
    } else {
        format!("{}%", pct.round() as i64)
    }
}

/// Formats a `YYYY-MM-DD` date string as `MM/DD`.
pub fn format_short_day(ymd: &str) -> String {
    let trimmed = ymd.trim();
    if trimmed.len() >= 10 && trimmed.as_bytes()[4] == b'-' && trimmed.as_bytes()[7] == b'-' {
        return format!("{}/{}", &trimmed[5..7], &trimmed[8..10]);
    }
    trimmed.to_string()
}

/// Computes effective budget spend, percentage, and status tone from server-provided budget spend.
pub fn effective_day_range<'a>(
    selected_day: Option<&'a str>,
    from_date: &'a str,
    to_date: &'a str,
) -> (&'a str, &'a str) {
    match selected_day.map(str::trim).filter(|s| !s.is_empty()) {
        Some(day) => (day, day),
        None => (from_date, to_date),
    }
}

pub fn evaluate_budget_progress(
    entry: &UsageBudgetEntry,
    _report: Option<&UsageReportResponse>,
    lang: NaraDisplayLang,
) -> (f64, f64, &'static str, StatusTone) {
    if !entry.budget.enabled {
        let spent = entry.spent_usd.unwrap_or(0.0).max(0.0);
        let limit = entry.budget.limit_usd;
        let percent = entry.percent.unwrap_or(if limit > 0.0 {
            (spent / limit) * 100.0
        } else {
            0.0
        });
        return (spent, percent, lang.text("비활성", "Off"), StatusTone::Idle);
    }
    if entry.spent_usd.is_none() && entry.percent.is_none() && entry.state.is_none() {
        return (
            0.0,
            0.0,
            lang.text("미집계", "Not tracked"),
            StatusTone::Idle,
        );
    }
    let spent = entry.spent_usd.unwrap_or(0.0).max(0.0);
    let limit = entry.budget.limit_usd;
    let percent = entry.percent.unwrap_or(if limit > 0.0 {
        (spent / limit) * 100.0
    } else {
        0.0
    });
    let state = entry.state.as_deref().unwrap_or(if percent >= 100.0 {
        "exceeded"
    } else if percent >= entry.budget.warn_at_percent as f64 {
        "warning"
    } else {
        "ok"
    });
    match state {
        "exceeded" => (
            spent,
            percent,
            lang.text("한도 초과", "Over limit"),
            StatusTone::Failed,
        ),
        "warning" => (
            spent,
            percent,
            lang.text("주의 도달", "Near limit"),
            StatusTone::Needs,
        ),
        _ => (spent, percent, lang.text("정상", "OK"), StatusTone::Done),
    }
}

/// Returns whether a rate-limit window is expired relative to `now_secs`.
pub fn is_rate_limit_expired_at(window: &UsageRateLimitWindowRecord, now_secs: i64) -> bool {
    window.status.eq_ignore_ascii_case("expired")
        || window.status.eq_ignore_ascii_case("stale")
        || quota_reset_passed(window.resets_at.as_deref(), now_secs)
}

/// Selects a palette accent hex token for chart/breakdown series index without raw hex literals.
pub fn series_color_hex(palette: &ThemePalette, ix: usize) -> u32 {
    let tokens = [
        palette.running,
        palette.done,
        palette.needs,
        palette.sealed,
        palette.merged,
        palette.human,
        palette.ember,
    ];
    tokens[ix % tokens.len()]
}

/// Checks if a breakdown/report generation matches the latest issued request.
pub fn should_apply_report_response(active_gen: u64, response_gen: u64) -> bool {
    active_gen > 0 && active_gen == response_gen
}

#[derive(Default)]
struct SettingsRequestTracker {
    seq: u64,
    load_gen: u64,
    save_gen: u64,
}

impl SettingsRequestTracker {
    fn next_load(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.load_gen = self.seq;
        self.load_gen
    }

    fn next_save(&mut self) -> u64 {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.save_gen = self.seq;
        self.save_gen
    }

    fn reset(&mut self) {
        self.seq = self.seq.wrapping_add(1);
        self.load_gen = 0;
        self.save_gen = 0;
    }

    fn on_save_succeeded(&mut self) {
        self.seq = self.seq.wrapping_add(1).max(1);
        self.load_gen = self.seq;
    }

    fn classify(&self, request_gen: u64, saved: bool) -> (bool, bool) {
        let is_save = should_apply_report_response(self.save_gen, request_gen);
        let is_load = !saved && should_apply_report_response(self.load_gen, request_gen);
        (is_save, is_load)
    }
}

/// Checks if an async session-detail response matches the active selected session, date scope, and generation.
#[allow(clippy::too_many_arguments)]
pub fn should_apply_session_response(
    selected_session_id: Option<&str>,
    response_session_id: &str,
    payload_session_id: Option<&str>,
    active_from: &str,
    active_to: &str,
    response_from: Option<&str>,
    response_to: Option<&str>,
    active_gen: u64,
    response_gen: u64,
) -> bool {
    if active_gen == 0 || active_gen != response_gen {
        return false;
    }
    let Some(selected) = selected_session_id else {
        return false;
    };
    if selected != response_session_id {
        return false;
    }
    if response_from != Some(active_from) || response_to != Some(active_to) {
        return false;
    }
    payload_session_id
        .filter(|s| !s.is_empty())
        .is_none_or(|s| s == selected)
}

fn render_segmented_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let (fg, bg, border) = if active {
        let (action_bg, action_fg) = primary_action_style(palette, true);
        (action_fg, action_bg, rgba(palette.line2))
    } else {
        (rgb(palette.fg2), rgb(palette.s2), rgba(palette.line))
    };
    div()
        .id(id)
        .px(px(space::S2_5U))
        .py(px(space::legacy::PX5))
        .rounded(px(radius::MD))
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_size(px(type_scale::legacy::T11_5))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .whitespace_nowrap()
        .cursor_pointer()
        .when(!active, |d| d.hover(|s| s.bg(rgb(palette.s3))))
        .child(label.into())
}

/// Native GPUI Usage, Spend Reports, Rate Limits, Drilldown, and Budgets pane.
pub struct ReportsPane {
    pub focus_handle: FocusHandle,
    cursor_blink: CursorBlink,
    scroll_handle: ScrollHandle,
    theme_mode: ThemeMode,
    pub display_lang: NaraDisplayLang,
    registry: ProviderRegistry,
    tz_offset_minutes: i32,
    preset: ReportRangePreset,
    from_date: String,
    to_date: String,
    projects: Vec<ReportProjectOption>,
    sessions: Vec<ReportSessionOption>,
    selected_project_id: Option<String>,
    dimension: UsageBreakdownDimension,
    metric: ReportChartMetric,
    selected_day: Option<String>,
    report: Option<UsageReportResponse>,
    report_loading: bool,
    report_error: Option<String>,
    report_gen: u64,
    breakdown: Option<UsageBreakdownResponse>,
    breakdown_gen: u64,
    limits: Option<UsageLimitsResponse>,
    limits_error: Option<String>,
    quota_accounts: Vec<ReportQuotaAccount>,
    budgets: Option<UsageBudgetsResponse>,
    budgets_error: Option<String>,
    budgets_gen: u64,
    pub(crate) settings_resp: Option<UsageSettingsResponse>,
    settings_tracker: SettingsRequestTracker,
    selected_session_id: Option<String>,
    session_gen: u64,
    session_usage: Option<UsageSessionSummary>,
    session_loading: bool,
    session_error: Option<String>,
    project_usage: Option<UsageProjectSummary>,
    project_gen: u64,
    loaded_scope: Option<(String, String, Option<String>, UsageBreakdownDimension, i32)>,
    last_loaded_at: Option<Instant>,
    adding_budget: bool,
    draft_budget_project_id: Option<String>,
    draft_budget_period: String,
    pub(crate) limit_input: ComposerBuffer,
    warn_input: ComposerBuffer,
    pub(crate) rate_warn_input: ComposerBuffer,
    active_input: BudgetInputField,
    input_bounds: [Option<Bounds<Pixels>>; 3],
    caret_xs: [Option<Pixels>; 3],
    pub(crate) saving_settings: bool,
    show_prices_panel: bool,
    exporting_csv: bool,
    budgets_focused: bool,
    scroll_to_budgets_pending: bool,
    pub(crate) notice: Option<(String, bool)>,
    callbacks: ReportsPaneCallbacks,
}

impl ReportsPane {
    /// Creates a new [`ReportsPane`] initialized to the last 30 days.
    pub fn new(cx: &mut Context<Self>, callbacks: ReportsPaneCallbacks) -> Self {
        let tz_offset_minutes = local_tz_offset_minutes();
        let today = local_today_civil();
        let (from_date, to_date) = preset_date_range(ReportRangePreset::ThirtyDays, today);
        let mut limit_input = ComposerBuffer::new();
        limit_input.replace_text_in_range(None, "25");
        let mut warn_input = ComposerBuffer::new();
        warn_input.replace_text_in_range(None, "80");
        let mut rate_warn_input = ComposerBuffer::new();
        rate_warn_input.replace_text_in_range(None, "85");

        Self {
            focus_handle: cx.focus_handle(),
            cursor_blink: CursorBlink::default(),
            scroll_handle: ScrollHandle::new(),
            theme_mode: ThemeMode::Dark,
            display_lang: NaraDisplayLang::Ko,
            registry: ProviderRegistry::default(),
            tz_offset_minutes,
            preset: ReportRangePreset::ThirtyDays,
            from_date,
            to_date,
            projects: Vec::new(),
            sessions: Vec::new(),
            selected_project_id: None,
            dimension: UsageBreakdownDimension::Provider,
            metric: ReportChartMetric::Cost,
            selected_day: None,
            report: None,
            report_loading: false,
            report_error: None,
            report_gen: 0,
            breakdown: None,
            breakdown_gen: 0,
            limits: None,
            limits_error: None,
            quota_accounts: Vec::new(),
            budgets: None,
            budgets_error: None,
            budgets_gen: 0,
            settings_resp: None,
            settings_tracker: SettingsRequestTracker::default(),
            selected_session_id: None,
            session_gen: 0,
            session_usage: None,
            session_loading: false,
            session_error: None,
            project_usage: None,
            project_gen: 0,
            loaded_scope: None,
            last_loaded_at: None,
            adding_budget: false,
            draft_budget_project_id: None,
            draft_budget_period: "daily".to_string(),
            limit_input,
            warn_input,
            rate_warn_input,
            active_input: BudgetInputField::LimitUsd,
            input_bounds: [None, None, None],
            caret_xs: [None, None, None],
            saving_settings: false,
            show_prices_panel: false,
            exporting_csv: false,
            budgets_focused: false,
            scroll_to_budgets_pending: false,
            notice: None,
            callbacks,
        }
    }

    pub fn focus_spend_section(&mut self, cx: &mut Context<Self>) {
        self.budgets_focused = false;
        self.scroll_to_budgets_pending = false;
        self.scroll_handle.set_offset(gpui::Point::default());
        cx.notify();
    }

    pub fn focus_budgets_section(&mut self, cx: &mut Context<Self>) {
        self.budgets_focused = true;
        self.scroll_to_budgets_pending = true;
        let max_y = self.scroll_handle.max_offset().height.max(Pixels::ZERO);
        if max_y > Pixels::ZERO {
            self.scroll_handle
                .set_offset(gpui::point(Pixels::ZERO, -max_y));
            self.scroll_to_budgets_pending = false;
        }
        cx.notify();
    }

    /// Synchronizes Dark/Light theme mode with the main window.
    pub fn set_theme_mode(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn seed_preview_dates_and_data(
        &mut self,
        from_date: String,
        to_date: String,
        tz_offset_minutes: i32,
        report: Option<UsageReportResponse>,
        breakdown: Option<UsageBreakdownResponse>,
        limits: Option<UsageLimitsResponse>,
        budgets: Option<UsageBudgetsResponse>,
        report_error: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.from_date = from_date;
        self.to_date = to_date;
        self.tz_offset_minutes = tz_offset_minutes;
        self.report = report;
        self.breakdown = breakdown;
        self.limits = limits;
        self.budgets = budgets;
        self.report_error = report_error;
        self.report_loading = false;
        cx.notify();
    }

    /// Updates project and session lists from the latest snapshot.
    pub fn set_snapshot_context(
        &mut self,
        projects: Vec<ReportProjectOption>,
        sessions: Vec<ReportSessionOption>,
        cx: &mut Context<Self>,
    ) {
        self.projects = projects;
        self.sessions = sessions;
        if let Some(pid) = self.selected_project_id.as_deref()
            && !self.projects.iter().any(|p| p.id == pid)
        {
            self.selected_project_id = None;
            self.project_usage = None;
        }
        if let Some(sid) = self.selected_session_id.as_deref()
            && !self.sessions.iter().any(|s| s.id == sid)
        {
            self.selected_session_id = None;
            self.session_usage = None;
        }
        if self.selected_session_id.is_none()
            && let Some(first) = self.sessions.first()
        {
            self.selected_session_id = Some(first.id.clone());
        }
        cx.notify();
    }

    fn current_scope_key(&self) -> (String, String, Option<String>, UsageBreakdownDimension, i32) {
        (
            self.from_date.clone(),
            self.to_date.clone(),
            self.selected_project_id.clone(),
            self.dimension,
            self.tz_offset_minutes,
        )
    }

    fn request_budgets(&mut self) {
        self.budgets_gen = self.budgets_gen.wrapping_add(1).max(1);
        (self.callbacks.on_load_budgets)(self.budgets_gen, self.tz_offset_minutes);
    }

    pub(crate) fn request_settings(&mut self) {
        let req_gen = self.settings_tracker.next_load();
        (self.callbacks.on_load_settings)(req_gen);
    }

    fn request_project(&mut self, pid: String) {
        self.project_gen = self.project_gen.wrapping_add(1).max(1);
        (self.callbacks.on_load_project)(self.project_gen, pid);
    }

    fn has_complete_scope_data(&self) -> bool {
        !self.report_loading
            && self.report.is_some()
            && self.report_error.is_none()
            && self.breakdown.is_some()
            && self.limits.is_some()
            && self.limits_error.is_none()
            && self.budgets.is_some()
            && self.budgets_error.is_none()
            && self.settings_resp.is_some()
            && (self.selected_project_id.is_none() || self.project_usage.is_some())
    }

    fn mark_loaded_if_ready(&mut self) {
        if self.has_complete_scope_data() {
            self.last_loaded_at = Some(Instant::now());
        }
    }

    fn select_project_filter(&mut self, project_id: Option<String>, cx: &mut Context<Self>) {
        reset_for_project_change(
            &mut self.selected_project_id,
            &mut self.project_usage,
            &mut self.project_gen,
            &mut self.last_loaded_at,
            project_id.clone(),
        );
        self.tz_offset_minutes = local_tz_offset_minutes();
        self.loaded_scope = Some(self.current_scope_key());
        if let Some(pid) = project_id {
            self.request_project(pid);
        }
        self.reload_report_and_breakdown(cx);
    }

    pub fn ensure_loaded(&mut self, cx: &mut Context<Self>) {
        let tz = local_tz_offset_minutes();
        let key = (
            self.from_date.clone(),
            self.to_date.clone(),
            self.selected_project_id.clone(),
            self.dimension,
            tz,
        );
        let skip = should_skip_reports_ensure_loaded(
            self.loaded_scope.as_ref() == Some(&key),
            self.report_loading,
            self.last_loaded_at,
            REPORTS_CACHE_TTL,
            Instant::now(),
            self.has_complete_scope_data(),
        );
        if skip {
            return;
        }
        self.reload_all(cx);
    }

    /// Loads report, breakdown, rate limits, budgets, and usage settings from `server-rs`.
    pub fn reload_all(&mut self, cx: &mut Context<Self>) {
        self.tz_offset_minutes = local_tz_offset_minutes();
        self.loaded_scope = Some(self.current_scope_key());
        self.last_loaded_at = None;
        self.limits_error = None;
        self.budgets_error = None;
        self.reload_report_and_breakdown(cx);
        (self.callbacks.on_load_limits)();
        self.request_budgets();
        self.request_settings();
        if let Some(pid) = self.selected_project_id.clone() {
            self.request_project(pid);
        }
        cx.notify();
    }

    fn reload_report_and_breakdown(&mut self, cx: &mut Context<Self>) {
        self.tz_offset_minutes = local_tz_offset_minutes();
        self.report_gen = self.report_gen.wrapping_add(1);
        self.breakdown_gen = self.breakdown_gen.wrapping_add(1);
        self.report_loading = true;
        self.report_error = None;
        self.selected_day = None;

        let query = self.current_query();
        (self.callbacks.on_load_report)(self.report_gen, query);
        (self.callbacks.on_load_breakdown)(
            self.breakdown_gen,
            UsageBreakdownRequest {
                group_by: Some(self.dimension.as_str().to_string()),
                from: Some(self.from_date.clone()),
                to: Some(self.to_date.clone()),
                project_id: self.selected_project_id.clone(),
                tz_offset_minutes: Some(self.tz_offset_minutes),
            },
        );
        if let Some(sid) = self.selected_session_id.clone() {
            self.session_gen = self.session_gen.wrapping_add(1);
            self.session_loading = true;
            self.session_error = None;
            (self.callbacks.on_load_session)(self.session_gen, sid, self.session_query());
        }
        cx.notify();
    }

    fn current_query(&self) -> UsageReportQuery {
        UsageReportQuery {
            from: Some(self.from_date.clone()),
            to: Some(self.to_date.clone()),
            project_id: self.selected_project_id.clone(),
            tz_offset_minutes: Some(self.tz_offset_minutes),
            ..Default::default()
        }
    }

    fn session_query(&self) -> UsageReportQuery {
        let (from, to) =
            effective_day_range(self.selected_day.as_deref(), &self.from_date, &self.to_date);
        UsageReportQuery {
            from: Some(from.to_string()),
            to: Some(to.to_string()),
            tz_offset_minutes: Some(self.tz_offset_minutes),
            ..Default::default()
        }
    }

    pub fn toggle_selected_day(&mut self, day: String, cx: &mut Context<Self>) {
        if self.selected_day.as_deref() == Some(day.as_str()) {
            self.selected_day = None;
        } else {
            self.selected_day = Some(day);
        }
        self.reload_breakdown_for_current_scope(cx);
    }

    pub fn clear_selected_day(&mut self, cx: &mut Context<Self>) {
        if self.selected_day.is_some() {
            self.selected_day = None;
            self.reload_breakdown_for_current_scope(cx);
        }
    }

    fn reload_breakdown_for_current_scope(&mut self, cx: &mut Context<Self>) {
        let (from, to) =
            effective_day_range(self.selected_day.as_deref(), &self.from_date, &self.to_date);
        self.breakdown_gen = self.breakdown_gen.wrapping_add(1);
        (self.callbacks.on_load_breakdown)(
            self.breakdown_gen,
            UsageBreakdownRequest {
                group_by: Some(self.dimension.as_str().to_string()),
                from: Some(from.to_string()),
                to: Some(to.to_string()),
                project_id: self.selected_project_id.clone(),
                tz_offset_minutes: Some(self.tz_offset_minutes),
            },
        );
        if let Some(sid) = self.selected_session_id.clone() {
            self.session_gen = self.session_gen.wrapping_add(1);
            self.session_loading = true;
            self.session_error = None;
            (self.callbacks.on_load_session)(self.session_gen, sid, self.session_query());
        }
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn is_report_loading(&self) -> bool {
        self.report_loading
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn usage_query(&self) -> UsageReportQuery {
        self.current_query()
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn stored_report_summary(&self) -> Option<(i64, i64)> {
        self.report
            .as_ref()
            .map(|r| (r.totals.turns, r.totals.total_tokens))
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn limits_window_count(&self) -> Option<usize> {
        self.limits.as_ref().map(|l| l.windows.len())
    }

    /// Applies a completed `GET /api/usage/report` response.
    pub fn apply_report_result(
        &mut self,
        request_gen: u64,
        result: Result<UsageReportResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_apply_report_response(self.report_gen, request_gen) {
            return;
        }
        self.report_loading = false;
        match result {
            Ok(report) => {
                self.report_error = None;
                self.report = Some(report);
                self.mark_loaded_if_ready();
            }
            Err(err) => {
                self.last_loaded_at = None;
                self.report_error = Some(err);
            }
        }
        cx.notify();
    }

    /// Applies a completed `POST /api/usage/breakdown` response.
    pub fn apply_breakdown_result(
        &mut self,
        request_gen: u64,
        result: Result<UsageBreakdownResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_apply_report_response(self.breakdown_gen, request_gen) {
            return;
        }
        match result {
            Ok(resp) => {
                self.breakdown = Some(resp);
                self.mark_loaded_if_ready();
            }
            Err(_) => {
                self.last_loaded_at = None;
                self.breakdown = None;
            }
        }
        cx.notify();
    }

    pub(crate) fn clear_connection_quota(&mut self, cx: &mut Context<Self>) {
        self.report_gen = self.report_gen.wrapping_add(1);
        self.breakdown_gen = self.breakdown_gen.wrapping_add(1);
        self.session_gen = self.session_gen.wrapping_add(1);
        self.budgets_gen = self.budgets_gen.wrapping_add(1);
        self.settings_tracker.reset();
        self.project_gen = self.project_gen.wrapping_add(1);
        self.loaded_scope = None;
        self.last_loaded_at = None;
        self.quota_accounts.clear();
        self.limits = None;
        self.limits_error = None;
        self.report = None;
        self.report_loading = false;
        self.report_error = None;
        self.breakdown = None;
        self.budgets = None;
        self.budgets_error = None;
        self.settings_resp = None;
        self.rate_warn_input.clear();
        self.saving_settings = false;
        self.selected_session_id = None;
        self.session_usage = None;
        self.session_loading = false;
        self.session_error = None;
        self.project_usage = None;
        cx.notify();
    }

    pub(crate) fn set_quota_accounts(
        &mut self,
        accounts: &[desk_protocol::ProviderAccountWithStatus],
        cx: &mut Context<Self>,
    ) {
        self.quota_accounts = accounts
            .iter()
            .map(|a| ReportQuotaAccount {
                provider: a.account.provider_kind.clone(),
                id: a.account.id.clone(),
                label: crate::provider_accounts_view::localized_account_name_in_accounts(
                    &self.registry,
                    a,
                    accounts,
                    NaraDisplayLang::Ko,
                ),
                subscribed: a.account.enabled
                    && a.account.archived_at.is_none()
                    && a.account.auth_mode
                        == desk_protocol::ProviderAccountAuthMode::SubscriptionCli,
            })
            .collect();
        cx.notify();
    }

    /// Applies a completed `GET /api/usage/limits` response.
    pub fn apply_limits_result(
        &mut self,
        result: Result<UsageLimitsResponse, String>,
        cx: &mut Context<Self>,
    ) {
        match result {
            Ok(limits) => {
                self.limits_error = None;
                self.limits = Some(limits);
                self.mark_loaded_if_ready();
            }
            Err(err) => {
                self.last_loaded_at = None;
                self.limits = None;
                self.limits_error = Some(err);
            }
        }
        cx.notify();
    }

    /// Applies a completed `GET /api/usage/budgets` response.
    pub fn apply_budgets_result(
        &mut self,
        request_gen: u64,
        result: Result<UsageBudgetsResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_apply_report_response(self.budgets_gen, request_gen) {
            return;
        }
        match result {
            Ok(budgets) => {
                self.budgets_error = None;
                self.budgets = Some(budgets);
                self.mark_loaded_if_ready();
            }
            Err(err) => {
                self.last_loaded_at = None;
                self.budgets = None;
                self.budgets_error = Some(err);
            }
        }
        cx.notify();
    }

    /// Applies a completed `GET /api/usage/settings` or `PUT /api/usage/settings` response.
    pub fn apply_settings_result(
        &mut self,
        request_gen: u64,
        result: Result<UsageSettingsResponse, String>,
        saved: bool,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        let (is_save, is_load) = self.settings_tracker.classify(request_gen, saved);
        if !is_save && !is_load {
            return;
        }
        if is_save && saved {
            self.saving_settings = false;
        }
        match result {
            Ok(mut resp) => {
                if resp.bundled_prices.is_empty()
                    && let Some(prev) = &self.settings_resp
                {
                    resp.bundled_prices = prev.bundled_prices.clone();
                }
                let rate_warn = resp.settings.rate_limit_warn_percent;
                if self
                    .unsaved_rate_warn()
                    .is_none_or(|typed| typed == rate_warn)
                {
                    self.rate_warn_input.clear();
                    self.rate_warn_input
                        .replace_text_in_range(None, &rate_warn.to_string());
                }
                self.settings_resp = Some(resp);
                if saved {
                    self.settings_tracker.on_save_succeeded();
                    self.last_loaded_at = None;
                    self.notice = Some((
                        lang.text(
                            "예산 및 사용량 설정이 저장되었습니다.",
                            "Saved budget and usage settings.",
                        )
                        .to_string(),
                        false,
                    ));
                    self.request_budgets();
                } else if is_save {
                    self.request_budgets();
                } else {
                    self.mark_loaded_if_ready();
                }
            }
            Err(err) => {
                if saved {
                    self.notice = Some((
                        lang_format!(
                            lang,
                            "설정 저장 실패: {}",
                            "Couldn't save settings: {}",
                            usage_save_reason_copy(&err, lang)
                        ),
                        true,
                    ));
                } else if self.settings_resp.is_none() {
                    self.last_loaded_at = None;
                }
            }
        }
        cx.notify();
    }

    /// Applies a completed `GET /api/usage/sessions/{id}` response if it matches the active selection.
    pub fn apply_session_usage_result(
        &mut self,
        session_id: &str,
        request_gen: u64,
        response_from: Option<&str>,
        response_to: Option<&str>,
        result: Result<UsageSessionSummary, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_apply_session_response(
            self.selected_session_id.as_deref(),
            session_id,
            None,
            &self.from_date,
            &self.to_date,
            response_from,
            response_to,
            self.session_gen,
            request_gen,
        ) {
            return;
        }
        self.session_loading = false;
        match result {
            Ok(summary) => {
                if !should_apply_session_response(
                    self.selected_session_id.as_deref(),
                    session_id,
                    Some(summary.session_id.as_str()),
                    &self.from_date,
                    &self.to_date,
                    response_from,
                    response_to,
                    self.session_gen,
                    request_gen,
                ) {
                    return;
                }
                self.session_error = None;
                self.session_usage = Some(summary);
            }
            Err(err) => {
                self.session_usage = None;
                self.session_error = Some(err);
            }
        }
        cx.notify();
    }

    /// Applies a completed `GET /api/usage/projects/{id}` response.
    pub fn apply_project_usage_result(
        &mut self,
        request_gen: u64,
        project_id: &str,
        result: Result<UsageProjectSummary, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_apply_report_response(self.project_gen, request_gen)
            || self.selected_project_id.as_deref() != Some(project_id)
        {
            return;
        }
        if let Ok(summary) = result {
            self.project_usage = Some(summary);
            self.mark_loaded_if_ready();
            cx.notify();
        } else {
            self.last_loaded_at = None;
        }
    }

    /// Applies the outcome of saving `GET /api/usage/export.csv` to disk.
    pub fn apply_csv_export_result(
        &mut self,
        result: Result<String, String>,
        cx: &mut Context<Self>,
    ) {
        let lang = self.display_lang;
        self.exporting_csv = false;
        match result {
            Ok(path) => {
                self.notice = Some((
                    lang_format!(lang, "CSV 저장 완료: {path}", "Saved CSV: {path}"),
                    false,
                ));
            }
            Err(err) => {
                self.notice = Some((
                    lang_format!(lang, "CSV 내보내기 실패: {err}", "CSV export failed: {err}"),
                    true,
                ));
            }
        }
        cx.notify();
    }

    fn active_buffer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_input {
            BudgetInputField::LimitUsd => &mut self.limit_input,
            BudgetInputField::WarnPercent => &mut self.warn_input,
            BudgetInputField::RateLimitWarnPercent => &mut self.rate_warn_input,
        }
    }

    pub(crate) fn save_new_budget(&mut self, cx: &mut Context<Self>) {
        let lang = self.display_lang;
        if self.saving_settings {
            return;
        }
        let limit: f64 = self.limit_input.text().trim().parse().unwrap_or(0.0);
        if !limit.is_finite() || limit <= 0.0 {
            self.notice = Some((
                lang.text(
                    "예산 한도는 0보다 큰 달러 금액으로 입력해 주세요.",
                    "Enter a budget limit in dollars greater than 0.",
                )
                .to_string(),
                true,
            ));
            cx.notify();
            return;
        }
        let warn: i64 = self
            .warn_input
            .text()
            .trim()
            .parse::<i64>()
            .unwrap_or(80)
            .clamp(1, 100);
        let now_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        let mut edits = vec![UsageSettingsEdit::AddBudget(UsageBudget {
            id: format!("budget-{now_ms:x}"),
            project_id: self.draft_budget_project_id.clone(),
            period: self.draft_budget_period.clone(),
            limit_usd: limit,
            warn_at_percent: warn,
            enabled: true,
        })];
        edits.extend(self.unsaved_rate_warn().map(|percent| {
            UsageSettingsEdit::SetRateLimitWarnPercent {
                shown: self.shown_rate_warn(),
                percent,
            }
        }));
        self.adding_budget = false;
        self.notice = None;
        self.send_edits(edits, cx);
    }

    pub(crate) fn delete_budget(&mut self, budget_id: &str, cx: &mut Context<Self>) {
        self.send_edits(
            vec![UsageSettingsEdit::RemoveBudget {
                id: budget_id.to_string(),
            }],
            cx,
        );
    }

    pub(crate) fn toggle_budget_enabled(&mut self, budget_id: &str, cx: &mut Context<Self>) {
        let shown = self
            .settings_resp
            .iter()
            .flat_map(|resp| &resp.settings.budgets)
            .chain(
                self.budgets
                    .iter()
                    .flat_map(|resp| resp.budgets.iter().map(|entry| &entry.budget)),
            )
            .find(|budget| budget.id == budget_id)
            .map(|budget| budget.enabled);
        let Some(shown) = shown else {
            return;
        };
        self.notice = None;
        self.send_edits(
            vec![UsageSettingsEdit::SetBudgetEnabled {
                id: budget_id.to_string(),
                enabled: !shown,
            }],
            cx,
        );
    }

    pub(crate) fn save_rate_limit_warn_percent(&mut self, cx: &mut Context<Self>) {
        let edit = UsageSettingsEdit::SetRateLimitWarnPercent {
            shown: self.shown_rate_warn(),
            percent: self.typed_rate_warn().unwrap_or(DEFAULT_RATE_WARN),
        };
        self.send_edits(vec![edit], cx);
    }

    fn send_edits(&mut self, edits: Vec<UsageSettingsEdit>, cx: &mut Context<Self>) {
        if self.saving_settings {
            return;
        }
        let req_gen = self.settings_tracker.next_save();
        self.saving_settings = true;
        (self.callbacks.on_save_settings)(req_gen, edits);
        cx.notify();
    }

    fn shown_rate_warn(&self) -> Option<i64> {
        self.settings_resp
            .as_ref()
            .map(|resp| resp.settings.rate_limit_warn_percent)
    }

    fn typed_rate_warn(&self) -> Option<i64> {
        let typed = self.rate_warn_input.text().trim().parse::<i64>().ok()?;
        Some(typed.clamp(1, 100))
    }

    fn unsaved_rate_warn(&self) -> Option<i64> {
        let shown = self.shown_rate_warn().unwrap_or(DEFAULT_RATE_WARN);
        self.typed_rate_warn().filter(|typed| *typed != shown)
    }

    fn active_buckets(&self) -> &[UsageBucket] {
        if let Some(bd) = &self.breakdown
            && bd.group_by == self.dimension.as_str()
        {
            return &bd.buckets;
        }
        let Some(rep) = &self.report else {
            return &[];
        };
        match self.dimension {
            UsageBreakdownDimension::Provider => &rep.by_provider,
            UsageBreakdownDimension::Model => &rep.by_model,
            UsageBreakdownDimension::Project => &rep.by_project,
            UsageBreakdownDimension::Day => &rep.by_day,
            UsageBreakdownDimension::AfRun | UsageBreakdownDimension::AfTask => &[],
        }
    }

    fn handle_paste(&mut self, _: &ReportsPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let clean: String = text
                .chars()
                .filter(|c| c.is_ascii_digit() || *c == '.')
                .collect();
            self.active_buffer_mut().replace_text_in_range(None, &clean);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = &event.keystroke.modifiers;
        let primary = is_primary_shortcut_modifier(mods);
        if self.active_buffer_mut().is_composing() {
            return;
        }
        if primary && key == "a" {
            self.active_buffer_mut().select_all();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if primary && key == "c" {
            if let Some(selected) = self.active_buffer_mut().selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(selected));
            }
            cx.stop_propagation();
            return;
        }
        match key {
            "backspace" => {
                if self.active_buffer_mut().backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "delete" => {
                if self.active_buffer_mut().delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                }
                cx.stop_propagation();
            }
            "left" => {
                self.active_buffer_mut().move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            "right" => {
                self.active_buffer_mut().move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.notify();
                cx.stop_propagation();
            }
            "enter" if self.adding_budget => {
                self.save_new_budget(cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }
}

impl Focusable for ReportsPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for ReportsPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_buffer_mut()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.active_buffer_mut().selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        match self.active_input {
            BudgetInputField::LimitUsd => self.limit_input.marked_text_range_utf16(),
            BudgetInputField::WarnPercent => self.warn_input.marked_text_range_utf16(),
            BudgetInputField::RateLimitWarnPercent => {
                self.rate_warn_input.marked_text_range_utf16()
            }
        }
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.active_buffer_mut().unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let clean: String = text
            .chars()
            .filter(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        self.active_buffer_mut()
            .replace_text_in_range(range_utf16, &clean);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.active_buffer_mut().replace_and_mark_text_in_range(
            range_utf16,
            new_text,
            new_selected_range,
        );
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let idx = match self.active_input {
            BudgetInputField::LimitUsd => 0,
            BudgetInputField::WarnPercent => 1,
            BudgetInputField::RateLimitWarnPercent => 2,
        };
        let base = self.input_bounds[idx].unwrap_or(element_bounds);
        let x = self.caret_xs[idx].unwrap_or_else(|| base.left() + px(space::S2U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S1_5U)),
            size(px(space::S2_5U), px(space::legacy::PX18)),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

struct NumericInputHook {
    pane: Entity<ReportsPane>,
    field: BudgetInputField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    focused: bool,
    blink_visible: bool,
}

impl IntoElement for NumericInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for NumericInputHook {
    type RequestLayoutState = ();
    type PrepaintState = Option<gpui::ShapedLine>;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static core::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, Self::RequestLayoutState) {
        let mut style = gpui::Style::default();
        style.size.width = gpui::relative(1.0).into();
        style.size.height = px(space::legacy::PX30).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let display: SharedString = if self.text.is_empty() {
            self.placeholder.into()
        } else {
            self.text.clone().into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(MONO_FONT_FAMILY);
        let runs = vec![TextRun {
            len: display.len(),
            font,
            color,
            background_color: None,
            underline: self.marked.as_ref().map(|_| UnderlineStyle {
                color: Some(rgb(self.palette.term_cursor).into()),
                thickness: px(border::legacy::W1_5),
                wavy: false,
            }),
            strikethrough: None,
        }];
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T12), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S2U) + shaped.x_for_index(cursor_utf8);
        let idx = match self.field {
            BudgetInputField::LimitUsd => 0,
            BudgetInputField::WarnPercent => 1,
            BudgetInputField::RateLimitWarnPercent => 2,
        };
        self.pane.update(cx, |p, _| {
            p.input_bounds[idx] = Some(bounds);
            p.caret_xs[idx] = Some(caret_x);
        });
        Some(shaped)
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if self.is_active {
            let focus_handle = self.pane.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(
                bounds.left() + px(space::S2U),
                bounds.top() + px(space::legacy::PX7),
            );
            let _ = line.paint(origin, px(type_scale::LH_UI), window, cx);
            if self.is_active && self.focused && self.blink_visible {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(line.len())
                };
                let cx_pos = (origin.x + line.x_for_index(cursor_utf8))
                    .clamp(bounds.left(), bounds.right() - px(space::S0_5U));
                window.paint_quad(gpui::fill(
                    Bounds::new(
                        gpui::point(cx_pos, origin.y),
                        size(px(space::legacy::PX1_5), px(space::legacy::PX15)),
                    ),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

fn resolve_kpi_tile_state(
    report_loading: bool,
    has_report_error: bool,
    has_report: bool,
    value: &str,
) -> PartState {
    if !has_report && report_loading {
        PartState::Loading
    } else if has_report_error {
        PartState::Failed
    } else if !has_report || value.trim().is_empty() || value.trim() == "—" {
        PartState::Empty
    } else {
        PartState::Idle
    }
}

fn kpi_tile_content(
    state: PartState,
    value: String,
    sub: String,
) -> (Option<String>, Option<String>) {
    if state == PartState::Idle {
        (Some(value), Some(sub))
    } else {
        (None, None)
    }
}

fn render_kpi_tile(
    label: &'static str,
    value: String,
    sub: String,
    state: PartState,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Div {
    let (shown_value, shown_comparison) = kpi_tile_content(state, value, sub);
    nara_num_with_body(
        NaraNumCard {
            label: label.to_string(),
            value: shown_value,
            unit: String::new(),
            comparison: shown_comparison.unwrap_or_default(),
            limit_ratio: None,
            measured_at: None,
            state,
            lang,
        },
        false,
        None,
        palette,
    )
    .flex_1()
    .min_w(px(dim::legacy::D150))
}

fn format_session_token_parts(totals: &TokenCountsSummary, lang: NaraDisplayLang) -> String {
    if totals.are_tokens_unknown() {
        return tokens_not_reported_copy(lang);
    }
    lang_format!(
        lang,
        "입력 {} · 출력 {} (추론 {} 포함) · 캐시 읽기 {} · 캐시 쓰기 {}",
        "Input {} · Output {} (incl. reasoning {}) · Cache read {} · Cache write {}",
        format_tokens_compact(totals.input_tokens),
        format_tokens_compact(totals.shown_output_tokens()),
        format_tokens_compact(totals.reasoning_tokens),
        format_tokens_compact(totals.cache_read_tokens),
        format_tokens_compact(totals.cache_write_tokens),
    )
}

fn render_kpi_row(
    totals: &TokenCountsSummary,
    day_count: usize,
    report_loading: bool,
    has_report_error: bool,
    has_report: bool,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Div {
    let avg_day = totals.cost_usd / (day_count.max(1) as f64);
    let cost_val = format_usd(totals.cost_usd);
    let cost_state =
        resolve_kpi_tile_state(report_loading, has_report_error, has_report, &cost_val);
    let tokens_val =
        format_tokens_compact_or_unknown(totals.total_tokens, totals.unknown_token_turns, lang);
    let tokens_state =
        resolve_kpi_tile_state(report_loading, has_report_error, has_report, &tokens_val);
    let cache_val = format_fraction_percent(totals.cache_hit_rate());
    let cache_state =
        resolve_kpi_tile_state(report_loading, has_report_error, has_report, &cache_val);
    let turns_val = format_grouped_int(totals.turns);
    let turns_state =
        resolve_kpi_tile_state(report_loading, has_report_error, has_report, &turns_val);
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .gap(px(space::S2_5U))
        .child(render_kpi_tile(
            lang.text("집계 비용 (추정 포함)", "Total cost (incl. est.)"),
            cost_val,
            match lang {
                NaraDisplayLang::Ko => format!("일 평균 {}", format_usd(avg_day)),
                NaraDisplayLang::En => format!("Avg/day {}", format_usd(avg_day)),
            },
            cost_state,
            lang,
            palette,
        ))
        .child(render_kpi_tile(
            lang.text("총 토큰", "Total tokens"),
            tokens_val,
            match lang {
                _ if totals.are_tokens_unknown() => tokens_not_reported_copy(lang),
                NaraDisplayLang::Ko => format!(
                    "입력 {} · 출력 {} · 캐시 {}",
                    format_tokens_compact(totals.input_tokens),
                    format_tokens_compact(totals.shown_output_tokens()),
                    format_tokens_compact(totals.cache_read_tokens),
                ),
                NaraDisplayLang::En => format!(
                    "In {} · Out {} · Cache {}",
                    format_tokens_compact(totals.input_tokens),
                    format_tokens_compact(totals.shown_output_tokens()),
                    format_tokens_compact(totals.cache_read_tokens),
                ),
            },
            tokens_state,
            lang,
            palette,
        ))
        .child(render_kpi_tile(
            lang.text("캐시 적중률", "Cache hit rate"),
            cache_val,
            match lang {
                _ if totals.are_tokens_unknown() => tokens_not_reported_copy(lang),
                NaraDisplayLang::Ko => format!(
                    "쓰기 {} · 추론 {}",
                    format_tokens_compact(totals.cache_write_tokens),
                    format_tokens_compact(totals.reasoning_tokens),
                ),
                NaraDisplayLang::En => format!(
                    "Write {} · Reasoning {}",
                    format_tokens_compact(totals.cache_write_tokens),
                    format_tokens_compact(totals.reasoning_tokens),
                ),
            },
            cache_state,
            lang,
            palette,
        ))
        .child(render_kpi_tile(
            lang.text("누적 턴", "Total turns"),
            turns_val,
            match lang {
                NaraDisplayLang::Ko => format!("{day_count}일 기준 집계"),
                NaraDisplayLang::En => format!("Across {day_count}d"),
            },
            turns_state,
            lang,
            palette,
        ))
}

fn render_daily_bar_chart(
    by_day: &[UsageBucket],
    metric: ReportChartMetric,
    selected_day: Option<&str>,
    pane: Option<Entity<ReportsPane>>,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Div {
    if by_day.is_empty() {
        return div()
            .w_full()
            .py(px(space::legacy::PX28))
            .flex()
            .justify_center()
            .text_size(px(type_scale::legacy::T12))
            .text_color(rgb(palette.fg3))
            .child(lang.text(
                "선택한 기간의 일별 사용량 기록이 없습니다.",
                "No daily usage in the selected period.",
            ));
    }

    let max_val = by_day
        .iter()
        .map(|b| match metric {
            ReportChartMetric::Cost => b.totals.cost_usd,
            ReportChartMetric::Tokens => b.totals.total_tokens.max(0) as f64,
        })
        .fold(0.0_f64, f64::max);

    let bar_max_h = 112.0_f32;
    let visible_days = if by_day.len() > 31 {
        &by_day[by_day.len() - 31..]
    } else {
        by_day
    };

    let mut bars_row = div()
        .w_full()
        .h(px(bar_max_h + space::legacy::PX18))
        .flex()
        .items_end()
        .gap(px(space::S1U));

    let stride = if visible_days.len() > 14 {
        (visible_days.len() / 6).max(1)
    } else if visible_days.len() > 7 {
        2
    } else {
        1
    };

    for (ix, bucket) in visible_days.iter().enumerate() {
        let val = match metric {
            ReportChartMetric::Cost => bucket.totals.cost_usd,
            ReportChartMetric::Tokens => bucket.totals.total_tokens.max(0) as f64,
        };
        let ratio = if max_val > 0.0 {
            (val / max_val) as f32
        } else {
            0.0
        };
        let h_px = if val > 0.0 {
            (ratio * bar_max_h).max(4.0)
        } else {
            2.0
        };
        let is_selected = selected_day == Some(bucket.key.as_str());
        let bar_color = if is_selected {
            palette.ember
        } else if val > 0.0 {
            palette.running
        } else {
            palette.line2
        };
        let tick = if ix == 0 || ix + 1 == visible_days.len() || ix % stride == 0 {
            format_short_day(&bucket.key)
        } else {
            String::new()
        };

        let day_key = bucket.key.clone();
        let mut bar_col = div()
            .id(("reports-day-bar", ix))
            .flex_1()
            .min_w(px(space::S1U))
            .h_full()
            .flex()
            .flex_col()
            .justify_end()
            .items_center()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .max_w(px(DAILY_BAR_MAX_WIDTH_PX))
                    .h(px(h_px))
                    .rounded_t(px(space::legacy::PX3))
                    .bg(rgb(bar_color)),
            )
            .child(
                div()
                    .h(px(space::S3_5U))
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS3))
                    .text_color(if is_selected {
                        rgb(palette.ember)
                    } else {
                        rgb(palette.fg4)
                    })
                    .whitespace_nowrap()
                    .child(tick),
            );
        if let Some(pane_ref) = pane.clone() {
            bar_col = bar_col.cursor_pointer().on_click(move |_, _, app| {
                let key = day_key.clone();
                pane_ref.update(app, |this, cx| {
                    this.toggle_selected_day(key, cx);
                });
            });
        }
        bars_row = bars_row.child(bar_col);
    }

    bars_row
}

fn format_breakdown_bucket_cost(bucket: &UsageBucket, lang: NaraDisplayLang) -> String {
    if bucket.totals.unpriced_turns > 0 {
        format_nullable_cost(
            None,
            bucket
                .totals
                .known_cost_usd
                .unwrap_or(bucket.totals.cost_usd),
            bucket.totals.unpriced_turns,
            lang,
        )
    } else {
        format_usd(bucket.totals.cost_usd)
    }
}

fn render_breakdown_rows(
    buckets: &[UsageBucket],
    total_cost: f64,
    total_tokens: i64,
    metric: ReportChartMetric,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Div {
    if buckets.is_empty() {
        return div()
            .w_full()
            .py(px(space::S5U))
            .flex()
            .justify_center()
            .text_size(px(type_scale::legacy::T12))
            .text_color(rgb(palette.fg3))
            .child(lang.text("세부 분류 항목이 없습니다.", "No breakdown items."));
    }

    let mut list = render_column_tight_clamped();
    for (ix, bucket) in buckets.iter().enumerate() {
        let share = match metric {
            ReportChartMetric::Cost => {
                if bucket.totals.unpriced_turns > 0 {
                    None
                } else if total_cost > 0.0 {
                    Some((bucket.totals.cost_usd / total_cost).clamp(0.0, 1.0))
                } else {
                    Some(0.0)
                }
            }
            ReportChartMetric::Tokens => {
                if total_tokens > 0 {
                    Some((bucket.totals.total_tokens as f64 / total_tokens as f64).clamp(0.0, 1.0))
                } else {
                    Some(0.0)
                }
            }
        };
        let share_val = share.unwrap_or(0.0);
        let fill_pct = (share_val * 100.0) as f32;
        let color = series_color_hex(palette, ix);
        let label = if bucket.label.trim().is_empty() {
            bucket.key.as_str()
        } else {
            bucket.label.as_str()
        };
        list = list.child(
            render_sunk_chip_bar(palette)
                .child(
                    div()
                        .min_w(px(dim::legacy::D110))
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX7))
                        .child(
                            div()
                                .size(px(space::S2U))
                                .rounded(px(radius::legacy::R2))
                                .bg(rgb(color)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T11_5))
                                .text_color(rgb(palette.fg))
                                .child(truncate_utf8_preview(label, 34, "…")),
                        ),
                )
                .child(
                    div()
                        .w(px(dim::legacy::D96))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .flex_1()
                                .h(px(space::legacy::PX5))
                                .rounded_full()
                                .bg(rgb(palette.s2))
                                .overflow_hidden()
                                .child(
                                    div()
                                        .h_full()
                                        .w(gpui::relative(
                                            (fill_pct / 100.0).max(if share_val > 0.0 {
                                                0.03
                                            } else {
                                                0.0
                                            }),
                                        ))
                                        .rounded_full()
                                        .bg(rgb(color)),
                                ),
                        )
                        .child(
                            div()
                                .w(px(space::legacy::PX34))
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::legacy::T10_5))
                                .text_color(rgb(palette.fg3))
                                .whitespace_nowrap()
                                .child(format_fraction_percent(share)),
                        ),
                )
                .child(
                    render_mono_label_strong(palette)
                        .child(format_breakdown_bucket_cost(bucket, lang)),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child(lang_format!(
                            lang,
                            "{} · {}턴",
                            "{} · {} turns",
                            format_tokens_compact_or_unknown(
                                bucket.totals.total_tokens,
                                bucket.totals.unknown_token_turns,
                                lang,
                            ),
                            bucket.totals.turns
                        )),
                ),
        );
    }
    list
}

fn render_af_run_usage_section(
    af_runs: &[AfRunUsageRow],
    af_tasks: &[AfTaskUsageRow],
    af_run_summary: Option<&AfRunUsageSummary>,
    dimension: UsageBreakdownDimension,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Option<Div> {
    let is_af_dim = matches!(
        dimension,
        UsageBreakdownDimension::AfRun | UsageBreakdownDimension::AfTask
    );
    if !is_af_dim && af_run_summary.is_none() && af_runs.is_empty() && af_tasks.is_empty() {
        return None;
    }
    let show_tasks = dimension == UsageBreakdownDimension::AfTask;
    let mut card = div()
        .w_full()
        .min_w_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            render_wrap_row_between_fit().child(
                div()
                    .text_size(px(type_scale::legacy::T13))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(if show_tasks {
                        lang.text("작업별 토큰 효율", "Token efficiency by task")
                    } else {
                        lang.text("실행 · 작업별 토큰 효율", "Token efficiency by run & task")
                    }),
            ),
        );

    if let Some(summary) = af_run_summary {
        let per_run = summary
            .tokens_per_completed_run
            .map(|v| format_tokens_compact(v.round() as i64))
            .unwrap_or_else(|| "—".to_string());
        let per_task = summary
            .tokens_per_completed_task
            .map(|v| format_tokens_compact(v.round() as i64))
            .unwrap_or_else(|| "—".to_string());
        let (cost_text, cost_sub) = if summary.turns == 0 {
            (
                "—".to_string(),
                lang.text("집계된 턴 없음", "No tracked turns").to_string(),
            )
        } else {
            (
                format_nullable_cost(
                    summary.cost_usd,
                    summary.known_cost_usd,
                    summary.unpriced_turns,
                    lang,
                ),
                if summary.unpriced_turns > 0 {
                    match lang {
                        NaraDisplayLang::Ko => format!("미책정 {}턴", summary.unpriced_turns),
                        NaraDisplayLang::En => {
                            format!("{} unpriced turns", summary.unpriced_turns)
                        }
                    }
                } else {
                    lang.text("전 턴 단가 반영", "All turns priced").to_string()
                },
            )
        };
        card = card.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .gap(px(space::S2_5U))
                .child({
                    let state = resolve_kpi_tile_state(false, false, true, &per_run);
                    render_kpi_tile(
                        lang.text("완료 실행당 토큰", "Tokens / completed run"),
                        per_run,
                        match lang {
                            NaraDisplayLang::Ko => format!(
                                "완료 {}/{} 실행",
                                summary.completed_runs, summary.total_runs
                            ),
                            NaraDisplayLang::En => format!(
                                "{}/{} runs completed",
                                summary.completed_runs, summary.total_runs
                            ),
                        },
                        state,
                        lang,
                        palette,
                    )
                })
                .child({
                    let state = resolve_kpi_tile_state(false, false, true, &per_task);
                    render_kpi_tile(
                        lang.text("완료 작업당 토큰", "Tokens / completed task"),
                        per_task,
                        match lang {
                            NaraDisplayLang::Ko => format!(
                                "완료 {}/{} 작업",
                                summary.completed_tasks, summary.total_tasks
                            ),
                            NaraDisplayLang::En => format!(
                                "{}/{} tasks completed",
                                summary.completed_tasks, summary.total_tasks
                            ),
                        },
                        state,
                        lang,
                        palette,
                    )
                })
                .child({
                    let val = format_tokens_compact_or_unknown(
                        summary.total_tokens,
                        summary.unknown_token_turns,
                        lang,
                    );
                    let state = resolve_kpi_tile_state(false, false, true, &val);
                    render_kpi_tile(
                        lang.text("추적 실행 토큰", "Tracked run tokens"),
                        val,
                        match lang {
                            NaraDisplayLang::Ko => format!(
                                "{}턴 · {}세션",
                                format_grouped_int(summary.turns),
                                format_grouped_int(summary.sessions)
                            ),
                            NaraDisplayLang::En => format!(
                                "{} turns · {} sessions",
                                format_grouped_int(summary.turns),
                                format_grouped_int(summary.sessions)
                            ),
                        },
                        state,
                        lang,
                        palette,
                    )
                })
                .child({
                    let state = resolve_kpi_tile_state(false, false, true, &cost_text);
                    render_kpi_tile(
                        lang.text("추적 실행 비용", "Tracked run cost"),
                        cost_text,
                        cost_sub,
                        state,
                        lang,
                        palette,
                    )
                }),
        );
    }

    let mut list = render_column_tight_clamped();
    if show_tasks {
        if af_tasks.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .py(px(space::S4U))
                    .flex()
                    .justify_center()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "집계된 작업 사용량이 없습니다.",
                        "No tracked task usage yet.",
                    )),
            );
        }
        for row in af_tasks.iter().take(12) {
            let (badge_label, badge_tone) = if row.completed {
                (lang.text("완료", "Done"), StatusTone::Done)
            } else {
                (lang.text("진행 중", "Running"), StatusTone::Idle)
            };
            let cost_text =
                format_nullable_cost(row.cost_usd, row.known_cost_usd, row.unpriced_turns, lang);
            let title = truncate_utf8_preview(
                &if row.af_run.is_empty() {
                    row.af_task.clone()
                } else {
                    format!("{} ({})", row.af_task, row.af_run)
                },
                34,
                "…",
            );
            let trailing = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(status_pill(palette, "•", badge_label, badge_tone))
                .child(render_mono_label_strong(palette).child(cost_text))
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child(format_tokens_compact_or_unknown(
                            row.total_tokens,
                            row.unknown_token_turns,
                            lang,
                        )),
                )
                .into_any_element();
            list = list.child(nara_hist_with_actions(
                NaraHistRow {
                    timestamp: match lang {
                        NaraDisplayLang::Ko => format!("{}/{}실행", row.completed_runs, row.runs),
                        NaraDisplayLang::En => {
                            format!("{}/{} runs", row.completed_runs, row.runs)
                        }
                    },
                    summary: title,
                    actor: match lang {
                        NaraDisplayLang::Ko => format!("{}턴", row.turns),
                        NaraDisplayLang::En => format!("{} turns", row.turns),
                    },
                    revertable: false,
                    non_revert_reason: Some(lang.text("감시 기록", "Audit log").to_string()),
                    state: if row.completed {
                        PartState::Done
                    } else {
                        PartState::Running
                    },
                    lang,
                },
                false,
                Some(trailing),
                palette,
            ));
        }
    } else {
        if af_runs.is_empty() {
            list = list.child(
                div()
                    .w_full()
                    .py(px(space::S4U))
                    .flex()
                    .justify_center()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "집계된 실행 사용량이 없습니다.",
                        "No tracked run usage yet.",
                    )),
            );
        }
        for row in af_runs.iter().take(12) {
            let (badge_label, badge_tone) = if row.completed {
                (lang.text("완료", "Done"), StatusTone::Done)
            } else {
                (lang.text("진행 중", "Running"), StatusTone::Idle)
            };
            let label = match row.af_task.as_deref() {
                Some(task) => format!("{} ({task})", row.af_run),
                None => row.af_run.clone(),
            };
            let cost_text =
                format_nullable_cost(row.cost_usd, row.known_cost_usd, row.unpriced_turns, lang);
            let trailing = div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S2U))
                .child(status_pill(palette, "•", badge_label, badge_tone))
                .child(render_mono_label_strong(palette).child(cost_text))
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .child(format_tokens_compact_or_unknown(
                            row.total_tokens,
                            row.unknown_token_turns,
                            lang,
                        )),
                )
                .into_any_element();
            list = list.child(nara_hist_with_actions(
                NaraHistRow {
                    timestamp: match lang {
                        NaraDisplayLang::Ko => format!("{}세션", row.sessions),
                        NaraDisplayLang::En => format!("{} sessions", row.sessions),
                    },
                    summary: truncate_utf8_preview(&label, 34, "…"),
                    actor: match lang {
                        NaraDisplayLang::Ko => format!("{}턴", row.turns),
                        NaraDisplayLang::En => format!("{} turns", row.turns),
                    },
                    revertable: false,
                    non_revert_reason: Some(lang.text("감시 기록", "Audit log").to_string()),
                    state: if row.completed {
                        PartState::Done
                    } else {
                        PartState::Running
                    },
                    lang,
                },
                false,
                Some(trailing),
                palette,
            ));
        }
    }
    card = card.child(list);
    Some(card)
}

pub struct ReportQuotaAccount {
    pub provider: String,
    pub id: String,
    pub label: String,
    pub subscribed: bool,
}

fn report_quota_reading(
    window: &UsageRateLimitWindowRecord,
    warn_percent: i64,
    now: i64,
    lang: NaraDisplayLang,
) -> (Option<u8>, &'static str, StatusTone) {
    quota_reading(
        if window.stale {
            "stale"
        } else {
            &window.status
        },
        window.used_percent,
        window.status.eq_ignore_ascii_case("expired")
            || quota_reset_passed(window.resets_at.as_deref(), now),
        warn_percent as f64,
        lang,
    )
}

fn sorted_report_quota_windows(windows: &mut Vec<&UsageRateLimitWindowRecord>, now: i64) {
    let observed =
        |w: &UsageRateLimitWindowRecord| chrono::DateTime::parse_from_rfc3339(&w.observed_at).ok();
    let stale = |w: &UsageRateLimitWindowRecord| w.stale || is_rate_limit_expired_at(w, now);
    windows.sort_unstable_by(|a, b| {
        quota_period_name(&a.window_id)
            .cmp(&quota_period_name(&b.window_id))
            .then_with(|| observed(b).cmp(&observed(a)))
            .then_with(|| stale(a).cmp(&stale(b)))
            .then_with(|| a.window_id.cmp(&b.window_id))
    });
    windows.dedup_by(|a, b| quota_period_name(&a.window_id) == quota_period_name(&b.window_id));
}

fn render_rate_limits_section(
    registry: &ProviderRegistry,
    windows: &[UsageRateLimitWindowRecord],
    accounts: &[ReportQuotaAccount],
    warn_percent: i64,
    limits_error: Option<&str>,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Div {
    let mut header_right = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::S1_5U));
    if limits_error.is_none() && windows.is_empty() {
        header_right = header_right.child(status_pill(
            palette,
            "•",
            lang.text("확인 안 됨", "Not checked"),
            StatusTone::Idle,
        ));
    }
    header_right = header_right.child(neutral_chip(
        palette,
        lang_format!(
            lang,
            "사용 {warn_percent}%부터 경고",
            "Warns from {warn_percent}% used"
        ),
    ));

    let card = div()
        .w_full()
        .min_w_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .child(
            render_wrap_row_between_fit()
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(lang.text("계정별 남은 한도", "Remaining limit by account")),
                )
                .child(header_right),
        );

    if let Some(err) = limits_error {
        return card.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(palette.danger_bg())
                .border_1()
                .border_color(palette.danger_border())
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.failed))
                .child(lang_format!(
                    lang,
                    "한도 정보를 불러오지 못했습니다: {err}",
                    "Couldn't load limits: {err}"
                )),
        );
    }

    if windows.is_empty() && !accounts.iter().any(|a| a.subscribed) {
        return card.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg3))
                .child(lang.text("아직 확인된 한도 정보가 없습니다. 프로바이더가 한도를 알려주면 여기에 표시됩니다.", "No limits confirmed yet. They appear here once a provider reports them.")),
        );
    }

    card.child(render_quota_grid_for_lang(
        registry,
        windows,
        accounts,
        warn_percent,
        lang,
        palette,
    ))
}

pub(crate) fn render_quota_grid(
    registry: &ProviderRegistry,
    windows: &[UsageRateLimitWindowRecord],
    accounts: &[ReportQuotaAccount],
    warn_percent: i64,
    palette: &'static ThemePalette,
) -> Div {
    render_quota_grid_for_lang(
        registry,
        windows,
        accounts,
        warn_percent,
        NaraDisplayLang::Ko,
        palette,
    )
}

pub(crate) fn render_quota_grid_for_lang(
    registry: &ProviderRegistry,
    windows: &[UsageRateLimitWindowRecord],
    accounts: &[ReportQuotaAccount],
    warn_percent: i64,
    lang: NaraDisplayLang,
    palette: &'static ThemePalette,
) -> Div {
    let now = chrono::Utc::now().timestamp();
    let mut groups = BTreeMap::<(&str, &str), Vec<&UsageRateLimitWindowRecord>>::new();
    for w in windows {
        groups
            .entry((&w.provider, &w.account_id))
            .or_default()
            .push(w);
    }
    for a in accounts.iter().filter(|a| a.subscribed) {
        groups.entry((&a.provider, &a.id)).or_default();
    }
    let mut grid = div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_wrap()
        .gap(px(space::S2_5U));
    for ((prov, id), mut items) in groups {
        sorted_report_quota_windows(&mut items, now);
        let account = accounts.iter().find(|a| a.id == id && a.provider == prov);
        let display = format_provider_display_name(registry, prov);
        let label = account
            .and_then(|a| crate::provider_accounts_view::safe_display_account_name(&a.label))
            .map(|s| crate::provider_accounts_view::localize_account_name_text(s, lang));
        let title = match label {
            Some(s) if s.starts_with(&display) => s,
            Some(s) => format!("{display} · {s}"),
            None => match crate::provider_accounts_view::safe_display_account_name(id) {
                Some(safe_id) => format!("{display} · {safe_id}"),
                None => display,
            },
        };
        let mut body = div().w_full().flex().flex_col().gap(px(space::S2U));
        if account.is_some_and(|a| a.subscribed)
            && items
                .first()
                .is_none_or(|w| quota_period_name(&w.window_id).0 != 0)
        {
            body = body.child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text("주간 한도 미확인", "Weekly limit unknown")),
            );
        }
        for w in items {
            let period = quota_period_label(&w.window_id, lang);
            let (remaining, label, tone) = report_quota_reading(w, warn_percent, now, lang);
            let is_sub_one = w
                .used_percent
                .is_some_and(|u| u.is_finite() && u > 99.0 && u < 100.0);
            let pill_text = match remaining {
                Some(_) if is_sub_one => {
                    if tone == StatusTone::Failed {
                        lang_format!(
                            lang,
                            "1% 미만 남음 (99% 초과 사용) · {label}",
                            "< 1% left (> 99% used) · {label}"
                        )
                    } else {
                        lang.text("1% 미만 남음 (99% 초과 사용)", "< 1% left (> 99% used)")
                            .to_string()
                    }
                }
                Some(p) => {
                    let used = 100u8.saturating_sub(p);
                    if tone == StatusTone::Failed && p > 0 {
                        lang_format!(
                            lang,
                            "{p}% 남음 ({used}% 사용) · {label}",
                            "{p}% left ({used}% used) · {label}"
                        )
                    } else if p == 0 {
                        lang.text(
                            "0% 남음 (100% 사용 · 소진됨)",
                            "0% left (100% used · exhausted)",
                        )
                        .to_string()
                    } else {
                        lang_format!(lang, "{p}% 남음 ({used}% 사용)", "{p}% left ({used}% used)")
                    }
                }
                None if tone == StatusTone::Needs => lang
                    .text("주의 · 남은 양 미확인", "Low · amount left unknown")
                    .to_string(),
                None if w.stale || w.status.trim().eq_ignore_ascii_case("stale") => {
                    if let Some(prev_rem) =
                        desk_ui_kit::nara::compute_remaining_percent(w.used_percent)
                    {
                        let prev_used = 100u8.saturating_sub(prev_rem);
                        lang_format!(
                            lang,
                            "{label} · 이전 {prev_rem}% 남음 ({prev_used}% 사용)",
                            "{label} · prev {prev_rem}% left ({prev_used}% used)"
                        )
                    } else {
                        label.to_string()
                    }
                }
                None => label.to_string(),
            };
            let reset_line = w.resets_at.as_deref().and_then(|raw| {
                let instant = quota_reset_label_at(raw, now, None, lang);
                let countdown = quota_reset_countdown(raw, now, lang);
                match (instant, countdown) {
                    (Some(at), Some(cd)) => Some(lang_format!(
                        lang,
                        "한도 초기화 {at} ({cd})",
                        "Resets {at} ({cd})"
                    )),
                    (Some(at), None) => Some(lang_format!(lang, "한도 초기화 {at}", "Resets {at}")),
                    (None, Some(cd)) => Some(cd),
                    (None, None) => None,
                }
            });
            let measured_line = w
                .used_percent_at
                .as_deref()
                .and_then(|raw| quota_measured_at_label_at(raw, now, None, lang));
            let bar_hex = quota_meter_color_hex(remaining, tone == StatusTone::Failed, palette);
            let pill_tone = if bar_hex == palette.failed {
                StatusTone::Failed
            } else {
                StatusTone::Idle
            };
            body = body.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        render_wrap_row_between_fit()
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(period.to_string()),
                            )
                            .child(status_pill(palette, "•", pill_text, pill_tone)),
                    )
                    .when_some(remaining, |row, pct| {
                        row.child(
                            render_quota_meter(pct, bar_hex, palette).h(px(space::legacy::PX5)),
                        )
                    })
                    .when_some(reset_line, |row, reset| {
                        row.child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg4))
                                .child(reset),
                        )
                    })
                    .when_some(measured_line, |row, measured| {
                        row.child(
                            div()
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg4))
                                .child(measured),
                        )
                    }),
            );
        }
        let p_card = nara_num_with_body(
            NaraNumCard {
                label: title,
                value: None,
                unit: String::new(),
                comparison: String::new(),
                limit_ratio: None,
                measured_at: None,
                state: PartState::Idle,
                lang,
            },
            false,
            Some(body.into_any_element()),
            palette,
        )
        .w(px(space::S9U + space::S9U + space::S9U + space::S6U))
        .min_w_0()
        .max_w_full()
        .flex_grow();
        grid = grid.child(p_card);
    }

    grid
}

/// Snapshot input shared between live [`ReportsPane`] rendering and CoreText/Taffy layout verification.
pub struct ReportsRenderSnapshot<'a> {
    pub registry: &'a ProviderRegistry,
    pub from_date: &'a str,
    pub to_date: &'a str,
    pub preset: ReportRangePreset,
    pub dimension: UsageBreakdownDimension,
    pub metric: ReportChartMetric,
    pub projects: &'a [ReportProjectOption],
    pub selected_project_id: Option<&'a str>,
    pub selected_day: Option<&'a str>,
    pub report: &'a UsageReportResponse,
    pub buckets: &'a [UsageBucket],
    pub af_runs: &'a [AfRunUsageRow],
    pub af_tasks: &'a [AfTaskUsageRow],
    pub af_run_summary: Option<&'a AfRunUsageSummary>,
    pub limits: &'a [UsageRateLimitWindowRecord],
    pub quota_accounts: &'a [ReportQuotaAccount],
    pub budgets: &'a [UsageBudgetEntry],
    pub bundled_prices: &'a [UsageModelPrice],
    pub rate_limit_warn_percent: i64,
}

/// Optional live interaction state attached by [`ReportsPane::render`].
pub struct ReportsLiveControls<'a> {
    pub pane: Entity<ReportsPane>,
    pub sessions: &'a [ReportSessionOption],
    pub selected_session_id: Option<&'a str>,
    pub session_usage: Option<&'a UsageSessionSummary>,
    pub session_loading: bool,
    pub session_error: Option<&'a str>,
    pub project_usage: Option<&'a UsageProjectSummary>,
    pub has_report: bool,
    pub report_loading: bool,
    pub report_error: Option<&'a str>,
    pub limits_error: Option<&'a str>,
    pub budgets_error: Option<&'a str>,
    pub notice: Option<&'a (String, bool)>,
    pub exporting_csv: bool,
    pub saving_settings: bool,
    pub show_prices_panel: bool,
    pub adding_budget: bool,
    pub draft_budget_project_id: Option<&'a str>,
    pub draft_budget_period: &'a str,
    pub limit_box: Option<AnyElement>,
    pub warn_box: Option<AnyElement>,
    pub rate_warn_box: Option<AnyElement>,
    pub budgets_focused: bool,
    pub display_lang: NaraDisplayLang,
}

/// Renders the inner vertical stack of [`ReportsPane`] sections for both live UI and layout verification.
pub fn render_reports_inner(
    snap: &ReportsRenderSnapshot<'_>,
    mut live: Option<ReportsLiveControls<'_>>,
    palette: &'static ThemePalette,
) -> Div {
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let pane_entity = live.as_ref().map(|l| l.pane.clone());
    let lang = live
        .as_ref()
        .map(|l| l.display_lang)
        .unwrap_or(NaraDisplayLang::Ko);

    let mut preset_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::legacy::PX5));
    for (ix, p) in ReportRangePreset::ALL.iter().enumerate() {
        let preset_val = *p;
        let mut chip = render_segmented_chip(
            ("reports-preset", ix),
            p.label(lang),
            *p == snap.preset,
            palette,
        );
        if let Some(pane) = pane_entity.clone() {
            chip = chip.on_click(move |_, _, app| {
                pane.update(app, |this, cx| {
                    let today = local_today_civil();
                    this.preset = preset_val;
                    let (from, to) = preset_date_range(preset_val, today);
                    this.from_date = from;
                    this.to_date = to;
                    this.tz_offset_minutes = local_tz_offset_minutes();
                    this.last_loaded_at = None;
                    this.loaded_scope = Some(this.current_scope_key());
                    this.reload_report_and_breakdown(cx);
                });
            });
        }
        preset_row = preset_row.child(chip);
    }

    let exporting = live.as_ref().is_some_and(|l| l.exporting_csv);
    let mut export_btn = render_segmented_chip(
        "reports-export-csv-btn",
        if exporting {
            lang.text("CSV 내보내는 중…", "Exporting CSV…")
        } else {
            lang.text("CSV 내보내기", "Export CSV")
        },
        false,
        palette,
    );
    if let Some(pane) = pane_entity.clone() {
        export_btn = export_btn.on_click(move |_, _, app| {
            pane.update(app, |this, cx| {
                if !this.exporting_csv {
                    this.exporting_csv = true;
                    this.notice = None;
                    (this.callbacks.on_export_csv)(this.current_query());
                    cx.notify();
                }
            });
        });
    }

    let mut right_actions = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::S1_5U))
        .child(preset_row)
        .child(export_btn);

    if let Some(pane) = pane_entity.clone() {
        right_actions = right_actions.child(
            div()
                .id("reports-refresh-btn")
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX5))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(rgba(palette.line2))
                .flex()
                .items_center()
                .gap(px(space::legacy::PX5))
                .text_size(px(type_scale::legacy::T11_5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(move |_, _, app| {
                    pane.update(app, |this, cx| {
                        this.reload_all(cx);
                    });
                })
                .child(icon_svg(
                    IconName::Refresh,
                    12.0,
                    Hsla::from(rgb(palette.fg2)),
                ))
                .child(lang.text("새로고침", "Refresh")),
        );
    }

    let mut title_left = div().flex().items_center().flex_wrap().gap(px(space::S2U));
    if let Some(pane) = pane_entity.clone() {
        title_left = title_left.child(
            div()
                .id("reports-back-settings-btn")
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX5))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg2))
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(move |_, _, app| {
                    pane.update(app, |this, _| {
                        (this.callbacks.on_back_to_settings)();
                    });
                })
                .child(lang.text("← 설정", "← Settings")),
        );
    }
    title_left = title_left
        .child(
            div()
                .text_size(px(type_scale::legacy::T16_5))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(lang.text("사용량 · 리포트", "Usage & reports")),
        )
        .child(neutral_chip(
            palette,
            format!("{} – {}", snap.from_date, snap.to_date),
        ));

    let header_controls = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .flex_wrap()
        .gap(px(space::S2_5U))
        .child(title_left)
        .child(right_actions);

    let mut proj_all_chip = render_segmented_chip(
        "reports-proj-all",
        lang.text("전체 프로젝트", "All projects"),
        snap.selected_project_id.is_none(),
        palette,
    );
    if let Some(pane) = pane_entity.clone() {
        proj_all_chip = proj_all_chip.on_click(move |_, _, app| {
            pane.update(app, |this, cx| {
                this.select_project_filter(None, cx);
            });
        });
    }
    let mut project_row = render_wrap_row_tight()
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(lang.text("프로젝트", "Project")),
        )
        .child(proj_all_chip);
    for (ix, proj) in snap.projects.iter().enumerate() {
        let pid = proj.id.clone();
        let mut chip = render_segmented_chip(
            ("reports-proj", ix),
            proj.name.clone(),
            snap.selected_project_id == Some(pid.as_str()),
            palette,
        );
        if let Some(pane) = pane_entity.clone() {
            chip = chip.on_click(move |_, _, app| {
                let pid = pid.clone();
                pane.update(app, |this, cx| {
                    this.select_project_filter(Some(pid), cx);
                });
            });
        }
        project_row = project_row.child(chip);
    }

    let mut dim_row = div()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::legacy::PX5));
    for (ix, d) in UsageBreakdownDimension::ALL.iter().enumerate() {
        let dim = *d;
        let mut chip = render_segmented_chip(
            ("reports-dim", ix),
            lang.text(d.label_ko(), d.label_en()),
            dim == snap.dimension,
            palette,
        );
        if let Some(pane) = pane_entity.clone() {
            chip = chip.on_click(move |_, _, app| {
                pane.update(app, |this, cx| {
                    this.dimension = dim;
                    this.tz_offset_minutes = local_tz_offset_minutes();
                    this.last_loaded_at = None;
                    this.loaded_scope = Some(this.current_scope_key());
                    this.reload_breakdown_for_current_scope(cx);
                });
            });
        }
        dim_row = dim_row.child(chip);
    }

    let mut cost_chip = render_segmented_chip(
        "reports-metric-cost",
        ReportChartMetric::Cost.label(lang),
        snap.metric == ReportChartMetric::Cost,
        palette,
    );
    let mut tok_chip = render_segmented_chip(
        "reports-metric-tokens",
        ReportChartMetric::Tokens.label(lang),
        snap.metric == ReportChartMetric::Tokens,
        palette,
    );
    if let Some(pane) = pane_entity.clone() {
        let p_cost = pane.clone();
        cost_chip = cost_chip.on_click(move |_, _, app| {
            p_cost.update(app, |this, cx| {
                this.metric = ReportChartMetric::Cost;
                cx.notify();
            });
        });
        tok_chip = tok_chip.on_click(move |_, _, app| {
            pane.update(app, |this, cx| {
                this.metric = ReportChartMetric::Tokens;
                cx.notify();
            });
        });
    }

    let selected_day_bucket = snap
        .selected_day
        .and_then(|day| snap.report.by_day.iter().find(|b| b.key == day));
    let (breakdown_total_cost, breakdown_total_tokens) = match selected_day_bucket {
        Some(bucket) => (bucket.totals.cost_usd, bucket.totals.total_tokens),
        None => (snap.report.totals.cost_usd, snap.report.totals.total_tokens),
    };
    let report_loading = live.as_ref().is_some_and(|l| l.report_loading);
    let mut spend_card = div()
        .w_full()
        .min_w_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            render_wrap_row_between_fit()
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T13))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(if report_loading {
                            lang.text(
                                "일별 추이 및 세부 내역 (불러오는 중…)",
                                "Daily trend and breakdown (loading…)",
                            )
                        } else {
                            lang.text("일별 추이 및 세부 내역", "Daily trend and breakdown")
                        }),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_wrap()
                        .gap(px(space::S2U))
                        .child(dim_row)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::legacy::PX5))
                                .child(cost_chip)
                                .child(tok_chip),
                        ),
                ),
        )
        .child(render_daily_bar_chart(
            &snap.report.by_day,
            snap.metric,
            snap.selected_day,
            pane_entity.clone(),
            palette,
            lang,
        ));
    if let Some(day) = snap.selected_day {
        let day_summary = match selected_day_bucket {
            Some(bucket) => lang_format!(
                lang,
                "선택한 날짜: {day} · 비용 {} · 토큰 {} · {}턴",
                "Selected day: {day} · Cost {} · Tokens {} · {} turns",
                format_usd(bucket.totals.cost_usd),
                format_tokens_compact_or_unknown(
                    bucket.totals.total_tokens,
                    bucket.totals.unknown_token_turns,
                    lang,
                ),
                format_grouped_int(bucket.totals.turns),
            ),
            None => lang_format!(lang, "선택한 날짜: {day}", "Selected day: {day}"),
        };
        let mut clear_btn = div()
            .id("reports-clear-selected-day")
            .flex_shrink_0()
            .whitespace_nowrap()
            .px(px(space::S2U))
            .py(px(space::legacy::PX3_5))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .hover(|s| s.bg(rgb(palette.s3)))
            .border_1()
            .border_color(rgba(palette.line2))
            .text_size(px(type_scale::XS2))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg))
            .child(lang.text("전체 기간 보기", "View full period"));
        if let Some(pane) = pane_entity.clone() {
            clear_btn = clear_btn.cursor_pointer().on_click(move |_, _, app| {
                pane.update(app, |this, cx| {
                    this.clear_selected_day(cx);
                });
            });
        }
        spend_card = spend_card.child(
            div()
                .id("reports-selected-day-banner")
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(palette.tint_bg(palette.ember))
                .border_1()
                .border_color(palette.tint_border(palette.ember))
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(space::S9U + space::S9U))
                        .flex_1()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(day_summary),
                )
                .child(clear_btn),
        );
    }
    if !matches!(
        snap.dimension,
        UsageBreakdownDimension::AfRun | UsageBreakdownDimension::AfTask
    ) {
        spend_card = spend_card.child(render_breakdown_rows(
            snap.buckets,
            breakdown_total_cost,
            breakdown_total_tokens,
            snap.metric,
            lang,
            palette,
        ));
    }

    let adding_budget = live.as_ref().is_some_and(|l| l.adding_budget);
    let saving_settings = live.as_ref().is_some_and(|l| l.saving_settings);
    let mut budgets_header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::legacy::T13))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(lang.text("예산 · 알림", "Budgets & alerts")),
        );
    if !adding_budget && let Some(pane) = pane_entity.clone() {
        budgets_header = budgets_header.child(
            div()
                .id("reports-add-budget-btn")
                .px(px(space::legacy::PX9))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(action_bg)
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(action_fg)
                .cursor_pointer()
                .on_click(move |_, window, app| {
                    pane.update(app, |this, cx| {
                        this.adding_budget = true;
                        this.active_input = BudgetInputField::LimitUsd;
                        this.focus_handle.focus(window);
                        cx.notify();
                    });
                })
                .child(lang.text("+ 예산 추가", "+ Add budget")),
        );
    }

    let budgets_focused = live.as_ref().is_some_and(|l| l.budgets_focused);
    let mut budgets_card = div()
        .flex_1()
        .min_w(px(dim::legacy::D260))
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(if budgets_focused {
            palette.active_border()
        } else {
            rgba(palette.line)
        })
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(budgets_header);

    let budgets_error = live.as_ref().and_then(|l| l.budgets_error);
    if let Some(err) = budgets_error {
        budgets_card = budgets_card.child(
            div()
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(palette.danger_bg())
                .border_1()
                .border_color(palette.danger_border())
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.failed))
                .child(lang_format!(
                    lang,
                    "예산 정보를 불러오지 못했습니다: {err}",
                    "Couldn't load budgets: {err}"
                )),
        );
    } else if snap.budgets.is_empty() && !adding_budget {
        budgets_card = budgets_card.child(
            div()
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg3))
                .child(lang.text("설정된 예산 한도가 없습니다.", "No budget limits set.")),
        );
    }

    for (ix, entry) in snap.budgets.iter().enumerate() {
        let (spent, pct, state_label, tone) =
            evaluate_budget_progress(entry, Some(snap.report), lang);
        let has_server_spend = entry.spent_usd.is_some() || entry.percent.is_some();
        let scope_name = match entry.budget.project_id.as_deref() {
            None => lang.text("전체 프로젝트", "All projects").to_string(),
            Some(pid) => snap
                .projects
                .iter()
                .find(|p| p.id == pid)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| pid.to_string()),
        };
        let period_label = if entry.budget.period == "monthly" {
            lang.text("월간", "Monthly")
        } else {
            lang.text("일간", "Daily")
        };
        let fill_ratio = (pct / 100.0).clamp(0.0, 1.0) as f32;
        let bar_hex = palette.tone_hex(tone);
        let bid = entry.budget.id.clone();

        let status_text = if !entry.budget.enabled {
            state_label.to_string()
        } else if has_server_spend {
            format!("{state_label} ({}%)", pct.round() as i64)
        } else {
            state_label.to_string()
        };
        let bid_toggle = entry.budget.id.clone();
        let mut right_meta = div()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(status_pill(palette, "•", status_text, tone));
        if let Some(pane) = pane_entity.clone() {
            let p_toggle = pane.clone();
            right_meta = right_meta
                .child(
                    div()
                        .id(("reports-toggle-budget", ix))
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::legacy::PX7))
                        .py(px(space::legacy::PX3))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(move |_, _, app| {
                            let bid_toggle = bid_toggle.clone();
                            p_toggle.update(app, |this, cx| {
                                this.toggle_budget_enabled(&bid_toggle, cx);
                            });
                        })
                        .child(if entry.budget.enabled {
                            lang.text("끄기", "Turn off")
                        } else {
                            lang.text("켜기", "Turn on")
                        }),
                )
                .child(
                    div()
                        .id(("reports-del-budget", ix))
                        .size(px(space::legacy::PX22))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .on_click(move |_, _, app| {
                            let bid = bid.clone();
                            pane.update(app, |this, cx| {
                                this.delete_budget(&bid, cx);
                            });
                        })
                        .child(icon_svg(
                            IconName::Trash,
                            11.0,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                );
        }

        budgets_card = budgets_card.child(
            div()
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::legacy::PX5))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(space::S1_5U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T11_5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(lang_format!(
                                    lang,
                                    "{scope_name} · {period_label} · 경고 {}%",
                                    "{scope_name} · {period_label} · Warn {}%",
                                    entry.budget.warn_at_percent
                                )),
                        )
                        .child(right_meta),
                )
                .child(
                    div()
                        .w_full()
                        .h(px(space::legacy::PX5))
                        .rounded_full()
                        .bg(rgb(palette.s2))
                        .overflow_hidden()
                        .child(
                            div()
                                .h_full()
                                .w(gpui::relative(fill_ratio))
                                .rounded_full()
                                .bg(rgb(bar_hex)),
                        ),
                )
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::legacy::T10_5))
                        .text_color(rgb(palette.fg4))
                        .child(if has_server_spend {
                            format!(
                                "{} / {}",
                                format_usd(spent),
                                format_usd(entry.budget.limit_usd)
                            )
                        } else {
                            lang_format!(
                                lang,
                                "미집계 / {}",
                                "Not tracked / {}",
                                format_usd(entry.budget.limit_usd)
                            )
                        }),
                ),
        );
    }

    if let Some(live_ref) = live.as_mut()
        && live_ref.adding_budget
        && let Some(pane) = pane_entity.clone()
    {
        let mut scope_all = render_segmented_chip(
            "budget-scope-all",
            lang.text("전체", "All"),
            live_ref.draft_budget_project_id.is_none(),
            palette,
        );
        let p_all = pane.clone();
        scope_all = scope_all.on_click(move |_, _, app| {
            p_all.update(app, |this, cx| {
                this.draft_budget_project_id = None;
                cx.notify();
            });
        });
        let mut scope_row = div()
            .w_full()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::legacy::PX5))
            .child(scope_all);
        for (ix, proj) in snap.projects.iter().enumerate() {
            let pid = proj.id.clone();
            let active = live_ref.draft_budget_project_id == Some(pid.as_str());
            let p_proj = pane.clone();
            scope_row = scope_row.child(
                render_segmented_chip(("budget-scope", ix), proj.name.clone(), active, palette)
                    .on_click(move |_, _, app| {
                        let pid = pid.clone();
                        p_proj.update(app, |this, cx| {
                            this.draft_budget_project_id = Some(pid);
                            cx.notify();
                        });
                    }),
            );
        }

        let p_daily = pane.clone();
        let p_monthly = pane.clone();
        let period_row = div()
            .flex()
            .items_center()
            .gap(px(space::legacy::PX5))
            .child(
                render_segmented_chip(
                    "budget-period-daily",
                    lang.text("일간", "Daily"),
                    live_ref.draft_budget_period == "daily",
                    palette,
                )
                .on_click(move |_, _, app| {
                    p_daily.update(app, |this, cx| {
                        this.draft_budget_period = "daily".to_string();
                        cx.notify();
                    });
                }),
            )
            .child(
                render_segmented_chip(
                    "budget-period-monthly",
                    lang.text("월간", "Monthly"),
                    live_ref.draft_budget_period == "monthly",
                    palette,
                )
                .on_click(move |_, _, app| {
                    p_monthly.update(app, |this, cx| {
                        this.draft_budget_period = "monthly".to_string();
                        cx.notify();
                    });
                }),
            );

        let p_cancel = pane.clone();
        let p_save = pane;
        let mut form_row = render_wrap_row();
        if let Some(el) = live_ref.limit_box.take() {
            form_row = form_row.child(el);
        }
        if let Some(el) = live_ref.warn_box.take() {
            form_row = form_row.child(el);
        }
        form_row = form_row
            .child(
                div()
                    .id("budget-cancel-btn")
                    .px(px(space::S2_5U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg2))
                    .cursor_pointer()
                    .on_click(move |_, _, app| {
                        p_cancel.update(app, |this, cx| {
                            this.adding_budget = false;
                            cx.notify();
                        });
                    })
                    .child(lang.text("취소", "Cancel")),
            )
            .child(
                div()
                    .id("budget-save-btn")
                    .px(px(space::S3U))
                    .py(px(space::legacy::PX5))
                    .rounded(px(radius::SM))
                    .bg(action_bg)
                    .text_size(px(type_scale::legacy::T11_5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(action_fg)
                    .cursor_pointer()
                    .on_click(move |_, _, app| {
                        p_save.update(app, |this, cx| {
                            if !this.saving_settings {
                                this.save_new_budget(cx);
                            }
                        });
                    })
                    .child(if saving_settings {
                        lang.text("저장 중…", "Saving…")
                    } else {
                        lang.text("저장", "Save")
                    }),
            );

        budgets_card = budgets_card.child(
            div()
                .w_full()
                .p(px(space::S3U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line2))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(scope_row)
                .child(period_row)
                .child(form_row),
        );
    }

    if let Some(live_ref) = live.as_mut()
        && let Some(rate_box) = live_ref.rate_warn_box.take()
        && let Some(pane) = pane_entity.clone()
    {
        budgets_card = budgets_card.child(
            div()
                .w_full()
                .pt(px(space::S1_5U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_between()
                .flex_wrap()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg2))
                        .child(lang.text(
                            "호출 한도 경고 임계치 (%)",
                            "Call limit warning threshold (%)",
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(rate_box)
                        .child(
                            div()
                                .id("rate-warn-save-btn")
                                .px(px(space::S2_5U))
                                .py(px(space::legacy::PX5))
                                .rounded(px(radius::SM))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(move |_, _, app| {
                                    pane.update(app, |this, cx| {
                                        if !this.saving_settings {
                                            this.save_rate_limit_warn_percent(cx);
                                        }
                                    });
                                })
                                .child(lang.text("적용", "Apply")),
                        ),
                ),
        );
    }

    let bottom_row = if let Some(live_ref) = live.as_ref() {
        let mut session_chips = div()
            .w_full()
            .min_w_0()
            .flex()
            .items_center()
            .flex_wrap()
            .gap(px(space::legacy::PX5));
        for (ix, sess) in live_ref.sessions.iter().enumerate() {
            let sid = sess.id.clone();
            let active = live_ref.selected_session_id == Some(sid.as_str());
            let label = if sess.title.trim().is_empty() {
                sess.id.as_str()
            } else {
                sess.title.as_str()
            };
            let mut chip = render_segmented_chip(
                ("reports-sess", ix),
                truncate_utf8_preview(label, 28, "…"),
                active,
                palette,
            );
            if let Some(pane) = pane_entity.clone() {
                chip = chip.on_click(move |_, _, app| {
                    let sid = sid.clone();
                    pane.update(app, |this, cx| {
                        this.selected_session_id = Some(sid.clone());
                        this.session_gen = this.session_gen.wrapping_add(1);
                        this.session_usage = None;
                        this.session_error = None;
                        this.session_loading = true;
                        let query = this.session_query();
                        (this.callbacks.on_load_session)(this.session_gen, sid, query);
                        cx.notify();
                    });
                });
            }
            session_chips = session_chips.child(chip);
        }

        let mut session_header = div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::legacy::T13))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(lang.text("세션별 사용량 상세", "Usage by session")),
            );
        if let Some(sid) = live_ref.selected_session_id
            && let Some(pane) = pane_entity.clone()
        {
            let sid_owned = sid.to_string();
            session_header = session_header.child(
                div()
                    .id("reports-open-session-btn")
                    .px(px(space::legacy::PX9))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg))
                    .cursor_pointer()
                    .on_click(move |_, _, app| {
                        let sid_owned = sid_owned.clone();
                        pane.update(app, |this, _| {
                            (this.callbacks.on_open_session)(sid_owned);
                        });
                    })
                    .child(lang.text("대화 열기 →", "Open chat →")),
            );
        }

        let mut session_card = div()
            .flex_1()
            .min_w(px(dim::legacy::D260))
            .p(px(space::S4U))
            .rounded(px(radius::XL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .shadow(palette.lift_1())
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(session_header)
            .child(session_chips);

        if let Some(err) = live_ref.session_error {
            session_card = session_card.child(
                div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(palette.danger_bg())
                    .border_1()
                    .border_color(palette.danger_border())
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.failed))
                    .child(lang_format!(
                        lang,
                        "세션 사용량을 불러오지 못했습니다: {err}",
                        "Couldn't load session usage: {err}"
                    )),
            );
        } else if let Some(su) = live_ref.session_usage {
            session_card = session_card.child(
                render_sunk_compact_card(palette)
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format_usd(su.totals.cost_usd)),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(lang_format!(lang, "{}턴", "{} turns", su.turns)),
                            ),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T10_5))
                            .text_color(rgb(palette.fg3))
                            .child(format_session_token_parts(&su.totals, lang)),
                    ),
            );
        } else {
            session_card = session_card.child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(if live_ref.session_loading {
                        lang.text("세션 사용량을 불러오는 중…", "Loading session usage…")
                    } else {
                        lang.text(
                            "세션을 선택하면 턴·토큰·비용 세부 내역을 확인할 수 있습니다.",
                            "Select a session to see its turns, tokens, and cost.",
                        )
                    }),
            );
        }

        div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S3_5U))
            .child(session_card)
            .child(budgets_card)
    } else {
        div().w_full().min_w_0().flex().child(budgets_card)
    };

    let show_prices = live.as_ref().is_none_or(|l| l.show_prices_panel);
    let mut prices_header = div()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .text_size(px(type_scale::legacy::T13))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(lang_format!(
                    lang,
                    "모델 단가표 ({}개)",
                    "Model prices ({})",
                    snap.bundled_prices.len()
                )),
        );
    if let Some(pane) = pane_entity {
        prices_header = prices_header.child(
            div()
                .id("reports-toggle-prices-btn")
                .px(px(space::legacy::PX9))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg2))
                .cursor_pointer()
                .on_click(move |_, _, app| {
                    pane.update(app, |this, cx| {
                        this.show_prices_panel = !this.show_prices_panel;
                        cx.notify();
                    });
                })
                .child(if show_prices {
                    lang.text("접기", "Hide")
                } else {
                    lang.text("단가 보기", "View prices")
                }),
        );
    }

    let mut prices_card = div()
        .w_full()
        .min_w_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(prices_header);
    if show_prices {
        if snap.bundled_prices.is_empty() {
            prices_card = prices_card.child(
                div()
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(rgb(palette.fg3))
                    .child(lang.text(
                        "등록된 기준 단가 정보가 없습니다.",
                        "No reference prices registered.",
                    )),
            );
        } else {
            let mut chips = div().w_full().flex().flex_wrap().gap(px(space::S1_5U));
            for p in snap.bundled_prices {
                chips = chips.child(neutral_chip(
                    palette,
                    format!(
                        "{} · {} ${:.2}/${:.2} ({})",
                        format_provider_display_name(snap.registry, &p.provider),
                        p.label.as_deref().unwrap_or(&p.model),
                        p.input_per_m_tok,
                        p.output_per_m_tok,
                        p.as_of
                    ),
                ));
            }
            prices_card = prices_card.child(chips);
        }
    }

    let mut root = div()
        .w_full()
        .max_w(px(REPORTS_MAX_WIDTH_PX))
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S3_5U))
        .child(header_controls)
        .child(project_row);

    if let Some(live_ref) = live.as_ref() {
        if let Some((msg, is_err)) = live_ref.notice {
            let (bg, border, fg) = if *is_err {
                (
                    palette.danger_bg(),
                    palette.danger_border(),
                    rgb(palette.failed),
                )
            } else {
                (
                    palette.tint_bg(palette.done),
                    palette.tint_border(palette.done),
                    rgb(palette.done),
                )
            };
            root = root.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .text_size(px(type_scale::legacy::T11_5))
                    .text_color(fg)
                    .child(msg.clone()),
            );
        }
        if let Some(err) = live_ref.report_error {
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S3_5U))
                    .rounded(px(radius::LG))
                    .bg(palette.danger_bg())
                    .border_1()
                    .border_color(palette.danger_border())
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.failed))
                    .child(lang_format!(
                        lang,
                        "리포트를 불러오지 못했습니다: {err}",
                        "Couldn't load the report: {err}"
                    )),
            );
        }
        if let Some(proj_summary) = live_ref.project_usage {
            let proj_name = snap
                .projects
                .iter()
                .find(|p| p.id == proj_summary.project_id)
                .map(|p| p.name.as_str())
                .unwrap_or(proj_summary.project_id.as_str());
            root = root.child(
                div()
                    .w_full()
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s1))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .flex()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang_format!(
                                lang,
                                "프로젝트 누적: {proj_name}",
                                "Project total: {proj_name}"
                            )),
                    )
                    .child(
                        div()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::legacy::T11_5))
                            .text_color(rgb(palette.fg2))
                            .child(lang_format!(
                                lang,
                                "{} · {} · {}턴",
                                "{} · {} · {} turns",
                                format_usd(proj_summary.totals.cost_usd),
                                format_tokens_compact_or_unknown(
                                    proj_summary.totals.total_tokens,
                                    proj_summary.totals.unknown_token_turns,
                                    lang,
                                ),
                                proj_summary.turns
                            )),
                    ),
            );
        }
    }

    let limits_error = live.as_ref().and_then(|l| l.limits_error);
    let report_loading = live.as_ref().is_some_and(|l| l.report_loading);
    let has_report_error = live.as_ref().is_some_and(|l| l.report_error.is_some());
    let has_report = live.as_ref().is_none_or(|l| l.has_report);
    let calendar_days = inclusive_calendar_days(snap.from_date, snap.to_date)
        .unwrap_or_else(|| usize::try_from(snap.preset.days()).unwrap_or(1));
    let mut content = root
        .child(render_kpi_row(
            &snap.report.totals,
            calendar_days,
            report_loading,
            has_report_error,
            has_report,
            lang,
            palette,
        ))
        .child(spend_card);
    if let Some(af_card) = render_af_run_usage_section(
        snap.af_runs,
        snap.af_tasks,
        snap.af_run_summary,
        snap.dimension,
        lang,
        palette,
    ) {
        content = content.child(af_card);
    }
    content
        .child(render_rate_limits_section(
            snap.registry,
            snap.limits,
            snap.quota_accounts,
            snap.rate_limit_warn_percent,
            limits_error,
            lang,
            palette,
        ))
        .child(bottom_row)
        .child(prices_card)
}

/// Renders the [`ReportsPane`] viewport wrapper shared between live UI and CoreText/Taffy layout checks.
pub fn render_reports_surface(
    snap: &ReportsRenderSnapshot<'_>,
    scroll_handle: &ScrollHandle,
    live: Option<ReportsLiveControls<'_>>,
    palette: &'static ThemePalette,
) -> Div {
    let inner = render_reports_inner(snap, live, palette);
    let body_row = div()
        .w_full()
        .min_w_0()
        .px(px(space::S5U))
        .py(px(space::S5U))
        .flex()
        .justify_center()
        .child(inner);

    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .bg(rgb(palette.bg))
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(render_block_scroll_viewport(
            "reports-pane-scroll",
            scroll_handle,
            body_row,
        ))
}

impl Render for ReportsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.scroll_to_budgets_pending {
            let max_y = self.scroll_handle.max_offset().height.max(Pixels::ZERO);
            if max_y > Pixels::ZERO {
                self.scroll_handle
                    .set_offset(gpui::point(Pixels::ZERO, -max_y));
                self.scroll_to_budgets_pending = false;
            }
        }
        let lang = self.display_lang;
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let blink_visible = CursorBlink::sync(self, |v| &mut v.cursor_blink, is_focused, cx);
        let pane_entity = cx.entity().clone();

        let limit_box = div()
            .id("budget-limit-input")
            .flex_1()
            .min_w(px(dim::legacy::D90))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(border::FOCUS))
            .border_color(if self.active_input == BudgetInputField::LimitUsd {
                rgb(palette.ring)
            } else {
                rgba(palette.line2)
            })
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.active_input = BudgetInputField::LimitUsd;
                    this.focus_handle.focus(window);
                    CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                }),
            )
            .child(NumericInputHook {
                pane: pane_entity.clone(),
                field: BudgetInputField::LimitUsd,
                palette,
                placeholder: lang.text("한도 USD", "Limit USD"),
                text: self.limit_input.text().to_string(),
                selected: self.limit_input.selected_range(),
                marked: self.limit_input.marked_range(),
                is_active: self.active_input == BudgetInputField::LimitUsd,
                focused: is_focused,
                blink_visible,
            })
            .into_any_element();

        let warn_box = div()
            .id("budget-warn-input")
            .flex_1()
            .min_w(px(dim::legacy::D80))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(border::FOCUS))
            .border_color(if self.active_input == BudgetInputField::WarnPercent {
                rgb(palette.ring)
            } else {
                rgba(palette.line2)
            })
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.active_input = BudgetInputField::WarnPercent;
                    this.focus_handle.focus(window);
                    CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                }),
            )
            .child(NumericInputHook {
                pane: pane_entity.clone(),
                field: BudgetInputField::WarnPercent,
                palette,
                placeholder: lang.text("경고 %", "Warn %"),
                text: self.warn_input.text().to_string(),
                selected: self.warn_input.selected_range(),
                marked: self.warn_input.marked_range(),
                is_active: self.active_input == BudgetInputField::WarnPercent,
                focused: is_focused,
                blink_visible,
            })
            .into_any_element();

        let rate_warn_box = div()
            .id("rate-warn-input")
            .w(px(space::S9U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border(px(border::FOCUS))
            .border_color(
                if self.active_input == BudgetInputField::RateLimitWarnPercent {
                    rgb(palette.ring)
                } else {
                    rgba(palette.line2)
                },
            )
            .overflow_hidden()
            .cursor_text()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.active_input = BudgetInputField::RateLimitWarnPercent;
                    this.focus_handle.focus(window);
                    CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                    cx.notify();
                }),
            )
            .child(NumericInputHook {
                pane: pane_entity.clone(),
                field: BudgetInputField::RateLimitWarnPercent,
                palette,
                placeholder: "85",
                text: self.rate_warn_input.text().to_string(),
                selected: self.rate_warn_input.selected_range(),
                marked: self.rate_warn_input.marked_range(),
                is_active: self.active_input == BudgetInputField::RateLimitWarnPercent,
                focused: is_focused,
                blink_visible,
            })
            .into_any_element();

        let empty_report = UsageReportResponse::default();
        let report_ref = self.report.as_ref().unwrap_or(&empty_report);
        let buckets = self.active_buckets();
        let af_runs = self
            .breakdown
            .as_ref()
            .map(|b| b.af_runs.as_slice())
            .unwrap_or(&[]);
        let af_tasks = self
            .breakdown
            .as_ref()
            .map(|b| b.af_tasks.as_slice())
            .unwrap_or(&[]);
        let af_run_summary = self
            .breakdown
            .as_ref()
            .and_then(|b| b.af_run_summary.as_ref());
        let limit_windows = self
            .limits
            .as_ref()
            .map(|l| l.windows.as_slice())
            .unwrap_or(&[]);
        let budget_entries = self
            .budgets
            .as_ref()
            .map(|b| b.budgets.as_slice())
            .unwrap_or(&[]);
        let bundled_prices = self
            .settings_resp
            .as_ref()
            .map(|s| s.bundled_prices.as_slice())
            .unwrap_or(&[]);
        let rate_limit_warn_percent = self
            .settings_resp
            .as_ref()
            .map(|s| s.settings.rate_limit_warn_percent)
            .unwrap_or(85);

        let snap = ReportsRenderSnapshot {
            registry: &self.registry,
            from_date: &self.from_date,
            to_date: &self.to_date,
            preset: self.preset,
            dimension: self.dimension,
            metric: self.metric,
            projects: &self.projects,
            selected_project_id: self.selected_project_id.as_deref(),
            selected_day: self.selected_day.as_deref(),
            report: report_ref,
            buckets,
            af_runs,
            af_tasks,
            af_run_summary,
            limits: limit_windows,
            quota_accounts: &self.quota_accounts,
            budgets: budget_entries,
            bundled_prices,
            rate_limit_warn_percent,
        };

        let live = ReportsLiveControls {
            pane: pane_entity,
            sessions: &self.sessions,
            selected_session_id: self.selected_session_id.as_deref(),
            session_usage: self.session_usage.as_ref(),
            session_loading: self.session_loading,
            session_error: self.session_error.as_deref(),
            project_usage: self.project_usage.as_ref(),
            has_report: self.report.as_ref().is_some_and(|r| r.has_totals),
            report_loading: self.report_loading,
            report_error: self.report_error.as_deref(),
            limits_error: self.limits_error.as_deref(),
            budgets_error: self.budgets_error.as_deref(),
            notice: self.notice.as_ref(),
            exporting_csv: self.exporting_csv,
            saving_settings: self.saving_settings,
            show_prices_panel: self.show_prices_panel,
            adding_budget: self.adding_budget,
            draft_budget_project_id: self.draft_budget_project_id.as_deref(),
            draft_budget_period: &self.draft_budget_period,
            limit_box: Some(limit_box),
            warn_box: Some(warn_box),
            rate_warn_box: Some(rate_warn_box),
            budgets_focused: self.budgets_focused,
            display_lang: self.display_lang,
        };

        render_reports_surface(&snap, &self.scroll_handle, Some(live), palette)
            .id("reports-pane")
            .key_context("ReportsPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::handle_paste))
            .on_key_down(cx.listener(Self::handle_key_down))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _: &MouseDownEvent, window, cx| {
                    this.focus_handle.focus(window);
                    CursorBlink::touch(this, |v| &mut v.cursor_blink, cx);
                }),
            )
    }
}

fn should_skip_reports_ensure_loaded(
    same_scope: bool,
    report_loading: bool,
    last_loaded_at: Option<Instant>,
    ttl: Duration,
    now: Instant,
    has_complete_data: bool,
) -> bool {
    if !same_scope {
        return false;
    }
    if report_loading {
        return true;
    }
    has_complete_data && last_loaded_at.is_some_and(|at| now.saturating_duration_since(at) < ttl)
}

fn reset_for_project_change(
    selected_project_id: &mut Option<String>,
    project_usage: &mut Option<UsageProjectSummary>,
    project_gen: &mut u64,
    last_loaded_at: &mut Option<Instant>,
    next: Option<String>,
) {
    *selected_project_id = next;
    *project_usage = None;
    *project_gen = project_gen.wrapping_add(1);
    *last_loaded_at = None;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currency_tokens_and_percent_formatting_match_spec() {
        assert_eq!(format_usd(0.0), "$0.00");
        assert_eq!(format_usd(0.0042), "$0.0042");
        assert_eq!(format_usd(0.045), "$0.045");
        assert_eq!(format_usd(12.345), "$12.35");
        assert_eq!(format_usd(1284.4), "$1,284");

        assert_eq!(format_tokens_compact(42), "42");
        assert_eq!(format_tokens_compact(860_000), "860k");
        assert_eq!(format_tokens_compact(2_450_000), "2.5M");
        assert_eq!(format_tokens_compact(12_400_000), "12M");
        assert_eq!(format_tokens_compact(1_500_000_000), "1.5B");

        assert_eq!(format_fraction_percent(None), "—");
        assert_eq!(format_fraction_percent(Some(0.004)), "<1%");
        assert_eq!(format_fraction_percent(Some(0.642)), "64%");
        assert_eq!(format_short_day("2026-11-30"), "11/30");
    }

    #[test]
    fn preset_date_range_computes_exact_inclusive_window() {
        let today = CivilDate::new(2026, 11, 30);
        assert_eq!(
            preset_date_range(ReportRangePreset::Today, today),
            ("2026-11-30".to_string(), "2026-11-30".to_string())
        );
        assert_eq!(
            preset_date_range(ReportRangePreset::SevenDays, today),
            ("2026-11-24".to_string(), "2026-11-30".to_string())
        );
        assert_eq!(
            preset_date_range(ReportRangePreset::ThirtyDays, today),
            ("2026-11-01".to_string(), "2026-11-30".to_string())
        );
    }

    #[test]
    fn budget_and_rate_limit_status_thresholds_classify_accurately() {
        let report = UsageReportResponse {
            from: "2026-11-01".to_string(),
            to: "2026-11-30".to_string(),
            totals: TokenCountsSummary {
                cost_usd: 90.0,
                ..Default::default()
            },
            by_project: vec![UsageBucket {
                key: "p-1".to_string(),
                label: "Alpha".to_string(),
                totals: TokenCountsSummary {
                    cost_usd: 45.0,
                    ..Default::default()
                },
            }],
            ..Default::default()
        };

        let warn_entry = UsageBudgetEntry {
            budget: UsageBudget {
                id: "b1".to_string(),
                project_id: None,
                period: "monthly".to_string(),
                limit_usd: 100.0,
                warn_at_percent: 80,
                enabled: true,
            },
            spent_usd: Some(90.0),
            ..Default::default()
        };
        let (spent, pct, label, tone) = evaluate_budget_progress(
            &warn_entry,
            Some(&report),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(spent, 90.0);
        assert_eq!(pct, 90.0);
        assert_eq!(label, "주의 도달");
        assert_eq!(tone, StatusTone::Needs);

        let daily_missing_spend = UsageBudgetEntry {
            budget: UsageBudget {
                id: "b2".to_string(),
                project_id: Some("p-1".to_string()),
                period: "daily".to_string(),
                limit_usd: 10.0,
                warn_at_percent: 80,
                enabled: true,
            },
            spent_usd: None,
            ..Default::default()
        };
        let (untracked_spent, untracked_pct, untracked_label, untracked_tone) =
            evaluate_budget_progress(
                &daily_missing_spend,
                Some(&report),
                crate::ui_components::nara::NaraDisplayLang::Ko,
            );
        assert_eq!(untracked_spent, 0.0);
        assert_eq!(untracked_pct, 0.0);
        assert_eq!(untracked_label, "미집계");
        assert_eq!(untracked_tone, StatusTone::Idle);

        let daily_ok = UsageBudgetEntry {
            budget: UsageBudget {
                id: "b3".to_string(),
                project_id: Some("p-1".to_string()),
                period: "daily".to_string(),
                limit_usd: 100.0,
                warn_at_percent: 80,
                enabled: true,
            },
            spent_usd: Some(25.0),
            ..Default::default()
        };
        let (_, _, ok_label, ok_tone) = evaluate_budget_progress(
            &daily_ok,
            Some(&report),
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(ok_label, "정상");
        assert_eq!(ok_tone, StatusTone::Done);

        let now_secs = 1_796_000_000;
        let win = UsageRateLimitWindowRecord {
            account_id: "a1".to_string(),
            provider: "claude".to_string(),
            window_id: "5h".to_string(),
            status: "ok".to_string(),
            used_percent: Some(92.0),
            used_percent_at: None,
            resets_at: None,
            window_minutes: None,
            observed_at: "2026-11-30T00:00:00Z".to_string(),
            session_id: None,
            stale: false,
        };
        assert_eq!(
            report_quota_reading(
                &win,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (Some(8), "주의", StatusTone::Needs)
        );

        let mut stale = UsageRateLimitWindowRecord {
            status: "stale".into(),
            resets_at: None,
            ..win.clone()
        };
        let lang = crate::ui_components::nara::NaraDisplayLang::Ko;
        assert_eq!(
            report_quota_reading(&stale, 85, now_secs, lang),
            (None, "최신 한도 미확인", StatusTone::Idle)
        );
        stale.stale = true;
        stale.status = "expired".into();
        assert_eq!(
            report_quota_reading(&stale, 85, now_secs, lang),
            (None, "초기화 후 미확인", StatusTone::Idle)
        );

        let expired_status_win = UsageRateLimitWindowRecord {
            status: "expired".to_string(),
            used_percent: Some(100.0),
            ..win.clone()
        };
        assert_eq!(
            report_quota_reading(
                &expired_status_win,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (None, "초기화 후 미확인", StatusTone::Idle)
        );

        let expired_time_win = UsageRateLimitWindowRecord {
            status: "limited".to_string(),
            used_percent: Some(100.0),
            resets_at: Some("2026-11-29T00:00:00Z".to_string()),
            ..win.clone()
        };
        assert_eq!(
            report_quota_reading(
                &expired_time_win,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (None, "초기화 후 미확인", StatusTone::Idle)
        );

        let unobserved_win = UsageRateLimitWindowRecord {
            status: "ok".to_string(),
            used_percent: None,
            ..win.clone()
        };
        assert_eq!(
            report_quota_reading(
                &unobserved_win,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (None, "확인 안 됨", StatusTone::Idle)
        );

        let warning_no_pct_win = UsageRateLimitWindowRecord {
            status: "warning".to_string(),
            used_percent: None,
            ..win.clone()
        };
        assert_eq!(
            report_quota_reading(
                &warning_no_pct_win,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (None, "주의", StatusTone::Needs)
        );

        let limited_no_pct_win = UsageRateLimitWindowRecord {
            status: "limited".to_string(),
            used_percent: None,
            ..win.clone()
        };
        assert_eq!(
            report_quota_reading(
                &limited_no_pct_win,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (None, "사용 제한", StatusTone::Failed)
        );
        let limited = UsageRateLimitWindowRecord {
            used_percent: Some(80.0),
            ..limited_no_pct_win.clone()
        };
        assert_eq!(
            report_quota_reading(
                &limited,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            (Some(20), "사용 제한", StatusTone::Failed)
        );
        let older = UsageRateLimitWindowRecord {
            window_id: "seven_day".into(),
            ..win.clone()
        };
        let newest = UsageRateLimitWindowRecord {
            window_id: "weekly".into(),
            observed_at: "2026-12-01T00:00:00Z".into(),
            ..limited
        };
        let mut observations = vec![&older, &newest];
        sorted_report_quota_windows(&mut observations, now_secs);
        assert_eq!(observations.len(), 1);
        assert_eq!(observations[0].window_id, "weekly");
        for (valid_id, stale_id) in [("weekly", "seven_day"), ("seven_day", "weekly")] {
            let valid = UsageRateLimitWindowRecord {
                window_id: valid_id.into(),
                ..win.clone()
            };
            for (flag, status) in [(true, "ok"), (false, "stale")] {
                let stale = UsageRateLimitWindowRecord {
                    window_id: stale_id.into(),
                    stale: flag,
                    status: status.into(),
                    ..win.clone()
                };
                for mut aliases in [vec![&valid, &stale], vec![&stale, &valid]] {
                    sorted_report_quota_windows(&mut aliases, now_secs);
                    assert_eq!(aliases.len(), 1);
                    assert_eq!(aliases[0].window_id, valid_id);
                }
            }
        }
        let reset = chrono::DateTime::parse_from_rfc3339("2026-12-01T00:00:00Z")
            .unwrap()
            .timestamp();
        assert!(!quota_reset_passed(Some("2026-12-01"), reset - 1));
        assert!(quota_reset_passed(Some("2026-12-01"), reset));
        let almost_exhausted = UsageRateLimitWindowRecord {
            used_percent: Some(99.9),
            ..win
        };
        assert_eq!(
            report_quota_reading(
                &almost_exhausted,
                85,
                now_secs,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .0,
            Some(1)
        );

        assert_eq!(
            inclusive_calendar_days("2026-11-01", "2026-11-30"),
            Some(30)
        );
        assert_eq!(inclusive_calendar_days("2026-11-30", "2026-11-30"), Some(1));
        let tz_first = local_tz_offset_minutes();
        let tz_second = local_tz_offset_minutes();
        assert!((-840..=840).contains(&tz_first));
        assert_eq!(tz_first, tz_second);

        let base = Instant::now();
        let mut cache_entry = (base, 540);
        let mut compute_calls = 0usize;
        let cached = refresh_tz_cache_if_expired(
            &mut cache_entry,
            base + Duration::from_secs(30),
            TZ_OFFSET_CACHE_TTL,
            || {
                compute_calls += 1;
                -300
            },
        );
        assert_eq!(cached, 540);
        assert_eq!(compute_calls, 0);

        let refreshed = refresh_tz_cache_if_expired(
            &mut cache_entry,
            base + Duration::from_secs(60),
            TZ_OFFSET_CACHE_TTL,
            || {
                compute_calls += 1;
                -1000
            },
        );
        assert_eq!(refreshed, -840);
        assert_eq!(compute_calls, 1);
    }

    #[test]
    fn session_stale_guard_and_single_day_chart_bar_width_cap_hold() {
        assert!(should_apply_session_response(
            Some("s-2"),
            "s-2",
            Some("s-2"),
            "2026-11-01",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            3,
        ));
        assert!(should_apply_session_response(
            Some("s-2"),
            "s-2",
            Some(""),
            "2026-11-01",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            3,
        ));
        assert!(!should_apply_session_response(
            Some("s-2"),
            "s-1",
            Some("s-1"),
            "2026-11-01",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            3,
        ));
        assert!(!should_apply_session_response(
            Some("s-2"),
            "s-2",
            Some("s-1"),
            "2026-11-01",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            3,
        ));
        assert!(!should_apply_session_response(
            None,
            "s-2",
            None,
            "2026-11-01",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            3,
        ));
        assert!(!should_apply_session_response(
            Some("s-2"),
            "s-2",
            Some("s-2"),
            "2026-11-24",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            3,
        ));
        assert!(!should_apply_session_response(
            Some("s-2"),
            "s-2",
            Some("s-2"),
            "2026-11-01",
            "2026-11-30",
            Some("2026-11-01"),
            Some("2026-11-30"),
            3,
            2,
        ));

        assert_eq!(DAILY_BAR_MAX_WIDTH_PX, 48.0);
        let one_day = vec![UsageBucket {
            key: "2026-11-30".to_string(),
            label: "2026-11-30".to_string(),
            totals: TokenCountsSummary {
                cost_usd: 1.5,
                total_tokens: 1000,
                turns: 1,
                ..Default::default()
            },
        }];
        let palette = ThemePalette::for_mode(ThemeMode::Dark);
        let mut chart = render_daily_bar_chart(
            &one_day,
            ReportChartMetric::Cost,
            None,
            None,
            palette,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(chart.style().display, Some(gpui::Display::Flex));
    }

    #[test]
    fn disabled_budget_never_evaluates_exceeded_and_selected_day_narrows_range() {
        let disabled_over = UsageBudgetEntry {
            budget: UsageBudget {
                id: "b-disabled".to_string(),
                project_id: None,
                period: "daily".to_string(),
                limit_usd: 10.0,
                warn_at_percent: 80,
                enabled: false,
            },
            period_start: Some("2026-12-07".to_string()),
            spent_usd: Some(25.0),
            percent: Some(250.0),
            state: Some("exceeded".to_string()),
        };
        let (spent, pct, label, tone) = evaluate_budget_progress(
            &disabled_over,
            None,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        );
        assert_eq!(spent, 25.0);
        assert_eq!(pct, 250.0);
        assert_eq!(label, "비활성");
        assert_eq!(tone, StatusTone::Idle);

        assert_eq!(
            effective_day_range(Some("2026-11-30"), "2026-11-01", "2026-11-30"),
            ("2026-11-30", "2026-11-30")
        );
        assert_eq!(
            effective_day_range(None, "2026-11-01", "2026-11-30"),
            ("2026-11-01", "2026-11-30")
        );
        assert_eq!(
            effective_day_range(Some("   "), "2026-11-01", "2026-11-30"),
            ("2026-11-01", "2026-11-30")
        );
    }

    #[test]
    fn nullable_cost_label_never_shows_zero_dollars_when_unpriced() {
        assert_eq!(
            format_nullable_cost(None, 0.0, 1, NaraDisplayLang::Ko),
            "미책정"
        );
        assert_eq!(
            format_nullable_cost(None, 0.4, 1, NaraDisplayLang::Ko),
            "미책정 (확인 $0.40)"
        );
        assert_eq!(
            format_nullable_cost(Some(0.4), 0.4, 0, NaraDisplayLang::Ko),
            "$0.40"
        );
        assert_eq!(
            format_nullable_cost(None, 0.0, 1, NaraDisplayLang::En),
            "Unpriced"
        );
        assert_eq!(
            format_nullable_cost(None, 0.4, 1, NaraDisplayLang::En),
            "Unpriced (known $0.40)"
        );
        assert_eq!(
            format_nullable_cost(Some(0.4), 0.4, 0, NaraDisplayLang::En),
            "$0.40"
        );
        assert_eq!(UsageBreakdownDimension::AfRun.as_str(), "af_run");
        assert_eq!(UsageBreakdownDimension::AfTask.as_str(), "af_task");
        assert_eq!(UsageBreakdownDimension::AfRun.label_ko(), "실행");
        assert_eq!(UsageBreakdownDimension::AfTask.label_ko(), "작업");
    }

    #[test]
    fn breakdown_bucket_cost_follows_display_language_when_unpriced() {
        let unpriced_only = UsageBucket {
            key: "anthropic".to_string(),
            label: "anthropic".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 1_200,
                cost_usd: 0.0,
                known_cost_usd: None,
                unpriced_turns: 2,
                turns: 2,
                ..Default::default()
            },
        };
        assert_eq!(
            format_breakdown_bucket_cost(&unpriced_only, NaraDisplayLang::Ko),
            "미책정"
        );
        assert_eq!(
            format_breakdown_bucket_cost(&unpriced_only, NaraDisplayLang::En),
            "Unpriced"
        );

        let mixed = UsageBucket {
            key: "openai".to_string(),
            label: "openai".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 2_400,
                cost_usd: 0.4,
                known_cost_usd: Some(0.4),
                unpriced_turns: 1,
                turns: 3,
                ..Default::default()
            },
        };
        assert_eq!(
            format_breakdown_bucket_cost(&mixed, NaraDisplayLang::Ko),
            "미책정 (확인 $0.40)"
        );
        assert_eq!(
            format_breakdown_bucket_cost(&mixed, NaraDisplayLang::En),
            "Unpriced (known $0.40)"
        );

        let priced = UsageBucket {
            key: "gemini".to_string(),
            label: "gemini".to_string(),
            totals: TokenCountsSummary {
                total_tokens: 500,
                cost_usd: 1.25,
                known_cost_usd: Some(1.25),
                unpriced_turns: 0,
                turns: 1,
                ..Default::default()
            },
        };
        assert_eq!(
            format_breakdown_bucket_cost(&priced, NaraDisplayLang::Ko),
            "$1.25"
        );
        assert_eq!(
            format_breakdown_bucket_cost(&priced, NaraDisplayLang::En),
            "$1.25"
        );
    }

    #[test]
    fn reports_ensure_loaded_respects_ttl_and_same_scope_inflight() {
        let base = Instant::now();
        assert!(should_skip_reports_ensure_loaded(
            true,
            true,
            None,
            REPORTS_CACHE_TTL,
            base,
            false
        ));
        assert!(!should_skip_reports_ensure_loaded(
            false,
            true,
            Some(base),
            REPORTS_CACHE_TTL,
            base,
            true
        ));
        assert!(should_skip_reports_ensure_loaded(
            true,
            false,
            Some(base),
            REPORTS_CACHE_TTL,
            base + Duration::from_secs(29),
            true
        ));
        assert!(!should_skip_reports_ensure_loaded(
            true,
            false,
            Some(base),
            REPORTS_CACHE_TTL,
            base + REPORTS_CACHE_TTL,
            true
        ));
        assert!(!should_skip_reports_ensure_loaded(
            true,
            false,
            Some(base),
            REPORTS_CACHE_TTL,
            base,
            false
        ));
    }

    #[test]
    fn switching_project_filter_clears_previous_project_usage_and_cache_timestamp() {
        let mut selected = Some("proj-a".to_string());
        let mut usage = Some(UsageProjectSummary {
            project_id: "proj-a".to_string(),
            ..Default::default()
        });
        let mut project_gen = 4u64;
        let mut last_loaded_at = Some(Instant::now());

        reset_for_project_change(
            &mut selected,
            &mut usage,
            &mut project_gen,
            &mut last_loaded_at,
            Some("proj-b".to_string()),
        );

        assert_eq!(selected.as_deref(), Some("proj-b"));
        assert!(usage.is_none());
        assert_eq!(project_gen, 5);
        assert!(last_loaded_at.is_none());
    }

    #[test]
    fn kpi_tile_state_distinguishes_loading_failed_empty_and_zero() {
        assert_eq!(
            resolve_kpi_tile_state(true, false, false, "0"),
            PartState::Loading
        );
        assert_eq!(
            resolve_kpi_tile_state(true, false, true, "0"),
            PartState::Idle
        );
        assert_eq!(
            resolve_kpi_tile_state(false, true, false, "0"),
            PartState::Failed
        );
        assert_eq!(
            resolve_kpi_tile_state(false, true, true, "42"),
            PartState::Failed
        );
        assert_eq!(
            resolve_kpi_tile_state(false, false, false, "0"),
            PartState::Empty
        );
        assert_eq!(
            resolve_kpi_tile_state(false, false, true, "—"),
            PartState::Empty
        );
        assert_eq!(
            resolve_kpi_tile_state(false, false, true, ""),
            PartState::Empty
        );
        assert_eq!(
            resolve_kpi_tile_state(false, false, true, "0"),
            PartState::Idle
        );

        let missing: UsageReportResponse = serde_json::from_str("{}").unwrap();
        let zero: UsageReportResponse =
            serde_json::from_str(r#"{"totals":{"turns":0,"totalTokens":0}}"#).unwrap();
        assert_eq!(
            resolve_kpi_tile_state(false, false, missing.has_totals, "0"),
            PartState::Empty
        );
        assert_eq!(
            resolve_kpi_tile_state(false, false, zero.has_totals, "0"),
            PartState::Idle
        );

        assert_eq!(
            kpi_tile_content(PartState::Loading, "$0.00".into(), "일 평균 $0.00".into()),
            (None, None)
        );
        assert_eq!(
            kpi_tile_content(PartState::Empty, "$0.00".into(), "일 평균 $0.00".into()),
            (None, None)
        );
        assert_eq!(
            kpi_tile_content(PartState::Failed, "$0.00".into(), "일 평균 $0.00".into()),
            (None, None)
        );
        assert_eq!(
            kpi_tile_content(PartState::Idle, "0".into(), "7일 기준 집계".into()),
            (Some("0".into()), Some("7일 기준 집계".into()))
        );
    }

    #[test]
    fn stale_settings_load_is_ignored_after_save_succeeds() {
        let mut tracker = SettingsRequestTracker::default();
        let old_load = tracker.next_load();
        let save = tracker.next_save();
        assert_eq!(tracker.classify(old_load, false), (false, true));
        assert_eq!(tracker.classify(save, true), (true, false));
        tracker.on_save_succeeded();
        assert_eq!(tracker.classify(old_load, false), (false, false));
        let fresh_load = tracker.next_load();
        assert_eq!(tracker.classify(fresh_load, false), (false, true));
    }
}
