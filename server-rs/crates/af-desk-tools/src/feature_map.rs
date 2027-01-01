use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

use crate::feature_map_ledger::{
    LedgerCheckMode, LedgerCheckReport, run_ledger_self_test_probes, verify_feature_map_ledger,
};
use crate::feature_map_web_controls::{
    CANONICAL_FEATURE_MAP, WebControlsReport, audit_web_controls, is_canonical_feature_map,
    run_web_control_self_test_probes, scan_jsx_opening_tags, skip_braced, skip_quoted,
    skip_template,
};

pub const ALL_KINDS: [&str; 5] = ["testid", "gpui-id", "ios-id", "android-tag", "api"];
pub const REQUIRED_NON_EMPTY_KINDS: [&str; 4] = ["testid", "gpui-id", "ios-id", "api"];

pub const SYNTHETIC_DRIFT_PROBES: [(&str, &str); 7] = [
    ("testid", "nonexistent-drift-testid-sentinel"),
    ("gpui-id", "nonexistent-drift-gpui-sentinel"),
    ("ios-id", "nonexistent-drift-ios-sentinel"),
    ("android-tag", "nonexistent-drift-android-sentinel"),
    ("api", "/api/nonexistent-drift-route-sentinel"),
    ("api", "/api/dry-run"),
    ("api", "/api/api"),
];

static TEMP_DIR_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CitedToken {
    pub kind: String,
    pub value: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MissingToken {
    pub kind: String,
    pub value: String,
    pub line: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FeatureMapReport {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub feature_map: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total_cited_occurrences: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unique_counts: Option<BTreeMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live_catalog_counts: Option<BTreeMap<String, usize>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub empty_kinds: Option<Vec<String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<BTreeMap<String, usize>>,
    pub missing: Vec<MissingToken>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ledger: Option<LedgerCheckReport>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web_controls: Option<WebControlsReport>,
}

pub fn is_rust_test_file(rel_posix: &str) -> bool {
    let name = rel_posix.rsplit('/').next().unwrap_or(rel_posix);
    name == "tests.rs"
        || name.ends_with("_tests.rs")
        || name.ends_with("_test.rs")
        || format!("/{rel_posix}").contains("/tests/")
}

pub(crate) fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

pub(crate) fn is_selector_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
}

fn is_api_path_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b'-')
}

fn is_wave0_path_byte(b: u8) -> bool {
    is_api_path_byte(b) || b == b':'
}

fn is_segment_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')
}

pub(crate) fn skip_ascii_ws(bytes: &[u8], mut pos: usize) -> usize {
    while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
        pos += 1;
    }
    pos
}

fn match_cfg_test_mod_header(source: &str, start: usize) -> Option<usize> {
    let bytes = source.as_bytes();
    if !bytes[start..].starts_with(b"#[cfg(test)]") {
        return None;
    }
    let mut pos = skip_ascii_ws(bytes, start + b"#[cfg(test)]".len());
    if bytes[pos..].starts_with(b"pub")
        && bytes.get(pos + 3).is_some_and(|b| b.is_ascii_whitespace())
    {
        pos = skip_ascii_ws(bytes, pos + 3);
    }
    if !bytes[pos..].starts_with(b"mod")
        || !bytes.get(pos + 3).is_some_and(|b| b.is_ascii_whitespace())
    {
        return None;
    }
    pos = skip_ascii_ws(bytes, pos + 3);
    let name_start = pos;
    while pos < bytes.len() && is_ident_byte(bytes[pos]) {
        pos += 1;
    }
    if pos == name_start {
        return None;
    }
    pos = skip_ascii_ws(bytes, pos);
    if bytes.get(pos) == Some(&b'{') {
        Some(pos)
    } else {
        None
    }
}

pub fn strip_rust_cfg_test(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut result = String::with_capacity(source.len());
    let mut copy_from = 0usize;
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'#'
            && let Some(brace_pos) = match_cfg_test_mod_header(source, pos)
        {
            result.push_str(&source[copy_from..pos]);
            let mut idx = brace_pos;
            let mut depth = 0usize;
            let mut in_str = false;
            let mut escaped = false;
            while idx < bytes.len() {
                let ch = bytes[idx];
                if in_str {
                    if escaped {
                        escaped = false;
                    } else if ch == b'\\' {
                        escaped = true;
                    } else if ch == b'"' {
                        in_str = false;
                    }
                } else if ch == b'"' {
                    in_str = true;
                } else if ch == b'{' {
                    depth += 1;
                } else if ch == b'}' {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        idx += 1;
                        break;
                    }
                }
                idx += 1;
            }
            copy_from = idx;
            pos = idx;
            continue;
        }
        pos += 1;
    }
    result.push_str(&source[copy_from..]);
    result
}

pub(crate) fn walk_files_with_extension(root: &Path, ext: &str) -> Vec<PathBuf> {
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
            } else if ft.is_file() && path.extension().and_then(|s| s.to_str()) == Some(ext) {
                out.push(path);
            }
        }
    }
    out.sort();
    out
}

pub(crate) fn read_text_lossy(path: &Path) -> String {
    match fs::read(path) {
        Ok(bytes) => String::from_utf8_lossy(&bytes).into_owned(),
        Err(_) => String::new(),
    }
}

