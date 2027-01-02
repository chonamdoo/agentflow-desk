use std::net::Ipv6Addr;
use std::str::FromStr;
use std::sync::Arc;

use gpui::{
    AnyElement, App, Div, FontWeight, Hsla, InteractiveElement, IntoElement,
    MouseButton, ParentElement, StatefulInteractiveElement, Styled, Window, div,
    prelude::FluentBuilder, px, rgb, rgba,
};

use crate::icons::{IconName, icon_svg};
use crate::theme::{ThemePalette, border, component_size, nara_layout, radius, space, type_scale};

use super::{
    ConversationFilter, FilterCapsuleCounts, HostResourceNotice, NaraDisplayLang, PartState,
    RowState, RunningServerItem, ServerSourceKind, apply_nara_row_style, render_action_button,
    render_nara_brand_mark, render_scroll_fade_overlay, render_skeleton_bar, resolve_rstack_layout,
    scroll_fade_edges, server_subtitle,
};

pub struct NaraShellFrame {
    pub sidebar: Option<AnyElement>,
    pub sidebar_width_px: f32,
    pub main_area: AnyElement,
    pub dock: Option<AnyElement>,
    pub state: PartState,
    pub notice_line: Option<String>,
}

pub fn nara_shell(frame: NaraShellFrame, palette: &ThemePalette) -> Div {
    let mut root = div()
        .w_full()
        .h_full()
        .min_w(px(nara_layout::ZERO_PX))
        .min_h(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(palette.bg))
        .text_color(rgb(palette.fg));

    if let Some(notice) = frame.notice_line {
        root = root.child(
            div()
                .w_full()
                .flex_shrink_0()
                .px(px(space::S4U))
                .py(px(space::S1_5U))
                .bg(rgb(palette.s1))
                .border_b_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(notice),
        );
    }

    let mut columns = div()
        .flex_1()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .min_h(px(nara_layout::ZERO_PX))
        .flex()
        .flex_row()
        .overflow_hidden();

    if let Some(sidebar) = frame.sidebar {
        columns = columns.child(
            div()
                .w(px(frame.sidebar_width_px))
                .h_full()
                .min_h(px(nara_layout::ZERO_PX))
                .flex_shrink_0()
                .flex()
                .flex_col()
                .overflow_hidden()
                .bg(palette.sidebar_bg())
                .child(sidebar),
        );
    }

    let center_content = match frame.state {
        PartState::Loading => div()
            .flex_1()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .child(render_skeleton_bar(palette))
            .child(render_skeleton_bar(palette))
            .into_any_element(),
        _ => frame.main_area,
    };

    columns = columns.child(
        div()
            .flex_1()
            .h_full()
            .min_w(px(nara_layout::ZERO_PX))
            .min_h(px(nara_layout::ZERO_PX))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(center_content),
    );

    if let Some(dock) = frame.dock {
        columns = columns.child(dock);
    }

    root.child(columns)
}

pub struct NaraHead {
    pub title: String,
    pub actions: Vec<String>,
    pub has_more: bool,
    pub state: PartState,
    pub show_brand: bool,
    pub left_inset_px: f32,
}

pub fn nara_head(head: NaraHead, palette: &ThemePalette) -> Div {
    let mut row = div()
        .w_full()
        .h(px(nara_layout::HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .pl(px(head.left_inset_px.max(space::S4U)))
        .pr(px(space::S4U))
        .bg(palette.workspace_header_bg(false))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U));

    let mut left = div()
        .flex_1()
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .items_center()
        .gap(px(space::S2_5U))
        .overflow_hidden();

    if head.show_brand {
        left = left.child(render_nara_brand_mark(palette, true));
    }

    let title_node = if head.state == PartState::Loading {
        div()
            .w(px(nara_layout::HOST_ALERT_WIDTH_PX))
            .child(render_skeleton_bar(palette))
    } else {
        div()
            .flex_1()
            .min_w(px(nara_layout::ZERO_PX))
            .truncate()
            .whitespace_nowrap()
            .text_size(px(type_scale::TITLE))
            .line_height(px(type_scale::LH_TITLE))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(palette.fg))
            .child(head.title)
    };
    left = left.child(title_node);

    let mut right = div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S1_5U));

    for label in head.actions.iter().take(nara_layout::MAX_HEAD_ACTIONS) {
        right = right.child(render_action_button(label, false, false, palette));
    }
    if head.has_more || head.actions.len() > nara_layout::MAX_HEAD_ACTIONS {
        right = right.child(
            div()
                .size(px(component_size::CONTROL_SM))
                .rounded(px(radius::SM))
                .flex()
                .items_center()
                .justify_center()
                .child(icon_svg(
                    IconName::Dots,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg3)),
                )),
        );
    }

    row = row.child(left).child(right);
    row
}

