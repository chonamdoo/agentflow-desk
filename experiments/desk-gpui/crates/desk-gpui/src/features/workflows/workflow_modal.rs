use crate::theme::dim;
use crate::ui_components::{
    render_danger_notice, render_fill_column_compact, render_fixed_row_between,
    render_padded_section_column, render_truncated_body_title, render_wrap_row_tight_clamped,
};
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::{
    BotSkillItem, BotSkillWithdrawn, Capabilities, CapabilityId, CreateBotWorkflowRequest,
    HostMode, PatchBotWorkflowRequest, WorkflowDefinitionRecord, WorkflowStepKind,
    WorkflowTriggerSpec, is_capability_available,
};
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};
use serde_json::Value;

use super::workflow_edit::{NEW_BRANCH_GONE, check_branch_goals, keep_branch_goals, untouched};
use crate::composer::{ComposerBuffer, CursorBlink};
use crate::theme::{
    ThemeMode, ThemePalette, border, danger_pill_colors, opacity, primary_action_style, radius,
    space, type_scale,
};

actions!(desk_workflow_modal, [WorkflowModalPaste]);

pub const WORKFLOW_SKILL_CANDIDATES: [&str; 4] = [
    "skill-audit",
    "skill-summary",
    "skill-triage",
    "skill-release-notes",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkflowTriggerChoice {
    #[default]
    Manual,
    Schedule,
    Watch,
    Event,
}

impl WorkflowTriggerChoice {
    pub const ALL: [Self; 4] = [Self::Manual, Self::Schedule, Self::Watch, Self::Event];

    pub fn label_ko(self) -> &'static str {
        match self {
            Self::Manual => "수동 실행",
            Self::Schedule => "주기 스케줄",
            Self::Watch => "감시(Watch)",
            Self::Event => "이벤트",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WorkflowField {
    #[default]
    Name,
    Description,
    Cron,
    StepNote,
}

#[derive(Debug, Clone)]
pub enum WorkflowSavePayload {
    Create {
        bot_id: String,
        request: CreateBotWorkflowRequest,
    },
    Patch {
        bot_id: String,
        saved: Box<WorkflowDefinitionRecord>,
        patch: PatchBotWorkflowRequest,
    },
}

#[derive(Debug, Clone)]
pub struct WorkflowModalState {
    pub bot_id: String,
    pub(crate) saved: Option<WorkflowDefinitionRecord>,
    pub name_composer: ComposerBuffer,
    pub desc_composer: ComposerBuffer,
    pub cron_composer: ComposerBuffer,
    pub step_note_composer: ComposerBuffer,
    pub active_field: WorkflowField,
    pub trigger_choice: WorkflowTriggerChoice,
    pub enabled: bool,
    pub skill_ids: Vec<String>,
    pub available_skills: Vec<BotSkillItem>,
    pub skills_loaded: bool,
    pub skills_load_failed: bool,
    pub steps: Vec<Value>,
    pub selected_step_idx: usize,
    pub host_mode: HostMode,
    pub estop_active: bool,
    pub capabilities: Option<Capabilities>,
    pub submitting: bool,
    pub error_message: Option<String>,
}

impl Default for WorkflowModalState {
    fn default() -> Self {
        let mut cron_composer = ComposerBuffer::new();
        cron_composer.replace_text_in_range(None, "0 9 * * 1-5");
        let steps = vec![
            WorkflowStepKind::Check.default_step_json(0),
            WorkflowStepKind::AskOwner.default_step_json(1),
        ];
        Self {
            bot_id: String::new(),
            saved: None,
            name_composer: ComposerBuffer::new(),
            desc_composer: ComposerBuffer::new(),
            cron_composer,
            step_note_composer: ComposerBuffer::new(),
            active_field: WorkflowField::Name,
            trigger_choice: WorkflowTriggerChoice::Manual,
            enabled: true,
            skill_ids: Vec::new(),
            available_skills: Vec::new(),
            skills_loaded: false,
            skills_load_failed: false,
            steps,
            selected_step_idx: 0,
            host_mode: HostMode::Normal,
            estop_active: false,
            capabilities: None,
            submitting: false,
            error_message: None,
        }
    }
}

impl WorkflowModalState {
    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>) {
        self.capabilities = capabilities;
        if !self.triggers_skills_available() && self.active_field == WorkflowField::Cron {
            self.active_field = WorkflowField::Name;
        }
    }

    pub fn handoff_steps_available(&self) -> bool {
        is_capability_available(
            self.capabilities.as_ref(),
            CapabilityId::BotsWorkflowHandoffSteps,
        )
    }

    pub fn triggers_skills_available(&self) -> bool {
        is_capability_available(
            self.capabilities.as_ref(),
            CapabilityId::BotsWorkflowTriggersSkills,
        )
    }

    fn can_add_step_kind(&self, kind: WorkflowStepKind) -> bool {
        match kind {
            WorkflowStepKind::Ai | WorkflowStepKind::Review => false,
            WorkflowStepKind::DelegateAf => self.handoff_steps_available(),
            _ => true,
        }
    }

    pub fn visible_add_step_kinds(&self) -> Vec<WorkflowStepKind> {
        WorkflowStepKind::ALL
            .iter()
            .copied()
            .filter(|&kind| self.can_add_step_kind(kind))
            .collect()
    }

    pub fn reset_for_bot(
        &mut self,
        bot_id: String,
        existing: Option<&WorkflowDefinitionRecord>,
        host_mode: HostMode,
        estop_active: bool,
    ) {
        self.bot_id = bot_id;
        self.host_mode = host_mode;
        self.estop_active = estop_active;
        self.submitting = false;
        self.error_message = None;
        self.active_field = WorkflowField::Name;
        self.name_composer.clear();
        self.desc_composer.clear();
        self.cron_composer.clear();
        self.step_note_composer.clear();

        if let Some(record) = existing {
            self.saved = Some(record.clone());
            self.name_composer.replace_text_in_range(None, &record.name);
            if !record.description.is_empty() {
                self.desc_composer
                    .replace_text_in_range(None, &record.description);
            }
            self.enabled = record.enabled && !estop_active;
            self.skill_ids = record.skill_ids.clone();
            self.steps = if record.definition.steps.is_empty() {
                vec![WorkflowStepKind::Check.default_step_json(0)]
            } else {
                record.definition.steps.clone()
            };
            match &record.trigger {
                WorkflowTriggerSpec::Manual => {
                    self.trigger_choice = WorkflowTriggerChoice::Manual;
                    self.cron_composer
                        .replace_text_in_range(None, "0 9 * * 1-5");
                }
                WorkflowTriggerSpec::Schedule { cron, .. } => {
                    self.trigger_choice = WorkflowTriggerChoice::Schedule;
                    self.cron_composer.replace_text_in_range(None, cron);
                }
                WorkflowTriggerSpec::Watch { .. } => {
                    self.trigger_choice = WorkflowTriggerChoice::Watch;
                    self.cron_composer
                        .replace_text_in_range(None, "0 9 * * 1-5");
                }
                WorkflowTriggerSpec::Event { .. } => {
                    self.trigger_choice = WorkflowTriggerChoice::Event;
                    self.cron_composer
                        .replace_text_in_range(None, "0 9 * * 1-5");
                }
            }
        } else {
            self.saved = None;
            self.trigger_choice = WorkflowTriggerChoice::Manual;
            self.cron_composer
                .replace_text_in_range(None, "0 9 * * 1-5");
            self.enabled = host_mode == HostMode::Normal && !estop_active;
            self.skill_ids.clear();
            self.steps = vec![
                WorkflowStepKind::Check.default_step_json(0),
                WorkflowStepKind::AskOwner.default_step_json(1),
            ];
        }
        self.selected_step_idx = 0;
        self.sync_step_note_from_selected();
    }

    pub fn sync_step_note_from_selected(&mut self) {
        self.step_note_composer.clear();
        if let Some(step) = self.steps.get(self.selected_step_idx) {
            let text = step_primary_text(step);
            if !text.is_empty() {
                self.step_note_composer.replace_text_in_range(None, text);
            }
        }
    }

    pub fn apply_step_note_to_selected(&mut self) {
        let note = self.step_note_composer.text().trim().to_string();
        if note.is_empty() {
            return;
        }
        if let Some(step) = self.steps.get_mut(self.selected_step_idx)
            && !untouched(&self.step_note_composer, step_primary_text(step))
            && let Some(obj) = step.as_object_mut()
        {
            match obj.get("kind").and_then(Value::as_str) {
                Some("ai" | "review") => {
                    obj.insert("goalPrompt".to_string(), Value::String(note));
                }
                Some("ask_owner") => {
                    obj.insert("question".to_string(), Value::String(note));
                }
                Some("delegate_af") => {
                    obj.insert("taskSummary".to_string(), Value::String(note));
                }
                Some("file") => {
                    obj.insert("relPath".to_string(), Value::String(note));
                }
                _ => {
                    obj.insert("stepName".to_string(), Value::String(note));
                }
            }
        }
    }

    pub fn add_step(&mut self, kind: WorkflowStepKind) {
        if !self.can_add_step_kind(kind) {
            return;
        }
        let next = kind.default_step_json(self.steps.len());
        let before = self.steps.len();
        self.steps.push(next);
        let must_run = matches!(kind, WorkflowStepKind::Check | WorkflowStepKind::DelegateAf);
        let came_from: Vec<_> = (0..before)
            .map(Some)
            .chain([must_run.then_some(before)])
            .collect();
        keep_branch_goals(&mut self.steps, &came_from, before + usize::from(must_run));
        self.selected_step_idx = before;
        self.sync_step_note_from_selected();
    }

    pub fn move_step(&mut self, idx: usize, delta: isize) {
        let target = idx as isize + delta;
        if idx >= self.steps.len() || target < 0 || target as usize >= self.steps.len() {
            return;
        }
        let target_idx = target as usize;
        let before = self.steps.len();
        let mut came_from: Vec<_> = (0..before).map(Some).collect();
        self.steps.swap(idx, target_idx);
        came_from.swap(idx, target_idx);
        keep_branch_goals(&mut self.steps, &came_from, before);
        self.selected_step_idx = target_idx;
        self.sync_step_note_from_selected();
    }

    pub fn remove_step(&mut self, idx: usize) {
        if self.steps.len() <= 1 || idx >= self.steps.len() {
            return;
        }
        let before = self.steps.len();
        self.steps.remove(idx);
        let came_from: Vec<_> = (0..before).filter(|at| *at != idx).map(Some).collect();
        keep_branch_goals(&mut self.steps, &came_from, before);
        self.selected_step_idx = self.selected_step_idx.min(self.steps.len() - 1);
        self.sync_step_note_from_selected();
    }

    pub fn set_available_skills(&mut self, skills: Vec<BotSkillItem>) {
        self.available_skills = skills;
        self.skills_loaded = true;
        self.skills_load_failed = false;
    }

    pub fn set_available_skills_state(&mut self, skills: Option<Vec<BotSkillItem>>) {
        match skills {
            Some(list) => {
                self.available_skills = list;
                self.skills_loaded = true;
                self.skills_load_failed = false;
            }
            None => {
                self.available_skills.clear();
                self.skills_loaded = false;
                self.skills_load_failed = false;
            }
        }
    }

    pub fn set_available_skills_failed(&mut self) {
        self.available_skills.clear();
        self.skills_loaded = false;
        self.skills_load_failed = true;
    }

    pub fn is_skill_withdrawn(&self, skill_id: &str) -> Option<&BotSkillWithdrawn> {
        self.available_skills
            .iter()
            .find(|s| s.skill_id == skill_id)
            .and_then(|s| s.withdrawn.as_ref())
    }

    pub fn can_toggle_skill(&self, skill_id: &str) -> bool {
        if !self.triggers_skills_available() {
            return false;
        }
        if self.skill_ids.iter().any(|s| s == skill_id) {
            return true;
        }
        if !self.skills_loaded {
            return false;
        }
        self.is_skill_withdrawn(skill_id).is_none()
    }

    pub fn toggle_skill(&mut self, skill_id: &str) {
        if !self.can_toggle_skill(skill_id) {
            return;
        }
        if let Some(pos) = self.skill_ids.iter().position(|s| s == skill_id) {
            self.skill_ids.remove(pos);
        } else {
            self.skill_ids.push(skill_id.to_string());
        }
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            WorkflowField::Name => &self.name_composer,
            WorkflowField::Description => &self.desc_composer,
            WorkflowField::Cron => &self.cron_composer,
            WorkflowField::StepNote => &self.step_note_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            WorkflowField::Name => &mut self.name_composer,
            WorkflowField::Description => &mut self.desc_composer,
            WorkflowField::Cron => &mut self.cron_composer,
            WorkflowField::StepNote => &mut self.step_note_composer,
        }
    }

    pub fn build_payload(&mut self) -> Result<WorkflowSavePayload, String> {
        self.name_composer.unmark_text();
        self.desc_composer.unmark_text();
        self.cron_composer.unmark_text();
        self.step_note_composer.unmark_text();
        self.apply_step_note_to_selected();

        if self.bot_id.trim().is_empty() {
            return Err("선택된 봇이 없습니다.".to_string());
        }
        let name = self.name_composer.text().trim().to_string();
        if name.is_empty() {
            return Err("워크플로우 이름을 입력해 주세요.".to_string());
        }
        if self.steps.is_empty() {
            return Err("최소 1개 이상의 단계가 필요합니다.".to_string());
        }
        if self.triggers_skills_available() {
            let saved_skills: &[String] = self
                .saved
                .as_ref()
                .map(|s| s.skill_ids.as_slice())
                .unwrap_or(&[]);
            for skill_id in &self.skill_ids {
                if saved_skills.iter().any(|s| s == skill_id) {
                    continue;
                }
                if self.skills_load_failed {
                    return Err(
                        "봇 스킬 목록을 불러오지 못해 새 스킬을 연결할 수 없습니다.".to_string()
                    );
                }
                if !self.skills_loaded {
                    return Err(
                        "봇 스킬 상태를 확인하는 중이어서 새 스킬을 연결할 수 없습니다."
                            .to_string(),
                    );
                }
                if self.is_skill_withdrawn(skill_id).is_some() {
                    return Err("철회된 스킬은 워크플로우에 새로 연결할 수 없습니다.".to_string());
                }
            }
        }
        if let Some(saved) = &self.saved {
            return Ok(WorkflowSavePayload::Patch {
                bot_id: self.bot_id.clone(),
                patch: self.edits(saved)?,
                saved: Box::new(saved.clone()),
            });
        }
        check_branch_goals(&self.steps, NEW_BRANCH_GONE)?;
        let triggers_skills_enabled = self.triggers_skills_available();
        let trigger = if triggers_skills_enabled {
            self.picked_trigger()?
        } else {
            WorkflowTriggerSpec::Manual
        };
        let description = self.desc_composer.text().trim().to_string();
        let effective_enabled =
            self.enabled && self.host_mode == HostMode::Normal && !self.estop_active;

        Ok(WorkflowSavePayload::Create {
            bot_id: self.bot_id.clone(),
            request: CreateBotWorkflowRequest {
                workflow_id: None,
                name,
                description: (!description.is_empty()).then_some(description),
                enabled: Some(effective_enabled),
                trigger,
                skill_ids: if triggers_skills_enabled {
                    self.skill_ids.clone()
                } else {
                    Vec::new()
                },
                steps: self.steps.clone(),
            },
        })
    }

    pub(super) fn picked_trigger(&self) -> Result<WorkflowTriggerSpec, String> {
        Ok(match self.trigger_choice {
            WorkflowTriggerChoice::Manual => WorkflowTriggerSpec::Manual,
            WorkflowTriggerChoice::Schedule => {
                let cron = self.cron_composer.text().trim().to_string();
                if cron.split_whitespace().count() != 5 {
                    return Err("주기 Cron 식은 5개 필드로 입력해 주세요.".to_string());
                }
                WorkflowTriggerSpec::Schedule {
                    cron,
                    timezone: Some("Asia/Seoul".to_string()),
                }
            }
            WorkflowTriggerChoice::Watch => WorkflowTriggerSpec::Watch {
                watch_id: "watch_default".to_string(),
            },
            WorkflowTriggerChoice::Event => WorkflowTriggerSpec::Event {
                event: "manual.event".to_string(),
            },
        })
    }
}

fn step_primary_text(step: &Value) -> &str {
    step.get("goalPrompt")
        .or_else(|| step.get("question"))
        .or_else(|| step.get("taskSummary"))
        .or_else(|| step.get("relPath"))
        .or_else(|| step.get("stepName"))
        .and_then(Value::as_str)
        .unwrap_or("")
}

fn step_approval_badge(kind: &str) -> Option<&'static str> {
    match kind {
        "ask_owner" | "review" => Some("승인/거절"),
        "delegate_af" => Some("자동 완료 검증"),
        _ => None,
    }
}

