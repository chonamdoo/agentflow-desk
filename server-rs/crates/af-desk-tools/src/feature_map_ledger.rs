use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use af_protocol::capabilities::CapabilityId;
use serde::Serialize;

use crate::completion_report::{CompletionReport, SCHEMA_VERSION as COMPLETION_REPORT_SCHEMA};
use crate::feature_map::{is_rust_test_file, parse_cited_tokens_str, strip_rust_cfg_test};

const UI_SELECTOR_KINDS: [&str; 4] = ["testid", "gpui-id", "ios-id", "android-tag"];
const TEMPLATE_JOURNEY_FILE: &str = "TEMPLATE.journey.json";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LedgerCheckMode {
    Warn,
    Block,
    Off,
}

impl LedgerCheckMode {
    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "warn" => Ok(Self::Warn),
            "block" => Ok(Self::Block),
            "off" => Ok(Self::Off),
            other => Err(format!(
                "Invalid ledger mode '{other}' (expected warn, block, or off)"
            )),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerViolation {
    pub code: String,
    pub line: usize,
    pub feature: String,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerCheckReport {
    pub mode: LedgerCheckMode,
    pub ledger_table_found: bool,
    pub effect_rows_checked: usize,
    pub hidden_rows_checked: usize,
    pub hidden_annotations_checked: usize,
    pub completion_report_loaded: bool,
    pub violations: Vec<LedgerViolation>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum JourneyExecResult {
    Passed,
    NotRun,
    Failed(Option<i32>),
}

#[derive(Debug, Default)]
struct ParsedCompletionReport {
    journeys: BTreeMap<String, JourneyExecResult>,
    redlist: BTreeMap<String, String>,
}

#[derive(Debug, Clone)]
enum Section10TableKind {
    PromiseLedger {
        feature_col: usize,
        status_col: usize,
        effect_col: usize,
    },
    HiddenSurface {
        feature_col: usize,
        cap_col: usize,
        selector_col: Option<usize>,
        status_col: usize,
    },
    OtherStatus {
        feature_col: usize,
        status_col: usize,
    },
}

fn push_violation(
    violations: &mut Vec<LedgerViolation>,
    code: &str,
    line: usize,
    feature: impl Into<String>,
    detail: impl Into<String>,
) {
    violations.push(LedgerViolation {
        code: code.to_string(),
        line,
        feature: feature.into(),
        detail: detail.into(),
    });
}

fn split_markdown_table_row(line: &str) -> Option<Vec<String>> {
    let trimmed = line.trim();
    if trimmed.len() < 2 || !trimmed.starts_with('|') || !trimmed.ends_with('|') {
        return None;
    }
    let inner = &trimmed[1..trimmed.len() - 1];
    let mut cells = Vec::new();
    let mut current = String::new();
    let mut chars = inner.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' && chars.peek() == Some(&'|') {
            current.push('|');
            let _ = chars.next();
        } else if ch == '|' {
            cells.push(current.trim().to_string());
            current.clear();
        } else {
            current.push(ch);
        }
    }
    cells.push(current.trim().to_string());
    Some(cells)
}

fn is_table_separator(cells: &[String]) -> bool {
    !cells.is_empty()
        && cells.iter().all(|cell| {
            let t = cell.trim();
            !t.is_empty()
                && t.contains('-')
                && t.chars().all(|c| matches!(c, '-' | ':' | ' ' | '\t'))
        })
}

fn strip_backticks(raw: &str) -> String {
    let t = raw.trim();
    if t.len() >= 2 && t.starts_with('`') && t.ends_with('`') {
        t[1..t.len() - 1].trim().to_string()
    } else {
        t.to_string()
    }
}

fn extract_status_tag(raw: &str) -> (String, String) {
    let t = raw.trim();
    if let Some(rest) = t.strip_prefix('`')
        && let Some(end) = rest.find('`')
    {
        let tag = rest[..end].trim().to_string();
        let qualifier = rest[end + 1..].trim().to_string();
        return (tag, qualifier);
    }
    (strip_backticks(t), String::new())
}

fn has_verified_repo_file_evidence(repo_root: &Path, line: &str) -> bool {
    for span in extract_backtick_spans(line) {
        let trimmed = span.trim();
        let Some((path_part, line_part)) = trimmed.split_once(':') else {
            continue;
        };
        if !path_part.contains('/') || path_part.contains("..") || path_part.starts_with('/') {
            continue;
        }
        let line_ok = !line_part.is_empty()
            && line_part
                .chars()
                .all(|c| c.is_ascii_digit() || matches!(c, '-' | ',' | 'L'));
        if !line_ok {
            continue;
        }
        if repo_root.join(path_part).is_file() {
            return true;
        }
    }
    false
}

fn extract_backtick_spans(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while pos < bytes.len() {
        if bytes[pos] == b'`' {
            let start = pos + 1;
            if let Some(rel) = text[start..].find('`') {
                let inner = text[start..start + rel].trim();
                if !inner.is_empty() {
                    out.push(inner.to_string());
                }
                pos = start + rel + 1;
                continue;
            }
        }
        pos += 1;
    }
    out
}

fn is_placeholder_effect(token: &str) -> bool {
    let lower = token.trim().to_ascii_lowercase();
    lower.is_empty() || matches!(lower.as_str(), "-" | "—" | "–" | "none" | "n/a" | "없음")
}

fn extract_effect_ids(cell: &str) -> Vec<String> {
    let spans = extract_backtick_spans(cell);
    let raw_items: Vec<String> = if !spans.is_empty() {
        spans
    } else {
        cell.split(',')
            .map(|part| part.trim().to_string())
            .collect()
    };
    let mut out = Vec::new();
    for item in raw_items {
        let trimmed = item.trim();
        if !is_placeholder_effect(trimmed) {
            out.push(trimmed.to_string());
        }
    }
    out
}

fn is_cap_id_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
}