pub struct NaraDockPanel {
    pub title: String,
    pub body: AnyElement,
    pub state: PartState,
    pub width_px: f32,
}

pub fn nara_dock(panel: NaraDockPanel, palette: &ThemePalette) -> Div {
    let header_slot = div()
        .w_full()
        .h(px(nara_layout::HEADER_HEIGHT_PX))
        .flex_shrink_0()
        .px(px(space::S4U))
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_between()
        .child(
            div()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(panel.title),
        )
        .into_any_element();
    nara_dock_with_header(
        header_slot,
        panel.body,
        panel.state,
        panel.width_px,
        false,
        palette,
    )
}

pub fn nara_dock_with_header(
    header_slot: AnyElement,
    body: AnyElement,
    state: PartState,
    width_px: f32,
    focused: bool,
    palette: &ThemePalette,
) -> Div {
    let mut base = div()
        .h_full()
        .min_h(px(nara_layout::ZERO_PX))
        .min_w(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(palette.nara_lift()));
    if focused {
        base = base.shadow(palette.settings_outline(rgb(palette.fg3).into()));
    }
    let mut col = if width_px > nara_layout::ZERO_PX {
        base.w(px(width_px.max(nara_layout::HOST_ALERT_WIDTH_PX)))
            .flex_shrink_0()
    } else {
        base.w_full()
    }
    .child(header_slot);

    let body = match state {
        PartState::Loading => div()
            .p(px(space::S3U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(render_skeleton_bar(palette))
            .child(render_skeleton_bar(palette))
            .into_any_element(),
        _ => body,
    };

    col = col.child(
        div()
            .flex_1()
            .min_h(px(nara_layout::ZERO_PX))
            .w_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(body),
    );
    col
}

pub fn nara_rstack(
    overview: AnyElement,
    pip: Option<AnyElement>,
    stack_height: f32,
    content_height: f32,
    scroll_offset_y: f32,
    pip_collapsed: bool,
    palette: &ThemePalette,
) -> Div {
    let layout = resolve_rstack_layout(
        stack_height,
        pip.is_some(),
        nara_layout::PIP_DEFAULT_HEIGHT_PX,
        pip_collapsed,
    );
    let fade = scroll_fade_edges(scroll_offset_y, content_height, layout.overview_max_height);
    let mut overview_box = div()
        .relative()
        .w_full()
        .min_h(px(nara_layout::ZERO_PX))
        .max_h(px(layout.overview_max_height))
        .flex()
        .flex_col()
        .overflow_hidden()
        .p(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.nara_lift()))
        .shadow(palette.lift_2())
        .child(overview);

    for overlay in render_scroll_fade_overlay(fade, palette) {
        overview_box = overview_box.child(overlay);
    }

    let mut stack = div()
        .w(px(nara_layout::OVERVIEW_CARD_WIDTH_PX))
        .h_full()
        .min_h(px(nara_layout::ZERO_PX))
        .flex()
        .flex_col()
        .gap(px(layout.gap))
        .overflow_hidden()
        .child(overview_box);

    if let Some(pip_el) = pip {
        stack = stack.child(
            div()
                .w_full()
                .h(px(layout.pip_height))
                .flex_shrink_0()
                .overflow_hidden()
                .child(pip_el),
        );
    }
    stack
}

pub type PipToggleHandler = std::sync::Arc<dyn Fn(&mut gpui::Window, &mut gpui::App) + Send + Sync>;

pub struct NaraPipSpec {
    pub device_name: String,
    pub device_kind: String,
    pub user_collapsed: bool,
    pub body: Option<AnyElement>,
    pub on_toggle: Option<PipToggleHandler>,
}

pub fn nara_rstack_with_pip(
    overview: AnyElement,
    pip: Option<NaraPipSpec>,
    stack_height: f32,
    content_height: f32,
    scroll_offset_y: f32,
    palette: &ThemePalette,
) -> Div {
    let user_collapsed = pip.as_ref().is_some_and(|p| p.user_collapsed);
    let layout = resolve_rstack_layout(
        stack_height,
        pip.is_some(),
        nara_layout::PIP_DEFAULT_HEIGHT_PX,
        user_collapsed,
    );
    let pip_el = pip.map(|spec| {
        nara_pip_frame_interactive(
            &spec.device_name,
            &spec.device_kind,
            layout.pip_collapsed,
            spec.body,
            spec.on_toggle,
            palette,
        )
        .into_any_element()
    });
    nara_rstack(
        overview,
        pip_el,
        stack_height,
        content_height,
        scroll_offset_y,
        layout.pip_collapsed,
        palette,
    )
}

pub fn nara_pip_frame_interactive(
    device_name: &str,
    device_kind: &str,
    collapsed: bool,
    body: Option<AnyElement>,
    on_toggle: Option<PipToggleHandler>,
    palette: &ThemePalette,
) -> Div {
    use gpui::{InteractiveElement, StatefulInteractiveElement, prelude::FluentBuilder};
    let header_base = div()
        .id("nara-pip-toggle")
        .w_full()
        .h(px(nara_layout::PIP_COLLAPSED_HEIGHT_PX))
        .flex_shrink_0()
        .px(px(space::S3U))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .when_some(on_toggle, |el, handler| {
            el.cursor_pointer()
                .on_click(move |_, window, cx| handler(window, cx))
        })
        .child(
            div()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .flex_col()
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::UI))
                        .line_height(px(type_scale::LH_UI))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .child(device_name.to_string()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg3))
                        .child(device_kind.to_string()),
                ),
        )
        .child(icon_svg(
            if collapsed {
                IconName::ChevronRight
            } else {
                IconName::ChevronDown
            },
            component_size::ICON_MD,
            Hsla::from(rgb(palette.fg3)),
        ));
    let mut frame = div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(radius::MD))
        .bg(rgb(palette.nara_lift()))
        .child(header_base);
    if !collapsed && let Some(content) = body {
        frame = frame.child(
            div()
                .flex_1()
                .min_h(px(nara_layout::ZERO_PX))
                .w_full()
                .overflow_hidden()
                .child(content),
        );
    }
    frame
}

