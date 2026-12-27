#![allow(dead_code)]

use crate::theme::{component_size, dim};
use crate::ui_components::render_column_tight_clamped;
use std::sync::Arc;

use desk_protocol::{
    ItemStatus, LiveStreamSupport, SubagentChildProjection, SubagentControlCoordinator,
    SubagentParentProjection, SubagentReturnBreadcrumb, SubagentStopContext,
};
use gpui::{
    Div, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement, Rgba, SharedString,
    Styled, div, prelude::*, px, rgb, rgba,
};

use crate::bot_avatars::{ResolvedBotAvatar, render_resolved_bot_avatar};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, danger_pill_colors, radius, space,
    type_scale, with_alpha,
};

pub const WORKING_CARD_MAX_WIDTH_PX: f32 = dim::legacy::D620;
pub const WORKING_BOT_AVATAR_SIZE_PX: f32 = 26.0;
pub const WORKING_LATE_THRESHOLD_MS: u64 = 20_000;
pub const WORKING_SKIPPED_STEP_OPACITY: f32 = 0.5;
pub const WORKING_ROOM_WAIT_OPACITY: f32 = 0.62;

pub const HEADER_TINT_ALPHA: u8 = 0x1a;
pub const HEADER_TINT_BORDER_ALPHA: u8 = 0x47;
pub const ROOM_PILL_BG_ALPHA: u8 = 0x21;
pub const ROOM_PILL_BORDER_ALPHA: u8 = 0x61;

pub const ADR0005_FORBIDDEN_WORKING_TOKENS: [&str; 22] = [
    "orchestrator",
    "run.done",
    "no_git_sha",
    "codeden",
    "soul",
    "bot workspace",
    "inspector",
    "원장",
    "대기함",
    "card_state",
    "waiting.kind",
    "e-stop",
    "비상정지",
    "l0",
    "l1",
    "l2",
    "l3",
    "처리 중",
    "로딩 중",
    "잠시만요",
    "당신",
    "%",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingStage {
    Thinking,
    UsingTools,
    Writing,
    Waiting,
    Done,
}

impl WorkingStage {
    pub const ALL: [Self; 5] = [
        Self::Thinking,
        Self::UsingTools,
        Self::Writing,
        Self::Waiting,
        Self::Done,
    ];

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Thinking => "생각 중",
            Self::UsingTools => "도구 쓰는 중",
            Self::Writing => "글 쓰는 중",
            Self::Waiting => "기다리는 중",
            Self::Done => "완료",
        }
    }

    pub fn live_label_ko(self) -> &'static str {
        match self {
            Self::Thinking => "생각 중…",
            Self::UsingTools => "작업 중…",
            Self::Writing => "쓰는 중…",
            Self::Waiting => "기다리는 중…",
            Self::Done => "",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Thinking => "◐",
            Self::UsingTools => "▸",
            Self::Writing => "✎",
            Self::Waiting => "◌",
            Self::Done => "✓",
        }
    }

    pub fn tone(self) -> StatusTone {
        match self {
            Self::Thinking | Self::UsingTools | Self::Writing => StatusTone::Running,
            Self::Waiting => StatusTone::Needs,
            Self::Done => StatusTone::Done,
        }
    }

    pub fn color_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Thinking | Self::UsingTools => palette.running,
            Self::Writing => palette.ember,
            Self::Waiting => palette.needs,
            Self::Done => palette.done,
        }
    }

    pub fn shows_live_bar(self) -> bool {
        !matches!(self, Self::Done)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingVisualState {
    Active,
    Late,
    Stopped,
    Failed,
    Done,
}

impl WorkingVisualState {
    pub fn header_status_label(self, done_summary: Option<&str>) -> String {
        match self {
            Self::Active => "작업 중".to_string(),
            Self::Late => "응답이 늦습니다".to_string(),
            Self::Stopped => "사람이 멈췄습니다".to_string(),
            Self::Failed => "멈춤 — 명령이 실패했습니다".to_string(),
            Self::Done => match done_summary.map(str::trim).filter(|s| !s.is_empty()) {
                Some(summary) => format!("완료 · {summary}"),
                None => "완료".to_string(),
            },
        }
    }

    pub fn header_bg(self, palette: &ThemePalette) -> Rgba {
        match self {
            Self::Active | Self::Stopped => rgb(palette.s1),
            Self::Late => with_alpha(palette.needs, HEADER_TINT_ALPHA),
            Self::Failed => with_alpha(palette.failed, HEADER_TINT_ALPHA),
            Self::Done => rgb(palette.sunk),
        }
    }

    pub fn header_ground_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Done => palette.sunk,
            Self::Active | Self::Late | Self::Stopped | Self::Failed => palette.s1,
        }
    }

    pub fn header_bottom_border(self, palette: &ThemePalette) -> Option<Rgba> {
        match self {
            Self::Late => Some(with_alpha(palette.needs, HEADER_TINT_BORDER_ALPHA)),
            Self::Failed => Some(with_alpha(palette.failed, HEADER_TINT_BORDER_ALPHA)),
            Self::Active | Self::Stopped | Self::Done => None,
        }
    }

    pub fn status_color_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Active | Self::Done => palette.fg2,
            Self::Late => palette.needs,
            Self::Stopped => palette.fg3,
            Self::Failed => palette.failed,
        }
    }

    pub fn elapsed_color_hex(self, is_plain: bool, palette: &ThemePalette) -> u32 {
        match self {
            Self::Late => palette.needs,
            _ if is_plain => palette.fg2,
            _ => palette.fg3,
        }
    }

    pub fn bot_pip_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Active | Self::Late | Self::Stopped => palette.running,
            Self::Failed => palette.failed,
            Self::Done => palette.idle,
        }
    }

    pub fn uses_danger_stop(self) -> bool {
        matches!(self, Self::Late)
    }

    pub fn is_active_turn(self) -> bool {
        matches!(self, Self::Active | Self::Late)
    }

    pub fn shows_live_bar(self, stage: WorkingStage) -> bool {
        matches!(self, Self::Active) && stage.shows_live_bar()
    }

    pub fn action_label_ko(self, details_expanded: bool) -> &'static str {
        match self {
            Self::Active | Self::Late => "멈추기",
            Self::Stopped | Self::Failed => "다시 하기",
            Self::Done => {
                if details_expanded {
                    "세부 접기"
                } else {
                    "세부 보기"
                }
            }
        }
    }
}

#[derive(Clone)]
pub struct WorkingBotIdentity {
    pub name: String,
    pub avatar: ResolvedBotAvatar,
}

#[derive(Clone)]
pub enum WorkingHeaderKind {
    Bot(WorkingBotIdentity),
    Plain,
}

