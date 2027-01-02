use gpui::{
    AnyElement, Div, ElementId, FontWeight, Hsla, InteractiveElement, IntoElement, ParentElement,
    SharedString, Stateful, Styled, div, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, component_size, nara_layout, opacity, radius, space, type_scale};

use super::{
    NaraDisplayLang, PartState, RowState, apply_nara_row_style, render_action_button,
    render_card_shell, render_part_label, render_skeleton_bar,
};

pub enum NaraRowLeading {
    None,
    StatusDot,
    Icon(IconName),
    Element(AnyElement),
}

pub struct NaraRow {
    pub title: String,
    pub subtitle: String,
    pub trailing: String,
    pub state: RowState,
    pub waiting: bool,
    pub part_state: PartState,
    pub trailing_slot: Option<AnyElement>,
}

pub fn nara_row(row: NaraRow, palette: &ThemePalette) -> Div {
    nara_row_with_leading(row, NaraRowLeading::StatusDot, palette)
}

pub fn nara_row_with_leading(row: NaraRow, leading: NaraRowLeading, palette: &ThemePalette) -> Div {
    if row.part_state == PartState::Loading {
        return div()
            .w_full()
            .min_h(px(component_size::CONTROL_MD))
            .px(px(space::S2U))
            .py(px(space::S2U))
            .flex()
            .items_center()
            .child(render_skeleton_bar(palette));
    }
    let trailing_el = match row.trailing_slot {
        Some(slot) => div().flex_shrink_0().child(slot),
        None => div()
            .flex_shrink_0()
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(if row.waiting {
                rgb(palette.needs)
            } else {
                rgb(palette.fg3)
            })
            .child(row.trailing),
    };
    let leading_el = match leading {
        NaraRowLeading::None => None,
        NaraRowLeading::StatusDot => Some(
            div()
                .size(px(nara_layout::STATUS_DOT_PX))
                .flex_shrink_0()
                .rounded(px(radius::PILL))
                .bg(if row.part_state == PartState::Failed {
                    rgb(palette.failed)
                } else if row.waiting {
                    rgb(palette.needs)
                } else {
                    rgb(palette.fg4)
                })
                .into_any_element(),
        ),
        NaraRowLeading::Icon(icon) => Some(
            div()
                .size(px(component_size::ICON_LG))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(
                    icon,
                    component_size::ICON_MD,
                    Hsla::from(rgb(if row.part_state == PartState::Failed {
                        palette.failed
                    } else {
                        palette.fg3
                    })),
                ))
                .into_any_element(),
        ),
        NaraRowLeading::Element(el) => Some(
            div()
                .size(px(component_size::ICON_LG))
                .flex_shrink_0()
                .flex()
                .items_center()
                .justify_center()
                .child(el)
                .into_any_element(),
        ),
    };
    let has_subtitle = !row.subtitle.is_empty();
    let mut text_col = div()
        .flex_1()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .child(
            div()
                .truncate()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .font_weight(FontWeight::MEDIUM)
                .text_color(row.state.text_color(palette, row.waiting))
                .child(row.title),
        );
    if has_subtitle {
        text_col = text_col.child(
            div()
                .truncate()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg3))
                .child(row.subtitle),
        );
    }
    let mut base = div()
        .w_full()
        .min_h(px(component_size::CONTROL_MD))
        .px(px(space::S2U))
        .py(px(if has_subtitle { space::S2U } else { space::S1U }))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U));
    if let Some(el) = leading_el {
        base = base.child(el);
    }
    let base = base.child(text_col).child(trailing_el);
    apply_nara_row_style(base, row.state, palette)
}

pub struct NaraViewFrame {
    pub title: String,
    pub body: AnyElement,
    pub quote_label: String,
    pub state: PartState,
    pub lang: NaraDisplayLang,
}

pub fn nara_view(view: NaraViewFrame, palette: &ThemePalette) -> Div {
    let quote_label = view.quote_label;
    let trailing = (!quote_label.trim().is_empty())
        .then(|| render_action_button(&quote_label, false, false, palette).into_any_element());
    nara_view_with_slots(
        view.title, view.state, view.lang, false, trailing, view.body, palette,
    )
}