pub fn nara_pip_frame(
    device_name: &str,
    device_kind: &str,
    collapsed: bool,
    body: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let mut frame = div()
        .w_full()
        .h_full()
        .flex()
        .flex_col()
        .overflow_hidden()
        .rounded(px(radius::MD))
        .bg(rgb(palette.nara_lift()))
        .child(
            div()
                .w_full()
                .h(px(nara_layout::PIP_COLLAPSED_HEIGHT_PX))
                .flex_shrink_0()
                .px(px(space::S3U))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w(px(nara_layout::ZERO_PX))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .truncate()
                                .text_size(px(type_scale::UI))
                                .line_height(px(type_scale::LH_UI))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(device_name.to_string()),
                        )
                        .child(
                            div()
                                .truncate()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(device_kind.to_string()),
                        ),
                )
                .child(icon_svg(
                    if collapsed {
                        IconName::ChevronRight
                    } else {
                        IconName::ChevronDown
                    },
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg3)),
                )),
        );
    if !collapsed && let Some(content) = body {
        frame = frame.child(
            div()
                .flex_1()
                .min_h(px(nara_layout::ZERO_PX))
                .w_full()
                .overflow_hidden()
                .child(content),
        );
    }
    frame
}

pub struct NaraSheet {
    pub title: String,
    pub body: String,
    pub primary_label: Option<String>,
    pub secondary_label: Option<String>,
    pub state: PartState,
    pub is_alert: bool,
}

pub fn nara_sheet(sheet: NaraSheet, palette: &ThemePalette) -> Div {
    let disabled = sheet.state == PartState::Offline;
    let mut actions = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap(px(space::S2U));
    let mut count = 0usize;
    if let Some(secondary) = sheet.secondary_label {
        actions = actions.child(render_action_button(&secondary, false, false, palette));
        count += 1;
    }
    if let Some(primary) = sheet.primary_label
        && count < nara_layout::MAX_ALERT_BUTTONS
    {
        actions = actions.child(render_action_button(&primary, true, disabled, palette));
    }

    div()
        .w_full()
        .max_w(px(if sheet.is_alert {
            nara_layout::DOCK_WIDTH_PX
        } else {
            nara_layout::HOST_BAR_MAX_WIDTH_PX
        }))
        .p(px(space::S4U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line2))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .child(
            div()
                .text_size(px(type_scale::TITLE))
                .line_height(px(type_scale::LH_TITLE))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(sheet.title),
        )
        .child(
            div()
                .text_size(px(type_scale::BODY))
                .line_height(px(type_scale::LH_BODY))
                .text_color(rgb(palette.fg2))
                .child(sheet.body),
        )
        .child(actions)
}

pub fn nara_filter_capsule_grid(
    selected: ConversationFilter,
    focused: Option<ConversationFilter>,
    counts: FilterCapsuleCounts,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Div {
    let make_capsule = |filter: ConversationFilter| {
        let state = match (selected == filter, focused == Some(filter)) {
            (true, true) => RowState::FocusedSelected,
            (true, false) => RowState::Selected,
            (false, true) => RowState::Focused,
            (false, false) => RowState::Normal,
        };
        let count_text = counts.count_for(filter).to_string();
        let base = div()
            .flex_1()
            .min_w(px(nara_layout::ZERO_PX))
            .min_h(px(nara_layout::FILTER_CAPSULE_HEIGHT_PX))
            .px(px(space::S2_5U))
            .py(px(space::S1U))
            .rounded(px(radius::PILL))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S1_5U))
            .child(
                div()
                    .truncate()
                    .whitespace_nowrap()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(if selected == filter {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .child(filter.label(lang)),
            )
            .child(
                div()
                    .flex_shrink_0()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(if selected == filter {
                        rgb(palette.fg2)
                    } else {
                        rgb(palette.fg4)
                    })
                    .child(count_text),
            );
        apply_nara_row_style(base, state, palette)
    };

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(make_capsule(ConversationFilter::All))
                .child(make_capsule(ConversationFilter::Running)),
        )
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(make_capsule(ConversationFilter::Waiting))
                .child(make_capsule(ConversationFilter::Unread)),
        )
}

