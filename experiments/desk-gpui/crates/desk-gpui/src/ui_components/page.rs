use gpui::{
    Div, ElementId, FontWeight, Hsla, Rgba, ScrollHandle, SharedString, Stateful, Transformation,
    div, percentage, prelude::*, px, rgb, rgba,
};

use crate::bots_pane::LayoutProbe;
use crate::icons::{IconName, brand_logo_with_ring, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, ThemeMode, ThemePalette, border, component_size, dim, primary_action_style,
    radius, space, type_scale,
};
use crate::ui_components::page_text::PageText;
use crate::ui_components::{button_frame, render_block_scroll_viewport};

const COLUMN_WIDTH: f32 = space::S9U * 8.0 - space::S1U;
const ITEM_HEIGHT: f32 = space::S8U + space::S2U - border::HAIRLINE;
const LINE_BUTTON_HEIGHT: f32 = component_size::CONTROL_SM + space::S1_5U;
const MARK_TINT: u32 = 0x29;
const MARK_RING: u32 = 0x99;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageButtonKind {
    Primary,
    Tonal,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageButtonSize {
    Line,
    Page,
}

pub struct PageButton {
    pub label: SharedString,
    pub kind: PageButtonKind,
    pub size: PageButtonSize,
    pub enabled: bool,
    pub expanded: Option<bool>,
}

impl PageButton {
    pub fn new(
        label: impl Into<SharedString>,
        kind: PageButtonKind,
        size: PageButtonSize,
        enabled: bool,
    ) -> Self {
        Self {
            label: label.into(),
            kind,
            size,
            enabled,
            expanded: None,
        }
    }
}

pub fn render_page_button(
    id: impl Into<ElementId>,
    button: PageButton,
    palette: &'static ThemePalette,
    on_click: impl Fn() + 'static,
) -> Stateful<Div> {
    let PageButton {
        label,
        kind,
        size,
        enabled,
        expanded,
    } = button;
    let clear: Rgba = gpui::transparent_black().into();
    let (bg, fg, hover_bg, hover_fg) = match kind {
        PageButtonKind::Primary => {
            let (bg, fg) = primary_action_style(palette, enabled);
            (bg, fg, bg, fg)
        }
        PageButtonKind::Tonal => (
            match (enabled, palette.mode) {
                (false, _) => rgb(palette.s2),
                (true, ThemeMode::Dark) => rgb(palette.s3),
                (true, ThemeMode::Light) => rgb(palette.bg),
            },
            rgb(if enabled { palette.fg } else { palette.fg4 }),
            match palette.mode {
                ThemeMode::Dark => rgb(palette.s2),
                ThemeMode::Light => rgb(palette.s3),
            },
            rgb(palette.fg),
        ),
        PageButtonKind::Text => (
            clear,
            rgb(if enabled { palette.fg2 } else { palette.fg4 }),
            clear,
            rgb(palette.fg),
        ),
    };
    let padding = match (kind, size) {
        (PageButtonKind::Text, _) => space::S3U,
        (_, PageButtonSize::Line) => space::S2_5U,
        (_, PageButtonSize::Page) => space::S4U - border::HAIRLINE,
    };
    button_frame(id)
        .min_h(px(match size {
            PageButtonSize::Line => LINE_BUTTON_HEIGHT,
            PageButtonSize::Page => component_size::CONTROL_MD,
        }))
        .px(px(padding - border::HAIRLINE))
        .py(px(0.0))
        .gap(px(space::S0_5U))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .when(kind != PageButtonKind::Text, |el| {
            el.font_weight(FontWeight::SEMIBOLD)
        })
        .bg(bg)
        .border_color(clear)
        .text_color(fg)
        .child(PageText::new(label))
        .children(expanded.map(|open| {
            icon_svg(
                IconName::ChevronRight,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.fg3)),
            )
            .mx(px((component_size::ICON_MD - component_size::ICON_SM) / 2.0))
            .when(open, |icon| {
                icon.with_transformation(Transformation::rotate(percentage(0.25)))
            })
        }))
        .when(enabled, |el| {
            el.cursor_pointer()
                .tab_index(0)
                .tab_stop(true)
                .hover(move |s| s.bg(hover_bg).text_color(hover_fg))
                .focus(|s| s.border_color(rgb(palette.ring)))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    on_click();
                })
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageMark {
    Empty,
    Checked,
    Warning,
    Failed,
    Busy,
}