impl WorkingHeaderKind {
    pub fn is_plain(&self) -> bool {
        matches!(self, Self::Plain)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingStepKind {
    Thinking,
    ReadFiles,
    RunCommand,
    Write,
    Generic,
}

impl WorkingStepKind {
    pub fn icon(self) -> IconName {
        match self {
            Self::Thinking => IconName::Sparkles,
            Self::ReadFiles => IconName::Folder,
            Self::RunCommand => IconName::Terminal,
            Self::Write => IconName::Pencil,
            Self::Generic => IconName::Sessions,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingStepStatus {
    Running,
    Done,
    Skipped,
    Failed,
}

impl WorkingStepStatus {
    pub fn icon_color_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Running => palette.running,
            Self::Failed => palette.failed,
            Self::Done | Self::Skipped => palette.fg4,
        }
    }

    pub fn label_color_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Running => palette.fg,
            Self::Done | Self::Skipped | Self::Failed => palette.fg2,
        }
    }

    pub fn is_semibold(self) -> bool {
        matches!(self, Self::Running)
    }

    pub fn opacity(self) -> f32 {
        match self {
            Self::Skipped => WORKING_SKIPPED_STEP_OPACITY,
            Self::Running | Self::Done | Self::Failed => 1.0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingStep {
    pub kind: WorkingStepKind,
    pub label: String,
    pub detail: Option<String>,
    pub status: WorkingStepStatus,
}

impl WorkingStep {
    pub fn running(
        kind: WorkingStepKind,
        label: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            kind,
            label: label.into(),
            detail,
            status: WorkingStepStatus::Running,
        }
    }

    pub fn done(kind: WorkingStepKind, label: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            detail,
            status: WorkingStepStatus::Done,
        }
    }

    pub fn skipped(
        kind: WorkingStepKind,
        label: impl Into<String>,
        detail: Option<String>,
    ) -> Self {
        Self {
            kind,
            label: label.into(),
            detail,
            status: WorkingStepStatus::Skipped,
        }
    }

    pub fn failed(kind: WorkingStepKind, label: impl Into<String>, detail: Option<String>) -> Self {
        Self {
            kind,
            label: label.into(),
            detail,
            status: WorkingStepStatus::Failed,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkingNoteKind {
    Warn,
    Bad,
    Info,
}

impl WorkingNoteKind {
    pub fn color_hex(self, palette: &ThemePalette) -> u32 {
        match self {
            Self::Warn => palette.needs,
            Self::Bad => palette.failed,
            Self::Info => palette.fg4,
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            Self::Warn => "△",
            Self::Bad => "✕",
            Self::Info => "ⓘ",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingNote {
    pub kind: WorkingNoteKind,
    pub lead: Option<String>,
    pub body: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkingFileEntry {
    pub path: String,
    pub line_count_label: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkingTimeBreakdown {
    pub thinking_ms: u64,
    pub tool_ms: u64,
    pub writing_ms: u64,
}

impl WorkingTimeBreakdown {
    pub fn total_ms(self) -> u64 {
        self.thinking_ms
            .saturating_add(self.tool_ms)
            .saturating_add(self.writing_ms)
    }

    pub fn is_empty(self) -> bool {
        self.total_ms() == 0
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkingDetails {
    pub commands: Vec<String>,
    pub files: Vec<WorkingFileEntry>,
    pub time_breakdown: Option<WorkingTimeBreakdown>,
}

impl WorkingDetails {
    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
            && self.files.is_empty()
            && self
                .time_breakdown
                .is_none_or(WorkingTimeBreakdown::is_empty)
    }
}

#[derive(Clone)]
pub struct WorkingCardData {
    pub id: String,
    pub header: WorkingHeaderKind,
    pub stage: WorkingStage,
    pub visual_state: WorkingVisualState,
    pub elapsed_ms: u64,
    pub phase_label: Option<String>,
    pub done_summary: Option<String>,
    pub steps: Vec<WorkingStep>,
    pub streaming_prose: Option<String>,
    pub note: Option<WorkingNote>,
    pub details: WorkingDetails,
    pub details_expanded: bool,
    pub waiting_in_room: bool,
    pub subtask_count: usize,
}

impl WorkingCardData {
    pub fn header_status_label(&self) -> String {
        if self.visual_state == WorkingVisualState::Active
            && let Some(label) = self
                .phase_label
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            return label.to_string();
        }
        self.visual_state
            .header_status_label(self.done_summary.as_deref())
    }

    pub fn shows_steps(&self) -> bool {
        if self.steps.is_empty() {
            return false;
        }
        self.visual_state != WorkingVisualState::Done || self.details_expanded
    }

    pub fn shows_details(&self) -> bool {
        self.details_expanded && !self.details.is_empty()
    }

    pub fn shows_streaming_prose(&self) -> bool {
        self.visual_state != WorkingVisualState::Done
            && self
                .streaming_prose
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty())
    }

    pub fn shows_note(&self) -> bool {
        self.note.is_some()
            && (self.visual_state != WorkingVisualState::Done || self.details_expanded)
    }

    pub fn shows_live_bar(&self) -> bool {
        self.visual_state.shows_live_bar(self.stage)
    }

    pub fn has_body(&self) -> bool {
        self.shows_steps()
            || self.shows_streaming_prose()
            || self.shows_note()
            || self.shows_live_bar()
            || self.shows_details()
    }

    pub fn formatted_elapsed(&self) -> String {
        format_elapsed_ko(
            self.elapsed_ms,
            self.visual_state == WorkingVisualState::Done,
        )
    }

    pub fn card_opacity(&self) -> f32 {
        if self.waiting_in_room {
            WORKING_ROOM_WAIT_OPACITY
        } else {
            1.0
        }
    }

    pub fn is_auth_expired(&self) -> bool {
        self.visual_state == WorkingVisualState::Failed
            && self
                .note
                .as_ref()
                .and_then(|note| note.lead.as_deref())
                .is_some_and(|lead| lead == AUTH_EXPIRED_LEAD)
    }

    pub fn note_dismiss_key_with_turn(&self, turn_key: &str) -> Option<String> {
        if !matches!(
            self.visual_state,
            WorkingVisualState::Stopped | WorkingVisualState::Failed
        ) {
            return None;
        }
        let note = self.note.as_ref()?;
        let lead = note.lead.as_deref().unwrap_or("");
        Some(format!("{}:{turn_key}:{lead}:{}", self.id, note.body))
    }
}

pub type WorkingActionHandler = Arc<dyn Fn(&mut gpui::App) + Send + Sync>;
pub type WorkingCopyHandler = Arc<dyn Fn(String, &mut gpui::App) + Send + Sync>;

#[derive(Clone, Default)]
pub struct WorkingCardCallbacks {
    pub on_stop: Option<WorkingActionHandler>,
    pub on_retry: Option<WorkingActionHandler>,
    pub on_toggle_details: Option<WorkingActionHandler>,
    pub on_copy_command: Option<WorkingCopyHandler>,
    pub on_relogin: Option<WorkingActionHandler>,
    pub on_dismiss: Option<WorkingActionHandler>,
    pub on_open_subtasks: Option<WorkingActionHandler>,
}

#[derive(Clone)]
pub struct WorkingRoomEntry {
    pub card: WorkingCardData,
    pub callbacks: WorkingCardCallbacks,
}

#[derive(Clone)]
pub struct WorkingRoomData {
    pub id: String,
    pub room_name: String,
    pub entries: Vec<WorkingRoomEntry>,
    pub on_stop_all: Option<WorkingActionHandler>,
}

pub fn format_elapsed_ko(elapsed_ms: u64, show_tenths: bool) -> String {
    let total_secs = elapsed_ms / 1000;
    let total_mins = total_secs / 60;
    if total_mins >= 60 {
        let hours = total_mins / 60;
        let rem_mins = total_mins % 60;
        return format!("{hours}시간 {rem_mins}분");
    }
    if total_mins >= 1 {
        let rem_secs = total_secs % 60;
        return format!("{total_mins}분 {rem_secs}초");
    }
    if show_tenths && elapsed_ms >= 100 {
        let tenths = (elapsed_ms + 50) / 100;
        let whole = tenths / 10;
        let frac = tenths % 10;
        if frac > 0 {
            return format!("{whole}.{frac}초");
        }
        return format!("{whole}초");
    }
    format!("{total_secs}초")
}

pub fn format_done_summary(command_count: usize, file_count: usize) -> Option<String> {
    let mut parts = Vec::new();
    if command_count > 0 {
        parts.push(format!("명령 {command_count}개"));
    }
    if file_count > 0 {
        parts.push(format!("파일 {file_count}개"));
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join(" · "))
    }
}

pub fn default_late_note(silent_secs: u64) -> WorkingNote {
    let secs = silent_secs.max(20);
    WorkingNote {
        kind: WorkingNoteKind::Warn,
        lead: Some(format!("{secs}초째 아무 소식이 없습니다.")),
        body: "명령이 뭔가를 기다리고 있을 수 있습니다. 멈추면 여기까지 한 것은 그대로 남습니다."
            .to_string(),
    }
}

pub fn default_stopped_note() -> WorkingNote {
    WorkingNote {
        kind: WorkingNoteKind::Info,
        lead: Some("여기까지 끝내고 멈췄습니다.".to_string()),
        body: "다시 하기를 누르면 같은 자리에서 이어서 합니다.".to_string(),
    }
}

pub const AUTH_REQUIRED_ERROR_CODE: &str = "auth_required";
pub const AUTH_EXPIRED_LEAD: &str = "프로바이더 로그인이 만료되었습니다.";

pub fn default_stopped_note_with_reason(reason: Option<&str>) -> WorkingNote {
    let cleaned = reason.map(str::trim).filter(|s| !s.is_empty()).map(|s| {
        crate::ui_components::nara::humanize_stalled_reason(
            s,
            crate::ui_components::nara::NaraDisplayLang::Ko,
        )
    });
    match cleaned {
        Some(detail) => WorkingNote {
            kind: WorkingNoteKind::Info,
            lead: Some("여기까지 끝내고 멈췄습니다.".to_string()),
            body: format!("멈춘 이유: {detail}"),
        },
        None => default_stopped_note(),
    }
}

pub fn is_auth_expired_error_message(raw: &str) -> bool {
    let lower = raw.to_ascii_lowercase();
    lower.contains("oauth session expired")
        || lower.contains("failed to authenticate")
        || lower.contains("could not be refreshed")
        || lower.contains("token expired")
        || lower.contains("invalid_grant")
        || lower.contains("not logged in")
        || lower.contains("re-authenticate")
        || lower.contains("login required")
}

pub fn is_auth_expired_error(code: Option<&str>, reason: Option<&str>) -> bool {
    if let Some(code) = code.map(str::trim).filter(|s| !s.is_empty()) {
        return code.eq_ignore_ascii_case(AUTH_REQUIRED_ERROR_CODE);
    }
    reason
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(is_auth_expired_error_message)
}

pub fn default_failed_note_with_code(code: Option<&str>, reason: Option<&str>) -> WorkingNote {
    let trimmed = reason.map(str::trim).filter(|s| !s.is_empty());
    if is_auth_expired_error(code, trimmed) {
        let body = match trimmed {
            Some(raw) => format!(
                "OAuth 세션이 만료되어 자동 갱신에 실패했습니다. 설정 → 연결에서 다시 로그인한 뒤 다시 시도해 주세요. ({raw})"
            ),
            None => "OAuth 세션이 만료되어 자동 갱신에 실패했습니다. 설정 → 연결에서 다시 로그인한 뒤 다시 시도해 주세요."
                .to_string(),
        };
        return WorkingNote {
            kind: WorkingNoteKind::Bad,
            lead: Some(AUTH_EXPIRED_LEAD.to_string()),
            body,
        };
    }
    let detail = trimmed
        .map(|s| {
            let humanized = crate::ui_components::nara::humanize_stalled_reason(
                s,
                crate::ui_components::nara::NaraDisplayLang::Ko,
            );
            format!("{humanized} 다시 하기를 누르면 같은 자리에서 이어서 합니다.")
        })
        .unwrap_or_else(|| {
            "무엇이 실패했는지 그대로 남겼습니다. 다시 하기를 누르면 같은 자리에서 이어서 합니다."
                .to_string()
        });
    WorkingNote {
        kind: WorkingNoteKind::Bad,
        lead: Some("명령이 실패했습니다.".to_string()),
        body: detail,
    }
}

pub fn default_failed_note(reason: Option<&str>) -> WorkingNote {
    default_failed_note_with_code(None, reason)
}

pub fn room_active_count(entries: &[WorkingRoomEntry]) -> usize {
    entries
        .iter()
        .filter(|entry| entry.card.visual_state.is_active_turn())
        .count()
}

pub fn room_count_label_ko(active_count: usize) -> String {
    if active_count == 0 {
        "모두 마침".to_string()
    } else {
        format!("{active_count}명이 답하는 중")
    }
}

pub fn room_stop_all_label_ko(active_count: usize) -> &'static str {
    match active_count {
        0 | 1 => "멈추기",
        2 => "둘 다 멈추기",
        _ => "모두 멈추기",
    }
}

pub fn calm_status_glyph(visual_state: WorkingVisualState, stage: WorkingStage) -> &'static str {
    match visual_state {
        WorkingVisualState::Active => stage.glyph(),
        WorkingVisualState::Late => "◉",
        WorkingVisualState::Done => "✓",
        WorkingVisualState::Stopped => "⏸",
        WorkingVisualState::Failed => "✕",
    }
}

fn render_calm_status_indicator(glyph: &'static str, size_px: f32, color_hex: u32) -> Div {
    div()
        .size(px(size_px))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(size_px - type_scale::legacy::STEP_1_5))
        .line_height(px(size_px))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(color_hex))
        .child(glyph)
}

fn render_stop_square(color: Hsla) -> Div {
    div()
        .size(px(space::legacy::PX9))
        .rounded(px(radius::legacy::R2))
        .flex_shrink_0()
        .bg(color)
}

fn render_header_action_button(
    card_id: &str,
    visual_state: WorkingVisualState,
    details_expanded: bool,
    callbacks: &WorkingCardCallbacks,
    palette: &'static ThemePalette,
) -> Option<gpui::Stateful<Div>> {
    let label = visual_state.action_label_ko(details_expanded);
    let btn_id = SharedString::from(format!("wk-action-{card_id}"));

    match visual_state {
        WorkingVisualState::Active | WorkingVisualState::Late => {
            let on_stop = callbacks.on_stop.clone()?;
            let is_danger = visual_state.uses_danger_stop();
            let (fg, bg, border) = if is_danger {
                danger_pill_colors(palette)
            } else {
                (rgb(palette.fg), rgb(palette.s2), rgba(palette.line2))
            };
            Some(
                div()
                    .id(btn_id)
                    .min_h(px(component_size::CONTROL_SM))
                    .px(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(bg)
                    .border_1()
                    .border_color(border)
                    .hover(move |s| {
                        if is_danger {
                            s.bg(with_alpha(palette.failed, 0x38))
                        } else {
                            s.bg(rgb(palette.s3))
                        }
                    })
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        on_stop(cx);
                    })
                    .child(render_stop_square(Hsla::from(fg)))
                    .child(label),
            )
        }
        WorkingVisualState::Stopped | WorkingVisualState::Failed => {
            let on_retry = callbacks.on_retry.clone()?;
            Some(
                div()
                    .id(btn_id)
                    .min_h(px(component_size::CONTROL_SM))
                    .px(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        on_retry(cx);
                    })
                    .child(icon_svg(
                        IconName::Refresh,
                        13.0,
                        Hsla::from(rgb(palette.fg2)),
                    ))
                    .child(label),
            )
        }
        WorkingVisualState::Done => {
            let on_toggle = callbacks.on_toggle_details.clone()?;
            let chevron = if details_expanded {
                IconName::ChevronDown
            } else {
                IconName::ChevronRight
            };
            Some(
                div()
                    .id(btn_id)
                    .min_h(px(component_size::CONTROL_SM))
                    .px(px(space::S2_5U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .flex()
                    .items_center()
                    .gap(px(space::legacy::PX5))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .whitespace_nowrap()
                    .flex_shrink_0()
                    .cursor_pointer()
                    .on_click(move |_, _, cx| {
                        cx.stop_propagation();
                        on_toggle(cx);
                    })
                    .child(icon_svg(chevron, 13.0, Hsla::from(rgb(palette.fg2))))
                    .child(label),
            )
        }
    }
}

fn render_working_header(
    data: &WorkingCardData,
    callbacks: &WorkingCardCallbacks,
    palette: &'static ThemePalette,
    fill_width: bool,
) -> Div {
    let is_plain = data.header.is_plain();
    let elapsed_text = data.formatted_elapsed();
    let status_text = data.header_status_label();
    let elapsed_color = data.visual_state.elapsed_color_hex(is_plain, palette);
    let status_color = data.visual_state.status_color_hex(palette);

    let mut header = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .px(px(space::S0_5U))
        .py(px(space::S1U));

    if let WorkingHeaderKind::Bot(bot) = &data.header {
        let pip_hex = data.visual_state.bot_pip_hex(palette);
        let ground_hex = if fill_width { palette.sunk } else { palette.bg };
        header = header.child(render_resolved_bot_avatar(
            &bot.avatar,
            palette,
            Some(pip_hex),
            WORKING_BOT_AVATAR_SIZE_PX,
            ground_hex,
        ));
    }

    let leading_status: gpui::AnyElement = match data.visual_state {
        WorkingVisualState::Active => render_calm_status_indicator(
            calm_status_glyph(data.visual_state, data.stage),
            14.0,
            data.stage.color_hex(palette),
        )
        .into_any_element(),
        WorkingVisualState::Late => {
            icon_svg(IconName::Alert, 14.0, Hsla::from(rgb(palette.needs))).into_any_element()
        }
        WorkingVisualState::Done => {
            icon_svg(IconName::Check, 14.0, Hsla::from(rgb(palette.done))).into_any_element()
        }
        WorkingVisualState::Stopped => {
            icon_svg(IconName::Pause, 14.0, Hsla::from(rgb(palette.fg3))).into_any_element()
        }
        WorkingVisualState::Failed => {
            icon_svg(IconName::Close, 14.0, Hsla::from(rgb(palette.failed))).into_any_element()
        }
    };
    header = header.child(leading_status);

    let elapsed_el = div()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .when(is_plain, |d| d.font_weight(FontWeight::SEMIBOLD))
        .text_color(rgb(elapsed_color))
        .whitespace_nowrap()
        .flex_shrink_0()
        .child(elapsed_text);

    let status_el = div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(status_color))
        .child(status_text);

    header = header.child(elapsed_el).child(status_el);

    if data.subtask_count > 0 {
        let mut subtask_btn = div()
            .id(SharedString::from(format!(
                "working-open-subtasks-{}",
                data.id
            )))
            .flex_shrink_0()
            .px(px(space::S2U))
            .py(px(space::S0_5U))
            .rounded(px(radius::SM))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .text_size(px(type_scale::XS3))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg2))
            .whitespace_nowrap()
            .child(format!("하위 작업 {}개 ›", data.subtask_count));
        if let Some(cb) = callbacks.on_open_subtasks.clone() {
            subtask_btn = subtask_btn
                .cursor_pointer()
                .hover(|s| s.bg(rgb(palette.s3)))
                .on_click(move |_, _, cx| cb(cx));
        }
        header = header.child(subtask_btn);
    }

    if let Some(action_btn) = render_header_action_button(
        &data.id,
        data.visual_state,
        data.details_expanded,
        callbacks,
        palette,
    ) {
        header = header.child(action_btn);
    }

    header
}

fn render_step_row(
    _card_id: &str,
    _step_ix: usize,
    step: &WorkingStep,
    palette: &'static ThemePalette,
) -> Div {
    let icon_color = step.status.icon_color_hex(palette);
    let label_color = step.status.label_color_hex(palette);
    let opacity = step.status.opacity();

    let leading: gpui::AnyElement = if step.status == WorkingStepStatus::Running {
        render_calm_status_indicator("◐", 14.0, icon_color).into_any_element()
    } else {
        icon_svg(step.kind.icon(), 15.0, Hsla::from(rgb(icon_color))).into_any_element()
    };

    let mut row = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .py(px(space::legacy::PX3))
        .when(opacity < 1.0, |d| d.opacity(opacity))
        .child(div().flex_shrink_0().child(leading))
        .child(
            div()
                .min_w(px(dim::legacy::D80))
                .max_w_full()
                .truncate()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .when(step.status.is_semibold(), |d| {
                    d.font_weight(FontWeight::SEMIBOLD)
                })
                .text_color(rgb(label_color))
                .child(step.label.clone()),
        );

    let detail_text = step.detail.as_deref().unwrap_or("");
    row = row.child(
        div()
            .flex_1()
            .min_w_0()
            .truncate()
            .font_family(MONO_FONT_FAMILY)
            .text_size(px(type_scale::XS3))
            .line_height(px(type_scale::LH_XS3))
            .text_color(rgb(palette.fg4))
            .child(detail_text.to_string()),
    );

    if step.status == WorkingStepStatus::Done {
        row = row.child(div().flex_shrink_0().child(icon_svg(
            IconName::Check,
            14.0,
            Hsla::from(rgb(palette.done)),
        )));
    }

    row
}

fn render_streaming_prose(prose: &str, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .py(px(space::S1U))
        .flex()
        .items_end()
        .gap(px(space::legacy::PX3))
        .child(
            div()
                .flex_1()
                .min_w(px(dim::legacy::D120))
                .max_w_full()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::legacy::LH_24))
                .text_color(rgb(palette.fg2))
                .child(prose.to_string()),
        )
        .child(
            div()
                .w(px(space::S0_5U))
                .h(px(space::legacy::PX15))
                .mb(px(space::S1U))
                .rounded(px(radius::legacy::R2))
                .flex_shrink_0()
                .bg(rgb(palette.ember)),
        )
}