pub fn nara_host_notice_box(
    notice: &HostResourceNotice,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Div {
    nara_host_notice_box_with_snooze(notice, lang, false, None, palette)
}

pub fn nara_host_notice_box_with_snooze(
    notice: &HostResourceNotice,
    lang: NaraDisplayLang,
    menu_open: bool,
    snooze_actions_slot: Option<AnyElement>,
    palette: &ThemePalette,
) -> Div {
    let mut text = div()
        .w(px(nara_layout::HOST_ALERT_WIDTH_PX - space::S8U))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S0_5U))
        .child(
            div()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(notice.title.clone()),
        );
    if let Some(reason) = &notice.reason {
        text = text.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg2))
                .child(reason.clone()),
        );
    }
    if !notice.metrics.is_empty() {
        text = text.child(
            div()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(notice.metrics.clone()),
        );
    }
    let mut outer = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .max_w(px(nara_layout::HOST_ALERT_WIDTH_PX))
        .flex_shrink_0()
        .p(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(rgba(palette.hov))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_start()
                .gap(px(space::S3U))
                .child(
                    div()
                        .size(px(component_size::ICON_LG))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_svg(
                            IconName::Alert,
                            component_size::ICON_MD,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                )
                .child(text),
        );
    if notice.can_free_disk {
        outer = outer.child(
            div()
                .w_full()
                .pl(px(space::S7U))
                .pt(px(space::S1U))
                .flex()
                .child(render_action_button(
                    lang.text("공간 비우기", "Free space"),
                    false,
                    false,
                    palette,
                )),
        );
    } else if notice.can_snooze {
        let controls = match snooze_actions_slot {
            Some(slot) => slot,
            None => {
                let mut row = div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .gap(px(space::S1_5U))
                    .child(render_action_button(
                        lang.text(
                            if menu_open { "접기" } else { "더 보기" },
                            if menu_open { "Less" } else { "More" },
                        ),
                        false,
                        false,
                        palette,
                    ));
                if menu_open {
                    row = row
                        .child(
                            div()
                                .text_size(px(type_scale::XS2))
                                .line_height(px(type_scale::LH_XS2))
                                .text_color(rgb(palette.fg3))
                                .child(lang.text("이 기기에서 숨기기", "Hide on this device")),
                        )
                        .child(render_action_button(
                            lang.text("풀릴 때까지", "Until it clears"),
                            false,
                            false,
                            palette,
                        ))
                        .child(render_action_button(
                            lang.text("1시간", "1 hour"),
                            false,
                            false,
                            palette,
                        ));
                }
                row.into_any_element()
            }
        };
        outer = outer.child(
            div()
                .w_full()
                .pl(px(space::S7U))
                .pt(px(space::S1U))
                .child(controls),
        );
    }
    outer
}

impl HostResourceNotice {
    pub fn fit_bar_title(
        &mut self,
        center_width: f32,
        compact: bool,
        action: &str,
        window: &Window,
    ) -> Option<String> {
        use unicode_segmentation::UnicodeSegmentation;

        if self.kind != super::HostPressureKind::Cpu {
            return None;
        }
        let text = window.text_system();
        let mut style = window.text_style();
        let small_width = |label: &str| {
            let label = label.split_whitespace().collect::<Vec<_>>().join(" ");
            let run = style.to_run(label.len());
            text.shape_line(label.into(), px(type_scale::XS2), &[run], None)
                .width
                .ceil()
        };
        let padding = space::S4U * 2.0;
        let bar = (center_width - padding).min(nara_layout::HOST_BAR_MAX_WIDTH_PX);
        let mut width = px(bar - padding - component_size::ICON_MD - space::S2U).floor();
        if !action.is_empty() {
            width -= small_width(action) + px(space::S4U + space::S3U);
        }
        if !compact && !self.metrics.trim().is_empty() {
            width -= small_width(&self.metrics) + px(space::S2U);
        }
        let max_lines = if compact {
            nara_layout::HOST_TITLE_LINES
        } else {
            1
        };
        style.font_weight = FontWeight::MEDIUM;
        let fits = |title: &str| {
            text.shape_text(
                title.to_owned().into(),
                px(type_scale::UI),
                &[style.to_run(title.len())],
                Some(width.max(px(space::S1U))),
                Some(max_lines + 1),
            )
            .is_ok_and(|lines| lines.len() == 1 && lines[0].wrap_boundaries.len() < max_lines)
        };
        self.title = self.title.split_whitespace().collect::<Vec<_>>().join(" ");
        if fits(&self.title) {
            return None;
        }
        let clusters: Vec<_> = self.title.graphemes(true).collect();
        let mut short = "…".to_string();
        let mut low = 1;
        let mut high = clusters.len();
        while low < high {
            let keep = low + (high - low) / 2;
            let front = clusters[..keep / 2].concat();
            let back = clusters[clusters.len() - keep.div_ceil(2)..].concat();
            let candidate = format!("{}…{}", front.trim_end(), back.trim_start());
            if fits(&candidate) {
                short = candidate;
                low = keep + 1;
            } else {
                high = keep;
            }
        }
        Some(std::mem::replace(&mut self.title, short))
    }
}

