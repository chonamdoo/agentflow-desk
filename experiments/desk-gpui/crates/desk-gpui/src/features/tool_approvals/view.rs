use std::rc::Rc;

use desk_protocol::tool_approvals::ToolApprovalDecision;
use gpui::{
    App, Div, FontWeight, Hsla, InteractiveElement, KeyDownEvent, MouseButton, ParentElement, Rgba,
    SharedString, Stateful, StatefulInteractiveElement, Styled, div, prelude::FluentBuilder, px,
    rgb, rgba,
};

use super::ApprovalFocus;
use crate::session_question_card::{handle_tab_key, is_plain_activation_key};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, amber_rimmed_card, component_size,
    danger_pill_colors, primary_action_style, radius, space, status_pill, type_scale,
};
use crate::thread_pane::THREAD_READING_MAX_WIDTH_PX;
use crate::ui_components::{
    render_muted_note_panel, render_secondary_button, render_section_caption_bold,
};

const CARD_CHROME_PX: f32 = 190.0;
const INPUT_MIN_PX: f32 = 72.0;
const INPUT_MAX_PX: f32 = 280.0;
const DOCK_SHARE: f32 = 0.5;

pub(crate) type DecideHandler = Rc<dyn Fn(&str, ToolApprovalDecision, &mut App)>;
pub(crate) type RetryHandler = Rc<dyn Fn(&mut App)>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolInputText {
    pub label: String,
    pub text: String,
    pub cut: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolApprovalCard {
    pub approval_id: String,
    pub tool: String,
    pub provider: String,
    pub risk: String,
    pub risk_tone: StatusTone,
    pub input: Vec<ToolInputText>,
    pub folder: Option<String>,
    pub timing: Option<String>,
    pub notice: Option<String>,
    pub can_approve: bool,
    pub can_deny: bool,
    pub sending: Option<ToolApprovalDecision>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToolApprovalResult {
    pub approval_id: String,
    pub tool: String,
    pub text: String,
    pub tone: StatusTone,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ToolApprovalDock {
    pub cards: Vec<ToolApprovalCard>,
    pub results: Vec<ToolApprovalResult>,
    pub read_error: Option<String>,
}

pub(crate) struct DockFrame<'a> {
    pub viewport_height: f32,
    pub palette: &'static ThemePalette,
    pub focus: &'a dyn Fn(&str) -> Option<ApprovalFocus>,
    pub on_decide: DecideHandler,
    pub on_retry: RetryHandler,
}

fn element_id(part: &str, approval_id: &str) -> SharedString {
    format!("tool-approval-{part}-{approval_id}").into()
}

fn text_line(text: String, color: u32) -> Div {
    div()
        .w_full()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(color))
        .child(text)
}

pub(crate) fn render_tool_approval_dock(
    dock: &ToolApprovalDock,
    frame: DockFrame<'_>,
) -> Option<Div> {
    if dock.cards.is_empty() && dock.results.is_empty() && dock.read_error.is_none() {
        return None;
    }
    let palette = frame.palette;
    let dock_max = (frame.viewport_height * DOCK_SHARE).max(CARD_CHROME_PX + INPUT_MIN_PX);
    let input_max = (dock_max - CARD_CHROME_PX).clamp(INPUT_MIN_PX, INPUT_MAX_PX);
    let mut list = div()
        .w_full()
        .max_w(px(THREAD_READING_MAX_WIDTH_PX))
        .mx_auto()
        .flex()
        .flex_col()
        .gap(px(space::S2U));
    if let Some(reason) = &dock.read_error {
        let retry = frame.on_retry.clone();
        list = list.child(
            render_muted_note_panel(palette)
                .flex_shrink_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(reason.clone())
                .child(
                    render_secondary_button("tool-approvals-retry", "다시 불러오기", palette)
                        .on_click(move |_, _, cx| retry(cx)),
                ),
        );
    }
    for result in &dock.results {
        list = list.child(render_result(result, palette));
    }
    for card in &dock.cards {
        list = list.child(render_card(card, &frame, input_max));
    }
    Some(
        div()
            .w_full()
            .flex_shrink_0()
            .px(px(space::S4U))
            .py(px(space::S2U))
            .child(
                div()
                    .id("tool-approvals")
                    .block()
                    .w_full()
                    .max_h(px(dock_max))
                    .overflow_y_scroll()
                    .child(list),
            ),
    )
}

fn render_result(result: &ToolApprovalResult, palette: &'static ThemePalette) -> Stateful<Div> {
    render_muted_note_panel(palette)
        .id(element_id("result", &result.approval_id))
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .child(status_pill(palette, "●", result.text.clone(), result.tone))
        .child(
            div()
                .max_w_full()
                .text_color(rgb(palette.fg2))
                .child(result.tool.clone()),
        )
}

fn render_card(card: &ToolApprovalCard, frame: &DockFrame<'_>, input_max: f32) -> Stateful<Div> {
    let palette = frame.palette;
    let mut body = amber_rimmed_card(palette)
        .id(element_id("card", &card.approval_id))
        .w_full()
        .px(px(space::S4U))
        .py(px(space::S3_5U))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(render_heading(card, palette));
    if !card.input.is_empty() {
        body = body.child(render_input(card, palette, input_max));
    }
    if let Some(folder) = &card.folder {
        body = body.child(text_line(format!("작업 폴더 {folder}"), palette.fg3));
    }
    if let Some(timing) = &card.timing {
        body = body.child(text_line(timing.clone(), palette.fg3));
    }
    if let Some(notice) = &card.notice {
        body = body.child(
            text_line(notice.clone(), palette.fg).id(element_id("notice", &card.approval_id)),
        );
    }
    body.child(render_actions(card, frame))
}

fn render_heading(card: &ToolApprovalCard, palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .text_size(px(type_scale::legacy::T12))
        .child(
            div()
                .flex_shrink_0()
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.needs))
                .child("◉ 승인 필요"),
        )
        .child(
            div()
                .max_w_full()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(card.tool.clone()),
        )
        .child(
            div()
                .max_w_full()
                .text_color(rgb(palette.fg3))
                .child(card.provider.clone()),
        )
        .child(status_pill(palette, "●", card.risk.clone(), card.risk_tone))
}

