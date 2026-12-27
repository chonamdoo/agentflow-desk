use crate::theme::{component_size, dim};
use crate::ui_components::nara::NaraDisplayLang;
use crate::ui_components::{render_fill_column, render_fill_column_compact, render_row_between};
use desk_ui_kit::lang_format;
use std::collections::BTreeMap;
use std::sync::{Arc, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    ScheduleCalendarResponse, ScheduleOccurrenceItem, ScheduleRoutineItem, ScheduleUpcomingItem,
};
use gpui::{
    App, Bounds, Context, Div, ElementId, Entity, FocusHandle, Focusable, FontWeight, Hsla,
    InteractiveElement, IntoElement, MouseButton, ParentElement, Pixels, ScrollHandle, Styled,
    Window, div, prelude::*, px, rgb, rgba,
};

use crate::bot_avatars::{render_resolved_bot_avatar, resolve_bot_avatar};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemeMode, ThemePalette, border, danger_pill_colors, nara_layout,
    primary_action_style, radius, space, status_pill, type_scale,
};
use crate::ui_components::render_block_scroll_viewport;

const MS_PER_MINUTE: i64 = 60_000;
const MS_PER_DAY: i64 = 86_400_000;
const WEEK_CARD_VISIBLE_LIMIT: usize = 4;
const MONTH_CHIP_VISIBLE_LIMIT: usize = 2;
const MONTH_ROW_HEIGHT_PX: f32 = dim::legacy::D90;
const WEEKDAY_LABELS: [(&str, &str); 7] = [
    ("월", "Mon"),
    ("화", "Tue"),
    ("수", "Wed"),
    ("목", "Thu"),
    ("금", "Fri"),
    ("토", "Sat"),
    ("일", "Sun"),
];

/// Active calendar granularity in the Schedule view.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ScheduleViewMode {
    Day,
    #[default]
    Week,
    Month,
}

impl ScheduleViewMode {
    pub const ALL: [Self; 3] = [Self::Day, Self::Week, Self::Month];

    pub fn label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Day => lang.text("일간", "Day"),
            Self::Week => lang.text("주간", "Week"),
            Self::Month => lang.text("월간", "Month"),
        }
    }
}

/// Proleptic Gregorian civil calendar date independent of external date crates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl CivilDate {
    pub const fn new(year: i32, month: u8, day: u8) -> Self {
        Self { year, month, day }
    }
}

/// Converts a Gregorian civil date to days since `1970-01-01`.
pub fn days_from_civil(date: CivilDate) -> i64 {
    let mut y = i64::from(date.year);
    let m = i64::from(date.month);
    let d = i64::from(date.day);
    if m <= 2 {
        y -= 1;
    }
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Converts days since `1970-01-01` back into a Gregorian civil date.
pub fn civil_from_days(days_since_epoch: i64) -> CivilDate {
    let z = days_since_epoch + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    if m <= 2 {
        y += 1;
    }
    CivilDate {
        year: y as i32,
        month: m as u8,
        day: d as u8,
    }
}

/// Returns Monday-based weekday index (`0 = Mon .. 6 = Sun`).
pub fn weekday_mon0(date: CivilDate) -> u8 {
    (days_from_civil(date) + 3).rem_euclid(7) as u8
}

/// Returns the Korean short weekday name for a Monday-based weekday index.
pub fn weekday_label(mon0: u8, lang: NaraDisplayLang) -> &'static str {
    let (ko, en) = WEEKDAY_LABELS[(mon0 as usize) % WEEKDAY_LABELS.len()];
    lang.text(ko, en)
}

pub fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

pub fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 30,
    }
}

pub fn add_days(date: CivilDate, delta: i64) -> CivilDate {
    civil_from_days(days_from_civil(date) + delta)
}

pub fn add_months(date: CivilDate, delta_months: i32) -> CivilDate {
    let zero_month = i32::from(date.month.saturating_sub(1));
    let total = date.year * 12 + zero_month + delta_months;
    let year = total.div_euclid(12);
    let month = (total.rem_euclid(12) + 1) as u8;
    let day = date.day.min(days_in_month(year, month));
    CivilDate::new(year, month, day)
}

/// Returns the Monday of the ISO week containing `date`.
pub fn week_start_monday(date: CivilDate) -> CivilDate {
    add_days(date, -i64::from(weekday_mon0(date)))
}

/// Returns Monday-aligned start/end dates and total cell count (35 or 42) covering `date`'s month.
pub fn month_grid_bounds(date: CivilDate) -> (CivilDate, CivilDate, usize) {
    let first = CivilDate::new(date.year, date.month, 1);
    let last = CivilDate::new(date.year, date.month, days_in_month(date.year, date.month));
    let grid_start = week_start_monday(first);
    let trailing = 6 - i64::from(weekday_mon0(last));
    let grid_end = add_days(last, trailing);
    let total_days = (days_from_civil(grid_end) - days_from_civil(grid_start) + 1) as usize;
    (grid_start, grid_end, total_days)
}

/// Converts UTC milliseconds and a signed minutes-east-of-UTC offset into local date and `(hour, minute)`.
pub fn local_date_time_from_utc_ms(utc_ms: i64, tz_offset_minutes: i32) -> (CivilDate, u8, u8) {
    let local_ms = utc_ms.saturating_add(i64::from(tz_offset_minutes) * MS_PER_MINUTE);
    let day_index = local_ms.div_euclid(MS_PER_DAY);
    let ms_of_day = local_ms.rem_euclid(MS_PER_DAY);
    let total_minutes = ms_of_day / MS_PER_MINUTE;
    let hour = (total_minutes / 60) as u8;
    let minute = (total_minutes % 60) as u8;
    (civil_from_days(day_index), hour, minute)
}

/// Returns the UTC millisecond timestamp corresponding to local midnight (`00:00`) on `date`.
pub fn utc_ms_for_local_midnight(date: CivilDate, tz_offset_minutes: i32) -> i64 {
    days_from_civil(date)
        .saturating_mul(MS_PER_DAY)
        .saturating_sub(i64::from(tz_offset_minutes) * MS_PER_MINUTE)
}

/// Advances or rewinds an anchor date by one calendar unit of `mode`.
pub fn step_anchor(mode: ScheduleViewMode, anchor: CivilDate, direction: i32) -> CivilDate {
    match mode {
        ScheduleViewMode::Day => add_days(anchor, i64::from(direction)),
        ScheduleViewMode::Week => add_days(anchor, i64::from(direction) * 7),
        ScheduleViewMode::Month => add_months(anchor, direction),
    }
}

/// Computes the half-open `[start_ms, end_ms]` UTC millisecond query window for the active calendar view.
pub fn visible_range_utc_ms(
    mode: ScheduleViewMode,
    anchor: CivilDate,
    tz_offset_minutes: i32,
) -> (i64, i64) {
    let (start_date, end_exclusive) = match mode {
        ScheduleViewMode::Day => (anchor, add_days(anchor, 1)),
        ScheduleViewMode::Week => {
            let start = week_start_monday(anchor);
            (start, add_days(start, 7))
        }
        ScheduleViewMode::Month => {
            let (start, end_inclusive, _) = month_grid_bounds(anchor);
            (start, add_days(end_inclusive, 1))
        }
    };
    (
        utc_ms_for_local_midnight(start_date, tz_offset_minutes),
        utc_ms_for_local_midnight(end_exclusive, tz_offset_minutes),
    )
}

/// Formats the Korean top-bar range heading for Day, Week, or Month mode.
pub fn format_range_heading(
    mode: ScheduleViewMode,
    anchor: CivilDate,
    lang: NaraDisplayLang,
) -> String {
    match mode {
        ScheduleViewMode::Day => lang_format!(
            lang,
            "{}년 {}월 {}일 ({})",
            "{}-{:02}-{:02} ({})",
            anchor.year,
            anchor.month,
            anchor.day,
            weekday_label(weekday_mon0(anchor), lang)
        ),
        ScheduleViewMode::Week => {
            let start = week_start_monday(anchor);
            let end = add_days(start, 6);
            if start.year == end.year {
                lang_format!(
                    lang,
                    "{}년 {}월 {}일 – {}월 {}일",
                    "{}-{:02}-{:02} – {:02}-{:02}",
                    start.year,
                    start.month,
                    start.day,
                    end.month,
                    end.day
                )
            } else {
                lang_format!(
                    lang,
                    "{}년 {}월 {}일 – {}년 {}월 {}일",
                    "{}-{:02}-{:02} – {}-{:02}-{:02}",
                    start.year,
                    start.month,
                    start.day,
                    end.year,
                    end.month,
                    end.day
                )
            }
        }
        ScheduleViewMode::Month => {
            lang_format!(lang, "{}년 {}월", "{}-{:02}", anchor.year, anchor.month)
        }
    }
}

/// Formats a UTC millisecond timestamp as local `HH:MM`.
pub fn format_local_hhmm(utc_ms: i64, tz_offset_minutes: i32) -> String {
    let (_, hh, mm) = local_date_time_from_utc_ms(utc_ms, tz_offset_minutes);
    format!("{hh:02}:{mm:02}")
}

/// Formats an upcoming schedule timestamp relative to `today` in natural Korean.
pub fn format_upcoming_time(
    utc_ms: i64,
    today: CivilDate,
    tz_offset_minutes: i32,
    lang: NaraDisplayLang,
) -> String {
    let (date, hh, mm) = local_date_time_from_utc_ms(utc_ms, tz_offset_minutes);
    if date == today {
        lang_format!(lang, "오늘 {hh:02}:{mm:02}", "Today {hh:02}:{mm:02}")
    } else if date == add_days(today, 1) {
        lang_format!(lang, "내일 {hh:02}:{mm:02}", "Tomorrow {hh:02}:{mm:02}")
    } else {
        lang_format!(
            lang,
            "{}월 {}일 ({}) {hh:02}:{mm:02}",
            "{:02}-{:02} ({}) {hh:02}:{mm:02}",
            date.month,
            date.day,
            weekday_label(weekday_mon0(date), lang)
        )
    }
}

