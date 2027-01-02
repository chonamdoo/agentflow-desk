use gpui::{AnyElement, Div, FontWeight, Hsla, div, prelude::*, px, rgb, rgba};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, border, component_size, nara_layout, radius, space, type_scale};

use super::{
    NaraDisplayLang, PartState, is_executable_filename, provider_initial_glyph,
    render_action_button, render_card_shell, render_skeleton_bar,
};

pub struct NaraMessage {
    pub author: String,
    pub body: String,
    pub is_user: bool,
    pub is_queued: bool,
    pub is_running: bool,
    pub verification: Option<String>,
    pub state: PartState,
    pub lang: NaraDisplayLang,
    pub queued_actions_slot: Option<AnyElement>,
}

pub fn should_show_queued_after_turn(is_running: bool) -> bool {
    is_running
}

pub fn nara_msg(msg: NaraMessage, palette: &ThemePalette) -> Div {
    let mut wrap = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .items_start();
    if msg.is_user {
        wrap = wrap.items_end();
    }

    if msg.state == PartState::Loading {
        return wrap.child(
            div()
                .w_full()
                .max_w(px(nara_layout::DOCK_WIDTH_PX))
                .child(render_skeleton_bar(palette)),
        );
    }

    let header = div()
        .flex()
        .items_center()
        .gap(px(space::S1_5U))
        .child(
            div()
                .size(px(component_size::AVATAR_SM))
                .flex_shrink_0()
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .flex()
                .items_center()
                .justify_center()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(provider_initial_glyph(&msg.author)),
        )
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg3))
                .child(msg.author),
        )
        .children(msg.verification.map(|tag| {
            div()
                .px(px(space::S1_5U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgba(palette.hov))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(tag)
        }));

    let mut body = div()
        .text_size(px(type_scale::MESSAGE))
        .line_height(px(type_scale::LH_MESSAGE))
        .text_color(if msg.is_queued {
            rgb(palette.fg3)
        } else {
            rgb(palette.fg)
        })
        .child(msg.body);

    if msg.is_user {
        body = body
            .px(px(space::S4U))
            .py(px(space::S2_5U))
            .rounded(px(radius::LG))
            .bg(if msg.is_queued {
                rgba(palette.hov)
            } else {
                rgb(palette.s2)
            });
    }

    wrap = wrap.child(header).child(body);
    if msg.is_queued {
        let lang = msg.lang;
        let show_after_turn = should_show_queued_after_turn(msg.is_running);
        let actions =
            match msg.queued_actions_slot {
                Some(slot) => div()
                    .flex()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(slot),
                None => {
                    let mut row = div().flex().items_center().gap(px(space::S1_5U)).child(
                        render_action_button(
                            lang.text("지금 보내기", "Send now"),
                            false,
                            msg.state == PartState::Offline,
                            palette,
                        ),
                    );
                    if show_after_turn {
                        row = row.child(render_action_button(
                            lang.text("끝난 뒤", "After turn"),
                            false,
                            msg.state == PartState::Offline,
                            palette,
                        ));
                    }
                    row.child(render_action_button(
                        lang.text("취소", "Cancel"),
                        false,
                        msg.state == PartState::Offline,
                        palette,
                    ))
                }
            };
        wrap = wrap.child(actions);
    }
    wrap
}

pub struct NaraInputBar {
    pub placeholder: String,
    pub value: String,
    pub recipient: String,
    pub model: String,
    pub suggestion: Option<String>,
    pub state: PartState,
    pub lang: NaraDisplayLang,
    pub editor_slot: Option<AnyElement>,
    pub actions_slot: Option<AnyElement>,
}