pub fn extract_hidden_annotations(line: &str) -> Vec<Result<String, String>> {
    let bytes = line.as_bytes();
    let mut out = Vec::new();
    let mut in_backticks = false;
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'`' {
            in_backticks = !in_backticks;
            pos += 1;
            continue;
        }
        if !in_backticks && bytes[pos..].starts_with(b"hidden:") {
            let boundary_ok = pos == 0
                || !(bytes[pos - 1].is_ascii_alphanumeric()
                    || bytes[pos - 1] == b'_'
                    || bytes[pos - 1] == b'-');
            if boundary_ok {
                let mut cur = pos + b"hidden:".len();
                while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
                    cur += 1;
                }
                if bytes.get(cur) == Some(&b'`') {
                    let start = cur + 1;
                    if let Some(rel) = line[start..].find('`') {
                        let val = line[start..start + rel].trim();
                        if val.is_empty() {
                            out.push(Err("empty hidden capability annotation".to_string()));
                        } else {
                            out.push(Ok(val.to_string()));
                        }
                        pos = start + rel + 1;
                        continue;
                    }
                    out.push(Err("unterminated backtick in hidden annotation".to_string()));
                    break;
                }
                let start = cur;
                while cur < bytes.len() && is_cap_id_byte(bytes[cur]) {
                    cur += 1;
                }
                if cur > start {
                    out.push(Ok(line[start..cur].to_string()));
                    pos = cur;
                    continue;
                }
                out.push(Err("missing capability ID after hidden:".to_string()));
                pos = cur;
                continue;
            }
        }
        pos += 1;
    }
    out
}

fn has_ui_selector(text: &str) -> bool {
    parse_cited_tokens_str(text)
        .iter()
        .any(|tok| UI_SELECTOR_KINDS.contains(&tok.kind.as_str()))
}

fn known_capability_variants() -> BTreeMap<&'static str, String> {
    CapabilityId::ALL
        .iter()
        .map(|cap| (cap.id(), format!("{cap:?}")))
        .collect()
}

fn walk_files(root: &Path, suffix: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if !root.is_dir() {
        return out;
    }
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                stack.push(path);
            } else if ft.is_file()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.ends_with(suffix))
            {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

fn to_rel_posix(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn discover_journeys(repo_root: &Path, sub_dir: &str) -> BTreeMap<String, String> {
    let dir = repo_root.join(sub_dir);
    let mut out = BTreeMap::new();
    for path in walk_files(&dir, ".journey.json") {
        if path.file_name().and_then(|n| n.to_str()) == Some(TEMPLATE_JOURNEY_FILE) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) else {
            continue;
        };
        if let Some(id) = val
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            out.insert(id.to_string(), to_rel_posix(&path, repo_root));
        }
    }
    out
}