pub fn render_page_mark(mark: PageMark, palette: &'static ThemePalette) -> Div {
    let tone = match mark {
        PageMark::Checked => Some((IconName::Check, component_size::ICON_MD, palette.diff_add)),
        PageMark::Warning => Some((IconName::Alert, component_size::ICON_LG, palette.amb)),
        PageMark::Failed => Some((IconName::Close, component_size::ICON_MD, palette.failed)),
        PageMark::Empty | PageMark::Busy => None,
    };
    let frame = div()
        .flex_shrink_0()
        .size(px(space::S6U))
        .rounded(px(radius::PILL))
        .flex()
        .items_center()
        .justify_center();
    let Some((icon, size, color)) = tone else {
        return frame
            .border(px(border::HAIRLINE))
            .border_color(rgba((palette.fg4 << 8) | MARK_RING))
            .when(mark == PageMark::Busy, |el| {
                el.child(icon_svg(
                    IconName::Refresh,
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg2)),
                ))
            });
    };
    frame
        .bg(rgba((color << 8) | MARK_TINT))
        .child(icon_svg(icon, size, Hsla::from(rgb(color))))
}

pub fn observed(el: Div, probe: Option<&LayoutProbe>, keys: Vec<&'static str>) -> Div {
    let Some(probe) = probe.cloned() else {
        return el;
    };
    el.on_children_prepainted(move |children, _, _| {
        if let Ok(mut map) = probe.lock() {
            for (key, bounds) in keys.iter().zip(children.iter()) {
                map.insert(key, *bounds);
            }
        }
    })
}

fn page_text(size: f32, leading: f32, color: u32) -> Div {
    div()
        .text_size(px(size))
        .line_height(px(leading))
        .text_color(rgb(color))
}

pub fn render_page_steps(
    id: &'static str,
    labels: &[&'static str],
    current: usize,
    enabled: bool,
    palette: &'static ThemePalette,
    on_pick: impl Fn(usize) + Clone + 'static,
) -> Div {
    let mut row = div()
        .w_full()
        .flex()
        .justify_center()
        .items_center()
        .gap(px(space::S0_5U));
    for (index, label) in labels.iter().enumerate() {
        let here = index == current;
        let pick = on_pick.clone();
        let step = div()
            .id((id, index))
            .flex_shrink_0()
            .min_h(px(component_size::CONTROL_SM))
            .px(px(space::S2U - border::HAIRLINE))
            .rounded(px(radius::MD))
            .border(px(border::HAIRLINE))
            .border_color(gpui::transparent_black())
            .flex()
            .items_center()
            .gap(px(space::S1_5U))
            .text_size(px(type_scale::UI))
            .line_height(px(type_scale::LH_UI))
            .text_color(rgb(if here { palette.fg } else { palette.fg3 }))
            .when(here, |el| el.font_weight(FontWeight::SEMIBOLD))
            .when(enabled && index < current, |el| {
                el.cursor_pointer()
                    .tab_index(0)
                    .tab_stop(true)
                    .hover(|s| s.text_color(rgb(palette.fg)))
                    .focus(|s| s.border_color(rgb(palette.ring)))
                    .on_click(move |_, _, _| pick(index))
            })
            .child(
                div()
                    .size(px(space::S5U))
                    .flex_shrink_0()
                    .rounded(px(radius::PILL))
                    .bg(rgb(if here { palette.action_bg } else { palette.s3 }))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::SEMIBOLD)
                    .when(here, |el| el.text_color(rgb(palette.action_fg)))
                    .map(|el| {
                        if index < current {
                            el.child(icon_svg(
                                IconName::Check,
                                space::S3U,
                                Hsla::from(rgb(palette.fg3)),
                            ))
                        } else {
                            el.child((index + 1).to_string())
                        }
                    }),
            )
            .child(PageText::new(*label));
        row = row.child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .when(index > 0, |el| {
                    el.child(
                        div()
                            .w(px(space::S5U))
                            .h(px(border::THICK))
                            .bg(rgba(palette.edge)),
                    )
                })
                .child(step),
        );
    }
    row
}