pub fn nara_host_notice_bar(
    notice: &HostResourceNotice,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Div {
    let action =
        render_action_button(lang.text("보기", "View"), false, false, palette).into_any_element();
    nara_host_notice_bar_with_actions(notice, Some(action), None, false, palette)
}

pub fn nara_host_notice_bar_with_actions(
    notice: &HostResourceNotice,
    trailing_action: Option<AnyElement>,
    expanded_slot: Option<AnyElement>,
    compact: bool,
    palette: &ThemePalette,
) -> Div {
    let title_base = div()
        .min_w(px(nara_layout::ZERO_PX))
        .max_w_full()
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg))
        .child(notice.title.clone());
    let title_el = if compact {
        title_base
            .w_full()
            .overflow_hidden()
            .line_clamp(nara_layout::HOST_TITLE_LINES)
    } else {
        title_base.truncate()
    };
    let has_metrics = !notice.metrics.trim().is_empty();
    let metrics_el = has_metrics.then(|| {
        if compact {
            div()
                .w_full()
                .min_w(px(nara_layout::ZERO_PX))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(notice.metrics.clone())
        } else {
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .child(notice.metrics.clone())
        }
    });
    let text_group = if compact {
        let mut col = div()
            .flex_1()
            .min_w(px(nara_layout::ZERO_PX))
            .flex()
            .flex_col()
            .gap(px(space::S0_5U))
            .child(title_el);
        if let Some(metrics) = metrics_el {
            col = col.child(metrics);
        }
        col
    } else {
        let mut row = div()
            .flex_1()
            .min_w(px(nara_layout::ZERO_PX))
            .flex()
            .items_center()
            .gap(px(space::S2U))
            .child(title_el);
        if let Some(metrics) = metrics_el {
            row = row.child(metrics);
        }
        row
    };
    let is_expanded = expanded_slot.is_some();
    let header_min_h = if is_expanded {
        nara_layout::ZERO_PX
    } else {
        nara_layout::HOST_BAR_HEIGHT_PX
    };
    let mut header = div()
        .w_full()
        .min_w(px(nara_layout::ZERO_PX))
        .min_h(px(header_min_h))
        .pt(px(space::S1_5U))
        .pb(px(if is_expanded {
            space::S1U
        } else {
            space::S1_5U
        }))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
        .child(
            div()
                .flex_1()
                .min_w(px(nara_layout::ZERO_PX))
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .size(px(component_size::ICON_MD))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon_svg(
                            IconName::Alert,
                            component_size::ICON_MD,
                            Hsla::from(rgb(palette.fg3)),
                        )),
                )
                .child(text_group),
        );
    if let Some(action) = trailing_action {
        header = header.child(div().flex_shrink_0().child(action));
    }
    let mut bar = div()
        .w_full()
        .max_w(px(nara_layout::HOST_BAR_MAX_WIDTH_PX))
        .min_h(px(nara_layout::HOST_BAR_HEIGHT_PX))
        .px(px(space::S4U))
        .rounded(px(radius::LG))
        .bg(rgba(palette.hov))
        .flex()
        .flex_col()
        .child(header);
    if let Some(expanded) = expanded_slot {
        bar = bar.pb(px(space::S1_5U)).child(
            div()
                .w_full()
                .pl(px(space::S6U))
                .flex()
                .flex_col()
                .gap(px(space::S1U))
                .child(expanded),
        );
    }
    bar
}

pub type RunningServerToggleHandler = Arc<dyn Fn(&mut Window, &mut App) + 'static>;
pub type RunningServerItemHandler =
    Arc<dyn Fn(&RunningServerItem, &mut Window, &mut App) + 'static>;

#[derive(Default)]
pub struct RunningServerActions {
    pub on_toggle: Option<RunningServerToggleHandler>,
    pub on_open: Option<RunningServerItemHandler>,
    pub on_copy: Option<RunningServerItemHandler>,
}

pub fn visible_running_server_count(total: usize, expanded: bool) -> usize {
    if expanded { total } else { 0 }
}