pub fn nara_view_with_slots(
    title: String,
    state: PartState,
    lang: NaraDisplayLang,
    focused: bool,
    header_trailing: Option<AnyElement>,
    body: AnyElement,
    palette: &ThemePalette,
) -> Div {
    let body = match state {
        PartState::Empty => div()
            .p(px(space::S4U))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(rgb(palette.fg3))
            .child(lang.text("볼 것이 없어요.", "Nothing to show."))
            .into_any_element(),
        PartState::Loading => div()
            .p(px(space::S4U))
            .child(render_skeleton_bar(palette))
            .into_any_element(),
        _ => body,
    };

    let mut header = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(title),
        );
    if let Some(slot) = header_trailing {
        header = header.child(div().flex_shrink_0().child(slot));
    }

    render_card_shell(palette, focused)
        .child(header)
        .child(body)
}

pub struct NaraSiftCard {
    pub title: String,
    pub reason: String,
    pub remaining: usize,
    pub ai_guess: bool,
    pub state: PartState,
    pub lang: NaraDisplayLang,
}

pub fn nara_sift(sift: NaraSiftCard, palette: &ThemePalette) -> Div {
    let lang = sift.lang;
    let offline = sift.state == PartState::Offline;
    let actions = div()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .child(render_action_button(
            lang.text("확정", "Confirm"),
            true,
            offline,
            palette,
        ))
        .child(render_action_button(
            lang.text("보류", "Hold"),
            false,
            false,
            palette,
        ))
        .into_any_element();
    nara_sift_with_actions(sift, false, Some(actions), palette)
}

pub fn nara_sift_with_actions(
    sift: NaraSiftCard,
    focused: bool,
    actions_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let mut card = render_card_shell(palette, focused)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(nara_layout::ZERO_PX))
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(sift.title),
                )
                .child(render_part_label(
                    &format!("{} {}", sift.lang.text("남은", "Remaining"), sift.remaining),
                    palette,
                )),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(if sift.ai_guess {
                    format!("{} · {}", sift.lang.text("추측", "Estimate"), sift.reason)
                } else {
                    sift.reason
                }),
        );
    if let Some(slot) = actions_slot {
        card = card.child(div().flex().items_center().gap(px(space::S2U)).child(slot));
    }
    card
}

pub struct NaraSentRow {
    pub recipient: String,
    pub summary: String,
    pub delivery_status: String,
    pub action_label: String,
    pub state: PartState,
}

pub fn nara_sent(sent: NaraSentRow, palette: &ThemePalette) -> Div {
    let fallback = (!sent.action_label.trim().is_empty()).then(|| {
        render_action_button(
            &sent.action_label,
            false,
            sent.state == PartState::Offline,
            palette,
        )
        .into_any_element()
    });
    nara_sent_with_actions(sent, None, false, fallback, palette)
}

pub fn nara_sent_with_actions(
    sent: NaraSentRow,
    blocked_reason: Option<String>,
    focused: bool,
    actions_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let mut info = div()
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
        );
    if let Some(reason) = blocked_reason.filter(|s| !s.trim().is_empty()) {
        info = info.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(reason),
        );
    }
    let mut row = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
        .child(info);
    if let Some(slot) = actions_slot {
        row = row.child(div().flex_shrink_0().child(slot));
    }
    render_card_shell(palette, focused).child(row)
}

pub struct NaraHistRow {
    pub timestamp: String,
    pub summary: String,
    pub actor: String,
    pub revertable: bool,
    pub non_revert_reason: Option<String>,
    pub state: PartState,
    pub lang: NaraDisplayLang,
}

pub fn nara_hist(hist: NaraHistRow, palette: &ThemePalette) -> Div {
    nara_hist_with_actions(hist, false, None, palette)
}

pub fn nara_hist_with_actions(
    hist: NaraHistRow,
    focused: bool,
    trailing_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    if hist.state == PartState::Loading {
        return div()
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .px(px(space::S2_5U))
            .py(px(space::S2U))
            .child(render_skeleton_bar(palette));
    }
    let row_state = if focused {
        RowState::Focused
    } else {
        RowState::Normal
    };
    let reason_label = (!hist.revertable)
        .then(|| {
            hist.non_revert_reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| hist.lang.text("되돌릴 수 없음", "Cannot undo"))
        })
        .map(str::to_string);
    let mut row = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .rounded(px(radius::SM))
        .flex()
        .flex_wrap()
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
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(hist.summary),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(
                            [hist.timestamp.trim(), hist.actor.trim()]
                                .into_iter()
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                                .join(" · "),
                        ),
                ),
        );
    match (trailing_slot, reason_label) {
        (Some(slot), Some(reason)) => {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(render_part_label(&reason, palette))
                    .child(slot),
            );
        }
        (Some(slot), None) => {
            row = row.child(div().flex_shrink_0().child(slot));
        }
        (None, Some(reason)) => {
            row = row.child(
                div()
                    .flex_shrink_0()
                    .child(render_part_label(&reason, palette)),
            );
        }
        (None, None) => {
            row = row.child(div().flex_shrink_0().child(render_action_button(
                hist.lang.text("되돌리기", "Undo"),
                false,
                hist.state == PartState::Offline,
                palette,
            )));
        }
    }
    apply_nara_row_style(row, row_state, palette).bg(rgba(palette.hov))
}

