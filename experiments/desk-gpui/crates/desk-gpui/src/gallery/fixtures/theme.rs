use gpui::{ParentElement, ScrollHandle, Styled, div, px, rgb};

use super::{card_panel, centered_scroll, gallery_entries, sv};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{
    StatusBadgeSpec, StatusTone, ThemePalette, amber_rimmed_card, card_surface, card_surface_flat,
    dashed_unfilled_pill, elevated_surface, kbd_chip, neutral_chip, popover_surface, radius, space,
    status_badge, status_pill, top_highlight_hairline, type_scale, well_surface,
};

const SOURCES: &[&str] = &["desk-ui-kit/src/theme.rs"];
const LONG_CHIP_LABEL: &str = "긴상태라벨-배포승인대기및자동검증파이프라인실행중-20261208";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(ThemeCatalog, SOURCES;
    "typical", Typical, typical, || sv(&["테마 서피스 & 상태 배지", "완료", "실행 중"]), None;
    "empty", Empty, empty, || sv(&["테마 서피스 & 상태 배지", "실행 미확인"]), None;
    "dense", Dense, dense, || sv(&["테마 서피스 & 상태 배지", "승인 필요", "차단", "병합됨", "사람 개입"]), None;
    "long-text", LongText, long_text, || sv(&["테마 서피스 & 상태 배지", LONG_CHIP_LABEL]), None;
);

fn render_surfaces(
    fx: &mut FixtureCx,
    chips: Vec<(&'static str, &'static str, StatusTone)>,
    long_badge: Option<&'static str>,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let scroll = ScrollHandle::new();
    Box::new(move || {
        let mut pills = div().flex().flex_wrap().gap(px(space::S2U));
        for (glyph, label, tone) in &chips {
            pills = pills.child(status_pill(palette, glyph, *label, *tone));
        }
        if let Some(long_label) = long_badge {
            pills = pills.child(status_badge(
                palette,
                StatusBadgeSpec {
                    glyph: "●",
                    label: long_label,
                    tone: StatusTone::Running,
                },
            ));
        } else if chips.is_empty() {
            pills = pills
                .child(dashed_unfilled_pill(palette, "○", "실행 미확인"))
                .child(neutral_chip(palette, "토큰 대기"))
                .child(kbd_chip(palette, "⌘K"));
        }

        let surfaces = div()
            .flex()
            .flex_col()
            .gap(px(space::S2_5U))
            .child(
                card_surface(palette)
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .child(top_highlight_hairline(palette, true))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg))
                            .child("기본 카드 서피스 (card_surface)"),
                    ),
            )
            .child(
                card_surface_flat(palette)
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg2))
                            .child("플랫 카드 서피스 (card_surface_flat)"),
                    ),
            )
            .child(
                amber_rimmed_card(palette)
                    .p(px(space::S3U))
                    .rounded(px(radius::LG))
                    .child(
                        div()
                            .text_size(px(type_scale::UI))
                            .text_color(rgb(palette.fg))
                            .child("주의 강조 카드 (amber_rimmed_card)"),
                    ),
            )
            .child(
                well_surface(palette)
                    .p(px(space::S3U))
                    .rounded(px(radius::MD))
                    .child(
                        elevated_surface(palette)
                            .p(px(space::S2U))
                            .rounded(px(radius::SM))
                            .child(
                                popover_surface(palette)
                                    .p(px(space::S2U))
                                    .rounded(px(radius::SM))
                                    .child(
                                        div()
                                            .text_size(px(type_scale::XS2))
                                            .text_color(rgb(palette.fg2))
                                            .child("well / elevated / popover 중첩 서피스"),
                                    ),
                            ),
                    ),
            );

        let body = card_panel(palette, "테마 서피스 & 상태 배지")
            .child(pills)
            .child(surfaces);
        centered_scroll("gallery-theme-catalog", &scroll, theme, body)
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    render_surfaces(
        fx,
        vec![
            ("●", "실행 중", StatusTone::Running),
            ("✓", "완료", StatusTone::Done),
            ("○", "대기", StatusTone::Idle),
        ],
        None,
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    render_surfaces(fx, Vec::new(), None)
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    render_surfaces(
        fx,
        vec![
            ("●", "실행 중", StatusTone::Running),
            ("!", "승인 필요", StatusTone::Needs),
            ("✓", "완료", StatusTone::Done),
            ("✕", "실패", StatusTone::Failed),
            ("⊘", "차단", StatusTone::Refusal),
            ("▣", "봉인", StatusTone::Sealed),
            ("☺", "사람 개입", StatusTone::Human),
            ("⎇", "병합됨", StatusTone::Merged),
        ],
        None,
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    render_surfaces(
        fx,
        vec![("✓", "완료", StatusTone::Done)],
        Some(LONG_CHIP_LABEL),
    )
}