fn is_valid_http_url(url: &str) -> bool {
    if url.is_empty() || url.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
        return false;
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    if !scheme.eq_ignore_ascii_case("http") && !scheme.eq_ignore_ascii_case("https") {
        return false;
    }
    let authority_end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let authority = &rest[..authority_end];
    if authority.is_empty() {
        return false;
    }
    let hostport = authority.rsplit_once('@').map_or(authority, |(_, hp)| hp);
    if hostport.is_empty() {
        return false;
    }
    if let Some(after_open) = hostport.strip_prefix('[') {
        let Some((host, tail)) = after_open.split_once(']') else {
            return false;
        };
        if Ipv6Addr::from_str(host).is_err() {
            return false;
        }
        if tail.is_empty() {
            return true;
        }
        let Some(port) = tail.strip_prefix(':') else {
            return false;
        };
        return !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok();
    }
    if let Some((host, port)) = hostport.split_once(':') {
        if host.is_empty() || port.contains(':') {
            return false;
        }
        return !port.is_empty()
            && port.bytes().all(|b| b.is_ascii_digit())
            && port.parse::<u16>().is_ok();
    }
    true
}

pub fn running_server_open_url(srv: &RunningServerItem) -> Option<String> {
    let trimmed = srv.url.trim();
    let candidate = if !trimmed.is_empty() {
        trimmed.to_string()
    } else {
        let host = srv.host.trim();
        if host.is_empty() || srv.port == 0 {
            return None;
        }
        if host.contains(':') && !(host.starts_with('[') && host.ends_with(']')) {
            format!("http://[{host}]:{}", srv.port)
        } else {
            format!("http://{host}:{}", srv.port)
        }
    };
    is_valid_http_url(&candidate).then_some(candidate)
}

pub fn nara_running_servers_section(
    servers: &[RunningServerItem],
    expanded: bool,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Div {
    nara_running_servers_section_interactive(
        servers,
        expanded,
        RunningServerActions::default(),
        lang,
        palette,
    )
}

pub fn nara_running_servers_section_interactive(
    servers: &[RunningServerItem],
    expanded: bool,
    actions: RunningServerActions,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
) -> Div {
    let header_value = if servers.is_empty() {
        lang.text("없음", "None").to_string()
    } else {
        servers.len().to_string()
    };
    let mut header = div()
        .id("running-servers-header")
        .w_full()
        .h(px(nara_layout::HOST_SERVER_HEADER_HEIGHT_PX))
        .px(px(space::S2U))
        .rounded(px(radius::MD))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .hover(|s| s.bg(rgba(palette.hov)))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(icon_svg(
                    IconName::Globe,
                    component_size::ICON_MD,
                    Hsla::from(rgb(palette.fg3)),
                ))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg3))
                        .child(lang.text("실행 중인 서버", "Running servers")),
                ),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(space::S1U))
                .child(
                    div()
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg4))
                        .child(header_value),
                )
                .child(icon_svg(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    component_size::ICON_SM,
                    Hsla::from(rgb(palette.fg4)),
                )),
        );
    if let Some(on_toggle) = actions.on_toggle {
        header = header
            .cursor_pointer()
            .on_click(move |_, window, cx| on_toggle(window, cx));
    }

    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(header);
    let visible_count = visible_running_server_count(servers.len(), expanded);
    if visible_count == 0 {
        return section;
    }

    for (idx, srv) in servers.iter().take(visible_count).enumerate() {
        let subtitle = server_subtitle(srv, lang);
        let addr = format!("{}:{}", srv.host, srv.port);
        let source_icon = match srv.source {
            ServerSourceKind::Project => IconName::Folder,
            ServerSourceKind::Agent => IconName::Sparkles,
            ServerSourceKind::Host => IconName::Terminal,
        };
        let mut copy_btn = div()
            .id(("running-server-copy", idx))
            .size(px(nara_layout::HOST_COPY_BUTTON_PX))
            .flex_shrink_0()
            .rounded(px(radius::SM))
            .flex()
            .items_center()
            .justify_center()
            .hover(|s| s.bg(rgba(palette.sel)))
            .child(icon_svg(
                IconName::Link,
                component_size::ICON_SM,
                Hsla::from(rgb(palette.fg3)),
            ));
        if let Some(on_copy) = actions.on_copy.clone() {
            let srv_copy = srv.clone();
            copy_btn = copy_btn
                .cursor_pointer()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_copy(&srv_copy, window, cx);
                });
        }
        let mut row = div()
            .id(("running-server-row", idx))
            .w_full()
            .h(px(nara_layout::HOST_SERVER_ROW_HEIGHT_PX))
            .px(px(space::S2U))
            .rounded(px(radius::MD))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(space::S2U))
            .hover(|s| s.bg(rgba(palette.hov)))
            .child(icon_svg(
                source_icon,
                component_size::ICON_MD,
                Hsla::from(rgb(palette.fg3)),
            ))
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
                            .text_color(rgb(palette.fg))
                            .child(addr),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .text_color(rgb(palette.fg3))
                            .child(subtitle),
                    ),
            )
            .child(copy_btn);
        if let Some(on_open) = actions.on_open.clone() {
            let srv_open = srv.clone();
            row = row
                .cursor_pointer()
                .on_click(move |_, window, cx| on_open(&srv_open, window, cx));
        }
        section = section.child(row);
    }
    section
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NaraConnectionLineState {
    Reconnecting {
        host_name: Option<String>,
        received_until: Option<String>,
    },
    Disconnected {
        received_until: Option<String>,
        reconnect_label: String,
    },
}