pub struct NaraNumCard {
    pub label: String,
    pub value: Option<String>,
    pub unit: String,
    pub comparison: String,
    pub limit_ratio: Option<f32>,
    pub measured_at: Option<String>,
    pub state: PartState,
    pub lang: NaraDisplayLang,
}

pub fn nara_num(num: NaraNumCard, palette: &ThemePalette) -> Div {
    nara_num_with_body(num, false, None, palette)
}

pub(crate) fn format_nara_num_value(
    state: PartState,
    value: Option<&str>,
    unit: &str,
    lang: NaraDisplayLang,
) -> String {
    match (state, value) {
        (PartState::Failed, _) => lang.text("불러오지 못함", "Failed to load").to_string(),
        (_, Some(v)) if unit.trim().is_empty() => v.to_string(),
        (_, Some(v)) => format!("{v} {unit}"),
        (_, None) => lang.text("값 없음", "No value").to_string(),
    }
}

pub fn nara_num_with_body(
    num: NaraNumCard,
    focused: bool,
    body_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let label_row = div()
        .w_full()
        .min_w_0()
        .overflow_hidden()
        .child(render_part_label(&num.label, palette));
    if num.state == PartState::Loading {
        return render_card_shell(palette, focused)
            .child(label_row)
            .child(render_skeleton_bar(palette));
    }
    let mut card = render_card_shell(palette, focused).child(label_row);
    if let Some(body) = body_slot {
        return card.child(body);
    }
    let value_text = format_nara_num_value(num.state, num.value.as_deref(), &num.unit, num.lang);
    card = card.child(
        div()
            .text_size(px(type_scale::H2))
            .line_height(px(type_scale::LH_H2))
            .font_weight(FontWeight::BOLD)
            .text_color(rgb(palette.fg))
            .overflow_hidden()
            .whitespace_nowrap()
            .child(value_text),
    );
    if !num.comparison.trim().is_empty() {
        card = card.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(num.comparison),
        );
    }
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
    let time_label = item.time_label.clone();
    nara_cal_with_slots(
        item,
        false,
        Some(render_part_label(&time_label, palette).into_any_element()),
        palette,
    )
}

pub fn nara_cal_with_slots(
    item: NaraCalItem,
    focused: bool,
    trailing_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let dot_color = match item.state {
        PartState::Waiting => rgb(palette.needs),
        PartState::Failed => rgb(palette.failed),
        PartState::Done => rgb(palette.fg4),
        _ => rgb(palette.fg),
    };
    let mut row = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border(px(crate::theme::border::FOCUS))
        .border_color(if focused {
            rgb(palette.ring)
        } else {
            rgba(palette.line)
        })
        .flex()
        .items_center()
        .gap(px(space::S3U));
    if !item.day_label.trim().is_empty() {
        row = row.child(
            div()
                .w(px(nara_layout::MEDIA_THUMB_PX))
                .flex_shrink_0()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(item.day_label),
        );
    }
    row = row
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
        );
    if let Some(slot) = trailing_slot {
        row = row.child(div().flex_shrink_0().child(slot));
    }
    row
}