fn to_rel_posix(path: &Path, root: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

fn extract_quoted_after(
    text: &str,
    prefix: &str,
    allow_ws_before_quote: bool,
    suffix: &str,
    allow_ws_before_suffix: bool,
    predicate: fn(u8) -> bool,
) -> Vec<String> {
    let bytes = text.as_bytes();
    let pbytes = prefix.as_bytes();
    let sbytes = suffix.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos + pbytes.len() <= bytes.len() {
        if let Some(rel) = text[pos..].find(prefix) {
            let mut cur = pos + rel + pbytes.len();
            if allow_ws_before_quote {
                cur = skip_ascii_ws(bytes, cur);
            }
            if bytes.get(cur) == Some(&b'"') {
                cur += 1;
                let val_start = cur;
                while cur < bytes.len() && predicate(bytes[cur]) {
                    cur += 1;
                }
                if cur > val_start && bytes.get(cur) == Some(&b'"') {
                    let val_end = cur;
                    cur += 1;
                    if allow_ws_before_suffix {
                        cur = skip_ascii_ws(bytes, cur);
                    }
                    if bytes[cur..].starts_with(sbytes) {
                        out.push(text[val_start..val_end].to_string());
                        pos = cur + sbytes.len();
                        continue;
                    }
                }
            }
            pos = pos + rel + 1;
        } else {
            break;
        }
    }
    out
}

pub(crate) fn web_testids_in_text(text: &str) -> Vec<String> {
    extract_quoted_after(text, "data-testid=", false, "", false, is_selector_byte)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DynamicTestid {
    Conditional { ids: Vec<String>, unparsed: usize },
    Template(String),
    Unparsed,
}

fn strip_outer_parens(mut expr: &str) -> &str {
    loop {
        let trimmed = expr.trim();
        let Some(inner) = trimmed
            .strip_prefix('(')
            .and_then(|rest| rest.strip_suffix(')'))
        else {
            return trimmed;
        };
        let bytes = trimmed.as_bytes();
        let mut depth = 0usize;
        let mut wraps = true;
        let mut i = 0usize;
        while i < bytes.len() {
            match bytes[i] {
                b'"' | b'\'' => i = skip_quoted(bytes, i),
                b'`' => {
                    let Some(end) = skip_template(bytes, i) else {
                        return trimmed;
                    };
                    i = end;
                }
                b'(' => {
                    depth += 1;
                    i += 1;
                }
                b')' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 && i + 1 < bytes.len() {
                        wraps = false;
                        break;
                    }
                    i += 1;
                }
                _ => i += 1,
            }
        }
        if wraps && depth == 0 {
            expr = inner;
        } else {
            return trimmed;
        }
    }
}

fn is_ternary_qmark(bytes: &[u8], i: usize) -> bool {
    bytes[i] == b'?' && !matches!(bytes.get(i + 1), Some(b'?' | b'.'))
}

fn find_top_level_ternary(expr: &str) -> Option<(&str, &str)> {
    let bytes = expr.as_bytes();
    let (mut paren, mut brace, mut bracket) = (0usize, 0usize, 0usize);
    let mut i = 0usize;
    let mut qmark = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = skip_quoted(bytes, i),
            b'`' => i = skip_template(bytes, i)?,
            b'(' => {
                paren += 1;
                i += 1;
            }
            b')' => {
                paren = paren.checked_sub(1)?;
                i += 1;
            }
            b'{' => {
                brace += 1;
                i += 1;
            }
            b'}' => {
                brace = brace.checked_sub(1)?;
                i += 1;
            }
            b'[' => {
                bracket += 1;
                i += 1;
            }
            b']' => {
                bracket = bracket.checked_sub(1)?;
                i += 1;
            }
            b'?' if paren == 0 && brace == 0 && bracket == 0 && is_ternary_qmark(bytes, i) => {
                qmark = Some(i);
                break;
            }
            b'?' if bytes.get(i + 1) == Some(&b'?') => i += 2,
            _ => i += 1,
        }
    }
    let start = qmark? + 1;
    let mut nested = 0usize;
    let (mut paren, mut brace, mut bracket) = (0usize, 0usize, 0usize);
    i = start;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => i = skip_quoted(bytes, i),
            b'`' => i = skip_template(bytes, i)?,
            b'(' => {
                paren += 1;
                i += 1;
            }
            b')' => {
                paren = paren.checked_sub(1)?;
                i += 1;
            }
            b'{' => {
                brace += 1;
                i += 1;
            }
            b'}' => {
                brace = brace.checked_sub(1)?;
                i += 1;
            }
            b'[' => {
                bracket += 1;
                i += 1;
            }
            b']' => {
                bracket = bracket.checked_sub(1)?;
                i += 1;
            }
            b'?' if paren == 0 && brace == 0 && bracket == 0 && is_ternary_qmark(bytes, i) => {
                nested += 1;
                i += 1;
            }
            b'?' if bytes.get(i + 1) == Some(&b'?') => i += 2,
            b':' if paren == 0 && brace == 0 && bracket == 0 => {
                if nested == 0 {
                    return Some((&expr[start..i], &expr[i + 1..]));
                }
                nested -= 1;
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn web_template_testid_expr(expr: &str) -> Option<String> {
    let trimmed = expr.trim();
    let bytes = trimmed.as_bytes();
    if bytes.first() != Some(&b'`') {
        return None;
    }
    let mut cur = 1usize;
    let mut pattern = String::new();
    loop {
        match *bytes.get(cur)? {
            b'`' => break,
            b'$' if bytes.get(cur + 1) == Some(&b'{') && !pattern.is_empty() => {
                cur = skip_braced(bytes, cur + 1)?;
                pattern.push('*');
            }
            b if is_selector_byte(b) => {
                pattern.push(char::from(b));
                cur += 1;
            }
            _ => return None,
        }
    }
    (cur + 1 == bytes.len() && pattern.contains('*')).then_some(pattern)
}

fn parse_quoted_selector(expr: &str) -> Option<String> {
    let trimmed = expr.trim();
    let quote = trimmed.chars().next().filter(|c| matches!(c, '"' | '\''))?;
    let id = trimmed
        .strip_prefix(quote)
        .and_then(|rest| rest.strip_suffix(quote))?;
    (!id.is_empty() && id.bytes().all(is_selector_byte)).then(|| id.to_string())
}

fn parse_branch_testids(expr: &str) -> (Vec<String>, usize) {
    let trimmed = strip_outer_parens(expr);
    if matches!(trimmed, "undefined" | "null") {
        return (Vec::new(), 0);
    }
    if let Some((when_true, when_false)) = find_top_level_ternary(trimmed) {
        let (mut ids, mut unparsed) = parse_branch_testids(when_true);
        let (false_ids, false_unparsed) = parse_branch_testids(when_false);
        ids.extend(false_ids);
        unparsed += false_unparsed;
        return (ids, unparsed);
    }
    if let Some(id) = parse_quoted_selector(trimmed) {
        return (vec![id], 0);
    }
    match web_template_testid_expr(trimmed) {
        Some(pattern) => (vec![pattern], 0),
        None => (Vec::new(), 1),
    }
}

pub(crate) fn parse_dynamic_testid_expr(expr: &str) -> DynamicTestid {
    let trimmed = strip_outer_parens(expr);
    if let Some((when_true, when_false)) = find_top_level_ternary(trimmed) {
        let (mut ids, mut unparsed) = parse_branch_testids(when_true);
        let (false_ids, false_unparsed) = parse_branch_testids(when_false);
        ids.extend(false_ids);
        unparsed += false_unparsed;
        return if ids.is_empty() {
            DynamicTestid::Unparsed
        } else {
            DynamicTestid::Conditional { ids, unparsed }
        };
    }
    if let Some(pattern) = web_template_testid_expr(trimmed) {
        return DynamicTestid::Template(pattern);
    }
    DynamicTestid::Unparsed
}

pub(crate) fn web_dynamic_testids_in_text(text: &str) -> (Vec<String>, Vec<String>, usize) {
    let mut conditional = Vec::new();
    let mut templates = Vec::new();
    let mut unparsed = 0usize;
    for (at, open) in text.match_indices("data-testid={") {
        let open_brace = at + open.len() - 1;
        let Some(end) = skip_braced(text.as_bytes(), open_brace) else {
            unparsed += 1;
            continue;
        };
        let expr = &text[open_brace + 1..end - 1];
        match parse_dynamic_testid_expr(expr) {
            DynamicTestid::Conditional {
                ids,
                unparsed: branch_unparsed,
            } => {
                conditional.extend(ids);
                unparsed += branch_unparsed;
            }
            DynamicTestid::Template(pattern) => templates.push(pattern),
            DynamicTestid::Unparsed => unparsed += 1,
        }
    }
    (conditional, templates, unparsed)
}

pub fn collect_web_testids(repo_root: &Path) -> BTreeSet<String> {
    let web_root = repo_root.join("app").join("apps").join("web").join("src");
    let mut found = BTreeSet::new();
    for path in walk_files_with_extension(&web_root, "tsx") {
        let text = read_text_lossy(&path);
        found.extend(web_testids_in_text(&text));
        found.extend(web_dynamic_testids_in_text(&text).0);
    }
    found
}

pub fn collect_citable_web_testids(repo_root: &Path) -> BTreeSet<String> {
    let web_root = repo_root.join("app").join("apps").join("web").join("src");
    let mut found = collect_web_testids(repo_root);
    for path in walk_files_with_extension(&web_root, "tsx") {
        let text = read_text_lossy(&path);
        found.extend(
            scan_jsx_opening_tags(&text)
                .iter()
                .filter_map(|tag| tag.component_test_id_prop().map(str::to_string)),
        );
        found.extend(web_dynamic_testids_in_text(&text).1);
    }
    found
}

fn is_ident_start_byte(b: u8) -> bool {
    b.is_ascii_alphabetic() || b == b'_'
}

fn extract_first_quoted_arg(text: &str, fn_name: &str, predicate: fn(u8) -> bool) -> Vec<String> {
    let bytes = text.as_bytes();
    let fbytes = fn_name.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos + fbytes.len() <= bytes.len() {
        let Some(rel) = text[pos..].find(fn_name) else {
            break;
        };
        let start = pos + rel;
        if is_word_boundary_before(bytes, start) {
            let mut cur = skip_ascii_ws(bytes, start + fbytes.len());
            if bytes.get(cur) == Some(&b'(') {
                cur = skip_ascii_ws(bytes, cur + 1);
                if bytes.get(cur) == Some(&b'"') {
                    cur += 1;
                    let val_start = cur;
                    while cur < bytes.len() && predicate(bytes[cur]) {
                        cur += 1;
                    }
                    if cur > val_start && bytes.get(cur) == Some(&b'"') {
                        let val_end = cur;
                        cur = skip_ascii_ws(bytes, cur + 1);
                        if bytes.get(cur) == Some(&b',') {
                            out.push(text[val_start..val_end].to_string());
                            pos = cur + 1;
                            continue;
                        }
                    }
                }
            }
        }
        pos = start + 1;
    }
    out
}

fn extract_second_quoted_arg_after_ident(
    text: &str,
    fn_name: &str,
    predicate: fn(u8) -> bool,
) -> Vec<String> {
    let bytes = text.as_bytes();
    let fbytes = fn_name.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos + fbytes.len() <= bytes.len() {
        let Some(rel) = text[pos..].find(fn_name) else {
            break;
        };
        let start = pos + rel;
        if is_word_boundary_before(bytes, start) {
            let mut cur = skip_ascii_ws(bytes, start + fbytes.len());
            if bytes.get(cur) == Some(&b'(') {
                cur = skip_ascii_ws(bytes, cur + 1);
                if bytes.get(cur).is_some_and(|b| is_ident_start_byte(*b)) {
                    cur += 1;
                    while cur < bytes.len() && is_ident_byte(bytes[cur]) {
                        cur += 1;
                    }
                    cur = skip_ascii_ws(bytes, cur);
                    if bytes.get(cur) == Some(&b',') {
                        cur = skip_ascii_ws(bytes, cur + 1);
                        if bytes.get(cur) == Some(&b'"') {
                            cur += 1;
                            let val_start = cur;
                            while cur < bytes.len() && predicate(bytes[cur]) {
                                cur += 1;
                            }
                            if cur > val_start && bytes.get(cur) == Some(&b'"') {
                                let val_end = cur;
                                cur = skip_ascii_ws(bytes, cur + 1);
                                if bytes.get(cur) == Some(&b',') {
                                    out.push(text[val_start..val_end].to_string());
                                    pos = cur + 1;
                                    continue;
                                }
                            }
                        }
                    }
                }
            }
        }
        pos = start + 1;
    }
    out
}

pub fn collect_gpui_ids(repo_root: &Path) -> BTreeSet<String> {
    const GPUI_SOURCE_CRATES: [&str; 5] = [
        "desk-gpui",
        "desk-ui-kit",
        "desk-pane-bots",
        "desk-pane-chat",
        "desk-pane-ops",
    ];
    const GPUI_ID_WRAPPERS: [&str; 14] = [
        "nara_header_tab",
        "render_work_item_draft_field",
        "render_toolbar_icon_button",
        "render_primary_sidebar_row",
        "render_primary_sidebar_row_with_shortcut",
        "composer_chrome",
        "composer_chrome_with_height",
        "render_bots_composer_chrome",
        "room_send_mode_button",
        "context_menu_container",
        "context_menu_scroll_container",
        "context_menu_item_styled",
        "render_page_button",
        "render_modal_close_button",
    ];
    const GPUI_SECOND_ARG_ID_WRAPPERS: [&str; 2] = ["secondary_btn", "small_btn"];
    let crates_root = repo_root
        .join("experiments")
        .join("desk-gpui")
        .join("crates");
    let mut found = BTreeSet::new();
    for crate_name in GPUI_SOURCE_CRATES {
        let gpui_root = crates_root.join(crate_name).join("src");
        for path in walk_files_with_extension(&gpui_root, "rs") {
            let rel = to_rel_posix(&path, &gpui_root);
            if is_rust_test_file(&rel) {
                continue;
            }
            let text = strip_rust_cfg_test(&read_text_lossy(&path));
            for val in extract_quoted_after(&text, ".id(", false, ")", false, is_selector_byte) {
                found.insert(val);
            }
            for wrapper in GPUI_ID_WRAPPERS {
                for val in extract_first_quoted_arg(&text, wrapper, is_selector_byte) {
                    found.insert(val);
                }
            }
            for wrapper in GPUI_SECOND_ARG_ID_WRAPPERS {
                for val in extract_second_quoted_arg_after_ident(&text, wrapper, is_selector_byte) {
                    found.insert(val);
                }
            }
        }
    }
    found
}

pub fn collect_ios_ids(repo_root: &Path) -> BTreeSet<String> {
    let ios_root = repo_root.join("mobile").join("ios");
    let mut found = BTreeSet::new();
    for path in walk_files_with_extension(&ios_root, "swift") {
        let text = read_text_lossy(&path);
        for val in extract_quoted_after(
            &text,
            "accessibilityIdentifier(",
            true,
            ")",
            true,
            is_selector_byte,
        ) {
            found.insert(val);
        }
    }
    found
}

pub fn collect_android_tags(repo_root: &Path) -> BTreeSet<String> {
    let android_root = repo_root.join("mobile").join("android");
    let mut found = BTreeSet::new();
    for path in walk_files_with_extension(&android_root, "kt") {
        let text = read_text_lossy(&path);
        for val in extract_quoted_after(&text, "testTag(", true, ")", true, is_selector_byte) {
            found.insert(val);
        }
    }
    found
}

pub fn is_http_dispatch_file(rel: &str) -> bool {
    if is_rust_test_file(rel) || rel.starts_with("bin/") {
        return false;
    }
    if matches!(
        rel,
        "routes_wave0.rs" | "skills_sync.rs" | "qa_browser/routes.rs"
    ) {
        return true;
    }
    const PREFIXES: [&str; 7] = [
        "routes_batch1/",
        "routes_batch2/",
        "routes_batch3/",
        "routes_batch4/",
        "features/read_api/",
        "features/af_cli/",
        "features/realtime/",
    ];
    PREFIXES.iter().any(|prefix| rel.starts_with(prefix))
}

pub fn normalize_api_subpath(sub: &str) -> Option<String> {
    let cleaned = sub.trim_end_matches('/');
    if cleaned.is_empty() || cleaned == "/api" || cleaned.starts_with("/api/") {
        return None;
    }
    Some(format!("/api{cleaned}"))
}

fn is_word_boundary_before(bytes: &[u8], pos: usize) -> bool {
    pos == 0 || !is_ident_byte(bytes[pos - 1])
}

fn extract_var_eq_paths(
    text: &str,
    var_names: &[&str],
    required_prefix: &str,
    predicate: fn(u8) -> bool,
) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        let mut matched_var = None;
        if is_word_boundary_before(bytes, pos) {
            for var in var_names {
                if bytes[pos..].starts_with(var.as_bytes())
                    && !bytes
                        .get(pos + var.len())
                        .is_some_and(|b| is_ident_byte(*b))
                {
                    matched_var = Some(var.len());
                    break;
                }
            }
        }
        if let Some(vlen) = matched_var {
            let mut cur = skip_ascii_ws(bytes, pos + vlen);
            if bytes[cur..].starts_with(b"==") {
                cur = skip_ascii_ws(bytes, cur + 2);
                if bytes.get(cur) == Some(&b'"') {
                    cur += 1;
                    let val_start = cur;
                    if bytes[cur..].starts_with(required_prefix.as_bytes()) {
                        cur += required_prefix.len();
                        let after_prefix = cur;
                        while cur < bytes.len() && predicate(bytes[cur]) {
                            cur += 1;
                        }
                        if cur > after_prefix && bytes.get(cur) == Some(&b'"') {
                            out.push(text[val_start..cur].to_string());
                            pos = cur + 1;
                            continue;
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    out
}

fn extract_var_call_paths(text: &str) -> Vec<String> {
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        let mut matched_var = None;
        if is_word_boundary_before(bytes, pos) {
            for var in ["path", "trimmed"] {
                if bytes[pos..].starts_with(var.as_bytes()) {
                    matched_var = Some(var.len());
                    break;
                }
            }
        }
        if let Some(vlen) = matched_var {
            let cur = pos + vlen;
            let call_len = if bytes[cur..].starts_with(b".strip_prefix(") {
                Some(".strip_prefix(".len())
            } else if bytes[cur..].starts_with(b".starts_with(") {
                Some(".starts_with(".len())
            } else {
                None
            };
            if let Some(clen) = call_len {
                let mut q = skip_ascii_ws(bytes, cur + clen);
                if bytes.get(q) == Some(&b'"') {
                    q += 1;
                    let val_start = q;
                    if bytes.get(q) == Some(&b'/') {
                        q += 1;
                        let after_slash = q;
                        while q < bytes.len() && is_api_path_byte(bytes[q]) {
                            q += 1;
                        }
                        if q > after_slash && bytes.get(q) == Some(&b'"') {
                            let val_end = q;
                            q = skip_ascii_ws(bytes, q + 1);
                            if bytes.get(q) == Some(&b')') {
                                out.push(text[val_start..val_end].to_string());
                                pos = q + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    out
}

fn match_method_prefix(bytes: &[u8], pos: usize, methods: &[&str]) -> Option<usize> {
    let mut cur = skip_ascii_ws(bytes, pos);
    if bytes.get(cur) == Some(&b'&') {
        cur += 1;
    }
    if !bytes[cur..].starts_with(b"Method::") {
        return None;
    }
    cur += b"Method::".len();
    for m in methods {
        if bytes[cur..].starts_with(m.as_bytes())
            && !bytes.get(cur + m.len()).is_some_and(|b| is_ident_byte(*b))
        {
            return Some(cur + m.len());
        }
    }
    None
}

fn extract_match_method_routes(text: &str) -> Vec<String> {
    const METHODS: [&str; 6] = ["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'('
            && let Some(after_method) = match_method_prefix(bytes, pos + 1, &METHODS)
        {
            let mut cur = skip_ascii_ws(bytes, after_method);
            if bytes.get(cur) == Some(&b',') {
                cur = skip_ascii_ws(bytes, cur + 1);
                if bytes.get(cur) == Some(&b'"') {
                    cur += 1;
                    let val_start = cur;
                    if bytes.get(cur) == Some(&b'/') {
                        cur += 1;
                        let after_slash = cur;
                        while cur < bytes.len() && is_api_path_byte(bytes[cur]) {
                            cur += 1;
                        }
                        if cur > after_slash && bytes.get(cur) == Some(&b'"') {
                            let val_end = cur;
                            cur = skip_ascii_ws(bytes, cur + 1);
                            if bytes.get(cur) == Some(&b')') {
                                out.push(text[val_start..val_end].to_string());
                                pos = cur + 1;
                                continue;
                            }
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    out
}

fn extract_qa_segment_tuples(text: &str) -> Vec<Vec<String>> {
    const METHODS: [&str; 5] = ["GET", "POST", "PUT", "PATCH", "DELETE"];
    let bytes = text.as_bytes();
    let mut out = Vec::new();
    let mut pos = 0usize;

    while pos < bytes.len() {
        if bytes[pos] == b'('
            && let Some(after_method) = match_method_prefix(bytes, pos + 1, &METHODS)
        {
            let mut cur = skip_ascii_ws(bytes, after_method);
            if bytes.get(cur) == Some(&b',') {
                cur = skip_ascii_ws(bytes, cur + 1);
                if bytes.get(cur) == Some(&b'[') {
                    cur += 1;
                    let mut segs = Vec::new();
                    let mut valid = true;
                    loop {
                        cur = skip_ascii_ws(bytes, cur);
                        if bytes.get(cur) == Some(&b']') {
                            cur += 1;
                            break;
                        }
                        if bytes.get(cur) != Some(&b'"') {
                            valid = false;
                            break;
                        }
                        cur += 1;
                        let seg_start = cur;
                        while cur < bytes.len() && is_segment_byte(bytes[cur]) {
                            cur += 1;
                        }
                        if cur == seg_start || bytes.get(cur) != Some(&b'"') {
                            valid = false;
                            break;
                        }
                        segs.push(text[seg_start..cur].to_string());
                        cur += 1;
                        cur = skip_ascii_ws(bytes, cur);
                        if bytes.get(cur) == Some(&b',') {
                            cur += 1;
                        }
                    }
                    if valid && !segs.is_empty() {
                        cur = skip_ascii_ws(bytes, cur);
                        if bytes.get(cur) == Some(&b')') {
                            out.push(segs);
                            pos = cur + 1;
                            continue;
                        }
                    }
                }
            }
        }
        pos += 1;
    }
    out
}

pub fn collect_api_routes(repo_root: &Path) -> BTreeSet<String> {
    let srv_root = repo_root
        .join("server-rs")
        .join("crates")
        .join("af-desk-server")
        .join("src");
    let mut found = BTreeSet::new();
    for path in walk_files_with_extension(&srv_root, "rs") {
        let rel = to_rel_posix(&path, &srv_root);
        if !is_http_dispatch_file(&rel) {
            continue;
        }
        let prod = strip_rust_cfg_test(&read_text_lossy(&path));

        if rel == "routes_wave0.rs" {
            for m in extract_var_eq_paths(&prod, &["path"], "/api/", is_wave0_path_byte) {
                found.insert(m.trim_end_matches('/').to_string());
            }
            continue;
        }

        if rel == "skills_sync.rs" && prod.contains("strip_prefix(\"/skills/sync\")") {
            for sub in extract_match_method_routes(&prod) {
                found.insert(format!("/api/skills/sync{}", sub.trim_end_matches('/')));
            }
            continue;
        }

        if rel == "qa_browser/routes.rs" && prod.contains("strip_prefix(\"/api/qa/\")") {
            for segs in extract_qa_segment_tuples(&prod) {
                found.insert(format!("/api/qa/{}", segs.join("/")));
            }
            continue;
        }

        const BATCH_PREFIXES: [&str; 5] = [
            "routes_batch1/",
            "routes_batch2/",
            "routes_batch3/",
            "features/read_api/",
            "features/af_cli/",
        ];
        if BATCH_PREFIXES.iter().any(|p| rel.starts_with(p)) {
            for sub in extract_var_eq_paths(&prod, &["path", "trimmed"], "/", is_api_path_byte) {
                if let Some(route) = normalize_api_subpath(&sub) {
                    found.insert(route);
                }
            }
            for sub in extract_var_call_paths(&prod) {
                if let Some(route) = normalize_api_subpath(&sub) {
                    found.insert(route);
                }
            }
        }

        if rel == "routes_batch3/bots_platform.rs" {
            for sub in extract_match_method_routes(&prod) {
                if !sub.starts_with("/api/") {
                    found.insert(format!("/api/bots{}", sub.trim_end_matches('/')));
                }
            }
            if prod.contains("sub == \"/rooms\"") {
                found.insert("/api/rooms".to_string());
                found.insert("/api/bots/rooms".to_string());
            }
        }
    }
    found
}

pub fn parse_cited_tokens_str(text: &str) -> Vec<CitedToken> {
    let mut tokens = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let line_no = idx + 1;
        let bytes = line.as_bytes();
        let mut pos = 0usize;
        while pos < bytes.len() {
            if bytes[pos] == b'`' {
                let start = pos + 1;
                if let Some(end_rel) = line[start..].find('`') {
                    let inside = &line[start..start + end_rel];
                    if let Some((kind, value)) = inside.split_once(':')
                        && ALL_KINDS.contains(&kind)
                        && !value.is_empty()
                        && !value.chars().any(char::is_whitespace)
                    {
                        tokens.push(CitedToken {
                            kind: kind.to_string(),
                            value: value.to_string(),
                            line: line_no,
                        });
                    }
                    pos = start + end_rel + 1;
                    continue;
                }
            }
            pos += 1;
        }
    }
    tokens
}

pub fn verify_feature_map(repo_root: &Path, feature_map_path: &Path) -> FeatureMapReport {
    verify_feature_map_with_options(repo_root, feature_map_path, LedgerCheckMode::Warn, None)
}

pub fn verify_feature_map_with_options(
    repo_root: &Path,
    feature_map_path: &Path,
    ledger_mode: LedgerCheckMode,
    completion_report_path: Option<&Path>,
) -> FeatureMapReport {
    verify_feature_map_with_base(
        repo_root,
        feature_map_path,
        ledger_mode,
        completion_report_path,
        None,
    )
}

pub fn verify_feature_map_with_base(
    repo_root: &Path,
    feature_map_path: &Path,
    ledger_mode: LedgerCheckMode,
    completion_report_path: Option<&Path>,
    base_ref: Option<&str>,
) -> FeatureMapReport {
    if !feature_map_path.is_file() {
        return FeatureMapReport {
            ok: false,
            error: Some(format!(
                "Feature map not found: {}",
                feature_map_path.display()
            )),
            feature_map: None,
            total_cited_occurrences: None,
            unique_counts: None,
            live_catalog_counts: None,
            empty_kinds: None,
            counts: Some(BTreeMap::new()),
            missing: Vec::new(),
            ledger: None,
            web_controls: None,
        };
    }

    let raw_map = match fs::read_to_string(feature_map_path) {
        Ok(text) => text,
        Err(err) => {
            return FeatureMapReport {
                ok: false,
                error: Some(format!(
                    "Failed to read feature map {}: {err}",
                    feature_map_path.display()
                )),
                feature_map: None,
                total_cited_occurrences: None,
                unique_counts: None,
                live_catalog_counts: None,
                empty_kinds: None,
                counts: Some(BTreeMap::new()),
                missing: Vec::new(),
                ledger: None,
                web_controls: None,
            };
        }
    };
    let cited = parse_cited_tokens_str(&raw_map);

    let mut live_sets: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    live_sets.insert("testid", collect_citable_web_testids(repo_root));
    live_sets.insert("gpui-id", collect_gpui_ids(repo_root));
    live_sets.insert("ios-id", collect_ios_ids(repo_root));
    live_sets.insert("android-tag", collect_android_tags(repo_root));
    live_sets.insert("api", collect_api_routes(repo_root));

    let mut unique_by_kind: BTreeMap<&str, BTreeSet<String>> =
        ALL_KINDS.iter().map(|k| (*k, BTreeSet::new())).collect();
    let mut missing = Vec::new();
    let mut seen_missing: BTreeSet<(String, String)> = BTreeSet::new();

    for token in &cited {
        if let Some(bucket) = unique_by_kind.get_mut(token.kind.as_str()) {
            bucket.insert(token.value.clone());
        }
        let exists = live_sets
            .get(token.kind.as_str())
            .is_some_and(|set| set.contains(&token.value));
        if !exists {
            let key = (token.kind.clone(), token.value.clone());
            if seen_missing.insert(key) {
                missing.push(MissingToken {
                    kind: token.kind.clone(),
                    value: token.value.clone(),
                    line: token.line,
                });
            }
        }
    }

    let empty_kinds: Vec<String> = REQUIRED_NON_EMPTY_KINDS
        .iter()
        .filter(|k| unique_by_kind.get(**k).is_none_or(BTreeSet::is_empty))
        .map(|k| (*k).to_string())
        .collect();

    let counts: BTreeMap<String, usize> = ALL_KINDS
        .iter()
        .map(|k| {
            (
                k.to_string(),
                unique_by_kind.get(k).map_or(0, BTreeSet::len),
            )
        })
        .collect();
    let live_counts: BTreeMap<String, usize> = ALL_KINDS
        .iter()
        .map(|k| (k.to_string(), live_sets.get(k).map_or(0, BTreeSet::len)))
        .collect();

    let ledger_report = if ledger_mode == LedgerCheckMode::Off {
        None
    } else {
        Some(verify_feature_map_ledger(
            repo_root,
            &raw_map,
            ledger_mode,
            completion_report_path,
        ))
    };
    let ledger_failed = ledger_report.as_ref().is_some_and(|rep| {
        (rep.mode == LedgerCheckMode::Block && !rep.violations.is_empty())
            || rep.has_completion_binding_violation()
    });
    let web_controls = is_canonical_feature_map(repo_root, feature_map_path).then(|| {
        let mapped: BTreeSet<String> = unique_by_kind.get("testid").cloned().unwrap_or_default();
        audit_web_controls(repo_root, &mapped, base_ref)
    });
    let web_controls_failed = web_controls.as_ref().is_some_and(|w| !w.ok);
    let ok = missing.is_empty() && empty_kinds.is_empty() && !ledger_failed && !web_controls_failed;
    FeatureMapReport {
        ok,
        error: None,
        feature_map: Some(feature_map_path.display().to_string()),
        total_cited_occurrences: Some(cited.len()),
        unique_counts: Some(counts),
        live_catalog_counts: Some(live_counts),
        empty_kinds: Some(empty_kinds),
        counts: None,
        missing,
        ledger: ledger_report,
        web_controls,
    }
}

pub(crate) struct ScopedTempDir {
    pub(crate) path: PathBuf,
}

impl ScopedTempDir {
    pub(crate) fn new(prefix: &str) -> io::Result<Self> {
        let base = env::temp_dir();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        for attempt in 0..64u64 {
            let seq = TEMP_DIR_COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = base.join(format!(
                "{prefix}{}-{nanos:x}-{seq}-{attempt}",
                std::process::id()
            ));
            let mut builder = fs::DirBuilder::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            match builder.create(&dir) {
                Ok(()) => return Ok(Self { path: dir }),
                Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(err) => return Err(err),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "Unable to allocate unique temp directory",
        ))
    }
}

impl Drop for ScopedTempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

pub fn run_self_test(
    repo_root: &Path,
    feature_map_path: &Path,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) -> i32 {
    let clean_report = verify_feature_map(repo_root, feature_map_path);
    if !clean_report.ok {
        let rendered = serde_json::to_string(&clean_report).unwrap_or_default();
        let _ = writeln!(
            stderr,
            "self-test failed: clean feature map did not pass: {rendered}"
        );
        return 1;
    }

    let original = match fs::read_to_string(feature_map_path) {
        Ok(text) => text,
        Err(err) => {
            let _ = writeln!(
                stderr,
                "self-test failed: unable to read feature map: {err}"
            );
            return 1;
        }
    };

    let tmp = match ScopedTempDir::new("af-feature-map-selftest-") {
        Ok(dir) => dir,
        Err(err) => {
            let _ = writeln!(stderr, "self-test failed: unable to create temp dir: {err}");
            return 1;
        }
    };

    for (idx, (kind, value)) in SYNTHETIC_DRIFT_PROBES.iter().enumerate() {
        let probe_path = tmp.path.join(format!("probe-{idx}-{kind}.md"));
        let probe_body = format!("{original}\n\nProbe: `{kind}:{value}`\n");
        if let Err(err) = fs::write(&probe_path, probe_body) {
            let _ = writeln!(stderr, "self-test failed: unable to write probe: {err}");
            return 1;
        }
        let probe_report = verify_feature_map(repo_root, &probe_path);
        if probe_report.ok {
            let _ = writeln!(
                stderr,
                "self-test failed: synthetic missing {kind}:{value} was not rejected"
            );
            return 1;
        }
        let matched = probe_report
            .missing
            .iter()
            .any(|item| item.kind == *kind && item.value == *value);
        if !matched {
            let _ = writeln!(
                stderr,
                "self-test failed: expected {kind}:{value} in missing list"
            );
            return 1;
        }
    }

    let ledger_probe_count = match run_ledger_self_test_probes() {
        Ok(count) => count,
        Err(err) => {
            let _ = writeln!(stderr, "self-test failed: {err}");
            return 1;
        }
    };

    let web_probe_count = match run_web_control_self_test_probes() {
        Ok(count) => count,
        Err(err) => {
            let _ = writeln!(stderr, "self-test failed: {err}");
            return 1;
        }
    };

    let _ = writeln!(
        stdout,
        "PASS: check-feature-map-selectors self-test verified clean map, {}/{} disable-to-fail drift probes, {ledger_probe_count}/{ledger_probe_count} ledger probes, and {web_probe_count}/{web_probe_count} web-control probes.",
        SYNTHETIC_DRIFT_PROBES.len(),
        SYNTHETIC_DRIFT_PROBES.len()
    );
    0
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OutputFormat {
    Text,
    Json,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FeatureMapCliArgs {
    pub repo_root: PathBuf,
    pub feature_map: PathBuf,
    pub format: OutputFormat,
    pub self_test: bool,
    pub ledger_mode: LedgerCheckMode,
    pub completion_report: Option<PathBuf>,
    pub base_ref: Option<String>,
}

pub fn parse_cli_args(args: &[String]) -> Result<Option<FeatureMapCliArgs>, String> {
    let mut repo_root = PathBuf::from(".");
    let mut feature_map = PathBuf::from("docs/qa/desk-feature-map.md");
    let mut format = OutputFormat::Text;
    let mut self_test = false;
    let mut ledger_mode = LedgerCheckMode::Warn;
    let mut completion_report = None;
    let mut base_ref = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-root" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --repo-root".to_string())?;
                repo_root = PathBuf::from(val);
            }
            "--feature-map" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --feature-map".to_string())?;
                feature_map = PathBuf::from(val);
            }
            "--format" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --format".to_string())?;
                format = match val.as_str() {
                    "text" => OutputFormat::Text,
                    "json" => OutputFormat::Json,
                    other => {
                        return Err(format!(
                            "Invalid --format value '{other}' (expected text or json)"
                        ));
                    }
                };
            }
            "--ledger-mode" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --ledger-mode".to_string())?;
                ledger_mode = LedgerCheckMode::parse(val)?;
            }
            "--completion-report" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --completion-report".to_string())?;
                completion_report = Some(PathBuf::from(val));
            }
            "--base" => {
                i += 1;
                let val = args
                    .get(i)
                    .ok_or_else(|| "Missing value for --base".to_string())?;
                base_ref = Some(val.clone());
            }
            "--self-test" => {
                self_test = true;
            }
            "-h" | "--help" => {
                return Ok(None);
            }
            other => {
                return Err(format!("Unknown argument: {other}"));
            }
        }
        i += 1;
    }

    Ok(Some(FeatureMapCliArgs {
        repo_root,
        feature_map,
        format,
        self_test,
        ledger_mode,
        completion_report,
        base_ref,
    }))
}

pub fn run_cli(args: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> i32 {
    let parsed = match parse_cli_args(args) {
        Ok(Some(cfg)) => cfg,
        Ok(None) => {
            let _ = writeln!(
                stdout,
                "Usage: af-feature-map-check [--repo-root <dir>] [--feature-map <file>] [--format text|json] [--ledger-mode warn|block|off] [--completion-report <file>] [--base <git-ref>] [--self-test]"
            );
            return 0;
        }
        Err(msg) => {
            let _ = writeln!(stderr, "ERROR: {msg}");
            return 2;
        }
    };

    let repo_root = fs::canonicalize(&parsed.repo_root).unwrap_or(parsed.repo_root);
    let feature_map_path = if parsed.feature_map.is_absolute() {
        parsed.feature_map
    } else {
        repo_root.join(&parsed.feature_map)
    };
    let completion_report_path = parsed.completion_report.map(|p| {
        if p.is_absolute() {
            p
        } else {
            repo_root.join(p)
        }
    });

    if parsed.self_test {
        return run_self_test(&repo_root, &feature_map_path, stdout, stderr);
    }

    let report = verify_feature_map_with_base(
        &repo_root,
        &feature_map_path,
        parsed.ledger_mode,
        completion_report_path.as_deref(),
        parsed.base_ref.as_deref(),
    );
    match parsed.format {
        OutputFormat::Json => {
            let rendered = serde_json::to_string_pretty(&report).unwrap_or_default();
            let _ = writeln!(stdout, "{rendered}");
        }
        OutputFormat::Text => {
            let selector_ok = report.error.is_none()
                && report.missing.is_empty()
                && report.empty_kinds.as_ref().is_none_or(Vec::is_empty);
            if selector_ok {
                let counts = report.unique_counts.as_ref();
                let count_of = |k: &str| counts.and_then(|c| c.get(k)).copied().unwrap_or(0);
                let _ = writeln!(
                    stdout,
                    "PASS: Nara Feature Map selectors verified (testid={}, gpui-id={}, ios-id={}, android-tag={}, api={})",
                    count_of("testid"),
                    count_of("gpui-id"),
                    count_of("ios-id"),
                    count_of("android-tag"),
                    count_of("api")
                );
            } else {
                let _ = writeln!(
                    stderr,
                    "FAIL: Nara Feature Map selector integrity check failed"
                );
                if let Some(err) = &report.error {
                    let _ = writeln!(stderr, "  error: {err}");
                }
                if let Some(empty) = &report.empty_kinds {
                    for kind in empty {
                        let _ = writeln!(stderr, "  empty category: {kind}");
                    }
                }
                for item in &report.missing {
                    let _ = writeln!(
                        stderr,
                        "  line {}: missing {}:{}",
                        item.line, item.kind, item.value
                    );
                }
            }
            if let Some(ledger) = &report.ledger {
                if ledger.violations.is_empty() {
                    let _ = writeln!(
                        stdout,
                        "PASS [ledger:{:?}]: effect_rows={} hidden_rows={} hidden_annotations={} completion_report_loaded={}",
                        ledger.mode,
                        ledger.effect_rows_checked,
                        ledger.hidden_rows_checked,
                        ledger.hidden_annotations_checked,
                        ledger.completion_report_loaded
                    );
                } else {
                    let blocking = ledger.mode == LedgerCheckMode::Block
                        || ledger.has_completion_binding_violation();
                    let prefix = if blocking { "FAIL" } else { "WARN" };
                    let out: &mut dyn Write = if blocking { stderr } else { stdout };
                    let _ = writeln!(
                        out,
                        "{prefix} [ledger:{:?}]: {} violation(s) (effect_rows={} hidden_rows={} hidden_annotations={} completion_report_loaded={})",
                        ledger.mode,
                        ledger.violations.len(),
                        ledger.effect_rows_checked,
                        ledger.hidden_rows_checked,
                        ledger.hidden_annotations_checked,
                        ledger.completion_report_loaded
                    );
                    for v in &ledger.violations {
                        let _ = writeln!(
                            out,
                            "  [{}] line {} ({}): {}",
                            v.code, v.line, v.feature, v.detail
                        );
                    }
                }
            }
            if let Some(web) = &report.web_controls {
                write_web_controls_text(web, stdout, stderr);
            }
        }
    }

    if report.ok { 0 } else { 1 }
}

fn write_web_controls_text(
    web: &WebControlsReport,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
) {
    let summary = format!(
        "testids={} user_action={} display={} mapped={} unmapped={} baseline={} base_baseline={} unparsed_dynamic={}",
        web.total_testids,
        web.user_action_testids,
        web.display_testids,
        web.mapped_user_action_testids,
        web.unmapped_user_action_testids,
        web.baseline_count,
        web.base_baseline_count
            .map_or_else(|| "-".to_string(), |n| n.to_string()),
        web.unparsed_dynamic_testids
    );
    if web.ok {
        let _ = writeln!(stdout, "PASS [web-controls]: {summary}");
        return;
    }
    let _ = writeln!(stderr, "FAIL [web-controls]: {summary}");
    for id in &web.new_unmapped {
        let _ = writeln!(
            stderr,
            "  new unmapped user-action control `{id}`: cite `testid:{id}` in {CANONICAL_FEATURE_MAP}"
        );
    }
    for id in &web.stale_baseline {
        let _ = writeln!(
            stderr,
            "  stale baseline entry `{id}`: remove it from {} (shrink-only)",
            web.baseline
        );
    }
    for id in &web.grown_baseline {
        let _ = writeln!(
            stderr,
            "  baseline grew with `{id}` against the base ref; {} may only shrink",
            web.baseline
        );
    }
    for err in &web.errors {
        let _ = writeln!(stderr, "  error: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn workspace_repo_root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(Path::parent)
            .and_then(Path::parent)
            .expect("repo root")
            .to_path_buf()
    }

    #[test]
    fn verifies_repo_feature_map_and_skill_bundle_copy() {
        let root = workspace_repo_root();
        let main_map = root.join("docs/qa/desk-feature-map.md");
        let report = verify_feature_map(&root, &main_map);
        assert!(report.ok, "main feature map failed: {report:?}");

        let skill_map = root.join("skills/desk/control-desk/1.0.7/references/desk-feature-map.md");
        let skill_report = verify_feature_map(&root, &skill_map);
        assert!(
            skill_report.ok,
            "skill feature map failed: {skill_report:?}"
        );
    }

    #[test]
    fn self_test_rejects_all_seven_synthetic_drift_probes() {
        let root = workspace_repo_root();
        let main_map = root.join("docs/qa/desk-feature-map.md");
        let mut out = Vec::new();
        let mut err = Vec::new();
        let code = run_self_test(&root, &main_map, &mut out, &mut err);
        assert_eq!(code, 0, "stderr: {}", String::from_utf8_lossy(&err));
        let stdout = String::from_utf8_lossy(&out);
        assert!(stdout.contains("7/7 disable-to-fail drift probes"));
    }

    #[test]
    fn reads_component_test_id_and_template_testids_only_by_exact_name() {
        let tmp = ScopedTempDir::new("af-fm-shapes-").expect("temp dir");
        let root = &tmp.path;

        let web_file = root.join("app/apps/web/src/Shapes.tsx");
        fs::create_dir_all(web_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &web_file,
            r#"export const Shapes = ({ id, kind }) => (
  <>
    <Pick
      label={t("a")}
      options={list.map((d) => ({ value: d.id }))}
      testId="prop-phone"
    />
    <div data-testid={`tmpl-target-${id}`} />
    <div
      data-testid={
        `tmpl-row-${kind}-answer-${ids[`${id}`]}`
      }
    />
    <div testId="intrinsic-prop" />
    <Pick mytestId="other-attr" />
    <div data-testid={`${id}`} />
    <div data-testid={`${id}-suffix`} />
    <div data-testid={`tmpl spaced-${id}`} />
    <div data-testid={`tmpl-call-${id}`.trim()} />
    <Segmented<Mode> testId="typed-phone" />
    <Form.Pick<Record<string, () => void>, { tone: ">" }, "a>b"> testId="typed-nested" />
    <Pick<"> testId='inside-type-text' "> />
  </>
);
export const options = [{ testId: "object-field" }];
"#,
        )
        .expect("write");

        let present = [
            "prop-phone",
            "tmpl-target-*",
            "tmpl-row-*-answer-*",
            "typed-phone",
            "typed-nested",
        ];
        let absent = [
            "prop-ghost",
            "prop-*",
            "tmpl-*",
            "tmpl-target",
            "tmpl-target-abc",
            "tmpl-ghost-*",
            "tmpl-row-*",
            "intrinsic-prop",
            "other-attr",
            "object-field",
            "*",
            "*-suffix",
            "tmpl-call-*",
            "inside-type-text",
        ];
        let fm = root.join("map.md");
        let body: String = present
            .iter()
            .chain(&absent)
            .map(|id| format!("`testid:{id}`\n"))
            .collect();
        fs::write(&fm, body).expect("write");

        let report = verify_feature_map(root, &fm);
        let missing: Vec<&str> = report.missing.iter().map(|m| m.value.as_str()).collect();
        assert_eq!(missing, absent);
    }

    #[test]
    fn scans_colocated_server_and_gpui_feature_directories() {
        let tmp = ScopedTempDir::new("af-fm-coloc-").expect("temp dir");
        let root = &tmp.path;

        let web_file = root.join("app/apps/web/src/App.tsx");
        fs::create_dir_all(web_file.parent().expect("parent")).expect("mkdir");
        fs::write(&web_file, r#"<div data-testid="coloc-web-id" />"#).expect("write");

        let gpui_file = root.join("experiments/desk-gpui/crates/desk-gpui/src/features/qa/pane.rs");
        fs::create_dir_all(gpui_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &gpui_file,
            "fn view() { div().id(\"coloc-gpui-qa-id\"); }\n#[cfg(test)] mod tests { fn t() { div().id(\"test-only-gpui-id\"); } }\n",
        )
        .expect("write");

        let ios_file = root.join("mobile/ios/App.swift");
        fs::create_dir_all(ios_file.parent().expect("parent")).expect("mkdir");
        fs::write(&ios_file, r#"v.accessibilityIdentifier("coloc-ios-id")"#).expect("write");

        let android_file = root.join("mobile/android/App.kt");
        fs::create_dir_all(android_file.parent().expect("parent")).expect("mkdir");
        fs::write(&android_file, r#"Modifier.testTag("coloc-android-tag")"#).expect("write");

        let read_api_file =
            root.join("server-rs/crates/af-desk-server/src/features/read_api/projects.rs");
        fs::create_dir_all(read_api_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &read_api_file,
            "pub fn route(path: &str) { if path == \"/projects\" || path.starts_with(\"/sessions\") {} }\n",
        )
        .expect("write");

        let af_cli_file = root.join("server-rs/crates/af-desk-server/src/features/af_cli/cli.rs");
        fs::create_dir_all(af_cli_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &af_cli_file,
            "pub fn route(trimmed: &str) { if trimmed == \"/af/status\" {} }\n",
        )
        .expect("write");

        let realtime_file =
            root.join("server-rs/crates/af-desk-server/src/features/realtime/ws_hub.rs");
        fs::create_dir_all(realtime_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &realtime_file,
            "pub fn route(path: &str) { if path == \"/dry-run\" {} }\n",
        )
        .expect("write");

        let fm = root.join("map.md");
        fs::write(
            &fm,
            "`testid:coloc-web-id` `gpui-id:coloc-gpui-qa-id` `ios-id:coloc-ios-id` `android-tag:coloc-android-tag` `api:/api/projects` `api:/api/sessions` `api:/api/af/status`\n",
        )
        .expect("write");

        let report = verify_feature_map(root, &fm);
        assert!(report.ok, "colocated report failed: {report:?}");

        let gpui_ids = collect_gpui_ids(root);
        assert!(gpui_ids.contains("coloc-gpui-qa-id"));
        assert!(!gpui_ids.contains("test-only-gpui-id"));

        let api_routes = collect_api_routes(root);
        assert!(api_routes.contains("/api/projects"));
        assert!(api_routes.contains("/api/sessions"));
        assert!(api_routes.contains("/api/af/status"));
        assert!(!api_routes.contains("/api/dry-run"));
    }

    #[test]
    fn extracts_gpui_ids_from_wrapper_calls_only() {
        let tmp = ScopedTempDir::new("af-fm-gpui-wrappers-").expect("temp dir");
        let root = &tmp.path;

        let gpui_file =
            root.join("experiments/desk-gpui/crates/desk-gpui/src/project_header_bar.rs");
        fs::create_dir_all(gpui_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &gpui_file,
            r#"
fn render(dynamic_id: &'static str) {
    div().id("direct-gpui-id");
    nara_header_tab(
        "wrapper-tab-id",
        "not-an-id-label",
        true,
        palette,
    );
    nara_header_tab(dynamic_id, "ignored-tab-label", false, palette);
    other_nara_header_tab("wrong-fn-id", "ignored", true, palette);
    self.render_work_item_draft_field(
        "wrapper-field-id",
        WorkItemDraftField::Title,
        "ignored-placeholder",
        window,
        palette,
        cx,
    );
    self.render_work_item_draft_field(
        dynamic_id,
        WorkItemDraftField::Constraint,
        "ignored-dynamic-placeholder",
        window,
        palette,
        cx,
    );
    self.other_render_work_item_draft_field(
        "wrong-method-id",
        WorkItemDraftField::Title,
        "ignored",
        window,
        palette,
        cx,
    );
    render_primary_sidebar_row_with_shortcut(
        "wrapper-sidebar-shortcut-id",
        IconName::SquarePen,
        "ignored-shortcut-label",
        false,
        None,
        Some("cmd-n"),
        palette,
    );
    context_menu_container("wrapper-context-menu-id", palette);
    secondary_btn(palette, "wrapper-secondary-btn-id", "ignored-secondary-label", false, cb);
    secondary_btn("not-ident-first", "ignored-after-str-secondary", "ignored", false, cb);
    secondary_btn(palette, dynamic_id, "ignored-secondary-dyn-label", false, cb);
    secondary_btn(palette, ("ignored-secondary-tuple", 0), "ignored", false, cb);
    other_secondary_btn(palette, "wrong-secondary-prefix", "ignored", false, cb);
    small_btn(palette, "wrapper-small-btn-id", "ignored-small-label", cb);
    small_btn("not-ident-first", "ignored-after-str-small", "ignored", cb);
    small_btn(palette, dynamic_id, "ignored-small-dyn-label", cb);
    small_btn(palette, ("ignored-small-tuple", 0), "ignored", cb);
    cli_small_btn(palette, "wrong-small-prefix", "ignored", cb);
}
#[cfg(test)]
mod tests {
    fn t() {
        nara_header_tab("test-only-tab-id", "ignored", true, palette);
        small_btn(palette, "test-only-small-btn", "ignored", cb);
    }
}
"#,
        )
        .expect("write");

        let ui_kit_file =
            root.join("experiments/desk-gpui/crates/desk-ui-kit/src/nara/shell_parts.rs");
        fs::create_dir_all(ui_kit_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &ui_kit_file,
            "fn f() { div().id(\"ui-kit-direct-id\"); }\n#[cfg(test)] mod tests { fn t() { div().id(\"ui-kit-test-id\"); } }\n",
        )
        .expect("write");

        let pane_file = root.join("experiments/desk-gpui/crates/desk-pane-chat/src/lib.rs");
        fs::create_dir_all(pane_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &pane_file,
            "fn f() { div().id(\"pane-chat-direct-id\"); }\n",
        )
        .expect("write");

        let protocol_file = root.join("experiments/desk-gpui/crates/desk-protocol/src/lib.rs");
        fs::create_dir_all(protocol_file.parent().expect("parent")).expect("mkdir");
        fs::write(
            &protocol_file,
            "fn f() { div().id(\"protocol-ignored-id\"); }\n",
        )
        .expect("write");

        let gpui_ids = collect_gpui_ids(root);
        for expected in [
            "direct-gpui-id",
            "wrapper-tab-id",
            "wrapper-field-id",
            "wrapper-sidebar-shortcut-id",
            "wrapper-context-menu-id",
            "wrapper-secondary-btn-id",
            "wrapper-small-btn-id",
            "ui-kit-direct-id",
            "pane-chat-direct-id",
        ] {
            assert!(gpui_ids.contains(expected), "missing {expected}");
        }
        for unexpected in [
            "not-an-id-label",
            "ignored-tab-label",
            "wrong-fn-id",
            "ignored-placeholder",
            "ignored-dynamic-placeholder",
            "wrong-method-id",
            "ignored-shortcut-label",
            "ignored-secondary-label",
            "not-ident-first",
            "ignored-after-str-secondary",
            "ignored-secondary-dyn-label",
            "ignored-secondary-tuple",
            "wrong-secondary-prefix",
            "ignored-small-label",
            "ignored-after-str-small",
            "ignored-small-dyn-label",
            "ignored-small-tuple",
            "wrong-small-prefix",
            "test-only-tab-id",
            "test-only-small-btn",
            "ui-kit-test-id",
            "protocol-ignored-id",
        ] {
            assert!(!gpui_ids.contains(unexpected), "unexpected {unexpected}");
        }
    }
}
