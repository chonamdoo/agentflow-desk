pub use desk_ui_kit::nara;

#[path = "ui_components/choice_menu.rs"]
pub(crate) mod choice_menu;
#[path = "ui_components/decision.rs"]
pub(crate) mod decision;
#[path = "ui_components/factory_stop.rs"]
pub(crate) mod factory_stop;
#[path = "ui_components/file_viewer.rs"]
pub(crate) mod file_viewer;
#[path = "ui_components/home_project_request.rs"]
pub(crate) mod home_project_request;
#[path = "ui_components/media_lightbox.rs"]
pub(crate) mod media_lightbox;
#[path = "ui_components/page.rs"]
pub(crate) mod page;
#[path = "ui_components/page_text.rs"]
pub(crate) mod page_text;
#[path = "ui_components/self_improvement.rs"]
pub(crate) mod self_improvement;
#[path = "ui_components/turn_jump_rail.rs"]
pub(crate) mod turn_jump_rail;

use desk_ui_kit::lang_format;
use desk_ui_kit::nara::NaraDisplayLang;
use std::cell::RefCell;
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use desk_protocol::{
    BotApprovalCard, McpPreviewServer, McpPreviewStatus, ProjectRemoveBlocker, ProviderRegistry,
};
use gpui::{
    AnyElement, AnyView, App, Bounds, Context, Corner, Div, FontWeight, Hsla, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Pixels, ScrollHandle, SharedString, Stateful, Styled,
    Window, anchored, deferred, div, prelude::*, px, rgb, rgba,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::bot_avatars::{render_resolved_bot_avatar, resolve_bot_avatar};
use crate::icons::{IconName, icon_svg};
use crate::theme::{
    MONO_FONT_FAMILY, StatusTone, ThemePalette, border, component_size, danger_pill_colors, dim,
    radius, space, status_pill, type_scale,
};

pub fn render_wrap_chip_row() -> Div {
    div()
        .w_full()
        .min_w(Pixels::ZERO)
        .flex()
        .flex_wrap()
        .gap(px(space::S1U))
}

pub fn render_wrap_row_between() -> Div {
    render_wrap_row().justify_between()
}

pub fn render_wrap_row_tight() -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S1_5U))
}

pub fn render_wrap_row_between_fit() -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
}

pub fn render_wrap_row() -> Div {
    div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
}

pub fn render_wrap_row_between_clamped() -> Div {
    render_wrap_row_between().min_w(Pixels::ZERO)
}

pub fn render_fill_column_compact() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S0_5U))
}

pub fn render_row_between() -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
}

pub fn render_sunk_section_card(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
}

pub fn render_fixed_row_between() -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
}

pub fn render_fill_clip() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .min_h_0()
        .h_full()
        .overflow_hidden()
}

pub fn render_fixed_wrap_row_tight() -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .gap(px(space::S1_5U))
}

pub fn render_row_between_clamped() -> Div {
    render_row_between().min_w(Pixels::ZERO)
}

pub fn render_fill_column() -> Div {
    div().flex_1().min_w_0().min_h_0().flex().flex_col()
}

pub fn render_fill_column_dense() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::legacy::PX3))
}

pub fn render_wrap_row_tight_clamped() -> Div {
    render_wrap_row_tight().min_w(Pixels::ZERO)
}

pub fn render_fill_column_clip() -> Div {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_col()
        .overflow_hidden()
}

pub fn render_wrap_row_between_tight_clamped() -> Div {
    render_wrap_row_tight_clamped().justify_between()
}

pub fn render_fill_row() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap(px(space::S2U))
}

pub fn render_fill_column_sm() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
}

pub fn render_section_stack() -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
}

pub fn render_danger_notice(
    danger_bg: impl Into<gpui::Fill>,
    danger_border: impl Into<Hsla>,
    danger_fg: impl Into<Hsla>,
) -> Div {
    div()
        .flex_shrink_0()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::legacy::R8))
        .bg(danger_bg)
        .border_1()
        .border_color(danger_border)
        .text_size(px(type_scale::legacy::T12))
        .text_color(danger_fg)
}

pub fn render_mono_caption(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS3))
        .text_color(rgb(palette.fg3))
}

pub fn render_fill_row_clip() -> Div {
    div()
        .flex_1()
        .min_h_0()
        .w_full()
        .flex()
        .flex_row()
        .overflow_hidden()
}

pub fn render_row_between_tight() -> Div {
    div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S1_5U))
}

pub fn render_column_tight_clamped() -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
}

pub fn render_fixed_section_column() -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
}

pub fn render_fill_column_wide() -> Div {
    div()
        .flex_1()
        .min_w(px(dim::legacy::D200))
        .flex()
        .flex_col()
        .gap(px(space::S0_5U))
}

pub fn render_workspace_content(frame: crate::theme::workspace_content::Frame, column: Div) -> Div {
    div()
        .w_full()
        .px(px(frame.inset))
        .pt(px(frame.top))
        .pb(px(space::S6U))
        .flex()
        .justify_center()
        .child(column.flex_1().min_w_0().max_w(px(frame.width)))
}

pub fn render_padded_section_column() -> Div {
    div()
        .w_full()
        .py(px(space::S2U))
        .flex()
        .flex_col()
        .gap(px(space::S3U))
}

pub fn render_fixed_column_sm() -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
}

pub fn render_fixed_column_md() -> Div {
    div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
}

pub fn render_settings_summary_card(palette: &ThemePalette) -> Div {
    div()
        .relative()
        .w_full()
        .max_w(px(crate::theme::settings_layout::CARD_MAX_WIDTH_PX))
        .flex_shrink_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .shadow(palette.lift_1())
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S3U))
}

pub fn render_raised_card_column(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex_shrink_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S2_5U))
}

pub fn render_note_panel(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .px(px(space::S3_5U))
        .py(px(space::S2_5U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::legacy::T12))
        .text_color(rgb(palette.fg3))
}

pub fn render_raised_settings_card(palette: &ThemePalette) -> Div {
    div()
        .relative()
        .w_full()
        .max_w(px(crate::theme::settings_layout::CARD_MAX_WIDTH_PX))
        .flex_shrink_0()
        .p(px(space::S4U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .shadow(palette.lift_1())
        .flex()
        .flex_col()
        .gap(px(space::S3U))
}

pub fn render_mono_value(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.fg))
}

pub fn render_sunk_section(palette: &ThemePalette) -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
}

pub fn render_section_caption_bold(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .max_w_full()
        .text_size(px(type_scale::XS2))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(palette.fg3))
}

pub fn render_muted_note_panel(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .px(px(space::S3U))
        .py(px(space::S2U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::legacy::T12))
        .text_color(rgb(palette.fg3))
}

pub fn render_row_title_semibold(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .text_size(px(type_scale::BODY))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg))
        .whitespace_nowrap()
}

pub fn render_surface_card_column(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .p(px(space::S3_5U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .flex()
        .flex_col()
        .gap(px(space::S2U))
}

pub fn render_ui_title_semibold(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(type_scale::UI))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg))
}

pub fn render_sunk_chip_bar(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .px(px(space::S2_5U))
        .py(px(space::legacy::PX7))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::S2_5U))
}

pub fn render_mono_label_strong(palette: &ThemePalette) -> Div {
    div()
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::legacy::T11_5))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg))
        .whitespace_nowrap()
}

pub fn render_sunk_compact_card(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1U))
}

pub fn render_truncated_ui_title(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .min_w(px(0.0))
        .truncate()
        .text_size(px(type_scale::UI))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg))
}

pub fn render_solid_button_frame(btn_bg: impl Into<gpui::Fill>, btn_fg: impl Into<Hsla>) -> Div {
    div()
        .px(px(space::S3U))
        .py(px(space::S1_5U))
        .rounded(px(radius::legacy::R6))
        .bg(btn_bg)
        .text_color(btn_fg)
        .text_size(px(type_scale::legacy::T12))
        .font_weight(FontWeight::SEMIBOLD)
}

pub fn render_label_semibold_muted(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .text_size(px(type_scale::legacy::T12))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg2))
}

pub fn render_sunk_toggle_group(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .items_center()
        .gap(px(space::S0_5U))
        .p(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
}

pub fn render_empty_state_card(palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .p(px(space::S6U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.surface_card))
        .border_1()
        .border_color(rgba(palette.border_subtle))
        .text_center()
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.fg3))
}

pub fn render_body_title_bold(palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .text_size(px(type_scale::BODY))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(palette.fg))
        .whitespace_nowrap()
}

pub fn render_truncated_body_title(palette: &ThemePalette) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .truncate()
        .text_size(px(type_scale::BODY))
        .font_weight(FontWeight::BOLD)
        .text_color(rgb(palette.fg))
}

pub(crate) type ChildLayoutProbe = Rc<RefCell<Vec<(String, Bounds<Pixels>)>>>;

pub(crate) fn probe_div_children(
    probe: Option<&ChildLayoutProbe>,
    tag: &'static str,
    el: Div,
) -> Div {
    if let Some(probe) = probe {
        let cap = Rc::clone(probe);
        el.on_children_prepainted(move |children, _, _| {
            let mut sink = cap.borrow_mut();
            for (ix, child) in children.iter().enumerate() {
                sink.push((format!("{tag}[{ix}]"), *child));
            }
        })
    } else {
        el
    }
}

pub(crate) fn render_custom_flow_chip(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::PILL))
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS3))
        .text_color(rgb(palette.fg))
        .cursor_pointer()
        .child(label.into())
}

pub(crate) fn render_connections_channel_chips(
    palette: &ThemePalette,
    probe: Option<&ChildLayoutProbe>,
    lang: NaraDisplayLang,
) -> Div {
    let mut channel_chips = div()
        .w_full()
        .flex_shrink_0()
        .flex()
        .flex_wrap()
        .gap(px(space::S1_5U));
    for name in [
        "Slack",
        "Discord",
        "Telegram",
        "Gmail",
        lang.text("소셜", "Social"),
    ] {
        channel_chips = channel_chips.child(
            div()
                .flex_shrink_0()
                .whitespace_nowrap()
                .px(px(space::S2U))
                .py(px(space::S0_5U))
                .rounded(px(radius::PILL))
                .bg(rgb(palette.s2))
                .border(px(border::HAIRLINE))
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .child(name),
        );
    }
    probe_div_children(probe, "connections-card-channels", channel_chips)
}

pub fn render_mono_tag_chip(label: impl Into<SharedString>, palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::XS))
        .bg(rgb(palette.s2))
        .font_family(MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS3))
        .line_height(px(type_scale::LH_XS3))
        .text_color(rgb(palette.fg3))
        .child(label.into())
}

pub fn render_accent_pill_badge(label: impl Into<SharedString>, palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S1_5U))
        .py(px(space::S0_5U))
        .rounded(px(radius::PILL))
        .bg(palette.tint_bg(palette.ember))
        .border(px(border::HAIRLINE))
        .border_color(palette.tint_border(palette.ember))
        .font_family(type_scale::FONT_SANS)
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg))
        .child(label.into())
}

pub fn render_popover_panel(
    id: impl Into<gpui::ElementId>,
    width_px: f32,
    header_title: impl Into<SharedString>,
    body: impl IntoElement,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .w(px(width_px))
        .max_w_full()
        .p(px(space::S1_5U))
        .rounded(px(radius::XL))
        .bg(rgb(palette.surface_popover))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.border_strong))
        .shadow(palette.lift_2())
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .border_b(px(border::HAIRLINE))
                .border_color(rgba(palette.border_subtle))
                .text_size(px(type_scale::XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.text_tertiary))
                .child(header_title.into()),
        )
        .child(body)
}

pub const DEEP_DRILL_SLUG: &str = "deep-drill";

pub(crate) fn quota_period_name(window_id: &str) -> (u8, &str) {
    match window_id.trim() {
        "weekly" | "week" | "7d" | "seven_day" | "주간" => (0, "주간"),
        "5h" | "five_hour" | "5hour" | "5시간" => (1, "5시간"),
        "weekly-opus" | "weekly_opus" | "seven_day_opus" => (2, "주간 (Opus)"),
        "weekly-sonnet" | "weekly_sonnet" | "seven_day_sonnet" => (3, "주간 (Sonnet)"),
        "daily" | "1d" | "24h" | "일간" => (4, "일간"),
        "monthly" | "월간" => (5, "월간"),
        "30d" => (5, "30일"),
        "rpm" => (6, "분당 요청"),
        "tpm" => (7, "분당 토큰"),
        "primary" => (8, "기본 한도"),
        "secondary" => (8, "추가 한도"),
        "session" => (8, "세션"),
        "account" => (8, "계정"),
        "" | "unknown" => (9, "기간 미확인"),
        other => (9, other),
    }
}

