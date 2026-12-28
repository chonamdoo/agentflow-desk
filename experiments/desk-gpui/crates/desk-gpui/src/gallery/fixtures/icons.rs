use gpui::{Hsla, ParentElement, ScrollHandle, Styled, div, px, rgb, rgba};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::icons::{IconName, bot_character_avatar, icon_svg};
use crate::theme::{ThemePalette, radius, space, type_scale};

const SOURCES: &[&str] = &["desk-ui-kit/src/icons.rs", "icons.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(IconsCatalog, SOURCES;
    "typical", Typical, typical, || sv(&["아이콘 카탈로그", "Nara", "icons/settings.svg", "icons/bots.svg"]), None;
    "dense", Dense, dense, || sv(&["아이콘 크기 · 색상 매트릭스", "icons/shield.svg", "icons/alert.svg"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        let mut grid = div().flex().flex_wrap().gap(px(space::S2U));
        for icon in IconName::ALL {
            grid = grid.child(
                div()
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .rounded(px(radius::MD))
                    .bg(rgb(palette.surface_elevated))
                    .border_1()
                    .border_color(rgba(palette.border_subtle))
                    .flex()
                    .items_center()
                    .gap(px(space::S2U))
                    .child(icon_svg(icon, space::S5U, Hsla::from(rgb(palette.fg))))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .child(icon.path()),
                    ),
            );
        }
        let mut shapes = div().flex().flex_wrap().items_center().gap(px(space::S3U));
        for i in 0..IconName::BOT_SHAPES.len() {
            shapes = shapes
                .child(bot_character_avatar(
                    i,
                    palette.agent_color(i),
                    Some(palette.done),
                    space::S5U,
                    palette.surface_card,
                ))
                .child(bot_character_avatar(
                    i,
                    palette.agent_color(i),
                    Some(palette.running),
                    space::S7U,
                    palette.surface_card,
                ));
        }
        centered_scroll(
            "gallery-icons-typical",
            &scroll,
            theme,
            card_panel(palette, "아이콘 카탈로그")
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(space::S2U))
                        .child(crate::icons::brand_logo_with_ring(space::S5U, &palette))
                        .child("Nara"),
                )
                .child(shapes)
                .child(grid),
        )
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let (theme, palette, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    let tones = [
        palette.fg,
        palette.running,
        palette.needs,
        palette.done,
        palette.failed,
    ];
    let sizes = [space::S3_5U, space::S5U, space::S6U];
    Box::new(move || {
        let mut rows = div().flex().flex_col().gap(px(space::S2U));
        for icon in IconName::ALL {
            let mut swatches = div().flex().items_center().gap(px(space::S2U));
            for (&hex, &sz) in tones.iter().zip(sizes.iter().cycle()) {
                swatches = swatches.child(icon_svg(icon, sz, Hsla::from(rgb(hex))));
            }
            rows = rows.child(
                div()
                    .w_full()
                    .px(px(space::S3U))
                    .py(px(space::S1_5U))
                    .rounded(px(radius::SM))
                    .bg(rgb(palette.surface_elevated))
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .text_size(px(type_scale::XS2))
                            .text_color(rgb(palette.text_secondary))
                            .child(icon.path()),
                    )
                    .child(swatches),
            );
        }
        centered_scroll(
            "gallery-icons-dense",
            &scroll,
            theme,
            card_panel(palette, "아이콘 크기 · 색상 매트릭스").child(rows),
        )
    })
}
