use gpui::{
    AppContext, Context, Entity, IntoElement, ParentElement, Render, Styled, Window, div, px, rgb,
};

use super::{gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::settings_overlay::{
    SettingsSearchInput, compute_settings_overlay_layout, render_settings_overlay_shell,
};
use crate::theme::{ThemeMode, ThemePalette, space, type_scale};

const SOURCES: &[&str] = &["settings_overlay.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(SettingsOverlay, SOURCES;
    "typical", Typical, typical, || sv(&["id:settings-overlay-modal", "id:settings-overlay-backdrop", "설정"]), None;
);

struct SettingsOverlayPreview {
    search: Entity<SettingsSearchInput>,
    theme: ThemeMode,
}

impl Render for SettingsOverlayPreview {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let palette = ThemePalette::for_mode(self.theme);
        let vp = window.viewport_size();
        let layout = compute_settings_overlay_layout(f32::from(vp.width), f32::from(vp.height));
        let nav = div()
            .w(px(layout.nav_width_px))
            .h_full()
            .p(px(space::S4U))
            .flex()
            .flex_col()
            .gap(px(space::S3U))
            .bg(rgb(palette.s1))
            .child(
                div()
                    .text_size(px(type_scale::H2))
                    .text_color(rgb(palette.fg))
                    .child("설정"),
            )
            .child(self.search.clone())
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg2))
                    .child("일반"),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("기기"),
            );
        let body = div()
            .flex_1()
            .h_full()
            .p(px(space::S5U))
            .flex()
            .flex_col()
            .gap(px(space::S2U))
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .text_color(rgb(palette.fg))
                    .child("환경 설정"),
            )
            .child(
                div()
                    .text_size(px(type_scale::UI))
                    .text_color(rgb(palette.fg3))
                    .child("표시 언어, 모델 기본값, 연결된 기기를 관리합니다."),
            );
        let content = div()
            .size_full()
            .flex()
            .flex_row()
            .child(nav)
            .child(body)
            .into_any_element();
        div()
            .relative()
            .size_full()
            .child(render_settings_overlay_shell(
                content,
                layout,
                palette,
                |_| {},
            ))
    }
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let palette = ThemePalette::for_mode(theme);
    let search = fx.app.new(|cx| SettingsSearchInput::new(palette, cx));
    let preview = fx.app.new(|_| SettingsOverlayPreview { search, theme });
    Box::new(move || preview.clone().into_any_element())
}
