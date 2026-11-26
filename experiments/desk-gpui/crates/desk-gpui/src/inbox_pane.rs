use std::ops::Range;
use std::sync::Arc;

use gpui::{
    App, Context, FocusHandle, Focusable, FontWeight, InteractiveElement, IntoElement,
    ParentElement, Styled, UniformListScrollHandle, Window, div, prelude::*, px, rgb, rgba,
    uniform_list,
};

use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemeMode, ThemePalette, badge_for_inbox_kind, danger_pill_colors,
    panel_border, primary_action_style, status_badge,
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

    pub fn is_actionable(&self) -> bool {
        self.is_open()
            && !matches!(
                self.kind.trim().to_ascii_lowercase().as_str(),
                "message" | "automation_result"
            )
    }
}

pub fn filter_open_inbox_items(items: Vec<InboxItemView>) -> Vec<InboxItemView> {
    items.into_iter().filter(|item| item.is_open()).collect()
}

pub fn count_actionable_inbox_items(items: &[InboxItemView]) -> usize {
    items.iter().filter(|item| item.is_actionable()).count()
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

    pub fn actionable_count(&self) -> usize {
        count_actionable_inbox_items(&self.open_items)
    }
}

impl Focusable for InboxPane {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

fn inbox_kind_spec(kind: &str) -> StatusBadgeSpec {
    match kind.trim().to_ascii_lowercase().as_str() {
        "pr_review" => StatusBadgeSpec {
            glyph: "✓",
            label: "병합 검토",
            tone: StatusTone::Done,
        },
        "spec_approval" => StatusBadgeSpec {
            glyph: "◉",
            label: "스펙 승인",
            tone: StatusTone::Needs,
        },
        "run_failed" => StatusBadgeSpec {
            glyph: "⊘",
            label: "실행 막힘",
            tone: StatusTone::Failed,
        },
        "conflict" => StatusBadgeSpec {
            glyph: "!",
            label: "충돌",
            tone: StatusTone::Refusal,
        },
        "setup_change" => StatusBadgeSpec {
            glyph: "◌",
            label: "설정 변경",
            tone: StatusTone::Refusal,
        },
        "cleanup_failed" => StatusBadgeSpec {
            glyph: "◌",
            label: "정리 실패",
            tone: StatusTone::Refusal,
        },
        "message" => StatusBadgeSpec {
            glyph: "•",
            label: "안내",
            tone: StatusTone::Idle,
        },
        other => badge_for_inbox_kind(other, false),
    }
}

fn priority_badge_spec(priority: &str) -> StatusBadgeSpec {
    match priority.trim().to_ascii_lowercase().as_str() {
        "critical" | "urgent" => StatusBadgeSpec {
            glyph: "!",
            label: "긴급",
            tone: StatusTone::Failed,
        },
        "high" => StatusBadgeSpec {
            glyph: "▲",
            label: "높음",
            tone: StatusTone::Needs,
        },
        "low" => StatusBadgeSpec {
            glyph: "▾",
            label: "낮음",
            tone: StatusTone::Idle,
        },
        _ => StatusBadgeSpec {
            glyph: "•",
            label: "보통",
            tone: StatusTone::Idle,
        },
    }
}

fn render_managed_readonly_chip(palette: &'static ThemePalette) -> gpui::Div {
    let (fg, bg, border) = palette.badge_colors(StatusTone::Sealed);
    div()
        .flex()
        .items_center()
        .gap_1()
        .px_2()
        .py_0p5()
        .rounded_full()
        .bg(bg)
        .border_1()
        .border_color(border)
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(fg)
        .whitespace_nowrap()
        .child("❖")
        .child("검증 기록 · 읽기 전용")
}

impl Render for InboxPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_focused = self.focus_handle.is_focused(window);
        let palette = ThemePalette::for_mode(self.theme_mode);
        let count = self.open_items.len();
        let actionable = self.actionable_count();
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
                    .gap_2()
                    .px_4()
                    .py_2p5()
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
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child("확인"),
                            )
                            .when(actionable > 0, |d| {
                                let (needs_fg, needs_bg, needs_border) =
                                    palette.badge_colors(StatusTone::Needs);
                                d.child(
                                    div()
                                        .px_2()
                                        .py_0p5()
                                        .rounded_full()
                                        .bg(needs_bg)
                                        .border_1()
                                        .border_color(needs_border)
                                        .font_family("Menlo")
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(needs_fg)
                                        .child(format!("{actionable}건 대기")),
                                )
                            }),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(rgb(palette.fg3))
                            .child("승인 · 질문 · 충돌 · 머지 결정"),
                    ),
            );

        if let Some(err) = &self.error_message {
            root = root.child(
                div()
                    .px_4()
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
            return root.child(render_empty_inbox(palette));
        }

        let selected_detail = self
            .selected_item_id
            .as_deref()
            .and_then(|sel| self.open_items.iter().find(|it| it.id == sel).cloned());

        let mut body = root.child(
            div().flex_1().size_full().px_4().py_3().child(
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

fn render_empty_inbox(palette: &'static ThemePalette) -> gpui::Div {
    let (done_fg, done_bg, done_border) = palette.badge_colors(StatusTone::Done);
    div()
        .flex_1()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap_2p5()
        .px_6()
        .child(
            div()
                .size(px(40.0))
                .rounded_full()
                .bg(done_bg)
                .border_1()
                .border_color(done_border)
                .flex()
                .items_center()
                .justify_center()
                .text_sm()
                .font_weight(FontWeight::BOLD)
                .text_color(done_fg)
                .child("✓"),
        )
        .child(
            div()
                .text_sm()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child("확인이 필요한 항목이 없습니다"),
        )
        .child(
            div()
                .text_xs()
                .text_color(rgb(palette.fg3))
                .child("승인 요청이나 에이전트 알림이 도착하면 여기에 표시됩니다."),
        )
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
    let kind_spec = inbox_kind_spec(&item.kind);
    let prio_spec = priority_badge_spec(&item.priority);
    let (action_bg, action_fg) = primary_action_style(palette, true);
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let item_for_approve = item.clone();
    let item_for_deny = item.clone();
    let id_for_dismiss = item.id.clone();
    let session_id = item.session_id.clone();

    div()
        .flex()
        .flex_col()
        .gap_2p5()
        .px_4()
        .py_3()
        .bg(rgb(palette.s1))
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
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap_2()
                        .overflow_hidden()
                        .child(status_badge(palette, kind_spec))
                        .child(status_badge(palette, prio_spec))
                        .when(af_managed, |d| {
                            d.child(render_managed_readonly_chip(palette))
                        })
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .whitespace_nowrap()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(item.title.clone()),
                        ),
                )
                .child(
                    div()
                        .id("inbox-detail-close")
                        .px_2()
                        .py_1()
                        .rounded_md()
                        .bg(rgb(palette.s2))
                        .hover(|s| s.bg(rgb(palette.s3)))
                        .border_1()
                        .border_color(rgba(palette.line))
                        .text_color(rgb(palette.fg3))
                        .cursor_pointer()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.selected_item_id = None;
                            cx.notify();
                        }))
                        .child("닫기"),
                ),
        )
        .child(
            div()
                .p_3()
                .rounded_lg()
                .bg(rgb(palette.sunk))
                .border_1()
                .border_color(rgba(palette.line))
                .text_color(rgb(palette.fg2))
                .max_h(px(150.0))
                .overflow_hidden()
                .child(if item.body.trim().is_empty() {
                    "추가 설명이 없습니다.".to_string()
                } else {
                    item.body.clone()
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .child(div().text_color(rgb(palette.fg3)).child(if af_managed {
                    "자동 검증으로 관리되는 항목입니다. 터미널 작업에서 상태를 변경할 수 있습니다."
                } else if is_busy {
                    "요청을 처리하고 있습니다…"
                } else {
                    "내용을 확인한 뒤 승인 또는 거절을 선택하세요."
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
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line2))
                                    .text_color(rgb(palette.fg2))
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, _| {
                                        (this.on_jump_session)(sid.clone());
                                    }))
                                    .child("세션으로 이동"),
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
                                    .child("승인"),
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
                                    .font_weight(FontWeight::MEDIUM)
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.busy_item_id = Some(item_for_deny.id.clone());
                                        (this.on_decide)(item_for_deny.clone(), false);
                                        cx.notify();
                                    }))
                                    .child("거절"),
                            )
                        })
                        .when(can_dismiss, |d| {
                            d.child(
                                div()
                                    .id("inbox-detail-dismiss")
                                    .px_2p5()
                                    .py_1()
                                    .rounded_md()
                                    .bg(rgb(palette.s2))
                                    .hover(|s| s.bg(rgb(palette.s3)))
                                    .border_1()
                                    .border_color(rgba(palette.line))
                                    .text_color(rgb(palette.fg3))
                                    .cursor_pointer()
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.busy_item_id = Some(id_for_dismiss.clone());
                                        (this.on_dismiss)(id_for_dismiss.clone());
                                        cx.notify();
                                    }))
                                    .child("숨기기"),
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

    let kind_spec = inbox_kind_spec(&item.kind);
    let prio_spec = priority_badge_spec(&item.priority);
    let tone_hex = palette.tone_hex(kind_spec.tone);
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
    let body_preview = if item.body.trim().is_empty() {
        "세부 내용을 확인하려면 카드를 클릭하세요.".to_string()
    } else {
        item.body.clone()
    };

    div()
        .id(("inbox-row-wrap", ix))
        .h(px(110.0))
        .w_full()
        .pb(px(8.0))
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
                .py_2p5()
                .rounded_xl()
                .bg(rgb(card_bg))
                .hover(|s| s.bg(rgb(palette.s2)))
                .border_1()
                .border_color(card_border)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.selected_item_id =
                        if this.selected_item_id.as_deref() == Some(item_for_select.as_str()) {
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
                                .child(div().size(px(8.0)).rounded_full().bg(rgb(tone_hex)))
                                .child(
                                    div()
                                        .flex_1()
                                        .text_sm()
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
                                .when(is_busy, |d| {
                                    d.child(
                                        div()
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.s2))
                                            .text_color(rgb(palette.fg3))
                                            .child("처리 중…"),
                                    )
                                })
                                .when_some(session_id, |d, sid| {
                                    d.child(
                                        div()
                                            .id(("inbox-jump", ix))
                                            .px_2()
                                            .py_0p5()
                                            .rounded_md()
                                            .bg(rgb(palette.s2))
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line2))
                                            .text_color(rgb(palette.fg2))
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                (this.on_jump_session)(sid.clone());
                                            }))
                                            .child("세션"),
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
                                                cx.stop_propagation();
                                                this.busy_item_id =
                                                    Some(item_for_approve.id.clone());
                                                (this.on_decide)(item_for_approve.clone(), true);
                                                cx.notify();
                                            }))
                                            .child("승인"),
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
                                            .font_weight(FontWeight::MEDIUM)
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.busy_item_id = Some(item_for_deny.id.clone());
                                                (this.on_decide)(item_for_deny.clone(), false);
                                                cx.notify();
                                            }))
                                            .child("거절"),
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
                                            .hover(|s| s.bg(rgb(palette.s3)))
                                            .border_1()
                                            .border_color(rgba(palette.line))
                                            .text_color(rgb(palette.fg3))
                                            .cursor_pointer()
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                cx.stop_propagation();
                                                this.busy_item_id = Some(id_for_dismiss.clone());
                                                (this.on_dismiss)(id_for_dismiss.clone());
                                                cx.notify();
                                            }))
                                            .child("숨기기"),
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
                        .child(body_preview),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1p5()
                        .overflow_hidden()
                        .child(status_badge(palette, kind_spec))
                        .child(status_badge(palette, prio_spec))
                        .when(af_managed, |d| {
                            d.child(render_managed_readonly_chip(palette))
                        }),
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

    #[test]
    fn maps_inbox_kinds_and_priorities_to_korean_badges() {
        assert_eq!(inbox_kind_spec("pr_review").label, "병합 검토");
        assert_eq!(inbox_kind_spec("spec_approval").label, "스펙 승인");
        assert_eq!(inbox_kind_spec("run_failed").label, "실행 막힘");
        assert_eq!(inbox_kind_spec("approval").label, "확인 필요");

        assert_eq!(priority_badge_spec("urgent").label, "긴급");
        assert_eq!(priority_badge_spec("high").label, "높음");
        assert_eq!(priority_badge_spec("normal").label, "보통");
        assert_eq!(priority_badge_spec("low").label, "낮음");

        let items = vec![
            sample_item("i-1", "approval", "open"),
            sample_item("i-2", "question", "open"),
            sample_item("i-3", "message", "open"),
            sample_item("i-4", "automation_result", "open"),
            sample_item("i-5", "approval", "resolved"),
        ];
        assert_eq!(count_actionable_inbox_items(&items), 2);
    }
}
