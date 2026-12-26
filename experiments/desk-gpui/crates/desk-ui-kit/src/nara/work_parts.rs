use gpui::{
    AnyElement, Div, FontWeight, Hsla, IntoElement, ParentElement, Styled, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, component_size, nara_layout, radius, space, type_scale};

use super::{
    PartState, RowState, apply_nara_row_style, render_action_button, render_card_shell,
    render_part_label, render_skeleton_bar,
};

pub struct NaraRow {
    pub title: String,
    pub subtitle: String,
    pub trailing: String,
    pub state: RowState,
    pub waiting: bool,
}

pub fn nara_row(row: NaraRow, palette: &ThemePalette) -> Div {
    let base = div()
        .w_full()
        .min_h(px(nara_layout::HOST_SERVER_ROW_HEIGHT_PX))
        .px(px(space::S2_5U))
        .py(px(space::S1_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .size(px(nara_layout::STATUS_DOT_PX))
                .flex_shrink_0()
                .rounded(px(radius::PILL))
                .bg(if row.waiting {
                    rgb(palette.needs)
                } else {
                    rgb(palette.fg4)
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(row.state.text_color(palette, row.waiting))
                        .child(row.title),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg4))
                        .child(row.subtitle),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(if row.waiting {
                    rgb(palette.needs)
                } else {
                    rgb(palette.fg3)
                })
                .child(row.trailing),
        );
    apply_nara_row_style(base, row.state, palette)
}

pub struct NaraViewFrame {
    pub title: String,
    pub body: AnyElement,
    pub quote_label: String,
    pub state: PartState,
}

pub fn nara_view(view: NaraViewFrame, palette: &ThemePalette) -> Div {
    let body = match view.state {
        PartState::Empty => div()
            .p(px(space::S4U))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(rgb(palette.fg3))
            .child("볼 것이 없어요.")
            .into_any_element(),
        PartState::Loading => div()
            .p(px(space::S4U))
            .child(render_skeleton_bar(palette))
            .into_any_element(),
        _ => view.body,
    };

    render_card_shell(palette, false)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(nara_layout::ZERO_PX))
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(view.title),
                )
                .child(render_action_button(
                    &view.quote_label,
                    false,
                    false,
                    palette,
                )),
        )
        .child(body)
}

pub struct NaraSiftCard {
    pub title: String,
    pub reason: String,
    pub remaining: usize,
    pub ai_guess: bool,
    pub state: PartState,
}

pub fn nara_sift(sift: NaraSiftCard, palette: &ThemePalette) -> Div {
    render_card_shell(palette, false)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(nara_layout::ZERO_PX))
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(sift.title),
                )
                .child(render_part_label(
                    &format!("남은 {}", sift.remaining),
                    palette,
                )),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(if sift.ai_guess {
                    format!("추측 · {}", sift.reason)
                } else {
                    sift.reason
                }),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(render_action_button(
                    "확정",
                    true,
                    sift.state == PartState::Offline,
                    palette,
                ))
                .child(render_action_button("보류", false, false, palette)),
        )
}

pub struct NaraSentRow {
    pub recipient: String,
    pub summary: String,
    pub delivery_status: String,
    pub action_label: String,
    pub state: PartState,
}

pub fn nara_sent(sent: NaraSentRow, palette: &ThemePalette) -> Div {
    render_card_shell(palette, false).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S3U))
            .child(
                div()
                    .flex_1()
                    .min_w(px(nara_layout::ZERO_PX))
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.fg))
                            .child(format!("{} · {}", sent.recipient, sent.delivery_status)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(sent.summary),
                    ),
            )
            .child(render_action_button(
                &sent.action_label,
                false,
                sent.state == PartState::Offline,
                palette,
            )),
    )
}

pub struct NaraHistRow {
    pub timestamp: String,
    pub summary: String,
    pub actor: String,
    pub revertable: bool,
    pub non_revert_reason: Option<String>,
}

pub fn nara_hist(hist: NaraHistRow, palette: &ThemePalette) -> Div {
    let trailing = if hist.revertable {
        render_action_button("되돌리기", false, false, palette)
    } else {
        render_part_label(
            hist.non_revert_reason
                .as_deref()
                .unwrap_or("되돌릴 수 없음"),
            palette,
        )
    };
    div()
        .w_full()
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .rounded(px(radius::SM))
        .bg(rgba(palette.hov))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .flex_col()
                .gap(px(space::S0_5U))
                .child(
                    div()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(hist.summary),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(format!("{} · {}", hist.timestamp, hist.actor)),
                ),
        )
        .child(trailing)
}

pub struct NaraNumCard {
    pub label: String,
    pub value: Option<String>,
    pub unit: String,
    pub comparison: String,
    pub limit_ratio: Option<f32>,
    pub measured_at: Option<String>,
}