/// Splits a day's occurrences into visible cards and the overflow count for `+N개 더 보기`.
pub fn slice_day_overflow<T>(items: &[T], limit: usize) -> (&[T], usize) {
    if items.len() <= limit {
        (items, 0)
    } else {
        (&items[..limit], items.len() - limit)
    }
}

/// Maps wire occurrence status strings to glyph, Korean label, and ADR-0008 status tone.
pub fn occurrence_status_spec(
    status: &str,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    match status.trim().to_ascii_lowercase().as_str() {
        "completed" | "done" | "succeeded" => ("✓", lang.text("완료", "Done"), StatusTone::Done),
        "running" | "active" => ("●", lang.text("실행 중", "Running"), StatusTone::Running),
        "failed" | "error" => ("✕", lang.text("실패", "Failed"), StatusTone::Failed),
        "paused" => ("⏸", lang.text("일시정지", "Paused"), StatusTone::Failed),
        _ => ("◷", lang.text("예정", "Scheduled"), StatusTone::Needs),
    }
}

/// Parses signed `±HHMM` output (such as `"+0900"` or `"-0700"`) into minutes east of UTC.
pub fn parse_utc_offset_hhmm(raw: &str) -> Option<i32> {
    let trimmed = raw.trim();
    if trimmed.len() != 5 || !trimmed.as_bytes()[1..].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let sign = match trimmed.as_bytes()[0] {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let hours: i32 = trimmed[1..3].parse().ok()?;
    let minutes: i32 = trimmed[3..5].parse().ok()?;
    if hours > 14 || minutes >= 60 || (hours == 14 && minutes > 0) {
        return None;
    }
    Some(sign * (hours * 60 + minutes))
}

fn device_offset() -> Option<i32> {
    static OFFSET: OnceLock<Option<i32>> = OnceLock::new();
    *OFFSET.get_or_init(|| {
        std::process::Command::new("date")
            .arg("+%z")
            .output()
            .ok()
            .filter(|out| out.status.success())
            .and_then(|out| String::from_utf8(out.stdout).ok())
            .and_then(|s| parse_utc_offset_hhmm(&s))
    })
}

fn time_basis(minutes: i32, detected: bool, lang: NaraDisplayLang) -> String {
    let sign = if minutes < 0 { "-" } else { "+" };
    let offset = minutes.unsigned_abs();
    let basis = if detected {
        lang.text("이 기기의 시간", "this device's time")
    } else {
        lang.text(
            "기기 시간을 확인할 수 없어 기본 시간",
            "default time because the device time zone is unavailable",
        )
    };
    lang_format!(
        lang,
        "{basis}(UTC{sign}{:02}:{:02})으로 표시합니다. 예약의 원래 시간대는 편집에서 확인하세요.",
        "Shown in {basis} (UTC{sign}{:02}:{:02}). Open Edit to see the schedule's own time zone.",
        offset / 60,
        offset % 60
    )
}

fn current_utc_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Callback hooks connecting `SchedulePane` user actions to backend commands and modals.
#[derive(Clone)]
pub struct SchedulePaneCallbacks {
    pub on_reload_range: Arc<dyn Fn(u64, i64, i64, i32) + Send + Sync>,
    pub on_new_schedule: Arc<dyn Fn() + Send + Sync>,
    pub on_edit_routine: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_run_routine: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_toggle_pause: Arc<dyn Fn(String, String, bool) + Send + Sync>,
    pub on_delete_routine: Arc<dyn Fn(String, String) + Send + Sync>,
    pub on_open_bot: Arc<dyn Fn(String) + Send + Sync>,
    pub on_open_automations: Arc<dyn Fn() + Send + Sync>,
}

/// Returns true only when an async calendar response matches the latest issued request generation.
pub fn should_apply_calendar_response(current_gen: u64, response_gen: u64) -> bool {
    current_gen != 0 && current_gen == response_gen
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CalendarAvailability {
    Loading,
    Failed,
    Ready,
}

impl CalendarAvailability {
    pub fn resolve(
        loading: bool,
        load_failed: bool,
        loaded_window: Option<(i64, i64, i32)>,
        current_window: (i64, i64, i32),
    ) -> Self {
        if load_failed && !loading {
            return Self::Failed;
        }
        let (start_ms, end_ms, tz) = current_window;
        let covered = loaded_window.is_some_and(|(loaded_start, loaded_end, loaded_tz)| {
            loaded_tz == tz && loaded_start <= start_ms && end_ms <= loaded_end
        });
        if covered { Self::Ready } else { Self::Loading }
    }

    fn empty_cell_label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Loading => lang.text("불러오는 중", "Loading"),
            Self::Failed => lang.text("불러오지 못함", "Couldn't load"),
            Self::Ready => lang.text("일정 없음", "Nothing scheduled"),
        }
    }

    fn empty_day_label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Loading => lang.text("일정을 불러오는 중...", "Loading schedule…"),
            Self::Failed => lang.text(
                "이 날짜의 일정을 불러오지 못했습니다.",
                "Couldn't load the schedule for this date.",
            ),
            Self::Ready => lang.text(
                "이 날짜에 예정되거나 실행된 스케줄이 없습니다.",
                "Nothing is scheduled or has run on this date.",
            ),
        }
    }

    fn empty_upcoming_label(self, lang: NaraDisplayLang) -> &'static str {
        match self {
            Self::Loading => lang.text("일정을 불러오는 중...", "Loading schedule…"),
            Self::Failed => lang.text(
                "예정된 실행을 불러오지 못했습니다.",
                "Couldn't load upcoming runs.",
            ),
            Self::Ready => lang.text("예정된 다음 실행이 없습니다.", "No upcoming runs."),
        }
    }
}

/// Interactive AgentFlow Schedule Calendar supporting Day/Week/Month views and Upcoming runs.
pub struct SchedulePane {
    pub focus_handle: FocusHandle,
    pub display_lang: NaraDisplayLang,
    theme_mode: ThemeMode,
    view_mode: ScheduleViewMode,
    anchor_date: CivilDate,
    today: CivilDate,
    tz_offset_minutes: i32,
    offset_detected: bool,
    time_help: bool,
    time_trigger: FocusHandle,
    time_close: FocusHandle,
    request_gen: u64,
    loading: bool,
    load_failed: bool,
    loaded_window: Option<(i64, i64, i32)>,
    error_message: Option<String>,
    has_bots: bool,
    routines: Vec<ScheduleRoutineItem>,
    occurrences: Vec<ScheduleOccurrenceItem>,
    upcoming: Vec<ScheduleUpcomingItem>,
    pending_delete_routine: Option<(String, String)>,
    calendar_scroll: ScrollHandle,
    week_col_scrolls: [ScrollHandle; 7],
    upcoming_scroll: ScrollHandle,
    container_width_px: f32,
    callbacks: SchedulePaneCallbacks,
    pub layout_probe: Option<crate::bots_pane::LayoutProbe>,
}