pub fn nara_input(input: NaraInputBar, palette: &ThemePalette) -> Div {
    let locked = input.state == PartState::Offline;
    let running = input.state == PartState::Running;
    let lang = input.lang;
    let editor = match input.editor_slot {
        Some(slot) => div().w_full().child(slot),
        None => {
            let display = if !input.value.is_empty() {
                input.value.clone()
            } else if let Some(hint) = input.suggestion {
                hint
            } else {
                input.placeholder
            };
            let text_color = if !input.value.is_empty() {
                rgb(palette.fg)
            } else if display.is_empty() {
                rgb(palette.fg4)
            } else {
                rgb(palette.fg3)
            };
            div()
                .w_full()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(text_color)
                .child(display)
        }
    };
    let send_action = match input.actions_slot {
        Some(slot) => div()
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .child(slot),
        None => div().child(render_action_button(
            if running {
                lang.text("멈추기", "Stop")
            } else {
                lang.text("보내기", "Send")
            },
            true,
            locked,
            palette,
        )),
    };

    div()
        .w_full()
        .max_w(px(component_size::COMPOSER_MAX_WIDTH))
        .min_h(px(component_size::COMPOSER_MIN_HEIGHT))
        .p(px(space::S3U))
        .rounded(px(component_size::COMPOSER_RADIUS))
        .bg(rgb(palette.nara_lift()))
        .flex()
        .flex_col()
        .justify_between()
        .gap(px(space::S2U))
        .child(editor)
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(render_action_button("+", false, locked, palette))
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(input.recipient),
                        )
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(input.model),
                        ),
                )
                .child(send_action),
        )
}

pub struct NaraAskCard {
    pub question: String,
    pub body: String,
    pub progress: Option<String>,
    pub primary_label: String,
    pub secondary_label: String,
    pub state: PartState,
    pub summary_when_done: Option<String>,
    pub body_slot: Option<AnyElement>,
    pub actions_slot: Option<AnyElement>,
}

pub fn nara_ask(ask: NaraAskCard, palette: &ThemePalette) -> Div {
    if ask.state == PartState::Done
        && let Some(summary) = ask.summary_when_done
    {
        return render_card_shell(palette, false).child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg3))
                .child(summary),
        );
    }

    let locked = matches!(ask.state, PartState::Running | PartState::Offline);
    let mut header = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::H2))
                .line_height(px(type_scale::LH_H2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(ask.question),
        );
    if let Some(progress) = ask.progress {
        header = header.child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(progress),
        );
    }

    let body_node = match ask.body_slot {
        Some(slot) => div().w_full().flex_shrink_0().child(slot),
        None => div()
            .w_full()
            .flex_shrink_0()
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(rgb(palette.fg2))
            .child(ask.body),
    };
    let actions_node = match ask.actions_slot {
        Some(slot) => div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_start()
            .gap(px(space::S2U))
            .child(slot),
        None => div()
            .w_full()
            .flex_shrink_0()
            .flex()
            .items_center()
            .justify_start()
            .gap(px(space::S2U))
            .child(render_action_button(
                &ask.primary_label,
                true,
                locked,
                palette,
            ))
            .child(render_action_button(
                &ask.secondary_label,
                false,
                locked,
                palette,
            )),
    };

    render_card_shell(palette, false)
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .gap(px(space::S3U))
        .child(header)
        .child(body_node)
        .child(actions_node)
}

pub struct NaraRunLine {
    pub actor: String,
    pub summary: String,
    pub timestamp: String,
    pub state: PartState,
}

pub fn nara_run(run: NaraRunLine, palette: &ThemePalette) -> Div {
    let icon = match run.state {
        PartState::Done => IconName::Check,
        PartState::Failed => IconName::Alert,
        PartState::Running => IconName::Refresh,
        _ => IconName::Sessions,
    };
    let icon_color = match run.state {
        PartState::Failed => Hsla::from(rgb(palette.failed)),
        PartState::Waiting => Hsla::from(rgb(palette.needs)),
        _ => Hsla::from(rgb(palette.fg3)),
    };

    div()
        .w_full()
        .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
        .px(px(space::S2U))
        .py(px(space::S1U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .child(icon_svg(icon, component_size::ICON_MD, icon_color))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg2))
                .child(format!("{} · {}", run.actor, run.summary)),
        )
        .child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(run.timestamp),
        )
}