fn render_note_bar(
    note: &WorkingNote,
    palette: &'static ThemePalette,
    probe: Option<crate::bots_pane::LayoutProbe>,
) -> Div {
    let icon_color = note.kind.color_hex(palette);
    let icon_el: gpui::AnyElement = match note.kind {
        WorkingNoteKind::Warn => icon_svg(IconName::Alert, 15.0, Hsla::from(rgb(icon_color)))
            .mt(px(space::legacy::PX1))
            .into_any_element(),
        WorkingNoteKind::Bad => icon_svg(IconName::Close, 15.0, Hsla::from(rgb(icon_color)))
            .mt(px(space::legacy::PX1))
            .into_any_element(),
        WorkingNoteKind::Info => div()
            .text_size(px(type_scale::legacy::T13))
            .line_height(px(type_scale::LH_XS2))
            .mt(px(space::legacy::PX1))
            .text_color(rgb(icon_color))
            .flex_shrink_0()
            .child(note.kind.glyph())
            .into_any_element(),
    };

    let has_lead = note.lead.as_deref().is_some_and(|s| !s.trim().is_empty());
    let mut text_col = div()
        .flex_1()
        .min_w_0()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S0_5U))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_UI))
        .text_color(rgb(palette.fg3))
        .when_some(probe, |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if has_lead {
                        if let Some(b) = children.first().copied() {
                            map.insert("wk-note-lead", b);
                        }
                        if let Some(b) = children.get(1).copied() {
                            map.insert("wk-note-body", b);
                        }
                    } else if let Some(b) = children.first().copied() {
                        map.insert("wk-note-body", b);
                    }
                }
            })
        });

    if let Some(lead) = note.lead.as_deref().filter(|s| !s.trim().is_empty()) {
        text_col = text_col.child(
            div()
                .w_full()
                .max_w_full()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(lead.to_string()),
        );
    }
    if !note.body.trim().is_empty() {
        text_col = text_col.child(div().w_full().max_w_full().child(note.body.clone()));
    }

    div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex_shrink_0()
        .flex()
        .items_start()
        .gap(px(space::S2U))
        .py(px(space::S1U))
        .child(div().flex_shrink_0().child(icon_el))
        .child(text_col)
}

