use crate::theme::dim;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    BotRoutineSummary, CreateBotRoutineRequest, HostMode, PatchBotRoutineRequest,
    RoutineQuietHours, WorkflowDefinitionRecord,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::theme::{
    ThemeMode, ThemePalette, danger_pill_colors, primary_action_style, radius, space, type_scale,
};

actions!(desk_routine_modal, [RoutineModalPaste]);

pub const PRESET_TIMEZONES: [&str; 5] = [
    "Asia/Seoul",
    "UTC",
    "America/Los_Angeles",
    "America/New_York",
    "Europe/London",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SchedulePresetMode {
    Interval,
    #[default]
    Daily,
    Weekly,
    Monthly,
    Custom,
    FirstChat,
    Off,
}

impl SchedulePresetMode {
    pub const ALL: [Self; 7] = [
        Self::Interval,
        Self::Daily,
        Self::Weekly,
        Self::Monthly,
        Self::Custom,
        Self::FirstChat,
        Self::Off,
    ];

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::Interval => "interval",
            Self::Daily => "daily",
            Self::Weekly => "weekly",
            Self::Monthly => "monthly",
            Self::Custom => "custom",
            Self::FirstChat => "first_chat",
            Self::Off => "off",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Interval => "매 N분",
            Self::Daily => "매일",
            Self::Weekly => "매주",
            Self::Monthly => "매월",
            Self::Custom => "직접 입력(Cron)",
            Self::FirstChat => "첫 대화 시",
            Self::Off => "수동만",
        }
    }

    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw {
            Some("interval") => Self::Interval,
            Some("weekly") => Self::Weekly,
            Some("monthly") => Self::Monthly,
            Some("custom") => Self::Custom,
            Some("first_chat") => Self::FirstChat,
            Some("off") => Self::Off,
            _ => Self::Daily,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MissedPolicyOption {
    #[default]
    Skip,
    RunOnce,
    CatchUp,
}

impl MissedPolicyOption {
    pub const ALL: [Self; 3] = [Self::Skip, Self::RunOnce, Self::CatchUp];

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::RunOnce => "run_once",
            Self::CatchUp => "catch_up",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Skip => "놓침 건너뛰기",
            Self::RunOnce => "1회 보충 실행",
            Self::CatchUp => "최대 보충 실행",
        }
    }

    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw {
            Some("run_once") => Self::RunOnce,
            Some("catch_up") => Self::CatchUp,
            _ => Self::Skip,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OverlapPolicyOption {
    #[default]
    Skip,
    Queue,
    Allow,
}

impl OverlapPolicyOption {
    pub const ALL: [Self; 3] = [Self::Skip, Self::Queue, Self::Allow];

    pub fn wire_value(self) -> &'static str {
        match self {
            Self::Skip => "skip",
            Self::Queue => "queue",
            Self::Allow => "run_anyway",
        }
    }

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Skip => "중복 건너뛰기",
            Self::Queue => "대기열 누적",
            Self::Allow => "동시 실행 허용",
        }
    }

    pub fn from_wire(raw: Option<&str>) -> Self {
        match raw.map(str::trim).map(str::to_ascii_lowercase).as_deref() {
            Some("queue") => Self::Queue,
            Some("run_anyway" | "allow") => Self::Allow,
            _ => Self::Skip,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RoutineField {
    #[default]
    Title,
    Prompt,
    ScheduleArg,
    QuietStart,
    QuietEnd,
}

#[derive(Debug, Clone)]
pub enum RoutineSavePayload {
    Create {
        bot_id: String,
        request: CreateBotRoutineRequest,
    },
    Patch {
        bot_id: String,
        routine_id: String,
        patch: PatchBotRoutineRequest,
    },
    Delete {
        bot_id: String,
        routine_id: String,
    },
}

#[derive(Debug, Clone)]
struct RoutineEdit {
    mode: SchedulePresetMode,
    arg: String,
    weekly_days: Option<String>,
    invalid_weekly_cron: bool,
    timezone: Option<String>,
    timezone_idx: usize,
    prompt: String,
    paused: bool,
    missed_policy: MissedPolicyOption,
    overlap_policy: OverlapPolicyOption,
    quiet_hours: Option<RoutineQuietHours>,
    critical: bool,
    workflow_id: Option<String>,
}

#[derive(Debug, Clone)]
pub struct RoutineModalState {
    pub bot_id: String,
    pub editing_routine_id: Option<String>,
    original: Option<RoutineEdit>,
    pub title_composer: ComposerBuffer,
    pub prompt_composer: ComposerBuffer,
    pub schedule_arg_composer: ComposerBuffer,
    pub quiet_start_composer: ComposerBuffer,
    pub quiet_end_composer: ComposerBuffer,
    pub active_field: RoutineField,
    pub mode: SchedulePresetMode,
    pub timezone_idx: usize,
    pub paused: bool,
    pub missed_policy: MissedPolicyOption,
    pub overlap_policy: OverlapPolicyOption,
    pub quiet_hours_enabled: bool,
    pub critical: bool,
    pub selected_workflow_id: Option<String>,
    pub available_workflows: Vec<WorkflowDefinitionRecord>,
    pub host_mode: HostMode,
    pub estop_active: bool,
    pub submitting: bool,
    pub confirm_delete: bool,
    pub error_message: Option<String>,
}

impl Default for RoutineModalState {
    fn default() -> Self {
        let mut schedule_arg_composer = ComposerBuffer::new();
        schedule_arg_composer.replace_text_in_range(None, "09:00");
        let mut quiet_start_composer = ComposerBuffer::new();
        quiet_start_composer.replace_text_in_range(None, "22:00");
        let mut quiet_end_composer = ComposerBuffer::new();
        quiet_end_composer.replace_text_in_range(None, "07:00");
        Self {
            bot_id: String::new(),
            editing_routine_id: None,
            original: None,
            title_composer: ComposerBuffer::new(),
            prompt_composer: ComposerBuffer::new(),
            schedule_arg_composer,
            quiet_start_composer,
            quiet_end_composer,
            active_field: RoutineField::Title,
            mode: SchedulePresetMode::Daily,
            timezone_idx: 0,
            paused: false,
            missed_policy: MissedPolicyOption::Skip,
            overlap_policy: OverlapPolicyOption::Skip,
            quiet_hours_enabled: false,
            critical: false,
            selected_workflow_id: None,
            available_workflows: Vec::new(),
            host_mode: HostMode::Normal,
            estop_active: false,
            submitting: false,
            confirm_delete: false,
            error_message: None,
        }
    }
}

impl RoutineModalState {
    pub fn reset_for_bot(
        &mut self,
        bot_id: String,
        existing: Option<&BotRoutineSummary>,
        workflows: Vec<WorkflowDefinitionRecord>,
        host_mode: HostMode,
        estop_active: bool,
    ) {
        self.bot_id = bot_id;
        self.available_workflows = workflows;
        self.host_mode = host_mode;
        self.estop_active = estop_active;
        self.submitting = false;
        self.confirm_delete = false;
        self.error_message = None;
        self.active_field = RoutineField::Title;
        self.title_composer.clear();
        self.prompt_composer.clear();
        self.schedule_arg_composer.clear();
        self.quiet_start_composer.clear();
        self.quiet_end_composer.clear();

        if let Some(routine) = existing {
            self.editing_routine_id = Some(routine.routine_id.clone());
            if let Some(title) = &routine.title {
                self.title_composer.replace_text_in_range(None, title);
            }
            if let Some(prompt) = &routine.prompt_md {
                self.prompt_composer.replace_text_in_range(None, prompt);
            }
            self.mode = SchedulePresetMode::from_wire(routine.schedule_mode.as_deref());
            let arg = match self.mode {
                SchedulePresetMode::Interval => routine
                    .interval_minutes
                    .map(|m| m.to_string())
                    .unwrap_or_else(|| "15".to_string()),
                SchedulePresetMode::Custom => routine
                    .cron
                    .clone()
                    .unwrap_or_else(|| "*/15 * * * *".to_string()),
                SchedulePresetMode::Monthly => {
                    format!(
                        "{}:{}",
                        routine.day_of_month.unwrap_or(1),
                        routine.time_of_day.as_deref().unwrap_or("09:00")
                    )
                }
                _ => routine
                    .time_of_day
                    .clone()
                    .unwrap_or_else(|| "09:00".to_string()),
            };
            self.schedule_arg_composer.replace_text_in_range(None, &arg);
            let timezone = routine
                .timezone
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    routine
                        .quiet_hours
                        .as_ref()?
                        .timezone
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                });
            self.timezone_idx = timezone.map_or(0, |tz| {
                PRESET_TIMEZONES
                    .iter()
                    .position(|p| *p == tz)
                    .unwrap_or(PRESET_TIMEZONES.len())
            });
            self.paused = routine
                .paused
                .unwrap_or(routine.watch_disabled || routine.state == "paused");
            self.missed_policy = MissedPolicyOption::from_wire(routine.missed_policy.as_deref());
            self.overlap_policy = OverlapPolicyOption::from_wire(routine.overlap_policy.as_deref());
            if let Some(qh) = &routine.quiet_hours {
                self.quiet_hours_enabled = true;
                let start = if qh.start.trim().is_empty() {
                    "22:00"
                } else {
                    qh.start.trim()
                };
                let end = if qh.end.trim().is_empty() {
                    "07:00"
                } else {
                    qh.end.trim()
                };
                self.quiet_start_composer.replace_text_in_range(None, start);
                self.quiet_end_composer.replace_text_in_range(None, end);
            } else {
                self.quiet_hours_enabled = false;
                self.quiet_start_composer
                    .replace_text_in_range(None, "22:00");
                self.quiet_end_composer.replace_text_in_range(None, "07:00");
            }
            self.critical = routine.critical.unwrap_or(false);
            self.selected_workflow_id = routine
                .workflow_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            let weekly_days = if self.mode == SchedulePresetMode::Weekly {
                routine
                    .days_of_week
                    .as_ref()
                    .filter(|d| !d.is_empty())
                    .map(|d| d.join(","))
                    .or_else(|| {
                        let mut fields = routine.cron.as_deref()?.split_whitespace();
                        let days = fields.nth(4)?;
                        fields.next().is_none().then(|| days.to_owned())
                    })
            } else {
                None
            };
            self.original = Some(RoutineEdit {
                mode: self.mode,
                arg,
                invalid_weekly_cron: self.mode == SchedulePresetMode::Weekly
                    && weekly_days.is_none()
                    && routine
                        .cron
                        .as_deref()
                        .is_some_and(|s| !s.trim().is_empty()),
                weekly_days,
                timezone: timezone.map(str::to_owned),
                timezone_idx: self.timezone_idx,
                prompt: self.prompt_composer.text().trim().to_owned(),
                paused: self.paused,
                missed_policy: self.missed_policy,
                overlap_policy: self.overlap_policy,
                quiet_hours: routine.quiet_hours.as_ref().map(|qh| RoutineQuietHours {
                    start: self.quiet_start_composer.text().to_owned(),
                    end: self.quiet_end_composer.text().to_owned(),
                    timezone: qh
                        .timezone
                        .as_deref()
                        .map(str::trim)
                        .filter(|tz| !tz.is_empty())
                        .map(str::to_owned),
                }),
                critical: self.critical,
                workflow_id: self.selected_workflow_id.clone(),
            });
        } else {
            self.original = None;
            self.editing_routine_id = None;
            self.mode = SchedulePresetMode::Daily;
            self.schedule_arg_composer
                .replace_text_in_range(None, "09:00");
            self.quiet_start_composer
                .replace_text_in_range(None, "22:00");
            self.quiet_end_composer.replace_text_in_range(None, "07:00");
            self.timezone_idx = 0;
            self.paused = host_mode != HostMode::Normal || estop_active;
            self.missed_policy = MissedPolicyOption::Skip;
            self.overlap_policy = OverlapPolicyOption::Skip;
            self.quiet_hours_enabled = false;
            self.critical = false;
            self.selected_workflow_id = None;
        }
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            RoutineField::Title => &self.title_composer,
            RoutineField::Prompt => &self.prompt_composer,
            RoutineField::ScheduleArg => &self.schedule_arg_composer,
            RoutineField::QuietStart => &self.quiet_start_composer,
            RoutineField::QuietEnd => &self.quiet_end_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            RoutineField::Title => &mut self.title_composer,
            RoutineField::Prompt => &mut self.prompt_composer,
            RoutineField::ScheduleArg => &mut self.schedule_arg_composer,
            RoutineField::QuietStart => &mut self.quiet_start_composer,
            RoutineField::QuietEnd => &mut self.quiet_end_composer,
        }
    }

    pub fn timezone(&self) -> &str {
        PRESET_TIMEZONES
            .get(self.timezone_idx)
            .copied()
            .or_else(|| self.original.as_ref()?.timezone.as_deref())
            .unwrap_or(PRESET_TIMEZONES[0])
    }

    pub fn preview_cron(&self) -> Option<String> {
        let arg = self.schedule_arg_composer.text().trim();
        match self.mode {
            SchedulePresetMode::Interval => {
                let mins = arg.parse::<u32>().ok().filter(|v| *v >= 1 && *v <= 59)?;
                Some(format!("*/{mins} * * * *"))
            }
            SchedulePresetMode::Daily => {
                let (h, m) = parse_hhmm(if arg.is_empty() { "09:00" } else { arg })?;
                Some(format!("{m} {h} * * *"))
            }
            SchedulePresetMode::Weekly => {
                if self
                    .original
                    .as_ref()
                    .is_some_and(|edit| edit.invalid_weekly_cron)
                {
                    return None;
                }
                let (h, m) = parse_hhmm(if arg.is_empty() { "09:00" } else { arg })?;
                let days = self
                    .original
                    .as_ref()
                    .and_then(|edit| edit.weekly_days.as_deref())
                    .unwrap_or("1,2,3,4,5");
                Some(format!("{m} {h} * * {days}"))
            }
            SchedulePresetMode::Monthly => {
                let (day, hhmm) = match arg.split_once(':') {
                    Some((d, rest)) => (d.trim().parse::<u8>().ok()?, rest),
                    None => (1, if arg.is_empty() { "09:00" } else { arg }),
                };
                if !(1..=28).contains(&day) {
                    return None;
                }
                let (h, m) = parse_hhmm(hhmm)?;
                Some(format!("{m} {h} {day} * *"))
            }
            SchedulePresetMode::Custom => {
                let fields: Vec<&str> = arg.split_whitespace().collect();
                if fields.len() == 5 {
                    Some(fields.join(" "))
                } else {
                    None
                }
            }
            SchedulePresetMode::FirstChat | SchedulePresetMode::Off => None,
        }
    }

    pub fn build_payload(&mut self) -> Result<RoutineSavePayload, String> {
        self.title_composer.unmark_text();
        self.prompt_composer.unmark_text();
        self.schedule_arg_composer.unmark_text();
        self.quiet_start_composer.unmark_text();
        self.quiet_end_composer.unmark_text();

        if self.bot_id.trim().is_empty() {
            return Err("선택된 봇이 없습니다.".to_string());
        }
        let title = self.title_composer.text().trim().to_string();
        if title.is_empty() {
            return Err("스케줄 이름을 입력해 주세요.".to_string());
        }
        let original = self.original.as_ref();
        let prompt_raw = self.prompt_composer.text().trim();
        let prompt_md = if prompt_raw.is_empty() {
            title.clone()
        } else {
            prompt_raw.to_owned()
        };
        let arg = self.schedule_arg_composer.text().trim();
        let mode_changed = original.is_none_or(|edit| edit.mode != self.mode);
        let schedule_changed = mode_changed || original.is_some_and(|edit| edit.arg.trim() != arg);
        let cron = schedule_changed.then(|| self.preview_cron()).flatten();
        if schedule_changed
            && !matches!(
                self.mode,
                SchedulePresetMode::FirstChat | SchedulePresetMode::Off
            )
            && cron.is_none()
        {
            return Err(match self.mode {
                SchedulePresetMode::Weekly
                    if original.is_some_and(|edit| edit.invalid_weekly_cron) =>
                {
                    "기존 주간 일정에서 요일을 확인할 수 없어 시간을 바꿀 수 없습니다."
                }
                SchedulePresetMode::Interval => "간격(분)은 1~59 사이 정수로 입력해 주세요.",
                SchedulePresetMode::Custom => "Cron 식은 공백으로 구분된 5개 필드로 입력해 주세요.",
                SchedulePresetMode::Monthly => {
                    "월간 실행은 '일:HH:MM' 또는 'HH:MM' 형식으로 입력해 주세요."
                }
                _ => "실행 시각은 HH:MM 형식(예: 09:00)으로 입력해 주세요.",
            }
            .to_string());
        }
        let interval_minutes = if schedule_changed && self.mode == SchedulePresetMode::Interval {
            arg.parse::<u32>().ok()
        } else {
            None
        };
        let time_of_day = if schedule_changed
            && matches!(
                self.mode,
                SchedulePresetMode::Daily | SchedulePresetMode::Weekly
            ) {
            Some(if arg.is_empty() {
                "09:00".to_string()
            } else {
                arg.to_owned()
            })
        } else {
            None
        };
        let days_of_week = if mode_changed && self.mode == SchedulePresetMode::Weekly {
            Some(vec![
                "mon".to_string(),
                "tue".to_string(),
                "wed".to_string(),
                "thu".to_string(),
                "fri".to_string(),
            ])
        } else {
            None
        };
        let day_of_month = if schedule_changed && self.mode == SchedulePresetMode::Monthly {
            arg.split_once(':')
                .and_then(|(d, _)| d.trim().parse::<u8>().ok())
                .or(Some(1))
        } else {
            None
        };
        let prev_quiet = original.and_then(|edit| edit.quiet_hours.as_ref());
        let quiet_changed = match prev_quiet {
            Some(qh) => {
                !self.quiet_hours_enabled
                    || qh.start.trim() != self.quiet_start_composer.text().trim()
                    || qh.end.trim() != self.quiet_end_composer.text().trim()
            }
            None => self.quiet_hours_enabled,
        };
        let quiet_hours = if quiet_changed && self.quiet_hours_enabled {
            let (sh, sm) = parse_hhmm(self.quiet_start_composer.text()).ok_or_else(|| {
                "방해 금지 시간은 HH:MM 형식(예: 22:00~07:00)으로 입력해 주세요.".to_string()
            })?;
            let (eh, em) = parse_hhmm(self.quiet_end_composer.text()).ok_or_else(|| {
                "방해 금지 시간은 HH:MM 형식(예: 22:00~07:00)으로 입력해 주세요.".to_string()
            })?;
            if (sh, sm) == (eh, em) {
                return Err("방해 금지 시작 시각과 종료 시각은 달라야 합니다.".to_string());
            }
            Some(RoutineQuietHours {
                start: format!("{sh:02}:{sm:02}"),
                end: format!("{eh:02}:{em:02}"),
                timezone: match prev_quiet {
                    Some(qh) => qh.timezone.clone(),
                    None => Some(self.timezone().to_string()),
                },
            })
        } else {
            None
        };
        let effective_paused =
            self.paused || self.host_mode != HostMode::Normal || self.estop_active;

        if self.editing_routine_id.is_some() != original.is_some() {
            return Err("원래 일정을 확인할 수 없습니다. 일정을 다시 열어 주세요.".into());
        }
        if let (Some(routine_id), Some(edit)) = (&self.editing_routine_id, original) {
            if edit.paused && !self.paused && effective_paused {
                return Err("전체 정지나 재개 대기를 해제한 뒤 일정을 재개해 주세요.".into());
            }
            Ok(RoutineSavePayload::Patch {
                bot_id: self.bot_id.clone(),
                routine_id: routine_id.clone(),
                patch: PatchBotRoutineRequest {
                    title: Some(title),
                    prompt_md: (prompt_raw != edit.prompt).then_some(prompt_md),
                    schedule_mode: mode_changed.then(|| self.mode.wire_value().to_string()),
                    cron,
                    time_of_day,
                    days_of_week,
                    day_of_month,
                    interval_minutes,
                    timezone: (self.timezone_idx != edit.timezone_idx)
                        .then(|| self.timezone().to_string()),
                    paused: (self.paused != edit.paused).then_some(self.paused),
                    missed_policy: (self.missed_policy != edit.missed_policy)
                        .then(|| self.missed_policy.wire_value().to_string()),
                    overlap_policy: (self.overlap_policy != edit.overlap_policy)
                        .then(|| self.overlap_policy.wire_value().to_string()),
                    quiet_hours: quiet_changed.then_some(quiet_hours),
                    critical: (self.critical != edit.critical).then_some(self.critical),
                    workflow_id: (self.selected_workflow_id != edit.workflow_id)
                        .then(|| self.selected_workflow_id.clone()),
                    ..Default::default()
                },
            })
        } else {
            Ok(RoutineSavePayload::Create {
                bot_id: self.bot_id.clone(),
                request: CreateBotRoutineRequest {
                    title,
                    prompt_md: Some(prompt_md),
                    schedule_mode: Some(self.mode.wire_value().to_string()),
                    cron,
                    time_of_day,
                    days_of_week,
                    day_of_month,
                    interval_minutes,
                    interval_hours: None,
                    timezone: Some(self.timezone().to_string()),
                    paused: Some(effective_paused),
                    missed_policy: Some(self.missed_policy.wire_value().to_string()),
                    max_catch_up: Some(3),
                    overlap_policy: Some(self.overlap_policy.wire_value().to_string()),
                    quiet_hours,
                    critical: Some(self.critical),
                    skill_ids: None,
                    workflow_id: self.selected_workflow_id.clone(),
                },
            })
        }
    }
}