pub struct NaraFlowStep {
    pub label: String,
    pub owner: String,
    pub state: PartState,
}

pub fn nara_flow(steps: &[NaraFlowStep], palette: &ThemePalette) -> Div {
    if steps.len() <= 1 {
        return div();
    }
    let mut row = div().w_full().flex().items_center().gap(px(space::S2U));
    for (idx, step) in steps.iter().enumerate() {
        let dot_color = match step.state {
            PartState::Waiting => rgb(palette.needs),
            PartState::Failed => rgb(palette.failed),
            PartState::Done | PartState::Running => rgb(palette.fg),
            _ => rgb(palette.s3),
        };
        if idx > 0 {
            row = row.child(
                div()
                    .flex_1()
                    .h(px(nara_layout::FLOW_LINE_HEIGHT_PX))
                    .bg(rgba(palette.line)),
            );
        }
        row = row.child(
            div()
                .flex_shrink_0()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(space::S1U))
                .child(
                    div()
                        .size(px(nara_layout::FLOW_DOT_SIZE_PX))
                        .rounded(px(radius::PILL))
                        .bg(dot_color),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(step.label.clone()),
                )
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg4))
                        .child(step.owner.clone()),
                ),
        );
    }
    row
}

pub struct NaraOutputTile {
    pub name: String,
    pub creator: String,
    pub size_label: String,
    pub status_tag: Option<String>,
    pub state: PartState,
}

pub fn nara_out(out: NaraOutputTile, palette: &ThemePalette) -> Div {
    nara_out_with_slots(out, false, None, palette)
}

pub fn nara_out_with_slots(
    out: NaraOutputTile,
    focused: bool,
    trailing_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    if out.state == PartState::Empty {
        return div();
    }
    let executable = is_executable_filename(&out.name);
    let icon = if executable {
        IconName::Shield
    } else {
        IconName::File
    };
    let mut meta_parts: Vec<&str> = Vec::new();
    let creator = out.creator.trim();
    if !executable && !creator.is_empty() {
        meta_parts.push(creator);
    }
    let size_label = out.size_label.trim();
    if !size_label.is_empty() {
        meta_parts.push(size_label);
    }
    if executable {
        meta_parts.push("실행 주의");
    }
    let meta = meta_parts.join(" · ");

    let trailing = trailing_slot.or_else(|| {
        out.status_tag.map(|tag| {
            div()
                .flex_shrink_0()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgba(palette.hov))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(tag)
                .into_any_element()
        })
    });

    render_card_shell(palette, focused).child(
        div()
            .w_full()
            .min_w(px(nara_layout::ZERO_PX))
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .child(
                div()
                    .size(px(nara_layout::MEDIA_THUMB_PX))
                    .flex_shrink_0()
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.s2))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon_svg(
                        icon,
                        component_size::ICON_LG,
                        Hsla::from(rgb(palette.fg2)),
                    )),
            )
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
                            .child(out.name),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(meta),
                    ),
            )
            .children(trailing),
    )
}

pub struct NaraNote {
    pub title: String,
    pub reason: String,
    pub action_label: String,
    pub state: PartState,
}

pub fn nara_note(note: NaraNote, palette: &ThemePalette) -> Div {
    let fallback = (!note.action_label.trim().is_empty()).then(|| {
        render_action_button(&note.action_label, false, false, palette).into_any_element()
    });
    nara_note_with_actions(note, fallback, palette)
}

pub fn nara_note_with_actions(
    note: NaraNote,
    actions_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    nara_note_with_detail_and_actions(note, None, actions_slot, palette)
}

pub fn nara_note_with_detail_and_actions(
    note: NaraNote,
    detail_slot: Option<AnyElement>,
    actions_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    note_card(note, detail_slot, actions_slot, false, palette)
}