fn render_input(
    card: &ToolApprovalCard,
    palette: &'static ThemePalette,
    input_max: f32,
) -> Stateful<Div> {
    let mut lines = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .p(px(space::S2_5U));
    for line in &card.input {
        lines = lines
            .child(render_section_caption_bold(palette).child(line.label.clone()))
            .child(text_line(line.text.clone(), palette.fg).font_family(MONO_FONT_FAMILY));
        if let Some(cut) = &line.cut {
            lines = lines.child(text_line(cut.clone(), palette.fg3));
        }
    }
    div()
        .id(element_id("input", &card.approval_id))
        .block()
        .w_full()
        .flex_shrink_0()
        .max_h(px(input_max))
        .overflow_y_scroll()
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .child(lines)
}

struct ActionLook {
    label: &'static str,
    bg: Rgba,
    fg: Rgba,
    border: Rgba,
}

fn render_actions(card: &ToolApprovalCard, frame: &DockFrame<'_>) -> Div {
    let palette = frame.palette;
    let (off_bg, off_fg) = primary_action_style(palette, false);
    let (approve_bg, approve_fg) = primary_action_style(palette, card.can_approve);
    let (deny_fg, deny_bg, deny_border) = if card.can_deny {
        danger_pill_colors(palette)
    } else {
        (off_fg, off_bg, off_bg)
    };
    let sending = |decision| card.sending == Some(decision);
    let focus = (frame.focus)(&card.approval_id);
    let deny = render_action(
        card,
        ToolApprovalDecision::Deny,
        ActionLook {
            label: if sending(ToolApprovalDecision::Deny) {
                "거절하는 중…"
            } else {
                "거절"
            },
            bg: deny_bg,
            fg: deny_fg,
            border: deny_border,
        },
        card.can_deny,
        focus.as_ref(),
        frame,
    );
    let approve = render_action(
        card,
        ToolApprovalDecision::Approve,
        ActionLook {
            label: if sending(ToolApprovalDecision::Approve) {
                "승인하는 중…"
            } else {
                "승인"
            },
            bg: approve_bg,
            fg: approve_fg,
            border: approve_bg,
        },
        card.can_approve,
        focus.as_ref(),
        frame,
    );
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_end()
        .gap(px(space::S2U))
        .child(deny)
        .child(approve)
}

fn render_action(
    card: &ToolApprovalCard,
    decision: ToolApprovalDecision,
    look: ActionLook,
    enabled: bool,
    focus: Option<&ApprovalFocus>,
    frame: &DockFrame<'_>,
) -> Stateful<Div> {
    let palette = frame.palette;
    let part = match decision {
        ToolApprovalDecision::Approve => "approve",
        ToolApprovalDecision::Deny => "deny",
    };
    let fg: Hsla = look.fg.into();
    let button = div()
        .id(element_id(part, &card.approval_id))
        .h(px(component_size::INLINE_ACTION_HEIGHT))
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .rounded(px(radius::MD))
        .bg(look.bg)
        .border_1()
        .border_color(look.border)
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(type_scale::legacy::T12))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(fg)
        .whitespace_nowrap()
        .child(look.label);
    if !enabled {
        return button;
    }
    let on_click = frame.on_decide.clone();
    let on_key = frame.on_decide.clone();
    let click_id = card.approval_id.clone();
    let key_id = card.approval_id.clone();
    let handle = focus.map(|focus| match decision {
        ToolApprovalDecision::Approve => focus.approve.clone(),
        ToolApprovalDecision::Deny => focus.deny.clone(),
    });
    button
        .cursor_pointer()
        .hover(|s| s.shadow(palette.lift_2()))
        .active(|s| s.shadow(palette.lift_1()))
        .when_some(handle, |d, handle| {
            d.track_focus(&handle)
                .tab_stop(true)
                .tab_index(0)
                .focus(|s| {
                    s.border_color(palette.active_border())
                        .shadow(palette.lift_2())
                })
        })
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            on_click(&click_id, decision, cx);
        })
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if handle_tab_key(event, window) {
                cx.stop_propagation();
            } else if is_plain_activation_key(event) {
                cx.stop_propagation();
                on_key(&key_id, decision, cx);
            }
        })
}