pub fn render_page_list(palette: &'static ThemePalette) -> Div {
    div()
        .w_full()
        .rounded(px(radius::LG))
        .bg(rgb(palette.nara_lift()))
        .flex()
        .flex_col()
        .overflow_hidden()
}

pub struct PageItem {
    pub mark: PageMark,
    pub title: String,
    pub caption: String,
    pub action: Option<Stateful<Div>>,
    pub more: Option<Div>,
}

pub fn render_page_item(
    first: bool,
    item: PageItem,
    narrow: bool,
    probe: Option<&LayoutProbe>,
    palette: &'static ThemePalette,
) -> Div {
    let caption_color = match item.mark {
        PageMark::Warning => palette.amb,
        PageMark::Failed => palette.failed,
        _ => palette.fg3,
    };
    let inset = if narrow {
        space::S3_5U
    } else {
        space::S3_5U + space::S6U + space::S3U
    };
    div()
        .w_full()
        .flex()
        .flex_col()
        .when(!first, |el| {
            el.border_t(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
        })
        .child(
            observed(
                div(),
                probe,
                vec!["page-item-mark", "page-item-name", "page-item-action"],
            )
            .w_full()
            .min_h(px(ITEM_HEIGHT))
            .px(px(space::S3_5U))
            .py(px(space::S1_5U))
            .flex()
            .items_center()
            .gap(px(space::S3U))
            .child(render_page_mark(item.mark, palette))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        page_text(type_scale::BODY, type_scale::LH_BODY, palette.fg)
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(PageText::new(item.title)),
                    )
                    .child(
                        page_text(type_scale::XS2, type_scale::LH_XS2, caption_color)
                            .child(PageText::new(item.caption)),
                    ),
            )
            .children(item.action),
        )
        .children(item.more.map(|more| {
            more.w_full()
                .pl(px(inset))
                .pr(px(space::S3_5U))
                .pb(px(space::S3_5U))
                .flex()
                .flex_col()
                .gap(px(space::S2U))
        }))
}

pub fn render_page_command(
    command: String,
    actions: Vec<Stateful<Div>>,
    probe: Option<&LayoutProbe>,
    palette: &'static ThemePalette,
) -> Div {
    observed(
        div(),
        probe,
        vec!["page-command-text", "page-command-actions"],
    )
    .w_full()
    .px(px(space::S3U))
    .py(px(space::S2_5U))
    .rounded(px(radius::MD))
    .bg(rgb(palette.surface_sunk))
    .flex()
    .flex_wrap()
    .items_center()
    .gap(px(space::S2U))
    .child(
        page_text(type_scale::XS2, type_scale::LH_XS2, palette.fg)
            .font_family(MONO_FONT_FAMILY)
            .flex_1()
            .min_w(px(dim::legacy::D180))
            .child(PageText::new(command)),
    )
    .child(
        div()
            .flex_shrink_0()
            .flex()
            .gap(px(space::S2U))
            .children(actions),
    )
}

pub fn render_page_empty(
    icon: IconName,
    title: &'static str,
    text: &'static str,
    compact: bool,
    palette: &'static ThemePalette,
) -> Div {
    render_page_list(palette)
        .px(px(if compact { space::S4U } else { space::S6U }))
        .py(px(
            (if compact { space::S4U } else { space::S7U }) - border::HAIRLINE
        ))
        .items_center()
        .text_center()
        .gap(px(space::S1_5U))
        .child(icon_svg(
            icon,
            component_size::CONTROL_MD,
            Hsla::from(rgb(palette.fg3)),
        ))
        .child(
            page_text(type_scale::BODY, type_scale::LH_BODY, palette.fg)
                .font_weight(FontWeight::SEMIBOLD)
                .child(PageText::new(title)),
        )
        .child(page_text(type_scale::UI, type_scale::LH_UI, palette.fg3).child(PageText::new(text)))
}