fn parse_hhmm(raw: &str) -> Option<(u8, u8)> {
    let (h_str, m_str) = raw.trim().split_once(':')?;
    let h = h_str.trim().parse::<u8>().ok()?;
    let m = m_str.trim().parse::<u8>().ok()?;
    if h <= 23 && m <= 59 {
        Some((h, m))
    } else {
        None
    }
}

pub type SubmitRoutineHandler = Arc<dyn Fn(RoutineSavePayload) + Send + Sync>;
pub type CloseRoutineHandler = Arc<dyn Fn() + Send + Sync>;

pub struct RoutineModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: RoutineModalState,
    cursor_blink: CursorBlink,
    title_bounds: Option<Bounds<Pixels>>,
    prompt_bounds: Option<Bounds<Pixels>>,
    arg_bounds: Option<Bounds<Pixels>>,
    quiet_start_bounds: Option<Bounds<Pixels>>,
    quiet_end_bounds: Option<Bounds<Pixels>>,
    title_caret_x: Option<Pixels>,
    prompt_caret_x: Option<Pixels>,
    arg_caret_x: Option<Pixels>,
    quiet_start_caret_x: Option<Pixels>,
    quiet_end_caret_x: Option<Pixels>,
    pub(crate) body_scroll: ScrollHandle,
    on_submit: SubmitRoutineHandler,
    on_close: CloseRoutineHandler,
}

