use gpui::{AppContext, IntoElement, ParentElement, Styled, div, px, rgb};

use super::{card_panel, gallery_entries, sv};
use crate::features::qa::browser_field::BrowserField;
use crate::gallery::registry::{FixtureCx, GalleryEntry, GalleryView};
use crate::theme::{ThemePalette, space, type_scale};

const SOURCES: &[&str] = &["features/qa/browser_field.rs"];
const LONG_URL: &str = "http://127.0.0.1:4173/organizations/platform/runs/20261207-release/preview?tab=diagnostics&filter=errors";

pub const ENTRIES: &[GalleryEntry] = gallery_entries!(QaBrowserField, SOURCES;
    "typical", Typical, typical, || sv(&["QA 브라우저 입력 필드", "페이지 주소", "입력 텍스트"]), None;
    "empty", Empty, empty, || sv(&["QA 브라우저 입력 필드", "비어 있는 입력 필드"]), None;
    "dense", Dense, dense, || sv(&["QA 브라우저 입력 필드", "페이지 주소", "검증 문구"]), None;
    "long-text", LongText, long_text, || sv(&["QA 브라우저 입력 필드", LONG_URL]), None;
);

fn field_row(
    label: &'static str,
    field: gpui::Entity<BrowserField>,
    palette: &'static ThemePalette,
) -> gpui::Div {
    div()
        .w_full()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(space::S1U))
        .child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(label),
        )
        .child(div().w_full().min_w_0().flex().child(field))
}

fn build_fields(
    fx: &mut FixtureCx,
    rows: Vec<(&'static str, &'static str, &'static str)>,
    note: &'static str,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let theme = fx.theme;
    let fields: Vec<(&'static str, gpui::Entity<BrowserField>)> = rows
        .into_iter()
        .map(|(label, placeholder, value)| {
            let entity = fx.app.new(|cx| {
                let mut field = BrowserField::new(placeholder, cx);
                field.set_theme(theme, cx);
                if !value.is_empty() {
                    field.set_text(value, cx);
                }
                field
            });
            (label, entity)
        })
        .collect();
    Box::new(move || {
        let mut card = card_panel(palette, "QA 브라우저 입력 필드").child(
            div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg3))
                .child(note),
        );
        for (label, entity) in &fields {
            card = card.child(field_row(label, entity.clone(), palette));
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
    build_fields(
        fx,
        vec![
            (
                "페이지 주소",
                "페이지 주소",
                "http://127.0.0.1:4173/dashboard",
            ),
            (
                "입력 텍스트",
                "페이지나 기기에 입력할 텍스트",
                "검색어 입력",
            ),
        ],
        "로컬 QA 브라우저 주소 및 입력 필드 상태",
    )
}

fn empty(fx: &mut FixtureCx) -> GalleryView {
    build_fields(
        fx,
        vec![("비어 있는 입력 필드", "페이지 주소를 입력하세요", "")],
        "비어 있는 입력 필드 상태",
    )
}

fn dense(fx: &mut FixtureCx) -> GalleryView {
    build_fields(
        fx,
        vec![
            ("페이지 주소", "페이지 주소", "http://localhost:3000/runs"),
            ("입력 텍스트", "텍스트 입력", "qa@example.com"),
            ("검증 문구", "기대 텍스트", "빌드 통과"),
        ],
        "주소·입력·검증 필드를 함께 표시한 밀집 상태",
    )
}

fn long_text(fx: &mut FixtureCx) -> GalleryView {
    build_fields(
        fx,
        vec![
            ("긴 주소 입력", "페이지 주소", LONG_URL),
            (
                "긴 검증 문구",
                "검증 문구",
                "긴 한 줄 입력 텍스트가 단일 라인 필드 안에서 잘리지 않고 스크롤 오프셋으로 처리되는지 확인합니다.",
            ),
        ],
        LONG_URL,
    )
}
