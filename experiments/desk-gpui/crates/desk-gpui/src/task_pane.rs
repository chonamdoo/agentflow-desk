use gpui::{
    App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement, KeyDownEvent,
    ParentElement, ScrollStrategy, Styled, UniformListScrollHandle, Window, div, prelude::*, px,
    rgb, uniform_list,
};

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

pub type SessionSelectHandler = std::sync::Arc<dyn Fn(String) + Send + Sync>;
pub type NewSessionHandler = std::sync::Arc<dyn Fn() + Send + Sync>;

pub struct TaskListPane {
    pub focus_handle: FocusHandle,
    pub runs: Vec<TaskRunItem>,
    pub sessions: Vec<TaskSessionItem>,
    pub selected_index: usize,
    pub active_session_id: Option<String>,
    pub seq: u64,
    pub ws_state: String,
    pub resync_count: u64,
    pub error_message: Option<String>,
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
            runs: Vec::new(),
            sessions: Vec::new(),
            selected_index: 0,
            active_session_id: None,
            seq: 0,
            ws_state: "disconnected".to_string(),
            resync_count: 0,
            error_message: None,
            scroll_handle: UniformListScrollHandle::new(),
            on_select_session,
            on_new_session,
        }
    }

    pub fn entry_count(&self) -> usize {
        self.runs.len() + self.sessions.len()
    }

    pub fn entry_at(&self, ix: usize) -> Option<TaskEntry> {
        if ix < self.runs.len() {
            Some(TaskEntry::Run(self.runs[ix].clone()))
        } else {
            self.sessions
                .get(ix - self.runs.len())
                .cloned()
                .map(TaskEntry::Session)
        }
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
        let count = self.entry_count();
        if count == 0 {
            return;
        }
        match event.keystroke.key.as_str() {
            "up" => {
                self.selected_index = self.selected_index.saturating_sub(1);
                self.scroll_handle
                    .scroll_to_item(self.selected_index, ScrollStrategy::Center);
                cx.notify();
            }
            "down" => {
                self.selected_index = (self.selected_index + 1).min(count - 1);
                self.scroll_handle
                    .scroll_to_item(self.selected_index, ScrollStrategy::Center);
                cx.notify();
            }
            "enter" => {
                self.activate_index(self.selected_index, cx);
            }
            _ => {}
        }
    }
}

impl Focusable for TaskListPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for TaskListPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let count = self.entry_count();
        let runs_len = self.runs.len();
        let sessions_len = self.sessions.len();
        let selected_ix = self.selected_index;
        let active_sid = self.active_session_id.clone();

        let ws_color = match self.ws_state.as_str() {
            "open" | "connected" => rgb(0x57ab5a),
            "connecting" => rgb(0xc69026),
            _ => rgb(0xf47067),
        };

        let mut root = div()
            .id("task-list-pane")
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|this, _, window, cx| {
                this.focus_handle.focus(window);
                cx.notify();
            }))
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x13171e))
            .border_1()
            .border_color(if is_focused {
                rgb(0x539bf5)
            } else {
                rgb(0x2d333b)
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .px_3()
                    .py_2()
                    .bg(rgb(0x161b22))
                    .border_b_1()
                    .border_color(rgb(0x2d333b))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(0xf0f6fc))
                                    .child(format!("Tasks ({runs_len} runs / {sessions_len} sessions)")),
                            )
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .text_xs()
                                    .child(div().size(px(7.0)).rounded_full().bg(ws_color))
                                    .child(div().text_color(rgb(0xc9d1d9)).child(self.ws_state.clone())),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .text_xs()
                            .text_color(rgb(0x8b949e))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_3()
                                    .child(format!("seq: {}", self.seq))
                                    .child(format!("resync: {}", self.resync_count)),
                            )
                            .child(
                                div()
                                    .id("tasks-new-session-btn")
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x238636))
                                    .hover(|s| s.bg(rgb(0x2ea043)))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(|this, _, _, _| {
                                        (this.on_new_session)();
                                    }))
                                    .child("+ New Session"),
                            ),
                    ),
            );

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_3()
                    .py_1()
                    .bg(rgb(0x3b181c))
                    .text_xs()
                    .text_color(rgb(0xffb8b1))
                    .child(err.clone()),
            );
        }

        if count == 0 {
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(0x768390))
                    .child("Waiting for snapshot..."),
            );
        }

        root.child(
            div().flex_1().size_full().child(
                uniform_list(
                    "task-list-items",
                    count,
                    cx.processor(move |this: &mut Self, range: std::ops::Range<usize>, _window, cx| {
                        let mut out = Vec::with_capacity(range.len());
                        for ix in range {
                            let is_selected = ix == selected_ix;
                            match this.entry_at(ix) {
                                Some(TaskEntry::Run(run)) => {
                                    out.push(
                                        div()
                                            .id(("task-row", ix))
                                            .px_3()
                                            .py_1p5()
                                            .border_b_1()
                                            .border_color(rgb(0x21262d))
                                            .bg(if is_selected {
                                                rgb(0x1f2d3d)
                                            } else {
                                                rgb(0x13171e)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |pane, _, _, cx| {
                                                pane.activate_index(ix, cx);
                                            }))
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(0x79c0ff))
                                                            .child(format!("RUN {}", run.run_id)),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .bg(rgb(0x262c36))
                                                            .text_color(rgb(0xd2a8ff))
                                                            .child(run.card_state),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(0x8b949e))
                                                    .child(format!(
                                                        "desired: {} | wt: {}",
                                                        run.desired, run.worktree
                                                    )),
                                            ),
                                    );
                                }
                                Some(TaskEntry::Session(session)) => {
                                    let is_active =
                                        active_sid.as_deref() == Some(session.id.as_str());
                                    out.push(
                                        div()
                                            .id(("task-row", ix))
                                            .px_3()
                                            .py_1p5()
                                            .border_b_1()
                                            .border_color(rgb(0x21262d))
                                            .bg(if is_selected || is_active {
                                                rgb(0x1c2836)
                                            } else {
                                                rgb(0x13171e)
                                            })
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |pane, _, _, cx| {
                                                pane.activate_index(ix, cx);
                                            }))
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .justify_between()
                                                    .text_xs()
                                                    .child(
                                                        div()
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(rgb(0xf0f6fc))
                                                            .child(session.title),
                                                    )
                                                    .child(
                                                        div()
                                                            .px_1p5()
                                                            .rounded_sm()
                                                            .bg(rgb(0x212d25))
                                                            .text_color(rgb(0x7ee787))
                                                            .child(session.status),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .text_color(rgb(0x768390))
                                                    .child(session.id),
                                            ),
                                    );
                                }
                                None => {}
                            }
                        }
                        out
                    }),
                )
                .track_scroll(self.scroll_handle.clone())
                .size_full(),
            ),
        )
    }
}