pub fn format_connection_line_label(state: &NaraConnectionLineState) -> String {
    format_connection_line_label_for_lang(state, NaraDisplayLang::Ko)
}

pub fn format_connection_line_label_for_lang(
    state: &NaraConnectionLineState,
    lang: NaraDisplayLang,
) -> String {
    match state {
        NaraConnectionLineState::Reconnecting { host_name, .. } => {
            let host = host_name
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| lang.text("컴퓨터", "host"));
            match lang {
                NaraDisplayLang::Ko => format!("{host}에 다시 연결하는 중"),
                NaraDisplayLang::En => format!("Reconnecting to {host}"),
            }
        }
        NaraConnectionLineState::Disconnected { .. } => {
            super::UiCopyKey::ShellStatusDisconnected
                .text(lang)
                .to_string()
        }
    }
}

pub fn format_received_until_label(received_until: Option<&str>) -> Option<String> {
    format_received_until_label_for_lang(received_until, NaraDisplayLang::Ko)
}

pub fn format_received_until_label_for_lang(
    received_until: Option<&str>,
    lang: NaraDisplayLang,
) -> Option<String> {
    let raw = received_until?.trim();
    if raw.is_empty() || raw == "--:--:--" {
        return None;
    }
    let hhmm = if raw.len() >= 5 && raw.as_bytes().get(2) == Some(&b':') {
        &raw[..5]
    } else {
        raw
    };
    Some(match lang {
        NaraDisplayLang::Ko => format!("{hhmm}까지 받음"),
        NaraDisplayLang::En => format!("Last received {hhmm}"),
    })
}

pub fn nara_connection_line(
    state: &NaraConnectionLineState,
    palette: &ThemePalette,
    on_reconnect: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Div {
    nara_connection_line_for_lang(state, NaraDisplayLang::Ko, palette, on_reconnect)
}

pub fn nara_connection_line_for_lang(
    state: &NaraConnectionLineState,
    lang: NaraDisplayLang,
    palette: &ThemePalette,
    on_reconnect: Option<Arc<dyn Fn() + Send + Sync>>,
) -> Div {
    let label = format_connection_line_label_for_lang(state, lang);
    let received = match state {
        NaraConnectionLineState::Reconnecting { received_until, .. }
        | NaraConnectionLineState::Disconnected { received_until, .. } => {
            format_received_until_label_for_lang(received_until.as_deref(), lang)
        }
    };
    let icon = match state {
        NaraConnectionLineState::Reconnecting { .. } => IconName::Refresh,
        NaraConnectionLineState::Disconnected { .. } => IconName::WifiOff,
    };
    let mut row = div()
        .relative()
        .w_full()
        .h(px(nara_layout::CONNECTION_LINE_HEIGHT_PX))
        .flex_shrink_0()
        .px(px(space::S6U))
        .bg(rgb(palette.s1))
        .border_t_1()
        .border_b_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .justify_center()
        .flex_nowrap()
        .gap(px(space::S2U))
        .overflow_hidden()
        .child(div().flex_shrink_0().child(icon_svg(
            icon,
            component_size::ICON_SM,
            Hsla::from(rgb(palette.fg3)),
        )))
        .child(
            div()
                .min_w(px(nara_layout::ZERO_PX))
                .truncate()
                .whitespace_nowrap()
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .text_color(rgb(palette.fg3))
                .child(label),
        );
    if let Some(until) = received {
        row = row.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(until),
        );
    }
    if let NaraConnectionLineState::Disconnected {
        reconnect_label, ..
    } = state
    {
        let on_click = on_reconnect;
        row = row.child(
            div()
                .id("disconnect-banner-reconnect-btn")
                .tab_index(0)
                .flex_shrink_0()
                .px(px(space::S2_5U))
                .py(px(space::S1U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .hover(|s| s.bg(rgb(palette.s3)))
                .focus(|s| s.bg(rgb(palette.s3)))
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg))
                .whitespace_nowrap()
                .cursor_pointer()
                .on_click(move |_, _, _| {
                    if let Some(handler) = on_click.as_ref() {
                        handler();
                    }
                })
                .child(reconnect_label.clone()),
        );
    }
    row
}