pub(crate) fn quota_period_label(window_id: &str, lang: NaraDisplayLang) -> &str {
    let (_, name) = quota_period_name(window_id);
    if lang == NaraDisplayLang::Ko {
        return name;
    }
    match name {
        "주간" => "Weekly",
        "5시간" => "5-hour",
        "주간 (Opus)" => "Weekly (Opus)",
        "주간 (Sonnet)" => "Weekly (Sonnet)",
        "일간" => "Daily",
        "월간" => "Monthly",
        "30일" => "30-day",
        "분당 요청" => "Requests per minute",
        "분당 토큰" => "Tokens per minute",
        "기본 한도" => "Primary",
        "추가 한도" => "Secondary",
        "세션" => "Session",
        "계정" => "Account",
        "기간 미확인" => "Unknown period",
        other => other,
    }
}

fn remaining_quota_percent(used_percent: Option<f64>) -> Option<u8> {
    used_percent.filter(|used| used.is_finite()).map(|used| {
        if used >= 100.0 {
            0
        } else {
            (100.0 - used.clamp(0.0, 100.0)).round().max(1.0) as u8
        }
    })
}

pub(crate) fn quota_reset_passed(raw: Option<&str>, now: i64) -> bool {
    raw.and_then(|s| {
        chrono::DateTime::parse_from_rfc3339(s)
            .ok()
            .map(|t| t.timestamp())
            .or_else(|| {
                chrono::NaiveDate::parse_from_str(s, "%Y-%m-%d")
                    .ok()?
                    .and_hms_opt(0, 0, 0)
                    .map(|t| t.and_utc().timestamp())
            })
    })
    .is_some_and(|reset| reset <= now)
}

pub(crate) fn format_utc_offset(offset: chrono::FixedOffset) -> String {
    let secs = offset.local_minus_utc();
    if secs == 0 {
        return "UTC+0".to_string();
    }
    let sign = if secs >= 0 { '+' } else { '-' };
    let abs_secs = secs.unsigned_abs();
    let hours = abs_secs / 3600;
    let mins = (abs_secs % 3600) / 60;
    if mins == 0 {
        format!("UTC{sign}{hours}")
    } else {
        format!("UTC{sign}{hours}:{mins:02}")
    }
}

pub(crate) fn quota_reset_label(raw: &str, offset: Option<chrono::FixedOffset>) -> Option<String> {
    if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return Some(date.format("%-m/%-d").to_string());
    }
    let instant = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    let local = match offset {
        Some(offset) => instant.with_timezone(&offset),
        None => instant.with_timezone(&chrono::Local).fixed_offset(),
    };
    let tz = format_utc_offset(*local.offset());
    Some(format!("{} {tz}", local.format("%-m/%-d %H:%M")))
}

pub(crate) fn quota_reset_label_at(
    raw: &str,
    now_secs: i64,
    offset: Option<chrono::FixedOffset>,
    lang: NaraDisplayLang,
) -> Option<String> {
    use chrono::Datelike;

    if let Ok(date) = chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d") {
        return Some(date.format("%-m/%-d").to_string());
    }
    let instant = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    let now_utc = chrono::DateTime::from_timestamp(now_secs, 0)?;
    let (local, now_local) = match offset {
        Some(offset) => (
            instant.with_timezone(&offset),
            now_utc.with_timezone(&offset),
        ),
        None => (
            instant.with_timezone(&chrono::Local).fixed_offset(),
            now_utc.with_timezone(&chrono::Local).fixed_offset(),
        ),
    };
    let tz = format_utc_offset(*local.offset());
    let diff_days = (local.date_naive() - now_local.date_naive()).num_days();
    let date = if local.year() != now_local.year() {
        local.format("%Y.%-m/%-d").to_string()
    } else {
        local.format("%-m/%-d").to_string()
    };
    let time = local.format("%H:%M");
    let label = match diff_days {
        0 => match lang {
            NaraDisplayLang::Ko => format!("오늘 {date} {time} {tz}"),
            NaraDisplayLang::En => format!("today {date} {time} {tz}"),
        },
        1 => match lang {
            NaraDisplayLang::Ko => format!("내일 {date} {time} {tz}"),
            NaraDisplayLang::En => format!("tomorrow {date} {time} {tz}"),
        },
        -1 => match lang {
            NaraDisplayLang::Ko => format!("어제 {date} {time} {tz}"),
            NaraDisplayLang::En => format!("yesterday {date} {time} {tz}"),
        },
        _ => format!("{date} {time} {tz}"),
    };
    Some(label)
}

pub(crate) fn quota_reset_countdown(
    raw: &str,
    now_secs: i64,
    lang: NaraDisplayLang,
) -> Option<String> {
    let reset_secs = chrono::DateTime::parse_from_rfc3339(raw)
        .ok()
        .map(|t| t.timestamp())
        .or_else(|| {
            chrono::NaiveDate::parse_from_str(raw, "%Y-%m-%d")
                .ok()?
                .and_hms_opt(0, 0, 0)
                .map(|t| t.and_utc().timestamp())
        })?;
    let delta = reset_secs - now_secs;
    if delta <= 0 {
        return None;
    }
    let total_mins = delta / 60;
    if total_mins < 1 {
        return Some(
            lang.text("초기화까지 1분 미만", "Resets in under 1m")
                .to_string(),
        );
    }
    if total_mins < 60 {
        return Some(lang_format!(
            lang,
            "초기화까지 {total_mins}분",
            "Resets in {total_mins}m"
        ));
    }
    let total_hours = total_mins / 60;
    let rem_mins = total_mins % 60;
    if total_hours < 24 {
        return Some(if rem_mins > 0 {
            lang_format!(
                lang,
                "초기화까지 {total_hours}시간 {rem_mins}분",
                "Resets in {total_hours}h {rem_mins}m"
            )
        } else {
            lang_format!(
                lang,
                "초기화까지 {total_hours}시간",
                "Resets in {total_hours}h"
            )
        });
    }
    let days = total_hours / 24;
    let rem_hours = total_hours % 24;
    Some(if rem_hours > 0 {
        lang_format!(
            lang,
            "초기화까지 {days}일 {rem_hours}시간",
            "Resets in {days}d {rem_hours}h"
        )
    } else {
        lang_format!(lang, "초기화까지 {days}일", "Resets in {days}d")
    })
}

pub(crate) fn quota_measured_at_label(
    raw: &str,
    offset: Option<chrono::FixedOffset>,
    lang: NaraDisplayLang,
) -> Option<String> {
    let instant = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    let local = match offset {
        Some(offset) => instant.with_timezone(&offset),
        None => instant.with_timezone(&chrono::Local).fixed_offset(),
    };
    let tz = format_utc_offset(*local.offset());
    Some(lang_format!(
        lang,
        "잰 시각 {} {tz}",
        "Measured at {} {tz}",
        local.format("%H:%M")
    ))
}

pub(crate) fn quota_measured_at_label_at(
    raw: &str,
    now_secs: i64,
    offset: Option<chrono::FixedOffset>,
    lang: NaraDisplayLang,
) -> Option<String> {
    use chrono::Datelike;

    let instant = chrono::DateTime::parse_from_rfc3339(raw).ok()?;
    let now_utc = chrono::DateTime::from_timestamp(now_secs, 0)?;
    let (local, now_local) = match offset {
        Some(offset) => (
            instant.with_timezone(&offset),
            now_utc.with_timezone(&offset),
        ),
        None => (
            instant.with_timezone(&chrono::Local).fixed_offset(),
            now_utc.with_timezone(&chrono::Local).fixed_offset(),
        ),
    };
    let tz = format_utc_offset(*local.offset());
    let diff_days = (local.date_naive() - now_local.date_naive()).num_days();
    let time = local.format("%H:%M");
    if diff_days == 0 {
        return Some(lang_format!(
            lang,
            "잰 시각 {time} {tz}",
            "Measured at {time} {tz}"
        ));
    }
    let date = if local.year() != now_local.year() {
        local.format("%Y.%-m/%-d").to_string()
    } else {
        local.format("%-m/%-d").to_string()
    };
    if diff_days == -1 {
        return Some(lang_format!(
            lang,
            "어제 {date} {time} {tz}에 잼",
            "Measured yesterday {date} {time} {tz}"
        ));
    }
    Some(lang_format!(
        lang,
        "{date} {time} {tz}에 잼",
        "Measured {date} {time} {tz}"
    ))
}

pub(crate) fn quota_is_exhausted(remaining_percent: Option<u8>, is_limited: bool) -> bool {
    remaining_percent == Some(0) || (is_limited && remaining_percent.is_none())
}

pub(crate) fn quota_meter_color_hex(
    remaining_percent: Option<u8>,
    is_limited: bool,
    palette: &ThemePalette,
) -> u32 {
    if quota_is_exhausted(remaining_percent, is_limited) {
        palette.failed
    } else {
        palette.fg3
    }
}

pub(crate) fn quota_reading(
    status: &str,
    used: Option<f64>,
    expired: bool,
    warn_at: f64,
    lang: NaraDisplayLang,
) -> (Option<u8>, &'static str, StatusTone) {
    let status = status.trim();
    if status.eq_ignore_ascii_case("stale") {
        return (
            None,
            lang.text("최신 한도 미확인", "Latest limit unknown"),
            StatusTone::Idle,
        );
    }
    if expired || status.eq_ignore_ascii_case("expired") {
        return (
            None,
            lang.text("초기화 후 미확인", "Unknown after reset"),
            StatusTone::Idle,
        );
    }
    let remaining = remaining_quota_percent(used);
    if status.eq_ignore_ascii_case("restricted")
        || (status.eq_ignore_ascii_case("limited") && remaining != Some(0))
    {
        return (
            remaining,
            lang.text("사용 제한", "Restricted"),
            StatusTone::Failed,
        );
    }
    if status.eq_ignore_ascii_case("unknown") || status.eq_ignore_ascii_case("unobserved") {
        return (
            None,
            lang.text("확인 안 됨", "Not checked"),
            StatusTone::Idle,
        );
    }
    match remaining {
        Some(0) => (
            remaining,
            lang.text("한도 도달", "Limit reached"),
            StatusTone::Failed,
        ),
        _ if status.eq_ignore_ascii_case("warning") || used.is_some_and(|p| p >= warn_at) => {
            (remaining, lang.text("주의", "Low"), StatusTone::Needs)
        }
        Some(_) => (remaining, lang.text("정상", "OK"), StatusTone::Done),
        None => (
            None,
            lang.text("확인 안 됨", "Not checked"),
            StatusTone::Idle,
        ),
    }
}

pub(crate) fn usage_ring(
    percent: Option<f32>,
    color: u32,
    size: f32,
    palette: &'static ThemePalette,
) -> impl IntoElement {
    gpui::canvas(
        |_, _, _| (),
        move |bounds, _, window, _| {
            let radius = (f32::from(bounds.size.width) - space::S1U) / 2.;
            for (fraction, color) in [
                (
                    1.0,
                    if color == palette.failed && percent.unwrap_or_default() == 0. {
                        rgb(color)
                    } else {
                        rgba(palette.line2)
                    },
                ),
                (percent.unwrap_or(0.) / 100., rgb(color)),
            ] {
                if fraction <= 0. {
                    continue;
                }
                let mut arc = gpui::PathBuilder::stroke(px(space::S0_5U));
                for step in 0..=48 {
                    let a = std::f32::consts::TAU * fraction * step as f32 / 48.;
                    let pt =
                        bounds.center() + gpui::point(px(radius * a.sin()), px(-radius * a.cos()));
                    if step == 0 {
                        arc.move_to(pt)
                    } else {
                        arc.line_to(pt)
                    }
                }
                if let Ok(path) = arc.build() {
                    window.paint_path(path, color);
                }
            }
        },
    )
    .size(px(size))
}

pub(crate) fn render_quota_meter(remaining: u8, fill_color: u32, palette: &ThemePalette) -> Div {
    div()
        .w_full()
        .rounded_full()
        .bg(rgb(palette.s2))
        .overflow_hidden()
        .flex_shrink_0()
        .child(
            div()
                .h_full()
                .w(gpui::relative(f32::from(remaining) / 100.0))
                .rounded_full()
                .bg(rgb(fill_color)),
        )
}

