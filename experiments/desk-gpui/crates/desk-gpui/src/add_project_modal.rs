use crate::theme::dim;
use crate::ui_components::render_fill_column_sm;
use std::ops::Range;
use std::sync::Arc;

use desk_protocol::ProjectAddFailure;
use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, Hsla, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollHandle, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, Window, actions, div, prelude::*, px, rgb, rgba, size,
};

use crate::backend::AddProjectSource;
use crate::composer::{ComposerBuffer, CursorBlink};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    ThemeMode, ThemePalette, border, danger_pill_colors, primary_action_style, radius, space,
    type_scale,
};

actions!(desk_add_project, [AddProjectPaste]);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddProjectTab {
    #[default]
    LocalFolder,
    GitClone,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AddProjectField {
    EmptyName,
    #[default]
    LocalPath,
    GitUrl,
}

/// Validates a local folder path before sending `project-add`.
pub fn validate_local_folder_path(raw: &str) -> Result<String, String> {
    if raw.contains('\0') {
        return Err("폴더 경로에 사용할 수 없는 문자가 포함되어 있습니다.".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("로컬 폴더를 선택하거나 경로를 입력해 주세요.".to_string());
    }
    if trimmed.starts_with('-') {
        return Err("폴더 경로는 '-'로 시작할 수 없습니다.".to_string());
    }
    Ok(trimmed.to_string())
}

/// Validates a Git URL or `owner/repo` shorthand before cloning.
pub fn validate_git_clone_url(raw: &str) -> Result<String, String> {
    if raw.contains('\0') {
        return Err("저장소 URL에 사용할 수 없는 문자가 포함되어 있습니다.".to_string());
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("클론할 Git 저장소 URL을 입력해 주세요.".to_string());
    }
    if trimmed.starts_with('-') {
        return Err("저장소 URL은 '-'로 시작할 수 없습니다.".to_string());
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err("저장소 URL에는 공백을 포함할 수 없습니다.".to_string());
    }
    if is_valid_clone_target(trimmed) {
        return Ok(trimmed.to_string());
    }
    Err("https://github.com/owner/repo, git@github.com:owner/repo.git 또는 owner/repo 형식을 입력해 주세요.".to_string())
}

pub fn expand_git_clone_url(raw: &str) -> Result<String, String> {
    let trimmed = validate_git_clone_url(raw)?;
    if let Some((owner, repo)) = trimmed.split_once('/')
        && is_owner_repo_shorthand(&trimmed)
    {
        let repo_clean = repo.strip_suffix(".git").unwrap_or(repo);
        return Ok(format!("https://github.com/{owner}/{repo_clean}.git"));
    }
    Ok(trimmed)
}

fn is_valid_clone_target(value: &str) -> bool {
    if is_owner_repo_shorthand(value) {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("ssh://"))
        .or_else(|| lower.strip_prefix("file://"))
    {
        return has_non_empty_repo_tail(rest);
    }
    if let Some(after_at) = value.strip_prefix("git@")
        && let Some((host, path)) = after_at.split_once(':')
    {
        return !host.is_empty() && !host.contains('/') && has_non_empty_repo_tail(path);
    }
    false
}

fn is_owner_repo_shorthand(value: &str) -> bool {
    let Some((owner, repo)) = value.split_once('/') else {
        return false;
    };
    if repo.contains('/') {
        return false;
    }
    let repo_clean = repo.strip_suffix(".git").unwrap_or(repo);
    is_slug_segment(owner)
        && is_slug_segment(repo)
        && !repo_clean.is_empty()
        && repo_clean != "."
        && repo_clean != ".."
}

fn is_slug_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn has_non_empty_repo_tail(rest: &str) -> bool {
    let trimmed = rest.trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    let last = trimmed.rsplit(['/', ':']).next().unwrap_or("");
    let repo_name = last.strip_suffix(".git").unwrap_or(last);
    !repo_name.is_empty() && repo_name != "." && repo_name != ".."
}

#[derive(Debug, Clone, Default)]
pub struct AddProjectModalState {
    pub source_tab: AddProjectTab,
    pub empty_name_composer: ComposerBuffer,
    pub path_composer: ComposerBuffer,
    pub url_composer: ComposerBuffer,
    pub active_field: AddProjectField,
    pub submitting: bool,
    pub creating_empty: bool,
    pub cleaning_v1: bool,
    pub picking_folder: bool,
    pub request_seq: u64,
    pub in_flight_request_id: Option<u64>,
    pub in_flight_connection_gen: Option<u64>,
    pub in_flight_field: Option<AddProjectField>,
    pub error: Option<ProjectAddFailure>,
    pub error_field: Option<AddProjectField>,
    pub show_raw_details: bool,
    pub prefill_summary: Option<String>,
    pub prefill_starter_prompt: Option<String>,
    pub projects_modes_available: bool,
    pub empty_project_mode: String,
}

impl AddProjectModalState {
    pub fn tab_field(&self) -> AddProjectField {
        match self.source_tab {
            AddProjectTab::LocalFolder => AddProjectField::LocalPath,
            AddProjectTab::GitClone => AddProjectField::GitUrl,
        }
    }

    pub fn clear_error(&mut self) {
        self.error = None;
        self.error_field = None;
        self.show_raw_details = false;
        self.cleaning_v1 = false;
    }

    pub fn set_error(&mut self, error: Option<ProjectAddFailure>) {
        let field = error.as_ref().map(|_| self.active_field);
        self.set_error_for_field(error, field);
    }

    pub fn set_error_for_field(
        &mut self,
        error: Option<ProjectAddFailure>,
        field: Option<AddProjectField>,
    ) {
        self.in_flight_request_id = None;
        self.in_flight_connection_gen = None;
        self.in_flight_field = None;
        self.submitting = false;
        self.creating_empty = false;
        self.cleaning_v1 = false;
        self.show_raw_details = false;
        self.error_field = if error.is_some() { field } else { None };
        self.error = error;
    }

    pub fn set_validation_error_for_field(&mut self, message: String, field: AddProjectField) {
        self.active_field = field;
        self.set_error_for_field(Some(ProjectAddFailure::plain(message)), Some(field));
    }

    pub fn begin_request(
        &mut self,
        field: AddProjectField,
        creating_empty: bool,
        cleaning_v1: bool,
    ) -> u64 {
        self.request_seq = self.request_seq.wrapping_add(1);
        let id = self.request_seq;
        self.active_field = field;
        match field {
            AddProjectField::EmptyName => {}
            AddProjectField::LocalPath => self.source_tab = AddProjectTab::LocalFolder,
            AddProjectField::GitUrl => self.source_tab = AddProjectTab::GitClone,
        }
        self.clear_error();
        self.submitting = true;
        self.creating_empty = creating_empty;
        self.cleaning_v1 = cleaning_v1;
        self.in_flight_request_id = Some(id);
        self.in_flight_connection_gen = None;
        self.in_flight_field = Some(field);
        id
    }

    pub fn bind_request_connection(&mut self, request_id: u64, connection_gen: u64) {
        if self.in_flight_request_id == Some(request_id) {
            self.in_flight_connection_gen = Some(connection_gen);
        }
    }

    pub fn invalidate_in_flight(&mut self) {
        self.request_seq = self.request_seq.wrapping_add(1);
        self.in_flight_request_id = None;
        self.in_flight_connection_gen = None;
        self.in_flight_field = None;
        self.submitting = false;
        self.creating_empty = false;
        self.cleaning_v1 = false;
    }

    pub fn matches_in_flight(&self, request_id: u64, connection_gen: u64) -> bool {
        self.in_flight_request_id == Some(request_id)
            && self.in_flight_connection_gen == Some(connection_gen)
    }

    pub fn accept_result_ok(&mut self, request_id: u64, connection_gen: u64) -> bool {
        if !self.matches_in_flight(request_id, connection_gen) {
            return false;
        }
        self.in_flight_request_id = None;
        self.in_flight_connection_gen = None;
        self.in_flight_field = None;
        self.submitting = false;
        self.creating_empty = false;
        self.cleaning_v1 = false;
        true
    }

    pub fn accept_result_err(
        &mut self,
        request_id: u64,
        connection_gen: u64,
        err: ProjectAddFailure,
    ) -> bool {
        if !self.matches_in_flight(request_id, connection_gen) {
            return false;
        }
        let target_field = self.in_flight_field.unwrap_or(self.active_field);
        self.active_field = target_field;
        match target_field {
            AddProjectField::EmptyName => {}
            AddProjectField::LocalPath => self.source_tab = AddProjectTab::LocalFolder,
            AddProjectField::GitUrl => self.source_tab = AddProjectTab::GitClone,
        }
        self.set_error_for_field(Some(err), Some(target_field));
        true
    }

    pub fn toggle_raw_details(&mut self) {
        if self
            .error
            .as_ref()
            .and_then(|err| err.raw_detail.as_ref())
            .is_some()
        {
            self.show_raw_details = !self.show_raw_details;
        }
    }

    pub fn can_cleanup_v1_path(&self) -> Option<&str> {
        let err = self.error.as_ref()?;
        let v1 = err.v1_registration.as_ref()?;
        if !v1.can_auto_cleanup {
            return None;
        }
        err.retry_path
            .as_deref()
            .map(str::trim)
            .filter(|path| !path.is_empty())
    }

    pub fn build_v1_cleanup_source(&self) -> Option<AddProjectSource> {
        self.can_cleanup_v1_path()
            .map(|path| AddProjectSource::CleanupV1AndAdd(path.to_string()))
    }

    pub fn focus_empty_name(&mut self) {
        if self.submitting || self.active_field == AddProjectField::EmptyName {
            return;
        }
        self.active_composer_mut().unmark_text();
        self.active_field = AddProjectField::EmptyName;
        self.clear_error();
    }

    pub fn switch_tab(&mut self, tab: AddProjectTab) {
        if self.submitting {
            return;
        }
        let target_field = match tab {
            AddProjectTab::LocalFolder => AddProjectField::LocalPath,
            AddProjectTab::GitClone => AddProjectField::GitUrl,
        };
        if self.source_tab == tab && self.active_field == target_field {
            return;
        }
        self.active_composer_mut().unmark_text();
        self.source_tab = tab;
        self.active_field = target_field;
        self.clear_error();
    }

    pub fn set_local_folder_path(&mut self, path: &str) {
        if self.submitting {
            return;
        }
        self.source_tab = AddProjectTab::LocalFolder;
        self.active_field = AddProjectField::LocalPath;
        self.path_composer.clear();
        self.path_composer.replace_text_in_range(None, path);
        self.clear_error();
    }

    pub fn active_composer(&self) -> &ComposerBuffer {
        match self.active_field {
            AddProjectField::EmptyName => &self.empty_name_composer,
            AddProjectField::LocalPath => &self.path_composer,
            AddProjectField::GitUrl => &self.url_composer,
        }
    }

    pub fn active_composer_mut(&mut self) -> &mut ComposerBuffer {
        match self.active_field {
            AddProjectField::EmptyName => &mut self.empty_name_composer,
            AddProjectField::LocalPath => &mut self.path_composer,
            AddProjectField::GitUrl => &mut self.url_composer,
        }
    }

    pub fn set_projects_modes_available(&mut self, available: bool) {
        self.projects_modes_available = available;
        if !available {
            self.empty_project_mode = "coding".to_string();
        }
    }

    pub fn set_empty_project_mode(&mut self, mode: &str) {
        if !self.projects_modes_available {
            self.empty_project_mode = "coding".to_string();
            return;
        }
        self.empty_project_mode = if mode == "general" {
            "general".to_string()
        } else {
            "coding".to_string()
        };
    }

    pub fn is_empty_name_valid(&self) -> bool {
        desk_protocol::af_ops::validate_empty_project_name(self.empty_name_composer.text()).is_ok()
    }

    pub fn build_empty_source(&mut self) -> Result<AddProjectSource, String> {
        self.empty_name_composer.unmark_text();
        let raw = self.empty_name_composer.text();
        let name = desk_protocol::af_ops::validate_empty_project_name(raw).map_err(|_| {
            if raw.contains('\0') {
                "프로젝트 이름에 사용할 수 없는 문자가 있어요.".to_string()
            } else {
                "프로젝트 이름을 입력해 주세요.".to_string()
            }
        })?;
        let project_mode = (self.projects_modes_available && self.empty_project_mode == "general")
            .then(|| "general".to_string());
        Ok(AddProjectSource::EmptyProject {
            name,
            parent_dir: None,
            project_mode,
        })
    }

    pub fn is_valid(&self) -> bool {
        match self.source_tab {
            AddProjectTab::LocalFolder => {
                validate_local_folder_path(self.path_composer.text()).is_ok()
            }
            AddProjectTab::GitClone => validate_git_clone_url(self.url_composer.text()).is_ok(),
        }
    }

    pub fn build_source(&mut self) -> Result<AddProjectSource, String> {
        self.path_composer.unmark_text();
        self.url_composer.unmark_text();
        match self.source_tab {
            AddProjectTab::LocalFolder => {
                let path = validate_local_folder_path(self.path_composer.text())?;
                Ok(AddProjectSource::LocalFolder(path))
            }
            AddProjectTab::GitClone => {
                let url = expand_git_clone_url(self.url_composer.text())?;
                Ok(AddProjectSource::GitClone(url))
            }
        }
    }

    pub fn reset(&mut self) {
        self.invalidate_in_flight();
        self.source_tab = AddProjectTab::LocalFolder;
        self.empty_name_composer.clear();
        self.path_composer.clear();
        self.url_composer.clear();
        self.active_field = AddProjectField::LocalPath;
        self.picking_folder = false;
        self.error = None;
        self.error_field = None;
        self.show_raw_details = false;
        self.prefill_summary = None;
        self.prefill_starter_prompt = None;
        self.empty_project_mode = "coding".to_string();
    }

    pub fn set_room_prefill(&mut self, summary: Option<String>, starter_prompt: Option<String>) {
        self.prefill_summary = summary
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        self.prefill_starter_prompt = starter_prompt
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
    }
}

pub type SubmitProjectHandler = Arc<dyn Fn(AddProjectSource, u64) -> u64 + Send + Sync>;
pub type CloseAddProjectHandler = Arc<dyn Fn() + Send + Sync>;

pub struct AddProjectModal {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub state: AddProjectModalState,
    cursor_blink: CursorBlink,
    pub(crate) body_scroll: ScrollHandle,
    pub(crate) error_scroll: ScrollHandle,
    empty_name_bounds: Option<Bounds<Pixels>>,
    empty_name_caret_x: Option<Pixels>,
    path_bounds: Option<Bounds<Pixels>>,
    path_caret_x: Option<Pixels>,
    url_bounds: Option<Bounds<Pixels>>,
    url_caret_x: Option<Pixels>,
    on_submit: SubmitProjectHandler,
    on_close: CloseAddProjectHandler,
}

impl AddProjectModal {
    pub fn new(
        cx: &mut Context<Self>,
        on_submit: SubmitProjectHandler,
        on_close: CloseAddProjectHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            state: AddProjectModalState::default(),
            cursor_blink: CursorBlink::default(),
            body_scroll: ScrollHandle::new(),
            error_scroll: ScrollHandle::new(),
            empty_name_bounds: None,
            empty_name_caret_x: None,
            path_bounds: None,
            path_caret_x: None,
            url_bounds: None,
            url_caret_x: None,
            on_submit,
            on_close,
        }
    }

    pub fn focus(&self, window: &mut Window) {
        self.focus_handle.focus(window);
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) {
        self.state.reset();
        cx.notify();
    }

    pub fn set_room_prefill(
        &mut self,
        summary: Option<String>,
        starter_prompt: Option<String>,
        cx: &mut Context<Self>,
    ) {
        self.state.set_room_prefill(summary, starter_prompt);
        cx.notify();
    }

    pub fn invalidate_in_flight(&mut self, cx: &mut Context<Self>) {
        self.state.invalidate_in_flight();
        cx.notify();
    }

    pub fn accept_result_ok(
        &mut self,
        request_id: u64,
        connection_gen: u64,
        cx: &mut Context<Self>,
    ) -> bool {
        let accepted = self.state.accept_result_ok(request_id, connection_gen);
        if accepted {
            cx.notify();
        }
        accepted
    }

    pub fn accept_result_err(
        &mut self,
        request_id: u64,
        connection_gen: u64,
        error: ProjectAddFailure,
        cx: &mut Context<Self>,
    ) -> bool {
        let accepted = self
            .state
            .accept_result_err(request_id, connection_gen, error);
        if accepted {
            cx.notify();
        }
        accepted
    }

    pub fn set_error(&mut self, error: Option<Box<ProjectAddFailure>>, cx: &mut Context<Self>) {
        self.state.set_error(error.map(|failure| *failure));
        cx.notify();
    }

    fn focus_empty_name(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        self.state.focus_empty_name();
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn switch_tab(&mut self, tab: AddProjectTab, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        self.state.switch_tab(tab);
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.notify();
    }

    fn open_folder_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.state.submitting || self.state.picking_folder {
            return;
        }
        self.state.picking_folder = true;
        self.state.clear_error();
        cx.notify();
        let rx = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("프로젝트 폴더 선택".into()),
        });
        cx.spawn(async move |this, cx| {
            let picked = rx.await;
            let _ = this.update(cx, |modal, cx| {
                modal.state.picking_folder = false;
                if let Ok(Ok(Some(paths))) = picked
                    && let Some(path) = paths.into_iter().next()
                {
                    let text = path.to_string_lossy().into_owned();
                    modal.state.set_local_folder_path(&text);
                    CursorBlink::touch(modal, |v| &mut v.cursor_blink, cx);
                }
                cx.notify();
            });
        })
        .detach();
        self.focus_handle.focus(window);
    }

    fn submit_empty(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        self.state.active_composer_mut().unmark_text();
        self.state.active_field = AddProjectField::EmptyName;
        match self.state.build_empty_source() {
            Ok(source) => {
                let request_id = self
                    .state
                    .begin_request(AddProjectField::EmptyName, true, false);
                let connection_gen = (self.on_submit)(source, request_id);
                self.state
                    .bind_request_connection(request_id, connection_gen);
                cx.notify();
            }
            Err(err) => {
                self.state
                    .set_validation_error_for_field(err, AddProjectField::EmptyName);
                cx.notify();
            }
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        let target_field = self.state.tab_field();
        self.state.active_composer_mut().unmark_text();
        self.state.active_field = target_field;
        match self.state.build_source() {
            Ok(source) => {
                let request_id = self.state.begin_request(target_field, false, false);
                let connection_gen = (self.on_submit)(source, request_id);
                self.state
                    .bind_request_connection(request_id, connection_gen);
                cx.notify();
            }
            Err(err) => {
                self.state.set_validation_error_for_field(err, target_field);
                cx.notify();
            }
        }
    }

    fn submit_v1_cleanup(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        let Some(source) = self.state.build_v1_cleanup_source() else {
            return;
        };
        let request_id = self
            .state
            .begin_request(AddProjectField::LocalPath, false, true);
        let connection_gen = (self.on_submit)(source, request_id);
        self.state
            .bind_request_connection(request_id, connection_gen);
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let ks = &event.keystroke;
        if crate::theme::is_primary_shortcut_modifier(&ks.modifiers) {
            return;
        }
        if ks.key.as_str() == "escape" {
            if self.state.active_composer().is_composing() {
                return;
            }
            self.state.active_composer_mut().unmark_text();
            (self.on_close)();
            cx.stop_propagation();
            cx.notify();
            return;
        }
        if self.state.submitting {
            cx.stop_propagation();
            return;
        }
        match ks.key.as_str() {
            "tab" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                match self.state.active_field {
                    AddProjectField::EmptyName => {
                        self.switch_tab(AddProjectTab::LocalFolder, window, cx);
                    }
                    AddProjectField::LocalPath => {
                        self.switch_tab(AddProjectTab::GitClone, window, cx);
                    }
                    AddProjectField::GitUrl => {
                        self.focus_empty_name(window, cx);
                    }
                }
                cx.stop_propagation();
            }
            "enter" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_field == AddProjectField::EmptyName {
                    self.submit_empty(cx);
                } else {
                    self.submit(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().backspace() {
                    self.state.clear_error();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.active_composer().is_composing() {
                    return;
                }
                if self.state.active_composer_mut().delete() {
                    self.state.clear_error();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_left();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "right" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_right();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "home" => {
                if !self.state.active_composer().is_composing() {
                    self.state.active_composer_mut().move_home();
                    CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "end" if !self.state.active_composer().is_composing() => {
                self.state.active_composer_mut().move_end();
                CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &AddProjectPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            let single = text.replace(['\r', '\n'], "");
            self.state
                .active_composer_mut()
                .replace_text_in_range(None, &single);
            self.state.clear_error();
            CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        CursorBlink::touch(self, |v| &mut v.cursor_blink, cx);
        self.focus_handle.focus(window);
        cx.stop_propagation();
        cx.notify();
    }
}

impl Focusable for AddProjectModal {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for AddProjectModal {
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
        if self.state.submitting {
            return;
        }
        self.state
            .active_composer_mut()
            .replace_text_in_range(range_utf16, text);
        self.state.clear_error();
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
        if self.state.submitting {
            return;
        }
        self.state
            .active_composer_mut()
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
        self.state.clear_error();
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
            AddProjectField::EmptyName => (self.empty_name_bounds, self.empty_name_caret_x),
            AddProjectField::LocalPath => (self.path_bounds, self.path_caret_x),
            AddProjectField::GitUrl => (self.url_bounds, self.url_caret_x),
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

struct ProjectFieldInputHook {
    modal: Entity<AddProjectModal>,
    field: AddProjectField,
    palette: &'static ThemePalette,
    placeholder: &'static str,
    mono: bool,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    is_active: bool,
    modal_focused: bool,
}

impl IntoElement for ProjectFieldInputHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for ProjectFieldInputHook {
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
        style.size.height = px(space::legacy::PX40).into();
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
        let shown = self.text.replace('\n', " ");
        let display: SharedString = if shown.is_empty() {
            self.placeholder.into()
        } else {
            shown.clone().into()
        };
        let color = if self.text.is_empty() {
            rgb(self.palette.fg4).into()
        } else {
            rgb(self.palette.fg).into()
        };
        let font = if self.mono {
            gpui::font(crate::theme::MONO_FONT_FAMILY)
        } else {
            gpui::font(type_scale::FONT_SANS)
        };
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
        let shaped = window
            .text_system()
            .shape_line(display, px(type_scale::UI), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(space::S3U) + shaped.x_for_index(cursor_utf8);
        let field = self.field;
        self.modal.update(cx, |m, _| match field {
            AddProjectField::EmptyName => {
                m.empty_name_bounds = Some(bounds);
                m.empty_name_caret_x = Some(caret_x);
            }
            AddProjectField::LocalPath => {
                m.path_bounds = Some(bounds);
                m.path_caret_x = Some(caret_x);
            }
            AddProjectField::GitUrl => {
                m.url_bounds = Some(bounds);
                m.url_caret_x = Some(caret_x);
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
            let origin = gpui::point(
                bounds.left() + px(space::S3U),
                bounds.top() + px(space::S2_5U),
            );
            let _ = line.paint(origin, px(type_scale::legacy::LH_20), window, cx);
            if self.is_active && self.modal_focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(line.len())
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
        }
    }
}

fn render_source_card(
    id: &'static str,
    icon: IconName,
    title: &'static str,
    desc: &'static str,
    selected: bool,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .flex_1()
        .min_w_0()
        .p(px(space::S3_5U))
        .rounded(px(radius::LG))
        .bg(if selected {
            rgb(palette.s2)
        } else {
            rgb(palette.sunk)
        })
        .hover(|s| s.bg(rgb(palette.s2)))
        .border_1()
        .border_color(if selected {
            palette.active_border()
        } else {
            rgba(palette.line)
        })
        .cursor_pointer()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(icon_svg(
            icon,
            18.0,
            Hsla::from(rgb(if selected { palette.ember } else { palette.fg3 })),
        ))
        .child(
            div()
                .text_size(px(type_scale::legacy::T12))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(if selected {
                    rgb(palette.fg)
                } else {
                    rgb(palette.fg2)
                })
                .child(title),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(desc),
        )
}

impl Render for AddProjectModal {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let submitting = self.state.submitting;
        let picking_folder = self.state.picking_folder;
        let caret_visible = CursorBlink::sync(
            self,
            |v| &mut v.cursor_blink,
            is_focused && !submitting && window.is_window_active(),
            cx,
        );
        let palette = ThemePalette::for_mode(self.theme_mode);
        let can_submit = !submitting && self.state.is_valid();
        let can_submit_empty = !submitting && self.state.is_empty_name_valid();
        let (action_bg, action_fg) = primary_action_style(palette, can_submit);
        let (empty_action_bg, empty_action_fg) = primary_action_style(palette, can_submit_empty);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let on_close_header = self.on_close.clone();
        let on_close_footer = self.on_close.clone();
        let active_tab = self.state.source_tab;
        let empty_active = self.state.active_field == AddProjectField::EmptyName;
        let empty_submit_label = if submitting && self.state.creating_empty {
            "만드는 중…"
        } else {
            "빈 프로젝트 만들기"
        };

        let submit_label = if submitting && !self.state.creating_empty {
            if self.state.cleaning_v1 {
                "정리 후 다시 추가 중…"
            } else {
                match active_tab {
                    AddProjectTab::LocalFolder => "추가 중…",
                    AddProjectTab::GitClone => "클론 중…",
                }
            }
        } else {
            "프로젝트 추가"
        };

        let card = div()
            .id("add-project-modal")
            .relative()
            .key_context("AddProjectModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w_full()
            .max_w(px(dim::legacy::D580))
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
                    .items_start()
                    .justify_between()
                    .gap(px(space::S3U))
                    .child(
                        render_fill_column_sm()
                            .child(
                                div()
                                    .text_size(px(type_scale::BODY))
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("프로젝트 추가"),
                            )
                            .child(
                                div()
                                    .text_size(px(type_scale::legacy::T12))
                                    .text_color(rgb(palette.fg3))
                                    .child("이름만으로 빈 프로젝트를 만들거나 기존 폴더·Git 저장소를 추가해요."),
                            ),
                    )
                    .child(
                        div()
                            .id("add-project-close")
                            .flex_shrink_0()
                            .whitespace_nowrap()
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

        let error_box = self.state.error.as_ref().map(|err| {
            let can_cleanup_v1 = self.state.can_cleanup_v1_path().is_some();
            let has_raw_detail = err.raw_detail.is_some();
            let show_raw_details = self.state.show_raw_details;
            let cleaning_v1 = self.state.cleaning_v1;
            let (cleanup_bg, cleanup_fg) = primary_action_style(palette, !submitting);

            let mut err_box = div()
                .id("add-project-error-box")
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::legacy::R8))
                .bg(danger_bg)
                .border_1()
                .border_color(danger_border)
                .flex()
                .flex_col()
                .gap(px(space::S2U))
                .child(
                    div()
                        .text_size(px(type_scale::legacy::T12))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(danger_fg)
                        .child(err.summary_ko.clone()),
                );

            if let Some(guidance) = &err.guidance_ko {
                err_box = err_box.child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .text_color(rgb(palette.fg2))
                        .child(guidance.clone()),
                );
            }

            if can_cleanup_v1 || has_raw_detail {
                let mut actions_row = div().flex().items_center().flex_wrap().gap(px(space::S2U));
                if can_cleanup_v1 {
                    actions_row = actions_row.child(
                        div()
                            .id("add-project-cleanup-v1")
                            .px(px(space::S3U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::legacy::R6))
                            .bg(cleanup_bg)
                            .text_size(px(type_scale::legacy::T11_5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(cleanup_fg)
                            .when(!submitting, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_v1_cleanup(cx);
                                }))
                            })
                            .child(if cleaning_v1 && submitting {
                                "정리 후 다시 추가 중…"
                            } else {
                                "기존 설정 백업·정리 후 다시 추가"
                            }),
                    );
                }
                if has_raw_detail {
                    actions_row = actions_row.child(
                        div()
                            .id("add-project-toggle-diagnostics")
                            .px(px(space::S2_5U))
                            .py(px(space::S1U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.s2))
                            .hover(|s| s.bg(rgb(palette.s3)))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.toggle_raw_details();
                                cx.notify();
                            }))
                            .child(if show_raw_details {
                                "문제 해결 정보 접기"
                            } else {
                                "문제 해결 정보 보기"
                            }),
                    );
                }
                err_box = err_box.child(actions_row);
            }

            if show_raw_details && let Some(raw) = &err.raw_detail {
                err_box = err_box.child(
                    div().w_full().flex().flex_shrink_0().child(
                        div()
                            .id("add-project-raw-details")
                            .block()
                            .flex_1()
                            .min_w_0()
                            .min_h_0()
                            .max_h(px(dim::legacy::D120))
                            .overflow_y_scroll()
                            .track_scroll(&self.error_scroll)
                            .p(px(space::S2U))
                            .pb(px(space::S4U))
                            .rounded(px(radius::legacy::R6))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .font_family(crate::theme::MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.fg3))
                            .child(raw.clone()),
                    ),
                );
            }

            err_box
        });

        let error_is_empty =
            self.state.error_field.unwrap_or(self.state.active_field) == AddProjectField::EmptyName;
        let (empty_error_box, lower_error_box) = if error_is_empty {
            (error_box, None)
        } else {
            (None, error_box)
        };

        let mut body = div()
            .w_full()
            .py(px(space::S2U))
            .flex()
            .flex_col()
            .gap(px(space::S3_5U))
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg2))
                            .child("이름"),
                    )
                    .child(
                        div()
                            .id("add-project-empty-name-field")
                            .overflow_hidden()
                            .rounded(px(radius::LG))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(if empty_active && is_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line2)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    this.focus_empty_name(window, cx);
                                }),
                            )
                            .child(ProjectFieldInputHook {
                                modal: cx.entity().clone(),
                                field: AddProjectField::EmptyName,
                                palette,
                                placeholder: "예: 우리 동네 지도",
                                mono: false,
                                text: self.state.empty_name_composer.text().to_string(),
                                selected: self.state.empty_name_composer.selected_range(),
                                marked: self.state.empty_name_composer.marked_range(),
                                is_active: empty_active,
                                modal_focused: caret_visible,
                            }),
                    )
                    .when(self.state.projects_modes_available, |d| {
                        let is_general = self.state.empty_project_mode == "general";
                        d.child(
                            div()
                                .id("add-project-empty-mode-row")
                                .flex()
                                .items_center()
                                .gap(px(space::S1_5U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::XS2))
                                        .text_color(rgb(palette.fg3))
                                        .child("용도"),
                                )
                                .child(
                                    div()
                                        .id("add-project-empty-mode-coding")
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(if !is_general { palette.s3 } else { palette.s1 }))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(if !is_general {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(if !is_general {
                                            palette.fg
                                        } else {
                                            palette.fg3
                                        }))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.set_empty_project_mode("coding");
                                            cx.notify();
                                        }))
                                        .child("코딩"),
                                )
                                .child(
                                    div()
                                        .id("add-project-empty-mode-general")
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::SM))
                                        .bg(rgb(if is_general { palette.s3 } else { palette.s1 }))
                                        .text_size(px(type_scale::XS2))
                                        .font_weight(if is_general {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::NORMAL
                                        })
                                        .text_color(rgb(if is_general {
                                            palette.fg
                                        } else {
                                            palette.fg3
                                        }))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.state.set_empty_project_mode("general");
                                            cx.notify();
                                        }))
                                        .child("일반"),
                                ),
                        )
                    })
                    .child(
                        div()
                            .id("add-project-empty-submit")
                            .w_full()
                            .flex_shrink_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .px(px(space::S3_5U))
                            .py(px(space::S2U))
                            .rounded(px(radius::MD))
                            .bg(empty_action_bg)
                            .text_size(px(type_scale::XS2))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(empty_action_fg)
                            .when(can_submit_empty, |d| {
                                d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                    this.submit_empty(cx);
                                }))
                            })
                            .child(empty_submit_label),
                    ),
            );

        if let Some(err_box) = empty_error_box {
            body = body.child(err_box);
        }

        body = body
            .child(
                div()
                    .h(px(border::HAIRLINE))
                    .w_full()
                    .flex_shrink_0()
                    .bg(rgba(palette.line)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg3))
                    .child("가진 것에서 시작"),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .gap(px(space::S3U))
                    .child(
                        render_source_card(
                            "add-project-tab-local",
                            IconName::Folder,
                            "로컬 폴더",
                            "이 컴퓨터에 있는 저장소를 선택합니다.",
                            active_tab == AddProjectTab::LocalFolder,
                            palette,
                        )
                        .when(!submitting, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.switch_tab(AddProjectTab::LocalFolder, window, cx);
                            }))
                        }),
                    )
                    .child(
                        render_source_card(
                            "add-project-tab-clone",
                            IconName::Link,
                            "Git 저장소 클론",
                            "저장소 URL을 붙여넣으면 클론 후 등록합니다.",
                            active_tab == AddProjectTab::GitClone,
                            palette,
                        )
                        .when(!submitting, |d| {
                            d.on_click(cx.listener(|this, _, window, cx| {
                                this.switch_tab(AddProjectTab::GitClone, window, cx);
                            }))
                        }),
                    ),
            );

        match active_tab {
            AddProjectTab::LocalFolder => {
                let path_active = self.state.active_field == AddProjectField::LocalPath;
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap(px(space::S2U))
                                .child(
                                    div()
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg2))
                                        .child("폴더 경로"),
                                )
                                .child(
                                    div()
                                        .id("add-project-browse-folder")
                                        .flex_shrink_0()
                                        .whitespace_nowrap()
                                        .flex()
                                        .items_center()
                                        .gap(px(space::S1_5U))
                                        .px(px(space::S2_5U))
                                        .py(px(space::S1U))
                                        .rounded(px(radius::legacy::R6))
                                        .bg(rgb(palette.s2))
                                        .hover(|s| s.bg(rgb(palette.s3)))
                                        .border_1()
                                        .border_color(rgba(palette.line2))
                                        .text_size(px(type_scale::legacy::T12))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(rgb(palette.fg))
                                        .cursor_pointer()
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.open_folder_picker(window, cx);
                                        }))
                                        .child(icon_svg(
                                            IconName::Folder,
                                            13.0,
                                            Hsla::from(rgb(palette.fg2)),
                                        ))
                                        .child(if picking_folder {
                                            "폴더 선택 중…"
                                        } else {
                                            "폴더 찾기…"
                                        }),
                                ),
                        )
                        .child(
                            div()
                                .id("add-project-path-field")
                                .overflow_hidden()
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(if path_active && is_focused {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line2)
                                })
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.switch_tab(AddProjectTab::LocalFolder, window, cx);
                                    }),
                                )
                                .child(ProjectFieldInputHook {
                                    modal: cx.entity().clone(),
                                    field: AddProjectField::LocalPath,
                                    palette,
                                    placeholder: "/Users/name/Developer/my-repo",
                                    mono: true,
                                    text: self.state.path_composer.text().to_string(),
                                    selected: self.state.path_composer.selected_range(),
                                    marked: self.state.path_composer.marked_range(),
                                    is_active: path_active,
                                    modal_focused: caret_visible,
                                }),
                        ),
                );
            }
            AddProjectTab::GitClone => {
                let url_active = self.state.active_field == AddProjectField::GitUrl;
                body = body.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(space::S2U))
                        .child(
                            div()
                                .text_size(px(type_scale::legacy::T12))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg2))
                                .child("Git 저장소 URL"),
                        )
                        .child(
                            div()
                                .id("add-project-url-field")
                                .overflow_hidden()
                                .rounded(px(radius::LG))
                                .bg(rgb(palette.sunk))
                                .border_1()
                                .border_color(if url_active && is_focused {
                                    palette.active_border()
                                } else {
                                    rgba(palette.line2)
                                })
                                .cursor_text()
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, _, window, cx| {
                                        this.switch_tab(AddProjectTab::GitClone, window, cx);
                                    }),
                                )
                                .child(ProjectFieldInputHook {
                                    modal: cx.entity().clone(),
                                    field: AddProjectField::GitUrl,
                                    palette,
                                    placeholder: "https://github.com/owner/repo · git@github.com:owner/repo.git · owner/repo",
                                    mono: true,
                                    text: self.state.url_composer.text().to_string(),
                                    selected: self.state.url_composer.selected_range(),
                                    marked: self.state.url_composer.marked_range(),
                                    is_active: url_active,
                                    modal_focused: caret_visible,
                                }),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg4))
                                .child("https://, git@, ssh:// 또는 owner/repo 형식을 입력할 수 있습니다."),
                        ),
                );
            }
        }

        if self.state.prefill_summary.is_some() || self.state.prefill_starter_prompt.is_some() {
            let mut prefill_box = div()
                .id("add-project-room-prefill-box")
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(palette.active_border())
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.ember))
                        .child("그룹 대화에서 전달된 시작 초안"),
                );
            if let Some(summary) = self.state.prefill_summary.as_deref() {
                prefill_box = prefill_box.child(
                    div()
                        .text_size(px(type_scale::legacy::T11_5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(summary.to_string()),
                );
            }
            if let Some(starter) = self.state.prefill_starter_prompt.as_deref()
                && self.state.prefill_summary.as_deref() != Some(starter)
            {
                prefill_box = prefill_box.child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg2))
                        .child(starter.to_string()),
                );
            }
            prefill_box = prefill_box.child(
                div()
                    .text_size(px(type_scale::legacy::T10_5))
                    .text_color(rgb(palette.fg3))
                    .child("프로젝트를 등록하면 첫 작업 입력창에 자동으로 채워집니다."),
            );
            body = body.child(prefill_box);
        }

        body = body.child(
            div()
                .px(px(space::S3U))
                .py(px(space::S2_5U))
                .rounded(px(radius::LG))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::legacy::T11_5))
                .text_color(rgb(palette.fg3))
                .child("프로젝트를 추가해도 실행이 바로 시작되지 않습니다. 저장소만 안전하게 초기화·등록되며, 첫 메시지를 보낼 때 작업이 시작됩니다."),
        );

        if let Some(err_box) = lower_error_box {
            body = body.child(err_box);
        }

        let body_scroll = crate::ui_components::render_block_scroll_viewport(
            "add-project-body",
            &self.body_scroll,
            body,
        );

        card.child(body_scroll).child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_end()
                .gap(px(space::S2U))
                .pt(px(space::S1U))
                .text_size(px(type_scale::legacy::T12))
                .child(
                    div()
                        .id("add-project-cancel")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg2))
                        .cursor_pointer()
                        .on_click(move |_, _, _| on_close_footer())
                        .child("취소"),
                )
                .child(
                    div()
                        .id("add-project-submit")
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S3_5U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::legacy::R6))
                        .bg(action_bg)
                        .text_color(action_fg)
                        .font_weight(FontWeight::SEMIBOLD)
                        .when(can_submit, |d| {
                            d.cursor_pointer().on_click(cx.listener(|this, _, _, cx| {
                                this.submit(cx);
                            }))
                        })
                        .child(submit_label),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_local_folder_paths() {
        assert!(validate_local_folder_path("").is_err());
        assert!(validate_local_folder_path("   ").is_err());
        assert!(validate_local_folder_path("--rebind").is_err());
        assert!(validate_local_folder_path("/tmp/bad\0path").is_err());
        assert_eq!(
            validate_local_folder_path("  /Users/dev/repo  ").unwrap(),
            "/Users/dev/repo"
        );
    }

    #[test]
    fn validates_git_clone_urls() {
        assert!(validate_git_clone_url("").is_err());
        assert!(validate_git_clone_url("   ").is_err());
        assert!(validate_git_clone_url("--upload-pack=evil").is_err());
        assert!(validate_git_clone_url("https://github.com/owner/repo with space").is_err());
        assert!(validate_git_clone_url("ftp://example.com/repo.git").is_err());
        assert!(validate_git_clone_url("just-a-word").is_err());

        assert_eq!(
            validate_git_clone_url("  https://github.com/owner/repo  ").unwrap(),
            "https://github.com/owner/repo"
        );
        assert_eq!(
            validate_git_clone_url("git@github.com:owner/repo.git").unwrap(),
            "git@github.com:owner/repo.git"
        );
        assert_eq!(validate_git_clone_url("owner/repo").unwrap(), "owner/repo");
        assert_eq!(
            validate_git_clone_url("ssh://git@gitlab.example.com/team/app.git").unwrap(),
            "ssh://git@gitlab.example.com/team/app.git"
        );
    }

    #[test]
    fn switches_sources_builds_payload_and_resets() {
        let mut state = AddProjectModalState::default();
        assert_eq!(state.source_tab, AddProjectTab::LocalFolder);
        assert_eq!(state.active_field, AddProjectField::LocalPath);
        assert!(!state.is_valid());
        assert!(state.build_source().is_err());

        state.set_local_folder_path("/Users/dev/agentflow-desk");
        assert!(state.is_valid());
        assert_eq!(
            state.build_source().unwrap(),
            AddProjectSource::LocalFolder("/Users/dev/agentflow-desk".to_string())
        );

        state.switch_tab(AddProjectTab::GitClone);
        assert_eq!(state.source_tab, AddProjectTab::GitClone);
        assert_eq!(state.active_field, AddProjectField::GitUrl);
        assert!(!state.is_valid());
        state
            .url_composer
            .replace_text_in_range(None, "https://github.com/agentflow/desk");
        assert!(state.is_valid());
        assert_eq!(
            state.build_source().unwrap(),
            AddProjectSource::GitClone("https://github.com/agentflow/desk".to_string())
        );

        state.set_validation_error_for_field("clone failed".to_string(), AddProjectField::GitUrl);
        state.submitting = true;
        state.reset();
        assert_eq!(state.source_tab, AddProjectTab::LocalFolder);
        assert_eq!(state.active_field, AddProjectField::LocalPath);
        assert_eq!(state.path_composer.text(), "");
        assert_eq!(state.url_composer.text(), "");
        assert!(!state.submitting);
        assert!(!state.cleaning_v1);
        assert!(state.error.is_none());
        assert!(!state.show_raw_details);
    }

    #[test]
    fn v1_refusal_state_gates_cleanup_and_keeps_diagnostics_collapsed() {
        use desk_protocol::{AfOperationResult, af_ops::classify_project_add_op};

        let stderr = [
            "af install: v1 registration: .claude/settings.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
            "af install: v1 registration: .Codex/hooks.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
            "af install: v1 registration: .codex/hooks.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
            "af: v1 registrations are present — nothing was written",
        ]
        .join("\n");
        let failure = classify_project_add_op(
            AfOperationResult {
                code: 2,
                stderr,
                ..Default::default()
            },
            "/Users/dev/ai_bot_trading",
        )
        .unwrap_err();

        let mut state = AddProjectModalState::default();
        state.set_error(Some(*failure));
        assert!(!state.show_raw_details);
        assert_eq!(
            state.can_cleanup_v1_path(),
            Some("/Users/dev/ai_bot_trading")
        );
        assert_eq!(
            state.build_v1_cleanup_source(),
            Some(AddProjectSource::CleanupV1AndAdd(
                "/Users/dev/ai_bot_trading".to_string()
            ))
        );

        state.toggle_raw_details();
        assert!(state.show_raw_details);
        state.toggle_raw_details();
        assert!(!state.show_raw_details);

        state.set_local_folder_path("/Users/dev/other-repo");
        assert!(state.error.is_none());
        assert!(state.can_cleanup_v1_path().is_none());
        assert!(!state.show_raw_details);

        let inexact = classify_project_add_op(
            AfOperationResult {
                code: 2,
                stderr: "af install: v1 registration: .claude/settings.json Stop: '/other/.agent-flow/bin/agent-flow-hook' '/other/.agent-flow/scripts/hooks/show-phase-status.sh' (not an exact v1 registration of this checkout — remove it yourself)\naf: v1 registrations are present".to_string(),
                ..Default::default()
            },
            "/Users/dev/ai_bot_trading",
        )
        .unwrap_err();
        state.set_error(Some(*inexact));
        assert!(state.can_cleanup_v1_path().is_none());
        assert!(state.build_v1_cleanup_source().is_none());
    }

    #[test]
    fn room_prefill_summary_and_starter_prompt_survive_until_reset() {
        let mut state = AddProjectModalState::default();
        state.set_room_prefill(
            Some("  결제 리팩터링 요약  ".to_string()),
            Some("  초기 구현을 시작해 주세요.  ".to_string()),
        );
        assert_eq!(state.prefill_summary.as_deref(), Some("결제 리팩터링 요약"));
        assert_eq!(
            state.prefill_starter_prompt.as_deref(),
            Some("초기 구현을 시작해 주세요.")
        );
        state.reset();
        assert!(state.prefill_summary.is_none());
        assert!(state.prefill_starter_prompt.is_none());
    }

    #[test]
    fn expands_owner_repo_shorthand_and_rejects_empty_git_tail() {
        assert!(validate_git_clone_url("owner/.git").is_err());
        assert!(validate_git_clone_url("owner/..git").is_err());
        assert!(expand_git_clone_url("owner/.git").is_err());
        assert_eq!(
            expand_git_clone_url("  owner/repo  ").unwrap(),
            "https://github.com/owner/repo.git"
        );
        assert_eq!(
            expand_git_clone_url("owner/repo.git").unwrap(),
            "https://github.com/owner/repo.git"
        );
        assert_eq!(
            expand_git_clone_url("file:///tmp/bare.git").unwrap(),
            "file:///tmp/bare.git"
        );

        let mut state = AddProjectModalState::default();
        state.switch_tab(AddProjectTab::GitClone);
        state
            .url_composer
            .replace_text_in_range(None, "  agentflow/desk  ");
        assert!(state.is_valid());
        assert_eq!(
            state.build_source().unwrap(),
            AddProjectSource::GitClone("https://github.com/agentflow/desk.git".to_string())
        );
    }

    #[test]
    fn empty_project_name_preserves_input_on_error_and_resets_cleanly() {
        let mut state = AddProjectModalState::default();
        state.focus_empty_name();
        assert_eq!(state.active_field, AddProjectField::EmptyName);
        assert!(!state.is_empty_name_valid());
        assert!(state.build_empty_source().is_err());

        state
            .empty_name_composer
            .replace_text_in_range(None, "  새 빈 프로젝트  ");
        assert!(state.is_empty_name_valid());
        assert_eq!(
            state.build_empty_source().unwrap(),
            AddProjectSource::EmptyProject {
                name: "새 빈 프로젝트".to_string(),
                parent_dir: None,
                project_mode: None,
            }
        );

        state.submitting = true;
        state.creating_empty = true;
        state.set_error(Some(ProjectAddFailure {
            summary_ko: "같은 이름의 폴더가 이미 있어요.".to_string(),
            guidance_ko: Some("서버 안내 문구".to_string()),
            raw_detail: None,
            v1_registration: None,
            retry_path: None,
        }));
        assert!(!state.submitting);
        assert!(!state.creating_empty);
        assert_eq!(state.empty_name_composer.text(), "  새 빈 프로젝트  ");
        assert_eq!(
            state
                .error
                .as_ref()
                .and_then(|err| err.guidance_ko.as_deref()),
            Some("서버 안내 문구")
        );

        state.reset();
        assert_eq!(state.empty_name_composer.text(), "");
        assert_eq!(state.active_field, AddProjectField::LocalPath);
        assert!(state.error.is_none());
        assert!(state.error_field.is_none());
    }

    #[test]
    fn request_seq_and_connection_gen_ignore_stale_results_and_pin_error_field() {
        let mut state = AddProjectModalState::default();
        let req1 = state.begin_request(AddProjectField::EmptyName, true, false);
        state.bind_request_connection(req1, 1);
        state.switch_tab(AddProjectTab::GitClone);
        assert_eq!(state.active_field, AddProjectField::EmptyName);

        assert!(!state.accept_result_err(req1, 2, ProjectAddFailure::plain("wrong conn")));
        assert!(state.submitting);
        assert!(state.creating_empty);

        state.invalidate_in_flight();
        assert!(!state.submitting);
        assert!(!state.creating_empty);
        assert!(!state.accept_result_ok(req1, 1));
        assert!(!state.accept_result_err(req1, 1, ProjectAddFailure::plain("stale error")));
        assert!(state.error.is_none());

        let req2 = state.begin_request(AddProjectField::LocalPath, false, false);
        assert_ne!(req2, req1);
        state.bind_request_connection(req2, 2);
        assert!(!state.accept_result_ok(req1, 1));
        assert!(!state.accept_result_err(req1, 1, ProjectAddFailure::plain("stale error")));
        assert!(state.submitting);

        state.active_field = AddProjectField::EmptyName;
        assert!(state.accept_result_err(req2, 2, ProjectAddFailure::plain("local add failed")));
        assert!(!state.submitting);
        assert_eq!(state.active_field, AddProjectField::LocalPath);
        assert_eq!(state.error_field, Some(AddProjectField::LocalPath));

        let seq_before_reset = state.request_seq;
        state.reset();
        assert_ne!(state.request_seq, seq_before_reset);
        assert_eq!(state.in_flight_request_id, None);
        assert_eq!(state.in_flight_connection_gen, None);
        assert_eq!(state.error_field, None);
    }

    #[test]
    fn empty_project_mode_is_gated_by_projects_modes_capability() {
        let mut state = AddProjectModalState::default();
        state
            .empty_name_composer
            .replace_text_in_range(None, "노트");

        state.set_empty_project_mode("general");
        assert_eq!(
            state.build_empty_source().unwrap(),
            AddProjectSource::EmptyProject {
                name: "노트".to_string(),
                parent_dir: None,
                project_mode: None,
            }
        );

        state.set_projects_modes_available(true);
        state.set_empty_project_mode("general");
        assert_eq!(
            state.build_empty_source().unwrap(),
            AddProjectSource::EmptyProject {
                name: "노트".to_string(),
                parent_dir: None,
                project_mode: Some("general".to_string()),
            }
        );

        state.set_projects_modes_available(false);
        assert_eq!(
            state.build_empty_source().unwrap(),
            AddProjectSource::EmptyProject {
                name: "노트".to_string(),
                parent_dir: None,
                project_mode: None,
            }
        );
    }
}
