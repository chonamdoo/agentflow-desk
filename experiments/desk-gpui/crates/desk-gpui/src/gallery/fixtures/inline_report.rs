use desk_protocol::{InlineGenUiBlock, extract_inline_report_entries};
use gpui::{IntoElement, ParentElement, Styled, div, px};
use serde_json::Value;

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::inline_report_view::{
    REPORT_BADGE_KO, REPORT_FALLBACK_NOTICE_KO, render_inline_report_group,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["inline_report_view.rs", "thread_pane.rs"];
const FIXTURE_01: &str =
    include_str!("../../../../../../../design/fixtures/inline-reports/v1/01-complete-report.json");
const FIXTURE_02: &str =
    include_str!("../../../../../../../design/fixtures/inline-reports/v1/02-zero-values.json");
const FIXTURE_03: &str = include_str!(
    "../../../../../../../design/fixtures/inline-reports/v1/03-progress-boundaries.json"
);
const FIXTURE_04: &str =
    include_str!("../../../../../../../design/fixtures/inline-reports/v1/04-table-limits.json");
const FIXTURE_09: &str =
    include_str!("../../../../../../../design/fixtures/inline-reports/v1/09-unknown-version.json");

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::InlineReport,
        state: "complete",
        class: StateClass::Typical,
        build: complete,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expect_complete),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::InlineReport,
        state: "zero-values",
        class: StateClass::Empty,
        build: zero_values,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expect_zero_values),
        min_nodes: Some(8),
    },
    GalleryEntry {
        screen: ScreenId::InlineReport,
        state: "progress-boundaries",
        class: StateClass::Dense,
        build: progress_boundaries,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expect_progress_boundaries),
        min_nodes: Some(8),
    },
    GalleryEntry {
        screen: ScreenId::InlineReport,
        state: "table-limits",
        class: StateClass::LongText,
        build: table_limits,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expect_table_limits),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::InlineReport,
        state: "unknown-fallback",
        class: StateClass::Blocked,
        build: unknown_fallback,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expect_unknown_fallback),
        min_nodes: Some(6),
    },
];

fn expect_complete() -> Vec<String> {
    vec![
        REPORT_BADGE_KO.to_string(),
        "성능 개선 중간보고 — 핵심 수치".to_string(),
        "응답 시간 비교".to_string(),
        "6/8 · 75%".to_string(),
    ]
}

fn expect_zero_values() -> Vec<String> {
    vec![
        REPORT_BADGE_KO.to_string(),
        "오류 건수".to_string(),
        "재시도 횟수 비교".to_string(),
    ]
}

fn expect_progress_boundaries() -> Vec<String> {
    vec![
        "0/10 · 0%".to_string(),
        "10/10 · 100%".to_string(),
        "999/1000 · 99.9%".to_string(),
        "99999/100000 · 99.99%".to_string(),
    ]
}

fn expect_table_limits() -> Vec<String> {
    vec![REPORT_BADGE_KO.to_string()]
}

fn expect_unknown_fallback() -> Vec<String> {
    vec![
        REPORT_FALLBACK_NOTICE_KO.to_string(),
        "미래 버전 비교".to_string(),
    ]
}

fn parse_wire_entries(raw: &str, item_ix: usize, theme: crate::theme::ThemeMode) -> GalleryView {
    let fixture: Value = serde_json::from_str(raw).expect("fixture json");
    let blocks = InlineGenUiBlock::list_from_item(&fixture["wire"]);
    let entries = extract_inline_report_entries(&blocks);
    let palette = ThemePalette::for_mode(theme);
    Box::new(move || {
        div()
            .w_full()
            .p(px(space::S4U))
            .bg(gpui::rgb(palette.bg))
            .child(render_inline_report_group(
                item_ix, &entries, palette, true, None,
            ))
            .into_any_element()
    })
}

fn complete(fx: &mut FixtureCx) -> GalleryView {
    parse_wire_entries(FIXTURE_01, 1, fx.theme)
}

fn zero_values(fx: &mut FixtureCx) -> GalleryView {
    parse_wire_entries(FIXTURE_02, 2, fx.theme)
}

fn progress_boundaries(fx: &mut FixtureCx) -> GalleryView {
    parse_wire_entries(FIXTURE_03, 3, fx.theme)
}

fn table_limits(fx: &mut FixtureCx) -> GalleryView {
    parse_wire_entries(FIXTURE_04, 4, fx.theme)
}

fn unknown_fallback(fx: &mut FixtureCx) -> GalleryView {
    let fixture: Value = serde_json::from_str(FIXTURE_09).expect("fixture 09");
    let cases = fixture["cases"].as_array().expect("cases");
    let mut blocks = InlineGenUiBlock::list_from_item(&cases[0]["wire"]);
    blocks.extend(InlineGenUiBlock::list_from_item(&cases[1]["wire"]));
    let entries = extract_inline_report_entries(&blocks);
    let palette = ThemePalette::for_mode(fx.theme);
    Box::new(move || {
        div()
            .w_full()
            .p(px(space::S4U))
            .bg(gpui::rgb(palette.bg))
            .child(render_inline_report_group(5, &entries, palette, true, None))
            .into_any_element()
    })
}