impl SchedulePane {
    pub fn new(cx: &mut Context<Self>, callbacks: SchedulePaneCallbacks) -> Self {
        let offset = device_offset();
        let tz_offset_minutes = offset.unwrap_or(540);
        let (today, _, _) = local_date_time_from_utc_ms(current_utc_ms(), tz_offset_minutes);
        Self {
            focus_handle: cx.focus_handle(),
            display_lang: NaraDisplayLang::Ko,
            theme_mode: ThemeMode::Dark,
            view_mode: ScheduleViewMode::Week,
            anchor_date: today,
            today,
            tz_offset_minutes,
            offset_detected: offset.is_some(),
            time_help: false,
            time_trigger: cx.focus_handle().tab_stop(true),
            time_close: cx.focus_handle().tab_stop(true),
            request_gen: 0,
            loading: false,
            load_failed: false,
            loaded_window: None,
            error_message: None,
            has_bots: false,
            routines: Vec::new(),
            occurrences: Vec::new(),
            upcoming: Vec::new(),
            pending_delete_routine: None,
            calendar_scroll: ScrollHandle::new(),
            week_col_scrolls: std::array::from_fn(|_| ScrollHandle::new()),
            upcoming_scroll: ScrollHandle::new(),
            container_width_px: 0.0,
            callbacks,
            layout_probe: None,
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn set_has_bots(&mut self, has_bots: bool, cx: &mut Context<Self>) {
        if self.has_bots != has_bots {
            self.has_bots = has_bots;
            cx.notify();
        }
    }

    pub fn set_error(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        if self.error_message != error {
            self.error_message = error;
            cx.notify();
        }
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn seed_preview_calendar(
        &mut self,
        today: CivilDate,
        anchor_date: CivilDate,
        tz_offset_minutes: i32,
        view_mode: ScheduleViewMode,
        resp: ScheduleCalendarResponse,
        cx: &mut Context<Self>,
    ) {
        self.today = today;
        self.anchor_date = anchor_date;
        self.tz_offset_minutes = tz_offset_minutes;
        self.view_mode = view_mode;
        self.offset_detected = true;
        self.routines = resp.routines;
        self.occurrences = resp.occurrences;
        self.upcoming = resp.upcoming;
        self.loading = false;
        self.load_failed = false;
        self.loaded_window = Some(self.current_query_window());
        cx.notify();
    }

    #[cfg(feature = "gallery")]
    pub(crate) fn seed_preview_load_failure(&mut self, error: String, cx: &mut Context<Self>) {
        self.loading = false;
        self.load_failed = true;
        self.loaded_window = None;
        self.error_message = Some(error);
        cx.notify();
    }

    pub fn availability(&self) -> CalendarAvailability {
        CalendarAvailability::resolve(
            self.loading,
            self.load_failed,
            self.loaded_window,
            self.current_query_window(),
        )
    }

    pub fn has_schedules(&self) -> bool {
        !self.routines.is_empty() || !self.upcoming.is_empty()
    }

    pub fn reset_connection(&mut self, cx: &mut Context<Self>) {
        self.request_gen = self.request_gen.wrapping_add(1).max(1);
        self.loading = false;
        self.load_failed = false;
        self.loaded_window = None;
        self.error_message = None;
        self.routines.clear();
        self.occurrences.clear();
        self.upcoming.clear();
        self.pending_delete_routine = None;
        cx.notify();
    }

    fn is_pending_delete(&self, bot_id: &str, routine_id: &str) -> bool {
        self.pending_delete_routine
            .as_ref()
            .is_some_and(|(b, r)| b == bot_id && r == routine_id)
    }

    fn arm_delete_routine(&mut self, bot_id: String, routine_id: String, cx: &mut Context<Self>) {
        self.pending_delete_routine = Some((bot_id, routine_id));
        cx.notify();
    }

    fn cancel_delete_routine(&mut self, cx: &mut Context<Self>) {
        if self.pending_delete_routine.take().is_some() {
            cx.notify();
        }
    }

    fn confirm_delete_routine(
        &mut self,
        bot_id: String,
        routine_id: String,
        cx: &mut Context<Self>,
    ) {
        self.pending_delete_routine = None;
        (self.callbacks.on_delete_routine)(bot_id, routine_id);
        cx.notify();
    }

    pub fn current_query_window(&self) -> (i64, i64, i32) {
        let (start_ms, end_ms) =
            visible_range_utc_ms(self.view_mode, self.anchor_date, self.tz_offset_minutes);
        (start_ms, end_ms, self.tz_offset_minutes)
    }

    pub fn reload_current_range(&mut self, cx: &mut Context<Self>) {
        let (today, _, _) = local_date_time_from_utc_ms(current_utc_ms(), self.tz_offset_minutes);
        self.today = today;
        self.request_gen = self.request_gen.wrapping_add(1).max(1);
        self.loading = true;
        self.error_message = None;
        let (start_ms, end_ms, tz_offset) = self.current_query_window();
        (self.callbacks.on_reload_range)(self.request_gen, start_ms, end_ms, tz_offset);
        cx.notify();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn is_loading(&self) -> bool {
        self.loading
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn loaded_window_value(&self) -> Option<(i64, i64, i32)> {
        self.loaded_window
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn has_load_failed(&self) -> bool {
        self.load_failed
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(crate) fn upcoming_count(&self) -> usize {
        self.upcoming.len()
    }

    pub fn apply_calendar_result(
        &mut self,
        request_gen: u64,
        result: Result<ScheduleCalendarResponse, String>,
        cx: &mut Context<Self>,
    ) {
        if !should_apply_calendar_response(self.request_gen, request_gen) {
            return;
        }
        self.loading = false;
        match result {
            Ok(resp) => {
                self.load_failed = false;
                self.loaded_window = Some(self.current_query_window());
                self.error_message = None;
                self.routines = resp.routines;
                self.occurrences = resp.occurrences;
                self.upcoming = resp.upcoming;
            }
            Err(err) => {
                self.load_failed = true;
                self.error_message = Some(err);
            }
        }
        cx.notify();
    }

    pub(crate) fn set_view_mode(&mut self, mode: ScheduleViewMode, cx: &mut Context<Self>) {
        if self.view_mode != mode {
            self.view_mode = mode;
            self.reload_current_range(cx);
        }
    }

    fn open_day(&mut self, date: CivilDate, cx: &mut Context<Self>) {
        self.view_mode = ScheduleViewMode::Day;
        self.anchor_date = date;
        self.reload_current_range(cx);
    }

    fn step_range(&mut self, direction: i32, cx: &mut Context<Self>) {
        self.anchor_date = step_anchor(self.view_mode, self.anchor_date, direction);
        self.reload_current_range(cx);
    }

    fn jump_today(&mut self, cx: &mut Context<Self>) {
        let (today, _, _) = local_date_time_from_utc_ms(current_utc_ms(), self.tz_offset_minutes);
        self.today = today;
        self.anchor_date = today;
        self.reload_current_range(cx);
    }

    fn is_routine_paused(&self, bot_id: &str, routine_id: &str) -> bool {
        self.routines
            .iter()
            .find(|r| r.bot_id == bot_id && r.routine_id == routine_id)
            .is_some_and(|r| r.paused || r.state.eq_ignore_ascii_case("paused"))
    }

    fn group_occurrences_by_date(&self) -> BTreeMap<CivilDate, Vec<ScheduleOccurrenceItem>> {
        let mut map: BTreeMap<CivilDate, Vec<ScheduleOccurrenceItem>> = BTreeMap::new();
        for item in &self.occurrences {
            let (date, _, _) =
                local_date_time_from_utc_ms(item.scheduled_at_ms, self.tz_offset_minutes);
            map.entry(date).or_default().push(item.clone());
        }
        for entries in map.values_mut() {
            entries.sort_by(|a, b| {
                a.scheduled_at_ms
                    .cmp(&b.scheduled_at_ms)
                    .then_with(|| a.title.cmp(&b.title))
            });
        }
        map
    }

    fn close_time_help(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.time_help = false;
        self.time_trigger.focus(window);
        cx.notify();
    }

    fn render_top_bar(&self, palette: &'static ThemePalette, cx: &mut Context<Self>) -> Div {
        let lang = self.display_lang;
        let heading = format_range_heading(self.view_mode, self.anchor_date, lang);
        let hint = if self.offset_detected {
            lang.text(
                "이 기기의 시간으로 표시합니다.",
                "Shown in this device's time.",
            )
        } else {
            lang.text("기본 시간으로 표시합니다.", "Shown in default time.")
        };
        let (cta_bg, cta_fg) = primary_action_style(palette, true);
        let on_new = self.callbacks.on_new_schedule.clone();
        let on_automations = self.callbacks.on_open_automations.clone();

        let mut mode_switcher = div()
            .flex()
            .items_center()
            .gap(px(space::S0_5U))
            .p(px(space::S0_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line));

        for (ix, mode) in ScheduleViewMode::ALL.into_iter().enumerate() {
            let active = self.view_mode == mode;
            mode_switcher = mode_switcher.child(
                div()
                    .id(("schedule-mode-btn", ix))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::SM))
                    .bg(if active {
                        rgb(palette.surface_card)
                    } else {
                        rgb(palette.s2)
                    })
                    .when(!active, |d| d.hover(|s| s.bg(rgb(palette.s3))))
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::XS2))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.set_view_mode(mode, cx);
                    }))
                    .child(mode.label(lang)),
            );
        }

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S5U))
            .py(px(space::legacy::PX11))
            .bg(rgb(palette.surface_card))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S2_5U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S3U))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .child(
                                div()
                                    .id("schedule-nav-prev")
                                    .px(px(space::legacy::PX9))
                                    .h(px(component_size::CONTROL_SM))
                                    .rounded_l(px(radius::MD))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.step_range(-1, cx);
                                    }))
                                    .child("‹"),
                            )
                            .child(
                                div()
                                    .id("schedule-nav-today")
                                    .px(px(space::S2_5U))
                                    .h(px(component_size::CONTROL_SM))
                                    .border_x_1()
                                    .border_color(rgba(palette.line))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .whitespace_nowrap()
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.jump_today(cx);
                                    }))
                                    .child(lang.text("오늘", "Today")),
                            )
                            .child(
                                div()
                                    .id("schedule-nav-next")
                                    .px(px(space::legacy::PX9))
                                    .h(px(component_size::CONTROL_SM))
                                    .rounded_r(px(radius::MD))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .text_size(px(type_scale::UI))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg2))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.step_range(1, cx);
                                    }))
                                    .child("›"),
                            ),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .max_w_full()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(heading),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("schedule-time-help")
                            .track_focus(&self.time_trigger)
                            .cursor_pointer()
                            .tooltip(crate::ui_components::build_room_hint_tooltip(hint, palette))
                            .size(px(space::S8U))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded_full()
                            .hover(|s| s.bg(rgb(palette.s2)))
                            .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                            .text_size(px(type_scale::MESSAGE))
                            .text_color(rgb(palette.fg2))
                            .child("ⓘ")
                            .on_key_down(cx.listener(
                                |this, event: &gpui::KeyDownEvent, window, cx| {
                                    match event.keystroke.key.as_str() {
                                        "enter" | "space" => this.time_help = !this.time_help,
                                        _ => return,
                                    }
                                    window.prevent_default();
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            ))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.time_trigger.focus(window);
                                this.time_help = !this.time_help;
                                cx.notify();
                            })),
                    )
                    .child(mode_switcher)
                    .child(
                        div()
                            .id("schedule-open-automations-btn")
                            .h(px(space::legacy::PX30))
                            .px(px(space::S2_5U))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .flex()
                            .items_center()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_automations();
                            })
                            .child(lang.text("자동화 관리 →", "Manage automations →")),
                    )
                    .child(
                        div()
                            .id("schedule-new-btn")
                            .h(px(space::legacy::PX30))
                            .px(px(space::legacy::PX11))
                            .rounded(px(radius::MD))
                            .bg(cta_bg)
                            .text_color(cta_fg)
                            .flex()
                            .items_center()
                            .gap(px(space::legacy::PX5))
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_new();
                            })
                            .child(icon_svg(IconName::Plus, 12.0, Hsla::from(cta_fg)))
                            .child(lang.text("새 스케줄", "New schedule")),
                    ),
            )
    }

    fn render_week_view(
        &self,
        grouped: &BTreeMap<CivilDate, Vec<ScheduleOccurrenceItem>>,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let week_start = week_start_monday(self.anchor_date);
        let availability = self.availability();
        let mut grid = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .gap(px(space::S2U))
            .when_some(self.layout_probe.clone(), |el, probe| {
                el.on_children_prepainted(move |children, _, _| {
                    if let Ok(mut map) = probe.lock()
                        && let Some(b) = children.first().copied()
                    {
                        map.insert("schedule-week-col-0", b);
                    }
                })
            });

        for col_ix in 0..7usize {
            let col_date = add_days(week_start, col_ix as i64);
            let is_today = col_date == self.today;
            let day_items = grouped.get(&col_date).map(Vec::as_slice).unwrap_or(&[]);
            let (visible, overflow) = slice_day_overflow(day_items, WEEK_CARD_VISIBLE_LIMIT);

            let mut cards_col = div()
                .w_full()
                .min_w_0()
                .p(px(space::legacy::PX7))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U));

            if visible.is_empty() {
                cards_col = cards_col.child(
                    div()
                        .pt(px(space::S2U))
                        .px(px(space::S1U))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg4))
                        .child(availability.empty_cell_label(lang)),
                );
            } else {
                for (item_ix, occ) in visible.iter().enumerate() {
                    let (glyph, _, tone) = occurrence_status_spec(&occ.status, lang);
                    let time_str = format_local_hhmm(occ.scheduled_at_ms, self.tz_offset_minutes);
                    let avatar = resolve_bot_avatar(
                        occ.bot_avatar_key.as_deref(),
                        &occ.bot_id,
                        palette.agents.len(),
                    );
                    let edit_cb = self.callbacks.on_edit_routine.clone();
                    let bot_id = occ.bot_id.clone();
                    let routine_id = occ.routine_id.clone();

                    cards_col = cards_col.child(
                        div()
                            .id(("schedule-week-card", col_ix * 100 + item_ix))
                            .w_full()
                            .p(px(space::legacy::PX7))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1U))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                edit_cb(bot_id.clone(), routine_id.clone());
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .flex()
                                            .items_center()
                                            .gap(px(space::S1U))
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(px(type_scale::legacy::T10_5))
                                                    .text_color(rgb(palette.tone_hex(tone)))
                                                    .child(glyph),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .truncate()
                                                    .font_family(MONO_FONT_FAMILY)
                                                    .text_size(px(type_scale::legacy::T10_5))
                                                    .text_color(rgb(palette.fg3))
                                                    .child(time_str),
                                            ),
                                    )
                                    .child(div().flex_shrink_0().child(
                                        render_resolved_bot_avatar(
                                            &avatar, palette, None, 16.0, palette.s2,
                                        ),
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(type_scale::legacy::T11_5))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(palette.fg))
                                    .child(occ.title.clone()),
                            ),
                    );
                }

                if overflow > 0 {
                    cards_col = cards_col.child(
                        div()
                            .id(("schedule-week-more", col_ix))
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::S1U))
                            .rounded(px(radius::SM))
                            .bg(palette.tint_bg(palette.ember))
                            .border_1()
                            .border_color(palette.tint_border(palette.ember))
                            .text_size(px(type_scale::legacy::T10_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.ember))
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.open_day(col_date, cx);
                            }))
                            .child(lang_format!(
                                lang,
                                "+{overflow}개 더 보기",
                                "+{overflow} more"
                            )),
                    );
                }
            }

            let col = div()
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_hidden()
                .rounded(px(radius::LG))
                .bg(rgb(palette.surface_card))
                .border_1()
                .border_color(if is_today {
                    palette.tint_border(palette.ember)
                } else {
                    rgba(palette.border_subtle)
                })
                .flex()
                .flex_col()
                .child(
                    div()
                        .id(("schedule-week-head", col_ix))
                        .w_full()
                        .px(px(space::S2_5U))
                        .py(px(space::legacy::PX9))
                        .border_b_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S1U))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .rounded_t(px(radius::LG))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.open_day(col_date, cx);
                        }))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .items_center()
                                .gap(px(space::S1U))
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if is_today {
                                            rgb(palette.ember)
                                        } else {
                                            rgb(palette.fg3)
                                        })
                                        .child(weekday_label(col_ix as u8, lang)),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .px(px(space::legacy::PX5))
                                        .py(px(space::legacy::PX1))
                                        .rounded(px(radius::PILL))
                                        .bg(if is_today {
                                            palette.tint_bg(palette.ember)
                                        } else {
                                            rgb(palette.surface_card)
                                        })
                                        .text_size(px(type_scale::UI))
                                        .font_weight(if is_today {
                                            FontWeight::BOLD
                                        } else {
                                            FontWeight::SEMIBOLD
                                        })
                                        .text_color(if is_today {
                                            rgb(palette.ember)
                                        } else {
                                            rgb(palette.fg)
                                        })
                                        .child(format!("{}", col_date.day)),
                                ),
                        )
                        .when(!day_items.is_empty(), |d| {
                            d.child(
                                div()
                                    .flex_shrink_0()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg4))
                                    .child(format!("{}", day_items.len())),
                            )
                        }),
                )
                .child(render_block_scroll_viewport(
                    ("schedule-week-col-scroll", col_ix),
                    &self.week_col_scrolls[col_ix],
                    cards_col,
                ));

            grid = grid.child(col);
        }

        grid
    }

    fn render_day_view(
        &self,
        grouped: &BTreeMap<CivilDate, Vec<ScheduleOccurrenceItem>>,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let day_items = grouped
            .get(&self.anchor_date)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let mut body_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .pb(px(space::S3U));

        if day_items.is_empty() {
            let on_new = self.callbacks.on_new_schedule.clone();
            let (cta_bg, cta_fg) = primary_action_style(palette, true);
            let availability = self.availability();
            let has_bots = self.has_bots;
            body_col = body_col.child(
                div()
                    .w_full()
                    .p(px(space::legacy::PX28))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.surface_card))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(space::S2_5U))
                    .child(icon_svg(
                        IconName::Calendar,
                        22.0,
                        Hsla::from(rgb(palette.fg3)),
                    ))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child(availability.empty_day_label(lang)),
                    )
                    .when(availability == CalendarAvailability::Ready, move |card| {
                        card.child(
                            div()
                                .id("schedule-day-empty-cta")
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::MD))
                                .bg(cta_bg)
                                .text_color(cta_fg)
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .cursor_pointer()
                                .on_click(move |_, _, _| {
                                    on_new();
                                })
                                .child(if has_bots {
                                    lang.text("+ 새 스케줄 만들기", "+ New schedule")
                                } else {
                                    lang.text("+ 봇 만들기", "+ New bot")
                                }),
                        )
                    }),
            );
        } else {
            for (ix, occ) in day_items.iter().enumerate() {
                let (glyph, status_label, tone) = occurrence_status_spec(&occ.status, lang);
                let time_str = format_local_hhmm(occ.scheduled_at_ms, self.tz_offset_minutes);
                let is_paused = self.is_routine_paused(&occ.bot_id, &occ.routine_id);
                let avatar = resolve_bot_avatar(
                    occ.bot_avatar_key.as_deref(),
                    &occ.bot_id,
                    palette.agents.len(),
                );
                let run_cb = self.callbacks.on_run_routine.clone();
                let run_bot = occ.bot_id.clone();
                let run_rt = occ.routine_id.clone();

                let pause_cb = self.callbacks.on_toggle_pause.clone();
                let pause_bot = occ.bot_id.clone();
                let pause_rt = occ.routine_id.clone();

                let edit_cb = self.callbacks.on_edit_routine.clone();
                let edit_bot = occ.bot_id.clone();
                let edit_rt = occ.routine_id.clone();

                let del_armed = self.is_pending_delete(&occ.bot_id, &occ.routine_id);
                let del_bot = occ.bot_id.clone();
                let del_rt = occ.routine_id.clone();
                let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

                let open_bot_cb = self.callbacks.on_open_bot.clone();
                let open_bot_id = occ.bot_id.clone();

                let meta_line = if occ.schedule_summary.trim().is_empty() {
                    occ.bot_name.clone()
                } else {
                    format!("{} · {}", occ.bot_name, occ.schedule_summary)
                };

                body_col = body_col.child(
                    div()
                        .id(("schedule-day-row", ix))
                        .w_full()
                        .p(px(space::S3U))
                        .rounded(px(radius::LG))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(rgba(palette.border_subtle))
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2_5U))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap(px(space::S3U))
                                .child(
                                    div()
                                        .w(px(space::legacy::PX46))
                                        .flex_shrink_0()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::legacy::T13))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(time_str),
                                )
                                .child(
                                    div()
                                        .id(("schedule-day-bot", ix))
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            open_bot_cb(open_bot_id.clone());
                                        })
                                        .child(render_resolved_bot_avatar(
                                            &avatar,
                                            palette,
                                            None,
                                            24.0,
                                            palette.surface_card,
                                        )),
                                )
                                .child(
                                    render_fill_column_compact()
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(type_scale::UI))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.fg))
                                                .child(occ.title.clone()),
                                        )
                                        .child(
                                            div()
                                                .truncate()
                                                .text_size(px(type_scale::XS2))
                                                .text_color(rgb(palette.fg3))
                                                .child(meta_line),
                                        ),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_wrap()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(status_pill(palette, glyph, status_label, tone))
                                .child(
                                    div()
                                        .id(("schedule-day-run", ix))
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1U))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            run_cb(run_bot.clone(), run_rt.clone());
                                        })
                                        .child(icon_svg(
                                            IconName::Play,
                                            11.0,
                                            Hsla::from(rgb(palette.fg2)),
                                        ))
                                        .child(lang.text("지금 실행", "Run now")),
                                )
                                .child(
                                    div()
                                        .id(("schedule-day-pause", ix))
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1U))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg2))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            pause_cb(
                                                pause_bot.clone(),
                                                pause_rt.clone(),
                                                !is_paused,
                                            );
                                        })
                                        .child(icon_svg(
                                            if is_paused {
                                                IconName::Play
                                            } else {
                                                IconName::Pause
                                            },
                                            11.0,
                                            Hsla::from(rgb(palette.fg3)),
                                        ))
                                        .child(if is_paused {
                                            lang.text("재개", "Resume")
                                        } else {
                                            lang.text("일시정지", "Pause")
                                        }),
                                )
                                .child(
                                    div()
                                        .id(("schedule-day-edit", ix))
                                        .px(px(space::S2U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1U))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg2))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(move |_, _, _| {
                                            edit_cb(edit_bot.clone(), edit_rt.clone());
                                        })
                                        .child(icon_svg(
                                            IconName::Pencil,
                                            11.0,
                                            Hsla::from(rgb(palette.fg3)),
                                        ))
                                        .child(lang.text("편집", "Edit")),
                                )
                                .when(!del_armed, |d| {
                                    let arm_bot = del_bot.clone();
                                    let arm_rt = del_rt.clone();
                                    d.child(
                                        div()
                                            .id(("schedule-day-delete", ix))
                                            .px(px(space::S2U))
                                            .py(px(space::S1U))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .hover(|s| s.bg(danger_bg))
                                            .border_1()
                                            .border_color(rgba(palette.line2))
                                            .flex()
                                            .items_center()
                                            .gap(px(space::S1U))
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(danger_fg)
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.arm_delete_routine(
                                                    arm_bot.clone(),
                                                    arm_rt.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(icon_svg(
                                                IconName::Trash,
                                                11.0,
                                                Hsla::from(danger_fg),
                                            ))
                                            .child(lang.text("삭제", "Delete")),
                                    )
                                })
                                .when(del_armed, |d| {
                                    let confirm_bot = del_bot.clone();
                                    let confirm_rt = del_rt.clone();
                                    d.child(
                                        div()
                                            .id(("schedule-day-delete-confirm", ix))
                                            .px(px(space::S2U))
                                            .py(px(space::S1U))
                                            .rounded(px(radius::SM))
                                            .bg(danger_bg)
                                            .border_1()
                                            .border_color(danger_border)
                                            .text_size(px(type_scale::XS2))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(danger_fg)
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.confirm_delete_routine(
                                                    confirm_bot.clone(),
                                                    confirm_rt.clone(),
                                                    cx,
                                                );
                                            }))
                                            .child(lang.text("삭제 확인", "Confirm delete")),
                                    )
                                    .child(
                                        div()
                                            .id(("schedule-day-delete-cancel", ix))
                                            .px(px(space::legacy::PX7))
                                            .py(px(space::S1U))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s2))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg3))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.cancel_delete_routine(cx);
                                            }))
                                            .child(lang.text("취소", "Cancel")),
                                    )
                                }),
                        ),
                );
            }
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(render_block_scroll_viewport(
                "schedule-day-scroll",
                &self.calendar_scroll,
                body_col,
            ))
    }

    fn render_month_view(
        &self,
        grouped: &BTreeMap<CivilDate, Vec<ScheduleOccurrenceItem>>,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let (grid_start, _, total_days) = month_grid_bounds(self.anchor_date);
        let week_count = total_days / 7;

        let mut header_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .gap(px(space::S1_5U))
            .pb(px(space::S1_5U));
        for (ko, en) in WEEKDAY_LABELS {
            let label = lang.text(ko, en);
            header_row = header_row.child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .px(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child(label),
            );
        }

        let mut weeks_col = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1_5U))
            .pb(px(space::S2U));

        for week_ix in 0..week_count {
            let mut row = div()
                .h(px(MONTH_ROW_HEIGHT_PX))
                .flex_shrink_0()
                .w_full()
                .flex()
                .gap(px(space::S1_5U));

            for day_ix in 0..7usize {
                let cell_ix = week_ix * 7 + day_ix;
                let cell_date = add_days(grid_start, cell_ix as i64);
                let in_month = cell_date.month == self.anchor_date.month
                    && cell_date.year == self.anchor_date.year;
                let is_today = cell_date == self.today;
                let day_items = grouped.get(&cell_date).map(Vec::as_slice).unwrap_or(&[]);
                let (visible, overflow) = slice_day_overflow(day_items, MONTH_CHIP_VISIBLE_LIMIT);

                let mut cell = div()
                    .id(("schedule-month-cell", cell_ix))
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .overflow_hidden()
                    .rounded(px(radius::MD))
                    .p(px(space::S1_5U))
                    .bg(if in_month {
                        rgb(palette.surface_card)
                    } else {
                        rgb(palette.sunk)
                    })
                    .hover(|s| s.bg(rgb(palette.s2)))
                    .border_1()
                    .border_color(if is_today {
                        palette.tint_border(palette.ember)
                    } else {
                        rgba(palette.border_subtle)
                    })
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.open_day(cell_date, cx);
                    }))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::legacy::PX5))
                                    .py(px(space::legacy::PX1))
                                    .rounded(px(radius::PILL))
                                    .bg(if is_today {
                                        palette.tint_bg(palette.ember)
                                    } else if in_month {
                                        rgb(palette.surface_card)
                                    } else {
                                        rgb(palette.sunk)
                                    })
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(if is_today {
                                        FontWeight::BOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if is_today {
                                        rgb(palette.ember)
                                    } else if in_month {
                                        rgb(palette.fg)
                                    } else {
                                        rgb(palette.fg4)
                                    })
                                    .child(format!("{}", cell_date.day)),
                            )
                            .when(overflow > 0, |d| {
                                d.child(
                                    div()
                                        .font_family(MONO_FONT_FAMILY)
                                        .text_size(px(type_scale::XS3))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.ember))
                                        .child(format!("+{overflow}")),
                                )
                            }),
                    );

                for occ in visible {
                    let (_, _, tone) = occurrence_status_spec(&occ.status, lang);
                    let time_str = format_local_hhmm(occ.scheduled_at_ms, self.tz_offset_minutes);
                    cell = cell.child(
                        div()
                            .w_full()
                            .px(px(space::legacy::PX5))
                            .py(px(space::S0_5U))
                            .rounded(px(radius::XS))
                            .bg(rgb(palette.s2))
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .min_w_0()
                            .child(
                                div()
                                    .size(px(space::S1_5U))
                                    .flex_shrink_0()
                                    .rounded_full()
                                    .bg(rgb(palette.tone_hex(tone))),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .whitespace_nowrap()
                                    .child(time_str),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg))
                                    .child(occ.title.clone()),
                            ),
                    );
                }

                row = row.child(cell);
            }

            weeks_col = weeks_col.child(row);
        }

        div()
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .child(header_row)
            .child(render_block_scroll_viewport(
                "schedule-month-scroll",
                &self.calendar_scroll,
                weeks_col,
            ))
    }

    fn render_upcoming_sidebar(
        &self,
        compact_stack: bool,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let lang = self.display_lang;
        let mut header = div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S3_5U))
            .py(px(space::legacy::PX11))
            .border_b_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T13))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(lang.text("예정된 실행", "Upcoming runs")),
                    )
                    .when(!self.upcoming.is_empty(), |d| {
                        d.child(
                            div()
                                .px(px(space::S1_5U))
                                .py(px(space::legacy::PX1))
                                .rounded(px(radius::PILL))
                                .bg(rgb(palette.s2))
                                .font_family(MONO_FONT_FAMILY)
                                .text_size(px(type_scale::XS3))
                                .text_color(rgb(palette.fg3))
                                .child(format!("{}", self.upcoming.len())),
                        )
                    }),
            );

        header = header.child(
            div()
                .id("schedule-upcoming-refresh")
                .size(px(component_size::REFRESH_BUTTON_SIZE))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(cx.listener(|this, _, _, cx| {
                    this.reload_current_range(cx);
                }))
                .child(icon_svg(
                    IconName::Refresh,
                    11.5,
                    Hsla::from(rgb(palette.fg2)),
                )),
        );

        let availability = self.availability();
        let confirmed_empty =
            !self.loading && availability == CalendarAvailability::Ready && !self.has_schedules();
        let body =
            if confirmed_empty {
                let on_new = self.callbacks.on_new_schedule.clone();
                let (cta_bg, cta_fg) = primary_action_style(palette, true);
                div()
                    .flex_1()
                    .p(px(space::legacy::PX18))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .size(px(space::legacy::PX36))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .border(px(border::HAIRLINE))
                            .border_color(rgba(palette.line))
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon_svg(
                                IconName::Calendar,
                                16.0,
                                Hsla::from(rgb(palette.fg3)),
                            )),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .text_center()
                            .child(lang.text("예정된 스케줄이 없습니다", "No upcoming schedules")),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .text_center()
                            .child(lang.text(
                                "봇에 반복 루틴을 등록하면 여기에 일정이 표시됩니다.",
                                "Add a recurring routine to a bot and it will appear here.",
                            )),
                    )
                    .child(
                        div()
                            .id("schedule-sidebar-empty-cta")
                            .mt(px(space::S1U))
                            .px(px(space::S3U))
                            .py(px(space::legacy::PX7))
                            .rounded(px(radius::MD))
                            .bg(cta_bg)
                            .text_color(cta_fg)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                on_new();
                            })
                            .child(if self.has_bots {
                                lang.text("+ 새 스케줄 만들기", "+ New schedule")
                            } else {
                                lang.text("+ 봇 만들기", "+ New bot")
                            }),
                    )
            } else if self.upcoming.is_empty() {
                let mut paused_col = div()
                    .w_full()
                    .p(px(space::S3U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(if self.loading {
                                CalendarAvailability::Loading.empty_upcoming_label(lang)
                            } else {
                                availability.empty_upcoming_label(lang)
                            }),
                    );

                for (ix, routine) in self.routines.iter().enumerate() {
                    let edit_cb = self.callbacks.on_edit_routine.clone();
                    let pause_cb = self.callbacks.on_toggle_pause.clone();
                    let bot_id = routine.bot_id.clone();
                    let routine_id = routine.routine_id.clone();
                    let pause_bot = routine.bot_id.clone();
                    let pause_rt = routine.routine_id.clone();
                    let is_paused = self.is_routine_paused(&routine.bot_id, &routine.routine_id);
                    let del_armed = self.is_pending_delete(&routine.bot_id, &routine.routine_id);
                    let del_bot = routine.bot_id.clone();
                    let del_rt = routine.routine_id.clone();
                    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
                    let avatar = resolve_bot_avatar(
                        routine.bot_avatar_key.as_deref(),
                        &routine.bot_id,
                        palette.agents.len(),
                    );
                    let subtitle = if is_paused {
                        lang_format!(lang, "일시정지 · {}", "Paused · {}", routine.bot_name)
                    } else if routine.schedule_summary.trim().is_empty() {
                        routine.bot_name.clone()
                    } else {
                        format!("{} · {}", routine.schedule_summary, routine.bot_name)
                    };
                    paused_col = paused_col.child(
                        div()
                            .id(("schedule-routine-fallback", ix))
                            .w_full()
                            .p(px(space::legacy::PX9))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border(px(border::HAIRLINE))
                            .border_color(rgba(palette.line))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1_5U))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                edit_cb(bot_id.clone(), routine_id.clone());
                            })
                            .child(
                                render_row_between()
                                    .child(
                                        render_fill_column_compact()
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(type_scale::legacy::T12))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(rgb(palette.fg2))
                                                    .child(routine.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .truncate()
                                                    .text_size(px(type_scale::XS2))
                                                    .text_color(rgb(palette.fg4))
                                                    .child(subtitle),
                                            ),
                                    )
                                    .child(render_resolved_bot_avatar(
                                        &avatar, palette, None, 22.0, palette.s2,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .id(("schedule-fallback-pause", ix))
                                            .px(px(space::legacy::PX7))
                                            .py(px(space::legacy::PX2_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s1))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .flex()
                                            .items_center()
                                            .gap(px(space::legacy::PX3))
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.fg2))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                pause_cb(
                                                    pause_bot.clone(),
                                                    pause_rt.clone(),
                                                    !is_paused,
                                                );
                                            })
                                            .child(if is_paused {
                                                lang.text("재개", "Resume")
                                            } else {
                                                lang.text("일시정지", "Pause")
                                            }),
                                    )
                                    .when(!del_armed, |d| {
                                        let arm_bot = del_bot.clone();
                                        let arm_rt = del_rt.clone();
                                        d.child(
                                            div()
                                                .id(("schedule-fallback-delete", ix))
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s1))
                                                .hover(|s| s.bg(danger_bg))
                                                .border_1()
                                                .border_color(rgba(palette.line))
                                                .flex()
                                                .items_center()
                                                .gap(px(space::legacy::PX3))
                                                .text_size(px(type_scale::XS3))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(danger_fg)
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.arm_delete_routine(
                                                        arm_bot.clone(),
                                                        arm_rt.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(lang.text("삭제", "Delete")),
                                        )
                                    })
                                    .when(del_armed, |d| {
                                        let confirm_bot = del_bot.clone();
                                        let confirm_rt = del_rt.clone();
                                        d.child(
                                            div()
                                                .id(("schedule-fallback-delete-confirm", ix))
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(danger_bg)
                                                .border_1()
                                                .border_color(danger_border)
                                                .text_size(px(type_scale::XS3))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(danger_fg)
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.confirm_delete_routine(
                                                        confirm_bot.clone(),
                                                        confirm_rt.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(lang.text("삭제 확인", "Confirm delete")),
                                        )
                                        .child(
                                            div()
                                                .id(("schedule-fallback-delete-cancel", ix))
                                                .px(px(space::S1_5U))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s1))
                                                .hover(|s| s.bg(rgb(palette.s3)))
                                                .border_1()
                                                .border_color(rgba(palette.line))
                                                .text_size(px(type_scale::XS3))
                                                .text_color(rgb(palette.fg3))
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.cancel_delete_routine(cx);
                                                }))
                                                .child(lang.text("취소", "Cancel")),
                                        )
                                    }),
                            ),
                    );
                }

                div().flex_1().min_h_0().w_full().flex().flex_col().child(
                    render_block_scroll_viewport(
                        "schedule-upcoming-scroll",
                        &self.upcoming_scroll,
                        paused_col,
                    ),
                )
            } else {
                let mut list_col = div()
                    .w_full()
                    .p(px(space::S2_5U))
                    .flex()
                    .flex_col()
                    .gap(px(space::S1_5U));

                for (ix, item) in self.upcoming.iter().enumerate() {
                    let normalized_status = item.status.trim().to_ascii_lowercase();
                    let dot_hex = match normalized_status.as_str() {
                        "failed" | "error" | "missed" => palette.failed,
                        "running" | "waiting" | "pending" | "upcoming" => palette.needs,
                        "done" | "completed" | "skipped" | "paused" => palette.fg4,
                        _ => palette.fg,
                    };
                    let time_ko = format_upcoming_time(
                        item.scheduled_at_ms,
                        self.today,
                        self.tz_offset_minutes,
                        lang,
                    );
                    let schedule_line = if item.schedule_summary.trim().is_empty() {
                        time_ko
                    } else {
                        format!("{time_ko} · {}", item.schedule_summary)
                    };
                    let avatar = resolve_bot_avatar(
                        item.bot_avatar_key.as_deref(),
                        &item.bot_id,
                        palette.agents.len(),
                    );
                    let edit_cb = self.callbacks.on_edit_routine.clone();
                    let run_cb = self.callbacks.on_run_routine.clone();
                    let pause_cb = self.callbacks.on_toggle_pause.clone();
                    let bot_id = item.bot_id.clone();
                    let routine_id = item.routine_id.clone();
                    let run_bot = item.bot_id.clone();
                    let run_rt = item.routine_id.clone();
                    let pause_bot = item.bot_id.clone();
                    let pause_rt = item.routine_id.clone();
                    let is_paused = self.is_routine_paused(&item.bot_id, &item.routine_id);
                    let del_armed = self.is_pending_delete(&item.bot_id, &item.routine_id);
                    let del_bot = item.bot_id.clone();
                    let del_rt = item.routine_id.clone();
                    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

                    list_col = list_col.child(
                        div()
                            .id(("schedule-upcoming-item", ix))
                            .w_full()
                            .p(px(space::legacy::PX9))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border(px(border::HAIRLINE))
                            .border_color(rgba(palette.line))
                            .flex()
                            .flex_col()
                            .gap(px(space::S1_5U))
                            .cursor_pointer()
                            .on_click(move |_, _, _| {
                                edit_cb(bot_id.clone(), routine_id.clone());
                            })
                            .child(
                                render_row_between()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .flex_1()
                                            .flex()
                                            .items_start()
                                            .gap(px(space::S2U))
                                            .child(
                                                div()
                                                    .mt(px(space::legacy::PX5))
                                                    .size(px(nara_layout::STATUS_DOT_PX))
                                                    .flex_shrink_0()
                                                    .rounded(px(radius::PILL))
                                                    .bg(rgb(dot_hex)),
                                            )
                                            .child(
                                                render_fill_column_compact()
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(type_scale::legacy::T12))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(rgb(palette.fg))
                                                            .child(item.title.clone()),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(type_scale::XS2))
                                                            .text_color(rgb(palette.fg3))
                                                            .child(schedule_line),
                                                    )
                                                    .child(
                                                        div()
                                                            .truncate()
                                                            .text_size(px(type_scale::XS3))
                                                            .text_color(rgb(palette.fg4))
                                                            .child(item.bot_name.clone()),
                                                    ),
                                            ),
                                    )
                                    .child(render_resolved_bot_avatar(
                                        &avatar, palette, None, 22.0, palette.s2,
                                    )),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .pt(px(space::S1U))
                                    .border_t_1()
                                    .border_color(rgba(palette.line))
                                    .flex()
                                    .flex_wrap()
                                    .items_center()
                                    .justify_end()
                                    .gap(px(space::S1U))
                                    .child(
                                        div()
                                            .id(("schedule-upcoming-run", ix))
                                            .px(px(space::legacy::PX7))
                                            .py(px(space::legacy::PX2_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s1))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .flex()
                                            .items_center()
                                            .gap(px(space::legacy::PX3))
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.fg2))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                run_cb(run_bot.clone(), run_rt.clone());
                                            })
                                            .child(icon_svg(
                                                IconName::Play,
                                                10.0,
                                                Hsla::from(rgb(palette.fg3)),
                                            ))
                                            .child(lang.text("지금 실행", "Run now")),
                                    )
                                    .child(
                                        div()
                                            .id(("schedule-upcoming-pause", ix))
                                            .px(px(space::legacy::PX7))
                                            .py(px(space::legacy::PX2_5))
                                            .rounded(px(radius::SM))
                                            .bg(rgb(palette.s1))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .flex()
                                            .items_center()
                                            .gap(px(space::legacy::PX3))
                                            .text_size(px(type_scale::XS3))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(rgb(palette.fg2))
                                            .whitespace_nowrap()
                                            .cursor_pointer()
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(move |_, _, cx| {
                                                cx.stop_propagation();
                                                pause_cb(
                                                    pause_bot.clone(),
                                                    pause_rt.clone(),
                                                    !is_paused,
                                                );
                                            })
                                            .child(icon_svg(
                                                if is_paused {
                                                    IconName::Play
                                                } else {
                                                    IconName::Pause
                                                },
                                                10.0,
                                                Hsla::from(rgb(palette.fg3)),
                                            ))
                                            .child(if is_paused {
                                                lang.text("재개", "Resume")
                                            } else {
                                                lang.text("일시정지", "Pause")
                                            }),
                                    )
                                    .when(!del_armed, |d| {
                                        let arm_bot = del_bot.clone();
                                        let arm_rt = del_rt.clone();
                                        d.child(
                                            div()
                                                .id(("schedule-upcoming-delete", ix))
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s1))
                                                .hover(|s| s.bg(danger_bg))
                                                .border_1()
                                                .border_color(rgba(palette.line))
                                                .flex()
                                                .items_center()
                                                .gap(px(space::legacy::PX3))
                                                .text_size(px(type_scale::XS3))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(danger_fg)
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.arm_delete_routine(
                                                        arm_bot.clone(),
                                                        arm_rt.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(icon_svg(
                                                    IconName::Trash,
                                                    10.0,
                                                    Hsla::from(danger_fg),
                                                ))
                                                .child(lang.text("삭제", "Delete")),
                                        )
                                    })
                                    .when(del_armed, |d| {
                                        let confirm_bot = del_bot.clone();
                                        let confirm_rt = del_rt.clone();
                                        d.child(
                                            div()
                                                .id(("schedule-upcoming-delete-confirm", ix))
                                                .px(px(space::legacy::PX7))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(danger_bg)
                                                .border_1()
                                                .border_color(danger_border)
                                                .text_size(px(type_scale::XS3))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(danger_fg)
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.confirm_delete_routine(
                                                        confirm_bot.clone(),
                                                        confirm_rt.clone(),
                                                        cx,
                                                    );
                                                }))
                                                .child(lang.text("삭제 확인", "Confirm delete")),
                                        )
                                        .child(
                                            div()
                                                .id(("schedule-upcoming-delete-cancel", ix))
                                                .px(px(space::S1_5U))
                                                .py(px(space::legacy::PX2_5))
                                                .rounded(px(radius::SM))
                                                .bg(rgb(palette.s1))
                                                .hover(|s| s.bg(rgb(palette.s3)))
                                                .border_1()
                                                .border_color(rgba(palette.line))
                                                .text_size(px(type_scale::XS3))
                                                .text_color(rgb(palette.fg3))
                                                .whitespace_nowrap()
                                                .cursor_pointer()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    this.cancel_delete_routine(cx);
                                                }))
                                                .child(lang.text("취소", "Cancel")),
                                        )
                                    }),
                            ),
                    );
                }

                div().flex_1().min_h_0().w_full().flex().flex_col().child(
                    render_block_scroll_viewport(
                        "schedule-upcoming-scroll",
                        &self.upcoming_scroll,
                        list_col,
                    ),
                )
            };

        let mut sidebar = div()
            .min_h_0()
            .rounded(px(radius::LG))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.border_subtle))
            .flex()
            .flex_col()
            .child(header)
            .child(body);
        if compact_stack {
            sidebar = sidebar.w_full().h(px(dim::legacy::D190)).flex_shrink_0();
        } else {
            sidebar = sidebar.w(px(dim::legacy::D280)).flex_shrink_0();
        }
        sidebar
    }
}

