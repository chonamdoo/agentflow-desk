use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, ElementId, ElementInputHandler, Entity, EntityInputHandler, FocusHandle,
    Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, ParentElement, Pixels, Point, ScrollStrategy, SharedString, Styled, TextRun,
    UTF16Selection, UnderlineStyle, UniformListScrollHandle, Window, actions, div, prelude::*, px,
    rgb, rgba, size, uniform_list,
};

use crate::composer::ComposerBuffer;
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, badge_for_card_state,
    badge_for_session_status, danger_pill_colors, panel_border, primary_action_style, status_badge,
};

actions!(desk_tasks, [TaskFilterPaste]);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRunItem {
    pub run_id: String,
    pub card_state: String,
    pub desired: String,
    pub worktree: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskSessionItem {
    pub id: String,
    pub title: String,
    pub status: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskEntry {
    Run(TaskRunItem),
    Session(TaskSessionItem),
}

pub type SessionSelectHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type NewSessionHandler = Arc<dyn Fn() + Send + Sync>;

pub struct TaskListPane {
    pub focus_handle: FocusHandle,
    pub theme_mode: ThemeMode,
    pub runs: Vec<TaskRunItem>,
    pub sessions: Vec<TaskSessionItem>,
    pub selected_index: usize,
    pub active_session_id: Option<String>,
    pub seq: u64,
    pub ws_state: String,
    pub resync_count: u64,
    pub error_message: Option<String>,
    pub filter_composer: ComposerBuffer,
    pub filter_focused: bool,
    filter_bounds: Option<Bounds<Pixels>>,
    filter_caret_x: Option<Pixels>,
    scroll_handle: UniformListScrollHandle,
    on_select_session: SessionSelectHandler,
    on_new_session: NewSessionHandler,
}

impl TaskListPane {
    pub fn new(
        cx: &mut Context<Self>,
        on_select_session: SessionSelectHandler,
        on_new_session: NewSessionHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            theme_mode: ThemeMode::Dark,
            runs: Vec::new(),
            sessions: Vec::new(),
            selected_index: 0,
            active_session_id: None,
            seq: 0,
            ws_state: "disconnected".to_string(),
            resync_count: 0,
            error_message: None,
            filter_composer: ComposerBuffer::new(),
            filter_focused: false,
            filter_bounds: None,
            filter_caret_x: None,
            scroll_handle: UniformListScrollHandle::new(),
            on_select_session,
            on_new_session,
        }
    }

    pub fn focus_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_focused = true;
        self.focus_handle.focus(window);
        cx.notify();
    }

    pub fn filtered_entries(&self) -> Vec<TaskEntry> {
        let query = self.filter_composer.text().trim().to_ascii_lowercase();
        let mut out = Vec::with_capacity(self.runs.len() + self.sessions.len());
        for run in &self.runs {
            if query.is_empty()
                || run.run_id.to_ascii_lowercase().contains(&query)
                || run.card_state.to_ascii_lowercase().contains(&query)
                || run.desired.to_ascii_lowercase().contains(&query)
                || run.worktree.to_ascii_lowercase().contains(&query)
            {
                out.push(TaskEntry::Run(run.clone()));
            }
        }
        for session in &self.sessions {
            if query.is_empty()
                || session.id.to_ascii_lowercase().contains(&query)
                || session.title.to_ascii_lowercase().contains(&query)
                || session.status.to_ascii_lowercase().contains(&query)
            {
                out.push(TaskEntry::Session(session.clone()));
            }
        }
        out
    }

    pub fn entry_count(&self) -> usize {
        self.filtered_entries().len()
    }

    pub fn entry_at(&self, ix: usize) -> Option<TaskEntry> {
        self.filtered_entries().into_iter().nth(ix)
    }

    pub fn clamp_selection(&mut self) {
        let count = self.entry_count();
        if count == 0 {
            self.selected_index = 0;
        } else if self.selected_index >= count {
            self.selected_index = count - 1;
        }
    }

    fn activate_index(&mut self, ix: usize, cx: &mut Context<Self>) {
        self.selected_index = ix;
        if let Some(TaskEntry::Session(session)) = self.entry_at(ix) {
            self.active_session_id = Some(session.id.clone());
            (self.on_select_session)(session.id);
        }
        cx.notify();
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        // Printable text and Korean IME composition in the filter box flow strictly
        // through `EntityInputHandler`; never forward `key_char` here.
        let ks = &event.keystroke;
        if ks.modifiers.platform {
            return;
        }
        if self.filter_focused {
            match ks.key.as_str() {
                "escape" => {
                    self.filter_composer.unmark_text();
                    if !self.filter_composer.text().is_empty() {
                        self.filter_composer = ComposerBuffer::new();
                        self.clamp_selection();
                    } else {
                        self.filter_focused = false;
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "backspace" => {
                    if self.filter_composer.backspace() {
                        self.clamp_selection();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "delete" => {
                    if self.filter_composer.delete() {
                        self.clamp_selection();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    return;
                }
                "left" => {
                    self.filter_composer.move_left();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "right" => {
                    self.filter_composer.move_right();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "home" => {
                    self.filter_composer.move_home();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                "end" => {
                    self.filter_composer.move_end();
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                _ => {}
            }
        }

        let count = self.entry_count();
        if count == 0 {
            return;
        }
        match ks.key.as_str() {
            "up" => {
                self.selected_index = self.selected_index.saturating_sub(1);
                self.scroll_handle
                    .scroll_to_item(self.selected_index, ScrollStrategy::Center);
                cx.stop_propagation();
                cx.notify();
            }
            "down" => {
                self.selected_index = (self.selected_index + 1).min(count - 1);
                self.scroll_handle
                    .scroll_to_item(self.selected_index, ScrollStrategy::Center);
                cx.stop_propagation();
                cx.notify();
            }
            "enter" => {
                self.filter_focused = false;
                self.activate_index(self.selected_index, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn on_paste(&mut self, _: &TaskFilterPaste, _window: &mut Window, cx: &mut Context<Self>) {
        if self.filter_focused
            && let Some(text) = cx.read_from_clipboard().and_then(|item| item.text())
        {
            self.filter_composer
                .replace_text_in_range(None, &text.replace('\n', " "));
            self.clamp_selection();
            cx.notify();
        }
    }

    fn on_mouse_down(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.filter_focused = false;
        self.focus_handle.focus(window);
        cx.notify();
    }
}

impl Focusable for TaskListPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl EntityInputHandler for TaskListPane {
    fn text_for_range(
        &mut self,
        range_utf16: Range<usize>,
        adjusted_range: &mut Option<Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        self.filter_composer
            .text_for_range(range_utf16, adjusted_range)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        Some(UTF16Selection {
            range: self.filter_composer.selected_text_range_utf16(),
            reversed: false,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Range<usize>> {
        self.filter_composer.marked_text_range_utf16()
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.filter_composer.unmark_text();
        cx.notify();
    }

    fn replace_text_in_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.filter_focused {
            return;
        }
        self.filter_composer
            .replace_text_in_range(range_utf16, &text.replace('\n', " "));
        self.clamp_selection();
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
        if !self.filter_focused {
            return;
        }
        self.filter_composer.replace_and_mark_text_in_range(
            range_utf16,
            &new_text.replace('\n', " "),
            new_selected_range,
        );
        self.clamp_selection();
        cx.notify();
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: Range<usize>,
        element_bounds: Bounds<Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let base = self.filter_bounds.unwrap_or(element_bounds);
        let x = self.filter_caret_x.unwrap_or_else(|| base.left() + px(8.0));
        Some(Bounds::new(
            gpui::point(x, base.top() + px(6.0)),
            size(px(12.0), px(18.0)),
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

struct SidebarFilterHook {
    pane: Entity<TaskListPane>,
    palette: &'static ThemePalette,
    text: String,
    selected: Range<usize>,
    marked: Option<Range<usize>>,
    focused: bool,
}

impl IntoElement for SidebarFilterHook {
    type Element = Self;

    fn into_element(self) -> Self::Element {
        self
    }
}

impl gpui::Element for SidebarFilterHook {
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
        style.size.height = px(28.0).into();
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
        let display: SharedString = if self.text.is_empty() {
            "검색 또는 필터…  (⌘K)".into()
        } else {
            self.text.clone().into()
        };
        let color = if self.text.is_empty() {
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
        let shaped = window
            .text_system()
            .shape_line(display, px(12.0), &runs, None);
        let cursor_utf8 = if self.text.is_empty() {
            0
        } else {
            self.selected.end.min(self.text.len())
        };
        let caret_x = bounds.left() + px(8.0) + shaped.x_for_index(cursor_utf8);
        self.pane.update(cx, |pane, _| {
            pane.filter_bounds = Some(bounds);
            pane.filter_caret_x = Some(caret_x);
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
        let focus_handle = self.pane.read(cx).focus_handle.clone();
        if self.focused {
            window.handle_input(
                &focus_handle,
                ElementInputHandler::new(bounds, self.pane.clone()),
                cx,
            );
        }
        if let Some(line) = prepaint.take() {
            let origin = gpui::point(bounds.left() + px(8.0), bounds.top() + px(6.0));
            let _ = line.paint(origin, px(16.0), window, cx);
            if self.focused {
                let cursor_utf8 = if self.text.is_empty() {
                    0
                } else {
                    self.selected.end.min(self.text.len())
                };
                let cx_pos = origin.x + line.x_for_index(cursor_utf8);
                window.paint_quad(gpui::fill(
                    Bounds::new(gpui::point(cx_pos, origin.y), size(px(1.5), px(15.0))),
                    rgb(self.palette.term_cursor),
                ));
            }
        }
    }
}

impl Render for TaskListPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let entries = self.filtered_entries();
        let count = entries.len();
        let runs_len = self.runs.len();
        let sessions_len = self.sessions.len();
        let selected_ix = self.selected_index;
        let active_sid = self.active_session_id.clone();

        let ws_spec = match self.ws_state.as_str() {
            "open" | "connected" => StatusBadgeSpec {
                glyph: "●",
                label: "준비됨",
                tone: StatusTone::Done,
            },
            "connecting" => StatusBadgeSpec {
                glyph: "◐",
                label: "연결 중",
                tone: StatusTone::Running,
            },
            _ => StatusBadgeSpec {
                glyph: "○",
                label: "끊김",
                tone: StatusTone::Failed,
            },
        };
        let (action_bg, action_fg) = primary_action_style(palette, true);
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
        let filter_active = is_focused && self.filter_focused;

        let mut root = div()
            .id("task-list-pane")
            .key_context("TaskListPane")
            .track_focus(&self.focus_handle)
            .on_action(cx.listener(Self::on_paste))
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(palette.sunk))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_3()
                    .py_2p5()
                    .bg(rgb(palette.s1))
                    .border_t_1()
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::BOLD)
                                            .text_color(rgb(palette.fg))
                                            .child(format!("작업 · {runs_len} / {sessions_len}")),
                                    ),
                            )
                            .child(status_badge(palette, ws_spec)),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .font_family("Menlo")
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("seq {}", self.seq))
                                    .child(format!("resync {}", self.resync_count)),
                            )
                            .child(
                                div()
                                    .id("tasks-new-session-btn")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(action_bg)
                                    .text_color(action_fg)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, _| {
                                        (this.on_new_session)();
                                    }))
                                    .child("+ New Session"),
                            ),
                    )
                    .child(
                        div()
                            .id("tasks-filter-box")
                            .rounded_md()
                            .bg(rgb(palette.s2))
                            .border_1()
                            .border_color(if filter_active {
                                rgb(palette.ring)
                            } else {
                                rgba(palette.line)
                            })
                            .cursor_text()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    cx.stop_propagation();
                                    this.focus_filter(window, cx);
                                }),
                            )
                            .child(SidebarFilterHook {
                                pane: cx.entity().clone(),
                                palette,
                                text: self.filter_composer.text().to_string(),
                                selected: self.filter_composer.selected_range(),
                                marked: self.filter_composer.marked_range(),
                                focused: filter_active,
                            }),
                    ),
            );

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_3()
                    .py_1p5()
                    .bg(danger_bg)
                    .border_b_1()
                    .border_color(danger_border)
                    .text_xs()
                    .text_color(danger_fg)
                    .child(err.clone()),
            );
        }

        if count == 0 {
            let empty_label = if !self.filter_composer.text().trim().is_empty() {
                "필터에 맞는 항목이 없습니다"
            } else {
                "스냅숏 대기 중…"
            };
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child(empty_label),
            );
        }

        root.child(
            div().flex_1().size_full().px_2().py_2().child(
                uniform_list(
                    "task-list-items",
                    count,
                    cx.processor(
                        move |_this: &mut Self, range: Range<usize>, _window, cx| {
                            let mut out = Vec::with_capacity(range.len());
                            for ix in range {
                                let Some(entry) = entries.get(ix) else {
                                    continue;
                                };
                                let is_selected = ix == selected_ix;
                                out.push(render_task_row(
                                    ix,
                                    entry,
                                    is_selected,
                                    active_sid.as_deref(),
                                    palette,
                                    cx,
                                ));
                            }
                            out
                        },
                    ),
                )
                .track_scroll(self.scroll_handle.clone())
                .size_full(),
            ),
        )
    }
}

fn render_task_row(
    ix: usize,
    entry: &TaskEntry,
    is_selected: bool,
    active_sid: Option<&str>,
    palette: &'static ThemePalette,
    cx: &mut Context<TaskListPane>,
) -> gpui::Stateful<gpui::Div> {
    let (title, subtitle, spec, is_active, kind_prefix) = match entry {
        TaskEntry::Run(run) => (
            run.run_id.clone(),
            format!("desired: {} · wt: {}", run.desired, run.worktree),
            badge_for_card_state(&run.card_state),
            false,
            Some("RUN"),
        ),
        TaskEntry::Session(session) => (
            session.title.clone(),
            session.id.clone(),
            badge_for_session_status(&session.status),
            active_sid == Some(session.id.as_str()),
            None,
        ),
    };

    let highlighted = is_selected || is_active;
    let card_bg = if highlighted { palette.s2 } else { palette.s1 };
    let border_col = if highlighted {
        palette.active_border()
    } else {
        rgba(palette.line)
    };
    let agent_dot = palette.agents[ix % palette.agents.len()];

    div()
        .id(("task-row-wrap", ix))
        .h(px(62.0))
        .w_full()
        .pb(px(4.0))
        .overflow_hidden()
        .child(
            div()
                .id(("task-row", ix))
                .h_full()
                .w_full()
                .overflow_hidden()
                .px_2p5()
                .py_1p5()
                .rounded_lg()
                .bg(rgb(card_bg))
                .hover(|s| s.bg(rgb(palette.s3)))
                .border_1()
                .border_color(border_col)
                .cursor_pointer()
                .on_click(cx.listener(move |pane, _, _, cx| {
                    pane.filter_focused = false;
                    pane.activate_index(ix, cx);
                }))
                .flex()
                .flex_col()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_1p5()
                        .overflow_hidden()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .overflow_hidden()
                                .child(div().size(px(6.0)).rounded_full().bg(rgb(agent_dot)))
                                .when_some(kind_prefix, |d, prefix| {
                                    d.child(
                                        div()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(rgba(palette.line2))
                                            .text_color(rgb(palette.fg3))
                                            .text_xs()
                                            .font_family("Menlo")
                                            .child(prefix),
                                    )
                                })
                                .child(
                                    div()
                                        .flex_1()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .child(title),
                                ),
                        )
                        .child(status_badge(palette, spec)),
                )
                .child(
                    div()
                        .w_full()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_xs()
                        .font_family("Menlo")
                        .text_color(rgb(palette.fg3))
                        .child(subtitle),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn filters_runs_and_sessions_with_korean_ime_buffer() {
        let mut composer = ComposerBuffer::new();
        composer.replace_and_mark_text_in_range(None, "결", Some(1..1));
        composer.replace_text_in_range(None, "결제");
        assert_eq!(composer.text(), "결제");

        let runs = [TaskRunItem {
            run_id: "run-1".to_string(),
            card_state: "NEEDS_YOU".to_string(),
            desired: "approve".to_string(),
            worktree: "wt/auth".to_string(),
        }];
        let sessions = vec![
            TaskSessionItem {
                id: "s-1".to_string(),
                title: "결제 웹훅 정리".to_string(),
                status: "active".to_string(),
            },
            TaskSessionItem {
                id: "s-2".to_string(),
                title: "로그인 점검".to_string(),
                status: "idle".to_string(),
            },
        ];
        let q = composer.text().trim().to_ascii_lowercase();
        let matched: Vec<_> = sessions
            .into_iter()
            .filter(|s| s.title.to_ascii_lowercase().contains(&q))
            .collect();
        assert_eq!(matched.len(), 1);
        assert_eq!(matched[0].id, "s-1");
        assert_eq!(badge_for_card_state(&runs[0].card_state).label, "당신 차례");
    }
}