pub(crate) fn render_shell_quota_window(
    period: String,
    remaining: Option<u8>,
    status: Option<&str>,
    reset: Option<&str>,
    (bar_width, color): (f32, u32),
    palette: &ThemePalette,
    lang: NaraDisplayLang,
) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::legacy::PX5))
        .flex_shrink_0()
        .whitespace_nowrap()
        .child(
            div()
                .flex_shrink_0()
                .text_color(rgb(palette.text_tertiary))
                .child(period),
        )
        .when_some(remaining, |row, pct| {
            row.child(
                div()
                    .flex_shrink_0()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(color))
                    .child(lang_format!(lang, "{pct}% 남음", "{pct}% left")),
            )
        })
        .when_some(status, |row, text| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(color))
                    .child(text.to_owned()),
            )
        })
        .when_some(remaining, |row, pct| {
            row.child(
                render_quota_meter(pct, color, palette)
                    .w(px(bar_width))
                    .h(px(4.0)),
            )
        })
        .when_some(reset, |row, text| {
            row.child(
                div()
                    .flex_shrink_0()
                    .text_color(rgb(palette.text_tertiary))
                    .child(format!("↻ {text}")),
            )
        })
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum BotExecutionMode {
    #[default]
    SinglePass,
    RewriteAndExecute,
}

impl BotExecutionMode {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::SinglePass => "single_pass",
            Self::RewriteAndExecute => "rewrite_and_execute",
        }
    }

    pub fn from_wire(value: Option<&str>) -> Self {
        if value == Some(Self::RewriteAndExecute.as_str()) {
            Self::RewriteAndExecute
        } else {
            Self::SinglePass
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BotMentionCandidate {
    pub bot_id: String,
    pub display_name: String,
    pub slug: String,
    pub role: String,
    pub avatar_key: Option<String>,
}

impl BotMentionCandidate {
    pub fn mention_name(&self) -> &str {
        if self.slug == DEEP_DRILL_SLUG
            || self
                .slug
                .strip_prefix(DEEP_DRILL_SLUG)
                .is_some_and(|suffix| suffix.starts_with('-'))
        {
            &self.slug
        } else {
            &self.display_name
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotChatToolEventPayload {
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub action_class: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub approval_id: Option<String>,
    #[serde(default, alias = "type")]
    pub kind: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BotCallDisplayKind {
    Outgoing {
        mode_label: String,
        target_name: String,
        preview: String,
        pending: bool,
    },
    Incoming {
        sender_name: String,
        mode_label: String,
        preview: String,
    },
    Reply {
        responder_name: String,
        preview: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MentionSegment {
    Text(String),
    Mention(String),
}

pub fn extract_at_mention_query(text: &str, cursor_byte: usize) -> Option<(Range<usize>, String)> {
    let end = text.floor_char_boundary(cursor_byte);
    let before = &text[..end];
    for (idx, ch) in before.char_indices().rev() {
        if ch.is_whitespace() {
            return None;
        }
        if ch == '@' {
            if idx > 0 {
                let prev = before[..idx].chars().next_back()?;
                if !prev.is_whitespace() {
                    return None;
                }
            }
            let query = &before[idx + 1..end];
            return Some((idx..end, query.to_string()));
        }
    }
    None
}

fn compact_mention_key(raw: &str) -> String {
    raw.to_lowercase()
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != '-' && *ch != '_')
        .collect()
}

pub fn filter_mention_candidates<'a>(
    candidates: &'a [BotMentionCandidate],
    query: &str,
) -> Vec<&'a BotMentionCandidate> {
    let q = query.trim().to_lowercase();
    if q.is_empty() {
        return candidates.iter().collect();
    }
    let q_compact = compact_mention_key(query);
    let mut prefix = Vec::new();
    let mut substring = Vec::new();
    for candidate in candidates {
        let name_lower = candidate.display_name.to_lowercase();
        let slug_lower = candidate.slug.to_lowercase();
        let role_lower = candidate.role.to_lowercase();
        let name_compact = compact_mention_key(&candidate.display_name);
        let slug_compact = compact_mention_key(&candidate.slug);
        let role_compact = compact_mention_key(&candidate.role);
        let is_prefix = name_lower.starts_with(&q)
            || slug_lower.starts_with(&q)
            || (!q_compact.is_empty()
                && (name_compact.starts_with(&q_compact) || slug_compact.starts_with(&q_compact)));
        let is_sub = name_lower.contains(&q)
            || slug_lower.contains(&q)
            || role_lower.contains(&q)
            || (!q_compact.is_empty()
                && (name_compact.contains(&q_compact)
                    || slug_compact.contains(&q_compact)
                    || role_compact.contains(&q_compact)));
        if is_prefix {
            prefix.push(candidate);
        } else if is_sub {
            substring.push(candidate);
        }
    }
    prefix.extend(substring);
    prefix
}

pub fn apply_at_mention(
    text: &str,
    replace_range: Range<usize>,
    display_name: &str,
) -> (String, usize) {
    let start = text.floor_char_boundary(replace_range.start);
    let end = text.floor_char_boundary(replace_range.end).max(start);
    let replacement = format!("@{display_name} ");
    let mut out = String::with_capacity(text.len().saturating_sub(end - start) + replacement.len());
    out.push_str(&text[..start]);
    out.push_str(&replacement);
    out.push_str(&text[end..]);
    let next_cursor = start + replacement.len();
    (out, next_cursor)
}

pub type MentionHoverHandler = Arc<dyn Fn(usize, &mut App) + Send + Sync>;
pub type MentionPickHandler = Arc<dyn Fn(BotMentionCandidate, &mut Window, &mut App) + Send + Sync>;

pub fn render_bot_mention_popup(
    id_prefix: &'static str,
    candidates: &[&BotMentionCandidate],
    active_index: usize,
    composer_bounds: Option<Bounds<Pixels>>,
    palette: &'static ThemePalette,
    on_hover: MentionHoverHandler,
    on_pick: MentionPickHandler,
) -> AnyElement {
    let mut rows = div().w_full().flex().flex_col().gap(px(space::S0_5U));
    let visible_count = candidates.len().min(8);
    let clamped_active = active_index.min(visible_count.saturating_sub(1));

    for (ix, candidate) in candidates.iter().take(visible_count).enumerate() {
        let is_active = ix == clamped_active;
        let row_ground = if is_active {
            palette.s2
        } else {
            palette.surface_popover
        };
        let avatar = resolve_bot_avatar(
            candidate.avatar_key.as_deref(),
            &format!("{}{}", candidate.bot_id, candidate.role),
            palette.agents.len(),
        );
        let on_hover_cb = Arc::clone(&on_hover);
        let on_pick_cb = Arc::clone(&on_pick);
        let picked = (*candidate).clone();

        rows = rows.child(
            div()
                .id((id_prefix, ix))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(if is_active {
                    rgb(palette.s2)
                } else {
                    rgb(palette.surface_popover)
                })
                .hover(|s| s.bg(rgb(palette.s2)))
                .cursor_pointer()
                .on_hover(move |&hovered, _, app| {
                    if hovered {
                        on_hover_cb(ix, app);
                    }
                })
                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                    cx.stop_propagation();
                })
                .on_click(move |_, win, app| {
                    on_pick_cb(picked.clone(), win, app);
                })
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(render_resolved_bot_avatar(
                            &avatar, palette, None, 22.0, row_ground,
                        ))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .text_size(px(type_scale::UI))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(palette.fg))
                                .child(candidate.display_name.clone()),
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.text_tertiary))
                        .whitespace_nowrap()
                        .child("채팅 >"),
                ),
        );
    }

    let popup = render_popover_panel(
        (id_prefix, 999usize),
        crate::theme::target_switcher::MENU_WIDTH_PX,
        "봇",
        rows,
        palette,
    );

    if let Some(bounds) = composer_bounds {
        deferred(
            anchored()
                .anchor(Corner::BottomLeft)
                .position(gpui::point(bounds.left(), bounds.top() - px(space::S2U)))
                .snap_to_window_with_margin(px(space::S2U))
                .child(popup),
        )
        .with_priority(3)
        .into_any_element()
    } else {
        deferred(
            div()
                .absolute()
                .bottom(px(space::legacy::PX64))
                .left(px(space::S4U))
                .child(popup),
        )
        .with_priority(3)
        .into_any_element()
    }
}

fn map_bot_call_mode_label(raw_mode: Option<&str>) -> String {
    let mode = raw_mode.unwrap_or("ask").trim().to_ascii_lowercase();
    match mode.as_str() {
        "ask" | "question" | "질문" => "질문 대상".to_string(),
        "delegate" | "handoff" | "일 넘기기" => "일 넘기기 대상".to_string(),
        "notify" | "inform" | "소식" | "소식 전달" => "소식 전달".to_string(),
        "" => "질문 대상".to_string(),
        _ => raw_mode.unwrap_or("질문 대상").trim().to_string(),
    }
}

