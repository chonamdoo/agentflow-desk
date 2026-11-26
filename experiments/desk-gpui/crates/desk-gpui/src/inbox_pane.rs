use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Styled, UniformListScrollHandle, Window, div, prelude::*, px, rgb,
    uniform_list,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InboxItemView {
    pub id: String,
    pub kind: String,
    pub status: String,
    pub priority: String,
    pub title: String,
    pub body: String,
    pub session_id: Option<String>,
    pub request_id: Option<String>,
}

impl InboxItemView {
    pub fn is_open(&self) -> bool {
        self.status == "open"
    }

    pub fn is_af_managed(&self) -> bool {
        self.id.starts_with("af:")
    }

    pub fn is_approval(&self) -> bool {
        self.kind == "approval"
    }

    pub fn can_approve_deny(&self) -> bool {
        !self.is_af_managed() && self.is_approval()
    }

    pub fn can_dismiss(&self) -> bool {
        !self.is_af_managed()
    }
}

pub fn filter_open_inbox_items(items: Vec<InboxItemView>) -> Vec<InboxItemView> {
    items.into_iter().filter(|item| item.is_open()).collect()
}

pub type ApproveHandler = Arc<dyn Fn(InboxItemView, bool) + Send + Sync>;
pub type DismissHandler = Arc<dyn Fn(String) + Send + Sync>;
pub type JumpSessionHandler = Arc<dyn Fn(String) + Send + Sync>;

pub struct InboxPane {
    pub focus_handle: FocusHandle,
    pub open_items: Vec<InboxItemView>,
    pub error_message: Option<String>,
    pub busy_item_id: Option<String>,
    scroll_handle: UniformListScrollHandle,
    on_decide: ApproveHandler,
    on_dismiss: DismissHandler,
    on_jump_session: JumpSessionHandler,
}

impl InboxPane {
    pub fn new(
        cx: &mut Context<Self>,
        on_decide: ApproveHandler,
        on_dismiss: DismissHandler,
        on_jump_session: JumpSessionHandler,
    ) -> Self {
        Self {
            focus_handle: cx.focus_handle(),
            open_items: Vec::new(),
            error_message: None,
            busy_item_id: None,
            scroll_handle: UniformListScrollHandle::new(),
            on_decide,
            on_dismiss,
            on_jump_session,
        }
    }

    pub fn set_items(&mut self, items: Vec<InboxItemView>) {
        self.open_items = filter_open_inbox_items(items);
        self.busy_item_id = None;
    }

    pub fn open_count(&self) -> usize {
        self.open_items.len()
    }
}

impl Focusable for InboxPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for InboxPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let count = self.open_items.len();

        let mut root = div()
            .id("inbox-pane")
            .track_focus(&self.focus_handle)
            .on_mouse_down(
                gpui::MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    this.focus_handle.focus(window);
                    cx.notify();
                }),
            )
            .flex()
            .flex_col()
            .size_full()
            .bg(rgb(0x101318))
            .border_1()
            .border_color(if is_focused {
                rgb(0x539bf5)
            } else {
                rgb(0x2d333b)
            })
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .bg(rgb(0x161b22))
                    .border_b_1()
                    .border_color(rgb(0x2d333b))
                    .text_xs()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(0xf0f6fc))
                            .child(format!("Inbox ({count} open)")),
                    )
                    .child(
                        div()
                            .text_color(rgb(0x8b949e))
                            .child("af: items are read-only"),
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
                    .child("Inbox zero"),
            );
        }

        root.child(
            div().flex_1().size_full().child(
                uniform_list(
                    "inbox-items-list",
                    count,
                    cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(item) = this.open_items.get(ix).cloned() else {
                                continue;
                            };
                            rows.push(render_inbox_row(ix, item, this, cx));
                        }
                        rows
                    }),
                )
                .track_scroll(self.scroll_handle.clone())
                .size_full(),
            ),
        )
    }
}