pub fn nara_toggle_switch(
    id: &'static str,
    checked: bool,
    enabled: bool,
    palette: &ThemePalette,
) -> gpui::Stateful<Div> {
    let track_bg = if checked {
        palette.nara_mine()
    } else if enabled {
        palette.s3
    } else {
        palette.s2
    };
    let knob_bg = if enabled {
        palette.action_fg
    } else {
        palette.fg2
    };
    div()
        .id(id)
        .flex_shrink_0()
        .w(px(nara_layout::SWITCH_WIDTH_PX))
        .h(px(nara_layout::SWITCH_HEIGHT_PX))
        .p(px(space::S0_5U))
        .rounded(px(radius::PILL))
        .bg(rgb(track_bg))
        .flex()
        .items_center()
        .when(checked, |d| d.justify_end())
        .when(!checked, |d| d.justify_start())
        .when(enabled, |d| {
            d.tab_index(0)
                .cursor_pointer()
                .focus(|s| s.shadow(palette.settings_outline(rgb(palette.fg3).into())))
        })
        .child(
            div()
                .flex_shrink_0()
                .size(px(nara_layout::SWITCH_KNOB_PX))
                .rounded_full()
                .bg(rgb(knob_bg))
                .shadow(palette.lift_1()),
        )
}

pub fn nara_thread_dock(body: AnyElement, width_px: f32, palette: &ThemePalette) -> Div {
    div()
        .w(px(width_px))
        .h_full()
        .min_h(px(nara_layout::ZERO_PX))
        .min_w(px(nara_layout::ZERO_PX))
        .flex_shrink_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .bg(rgb(palette.nara_lift()))
        .border_l(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .child(
            div()
                .id("nara-thread-dock-scroll")
                .flex_1()
                .min_h(px(nara_layout::ZERO_PX))
                .w_full()
                .overflow_y_scroll()
                .px(px(space::S4U))
                .py(px(space::S4U))
                .child(body),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_server(port: u16, url: &str) -> RunningServerItem {
        RunningServerItem {
            host: "127.0.0.1".to_string(),
            port,
            url: url.to_string(),
            label: "web".to_string(),
            source: ServerSourceKind::Project,
            project_id: Some("p1".to_string()),
        }
    }

    #[test]
    fn running_servers_hide_all_rows_when_collapsed_and_show_all_when_expanded() {
        assert_eq!(visible_running_server_count(0, false), 0);
        assert_eq!(visible_running_server_count(5, false), 0);
        assert_eq!(visible_running_server_count(0, true), 0);
        assert_eq!(visible_running_server_count(5, true), 5);
    }

    #[test]
    fn running_server_open_url_validates_http_schemes_and_falls_back() {
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://127.0.0.1:3000")),
            Some("http://127.0.0.1:3000".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "HTTP://127.0.0.1:3000")),
            Some("HTTP://127.0.0.1:3000".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(8443, "https://localhost:8443/app")),
            Some("https://localhost:8443/app".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(8443, "HTTPS://LOCALHOST:8443/app")),
            Some("HTTPS://LOCALHOST:8443/app".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(5173, "")),
            Some("http://127.0.0.1:5173".to_string())
        );
        assert_eq!(
            running_server_open_url(&RunningServerItem {
                host: "::1".to_string(),
                port: 3000,
                url: String::new(),
                label: "web".to_string(),
                source: ServerSourceKind::Project,
                project_id: Some("p1".to_string()),
            }),
            Some("http://[::1]:3000".to_string())
        );
        assert_eq!(
            running_server_open_url(&RunningServerItem {
                host: "[::1]".to_string(),
                port: 3000,
                url: String::new(),
                label: "web".to_string(),
                source: ServerSourceKind::Project,
                project_id: Some("p1".to_string()),
            }),
            Some("http://[::1]:3000".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://[::1]:3000/ok")),
            Some("http://[::1]:3000/ok".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://[::1]:3000")),
            Some("http://[::1]:3000".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "http://[2001:db8::1]:8080")),
            Some("http://[2001:db8::1]:8080".to_string())
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://[invalid]:3000")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://[127.0.0.1]:3000")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://[::1%25en0]:3000")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(3000, "http://[fe80::1%en0]:3000")),
            None
        );
        assert_eq!(
            running_server_open_url(&RunningServerItem {
                host: "invalid:host".to_string(),
                port: 3000,
                url: String::new(),
                label: "web".to_string(),
                source: ServerSourceKind::Project,
                project_id: Some("p1".to_string()),
            }),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "http://")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "https://")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "http://127.0.0.1:8080/a b")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "http://127.0.0.1:8080\t/x")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "http://[]")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "http://127.0.0.1:99999")),
            None
        );
        assert_eq!(
            running_server_open_url(&sample_server(8080, "javascript:alert(1)")),
            None
        );
    }
}