fn json_str_field(obj: &serde_json::Map<String, Value>, keys: &[&str]) -> Option<String> {
    for key in keys {
        if let Some(val) = obj.get(*key).and_then(Value::as_str) {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

pub fn parse_bot_call_event(ev: &BotChatToolEventPayload) -> Option<BotCallDisplayKind> {
    let raw_summary = ev.summary.as_deref()?.trim();
    if !raw_summary.starts_with('{') {
        return None;
    }
    let parsed: Value = serde_json::from_str(raw_summary).ok()?;
    let obj = parsed.as_object()?;
    let kind = obj.get("kind").and_then(Value::as_str)?.trim();
    let mode_label = map_bot_call_mode_label(obj.get("mode").and_then(Value::as_str));
    let peer = json_str_field(
        obj,
        &["peerBotName", "peer_bot_name", "targetName", "senderName"],
    )
    .unwrap_or_else(|| "다른 봇".to_string());
    let prompt_preview =
        json_str_field(obj, &["promptPreview", "prompt_preview", "preview"]).unwrap_or_default();
    let reply_preview = json_str_field(obj, &["replyPreview", "reply_preview"]).unwrap_or_default();

    match kind {
        "outgoing" => {
            let pending = obj
                .get("pending")
                .and_then(Value::as_bool)
                .unwrap_or(matches!(
                    ev.status.as_str(),
                    "awaiting_approval" | "pending"
                ));
            let preview = if prompt_preview.is_empty() {
                reply_preview
            } else {
                prompt_preview
            };
            Some(BotCallDisplayKind::Outgoing {
                mode_label,
                target_name: peer,
                preview,
                pending,
            })
        }
        "incoming" => Some(BotCallDisplayKind::Incoming {
            sender_name: peer,
            mode_label,
            preview: prompt_preview,
        }),
        "reply" => {
            let preview = if reply_preview.is_empty() {
                prompt_preview
            } else {
                reply_preview
            };
            Some(BotCallDisplayKind::Reply {
                responder_name: peer,
                preview,
            })
        }
        _ => None,
    }
}

pub fn parse_bot_call_events(tool_events: &[BotChatToolEventPayload]) -> Vec<BotCallDisplayKind> {
    tool_events
        .iter()
        .filter_map(parse_bot_call_event)
        .collect()
}

pub type BotCallToggleHandler = Arc<dyn Fn(&mut Window, &mut App) + Send + Sync>;

pub fn render_bot_call_row(
    id: (&'static str, usize),
    item: &BotCallDisplayKind,
    expanded: bool,
    palette: &'static ThemePalette,
    on_toggle: Option<BotCallToggleHandler>,
) -> AnyElement {
    match item {
        BotCallDisplayKind::Outgoing {
            mode_label,
            target_name,
            preview,
            pending,
        } => {
            let mut label = format!("➤ {mode_label} {target_name}");
            if !preview.is_empty() {
                label.push_str(" · ");
                label.push_str(preview);
            }
            let mut row = div()
                .id(id)
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg2))
                        .child(label),
                );
            if *pending {
                row = row.child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .px(px(space::S1_5U))
                        .py(px(space::legacy::PX1_5))
                        .rounded(px(radius::PILL))
                        .bg(palette.tint_bg(palette.needs))
                        .border_1()
                        .border_color(palette.tint_border(palette.needs))
                        .text_size(px(type_scale::XS3))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.needs))
                        .child("대기"),
                );
            }
            row.into_any_element()
        }
        BotCallDisplayKind::Incoming {
            sender_name,
            mode_label,
            preview,
        } => {
            let avatar = resolve_bot_avatar(None, sender_name, palette.agents.len());
            let header = div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2U))
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(render_resolved_bot_avatar(
                            &avatar, palette, None, 18.0, palette.s2,
                        ))
                        .child(
                            div()
                                .min_w(px(48.0))
                                .max_w(px(160.0))
                                .truncate()
                                .text_size(px(type_scale::XS2))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(palette.fg))
                                .child(sender_name.clone()),
                        )
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .truncate()
                                .text_size(px(type_scale::XS2))
                                .text_color(rgb(palette.fg3))
                                .child(if preview.is_empty() {
                                    mode_label.clone()
                                } else {
                                    preview.clone()
                                }),
                        ),
                )
                .child(div().flex_shrink_0().child(icon_svg(
                    if expanded {
                        IconName::ChevronDown
                    } else {
                        IconName::ChevronRight
                    },
                    12.0,
                    Hsla::from(rgb(palette.fg3)),
                )));

            let mut card = div()
                .id(id)
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U));
            if let Some(toggle) = on_toggle {
                card = card
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .on_click(move |_, win, app| toggle(win, app));
            }
            card = card.child(header);
            if expanded && !preview.is_empty() {
                card = card.child(
                    div()
                        .w_full()
                        .pt(px(space::S1U))
                        .border_t_1()
                        .border_color(rgba(palette.border_subtle))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(format!("{mode_label} · {preview}")),
                );
            }
            card.into_any_element()
        }
        BotCallDisplayKind::Reply {
            responder_name,
            preview,
        } => {
            let avatar = resolve_bot_avatar(None, responder_name, palette.agents.len());
            let summary_line = if preview.is_empty() {
                "Re: 응답".to_string()
            } else {
                format!("Re: {preview}")
            };
            let mut card = div()
                .id(id)
                .w_full()
                .px(px(space::S2_5U))
                .py(px(space::legacy::PX7))
                .rounded(px(radius::MD))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.border_subtle))
                .flex()
                .flex_col()
                .gap(px(space::S1_5U));
            if let Some(toggle) = on_toggle {
                card = card
                    .cursor_pointer()
                    .hover(|s| s.bg(rgb(palette.s3)))
                    .on_click(move |_, win, app| toggle(win, app));
            }
            card = card.child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .min_w_0()
                            .flex_1()
                            .flex()
                            .items_center()
                            .gap(px(space::S2U))
                            .child(render_resolved_bot_avatar(
                                &avatar, palette, None, 18.0, palette.s2,
                            ))
                            .child(
                                div()
                                    .min_w(px(48.0))
                                    .max_w(px(160.0))
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(rgb(palette.fg))
                                    .child(responder_name.clone()),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .flex_1()
                                    .truncate()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg3))
                                    .child(summary_line),
                            ),
                    )
                    .child(div().flex_shrink_0().child(icon_svg(
                        if expanded {
                            IconName::ChevronDown
                        } else {
                            IconName::ChevronRight
                        },
                        12.0,
                        Hsla::from(rgb(palette.fg3)),
                    ))),
            );
            if expanded && !preview.is_empty() {
                card = card.child(
                    div()
                        .w_full()
                        .pt(px(space::S1U))
                        .border_t_1()
                        .border_color(rgba(palette.border_subtle))
                        .text_size(px(type_scale::XS2))
                        .line_height(px(type_scale::LH_XS2))
                        .text_color(rgb(palette.fg2))
                        .child(preview.clone()),
                );
            }
            card.into_any_element()
        }
    }
}

fn is_mention_boundary(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, ',' | '.' | '!' | '?' | ':' | ';' | ')' | ']' | '}')
}

pub fn parse_mention_segments(text: &str, bot_names: &[&str]) -> Vec<MentionSegment> {
    let mut sorted_names: Vec<&str> = bot_names
        .iter()
        .copied()
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .collect();
    sorted_names.sort_by_key(|n| std::cmp::Reverse(n.len()));

    let mut segments = Vec::new();
    let mut plain_start = 0usize;
    let mut ix = 0usize;

    while ix < text.len() {
        let rest = &text[ix..];
        let at_boundary = ix == 0
            || text[..ix]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);

        if at_boundary && rest.starts_with('@') {
            let after_at = &rest[1..];
            let matched = sorted_names.iter().find_map(|name| {
                let candidate = after_at.get(..name.len())?;
                if !candidate.eq_ignore_ascii_case(name) {
                    return None;
                }
                let next_ch = after_at[name.len()..].chars().next();
                if next_ch.is_none_or(is_mention_boundary) {
                    Some(1 + name.len())
                } else {
                    None
                }
            });
            let fallback_len = if matched.is_none() && sorted_names.is_empty() {
                let tok_len = after_at
                    .char_indices()
                    .find(|(_, c)| is_mention_boundary(*c))
                    .map(|(i, _)| i)
                    .unwrap_or(after_at.len());
                (tok_len > 0).then_some(1 + tok_len)
            } else {
                None
            };
            if let Some(token_len) = matched.or(fallback_len) {
                if ix > plain_start {
                    segments.push(MentionSegment::Text(text[plain_start..ix].to_string()));
                }
                segments.push(MentionSegment::Mention(
                    text[ix..ix + token_len].to_string(),
                ));
                ix += token_len;
                plain_start = ix;
                continue;
            }
        }

        let step = rest.chars().next().map(char::len_utf8).unwrap_or(1);
        ix += step;
    }

    if plain_start < text.len() {
        segments.push(MentionSegment::Text(text[plain_start..].to_string()));
    }
    if segments.is_empty() && !text.is_empty() {
        segments.push(MentionSegment::Text(text.to_string()));
    }
    segments
}

pub type MentionLineBoundsObserver = Rc<dyn Fn(Vec<Bounds<Pixels>>)>;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct UserMessageBubbleStyle {
    pub max_width_px: f32,
    pub pad_x_px: f32,
    pub pad_y_px: f32,
    pub corner_radius_px: f32,
    pub text_size_px: f32,
    pub line_height_px: f32,
}

impl UserMessageBubbleStyle {
    pub const THREAD: Self = Self {
        max_width_px: 528.0,
        pad_x_px: 16.0,
        pad_y_px: 10.0,
        corner_radius_px: radius::LG,
        text_size_px: type_scale::MESSAGE,
        line_height_px: type_scale::LH_MESSAGE,
    };

    pub const BOTS: Self = Self {
        max_width_px: 528.0,
        pad_x_px: 16.0,
        pad_y_px: 10.0,
        corner_radius_px: radius::LG,
        text_size_px: type_scale::MESSAGE,
        line_height_px: type_scale::LH_MESSAGE,
    };
}

pub fn render_user_message_bubble(
    style: UserMessageBubbleStyle,
    palette: &'static ThemePalette,
    body: impl IntoElement,
) -> Div {
    div()
        .relative()
        .block()
        .min_w_0()
        .max_w(px(style.max_width_px))
        .overflow_hidden()
        .px(px(style.pad_x_px))
        .py(px(style.pad_y_px))
        .rounded(px(style.corner_radius_px))
        .bg(rgb(palette.s2))
        .text_size(px(style.text_size_px))
        .line_height(px(style.line_height_px))
        .text_color(rgb(palette.fg))
        .child(body)
}

pub fn render_user_message_with_mentions(
    text: &str,
    candidates: &[BotMentionCandidate],
    palette: &'static ThemePalette,
) -> AnyElement {
    render_user_message_with_mentions_observed(text, candidates, palette, None)
}

pub fn render_user_message_with_mentions_observed(
    text: &str,
    candidates: &[BotMentionCandidate],
    palette: &'static ThemePalette,
    on_line_children: Option<MentionLineBoundsObserver>,
) -> AnyElement {
    let names: Vec<&str> = candidates
        .iter()
        .flat_map(|c| {
            [c.display_name.as_str(), c.slug.as_str()]
                .into_iter()
                .filter(|s| !s.trim().is_empty())
        })
        .collect();

    let mut container = div().block();
    for (line_ix, line) in text.split('\n').enumerate() {
        let segments = parse_mention_segments(line, &names);
        let has_mention_in_line = segments
            .iter()
            .any(|seg| matches!(seg, MentionSegment::Mention(_)));
        if !has_mention_in_line {
            let mut plain_row = div().block().when(line_ix > 0, |el| el.mt(px(space::S1U)));
            if let Some(observer) = on_line_children.clone() {
                plain_row = plain_row.on_children_prepainted(move |children, _, _| {
                    observer(children);
                });
            }
            let trimmed = line.trim();
            if !trimmed.is_empty() {
                plain_row = plain_row.child(
                    div()
                        .max_w_full()
                        .text_color(rgb(palette.fg))
                        .child(trimmed.to_string()),
                );
            } else {
                plain_row = plain_row.child(div().h(px(10.0)));
            }
            container = container.child(plain_row);
            continue;
        }
        let mut line_row = div()
            .flex()
            .flex_wrap()
            .items_center()
            .gap_x(px(space::S1U))
            .gap_y(px(space::S0_5U))
            .when(line_ix > 0, |el| el.mt(px(space::S1U)));
        if let Some(observer) = on_line_children.clone() {
            line_row = line_row.on_children_prepainted(move |children, _, _| {
                observer(children);
            });
        }
        for segment in segments {
            match segment {
                MentionSegment::Mention(token) => {
                    line_row = line_row.child(
                        div()
                            .flex_shrink_0()
                            .whitespace_nowrap()
                            .px(px(space::legacy::PX7))
                            .py(px(space::legacy::PX1))
                            .rounded(px(radius::PILL))
                            .bg(palette.tint_bg(palette.ember))
                            .border_1()
                            .border_color(palette.tint_border(palette.ember))
                            .text_size(px(12.5))
                            .line_height(px(18.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(palette.ember))
                            .child(token),
                    );
                }
                MentionSegment::Text(chunk) => {
                    let trimmed = chunk.trim();
                    if !trimmed.is_empty() {
                        line_row = line_row.child(
                            div()
                                .max_w_full()
                                .text_color(rgb(palette.fg))
                                .child(trimmed.to_string()),
                        );
                    }
                }
            }
        }
        container = container.child(line_row);
    }
    container.into_any_element()
}

pub fn render_modal_scrim(palette: &'static ThemePalette, child: impl IntoElement) -> Div {
    div()
        .absolute()
        .inset_0()
        .w_full()
        .h_full()
        .min_w_0()
        .min_h_0()
        .overflow_hidden()
        .occlude()
        .p(px(space::S6U))
        .bg(rgba(palette.scrim))
        .flex()
        .items_center()
        .justify_center()
        .child(child)
}

pub fn render_composer_hint_chip(palette: &'static ThemePalette, label: &'static str) -> Div {
    div()
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border(px(border::HAIRLINE))
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg3))
        .whitespace_nowrap()
        .child(label)
}

fn button_frame(id: impl Into<gpui::ElementId>) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .min_h(px(component_size::CONTROL_SM))
        .px(px(space::S2_5U))
        .py(px(space::S1_5U))
        .rounded(px(radius::MD))
        .border(px(border::HAIRLINE))
        .flex()
        .items_center()
        .justify_center()
        .gap(px(space::S1U))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::MEDIUM)
}

pub fn render_secondary_button_frame(
    id: impl Into<gpui::ElementId>,
    palette: &ThemePalette,
) -> Stateful<Div> {
    button_frame(id)
        .cursor_pointer()
        .bg(rgb(palette.s2))
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_color(rgba(palette.line2))
        .text_color(rgb(palette.fg2))
}

pub(crate) fn render_primary_button(
    id: impl Into<gpui::ElementId>,
    label: &'static str,
    palette: &ThemePalette,
    enabled: bool,
) -> Stateful<Div> {
    let (bg, fg) = crate::theme::primary_action_style(palette, enabled);
    button_frame(id)
        .when(enabled, |d| d.cursor_pointer())
        .bg(bg)
        .border_color(bg)
        .text_color(fg)
        .child(label)
}

pub fn render_secondary_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    palette: &ThemePalette,
) -> Stateful<Div> {
    render_secondary_button_frame(id, palette).child(label.into())
}

