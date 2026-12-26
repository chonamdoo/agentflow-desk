use std::sync::Arc;

use gpui::{
    Div, FontWeight, Image, ImageFormat, ParentElement, ScrollHandle, Styled, div, px, rgb,
};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::bot_avatars::{
    PRESET_COUNT, ResolvedBotAvatar as Av, render_composite_group_avatar,
    render_resolved_bot_avatar,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space, type_scale};

const SOURCES: &[&str] = &["desk-ui-kit/src/bot_avatars.rs"];
const PNG_1X1: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x1f\x15\xc4\x89\x00\x00\x00\x0bIDATx\x9cc`\x00\x02\x00\x00\x05\x00\x01z^\xab?\x00\x00\x00\x00IEND\xaeB`\x82";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(BotAvatars, SOURCES;
    "typical", Typical, typical, || sv(&["봇 아바타 프리셋", "커스텀 아바타", "그룹 아바타 (2인)", "그룹 아바타 (3인)"]), None;
    "dense", Dense, dense, || sv(&["상태 배지 · 크기 조합", "그룹 아바타 모음"]), None;
);

fn custom_avatar() -> Av {
    Av::Custom(Arc::new(Image::from_bytes(
        ImageFormat::Png,
        PNG_1X1.to_vec(),
    )))
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let (theme, pal, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        let custom = custom_avatar();
        let presets = row()
            .children(
                (0..PRESET_COUNT).map(|i| av(&Av::Preset(i), Some(pal.done), space::S7U, pal)),
            )
            .child(labelled(
                pal,
                "커스텀 아바타",
                av(&custom, Some(pal.running), space::S7U, pal),
            ));
        let (two, three) = (
            [Av::Preset(0), custom.clone()],
            [Av::Preset(2), Av::Preset(3), Av::Preset(4)],
        );
        let groups = row()
            .gap(px(space::S5U))
            .child(labelled(
                pal,
                "그룹 아바타 (2인)",
                grp(&two, None, space::S8U, pal),
            ))
            .child(labelled(
                pal,
                "그룹 아바타 (3인)",
                grp(&three, None, space::S8U, pal),
            ));
        centered_scroll(
            "gallery-bot-avatars-typical",
            &scroll,
            theme,
            card_panel(pal, "봇 아바타 프리셋")
                .child(presets)
                .child(groups),
        )
    })
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let (theme, pal, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    let sizes = [space::S4U, space::S6U, space::S7U, space::S8U];
    let pips = [
        Some(pal.running),
        Some(pal.needs),
        Some(pal.done),
        Some(pal.failed),
        Some(pal.idle),
        None,
    ];
    Box::new(move || {
        let custom = custom_avatar();
        let mut matrix = row();
        for (i, pip) in pips.iter().enumerate() {
            for &sz in &sizes {
                let item = if i == pips.len() - 1 {
                    custom.clone()
                } else {
                    Av::Preset(i % PRESET_COUNT)
                };
                matrix = matrix.child(av(&item, *pip, sz, pal));
            }
        }
        let (empty, one, two, three): ([Av; 0], _, _, _) = (
            [],
            [custom],
            [Av::Preset(0), Av::Preset(2)],
            [Av::Preset(1), Av::Preset(4), Av::Preset(6)],
        );
        let mut group_row = row();
        for &sz in &sizes {
            for (members, pip) in [
                (&empty[..], Some(pal.idle)),
                (&one[..], Some(pal.running)),
                (&two[..], None),
                (&three[..], None),
            ] {
                group_row = group_row.child(grp(members, pip, sz, pal));
            }
        }
        let body = card_panel(pal, "상태 배지 · 크기 조합")
            .child(matrix)
            .child(
                div()
                    .text_size(px(type_scale::BODY))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(pal.text_primary))
                    .child("그룹 아바타 모음"),
            )
            .child(group_row);
        centered_scroll("gallery-bot-avatars-dense", &scroll, theme, body)
    })
}

fn av(avatar: &Av, pip: Option<u32>, sz: f32, pal: &'static ThemePalette) -> Div {
    render_resolved_bot_avatar(avatar, pal, pip, sz, pal.surface_card)
}

fn grp(members: &[Av], pip: Option<u32>, sz: f32, pal: &'static ThemePalette) -> Div {
    render_composite_group_avatar(members, pal, pip, sz, pal.surface_card)
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(space::S3U))
}

fn labelled(pal: &'static ThemePalette, label: &'static str, avatar: Div) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(space::S2U))
        .child(avatar)
        .child(
            div()
                .text_size(px(type_scale::UI))
                .text_color(rgb(pal.text_secondary))
                .child(label),
        )
}
