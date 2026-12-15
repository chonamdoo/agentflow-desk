use crate::theme::dim;
use std::collections::HashSet;
use std::ops::Range;
use std::sync::{Arc, Mutex};

use desk_protocol::{ProviderAccountWithStatus, ProviderRegistry};

use gpui::{
    AnyElement, App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::composer::{ComposerBuffer, CursorBlink};
use crate::model_picker::{
    ModelPickerHandlers, ModelPickerPopover, ModelSelection, PickerProvider,
    READ_ONLY_UNSUPPORTED_BADGE_KO, READ_ONLY_UNSUPPORTED_INFO_KO, format_picker_trigger_label,
    normalize_selection, render_model_picker_anchored_overlay,
    render_model_picker_fallback_overlay, render_model_picker_popover, render_model_picker_trigger,
};
use crate::provider_accounts_view::is_provider_in_disabled_list;
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, danger_pill_colors, primary_action_style,
    radius, space, status_badge, type_scale,
};

actions!(desk_new_session, [NewSessionPaste]);

pub const NEW_SESSION_SUBTITLE_KO: &str = "선택한 프로젝트 작업 폴더에서 새 대화를 시작합니다.";
pub const AGY_READ_ONLY_GUARD_KO: &str = "Antigravity(agy)는 읽기 전용(read_only) 및 프로젝트 PM·무인 잠금 모드를 지원하지 않습니다. Claude 또는 Codex를 선택해 주세요.";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSessionSubmit {
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account_id: Option<String>,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct NewSessionState {
    pub registry: ProviderRegistry,
    pub projects: Vec<ProjectOption>,
    pub selected_project_id: Option<String>,
    pub providers: Vec<String>,
    pub available_providers: Vec<String>,
    pub disabled_providers: Vec<String>,
    pub available_picker_providers: Vec<PickerProvider>,
    pub picker_loaded: bool,
    pub picker_providers: Vec<PickerProvider>,
    pub selected_provider_id: Option<String>,
    pub selected_model_id: Option<String>,
    pub needs_reselection: bool,
    pub selected_effort: Option<String>,
    pub accounts: Vec<ProviderAccountWithStatus>,
    pub selected_account_id: Option<String>,
    pub composer: ComposerBuffer,
    pub submitting: bool,
    pub error_message: Option<String>,
    pub global_autonomy_read_only: bool,
    pub read_only_project_ids: HashSet<String>,
}

impl NewSessionState {
    pub fn set_registry(&mut self, registry: ProviderRegistry) {
        self.registry = registry;
        self.rebuild_providers();
        self.rebuild_picker_providers();
        self.clear_stale_read_only_guard_error();
    }

    pub fn sync_read_only_context(
        &mut self,
        global_autonomy_read_only: bool,
        read_only_project_ids: HashSet<String>,
    ) {
        self.global_autonomy_read_only = global_autonomy_read_only;
        self.read_only_project_ids = read_only_project_ids;
        self.clear_stale_read_only_guard_error();
    }

    pub fn selected_provider_supports_read_only(&self) -> bool {
        self.selected_provider_id
            .as_deref()
            .is_none_or(|pid| self.registry.supports_read_only(pid))
    }

    pub fn selected_context_requires_read_only(&self) -> bool {
        if let Some(pid) = self.selected_project_id.as_deref() {
            let _ = self.read_only_project_ids.contains(pid);
            return true;
        }
        self.global_autonomy_read_only
    }

    pub fn read_only_guard_reason(&self) -> Option<&'static str> {
        if !self.selected_provider_supports_read_only()
            && self.selected_context_requires_read_only()
        {
            return Some(AGY_READ_ONLY_GUARD_KO);
        }
        None
    }

    fn clear_stale_read_only_guard_error(&mut self) {
        if self.error_message.as_deref() == Some(AGY_READ_ONLY_GUARD_KO)
            && self.read_only_guard_reason().is_none()
        {
            self.error_message = None;
        }
    }

    fn rebuild_providers(&mut self) {
        let mut all_providers = vec!["auto".to_string()];
        for p in &self.available_providers {
            if !is_provider_in_disabled_list(&self.registry, p, &self.disabled_providers)
                && !all_providers.contains(p)
            {
                all_providers.push(p.clone());
            }
        }
        self.providers = all_providers;
        if let Some(pid) = &self.selected_provider_id
            && !self.providers.iter().any(|p| p == pid)
        {
            self.needs_reselection = true;
            self.selected_provider_id = None;
            self.selected_account_id = None;
            self.selected_model_id = None;
            self.selected_effort = None;
        }
        if let Some(aid) = &self.selected_account_id
            && !self
                .accounts_for_selected_provider()
                .iter()
                .any(|a| &a.account.id == aid)
        {
            self.selected_account_id = None;
        }
    }

    fn rebuild_picker_providers(&mut self) {
        self.picker_providers = self
            .available_picker_providers
            .iter()
            .filter(|p| {
                !is_provider_in_disabled_list(&self.registry, &p.id, &self.disabled_providers)
            })
            .cloned()
            .collect();
        if let Some(pid) = self.selected_provider_id.clone() {
            if is_provider_in_disabled_list(&self.registry, &pid, &self.disabled_providers) {
                self.needs_reselection = true;
                self.selected_provider_id = None;
                self.selected_model_id = None;
                self.selected_effort = None;
                self.selected_account_id = None;
            } else if let Some(norm) = normalize_selection(
                &self.picker_providers,
                &ModelSelection {
                    provider: pid,
                    model: self.selected_model_id.clone(),
                    effort: self.selected_effort.clone(),
                },
                true,
            ) {
                self.selected_model_id = norm.model;
                self.selected_effort = norm.effort;
            } else if self.picker_loaded || self.selected_model_id.is_some() {
                self.needs_reselection = true;
            }
        } else {
            self.selected_model_id = None;
            self.selected_effort = None;
        }
    }

    pub fn sync_options(&mut self, projects: Vec<ProjectOption>, providers: Vec<String>) {
        self.projects = projects;
        let project_still_valid = self
            .selected_project_id
            .as_ref()
            .is_some_and(|id| self.projects.iter().any(|p| &p.id == id));
        if !project_still_valid {
            self.selected_project_id = self.projects.first().map(|p| p.id.clone());
        }
        self.available_providers = providers;
        self.rebuild_providers();
        self.clear_stale_read_only_guard_error();
    }

    pub fn sync_disabled_providers(&mut self, disabled: Vec<String>) {
        self.disabled_providers = disabled;
        self.rebuild_providers();
        self.rebuild_picker_providers();
        self.clear_stale_read_only_guard_error();
    }

    pub fn sync_picker_providers(&mut self, providers: Vec<PickerProvider>) {
        self.picker_loaded = true;
        self.available_picker_providers = providers;
        self.rebuild_picker_providers();
    }

    fn confirm_selection(&mut self) {
        self.needs_reselection = false;
        if self.error_message.as_deref() == Some(crate::model_picker::RESELECT_MODEL_KO) {
            self.error_message = None;
        }
    }

    pub fn select_model(&mut self, selection: ModelSelection) {
        let trimmed = selection.provider.trim();
        if trimmed.is_empty() || trimmed.eq_ignore_ascii_case("auto") {
            self.confirm_selection();
            self.selected_provider_id = None;
            self.selected_model_id = None;
            self.selected_effort = None;
            self.selected_account_id = None;
            self.clear_stale_read_only_guard_error();
            return;
        }
        if is_provider_in_disabled_list(&self.registry, trimmed, &self.disabled_providers) {
            return;
        }
        let normalized = if !self.picker_loaded
            && selection.model.is_none()
            && self.providers.iter().any(|pid| pid == trimmed)
        {
            selection
        } else if let Some(normalized) =
            normalize_selection(&self.picker_providers, &selection, true)
        {
            normalized
        } else {
            return;
        };
        self.confirm_selection();
        let provider_changed =
            self.selected_provider_id.as_deref() != Some(normalized.provider.as_str());
        self.selected_provider_id = Some(normalized.provider);
        self.selected_model_id = normalized.model;
        self.selected_effort = normalized.effort;
        if provider_changed {
            self.selected_account_id = None;
        }
        self.clear_stale_read_only_guard_error();
    }

    pub fn current_model_selection(&self) -> Option<ModelSelection> {
        let provider = self.selected_provider_id.as_ref()?.clone();
        Some(ModelSelection {
            provider,
            model: self.selected_model_id.clone(),
            effort: self.selected_effort.clone(),
        })
    }

    pub fn cycle_project(&mut self) {
        if self.projects.is_empty() {
            return;
        }
        let cur = self
            .selected_project_id
            .as_ref()
            .and_then(|id| self.projects.iter().position(|p| &p.id == id))
            .unwrap_or(0);
        let next = (cur + 1) % self.projects.len();
        self.selected_project_id = Some(self.projects[next].id.clone());
        self.clear_stale_read_only_guard_error();
    }

    pub fn cycle_provider(&mut self) {
        if self.providers.is_empty() {
            return;
        }
        self.confirm_selection();
        let cur = self
            .selected_provider_id
            .as_ref()
            .and_then(|id| self.providers.iter().position(|p| p == id))
            .unwrap_or(0);
        let next = (cur + 1) % self.providers.len();
        if self.providers[next] == "auto" {
            self.selected_provider_id = None;
            self.selected_model_id = None;
            self.selected_effort = None;
        } else {
            let pid = self.providers[next].clone();
            self.selected_provider_id = Some(pid.clone());
            if let Some(norm) = normalize_selection(
                &self.picker_providers,
                &ModelSelection {
                    provider: pid,
                    model: None,
                    effort: None,
                },
                true,
            ) {
                self.selected_model_id = norm.model;
                self.selected_effort = norm.effort;
            } else {
                self.needs_reselection = self.picker_loaded;
                self.selected_model_id = None;
                self.selected_effort = None;
            }
        }
        self.selected_account_id = None;
        self.clear_stale_read_only_guard_error();
    }

    pub fn sync_accounts(&mut self, accounts: Vec<ProviderAccountWithStatus>) {
        self.accounts = accounts;
        if let Some(aid) = &self.selected_account_id
            && !self
                .accounts_for_selected_provider()
                .iter()
                .any(|a| &a.account.id == aid)
        {
            self.selected_account_id = None;
        }
    }

    pub fn accounts_for_selected_provider(&self) -> Vec<&ProviderAccountWithStatus> {
        self.accounts
            .iter()
            .filter(|item| {
                item.account.enabled
                    && item.account.archived_at.is_none()
                    && !is_provider_in_disabled_list(
                        &self.registry,
                        &item.account.provider_kind,
                        &self.disabled_providers,
                    )
                    && self
                        .selected_provider_id
                        .as_deref()
                        .is_none_or(|p| item.account.provider_kind == p)
            })
            .collect()
    }

    pub fn cycle_account(&mut self) {
        let matching = self.accounts_for_selected_provider();
        if matching.is_empty() {
            self.selected_account_id = None;
            return;
        }
        let ids: Vec<String> = matching.iter().map(|a| a.account.id.clone()).collect();
        match &self.selected_account_id {
            None => {
                self.selected_account_id = Some(ids[0].clone());
            }
            Some(cur) => {
                let pos = ids.iter().position(|id| id == cur);
                self.selected_account_id = pos.and_then(|i| ids.get(i + 1).cloned());
            }
        }
    }

    pub fn selected_account_label(&self) -> String {
        self.selected_account_id
            .as_deref()
            .and_then(|aid| {
                self.accounts
                    .iter()
                    .find(|a| a.account.id == aid)
                    .map(|a| a.account.label.clone())
            })
            .unwrap_or_else(|| "자동(우선순위)".to_string())
    }

    pub fn selected_project(&self) -> Option<&ProjectOption> {
        let id = self.selected_project_id.as_deref()?;
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn selected_provider_label(&self) -> &str {
        self.selected_provider_id.as_deref().unwrap_or("auto")
    }

    pub fn build_submit(&mut self) -> Option<NewSessionSubmit> {
        if self.needs_reselection {
            self.error_message = Some(crate::model_picker::RESELECT_MODEL_KO.to_string());
            return None;
        }
        if self.read_only_guard_reason().is_some() {
            return None;
        }
        let text = self.composer.clone_for_send()?;
        Some(NewSessionSubmit {
            project_id: self.selected_project().map(|p| p.id.clone()),
            provider: self.selected_provider_id.clone(),
            model: self.selected_model_id.clone(),
            effort: self.selected_effort.clone(),
            account_id: self.selected_account_id.clone(),
            text,
        })
    }

    pub fn clear_after_submit(&mut self) {
        self.composer.clear();
        self.submitting = false;
        self.error_message = None;
    }
}

pub fn format_conflict_feedback(
    message: &str,
    existing_session_id: Option<&str>,
    conflict_kind: Option<&str>,
) -> String {
    let mut parts = vec![format!("Session conflict: {message}")];
    if let Some(kind) = conflict_kind {
        parts.push(format!("kind={kind}"));
    }
    if let Some(sid) = existing_session_id {
        parts.push(format!("existingSession={sid}"));
    }
    parts.join(" | ")
}

pub type SubmitSessionHandler = Arc<dyn Fn(NewSessionSubmit) + Send + Sync>;
pub type CloseModalHandler = Arc<dyn Fn() + Send + Sync>;

pub struct NewSessionModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: NewSessionState,
    cursor_blink: CursorBlink,
    input_bounds: Option<Bounds<Pixels>>,
    input_caret_x: Option<Pixels>,
    model_picker_open: bool,
    model_picker_tab_provider: Option<String>,
    model_picker_trigger_bounds: Arc<Mutex<Option<Bounds<Pixels>>>>,
    auth_needed_providers: std::collections::HashSet<String>,
    on_submit: SubmitSessionHandler,
    on_close: CloseModalHandler,
    pub on_refresh_models: Option<Arc<dyn Fn(String) + Send + Sync>>,
    pub on_connect_provider: Option<Arc<dyn Fn(String) + Send + Sync>>,
}

