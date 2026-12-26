use std::collections::HashSet;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use af_protocol::inline_report::{
    INLINE_REPORT_MAX_AS_OF_CHARS, INLINE_REPORT_MAX_CELL_CHARS, INLINE_REPORT_MAX_COLUMN_CHARS,
    INLINE_REPORT_MAX_COMPARISON_ITEMS, INLINE_REPORT_MAX_COMPILED_BYTES,
    INLINE_REPORT_MAX_COMPONENTS, INLINE_REPORT_MAX_INPUT_BYTES, INLINE_REPORT_MAX_KPIS,
    INLINE_REPORT_MAX_LABEL_CHARS, INLINE_REPORT_MAX_NUMBER, INLINE_REPORT_MAX_PROGRESS_ITEMS,
    INLINE_REPORT_MAX_PROGRESS_VALUE, INLINE_REPORT_MAX_SOURCE_CHARS,
    INLINE_REPORT_MAX_TABLE_COLUMNS, INLINE_REPORT_MAX_TABLE_ROWS, INLINE_REPORT_MAX_TITLE_CHARS,
    INLINE_REPORT_MAX_UNIT_CHARS, INLINE_REPORT_MIN_COMPARISON_ITEMS, INLINE_REPORT_PRESENTATION,
    INLINE_REPORT_PRESENTATION_PREFIX, INLINE_REPORT_SCHEMA, INLINE_REPORT_VERSION,
    InlineReportError, InlineReportErrorCode, InlineReportRole, compile_inline_report_json,
    compile_inline_report_value, has_inline_report_secret, inline_report_compact_json_bytes,
    is_inline_report_family, is_inline_report_presentation,
};

use crate::inline_genui::InlineGenUiBlock;

