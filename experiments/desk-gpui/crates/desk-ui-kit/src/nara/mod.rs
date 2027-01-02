mod bot_face;
mod chat_parts;
pub mod closed_slots;
mod copy_labels;
pub mod question_dock;
pub mod responsive_fold;
mod shell_parts;
mod ui_copy;
pub mod usage_overlay;
mod work_parts;

use gpui::{
    AnyElement, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    Stateful, Styled, div, px, rgb, rgba,
};

use crate::icons::brand_logo_with_ring;
use crate::theme::{ThemePalette, nara_layout, radius, space, transparent, type_scale, with_alpha};

pub use bot_face::{
    NARA_LIMIT_SWITCH_REASON, NaraBotFaceShape, nara_bot_face, nara_bot_face_shaped,
    nara_bot_face_with_status, nara_group_faces, nara_group_faces_with_status,
    nara_limit_switch_reason, resolve_bot_face_identity,
};
pub use chat_parts::{
    NaraAskCard, NaraContextHandoffHop, NaraContextHandoffState, NaraFlowStep, NaraInputBar,
    NaraMessage, NaraNote, NaraOutputTile, NaraRunLine, nara_ask, nara_context_handoff, nara_flow,
    nara_input, nara_msg, nara_note, nara_note_with_actions, nara_note_with_detail_and_actions,
    nara_out, nara_out_with_slots, nara_page_note, nara_run, should_show_queued_after_turn,
};
pub use closed_slots::{
    ApprovalWarningKind, ApprovalWarningReason, ApprovalWarningSpec, AttentionToastSpec,
    AttentionToastTone, ClosedSlotCallback, ClosedSlotHoverCallback, ConfirmDangerDialogSpec,
    PmTaskRowSpec, PmTaskStatusTone, ThreadScheduleRowSpec, compact_toast_line,
    dedup_approval_warning_reasons, render_approval_warning, render_attention_toast_slot,
    render_confirm_danger_dialog, render_pm_task_row, render_thread_schedule_row,
};
pub use copy_labels::{
    NaraAutonomyLevel, NaraLimitResumeReason, NaraSentItem, NaraSentStatus, NaraStalledReason,
    humanize_stalled_reason,
};
pub use question_dock::{
    NumericShortcutContext, QUESTION_CHECK_FAILED_NOTICE_KO, QUESTION_CHECK_FIRST_LABEL_KO,
    QUESTION_CHECKING_LABEL_KO, QUESTION_CHECKING_NOTICE_KO, QUESTION_CLEAR_TEXT_FIRST_KO,
    QUESTION_CLOSED_NOTICE_KO, QUESTION_MISSING_CARD_NOTICE_KO, QUESTION_MODE_MULTI_KO,
    QUESTION_MODE_SINGLE_KO, QUESTION_OFFLINE_NOTICE_KO, QUESTION_OTHER_HINT_MULTI_KO,
    QUESTION_OTHER_HINT_SINGLE_KO, QUESTION_PLACEHOLDER_LOCKED_FREE_TEXT_KO,
    QUESTION_PLACEHOLDER_TEXT_ONLY_KO, QUESTION_PLACEHOLDER_WITH_OPTIONS_KO,
    QUESTION_READONLY_NOTICE_KO, QUESTION_STILL_OPEN_NOTICE_KO, QUESTION_UNKNOWN_OUTCOME_NOTICE_KO,
    QuestionCheckFirstState, QuestionDockAction, QuestionDockCallbacks, QuestionDockClosedReason,
    QuestionDockDraft, QuestionDockEditLock, QuestionDockKey, QuestionDockOption,
    QuestionDockOutcomeProps, QuestionDockPayload, QuestionDockPrompt, QuestionDockRenderProps,
    QuestionDockSource, QuestionDockSubmitPayload, build_submit_payload, classify_respond_close,
    effective_answers_for_question, first_unanswered_index, format_answer_labels,
    format_question_side_chat_prompt, handle_numeric_shortcut, matches_a2ui_express_reply,
    parse_flat_a2ui_express_question, question_dock_collapsed_summary,
    question_dock_display_has_hidden_bidi, question_dock_header_label,
    question_dock_max_body_height_px, question_dock_max_card_height_px, question_dock_mode_label,
    question_dock_other_hint, question_dock_placeholder, question_dock_submit_label,
    question_dock_well_color, remaining_unanswered_count, render_question_closed_notice,
    render_question_dock, render_question_dock_with_outcome, should_hide_inline_a2ui_block,
    strip_recommended_marker, toggle_option, try_advance_or_submit,
};
pub use responsive_fold::{NaraDesktopFoldState, NaraDesktopTier, NaraFoldTransition};
pub use shell_parts::{
    NaraConnectionLineState, NaraDockPanel, NaraHead, NaraPipSpec, NaraSheet, NaraShellFrame,
    RunningServerActions, format_connection_line_label, format_connection_line_label_for_lang,
    format_received_until_label, format_received_until_label_for_lang, nara_connection_line,
    nara_connection_line_for_lang, nara_dock, nara_dock_with_header, nara_filter_capsule_grid,
    nara_head, nara_host_notice_bar, nara_host_notice_bar_with_actions, nara_host_notice_box,
    nara_host_notice_box_with_snooze, nara_pip_frame, nara_rstack, nara_rstack_with_pip,
    nara_running_servers_section, nara_running_servers_section_interactive, nara_sheet, nara_shell,
    nara_thread_dock, nara_toggle_switch, running_server_open_url, visible_running_server_count,
};
pub use ui_copy::{UiCopyKey, has_hangul, ui_copy};
pub use usage_overlay::{
    USAGE_DAILY_BAR_MAX_WIDTH_PX, USAGE_DAILY_CHART_HEIGHT_PX, USAGE_FILTER_MAX_WIDTH_PX,
    USAGE_FILTER_MENU_WIDTH_PX, USAGE_LIMIT_BAR_HEIGHT_PX, USAGE_LIMIT_TICK_HEIGHT_PX,
    USAGE_LIMIT_TICK_WIDTH_PX, USAGE_OVERLAY_HEIGHT_PX, USAGE_OVERLAY_MARGIN_PX,
    USAGE_OVERLAY_WIDTH_PX, UsageAccountReportCardView, UsageAccountReportSeriesInput,
    UsageAccountReportView, UsageDailyPointView, UsageFilterOption, UsageGroupMode,
    UsageLimitAccountInput, UsageLimitAccountView, UsageLimitWindowInput, UsageLimitWindowView,
    UsageModelRowView, UsageOverlayRange, UsageOverlayTab, UsageProviderLimitGroup,
    UsageProviderReportCardView, UsageReportInput, UsageReportSeriesInput, UsageReportView,
    aggregate_usage_account_report, aggregate_usage_report, compute_pace_tick_ratio,
    compute_remaining_percent, flatten_limit_accounts, format_quota_window_accessibility_label,
    format_remaining_percent_label, format_reset_countdown_from_ms, format_tokens_display,
    format_usd_display, format_used_percent_pair, group_limit_accounts,
    is_internal_account_identifier, is_near_limit, is_sensitive_account_name,
    map_unavailable_status_label, mask_account_id_hint, mask_usage_account_label,
    previous_calendar_week_dates, primary_usable_account_index, quota_origin_label,
    quota_scope_label, render_usage_cost_bar, render_usage_daily_bars, render_usage_lift_card,
    render_usage_limit_bar, render_usage_limit_bar_with_state, render_usage_loading_skeleton,
    render_usage_overlay_shell, render_usage_quota_origin_badge, render_usage_reset_badge,
    render_usage_stale_banner, usage_range_dates,
};
pub use work_parts::{
    NaraCalItem, NaraFormRow, NaraHistRow, NaraNumCard, NaraPickMenu, NaraRow, NaraRowLeading,
    NaraSentRow, NaraSiftCard, NaraStopControl, NaraViewFrame, nara_cal, nara_cal_with_slots,
    nara_form, nara_form_with_slot, nara_hist, nara_hist_with_actions, nara_num,
    nara_num_with_body, nara_pick, nara_pick_with_slot, nara_row, nara_row_with_leading, nara_sent,
    nara_sent_with_actions, nara_sift, nara_sift_with_actions, nara_stop, nara_stop_inline,
    nara_unavailable_feature_chip, nara_unavailable_feature_row, nara_view, nara_view_with_slots,
};

