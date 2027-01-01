use std::ops::Range;
use std::sync::Arc;

use desk_protocol::orchestration::{
    SwarmBatchDetail, SwarmBatchReviseRequest, SwarmBatchReviseSliceRequest,
};
use gpui::{
    App, Bounds, Context, Element, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, GlobalElementId, InspectorElementId, InteractiveElement, KeyDownEvent,
    LayoutId, ParentElement, Pixels, Render, SharedString, Style, Styled, UTF16Selection, Window,
    div, prelude::*, px, rgb, rgba,
};

use crate::composer::ComposerBuffer;
use crate::theme::{
    MONO_FONT_FAMILY, ThemeMode, ThemePalette, danger_pill_colors, is_primary_shortcut_modifier,
    primary_action_style, radius, space, type_scale,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReviseFieldKind {
    Task,
    Paths,
    Command,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ReviseFieldFocus {
    slice_index: usize,
    kind: ReviseFieldKind,
}

pub struct SwarmReviseSliceDraft {
    pub slice_ref: String,
    pub provider: String,
    pub model: String,
    pub effort: Option<String>,
    pub composition: Option<String>,
    pub checked: bool,
    pub task: ComposerBuffer,
    pub paths: ComposerBuffer,
    pub command: ComposerBuffer,
}

impl SwarmReviseSliceDraft {
    fn from_slice(slice: &desk_protocol::orchestration::SwarmBatchSliceDetail) -> Self {
        let mut task = ComposerBuffer::new();
        let initial_task = slice.task.as_deref().unwrap_or("");
        if !initial_task.is_empty() {
            task.replace_text_in_range(None, initial_task);
        }
        let mut paths = ComposerBuffer::new();
        let joined_paths = slice.owned_paths.join("\n");
        if !joined_paths.is_empty() {
            paths.replace_text_in_range(None, &joined_paths);
        }
        let mut command = ComposerBuffer::new();
        if !slice.acceptance_command.is_empty() {
            command.replace_text_in_range(None, &slice.acceptance_command);
        }
        let checked = !slice.owned_paths.is_empty() || !slice.acceptance_command.is_empty();
        Self {
            slice_ref: slice.slice_ref.clone(),
            provider: slice.provider.clone(),
            model: slice.model.clone(),
            effort: slice.effort.clone(),
            composition: slice.composition.as_ref().map(|c| c.selector.clone()),
            checked,
            task,
            paths,
            command,
        }
    }

    fn path_lines(&self) -> Vec<String> {
        self.paths
            .text()
            .lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(ToString::to_string)
            .collect()
    }

    fn is_complete(&self) -> bool {
        let task = self.task.text().trim();
        if task.is_empty() || task.starts_with('-') {
            return false;
        }
        if self.checked {
            return !self.path_lines().is_empty() && !self.command.text().trim().is_empty();
        }
        true
    }

    fn to_request_slice(&self) -> SwarmBatchReviseSliceRequest {
        SwarmBatchReviseSliceRequest {
            slice_ref: self.slice_ref.clone(),
            task: self.task.text().trim().to_string(),
            owned_paths: if self.checked {
                self.path_lines()
            } else {
                Vec::new()
            },
            acceptance_command: if self.checked {
                self.command.text().trim().to_string()
            } else {
                String::new()
            },
            provider: self.provider.clone(),
            model: self.model.clone(),
            effort: self.effort.clone(),
            composition: self.composition.clone(),
        }
    }
}

pub type SwarmReviseSaveCallback =
    Arc<dyn Fn(String, String, SwarmBatchReviseRequest, u64) + Send + Sync>;

struct ReviseInputHost {
    entity: Entity<SwarmReviseEditor>,
    focus_handle: FocusHandle,
}

impl IntoElement for ReviseInputHost {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl Element for ReviseInputHost {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<gpui::ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        (window.request_layout(Style::default(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        _bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Self::PrepaintState {
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        _prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        window.handle_input(
            &self.focus_handle,
            ElementInputHandler::new(bounds, self.entity.clone()),
            cx,
        );
    }
}

pub struct SwarmReviseEditor {
    pub focus_handle: FocusHandle,
    theme_mode: ThemeMode,
    project_id: Option<String>,
    batch_id: Option<String>,
    generation: u64,
    plan_sha: String,
    base_oid: Option<String>,
    slices: Vec<SwarmReviseSliceDraft>,
    focus: Option<ReviseFieldFocus>,
    pending_focus: bool,
    error: Option<String>,
    submitting: bool,
    on_save: SwarmReviseSaveCallback,
    on_cancel: Arc<dyn Fn() + Send + Sync>,
}

impl SwarmReviseEditor {
    pub fn new(
        cx: &mut Context<Self>,
        on_save: SwarmReviseSaveCallback,
        on_cancel: Arc<dyn Fn() + Send + Sync>,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            project_id: None,
            batch_id: None,
            generation: 0,
            plan_sha: String::new(),
            base_oid: None,
            slices: Vec::new(),
            focus: None,
            pending_focus: false,
            error: None,
            submitting: false,
            on_save,
            on_cancel,
        }
    }

    pub fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        if self.theme_mode != mode {
            self.theme_mode = mode;
            cx.notify();
        }
    }

    pub fn open_for_batch(
        &mut self,
        project_id: String,
        batch: &SwarmBatchDetail,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        self.project_id = Some(project_id);
        self.batch_id = Some(batch.batch_id.clone());
        self.generation = generation;
        self.plan_sha = batch.plan_sha.clone();
        self.base_oid = Some(batch.base_oid.clone()).filter(|s| !s.trim().is_empty());
        self.slices = batch
            .slices
            .iter()
            .map(SwarmReviseSliceDraft::from_slice)
            .collect();
        self.focus = (!self.slices.is_empty()).then_some(ReviseFieldFocus {
            slice_index: 0,
            kind: ReviseFieldKind::Task,
        });
        self.pending_focus = !self.slices.is_empty();
        self.error = None;
        self.submitting = false;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.project_id = None;
        self.batch_id = None;
        self.generation = 0;
        self.slices.clear();
        self.focus = None;
        self.pending_focus = false;
        self.error = None;
        self.submitting = false;
        cx.notify();
    }

    pub fn close_if_project_changed(
        &mut self,
        active_project: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if self.is_open() && self.project_id.as_deref() != active_project {
            self.close(cx);
        }
    }

    pub fn is_open(&self) -> bool {
        self.batch_id.is_some()
    }

    pub fn set_submit_error(&mut self, msg: String, cx: &mut Context<Self>) {
        self.submitting = false;
        self.error = Some(msg);
        cx.notify();
    }

    pub fn finish_submit(
        &mut self,
        project_id: &str,
        batch_id: &str,
        generation: u64,
        result: Result<(), String>,
        cx: &mut Context<Self>,
    ) {
        if self.project_id.as_deref() != Some(project_id)
            || self.batch_id.as_deref() != Some(batch_id)
            || self.generation != generation
        {
            return;
        }
        self.submitting = false;
        match result {
            Ok(()) => self.close(cx),
            Err(err) => {
                self.error = Some(err);
                cx.notify();
            }
        }
    }

    pub fn can_submit(&self) -> bool {
        !self.submitting
            && !self.slices.is_empty()
            && self.slices.iter().all(SwarmReviseSliceDraft::is_complete)
    }

    pub fn build_request(&self) -> Option<(String, String, SwarmBatchReviseRequest)> {
        if !self.can_submit() {
            return None;
        }
        Some((
            self.project_id.clone()?,
            self.batch_id.clone()?,
            SwarmBatchReviseRequest {
                plan_sha: self.plan_sha.clone(),
                base_oid: self.base_oid.clone(),
                slices: self
                    .slices
                    .iter()
                    .map(SwarmReviseSliceDraft::to_request_slice)
                    .collect(),
            },
        ))
    }

    fn all_fields(&self) -> Vec<ReviseFieldFocus> {
        let mut out = Vec::new();
        for (ix, slice) in self.slices.iter().enumerate() {
            out.push(ReviseFieldFocus {
                slice_index: ix,
                kind: ReviseFieldKind::Task,
            });
            if slice.checked {
                out.push(ReviseFieldFocus {
                    slice_index: ix,
                    kind: ReviseFieldKind::Paths,
                });
                out.push(ReviseFieldFocus {
                    slice_index: ix,
                    kind: ReviseFieldKind::Command,
                });
            }
        }
        out
    }

    fn step_focus(&mut self, reverse: bool) {
        let fields = self.all_fields();
        if fields.is_empty() {
            return;
        }
        let next_ix = match self
            .focus
            .as_ref()
            .and_then(|f| fields.iter().position(|cand| cand == f))
        {
            Some(ix) if reverse => (ix + fields.len() - 1) % fields.len(),
            Some(ix) => (ix + 1) % fields.len(),
            None => 0,
        };
        self.focus = Some(fields[next_ix].clone());
    }

    fn active_buffer(&self) -> Option<&ComposerBuffer> {
        let focus = self.focus.as_ref()?;
        let slice = self.slices.get(focus.slice_index)?;
        Some(match focus.kind {
            ReviseFieldKind::Task => &slice.task,
            ReviseFieldKind::Paths => &slice.paths,
            ReviseFieldKind::Command => &slice.command,
        })
    }

    fn active_buffer_mut(&mut self) -> Option<&mut ComposerBuffer> {
        let focus = self.focus.as_ref()?;
        let slice = self.slices.get_mut(focus.slice_index)?;
        Some(match focus.kind {
            ReviseFieldKind::Task => &mut slice.task,
            ReviseFieldKind::Paths => &mut slice.paths,
            ReviseFieldKind::Command => &mut slice.command,
        })
    }

    fn apply_paste_text(&mut self, text: &str) {
        let single_line = matches!(
            self.focus.as_ref().map(|f| f.kind),
            Some(ReviseFieldKind::Command)
        );
        if let Some(buf) = self.active_buffer_mut() {
            if single_line {
                buf.replace_text_in_range(None, &text.replace('\n', " "));
            } else {
                buf.replace_text_in_range(None, text);
            }
        }
    }

    fn apply_key_action(&mut self, key: &str, shift: bool) -> bool {
        let is_command = matches!(
            self.focus.as_ref().map(|f| f.kind),
            Some(ReviseFieldKind::Command)
        );
        if self
            .active_buffer()
            .is_some_and(ComposerBuffer::is_composing)
        {
            return false;
        }
        match key {
            "tab" => {
                self.step_focus(shift);
                true
            }
            "backspace" => self
                .active_buffer_mut()
                .is_some_and(ComposerBuffer::backspace),
            "delete" => self.active_buffer_mut().is_some_and(ComposerBuffer::delete),
            "left" => {
                if let Some(buf) = self.active_buffer_mut() {
                    buf.move_left_with_select(shift);
                    return true;
                }
                false
            }
            "right" => {
                if let Some(buf) = self.active_buffer_mut() {
                    buf.move_right_with_select(shift);
                    return true;
                }
                false
            }
            "home" => {
                if let Some(buf) = self.active_buffer_mut() {
                    buf.move_home_with_select(shift);
                    return true;
                }
                false
            }
            "end" => {
                if let Some(buf) = self.active_buffer_mut() {
                    buf.move_end_with_select(shift);
                    return true;
                }
                false
            }
            "enter" if !is_command => {
                if let Some(buf) = self.active_buffer_mut() {
                    buf.insert_newline();
                    return true;
                }
                false
            }
            _ => false,
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ks = &event.keystroke;
        if is_primary_shortcut_modifier(&ks.modifiers) {
            match ks.key.as_str() {
                "v" => {
                    if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                        self.apply_paste_text(&text);
                        cx.stop_propagation();
                        cx.notify();
                    }
                }
                "enter" => {
                    self.submit(cx);
                    cx.stop_propagation();
                }
                _ => {}
            }
            return;
        }
        if ks.key == "escape" {
            if self
                .active_buffer()
                .is_some_and(ComposerBuffer::is_composing)
            {
                cx.stop_propagation();
                return;
            }
            let cancel_cb = Arc::clone(&self.on_cancel);
            self.close(cx);
            cancel_cb();
            cx.stop_propagation();
            return;
        }
        if ks.key == "enter"
            && matches!(
                self.focus.as_ref().map(|f| f.kind),
                Some(ReviseFieldKind::Command)
            )
        {
            if !self
                .active_buffer()
                .is_some_and(ComposerBuffer::is_composing)
            {
                self.submit(cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.apply_key_action(ks.key.as_str(), ks.modifiers.shift) {
            cx.stop_propagation();
            cx.notify();
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.submitting {
            return;
        }
        let Some((pid, bid, req)) = self.build_request() else {
            self.error = Some("모든 조각의 작업 설명과 검증 정보를 입력해 주세요.".to_string());
            cx.notify();
            return;
        };
        self.submitting = true;
        self.error = None;
        (self.on_save)(pid, bid, req, self.generation);
        cx.notify();
    }

    pub fn render_panel(
        &self,
        palette: &'static ThemePalette,
        cx: &mut Context<Self>,
    ) -> gpui::Stateful<gpui::Div> {
        let mut root = div()
            .id("swarm-batch-revise-form")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .w_full()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(ReviseInputHost {
                entity: cx.entity(),
                focus_handle: self.focus_handle.clone(),
            })
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child("병렬 계획 수정 (승인 전)"),
            );

        for (ix, slice) in self.slices.iter().enumerate() {
            let task_focused = self.focus.as_ref()
                == Some(&ReviseFieldFocus {
                    slice_index: ix,
                    kind: ReviseFieldKind::Task,
                });
            let paths_focused = self.focus.as_ref()
                == Some(&ReviseFieldFocus {
                    slice_index: ix,
                    kind: ReviseFieldKind::Paths,
                });
            let cmd_focused = self.focus.as_ref()
                == Some(&ReviseFieldFocus {
                    slice_index: ix,
                    kind: ReviseFieldKind::Command,
                });

            let mut card = div()
                .w_full()
                .p(px(space::S2_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg2))
                        .child(slice.slice_ref.clone()),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS3))
                        .text_color(rgb(palette.fg3))
                        .child("작업 설명"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("swarm-revise-task-{ix}")))
                        .w_full()
                        .px(px(space::S2U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.surface_card))
                        .border_1()
                        .border_color(if task_focused {
                            palette.active_border()
                        } else {
                            rgba(palette.line)
                        })
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .cursor_text()
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.focus = Some(ReviseFieldFocus {
                                slice_index: ix,
                                kind: ReviseFieldKind::Task,
                            });
                            this.focus_handle.focus(window);
                            cx.notify();
                        }))
                        .child(if slice.task.text().is_empty() {
                            "작업 내용을 입력하세요…".to_string()
                        } else {
                            slice.task.text().to_string()
                        }),
                );

            if slice.checked {
                card = card
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child("소유 경로 (줄바꿈 구분)"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("swarm-revise-paths-{ix}")))
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(if paths_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg))
                            .cursor_text()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus = Some(ReviseFieldFocus {
                                    slice_index: ix,
                                    kind: ReviseFieldKind::Paths,
                                });
                                this.focus_handle.focus(window);
                                cx.notify();
                            }))
                            .child(if slice.paths.text().is_empty() {
                                "src/lib.rs".to_string()
                            } else {
                                slice.paths.text().to_string()
                            }),
                    )
                    .child(
                        div()
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg3))
                            .child("수락 명령"),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("swarm-revise-command-{ix}")))
                            .w_full()
                            .px(px(space::S2U))
                            .py(px(space::S1_5U))
                            .rounded(px(radius::SM))
                            .bg(rgb(palette.surface_card))
                            .border_1()
                            .border_color(if cmd_focused {
                                palette.active_border()
                            } else {
                                rgba(palette.line)
                            })
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS3))
                            .text_color(rgb(palette.fg))
                            .cursor_text()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.focus = Some(ReviseFieldFocus {
                                    slice_index: ix,
                                    kind: ReviseFieldKind::Command,
                                });
                                this.focus_handle.focus(window);
                                cx.notify();
                            }))
                            .child(if slice.command.text().is_empty() {
                                "cargo test".to_string()
                            } else {
                                slice.command.text().to_string()
                            }),
                    );
            }
            root = root.child(card);
        }

        if let Some(err) = self.error.as_deref() {
            let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
            root = root.child(
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(danger_bg)
                    .border_1()
                    .border_color(danger_border)
                    .text_size(px(type_scale::XS2))
                    .text_color(danger_fg)
                    .child(err.to_string()),
            );
        }

        let (save_bg, save_fg) = primary_action_style(palette, self.can_submit());
        let cancel_cb = Arc::clone(&self.on_cancel);
        root.child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .id("swarm-batch-revise-save")
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(save_bg)
                        .text_color(save_fg)
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| this.submit(cx)))
                        .child(if self.submitting {
                            "저장 중…"
                        } else {
                            "수정 저장"
                        }),
                )
                .child(
                    div()
                        .id("swarm-batch-revise-cancel")
                        .px(px(space::S3U))
                        .py(px(space::S1_5U))
                        .rounded(px(radius::SM))
                        .bg(rgb(palette.s2))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg2))
                        .text_size(px(type_scale::XS2))
                        .cursor_pointer()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.close(cx);
                            cancel_cb();
                        }))
                        .child("취소"),
                ),
        )
    }
}