fn render_detail_section_label(
    text: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> Div {
    div()
        .text_size(px(type_scale::XS3))
        .line_height(px(type_scale::LH_XS3))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(palette.fg4))
        .mb(px(space::legacy::PX7))
        .child(text.into())
}

fn render_expanded_details(
    card_id: &str,
    elapsed_label: &str,
    details: &WorkingDetails,
    callbacks: &WorkingCardCallbacks,
    palette: &'static ThemePalette,
) -> Div {
    let mut wrap = div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
        .py(px(space::S1U));

    if !details.commands.is_empty() {
        let mut cmds_col = render_column_tight_clamped()
            .child(render_detail_section_label("실행한 명령 — 전체", palette));

        for (ix, cmd) in details.commands.iter().enumerate() {
            let mut cmd_box = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_start()
                .gap(px(space::S2_5U))
                .px(px(space::legacy::PX13))
                .py(px(space::legacy::PX11))
                .rounded(px(radius::MD))
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .line_height(px(type_scale::legacy::LH_17))
                        .text_color(rgb(palette.fg2))
                        .child(cmd.clone()),
                );

            if let Some(on_copy) = callbacks.on_copy_command.clone() {
                let cmd_owned = cmd.clone();
                let copy_id = SharedString::from(format!("wk-cmd-copy-{card_id}-{ix}"));
                cmd_box = cmd_box.child(
                    div()
                        .id(copy_id)
                        .min_h(px(component_size::CONTROL_SM))
                        .px(px(space::S2_5U))
                        .rounded(px(radius::MD))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .flex()
                        .items_center()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            on_copy(cmd_owned.clone(), cx);
                        })
                        .child("복사"),
                );
            }

            cmds_col = cmds_col.child(cmd_box);
        }

        wrap = wrap.child(cmds_col);
    }

    if !details.files.is_empty() {
        let mut files_col = render_column_tight_clamped().child(render_detail_section_label(
            format!("읽은 파일 {}개", details.files.len()),
            palette,
        ));

        for file in &details.files {
            let mut row = div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .gap(px(space::legacy::PX9))
                .child(icon_svg(
                    IconName::Folder,
                    14.0,
                    Hsla::from(rgb(palette.fg4)),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(file.path.clone()),
                );

            if let Some(lines) = file.line_count_label.as_deref() {
                row = row.child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg4))
                        .whitespace_nowrap()
                        .flex_shrink_0()
                        .child(lines.to_string()),
                );
            }

            files_col = files_col.child(row);
        }

        wrap = wrap.child(files_col);
    }

    if let Some(breakdown) = details.time_breakdown
        && !breakdown.is_empty()
    {
        let total = breakdown.total_ms().max(1) as f32;
        let segments = [
            ("생각", breakdown.thinking_ms, palette.agent_color(1)),
            ("명령", breakdown.tool_ms, palette.agent_color(4)),
            ("쓰기", breakdown.writing_ms, rgb(palette.ember)),
        ];

        let mut bar = div()
            .w_full()
            .h(px(space::legacy::PX7))
            .rounded(px(radius::SM))
            .flex()
            .items_center()
            .overflow_hidden();

        let mut legend = div()
            .w_full()
            .mt(px(space::legacy::PX9))
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S3_5U))
            .text_size(px(type_scale::XS3))
            .text_color(rgb(palette.fg4));

        for (label, ms, color) in segments {
            if ms == 0 {
                continue;
            }
            let ratio = (ms as f32 / total).max(0.04);
            bar = bar.child(
                div()
                    .h_full()
                    .flex_grow()
                    .w(gpui::relative(ratio))
                    .bg(color),
            );
            legend = legend.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .size(px(space::S2U))
                            .rounded_full()
                            .flex_shrink_0()
                            .bg(color),
                    )
                    .child(format!("{label} {}", format_elapsed_ko(ms, true))),
            );
        }

        wrap = wrap.child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_col()
                .child(render_detail_section_label(
                    format!("{elapsed_label}가 어디에 쓰였나"),
                    palette,
                ))
                .child(bar)
                .child(legend),
        );
    }

    wrap
}

pub fn render_working_card(
    data: &WorkingCardData,
    callbacks: &WorkingCardCallbacks,
    palette: &'static ThemePalette,
    fill_width: bool,
) -> Div {
    render_working_card_observed(data, callbacks, palette, fill_width, None)
}

fn render_working_card_observed(
    data: &WorkingCardData,
    callbacks: &WorkingCardCallbacks,
    palette: &'static ThemePalette,
    fill_width: bool,
    probe: Option<crate::bots_pane::LayoutProbe>,
) -> Div {
    let mut card = div()
        .relative()
        .flex_shrink_0()
        .w_full()
        .when(!fill_width, |d| d.max_w(px(WORKING_CARD_MAX_WIDTH_PX)))
        .when(fill_width, |d| d.max_w_full())
        .min_w_0()
        .flex()
        .flex_col();

    let card_opacity = data.card_opacity();
    if card_opacity < 1.0 {
        card = card.opacity(card_opacity);
    }

    card = card.child(render_working_header(data, callbacks, palette, fill_width));

    let has_expanded_body = data.shows_steps()
        || data.shows_streaming_prose()
        || data.shows_note()
        || data.shows_details();

    if has_expanded_body {
        let mut details_rail = div()
            .w_full()
            .min_w_0()
            .max_w_full()
            .flex_shrink_0()
            .pl(px(space::legacy::PX18))
            .mt(px(space::S1U))
            .border_l(px(border::THICK))
            .border_color(rgba(palette.line))
            .flex()
            .flex_col()
            .gap(px(space::S1_5U));

        if data.shows_steps() {
            let mut steps_wrap = div()
                .w_full()
                .min_w_0()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .gap(px(space::S1U));
            for (ix, step) in data.steps.iter().enumerate() {
                steps_wrap = steps_wrap.child(render_step_row(&data.id, ix, step, palette));
            }
            details_rail = details_rail.child(steps_wrap);
        }

        if data.shows_streaming_prose()
            && let Some(prose) = data.streaming_prose.as_deref()
        {
            details_rail = details_rail.child(render_streaming_prose(prose, palette));
        }

        if data.shows_note()
            && let Some(note) = data.note.as_ref()
        {
            details_rail = details_rail.child(render_note_bar(note, palette, probe.clone()));
            let can_relogin = data.is_auth_expired() && callbacks.on_relogin.is_some();
            let can_dismiss = matches!(
                data.visual_state,
                WorkingVisualState::Stopped | WorkingVisualState::Failed
            ) && callbacks.on_dismiss.is_some();
            if can_relogin || can_dismiss {
                let mut action_row = div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_end()
                    .gap(px(space::S2U));
                if can_relogin && let Some(on_relogin) = callbacks.on_relogin.clone() {
                    let btn_id = SharedString::from(format!("wk-relogin-{}", data.id));
                    action_row = action_row.child(
                        crate::ui_components::nara::nara_action_button(
                            btn_id,
                            "다시 로그인",
                            true,
                            false,
                            palette,
                        )
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            on_relogin(cx);
                        }),
                    );
                }
                if can_dismiss && let Some(on_dismiss) = callbacks.on_dismiss.clone() {
                    let btn_id = SharedString::from(format!("wk-dismiss-{}", data.id));
                    action_row = action_row.child(
                        crate::ui_components::nara::nara_action_button(
                            btn_id, "닫기", false, false, palette,
                        )
                        .cursor_pointer()
                        .on_click(move |_, _, cx| {
                            cx.stop_propagation();
                            on_dismiss(cx);
                        }),
                    );
                }
                details_rail = details_rail.child(action_row);
            }
        }

        if data.shows_details() {
            let elapsed_label = data.formatted_elapsed();
            details_rail = details_rail.child(render_expanded_details(
                &data.id,
                &elapsed_label,
                &data.details,
                callbacks,
                palette,
            ));
        }

        card = card.child(details_rail);
    }

    card
}

