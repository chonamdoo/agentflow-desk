use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Styled, UniformListScrollHandle, Window, div, prelude::*, px, rgb, rgba,
    uniform_list,
};

use crate::theme::{
    ThemeMode, ThemePalette, badge_for_inbox_kind, danger_pill_colors, panel_border,
    primary_action_style, status_badge,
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
    pub theme_mode: ThemeMode,
    pub open_items: Vec<InboxItemView>,
    pub selected_item_id: Option<String>,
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
            theme_mode: ThemeMode::Dark,
            open_items: Vec::new(),
            selected_item_id: None,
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
        if let Some(sel) = &self.selected_item_id
            && !self.open_items.iter().any(|it| &it.id == sel)
        {
            self.selected_item_id = None;
        }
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
        let palette = ThemePalette::for_mode(self.theme_mode);
        let count = self.open_items.len();
        let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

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
            .bg(rgb(palette.bg))
            .border_1()
            .border_color(panel_border(palette, is_focused))
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .px_3()
                    .py_2()
                    .bg(rgb(palette.s1))
                    .border_b_1()
                    .border_color(rgba(palette.line))
                    .text_xs()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(format!("대기함 · Inbox ({count} open)")),
                            ),
                    )
                    .child(
                        div()
                            .px_2()
                            .py_0p5()
                            .rounded_full()
                            .bg(rgba(palette.line))
                            .text_color(rgb(palette.fg3))
                            .child("af: read-only"),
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
            return root.child(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_xs()
                    .text_color(rgb(palette.fg3))
                    .child("기다리는 결정이 없습니다 · Inbox zero"),
            );
        }

        let selected_detail = self
            .selected_item_id
            .as_deref()
            .and_then(|sel| self.open_items.iter().find(|it| it.id == sel).cloned());

        let mut body = root.child(
            div().flex_1().size_full().px_3().py_2().child(
                uniform_list(
                    "inbox-items-list",
                    count,
                    cx.processor(move |this: &mut Self, range: Range<usize>, _window, cx| {
                        let mut rows = Vec::with_capacity(range.len());
                        for ix in range {
                            let Some(item) = this.open_items.get(ix).cloned() else {
                                continue;
                            };
                            rows.push(render_inbox_row(ix, item, this, palette, cx));
                        }
                        rows
                    }),
                )
                .track_scroll(self.scroll_handle.clone())
                .size_full(),
            ),
        );

        if let Some(detail) = selected_detail {
            body = body.child(render_inbox_detail(detail, self, palette, cx));
        }

        body
    }
}

