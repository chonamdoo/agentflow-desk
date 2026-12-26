use chrono::DateTime;
use desk_protocol::{
    InlineGenUiBlock, ParsedInlineReportBlock, ParsedInlineReportEntry, ParsedReportComparisonItem,
    ParsedReportData, ParsedReportFallbackTable, ParsedReportKpiItem, ParsedReportProgressItem,
    ParsedReportTable, ReportFallbackReason, bar_bps_fraction, extract_inline_report_entries,
    format_report_value_unit, format_signed_delta, format_signed_delta_pct,
};
use gpui::{
    AnyElement, App, Div, FontWeight, InteractiveElement, IntoElement, ParentElement, Stateful,
    StatefulInteractiveElement, Styled, Window, div, px, relative, rgb, rgba,
};

use crate::genui_view::CoreInlineBlock;
use crate::theme::{MONO_FONT_FAMILY, ThemePalette, nara_layout, radius, space, type_scale};

pub fn extract_inline_report_entries_from_core(
    core_blocks: &[CoreInlineBlock],
) -> Vec<ParsedInlineReportEntry> {
    if core_blocks.is_empty() {
        return Vec::new();
    }
    let sources: Vec<InlineGenUiBlock> = core_blocks
        .iter()
        .map(|entry| entry.source().clone())
        .collect();
    extract_inline_report_entries(&sources)
}

pub const REPORT_BADGE_KO: &str = "보고서";
pub const REPORT_FALLBACK_NOTICE_KO: &str = "기본 표로 표시됨";
pub const REPORT_SOURCE_PREFIX_KO: &str = "출처";
pub const REPORT_TOGGLE_EXPAND_KO: &str = "펼치기";
pub const REPORT_TOGGLE_COLLAPSE_KO: &str = "접기";
pub const REPORT_EMPTY_VALUE_KO: &str = "—";

pub type ReportToggleHandler = Box<dyn Fn(&mut Window, &mut App) + 'static>;

fn entry_title(entry: &ParsedInlineReportEntry) -> &str {
    match entry {
        ParsedInlineReportEntry::Report(block) => block.title.as_str(),
        ParsedInlineReportEntry::FallbackTable(table) => table.title.as_str(),
    }
}

fn split_common_title_prefix(entries: &[ParsedInlineReportEntry]) -> (String, Option<String>) {
    let first_raw = entries
        .first()
        .map(entry_title)
        .map(str::trim)
        .unwrap_or("");
    if entries.len() <= 1 {
        let header = if first_raw.is_empty() {
            REPORT_BADGE_KO
        } else {
            first_raw
        };
        return (header.to_string(), None);
    }
    let prefixes: Vec<&str> = entries
        .iter()
        .filter_map(|entry| entry_title(entry).split_once(" — ").map(|(p, _)| p.trim()))
        .collect();
    if prefixes.len() >= 2
        && let Some(&candidate) = prefixes.first()
        && !candidate.is_empty()
        && prefixes.iter().all(|p| *p == candidate)
    {
        return (candidate.to_string(), Some(format!("{candidate} — ")));
    }
    let header = if first_raw.is_empty() {
        REPORT_BADGE_KO
    } else {
        first_raw
    };
    (header.to_string(), None)
}

fn section_heading_for(
    raw_title: &str,
    header_title: &str,
    common_prefix: Option<&str>,
    section_count: usize,
) -> Option<String> {
    let trimmed = raw_title.trim();
    if trimmed.is_empty() || section_count <= 1 {
        return None;
    }
    if let Some(prefix) = common_prefix
        && let Some(stripped) = trimmed.strip_prefix(prefix)
    {
        let sub = stripped.trim();
        return (!sub.is_empty()).then(|| sub.to_string());
    }
    if trimmed == header_title {
        return None;
    }
    Some(trimmed.to_string())
}

pub fn format_as_of_display(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Ok(parsed) = DateTime::parse_from_rfc3339(trimmed) {
        let formatted = parsed.format("%Y-%m-%d %H:%M").to_string();
        if formatted != trimmed {
            return format!("{formatted} ({trimmed})");
        }
    }
    trimmed.to_string()
}