impl Focusable for SwarmReviseEditor {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for SwarmReviseEditor {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.active_buffer()?
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let buf = self.active_buffer()?;
        Some(UTF16Selection {
            range: buf.selected_text_range_utf16(),
            reversed: buf.is_selection_reversed(),
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.active_buffer()?.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(buf) = self.active_buffer_mut() {
            buf.unmark_text();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.apply_paste_text_with_range(range_utf16, text);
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
        let single_line = matches!(
            self.focus.as_ref().map(|f| f.kind),
            Some(ReviseFieldKind::Command)
        );
        if let Some(buf) = self.active_buffer_mut() {
            if single_line {
                buf.replace_and_mark_text_in_range(
                    range_utf16,
                    &new_text.replace('\n', " "),
                    new_selected_range,
                );
            } else {
                buf.replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
            }
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        Some(bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl SwarmReviseEditor {
    fn apply_paste_text_with_range(&mut self, range_utf16: Option<Range<usize>>, text: &str) {
        let single_line = matches!(
            self.focus.as_ref().map(|f| f.kind),
            Some(ReviseFieldKind::Command)
        );
        if let Some(buf) = self.active_buffer_mut() {
            if single_line {
                buf.replace_text_in_range(range_utf16, &text.replace('\n', " "));
            } else {
                buf.replace_text_in_range(range_utf16, text);
            }
        }
    }
}

impl Render for SwarmReviseEditor {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.is_open() {
            return div().into_any_element();
        }
        if self.pending_focus {
            self.pending_focus = false;
            self.focus_handle.focus(window);
        }
        let palette = ThemePalette::for_mode(self.theme_mode);
        self.render_panel(palette, cx).into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::orchestration::SwarmBatchSliceDetail;

    fn sample_batch(batch_id: &str) -> SwarmBatchDetail {
        serde_json::from_value(serde_json::json!({
            "batchId": batch_id,
            "state": "proposed",
            "planSha": "abcdef0123456789",
            "baseOid": "0123456789abcdef",
            "slices": [
                {
                    "ref": "s1",
                    "task": "First task",
                    "ownedPaths": ["src/a.rs"],
                    "acceptanceCommand": "cargo test -p a",
                    "provider": "provider-a",
                    "model": "model-1"
                },
                {
                    "ref": "s2",
                    "task": "Second task",
                    "ownedPaths": ["src/b.rs"],
                    "acceptanceCommand": "cargo test -p b",
                    "provider": "provider-a",
                    "model": "model-1"
                }
            ]
        }))
        .expect("batch")
    }

    #[test]
    fn revise_draft_supports_typing_backspace_paste_newline_and_stale_guard() {
        let slice: SwarmBatchSliceDetail = serde_json::from_value(serde_json::json!({
            "ref": "s1",
            "task": "Init",
            "ownedPaths": ["src/a.rs"],
            "acceptanceCommand": "cargo test",
            "provider": "provider-a",
            "model": "model-1"
        }))
        .expect("slice");
        let mut s1 = SwarmReviseSliceDraft::from_slice(&slice);
        assert!(s1.is_complete());
        assert!(s1.task.backspace());
        s1.task.replace_text_in_range(None, "!");
        assert_eq!(s1.task.text(), "Ini!");
        s1.task.insert_newline();
        s1.task.replace_text_in_range(None, "line2");
        assert_eq!(s1.task.text(), "Ini!\nline2");

        let batch = sample_batch("b1");
        let slices: Vec<SwarmReviseSliceDraft> = batch
            .slices
            .iter()
            .map(SwarmReviseSliceDraft::from_slice)
            .collect();
        assert_eq!(slices.len(), 2);
        assert!(slices.iter().all(SwarmReviseSliceDraft::is_complete));
        assert_eq!(slices[0].to_request_slice().slice_ref, "s1");

        let mut cmd = slices[0].command.clone();
        cmd.replace_text_in_range(None, &" --nocapture\n--exact".replace('\n', " "));
        assert!(!cmd.text().contains('\n'));
    }

    #[test]
    fn revise_state_locks_in_flight_and_marks_mismatched_project_stale() {
        use crate::swarm_batches::{
            SwarmActionGuardInput, SwarmBatchesState, SwarmReviseFinishOutcome,
        };
        let mut state = SwarmBatchesState::default();
        let guard = SwarmActionGuardInput {
            connected: true,
            host_mode: desk_protocol::HostMode::Normal,
            can_start_work: true,
            bots_estop: false,
        };
        let _ = state.select_project(Some("proj-1".to_string()));
        let generation = state.project_generation();
        let epoch = state.sync_epoch("proj-1");
        let list = desk_protocol::orchestration::SwarmBatchListResponse {
            batches: vec![sample_batch("b1")],
        };
        state.apply_list_result("proj-1", generation, epoch, Ok(list));
        state
            .begin_submit_revise("proj-1", "b1", generation, guard)
            .expect("lock");
        assert!(
            state
                .begin_submit_revise("proj-1", "b1", generation, guard)
                .is_err()
        );
        let stale = state.finish_revise(
            "proj-other",
            "b1",
            generation,
            Ok(desk_protocol::orchestration::SwarmBatchReviseResponse {
                batch_id: "b1".to_string(),
                plan_sha: "deadbeef12345678".to_string(),
                previous_plan_sha: "abcdef0123456789".to_string(),
                state: "proposed".to_string(),
                base_oid: None,
                slices: Vec::new(),
            }),
        );
        assert!(matches!(stale, SwarmReviseFinishOutcome::Stale));
        let applied = state.finish_revise(
            "proj-1",
            "b1",
            generation,
            Ok(desk_protocol::orchestration::SwarmBatchReviseResponse {
                batch_id: "b1".to_string(),
                plan_sha: "deadbeef12345678".to_string(),
                previous_plan_sha: "abcdef0123456789".to_string(),
                state: "proposed".to_string(),
                base_oid: None,
                slices: Vec::new(),
            }),
        );
        assert!(matches!(applied, SwarmReviseFinishOutcome::Applied(_)));
    }
}