pub const MAX_GENUI_BLOCKS_PER_MESSAGE: usize = 8;
pub const MAX_GENUI_BLOCKS_TOTAL_BYTES: usize = 256 * 1024;
pub const REPORT_BAR_BPS_MAX: u32 = 10_000;
const REPORT_A2UI_VERSION: &str = "1.0";
const REPORT_CATALOG_ID: &str = "agentflow.a2ui.v1";
const REPORT_ALLOWED_COMPONENTS: [&str; 5] = ["Card", "Column", "Row", "Text", "Divider"];
const FORBIDDEN_TRUST_KEYS: [&str; 22] = [
    "surfacetrust",
    "surface_trust",
    "trustlevel",
    "trust_level",
    "approvalid",
    "approval_id",
    "approvaltoken",
    "approval_token",
    "action",
    "actions",
    "status",
    "event",
    "events",
    "submit",
    "callback",
    "onclick",
    "on_click",
    "verified",
    "serververified",
    "server_verified",
    "readytomerge",
    "ready_to_merge",
];
const FORBIDDEN_URI_PATTERNS: [&str; 11] = [
    "javascript:",
    "vbscript:",
    "data:text/html",
    "data:application/javascript",
    "data:image/",
    "http://",
    "https://",
    "file://",
    "ftp://",
    "ws://",
    "wss://",
];
const FORBIDDEN_MARKUP_PATTERNS: [&str; 6] =
    ["<script", "</script", "<svg", "<iframe", "<img", "<object"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReportFallbackReason {
    UnknownPresentation,
    UnknownRole,
    InvalidReport,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReportKpiItem {
    pub label: String,
    pub value: f64,
    pub unit: String,
    pub baseline: Option<f64>,
    pub delta: Option<f64>,
    pub delta_pct: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReportComparisonItem {
    pub label: String,
    pub value: f64,
    pub bar_bps: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReportProgressItem {
    pub label: String,
    pub current: u64,
    pub total: u64,
    pub bar_bps: u32,
    pub display: String,
    pub is_complete: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReportTable {
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "role", rename_all = "lowercase")]
pub enum ParsedReportData {
    Kpi {
        items: Vec<ParsedReportKpiItem>,
    },
    Comparison {
        unit: String,
        items: Vec<ParsedReportComparisonItem>,
    },
    Progress {
        items: Vec<ParsedReportProgressItem>,
    },
    Table,
}

impl ParsedReportData {
    pub fn role(&self) -> InlineReportRole {
        match self {
            Self::Kpi { .. } => InlineReportRole::Kpi,
            Self::Comparison { .. } => InlineReportRole::Comparison,
            Self::Progress { .. } => InlineReportRole::Progress,
            Self::Table => InlineReportRole::Table,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedInlineReportBlock {
    pub block_id: String,
    pub fence_index: usize,
    pub title: String,
    pub source: String,
    pub as_of: Option<String>,
    pub data: ParsedReportData,
    pub table: Option<ParsedReportTable>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ParsedReportFallbackTable {
    pub block_id: String,
    pub fence_index: usize,
    pub presentation: String,
    pub title: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<String>>,
    pub reason: ReportFallbackReason,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParsedInlineReportEntry {
    Report(ParsedInlineReportBlock),
    FallbackTable(ParsedReportFallbackTable),
}

impl ParsedInlineReportEntry {
    pub fn block_id(&self) -> &str {
        match self {
            Self::Report(block) => &block.block_id,
            Self::FallbackTable(table) => &table.block_id,
        }
    }

    pub fn fence_index(&self) -> usize {
        match self {
            Self::Report(block) => block.fence_index,
            Self::FallbackTable(table) => table.fence_index,
        }
    }
}

pub fn is_inline_report_entry(entry: &InlineGenUiBlock) -> bool {
    entry
        .presentation
        .as_deref()
        .is_some_and(is_inline_report_family)
}

pub fn is_decision_inline_block(entry: &InlineGenUiBlock) -> bool {
    if is_inline_report_entry(entry) {
        return false;
    }
    entry
        .block
        .get("kind")
        .and_then(Value::as_str)
        .is_some_and(|kind| {
            let lower = kind.trim().to_ascii_lowercase();
            matches!(lower.as_str(), "choice_list" | "form" | "toggle_group")
        })
}

pub fn message_has_decision_inline_block(entries: &[InlineGenUiBlock]) -> bool {
    entries.iter().any(is_decision_inline_block)
}

pub fn format_report_number(value: f64) -> String {
    if !value.is_finite() || value == 0.0 {
        return "0".to_string();
    }
    if value.fract() == 0.0 && value.abs() <= INLINE_REPORT_MAX_NUMBER {
        return format!("{:.0}", value);
    }
    let text = format!("{value}");
    text.strip_suffix(".0").unwrap_or(&text).to_string()
}

pub fn format_report_value_unit(value: f64, unit: &str) -> String {
    let trimmed = unit.trim();
    if trimmed.is_empty() {
        format_report_number(value)
    } else {
        format!("{} {trimmed}", format_report_number(value))
    }
}

pub fn format_signed_delta(delta: f64, unit: &str) -> String {
    let sign = if delta > 0.0 { "+" } else { "" };
    format!("{sign}{}", format_report_value_unit(delta, unit))
}

pub fn format_signed_delta_pct(delta_pct: f64) -> String {
    if !delta_pct.is_finite() {
        return "—".to_string();
    }
    if delta_pct == 0.0 {
        return "0.0%".to_string();
    }
    if delta_pct > 0.0 {
        format!("+{delta_pct:.1}%")
    } else {
        format!("{delta_pct:.1}%")
    }
}

pub fn clamp_bar_bps(bar_bps: u32) -> u32 {
    bar_bps.min(REPORT_BAR_BPS_MAX)
}

pub fn bar_bps_fraction(bar_bps: u32) -> f32 {
    clamp_bar_bps(bar_bps) as f32 / REPORT_BAR_BPS_MAX as f32
}

pub fn compute_progress_bar_bps(current: u64, total: u64) -> Option<u32> {
    if total == 0 || total > INLINE_REPORT_MAX_PROGRESS_VALUE || current > total {
        return None;
    }
    if current == total {
        return Some(REPORT_BAR_BPS_MAX);
    }
    let scaled = (u128::from(current) * u128::from(REPORT_BAR_BPS_MAX)) / u128::from(total);
    let capped = scaled.min(u128::from(REPORT_BAR_BPS_MAX - 1)) as u32;
    Some(capped)
}

pub fn format_progress_percent(bar_bps: u32) -> String {
    let clamped = clamp_bar_bps(bar_bps);
    let whole = clamped / 100;
    let frac = clamped % 100;
    if frac == 0 {
        return format!("{whole}%");
    }
    let frac_text = format!("{frac:02}");
    let trimmed = frac_text.trim_end_matches('0');
    format!("{whole}.{trimmed}%")
}

pub fn compute_comparison_bar_bps(value: f64, max_value: f64) -> u32 {
    if !value.is_finite() || !max_value.is_finite() || max_value <= 0.0 || value <= 0.0 {
        return 0;
    }
    ((value * f64::from(REPORT_BAR_BPS_MAX)) / max_value + 0.5)
        .floor()
        .clamp(0.0, f64::from(REPORT_BAR_BPS_MAX)) as u32
}

pub fn extract_inline_report_entries(entries: &[InlineGenUiBlock]) -> Vec<ParsedInlineReportEntry> {
    if entries.is_empty() || message_has_decision_inline_block(entries) {
        return Vec::new();
    }
    let total_bytes: usize = entries
        .iter()
        .filter_map(|entry| serde_json::to_vec(entry).ok())
        .map(|bytes| bytes.len())
        .sum();
    if entries.len() > MAX_GENUI_BLOCKS_PER_MESSAGE || total_bytes > MAX_GENUI_BLOCKS_TOTAL_BYTES {
        return Vec::new();
    }
    let mut seen_keys = HashSet::new();
    let mut out = Vec::new();
    for entry in entries {
        if !is_inline_report_entry(entry) {
            continue;
        }
        let dedup_key = (entry.fence_index, entry.block_id.clone());
        if !seen_keys.insert(dedup_key) {
            continue;
        }
        if let Some(parsed) = parse_inline_report_entry(entry) {
            out.push(parsed);
        }
    }
    out
}

pub fn parse_inline_report_entry(entry: &InlineGenUiBlock) -> Option<ParsedInlineReportEntry> {
    let presentation = entry.presentation.as_deref()?;
    if !is_inline_report_family(presentation) {
        return None;
    }
    let encoded_bytes = serde_json::to_vec(entry).ok()?.len();
    if encoded_bytes > INLINE_REPORT_MAX_COMPILED_BYTES {
        return None;
    }
    if has_forbidden_trust_keys(&entry.block) {
        return None;
    }
    if !is_inline_report_presentation(presentation) {
        return parse_fallback_table(
            entry,
            presentation,
            ReportFallbackReason::UnknownPresentation,
        );
    }
    let Some(a2ui) = entry.a2ui.as_ref() else {
        return parse_fallback_table(entry, presentation, ReportFallbackReason::InvalidReport);
    };
    if !validate_report_a2ui_envelope(a2ui) {
        return None;
    }
    let Some(report_obj) = a2ui.pointer("/dataModel/report").and_then(Value::as_object) else {
        return parse_fallback_table(entry, presentation, ReportFallbackReason::InvalidReport);
    };
    if has_forbidden_trust_keys_in_object(report_obj) {
        return None;
    }
    let Some(role_raw) = report_obj.get("role").and_then(Value::as_str) else {
        return parse_fallback_table(entry, presentation, ReportFallbackReason::InvalidReport);
    };
    let Some(role) = InlineReportRole::from_role_str(role_raw) else {
        return parse_fallback_table(entry, presentation, ReportFallbackReason::UnknownRole);
    };
    let strict_table = parse_strict_table(&entry.block);
    let title = entry
        .block
        .get("title")
        .and_then(Value::as_str)
        .or_else(|| a2ui.pointer("/dataModel/title").and_then(Value::as_str))
        .unwrap_or("")
        .trim()
        .to_string();
    if !is_safe_plain_text(&title) {
        return None;
    }
    let Some((source, as_of)) = parse_report_meta(report_obj) else {
        return parse_fallback_table(entry, presentation, ReportFallbackReason::InvalidReport);
    };
    let Some(data) = parse_report_role_data(role, report_obj) else {
        return parse_fallback_table(entry, presentation, ReportFallbackReason::InvalidReport);
    };
    Some(ParsedInlineReportEntry::Report(ParsedInlineReportBlock {
        block_id: entry.block_id.clone(),
        fence_index: entry.fence_index,
        title,
        source,
        as_of,
        data,
        table: strict_table,
    }))
}

fn validate_report_a2ui_envelope(a2ui: &Value) -> bool {
    let Some(obj) = a2ui.as_object() else {
        return false;
    };
    if obj.get("version").and_then(Value::as_str) != Some(REPORT_A2UI_VERSION) {
        return false;
    }
    if obj.get("catalogId").and_then(Value::as_str) != Some(REPORT_CATALOG_ID) {
        return false;
    }
    let Some(root) = obj.get("root").and_then(Value::as_str) else {
        return false;
    };
    if root.trim().is_empty() {
        return false;
    }
    let Some(components) = obj.get("components").and_then(Value::as_array) else {
        return false;
    };
    if components.is_empty() || components.len() > INLINE_REPORT_MAX_COMPONENTS {
        return false;
    }
    let mut has_root = false;
    for comp in components {
        let Some(comp_obj) = comp.as_object() else {
            return false;
        };
        if has_forbidden_trust_keys_in_object(comp_obj) {
            return false;
        }
        let Some(comp_name) = comp_obj.get("component").and_then(Value::as_str) else {
            return false;
        };
        if !REPORT_ALLOWED_COMPONENTS.contains(&comp_name) {
            return false;
        }
        if comp_obj.get("id").and_then(Value::as_str) == Some(root) {
            has_root = true;
        }
    }
    has_root
}

fn parse_report_meta(
    report_obj: &serde_json::Map<String, Value>,
) -> Option<(String, Option<String>)> {
    let source = report_obj.get("source")?.as_str()?.trim();
    if source.is_empty()
        || source.chars().count() > INLINE_REPORT_MAX_SOURCE_CHARS
        || !is_safe_plain_text(source)
    {
        return None;
    }
    let as_of = match report_obj.get("asOf") {
        None => None,
        Some(Value::String(raw)) => {
            let trimmed = raw.trim();
            if trimmed.is_empty()
                || trimmed.chars().count() > INLINE_REPORT_MAX_AS_OF_CHARS
                || !is_safe_plain_text(trimmed)
            {
                return None;
            }
            Some(trimmed.to_string())
        }
        Some(_) => return None,
    };
    Some((source.to_string(), as_of))
}

fn ensure_allowed_keys(obj: &serde_json::Map<String, Value>, allowed: &[&str]) -> bool {
    obj.keys().all(|key| allowed.contains(&key.as_str()))
}

fn parse_finite_number(value: &Value) -> Option<f64> {
    let num = value.as_f64()?;
    if !num.is_finite() || num.abs() > INLINE_REPORT_MAX_NUMBER {
        return None;
    }
    Some(if num == 0.0 { 0.0 } else { num })
}

fn parse_bar_bps(value: &Value) -> Option<u32> {
    let num = value.as_u64()?;
    let bps = u32::try_from(num).ok()?;
    (bps <= REPORT_BAR_BPS_MAX).then_some(bps)
}

fn parse_report_role_data(
    role: InlineReportRole,
    report_obj: &serde_json::Map<String, Value>,
) -> Option<ParsedReportData> {
    match role {
        InlineReportRole::Kpi => {
            if !ensure_allowed_keys(report_obj, &["role", "source", "asOf", "items"]) {
                return None;
            }
            let raw_items = report_obj.get("items")?.as_array()?;
            if raw_items.is_empty() || raw_items.len() > INLINE_REPORT_MAX_KPIS {
                return None;
            }
            let mut items = Vec::with_capacity(raw_items.len());
            for raw in raw_items {
                let obj = raw.as_object()?;
                if !ensure_allowed_keys(
                    obj,
                    &["label", "value", "unit", "baseline", "delta", "deltaPct"],
                ) {
                    return None;
                }
                let label = obj.get("label")?.as_str()?.trim();
                let unit = obj.get("unit")?.as_str()?.trim();
                if label.is_empty()
                    || label.chars().count() > INLINE_REPORT_MAX_LABEL_CHARS
                    || unit.is_empty()
                    || unit.chars().count() > INLINE_REPORT_MAX_UNIT_CHARS
                    || !is_safe_plain_text(label)
                    || !is_safe_plain_text(unit)
                {
                    return None;
                }
                let value = parse_finite_number(obj.get("value")?)?;
                let baseline = match obj.get("baseline") {
                    None => None,
                    Some(v) => Some(parse_finite_number(v)?),
                };
                let delta = match obj.get("delta") {
                    None => None,
                    Some(v) => Some(parse_finite_number(v)?),
                };
                let delta_pct = match obj.get("deltaPct") {
                    None => None,
                    Some(v) => {
                        let parsed = v.as_f64()?;
                        if !parsed.is_finite() {
                            return None;
                        }
                        Some(if parsed == 0.0 { 0.0 } else { parsed })
                    }
                };
                if baseline.is_none() && (delta.is_some() || delta_pct.is_some()) {
                    return None;
                }
                if baseline.is_some_and(|b| b <= 0.0) && delta_pct.is_some() {
                    return None;
                }
                items.push(ParsedReportKpiItem {
                    label: label.to_string(),
                    value,
                    unit: unit.to_string(),
                    baseline,
                    delta,
                    delta_pct,
                });
            }
            Some(ParsedReportData::Kpi { items })
        }
        InlineReportRole::Comparison => {
            if !ensure_allowed_keys(
                report_obj,
                &["role", "source", "asOf", "unit", "barBps", "items"],
            ) {
                return None;
            }
            let unit = report_obj.get("unit")?.as_str()?.trim();
            if unit.is_empty()
                || unit.chars().count() > INLINE_REPORT_MAX_UNIT_CHARS
                || !is_safe_plain_text(unit)
            {
                return None;
            }
            let raw_bar_bps = report_obj.get("barBps")?.as_array()?;
            let raw_items = report_obj.get("items")?.as_array()?;
            if raw_items.len() < INLINE_REPORT_MIN_COMPARISON_ITEMS
                || raw_items.len() > INLINE_REPORT_MAX_COMPARISON_ITEMS
                || raw_bar_bps.len() != raw_items.len()
            {
                return None;
            }
            let mut parsed_items = Vec::with_capacity(raw_items.len());
            let mut seen_labels = HashSet::new();
            let mut max_value = 0.0_f64;
            for (raw_item, raw_bps) in raw_items.iter().zip(raw_bar_bps.iter()) {
                let obj = raw_item.as_object()?;
                if !ensure_allowed_keys(obj, &["label", "value", "barBps"]) {
                    return None;
                }
                let label = obj.get("label")?.as_str()?.trim();
                if label.is_empty()
                    || label.chars().count() > INLINE_REPORT_MAX_LABEL_CHARS
                    || !is_safe_plain_text(label)
                    || !seen_labels.insert(label.to_string())
                {
                    return None;
                }
                let value = parse_finite_number(obj.get("value")?)?;
                if value < 0.0 {
                    return None;
                }
                let top_bps = parse_bar_bps(raw_bps)?;
                let item_bps = parse_bar_bps(obj.get("barBps")?)?;
                if top_bps != item_bps {
                    return None;
                }
                if value > max_value {
                    max_value = value;
                }
                parsed_items.push(ParsedReportComparisonItem {
                    label: label.to_string(),
                    value,
                    bar_bps: item_bps,
                });
            }
            for item in &parsed_items {
                let expected = compute_comparison_bar_bps(item.value, max_value);
                if item.bar_bps.abs_diff(expected) > 1 {
                    return None;
                }
            }
            Some(ParsedReportData::Comparison {
                unit: unit.to_string(),
                items: parsed_items,
            })
        }
        InlineReportRole::Progress => {
            if !ensure_allowed_keys(report_obj, &["role", "source", "asOf", "barBps", "items"]) {
                return None;
            }
            let raw_bar_bps = report_obj.get("barBps")?.as_array()?;
            let raw_items = report_obj.get("items")?.as_array()?;
            if raw_items.is_empty()
                || raw_items.len() > INLINE_REPORT_MAX_PROGRESS_ITEMS
                || raw_bar_bps.len() != raw_items.len()
            {
                return None;
            }
            let mut items = Vec::with_capacity(raw_items.len());
            for (raw_item, raw_bps) in raw_items.iter().zip(raw_bar_bps.iter()) {
                let obj = raw_item.as_object()?;
                if !ensure_allowed_keys(
                    obj,
                    &[
                        "label",
                        "current",
                        "total",
                        "barBps",
                        "display",
                        "isComplete",
                    ],
                ) {
                    return None;
                }
                let label = obj.get("label")?.as_str()?.trim();
                let display = obj.get("display")?.as_str()?.trim();
                if label.is_empty()
                    || label.chars().count() > INLINE_REPORT_MAX_LABEL_CHARS
                    || display.is_empty()
                    || display.chars().count() > 80
                    || !is_safe_plain_text(label)
                    || !is_safe_plain_text(display)
                {
                    return None;
                }
                let current = obj.get("current")?.as_u64()?;
                let total = obj.get("total")?.as_u64()?;
                let expected_bps = compute_progress_bar_bps(current, total)?;
                let top_bps = parse_bar_bps(raw_bps)?;
                let item_bps = parse_bar_bps(obj.get("barBps")?)?;
                if top_bps != item_bps || item_bps != expected_bps {
                    return None;
                }
                let is_complete = obj.get("isComplete")?.as_bool()?;
                let expected_complete = current == total;
                if is_complete != expected_complete {
                    return None;
                }
                let expected_display = format!(
                    "{current}/{total} · {}",
                    format_progress_percent(expected_bps)
                );
                if display != expected_display {
                    return None;
                }
                items.push(ParsedReportProgressItem {
                    label: label.to_string(),
                    current,
                    total,
                    bar_bps: item_bps,
                    display: display.to_string(),
                    is_complete,
                });
            }
            Some(ParsedReportData::Progress { items })
        }
        InlineReportRole::Table => {
            if !ensure_allowed_keys(report_obj, &["role", "source", "asOf"]) {
                return None;
            }
            Some(ParsedReportData::Table)
        }
    }
}

fn parse_strict_table(block: &Value) -> Option<ParsedReportTable> {
    let obj = block.as_object()?;
    if obj.get("kind").and_then(Value::as_str) != Some("table") {
        return None;
    }
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if title.chars().count() > 120 || !is_safe_plain_text(&title) {
        return None;
    }
    let raw_cols = obj.get("columns")?.as_array()?;
    if raw_cols.is_empty() || raw_cols.len() > INLINE_REPORT_MAX_TABLE_COLUMNS {
        return None;
    }
    let mut columns = Vec::with_capacity(raw_cols.len());
    let mut seen = HashSet::new();
    for raw in raw_cols {
        let col = raw.as_str()?.trim();
        if col.is_empty()
            || col.chars().count() > INLINE_REPORT_MAX_COLUMN_CHARS
            || !is_safe_plain_text(col)
            || !seen.insert(col.to_string())
        {
            return None;
        }
        columns.push(col.to_string());
    }
    let raw_rows = obj.get("rows")?.as_array()?;
    if raw_rows.is_empty() || raw_rows.len() > INLINE_REPORT_MAX_TABLE_ROWS {
        return None;
    }
    let mut rows = Vec::with_capacity(raw_rows.len());
    for raw_row in raw_rows {
        let cells = raw_row.as_array()?;
        if cells.len() != columns.len() {
            return None;
        }
        let mut row = Vec::with_capacity(cells.len());
        for raw_cell in cells {
            let cell = raw_cell.as_str()?;
            if cell.chars().count() > INLINE_REPORT_MAX_CELL_CHARS || !is_safe_plain_text(cell) {
                return None;
            }
            row.push(cell.to_string());
        }
        rows.push(row);
    }
    Some(ParsedReportTable {
        title,
        columns,
        rows,
    })
}

fn parse_fallback_table(
    entry: &InlineGenUiBlock,
    presentation: &str,
    reason: ReportFallbackReason,
) -> Option<ParsedInlineReportEntry> {
    let obj = entry.block.as_object()?;
    if obj.get("kind").and_then(Value::as_str) != Some("table") {
        return None;
    }
    if has_forbidden_trust_keys_in_object(obj) {
        return None;
    }
    let title = obj
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !is_safe_plain_text(&title) {
        return None;
    }
    let raw_cols = obj.get("columns")?.as_array()?;
    let raw_rows = obj.get("rows")?.as_array()?;
    if raw_cols.is_empty() || raw_rows.is_empty() {
        return None;
    }
    let col_count = raw_cols.len().min(INLINE_REPORT_MAX_TABLE_COLUMNS);
    let mut columns = Vec::with_capacity(col_count);
    for raw in raw_cols.iter().take(col_count) {
        let col = raw.as_str()?;
        if !is_safe_plain_text(col) {
            return None;
        }
        columns.push(col.to_string());
    }
    let mut rows = Vec::with_capacity(raw_rows.len().min(INLINE_REPORT_MAX_TABLE_ROWS));
    for raw_row in raw_rows.iter().take(INLINE_REPORT_MAX_TABLE_ROWS) {
        let cells = raw_row.as_array()?;
        let mut row = Vec::with_capacity(col_count);
        for idx in 0..col_count {
            let cell = cells.get(idx).and_then(Value::as_str).unwrap_or("");
            if !is_safe_plain_text(cell) {
                return None;
            }
            row.push(cell.to_string());
        }
        rows.push(row);
    }
    Some(ParsedInlineReportEntry::FallbackTable(
        ParsedReportFallbackTable {
            block_id: entry.block_id.clone(),
            fence_index: entry.fence_index,
            presentation: presentation.to_string(),
            title,
            columns,
            rows,
            reason,
        },
    ))
}

fn has_forbidden_trust_keys(value: &Value) -> bool {
    match value {
        Value::Object(map) => has_forbidden_trust_keys_in_object(map),
        Value::Array(items) => items.iter().any(has_forbidden_trust_keys),
        _ => false,
    }
}

fn has_forbidden_trust_keys_in_object(map: &serde_json::Map<String, Value>) -> bool {
    map.keys()
        .any(|key| FORBIDDEN_TRUST_KEYS.contains(&key.trim().to_ascii_lowercase().as_str()))
}

fn is_safe_plain_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if FORBIDDEN_MARKUP_PATTERNS
        .iter()
        .any(|pat| lower.contains(pat))
    {
        return false;
    }
    if FORBIDDEN_URI_PATTERNS.iter().any(|pat| lower.contains(pat)) {
        return false;
    }
    !has_inline_report_secret(text)
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::transcript::Item;

    fn load_fixture(file_name: &str) -> Value {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../../design/fixtures/inline-reports/v1")
            .join(file_name);
        let raw = std::fs::read_to_string(&path)
            .unwrap_or_else(|err| panic!("failed to read {}: {err}", path.display()));
        serde_json::from_str(&raw)
            .unwrap_or_else(|err| panic!("failed to parse {}: {err}", path.display()))
    }

    fn compact_json(value: &Value) -> String {
        serde_json::to_string(value).expect("compact json")
    }

    fn parse_assistant_item(value: &Value) -> Vec<InlineGenUiBlock> {
        let item: Item = serde_json::from_value(value.clone()).expect("deserialize assistant item");
        match item {
            Item::AssistantMessage(msg) => msg.genui_blocks,
            other => panic!("expected assistant_message, got {}", other.kind_name()),
        }
    }

    #[test]
    fn fixture_01_complete_report_parses_all_four_roles() {
        let fixture = load_fixture("01-complete-report.json");
        let raw_input = compact_json(&fixture["input"]);
        let compiled = compile_inline_report_json(&raw_input, "item-rep-001").expect("compile 01");
        assert_eq!(compiled.section_count, 4);

        let blocks = parse_assistant_item(&fixture["wire"]);
        assert_eq!(blocks.len(), 4);
        assert!(!message_has_decision_inline_block(&blocks));

        let entries = extract_inline_report_entries(&blocks);
        assert_eq!(entries.len(), 4);

        let roles: Vec<InlineReportRole> = entries
            .iter()
            .map(|entry| match entry {
                ParsedInlineReportEntry::Report(block) => block.data.role(),
                ParsedInlineReportEntry::FallbackTable(fb) => {
                    panic!("unexpected fallback table: {:?}", fb.reason)
                }
            })
            .collect();
        assert_eq!(
            roles,
            vec![
                InlineReportRole::Kpi,
                InlineReportRole::Comparison,
                InlineReportRole::Progress,
                InlineReportRole::Table,
            ]
        );

        if let ParsedInlineReportEntry::Report(comp) = &entries[1]
            && let ParsedReportData::Comparison { unit, items } = &comp.data
        {
            assert_eq!(unit, "ms");
            assert_eq!(items.len(), 2);
            assert_eq!(items[0].bar_bps, 10_000);
            assert_eq!(items[1].bar_bps, 6_667);
        } else {
            panic!("expected comparison report block");
        }

        if let ParsedInlineReportEntry::Report(prog) = &entries[2]
            && let ParsedReportData::Progress { items } = &prog.data
        {
            assert_eq!(items[0].bar_bps, 7_500);
            assert_eq!(items[0].display, "6/8 · 75%");
            assert!(!items[0].is_complete);
        } else {
            panic!("expected progress report block");
        }
    }

    #[test]
    fn fixture_02_zero_values_distinguish_zero_from_missing() {
        let fixture = load_fixture("02-zero-values.json");
        let blocks = parse_assistant_item(&fixture["wire"]);
        let entries = extract_inline_report_entries(&blocks);
        assert_eq!(entries.len(), 2);

        if let ParsedInlineReportEntry::Report(kpi) = &entries[0]
            && let ParsedReportData::Kpi { items } = &kpi.data
        {
            assert!(kpi.as_of.is_none());
            assert_eq!(items[0].value, 0.0);
            assert_eq!(items[0].baseline, Some(0.0));
            assert_eq!(items[0].delta, Some(0.0));
            assert!(items[0].delta_pct.is_none());

            assert_eq!(items[1].value, 0.0);
            assert!(items[1].baseline.is_none());
            assert!(items[1].delta.is_none());
            assert!(items[1].delta_pct.is_none());
        } else {
            panic!("expected kpi block");
        }

        if let ParsedInlineReportEntry::Report(comp) = &entries[1]
            && let ParsedReportData::Comparison { items, .. } = &comp.data
        {
            assert_eq!(
                items.iter().map(|i| i.bar_bps).collect::<Vec<_>>(),
                vec![0, 0]
            );
        } else {
            panic!("expected comparison block");
        }
    }

    #[test]
    fn fixture_03_progress_boundaries_forbid_early_100_percent() {
        let fixture = load_fixture("03-progress-boundaries.json");
        let blocks = parse_assistant_item(&fixture["wire"]);
        let entries = extract_inline_report_entries(&blocks);
        assert_eq!(entries.len(), 1);

        let ParsedInlineReportEntry::Report(prog) = &entries[0] else {
            panic!("expected progress block");
        };
        let ParsedReportData::Progress { items } = &prog.data else {
            panic!("expected progress data");
        };
        assert_eq!(
            items.iter().map(|i| i.bar_bps).collect::<Vec<_>>(),
            vec![0, 10_000, 9_990, 9_999]
        );
        assert_eq!(
            items.iter().map(|i| i.display.as_str()).collect::<Vec<_>>(),
            vec![
                "0/10 · 0%",
                "10/10 · 100%",
                "999/1000 · 99.9%",
                "99999/100000 · 99.99%",
            ]
        );
        assert_eq!(
            items.iter().map(|i| i.is_complete).collect::<Vec<_>>(),
            vec![false, true, false, false]
        );
    }

    #[test]
    fn fixture_04_table_limits_respect_bounds_and_component_budget() {
        let fixture = load_fixture("04-table-limits.json");
        let blocks = parse_assistant_item(&fixture["wire"]);
        let component_count = blocks[0]
            .a2ui
            .as_ref()
            .and_then(|v| v.get("components"))
            .and_then(Value::as_array)
            .expect("components")
            .len();
        assert!(component_count <= INLINE_REPORT_MAX_COMPONENTS);

        let entries = extract_inline_report_entries(&blocks);
        assert_eq!(entries.len(), 1);
        let ParsedInlineReportEntry::Report(block) = &entries[0] else {
            panic!("expected table report block");
        };
        let table = block.table.as_ref().expect("strict table");
        assert_eq!(table.columns.len(), INLINE_REPORT_MAX_TABLE_COLUMNS);
        assert_eq!(table.rows.len(), INLINE_REPORT_MAX_TABLE_ROWS);
    }

    #[test]
    fn fixture_05_hostile_inputs_rejected_and_benign_confirm_allowed() {
        let fixture = load_fixture("05-hostile-input.json");
        let cases = fixture["cases"].as_array().expect("cases");
        for case in cases {
            let case_id = case["caseId"].as_str().expect("caseId");
            let expected_ok = case["expectedOk"].as_bool().expect("expectedOk");
            let raw_input = compact_json(&case["input"]);
            let result = compile_inline_report_json(&raw_input, case_id);
            if expected_ok {
                assert!(result.is_ok(), "case {case_id} should succeed: {result:?}");
            } else {
                let expected_code = case["expectedErrorCode"].as_str().expect("error code");
                let err = result.expect_err(&format!("case {case_id} should fail"));
                assert_eq!(
                    err.code.as_str(),
                    expected_code,
                    "case {case_id} error code mismatch"
                );
            }
        }

        let hostile_wire_blocks = vec![
            InlineGenUiBlock {
                block_id: "h:0".to_string(),
                fence_index: 0,
                presentation: Some(INLINE_REPORT_PRESENTATION.to_string()),
                block: json!({
                    "kind": "table",
                    "title": "<script>alert(1)</script>",
                    "columns": ["a"],
                    "rows": [["b"]]
                }),
                a2ui: None,
            },
            InlineGenUiBlock {
                block_id: "h:1".to_string(),
                fence_index: 1,
                presentation: Some(INLINE_REPORT_PRESENTATION.to_string()),
                block: json!({
                    "kind": "table",
                    "title": "외부 URL",
                    "columns": ["출처"],
                    "rows": [["https://example.invalid/tracker.png"]]
                }),
                a2ui: None,
            },
            InlineGenUiBlock {
                block_id: "h:2".to_string(),
                fence_index: 2,
                presentation: Some(INLINE_REPORT_PRESENTATION.to_string()),
                block: json!({
                    "kind": "table",
                    "title": "위조 필드",
                    "surfaceTrust": "host_trusted",
                    "columns": ["a"],
                    "rows": [["b"]]
                }),
                a2ui: None,
            },
        ];
        assert!(extract_inline_report_entries(&hostile_wire_blocks).is_empty());
    }

    #[test]
    fn fixture_06_invalid_numbers_and_oversized_inputs_rejected() {
        let fixture = load_fixture("06-invalid-numbers.json");
        let cases = fixture["cases"].as_array().expect("cases");
        for case in cases {
            let case_id = case["caseId"].as_str().expect("caseId");
            let expected_code = case["expectedErrorCode"].as_str().expect("error code");
            let raw_input = compact_json(&case["input"]);
            if case_id == "input_exceeds_16kib" {
                assert!(inline_report_compact_json_bytes(&raw_input) > 16_384);
            }
            let err = compile_inline_report_json(&raw_input, case_id)
                .expect_err(&format!("case {case_id} should fail"));
            assert_eq!(
                err.code.as_str(),
                expected_code,
                "case {case_id} error code mismatch"
            );
        }
    }

    #[test]
    fn fixture_07_replay_deduplicates_duplicate_completed_events() {
        let fixture = load_fixture("07-replay.json");
        let mut blocks = parse_assistant_item(&fixture["persistedMessage"]);
        let events = fixture["events"].as_array().expect("events");
        for event in events {
            blocks.extend(parse_assistant_item(&event["payload"]["item"]));
        }
        let entries = extract_inline_report_entries(&blocks);
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].block_id(), "item-rep-007:0");
    }

    #[test]
    fn fixture_08_legacy_mixed_history_and_same_turn_precedence() {
        let fixture = load_fixture("08-legacy-mixed-history.json");
        let items = fixture["items"].as_array().expect("items");
        let turn1 = parse_assistant_item(&items[0]);
        let turn2 = parse_assistant_item(&items[1]);

        assert!(message_has_decision_inline_block(&turn1));
        assert!(extract_inline_report_entries(&turn1).is_empty());

        assert!(!message_has_decision_inline_block(&turn2));
        assert_eq!(extract_inline_report_entries(&turn2).len(), 1);

        let mut mixed = turn1;
        mixed.extend(turn2);
        assert!(message_has_decision_inline_block(&mixed));
        assert!(extract_inline_report_entries(&mixed).is_empty());
    }

    #[test]
    fn fixture_09_unknown_presentation_and_role_degrade_to_fallback_table() {
        let fixture = load_fixture("09-unknown-version.json");
        let cases = fixture["cases"].as_array().expect("cases");
        assert_eq!(cases.len(), 2);

        let v2_blocks = parse_assistant_item(&cases[0]["wire"]);
        let v2_entries = extract_inline_report_entries(&v2_blocks);
        assert_eq!(v2_entries.len(), 1);
        match &v2_entries[0] {
            ParsedInlineReportEntry::FallbackTable(fb) => {
                assert_eq!(fb.presentation, "report.v2");
                assert_eq!(fb.reason, ReportFallbackReason::UnknownPresentation);
                assert_eq!(fb.columns, vec!["항목", "값"]);
                assert_eq!(fb.rows.len(), 2);
            }
            other => panic!("expected fallback table for report.v2, got {other:?}"),
        }

        let unknown_role_blocks = parse_assistant_item(&cases[1]["wire"]);
        let unknown_role_entries = extract_inline_report_entries(&unknown_role_blocks);
        assert_eq!(unknown_role_entries.len(), 1);
        match &unknown_role_entries[0] {
            ParsedInlineReportEntry::FallbackTable(fb) => {
                assert_eq!(fb.presentation, "report.v1");
                assert_eq!(fb.reason, ReportFallbackReason::UnknownRole);
                assert_eq!(fb.columns, vec!["지표", "값"]);
                assert_eq!(fb.rows.len(), 2);
            }
            other => panic!("expected fallback table for unknown role, got {other:?}"),
        }
    }

    #[test]
    fn message_caps_reject_more_than_8_blocks_or_256_kib() {
        let one_block = load_fixture("01-complete-report.json")["wire"]["genuiBlocks"][0].clone();
        let parsed_one: InlineGenUiBlock = serde_json::from_value(one_block).expect("block");
        let too_many = vec![parsed_one.clone(); MAX_GENUI_BLOCKS_PER_MESSAGE + 1];
        assert!(extract_inline_report_entries(&too_many).is_empty());

        let giant_cell = "가".repeat(MAX_GENUI_BLOCKS_TOTAL_BYTES);
        let oversized = vec![InlineGenUiBlock {
            block_id: "big:0".to_string(),
            fence_index: 0,
            presentation: Some(INLINE_REPORT_PRESENTATION.to_string()),
            block: json!({
                "kind": "table",
                "title": "크기 초과",
                "columns": ["a"],
                "rows": [[giant_cell]]
            }),
            a2ui: None,
        }];
        assert!(extract_inline_report_entries(&oversized).is_empty());
    }
}
