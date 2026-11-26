use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, SharedString, Styled, TextRun, UTF16Selection,
    UnderlineStyle, Window, actions, div, prelude::*, px, rgb, size,
};

use crate::composer::ComposerBuffer;

actions!(desk_new_session, [NewSessionPaste]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOption {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewSessionSubmit {
    pub project_id: Option<String>,
    pub provider: Option<String>,
    pub create_worktree: bool,
    pub text: String,
}

#[derive(Debug, Clone, Default)]
pub struct NewSessionState {
    pub projects: Vec<ProjectOption>,
    pub project_index: usize,
    pub providers: Vec<String>,
    pub provider_index: usize,
    pub create_worktree: bool,
    pub composer: ComposerBuffer,
    pub submitting: bool,
    pub error_message: Option<String>,
}

impl NewSessionState {
    pub fn sync_options(&mut self, projects: Vec<ProjectOption>, providers: Vec<String>) {
        self.projects = projects;
        if self.project_index >= self.projects.len() {
            self.project_index = 0;
        }
        let mut all_providers = vec!["auto".to_string()];
        for p in providers {
            if !all_providers.contains(&p) {
                all_providers.push(p);
            }
        }
        self.providers = all_providers;
        if self.provider_index >= self.providers.len() {
            self.provider_index = 0;
        }
    }

    pub fn cycle_project(&mut self) {
        if !self.projects.is_empty() {
            self.project_index = (self.project_index + 1) % self.projects.len();
        }
    }

    pub fn cycle_provider(&mut self) {
        if !self.providers.is_empty() {
            self.provider_index = (self.provider_index + 1) % self.providers.len();
        }
    }

    pub fn selected_project(&self) -> Option<&ProjectOption> {
        self.projects.get(self.project_index)
    }

    pub fn selected_provider_label(&self) -> &str {
        self.providers
            .get(self.provider_index)
            .map(String::as_str)
            .unwrap_or("auto")
    }

    pub fn build_submit(&mut self) -> Option<NewSessionSubmit> {
        let text = self.composer.take_for_send()?;
        let provider = self
            .providers
            .get(self.provider_index)
            .filter(|p| p.as_str() != "auto")
            .cloned();
        Some(NewSessionSubmit {
            project_id: self.selected_project().map(|p| p.id.clone()),
            provider,
            create_worktree: self.create_worktree,
            text,
        })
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
    pub state: NewSessionState,
    input_bounds: Option<Bounds<Pixels>>,
    on_submit: SubmitSessionHandler,
    on_close: CloseModalHandler,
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
            state,
            input_bounds: None,
            on_submit,
            on_close,
        }
    }

    fn submit(&mut self, cx: &mut Context<Self>) {
        if self.state.submitting {
            return;
        }
        if let Some(payload) = self.state.build_submit() {
            self.state.submitting = true;
            self.state.error_message = None;
            (self.on_submit)(payload);
            cx.notify();
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Printable text (ASCII, Space, Korean IME) must flow solely through
        // `EntityInputHandler`; forwarding `key_char` here breaks Hangul composition.
        let ks = &event.keystroke;
        if ks.modifiers.platform {
            return;
        }
        match ks.key.as_str() {
            "escape" => {
                self.state.composer.unmark_text();
                (self.on_close)();
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                if ks.modifiers.shift {
                    self.state.composer.insert_newline();
                } else {
                    self.submit(cx);
                }
                cx.stop_propagation();
                cx.notify();
            }
            "backspace" => {
                if self.state.composer.backspace() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "delete" => {
                if self.state.composer.delete() {
                    cx.stop_propagation();
                    cx.notify();
                }
            }
            "left" => {
                self.state.composer.move_left();
                cx.stop_propagation();
                cx.notify();
            }
            "right" => {
                self.state.composer.move_right();
                cx.stop_propagation();
                cx.notify();
            }
            "home" => {
                self.state.composer.move_home();
                cx.stop_propagation();
                cx.notify();
            }
            "end" => {
                self.state.composer.move_end();
                cx.stop_propagation();
                cx.notify();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &NewSessionPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
            self.state.composer.replace_text_in_range(None, &text);
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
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
            .composer
            .replace_and_mark_text_in_range(range_utf16, new_text, new_selected_range);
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
        Some(Bounds::new(
            gpui::point(base.left() + px(8.0), base.top() + px(8.0)),
            size(px(12.0), px(20.0)),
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
        style.size.height = px(48.0).into();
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
        self.modal.update(cx, |m, _| {
            m.input_bounds = Some(bounds);
        });
        let single_line = self.text.replace('\n', " ↵ ");
        let display: SharedString = if single_line.is_empty() {
            "Prompt for new session (Enter to start, Shift+Enter newline, Esc cancel)...".into()
        } else {
            single_line.clone().into()
        };
        let color = if single_line.is_empty() {
            rgb(0x636e7b).into()
        } else {
            rgb(0xe6ebf2).into()
        };
        let font = gpui::font(".SystemUIFont");
        let runs = if !self.text.is_empty()
            && let Some(marked) = &self.marked
        {
            let m_start = map_newline_offset(&self.text, marked.start);
            let m_end = map_newline_offset(&self.text, marked.end);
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
                    color: rgb(0xf0f6fc).into(),
                    background_color: Some(rgb(0x233044).into()),
                    underline: Some(UnderlineStyle {
                        color: Some(rgb(0x67b8ff).into()),
                        thickness: px(2.0),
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
        Some(
            window
                .text_system()
                .shape_line(display, px(13.0), &runs, None),
        )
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
            let origin = gpui::point(bounds.left() + px(8.0), bounds.top() + px(12.0));
            let _ = line.paint(origin, px(20.0), window, cx);
            if self.focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    map_newline_offset(&self.text, self.selected.end)
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(2.0), px(18.0))),
                    rgb(0x67b8ff),
                ));
            }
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
        let project_label = self
            .state
            .selected_project()
            .map(|p| p.name.clone())
            .unwrap_or_else(|| "default home".to_string());
        let provider_label = self.state.selected_provider_label().to_string();
        let worktree_label = if self.state.create_worktree {
            "Worktree: ON"
        } else {
            "Worktree: OFF"
        };
        let submitting = self.state.submitting;
        let on_close = self.on_close.clone();

        let mut card = div()
            .id("new-session-modal")
            .key_context("NewSessionModal")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .w(px(620.0))
            .rounded_md()
            .bg(rgb(0x161b22))
            .border_1()
            .border_color(rgb(0x539bf5))
            .p_4()
            .flex()
            .flex_col()
            .gap_3()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xf0f6fc))
                            .child("New Session (Cmd+N)"),
                    )
                    .child(
                        div()
                            .id("new-session-close")
                            .px_2()
                            .py_0p5()
                            .rounded_sm()
                            .bg(rgb(0x21262d))
                            .text_xs()
                            .text_color(rgb(0xc9d1d9))
                            .cursor_pointer()
                            .on_click(move |_, _, _| on_close())
                            .child("Esc"),
                    ),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .text_xs()
                    .child(
                        div()
                            .id("cycle-project-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(0x21262d))
                            .hover(|s| s.bg(rgb(0x30363d)))
                            .text_color(rgb(0xe6ebf2))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.cycle_project();
                                cx.notify();
                            }))
                            .child(format!("Project: {project_label}")),
                    )
                    .child(
                        div()
                            .id("cycle-provider-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(rgb(0x21262d))
                            .hover(|s| s.bg(rgb(0x30363d)))
                            .text_color(rgb(0x79c0ff))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.cycle_provider();
                                cx.notify();
                            }))
                            .child(format!("Provider: {provider_label}")),
                    )
                    .child(
                        div()
                            .id("toggle-worktree-btn")
                            .px_2p5()
                            .py_1()
                            .rounded_sm()
                            .bg(if self.state.create_worktree {
                                rgb(0x1f2d3d)
                            } else {
                                rgb(0x21262d)
                            })
                            .text_color(rgb(0xc9d1d9))
                            .cursor_pointer()
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.state.create_worktree = !this.state.create_worktree;
                                cx.notify();
                            }))
                            .child(worktree_label),
                    ),
            )
            .child(
                div()
                    .rounded_sm()
                    .bg(rgb(0x0d1117))
                    .border_1()
                    .border_color(if is_focused {
                        rgb(0x539bf5)
                    } else {
                        rgb(0x30363d)
                    })
                    .child(ModalPromptHook {
                        modal: cx.entity().clone(),
                        text: self.state.composer.text().to_string(),
                        selected: self.state.composer.selected_range(),
                        marked: self.state.composer.marked_range(),
                        focused: is_focused,
                    }),
            );

        if let Some(err) = &self.state.error_message {
            card = card.child(
                div()
                    .px_2p5()
                    .py_1p5()
                    .rounded_sm()
                    .bg(rgb(0x3b181c))
                    .text_xs()
                    .text_color(rgb(0xffb8b1))
                    .child(err.clone()),
            );
        }

        card.child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .text_xs()
                .child(
                    div()
                        .id("new-session-start-btn")
                        .px_3()
                        .py_1p5()
                        .rounded_sm()
                        .bg(if submitting {
                            rgb(0x21262d)
                        } else {
                            rgb(0x238636)
                        })
                        .hover(|s| s.bg(rgb(0x2ea043)))
                        .text_color(rgb(0xffffff))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.submit(cx);
                        }))
                        .child(if submitting { "Starting..." } else { "Start Session" }),
                ),
        )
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
        state.create_worktree = true;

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
        assert!(sub.create_worktree);
        assert_eq!(sub.text, "하\n테스트");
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
}
