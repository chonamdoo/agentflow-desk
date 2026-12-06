use gpui::{IntoElement, ParentElement, Styled, div, px, rgb, rgba};
use image::{ExtendedColorType, ImageEncoder, codecs::png::PngEncoder};

use super::{card_panel, gallery_entries, sv};
use crate::features::qa::browser_frame::{BrowserFrame, map_canvas_point_to_viewport};
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, radius, space, type_scale};

const SOURCES: &[&str] = &["features/qa/browser_frame.rs"];
const LONG_META: &str = "프레임 디코딩(BGRA) 및 레터박스/필러박스 좌표 역변환 검증용 긴 설명 문자열: 1280x720 데스크톱 프리뷰와 390x844 모바일 프리뷰를 동시에 확인합니다.";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(QaBrowserFrame, SOURCES;
    "typical", Typical, typical, || sv(&["브라우저 프레임 프리뷰", "16x12", "좌표 매핑: Some((8.0, 6.0))"]), None;
    "dense", Dense, dense, || sv(&["브라우저 프레임 프리뷰", "데스크톱 프레임", "모바일 프레임"]), None;
    "long-text", LongText, long_text, || sv(&["브라우저 프레임 프리뷰", LONG_META]), None;
);

struct FrameSpec {
    label: &'static str,
    w: u32,
    h: u32,
    rgb: [u8; 3],
    box_h: f32,
}

fn make_frame(w: u32, h: u32, [r, g, b]: [u8; 3]) -> BrowserFrame {
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let s = ((x / 4 + y / 4) % 2) as u8 * 40;
            pixels.extend_from_slice(&[
                r.saturating_add(s),
                g.saturating_add(s),
                b.saturating_add(s),
                255,
            ]);
        }
    }
    let mut png = Vec::new();
    PngEncoder::new(&mut png)
        .write_image(&pixels, w, h, ExtendedColorType::Rgba8)
        .unwrap();
    BrowserFrame::decode(png).unwrap()
}

fn frame_card(fx: &mut FixtureCx, specs: Vec<FrameSpec>, caption: &'static str) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let frames: Vec<(&'static str, BrowserFrame, f32)> = specs
        .into_iter()
        .map(|s| (s.label, make_frame(s.w, s.h, s.rgb), s.box_h))
        .collect();
    Box::new(move || {
        let mut card = card_panel(palette, "브라우저 프레임 프리뷰").child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(caption),
        );
        for (label, frame, box_h) in &frames {
            let mapped = map_canvas_point_to_viewport(
                200.0,
                150.0,
                400.0,
                300.0,
                f64::from(frame.width),
                f64::from(frame.height),
            );
            card = card.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(space::S2U))
                            .child(
                                div()
                                    .text_size(px(type_scale::XS2))
                                    .text_color(rgb(palette.fg2))
                                    .child(*label),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg3))
                                    .child(format!("{}x{}", frame.width, frame.height)),
                            )
                            .child(
                                div()
                                    .font_family(MONO_FONT_FAMILY)
                                    .text_size(px(type_scale::XS3))
                                    .text_color(rgb(palette.fg4))
                                    .child(format!("좌표 매핑: {mapped:?}")),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .h(px(*box_h))
                            .rounded(px(radius::MD))
                            .bg(rgb(palette.sunk))
                            .border_1()
                            .border_color(rgba(palette.line))
                            .overflow_hidden()
                            .child(frame.render(|_| {})),
                    ),
            );
        }
        div()
            .size_full()
            .bg(rgb(palette.bg))
            .p(px(space::S6U))
            .flex()
            .flex_col()
            .child(card)
            .into_any_element()
    })
}

fn typical(fx: &mut FixtureCx) -> GalleryView {
    let specs = vec![
        FrameSpec {
            label: "웹 캔버스 프레임",
            w: 16,
            h: 12,
            rgb: [48, 92, 160],
            box_h: 160.0,
        },
        FrameSpec {
            label: "보조 프리뷰",
            w: 20,
            h: 12,
            rgb: [64, 108, 128],
            box_h: 120.0,
        },
    ];
    frame_card(fx, specs, "레터박스 포함 단일 프레임 렌더링")
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    let specs = vec![
        FrameSpec {
            label: "데스크톱 프레임",
            w: 32,
            h: 18,
            rgb: [40, 120, 96],
            box_h: 140.0,
        },
        FrameSpec {
            label: "모바일 프레임",
            w: 12,
            h: 24,
            rgb: [130, 76, 48],
            box_h: 140.0,
        },
    ];
    frame_card(fx, specs, "데스크톱·모바일 비율 동시 미리보기")
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    let specs = vec![FrameSpec {
        label: "와이드 프레임",
        w: 24,
        h: 12,
        rgb: [72, 88, 148],
        box_h: 180.0,
    }];
    frame_card(fx, specs, LONG_META)
}