impl NewSessionModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitSessionHandler,
        on_close: CloseModalHandler,
    ) -> Self {
        let mut state = NewSessionState::default();
        state.sync_options(Vec::new(), Vec::new());
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state,
            cursor_blink: CursorBlink::default(),
            input_bounds: None,
            input_caret_x: None,
            model_picker_open: false,
            model_picker_tab_provider: None,
            model_picker_trigger_bounds: Arc::new(Mutex::new(None)),
            auth_needed_providers: std::collections::HashSet::new(),
            on_submit,
            on_close,
            on_refresh_models: None,
            on_connect_provider: None,
        }
    }

    pub fn set_auth_needed_providers(
        &mut self,
        providers: std::collections::HashSet<String>,
        cx: &mut Context<Self>,
    ) {
        if self.auth_needed_providers != providers {
            self.auth_needed_providers = providers;
            cx.notify();
        }
    }

    fn toggle_model_picker(&mut self, cx: &mut Context<Self>) {
        if self.model_picker_open {
            self.model_picker_open = false;
        } else {
            self.model_picker_open = true;
            if let Some(pid) = self.state.selected_provider_id.as_deref()
                && self.state.picker_providers.iter().any(|p| p.id == pid)
            {
                self.model_picker_tab_provider = Some(pid.to_string());
            } else if let Some(first) = self.state.picker_providers.first() {
                self.model_picker_tab_provider = Some(first.id.clone());
            }
        }
        cx.notify();
    }

    fn close_model_picker(&mut self, cx: &mut Context<Self>) {
        if self.model_picker_open {
            self.model_picker_open = false;
            cx.notify();
        }
    }

    fn switch_model_picker_tab(&mut self, provider_id: String, cx: &mut Context<Self>) {
        self.model_picker_tab_provider = Some(provider_id);
        cx.notify();
    }

    fn select_model_option(&mut self, next: ModelSelection, cx: &mut Context<Self>) {
        self.state.select_model(next);
        self.model_picker_tab_provider = self.state.selected_provider_id.clone();
        self.model_picker_open = false;
        cx.notify();
    }

    fn build_model_picker_popover(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let modal_for_close = cx.entity().clone();
        let modal_for_tab = cx.entity().clone();
        let modal_for_sel = cx.entity().clone();
        let current_sel = self.state.current_model_selection();
        let on_refresh = self.on_refresh_models.clone().map(|cb| {
            let handler: crate::model_picker::ModelTabSwitchHandler =
                Arc::new(move |pid, _, _| cb(pid));
            handler
        });
        let on_connect = self.on_connect_provider.clone().map(|cb| {
            let handler: crate::model_picker::ModelTabSwitchHandler =
                Arc::new(move |pid, _, _| cb(pid));
            handler
        });
        render_model_picker_popover(
            ModelPickerPopover {
                id_prefix: "new-session-model-popover",
                providers: &self.state.picker_providers,
                selection: current_sel.as_ref(),
                active_tab_provider: self.model_picker_tab_provider.as_deref(),
                lock_provider_for_session: false,
                show_effort: true,
                palette,
                trigger_bounds: self.model_picker_trigger_bounds.clone(),
                auth_needed_providers: Some(&self.auth_needed_providers),
            },
            ModelPickerHandlers {
                on_switch_tab: Arc::new(move |pid, _, app| {
                    modal_for_tab.update(app, |this, cx| {
                        this.switch_model_picker_tab(pid, cx);
                    });
                }),
                on_select: Arc::new(move |sel, _, app| {
                    modal_for_sel.update(app, |this, cx| {
                        this.select_model_option(sel, cx);
                    });
                }),
                on_close: Arc::new(move |_, app| {
                    modal_for_close.update(app, |this, cx| {
                        this.close_model_picker(cx);
                    });
                }),
                on_refresh,
                on_connect,
            },
        )
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if let Some(reason) = self.state.read_only_guard_reason() {
            self.model_picker_open = false;
            self.state.error_message = Some(reason.to_string());
            cx.notify();
            return;
        }
        if let Some(payload) = self.state.build_submit() {
            self.model_picker_open = false;
            self.state.submitting = true;
            self.state.error_message = None;
            (self.on_submit)(payload);
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Printable text (ASCII, Space, Korean IME) must flow solely through
        // `EntityInputHandler`; forwarding `key_char` here breaks Hangul composition.
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                if self.state.composer.is_composing() {
                    return;
                }
                if self.model_picker_open {
                    self.close_model_picker(cx);
                    cx.stop_propagation();
                    return;
                }
                self.state.composer.unmark_text();
                (self.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if self.state.composer.is_composing() {
                    return;
                }
                if ks.modifiers.shift {
                    self.state.composer.insert_newline();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                } else {
                    self.submit(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.composer.is_composing() {
                    return;
                }
                if self.state.composer.backspace() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.composer.is_composing() {
                    return;
                }
                if self.state.composer.delete() {
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if self.state.composer.is_composing() {
                    return;
                }
                self.state.composer.move_left();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                if self.state.composer.is_composing() {
                    return;
                }
                self.state.composer.move_right();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                if self.state.composer.is_composing() {
                    return;
                }
                self.state.composer.move_home();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                if self.state.composer.is_composing() {
                    return;
                }
                self.state.composer.move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &NewSessionPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.state.composer.replace_text_in_range(None, &text);
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        cx.stop_propagation();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for NewSessionModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for NewSessionModal {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.state
            .composer
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.state.composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.state.composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.state.composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.state.composer.replace_text_in_range(range_utf16, text);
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
        self.state.composer.replace_and_mark_text_in_range(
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
        let base = self.input_bounds.unwrap_or(element_bounds);
        let x = self
            .input_caret_x
            .unwrap_or_else(|| base.left() + px(space::S3U));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(space::S4U)),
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

struct ModalPromptHook {
    modal: Entity<NewSessionModal>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
}

impl IntoElement for ModalPromptHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ModalPromptHook {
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
        style.size.height = px(space::legacy::PX56).into();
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
        let single_line = self.text.replace('\n', " ↵ ");
        let display: SharedString = if single_line.is_empty() {
            "할 일을 적어 주세요 (Enter 시작 · Shift+Enter 줄바꿈 · Esc 닫기)".into()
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
            let m_start = map_newline_offset(&self.text, marked.start).min(display.len());
            let m_end = map_newline_offset(&self.text, marked.end)
                .min(display.len())
                .max(m_start);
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
        let shaped =
            window
                .text_system()
                .shape_line(display, px(space::legacy::PX13_5), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            map_newline_offset(&self.text, self.selected.end).min(single_line.len())
        };
        let caret_x = bounds.left() + px(space::S3U) + shaped.x_for_index(cursor_utf8);
        self.modal.update(cx, |m, _| {
            m.input_bounds = Some(bounds);
            m.input_caret_x = Some(caret_x);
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
        let focus_handle = self.modal.read(cx).focus_handle.clone();
        window.handle_input(
            &focus_handle,
            ElementInputHandler::new(bounds, self.modal.clone()),
            cx,
        );
        if let Some(line) = prepaint.take() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                let origin = gpui::point(
                    bounds.left() + px(space::S3U),
                    bounds.top() + px(space::S4U),
                );
                let _ = line.paint(origin, px(space::S5U), window, cx);
                if self.focused {
                    let single_line_len = self.text.replace('\n', " ↵ ").len();
                    let cursor_utf8 = if self.text.is_empty() {
                        0
                    } else {
                        map_newline_offset(&self.text, self.selected.end).min(single_line_len)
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

fn map_newline_offset(raw: &str, raw_offset: usize) -> usize {
    let prefix = &raw[..raw_offset.min(raw.len())];
    prefix.replace('\n', " ↵ ").len()
}

impl Render for NewSessionModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let submitting = self.state.submitting;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !submitting && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        let project_label = self
            .state
            .selected_project()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "default home".to_string());
        let provider_label = self.state.selected_provider_label().to_string();
        let has_accounts = !self.state.accounts_for_selected_provider().is_empty();
        let account_label = self.state.selected_account_label();
        let submitting = self.state.submitting;
        let read_only_guard = self.state.read_only_guard_reason();
        let read_only_unsupported =
            self.model_picker_open && !self.state.selected_provider_supports_read_only();
        let on_close = self.on_close.clone();
        let (action_bg, action_fg) =
            primary_action_style(palette, !submitting && read_only_guard.is_none());
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

        let mut card = div()
            .id("new-session-modal")
            .relative()
            .key_context("NewSessionModal")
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
            .gap(px(space::S3_5U))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("새 작업 시작"),
                            )
                            .child(status_badge(
                                palette,
                                StatusBadgeSpec {
                                    glyph: "+",
                                    label: crate::theme::SHORTCUT_NEW_SESSION_HINT,
                                    tone: StatusTone::Idle,
                                },
                            )),
                    )
                    .child(
                        div()
                            .id("new-session-close")
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::legacy::T12))
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close())
                            .child("Esc"),
                    ),
            )
            .child(
                div()
                    .text_size(px(type_scale::legacy::T12))
                    .text_color(rgb(palette.fg3))
                    .child(NEW_SESSION_SUBTITLE_KO),
            )
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .text_size(px(type_scale::legacy::T12))
                    .child(
                        div()
                            .id("cycle-project-btn")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_color(rgb(palette.fg))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.cycle_project();
                                cx.notify();
                            }))
                            .child(format!("프로젝트: {project_label}")),
                    )
                    .child(
                        div()
                            .id("cycle-provider-btn")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(rgba(palette.line2))
                            .text_color(rgb(palette.running))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.cycle_provider();
                                if this.model_picker_open {
                                    this.model_picker_tab_provider =
                                        this.state.selected_provider_id.clone().or_else(|| {
                                            this.state
                                                .picker_providers
                                                .first()
                                                .map(|p| p.id.clone())
                                        });
                                }
                                cx.notify();
                            }))
                            .child(format!("프로바이더: {provider_label}")),
                    )
                    .when(read_only_guard.is_some(), |row| {
                        row.child(
                            div()
                                .id("new-session-read-only-badge")
                                .flex_shrink_0()
                                .child(status_badge(
                                    palette,
                                    StatusBadgeSpec {
                                        glyph: "!",
                                        label: READ_ONLY_UNSUPPORTED_BADGE_KO,
                                        tone: StatusTone::Needs,
                                    },
                                )),
                        )
                    })
                    .when(
                        !self.state.picker_providers.is_empty()
                            || self.state.selected_model_id.is_some(),
                        |row| {
                            let current_sel = self.state.current_model_selection();
                            let model_label = if current_sel.is_some() {
                                format_picker_trigger_label(
                                    &self.state.picker_providers,
                                    current_sel.as_ref(),
                                    true,
                                )
                            } else {
                                "모델: 자동".to_string()
                            };
                            let modal_for_picker = cx.entity().clone();
                            let trigger_bounds = self.model_picker_trigger_bounds.clone();
                            row.child(
                                div()
                                    .relative()
                                    .child(render_model_picker_trigger(
                                        "new-session-model-picker-btn",
                                        model_label,
                                        self.model_picker_open,
                                        false,
                                        palette,
                                        trigger_bounds,
                                        move |_, _, cx| {
                                            modal_for_picker.update(cx, |this, cx| {
                                                this.toggle_model_picker(cx);
                                            });
                                        },
                                    ))
                                    .when(
                                        self.model_picker_open
                                            && (!self.state.picker_providers.is_empty()
                                                || self.on_connect_provider.is_some())
                                            && self
                                                .model_picker_trigger_bounds
                                                .lock()
                                                .ok()
                                                .and_then(|g| *g)
                                                .is_none(),
                                        |wrap| {
                                            wrap.child(render_model_picker_fallback_overlay(
                                                self.build_model_picker_popover(palette, cx),
                                            ))
                                        },
                                    ),
                            )
                        },
                    )
                    .when(has_accounts, |row| {
                        row.child(
                            div()
                                .id("cycle-account-btn")
                                .px(px(space::S2_5U))
                                .py(px(space::S1U))
                                .rounded(px(radius::legacy::R6))
                                .bg(rgb(palette.s2))
                                .border_1()
                                .border_color(rgba(palette.line2))
                                .text_color(rgb(palette.fg))
                                .cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.state.cycle_account();
                                    cx.notify();
                                }))
                                .child(format!("계정: {account_label}")),
                        )
                    }),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .overflow_hidden()
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.sunk))
                    .border_1()
                    .border_color(if is_focused {
                        palette.active_border()
                    } else {
                        rgba(palette.line2)
                    })
                    .child(ModalPromptHook {
                        modal: cx.entity().clone(),
                        palette,
                        text: self.state.composer.text().to_string(),
                        selected: self.state.composer.selected_range(),
                        marked: self.state.composer.marked_range(),
                        focused: caret_visible,
                    }),
            );

        if let Some(err) = &self.state.error_message {
            card = card.child(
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
        } else if let Some(guard_msg) = read_only_guard {
            card = card.child(
                div()
                    .id("new-session-read-only-guard")
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::LG))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(guard_msg),
            );
        } else if read_only_unsupported {
            card = card.child(
                div()
                    .id("new-session-read-only-info")
                    .flex_shrink_0()
                    .px(px(space::S3U))
                    .py(px(space::S2U))
                    .rounded(px(radius::LG))
                    .bg(rgb(palette.s2))
                    .border_1()
                    .border_color(rgba(palette.line))
                    .text_size(px(type_scale::XS2))
                    .text_color(rgb(palette.fg2))
                    .child(READ_ONLY_UNSUPPORTED_INFO_KO),
            );
        }

        card = card.child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(space::S2U))
                .text_size(px(type_scale::legacy::T12))
                .child(
                    div()
                        .id("new-session-start-btn")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(action_bg)
                        .text_color(action_fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit(cx);
                        }))
                        .child(if submitting {
                            "시작 중…"
                        } else {
                            "작업 시작"
                        }),
                ),
        );

        if self.model_picker_open
            && (!self.state.picker_providers.is_empty() || self.on_connect_provider.is_some())
            && let Some(bounds) = self
                .model_picker_trigger_bounds
                .lock()
                .ok()
                .and_then(|g| *g)
        {
            card = card.child(render_model_picker_anchored_overlay(
                bounds,
                self.build_model_picker_popover(palette, cx),
            ));
        }

        card
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_session_ime_composer_and_option_cycling() {
        let mut state = NewSessionState::default();
        state.sync_options(
            vec![
                ProjectOption {
                    id: "p1".to_string(),
                    name: "Alpha".to_string(),
                },
                ProjectOption {
                    id: "p2".to_string(),
                    name: "Beta".to_string(),
                },
            ],
            vec!["claude".to_string(), "codex".to_string()],
        );

        state.cycle_project();
        state.cycle_provider();

        state
            .composer
            .replace_and_mark_text_in_range(None, "ㅎ", Some(1..1));
        state
            .composer
            .replace_and_mark_text_in_range(None, "하", Some(1..1));
        assert!(state.composer.is_composing());
        state.composer.insert_newline();
        state.composer.replace_text_in_range(None, "테스트");

        let sub = state.build_submit().expect("submit payload");
        assert_eq!(sub.project_id.as_deref(), Some("p2"));
        assert_eq!(sub.provider.as_deref(), Some("claude"));
        assert_eq!(sub.text, "하\n테스트");
        assert_eq!(state.composer.text(), "하\n테스트");
        state.sync_options(
            vec![
                ProjectOption {
                    id: "p0".to_string(),
                    name: "Zero".to_string(),
                },
                ProjectOption {
                    id: "p2".to_string(),
                    name: "Beta".to_string(),
                },
            ],
            vec!["codex".to_string(), "claude".to_string()],
        );
        assert_eq!(state.selected_project().map(|p| p.id.as_str()), Some("p2"));
        assert_eq!(state.selected_provider_label(), "claude");
        state.clear_after_submit();
        assert_eq!(state.composer.text(), "");
    }

    #[test]
    fn formats_conflict_feedback_clearly() {
        let msg = format_conflict_feedback(
            "Overlapping work in project",
            Some("sess-99"),
            Some("project_lock"),
        );
        assert!(msg.contains("Overlapping work in project"));
        assert!(msg.contains("kind=project_lock"));
        assert!(msg.contains("existingSession=sess-99"));
    }

    #[test]
    fn excludes_disabled_providers_and_resets_selection_until_reenabled() {
        let mut state = NewSessionState::default();
        state.sync_options(
            vec![ProjectOption {
                id: "p1".to_string(),
                name: "Alpha".to_string(),
            }],
            vec![
                "claude".to_string(),
                "codex".to_string(),
                "gemini".to_string(),
            ],
        );
        state.cycle_provider();
        assert_eq!(state.selected_provider_label(), "claude");

        state.sync_disabled_providers(vec!["claude".to_string()]);
        assert_eq!(state.providers, vec!["auto", "codex", "gemini"]);
        state.composer.replace_text_in_range(None, "보존할 초안");
        assert!(state.build_submit().is_none());

        state.cycle_provider();
        assert_eq!(state.build_submit().unwrap().text, "보존할 초안");
        assert_eq!(state.selected_provider_label(), "codex");

        state.sync_disabled_providers(Vec::new());
        assert_eq!(state.providers, vec!["auto", "claude", "codex", "gemini"]);
        assert_eq!(state.selected_provider_label(), "codex");
    }

    #[test]
    fn provider_without_model_needs_reselection_after_empty_refresh() {
        let mut state = NewSessionState::default();
        state.sync_options(Vec::new(), vec!["codex".into()]);
        state.composer.replace_text_in_range(None, "보존");
        let choice = ModelSelection {
            provider: "codex".into(),
            model: None,
            effort: None,
        };
        state.select_model(choice.clone());
        assert_eq!(
            state.build_submit().unwrap().provider.as_deref(),
            Some("codex")
        );
        state.sync_picker_providers(Vec::new());
        state.select_model(choice.clone());
        assert!(state.build_submit().is_none());
        state.sync_picker_providers(vec![PickerProvider {
            id: "codex".into(),
            display_name: "Codex".into(),
            supports_effort: false,
            models: vec![],
            discovery_status: None,
            discovery_error: None,
        }]);
        assert!(state.build_submit().is_none());
        state.select_model(choice);
        assert_eq!(state.build_submit().unwrap().text, "보존");
    }

    #[test]
    fn sync_picker_providers_and_select_model_populate_submit_and_cycle_defaults() {
        use crate::model_picker::PickerModelOption;
        use desk_protocol::{
            AccountAuthState, AccountQuotaSnapshot, HostCompatibility, ProfileIsolation,
            ProviderAccount, ProviderAccountAuthMode, ProviderAccountStatus,
        };

        let mut state = NewSessionState::default();
        state.sync_options(
            vec![ProjectOption {
                id: "p1".to_string(),
                name: "Alpha".to_string(),
            }],
            vec!["claude".to_string(), "codex".to_string()],
        );
        state.sync_picker_providers(vec![
            PickerProvider {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                supports_effort: true,
                discovery_status: None,
                discovery_error: None,
                models: vec![
                    PickerModelOption {
                        id: "opus".to_string(),
                        label: "Claude Opus".to_string(),
                        resolved_id: None,
                        description: None,
                        efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                        default_effort: Some("medium".to_string()),
                        is_default: true,
                    },
                    PickerModelOption {
                        id: "sonnet".to_string(),
                        label: "Claude Sonnet".to_string(),
                        resolved_id: None,
                        description: None,
                        efforts: vec!["low".to_string(), "medium".to_string()],
                        default_effort: Some("medium".to_string()),
                        is_default: false,
                    },
                ],
            },
            PickerProvider {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                supports_effort: true,
                discovery_status: None,
                discovery_error: None,
                models: vec![PickerModelOption {
                    id: "gpt-5.4".to_string(),
                    label: "GPT-5.4".to_string(),
                    resolved_id: None,
                    description: None,
                    efforts: vec!["low".to_string(), "medium".to_string(), "high".to_string()],
                    default_effort: Some("medium".to_string()),
                    is_default: true,
                }],
            },
        ]);
        state.sync_accounts(vec![ProviderAccountWithStatus {
            account: ProviderAccount {
                id: "acc-claude-1".to_string(),
                provider_kind: "claude".to_string(),
                label: "Primary".to_string(),
                auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                profile_isolation: ProfileIsolation::HostDefault,
                profile_dir: None,
                vault_secret_ref: None,
                endpoint_url: None,
                enabled: true,
                priority: 0,
                default_model: None,
                default_effort: None,
                created_at: "2026-11-29T00:00:00Z".to_string(),
                updated_at: "2026-11-29T00:00:00Z".to_string(),
                archived_at: None,
            },
            status: ProviderAccountStatus {
                account_id: "acc-claude-1".to_string(),
                auth_state: AccountAuthState::Ready,
                account_email: None,
                login_expires_at: None,
                quota_snapshot: AccountQuotaSnapshot {
                    windows: Vec::new(),
                    worst_remaining_percent: None,
                    status: "ok".to_string(),
                    resets_at: None,
                },
                cooldown_until: None,
                last_checked_at: None,
                host_compatibility: HostCompatibility::LocalAndCloud,
                error_message: None,
            },
        }]);

        state.select_model(ModelSelection {
            provider: "claude".to_string(),
            model: Some("opus".to_string()),
            effort: Some("high".to_string()),
        });
        state.selected_account_id = Some("acc-claude-1".to_string());
        state.select_model(ModelSelection {
            provider: "claude".to_string(),
            model: Some("sonnet".to_string()),
            effort: Some("low".to_string()),
        });
        assert_eq!(state.selected_account_id.as_deref(), Some("acc-claude-1"));

        state.select_model(ModelSelection {
            provider: "codex".to_string(),
            model: Some("gpt-5.4".to_string()),
            effort: Some("high".to_string()),
        });
        assert_eq!(state.selected_account_id, None);
        state.composer.replace_text_in_range(None, "새 작업 요청");

        let sub = state.build_submit().expect("submit payload");
        assert_eq!(sub.provider.as_deref(), Some("codex"));
        assert_eq!(sub.model.as_deref(), Some("gpt-5.4"));
        assert_eq!(sub.effort.as_deref(), Some("high"));

        state.cycle_provider();
        assert_eq!(state.selected_provider_label(), "auto");
        assert_eq!(state.selected_model_id, None);
        assert_eq!(state.selected_effort, None);

        state.cycle_provider();
        assert_eq!(state.selected_provider_label(), "claude");
        assert_eq!(state.selected_model_id.as_deref(), Some("opus"));
        assert_eq!(state.selected_effort.as_deref(), Some("medium"));

        let mut refreshed = state.picker_providers.clone();
        refreshed[0].models.retain(|m| m.id != "opus");
        state.sync_picker_providers(refreshed);
        assert!(state.build_submit().is_none());
        assert_eq!(state.selected_model_id.as_deref(), Some("opus"));
        assert_eq!(state.composer.text(), "새 작업 요청");
        state.select_model(ModelSelection {
            provider: "claude".into(),
            model: Some("sonnet".into()),
            effort: Some("low".into()),
        });
        state.select_model(ModelSelection {
            provider: "claude".into(),
            model: Some("opus".into()),
            effort: None,
        });
        let submit = state.build_submit().expect("explicit choice");
        assert_eq!(submit.model.as_deref(), Some("sonnet"));
        assert_eq!(submit.effort.as_deref(), Some("low"));

        state.sync_disabled_providers(vec!["claude".to_string()]);
        assert!(state.build_submit().is_none());
        assert_eq!(state.picker_providers.len(), 1);
        assert_eq!(state.picker_providers[0].id, "codex");
        assert_eq!(state.selected_provider_label(), "auto");
        assert_eq!(state.selected_model_id, None);
        assert_eq!(state.selected_effort, None);
    }

    #[test]
    fn new_session_modal_copy_does_not_claim_worktree_creation() {
        assert_eq!(
            NEW_SESSION_SUBTITLE_KO,
            "선택한 프로젝트 작업 폴더에서 새 대화를 시작합니다."
        );
        assert!(!NEW_SESSION_SUBTITLE_KO.contains("워크트리"));
    }

    #[test]
    fn agy_read_only_badge_and_guard_enforce_capability_boundaries() {
        use desk_protocol::{
            ModelRefreshDto, ProviderCapabilitiesDto, ProviderDescriptorDto, ProviderRegistry,
        };

        let registry = ProviderRegistry::new(vec![
            ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                enabled: true,
                model_refresh: ModelRefreshDto::Background,
                capabilities: ProviderCapabilitiesDto {
                    reasoning_effort: true,
                    routing_tools: false,
                    auto_fallback: true,
                    af_coding_delegation: true,
                    read_only: true,
                },
                ..Default::default()
            },
            ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                aliases: vec!["antigravity".to_string()],
                enabled: true,
                model_refresh: ModelRefreshDto::Manual,
                capabilities: ProviderCapabilitiesDto {
                    reasoning_effort: false,
                    routing_tools: true,
                    auto_fallback: false,
                    af_coding_delegation: false,
                    read_only: false,
                },
                ..Default::default()
            },
        ]);

        let mut state = NewSessionState::default();
        state.set_registry(registry);
        state.sync_options(
            vec![ProjectOption {
                id: "p1".to_string(),
                name: "Alpha".to_string(),
            }],
            vec!["claude".to_string(), "agy".to_string()],
        );
        state.select_model(ModelSelection {
            provider: "agy".to_string(),
            model: None,
            effort: None,
        });
        assert!(!state.selected_provider_supports_read_only());
        assert_eq!(state.read_only_guard_reason(), Some(AGY_READ_ONLY_GUARD_KO));
        state.composer.replace_text_in_range(None, "테스트 작업");
        assert!(state.build_submit().is_none());

        state.select_model(ModelSelection {
            provider: "claude".to_string(),
            model: None,
            effort: None,
        });
        assert!(state.selected_provider_supports_read_only());
        assert_eq!(state.read_only_guard_reason(), None);
        assert!(state.build_submit().is_some());

        state.sync_options(Vec::new(), vec!["claude".to_string(), "agy".to_string()]);
        state.select_model(ModelSelection {
            provider: "agy".to_string(),
            model: None,
            effort: None,
        });
        assert!(!state.selected_provider_supports_read_only());
        assert_eq!(state.read_only_guard_reason(), None);
        assert!(state.build_submit().is_some());

        let mut ro_projects = HashSet::new();
        ro_projects.insert("p-ro".to_string());
        state.sync_read_only_context(true, ro_projects);
        assert_eq!(state.read_only_guard_reason(), Some(AGY_READ_ONLY_GUARD_KO));
        assert!(state.build_submit().is_none());
    }
}