pub use crate::theme::nara_layout::{
    RstackLayout, ScrollFadeEdges, ShellBreakpoint, resolve_rstack_layout,
    resolve_shell_breakpoint, scroll_fade_edges, should_guard_ime_shortcut,
    sidebar_width_for_viewport,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum NaraPartId {
    Shell,
    Head,
    Dock,
    Sheet,
    Msg,
    Input,
    Ask,
    Run,
    Flow,
    Out,
    Note,
    Row,
    View,
    Sift,
    Sent,
    Hist,
    Num,
    Cal,
    Pick,
    Form,
    Stop,
}

impl NaraPartId {
    pub const ALL: [NaraPartId; 21] = [
        Self::Shell,
        Self::Head,
        Self::Dock,
        Self::Sheet,
        Self::Msg,
        Self::Input,
        Self::Ask,
        Self::Run,
        Self::Flow,
        Self::Out,
        Self::Note,
        Self::Row,
        Self::View,
        Self::Sift,
        Self::Sent,
        Self::Hist,
        Self::Num,
        Self::Cal,
        Self::Pick,
        Self::Form,
        Self::Stop,
    ];

    pub const fn slug(self) -> &'static str {
        match self {
            Self::Shell => "shell",
            Self::Head => "head",
            Self::Dock => "dock",
            Self::Sheet => "sheet",
            Self::Msg => "msg",
            Self::Input => "input",
            Self::Ask => "ask",
            Self::Run => "run",
            Self::Flow => "flow",
            Self::Out => "out",
            Self::Note => "note",
            Self::Row => "row",
            Self::View => "view",
            Self::Sift => "sift",
            Self::Sent => "sent",
            Self::Hist => "hist",
            Self::Num => "num",
            Self::Cal => "cal",
            Self::Pick => "pick",
            Self::Form => "form",
            Self::Stop => "stop",
        }
    }

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Shell, NaraDisplayLang::Ko) => "앱 틀",
            (Self::Shell, NaraDisplayLang::En) => "App Shell",
            (Self::Head, NaraDisplayLang::Ko) => "머리줄",
            (Self::Head, NaraDisplayLang::En) => "Header",
            (Self::Dock, NaraDisplayLang::Ko) => "옆 칸",
            (Self::Dock, NaraDisplayLang::En) => "Dock",
            (Self::Sheet, NaraDisplayLang::Ko) => "시트·알럿",
            (Self::Sheet, NaraDisplayLang::En) => "Sheet & Alert",
            (Self::Msg, NaraDisplayLang::Ko) => "글",
            (Self::Msg, NaraDisplayLang::En) => "Message",
            (Self::Input, NaraDisplayLang::Ko) => "입력창",
            (Self::Input, NaraDisplayLang::En) => "Composer",
            (Self::Ask, NaraDisplayLang::Ko) => "묻는 카드",
            (Self::Ask, NaraDisplayLang::En) => "Ask Card",
            (Self::Run, NaraDisplayLang::Ko) => "진행 줄",
            (Self::Run, NaraDisplayLang::En) => "Run Row",
            (Self::Flow, NaraDisplayLang::Ko) => "흐름",
            (Self::Flow, NaraDisplayLang::En) => "Flow",
            (Self::Out, NaraDisplayLang::Ko) => "결과",
            (Self::Out, NaraDisplayLang::En) => "Output",
            (Self::Note, NaraDisplayLang::Ko) => "알림 줄",
            (Self::Note, NaraDisplayLang::En) => "Notice",
            (Self::Row, NaraDisplayLang::Ko) => "목록줄",
            (Self::Row, NaraDisplayLang::En) => "List Row",
            (Self::View, NaraDisplayLang::Ko) => "보기",
            (Self::View, NaraDisplayLang::En) => "Viewer",
            (Self::Sift, NaraDisplayLang::Ko) => "모아 정하기",
            (Self::Sift, NaraDisplayLang::En) => "Triage",
            (Self::Sent, NaraDisplayLang::Ko) => "보낸 것",
            (Self::Sent, NaraDisplayLang::En) => "Sent",
            (Self::Hist, NaraDisplayLang::Ko) => "이력",
            (Self::Hist, NaraDisplayLang::En) => "History",
            (Self::Num, NaraDisplayLang::Ko) => "수치",
            (Self::Num, NaraDisplayLang::En) => "Metric",
            (Self::Cal, NaraDisplayLang::Ko) => "달력",
            (Self::Cal, NaraDisplayLang::En) => "Calendar",
            (Self::Pick, NaraDisplayLang::Ko) => "고르기 창",
            (Self::Pick, NaraDisplayLang::En) => "Picker",
            (Self::Form, NaraDisplayLang::Ko) => "설정 줄",
            (Self::Form, NaraDisplayLang::En) => "Form Row",
            (Self::Stop, NaraDisplayLang::Ko) => "멈춤",
            (Self::Stop, NaraDisplayLang::En) => "Stop Control",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NaraDisplayLang {
    #[default]
    Ko,
    En,
}