pub fn render_inline_report_group(
    item_ix: usize,
    entries: &[ParsedInlineReportEntry],
    palette: &ThemePalette,
    expanded: bool,
    on_toggle: Option<ReportToggleHandler>,
) -> Div {
    let section_count = entries.len();
    let (header_title, common_prefix) = split_common_title_prefix(entries);

    let mut header_left = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(space::S2U))
        .flex_1()
        .min_w(px(space::S9U))
        .child(render_neutral_badge(REPORT_BADGE_KO, palette))
        .child(
            div()
                .flex_1()
                .min_w(px(space::S9U))
                .text_size(px(type_scale::UI))
                .line_height(px(type_scale::LH_UI))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg))
                .child(header_title.clone()),
        );

    if section_count > 1 {
        header_left = header_left.child(
            div()
                .flex_shrink_0()
                .font_family(MONO_FONT_FAMILY)
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg3))
                .whitespace_nowrap()
                .child(format!("{section_count}개 섹션")),
        );
    }

    let mut header = div()
        .w_full()
        .flex()
        .items_center()
        .justify_between()
        .gap(px(space::S2U))
        .child(header_left);

    if let Some(toggle) = on_toggle {
        let toggle_label = if expanded {
            REPORT_TOGGLE_COLLAPSE_KO
        } else {
            REPORT_TOGGLE_EXPAND_KO
        };
        header = header.child(
            div()
                .id(("inline-report-toggle", item_ix))
                .flex_shrink_0()
                .cursor_pointer()
                .px(px(space::S2U))
                .py(px(space::S1U))
                .rounded(px(radius::SM))
                .bg(rgb(palette.s2))
                .border_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(palette.fg2))
                .whitespace_nowrap()
                .on_click(move |_ev, window, cx| toggle(window, cx))
                .child(toggle_label),
        );
    } else if section_count > 1 {
        header = header.child(
            div()
                .flex_shrink_0()
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .whitespace_nowrap()
                .child(if expanded {
                    REPORT_TOGGLE_COLLAPSE_KO
                } else {
                    REPORT_TOGGLE_EXPAND_KO
                }),
        );
    }

    let mut card = div()
        .w_full()
        .max_w_full()
        .flex()
        .flex_col()
        .gap(px(space::S3U))
        .p(px(space::S3_5U))
        .rounded(px(radius::LG))
        .bg(rgb(palette.s1))
        .border_1()
        .border_color(rgba(palette.line))
        .child(header);

    if !expanded {
        return card;
    }

    let mut sections = div().w_full().flex().flex_col().gap(px(space::S3U));

    for (entry_ix, entry) in entries.iter().enumerate() {
        let heading = section_heading_for(
            entry_title(entry),
            &header_title,
            common_prefix.as_deref(),
            section_count,
        );
        let section_el = match entry {
            ParsedInlineReportEntry::Report(block) => {
                render_report_section(item_ix * 16 + entry_ix, block, heading.as_deref(), palette)
            }
            ParsedInlineReportEntry::FallbackTable(table) => {
                render_fallback_section(item_ix * 16 + entry_ix, table, heading.as_deref(), palette)
            }
        };
        sections = sections.child(section_el);
    }

    card = card.child(sections);

    if let Some((source, as_of)) = first_report_meta(entries) {
        let footer_text = match as_of {
            Some(ts) => format!(
                "{REPORT_SOURCE_PREFIX_KO}: {source} · {}",
                format_as_of_display(ts)
            ),
            None => format!("{REPORT_SOURCE_PREFIX_KO}: {source}"),
        };
        card = card.child(
            div()
                .w_full()
                .pt(px(space::S2U))
                .border_t_1()
                .border_color(rgba(palette.line))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .text_color(rgb(palette.fg4))
                .child(footer_text),
        );
    }

    card
}

fn first_report_meta(entries: &[ParsedInlineReportEntry]) -> Option<(&str, Option<&str>)> {
    entries.iter().find_map(|entry| match entry {
        ParsedInlineReportEntry::Report(block) => {
            Some((block.source.as_str(), block.as_of.as_deref()))
        }
        ParsedInlineReportEntry::FallbackTable(_) => None,
    })
}