pub fn render_working_room(room: &WorkingRoomData, palette: &'static ThemePalette) -> Div {
    render_working_room_observed(room, palette, None)
}

pub fn render_working_room_observed(
    room: &WorkingRoomData,
    palette: &'static ThemePalette,
    probe: Option<crate::bots_pane::LayoutProbe>,
) -> Div {
    let active_count = room_active_count(&room.entries);
    let count_label = room_count_label_ko(active_count);
    let stop_all_label = room_stop_all_label_ko(active_count);

    let mut header = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .flex()
        .items_center()
        .gap(px(space::S2_5U))
        .px(px(space::S4U))
        .py(px(space::S3U))
        .rounded_t(px(radius::XL - border::HAIRLINE))
        .bg(rgb(palette.s1))
        .border_b_1()
        .border_color(rgba(palette.line))
        .when_some(probe.clone(), |el, probe| {
            el.on_children_prepainted(move |children, _, _| {
                if let Ok(mut map) = probe.lock() {
                    if let Some(b) = children.first().copied() {
                        map.insert("wk-room-name", b);
                    }
                    if let Some(b) = children.get(1).copied() {
                        map.insert("wk-room-count", b);
                    }
                    if let Some(b) = children.get(2).copied() {
                        map.insert("wk-room-stop-all", b);
                    }
                }
            })
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .truncate()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(room.room_name.clone()),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::legacy::PX7))
                .px(px(space::S2_5U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(with_alpha(palette.running, ROOM_PILL_BG_ALPHA))
                .border_1()
                .border_color(with_alpha(palette.running, ROOM_PILL_BORDER_ALPHA))
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .text_color(rgb(palette.running))
                .whitespace_nowrap()
                .when(active_count > 0, |d| {
                    d.child(render_calm_status_indicator("◐", 12.0, palette.running))
                })
                .child(count_label),
        );

    if active_count > 0
        && let Some(on_stop_all) = room.on_stop_all.clone()
    {
        let stop_all_id = SharedString::from(format!("wk-room-stop-all-{}", room.id));
        header = header.child(
            div()
                .id(stop_all_id)
                .flex_shrink_0()
                .whitespace_nowrap()
                .min_h(px(component_size::CONTROL_SM))
                .px(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .flex_shrink_0()
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    on_stop_all(cx);
                })
                .child(render_stop_square(Hsla::from(rgb(palette.fg))))
                .child(stop_all_label),
        );
    }

    let mut body = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex_shrink_0()
        .p(px(space::S4U))
        .flex()
        .flex_col()
        .gap(px(space::S3_5U));

    for entry in &room.entries {
        body = body.child(render_working_card_observed(
            &entry.card,
            &entry.callbacks,
            palette,
            true,
            probe.clone(),
        ));
    }

    div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .flex_shrink_0()
        .overflow_hidden()
        .rounded(px(radius::XL))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .child(header)
        .child(body)
}

pub type SubagentChildHandler = Arc<dyn Fn(String, &mut gpui::App)>;
pub type SubagentParentHandler = Arc<dyn Fn(&mut gpui::App)>;

#[derive(Clone, Default)]
pub struct SubagentPanelCallbacks {
    pub on_open_child: Option<SubagentChildHandler>,
    pub on_stop_child: Option<SubagentChildHandler>,
    pub on_return_parent: Option<SubagentParentHandler>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubagentRowRenderModel {
    pub child_thread_id: String,
    pub parent_thread_id: String,
    pub title: String,
    pub status_label: &'static str,
    pub tool_summary: String,
    pub tool_lines: Vec<String>,
    pub shows_stop_button: bool,
    pub is_stopping: bool,
    pub observation_only: bool,
}

const SUBAGENT_TOOL_LINES_MAX: usize = 5;

pub fn subagent_status_label_ko(status: ItemStatus) -> &'static str {
    match status {
        ItemStatus::InProgress => "실행 중",
        ItemStatus::Completed => "완료",
        ItemStatus::Failed => "실패",
        ItemStatus::Cancelled => "중단됨",
        ItemStatus::Declined => "거절됨",
        ItemStatus::Unknown => "미확인",
    }
}

pub fn subagent_support_label_ko(support: LiveStreamSupport) -> &'static str {
    match support {
        LiveStreamSupport::Supported => "실시간 연동",
        LiveStreamSupport::Unsupported => "실시간 미지원",
        LiveStreamSupport::Unknown => "서버 지원 미확인",
    }
}

pub fn build_subagent_row_model(
    child: &SubagentChildProjection,
    ctx: &SubagentStopContext,
    is_stopping: bool,
) -> SubagentRowRenderModel {
    let tool_count = child
        .stats
        .as_ref()
        .and_then(|s| s.tool_uses)
        .map(|n| n as usize)
        .unwrap_or(child.tool_calls.len());
    let latest = child
        .latest_activity
        .as_deref()
        .or(child.summary.as_deref())
        .unwrap_or("활동 대기");
    let tool_summary = if tool_count > 0 {
        format!("도구 {tool_count}건 · {latest}")
    } else {
        latest.to_string()
    };
    let shows_stop_button = !is_stopping && child.shows_stop_control(ctx);
    SubagentRowRenderModel {
        child_thread_id: child.child_thread_id.clone(),
        parent_thread_id: child.parent_thread_id.clone(),
        title: child.title.clone(),
        status_label: if is_stopping {
            "중지 요청됨"
        } else {
            subagent_status_label_ko(child.status)
        },
        tool_summary,
        tool_lines: child
            .tool_calls
            .iter()
            .rev()
            .take(SUBAGENT_TOOL_LINES_MAX)
            .rev()
            .map(|t| format!("{} · {}", subagent_status_label_ko(t.status), t.summary))
            .collect(),
        shows_stop_button,
        is_stopping,
        observation_only: child.control.is_observation_only(),
    }
}

pub fn build_subagent_panel_models(
    coordinator: &SubagentControlCoordinator,
    ctx: &SubagentStopContext,
) -> Vec<SubagentRowRenderModel> {
    coordinator
        .projection()
        .children
        .iter()
        .map(|child| {
            build_subagent_row_model(child, ctx, coordinator.is_stopping(&child.child_thread_id))
        })
        .collect()
}

pub fn render_subagent_return_banner(
    breadcrumb: &SubagentReturnBreadcrumb,
    callbacks: &SubagentPanelCallbacks,
    palette: &ThemePalette,
) -> Div {
    let mut back_btn = div()
        .id("subagent-return-parent-btn")
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg))
        .cursor_pointer()
        .child("부모 대화로 돌아가기");
    if let Some(cb) = callbacks.on_return_parent.clone() {
        back_btn = back_btn.on_click(move |_, _, cx| cb(cx));
    }
    div()
        .w_full()
        .min_w_0()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child(format!("부모 · {}", breadcrumb.parent_title)),
                )
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(breadcrumb.child_title.clone()),
                ),
        )
        .child(back_btn)
}

