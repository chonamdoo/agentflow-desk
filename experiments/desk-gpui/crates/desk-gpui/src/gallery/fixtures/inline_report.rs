use desk_protocol::{InlineGenUiBlock, compile_inline_report_json, extract_inline_report_entries};
use gpui::{IntoElement, ParentElement, Styled, div, px};
use serde_json::{Value, json};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::inline_report_view::{
    REPORT_BADGE_KO, REPORT_FALLBACK_NOTICE_KO, render_inline_report_group,
};
use crate::theme::{ThemePalette, space};

const SOURCES: &[&str] = &["inline_report_view.rs", "thread_pane.rs"];
const COMPLETE_INPUT: &str = r#"{"version":1,"title":"성능 개선 중간보고","source":"동일 조건의 회귀 시험(설계 예시)","asOf":"2026-12-26T10:00:00+09:00","kpis":[{"label":"응답 시간","value":80,"unit":"ms","baseline":120},{"label":"처리량","value":1500,"unit":"건/초","baseline":1000}],"comparison":{"title":"응답 시간 비교","unit":"ms","items":[{"label":"변경 전","value":120},{"label":"변경 후","value":80}]},"progress":[{"label":"검증 항목","current":6,"total":8}],"table":{"columns":["항목","변경 전","변경 후"],"rows":[["응답 시간","120 ms","80 ms"],["처리량","1000 건/초","1500 건/초"]]}}"#;
const ZERO_VALUES_INPUT: &str = r#"{"version":1,"title":"초기 구간 영값 확인","source":"빈 대기열 기준 측정(설계 예시)","kpis":[{"label":"오류 건수","value":0,"unit":"건","baseline":0},{"label":"신규 대기","value":0,"unit":"건"}],"comparison":{"title":"재시도 횟수 비교","unit":"회","items":[{"label":"오전","value":0},{"label":"오후","value":0}]}}"#;
const PROGRESS_BOUNDARIES_INPUT: &str = r#"{"version":1,"title":"진행률 경계 점검","source":"경계값 시뮬레이션(설계 예시)","asOf":"2026-12-26T10:05:00+09:00","progress":[{"label":"미착수","current":0,"total":10},{"label":"전량 완료","current":10,"total":10},{"label":"완료 직전 천단위","current":999,"total":1000},{"label":"완료 직전 만단위 초과","current":99999,"total":100000}]}"#;
const UNKNOWN_FALLBACK_WIRE: &str = r#"{"items":[{"genuiBlocks":[{"blockId":"item-rep-009a:0","fenceIndex":0,"presentation":"report.v2","block":{"kind":"table","title":"미래 버전 비교","columns":["항목","값"],"rows":[["이전","60 ms"],["현재","45 ms"]]},"a2ui":{"version":"1.0","surfaceId":"item-rep-009a:0","catalogId":"agentflow.a2ui.v1","root":"root","components":[{"id":"root","component":"Card"}],"dataModel":{"title":"미래 버전 비교","report":{"role":"comparison","unit":"ms","barBps":[10000,7500],"items":[{"label":"이전","value":60,"barBps":10000},{"label":"현재","value":45,"barBps":7500}],"source":"미래 스키마 예시"}}}}]},{"genuiBlocks":[{"blockId":"item-rep-009b:0","fenceIndex":0,"presentation":"report.v1","block":{"kind":"table","title":"미래 역할 지표","columns":["지표","값"],"rows":[["지연","45 ms"],["처리량","900 건/초"]]},"a2ui":{"version":"1.0","surfaceId":"item-rep-009b:0","catalogId":"agentflow.a2ui.v1","root":"root","components":[{"id":"root","component":"Card"}],"dataModel":{"title":"미래 역할 지표","report":{"role":"future_sparkline","unit":"ms","source":"미래 역할 예시"}}}}]}]}"#;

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
        "성능 개선 중간보고".to_string(),
        "핵심 수치".to_string(),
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

fn render_compiled_input(
    raw_input: &str,
    item_id: &str,
    item_ix: usize,
    theme: crate::theme::ThemeMode,
) -> GalleryView {
    let compiled = compile_inline_report_json(raw_input, item_id).expect("compile gallery report");
    let wire_blocks = compiled.to_genui_blocks_value().expect("wire blocks");
    let blocks = InlineGenUiBlock::list_from_item(&json!({ "genuiBlocks": wire_blocks }));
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
    render_compiled_input(COMPLETE_INPUT, "item-rep-001", 1, fx.theme)
}

fn zero_values(fx: &mut FixtureCx) -> GalleryView {
    render_compiled_input(ZERO_VALUES_INPUT, "item-rep-002", 2, fx.theme)
}

fn progress_boundaries(fx: &mut FixtureCx) -> GalleryView {
    render_compiled_input(PROGRESS_BOUNDARIES_INPUT, "item-rep-003", 3, fx.theme)
}

fn table_limits(fx: &mut FixtureCx) -> GalleryView {
    let columns = ["항목", "영역", "이전", "현재", "비고", "상태"];
    let rows: Vec<Vec<String>> = (0..12)
        .map(|row| {
            vec![
                format!("항목-{:02}", row + 1),
                "좁은 화면과 넓은 화면에서 가로 스크롤과 줄바꿈 동작을 함께 점검하는 긴 문구입니다."
                    .to_string(),
                format!("{} ms", 120 + row),
                format!("{} ms", 80 + row),
                "정상 동작".to_string(),
                "확인".to_string(),
            ]
        })
        .collect();
    let input = json!({
        "version": 1,
        "title": "최대 크기 표 점검",
        "source": "6열 12행 상한 예시",
        "asOf": "2026-12-26T10:10:00+09:00",
        "table": { "columns": columns, "rows": rows }
    });
    render_compiled_input(&input.to_string(), "item-rep-004", 4, fx.theme)
}

fn unknown_fallback(fx: &mut FixtureCx) -> GalleryView {
    let fixture: Value = serde_json::from_str(UNKNOWN_FALLBACK_WIRE).expect("fallback wire");
    let items = fixture["items"].as_array().expect("items");
    let mut blocks = InlineGenUiBlock::list_from_item(&items[0]);
    blocks.extend(InlineGenUiBlock::list_from_item(&items[1]));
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