impl RoutineModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitRoutineHandler,
        on_close: CloseRoutineHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: RoutineModalState::default(),
            cursor_blink: CursorBlink::default(),
            title_bounds: None,
            prompt_bounds: None,
            arg_bounds: None,
            quiet_start_bounds: None,
            quiet_end_bounds: None,
            title_caret_x: None,
            prompt_caret_x: None,
            arg_caret_x: None,
            quiet_start_caret_x: None,
            quiet_end_caret_x: None,
            body_scroll: ScrollHandle::new(),
            on_submit,
            on_close,
        }
    }

    fn switch_field(&mut self, target: RoutineField, window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_field = target;
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        match self.state.build_payload() {
            Ok(payload) => {
                self.state.submitting = true;
                self.state.error_message = None;
                cx.notify();
                (self.on_submit)(payload);
            }
            Err(err) => {
                self.state.error_message = Some(err);
                cx.notify();
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        if self.state.active_composer().is_composing() {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.active_composer_mut().unmark_text();
                (self.on_close)();
                cx.stop_propagation();
            }
            "tab" => {
                self.state.active_composer_mut().unmark_text();
                let quiet_on = self.state.quiet_hours_enabled;
                self.state.active_field = if ks.modifiers.shift {
                    match self.state.active_field {
                        RoutineField::Title => {
                            if quiet_on {
                                RoutineField::QuietEnd
                            } else {
                                RoutineField::ScheduleArg
                            }
                        }
                        RoutineField::Prompt => RoutineField::Title,
                        RoutineField::ScheduleArg => RoutineField::Prompt,
                        RoutineField::QuietStart => RoutineField::ScheduleArg,
                        RoutineField::QuietEnd => RoutineField::QuietStart,
                    }
                } else {
                    match self.state.active_field {
                        RoutineField::Title => RoutineField::Prompt,
                        RoutineField::Prompt => RoutineField::ScheduleArg,
                        RoutineField::ScheduleArg => {
                            if quiet_on {
                                RoutineField::QuietStart
                            } else {
                                RoutineField::Title
                            }
                        }
                        RoutineField::QuietStart => RoutineField::QuietEnd,
                        RoutineField::QuietEnd => RoutineField::Title,
                    }
                };
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                self.submit(cx);
                cx.stop_propagation();
            }
            "backspace" => {
                if self.state.active_composer_mut().backspace() {
                    self.state.error_message = None;
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer_mut().delete() {
                    self.state.error_message = None;
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                self.state.active_composer_mut().move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                self.state.active_composer_mut().move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.state.active_composer_mut().move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.state.active_composer_mut().move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_mouse_down(
        &mut self,
        _event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    fn on_paste(&mut self, _: &RoutineModalPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let clean = text.replace(['\r', '\n'], " ");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &clean);
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }
}

impl Focusable for RoutineModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for RoutineModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .active_composer_mut()
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.active_composer().selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.active_composer().marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.active_composer_mut().unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
        self.state.error_message = None;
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
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.state.error_message = None;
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
        let (bounds, caret_x) = match self.state.active_field {
            RoutineField::Title => (self.title_bounds, self.title_caret_x),
            RoutineField::Prompt => (self.prompt_bounds, self.prompt_caret_x),
            RoutineField::ScheduleArg => (self.arg_bounds, self.arg_caret_x),
            RoutineField::QuietStart => (self.quiet_start_bounds, self.quiet_start_caret_x),
            RoutineField::QuietEnd => (self.quiet_end_bounds, self.quiet_end_caret_x),
        };
        let base = bounds.unwrap_or(element_bounds);
        let x = caret_x.unwrap_or_else(|| base.left() + px(space::S3U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S2_5U)),
            size(px(space::S3U), px(space::S5U)),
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

struct RoutineFieldInputHook {
    modal: Entity<RoutineModal>,
    field: RoutineField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for RoutineFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for RoutineFieldInputHook {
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
        style.size.height = px(space::legacy::PX38).into();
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
        let single_line = self.text.replace('\n', " ");
        let display: SharedString = if single_line.is_empty() {
            self.placeholder.into()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = marked.start.min(display.len());
            let m_end = marked.end.min(display.len());
            let mut r = Vec::new();
            if m_start > 0 {
                r.push(TextRun {
                    len: m_start,
                    font: font.clone(),
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            if m_end > m_start {
                r.push(TextRun {
                    len: m_end - m_start,
                    font: font.clone(),
                    color: rgb(self.palette.fg).into(),
                    background_color: Some(rgba(self.palette.ime_bg).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(self.palette.term_cursor).into()),
                        thickness: px(space::S0_5U),
                        wavy: false,
                    }),
                    strikethrough: None,
                });
            }
            if display.len() > m_end {
                r.push(TextRun {
                    len: display.len() - m_end,
                    font,
                    color,
                    background_color: None,
                    underline: None,
                    strikethrough: None,
                });
            }
            r
        } else {
            vec![TextRun {
                len: display.len(),
                font,
                color,
                background_color: None,
                underline: None,
                strikethrough: None,
            }]
        };
        let shaped = window
            .text_system()
            .shape_line(display, px(space::legacy::PX13), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S3U) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            RoutineField::Title => {
                m.title_bounds = Some(bounds);
                m.title_caret_x = Some(caret_x);
            }
            RoutineField::Prompt => {
                m.prompt_bounds = Some(bounds);
                m.prompt_caret_x = Some(caret_x);
            }
            RoutineField::ScheduleArg => {
                m.arg_bounds = Some(bounds);
                m.arg_caret_x = Some(caret_x);
            }
            RoutineField::QuietStart => {
                m.quiet_start_bounds = Some(bounds);
                m.quiet_start_caret_x = Some(caret_x);
            }
            RoutineField::QuietEnd => {
                m.quiet_end_bounds = Some(bounds);
                m.quiet_end_caret_x = Some(caret_x);
            }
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
            let focus_handle = self.modal.read(cx).focus_handle.clone();
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.modal.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let origin = gpui::point(
                    bounds.left() + px(space::S3U),
                    bounds.top() + px(space::legacy::PX9),
                );
                let _ = line.paint(origin, px(space::S5U), window, cx);
                if self.is_active && self.modal_focused {
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        self.selected.end.min(self.text.len())
                    };
                    let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                    window.paint_quad(gpui::fill(
                        Bounds::new(
                            gpui::point(cx_pos, origin.y),
                            size(px(space::S0_5U), px(space::legacy::PX18)),
                        ),
                        rgb(self.palette.term_cursor),
                    ));
                }
            });
        }
    }
}

impl Render for RoutineModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme_mode);
        let is_focused = self.focus_handle.is_focused(window);
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !self.state.submitting && window.is_window_active(),
            cx,
        );
        let (action_bg, action_fg) = primary_action_style(palette, !self.state.submitting);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let is_editing = self.state.editing_routine_id.is_some();
        let on_close_header = self.on_close.clone();
        let on_close_footer = self.on_close.clone();

        let mut presets_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for (idx, preset) in SchedulePresetMode::ALL.iter().copied().enumerate() {
            let active = self.state.mode == preset;
            presets_row = presets_row.child(
                div()
                    .id(("routine-preset", idx))
                    .px(px(space::S2_5U))
                    .py(px(space::S1U))
                    .rounded(px(radius::legacy::R8))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.s2)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .font_weight(if active {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.mode = preset;
                        this.state.schedule_arg_composer.clear();
                        let default_arg = match preset {
                            SchedulePresetMode::Interval => "15",
                            SchedulePresetMode::Monthly => "1:09:00",
                            SchedulePresetMode::Custom => "*/15 * * * *",
                            _ => "09:00",
                        };
                        this.state
                            .schedule_arg_composer
                            .replace_text_in_range(None, default_arg);
                        this.state.error_message = None;
                        cx.notify();
                    }))
                    .child(preset.label_ko()),
            );
        }

        let mut missed_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for (idx, pol) in MissedPolicyOption::ALL.iter().copied().enumerate() {
            let active = self.state.missed_policy == pol;
            missed_row = missed_row.child(
                div()
                    .id(("routine-missed-pol", idx))
                    .flex_1()
                    .min_w_0()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::legacy::R6))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .text_center()
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.missed_policy = pol;
                        cx.notify();
                    }))
                    .child(pol.label_ko()),
            );
        }

        let mut overlap_row = div()
            .w_full()
            .min_w_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for (idx, pol) in OverlapPolicyOption::ALL.iter().copied().enumerate() {
            let active = self.state.overlap_policy == pol;
            overlap_row = overlap_row.child(
                div()
                    .id(("routine-overlap-pol", idx))
                    .flex_1()
                    .min_w_0()
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::legacy::R6))
                    .bg(if active {
                        rgb(palette.s3)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if active {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .text_size(px(type_scale::legacy::T12))
                    .text_center()
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg3)
                    })
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.overlap_policy = pol;
                        cx.notify();
                    }))
                    .child(pol.label_ko()),
            );
        }

        let cron_preview = self.state.preview_cron().unwrap_or_else(|| {
            if self.state.mode == SchedulePresetMode::FirstChat {
                "첫 대화 시 1회 자동 실행 (Cron 없음)".to_string()
            } else {
                "비주기 (자동 Cron 없음)".to_string()
            }
        });
        let selected_wf_label = self
            .state
            .selected_workflow_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|wf_id| {
                self.state
                    .available_workflows
                    .iter()
                    .find(|w| w.workflow_id == wf_id)
                    .map(|w| w.name.clone())
                    .unwrap_or_else(|| wf_id.to_string())
            })
            .unwrap_or_else(|| "단일 루틴 실행 (워크플로우 연결 안 함)".to_string());

        let title_active = self.state.active_field == RoutineField::Title;
        let prompt_active = self.state.active_field == RoutineField::Prompt;
        let arg_active = self.state.active_field == RoutineField::ScheduleArg;
        let quiet_start_active = self.state.active_field == RoutineField::QuietStart;
        let quiet_end_active = self.state.active_field == RoutineField::QuietEnd;
        let show_workflow_btn =
            !self.state.available_workflows.is_empty() || self.state.selected_workflow_id.is_some();

        let card = div()
            .id("routine-modal")
            .relative()
            .key_context("RoutineModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D640))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line2))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(px(type_scale::BODY))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(palette.fg))
                            .child(if is_editing {
                                "스케줄 편집"
                            } else {
                                "새 스케줄 만들기"
                            }),
                    )
                    .child(
                        div()
                            .id("routine-modal-close")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close_header())
                            .child("✕"),
                    ),
            );

        let mut form_scroll = div()
            .w_full()
            .py(px(space::S2U))
            .flex()
            .flex_col()
            .gap(px(space::S3U));

        if self.state.host_mode != HostMode::Normal || self.state.estop_active {
            let reason = if self.state.editing_routine_id.is_some() {
                "지금은 일정을 재개할 수 없습니다. 제목만 바꾸면 기존 일시정지 설정을 유지합니다."
            } else if self.state.estop_active {
                "전체 봇 멈춤 활성 상태입니다. 저장 시 일시정지 상태로 기록됩니다."
            } else {
                "재개 대기 상태입니다. 저장 시 일시정지 상태로 기록되며 재개 후 실행됩니다."
            };
            form_scroll = form_scroll.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::legacy::R8))
                    .bg(palette.tint_bg(palette.needs))
                    .border_1()
                    .border_color(palette.tint_border(palette.needs))
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.needs))
                    .child(reason),
            );
        }

        form_scroll = form_scroll
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("스케줄 이름"),
                    )
                    .child(
                        div()
                            .id("routine-title-field")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if title_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(RoutineField::Title, window, cx);
                                }),
                            )
                            .child(RoutineFieldInputHook {
                                modal: cx.entity().clone(),
                                field: RoutineField::Title,
                                palette,
                                placeholder: "예: 매일 아침 PR 요약",
                                text: self.state.title_composer.text().to_string(),
                                selected: self.state.title_composer.selected_range(),
                                marked: self.state.title_composer.marked_range(),
                                is_active: title_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("주기 프리셋"),
                    )
                    .child(presets_row),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .flex()
                    .gap(px(space::S2U))
                    .items_center()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .id("routine-arg-field")
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if arg_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(RoutineField::ScheduleArg, window, cx);
                                }),
                            )
                            .child(RoutineFieldInputHook {
                                modal: cx.entity().clone(),
                                field: RoutineField::ScheduleArg,
                                palette,
                                placeholder: "HH:MM / 간격(분) / 5필드 Cron",
                                text: self.state.schedule_arg_composer.text().to_string(),
                                selected: self.state.schedule_arg_composer.selected_range(),
                                marked: self.state.schedule_arg_composer.marked_range(),
                                is_active: arg_active,
                                modal_focused: caret_visible,
                            }),
                    )
                    .child(
                        div()
                            .id("routine-tz-cycle")
                            .flex_shrink_0()
                            .px(px(space::S3U))
                            .py(px(space::S2U))
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg))
                            .whitespace_nowrap()
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                let count = PRESET_TIMEZONES.len()
                                    + usize::from(this.state.original.as_ref().is_some_and(
                                        |edit| edit.timezone_idx == PRESET_TIMEZONES.len(),
                                    ));
                                this.state.timezone_idx = (this.state.timezone_idx + 1) % count;
                                cx.notify();
                            }))
                            .child(format!("시간대: {}", self.state.timezone())),
                    ),
            )
            .child(
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::legacy::R8))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .font_family(crate::theme::MONO_FONT_FAMILY)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(format!("계산된 Cron: {cron_preview}")),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(space::S1U))
                    .child(
                        div()
                            .text_size(px(type_scale::legacy::T12))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("실행 지시사항"),
                    )
                    .child(
                        div()
                            .id("routine-prompt-field")
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if prompt_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(RoutineField::Prompt, window, cx);
                                }),
                            )
                            .child(RoutineFieldInputHook {
                                modal: cx.entity().clone(),
                                field: RoutineField::Prompt,
                                palette,
                                placeholder: "실행 시 수행할 작업 지시를 입력하세요.",
                                text: self.state.prompt_composer.text().to_string(),
                                selected: self.state.prompt_composer.selected_range(),
                                marked: self.state.prompt_composer.marked_range(),
                                is_active: prompt_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            )
            .child(missed_row)
            .child(overlap_row)
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .id("routine-quiet-toggle")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R8))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(if self.state.quiet_hours_enabled {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.quiet_hours_enabled = !this.state.quiet_hours_enabled;
                                if !this.state.quiet_hours_enabled
                                    && matches!(
                                        this.state.active_field,
                                        RoutineField::QuietStart | RoutineField::QuietEnd
                                    )
                                {
                                    this.state.active_field = RoutineField::Title;
                                }
                                cx.notify();
                            }))
                            .child(if self.state.quiet_hours_enabled {
                                "야간 무음: 켜짐"
                            } else {
                                "야간 무음: 꺼짐"
                            }),
                    )
                    .when(self.state.quiet_hours_enabled, |d| {
                        d.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .id("routine-quiet-start-field")
                                        .w(px(space::S9U))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.sunk))
                                        .border(px(crate::theme::border::HAIRLINE))
                                        .border_color(if quiet_start_active && is_focused {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line2)
                                        })
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.switch_field(
                                                    RoutineField::QuietStart,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(RoutineFieldInputHook {
                                            modal: cx.entity().clone(),
                                            field: RoutineField::QuietStart,
                                            palette,
                                            placeholder: "22:00",
                                            text: self
                                                .state
                                                .quiet_start_composer
                                                .text()
                                                .to_string(),
                                            selected: self
                                                .state
                                                .quiet_start_composer
                                                .selected_range(),
                                            marked: self.state.quiet_start_composer.marked_range(),
                                            is_active: quiet_start_active,
                                            modal_focused: caret_visible,
                                        }),
                                )
                                .child(
                                    div()
                                        .text_size(px(type_scale::UI))
                                        .text_color(rgb(palette.fg3))
                                        .child("–"),
                                )
                                .child(
                                    div()
                                        .id("routine-quiet-end-field")
                                        .w(px(space::S9U))
                                        .flex_shrink_0()
                                        .overflow_hidden()
                                        .rounded(px(radius::MD))
                                        .bg(rgb(palette.sunk))
                                        .border(px(crate::theme::border::HAIRLINE))
                                        .border_color(if quiet_end_active && is_focused {
                                            palette.active_border()
                                        } else {
                                            rgba(palette.line2)
                                        })
                                        .cursor_text()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, window, cx| {
                                                this.switch_field(
                                                    RoutineField::QuietEnd,
                                                    window,
                                                    cx,
                                                );
                                            }),
                                        )
                                        .child(RoutineFieldInputHook {
                                            modal: cx.entity().clone(),
                                            field: RoutineField::QuietEnd,
                                            palette,
                                            placeholder: "07:00",
                                            text: self.state.quiet_end_composer.text().to_string(),
                                            selected: self
                                                .state
                                                .quiet_end_composer
                                                .selected_range(),
                                            marked: self.state.quiet_end_composer.marked_range(),
                                            is_active: quiet_end_active,
                                            modal_focused: caret_visible,
                                        }),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("routine-critical-toggle")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.s2))
                            .border(px(crate::theme::border::HAIRLINE))
                            .border_color(if self.state.critical {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.critical = !this.state.critical;
                                cx.notify();
                            }))
                            .child(if self.state.critical {
                                "긴급(무음 무시): 켜짐"
                            } else {
                                "긴급(무음 무시): 꺼짐"
                            }),
                    )
                    .child(
                        div()
                            .id("routine-paused-toggle")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R8))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.paused = !this.state.paused;
                                cx.notify();
                            }))
                            .child(if is_editing {
                                if self.state.paused {
                                    "상태: 일시정지"
                                } else {
                                    "상태: 활성"
                                }
                            } else if self.state.paused {
                                "초기 상태: 일시정지"
                            } else {
                                "초기 상태: 활성"
                            }),
                    )
                    .when(show_workflow_btn, |d| {
                        d.child(
                            div()
                                .id("routine-workflow-cycle")
                                .max_w_full()
                                .truncate()
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::legacy::R8))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    let len = this.state.available_workflows.len();
                                    if len == 0 {
                                        this.state.selected_workflow_id = None;
                                    } else {
                                        let next_idx = this
                                            .state
                                            .selected_workflow_id
                                            .as_deref()
                                            .and_then(|cur| {
                                                this.state
                                                    .available_workflows
                                                    .iter()
                                                    .position(|w| w.workflow_id == cur)
                                                    .map(|i| i + 1)
                                            })
                                            .unwrap_or(0);
                                        this.state.selected_workflow_id = if next_idx >= len {
                                            None
                                        } else {
                                            Some(
                                                this.state.available_workflows[next_idx]
                                                    .workflow_id
                                                    .clone(),
                                            )
                                        };
                                    }
                                    cx.notify();
                                }))
                                .child(format!("연결 흐름: {selected_wf_label}")),
                        )
                    }),
            );

        if let Some(err) = &self.state.error_message {
            form_scroll = form_scroll.child(
                div()
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::legacy::R8))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        let scroll_view = crate::ui_components::render_block_scroll_viewport(
            "routine-modal-scroll",
            &self.body_scroll,
            form_scroll,
        );

        let confirm_delete = self.state.confirm_delete;
        card.child(scroll_view).child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .pt(px(space::S1U))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(space::S2U))
                        .when(is_editing && !confirm_delete, |d| {
                            d.child(
                                div()
                                    .id("routine-modal-delete")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S3U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::legacy::R8))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(danger_bg))
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(danger_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.confirm_delete = true;
                                        cx.notify();
                                    }))
                                    .child("스케줄 삭제"),
                            )
                        })
                        .when(is_editing && confirm_delete, |d| {
                            d.child(
                                div()
                                    .id("routine-modal-delete-confirm")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S3U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::legacy::R8))
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_size(px(type_scale::legacy::T12))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(danger_fg)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        if let Some(routine_id) =
                                            this.state.editing_routine_id.clone()
                                        {
                                            this.state.confirm_delete = false;
                                            this.state.submitting = true;
                                            (this.on_submit)(RoutineSavePayload::Delete {
                                                bot_id: this.state.bot_id.clone(),
                                                routine_id,
                                            });
                                            cx.notify();
                                        }
                                    }))
                                    .child("영구 삭제 확인"),
                            )
                            .child(
                                div()
                                    .id("routine-modal-delete-cancel")
                                    .flex_shrink_0()
                                    .whitespace_nowrap()
                                    .px(px(space::S2_5U))
                                    .py(px(space::S1_5U))
                                    .rounded(px(radius::legacy::R8))
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.state.confirm_delete = false;
                                        cx.notify();
                                    }))
                                    .child("취소"),
                            )
                        })
                        .child(
                            div()
                                .min_w(px(dim::legacy::D140))
                                .max_w_full()
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg4))
                                .child(if confirm_delete {
                                    "삭제하면 예약이 영구 중단되며 되돌릴 수 없습니다."
                                } else {
                                    "Tab 칸 이동 · Enter 저장 · Esc 닫기"
                                }),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id("routine-modal-cancel")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R8))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .cursor_pointer()
                                .on_click(move |_, _, _| on_close_footer())
                                .child("취소"),
                        )
                        .child(
                            div()
                                .id("routine-modal-submit")
                                .flex_shrink_0()
                                .whitespace_nowrap()
                                .px(px(space::S3_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R8))
                                .bg(action_bg)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit(cx);
                                }))
                                .child(if self.state.submitting {
                                    "저장 중…"
                                } else if is_editing {
                                    "스케줄 수정"
                                } else {
                                    "스케줄 저장"
                                }),
                        ),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interval_and_daily_cron_previews_match_server_contract() {
        let mut state = RoutineModalState {
            bot_id: "bot-1".to_string(),
            ..Default::default()
        };
        state.title_composer.replace_text_in_range(None, "PR 요약");
        state.mode = SchedulePresetMode::Interval;
        state.schedule_arg_composer.clear();
        state
            .schedule_arg_composer
            .replace_text_in_range(None, "15");
        assert_eq!(state.preview_cron().as_deref(), Some("*/15 * * * *"));

        let payload = state.build_payload().expect("valid interval payload");
        match payload {
            RoutineSavePayload::Create { request, .. } => {
                assert_eq!(request.cron.as_deref(), Some("*/15 * * * *"));
                assert_eq!(request.interval_minutes, Some(15));
                assert_eq!(request.paused, Some(false));
            }
            RoutineSavePayload::Patch { .. } | RoutineSavePayload::Delete { .. } => {
                panic!("expected create payload")
            }
        }
    }

    #[test]
    fn boot_hold_forces_paused_state_on_routine_save() {
        let mut state = RoutineModalState::default();
        state.reset_for_bot(
            "bot-1".to_string(),
            None,
            Vec::new(),
            HostMode::BootHold,
            false,
        );
        state
            .title_composer
            .replace_text_in_range(None, "보류 스케줄");
        state.paused = false;
        let payload = state.build_payload().expect("valid payload");
        match payload {
            RoutineSavePayload::Create { request, .. } => assert_eq!(request.paused, Some(true)),
            RoutineSavePayload::Patch { .. } | RoutineSavePayload::Delete { .. } => {
                panic!("expected create")
            }
        }
    }

    #[test]
    fn maps_invalid_datetime_api_error_to_korean_validation_copy() {
        let err = desk_protocol::DeskError::HttpStatus {
            status: 400,
            message: r#"{"error":{"code":"invalid_datetime","message":"Feb 30 does not exist"}}"#
                .to_string(),
        };
        let mapped = crate::backend::format_automation_api_error_ko(&err);
        assert!(mapped.contains("날짜 또는 시간"));
        assert!(!mapped.contains("invalid_datetime"));
    }

    #[test]
    fn weekly_title_does_not_rewrite_days_pause_timezone_or_quiet_hours() {
        let routine = BotRoutineSummary {
            routine_id: "weekly".into(),
            title: Some("회의".into()),
            schedule_mode: Some("weekly".into()),
            time_of_day: Some("09:15".into()),
            days_of_week: Some(vec!["mon".into(), "wed".into()]),
            timezone: Some("Asia/Tokyo".into()),
            paused: Some(false),
            watch_disabled: true,
            max_catch_up: Some(7),
            quiet_hours: Some(RoutineQuietHours {
                start: "22:00".into(),
                end: "06:00".into(),
                timezone: Some("UTC".into()),
            }),
            ..Default::default()
        };
        let mut state = RoutineModalState::default();
        state.reset_for_bot(
            "bot".into(),
            Some(&routine),
            vec![],
            HostMode::Normal,
            false,
        );
        state.title_composer.clear();
        state
            .title_composer
            .replace_text_in_range(None, "회의 변경");
        assert_eq!(state.timezone(), "Asia/Tokyo");
        assert_eq!(state.preview_cron().as_deref(), Some("15 9 * * mon,wed"));
        let RoutineSavePayload::Patch { patch, .. } = state.build_payload().unwrap() else {
            panic!("expected patch")
        };
        assert_eq!(
            serde_json::to_value(patch).unwrap(),
            serde_json::json!({"title":"회의 변경"})
        );
        state.schedule_arg_composer.clear();
        state
            .schedule_arg_composer
            .replace_text_in_range(None, "10:30");
        state.quiet_end_composer.clear();
        state
            .quiet_end_composer
            .replace_text_in_range(None, "07:00");
        let RoutineSavePayload::Patch { patch, .. } = state.build_payload().unwrap() else {
            panic!("expected patch")
        };
        assert_eq!(patch.cron.as_deref(), Some("30 10 * * mon,wed"));
        assert!(patch.days_of_week.is_none());
        assert_eq!(
            patch.quiet_hours.unwrap().unwrap().timezone.as_deref(),
            Some("UTC")
        );
        state.reset_for_bot("other".into(), None, vec![], HostMode::Normal, false);
        state.mode = SchedulePresetMode::Weekly;
        assert_eq!(state.preview_cron().as_deref(), Some("0 9 * * 1,2,3,4,5"));
    }

    #[test]
    fn protected_edits_neither_overwrite_pause_nor_resume_the_routine() {
        let mut routine = BotRoutineSummary {
            routine_id: "weekly".into(),
            title: Some("회의".into()),
            schedule_mode: Some("weekly".into()),
            time_of_day: Some("09:15".into()),
            cron: Some("0 15 9 * * 1,3".into()),
            timezone: Some("  ".into()),
            critical: Some(true),
            paused: Some(false),
            ..Default::default()
        };
        let mut state = RoutineModalState::default();
        for (host, stopped) in [(HostMode::BootHold, false), (HostMode::Normal, true)] {
            routine.paused = Some(false);
            state.reset_for_bot("bot".into(), Some(&routine), vec![], host, stopped);
            assert_eq!(state.timezone(), PRESET_TIMEZONES[0]);
            assert!(state.preview_cron().is_none());
            state.title_composer.clear();
            state.title_composer.replace_text_in_range(None, "수정");
            let RoutineSavePayload::Patch { patch, .. } = state.build_payload().unwrap() else {
                panic!("edit was converted into create")
            };
            assert_eq!(
                serde_json::to_value(patch).unwrap(),
                serde_json::json!({"title":"수정"})
            );
            routine.paused = Some(true);
            state.reset_for_bot("bot".into(), Some(&routine), vec![], host, stopped);
            state.paused = false;
            assert!(state.build_payload().is_err());
        }
        routine.cron = Some("15 9 * * 1,3".into());
        state.reset_for_bot(
            "bot".into(),
            Some(&routine),
            vec![],
            HostMode::Normal,
            false,
        );
        state.paused = false;
        state.critical = false;
        let RoutineSavePayload::Patch { patch, .. } = state.build_payload().unwrap() else {
            panic!("expected explicit resume")
        };
        assert_eq!(patch.paused, Some(false));
        assert_eq!(patch.critical, Some(false));
        state.editing_routine_id = None;
        assert!(state.build_payload().is_err());
    }

    #[test]
    fn weekly_time_edit_requires_recognizable_days_outside_stop_mode() {
        for (cron, valid) in [("0 15 9 * * 1,3", false), ("15 9 * * 1,3", true)] {
            let routine = BotRoutineSummary {
                routine_id: "weekly".into(),
                title: Some("회의".into()),
                schedule_mode: Some("weekly".into()),
                time_of_day: Some("09:15".into()),
                cron: Some(cron.into()),
                paused: Some(false),
                ..Default::default()
            };
            let mut state = RoutineModalState::default();
            state.reset_for_bot(
                "bot".into(),
                Some(&routine),
                vec![],
                HostMode::Normal,
                false,
            );
            state.schedule_arg_composer.clear();
            state
                .schedule_arg_composer
                .replace_text_in_range(None, "10:30");
            let payload = state.build_payload();
            if valid {
                let RoutineSavePayload::Patch { patch, .. } = payload.unwrap() else {
                    panic!("expected time patch")
                };
                assert_eq!(patch.cron.as_deref(), Some("30 10 * * 1,3"));
                assert_eq!(patch.time_of_day.as_deref(), Some("10:30"));
                assert!(patch.paused.is_none());
            } else {
                assert_eq!(
                    payload.err().as_deref(),
                    Some("기존 주간 일정에서 요일을 확인할 수 없어 시간을 바꿀 수 없습니다.")
                );
            }
        }
    }

    #[test]
    fn routine_policies_overlap_quiet_hours_first_chat_and_workflow_roundtrip() {
        let existing = BotRoutineSummary {
            routine_id: "rt-pol".to_string(),
            trigger_kind: "first_chat".to_string(),
            state: "enabled".to_string(),
            watch_disabled: false,
            paused: Some(false),
            last_tick_result: None,
            title: Some("정책 루틴".to_string()),
            prompt_md: Some("정책 테스트 실행".to_string()),
            cron: None,
            schedule_mode: Some("first_chat".to_string()),
            time_of_day: None,
            days_of_week: None,
            day_of_month: None,
            interval_minutes: None,
            interval_hours: None,
            timezone: Some("Asia/Seoul".to_string()),
            next_run_at_ms: None,
            missed_policy: Some("run_once".to_string()),
            max_catch_up: None,
            overlap_policy: Some("run_anyway".to_string()),
            quiet_hours: Some(RoutineQuietHours {
                start: "23:15".to_string(),
                end: "06:45".to_string(),
                timezone: Some("Asia/Seoul".to_string()),
            }),
            critical: Some(true),
            skill_ids: None,
            workflow_id: Some("wf-linked-1".to_string()),
            meta: None,
        };

        let mut state = RoutineModalState::default();
        state.reset_for_bot(
            "bot-1".to_string(),
            Some(&existing),
            Vec::new(),
            HostMode::Normal,
            false,
        );
        assert_eq!(state.mode, SchedulePresetMode::FirstChat);
        assert_eq!(state.overlap_policy, OverlapPolicyOption::Allow);
        assert_eq!(state.overlap_policy.wire_value(), "run_anyway");
        assert!(state.quiet_hours_enabled);
        assert_eq!(state.quiet_start_composer.text(), "23:15");
        assert_eq!(state.quiet_end_composer.text(), "06:45");
        assert!(state.critical);
        assert_eq!(state.selected_workflow_id.as_deref(), Some("wf-linked-1"));
        assert_eq!(state.preview_cron(), None);

        let payload = state
            .build_payload()
            .expect("valid first_chat patch payload");
        match payload {
            RoutineSavePayload::Patch { patch, .. } => {
                assert_eq!(
                    serde_json::to_value(patch).unwrap(),
                    serde_json::json!({"title": "정책 루틴"})
                );
            }
            RoutineSavePayload::Create { .. } | RoutineSavePayload::Delete { .. } => {
                panic!("expected patch payload")
            }
        }

        state.quiet_start_composer.clear();
        state
            .quiet_start_composer
            .replace_text_in_range(None, "99:00");
        assert!(state.build_payload().is_err());

        state.quiet_start_composer.clear();
        state
            .quiet_start_composer
            .replace_text_in_range(None, "22:00");
        state.quiet_end_composer.clear();
        state
            .quiet_end_composer
            .replace_text_in_range(None, "22:00");
        assert!(state.build_payload().is_err());

        state.quiet_hours_enabled = false;
        state.overlap_policy = OverlapPolicyOption::Queue;
        state.selected_workflow_id = None;
        let cleared = state.build_payload().expect("cleared patch payload");
        match cleared {
            RoutineSavePayload::Patch { patch, .. } => {
                assert_eq!(patch.overlap_policy.as_deref(), Some("queue"));
                assert_eq!(patch.quiet_hours, Some(None));
                assert_eq!(patch.workflow_id, Some(None));
            }
            RoutineSavePayload::Create { .. } | RoutineSavePayload::Delete { .. } => {
                panic!("expected patch payload")
            }
        }

        assert_eq!(
            OverlapPolicyOption::from_wire(Some("allow")),
            OverlapPolicyOption::Allow
        );
        assert_eq!(
            OverlapPolicyOption::from_wire(Some("run_anyway")),
            OverlapPolicyOption::Allow
        );
    }
}