pub fn render_subagent_panel(
    projection: &SubagentParentProjection,
    rows: &[SubagentRowRenderModel],
    breadcrumb: Option<&SubagentReturnBreadcrumb>,
    callbacks: &SubagentPanelCallbacks,
    palette: &ThemePalette,
) -> Div {
    let mut root = div()
        .w_full()
        .min_w_0()
        .max_w_full()
        .overflow_hidden()
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .p(px(space::S3U))
        .flex()
        .flex_col()
        .gap(px(space::S2U));

    if let Some(crumb) = breadcrumb {
        root = root.child(render_subagent_return_banner(crumb, callbacks, palette));
    }

    let header = div()
        .w_full()
        .min_w_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .min_w_0()
                .flex_1()
                .text_size(px(type_scale::UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(format!(
                    "하위 작업 {}건 · 부모 {}",
                    rows.len(),
                    projection.parent_title
                )),
        )
        .child(
            div()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .text_size(px(type_scale::XS3))
                .text_color(rgb(palette.fg3))
                .child(subagent_support_label_ko(projection.provider_support)),
        );
    root = root.child(header);

    for (ix, row) in rows.iter().enumerate() {
        let mut card = div()
            .id(("subagent-child-row", ix))
            .w_full()
            .min_w_0()
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U));

        let mut left = div()
            .id(("subagent-open-child", ix))
            .min_w_0()
            .flex_1()
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .cursor_pointer()
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .text_size(px(type_scale::UI))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg))
                            .child(row.title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child(row.status_label),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(row.tool_summary.clone()),
            );
        if let Some(cb) = callbacks.on_open_child.clone() {
            let cid = row.child_thread_id.clone();
            left = left.on_click(move |_, _, cx| cb(cid.clone(), cx));
        }
        card = card.child(left);

        if row.shows_stop_button {
            let (bg, border_c, fg) = danger_pill_colors(palette);
            let mut stop_btn = div()
                .id(("subagent-stop-btn", ix))
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(bg)
                .border_1()
                .border_color(border_c)
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(fg)
                .cursor_pointer()
                .child("멈추기");
            if let Some(cb) = callbacks.on_stop_child.clone() {
                let cid = row.child_thread_id.clone();
                stop_btn = stop_btn.on_click(move |_, _, cx| cb(cid.clone(), cx));
            }
            card = card.child(stop_btn);
        } else if row.observation_only {
            card = card.child(
                div()
                    .px(px(space::S1_5U))
                    .py(px(space::S0_5U))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s1))
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.fg3))
                    .child("관찰 전용"),
            );
        }

        root = root.child(card);

        let is_open = breadcrumb.is_some_and(|c| c.child_thread_id == row.child_thread_id);
        if is_open && !row.tool_lines.is_empty() {
            let mut tools = div()
                .id(("subagent-child-tools", ix))
                .w_full()
                .min_w_0()
                .pl(px(space::S3U))
                .flex()
                .flex_col()
                .gap(px(space::S0_5U));
            for line in &row.tool_lines {
                tools = tools.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(line.clone()),
                );
            }
            root = root.child(tools);
        }
    }

    root
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK_PALETTE, LIGHT_PALETTE};

    fn sample_bot_header(name: &str, idx: usize) -> WorkingHeaderKind {
        WorkingHeaderKind::Bot(WorkingBotIdentity {
            name: name.to_string(),
            avatar: ResolvedBotAvatar::Preset(idx),
        })
    }

    fn sample_card(
        header: WorkingHeaderKind,
        stage: WorkingStage,
        visual_state: WorkingVisualState,
    ) -> WorkingCardData {
        WorkingCardData {
            id: "sample".to_string(),
            header,
            stage,
            visual_state,
            elapsed_ms: 9_000,
            phase_label: None,
            done_summary: None,
            steps: vec![
                WorkingStep::done(WorkingStepKind::Thinking, "무엇을 할지 고르는 중", None),
                WorkingStep::done(
                    WorkingStepKind::ReadFiles,
                    "파일 3개 읽음",
                    Some("src/auth/login.tsx · +2".to_string()),
                ),
                WorkingStep::running(
                    WorkingStepKind::RunCommand,
                    "명령 1개 실행 중",
                    Some("cargo test --workspace".to_string()),
                ),
            ],
            streaming_prose: None,
            note: None,
            details: WorkingDetails::default(),
            details_expanded: false,
            waiting_in_room: false,
            subtask_count: 0,
        }
    }

    #[test]
    fn all_five_working_stages_expose_exact_korean_labels_glyphs_and_colors() {
        assert_eq!(WorkingStage::ALL.len(), 5);

        let expected = [
            (
                WorkingStage::Thinking,
                "생각 중",
                "생각 중…",
                "◐",
                StatusTone::Running,
                DARK_PALETTE.running,
                LIGHT_PALETTE.running,
                true,
            ),
            (
                WorkingStage::UsingTools,
                "도구 쓰는 중",
                "작업 중…",
                "▸",
                StatusTone::Running,
                DARK_PALETTE.running,
                LIGHT_PALETTE.running,
                true,
            ),
            (
                WorkingStage::Writing,
                "글 쓰는 중",
                "쓰는 중…",
                "✎",
                StatusTone::Running,
                DARK_PALETTE.ember,
                LIGHT_PALETTE.ember,
                true,
            ),
            (
                WorkingStage::Waiting,
                "기다리는 중",
                "기다리는 중…",
                "◌",
                StatusTone::Needs,
                DARK_PALETTE.needs,
                LIGHT_PALETTE.needs,
                true,
            ),
            (
                WorkingStage::Done,
                "완료",
                "",
                "✓",
                StatusTone::Done,
                DARK_PALETTE.done,
                LIGHT_PALETTE.done,
                false,
            ),
        ];

        for (stage, label, live, glyph, tone, dark_hex, light_hex, shows_live) in expected {
            assert_eq!(stage.label_ko(), label);
            assert_eq!(stage.live_label_ko(), live);
            assert_eq!(stage.glyph(), glyph);
            assert_eq!(stage.tone(), tone);
            assert_eq!(stage.color_hex(&DARK_PALETTE), dark_hex);
            assert_eq!(stage.color_hex(&LIGHT_PALETTE), light_hex);
            assert_eq!(stage.shows_live_bar(), shows_live);
        }
    }

    #[test]
    fn elapsed_formatting_always_renders_concrete_duration_per_rule_one() {
        assert_eq!(format_elapsed_ko(0, false), "0초");
        assert_eq!(format_elapsed_ko(1_000, false), "1초");
        assert_eq!(format_elapsed_ko(40_000, false), "40초");
        assert_eq!(format_elapsed_ko(59_999, false), "59초");
        assert_eq!(format_elapsed_ko(60_000, false), "1분 0초");
        assert_eq!(format_elapsed_ko(72_000, false), "1분 12초");
        assert_eq!(format_elapsed_ko(760_000, false), "12분 40초");
        assert_eq!(format_elapsed_ko(20_820_000, false), "5시간 47분");
        assert_eq!(format_elapsed_ko(4_200, true), "4.2초");
        assert_eq!(format_elapsed_ko(12_400, true), "12.4초");
        assert_eq!(format_elapsed_ko(6_000, true), "6초");
        assert_eq!(format_elapsed_ko(72_400, true), "1분 12초");
    }

    #[test]
    fn bot_vs_plain_header_differentiates_elapsed_emphasis_and_identity() {
        let bot_header = sample_bot_header("Content Studio", 3);
        let plain_header = WorkingHeaderKind::Plain;

        assert!(!bot_header.is_plain());
        assert!(plain_header.is_plain());

        assert_eq!(
            WorkingVisualState::Active.elapsed_color_hex(false, &DARK_PALETTE),
            DARK_PALETTE.fg3
        );
        assert_eq!(
            WorkingVisualState::Active.elapsed_color_hex(true, &DARK_PALETTE),
            DARK_PALETTE.fg2
        );
        assert_eq!(
            WorkingVisualState::Late.elapsed_color_hex(false, &DARK_PALETTE),
            DARK_PALETTE.needs
        );
        assert_eq!(
            WorkingVisualState::Late.elapsed_color_hex(true, &DARK_PALETTE),
            DARK_PALETTE.needs
        );
    }

    #[test]
    fn visual_states_match_ds_working_spec_for_late_stop_fail_and_done() {
        assert_eq!(
            WorkingVisualState::Late.header_bg(&DARK_PALETTE),
            with_alpha(DARK_PALETTE.needs, 0x1a)
        );
        assert_eq!(
            WorkingVisualState::Late.header_bottom_border(&DARK_PALETTE),
            Some(with_alpha(DARK_PALETTE.needs, 0x47))
        );
        assert_eq!(
            WorkingVisualState::Late.status_color_hex(&DARK_PALETTE),
            DARK_PALETTE.needs
        );
        assert_eq!(
            WorkingVisualState::Late.header_status_label(None),
            "응답이 늦습니다"
        );
        assert!(WorkingVisualState::Late.uses_danger_stop());
        assert_eq!(WorkingVisualState::Late.action_label_ko(false), "멈추기");

        assert_eq!(
            WorkingVisualState::Stopped.status_color_hex(&DARK_PALETTE),
            DARK_PALETTE.fg3
        );
        assert_eq!(
            WorkingVisualState::Stopped.header_status_label(None),
            "사람이 멈췄습니다"
        );
        assert_eq!(
            WorkingVisualState::Stopped.action_label_ko(false),
            "다시 하기"
        );

        assert_eq!(
            WorkingVisualState::Failed.header_bg(&DARK_PALETTE),
            with_alpha(DARK_PALETTE.failed, 0x1a)
        );
        assert_eq!(
            WorkingVisualState::Failed.header_bottom_border(&DARK_PALETTE),
            Some(with_alpha(DARK_PALETTE.failed, 0x47))
        );
        assert_eq!(
            WorkingVisualState::Failed.status_color_hex(&DARK_PALETTE),
            DARK_PALETTE.failed
        );
        assert_eq!(
            WorkingVisualState::Failed.bot_pip_hex(&DARK_PALETTE),
            DARK_PALETTE.failed
        );
        assert_eq!(
            WorkingVisualState::Failed.header_status_label(None),
            "멈춤 — 명령이 실패했습니다"
        );

        assert_eq!(
            WorkingVisualState::Done.header_bg(&DARK_PALETTE),
            rgb(DARK_PALETTE.sunk)
        );
        assert_eq!(
            WorkingVisualState::Done.header_ground_hex(&DARK_PALETTE),
            DARK_PALETTE.sunk
        );
        assert_eq!(
            WorkingVisualState::Done.bot_pip_hex(&DARK_PALETTE),
            DARK_PALETTE.idle
        );
        assert_eq!(
            WorkingVisualState::Done.header_status_label(Some("명령 1개 · 파일 3개")),
            "완료 · 명령 1개 · 파일 3개"
        );
        assert_eq!(WorkingVisualState::Done.action_label_ko(false), "세부 보기");
        assert_eq!(WorkingVisualState::Done.action_label_ko(true), "세부 접기");
    }

    #[test]
    fn done_card_collapses_in_place_and_expands_steps_notes_and_details() {
        let mut card = sample_card(
            sample_bot_header("Content Studio", 3),
            WorkingStage::Done,
            WorkingVisualState::Done,
        );
        card.elapsed_ms = 4_200;
        card.done_summary = format_done_summary(1, 3);
        card.note = Some(default_stopped_note());
        card.details = WorkingDetails {
            commands: vec!["cargo test --workspace".to_string()],
            files: vec![WorkingFileEntry {
                path: "src/auth/login.tsx".to_string(),
                line_count_label: Some("142줄".to_string()),
            }],
            time_breakdown: Some(WorkingTimeBreakdown {
                thinking_ms: 1_100,
                tool_ms: 1_200,
                writing_ms: 1_900,
            }),
        };

        assert!(!card.shows_steps());
        assert!(!card.shows_details());
        assert!(!card.shows_note());
        assert!(!card.shows_live_bar());
        assert!(!card.has_body());
        assert_eq!(card.formatted_elapsed(), "4.2초");

        card.details_expanded = true;
        assert!(card.shows_steps());
        assert!(card.shows_details());
        assert!(card.shows_note());
        assert!(card.has_body());
    }

    #[test]
    fn steps_and_notes_expose_exact_visual_styles() {
        assert_eq!(
            WorkingStepStatus::Running.icon_color_hex(&DARK_PALETTE),
            DARK_PALETTE.running
        );
        assert!(WorkingStepStatus::Running.is_semibold());
        assert_eq!(WorkingStepStatus::Running.opacity(), 1.0);

        assert_eq!(
            WorkingStepStatus::Done.icon_color_hex(&DARK_PALETTE),
            DARK_PALETTE.fg4
        );
        assert!(!WorkingStepStatus::Done.is_semibold());
        assert_eq!(WorkingStepStatus::Done.opacity(), 1.0);

        assert_eq!(
            WorkingStepStatus::Skipped.opacity(),
            WORKING_SKIPPED_STEP_OPACITY
        );
        assert_eq!(WorkingStepStatus::Skipped.opacity(), 0.5);

        assert_eq!(
            WorkingNoteKind::Warn.color_hex(&DARK_PALETTE),
            DARK_PALETTE.needs
        );
        assert_eq!(
            WorkingNoteKind::Bad.color_hex(&DARK_PALETTE),
            DARK_PALETTE.failed
        );
        assert_eq!(
            WorkingNoteKind::Info.color_hex(&DARK_PALETTE),
            DARK_PALETTE.fg4
        );
    }

    #[test]
    fn room_layout_preserves_ask_order_counts_active_bots_and_dims_waiting_bots() {
        let mut done_bot = sample_card(
            sample_bot_header("Content Studio", 3),
            WorkingStage::Done,
            WorkingVisualState::Done,
        );
        done_bot.elapsed_ms = 12_400;

        let mut late_bot = sample_card(
            sample_bot_header("Coder Bridge", 1),
            WorkingStage::UsingTools,
            WorkingVisualState::Late,
        );
        late_bot.elapsed_ms = 48_000;

        let mut waiting_bot = sample_card(
            sample_bot_header("Ops Watch", 5),
            WorkingStage::Waiting,
            WorkingVisualState::Active,
        );
        waiting_bot.elapsed_ms = 5_000;
        waiting_bot.waiting_in_room = true;

        assert_eq!(done_bot.card_opacity(), 1.0);
        assert_eq!(waiting_bot.card_opacity(), WORKING_ROOM_WAIT_OPACITY);
        assert_eq!(waiting_bot.card_opacity(), 0.62);

        let room = WorkingRoomData {
            id: "release-room".to_string(),
            room_name: "11월 릴리스 룸".to_string(),
            entries: vec![
                WorkingRoomEntry {
                    card: done_bot,
                    callbacks: WorkingCardCallbacks::default(),
                },
                WorkingRoomEntry {
                    card: late_bot,
                    callbacks: WorkingCardCallbacks::default(),
                },
                WorkingRoomEntry {
                    card: waiting_bot,
                    callbacks: WorkingCardCallbacks::default(),
                },
            ],
            on_stop_all: None,
        };

        assert_eq!(room_active_count(&room.entries), 2);
        assert_eq!(room_count_label_ko(2), "2명이 답하는 중");
        assert_eq!(room_count_label_ko(1), "1명이 답하는 중");
        assert_eq!(room_stop_all_label_ko(1), "멈추기");
        assert_eq!(room_stop_all_label_ko(2), "둘 다 멈추기");
        assert_eq!(room_stop_all_label_ko(3), "모두 멈추기");

        let _rendered_dark = render_working_room(&room, &DARK_PALETTE);
        let _rendered_light = render_working_room(&room, &LIGHT_PALETTE);
    }

    #[test]
    fn all_working_copy_enforces_adr0005_and_four_rules_with_zero_forbidden_tokens() {
        let late_note = default_late_note(20);
        let stop_note = default_stopped_note();
        let fail_note = default_failed_note(None);

        let mut samples = vec![
            WorkingVisualState::Active.header_status_label(None),
            WorkingVisualState::Late.header_status_label(None),
            WorkingVisualState::Stopped.header_status_label(None),
            WorkingVisualState::Failed.header_status_label(None),
            WorkingVisualState::Done.header_status_label(format_done_summary(1, 3).as_deref()),
            WorkingVisualState::Active
                .action_label_ko(false)
                .to_string(),
            WorkingVisualState::Stopped
                .action_label_ko(false)
                .to_string(),
            WorkingVisualState::Done.action_label_ko(false).to_string(),
            WorkingVisualState::Done.action_label_ko(true).to_string(),
            room_count_label_ko(0),
            room_count_label_ko(1),
            room_count_label_ko(2),
            room_stop_all_label_ko(1).to_string(),
            room_stop_all_label_ko(2).to_string(),
            room_stop_all_label_ko(3).to_string(),
            late_note.lead.unwrap_or_default(),
            late_note.body,
            stop_note.lead.unwrap_or_default(),
            stop_note.body,
            fail_note.lead.unwrap_or_default(),
            fail_note.body,
            format_elapsed_ko(3_000, false),
            format_elapsed_ko(4_200, true),
            format_elapsed_ko(72_000, false),
        ];
        for stage in WorkingStage::ALL {
            samples.push(stage.label_ko().to_string());
            samples.push(stage.live_label_ko().to_string());
        }

        for copy in samples {
            let lower = copy.to_ascii_lowercase();
            for forbidden in ADR0005_FORBIDDEN_WORKING_TOKENS {
                assert!(
                    !lower.contains(forbidden),
                    "ADR-0005 / 규칙 넷 위반 토큰 `{forbidden}` 발견: `{copy}`"
                );
            }
        }
    }

    #[test]
    fn renders_borderless_inline_and_expanded_cards_for_bot_and_plain() {
        let callbacks = WorkingCardCallbacks::default();
        let inline_bot = WorkingCardData {
            id: "inline-bot".to_string(),
            header: sample_bot_header("Content Studio", 2),
            stage: WorkingStage::Thinking,
            visual_state: WorkingVisualState::Active,
            elapsed_ms: 3_000,
            phase_label: None,
            done_summary: None,
            steps: Vec::new(),
            streaming_prose: None,
            note: None,
            details: WorkingDetails::default(),
            details_expanded: false,
            waiting_in_room: false,
            subtask_count: 0,
        };
        assert!(!inline_bot.shows_steps());
        assert!(!inline_bot.shows_streaming_prose());
        assert!(!inline_bot.shows_note());
        assert!(!inline_bot.shows_details());

        let mut inline_plain = inline_bot.clone();
        inline_plain.id = "inline-plain".to_string();
        inline_plain.header = WorkingHeaderKind::Plain;

        for state in [
            WorkingVisualState::Active,
            WorkingVisualState::Late,
            WorkingVisualState::Stopped,
            WorkingVisualState::Failed,
            WorkingVisualState::Done,
        ] {
            let mut bot_card = inline_bot.clone();
            bot_card.visual_state = state;
            let _ = render_working_card(&bot_card, &callbacks, &DARK_PALETTE, false);

            let mut plain_card = inline_plain.clone();
            plain_card.visual_state = state;
            let _ = render_working_card(&plain_card, &callbacks, &LIGHT_PALETTE, false);
        }

        let mut expanded = sample_card(
            sample_bot_header("Coder Bridge", 1),
            WorkingStage::UsingTools,
            WorkingVisualState::Active,
        );
        expanded.streaming_prose = Some("코드를 확인하는 중".to_string());
        expanded.note = Some(default_late_note(25));
        expanded.details_expanded = true;
        expanded.details = WorkingDetails {
            commands: vec!["cargo test".to_string()],
            files: vec![WorkingFileEntry {
                path: "src/lib.rs".to_string(),
                line_count_label: Some("12줄".to_string()),
            }],
            time_breakdown: None,
        };
        let _ = render_working_card(&expanded, &callbacks, &DARK_PALETTE, false);
    }

    #[test]
    fn active_working_card_displays_phase_label_and_falls_back_when_finished() {
        let mut card = sample_card(
            WorkingHeaderKind::Plain,
            WorkingStage::Thinking,
            WorkingVisualState::Active,
        );
        assert_eq!(card.header_status_label(), "작업 중");
        card.phase_label = Some("1단계 심화 프롬프트 재작성 중…".to_string());
        assert_eq!(card.header_status_label(), "1단계 심화 프롬프트 재작성 중…");

        card.visual_state = WorkingVisualState::Late;
        assert_eq!(card.header_status_label(), "응답이 늦습니다");

        card.visual_state = WorkingVisualState::Done;
        assert_eq!(card.header_status_label(), "완료");

        card.visual_state = WorkingVisualState::Stopped;
        assert_eq!(card.header_status_label(), "사람이 멈췄습니다");

        card.visual_state = WorkingVisualState::Failed;
        assert_eq!(card.header_status_label(), "멈춤 — 명령이 실패했습니다");
    }

    #[test]
    fn calm_in_progress_status_uses_steady_glyphs_without_spinner_animations() {
        assert_eq!(
            calm_status_glyph(WorkingVisualState::Active, WorkingStage::Thinking),
            "◐"
        );
        assert_eq!(
            calm_status_glyph(WorkingVisualState::Active, WorkingStage::UsingTools),
            "▸"
        );
        assert_eq!(
            calm_status_glyph(WorkingVisualState::Active, WorkingStage::Writing),
            "✎"
        );
        assert_eq!(
            calm_status_glyph(WorkingVisualState::Active, WorkingStage::Waiting),
            "◌"
        );
        assert_eq!(
            calm_status_glyph(WorkingVisualState::Late, WorkingStage::Thinking),
            "◉"
        );
        assert_eq!(
            calm_status_glyph(WorkingVisualState::Done, WorkingStage::Done),
            "✓"
        );

        let callbacks = WorkingCardCallbacks::default();
        for stage in [
            WorkingStage::Thinking,
            WorkingStage::UsingTools,
            WorkingStage::Writing,
            WorkingStage::Waiting,
        ] {
            let active = sample_card(
                sample_bot_header("자료 조사·모니터링 봇", 0),
                stage,
                WorkingVisualState::Active,
            );
            let _dark = render_working_card(&active, &callbacks, &DARK_PALETTE, false);
            let _light = render_working_card(&active, &callbacks, &LIGHT_PALETTE, false);
        }
    }

    #[test]
    fn failed_note_detects_oauth_session_expiration_and_guides_relogin() {
        let note = default_failed_note(Some(
            "Failed to authenticate: OAuth session expired and could not be refreshed",
        ));
        assert_eq!(note.kind, WorkingNoteKind::Bad);
        assert_eq!(
            note.lead.as_deref(),
            Some("프로바이더 로그인이 만료되었습니다.")
        );
        assert!(note.body.contains("다시 로그인"));
        assert!(!note.body.contains("같은 자리에서 이어서 합니다"));
    }

    #[test]
    fn failed_note_prefers_structured_error_code_over_message_text() {
        let auth = default_failed_note_with_code(Some("auth_required"), Some("unauthorized"));
        assert_eq!(auth.kind, WorkingNoteKind::Bad);
        assert_eq!(
            auth.lead.as_deref(),
            Some("프로바이더 로그인이 만료되었습니다.")
        );
        assert!(auth.body.contains("다시 로그인"));
        assert!(auth.body.contains("unauthorized"));

        let auth_no_reason = default_failed_note_with_code(Some("auth_required"), None);
        assert_eq!(
            auth_no_reason.lead.as_deref(),
            Some("프로바이더 로그인이 만료되었습니다.")
        );

        let non_auth = default_failed_note_with_code(Some("cli_error"), Some("token expired"));
        assert_eq!(non_auth.lead.as_deref(), Some("명령이 실패했습니다."));

        let mut card = sample_card(
            WorkingHeaderKind::Plain,
            WorkingStage::Done,
            WorkingVisualState::Failed,
        );
        card.note = Some(auth);
        assert!(card.is_auth_expired());
        assert!(card.note_dismiss_key_with_turn("turn-1").is_some());

        let stopped = default_stopped_note_with_reason(Some("attach_stalled"));
        assert!(stopped.body.contains("멈춘 이유:"));
        assert!(stopped.body.contains("진행이 없어서 멈췄어요."));
        assert!(!stopped.body.contains("attach_stalled"));

        let failed_stalled = default_failed_note_with_code(
            Some("cli_error"),
            Some("attach_stalled: provider exited 137"),
        );
        assert!(failed_stalled.body.contains("진행이 없어서 멈췄어요."));
        assert!(failed_stalled.body.contains("provider exited 137"));
        assert!(!failed_stalled.body.contains("attach_stalled"));
    }

    #[test]
    fn subagent_panel_hides_controls_for_observation_only_and_preserves_parent_return_across_themes()
     {
        use desk_protocol::{
            Item, ItemRecord, Session, SessionSnapshot, SubagentAutonomyLevel, Thread,
            ToolCallItemFields, ToolKind,
        };
        use serde_json::json;

        let session: Session = serde_json::from_value(json!({
            "id": "s-c22",
            "projectId": "p-1",
            "provider": "claude",
            "role": "agent",
            "status": "running",
            "title": "부모 세션",
            "autonomy": "supervised"
        }))
        .expect("parse test session");

        let snap = SessionSnapshot {
            seq: 1,
            session,
            project_archived: false,
            threads: vec![
                Thread {
                    id: "thr-root".to_string(),
                    session_id: "s-c22".to_string(),
                    parent_thread_id: None,
                    parent_item_id: None,
                    title: Some("부모 세션".to_string()),
                    agent_type: None,
                    created_at: "2026-12-13T00:00:00Z".to_string(),
                },
                Thread {
                    id: "thr-obs".to_string(),
                    session_id: "s-c22".to_string(),
                    parent_thread_id: Some("thr-root".to_string()),
                    parent_item_id: Some("sub-obs".to_string()),
                    title: Some("관찰 자식".to_string()),
                    agent_type: Some("research".to_string()),
                    created_at: "2026-12-13T00:00:00Z".to_string(),
                },
                Thread {
                    id: "thr-ctrl".to_string(),
                    session_id: "s-c22".to_string(),
                    parent_thread_id: Some("thr-root".to_string()),
                    parent_item_id: Some("sub-ctrl".to_string()),
                    title: Some("제어 자식".to_string()),
                    agent_type: Some("worker".to_string()),
                    created_at: "2026-12-13T00:00:00Z".to_string(),
                },
            ],
            turns: Vec::new(),
            items: vec![
                ItemRecord {
                    session_id: "s-c22".to_string(),
                    thread_id: "thr-root".to_string(),
                    turn_id: "t-1".to_string(),
                    position: 1,
                    item: serde_json::from_value(json!({
                        "id": "sub-obs",
                        "kind": "subagent",
                        "status": "in_progress",
                        "childThreadId": "thr-obs",
                        "description": "관찰 자식"
                    }))
                    .expect("obs subagent"),
                    created_at: "2026-12-13T00:00:00Z".to_string(),
                    updated_at: "2026-12-13T00:00:00Z".to_string(),
                },
                ItemRecord {
                    session_id: "s-c22".to_string(),
                    thread_id: "thr-root".to_string(),
                    turn_id: "t-1".to_string(),
                    position: 2,
                    item: serde_json::from_value(json!({
                        "id": "sub-ctrl",
                        "kind": "subagent",
                        "status": "in_progress",
                        "childThreadId": "thr-ctrl",
                        "description": "제어 자식",
                        "controllable": true,
                        "controlId": "s-child-ctrl"
                    }))
                    .expect("ctrl subagent"),
                    created_at: "2026-12-13T00:00:00Z".to_string(),
                    updated_at: "2026-12-13T00:00:00Z".to_string(),
                },
                ItemRecord {
                    session_id: "s-c22".to_string(),
                    thread_id: "thr-ctrl".to_string(),
                    turn_id: "t-1".to_string(),
                    position: 3,
                    item: Item::ToolCall(Box::new(ToolCallItemFields {
                        id: "tc-1".to_string(),
                        status: ItemStatus::Completed,
                        tool_name: "read".to_string(),
                        tool_kind: ToolKind::FileRead,
                        title: Some("src/main.rs 읽기".to_string()),
                        input: None,
                        output: None,
                        error: None,
                        duration_ms: Some(40),
                        command: None,
                        cwd: None,
                        exit_code: None,
                        path: None,
                        query: None,
                        url: None,
                        server: None,
                        tool: None,
                        action: None,
                        changes: None,
                    })),
                    created_at: "2026-12-13T00:00:00Z".to_string(),
                    updated_at: "2026-12-13T00:00:00Z".to_string(),
                },
            ],
            work_items: Vec::new(),
            earlier_turns: 0,
            has_more_turns: None,
            focused: None,
        };

        let mut coord = SubagentControlCoordinator::from_snapshot(
            &snap,
            LiveStreamSupport::Supported,
            SubagentAutonomyLevel::Supervised,
        );
        let ctx = SubagentStopContext {
            session_id: "s-c22".to_string(),
            parent_thread_id: "thr-root".to_string(),
            parent_autonomy: SubagentAutonomyLevel::Supervised,
            is_read_only_client: false,
            auth_revoked: false,
            connected: true,
        };
        let rows = build_subagent_panel_models(&coord, &ctx);
        assert_eq!(rows.len(), 2);
        assert!(!rows[0].shows_stop_button);
        assert!(rows[0].observation_only);
        assert!(rows[1].shows_stop_button);
        assert!(!rows[1].observation_only);
        assert!(rows[1].tool_summary.contains("도구 1건"));

        let wrong_parent = SubagentStopContext {
            parent_thread_id: "thr-other-parent".to_string(),
            ..ctx.clone()
        };
        let wrong_rows = build_subagent_panel_models(&coord, &wrong_parent);
        assert!(wrong_rows.iter().all(|r| !r.shows_stop_button));

        let readonly_ctx = SubagentStopContext {
            is_read_only_client: true,
            ..ctx.clone()
        };
        let ro_rows = build_subagent_panel_models(&coord, &readonly_ctx);
        assert!(ro_rows.iter().all(|r| !r.shows_stop_button));

        let crumb = coord.open_child("thr-ctrl").expect("open child");
        let callbacks = SubagentPanelCallbacks::default();
        for palette in [&DARK_PALETTE, &LIGHT_PALETTE] {
            let mut panel =
                render_subagent_panel(coord.projection(), &rows, Some(&crumb), &callbacks, palette);
            let style = panel.style();
            assert_eq!(style.overflow.x, Some(gpui::Overflow::Hidden));
            assert_eq!(style.overflow.y, Some(gpui::Overflow::Hidden));
        }

        for label in [
            subagent_status_label_ko(ItemStatus::InProgress),
            subagent_status_label_ko(ItemStatus::Completed),
            subagent_status_label_ko(ItemStatus::Failed),
            subagent_status_label_ko(ItemStatus::Cancelled),
            subagent_status_label_ko(ItemStatus::Declined),
            subagent_support_label_ko(LiveStreamSupport::Supported),
            subagent_support_label_ko(LiveStreamSupport::Unsupported),
            subagent_support_label_ko(LiveStreamSupport::Unknown),
        ] {
            let lower = label.to_ascii_lowercase();
            for forbidden in ADR0005_FORBIDDEN_WORKING_TOKENS {
                assert!(
                    !lower.contains(forbidden),
                    "forbidden copy token {forbidden} found in {label}"
                );
            }
        }
    }
}