pub(crate) fn render_settings_section(title: &'static str, palette: &ThemePalette) -> Div {
    let metrics = &crate::theme::SHELL_METRICS.settings;
    div()
        .text_size(px(type_scale::BODY))
        .line_height(px(metrics.section_height()))
        .font_weight(FontWeight(metrics.section_weight))
        .text_color(palette.selected_ink())
        .child(title)
}

pub(crate) fn render_icon_button_sm(
    id: impl Into<gpui::ElementId>,
    icon: IconName,
    label: &'static str,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .tab_index(0)
        .tab_stop(true)
        .size(px(component_size::CONTROL_SM))
        .rounded(px(radius::SM))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .focus(|s| s.border(px(border::FOCUS)).border_color(rgb(palette.ring)))
        .tooltip(crate::ui_components::build_room_hint_tooltip(
            label, palette,
        ))
        .child(icon_svg(
            icon,
            component_size::ICON_MD,
            Hsla::from(rgb(palette.text_primary)),
        ))
}

pub(crate) fn render_toolbar_icon_button(
    id: &'static str,
    icon: IconName,
    label: &'static str,
    palette: &'static ThemePalette,
) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .tab_index(0)
        .size(px(component_size::CONTROL_MD))
        .rounded(px(radius::MD))
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .hover(|s| s.bg(palette.sidebar_hover_bg()))
        .focus(|s| s.bg(palette.sidebar_active_bg()))
        .tooltip(crate::ui_components::build_room_hint_tooltip(
            label, palette,
        ))
        .child(icon_svg(
            icon,
            component_size::ICON_MD,
            Hsla::from(rgb(palette.text_secondary)),
        ))
}

pub(crate) fn render_limit_switch(
    id: &'static str,
    label: &'static str,
    palette: &ThemePalette,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .border_1()
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::XS2))
        .text_color(rgb(palette.fg4))
        .whitespace_nowrap()
        .child(label)
}

pub(crate) fn render_settings_detail_row(
    title: impl Into<SharedString>,
    hint: impl Into<SharedString>,
    palette: &ThemePalette,
) -> Div {
    render_settings_detail_with_title(div().truncate().child(title.into()), hint, palette)
}

pub(crate) fn render_settings_detail_with_title(
    title: impl IntoElement,
    hint: impl Into<SharedString>,
    palette: &ThemePalette,
) -> Div {
    let metrics = &crate::theme::SHELL_METRICS.settings;
    render_wrap_row_between()
        .items_center()
        .gap(px(space::S3U))
        .py(px(metrics.row_inset))
        .border_b_1()
        .border_color(rgba(palette.line))
        .child(
            render_fill_column_wide()
                .max_w_full()
                .gap(px(metrics.hint_gap))
                .child(
                    div()
                        .text_size(px(metrics.label_size))
                        .line_height(px(metrics.label_height()))
                        .font_weight(FontWeight(metrics.label_weight))
                        .text_color(rgb(palette.text_primary))
                        .child(title),
                )
                .child(
                    div()
                        .text_size(px(metrics.hint_size))
                        .line_height(px(metrics.hint_height()))
                        .text_color(rgb(palette.text_secondary))
                        .child(hint.into()),
                ),
        )
}

pub(crate) fn render_navigation_item(
    id: &'static str,
    label: &'static str,
    icon: IconName,
    selected: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let metrics = &crate::theme::SHELL_METRICS.settings;
    let ink = if selected {
        palette.selected_ink()
    } else {
        rgb(palette.text_primary)
    };
    let weight = if selected {
        metrics.selected_weight
    } else {
        metrics.navigation_weight
    };
    div()
        .id(id)
        .tab_index(0)
        .w_full()
        .min_h(px(metrics.navigation_hit()))
        .bg(palette.sidebar_bg())
        .flex()
        .items_center()
        .rounded(px(radius::MD))
        .when(!selected, |d| d.hover(|s| s.bg(palette.sidebar_hover_bg())))
        .focus(|s| s.bg(palette.sidebar_active_bg()))
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .mx(px(metrics.navigation_edge()))
                .min_h(px(metrics.navigation_fill()))
                .mb(px(border::HAIRLINE))
                .flex()
                .items_center()
                .gap(px(space::S5U))
                .px(px(space::S3U - metrics.navigation_edge()))
                .py(px(space::S1U))
                .rounded(px(radius::MD))
                .text_size(px(type_scale::BODY))
                .font_weight(FontWeight(weight))
                .text_color(ink)
                .when(selected, |d| d.bg(palette.selected_surface()))
                .child(icon_svg(icon, component_size::ICON_LG, Hsla::from(ink)))
                .child(div().flex_1().min_w_0().child(label)),
        )
}

pub(crate) fn render_settings_button(
    id: &'static str,
    title: &'static str,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    render_secondary_button(id, title, palette)
        .tab_index(0)
        .focus(|style| style.bg(rgb(palette.s3)))
}

pub(crate) fn render_settings_switch(
    id: impl Into<gpui::ElementId>,
    title: &str,
    enabled: bool,
    palette: &'static ThemePalette,
    lang: NaraDisplayLang,
) -> Stateful<Div> {
    use crate::theme::settings_layout::{SWITCH_HEIGHT, SWITCH_INSET, SWITCH_KNOB, SWITCH_WIDTH};
    let action = if enabled {
        lang.text("끄기", "off")
    } else {
        lang.text("켜기", "on")
    };
    div()
        .id(id)
        .focusable()
        .tab_index(0)
        .flex()
        .flex_shrink_0()
        .items_center()
        .justify_center()
        .w(px(SWITCH_WIDTH))
        .h(px(component_size::CONTROL_MD))
        .cursor_pointer()
        .rounded(px(radius::MD))
        .focus(|s| {
            s.bg(rgb(palette.surface_card))
                .shadow(palette.settings_outline(rgb(palette.ring).into()))
        })
        .tooltip(build_room_hint_tooltip(
            format!("{title} {action}"),
            palette,
        ))
        .child(
            div()
                .flex()
                .items_center()
                .when(enabled, |d| d.justify_end())
                .w(px(SWITCH_WIDTH))
                .h(px(SWITCH_HEIGHT))
                .px(px(SWITCH_INSET))
                .rounded_full()
                .bg(palette.nara_switch_track(enabled))
                .child(
                    div()
                        .rounded_full()
                        .size(px(SWITCH_KNOB))
                        .bg(rgb(palette.on_accent()))
                        .shadow(palette.lift_1()),
                ),
        )
}

pub fn render_segmented_toggle_group(palette: &ThemePalette) -> Div {
    div()
        .flex()
        .flex_wrap()
        .items_center()
        .max_w_full()
        .min_h(px(component_size::CONTROL_MD))
        .gap(px(space::S1U))
        .p(px(space::S1U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
}

pub fn render_segmented_toggle_item(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let light_active = active && palette.mode == crate::theme::ThemeMode::Light;
    let active_bg = if light_active {
        rgb(palette.bg)
    } else {
        rgb(palette.s3)
    };
    div()
        .id(id)
        .flex_shrink_0()
        .h(px(component_size::CONTROL_SM))
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .rounded(px(radius::SM))
        .flex()
        .items_center()
        .justify_center()
        .bg(if active {
            active_bg
        } else {
            crate::theme::transparent()
        })
        .when(light_active, |d| {
            d.border_1()
                .border_color(rgba(palette.line))
                .shadow(palette.lift_1())
        })
        .hover(|s| s.bg(if active { active_bg } else { rgba(palette.hov) }))
        .text_size(px(type_scale::UI))
        .line_height(px(type_scale::LH_UI))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(if active { palette.fg } else { palette.fg3 }))
        .cursor_pointer()
        .child(label.into())
}

pub fn render_pill_toggle_button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<SharedString>,
    active: bool,
    palette: &ThemePalette,
) -> Stateful<Div> {
    div()
        .id(id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::legacy::PX11))
        .py(px(space::legacy::PX5_5))
        .rounded(px(radius::PILL))
        .bg(if active {
            rgb(palette.action_bg)
        } else {
            rgb(palette.s2)
        })
        .hover(|s| {
            s.bg(if active {
                rgb(palette.action_bg)
            } else {
                rgb(palette.s3)
            })
        })
        .border_1()
        .border_color(crate::theme::transparent())
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(rgb(if active {
            palette.action_fg
        } else {
            palette.fg2
        }))
        .cursor_pointer()
        .child(label.into())
}

pub fn render_block_scroll_viewport(
    id: impl Into<gpui::ElementId>,
    scroll_handle: &ScrollHandle,
    body: impl IntoElement,
) -> gpui::Stateful<Div> {
    div()
        .id(id)
        .block()
        .flex_1()
        .min_h_0()
        .min_w_0()
        .w_full()
        .overflow_y_scroll()
        .track_scroll(scroll_handle)
        .child(body)
}

/// Renders a vertical scroll viewport that horizontally centers a `max_w`-clamped
/// column without triggering Taffy's flex-column cross-axis height under-measurement.
pub fn render_centered_block_scroll_viewport(
    id: impl Into<gpui::ElementId>,
    scroll_handle: &ScrollHandle,
    pad_x: f32,
    pad_top: f32,
    pad_bottom: f32,
    inner: impl IntoElement,
) -> gpui::Stateful<Div> {
    let centered_row = div()
        .w_full()
        .min_w_0()
        .px(px(pad_x))
        .pt(px(pad_top))
        .pb(px(pad_bottom))
        .flex()
        .justify_center()
        .child(inner);
    render_block_scroll_viewport(id, scroll_handle, centered_row)
}

/// Returns a UTF-8 safe prefix slice containing at most `max_chars` scalar values.
pub fn truncate_utf8_chars(input: &str, max_chars: usize) -> &str {
    desk_ui_kit::truncate_utf8_chars(input, max_chars)
}

/// Truncates `input` at a UTF-8 character boundary and appends `ellipsis` when shortened.
pub fn truncate_utf8_preview(input: &str, max_chars: usize, ellipsis: &str) -> String {
    let prefix = truncate_utf8_chars(input, max_chars);
    if prefix.len() < input.len() {
        format!("{prefix}{ellipsis}")
    } else {
        prefix.to_string()
    }
}

/// Auto-dismiss timer that pauses elapsed accumulation while hovered.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoverPausableTimer {
    pub duration_ms: u64,
    pub last_observed_ms: u64,
    pub elapsed_unhovered_ms: u64,
    pub hovered: bool,
}

impl HoverPausableTimer {
    pub fn new(now_ms: u64, duration_ms: u64) -> Self {
        Self {
            duration_ms,
            last_observed_ms: now_ms,
            elapsed_unhovered_ms: 0,
            hovered: false,
        }
    }

    pub fn advance(&mut self, now_ms: u64) {
        if !self.hovered {
            self.elapsed_unhovered_ms = self
                .elapsed_unhovered_ms
                .saturating_add(now_ms.saturating_sub(self.last_observed_ms));
        }
        self.last_observed_ms = now_ms;
    }

    pub fn set_hovered(&mut self, hovered: bool, now_ms: u64) {
        self.advance(now_ms);
        self.hovered = hovered;
    }

    pub fn is_expired(&self, now_ms: u64) -> bool {
        if self.hovered {
            return false;
        }
        let total = self
            .elapsed_unhovered_ms
            .saturating_add(now_ms.saturating_sub(self.last_observed_ms));
        total >= self.duration_ms
    }
}

/// Renders the pre-send `/mcp` status preview tray shown before the first message.
pub fn render_mcp_preview_tray(
    id_prefix: &'static str,
    servers: &[McpPreviewServer],
    palette: &'static ThemePalette,
) -> Option<Div> {
    if servers.is_empty() {
        return None;
    }
    let mut row = div()
        .w_full()
        .flex()
        .items_center()
        .flex_wrap()
        .gap(px(space::S1_5U))
        .child(
            div()
                .text_size(px(10.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg3))
                .child("MCP 도구"),
        );

    for (ix, srv) in servers.iter().take(6).enumerate() {
        let name = if srv.name.trim().is_empty() {
            srv.id.trim()
        } else {
            srv.name.trim()
        };
        let (glyph, tone) = match srv.status {
            McpPreviewStatus::ConnectOnSend => ("◐", StatusTone::Needs),
            McpPreviewStatus::Ready => ("●", StatusTone::Done),
            McpPreviewStatus::Error => ("✕", StatusTone::Failed),
            McpPreviewStatus::Unknown => ("○", StatusTone::Idle),
        };
        let label = format!("{name} · {}", srv.status.label_ko());
        row = row.child(
            div()
                .id((id_prefix, ix))
                .child(status_pill(palette, glyph, label, tone)),
        );
    }
    Some(row)
}