pub type SubmitWorkflowHandler = Arc<dyn Fn(WorkflowSavePayload) + Send + Sync>;
pub type CloseWorkflowHandler = Arc<dyn Fn() + Send + Sync>;

pub struct WorkflowModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: WorkflowModalState,
    cursor_blink: CursorBlink,
    name_bounds: Option<Bounds<Pixels>>,
    desc_bounds: Option<Bounds<Pixels>>,
    cron_bounds: Option<Bounds<Pixels>>,
    note_bounds: Option<Bounds<Pixels>>,
    name_caret_x: Option<Pixels>,
    desc_caret_x: Option<Pixels>,
    cron_caret_x: Option<Pixels>,
    note_caret_x: Option<Pixels>,
    pub(crate) body_scroll: ScrollHandle,
    on_submit: SubmitWorkflowHandler,
    on_close: CloseWorkflowHandler,
}

impl WorkflowModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitWorkflowHandler,
        on_close: CloseWorkflowHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: WorkflowModalState::default(),
            cursor_blink: CursorBlink::default(),
            name_bounds: None,
            desc_bounds: None,
            cron_bounds: None,
            note_bounds: None,
            name_caret_x: None,
            desc_caret_x: None,
            cron_caret_x: None,
            note_caret_x: None,
            body_scroll: ScrollHandle::new(),
            on_submit,
            on_close,
        }
    }

    pub fn set_capabilities(&mut self, capabilities: Option<Capabilities>, cx: &mut Context<Self>) {
        if self.state.capabilities != capabilities {
            self.state.set_capabilities(capabilities);
            cx.notify();
        }
    }

    fn switch_field(&mut self, target: WorkflowField, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.active_field == WorkflowField::StepNote {
            self.state.apply_step_note_to_selected();
        }
        self.state.active_field = target;
        self.focus_handle.focus(window);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        cx.notify();
    }

    pub(crate) fn submit(&mut self, cx: &mut Context<Self>) {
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
                if self.state.active_field == WorkflowField::StepNote {
                    self.state.apply_step_note_to_selected();
                }
                let has_cron = self.state.triggers_skills_available()
                    && self.state.trigger_choice == WorkflowTriggerChoice::Schedule;
                self.state.active_field = if ks.modifiers.shift {
                    match self.state.active_field {
                        WorkflowField::Name => WorkflowField::StepNote,
                        WorkflowField::Description => WorkflowField::Name,
                        WorkflowField::Cron => WorkflowField::Description,
                        WorkflowField::StepNote => {
                            if has_cron {
                                WorkflowField::Cron
                            } else {
                                WorkflowField::Description
                            }
                        }
                    }
                } else {
                    match self.state.active_field {
                        WorkflowField::Name => WorkflowField::Description,
                        WorkflowField::Description => {
                            if has_cron {
                                WorkflowField::Cron
                            } else {
                                WorkflowField::StepNote
                            }
                        }
                        WorkflowField::Cron => WorkflowField::StepNote,
                        WorkflowField::StepNote => WorkflowField::Name,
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
                    if self.state.active_field == WorkflowField::StepNote {
                        self.state.apply_step_note_to_selected();
                    }
                    self.state.error_message = None;
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer_mut().delete() {
                    if self.state.active_field == WorkflowField::StepNote {
                        self.state.apply_step_note_to_selected();
                    }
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

    fn on_paste(&mut self, _: &WorkflowModalPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(item) = cx.read_from_clipboard()
            && let Some(text) = item.text()
        {
            let clean = text.replace(['\r', '\n'], " ");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &clean);
            if self.state.active_field == WorkflowField::StepNote {
                self.state.apply_step_note_to_selected();
            }
            self.state.error_message = None;
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }
}

impl Focusable for WorkflowModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for WorkflowModal {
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
        if self.state.active_field == WorkflowField::StepNote {
            self.state.apply_step_note_to_selected();
        }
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
        if self.state.active_field == WorkflowField::StepNote {
            self.state.apply_step_note_to_selected();
        }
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
            WorkflowField::Name => (self.name_bounds, self.name_caret_x),
            WorkflowField::Description => (self.desc_bounds, self.desc_caret_x),
            WorkflowField::Cron => (self.cron_bounds, self.cron_caret_x),
            WorkflowField::StepNote => (self.note_bounds, self.note_caret_x),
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

struct WorkflowFieldInputHook {
    modal: Entity<WorkflowModal>,
    field: WorkflowField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for WorkflowFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for WorkflowFieldInputHook {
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
                        thickness: px(border::THICK),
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
        let shaped =
            window
                .text_system()
                .shape_line(display, px(type_scale::legacy::T13), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S3U) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            WorkflowField::Name => {
                m.name_bounds = Some(bounds);
                m.name_caret_x = Some(caret_x);
            }
            WorkflowField::Description => {
                m.desc_bounds = Some(bounds);
                m.desc_caret_x = Some(caret_x);
            }
            WorkflowField::Cron => {
                m.cron_bounds = Some(bounds);
                m.cron_caret_x = Some(caret_x);
            }
            WorkflowField::StepNote => {
                m.note_bounds = Some(bounds);
                m.note_caret_x = Some(caret_x);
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
                let _ = line.paint(origin, px(type_scale::legacy::LH_20), window, cx);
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

impl Render for WorkflowModal {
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

        let is_editing = self.state.saved.is_some();
        let on_close_header = self.on_close.clone();
        let on_close_footer = self.on_close.clone();

        let triggers_skills_available = self.state.triggers_skills_available();
        let mut triggers_row = div()
            .id("wf-trigger-section")
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U));
        for (idx, choice) in WorkflowTriggerChoice::ALL.iter().copied().enumerate() {
            let active = self.state.trigger_choice == choice;
            triggers_row = triggers_row.child(
                div()
                    .id(("wf-trigger-choice", idx))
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
                    .text_color(if active {
                        rgb(palette.fg)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.trigger_choice = choice;
                        cx.notify();
                    }))
                    .child(choice.label_ko()),
            );
        }

        let mut skills_col = div()
            .id("wf-skills-section")
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .gap(px(space::S1U));
        let mut skills_row = div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1_5U));
        let mut candidate_ids: Vec<String> = if !self.state.skills_loaded {
            Vec::new()
        } else if self.state.available_skills.is_empty() {
            WORKFLOW_SKILL_CANDIDATES
                .iter()
                .map(|s| (*s).to_string())
                .collect()
        } else {
            self.state
                .available_skills
                .iter()
                .map(|s| s.skill_id.clone())
                .collect()
        };
        for existing_id in &self.state.skill_ids {
            if !candidate_ids.iter().any(|id| id == existing_id) {
                candidate_ids.push(existing_id.clone());
            }
        }
        let mut withdrawn_notices: Vec<String> = Vec::new();
        for (idx, skill_id) in candidate_ids.into_iter().enumerate() {
            let selected = self.state.skill_ids.iter().any(|s| s == &skill_id);
            let withdrawn = self.state.is_skill_withdrawn(&skill_id);
            let blocked_new = !selected && (!self.state.skills_loaded || withdrawn.is_some());
            if let Some(w) = withdrawn {
                withdrawn_notices.push(format!(
                    "{skill_id}: {}",
                    crate::bot_genui_skills_view::format_withdrawn_skill_notice(w)
                ));
            }
            let chip_label = if withdrawn.is_some() {
                format!("{skill_id} · 철회됨")
            } else {
                skill_id.clone()
            };
            let mut chip = div()
                .id(("wf-skill-chip", idx))
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::legacy::R6))
                .bg(if selected {
                    rgb(palette.s3)
                } else {
                    rgb(palette.sunk)
                })
                .border_1()
                .border_color(if withdrawn.is_some() {
                    danger_border
                } else if selected {
                    palette.active_border()
                } else {
                    rgba(palette.line)
                })
                .font_family(crate::theme::MONO_FONT_FAMILY)
                .text_size(px(type_scale::legacy::T12))
                .text_color(if withdrawn.is_some() {
                    danger_fg
                } else if selected {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg3)
                })
                .child(chip_label);
            if blocked_new {
                chip = chip.opacity(opacity::DISABLED);
            } else {
                let skill_for_click = skill_id.clone();
                chip = chip
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.toggle_skill(&skill_for_click);
                        cx.notify();
                    }));
            }
            skills_row = skills_row.child(chip);
        }
        skills_col = skills_col.child(skills_row);
        if !self.state.skills_loaded {
            skills_col = skills_col.child(
                div()
                    .id("wf-skills-loading-notice")
                    .text_size(px(type_scale::XS3))
                    .text_color(if self.state.skills_load_failed {
                        rgb(palette.failed)
                    } else {
                        rgb(palette.fg3)
                    })
                    .child(if self.state.skills_load_failed {
                        "봇 스킬 목록을 불러오지 못해 새 스킬을 연결할 수 없어요."
                    } else {
                        "봇 스킬 목록을 불러오는 중이에요. 확인 전에는 새 스킬을 연결할 수 없어요."
                    }),
            );
        }
        for (ix, notice) in withdrawn_notices.into_iter().enumerate() {
            skills_col = skills_col.child(
                div()
                    .id(("wf-skill-withdrawn-notice", ix))
                    .text_size(px(type_scale::XS3))
                    .text_color(rgb(palette.failed))
                    .child(notice),
            );
        }
        let skills_row = skills_col;

        let step_count = self.state.steps.len();
        let mut steps_list = div().flex().flex_col().gap(px(space::S1_5U));
        for (idx, step) in self.state.steps.iter().enumerate() {
            let kind = step
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("unknown")
                .to_string();
            let step_name = step
                .get("stepName")
                .and_then(Value::as_str)
                .unwrap_or("step")
                .to_string();
            let summary = step_primary_text(step).to_string();
            let selected = idx == self.state.selected_step_idx;
            let approval_badge = step_approval_badge(&kind);

            steps_list = steps_list.child(
                div()
                    .id(("wf-step-row", idx))
                    .p(px(space::S2U))
                    .rounded(px(radius::legacy::R8))
                    .bg(if selected {
                        rgb(palette.s2)
                    } else {
                        rgb(palette.sunk)
                    })
                    .border_1()
                    .border_color(if selected {
                        palette.active_border()
                    } else {
                        rgba(palette.line)
                    })
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.apply_step_note_to_selected();
                        this.state.selected_step_idx = idx;
                        this.state.sync_step_note_from_selected();
                        cx.notify();
                    }))
                    .child(
                        render_fill_column_compact()
                            .child(
                                render_wrap_row_tight_clamped()
                                    .child(
                                        div()
                                            .flex_shrink_0()
                                            .max_w_full()
                                            .truncate()
                                            .font_family(crate::theme::MONO_FONT_FAMILY)
                                            .text_size(px(type_scale::legacy::T12))
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(format!("{}. {step_name} [{kind}]", idx + 1)),
                                    )
                                    .when_some(approval_badge, |d, badge| {
                                        d.child(
                                            div()
                                                .flex_shrink_0()
                                                .px(px(space::S1_5U))
                                                .py(px(space::S0_5U))
                                                .rounded(px(radius::legacy::R6))
                                                .bg(palette.tint_bg(palette.needs))
                                                .border_1()
                                                .border_color(palette.tint_border(palette.needs))
                                                .text_size(px(type_scale::XS3))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(rgb(palette.needs))
                                                .whitespace_nowrap()
                                                .child(badge),
                                        )
                                    }),
                            )
                            .when(!summary.is_empty(), |d| {
                                d.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg3))
                                        .truncate()
                                        .child(summary),
                                )
                            }),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .gap(px(space::S1U))
                            .when(idx > 0, |d| {
                                d.child(
                                    div()
                                        .id(("wf-step-up", idx))
                                        .flex_shrink_0()
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::legacy::R6))
                                        .bg(rgb(palette.s3))
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg2))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.move_step(idx, -1);
                                            cx.notify();
                                        }))
                                        .child("↑"),
                                )
                            })
                            .when(idx + 1 < step_count, |d| {
                                d.child(
                                    div()
                                        .id(("wf-step-down", idx))
                                        .flex_shrink_0()
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::legacy::R6))
                                        .bg(rgb(palette.s3))
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(rgb(palette.fg2))
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.move_step(idx, 1);
                                            cx.notify();
                                        }))
                                        .child("↓"),
                                )
                            })
                            .when(step_count > 1, |d| {
                                d.child(
                                    div()
                                        .id(("wf-step-del", idx))
                                        .flex_shrink_0()
                                        .px(px(space::S1_5U))
                                        .py(px(space::S0_5U))
                                        .rounded(px(radius::legacy::R6))
                                        .bg(danger_bg)
                                        .text_size(px(type_scale::legacy::T12))
                                        .text_color(danger_fg)
                                        .whitespace_nowrap()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.state.remove_step(idx);
                                            cx.notify();
                                        }))
                                        .child("삭제"),
                                )
                            }),
                    ),
            );
        }

        let mut add_step_palette = div()
            .id("wf-add-step-palette")
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_wrap()
            .gap(px(space::S1U));
        for (idx, kind) in self.state.visible_add_step_kinds().into_iter().enumerate() {
            add_step_palette = add_step_palette.child(
                div()
                    .id(("wf-add-kind", idx))
                    .px(px(space::S2U))
                    .py(px(space::S1U))
                    .rounded(px(radius::legacy::R6))
                    .bg(rgb(palette.s2))
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(if kind.requires_approval() {
                        rgb(palette.needs)
                    } else {
                        rgb(palette.fg2)
                    })
                    .cursor_pointer()
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.state.add_step(kind);
                        cx.notify();
                    }))
                    .child(format!("+ {}", kind.label_ko())),
            );
        }

        let name_active = self.state.active_field == WorkflowField::Name;
        let desc_active = self.state.active_field == WorkflowField::Description;
        let cron_active = self.state.active_field == WorkflowField::Cron;
        let note_active = self.state.active_field == WorkflowField::StepNote;

        let card = div()
            .id("workflow-modal")
            .relative()
            .key_context("WorkflowModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D720))
            .max_h_full()
            .overflow_hidden()
            .rounded(px(radius::XXL))
            .bg(rgb(palette.s1))
            .shadow(palette.lift_3())
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(
                render_fixed_row_between()
                    .child(render_truncated_body_title(palette).child(if is_editing {
                        "다단계 워크플로우 편집"
                    } else {
                        "새 다단계 워크플로우 만들기"
                    }))
                    .child(
                        crate::ui_components::render_modal_close_button(
                            "workflow-modal-close",
                            "닫기",
                            palette,
                        )
                        .on_click(move |_, _, _| on_close_header()),
                    ),
            );

        let mut form_scroll = render_padded_section_column();

        if self.state.host_mode != HostMode::Normal || self.state.estop_active {
            let reason = if self.state.estop_active {
                "전체 봇 멈춤이 켜져 있어 정의만 저장되며 자동/즉시 실행은 차단됩니다."
            } else {
                "재개 대기 상태입니다. 정의 저장 후 재개 뒤 실행할 수 있습니다."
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
                    .w_full()
                    .min_w_0()
                    .flex()
                    .flex_wrap()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .id("wf-name-field")
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if name_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(WorkflowField::Name, window, cx);
                                }),
                            )
                            .child(WorkflowFieldInputHook {
                                modal: cx.entity().clone(),
                                field: WorkflowField::Name,
                                palette,
                                placeholder: "워크플로우 이름 (예: PR 점검 및 승인 흐름)",
                                text: self.state.name_composer.text().to_string(),
                                selected: self.state.name_composer.selected_range(),
                                marked: self.state.name_composer.marked_range(),
                                is_active: name_active,
                                modal_focused: caret_visible,
                            }),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .id("wf-desc-field")
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if desc_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(WorkflowField::Description, window, cx);
                                }),
                            )
                            .child(WorkflowFieldInputHook {
                                modal: cx.entity().clone(),
                                field: WorkflowField::Description,
                                palette,
                                placeholder: "설명 (선택)",
                                text: self.state.desc_composer.text().to_string(),
                                selected: self.state.desc_composer.selected_range(),
                                marked: self.state.desc_composer.marked_range(),
                                is_active: desc_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            )
            .when(triggers_skills_available, |d| {
                d.child(triggers_row)
                    .when(
                        self.state.trigger_choice == WorkflowTriggerChoice::Schedule,
                        |d| {
                            d.child(
                                div()
                                    .id("wf-cron-field")
                                    .w_full()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .rounded(px(radius::LG))
                                    .bg(rgb(palette.sunk))
                                    .border_1()
                                    .border_color(if cron_active && is_focused {
                                        palette.active_border()
                                    } else {
                                        rgba(palette.line2)
                                    })
                                    .cursor_text()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(|this, _, window, cx| {
                                            this.switch_field(WorkflowField::Cron, window, cx);
                                        }),
                                    )
                                    .child(WorkflowFieldInputHook {
                                        modal: cx.entity().clone(),
                                        field: WorkflowField::Cron,
                                        palette,
                                        placeholder: "Cron 식 (예: 0 9 * * 1-5)",
                                        text: self.state.cron_composer.text().to_string(),
                                        selected: self.state.cron_composer.selected_range(),
                                        marked: self.state.cron_composer.marked_range(),
                                        is_active: cron_active,
                                        modal_focused: caret_visible,
                                    }),
                            )
                        },
                    )
                    .child(skills_row)
            })
            .child(steps_list)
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
                            .child(format!(
                                "선택된 단계 #{} 지시/질문 편집",
                                self.state.selected_step_idx + 1
                            )),
                    )
                    .child(
                        div()
                            .id("wf-step-note-field")
                            .w_full()
                            .min_w_0()
                            .overflow_hidden()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if note_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.switch_field(WorkflowField::StepNote, window, cx);
                                }),
                            )
                            .child(WorkflowFieldInputHook {
                                modal: cx.entity().clone(),
                                field: WorkflowField::StepNote,
                                palette,
                                placeholder: "선택된 단계의 지시문, 질문 또는 경로",
                                text: self.state.step_note_composer.text().to_string(),
                                selected: self.state.step_note_composer.selected_range(),
                                marked: self.state.step_note_composer.marked_range(),
                                is_active: note_active,
                                modal_focused: caret_visible,
                            }),
                    ),
            )
            .child(add_step_palette);

        if let Some(err) = &self.state.error_message {
            form_scroll = form_scroll.child(
                render_danger_notice(danger_bg, danger_border, danger_fg).child(err.clone()),
            );
        }

        let scroll_view = crate::ui_components::render_block_scroll_viewport(
            "workflow-modal-scroll",
            &self.body_scroll,
            form_scroll,
        );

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
                        .min_w(px(dim::legacy::D140))
                        .max_w_full()
                        .flex_1()
                        .text_size(px(type_scale::legacy::T12))
                        .text_color(rgb(palette.fg4))
                        .child("Tab 칸 이동 · Enter 저장 · Esc 닫기"),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .id("workflow-modal-cancel")
                                .flex_shrink_0()
                                .px(px(space::S3U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R8))
                                .bg(rgb(palette.s2))
                                .hover(|s| s.bg(rgb(palette.s3)))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_size(px(type_scale::legacy::T12))
                                .text_color(rgb(palette.fg2))
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(move |_, _, _| on_close_footer())
                                .child("취소"),
                        )
                        .child(
                            div()
                                .id("workflow-modal-submit")
                                .flex_shrink_0()
                                .px(px(space::S3_5U))
                                .py(px(space::S1_5U))
                                .rounded(px(radius::legacy::R8))
                                .bg(action_bg)
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(action_fg)
                                .whitespace_nowrap()
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.submit(cx);
                                }))
                                .child(if self.state.submitting {
                                    "저장 중…"
                                } else if is_editing {
                                    "워크플로우 수정"
                                } else {
                                    "워크플로우 저장"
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
    fn workflow_modal_adds_reorders_removes_steps_and_preserves_approval_boundaries() {
        use desk_protocol::{CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState};
        use std::collections::BTreeMap;

        let mut state = WorkflowModalState::default();
        state.set_capabilities(Some(Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([(
                CapabilityId::BotsWorkflowHandoffSteps.id().to_string(),
                CapabilityState::Available,
            )]),
            ..Default::default()
        }));
        state.reset_for_bot("bot-1".to_string(), None, HostMode::Normal, false);
        state
            .name_composer
            .replace_text_in_range(None, "출시 검증 흐름");
        assert_eq!(state.steps.len(), 2);

        state.add_step(WorkflowStepKind::DelegateAf);
        assert_eq!(state.steps.len(), 3);
        assert_eq!(state.steps[2]["kind"], "delegate_af");
        assert_eq!(step_approval_badge("delegate_af"), Some("자동 완료 검증"));

        state.move_step(2, -1);
        assert_eq!(state.steps[1]["kind"], "delegate_af");

        state.remove_step(0);
        assert_eq!(state.steps.len(), 2);
        let payload = state.build_payload().expect("valid workflow payload");
        match payload {
            WorkflowSavePayload::Create { request, .. } => {
                assert_eq!(request.name, "출시 검증 흐름");
                assert_eq!(request.steps.len(), 2);
                assert_eq!(request.enabled, Some(true));
            }
            WorkflowSavePayload::Patch { .. } => panic!("expected create"),
        }
    }

    #[test]
    fn boot_hold_disables_workflow_enabled_flag_on_save() {
        let mut state = WorkflowModalState::default();
        state.reset_for_bot("bot-1".to_string(), None, HostMode::BootHold, false);
        state.name_composer.replace_text_in_range(None, "보류 흐름");
        state.enabled = true;
        let payload = state.build_payload().expect("valid workflow payload");
        match payload {
            WorkflowSavePayload::Create { request, .. } => {
                assert_eq!(request.enabled, Some(false));
            }
            WorkflowSavePayload::Patch { .. } => panic!("expected create"),
        }
    }

    #[test]
    fn adr35_pr10_workflow_modal_gates_handoff_steps_and_triggers_skills() {
        use desk_protocol::{
            CAPABILITIES_SCHEMA, CapabilityState, CapabilityUnavailableReason,
            WorkflowDefinitionBody,
        };
        use std::collections::BTreeMap;

        let mut state = WorkflowModalState::default();
        assert!(!state.handoff_steps_available());
        assert!(!state.triggers_skills_available());
        let hidden_kinds = state.visible_add_step_kinds();
        assert!(!hidden_kinds.contains(&WorkflowStepKind::Ai));
        assert!(!hidden_kinds.contains(&WorkflowStepKind::Review));
        assert!(!hidden_kinds.contains(&WorkflowStepKind::DelegateAf));
        assert!(hidden_kinds.contains(&WorkflowStepKind::Check));
        assert!(hidden_kinds.contains(&WorkflowStepKind::AskOwner));
        let missing_len = state.steps.len();
        state.add_step(WorkflowStepKind::Ai);
        state.add_step(WorkflowStepKind::Review);
        state.add_step(WorkflowStepKind::DelegateAf);
        assert_eq!(state.steps.len(), missing_len);

        let disabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::BotsWorkflowHandoffSteps.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
                (
                    CapabilityId::BotsWorkflowTriggersSkills.id().to_string(),
                    CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled,
                    },
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(disabled_caps));
        assert!(!state.handoff_steps_available());
        assert!(!state.triggers_skills_available());
        let disabled_kinds = state.visible_add_step_kinds();
        assert!(!disabled_kinds.contains(&WorkflowStepKind::Ai));
        assert!(!disabled_kinds.contains(&WorkflowStepKind::Review));
        assert!(!disabled_kinds.contains(&WorkflowStepKind::DelegateAf));
        assert!(disabled_kinds.contains(&WorkflowStepKind::Check));
        assert!(disabled_kinds.contains(&WorkflowStepKind::AskOwner));

        let original_steps = vec![
            WorkflowStepKind::Check.default_step_json(0),
            WorkflowStepKind::Ai.default_step_json(1),
            WorkflowStepKind::Review.default_step_json(2),
            WorkflowStepKind::DelegateAf.default_step_json(3),
        ];
        let existing = WorkflowDefinitionRecord {
            workflow_id: "wf-saved".into(),
            bot_id: "bot-1".into(),
            version: 1,
            name: "저장된 흐름".into(),
            description: "보존 확인".into(),
            enabled: true,
            trigger: WorkflowTriggerSpec::Watch {
                watch_id: "watch_custom_42".into(),
            },
            skill_ids: vec!["skill-audit".into()],
            definition: WorkflowDefinitionBody {
                workflow_id: "wf-saved".into(),
                version: 1,
                bot_id: "bot-1".into(),
                name: Some("저장된 흐름".into()),
                steps: original_steps.clone(),
                ..Default::default()
            },
            ..Default::default()
        };
        state.reset_for_bot("bot-1".into(), Some(&existing), HostMode::Normal, false);
        state.add_step(WorkflowStepKind::Ai);
        state.add_step(WorkflowStepKind::Review);
        state.add_step(WorkflowStepKind::DelegateAf);
        assert_eq!(state.steps.len(), original_steps.len());
        state.toggle_skill("skill-audit");
        state.toggle_skill("skill-new");
        assert_eq!(state.skill_ids, vec!["skill-audit".to_string()]);
        state
            .name_composer
            .replace_text_in_range(None, "저장된 흐름 수정");
        let patch_payload = state.build_payload().expect("edit preserves stored values");
        match patch_payload {
            WorkflowSavePayload::Patch { patch, .. } => {
                assert_eq!(patch.trigger, None);
                assert_eq!(patch.skill_ids, None);
                assert_eq!(patch.steps, None);
            }
            WorkflowSavePayload::Create { .. } => panic!("expected patch"),
        }

        let existing_bad_cron = WorkflowDefinitionRecord {
            trigger: WorkflowTriggerSpec::Schedule {
                cron: "invalid-cron".into(),
                timezone: Some("UTC".into()),
            },
            ..existing
        };
        state.reset_for_bot(
            "bot-1".into(),
            Some(&existing_bad_cron),
            HostMode::Normal,
            false,
        );
        let patch_bad_cron = state
            .build_payload()
            .expect("hidden cron does not block edit save");
        match patch_bad_cron {
            WorkflowSavePayload::Patch { patch, .. } => {
                assert_eq!(patch.trigger, None);
                assert_eq!(patch.skill_ids, None);
                assert_eq!(patch.steps, None);
            }
            WorkflowSavePayload::Create { .. } => panic!("expected patch"),
        }

        let enabled_caps = Capabilities {
            schema: CAPABILITIES_SCHEMA,
            items: BTreeMap::from([
                (
                    CapabilityId::BotsWorkflowHandoffSteps.id().to_string(),
                    CapabilityState::Available,
                ),
                (
                    CapabilityId::BotsWorkflowTriggersSkills.id().to_string(),
                    CapabilityState::Available,
                ),
            ]),
            ..Default::default()
        };
        state.set_capabilities(Some(enabled_caps));
        assert!(state.handoff_steps_available());
        assert!(state.triggers_skills_available());
        let visible_kinds = state.visible_add_step_kinds();
        assert!(!visible_kinds.contains(&WorkflowStepKind::Ai));
        assert!(!visible_kinds.contains(&WorkflowStepKind::Review));
        assert!(visible_kinds.contains(&WorkflowStepKind::DelegateAf));
        assert!(visible_kinds.contains(&WorkflowStepKind::Check));
        assert!(visible_kinds.contains(&WorkflowStepKind::AskOwner));
        let before_add = state.steps.len();
        state.add_step(WorkflowStepKind::Ai);
        state.add_step(WorkflowStepKind::Review);
        assert_eq!(state.steps.len(), before_add);
        state.trigger_choice = WorkflowTriggerChoice::Manual;
        let patch_legacy = state
            .build_payload()
            .expect("enabled caps preserve legacy ai and review steps");
        match patch_legacy {
            WorkflowSavePayload::Patch { patch, .. } => {
                assert_eq!(patch.steps, None);
            }
            WorkflowSavePayload::Create { .. } => panic!("expected patch"),
        }
        state.add_step(WorkflowStepKind::DelegateAf);
        assert_eq!(state.steps.len(), before_add + 1);
        assert_eq!(state.steps[before_add]["kind"], "delegate_af");
        let patch_with_delegate = state
            .build_payload()
            .expect("enabled caps allow delegate_af alongside legacy steps");
        match patch_with_delegate {
            WorkflowSavePayload::Patch { patch, .. } => {
                let saved_steps = patch.steps.expect("saved steps");
                assert_eq!(saved_steps.len(), before_add + 1);
                assert_eq!(&saved_steps[..before_add], original_steps.as_slice());
                assert_eq!(saved_steps[before_add]["kind"], "delegate_af");
            }
            WorkflowSavePayload::Create { .. } => panic!("expected patch"),
        }
        assert!(!state.can_toggle_skill("skill-new"));
        state.toggle_skill("skill-new");
        assert!(!state.skill_ids.contains(&"skill-new".to_string()));
        state.set_available_skills_failed();
        assert!(state.skills_load_failed);
        assert!(!state.skills_loaded);
        assert!(!state.can_toggle_skill("skill-new"));
        state.skill_ids.push("skill-unverified".to_string());
        assert!(state.build_payload().is_err());
        state.skill_ids.retain(|s| s != "skill-unverified");

        state.set_available_skills(vec![
            BotSkillItem {
                bot_id: "bot-1".to_string(),
                skill_id: "skill-new".to_string(),
                name: "New".to_string(),
                description: String::new(),
                version: Some("1.0.0".to_string()),
                origin: "reviewed".to_string(),
                tree_sha256: String::new(),
                instructions_bytes: 0,
                pinned_at: 0,
                triggers: Vec::new(),
                allowed_tools: Vec::new(),
                withdrawn: None,
            },
            BotSkillItem {
                bot_id: "bot-1".to_string(),
                skill_id: "skill-audit".to_string(),
                name: "Audit".to_string(),
                description: String::new(),
                version: Some("1.0.0".to_string()),
                origin: "reviewed".to_string(),
                tree_sha256: String::new(),
                instructions_bytes: 0,
                pinned_at: 0,
                triggers: Vec::new(),
                allowed_tools: Vec::new(),
                withdrawn: Some(BotSkillWithdrawn {
                    reason: "deprecated".to_string(),
                    replacement: Some("skill-audit-v2".to_string()),
                }),
            },
            BotSkillItem {
                bot_id: "bot-1".to_string(),
                skill_id: "skill-revoked-unlinked".to_string(),
                name: "Revoked".to_string(),
                description: String::new(),
                version: Some("1.0.0".to_string()),
                origin: "reviewed".to_string(),
                tree_sha256: String::new(),
                instructions_bytes: 0,
                pinned_at: 0,
                triggers: Vec::new(),
                allowed_tools: Vec::new(),
                withdrawn: Some(BotSkillWithdrawn {
                    reason: "security".to_string(),
                    replacement: None,
                }),
            },
        ]);
        assert!(state.can_toggle_skill("skill-new"));
        state.toggle_skill("skill-new");
        assert!(state.skill_ids.contains(&"skill-new".to_string()));
        assert!(!state.can_toggle_skill("skill-revoked-unlinked"));
        state.toggle_skill("skill-revoked-unlinked");
        assert!(
            !state
                .skill_ids
                .contains(&"skill-revoked-unlinked".to_string())
        );
        assert!(state.can_toggle_skill("skill-audit"));
        state.toggle_skill("skill-audit");
        assert!(!state.skill_ids.contains(&"skill-audit".to_string()));
        assert!(!state.can_toggle_skill("skill-audit"));
        state.toggle_skill("skill-audit");
        assert!(!state.skill_ids.contains(&"skill-audit".to_string()));
    }
}