impl NaraDisplayLang {
    pub fn from_code(code: Option<&str>) -> Self {
        match code.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("en") | Some("en-us") | Some("en-gb") => Self::En,
            _ => Self::Ko,
        }
    }

    pub const fn text(self, ko: &'static str, en: &'static str) -> &'static str {
        match self {
            Self::Ko => ko,
            Self::En => en,
        }
    }
}

#[macro_export]
macro_rules! lang_format {
    ($lang:expr, $ko:literal, $en:literal $(, $($arg:tt)*)?) => {
        match $lang {
            $crate::nara::NaraDisplayLang::Ko => format!($ko $(, $($arg)*)?),
            $crate::nara::NaraDisplayLang::En => format!($en $(, $($arg)*)?),
        }
    };
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PartState {
    Empty,
    Loading,
    #[default]
    Idle,
    Running,
    Waiting,
    Failed,
    Offline,
    Done,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RowState {
    #[default]
    Normal,
    Hovered,
    Selected,
    Focused,
    FocusedSelected,
}

impl RowState {
    pub fn surface_color(self, palette: &ThemePalette) -> Hsla {
        match self {
            Self::Normal => transparent().into(),
            Self::Hovered | Self::Focused => rgba(palette.hov).into(),
            Self::Selected | Self::FocusedSelected => rgba(palette.sel).into(),
        }
    }

    pub fn text_color(self, palette: &ThemePalette, waiting: bool) -> Hsla {
        match self {
            Self::Normal if waiting => rgb(palette.fg2).into(),
            Self::Normal => rgb(palette.fg3).into(),
            Self::Hovered | Self::Selected | Self::Focused | Self::FocusedSelected => {
                rgb(palette.fg).into()
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ConversationFilter {
    #[default]
    All,
    Running,
    Waiting,
    Unread,
}

impl ConversationFilter {
    pub const ALL: [ConversationFilter; 4] =
        [Self::All, Self::Running, Self::Waiting, Self::Unread];

    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::All, NaraDisplayLang::Ko) => "전체",
            (Self::All, NaraDisplayLang::En) => "All",
            (Self::Running, NaraDisplayLang::Ko) => "진행 중",
            (Self::Running, NaraDisplayLang::En) => "Running",
            (Self::Waiting, NaraDisplayLang::Ko) => "답 기다림",
            (Self::Waiting, NaraDisplayLang::En) => "Waiting",
            (Self::Unread, NaraDisplayLang::Ko) => "안 읽음",
            (Self::Unread, NaraDisplayLang::En) => "Unread",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ConversationFilterFlags {
    pub running: bool,
    pub waiting: bool,
    pub unread: bool,
}

impl ConversationFilterFlags {
    pub fn matches(self, filter: ConversationFilter) -> bool {
        match filter {
            ConversationFilter::All => true,
            ConversationFilter::Running => self.running,
            ConversationFilter::Waiting => self.waiting,
            ConversationFilter::Unread => self.unread,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct FilterCapsuleCounts {
    pub all: usize,
    pub running: usize,
    pub waiting: usize,
    pub unread: usize,
}

impl FilterCapsuleCounts {
    pub fn from_flags(items: impl IntoIterator<Item = ConversationFilterFlags>) -> Self {
        let mut counts = Self::default();
        for item in items {
            counts.all += 1;
            if item.running {
                counts.running += 1;
            }
            if item.waiting {
                counts.waiting += 1;
            }
            if item.unread {
                counts.unread += 1;
            }
        }
        counts
    }

    pub fn count_for(self, filter: ConversationFilter) -> usize {
        match filter {
            ConversationFilter::All => self.all,
            ConversationFilter::Running => self.running,
            ConversationFilter::Waiting => self.waiting,
            ConversationFilter::Unread => self.unread,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostPressureKind {
    Cpu,
    Memory,
    Disk,
}

#[derive(Debug, Clone, PartialEq)]
pub struct HostResourcesSnapshot {
    pub host_name: Option<String>,
    pub cpu_busy_ratio: Option<f32>,
    pub overloaded: bool,
    pub pressure_kind: Option<HostPressureKind>,
    pub memory_total_bytes: Option<u64>,
    pub memory_used_bytes: Option<u64>,
    pub disk_free_bytes: Option<u64>,
    pub disk_low: bool,
    pub waiting_tasks_count: Option<u64>,
}

pub const HOST_ALERT_CLEAR_HOLD_MS: i64 = 3 * 60_000;
pub const HOST_ALERT_HOUR_MS: i64 = 60 * 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostAlertSnoozeMode {
    UntilClear { calm_since_ms: Option<i64> },
    OneHour { until_ms: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostAlertSnooze {
    pub device_id: String,
    pub kind: HostPressureKind,
    pub mode: HostAlertSnoozeMode,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HostAlertSnoozeStore {
    entries: std::collections::BTreeMap<String, HostAlertSnooze>,
}

pub fn is_snoozable_host_pressure(kind: HostPressureKind) -> bool {
    matches!(kind, HostPressureKind::Cpu | HostPressureKind::Memory)
}

pub fn is_snoozable_host_snapshot(snapshot: &HostResourcesSnapshot) -> bool {
    !snapshot.disk_low
        && snapshot
            .pressure_kind
            .or_else(|| snapshot.overloaded.then_some(HostPressureKind::Cpu))
            .is_some_and(is_snoozable_host_pressure)
}

fn next_host_alert_snooze(
    snooze: Option<HostAlertSnooze>,
    kind: Option<HostPressureKind>,
    disk_low: bool,
    now_ms: i64,
) -> Option<HostAlertSnooze> {
    let mut active = snooze?;
    if disk_low || kind == Some(HostPressureKind::Disk) {
        return None;
    }
    if let Some(current_kind) = kind
        && current_kind != active.kind
    {
        return None;
    }
    match &mut active.mode {
        HostAlertSnoozeMode::OneHour { until_ms } => {
            if now_ms < *until_ms && *until_ms - now_ms <= HOST_ALERT_HOUR_MS {
                Some(active)
            } else {
                None
            }
        }
        HostAlertSnoozeMode::UntilClear { calm_since_ms } => match calm_since_ms {
            None => {
                if kind != Some(active.kind) {
                    *calm_since_ms = Some(now_ms);
                }
                Some(active)
            }
            Some(since) => {
                if now_ms.saturating_sub(*since) >= HOST_ALERT_CLEAR_HOLD_MS {
                    None
                } else {
                    if kind == Some(active.kind) {
                        *calm_since_ms = None;
                    }
                    Some(active)
                }
            }
        },
    }
}

impl HostAlertSnoozeStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn snooze_until_clear(&mut self, device_id: &str, kind: HostPressureKind) -> bool {
        if !is_snoozable_host_pressure(kind) {
            self.entries.remove(device_id);
            return false;
        }
        self.entries.insert(
            device_id.to_owned(),
            HostAlertSnooze {
                device_id: device_id.to_owned(),
                kind,
                mode: HostAlertSnoozeMode::UntilClear {
                    calm_since_ms: None,
                },
            },
        );
        true
    }

    pub fn snooze_for_hour(
        &mut self,
        device_id: &str,
        kind: HostPressureKind,
        now_ms: i64,
    ) -> bool {
        if !is_snoozable_host_pressure(kind) {
            self.entries.remove(device_id);
            return false;
        }
        self.entries.insert(
            device_id.to_owned(),
            HostAlertSnooze {
                device_id: device_id.to_owned(),
                kind,
                mode: HostAlertSnoozeMode::OneHour {
                    until_ms: now_ms.saturating_add(HOST_ALERT_HOUR_MS),
                },
            },
        );
        true
    }

    pub fn clear(&mut self, device_id: &str) {
        self.entries.remove(device_id);
    }

    pub fn reset_calm_window(&mut self) {
        for entry in self.entries.values_mut() {
            if let HostAlertSnoozeMode::UntilClear { calm_since_ms } = &mut entry.mode {
                *calm_since_ms = None;
            }
        }
    }

    pub fn one_hour_expiry_delay_ms(&self, device_id: &str, now_ms: i64) -> Option<u64> {
        let entry = self.entries.get(device_id)?;
        let HostAlertSnoozeMode::OneHour { until_ms } = entry.mode else {
            return None;
        };
        let remaining = until_ms.saturating_sub(now_ms);
        (remaining > 0).then_some(remaining as u64)
    }

    pub fn observe(
        &mut self,
        device_id: &str,
        kind: Option<HostPressureKind>,
        disk_low: bool,
        now_ms: i64,
    ) {
        let current = self.entries.remove(device_id);
        if let Some(next) = next_host_alert_snooze(current, kind, disk_low, now_ms) {
            self.entries.insert(device_id.to_owned(), next);
        }
    }

    pub fn is_suppressed(
        &self,
        device_id: &str,
        kind: HostPressureKind,
        disk_low: bool,
        now_ms: i64,
    ) -> bool {
        if disk_low || !is_snoozable_host_pressure(kind) {
            return false;
        }
        next_host_alert_snooze(
            self.entries.get(device_id).cloned(),
            Some(kind),
            disk_low,
            now_ms,
        )
        .is_some()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostResourceNotice {
    pub kind: HostPressureKind,
    pub title: String,
    pub reason: Option<String>,
    pub metrics: String,
    pub bar_metrics: String,
    pub can_free_disk: bool,
    pub can_snooze: bool,
}

fn has_hangul_final_consonant(text: &str) -> Option<bool> {
    let ch = text.trim().chars().last()?;
    let code = u32::from(ch);
    if (0xAC00..=0xD7A3).contains(&code) {
        Some((code - 0xAC00) % 28 != 0)
    } else {
        Some(false)
    }
}

fn format_scaled_decimal(bytes: u64, divisor: f64) -> String {
    let value = (bytes as f64 / divisor * 10.0).round() / 10.0;
    let formatted = format!("{value:.1}");
    formatted
        .strip_suffix(".0")
        .unwrap_or(&formatted)
        .to_string()
}

pub fn host_resource_notice_copy(
    snapshot: &HostResourcesSnapshot,
    connected: bool,
) -> Option<HostResourceNotice> {
    if !connected {
        return None;
    }
    let kind = snapshot.pressure_kind.or(if snapshot.disk_low {
        Some(HostPressureKind::Disk)
    } else if snapshot.overloaded {
        Some(HostPressureKind::Cpu)
    } else {
        None
    })?;
    let gib = (1024_u64.pow(3)) as f64;
    let gb = (1000_u64.pow(3)) as f64;
    let mut parts: Vec<String> = Vec::new();
    match kind {
        HostPressureKind::Cpu => {
            let title = match snapshot
                .host_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                Some(name) => {
                    let particle = if has_hangul_final_consonant(name) == Some(true) {
                        "이"
                    } else {
                        "가"
                    };
                    format!("{name}{particle} 바빠요")
                }
                None => "컴퓨터가 바빠요".to_string(),
            };
            let reason = match snapshot.waiting_tasks_count {
                Some(count) if count > 0 => format!("작업 {count}개가 빈 CPU를 기다리고 있어요"),
                _ => "작업이 평소보다 느릴 수 있어요".to_string(),
            };
            if let Some(ratio) = snapshot.cpu_busy_ratio {
                let pct = (ratio * 100.0).round().clamp(0.0, 100.0) as u32;
                parts.push(format!("CPU {pct}%"));
            }
            if let Some(count) = snapshot.waiting_tasks_count
                && count > 0
            {
                parts.push(format!("대기 {count}"));
            }
            if snapshot.disk_low
                && let Some(free) = snapshot.disk_free_bytes
            {
                parts.push(format!("남은 공간 {} GB", format_scaled_decimal(free, gb)));
            }
            let metrics = parts.join(" · ");
            Some(HostResourceNotice {
                kind,
                title,
                reason: Some(reason),
                bar_metrics: metrics.clone(),
                metrics,
                can_free_disk: false,
                can_snooze: !snapshot.disk_low,
            })
        }
        HostPressureKind::Memory => {
            if let (Some(used), Some(total)) =
                (snapshot.memory_used_bytes, snapshot.memory_total_bytes)
                && total > 0
            {
                parts.push(format!(
                    "{} / {} GB 사용 중",
                    format_scaled_decimal(used, gib),
                    format_scaled_decimal(total, gib)
                ));
            }
            if snapshot.disk_low
                && let Some(free) = snapshot.disk_free_bytes
            {
                parts.push(format!("남은 공간 {} GB", format_scaled_decimal(free, gb)));
            }
            let metrics = parts.join(" · ");
            Some(HostResourceNotice {
                kind,
                title: "메모리가 거의 다 찼어요".to_string(),
                reason: None,
                bar_metrics: metrics.clone(),
                metrics,
                can_free_disk: false,
                can_snooze: !snapshot.disk_low,
            })
        }
        HostPressureKind::Disk => {
            let mut bar_parts = Vec::new();
            if let Some(free) = snapshot.disk_free_bytes {
                let free_str = format!("남은 공간 {} GB", format_scaled_decimal(free, gb));
                bar_parts.push(free_str.clone());
                parts.push(free_str);
            }
            parts.push("빌드가 멈출 수 있어요".to_string());
            Some(HostResourceNotice {
                kind,
                title: "저장 공간이 부족해요".to_string(),
                reason: None,
                bar_metrics: bar_parts.join(" · "),
                metrics: parts.join(" · "),
                can_free_disk: true,
                can_snooze: false,
            })
        }
    }
}

pub fn host_resource_notice_copy_for_device(
    snapshot: &HostResourcesSnapshot,
    connected: bool,
    device_id: &str,
    snooze: &HostAlertSnoozeStore,
    now_ms: i64,
) -> Option<HostResourceNotice> {
    let notice = host_resource_notice_copy(snapshot, connected)?;
    if snooze.is_suppressed(device_id, notice.kind, snapshot.disk_low, now_ms) {
        return None;
    }
    Some(notice)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServerSourceKind {
    Project,
    Agent,
    Host,
}

impl ServerSourceKind {
    pub const fn label(self, lang: NaraDisplayLang) -> &'static str {
        match (self, lang) {
            (Self::Project, NaraDisplayLang::Ko) => "프로젝트",
            (Self::Project, NaraDisplayLang::En) => "Project",
            (Self::Agent, NaraDisplayLang::Ko) => "에이전트",
            (Self::Agent, NaraDisplayLang::En) => "Agent",
            (Self::Host, NaraDisplayLang::Ko) => "호스트",
            (Self::Host, NaraDisplayLang::En) => "Host",
        }
    }

    pub const fn sort_rank(self, is_current_project: bool) -> u8 {
        match self {
            Self::Project if is_current_project => 0,
            Self::Project => 1,
            Self::Agent => 2,
            Self::Host => 3,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningServerItem {
    pub host: String,
    pub port: u16,
    pub url: String,
    pub label: String,
    pub source: ServerSourceKind,
    pub project_id: Option<String>,
}

pub fn sort_running_servers(servers: &mut [RunningServerItem], current_project_id: Option<&str>) {
    servers.sort_by_key(|s| {
        let is_current = current_project_id.is_some()
            && s.source == ServerSourceKind::Project
            && s.project_id.as_deref() == current_project_id;
        (s.source.sort_rank(is_current), s.port)
    });
}

pub fn is_executable_filename(name: &str) -> bool {
    let lower = name.trim().to_ascii_lowercase();
    lower.ends_with(".sh") || lower.ends_with(".app") || lower.ends_with(".command")
}

pub fn provider_initial_glyph(name: &str) -> String {
    name.trim()
        .chars()
        .next()
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_else(|| "?".to_string())
}

pub fn server_subtitle(srv: &RunningServerItem, lang: NaraDisplayLang) -> String {
    let addr = format!("{}:{}", srv.host, srv.port);
    let label = srv.label.trim();
    let source = srv.source.label(lang);
    if label.is_empty() || label == addr {
        source.to_string()
    } else {
        format!("{source} · {label}")
    }
}

pub fn apply_nara_row_style(base: Div, state: RowState, palette: &ThemePalette) -> Div {
    let styled = base
        .bg(state.surface_color(palette))
        .text_color(state.text_color(palette, false));
    if matches!(state, RowState::Focused | RowState::FocusedSelected) {
        styled.shadow(palette.settings_outline(rgb(palette.fg3).into()))
    } else {
        styled
    }
}

pub fn render_nara_brand_mark(palette: &ThemePalette, show_label: bool) -> Div {
    let mut row = div()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .flex_shrink_0()
        .child(brand_logo_with_ring(nara_layout::BRAND_ICON_PX, palette));
    if show_label {
        row = row.child(
            div()
                .text_size(px(type_scale::TITLE))
                .line_height(px(type_scale::LH_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .child("Nara"),
        );
    }
    row
}

pub fn render_scroll_fade_overlay(
    edges: ScrollFadeEdges,
    palette: &ThemePalette,
) -> Vec<AnyElement> {
    render_scroll_fade_overlay_with_heights(
        edges,
        nara_layout::TOP_FADE_HEIGHT_PX,
        nara_layout::BOTTOM_FADE_HEIGHT_PX,
        palette.bg,
    )
}

pub fn render_scroll_fade_overlay_with_heights(
    edges: ScrollFadeEdges,
    top_height_px: f32,
    bottom_height_px: f32,
    surface_bg: u32,
) -> Vec<AnyElement> {
    let mut overlays = Vec::new();
    let fade_edge = with_alpha(surface_bg, 0xff);
    if edges.top {
        overlays.push(
            div()
                .absolute()
                .top(px(nara_layout::ZERO_PX))
                .left(px(nara_layout::ZERO_PX))
                .right(px(nara_layout::ZERO_PX))
                .h(px(top_height_px))
                .bg(gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(fade_edge, 0.0),
                    gpui::linear_color_stop(transparent(), 1.0),
                ))
                .into_any_element(),
        );
    }
    if edges.bottom {
        overlays.push(
            div()
                .absolute()
                .bottom(px(nara_layout::ZERO_PX))
                .left(px(nara_layout::ZERO_PX))
                .right(px(nara_layout::ZERO_PX))
                .h(px(bottom_height_px))
                .bg(gpui::linear_gradient(
                    0.0,
                    gpui::linear_color_stop(fade_edge, 0.0),
                    gpui::linear_color_stop(transparent(), 1.0),
                ))
                .into_any_element(),
        );
    }
    overlays
}

pub(crate) fn render_skeleton_bar(palette: &ThemePalette) -> Div {
    div()
        .h(px(space::S3U))
        .w_full()
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
}

pub(crate) fn render_part_label(label: &str, palette: &ThemePalette) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .truncate()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg3))
        .child(label.to_string())
}

pub(crate) fn render_card_shell(palette: &ThemePalette, focused: bool) -> Div {
    let card = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.nara_lift()));
    if focused {
        card.shadow(palette.settings_outline(rgb(palette.fg3).into()))
    } else {
        card
    }
}

pub fn nara_action_button(
    id: impl Into<ElementId>,
    label: &str,
    primary: bool,
    disabled: bool,
    palette: &ThemePalette,
) -> Stateful<Div> {
    render_action_button(label, primary, disabled, palette).id(id)
}

pub(crate) fn render_action_button(
    label: &str,
    primary: bool,
    disabled: bool,
    palette: &ThemePalette,
) -> Div {
    let (bg, fg) = if disabled {
        (rgb(palette.s2), Hsla::from(rgb(palette.fg4)))
    } else if primary {
        (rgb(palette.action_bg), Hsla::from(rgb(palette.action_fg)))
    } else {
        (rgb(palette.s2), Hsla::from(rgb(palette.fg)))
    };
    div()
        .flex_shrink_0()
        .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(bg)
        .text_color(fg)
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(FontWeight::MEDIUM)
        .whitespace_nowrap()
        .flex()
        .items_center()
        .justify_center()
        .child(label.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::DARK_PALETTE;

    #[test]
    fn breakpoint_rules_prioritize_landscape_height_below_480() {
        assert_eq!(
            resolve_shell_breakpoint(1280.0, 420.0),
            ShellBreakpoint::Phone
        );
        assert_eq!(
            resolve_shell_breakpoint(700.0, 800.0),
            ShellBreakpoint::Phone
        );
        assert_eq!(
            resolve_shell_breakpoint(900.0, 700.0),
            ShellBreakpoint::Narrow
        );
        assert_eq!(
            resolve_shell_breakpoint(1120.0, 720.0),
            ShellBreakpoint::OverlayDock
        );
        assert_eq!(
            resolve_shell_breakpoint(1440.0, 900.0),
            ShellBreakpoint::Wide
        );
        assert_eq!(
            sidebar_width_for_viewport(900.0, 700.0),
            nara_layout::SIDEBAR_NARROW_PX
        );
        assert_eq!(
            sidebar_width_for_viewport(1440.0, 900.0),
            nara_layout::SIDEBAR_WIDE_PX
        );
        assert_eq!(sidebar_width_for_viewport(640.0, 700.0), 0.0);
    }

    #[test]
    fn scroll_fade_edges_trigger_only_when_remaining_exceeds_one_pixel() {
        let exact = scroll_fade_edges(0.0, 500.0, 500.0);
        assert!(!exact.top && !exact.bottom);

        let sub_pixel = scroll_fade_edges(0.8, 501.6, 500.0);
        assert!(!sub_pixel.top && !sub_pixel.bottom);

        let top_start = scroll_fade_edges(0.0, 700.0, 500.0);
        assert!(!top_start.top && top_start.bottom);

        let middle = scroll_fade_edges(100.0, 700.0, 500.0);
        assert!(middle.top && middle.bottom);

        let bottom_end = scroll_fade_edges(200.0, 700.0, 500.0);
        assert!(bottom_end.top && !bottom_end.bottom);

        let non_finite = scroll_fade_edges(f32::NAN, 700.0, 500.0);
        assert!(!non_finite.top && !non_finite.bottom);
    }

    #[test]
    fn rstack_layout_collapses_pip_when_stack_is_at_or_below_480_and_never_overlaps() {
        let tall = resolve_rstack_layout(700.0, true, 220.0, false);
        assert!(!tall.pip_collapsed);
        assert_eq!(tall.gap, nara_layout::RSTACK_GAP_PX);
        assert_eq!(tall.overview_max_height + tall.gap + tall.pip_height, 700.0);

        let short = resolve_rstack_layout(480.0, true, 220.0, false);
        assert!(short.pip_collapsed);
        assert_eq!(short.pip_height, nara_layout::PIP_COLLAPSED_HEIGHT_PX);
        assert_eq!(
            short.overview_max_height + short.gap + short.pip_height,
            480.0
        );

        let tiny = resolve_rstack_layout(36.0, true, 220.0, false);
        assert!(tiny.pip_collapsed);
        assert_eq!(tiny.pip_height, 36.0);
        assert_eq!(tiny.gap, 0.0);
        assert_eq!(tiny.overview_max_height, 0.0);

        let tight = resolve_rstack_layout(54.0, true, 220.0, false);
        assert!(tight.pip_collapsed);
        assert_eq!(tight.pip_height, 48.0);
        assert_eq!(tight.gap, 6.0);
        assert_eq!(tight.overview_max_height, 0.0);

        let no_pip = resolve_rstack_layout(600.0, false, 220.0, false);
        assert_eq!(no_pip.gap, 0.0);
        assert_eq!(no_pip.pip_height, 0.0);
        assert_eq!(no_pip.overview_max_height, 600.0);
    }

    #[test]
    fn conversation_filter_counts_and_matches_accurately() {
        let items = [
            ConversationFilterFlags {
                running: true,
                waiting: false,
                unread: true,
            },
            ConversationFilterFlags {
                running: false,
                waiting: true,
                unread: false,
            },
            ConversationFilterFlags {
                running: false,
                waiting: false,
                unread: false,
            },
        ];
        let counts = FilterCapsuleCounts::from_flags(items);
        assert_eq!(counts.all, 3);
        assert_eq!(counts.running, 1);
        assert_eq!(counts.waiting, 1);
        assert_eq!(counts.unread, 1);
        assert!(items[0].matches(ConversationFilter::Running));
        assert!(items[0].matches(ConversationFilter::Unread));
        assert!(!items[0].matches(ConversationFilter::Waiting));
        assert!(items[2].matches(ConversationFilter::All));
        assert!(!items[2].matches(ConversationFilter::Running));
    }

    #[test]
    fn host_resource_notice_handles_korean_particles_nulls_and_offline_hiding() {
        let cpu = HostResourcesSnapshot {
            host_name: Some("작업실".to_string()),
            cpu_busy_ratio: Some(0.94),
            overloaded: true,
            pressure_kind: Some(HostPressureKind::Cpu),
            memory_total_bytes: None,
            memory_used_bytes: None,
            disk_free_bytes: Some(4_200_000_000),
            disk_low: true,
            waiting_tasks_count: Some(2),
        };
        let notice = host_resource_notice_copy(&cpu, true).expect("notice");
        assert_eq!(notice.title, "작업실이 바빠요");
        assert_eq!(
            notice.reason.as_deref(),
            Some("작업 2개가 빈 CPU를 기다리고 있어요")
        );
        assert_eq!(notice.metrics, "CPU 94% · 대기 2 · 남은 공간 4.2 GB");
        assert!(host_resource_notice_copy(&cpu, false).is_none());

        let mem = HostResourcesSnapshot {
            host_name: Some("Mac".to_string()),
            cpu_busy_ratio: None,
            overloaded: false,
            pressure_kind: Some(HostPressureKind::Memory),
            memory_total_bytes: Some(32 * 1024_u64.pow(3)),
            memory_used_bytes: None,
            disk_free_bytes: None,
            disk_low: false,
            waiting_tasks_count: None,
        };
        let mem_notice = host_resource_notice_copy(&mem, true).expect("mem notice");
        assert_eq!(mem_notice.metrics, "");
        assert!(!mem_notice.metrics.contains('0'));

        let cpu_zero_wait = HostResourcesSnapshot {
            host_name: Some("Mac".to_string()),
            cpu_busy_ratio: Some(0.91),
            overloaded: true,
            pressure_kind: Some(HostPressureKind::Cpu),
            memory_total_bytes: None,
            memory_used_bytes: None,
            disk_free_bytes: None,
            disk_low: false,
            waiting_tasks_count: Some(0),
        };
        let cpu_zero_notice = host_resource_notice_copy(&cpu_zero_wait, true).expect("cpu notice");
        assert_eq!(cpu_zero_notice.metrics, "CPU 91%");
        assert!(!cpu_zero_notice.metrics.contains("대기 0"));

        let mem_zero_total = HostResourcesSnapshot {
            host_name: Some("Mac".to_string()),
            cpu_busy_ratio: None,
            overloaded: false,
            pressure_kind: Some(HostPressureKind::Memory),
            memory_total_bytes: Some(0),
            memory_used_bytes: Some(0),
            disk_free_bytes: None,
            disk_low: false,
            waiting_tasks_count: None,
        };
        let mem_zero_notice = host_resource_notice_copy(&mem_zero_total, true).expect("mem zero");
        assert_eq!(mem_zero_notice.metrics, "");

        let disk = HostResourcesSnapshot {
            host_name: Some("Mac".to_string()),
            cpu_busy_ratio: None,
            overloaded: false,
            pressure_kind: Some(HostPressureKind::Disk),
            memory_total_bytes: None,
            memory_used_bytes: None,
            disk_free_bytes: Some(4_200_000_000),
            disk_low: true,
            waiting_tasks_count: None,
        };
        let disk_notice = host_resource_notice_copy(&disk, true).expect("disk notice");
        assert_eq!(
            disk_notice.metrics,
            "남은 공간 4.2 GB · 빌드가 멈출 수 있어요"
        );
        assert_eq!(disk_notice.bar_metrics, "남은 공간 4.2 GB");
    }

    #[test]
    fn server_subtitle_omits_separator_when_label_empty_or_matches_host_port() {
        let same_addr = RunningServerItem {
            host: "localhost".into(),
            port: 3000,
            url: "http://localhost:3000".into(),
            label: "localhost:3000".into(),
            source: ServerSourceKind::Project,
            project_id: None,
        };
        assert_eq!(server_subtitle(&same_addr, NaraDisplayLang::Ko), "프로젝트");
        assert_eq!(server_subtitle(&same_addr, NaraDisplayLang::En), "Project");

        let empty_label = RunningServerItem {
            label: "   ".into(),
            ..same_addr.clone()
        };
        assert_eq!(
            server_subtitle(&empty_label, NaraDisplayLang::Ko),
            "프로젝트"
        );

        let distinct = RunningServerItem {
            label: "웹 앱".into(),
            ..same_addr
        };
        assert_eq!(
            server_subtitle(&distinct, NaraDisplayLang::Ko),
            "프로젝트 · 웹 앱"
        );
    }

    #[test]
    fn running_servers_sort_current_project_then_other_then_agent_then_host_by_port() {
        let mut servers = vec![
            RunningServerItem {
                host: "localhost".into(),
                port: 9000,
                url: "http://localhost:9000".into(),
                label: "Host".into(),
                source: ServerSourceKind::Host,
                project_id: None,
            },
            RunningServerItem {
                host: "localhost".into(),
                port: 3001,
                url: "http://localhost:3001".into(),
                label: "Other".into(),
                source: ServerSourceKind::Project,
                project_id: Some("p2".into()),
            },
            RunningServerItem {
                host: "localhost".into(),
                port: 4000,
                url: "http://localhost:4000".into(),
                label: "CurrentLate".into(),
                source: ServerSourceKind::Project,
                project_id: Some("p1".into()),
            },
            RunningServerItem {
                host: "localhost".into(),
                port: 5173,
                url: "http://localhost:5173".into(),
                label: "Agent".into(),
                source: ServerSourceKind::Agent,
                project_id: None,
            },
            RunningServerItem {
                host: "localhost".into(),
                port: 3000,
                url: "http://localhost:3000".into(),
                label: "CurrentEarly".into(),
                source: ServerSourceKind::Project,
                project_id: Some("p1".into()),
            },
        ];
        sort_running_servers(&mut servers, Some("p1"));
        let labels: Vec<&str> = servers.iter().map(|s| s.label.as_str()).collect();
        assert_eq!(
            labels,
            vec!["CurrentEarly", "CurrentLate", "Other", "Agent", "Host"]
        );
    }

    #[test]
    fn guards_ime_composition_and_executable_filenames() {
        assert!(should_guard_ime_shortcut(true, None));
        assert!(should_guard_ime_shortcut(false, Some(229)));
        assert!(!should_guard_ime_shortcut(false, Some(27)));
        assert!(is_executable_filename("install.sh"));
        assert!(is_executable_filename("Nara.app"));
        assert!(is_executable_filename("RUN.COMMAND"));
        assert!(!is_executable_filename("notes.md"));
        assert_eq!(provider_initial_glyph("acme"), "A");
        assert_eq!(provider_initial_glyph(""), "?");
    }

    #[test]
    fn display_lang_and_rstack_pip_collapse_state() {
        let palette = &DARK_PALETTE;
        let _en_box = nara_host_notice_box(
            &HostResourceNotice {
                kind: HostPressureKind::Disk,
                title: "Disk low".into(),
                reason: Some("Low space".into()),
                metrics: "Free 4 GB".into(),
                bar_metrics: "Free 4 GB".into(),
                can_free_disk: true,
                can_snooze: false,
            },
            NaraDisplayLang::En,
            palette,
        );
        let _en_bar = nara_host_notice_bar(
            &HostResourceNotice {
                kind: HostPressureKind::Disk,
                title: "Disk low".into(),
                reason: None,
                metrics: "Free 4 GB".into(),
                bar_metrics: "Free 4 GB".into(),
                can_free_disk: false,
                can_snooze: false,
            },
            NaraDisplayLang::En,
            palette,
        );
        assert_eq!(NaraDisplayLang::En.text("확정", "Confirm"), "Confirm");
        assert_eq!(NaraDisplayLang::Ko.text("확정", "Confirm"), "확정");
        assert_eq!(
            NaraDisplayLang::En.text("볼 것이 없어요.", "Nothing to show."),
            "Nothing to show."
        );
        let layout = resolve_rstack_layout(
            nara_layout::PIP_MIN_STACK_HEIGHT_PX + space::S9U,
            true,
            nara_layout::PIP_DEFAULT_HEIGHT_PX,
            false,
        );
        assert!(!layout.pip_collapsed);
        let collapsed = resolve_rstack_layout(
            nara_layout::PIP_MIN_STACK_HEIGHT_PX,
            true,
            nara_layout::PIP_DEFAULT_HEIGHT_PX,
            false,
        );
        assert!(collapsed.pip_collapsed);
        let user_collapsed = resolve_rstack_layout(
            nara_layout::PIP_MIN_STACK_HEIGHT_PX + space::S9U,
            true,
            nara_layout::PIP_DEFAULT_HEIGHT_PX,
            true,
        );
        assert!(user_collapsed.pip_collapsed);
    }

    #[test]
    fn host_alert_snooze_forbids_disk_low_isolates_devices_and_reshows_on_kind_change() {
        let mut store = HostAlertSnoozeStore::new();
        assert!(!store.snooze_until_clear("mac-a", HostPressureKind::Disk));
        assert!(!store.snooze_for_hour("mac-a", HostPressureKind::Disk, 1_000));
        assert!(!store.is_suppressed("mac-a", HostPressureKind::Disk, true, 1_000));

        assert!(store.snooze_until_clear("mac-a", HostPressureKind::Cpu));
        assert!(store.is_suppressed("mac-a", HostPressureKind::Cpu, false, 1_000));
        assert!(!store.is_suppressed("mac-b", HostPressureKind::Cpu, false, 1_000));
        assert!(!store.is_suppressed("mac-a", HostPressureKind::Cpu, true, 1_000));
        assert!(!store.is_suppressed("mac-a", HostPressureKind::Memory, false, 1_000));

        store.observe("mac-a", None, false, 10_000);
        assert!(store.is_suppressed("mac-a", HostPressureKind::Cpu, false, 10_000 + 60_000));
        store.observe("mac-a", Some(HostPressureKind::Cpu), false, 10_000 + 60_000);
        store.observe("mac-a", None, false, 100_000);
        store.observe("mac-a", None, false, 100_000 + HOST_ALERT_CLEAR_HOLD_MS);
        assert!(!store.is_suppressed(
            "mac-a",
            HostPressureKind::Cpu,
            false,
            100_000 + HOST_ALERT_CLEAR_HOLD_MS
        ));

        assert!(store.snooze_for_hour("mac-a", HostPressureKind::Cpu, 1_000));
        assert_eq!(
            store.one_hour_expiry_delay_ms("mac-a", 1_000),
            Some(HOST_ALERT_HOUR_MS as u64)
        );
        assert_eq!(store.one_hour_expiry_delay_ms("mac-b", 1_000), None);
        assert!(store.is_suppressed(
            "mac-a",
            HostPressureKind::Cpu,
            false,
            1_000 + HOST_ALERT_HOUR_MS - 1
        ));
        assert!(!store.is_suppressed(
            "mac-a",
            HostPressureKind::Cpu,
            false,
            1_000 + HOST_ALERT_HOUR_MS
        ));

        store.observe("mac-a", Some(HostPressureKind::Memory), false, 2_000);
        assert!(!store.is_suppressed("mac-a", HostPressureKind::Cpu, false, 2_000));
        assert!(!store.is_suppressed("mac-a", HostPressureKind::Memory, false, 2_000));

        let cpu_snap = HostResourcesSnapshot {
            host_name: Some("작업실".into()),
            cpu_busy_ratio: Some(0.92),
            overloaded: true,
            pressure_kind: Some(HostPressureKind::Cpu),
            memory_total_bytes: None,
            memory_used_bytes: None,
            disk_free_bytes: None,
            disk_low: false,
            waiting_tasks_count: Some(1),
        };
        assert!(store.snooze_for_hour("mac-a", HostPressureKind::Cpu, 5_000));
        assert!(
            host_resource_notice_copy_for_device(&cpu_snap, true, "mac-a", &store, 6_000).is_none()
        );
        assert!(
            host_resource_notice_copy_for_device(&cpu_snap, true, "mac-b", &store, 6_000).is_some()
        );
        let cpu_with_disk_low = HostResourcesSnapshot {
            disk_low: true,
            disk_free_bytes: Some(2_000_000_000),
            ..cpu_snap
        };
        let notice =
            host_resource_notice_copy_for_device(&cpu_with_disk_low, true, "mac-a", &store, 6_000)
                .expect("disk low must stay visible");
        assert!(!notice.can_snooze);
        assert!(!is_snoozable_host_snapshot(&cpu_with_disk_low));
    }
}