fn parse_capability_rows_in_source(source: &str, states: &mut BTreeMap<String, String>) {
    let bytes = source.as_bytes();
    let mut pos = 0usize;
    while let Some(rel) = source[pos..].find("capability:") {
        let mut cur = pos + rel + "capability:".len();
        while cur < bytes.len() && bytes[cur].is_ascii_whitespace() {
            cur += 1;
        }
        let prefix = if bytes[cur..].starts_with(b"Capability::") {
            "Capability::"
        } else if bytes[cur..].starts_with(b"CapabilityId::") {
            "CapabilityId::"
        } else {
            pos = cur;
            continue;
        };
        cur += prefix.len();
        let var_start = cur;
        while cur < bytes.len() && (bytes[cur].is_ascii_alphanumeric() || bytes[cur] == b'_') {
            cur += 1;
        }
        let variant = &source[var_start..cur];
        if variant.is_empty() {
            pos = cur;
            continue;
        }
        let block_end = source[cur..]
            .find('}')
            .map(|off| cur + off)
            .unwrap_or(bytes.len());
        let block = &source[cur..block_end];
        if let Some(st_rel) = block.find("state:") {
            let mut st_cur = cur + st_rel + "state:".len();
            while st_cur < block_end && bytes[st_cur].is_ascii_whitespace() {
                st_cur += 1;
            }
            let st_start = st_cur;
            while st_cur < block_end
                && (bytes[st_cur].is_ascii_alphanumeric() || bytes[st_cur] == b'_')
            {
                st_cur += 1;
            }
            let state_name = &source[st_start..st_cur];
            if !state_name.is_empty() {
                states.insert(variant.to_string(), state_name.to_string());
            }
        }
        pos = block_end;
    }
}

fn collect_server_capability_states(repo_root: &Path) -> Option<BTreeMap<String, String>> {
    let cap_dir = repo_root
        .join("server-rs")
        .join("crates")
        .join("af-desk-server")
        .join("src")
        .join("capability");
    if !cap_dir.is_dir() {
        return None;
    }
    let mut states = BTreeMap::new();
    for path in walk_files(&cap_dir, ".rs") {
        let rel = to_rel_posix(&path, &cap_dir);
        if is_rust_test_file(&rel) {
            continue;
        }
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        let prod = strip_rust_cfg_test(&raw);
        parse_capability_rows_in_source(&prod, &mut states);
    }
    Some(states)
}

fn load_completion_report(path: &Path) -> Result<ParsedCompletionReport, String> {
    let raw = fs::read_to_string(path)
        .map_err(|err| format!("Failed to read completion report {}: {err}", path.display()))?;
    let report: CompletionReport = serde_json::from_str(&raw).map_err(|err| {
        format!(
            "Failed to parse completion report {}: {err}",
            path.display()
        )
    })?;
    if report.schema_version != COMPLETION_REPORT_SCHEMA {
        return Err(format!(
            "Unsupported completion report schemaVersion {} (expected {COMPLETION_REPORT_SCHEMA})",
            report.schema_version
        ));
    }
    let mut parsed = ParsedCompletionReport::default();
    for cmd in report.commands {
        if let Some(rel_path) = cmd.id.strip_prefix("journey:") {
            let result = if cmd.status != "executed" {
                JourneyExecResult::NotRun
            } else if cmd.exit_code == Some(0) {
                JourneyExecResult::Passed
            } else {
                JourneyExecResult::Failed(cmd.exit_code)
            };
            parsed.journeys.insert(rel_path.to_string(), result);
        }
    }
    for rec in report.redlist {
        parsed.redlist.insert(rec.path, rec.outcome);
    }
    Ok(parsed)
}