fn render_neutral_badge(label: &str, palette: &ThemePalette) -> Div {
    div()
        .flex_shrink_0()
        .px(px(space::S2U))
        .py(px(space::S0_5U))
        .rounded(px(radius::SM))
        .bg(rgb(palette.s2))
        .border_1()
        .border_color(rgba(palette.line))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::MEDIUM)
        .text_color(rgb(palette.fg2))
        .whitespace_nowrap()
        .child(label.to_string())
}

fn render_section_heading(title: &str, palette: &ThemePalette) -> Div {
    div()
        .flex_1()
        .min_w(px(space::S9U))
        .text_size(px(type_scale::XS2))
        .line_height(px(type_scale::LH_XS2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(palette.fg2))
        .child(title.to_string())
}

fn render_report_section(
    section_id: usize,
    block: &ParsedInlineReportBlock,
    heading: Option<&str>,
    palette: &ThemePalette,
) -> Div {
    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.surface_sunk))
        .border_1()
        .border_color(rgba(palette.line));

    if let Some(title) = heading {
        section = section.child(
            div()
                .w_full()
                .flex()
                .child(render_section_heading(title, palette)),
        );
    }

    let body: AnyElement = match &block.data {
        ParsedReportData::Kpi { items } => render_kpi_grid(items, palette).into_any_element(),
        ParsedReportData::Comparison { unit, items } => {
            render_comparison_bars(unit, items, palette).into_any_element()
        }
        ParsedReportData::Progress { items } => {
            render_progress_bars(items, palette).into_any_element()
        }
        ParsedReportData::Table => match block.table.as_ref() {
            Some(table) => render_table_view(section_id, table, palette).into_any_element(),
            None => div()
                .text_size(px(type_scale::XS2))
                .text_color(rgb(palette.fg4))
                .child(REPORT_EMPTY_VALUE_KO)
                .into_any_element(),
        },
    };

    section.child(body)
}

fn render_fallback_section(
    section_id: usize,
    table: &ParsedReportFallbackTable,
    heading: Option<&str>,
    palette: &ThemePalette,
) -> Div {
    let reason_label = match table.reason {
        ReportFallbackReason::UnknownPresentation => {
            format!("{REPORT_FALLBACK_NOTICE_KO} · {}", table.presentation)
        }
        ReportFallbackReason::UnknownRole | ReportFallbackReason::InvalidReport => {
            REPORT_FALLBACK_NOTICE_KO.to_string()
        }
    };

    let mut section = div()
        .w_full()
        .flex()
        .flex_col()
        .gap(px(space::S2U))
        .p(px(space::S3U))
        .rounded(px(radius::MD))
        .bg(rgb(palette.surface_sunk))
        .border_1()
        .border_color(rgba(palette.line));

    let mut head = div()
        .w_full()
        .flex()
        .flex_wrap()
        .items_center()
        .justify_between()
        .gap(px(space::S2U));
    if let Some(title) = heading {
        head = head.child(render_section_heading(title, palette));
    }
    head = head.child(render_neutral_badge(&reason_label, palette));
    section = section.child(head);

    let view = ParsedReportTable {
        title: table.title.clone(),
        columns: table.columns.clone(),
        rows: table.rows.clone(),
    };
    section.child(render_table_view(section_id, &view, palette))
}

fn render_kpi_grid(items: &[ParsedReportKpiItem], palette: &ThemePalette) -> Div {
    let mut grid = div().w_full().flex().flex_wrap().gap(px(space::S2_5U));

    for item in items {
        let value_text = format_report_value_unit(item.value, &item.unit);
        let mut tile = div()
            .flex_1()
            .min_w(px(space::S9U + space::S8U))
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .p(px(space::S2_5U))
            .rounded(px(radius::MD))
            .bg(rgb(palette.s1))
            .border_1()
            .border_color(rgba(palette.line))
            .child(
                div()
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(palette.fg3))
                    .child(item.label.clone()),
            )
            .child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::TITLE))
                    .line_height(px(type_scale::LH_TITLE))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(palette.fg))
                    .child(value_text),
            );

        if let Some(baseline) = item.baseline {
            let mut parts = vec![format!(
                "기준 {}",
                format_report_value_unit(baseline, &item.unit)
            )];
            if let Some(delta) = item.delta {
                parts.push(format_signed_delta(delta, &item.unit));
            }
            if let Some(delta_pct) = item.delta_pct {
                parts.push(format_signed_delta_pct(delta_pct));
            }
            tile = tile.child(
                div()
                    .font_family(MONO_FONT_FAMILY)
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg2))
                    .child(parts.join(" · ")),
            );
        }

        grid = grid.child(tile);
    }

    grid
}