pub struct NaraPickMenu {
    pub search_placeholder: String,
    pub options: Vec<(String, bool)>,
    pub state: PartState,
    pub lang: NaraDisplayLang,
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
    if pick.state == PartState::Loading {
        return box_div.child(render_skeleton_bar(palette));
    }
    if pick.state == PartState::Failed {
        return box_div
            .child(render_part_label(
                pick.lang
                    .text("목록을 불러오지 못했어요.", "Failed to load list."),
                palette,
            ))
            .child(render_action_button(
                pick.lang.text("다시 시도", "Retry"),
                false,
                false,
                palette,
            ));
    }
    if pick.options.is_empty() || pick.state == PartState::Empty {
        return box_div.child(render_part_label(
            pick.lang.text("찾는 것이 없어요.", "No matches."),
            palette,
        ));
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

pub fn nara_pick_with_slot(
    title: String,
    pick: NaraPickMenu,
    focused: bool,
    header_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let mut box_div = render_card_shell(palette, focused);
    if !title.trim().is_empty() || header_slot.is_some() {
        let mut hdr = div()
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(type_scale::UI))
                    .line_height(px(type_scale::LH_UI))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(palette.fg))
                    .child(title),
            );
        if let Some(slot) = header_slot {
            hdr = hdr.child(div().flex_shrink_0().child(slot));
        }
        box_div = box_div.child(hdr);
    }
    if !pick.search_placeholder.trim().is_empty() {
        box_div = box_div.child(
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
    }
    if pick.state == PartState::Loading {
        return box_div.child(render_skeleton_bar(palette));
    }
    if pick.state == PartState::Failed {
        return box_div
            .child(render_part_label(
                pick.lang
                    .text("목록을 불러오지 못했어요.", "Failed to load list."),
                palette,
            ))
            .child(render_action_button(
                pick.lang.text("다시 시도", "Retry"),
                false,
                false,
                palette,
            ));
    }
    if pick.options.is_empty() || pick.state == PartState::Empty {
        return box_div.child(render_part_label(
            pick.lang.text("찾는 것이 없어요.", "No matches."),
            palette,
        ));
    }
    for (label, selected) in pick.options {
        let row = div()
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .px(px(space::S2_5U))
            .py(px(space::S1_5U))
            .rounded(px(radius::SM))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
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
            .border(px(crate::theme::border::HAIRLINE))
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

pub fn nara_form_with_slot(
    form: NaraFormRow,
    focused: bool,
    value_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let mut text_col = div()
        .flex_1()
        .min_w(px(space::S9U + space::S9U + space::S9U + space::S9U))
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S0_5U))
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .child(form.label),
        );
    if let Some(summary) = form.summary_sentence {
        text_col = text_col.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(summary),
        );
    }
    let trailing = match value_slot {
        Some(slot) => div()
            .flex_shrink_0()
            .max_w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .gap(px(space::S1_5U))
            .child(slot),
        None => div()
            .flex_shrink_0()
            .max_w_full()
            .whitespace_nowrap()
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(if form.state == PartState::Offline {
                rgb(palette.fg4)
            } else {
                rgb(palette.fg2)
            })
            .child(form.value),
    };
    let row = apply_nara_row_style(
        div()
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .py(px(space::S1_5U))
            .px(px(space::S1_5U))
            .rounded(px(radius::SM))
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(space::S3U))
            .child(text_col)
            .child(trailing),
        if focused {
            RowState::Focused
        } else {
            RowState::Normal
        },
        palette,
    );
    let mut wrap = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(row);
    if let Some(err) = form.error {
        wrap = wrap.child(
            div()
                .px(px(space::S1_5U))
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
    pub lang: NaraDisplayLang,
    pub actions_slot: Option<AnyElement>,
}

pub fn nara_stop(stop: NaraStopControl, palette: &ThemePalette) -> Div {
    let label = if stop.stop_all {
        format!(
            "{} ({})",
            stop.scope_label,
            stop.lang.text("한 번 더 확인", "Confirm once more")
        )
    } else {
        stop.scope_label
    };
    let action_el = match stop.actions_slot {
        Some(slot) => div().flex_shrink_0().child(slot),
        None => div().child(render_action_button(
            if stop.state == PartState::Done {
                stop.lang.text("다시 켜기", "Resume")
            } else {
                stop.lang.text("멈추기", "Stop")
            },
            stop.stop_all,
            stop.state == PartState::Offline,
            palette,
        )),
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
            .child(action_el),
    );
    if let Some(summary) = stop.outcome_summary {
        wrap = wrap.child(render_part_label(&summary, palette));
    }
    wrap
}

pub fn nara_stop_inline(stop: NaraStopControl, focused: bool, palette: &ThemePalette) -> Div {
    let dot_color = match stop.state {
        PartState::Failed => rgb(palette.failed),
        PartState::Waiting | PartState::Running => rgb(palette.needs),
        PartState::Done => rgb(palette.done),
        _ => rgb(palette.fg4),
    };
    let mut row = div()
        .max_w_full()
        .min_w(px(space::S8U))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border(px(crate::theme::border::FOCUS))
        .border_color(if focused {
            rgb(palette.ring)
        } else {
            rgba(palette.line)
        })
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .size(px(nara_layout::STATUS_DOT_PX))
                        .flex_shrink_0()
                        .rounded(px(radius::PILL))
                        .bg(dot_color),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .text_color(rgb(palette.fg))
                        .child(stop.scope_label),
                ),
        );
    if let Some(slot) = stop.actions_slot {
        row = row.child(slot);
    }
    row
}