/// Renders a compact 1-line restart recovery card for interrupted turns.
#[allow(clippy::too_many_arguments)]
pub fn render_restart_recovery_card(
    id: &'static str,
    label: &str,
    submitting: bool,
    palette: &'static ThemePalette,
    on_resume: impl Fn(&mut App) + 'static,
    on_dismiss: impl Fn(&mut App) + 'static,
    on_hover: impl Fn(bool, &mut App) + 'static,
) -> Stateful<Div> {
    let (fg, bg, border) = palette.badge_colors(StatusTone::Needs);
    let preview = truncate_utf8_preview(label.trim(), 54, "…");
    let resume_label = if submitting {
        "재개 중…"
    } else {
        "이어서 진행"
    };
    div()
        .id(id)
        .w_full()
        .min_w_0()
        .px(px(space::S3U))
        .py(px(space::legacy::PX7))
        .rounded(px(radius::MD))
        .bg(bg)
        .border_1()
        .border_color(border)
        .on_hover(move |hovered, _, cx| on_hover(*hovered, cx))
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2_5U))
        .child(
            div()
                .min_w(px(140.0))
                .max_w_full()
                .flex_1()
                .flex()
                .items_center()
                .gap(px(space::S2U))
                .child(
                    div()
                        .flex_shrink_0()
                        .child(icon_svg(IconName::Refresh, 13.0, fg)),
                )
                .child(
                    div()
                        .min_w_0()
                        .flex_1()
                        .text_size(px(11.5))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .truncate()
                        .child(format!("중단된 대화 재개 가능 · {preview}")),
                ),
        )
        .child(
            div()
                .flex_shrink_0()
                .flex()
                .items_center()
                .gap(px(space::S1_5U))
                .child(
                    render_secondary_button((id, 1usize), resume_label, palette)
                        .px(px(space::legacy::PX9))
                        .py(px(space::legacy::PX3_5))
                        .rounded(px(radius::SM))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(palette.fg))
                        .when(!submitting, |d| d.on_click(move |_, _, cx| on_resume(cx))),
                )
                .child(
                    div()
                        .id((id, 2usize))
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::legacy::PX3))
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| on_dismiss(cx))
                        .child("닫기"),
                ),
        )
}

/// Renders the 2-row project delete blocker banner with `보기` and `정리 후 강제 삭제` actions.
#[allow(clippy::too_many_arguments)]
pub fn render_delete_blocker_banner(
    project_name: &str,
    blocker: &ProjectRemoveBlocker,
    retrying: bool,
    palette: &'static ThemePalette,
    on_view: impl Fn(&mut App) + 'static,
    on_force_cleanup: impl Fn(&mut App) + 'static,
    on_dismiss: impl Fn(&mut App) + 'static,
    on_hover: impl Fn(bool, &mut App) + 'static,
) -> Stateful<Div> {
    let (danger_fg, danger_bg, danger_border) = danger_pill_colors(palette);
    let detail_line = match blocker.path.as_deref() {
        Some(path) if !path.trim().is_empty() => {
            format!("대상 경로: {}", truncate_utf8_preview(path.trim(), 72, "…"))
        }
        _ => "상태를 확인하거나 정리 후 다시 삭제할 수 있습니다.".to_string(),
    };
    let force_label = if retrying {
        "정리 후 삭제 중…"
    } else {
        "정리 후 강제 삭제"
    };

    div()
        .id("project-delete-blocker-banner")
        .w_full()
        .flex_shrink_0()
        .px(px(space::S3_5U))
        .py(px(space::S2U))
        .bg(danger_bg)
        .border_b_1()
        .border_color(danger_border)
        .on_hover(move |hovered, _, cx| on_hover(*hovered, cx))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U))
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::legacy::PX7))
                        .min_w_0()
                        .flex_1()
                        .child(div().flex_shrink_0().child(icon_svg(
                            IconName::Alert,
                            13.5,
                            Hsla::from(danger_fg),
                        )))
                        .child(
                            div()
                                .min_w_0()
                                .flex_1()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(danger_fg)
                                .truncate()
                                .child(format!("{project_name} · {}", blocker.message)),
                        ),
                )
                .child(
                    div()
                        .id("delete-blocker-dismiss")
                        .flex_shrink_0()
                        .px(px(space::S1_5U))
                        .py(px(space::S0_5U))
                        .rounded(px(radius::SM))
                        .hover(|s| s.bg(rgb(palette.s2)))
                        .text_size(px(type_scale::XS2))
                        .text_color(danger_fg)
                        .whitespace_nowrap()
                        .cursor_pointer()
                        .on_click(move |_, _, cx| on_dismiss(cx))
                        .child("닫기"),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w_0()
                .flex()
                .flex_wrap()
                .items_center()
                .justify_between()
                .gap(px(space::S2_5U))
                .child(
                    div()
                        .min_w(px(140.0))
                        .max_w_full()
                        .flex_1()
                        .font_family(crate::theme::MONO_FONT_FAMILY)
                        .text_size(px(10.5))
                        .text_color(rgb(palette.fg2))
                        .truncate()
                        .child(detail_line),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap(px(space::S1_5U))
                        .child(
                            render_secondary_button("delete-blocker-view", "보기", palette)
                                .px(px(space::S2U))
                                .py(px(space::legacy::PX3))
                                .rounded(px(radius::SM))
                                .text_color(rgb(palette.fg))
                                .on_click(move |_, _, cx| on_view(cx)),
                        )
                        .child(
                            render_secondary_button(
                                "delete-blocker-force-cleanup",
                                force_label,
                                palette,
                            )
                            .px(px(space::legacy::PX9))
                            .py(px(space::legacy::PX3))
                            .rounded(px(radius::SM))
                            .border_color(danger_border)
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(danger_fg)
                            .when(!retrying, |d| {
                                d.on_click(move |_, _, cx| on_force_cleanup(cx))
                            }),
                        ),
                ),
        )
}

pub fn format_provider_display_name(registry: &ProviderRegistry, raw: &str) -> String {
    registry.display_name(raw)
}

pub fn format_bot_model_badge(
    registry: &ProviderRegistry,
    provider: Option<&str>,
    model: Option<&str>,
) -> Option<String> {
    let clean_provider = provider
        .map(|raw| format_provider_display_name(registry, raw))
        .filter(|s| !s.is_empty());
    let clean_model = model.map(str::trim).filter(|s| !s.is_empty());
    match (clean_provider, clean_model) {
        (Some(p), Some(m)) => Some(format!("{p} · {m}")),
        (Some(p), None) => Some(p),
        (None, Some(m)) => Some(m.to_string()),
        (None, None) => None,
    }
}

pub fn render_provider_label(
    registry: &ProviderRegistry,
    id: &str,
    palette: &'static ThemePalette,
) -> Div {
    let label = format_provider_display_name(registry, id);
    let (fg, bg, border) = palette.chip_colors();
    div()
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::legacy::PX7))
        .py(px(space::legacy::PX1_5))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(crate::theme::MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS3))
        .line_height(px(type_scale::LH_XS3))
        .text_color(fg)
        .child(label)
}

#[allow(dead_code)]
pub fn render_provider_chip(
    element_id: impl Into<gpui::ElementId>,
    registry: &ProviderRegistry,
    provider_id: &str,
    active: bool,
    palette: &'static ThemePalette,
) -> Stateful<Div> {
    let label = format_provider_display_name(registry, provider_id);
    div()
        .id(element_id)
        .flex_shrink_0()
        .whitespace_nowrap()
        .px(px(space::S2_5U))
        .py(px(space::S1U))
        .rounded(px(radius::PILL))
        .bg(if active {
            rgb(palette.s3)
        } else {
            rgb(palette.s2)
        })
        .hover(|s| s.bg(rgb(palette.s3)))
        .border_1()
        .border_color(if active {
            palette.active_border()
        } else {
            rgba(palette.line)
        })
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(if active {
            rgb(palette.fg)
        } else {
            rgb(palette.fg3)
        })
        .cursor_pointer()
        .child(label)
}

pub fn render_bot_model_badge(label: &str, palette: &'static ThemePalette) -> Div {
    let (fg, bg, border) = palette.chip_colors();
    div()
        .min_w(px(48.0))
        .max_w(px(180.0))
        .truncate()
        .px(px(space::S1_5U))
        .py(px(space::legacy::PX1_5))
        .rounded(px(radius::PILL))
        .bg(bg)
        .border_1()
        .border_color(border)
        .font_family(crate::theme::MONO_FONT_FAMILY)
        .text_size(px(type_scale::XS3))
        .line_height(px(type_scale::LH_XS3))
        .text_color(fg)
        .child(label.to_string())
}

pub fn format_remote_device_name(raw: &str, lang: NaraDisplayLang) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return lang.text("모바일 기기", "Mobile device").to_string();
    }
    let lower = trimmed.to_ascii_lowercase();
    if !lower.contains("mozilla/") && !lower.contains("applewebkit") && trimmed.len() <= 48 {
        return trimmed.to_string();
    }
    let device = if lower.contains("iphone") {
        "iPhone"
    } else if lower.contains("ipad") {
        "iPad"
    } else if lower.contains("android") {
        if lower.contains("mobile") {
            lang.text("Android 스마트폰", "Android phone")
        } else {
            lang.text("Android 태블릿", "Android tablet")
        }
    } else if lower.contains("mac os") {
        "Mac"
    } else if lower.contains("windows") {
        "Windows"
    } else if lower.contains("linux") {
        "Linux"
    } else {
        lang.text("기기", "Device")
    };
    let browser = if lower.contains("edg/") {
        Some("Edge")
    } else if lower.contains("firefox") || lower.contains("fxios") {
        Some("Firefox")
    } else if lower.contains("chrome") || lower.contains("crios") {
        Some("Chrome")
    } else if lower.contains("safari") {
        Some("Safari")
    } else {
        None
    };
    match browser {
        Some(b) => format!("{device} · {b}"),
        None => device.to_string(),
    }
}

pub fn device_scope_pill_spec(
    scope: Option<&str>,
    lang: NaraDisplayLang,
) -> (&'static str, &'static str, StatusTone) {
    match scope.map(str::trim).unwrap_or("") {
        "mobile:readonly" | "readonly" | "read_only" => {
            ("○", lang.text("읽기 전용", "Read only"), StatusTone::Idle)
        }
        "qa:node" => ("●", lang.text("QA 노드", "QA node"), StatusTone::Done),
        "desktop:attach" => (
            "●",
            lang.text("데스크톱 연결", "Desktop connection"),
            StatusTone::Running,
        ),
        _ => (
            "●",
            lang.text("표준 제어", "Standard control"),
            StatusTone::Running,
        ),
    }
}

pub fn device_scope_summary(scope: Option<&str>, lang: NaraDisplayLang) -> &'static str {
    match scope.map(str::trim).unwrap_or("") {
        "mobile:readonly" | "readonly" | "read_only" => lang.text(
            "화면 조회만 가능하고 승인이나 실행은 막혀 있습니다.",
            "Can view screens only. Approving and running are blocked.",
        ),
        "qa:node" => lang.text(
            "QA 검증 작업만 실행할 수 있습니다.",
            "Can run QA checks only.",
        ),
        "desktop:attach" => lang.text(
            "원격 데스크톱 연결 권한이 허용되어 있습니다.",
            "Allowed to connect to the remote desktop.",
        ),
        _ => lang.text(
            "화면 조회와 승인·원격 제어를 할 수 있습니다.",
            "Can view screens, approve, and control remotely.",
        ),
    }
}

pub fn render_device_scope_pill(
    palette: &'static ThemePalette,
    scope: Option<&str>,
    lang: NaraDisplayLang,
) -> Div {
    let (glyph, label, tone) = device_scope_pill_spec(scope, lang);
    status_pill(palette, glyph, label, tone)
}