pub fn nara_num(num: NaraNumCard, palette: &ThemePalette) -> Div {
    let value_text = num
        .value
        .map(|v| format!("{v} {}", num.unit))
        .unwrap_or_else(|| "값 없음".to_string());
    let mut card = render_card_shell(palette, false)
        .child(render_part_label(&num.label, palette))
        .child(
            div()
                .text_size(px(type_scale::H2))
                .line_height(px(type_scale::LH_H2))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(palette.fg))
                .child(value_text),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(num.comparison),
        );
    if let Some(ratio) = num.limit_ratio {
        let fill_pct = ratio.clamp(0.0, 1.0);
        card = card.child(
            div()
                .w_full()
                .h(px(nara_layout::PROGRESS_BAR_HEIGHT_PX))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .overflow_hidden()
                .child(
                    div()
                        .h_full()
                        .w(gpui::relative(fill_pct))
                        .rounded(px(radius::PILL))
                        .bg(rgb(palette.fg)),
                ),
        );
    }
    if let Some(measured) = num.measured_at {
        card = card.child(render_part_label(&measured, palette));
    }
    card
}

pub struct NaraCalItem {
    pub day_label: String,
    pub time_label: String,
    pub summary: String,
    pub state: PartState,
}

pub fn nara_cal(item: NaraCalItem, palette: &ThemePalette) -> Div {
    let dot_color = match item.state {
        PartState::Waiting => rgb(palette.needs),
        PartState::Failed => rgb(palette.failed),
        PartState::Done => rgb(palette.fg4),
        _ => rgb(palette.fg),
    };
    div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .gap(px(space::S3U))
        .child(
            div()
                .w(px(nara_layout::MEDIA_THUMB_PX))
                .flex_shrink_0()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(item.day_label),
        )
        .child(
            div()
                .size(px(nara_layout::STATUS_DOT_PX))
                .flex_shrink_0()
                .rounded(px(radius::PILL))
                .bg(dot_color),
        )
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(if item.state == PartState::Done {
                    rgb(palette.fg3)
                } else {
                    rgb(palette.fg)
                })
                .child(item.summary),
        )
        .child(render_part_label(&item.time_label, palette))
}

pub struct NaraPickMenu {
    pub search_placeholder: String,
    pub options: Vec<(String, bool)>,
    pub state: PartState,
}

pub fn nara_pick(pick: NaraPickMenu, palette: &ThemePalette) -> Div {
    let mut box_div = render_card_shell(palette, false).child(
        div()
            .w_full()
            .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s2))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(icon_svg(
                IconName::Search,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.fg3)),
            ))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(rgb(palette.fg3))
                    .child(pick.search_placeholder),
            ),
    );
    if pick.options.is_empty() || pick.state == PartState::Empty {
        return box_div.child(render_part_label("찾는 것이 없어요.", palette));
    }
    for (label, selected) in pick.options {
        let row = div()
            .w_full()
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::SM))
            .flex()
            .items_center()
            .justify_between()
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .child(label),
            )
            .children(selected.then(|| {
                icon_svg(
                    IconName::Check,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg)),
                )
            }));
        box_div = box_div.child(apply_nara_row_style(
            row,
            if selected {
                RowState::Selected
            } else {
                RowState::Normal
            },
            palette,
        ));
    }
    box_div
}

pub struct NaraFormRow {
    pub label: String,
    pub value: String,
    pub error: Option<String>,
    pub summary_sentence: Option<String>,
    pub state: PartState,
}

pub fn nara_form(form: NaraFormRow, palette: &ThemePalette) -> Div {
    let mut wrap = div().w_full().flex().flex_col().gap(px(space::S1U));
    if let Some(summary) = form.summary_sentence {
        wrap = wrap.child(render_part_label(&summary, palette));
    }
    wrap = wrap.child(
        div()
            .w_full()
            .min_h(px(nara_layout::HOST_SERVER_ROW_HEIGHT_PX))
            .px(px(space::S3U))
            .py(px(space::S2U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S3U))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg))
                    .child(form.label),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .text_color(if form.state == PartState::Offline {
                        rgb(palette.fg4)
                    } else {
                        rgb(palette.fg2)
                    })
                    .child(form.value),
            ),
    );
    if let Some(err) = form.error {
        wrap = wrap.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.failed))
                .child(err),
        );
    }
    wrap
}

pub struct NaraStopControl {
    pub scope_label: String,
    pub stop_all: bool,
    pub outcome_summary: Option<String>,
    pub state: PartState,
}

pub fn nara_stop(stop: NaraStopControl, palette: &ThemePalette) -> Div {
    let label = if stop.stop_all {
        format!("{} (한 번 더 확인)", stop.scope_label)
    } else {
        stop.scope_label
    };
    let mut wrap = render_card_shell(palette, false).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(label),
            )
            .child(render_action_button(
                if stop.state == PartState::Done {
                    "다시 켜기"
                } else {
                    "멈추기"
                },
                stop.stop_all,
                stop.state == PartState::Offline,
                palette,
            )),
    );
    if let Some(summary) = stop.outcome_summary {
        wrap = wrap.child(render_part_label(&summary, palette));
    }
    wrap
}