fn classify_section10_header(cells: &[String]) -> Option<Section10TableKind> {
    let mut status_col = None;
    let mut effect_col = None;
    let mut cap_col = None;
    let mut selector_col = None;

    for (idx, cell) in cells.iter().enumerate() {
        let trimmed = cell.trim();
        let lower = trimmed.to_ascii_lowercase();
        if trimmed == "상태" || lower == "status" {
            status_col = Some(idx);
        } else if lower == "effect" {
            effect_col = Some(idx);
        } else if trimmed.contains("능력 표지")
            || lower == "capability"
            || lower == "capability_id"
            || lower == "capability id"
        {
            cap_col = Some(idx);
        } else if trimmed.contains("선택자") || lower.contains("selector") {
            selector_col = Some(idx);
        }
    }

    let status_idx = status_col?;
    if let Some(effect_idx) = effect_col {
        return Some(Section10TableKind::PromiseLedger {
            feature_col: 0,
            status_col: status_idx,
            effect_col: effect_idx,
        });
    }
    if let Some(cap_idx) = cap_col {
        return Some(Section10TableKind::HiddenSurface {
            feature_col: 0,
            cap_col: cap_idx,
            selector_col,
            status_col: status_idx,
        });
    }
    Some(Section10TableKind::OtherStatus {
        feature_col: 0,
        status_col: status_idx,
    })
}

fn check_server_capability_disabled(
    cap_id: &str,
    variant: &str,
    server_states: Option<&BTreeMap<String, String>>,
    line: usize,
    feature: &str,
    violations: &mut Vec<LedgerViolation>,
) {
    let Some(states) = server_states else {
        return;
    };
    match states.get(variant) {
        Some(st) if st == "disabled" => {}
        Some(other) => push_violation(
            violations,
            "hidden_capability_not_disabled",
            line,
            feature,
            format!(
                "hidden capability '{cap_id}' (Capability::{variant}) is '{other}' in server registry, expected 'disabled'"
            ),
        ),
        None => push_violation(
            violations,
            "hidden_capability_not_registered",
            line,
            feature,
            format!(
                "hidden capability '{cap_id}' (Capability::{variant}) is not registered in server capability table"
            ),
        ),
    }
}