pub fn explain_inbox_approval_reason_ko(kind: &str, title: &str, body: &str) -> String {
    let kind_norm = kind.trim().to_ascii_lowercase();
    if kind_norm == "spec_approval" {
        return "작업 계획과 변경 범위를 확정하기 전에 사람 확인이 필요합니다.".to_string();
    }
    if kind_norm == "question" {
        return "작업을 이어가기 전에 선택이나 답변이 필요합니다.".to_string();
    }
    let combined = format!("{title}\n{body}").to_ascii_lowercase();
    if combined.contains("outside the workspace") || combined.contains("작업 폴더 밖") {
        return "작업 폴더 밖 파일을 변경하는 작업이라 실행 전 확인이 필요합니다.".to_string();
    }
    if combined.contains("git push")
        || combined.contains("--force")
        || combined.contains("rm -rf")
        || combined.contains("영구 삭제")
        || combined.contains("delete")
        || combined.contains("drop table")
    {
        return "되돌리기 어려운 삭제나 외부 반영 작업이라 실행 전 확인이 필요합니다.".to_string();
    }
    if combined.contains("webhook")
        || combined.contains("email")
        || combined.contains("slack")
        || combined.contains("telegram")
        || combined.contains("discord")
        || combined.contains("외부 전송")
        || combined.contains("external send")
        || combined.contains("network access")
    {
        return "외부 서비스나 채널로 요청을 보내는 작업이라 실행 전 확인이 필요합니다."
            .to_string();
    }
    if combined.contains("supervised mode") || combined.contains("승인 확인 모드") {
        return "승인 확인 모드가 켜져 있어 파일 수정이나 명령 실행 전 확인이 필요합니다."
            .to_string();
    }
    if combined.contains("bash")
        || combined.contains("shell")
        || combined.contains("exec")
        || combined.contains("command")
        || body.lines().any(|line| line.trim_start().starts_with('$'))
    {
        return "시스템 명령을 실행하면 파일이나 환경이 바뀔 수 있어 확인이 필요합니다."
            .to_string();
    }
    if combined.contains("diff --git")
        || combined.contains("@@ ")
        || combined.contains("write")
        || combined.contains("edit")
        || combined.contains("patch")
        || combined.contains("파일 수정")
    {
        return "파일을 수정하는 작업이라 변경 내용을 확인한 뒤 진행해야 합니다.".to_string();
    }
    "에이전트가 다음 작업을 계속 진행하려면 권한 승인이 필요합니다.".to_string()
}

pub const SKILL_SCRIPT_APPROVAL_TITLE_KO: &str = "스크립트가 든 스킬을 쓸까요?";
pub const SKILL_SCRIPT_KEPT_NOTICE_KO: &str = "내용이 바뀌면 다시 물어봐요";
pub const SKILL_SCRIPT_APPROVE_LABEL_KO: &str = "승인하고 쓰기";
pub const SKILL_SCRIPT_DENY_LABEL_KO: &str = "쓰지 않기";
pub const SKILL_SCRIPT_READONLY_NOTICE_KO: &str = "읽기 전용 연결에서는 결정할 수 없어요.";

pub fn render_skill_script_files_panel(
    card: &BotApprovalCard,
    palette: &'static ThemePalette,
) -> Option<Div> {
    let info = card.skill_script.as_ref()?;
    let skill_name = info.skill_name.trim();
    if skill_name.is_empty() && info.files.is_empty() {
        return None;
    }
    let mut panel = div()
        .w_full()
        .p(px(space::S2_5U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.sunk))
        .border_1()
        .border_color(rgba(palette.line))
        .flex()
        .flex_col()
        .gap(px(space::S1_5U));
    if !skill_name.is_empty() {
        panel = panel.child(
            render_row_between_clamped()
                .child(
                    div()
                        .flex_shrink_0()
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child("스킬"),
                )
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .truncate()
                        .text_size(px(type_scale::XS2))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(palette.fg))
                        .child(skill_name.to_string()),
                ),
        );
    }
    for file in &info.files {
        panel = panel.child(
            render_row_between_clamped()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .whitespace_nowrap()
                        .truncate()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg))
                        .child(file.rel_path.clone()),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .whitespace_nowrap()
                        .font_family(MONO_FONT_FAMILY)
                        .text_size(px(type_scale::XS2))
                        .text_color(rgb(palette.fg3))
                        .child(crate::composer::format_attachment_size(file.bytes)),
                ),
        );
    }
    Some(panel)
}

pub fn explain_bot_approval_reason_ko(card: &BotApprovalCard) -> String {
    if card.is_skill_script() {
        return SKILL_SCRIPT_KEPT_NOTICE_KO.to_string();
    }
    if card.send_preview.is_some() {
        return "외부 채널로 메시지를 보내면 되돌릴 수 없어 발송 전 확인이 필요합니다.".to_string();
    }
    if card
        .descriptor
        .amount_label
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
    {
        return "비용이나 결제가 발생할 수 있는 작업이라 실행 전 확인이 필요합니다.".to_string();
    }
    if card.kind.trim().eq_ignore_ascii_case("question") {
        return "봇이 다음 단계를 결정하려면 확인 답변이 필요합니다.".to_string();
    }
    let tool_and_target = format!(
        "{} {} {}",
        card.descriptor.tool,
        card.descriptor.target,
        card.bot_explanation.as_deref().unwrap_or("")
    )
    .to_ascii_lowercase();
    if tool_and_target.contains("dispatch")
        || tool_and_target.contains("delegate")
        || tool_and_target.contains("workflow")
        || tool_and_target.contains("coding")
    {
        return "봇이 코딩이나 하위 작업을 위임하기 전에 실행 범위 확인이 필요합니다.".to_string();
    }
    if tool_and_target.contains("http")
        || tool_and_target.contains("email")
        || tool_and_target.contains("mail")
        || tool_and_target.contains("slack")
        || tool_and_target.contains("telegram")
        || tool_and_target.contains("discord")
        || tool_and_target.contains("webhook")
        || tool_and_target.contains("send")
    {
        return "봇이 외부 서비스나 채널로 요청을 보내기 전에 확인이 필요합니다.".to_string();
    }
    if tool_and_target.contains("bash")
        || tool_and_target.contains("shell")
        || tool_and_target.contains("exec")
        || tool_and_target.contains("write")
        || tool_and_target.contains("edit")
        || tool_and_target.contains("delete")
    {
        return "봇이 파일 변경이나 명령을 실행하기 전에 영향 범위 확인이 필요합니다.".to_string();
    }
    "봇이 외부 영향이 있는 작업을 실행하기 전에 사람 확인이 필요합니다.".to_string()
}

pub fn stopped_run_notice(english: bool) -> &'static str {
    if english {
        "This run stopped during a computer move or a backup restore. To continue, ask the bot again."
    } else {
        "컴퓨터를 옮기거나 백업을 복원하면서 멈춘 실행이에요. 이어서 하려면 봇에게 다시 시켜 주세요."
    }
}

pub fn stopped_run_cancel_label(english: bool) -> &'static str {
    if english {
        "Cancel run"
    } else {
        "실행 취소"
    }
}

pub fn render_approval_reason_callout(
    palette: &'static ThemePalette,
    reason: impl Into<String>,
) -> Div {
    let reason_text = reason.into();
    div()
        .w_full()
        .min_w_0()
        .flex_shrink_0()
        .px(px(space::S2_5U))
        .py(px(space::S2U))
        .rounded(px(radius::MD))
        .bg(palette.tint_bg(palette.needs))
        .border_1()
        .border_color(palette.tint_border(palette.needs))
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .child(status_pill(palette, "●", "요청 사유", StatusTone::Needs))
        .child(
            div()
                .flex_1()
                .min_w(px(140.0))
                .max_w_full()
                .text_size(px(11.5))
                .line_height(px(17.5))
                .text_color(rgb(palette.fg))
                .child(reason_text),
        )
}

struct RoomHintTooltip {
    text: SharedString,
    palette: &'static ThemePalette,
}

impl gpui::Render for RoomHintTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(space::legacy::PX9))
            .py(px(space::legacy::PX5))
            .rounded(px(radius::SM))
            .bg(rgb(self.palette.surface_popover))
            .border_1()
            .border_color(rgba(self.palette.border_strong))
            .shadow(self.palette.lift_2())
            .text_size(px(type_scale::XS2))
            .line_height(px(type_scale::LH_XS2))
            .text_color(rgb(self.palette.fg))
            .child(self.text.clone())
    }
}

