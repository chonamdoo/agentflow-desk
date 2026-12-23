use gpui::{
    App, ClipboardItem, Div, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString,
    StatefulInteractiveElement, Styled, Window, div, prelude::*, px, rgb,
};

use crate::selectable_text::render_copy_chip;
use crate::swarm_batches::SwarmBatchPresentation;
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, space, type_scale};
use crate::ui_components::render_secondary_button;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwarmIdGroup {
    pub title: Option<String>,
    pub ids: Vec<(&'static str, String)>,
}

pub fn swarm_id_groups(batch: &SwarmBatchPresentation) -> Vec<SwarmIdGroup> {
    let known = |label: &'static str, id: &str| {
        let id = id.trim();
        (!id.is_empty()).then(|| (label, id.to_string()))
    };
    let whole = SwarmIdGroup {
        title: None,
        ids: known("계획 ID", &batch.batch_id).into_iter().collect(),
    };
    let slices = batch.slices.iter().map(|slice| SwarmIdGroup {
        title: Some(slice.title.clone()),
        ids: known("작업 ID", &slice.slice_id)
            .into_iter()
            .chain(
                slice
                    .af_run_id
                    .as_deref()
                    .and_then(|run| known("실행 ID", run)),
            )
            .collect(),
    });
    std::iter::once(whole)
        .chain(slices)
        .filter(|group| !group.ids.is_empty())
        .collect()
}

#[derive(IntoElement)]
pub struct SwarmDetails {
    pub key: SharedString,
    pub groups: Vec<SwarmIdGroup>,
    pub starts_open: bool,
    pub palette: &'static ThemePalette,
}

struct DetailsState {
    open: bool,
    copied: Option<String>,
}

impl SwarmDetails {
    pub fn for_batch(batch: &SwarmBatchPresentation, palette: &'static ThemePalette) -> Self {
        Self {
            key: SharedString::from(format!("swarm-details-{}", batch.batch_id)),
            groups: swarm_id_groups(batch),
            starts_open: false,
            palette,
        }
    }
}

fn small_text(palette: &'static ThemePalette) -> Div {
    div()
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .text_color(rgb(palette.fg2))
}

impl RenderOnce for SwarmDetails {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            key,
            groups,
            starts_open,
            palette,
        } = self;
        let state = window.use_keyed_state(key, cx, |_, _| DetailsState {
            open: starts_open,
            copied: None,
        });
        let open = state.read(cx).open;
        let copied = state.read(cx).copied.clone();
        let toggled = state.clone();
        let toggle = render_secondary_button(
            "swarm-details-toggle",
            if open {
                "자세히 접기"
            } else {
                "자세히"
            },
            palette,
        )
        .on_click(move |_, _, cx| {
            toggled.update(cx, |state, cx| {
                state.open = !state.open;
                cx.notify();
            });
        });
        let row = |label: &'static str, id: String| {
            let state = state.clone();
            let value = id.clone();
            let chip = render_copy_chip(
                SharedString::from(format!("swarm-details-copy-{id}")),
                copied.as_ref() == Some(&id),
                palette,
                move |_, cx| {
                    cx.write_to_clipboard(ClipboardItem::new_string(value.clone()));
                    state.update(cx, |state, cx| {
                        state.copied = Some(value.clone());
                        cx.notify();
                    });
                },
            );
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    small_text(palette)
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .child(label),
                )
                .child(
                    small_text(palette)
                        .flex_1()
                        .min_w_0()
                        .font_family(MONO_FONT_FAMILY)
                        .text_color(rgb(palette.fg))
                        .child(id),
                )
                .child(div().flex_shrink_0().child(chip))
        };
        let rows = open.then(|| {
            groups.into_iter().map(|group| {
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S0_5U))
                    .children(group.title.map(|title| {
                        small_text(palette)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(title)
                    }))
                    .children(group.ids.into_iter().map(|(label, id)| row(label, id)))
            })
        });
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(div().flex().child(toggle))
            .children(rows.into_iter().flatten())
    }
}