pub fn verify_feature_map_ledger(
    repo_root: &Path,
    feature_map_text: &str,
    mode: LedgerCheckMode,
    completion_report_path: Option<&Path>,
) -> LedgerCheckReport {
    if mode == LedgerCheckMode::Off {
        return LedgerCheckReport {
            mode,
            ledger_table_found: false,
            effect_rows_checked: 0,
            hidden_rows_checked: 0,
            hidden_annotations_checked: 0,
            completion_report_loaded: false,
            violations: Vec::new(),
        };
    }

    let known_caps = known_capability_variants();
    let server_states = collect_server_capability_states(repo_root);
    let active_journeys = discover_journeys(repo_root, "tests/journeys");
    let redlist_journeys = discover_journeys(repo_root, "tests/journeys-redlist");

    let mut violations = Vec::new();
    let (completion_report, completion_report_loaded) = match completion_report_path {
        Some(path) => match load_completion_report(path) {
            Ok(parsed) => (Some(parsed), true),
            Err(err) => {
                push_violation(
                    &mut violations,
                    "invalid_completion_report",
                    1,
                    "completion-report",
                    err,
                );
                (None, false)
            }
        },
        None => (None, false),
    };

    let lines: Vec<&str> = feature_map_text.lines().collect();
    let mut in_section_10 = false;
    let mut ledger_table_found = false;
    let mut ledger_header_line = 0usize;
    let mut usable_ledger_rows = 0usize;
    let mut effect_rows_checked = 0usize;
    let mut hidden_rows_checked = 0usize;
    let mut hidden_annotations_checked = 0usize;
    let mut ledger_hidden_caps: BTreeSet<String> = BTreeSet::new();
    let mut outside_hidden_annotations: Vec<(usize, String, bool, Result<String, String>)> =
        Vec::new();

    let mut pending_header: Option<(usize, Vec<String>)> = None;
    let mut active_table: Option<Section10TableKind> = None;

    for (idx, raw_line) in lines.iter().enumerate() {
        let line_no = idx + 1;
        let trimmed = raw_line.trim();
        if trimmed.starts_with("## ") {
            in_section_10 = trimmed.starts_with("## 10.") || trimmed.starts_with("## 10 ");
            pending_header = None;
            active_table = None;
            continue;
        }
        if trimmed.starts_with("### ") || trimmed.starts_with("---") {
            pending_header = None;
            active_table = None;
            continue;
        }

        if !in_section_10 {
            let annotations = extract_hidden_annotations(raw_line);
            if !annotations.is_empty() {
                let has_sel = has_ui_selector(raw_line);
                let label = split_markdown_table_row(raw_line)
                    .and_then(|cells| cells.first().cloned())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| format!("line:{line_no}"));
                for ann in annotations {
                    hidden_annotations_checked += 1;
                    outside_hidden_annotations.push((line_no, label.clone(), has_sel, ann));
                }
            }
            continue;
        }

        let Some(cells) = split_markdown_table_row(raw_line) else {
            pending_header = None;
            active_table = None;
            continue;
        };

        if let Some((hdr_line, hdr_cells)) = pending_header.take() {
            if is_table_separator(&cells) {
                let kind = classify_section10_header(&hdr_cells);
                if matches!(kind, Some(Section10TableKind::PromiseLedger { .. })) {
                    ledger_table_found = true;
                    if ledger_header_line == 0 {
                        ledger_header_line = hdr_line;
                    }
                }
                active_table = kind;
                continue;
            }
            active_table = None;
        }

        if active_table.is_none() {
            pending_header = Some((line_no, cells));
            continue;
        }

        match active_table.as_ref() {
            Some(Section10TableKind::PromiseLedger {
                feature_col,
                status_col,
                effect_col,
            }) => {
                effect_rows_checked += 1;
                let feature = cells
                    .get(*feature_col)
                    .map(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                let status_raw = cells.get(*status_col).map(|s| s.as_str()).unwrap_or("");
                let (status, _qualifier) = extract_status_tag(status_raw);
                let effect_cell = cells.get(*effect_col).map(|s| s.as_str()).unwrap_or("");
                let effects = extract_effect_ids(effect_cell);

                if status == "redlist" {
                    if effects.is_empty() {
                        push_violation(
                            &mut violations,
                            "redlist_missing_effect",
                            line_no,
                            feature,
                            "redlist row must reference at least one journey in effect column",
                        );
                        continue;
                    }
                    let mut in_redlist = 0usize;
                    let mut in_active = 0usize;
                    for eid in &effects {
                        if let Some(rel_path) = redlist_journeys.get(eid) {
                            in_redlist += 1;
                            if let Some(rep) = &completion_report
                                && let Some(outcome) = rep.redlist.get(rel_path)
                            {
                                if outcome == "unexpected_pass" {
                                    push_violation(
                                        &mut violations,
                                        "redlist_unexpected_pass",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) passed unexpectedly; move it to tests/journeys/regression/ and update status"
                                        ),
                                    );
                                } else if outcome == "harness_error" {
                                    push_violation(
                                        &mut violations,
                                        "redlist_harness_error",
                                        line_no,
                                        feature,
                                        format!(
                                            "redlist journey '{eid}' ({rel_path}) hit harness_error in completion report"
                                        ),
                                    );
                                }
                            }
                        } else if active_journeys.contains_key(eid) {
                            in_active += 1;
                        } else {
                            push_violation(
                                &mut violations,
                                "missing_journey_file",
                                line_no,
                                feature,
                                format!(
                                    "redlist row references missing journey '{eid}' (not found in tests/journeys-redlist/ or tests/journeys/)"
                                ),
                            );
                        }
                    }
                    if in_redlist == 0 && in_active > 0 {
                        push_violation(
                            &mut violations,
                            "stale_redlist_status",
                            line_no,
                            feature,
                            "redlist row only references journeys already in tests/journeys/; update status from 'redlist'",
                        );
                    }
                } else if status == "hidden" {
                    hidden_rows_checked += 1;
                    let annotations = extract_hidden_annotations(raw_line);
                    let mut valid_caps = Vec::new();
                    for ann in annotations {
                        hidden_annotations_checked += 1;
                        match ann {
                            Ok(cap) => {
                                if let Some(variant) = known_caps.get(cap.as_str()) {
                                    valid_caps.push((cap.clone(), variant.clone()));
                                    ledger_hidden_caps.insert(cap);
                                } else {
                                    push_violation(
                                        &mut violations,
                                        "hidden_unknown_capability",
                                        line_no,
                                        feature,
                                        format!(
                                            "hidden ledger row references unknown capability '{cap}'"
                                        ),
                                    );
                                }
                            }
                            Err(msg) => push_violation(
                                &mut violations,
                                "hidden_malformed_annotation",
                                line_no,
                                feature,
                                msg,
                            ),
                        }
                    }
                    if valid_caps.is_empty() {
                        for tok in extract_backtick_spans(effect_cell) {
                            if let Some(variant) = known_caps.get(tok.as_str()) {
                                valid_caps.push((tok.clone(), variant.clone()));
                                ledger_hidden_caps.insert(tok);
                            }
                        }
                    }
                    if valid_caps.is_empty() {
                        push_violation(
                            &mut violations,
                            "hidden_missing_capability",
                            line_no,
                            feature,
                            "hidden ledger row must reference a valid CapabilityId (e.g. hidden: `cap.id`)",
                        );
                    } else {
                        for (cap, variant) in &valid_caps {
                            check_server_capability_disabled(
                                cap,
                                variant,
                                server_states.as_ref(),
                                line_no,
                                feature,
                                &mut violations,
                            );
                        }
                    }
                } else {
                    usable_ledger_rows += 1;
                    if effects.is_empty() {
                        push_violation(
                            &mut violations,
                            "missing_effect_journey",
                            line_no,
                            feature,
                            format!(
                                "usable ledger row (status='{status}') has no effect journey; must list >=1 passing effect journey or be marked 'redlist'/'hidden'"
                            ),
                        );
                        continue;
                    }
                    for eid in &effects {
                        if let Some(rel_path) = active_journeys.get(eid) {
                            if let Some(rep) = &completion_report {
                                match rep.journeys.get(rel_path) {
                                    Some(JourneyExecResult::Passed) => {}
                                    Some(JourneyExecResult::NotRun) => push_violation(
                                        &mut violations,
                                        "journey_not_run",
                                        line_no,
                                        feature,
                                        format!(
                                            "effect journey '{eid}' ({rel_path}) has status=not_run in completion report"
                                        ),
                                    ),
                                    Some(JourneyExecResult::Failed(code)) => push_violation(
                                        &mut violations,
                                        "journey_failed",
                                        line_no,
                                        feature,
                                        format!(
                                            "effect journey '{eid}' ({rel_path}) failed in completion report (exit_code={code:?})"
                                        ),
                                    ),
                                    None => push_violation(
                                        &mut violations,
                                        "journey_not_in_report",
                                        line_no,
                                        feature,
                                        format!(
                                            "effect journey '{eid}' ({rel_path}) is absent from completion report"
                                        ),
                                    ),
                                }
                            }
                        } else if let Some(red_path) = redlist_journeys.get(eid) {
                            push_violation(
                                &mut violations,
                                "usable_row_points_to_redlist",
                                line_no,
                                feature,
                                format!(
                                    "usable ledger row (status='{status}') references redlist journey '{eid}' ({red_path}); mark row 'redlist' or move passing journey to tests/journeys/"
                                ),
                            );
                        } else {
                            push_violation(
                                &mut violations,
                                "missing_journey_file",
                                line_no,
                                feature,
                                format!(
                                    "usable ledger row (status='{status}') references missing effect journey '{eid}' (no matching .journey.json in tests/journeys/)"
                                ),
                            );
                        }
                    }
                }
            }
            Some(Section10TableKind::HiddenSurface {
                feature_col,
                cap_col,
                selector_col,
                status_col,
            }) => {
                let feature = cells
                    .get(*feature_col)
                    .map(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                let status =
                    strip_backticks(cells.get(*status_col).map(|s| s.as_str()).unwrap_or(""));
                if status != "hidden" {
                    continue;
                }
                hidden_rows_checked += 1;
                let cap_cell = cells.get(*cap_col).map(|s| s.as_str()).unwrap_or("");
                let cap_id = extract_backtick_spans(cap_cell)
                    .into_iter()
                    .next()
                    .unwrap_or_else(|| strip_backticks(cap_cell));

                if cap_id.is_empty() {
                    push_violation(
                        &mut violations,
                        "hidden_missing_capability",
                        line_no,
                        feature,
                        "hidden surface row has empty capability ID column",
                    );
                } else if let Some(variant) = known_caps.get(cap_id.as_str()) {
                    ledger_hidden_caps.insert(cap_id.clone());
                    check_server_capability_disabled(
                        &cap_id,
                        variant,
                        server_states.as_ref(),
                        line_no,
                        feature,
                        &mut violations,
                    );
                } else {
                    push_violation(
                        &mut violations,
                        "hidden_unknown_capability",
                        line_no,
                        feature,
                        format!("hidden surface row references unknown CapabilityId '{cap_id}'"),
                    );
                }

                if let Some(sel_idx) = selector_col {
                    let sel_cell = cells.get(*sel_idx).map(|s| s.as_str()).unwrap_or("");
                    if !has_ui_selector(sel_cell) {
                        push_violation(
                            &mut violations,
                            "hidden_missing_selector",
                            line_no,
                            feature,
                            "hidden surface row must cite at least one UI selector token",
                        );
                    }
                    let annotations = extract_hidden_annotations(sel_cell);
                    if annotations.is_empty() {
                        push_violation(
                            &mut violations,
                            "hidden_missing_annotation",
                            line_no,
                            feature,
                            "hidden surface row selector cell must include 'hidden: `<capability_id>`'",
                        );
                    } else {
                        for ann in annotations {
                            hidden_annotations_checked += 1;
                            match ann {
                                Ok(annot_cap) => {
                                    if !cap_id.is_empty() && annot_cap != cap_id {
                                        push_violation(
                                            &mut violations,
                                            "hidden_capability_mismatch",
                                            line_no,
                                            feature,
                                            format!(
                                                "hidden annotation '{annot_cap}' does not match capability column '{cap_id}'"
                                            ),
                                        );
                                    } else if !known_caps.contains_key(annot_cap.as_str()) {
                                        push_violation(
                                            &mut violations,
                                            "hidden_unknown_capability",
                                            line_no,
                                            feature,
                                            format!(
                                                "hidden annotation references unknown CapabilityId '{annot_cap}'"
                                            ),
                                        );
                                    }
                                }
                                Err(msg) => push_violation(
                                    &mut violations,
                                    "hidden_malformed_annotation",
                                    line_no,
                                    feature,
                                    msg,
                                ),
                            }
                        }
                    }
                }
            }
            Some(Section10TableKind::OtherStatus {
                feature_col,
                status_col,
            }) => {
                let feature = cells
                    .get(*feature_col)
                    .map(|s| s.as_str())
                    .unwrap_or("")
                    .trim();
                let (status, qualifier) =
                    extract_status_tag(cells.get(*status_col).map(|s| s.as_str()).unwrap_or(""));
                if status != "hidden" {
                    continue;
                }
                hidden_rows_checked += 1;
                let annotations = extract_hidden_annotations(raw_line);
                if annotations.is_empty() {
                    if !qualifier.is_empty() && has_verified_repo_file_evidence(repo_root, raw_line)
                    {
                        continue;
                    }
                    push_violation(
                        &mut violations,
                        "hidden_missing_capability",
                        line_no,
                        feature,
                        "hidden row in §10 must specify 'hidden: `<capability_id>`' or a verified server-enforcement alternative",
                    );
                } else {
                    for ann in annotations {
                        hidden_annotations_checked += 1;
                        match ann {
                            Ok(cap) => {
                                if let Some(variant) = known_caps.get(cap.as_str()) {
                                    ledger_hidden_caps.insert(cap.clone());
                                    check_server_capability_disabled(
                                        &cap,
                                        variant,
                                        server_states.as_ref(),
                                        line_no,
                                        feature,
                                        &mut violations,
                                    );
                                } else {
                                    push_violation(
                                        &mut violations,
                                        "hidden_unknown_capability",
                                        line_no,
                                        feature,
                                        format!(
                                            "hidden row references unknown CapabilityId '{cap}'"
                                        ),
                                    );
                                }
                            }
                            Err(msg) => push_violation(
                                &mut violations,
                                "hidden_malformed_annotation",
                                line_no,
                                feature,
                                msg,
                            ),
                        }
                    }
                }
            }
            None => {}
        }
    }

    for (line_no, label, has_sel, ann) in outside_hidden_annotations {
        match ann {
            Ok(cap) => {
                if let Some(variant) = known_caps.get(cap.as_str()) {
                    if (ledger_table_found || hidden_rows_checked > 0)
                        && !ledger_hidden_caps.contains(&cap)
                    {
                        push_violation(
                            &mut violations,
                            "hidden_not_in_ledger",
                            line_no,
                            &label,
                            format!(
                                "inline hidden annotation '{cap}' has no matching hidden row in §10"
                            ),
                        );
                    }
                    check_server_capability_disabled(
                        &cap,
                        variant,
                        server_states.as_ref(),
                        line_no,
                        &label,
                        &mut violations,
                    );
                } else {
                    push_violation(
                        &mut violations,
                        "hidden_unknown_capability",
                        line_no,
                        &label,
                        format!("inline hidden annotation references unknown CapabilityId '{cap}'"),
                    );
                }
                if !has_sel {
                    push_violation(
                        &mut violations,
                        "hidden_missing_selector",
                        line_no,
                        &label,
                        "inline hidden annotation line must cite at least one UI selector token",
                    );
                }
            }
            Err(msg) => push_violation(
                &mut violations,
                "hidden_malformed_annotation",
                line_no,
                &label,
                msg,
            ),
        }
    }

    if !ledger_table_found && mode == LedgerCheckMode::Block {
        push_violation(
            &mut violations,
            "missing_ledger_table",
            1,
            "§10",
            "Promise ledger table (§10 with status and effect columns) not found",
        );
    }

    if ledger_table_found && usable_ledger_rows > 0 && completion_report_path.is_none() {
        push_violation(
            &mut violations,
            "missing_completion_report",
            ledger_header_line.max(1),
            "§10",
            "no --completion-report JSON provided; last tool execution results for usable effect journeys are unverified (warn mode: warning, block mode: fail)",
        );
    }

    LedgerCheckReport {
        mode,
        ledger_table_found,
        effect_rows_checked,
        hidden_rows_checked,
        hidden_annotations_checked,
        completion_report_loaded,
        violations,
    }
}