fn render_comparison_bars(
    unit: &str,
    items: &[ParsedReportComparisonItem],
    palette: &ThemePalette,
) -> Div {
    let mut list = div().w_full().flex().flex_col().gap(px(space::S2_5U));

    for item in items {
        let ratio = bar_bps_fraction(item.bar_bps);
        let value_text = format_report_value_unit(item.value, unit);
        let row = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(space::S9U))
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg))
                            .child(item.label.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .child(value_text),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(nara_layout::PROGRESS_BAR_HEIGHT_PX))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s2))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.fg)),
                    ),
            );
        list = list.child(row);
    }

    list
}

fn render_progress_bars(items: &[ParsedReportProgressItem], palette: &ThemePalette) -> Div {
    let mut list = div().w_full().flex().flex_col().gap(px(space::S2_5U));

    for item in items {
        let ratio = bar_bps_fraction(item.bar_bps);
        let row = div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(space::S1U))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_wrap()
                    .items_center()
                    .justify_between()
                    .gap(px(space::S2U))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(space::S9U))
                            .text_size(px(type_scale::UI))
                            .line_height(px(type_scale::LH_UI))
                            .text_color(rgb(palette.fg))
                            .child(item.label.clone()),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_family(MONO_FONT_FAMILY)
                            .text_size(px(type_scale::XS2))
                            .line_height(px(type_scale::LH_XS2))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(rgb(palette.fg2))
                            .whitespace_nowrap()
                            .child(item.display.clone()),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .h(px(nara_layout::PROGRESS_BAR_HEIGHT_PX))
                    .rounded(px(radius::PILL))
                    .bg(rgb(palette.s2))
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(relative(ratio))
                            .rounded(px(radius::PILL))
                            .bg(rgb(palette.fg2)),
                    ),
            );
        list = list.child(row);
    }

    list
}

fn render_table_view(
    section_id: usize,
    table: &ParsedReportTable,
    palette: &ThemePalette,
) -> Stateful<Div> {
    let min_table_w = table.columns.len() as f32 * space::S9U;
    let mut header_row = div()
        .w_full()
        .flex()
        .items_center()
        .bg(rgb(palette.s2))
        .border_b_1()
        .border_color(rgba(palette.line));

    for col in &table.columns {
        header_row = header_row.child(
            div()
                .flex_1()
                .min_w(px(space::S9U))
                .px(px(space::S2_5U))
                .py(px(space::S1_5U))
                .text_size(px(type_scale::XS2))
                .line_height(px(type_scale::LH_XS2))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(palette.fg2))
                .child(col.clone()),
        );
    }

    let mut inner = div()
        .w_full()
        .min_w(px(min_table_w))
        .flex()
        .flex_col()
        .child(header_row);

    for (row_ix, row) in table.rows.iter().enumerate() {
        let mut row_el = div().w_full().flex().items_start();
        if row_ix > 0 {
            row_el = row_el.border_t_1().border_color(rgba(palette.line));
        }
        for cell in row {
            row_el = row_el.child(
                div()
                    .flex_1()
                    .min_w(px(space::S9U))
                    .px(px(space::S2_5U))
                    .py(px(space::S2U))
                    .text_size(px(type_scale::XS2))
                    .line_height(px(type_scale::LH_XS2))
                    .text_color(rgb(palette.fg))
                    .child(cell.clone()),
            );
        }
        inner = inner.child(row_el);
    }

    div()
        .id(("inline-report-table-scroll", section_id))
        .w_full()
        .overflow_x_scroll()
        .rounded(px(radius::SM))
        .border_1()
        .border_color(rgba(palette.line))
        .bg(rgb(palette.s1))
        .child(inner)
}

#[cfg(test)]
mod tests {
    use desk_protocol::{INLINE_REPORT_PRESENTATION, InlineGenUiBlock};
    use serde_json::{Value, json};

    use super::*;
    use crate::theme::{DARK_PALETTE, LIGHT_PALETTE};