struct ScheduleWidthProbe {
    pane: Entity<SchedulePane>,
}

impl IntoElement for ScheduleWidthProbe {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ScheduleWidthProbe {
    type RequestLayoutState = ();
    type PrepaintState = ();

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
        style.size.height = px(0.0).into();
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        cx: &mut App,
    ) {
        let width_px = f32::from(bounds.size.width);
        if width_px > 10.0 {
            let changed = (self.pane.read(cx).container_width_px - width_px).abs() > 1.0;
            if changed {
                let pane = self.pane.clone();
                pane.update(cx, |p, _| {
                    p.container_width_px = width_px;
                });
                cx.defer(move |cx| {
                    pane.update(cx, |_, cx| cx.notify());
                });
            }
        }
    }

    fn paint(
        &mut self,
        _id: Option<&gpui::GlobalElementId>,
        _inspector_id: Option<&gpui::InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

impl Focusable for SchedulePane {
    fn focus_handle(&self, _cx: &gpui::App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for SchedulePane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let lang = self.display_lang;
        let palette = ThemePalette::for_mode(self.theme_mode);
        let measured_w = if self.container_width_px > 10.0 {
            self.container_width_px
        } else {
            f32::from(window.viewport_size().width) - 260.0
        };
        let compact_stack = measured_w < 860.0;
        let grouped = self.group_occurrences_by_date();

        let calendar_surface = match self.view_mode {
            ScheduleViewMode::Week => self.render_week_view(&grouped, palette, cx),
            ScheduleViewMode::Day => self.render_day_view(&grouped, palette, cx),
            ScheduleViewMode::Month => self.render_month_view(&grouped, palette, cx),
        };

        let mut root = div()
            .id("schedule-pane")
            .on_key_down(cx.listener(|this, event: &gpui::KeyDownEvent, window, cx| {
                let mods = event.keystroke.modifiers;
                if !this.time_help || mods.control || mods.platform || mods.alt {
                    return;
                }
                match event.keystroke.key.as_str() {
                    "escape" => this.close_time_help(window, cx),
                    "enter" | "space" if this.time_close.is_focused(window) => {
                        this.close_time_help(window, cx)
                    }
                    "tab" if !mods.shift && this.time_trigger.is_focused(window) => {
                        this.time_close.focus(window)
                    }
                    "tab" if mods.shift && this.time_close.is_focused(window) => {
                        this.time_trigger.focus(window)
                    }
                    "tab" if mods.shift => window.focus_prev(),
                    "tab" => window.focus_next(),
                    _ => return,
                }
                window.prevent_default();
                cx.stop_propagation();
            }))
            .relative()
            .track_focus(&self.focus_handle)
            .size_full()
            .bg(rgb(palette.bg))
            .text_color(rgb(palette.fg))
            .flex()
            .flex_col()
            .child(
                div()
                    .absolute()
                    .left_0()
                    .right_0()
                    .top_0()
                    .child(ScheduleWidthProbe { pane: cx.entity() }),
            )
            .child(self.render_top_bar(palette, cx))
            .when(self.time_help, |root| {
                root.child(
                    div()
                        .id("schedule-time-detail")
                        .w_full()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(space::S2U))
                        .px(px(space::S5U))
                        .py(px(space::S2U))
                        .bg(rgb(palette.s2))
                        .text_size(px(type_scale::BODY))
                        .text_color(rgb(palette.fg))
                        .child(div().flex_1().min_w_0().child(lang_format!(
                            lang,
                            "시간 표시 기준 · {}",
                            "Time shown · {}",
                            time_basis(self.tz_offset_minutes, self.offset_detected, lang)
                        )))
                        .child(
                            crate::ui_components::render_secondary_button(
                                "schedule-help-close",
                                lang.text("닫기", "Close"),
                                palette,
                            )
                            .track_focus(&self.time_close)
                            .focus(|s| s.shadow(palette.settings_outline(rgb(palette.ring).into())))
                            .on_click(
                                cx.listener(|this, _, window, cx| this.close_time_help(window, cx)),
                            ),
                        ),
                )
            });

        if let Some(err) = self.error_message.as_ref() {
            root = root.child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(space::S5U))
                    .py(px(space::S2U))
                    .bg(palette.danger_bg())
                    .border_b_1()
                    .border_color(palette.danger_border())
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2_5U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.failed))
                            .child(err.clone()),
                    )
                    .child(
                        div()
                            .id("schedule-error-retry")
                            .px(px(space::S2U))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(palette.danger_border())
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.reload_current_range(cx);
                            }))
                            .child(lang.text("다시 시도", "Try again")),
                    ),
            );
        }

        let mut split = div()
            .flex_1()
            .min_h_0()
            .w_full()
            .p(px(space::S4U))
            .flex()
            .gap(px(space::S3_5U));
        if compact_stack {
            split = split.flex_col();
        } else {
            split = split.flex_row();
        }
        root.child(
            split
                .when_some(self.layout_probe.clone(), |el, probe| {
                    el.on_children_prepainted(move |children, _, _| {
                        if let Ok(mut map) = probe.lock() {
                            if let Some(b) = children.first().copied() {
                                map.insert("schedule-calendar-col", b);
                            }
                            if let Some(b) = children.get(1).copied() {
                                map.insert("schedule-upcoming-sidebar", b);
                            }
                        }
                    })
                })
                .child(render_fill_column().child(calendar_surface))
                .child(self.render_upcoming_sidebar(compact_stack, palette, cx)),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn civil_date_round_trip_and_leap_years_are_exact() {
        let samples = [
            CivilDate::new(1970, 1, 1),
            CivilDate::new(2000, 2, 29),
            CivilDate::new(2024, 2, 29),
            CivilDate::new(2026, 11, 23),
            CivilDate::new(2026, 11, 29),
            CivilDate::new(2026, 12, 31),
            CivilDate::new(2027, 1, 1),
        ];
        for date in samples {
            let days = days_from_civil(date);
            assert_eq!(civil_from_days(days), date);
        }
        assert!(is_leap_year(2000));
        assert!(is_leap_year(2024));
        assert!(!is_leap_year(1900));
        assert!(!is_leap_year(2026));
        assert_eq!(days_in_month(2024, 2), 29);
        assert_eq!(days_in_month(2026, 2), 28);
        assert_eq!(
            add_months(CivilDate::new(2026, 1, 31), 1),
            CivilDate::new(2026, 2, 28)
        );
        assert_eq!(
            add_months(CivilDate::new(2026, 1, 15), -1),
            CivilDate::new(2025, 12, 15)
        );
    }

    #[test]
    fn monday_week_and_month_grid_math_align_properly() {
        let sun = CivilDate::new(2026, 11, 29);
        assert_eq!(weekday_mon0(sun), 6);
        assert_eq!(weekday_label(weekday_mon0(sun), NaraDisplayLang::Ko), "일");
        let mon = week_start_monday(sun);
        assert_eq!(mon, CivilDate::new(2026, 11, 23));
        assert_eq!(weekday_mon0(mon), 0);
        assert_eq!(weekday_label(weekday_mon0(mon), NaraDisplayLang::Ko), "월");

        let (grid_start, grid_end, total_days) = month_grid_bounds(CivilDate::new(2026, 11, 29));
        assert_eq!(grid_start, CivilDate::new(2026, 10, 26));
        assert_eq!(grid_end, CivilDate::new(2026, 12, 6));
        assert_eq!(total_days, 42);
        assert_eq!(weekday_mon0(grid_start), 0);
        assert_eq!(weekday_mon0(grid_end), 6);

        let (feb_start, feb_end, feb_days) = month_grid_bounds(CivilDate::new(2026, 2, 10));
        assert_eq!(feb_start, CivilDate::new(2026, 1, 26));
        assert_eq!(feb_end, CivilDate::new(2026, 3, 1));
        assert_eq!(feb_days, 35);
    }

    #[test]
    fn korean_range_headings_and_local_time_formatting_match_spec() {
        let anchor = CivilDate::new(2026, 11, 29);
        assert_eq!(
            format_range_heading(ScheduleViewMode::Day, anchor, NaraDisplayLang::Ko),
            "2026년 11월 29일 (일)"
        );
        assert_eq!(
            format_range_heading(ScheduleViewMode::Week, anchor, NaraDisplayLang::Ko),
            "2026년 11월 23일 – 11월 29일"
        );
        assert_eq!(
            format_range_heading(ScheduleViewMode::Month, anchor, NaraDisplayLang::Ko),
            "2026년 11월"
        );
        assert_eq!(
            format_range_heading(
                ScheduleViewMode::Week,
                CivilDate::new(2026, 12, 31),
                NaraDisplayLang::Ko
            ),
            "2026년 12월 28일 – 2027년 1월 3일"
        );

        let kst_midnight = utc_ms_for_local_midnight(CivilDate::new(2026, 11, 29), 540);
        let kst_0930 = kst_midnight + (9 * 60 + 30) * MS_PER_MINUTE;
        assert_eq!(format_local_hhmm(kst_0930, 540), "09:30");
        assert_eq!(
            format_upcoming_time(
                kst_0930,
                CivilDate::new(2026, 11, 29),
                540,
                NaraDisplayLang::Ko
            ),
            "오늘 09:30"
        );
        assert_eq!(
            format_upcoming_time(
                kst_0930 + MS_PER_DAY,
                CivilDate::new(2026, 11, 29),
                540,
                NaraDisplayLang::Ko
            ),
            "내일 09:30"
        );
        assert_eq!(
            format_upcoming_time(
                kst_0930 + 2 * MS_PER_DAY,
                CivilDate::new(2026, 11, 29),
                540,
                NaraDisplayLang::Ko
            ),
            "12월 1일 (화) 09:30"
        );

        let (start_ms, end_ms) = visible_range_utc_ms(ScheduleViewMode::Week, anchor, 540);
        assert_eq!(end_ms - start_ms, 7 * MS_PER_DAY);

        let (day_start, day_end) = visible_range_utc_ms(ScheduleViewMode::Day, anchor, 540);
        assert_eq!(day_end - day_start, MS_PER_DAY);

        let (month_start, month_end) = visible_range_utc_ms(ScheduleViewMode::Month, anchor, 540);
        assert_eq!(month_end - month_start, 42 * MS_PER_DAY);

        assert_eq!(
            step_anchor(ScheduleViewMode::Day, anchor, 1),
            CivilDate::new(2026, 11, 30)
        );
        assert_eq!(
            step_anchor(ScheduleViewMode::Day, anchor, -1),
            CivilDate::new(2026, 11, 28)
        );
        assert_eq!(
            step_anchor(ScheduleViewMode::Week, anchor, 1),
            CivilDate::new(2026, 12, 6)
        );
        assert_eq!(
            step_anchor(ScheduleViewMode::Week, anchor, -1),
            CivilDate::new(2026, 11, 22)
        );
        assert_eq!(
            step_anchor(ScheduleViewMode::Month, anchor, 1),
            CivilDate::new(2026, 12, 29)
        );
        assert_eq!(ScheduleViewMode::default(), ScheduleViewMode::Week);
        assert_eq!(ScheduleViewMode::Day.label(NaraDisplayLang::Ko), "일간");
        assert_eq!(ScheduleViewMode::Week.label(NaraDisplayLang::Ko), "주간");
        assert_eq!(ScheduleViewMode::Month.label(NaraDisplayLang::Ko), "월간");
    }

    #[test]
    fn overflow_slicing_and_timezone_helpers_handle_boundaries() {
        let items = [1, 2, 3, 4, 5, 6];
        let (vis_week, over_week) = slice_day_overflow(&items, WEEK_CARD_VISIBLE_LIMIT);
        assert_eq!(vis_week, &[1, 2, 3, 4]);
        assert_eq!(over_week, 2);

        let (vis_month, over_month) = slice_day_overflow(&items, MONTH_CHIP_VISIBLE_LIMIT);
        assert_eq!(vis_month, &[1, 2]);
        assert_eq!(over_month, 4);

        let (vis_small, over_small) = slice_day_overflow(&items[..2], WEEK_CARD_VISIBLE_LIMIT);
        assert_eq!(vis_small, &[1, 2]);
        assert_eq!(over_small, 0);

        assert_eq!(parse_utc_offset_hhmm("+0900"), Some(540));
        assert_eq!(parse_utc_offset_hhmm("-0800"), Some(-480));
        assert_eq!(parse_utc_offset_hhmm("+0530"), Some(330));
        assert_eq!(parse_utc_offset_hhmm("+0000"), Some(0));
        assert_eq!(parse_utc_offset_hhmm("bad"), None);

        assert!(time_basis(540, true, NaraDisplayLang::Ko).contains("UTC+09:00"));
        assert!(time_basis(-210, true, NaraDisplayLang::Ko).contains("UTC-03:30"));
    }

    #[test]
    fn request_generation_guard_drops_stale_responses_and_month_rows_fit_two_chips() {
        assert!(!should_apply_calendar_response(0, 0));
        assert!(!should_apply_calendar_response(3, 1));
        assert!(!should_apply_calendar_response(3, 2));
        assert!(!should_apply_calendar_response(3, 4));
        assert!(should_apply_calendar_response(3, 3));
        const { assert!(MONTH_ROW_HEIGHT_PX >= 86.0) };
    }

    #[test]
    fn empty_calendar_wording_requires_a_successful_load_of_the_visible_range() {
        use CalendarAvailability::{Failed, Loading, Ready};
        let anchor = CivilDate::new(2026, 12, 9);
        let window = |mode, date, tz| {
            let (start_ms, end_ms) = visible_range_utc_ms(mode, date, tz);
            (start_ms, end_ms, tz)
        };
        let week = window(ScheduleViewMode::Week, anchor, 540);
        let day = window(ScheduleViewMode::Day, anchor, 540);
        let month = window(ScheduleViewMode::Month, anchor, 540);
        let next_week = window(ScheduleViewMode::Week, add_days(anchor, 7), 540);
        let other_tz = window(ScheduleViewMode::Day, anchor, 0);

        let cases = [
            (false, false, None, week, Loading),
            (true, false, None, week, Loading),
            (false, true, None, week, Failed),
            (false, true, Some(week), week, Failed),
            (true, true, None, week, Loading),
            (false, false, Some(week), week, Ready),
            (true, false, Some(week), week, Ready),
            (true, false, Some(week), day, Ready),
            (true, false, Some(week), month, Loading),
            (true, false, Some(week), next_week, Loading),
            (true, false, Some(week), other_tz, Loading),
        ];
        for (loading, failed, loaded, current, expected) in cases {
            assert_eq!(
                CalendarAvailability::resolve(loading, failed, loaded, current),
                expected,
                "loading={loading} failed={failed} loaded={loaded:?} current={current:?}"
            );
        }

        for state in [Loading, Failed] {
            assert_ne!(
                state.empty_cell_label(NaraDisplayLang::Ko),
                Ready.empty_cell_label(NaraDisplayLang::Ko)
            );
            assert_ne!(
                state.empty_day_label(NaraDisplayLang::Ko),
                Ready.empty_day_label(NaraDisplayLang::Ko)
            );
            assert_ne!(
                state.empty_upcoming_label(NaraDisplayLang::Ko),
                Ready.empty_upcoming_label(NaraDisplayLang::Ko)
            );
        }
    }

    #[test]
    fn connection_change_resets_schedule_and_ready_server_reloads_it() {
        let app: String = include_str!("main.rs").split_whitespace().collect();
        let (before_ready, from_ready) = app
            .split_once("BackendMsg::ServerReady{generation:_,")
            .expect("server ready arm");
        let (ready_arm, _) = from_ready
            .split_once("BackendMsg::ServerDiscoveryFailed(err)=>")
            .expect("server discovery arm");
        let reset = "self.schedule_pane.update(cx,|pane,cx|pane.reset_connection(cx));";
        assert!(before_ready.contains(reset));
        let (_, when_open) = ready_arm
            .split_once("ifself.center_mode==CenterMode::Schedule{")
            .expect("schedule reload guard");
        let reload = "self.schedule_pane.update(cx,|pane,cx|{pane.reload_current_range(cx);});";
        assert!(when_open.starts_with(reload));
    }
}