pub fn run_ledger_self_test_probes(repo_root: &Path) -> Result<usize, String> {
    let probes: [(&str, &str, &str); 6] = [
        (
            "missing_effect_journey",
            "## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P1 | 단언 | `api:/api/health` | `pass` | `-` |\n",
            "missing_effect_journey",
        ),
        (
            "missing_journey_file",
            "## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P2 | 단언 | `api:/api/health` | `pass` | `X999-nonexistent-probe` |\n",
            "missing_journey_file",
        ),
        (
            "missing_completion_report",
            "## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P3 | 단언 | `api:/api/health` | `pass` | `X01-workflow-reject-must-not-advance` |\n",
            "missing_completion_report",
        ),
        (
            "stale_redlist_status",
            "## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P4 | 단언 | `api:/api/health` | `redlist` | `X01-workflow-reject-must-not-advance` |\n",
            "stale_redlist_status",
        ),
        (
            "hidden_unknown_capability",
            "## 10. 정책·안전 약속 원장\n\n### 10.1 숨김\n\n| 기능 | 능력 표지 ID | 숨긴 선택자 | 근거 | 상태 |\n|---|---|---|---|---|\n| P5 | `nonexistent.cap_probe` | `testid:probe` (hidden: `nonexistent.cap_probe`) | ADR | `hidden` |\n",
            "hidden_unknown_capability",
        ),
        (
            "hidden_not_in_ledger",
            "## 1. 일반\n\n| Web | `testid:probe` (hidden: `af.parallel_review`) |\n\n## 10. 정책·안전 약속 원장\n\n| 기능 | 약속 | 검증 경로 | 상태 | effect |\n|---|---|---|---|---|\n| P6 | 단언 | `api:/api/health` | `pass` | `X01-workflow-reject-must-not-advance` |\n",
            "hidden_not_in_ledger",
        ),
    ];

    for (name, sample_md, expected_code) in probes {
        let rep = verify_feature_map_ledger(repo_root, sample_md, LedgerCheckMode::Block, None);
        if !rep.violations.iter().any(|v| v.code == expected_code) {
            return Err(format!(
                "ledger self-test probe '{name}' did not trigger '{expected_code}' (got: {:?})",
                rep.violations
            ));
        }
    }
    Ok(probes.len())
}
