use gpui::{Div, FontWeight, ParentElement, ScrollHandle, Styled, div, px, rgb};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::bot_avatars::{
    ResolvedBotAvatar as Av, render_composite_group_avatar, render_resolved_bot_avatar,
};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space, type_scale};

const SOURCES: &[&str] = &["bot_avatars.rs"];

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(BotAvatars, SOURCES;
    "typical", Typical, typical, || sv(&["봇 아바타 프리셋", "그룹 아바타 (2인)", "그룹 아바타 (3인)"]), None;
    "dense", Dense, dense, || sv(&["상태 배지 · 크기 조합", "그룹 아바타 모음"]), None;
);

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let (theme, pal, scroll) = (
        fx.theme,
        ThemePalette::for_mode(fx.theme),
        ScrollHandle::new(),
    );
    Box::new(move || {
        let presets =
            row().children((0..pal.agents.len()).map(|i| av(i, Some(pal.done), space::S7U, pal)));
        let (two, three) = (
            [Av::Preset(0), Av::Preset(1)],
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
        let mut matrix = row();
        for (i, pip) in pips.iter().enumerate() {
            for &sz in &sizes {
                matrix = matrix.child(av(i % pal.agents.len(), *pip, sz, pal));
            }
        }
        let (empty, one, two, three): ([Av; 0], _, _, _) = (
            [],
            [Av::Preset(5)],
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

fn av(idx: usize, pip: Option<u32>, sz: f32, pal: &'static ThemePalette) -> Div {
    render_resolved_bot_avatar(&Av::Preset(idx), pal, pip, sz, pal.surface_card)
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
