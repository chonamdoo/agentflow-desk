use std::ops::Range;
use std::sync::Arc;

use desk_protocol::orchestration::{
    SwarmBatchDetail, SwarmBatchReviseRequest, SwarmBatchReviseSliceRequest,
};
use gpui::{
    App, Context, EntityInputHandler, FocusHandle, Focusable, FontWeight, InteractiveElement,
    ParentElement, Render, SharedString, Styled, UTF16Selection, Window, div, prelude::*, px, rgb,
    rgba,
};

use crate::composer::ComposerBuffer;
use crate::theme::{
    MONO_FONT_FAMILY, ThemePalette, danger_pill_colors, primary_action_style, radius, space,
    type_scale,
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

pub struct SwarmReviseEditor {
    pub focus_handle: FocusHandle,
    project_id: Option<String>,
    batch_id: Option<String>,
    generation: u64,
    plan_sha: String,
    base_oid: Option<String>,
    slices: Vec<SwarmReviseSliceDraft>,
    focus: Option<ReviseFieldFocus>,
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
            project_id: None,
            batch_id: None,
            generation: 0,
            plan_sha: String::new(),
            base_oid: None,
            slices: Vec::new(),
            focus: None,
            error: None,
            submitting: false,
            on_save,
            on_cancel,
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
        self.error = None;
        self.submitting = false;
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.project_id = None;
        self.batch_id = None;
        self.slices.clear();
        self.focus = None;
        self.error = None;
        self.submitting = false;
        cx.notify();
    }

    pub fn is_open(&self) -> bool {
        self.batch_id.is_some()
    }

    pub fn finish_submit(&mut self, result: Result<(), String>, cx: &mut Context<Self>) {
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
            && self.slices.len() >= 2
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

    fn submit(&mut self, cx: &mut Context<Self>) {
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
            .w_full()
            .min_w_0()
            .p(px(space::S3U))
            .rounded(px(radius::LG))
            .bg(rgb(palette.surface_card))
            .border_1()
            .border_color(rgba(palette.line2))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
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
                .min_w_0()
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
        if let Some(buf) = self.active_buffer_mut() {
            buf.replace_text_in_range(range_utf16, text);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range: Option<Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(buf) = self.active_buffer_mut() {
            buf.replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        _bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        None
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl Render for SwarmReviseEditor {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
    }
}