#[cfg(test)]
mod time_basis_tests {
    use super::*;

    #[test]
    fn all_minute_offsets_match_display_and_calendar_arithmetic() {
        for minutes in -840_i32..=840 {
            let sign = if minutes < 0 { '-' } else { '+' };
            let magnitude = minutes.abs();
            let hh = magnitude / 60;
            let mm = magnitude % 60;
            assert_eq!(
                parse_utc_offset_hhmm(&format!("{sign}{hh:02}{mm:02}")),
                Some(minutes)
            );
            let (_, hour, minute) = local_date_time_from_utc_ms(0, minutes);
            assert_eq!(
                i32::from(hour) * 60 + i32::from(minute),
                minutes.rem_euclid(1440)
            );
            assert!(
                time_basis(minutes, true, NaraDisplayLang::Ko)
                    .contains(&format!("UTC{sign}{hh:02}:{mm:02}"))
            );
        }
    }

    #[test]
    fn invalid_offset_is_not_advertised_as_detected() {
        for text in ["+0한", "-1401", "+1460", "+1260", "++100", "UTC", "-1500"] {
            assert_eq!(parse_utc_offset_hhmm(text), None);
        }
        assert!(time_basis(540, false, NaraDisplayLang::Ko).contains("기본 시간(UTC+09:00)"));
    }
}