pub fn nara_unavailable_feature_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    reason: impl Into<SharedString>,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .opacity(opacity::MUTED)
                .child(icon_svg(
                    IconName::Alert,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(nara_layout::ZERO_PX))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child(title.into()),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(reason.into()),
        )
}

pub fn nara_unavailable_feature_chip(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    reason: impl Into<SharedString>,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .max_w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.s1))
        .border(px(crate::theme::border::HAIRLINE))
        .border_color(rgba(palette.line))
        .opacity(opacity::MUTED)
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg3))
                .child(label.into()),
        )
        .child(
            div()
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(format!("· {}", reason.into())),
        )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK_PALETTE, LIGHT_PALETTE};

    #[test]
    fn format_nara_num_value_preserves_missing_failed_and_zero_distinction() {
        assert_eq!(
            format_nara_num_value(PartState::Empty, None, "", NaraDisplayLang::Ko),
            "값 없음"
        );
        assert_eq!(
            format_nara_num_value(PartState::Failed, None, "", NaraDisplayLang::Ko),
            "불러오지 못함"
        );
        assert_eq!(
            format_nara_num_value(PartState::Idle, Some("0"), "", NaraDisplayLang::Ko),
            "0"
        );
        assert_eq!(
            format_nara_num_value(PartState::Idle, Some("64"), "%", NaraDisplayLang::Ko),
            "64 %"
        );
        assert_eq!(
            format_nara_num_value(PartState::Empty, None, "", NaraDisplayLang::En),
            "No value"
        );
        assert_eq!(
            format_nara_num_value(PartState::Failed, None, "", NaraDisplayLang::En),
            "Failed to load"
        );
    }

    #[test]
    fn nara_work_parts_build_across_modes_without_coercing_missing_num() {
        for palette in [&DARK_PALETTE, &LIGHT_PALETTE] {
            let _ = nara_num(
                NaraNumCard {
                    label: "토큰".into(),
                    value: None,
                    unit: String::new(),
                    comparison: "기간 내 집계".into(),
                    limit_ratio: None,
                    measured_at: None,
                    state: PartState::Failed,
                    lang: NaraDisplayLang::Ko,
                },
                palette,
            );
            let _ = nara_hist_with_actions(
                NaraHistRow {
                    timestamp: "14:00".into(),
                    summary: "run-1".into(),
                    actor: "3턴".into(),
                    revertable: false,
                    non_revert_reason: Some("감시 기록".into()),
                    state: PartState::Done,
                    lang: NaraDisplayLang::Ko,
                },
                true,
                None,
                palette,
            );
            let _ = nara_cal_with_slots(
                NaraCalItem {
                    day_label: String::new(),
                    time_label: "09:00".into(),
                    summary: "예정 작업".into(),
                    state: PartState::Waiting,
                },
                true,
                None,
                palette,
            );
            let _ = nara_view_with_slots(
                "src/lib.rs".into(),
                PartState::Idle,
                NaraDisplayLang::Ko,
                true,
                None,
                div().child("body").into_any_element(),
                palette,
            );
            let _ = nara_stop_inline(
                NaraStopControl {
                    scope_label: "자동 실행 켜짐".into(),
                    stop_all: false,
                    outcome_summary: None,
                    state: PartState::Done,
                    lang: NaraDisplayLang::Ko,
                    actions_slot: None,
                },
                true,
                palette,
            );
            let _ = nara_form_with_slot(
                NaraFormRow {
                    label: "쉬는 대화 미리 압축".into(),
                    value: String::new(),
                    error: Some("40부터 90까지의 정수를 넣어 주세요.".into()),
                    summary_sentence: Some("Claude 대화에만 적용돼요.".into()),
                    state: PartState::Failed,
                },
                true,
                Some(div().child("50%").into_any_element()),
                palette,
            );
            let _ = nara_pick_with_slot(
                "표시 언어".into(),
                NaraPickMenu {
                    search_placeholder: "언어 검색".into(),
                    options: vec![("한국어".into(), true), ("English".into(), false)],
                    state: PartState::Idle,
                    lang: NaraDisplayLang::Ko,
                },
                true,
                None,
                palette,
            );
        }
    }
}