pub fn nara_page_note(
    note: NaraNote,
    actions_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    note_card(note, None, actions_slot, true, palette)
}

fn note_card(
    note: NaraNote,
    detail_slot: Option<AnyElement>,
    actions_slot: Option<AnyElement>,
    page: bool,
    palette: &ThemePalette,
) -> Div {
    let gap = if page { space::S3U } else { space::S2U };
    let (title_size, title_leading, reason_size, reason_leading) = if page {
        (
            type_scale::BODY,
            type_scale::LH_BODY,
            type_scale::UI,
            type_scale::LH_UI,
        )
    } else {
        (
            type_scale::UI,
            type_scale::LH_UI,
            type_scale::XS2,
            type_scale::LH_XS2,
        )
    };
    let icon_color = match note.state {
        PartState::Failed => Hsla::from(rgb(palette.failed)),
        _ => Hsla::from(rgb(palette.fg3)),
    };
    let mut top_row = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .when(!page, |row| row.flex_wrap())
        .items_center()
        .justify_between()
        .gap(px(gap))
        .child(
            div()
                .flex_grow()
                .flex_basis(px(nara_layout::ZERO_PX))
                .min_w(px(if page {
                    nara_layout::ZERO_PX
                } else {
                    nara_layout::HOST_ALERT_WIDTH_PX
                }))
                .max_w_full()
                .flex()
                .items_start()
                .gap(px(gap))
                .child(div().flex_shrink_0().child(icon_svg(
                    IconName::Alert,
                    if page {
                        component_size::ICON_LG
                    } else {
                        component_size::ICON_MD
                    },
                    icon_color,
                )))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex()
                        .flex_col()
                        .when(!page, |text| text.gap(px(space::S0_5U)))
                        .child(
                            div()
                                .text_size(px(title_size))
                                .line_height(px(title_leading))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(note.title),
                        )
                        .when(!page || !note.reason.is_empty(), |text| {
                            text.child(
                                div()
                                    .text_size(px(reason_size))
                                    .line_height(px(reason_leading))
                                    .text_color(rgb(palette.fg3))
                                    .child(note.reason),
                            )
                        }),
                ),
        );
    if let Some(slot) = actions_slot {
        top_row = top_row.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(slot),
        );
    }
    let mut card = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .p(px(space::S3U))
        .when(page, |card| {
            card.pl(px(space::S4U))
                .py(px(space::S3U - border::HAIRLINE))
        })
        .rounded(px(if page { radius::LG } else { radius::MD }))
        .bg(if page {
            rgb(palette.lift)
        } else {
            rgba(palette.hov)
        })
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .child(top_row);
    if let Some(detail) = detail_slot {
        card = card.child(detail);
    }
    card
}

pub struct NaraContextHandoffHop {
    pub provider_id: String,
    pub account_badge: Option<String>,
    pub model_label: String,
    pub logo: Option<AnyElement>,
}

pub enum NaraContextHandoffState {
    Chain {
        sources: Vec<NaraContextHandoffHop>,
        target: Option<NaraContextHandoffHop>,
    },
    Failed {
        target_label: String,
        detail: Option<String>,
    },
    ModelSwitchFailed {
        target_label: String,
        detail: Option<String>,
    },
}