    fn fixture_blocks(name: &str) -> Vec<CoreInlineBlock> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../design/fixtures/inline-reports/v1")
            .join(name);
        let raw = std::fs::read_to_string(&path).expect("read fixture");
        let value: Value = serde_json::from_str(&raw).expect("parse fixture");
        let item_id = value["wire"]["id"].as_str().unwrap_or("item-rep");
        InlineGenUiBlock::list_from_item(&value["wire"])
            .into_iter()
            .map(|entry| CoreInlineBlock::resolve(item_id, &entry))
            .collect()
    }

    #[test]
    fn inline_report_extracts_all_roles_and_renders_both_themes() {
        let core = fixture_blocks("01-complete-report.json");
        let entries = extract_inline_report_entries_from_core(&core);
        assert_eq!(entries.len(), 4);

        for palette in [&DARK_PALETTE, &LIGHT_PALETTE] {
            let _expanded = render_inline_report_group(0, &entries, palette, true, None);
            let _collapsed = render_inline_report_group(0, &entries, palette, false, None);
        }
    }

    #[test]
    fn inline_report_respects_decision_card_precedence() {
        let mut core = fixture_blocks("01-complete-report.json");
        core.push(CoreInlineBlock::resolve(
            "item-rep-001",
            &InlineGenUiBlock {
                block_id: "item-rep-001:9".to_string(),
                fence_index: 9,
                presentation: None,
                block: json!({
                    "kind": "choice_list",
                    "title": "선택",
                    "content": { "options": [{ "id": "a", "title": "A" }] }
                }),
                a2ui: None,
            },
        ));
        assert!(extract_inline_report_entries_from_core(&core).is_empty());
    }

    #[test]
    fn inline_report_fallback_handles_unknown_version_and_role() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../design/fixtures/inline-reports/v1/09-unknown-version.json");
        let raw = std::fs::read_to_string(&path).expect("read fixture 09");
        let value: Value = serde_json::from_str(&raw).expect("parse fixture 09");
        for case in value["cases"].as_array().expect("cases") {
            let item_id = case["wire"]["id"].as_str().unwrap_or("item-rep-009");
            let core: Vec<CoreInlineBlock> = InlineGenUiBlock::list_from_item(&case["wire"])
                .into_iter()
                .map(|entry| CoreInlineBlock::resolve(item_id, &entry))
                .collect();
            let entries = extract_inline_report_entries_from_core(&core);
            assert_eq!(entries.len(), 1);
            assert!(matches!(
                entries[0],
                ParsedInlineReportEntry::FallbackTable(_)
            ));
            let _el = render_inline_report_group(1, &entries, &DARK_PALETTE, true, None);
        }
    }

    #[test]
    fn inline_report_rejects_malicious_block_without_panic() {
        let core = vec![CoreInlineBlock::resolve(
            "item-bad",
            &InlineGenUiBlock {
                block_id: "item-bad:0".to_string(),
                fence_index: 0,
                presentation: Some(INLINE_REPORT_PRESENTATION.to_string()),
                block: json!({
                    "kind": "table",
                    "title": "<script>alert(1)</script>",
                    "columns": ["a"],
                    "rows": [["javascript:void(0)"]]
                }),
                a2ui: None,
            },
        )];
        assert!(extract_inline_report_entries_from_core(&core).is_empty());
    }

    #[test]
    fn multi_section_prefix_dedup_and_as_of_format_preserve_raw() {
        let core = fixture_blocks("01-complete-report.json");
        let entries = extract_inline_report_entries_from_core(&core);
        let (header, prefix) = split_common_title_prefix(&entries);
        assert_eq!(header, "성능 개선 중간보고");
        assert_eq!(prefix.as_deref(), Some("성능 개선 중간보고 — "));
        assert_eq!(
            section_heading_for(
                "성능 개선 중간보고 — 핵심 수치",
                &header,
                prefix.as_deref(),
                entries.len()
            ),
            Some("핵심 수치".to_string())
        );
        assert_eq!(
            format_as_of_display("2026-12-26T10:00:00+09:00"),
            "2026-12-26 10:00 (2026-12-26T10:00:00+09:00)"
        );
        assert_eq!(format_as_of_display("not-a-timestamp"), "not-a-timestamp");
    }
}