fn render_inbox_detail(
    item: InboxItemView,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> gpui::Div {
    let is_busy = pane.busy_item_id.as_deref() == Some(item.id.as_str());
    let af_managed = item.is_af_managed();
    let can_decide = item.can_approve_deny() && !is_busy;
    let can_dismiss = item.can_dismiss() && !is_busy;
    let spec = badge_for_inbox_kind(&item.kind, af_managed);
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let item_for_approve = item.clone();
    let item_for_deny = item.clone();
    let id_for_dismiss = item.id.clone();
    let session_id = item.session_id.clone();

    div()
        .flex()
        .flex_col()
        .gap_2()
        .p_3()
        .bg(rgb(palette.s2))
        .border_t_1()
        .border_color(rgba(palette.line2))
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
                        .gap_2()
                        .child(status_badge(palette, spec))
                        .child(
                            div()
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(item.title.clone()),
                        ),
                )
                .child(
                    div()
                        .id("inbox-detail-close")
                        .px_2()
                        .py_0p5()
                        .rounded_md()
                        .bg(rgb(palette.s1))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg3))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_item_id = None;
                            cx.notify();
                        }))
                        .child("Close"),
                ),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_3()
                .font_family("Menlo")
                .text_color(rgb(palette.fg3))
                .child(format!("id: {}", item.id))
                .child(format!("kind: {}", item.kind))
                .child(format!("priority: {}", item.priority))
                .when_some(item.request_id.clone(), |d, req_id| {
                    d.child(format!("requestId: {req_id}"))
                })
                .when_some(session_id.clone(), |d, sid| {
                    d.child(format!("sessionId: {sid}"))
                }),
        )
        .child(
            div()
                .p_2p5()
                .rounded_lg()
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .text_color(rgb(palette.fg))
                .max_h(px(140.0))
                .overflow_hidden()
                .child(if item.body.trim().is_empty() {
                    "(본문 없음)".to_string()
                } else {
                    item.body.clone()
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(div().text_color(rgb(palette.fg3)).child(if af_managed {
                    "af: 항목은 원장이 직접 관리하며 읽기 전용입니다."
                } else {
                    "세부 내용을 확인한 뒤 승인 또는 거절을 선택하세요."
                }))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .when_some(session_id, |d, sid| {
                            d.child(
                                div()
                                    .id("inbox-detail-jump")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s1))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_color(rgb(palette.fg2))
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
                                    .id("inbox-detail-approve")
                                    .px_3()
                                    .py_1()
                                    .rounded_md()
                                    .bg(action_bg)
                                    .text_color(action_fg)
                                    .font_weight(FontWeight::SEMIBOLD)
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
                                    .id("inbox-detail-deny")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(danger_bg)
                                    .border_1()
                                    .border_color(danger_border)
                                    .text_color(danger_fg)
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
                                    .id("inbox-detail-dismiss")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s1))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_color(rgb(palette.fg3))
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
}

fn render_inbox_row(
    ix: usize,
    item: InboxItemView,
    pane: &InboxPane,
    palette: &'static ThemePalette,
    cx: &mut Context<InboxPane>,
) -> gpui::Stateful<gpui::Div> {
    let is_busy = pane.busy_item_id.as_deref() == Some(item.id.as_str());
    let is_selected = pane.selected_item_id.as_deref() == Some(item.id.as_str());
    let af_managed = item.is_af_managed();
    let can_decide = item.can_approve_deny() && !is_busy;
    let can_dismiss = item.can_dismiss() && !is_busy;
    let session_id = item.session_id.clone();

    let spec = badge_for_inbox_kind(&item.kind, af_managed);
    let card_border = if is_selected {
        palette.active_border()
    } else if !af_managed && item.is_approval() {
        palette.tint_border(palette.needs)
    } else {
        rgba(palette.line)
    };
    let card_bg = if is_selected { palette.s2 } else { palette.s1 };
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);

    let item_for_select = item.id.clone();
    let item_for_approve = item.clone();
    let item_for_deny = item.clone();
    let id_for_dismiss = item.id.clone();

    div()
        .id(("inbox-row-wrap", ix))
        .h(px(94.0))
        .w_full()
        .pb(px(6.0))
        .overflow_hidden()
        .child(
            div()
                .id(("inbox-row", ix))
                .flex()
                .flex_col()
                .justify_between()
                .h_full()
                .w_full()
                .overflow_hidden()
                .px_3()
                .py_2()
                .rounded_lg()
                .bg(rgb(card_bg))
                .border_1()
                .border_color(card_border)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_item_id = if this.selected_item_id.as_deref()
                        == Some(item_for_select.as_str())
                    {
                        None
                    } else {
                        Some(item_for_select.clone())
                    };
                    cx.notify();
                }))
                .text_xs()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .items_center()
                                .gap_2()
                                .overflow_hidden()
                                .child(status_badge(palette, spec))
                                .child(
                                    div()
                                        .font_family("Menlo")
                                        .text_color(rgb(palette.fg3))
                                        .child(item.priority.clone()),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(palette.fg))
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .child(item.title.clone()),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .when_some(session_id, |d, sid| {
                                    d.child(
                                        div()
                                            .id(("inbox-jump", ix))
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line2))
                                            .text_color(rgb(palette.fg2))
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
                                            .px_2p5()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(action_bg)
                                            .text_color(action_fg)
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.busy_item_id =
                                                    Some(item_for_approve.id.clone());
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
                                            .rounded_md()
                                            .bg(danger_bg)
                                            .border_1()
                                            .border_color(danger_border)
                                            .text_color(danger_fg)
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
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.s2))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_color(rgb(palette.fg3))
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
                        .w_full()
                        .text_color(rgb(palette.fg2))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .child(item.body),
                ),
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