pub struct PageFrame {
    pub scroll_id: &'static str,
    pub title: &'static str,
    pub hint: &'static str,
    pub bar_action: Option<Stateful<Div>>,
    pub progress: Div,
    pub body: Vec<Div>,
    pub notice: Option<Div>,
    pub start: Option<Stateful<Div>>,
    pub middle: Option<Stateful<Div>>,
    pub primary: Stateful<Div>,
}

fn page_head(
    title: &'static str,
    hint: &'static str,
    compact: bool,
    palette: &'static ThemePalette,
) -> Div {
    let logo = brand_logo_with_ring(if compact { space::S6U } else { space::S8U }, palette);
    let heading = |size, leading| {
        page_text(size, leading, palette.fg)
            .font_weight(FontWeight::SEMIBOLD)
            .child(PageText::new(title))
    };
    if compact {
        return div()
            .w_full()
            .flex()
            .justify_center()
            .items_center()
            .gap(px(space::S2U))
            .child(logo)
            .child(heading(type_scale::H2, type_scale::LH_TITLE));
    }
    div()
        .w_full()
        .flex()
        .flex_col()
        .items_center()
        .text_center()
        .gap(px(space::S1_5U))
        .child(logo.mb(px(space::S2U)))
        .child(heading(type_scale::DISPLAY, type_scale::LH_DISPLAY))
        .child(
            page_text(type_scale::TITLE, type_scale::LH_TITLE, palette.fg3)
                .child(PageText::new(hint)),
        )
}

pub fn render_page(
    frame: PageFrame,
    scroll_handle: &ScrollHandle,
    compact: bool,
    narrow: bool,
    probe: Option<&LayoutProbe>,
    palette: &'static ThemePalette,
) -> Div {
    let side = px(if narrow { space::S4U } else { space::S6U });
    let column = || {
        div()
            .flex_1()
            .min_w_0()
            .max_w(px(COLUMN_WIDTH))
            .flex()
            .flex_col()
    };
    let content = observed(div(), probe, vec!["page-column"])
        .w_full()
        .px(side)
        .pt(px(if compact {
            space::S2U
        } else {
            space::S6U + space::S0_5U
        }))
        .pb(px(if compact { space::S3U } else { space::S6U }))
        .block()
        .child(
            column()
                .mx_auto()
                .gap(px(if compact { space::S3U } else { space::S5U }))
                .child(page_head(frame.title, frame.hint, compact, palette))
                .child(frame.progress)
                .children(frame.body),
        );
    let nav = observed(
        div(),
        probe,
        vec![
            "page-nav-start",
            "page-nav-space",
            "page-nav-end",
            "page-nav-primary",
        ],
    )
    .w_full()
    .flex()
    .items_center()
    .gap(px(space::S3U))
    .child(
        div()
            .flex_shrink_0()
            .when(frame.start.is_some(), |el| el.ml(px(-space::S3U)))
            .children(frame.start),
    )
    .child(div().flex_1().min_w_0())
    .child(div().flex_shrink_0().children(frame.middle))
    .child(frame.primary);
    observed(div(), probe, vec!["page-bar", "page-scroll", "page-footer"])
        .size_full()
        .min_h_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(palette.bg))
        .text_color(rgb(palette.fg))
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .h(px(if compact {
                    component_size::CONTROL_MD
                } else {
                    component_size::CONTROL_LG
                }))
                .px(px(space::S4U))
                .flex()
                .items_center()
                .justify_end()
                .children(frame.bar_action),
        )
        .child(
            div()
                .w_full()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .justify_center()
                .child(
                    render_block_scroll_viewport(frame.scroll_id, scroll_handle, content)
                        .flex_initial(),
                ),
        )
        .child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(side)
                .py(px(if compact { space::S2U } else { space::S3U }))
                .border_t(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
                .flex()
                .justify_center()
                .child(
                    column()
                        .gap(px(space::S2_5U))
                        .children(frame.notice)
                        .child(nav),
                ),
        )
}