pub fn nara_context_handoff(
    state: NaraContextHandoffState,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
    actions_slot: Option<AnyElement>,
) -> Div {
    match state {
        NaraContextHandoffState::Failed {
            target_label,
            detail,
        } => render_handoff_failure_alert(
            true,
            &target_label,
            detail.as_deref(),
            lang,
            palette,
            actions_slot,
        ),
        NaraContextHandoffState::ModelSwitchFailed {
            target_label,
            detail,
        } => render_handoff_failure_alert(
            false,
            &target_label,
            detail.as_deref(),
            lang,
            palette,
            actions_slot,
        ),
        NaraContextHandoffState::Chain { sources, target } => {
            let mut chain = div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(rgba(palette.hov))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1U))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg3))
                        .child("⇄")
                        .child(lang.text("컨텍스트 인계", "Context handoff")),
                );
            let source_count = sources.len();
            for (idx, hop) in sources.into_iter().enumerate() {
                let trailing_comma = idx + 1 < source_count;
                chain = chain.child(render_handoff_hop(hop, trailing_comma, palette));
            }
            if let Some(target_hop) = target {
                chain = chain
                    .child(
                        div()
                            .flex_shrink_0()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg4))
                            .child("→"),
                    )
                    .child(render_handoff_hop(target_hop, false, palette));
            }
            chain
        }
    }
}

fn render_handoff_failure_alert(
    is_handoff: bool,
    target_label: &str,
    custom_detail: Option<&str>,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
    actions_slot: Option<AnyElement>,
) -> Div {
    let headline = match (is_handoff, lang) {
        (true, NaraDisplayLang::Ko) => format!("{target_label}에 대화를 전달하지 못했어요."),
        (true, NaraDisplayLang::En) => format!("Could not hand off this chat to {target_label}."),
        (false, NaraDisplayLang::Ko) => format!("{target_label}로 모델을 바꾸지 못했어요."),
        (false, NaraDisplayLang::En) => format!("Could not switch the model to {target_label}."),
    };
    let preserved = if is_handoff {
        lang.text(
            "이전 대화와 작성 중인 글은 그대로 남아 있어요.",
            "Your previous conversation and draft remain intact.",
        )
    } else {
        lang.text(
            "이전 모델과 작성 중인 글은 그대로 남아 있어요.",
            "Your previous model and draft remain intact.",
        )
    };
    let detail_reason = custom_detail.map(str::trim).filter(|s| !s.is_empty());
    let mut alert = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .px(px(space::S3U))
        .py(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgba(palette.hov))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(icon_svg(
                    IconName::Alert,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.needs)),
                ))
                .child(
                    div()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex_1()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(headline),
                ),
        )
        .when_some(detail_reason, |el, reason| {
            el.child(
                div()
                    .w_full()
                    .min_w(px(nara_layout::ZERO_PX))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.failed))
                    .child(reason.to_string()),
            )
        })
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(preserved),
        );
    if let Some(actions) = actions_slot {
        alert = alert.child(
            div()
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(space::S3U))
                .child(actions),
        );
    }
    alert
}

fn render_handoff_hop(
    hop: NaraContextHandoffHop,
    trailing_comma: bool,
    palette: &ThemePalette,
) -> Div {
    let label = if trailing_comma {
        format!("{},", hop.model_label)
    } else {
        hop.model_label
    };
    let logo_el = hop.logo.unwrap_or_else(|| {
        div()
            .size(px(component_size::ICON_MD))
            .flex_shrink_0()
            .rounded(px(radius::PILL))
            .bg(rgb(palette.s2))
            .flex()
            .items_center()
            .justify_center()
            .text_size(px(type_scale::XS3))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg2))
            .child(provider_initial_glyph(&hop.provider_id))
            .into_any_element()
    });
    let mut row = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S1U))
        .child(logo_el);
    if let Some(badge) = hop
        .account_badge
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        row = row.child(
            div()
                .flex_shrink_0()
                .px(px(space::S1U))
                .rounded(px(radius::XS))
                .bg(rgb(palette.s2))
                .text_size(px(type_scale::XS3))
                .line_height(px(type_scale::LH_XS3))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(badge.to_string()),
        );
    }
    row.child(
        div()
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(palette.fg2))
            .child(label),
    )
}

#[cfg(test)]
mod tests {
    use super::should_show_queued_after_turn;

    #[test]
    fn queued_after_turn_action_is_hidden_when_session_is_idle() {
        assert!(should_show_queued_after_turn(true));
        assert!(!should_show_queued_after_turn(false));
    }
}