fn render_inbox_row(
    ix: usize,
    item: InboxItemView,
    pane: &InboxPane,
    cx: &mut Context<InboxPane>,
) -> gpui::Stateful<gpui::Div> {
    let is_busy = pane.busy_item_id.as_deref() == Some(item.id.as_str());
    let af_managed = item.is_af_managed();
    let can_decide = item.can_approve_deny() && !is_busy;
    let can_dismiss = item.can_dismiss() && !is_busy;
    let session_id = item.session_id.clone();

    let kind_bg = if item.is_approval() {
        rgb(0x3a2f1d)
    } else if af_managed {
        rgb(0x262c36)
    } else {
        rgb(0x1f2d3d)
    };
    let kind_fg = if item.is_approval() {
        rgb(0xe3b341)
    } else if af_managed {
        rgb(0xd2a8ff)
    } else {
        rgb(0x79c0ff)
    };

    let item_for_approve = item.clone();
    let item_for_deny = item.clone();
    let id_for_dismiss = item.id.clone();

    div()
        .id(("inbox-row", ix))
        .flex()
        .flex_col()
        .gap_1()
        .px_3()
        .py_2()
        .h(px(86.0))
        .overflow_hidden()
        .border_b_1()
        .border_color(rgb(0x21262d))
        .bg(rgb(0x12161d))
        .text_xs()
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .overflow_hidden()
                        .child(
                            div()
                                .px_1p5()
                                .py_0p5()
                                .rounded_sm()
                                .bg(kind_bg)
                                .text_color(kind_fg)
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(item.kind.clone()),
                        )
                        .child(
                            div()
                                .text_color(rgb(0x8b949e))
                                .child(item.priority.clone()),
                        )
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(rgb(0xf0f6fc))
                                .overflow_hidden()
                                .child(item.title.clone()),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .when(af_managed, |d| {
                            d.child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x262c36))
                                    .text_color(rgb(0xd2a8ff))
                                    .child("af: read-only"),
                            )
                        })
                        .when_some(session_id, |d, sid| {
                            d.child(
                                div()
                                    .id(("inbox-jump", ix))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x21262d))
                                    .hover(|s| s.bg(rgb(0x30363d)))
                                    .text_color(rgb(0x79c0ff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        (this.on_jump_session)(sid.clone());
                                    }))
                                    .child("Session"),
                            )
                        })
                        .when(can_decide, |d| {
                            d.child(
                                div()
                                    .id(("inbox-approve", ix))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x238636))
                                    .hover(|s| s.bg(rgb(0x2ea043)))
                                    .text_color(rgb(0xffffff))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.busy_item_id = Some(item_for_approve.id.clone());
                                        (this.on_decide)(item_for_approve.clone(), true);
                                        cx.notify();
                                    }))
                                    .child("Approve"),
                            )
                            .child(
                                div()
                                    .id(("inbox-deny", ix))
                                    .px_2()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x5a2329))
                                    .hover(|s| s.bg(rgb(0x742d35)))
                                    .text_color(rgb(0xffb8b1))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.busy_item_id = Some(item_for_deny.id.clone());
                                        (this.on_decide)(item_for_deny.clone(), false);
                                        cx.notify();
                                    }))
                                    .child("Deny"),
                            )
                        })
                        .when(can_dismiss, |d| {
                            d.child(
                                div()
                                    .id(("inbox-dismiss", ix))
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded_sm()
                                    .bg(rgb(0x21262d))
                                    .hover(|s| s.bg(rgb(0x30363d)))
                                    .text_color(rgb(0xc9d1d9))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.busy_item_id = Some(id_for_dismiss.clone());
                                        (this.on_dismiss)(id_for_dismiss.clone());
                                        cx.notify();
                                    }))
                                    .child("Dismiss"),
                            )
                        }),
                ),
        )
        .child(
            div()
                .text_color(rgb(0x8b949e))
                .overflow_hidden()
                .child(item.body),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_item(id: &str, kind: &str, status: &str) -> InboxItemView {
        InboxItemView {
            id: id.to_string(),
            kind: kind.to_string(),
            status: status.to_string(),
            priority: "high".to_string(),
            title: format!("Item {id}"),
            body: "body".to_string(),
            session_id: Some("sess-1".to_string()),
            request_id: Some("req-1".to_string()),
        }
    }

    #[test]
    fn filters_open_items_and_protects_af_items() {
        let items = vec![
            sample_item("inbox-1", "approval", "open"),
            sample_item("inbox-2", "message", "resolved"),
            sample_item("af:run-1:gate", "approval", "open"),
            sample_item("inbox-3", "message", "open"),
        ];
        let open = filter_open_inbox_items(items);
        assert_eq!(open.len(), 3);
        assert!(open[0].can_approve_deny());
        assert!(open[0].can_dismiss());
        assert!(open[1].is_af_managed());
        assert!(!open[1].can_approve_deny());
        assert!(!open[1].can_dismiss());
        assert!(!open[2].can_approve_deny());
        assert!(open[2].can_dismiss());
    }
}