pub(crate) fn build_room_hint_tooltip(
    text: impl Into<SharedString>,
    palette: &'static ThemePalette,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| {
        cx.new(|_| RoomHintTooltip {
            text: text.clone(),
            palette,
        })
        .into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_candidates() -> Vec<BotMentionCandidate> {
        vec![
            BotMentionCandidate {
                bot_id: "bot-research".to_string(),
                display_name: "자료 조사·모니터링 봇".to_string(),
                slug: "research-watch".to_string(),
                role: "자료 조사".to_string(),
                avatar_key: None,
            },
            BotMentionCandidate {
                bot_id: "bot-coding".to_string(),
                display_name: "코딩".to_string(),
                slug: "coding".to_string(),
                role: "코딩 · 전 프로젝트 재사용".to_string(),
                avatar_key: None,
            },
        ]
    }

    #[test]
    fn extracts_utf8_at_mention_queries_and_rejects_emails_or_midword() {
        assert_eq!(extract_at_mention_query("", 0), None);
        assert_eq!(
            extract_at_mention_query("@", 1),
            Some((0..1, "".to_string()))
        );
        let ko = "@코";
        assert_eq!(
            extract_at_mention_query(ko, ko.len()),
            Some((0..ko.len(), "코".to_string()))
        );
        let mid = "안녕 @자료";
        assert_eq!(
            extract_at_mention_query(mid, mid.len()),
            Some((7..mid.len(), "자료".to_string()))
        );
        assert_eq!(
            extract_at_mention_query("메일 user@example.com", "메일 user@example.com".len()),
            None
        );
        assert_eq!(extract_at_mention_query("word@bot", "word@bot".len()), None);
        assert_eq!(
            extract_at_mention_query("@코딩 다음 단어", "@코딩 다음 단어".len()),
            None
        );

        let korean_mid_byte = "@코".len() - 1;
        assert!(extract_at_mention_query("@코", korean_mid_byte).is_some());
    }

    #[test]
    fn filters_and_applies_at_mention_candidates_utf8_safely() {
        let candidates = sample_candidates();
        assert_eq!(filter_mention_candidates(&candidates, "").len(), 2);
        let ko_match = filter_mention_candidates(&candidates, "코");
        assert_eq!(ko_match.len(), 1);
        assert_eq!(ko_match[0].bot_id, "bot-coding");

        let slug_match = filter_mention_candidates(&candidates, "RESEARCH");
        assert_eq!(slug_match.len(), 1);
        assert_eq!(slug_match[0].bot_id, "bot-research");

        let text = "안녕 @코 확인해줘";
        let query_end = "안녕 @코".len();
        let (range, query) = extract_at_mention_query(text, query_end).expect("active query");
        assert_eq!(query, "코");
        let (next, next_cursor) = apply_at_mention(text, range, "코딩");
        assert_eq!(next, "안녕 @코딩  확인해줘");
        assert_eq!(&next[..next_cursor], "안녕 @코딩 ");

        let deep_drill = vec![BotMentionCandidate {
            bot_id: "bot-deep-drill".to_string(),
            slug: "deep-drill".to_string(),
            display_name: "딥 드릴".to_string(),
            role: "심화 분석".to_string(),
            avatar_key: None,
        }];
        assert_eq!(filter_mention_candidates(&deep_drill, "딥드릴").len(), 1);
        assert_eq!(filter_mention_candidates(&deep_drill, "deepdrill").len(), 1);
    }

    #[test]
    fn parses_bot_call_events_for_outgoing_incoming_and_reply() {
        let events = vec![
            BotChatToolEventPayload {
                tool: "bot_handoff".to_string(),
                status: "awaiting_approval".to_string(),
                summary: Some(
                    r#"{"kind":"outgoing","mode":"ask","peerBotName":"리서치 봇","promptPreview":"PR 상태 확인"}"#.to_string(),
                ),
                approval_id: Some("apr-1".to_string()),
                ..Default::default()
            },
            BotChatToolEventPayload {
                tool: "bot_handoff".to_string(),
                status: "allowed".to_string(),
                summary: Some(
                    r#"{"kind":"outgoing","mode":"delegate","peerBotName":"코딩","promptPreview":"테스트 고쳐줘"}"#.to_string(),
                ),
                ..Default::default()
            },
            BotChatToolEventPayload {
                tool: "bot_handoff".to_string(),
                status: "allowed".to_string(),
                summary: Some(
                    r#"{"kind":"incoming","mode":"notify","peerBotName":"운영 봇","promptPreview":"배포 완료"}"#.to_string(),
                ),
                ..Default::default()
            },
            BotChatToolEventPayload {
                tool: "bot_handoff".to_string(),
                status: "allowed".to_string(),
                summary: Some(
                    r#"{"kind":"reply","mode":"ask","peerBotName":"리서치 봇","replyPreview":"모두 통과했습니다"}"#.to_string(),
                ),
                ..Default::default()
            },
            BotChatToolEventPayload {
                tool: "list_registered_projects".to_string(),
                status: "allowed".to_string(),
                summary: Some("1 project".to_string()),
                ..Default::default()
            },
        ];

        let parsed_activity: BotChatToolEventPayload =
            serde_json::from_str(r#"{"kind":"tool","name":"WebSearch","detail":"B2B SaaS"}"#)
                .expect("activity payload deserializes without tool/status");
        assert_eq!(parsed_activity.kind.as_deref(), Some("tool"));
        assert_eq!(parsed_activity.name.as_deref(), Some("WebSearch"));
        assert_eq!(parsed_activity.detail.as_deref(), Some("B2B SaaS"));
        let parsed_alias: BotChatToolEventPayload =
            serde_json::from_str(r#"{"type":"bot","name":"딥 드릴","detail":"협업 분석"}"#)
                .expect("type alias deserializes");
        assert_eq!(parsed_alias.kind.as_deref(), Some("bot"));

        let parsed = parse_bot_call_events(&events);
        assert_eq!(
            parsed,
            vec![
                BotCallDisplayKind::Outgoing {
                    mode_label: "질문 대상".to_string(),
                    target_name: "리서치 봇".to_string(),
                    preview: "PR 상태 확인".to_string(),
                    pending: true,
                },
                BotCallDisplayKind::Outgoing {
                    mode_label: "일 넘기기 대상".to_string(),
                    target_name: "코딩".to_string(),
                    preview: "테스트 고쳐줘".to_string(),
                    pending: false,
                },
                BotCallDisplayKind::Incoming {
                    sender_name: "운영 봇".to_string(),
                    mode_label: "소식 전달".to_string(),
                    preview: "배포 완료".to_string(),
                },
                BotCallDisplayKind::Reply {
                    responder_name: "리서치 봇".to_string(),
                    preview: "모두 통과했습니다".to_string(),
                },
            ]
        );
    }

    #[test]
    fn parses_mention_segments_without_corrupting_emails() {
        let segments = parse_mention_segments(
            "@자료 조사·모니터링 봇 user@example.com 확인 @코딩",
            &["자료 조사·모니터링 봇", "코딩"],
        );
        assert_eq!(
            segments,
            vec![
                MentionSegment::Mention("@자료 조사·모니터링 봇".to_string()),
                MentionSegment::Text(" user@example.com 확인 ".to_string()),
                MentionSegment::Mention("@코딩".to_string()),
            ]
        );
    }

    #[test]
    fn shared_scroll_viewport_and_modal_scrim_enforce_geometry_contract() {
        let handle = ScrollHandle::new();
        let mut viewport = render_block_scroll_viewport(
            "test-scroll-viewport",
            &handle,
            div().w_full().py(px(18.0)).child("항목"),
        );
        let scroll_style = viewport.style();
        assert_eq!(scroll_style.display, Some(gpui::Display::Block));
        assert_eq!(scroll_style.overflow.y, Some(gpui::Overflow::Scroll));
        assert_eq!(scroll_style.flex_grow, Some(1.0));
        assert_eq!(scroll_style.size.width, Some(gpui::relative(1.0).into()));

        let mut centered = render_centered_block_scroll_viewport(
            "test-centered-scroll-viewport",
            &handle,
            24.0,
            28.0,
            28.0,
            div().w_full().max_w(px(780.0)).child("항목"),
        );
        let centered_style = centered.style();
        assert_eq!(centered_style.display, Some(gpui::Display::Block));
        assert_eq!(centered_style.overflow.y, Some(gpui::Overflow::Scroll));
        assert_eq!(centered_style.flex_grow, Some(1.0));

        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let mut scrim = render_modal_scrim(palette, div().w(px(400.0)).h(px(300.0)));
            let scrim_style = scrim.style();
            assert_eq!(scrim_style.position, Some(gpui::Position::Absolute));
            assert_eq!(scrim_style.display, Some(gpui::Display::Flex));
            assert_eq!(scrim_style.align_items, Some(gpui::AlignItems::Center));
            assert_eq!(
                scrim_style.justify_content,
                Some(gpui::JustifyContent::Center)
            );
            assert_eq!(scrim_style.padding.top, Some(px(24.0).into()));
            assert_eq!(scrim_style.padding.bottom, Some(px(24.0).into()));

            let mut chip = render_composer_hint_chip(palette, "@ 멘션");
            let chip_style = chip.style();
            assert_eq!(chip_style.padding.top, Some(px(space::S0_5U).into()));
            assert_eq!(chip_style.padding.top, chip_style.padding.bottom);
            assert!(chip_style.background.is_some());
        }
    }

    #[test]
    fn utf8_truncation_and_hover_pausable_timer_and_cards_work() {
        let sample = "가나다라마바사🚀XYZ";
        assert_eq!(truncate_utf8_chars(sample, 3), "가나다");
        assert_eq!(truncate_utf8_chars(sample, 8), "가나다라마바사🚀");
        assert_eq!(truncate_utf8_chars(sample, 50), sample);
        assert_eq!(truncate_utf8_preview(sample, 4, "…"), "가나다라…");
        assert_eq!(truncate_utf8_preview("짧음", 10, "…"), "짧음");

        let mut timer = HoverPausableTimer::new(1_000, 5_000);
        assert!(!timer.is_expired(4_000));
        timer.set_hovered(true, 4_000);
        assert_eq!(timer.elapsed_unhovered_ms, 3_000);
        assert!(!timer.is_expired(20_000));
        timer.set_hovered(false, 20_000);
        assert!(!timer.is_expired(21_999));
        assert!(timer.is_expired(22_000));

        let palette = ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
        assert!(render_mcp_preview_tray("t-empty", &[], palette).is_none());
        let tray = render_mcp_preview_tray(
            "t-mcp",
            &[desk_protocol::McpPreviewServer {
                id: "s1".to_string(),
                name: "Linear".to_string(),
                transport: "http".to_string(),
                status: desk_protocol::McpPreviewStatus::ConnectOnSend,
                scope: Some("project".to_string()),
            }],
            palette,
        );
        assert!(tray.is_some());

        let _recovery = render_restart_recovery_card(
            "t-rec",
            "이전 대화",
            false,
            palette,
            |_| {},
            |_| {},
            |_, _| {},
        );
        let blocker = desk_protocol::ProjectRemoveBlocker {
            error_code: Some(desk_protocol::ProjectRemoveErrorCode::PendingCleanup),
            message: "정리 필요".to_string(),
            path: Some("/tmp/repo/.worktree".to_string()),
            can_force_cleanup: true,
        };
        let _banner = render_delete_blocker_banner(
            "Alpha",
            &blocker,
            false,
            palette,
            |_| {},
            |_| {},
            |_| {},
            |_, _| {},
        );
    }

    #[test]
    fn bot_model_badge_formats_canonical_provider_and_model_labels() {
        let registry = ProviderRegistry::new(vec![
            desk_protocol::ProviderDescriptorDto {
                id: "claude".to_string(),
                display_name: "Claude".to_string(),
                aliases: vec!["claude-code".to_string()],
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "codex".to_string(),
                display_name: "Codex".to_string(),
                ..Default::default()
            },
            desk_protocol::ProviderDescriptorDto {
                id: "agy".to_string(),
                display_name: "Antigravity".to_string(),
                aliases: vec!["antigravity".to_string()],
                ..Default::default()
            },
        ]);
        assert_eq!(
            format_bot_model_badge(&registry, Some("codex"), Some("gpt-5.4")).as_deref(),
            Some("Codex · gpt-5.4")
        );
        assert_eq!(
            format_bot_model_badge(&registry, Some("claude-code"), Some("claude-opus-4-6"))
                .as_deref(),
            Some("Claude · claude-opus-4-6")
        );
        assert_eq!(
            format_bot_model_badge(&registry, Some("agy"), None).as_deref(),
            Some("Antigravity")
        );
        assert_eq!(
            format_bot_model_badge(&registry, Some("custom-x"), None).as_deref(),
            Some("custom-x")
        );
        assert_eq!(
            format_bot_model_badge(&registry, None, Some("gemini-2.5-pro")).as_deref(),
            Some("gemini-2.5-pro")
        );
        assert_eq!(format_bot_model_badge(&registry, Some("  "), None), None);
        for mode in [
            crate::theme::ThemeMode::Dark,
            crate::theme::ThemeMode::Light,
        ] {
            let palette = ThemePalette::for_mode(mode);
            let _ = render_provider_label(&registry, "agy", palette);
            let _ = render_provider_chip("chip-test", &registry, "claude", true, palette);
        }
    }

    #[test]
    fn quota_helpers_format_countdown_measured_at_and_limit_only_red() {
        let now = chrono::DateTime::parse_from_rfc3339("2026-12-27T10:00:00Z")
            .expect("now")
            .timestamp();
        assert_eq!(
            quota_reset_countdown(
                "2026-12-27T10:00:30Z",
                now,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("초기화까지 1분 미만")
        );
        assert_eq!(
            quota_reset_countdown(
                "2026-12-27T10:42:00Z",
                now,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("초기화까지 42분")
        );
        assert_eq!(
            quota_reset_countdown(
                "2026-12-27T13:15:00Z",
                now,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("초기화까지 3시간 15분")
        );
        assert_eq!(
            quota_reset_countdown(
                "2026-12-29T12:00:00Z",
                now,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("초기화까지 2일 2시간")
        );
        assert_eq!(
            quota_reset_countdown(
                "2026-12-27T09:59:00Z",
                now,
                crate::ui_components::nara::NaraDisplayLang::Ko
            ),
            None
        );

        let kst = chrono::FixedOffset::east_opt(9 * 3600);
        assert_eq!(
            quota_measured_at_label(
                "2026-12-27T05:23:00Z",
                kst,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("잰 시각 14:23 UTC+9")
        );

        let midnight_now = chrono::DateTime::parse_from_rfc3339("2026-12-31T14:55:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(
            quota_reset_label_at(
                "2026-12-31T15:00:00Z",
                midnight_now,
                kst,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("내일 2027.1/1 00:00 UTC+9")
        );
        let utc = chrono::FixedOffset::east_opt(0);
        assert_eq!(
            quota_reset_label_at(
                "2026-12-31T15:00:00Z",
                midnight_now,
                utc,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("오늘 12/31 15:00 UTC+0")
        );
        let est = chrono::FixedOffset::west_opt(5 * 3600);
        let edt = chrono::FixedOffset::west_opt(4 * 3600);
        let dst_now = chrono::DateTime::parse_from_rfc3339("2026-11-01T05:30:00Z")
            .unwrap()
            .timestamp();
        assert_eq!(
            quota_measured_at_label_at(
                "2026-11-01T04:40:00Z",
                dst_now,
                edt,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("잰 시각 00:40 UTC-4")
        );
        assert_eq!(
            quota_reset_label_at(
                "2026-11-01T09:40:00Z",
                dst_now,
                est,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("오늘 11/1 04:40 UTC-5")
        );
        assert_eq!(
            quota_measured_at_label_at(
                "2026-12-30T09:20:00Z",
                midnight_now,
                kst,
                crate::ui_components::nara::NaraDisplayLang::Ko
            )
            .as_deref(),
            Some("어제 12/30 18:20 UTC+9에 잼")
        );

        assert!(quota_is_exhausted(Some(0), false));
        assert!(quota_is_exhausted(Some(0), true));
        assert!(quota_is_exhausted(None, true));
        assert!(!quota_is_exhausted(Some(1), true));
        assert!(!quota_is_exhausted(Some(15), false));
        assert!(!quota_is_exhausted(None, false));

        let dark = ThemePalette::for_mode(crate::theme::ThemeMode::Dark);
        assert_eq!(quota_meter_color_hex(Some(0), true, dark), dark.failed);
        assert_eq!(quota_meter_color_hex(Some(15), false, dark), dark.fg3);
        assert_eq!(quota_meter_color_hex(Some(15), true, dark), dark.fg3);
        assert_eq!(quota_meter_color_hex(Some(80), false, dark), dark.fg3);
    }
}
