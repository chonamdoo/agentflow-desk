use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::Violation;
use crate::diff::{
    DiffSource, FileDiff, FileStatus, HunkLine, load_git_batch_blobs_map_lossy, run_git,
    validate_git_ref_arg,
};
use crate::lexer::{Language, LexedFile, lex_source};
use crate::text::{is_word_end, is_word_start, parallel_flat_map};

pub const DS_PART_MOUNTED_RULE: &str = "ds-part-must-be-mounted";
pub const DS_SHARED_PARTS_RULE: &str = "ds-shared-parts-shrink-only";
pub const DS_SHARED_PARTS_MANIFEST: &str = "design/tokens/shared-parts.json";
pub const DS_SHARED_PARTS_LIST: &str = "tools/ds-shared-parts-pending.txt";
pub const DS_SHARED_PARTS_RULE_SOURCE: &str =
    "server-rs/crates/af-adr-lint/src/rules/ds_shared_parts.rs";
pub const DS_GUARD_DISABLE_ENV: &str = "AF_DS_GUARD_OFF";
pub const UNSHIP_TRIGGER: &str = "remove ds_shared_parts.rs, design/tokens/shared-parts.json checks, and tools/ds-shared-parts-pending.txt once platform compilers enforce DS-only imports across all 4 platforms and the pending list stays empty for 3 consecutive months";

const UI_PRODUCT_ROOTS: [&str; 4] = [
    "app/apps/web/src/",
    "experiments/desk-gpui/crates/",
    "mobile/android/app/src/main/",
    "mobile/android/core/",
];
const IOS_PRODUCT_ROOT: &str = "mobile/ios/Packages/AgentFlowKit/Sources/";
const NON_PRODUCT_DIRS: [&str; 14] = [
    "tests",
    "test",
    "__tests__",
    "androidTest",
    "testFixtures",
    "testing",
    "UITests",
    "Tests",
    "e2e",
    "fixtures",
    "gallery",
    "generated",
    "benches",
    "examples",
];
const BARREL_FILES: [&str; 2] = [
    "app/apps/web/src/components/ui/design-system.ts",
    "app/apps/web/src/components/nara/index.ts",
];
const REMEDY: &str = "mount the canonical Design System part from design/tokens/shared-parts.json instead of declaring a duplicate (ADR-0008)";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsPlatformPart {
    pub platform: String,
    pub canonical_path: String,
    pub symbol: String,
    pub search_roots: Vec<String>,
    pub exclude_prefixes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsSharedPart {
    pub id: String,
    pub label: String,
    pub forbidden_suffixes: Vec<String>,
    pub platforms: Vec<DsPlatformPart>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DsSharedPartsManifest {
    pub parts: Vec<DsSharedPart>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DsDuplicateUse {
    pub count: usize,
    pub first_line: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CanonicalPartState {
    MissingFile,
    MissingDeclaration,
    Declared,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct StagedOverlay {
    contents: BTreeMap<String, String>,
    deleted: BTreeSet<String>,
}

fn is_unstaged_overlay_relevant(path: &str) -> bool {
    path == DS_SHARED_PARTS_MANIFEST
        || path == DS_SHARED_PARTS_LIST
        || (is_ui_product_file(path) && Language::from_path(path).is_some())
}

fn unstaged_modified_or_deleted_paths(repo_root: &Path) -> Vec<String> {
    let Ok(output) = std::process::Command::new("git")
        .current_dir(repo_root)
        .args([
            "-c",
            "core.quotepath=false",
            "diff",
            "--name-only",
            "-z",
            "--no-ext-diff",
        ])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect()
}

impl StagedOverlay {
    pub(crate) fn from_diff(
        repo_root: &Path,
        file_diffs: &[FileDiff],
        contents: &[Option<String>],
    ) -> Self {
        let mut overlay = Self::default();
        for diff in file_diffs {
            if matches!(diff.status, FileStatus::Deleted | FileStatus::Renamed)
                && let Some(old_path) = diff.old_path.as_deref()
            {
                overlay.deleted.insert(old_path.to_string());
            }
        }
        for (diff, content) in file_diffs.iter().zip(contents.iter()) {
            if diff.status == FileStatus::Deleted {
                continue;
            }
            if let Some(new_path) = diff.new_path.as_deref() {
                overlay.deleted.remove(new_path);
                if let Some(src) = content {
                    overlay.contents.insert(new_path.to_string(), src.clone());
                }
            }
        }
        let mut index_paths: Vec<String> = [DS_SHARED_PARTS_MANIFEST, DS_SHARED_PARTS_LIST]
            .into_iter()
            .filter(|path| {
                !overlay.contents.contains_key(*path) && !overlay.deleted.contains(*path)
            })
            .map(ToString::to_string)
            .collect();
        let mut seen: BTreeSet<String> = index_paths.iter().cloned().collect();
        for path in unstaged_modified_or_deleted_paths(repo_root) {
            if is_unstaged_overlay_relevant(&path)
                && !overlay.contents.contains_key(&path)
                && !overlay.deleted.contains(&path)
                && seen.insert(path.clone())
            {
                index_paths.push(path);
            }
        }
        if !index_paths.is_empty() {
            let fetched = load_git_batch_blobs_map_lossy(repo_root, "", &index_paths);
            for path in index_paths {
                if let Some(blob) = fetched.get(&path) {
                    overlay.contents.insert(path, blob.clone());
                } else {
                    overlay.deleted.insert(path);
                }
            }
        }
        overlay
    }

    fn read<'a>(&'a self, repo_root: &Path, rel: &str) -> Option<Cow<'a, str>> {
        if let Some(content) = self.contents.get(rel) {
            return Some(Cow::Borrowed(content.as_str()));
        }
        if self.deleted.contains(rel) {
            return None;
        }
        fs::read_to_string(repo_root.join(rel)).ok().map(Cow::Owned)
    }

    fn exists(&self, repo_root: &Path, rel: &str) -> bool {
        if self.contents.contains_key(rel) {
            return true;
        }
        if self.deleted.contains(rel) {
            return false;
        }
        repo_root.join(rel).is_file()
    }
}

#[derive(Debug, Clone)]
pub(crate) struct DsDiffContext {
    pub(crate) diff_paths: Vec<String>,
    pub(crate) overlay: Option<StagedOverlay>,
}

impl DsDiffContext {
    fn should_check_mounts(&self, manifest: &DsSharedPartsManifest) -> bool {
        self.diff_paths
            .iter()
            .any(|path| is_ui_product_file(path) || is_part_file_path(path, manifest))
    }
}

pub(crate) fn is_disabled() -> bool {
    is_disabled_with(|key| env::var(key).ok())
}

pub fn is_disabled_with(get: impl Fn(&str) -> Option<String>) -> bool {
    [DS_GUARD_DISABLE_ENV, "AFDESK_B_OFF", "AF_B_OFF"]
        .into_iter()
        .any(|key| get(key).as_deref() == Some("1"))
}

fn read_repo_file<'a>(
    repo_root: &Path,
    rel: &str,
    overlay: Option<&'a StagedOverlay>,
) -> Option<Cow<'a, str>> {
    match overlay {
        Some(ov) => ov.read(repo_root, rel),
        None => fs::read_to_string(repo_root.join(rel)).ok().map(Cow::Owned),
    }
}

fn repo_file_exists(repo_root: &Path, rel: &str, overlay: Option<&StagedOverlay>) -> bool {
    match overlay {
        Some(ov) => ov.exists(repo_root, rel),
        None => repo_root.join(rel).is_file(),
    }
}

fn parse_string_array(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    let Some(val) = obj.get(key) else {
        return Err(format!("missing field `{key}`"));
    };
    let arr = val
        .as_array()
        .ok_or_else(|| format!("field `{key}` must be an array of strings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| format!("field `{key}` must contain only strings"))?;
        if s.trim().is_empty() {
            return Err(format!("field `{key}` must not contain empty strings"));
        }
        out.push(s.to_string());
    }
    Ok(out)
}

fn parse_non_empty_str(obj: &serde_json::Map<String, Value>, key: &str) -> Result<String, String> {
    let val = obj
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("missing string field `{key}`"))?;
    if val.trim().is_empty() {
        return Err(format!("field `{key}` must not be empty"));
    }
    Ok(val.to_string())
}

pub fn parse_shared_parts_manifest(raw: &str) -> Result<DsSharedPartsManifest, String> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|err| format!("failed to parse {DS_SHARED_PARTS_MANIFEST}: {err}"))?;
    let root_obj = root
        .as_object()
        .ok_or_else(|| format!("{DS_SHARED_PARTS_MANIFEST} root must be an object"))?;
    let schema = parse_non_empty_str(root_obj, "schema")?;
    if schema != "agentflow.design.shared-parts.v1" {
        return Err(format!(
            "unsupported schema `{schema}` in {DS_SHARED_PARTS_MANIFEST}"
        ));
    }
    let parts_val = root_obj
        .get("parts")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{DS_SHARED_PARTS_MANIFEST} missing `parts` array"))?;
    if parts_val.is_empty() {
        return Err(format!(
            "{DS_SHARED_PARTS_MANIFEST} `parts` must not be empty"
        ));
    }
    let mut parts = Vec::with_capacity(parts_val.len());
    let mut seen_ids = BTreeSet::new();
    for entry in parts_val {
        let obj = entry
            .as_object()
            .ok_or_else(|| "each entry in `parts` must be an object".to_string())?;
        let id = parse_non_empty_str(obj, "id")?;
        if !seen_ids.insert(id.clone()) {
            return Err(format!(
                "duplicate part id `{id}` in {DS_SHARED_PARTS_MANIFEST}"
            ));
        }
        let label = parse_non_empty_str(obj, "label")?;
        let forbidden_suffixes = parse_string_array(obj, "forbidden_suffixes")?;
        if forbidden_suffixes.is_empty() {
            return Err(format!(
                "part `{id}` `forbidden_suffixes` must not be empty"
            ));
        }
        let platforms_obj = obj
            .get("platforms")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("part `{id}` missing `platforms` object"))?;
        if platforms_obj.is_empty() {
            return Err(format!("part `{id}` `platforms` must not be empty"));
        }
        let mut platforms = Vec::with_capacity(platforms_obj.len());
        for (platform, pval) in platforms_obj {
            let pobj = pval
                .as_object()
                .ok_or_else(|| format!("part `{id}.{platform}` must be an object"))?;
            let canonical_path = parse_non_empty_str(pobj, "canonical_path")?;
            let symbol = parse_non_empty_str(pobj, "symbol")?;
            let search_roots = parse_string_array(pobj, "search_roots")?;
            if search_roots.is_empty() {
                return Err(format!(
                    "part `{id}.{platform}` `search_roots` must not be empty"
                ));
            }
            let exclude_prefixes = parse_string_array(pobj, "exclude_prefixes")?;
            platforms.push(DsPlatformPart {
                platform: platform.clone(),
                canonical_path,
                symbol,
                search_roots,
                exclude_prefixes,
            });
        }
        parts.push(DsSharedPart {
            id,
            label,
            forbidden_suffixes,
            platforms,
        });
    }
    Ok(DsSharedPartsManifest { parts })
}

fn is_ui_product_file(path: &str) -> bool {
    let in_root = UI_PRODUCT_ROOTS.iter().any(|root| path.starts_with(root))
        || path.starts_with(IOS_PRODUCT_ROOT);
    if !in_root {
        return false;
    }
    let mut segments: Vec<&str> = path.split('/').collect();
    let file = segments.pop().unwrap_or_default();
    let is_test_file = file.contains(".test.")
        || file.contains(".spec.")
        || file == "tests.rs"
        || file.ends_with("_tests.rs");
    !is_test_file
        && !segments
            .iter()
            .any(|dir| NON_PRODUCT_DIRS.contains(dir) || dir.ends_with("Tests"))
}

fn is_barrel_file(path: &str) -> bool {
    BARREL_FILES.contains(&path)
}

fn matches_prefix(path: &str, prefix: &str) -> bool {
    path == prefix
        || path
            .strip_prefix(prefix)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn is_excluded_for_platform(path: &str, spec: &DsPlatformPart) -> bool {
    path == spec.canonical_path
        || spec
            .exclude_prefixes
            .iter()
            .any(|prefix| matches_prefix(path, prefix))
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn skip_ws(bytes: &[u8], mut idx: usize) -> usize {
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    idx
}

fn read_ident_span(bytes: &[u8], start: usize) -> Option<(&str, usize)> {
    let begin = skip_ws(bytes, start);
    if begin >= bytes.len() || !(bytes[begin].is_ascii_alphabetic() || bytes[begin] == b'_') {
        return None;
    }
    let mut idx = begin;
    while idx < bytes.len() && is_ident_char(bytes[idx]) {
        idx += 1;
    }
    let name = std::str::from_utf8(&bytes[begin..idx]).ok()?;
    Some((name, idx))
}

fn skip_balanced(bytes: &[u8], start: usize, open: u8, close: u8) -> Option<usize> {
    if bytes.get(start) != Some(&open) {
        return None;
    }
    let mut depth = 0usize;
    let mut idx = start;
    while idx < bytes.len() {
        if bytes[idx] == open {
            depth += 1;
        } else if bytes[idx] == close {
            if close == b'>' && idx > start && matches!(bytes[idx - 1], b'=' | b'-') {
                idx += 1;
                continue;
            }
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx + 1);
            }
        }
        idx += 1;
    }
    None
}

fn extract_kotlin_fun_name_span(bytes: &[u8], start: usize) -> Option<(&str, usize, usize)> {
    let mut idx = skip_ws(bytes, start);
    if bytes.get(idx) == Some(&b'<') {
        idx = skip_balanced(bytes, idx, b'<', b'>')?;
    }
    let first_start = skip_ws(bytes, idx);
    let (mut last, mut cursor) = read_ident_span(bytes, first_start)?;
    let mut last_start = first_start;
    loop {
        cursor = skip_ws(bytes, cursor);
        if bytes.get(cursor) == Some(&b'<') {
            cursor = skip_balanced(bytes, cursor, b'<', b'>')?;
            cursor = skip_ws(bytes, cursor);
        }
        if bytes.get(cursor) == Some(&b'?') {
            cursor = skip_ws(bytes, cursor + 1);
        }
        if bytes.get(cursor) != Some(&b'.') {
            return Some((last, last_start, last_start + last.len()));
        }
        let member_start = skip_ws(bytes, cursor + 1);
        let (member, next) = read_ident_span(bytes, member_start)?;
        last = member;
        last_start = member_start;
        cursor = next;
    }
}

fn extract_kotlin_fun_name(bytes: &[u8], start: usize) -> Option<(&str, usize)> {
    let (name, _name_start, cursor) = extract_kotlin_fun_name_span(bytes, start)?;
    Some((name, cursor))
}

fn find_ts_initializer_rhs(bytes: &[u8], after_name: usize) -> Option<usize> {
    let mut idx = skip_ws(bytes, after_name);
    if bytes.get(idx) == Some(&b':') {
        let mut paren = 0usize;
        let mut angle = 0usize;
        let mut bracket = 0usize;
        let mut brace = 0usize;
        idx += 1;
        while idx < bytes.len() {
            match bytes[idx] {
                b'(' => paren += 1,
                b')' => paren = paren.saturating_sub(1),
                b'[' => bracket += 1,
                b']' => bracket = bracket.saturating_sub(1),
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'<' => angle += 1,
                b'>' => {
                    if idx > 0 && bytes[idx - 1] != b'=' {
                        angle = angle.saturating_sub(1);
                    }
                }
                b'=' if paren == 0 && angle == 0 && bracket == 0 && brace == 0 => {
                    let prev = idx.checked_sub(1).and_then(|p| bytes.get(p)).copied();
                    let next = bytes.get(idx + 1).copied();
                    if matches!(prev, Some(b'=' | b'!' | b'<' | b'>'))
                        || matches!(next, Some(b'=' | b'>'))
                    {
                        idx += 1;
                        continue;
                    }
                    return Some(skip_ws(bytes, idx + 1));
                }
                b';' if paren == 0 && angle == 0 && bracket == 0 && brace == 0 => {
                    return None;
                }
                _ => {}
            }
            idx += 1;
        }
        return None;
    }
    if bytes.get(idx) == Some(&b'=') {
        let next = bytes.get(idx + 1).copied();
        if !matches!(next, Some(b'=' | b'>')) {
            return Some(skip_ws(bytes, idx + 1));
        }
    }
    None
}

fn starts_with_arrow_after_params(bytes: &[u8], paren_start: usize) -> bool {
    let Some(after_paren) = skip_balanced(bytes, paren_start, b'(', b')') else {
        return false;
    };
    let mut idx = skip_ws(bytes, after_paren);
    if bytes.get(idx) == Some(&b':') {
        let mut paren = 0usize;
        let mut angle = 0usize;
        let mut bracket = 0usize;
        let mut brace = 0usize;
        idx += 1;
        while idx < bytes.len() {
            match bytes[idx] {
                b'(' => paren += 1,
                b')' => paren = paren.saturating_sub(1),
                b'[' => bracket += 1,
                b']' => bracket = bracket.saturating_sub(1),
                b'{' => brace += 1,
                b'}' => brace = brace.saturating_sub(1),
                b'<' => angle += 1,
                b'>' => {
                    if idx > 0 && bytes[idx - 1] != b'=' {
                        angle = angle.saturating_sub(1);
                    }
                }
                b'=' if paren == 0
                    && angle == 0
                    && bracket == 0
                    && brace == 0
                    && bytes.get(idx + 1) == Some(&b'>') =>
                {
                    return true;
                }
                b';' if paren == 0 && angle == 0 && bracket == 0 && brace == 0 => return false,
                _ => {}
            }
            idx += 1;
        }
        return false;
    }
    bytes.get(idx) == Some(&b'=') && bytes.get(idx + 1) == Some(&b'>')
}

fn is_ts_component_wrapper_call(bytes: &[u8], start: usize) -> bool {
    let Some((ident, after_ident)) = read_ident_span(bytes, start) else {
        return false;
    };
    let (wrapper, after_wrapper) = if ident == "React" {
        let dot = skip_ws(bytes, after_ident);
        if bytes.get(dot) != Some(&b'.') {
            return false;
        }
        let Some(pair) = read_ident_span(bytes, dot + 1) else {
            return false;
        };
        pair
    } else {
        (ident, after_ident)
    };
    if !matches!(wrapper, "memo" | "forwardRef" | "lazy") {
        return false;
    }
    let mut idx = skip_ws(bytes, after_wrapper);
    if bytes.get(idx) == Some(&b'<') {
        let Some(after_type_args) = skip_balanced(bytes, idx, b'<', b'>') else {
            return false;
        };
        idx = skip_ws(bytes, after_type_args);
    }
    bytes.get(idx) == Some(&b'(')
}

fn is_ts_component_initializer(bytes: &[u8], after_name: usize) -> bool {
    let Some(mut idx) = find_ts_initializer_rhs(bytes, after_name) else {
        return false;
    };
    if let Some((word, after_word)) = read_ident_span(bytes, idx)
        && word == "async"
    {
        idx = skip_ws(bytes, after_word);
    }
    if bytes.get(idx) == Some(&b'(') {
        return starts_with_arrow_after_params(bytes, idx);
    }
    if bytes.get(idx) == Some(&b'<') {
        let Some(after_generics) = skip_balanced(bytes, idx, b'<', b'>') else {
            return false;
        };
        let next = skip_ws(bytes, after_generics);
        return bytes.get(next) == Some(&b'(') && starts_with_arrow_after_params(bytes, next);
    }
    if is_ts_component_wrapper_call(bytes, idx) {
        return true;
    }
    if let Some((word, after_word)) = read_ident_span(bytes, idx) {
        if word == "function" {
            return true;
        }
        let arrow = skip_ws(bytes, after_word);
        if bytes.get(arrow) == Some(&b'=') && bytes.get(arrow + 1) == Some(&b'>') {
            return true;
        }
    }
    false
}

fn mask_test_ranges(lexed: &LexedFile) -> String {
    let mut bytes = lexed.code_no_strings.as_bytes().to_vec();
    for range in &lexed.test_ranges {
        let start = range.start.min(bytes.len());
        let end = range.end.min(bytes.len());
        for b in &mut bytes[start..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    }
    String::from_utf8(bytes).unwrap_or_default()
}

struct NonTestCode<'a> {
    text: Cow<'a, str>,
    line_starts: &'a [usize],
}

impl<'a> NonTestCode<'a> {
    fn from_lexed(lexed: &'a LexedFile) -> Self {
        let text = if lexed.test_ranges.is_empty() {
            Cow::Borrowed(lexed.code_no_strings.as_str())
        } else {
            Cow::Owned(mask_test_ranges(lexed))
        };
        Self {
            text,
            line_starts: &lexed.line_starts,
        }
    }

    fn line_of_offset(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= offset)
    }
}

fn ts_import_export_brace_ranges(code: &str) -> Vec<(usize, usize)> {
    let bytes = code.as_bytes();
    let mut ranges = Vec::new();
    for kw in ["import", "export"] {
        for (at, _) in code.match_indices(kw) {
            let end = at + kw.len();
            if !is_word_start(bytes, at) || !is_word_end(bytes, end) {
                continue;
            }
            if at > 0 && matches!(bytes[at - 1], b'.' | b':') {
                continue;
            }
            let mut idx = skip_ws(bytes, end);
            if let Some((word, after_word)) = read_ident_span(bytes, idx) {
                if word == "type" {
                    idx = skip_ws(bytes, after_word);
                    if bytes.get(idx) == Some(&b'{') {
                        if let Some(close) = skip_balanced(bytes, idx, b'{', b'}') {
                            ranges.push((idx, close));
                        }
                        continue;
                    }
                    if kw == "import"
                        && let Some((_, after_default)) = read_ident_span(bytes, idx)
                    {
                        idx = skip_ws(bytes, after_default);
                        if bytes.get(idx) == Some(&b',') {
                            idx = skip_ws(bytes, idx + 1);
                        }
                    }
                } else if kw == "import" {
                    idx = skip_ws(bytes, after_word);
                    if bytes.get(idx) == Some(&b',') {
                        idx = skip_ws(bytes, idx + 1);
                    }
                }
            }
            if bytes.get(idx) == Some(&b'{')
                && let Some(close) = skip_balanced(bytes, idx, b'{', b'}')
            {
                ranges.push((idx, close));
            }
        }
    }
    ranges
}

fn find_declared_symbols_with_lines(
    non_test: &NonTestCode<'_>,
    language: Language,
    include_extra_types: bool,
) -> Vec<(String, usize)> {
    let code = non_test.text.as_ref();
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let excluded_ranges = if matches!(language, Language::TsJs { .. }) {
        ts_import_export_brace_ranges(code)
    } else {
        Vec::new()
    };
    let keywords: &[(&str, bool)] = match (language, include_extra_types) {
        (Language::Rust, false) => &[("fn", false), ("struct", false)],
        (Language::Rust, true) => &[
            ("fn", false),
            ("struct", false),
            ("enum", false),
            ("trait", false),
            ("type", false),
        ],
        (Language::TsJs { .. }, false) => &[
            ("function", false),
            ("class", false),
            ("const", true),
            ("let", true),
        ],
        (Language::TsJs { .. }, true) => &[
            ("function", false),
            ("class", false),
            ("const", true),
            ("let", true),
            ("interface", false),
            ("type", false),
        ],
        (Language::Kotlin, false) => &[("fun", false), ("class", false), ("object", false)],
        (Language::Kotlin, true) => &[
            ("fun", false),
            ("class", false),
            ("object", false),
            ("interface", false),
        ],
        (Language::Swift, false) => &[("struct", false), ("class", false), ("func", false)],
        (Language::Swift, true) => &[
            ("struct", false),
            ("class", false),
            ("enum", false),
            ("func", false),
            ("actor", false),
            ("protocol", false),
        ],
        (Language::Python, _) => return out,
    };
    for &(kw, is_ts_binding) in keywords {
        for (at, _) in code.match_indices(kw) {
            if !excluded_ranges.is_empty()
                && excluded_ranges.iter().any(|&(s, e)| at >= s && at < e)
            {
                continue;
            }
            let end = at + kw.len();
            if !is_word_start(bytes, at) || !is_word_end(bytes, end) {
                continue;
            }
            if at > 0 && matches!(bytes[at - 1], b'.' | b':') {
                continue;
            }
            if matches!(language, Language::TsJs { .. })
                && kw == "type"
                && code[..at]
                    .trim_end()
                    .rsplit(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
                    .next()
                    == Some("import")
            {
                continue;
            }
            let Some(next) = bytes.get(end).copied() else {
                continue;
            };
            if !next.is_ascii_whitespace() {
                continue;
            }
            let parsed = if language == Language::Kotlin && kw == "fun" {
                extract_kotlin_fun_name(bytes, end)
            } else {
                read_ident_span(bytes, end)
            };
            let Some((name, after_name)) = parsed else {
                continue;
            };
            if is_ts_binding {
                if !name.as_bytes().first().is_some_and(u8::is_ascii_uppercase) {
                    continue;
                }
                if !is_ts_component_initializer(bytes, after_name) {
                    continue;
                }
            }
            out.push((name.to_string(), non_test.line_of_offset(at)));
        }
    }
    out
}

pub fn has_canonical_symbol_declaration(language: Language, source: &str, symbol: &str) -> bool {
    let lexed = lex_source(language, source);
    has_canonical_symbol_declaration_lexed(language, &lexed, symbol)
}

fn has_canonical_symbol_declaration_lexed(
    language: Language,
    lexed: &LexedFile,
    symbol: &str,
) -> bool {
    let non_test = NonTestCode::from_lexed(lexed);
    find_declared_symbols_with_lines(&non_test, language, true)
        .into_iter()
        .any(|(name, _)| name == symbol)
}

pub fn count_duplicate_declarations(
    language: Language,
    source: &str,
    forbidden_suffixes: &[String],
) -> (usize, usize) {
    let lexed = lex_source(language, source);
    count_duplicate_declarations_lexed(language, &lexed, forbidden_suffixes)
}

fn count_duplicate_declarations_lexed(
    language: Language,
    lexed: &LexedFile,
    forbidden_suffixes: &[String],
) -> (usize, usize) {
    let non_test = NonTestCode::from_lexed(lexed);
    let mut count = 0usize;
    let mut first_line = 0usize;
    for (name, line_no) in find_declared_symbols_with_lines(&non_test, language, false) {
        if forbidden_suffixes
            .iter()
            .any(|suffix| name.ends_with(suffix.as_str()))
        {
            count += 1;
            first_line = if first_line == 0 {
                line_no
            } else {
                first_line.min(line_no)
            };
        }
    }
    (count, first_line)
}

fn brace_delta(code: &str) -> isize {
    let mut delta = 0isize;
    for b in code.bytes() {
        if b == b'{' {
            delta += 1;
        } else if b == b'}' {
            delta -= 1;
        }
    }
    delta
}

fn starts_with_keyword_word(text: &str, kw: &str) -> bool {
    text.strip_prefix(kw)
        .is_some_and(|rest| rest.is_empty() || !is_ident_char(rest.as_bytes()[0]))
}

fn is_rust_use_start(trimmed: &str) -> bool {
    let mut rest = trimmed;
    if let Some(after_pub) = rest.strip_prefix("pub")
        && (after_pub.is_empty()
            || after_pub.starts_with(char::is_whitespace)
            || after_pub.starts_with('('))
    {
        rest = after_pub.trim_start();
        if rest.starts_with('(')
            && let Some(end) = skip_balanced(rest.as_bytes(), 0, b'(', b')')
        {
            rest = rest[end..].trim_start();
        }
    }
    starts_with_keyword_word(rest, "use")
}

fn is_ts_import_or_reexport_start(trimmed: &str) -> bool {
    if let Some(after_import) = trimmed.strip_prefix("import") {
        let next = after_import.as_bytes().first().copied();
        if matches!(next, Some(b' ' | b'\t' | b'{' | b'*')) {
            return true;
        }
    }
    if let Some(after_export) = trimmed.strip_prefix("export") {
        let rest = after_export.trim_start();
        if rest.starts_with('{') || rest.starts_with('*') {
            return true;
        }
        if let Some(after_type) = rest.strip_prefix("type")
            && after_type.trim_start().starts_with('{')
        {
            return true;
        }
    }
    false
}

fn is_preceded_by_decl_keyword(code: &str, at: usize, language: Language) -> bool {
    let before = code[..at].trim_end();
    if before.is_empty() {
        return false;
    }
    let bytes = before.as_bytes();
    let mut start = bytes.len();
    while start > 0 && is_ident_char(bytes[start - 1]) {
        start -= 1;
    }
    let prev = &before[start..];
    match language {
        Language::Rust => matches!(
            prev,
            "fn" | "struct" | "enum" | "trait" | "impl" | "type" | "mod"
        ),
        Language::TsJs { .. } => {
            matches!(prev, "function" | "class" | "interface" | "type" | "enum")
        }
        Language::Kotlin => {
            matches!(prev, "fun" | "class" | "object" | "interface" | "typealias")
        }
        Language::Swift => matches!(
            prev,
            "struct" | "class" | "enum" | "func" | "protocol" | "extension" | "actor" | "typealias"
        ),
        Language::Python => false,
    }
}

fn is_jsx_open_tag(before: &str) -> bool {
    let Some(before_lt) = before.strip_suffix('<') else {
        return false;
    };
    !before_lt
        .as_bytes()
        .last()
        .is_some_and(|&b| is_ident_char(b))
}

fn is_swift_metatype_member(after_dot: &str) -> bool {
    read_ident_span(after_dot.as_bytes(), 0)
        .is_some_and(|(member, _)| matches!(member, "self" | "Type"))
}

fn strip_rust_path_prefix(before: &str) -> &str {
    let mut cur = before.trim_end();
    while let Some(without_colons) = cur.strip_suffix("::") {
        let s = without_colons.trim_end();
        let bytes = s.as_bytes();
        let mut start = bytes.len();
        while start > 0 && is_ident_char(bytes[start - 1]) {
            start -= 1;
        }
        if start == bytes.len() {
            return without_colons.trim_end();
        }
        cur = s[..start].trim_end();
    }
    cur
}

fn is_rust_type_brace_position(before: &str) -> bool {
    let prefix = strip_rust_path_prefix(before);
    if prefix.ends_with("->") {
        return true;
    }
    if prefix.ends_with(':') && !prefix.ends_with("::") {
        let clause = prefix.rsplit(['{', ';']).next().unwrap_or(prefix);
        return clause
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .any(|tok| matches!(tok, "where" | "trait" | "impl"));
    }
    false
}

fn is_kotlin_fun_decl_at(full_code: &str, abs_at: usize, symbol_len: usize) -> bool {
    let bytes = full_code.as_bytes();
    let mut cursor = abs_at;
    while cursor > 0 {
        cursor -= 1;
        let b = bytes[cursor];
        if matches!(b, b'{' | b'}' | b';') {
            return false;
        }
        if b == b'f'
            && bytes.get(cursor..cursor + 3) == Some(b"fun")
            && is_word_start(bytes, cursor)
            && is_word_end(bytes, cursor + 3)
            && (cursor == 0 || !matches!(bytes[cursor - 1], b'.' | b':'))
        {
            if let Some((_, name_start, name_end)) = extract_kotlin_fun_name_span(bytes, cursor + 3)
            {
                return name_start == abs_at && name_end == abs_at + symbol_len;
            }
            return false;
        }
    }
    false
}

fn matches_mount_syntax(
    language: Language,
    code: &str,
    at: usize,
    symbol_len: usize,
    prev_non_test_trimmed: Option<&str>,
    next_non_test_trimmed: Option<&str>,
) -> bool {
    if is_preceded_by_decl_keyword(code, at, language) {
        return false;
    }
    let before = code[..at].trim_end();
    let raw_after = code[at + symbol_len..].trim_start();
    let after = if raw_after.is_empty() {
        next_non_test_trimmed.unwrap_or("")
    } else {
        raw_after
    };
    match language {
        Language::TsJs { .. } => {
            is_jsx_open_tag(before) || after.starts_with('(') || after.starts_with("?.(")
        }
        Language::Rust => {
            let rust_before = if strip_rust_path_prefix(before).is_empty() {
                prev_non_test_trimmed.unwrap_or("")
            } else {
                before
            };
            after.starts_with('(')
                || (after.starts_with('{') && !is_rust_type_brace_position(rust_before))
                || after.starts_with("::")
                || after.starts_with('.')
        }
        Language::Kotlin => {
            after.starts_with('(')
                || after.starts_with('{')
                || after.starts_with("::")
                || after.starts_with('.')
        }
        Language::Swift => {
            after.starts_with('(')
                || after.starts_with('{')
                || after
                    .strip_prefix('.')
                    .is_some_and(|rest| !is_swift_metatype_member(rest))
        }
        Language::Python => false,
    }
}

pub fn has_live_mount_call(language: Language, source: &str, symbol: &str) -> bool {
    let lexed = lex_source(language, source);
    has_live_mount_call_lexed(language, &lexed, symbol)
}

fn has_live_mount_call_lexed(language: Language, lexed: &LexedFile, symbol: &str) -> bool {
    if symbol.is_empty() {
        return false;
    }
    let non_test = NonTestCode::from_lexed(lexed);
    let full_code = non_test.text.as_ref();
    let lines: Vec<&str> = full_code.split('\n').collect();
    let mut in_import = false;
    let mut import_depth = 0isize;
    for (idx, &code) in lines.iter().enumerate() {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            continue;
        }
        match language {
            Language::TsJs { .. } => {
                if !in_import && is_ts_import_or_reexport_start(trimmed) {
                    in_import = true;
                    import_depth = 0;
                }
                if in_import {
                    import_depth += brace_delta(code);
                    let has_from = trimmed.match_indices("from").any(|(at, _)| {
                        is_word_start(trimmed.as_bytes(), at)
                            && is_word_end(trimmed.as_bytes(), at + 4)
                    });
                    let ends_import = trimmed.contains(';')
                        || has_from
                        || (!trimmed.ends_with(',')
                            && !trimmed.ends_with('{')
                            && !trimmed.ends_with("from"));
                    if import_depth <= 0 && ends_import {
                        in_import = false;
                        import_depth = 0;
                    }
                    continue;
                }
            }
            Language::Rust => {
                if !in_import && is_rust_use_start(trimmed) {
                    in_import = true;
                    import_depth = 0;
                }
                if in_import {
                    import_depth += brace_delta(code);
                    if import_depth <= 0 && trimmed.contains(';') {
                        in_import = false;
                        import_depth = 0;
                    }
                    continue;
                }
            }
            Language::Kotlin => {
                if starts_with_keyword_word(trimmed, "import")
                    || starts_with_keyword_word(trimmed, "package")
                {
                    continue;
                }
            }
            Language::Swift => {
                if starts_with_keyword_word(trimmed, "import")
                    || trimmed.starts_with("@testable import")
                {
                    continue;
                }
            }
            Language::Python => return false,
        }
        if !code.contains(symbol) {
            continue;
        }
        let line_start = non_test.line_starts.get(idx).copied().unwrap_or(0);
        let prev_trimmed = lines[..idx]
            .iter()
            .rev()
            .map(|prev| prev.trim())
            .find(|line| !line.is_empty());
        let next_trimmed = lines[idx + 1..]
            .iter()
            .map(|next| next.trim())
            .find(|line| !line.is_empty());
        let bytes = code.as_bytes();
        let hit = code.match_indices(symbol).any(|(at, _)| {
            is_word_start(bytes, at)
                && is_word_end(bytes, at + symbol.len())
                && matches_mount_syntax(
                    language,
                    code,
                    at,
                    symbol.len(),
                    prev_trimmed,
                    next_trimmed,
                )
                && (language != Language::Kotlin
                    || !is_kotlin_fun_decl_at(full_code, line_start + at, symbol.len()))
        });
        if hit {
            return true;
        }
    }
    false
}

fn is_part_file_path(path: &str, manifest: &DsSharedPartsManifest) -> bool {
    if path == DS_SHARED_PARTS_MANIFEST || path == DS_SHARED_PARTS_LIST {
        return true;
    }
    manifest.parts.iter().any(|part| {
        part.platforms
            .iter()
            .any(|spec| is_excluded_for_platform(path, spec))
    })
}

pub fn should_check_mounts_for_diff(
    file_diffs: &[FileDiff],
    manifest: &DsSharedPartsManifest,
) -> bool {
    file_diffs.iter().any(|diff| {
        [diff.old_path.as_deref(), diff.new_path.as_deref()]
            .into_iter()
            .flatten()
            .any(|path| is_ui_product_file(path) || is_part_file_path(path, manifest))
    })
}

struct ScanSummary {
    duplicates: BTreeMap<String, DsDuplicateUse>,
    mounted_keys: BTreeSet<(usize, usize)>,
    canonical_states: BTreeMap<(usize, usize), CanonicalPartState>,
}

fn scan_repo_files(
    repo_root: &Path,
    tracked: &[String],
    manifest: &DsSharedPartsManifest,
    check_mounts: bool,
    overlay: Option<&StagedOverlay>,
) -> ScanSummary {
    let mut canonical_index: BTreeMap<&str, Vec<(usize, usize)>> = BTreeMap::new();
    if check_mounts {
        for (part_idx, part) in manifest.parts.iter().enumerate() {
            for (plat_idx, spec) in part.platforms.iter().enumerate() {
                canonical_index
                    .entry(spec.canonical_path.as_str())
                    .or_default()
                    .push((part_idx, plat_idx));
            }
        }
    }

    let mut candidate_paths: BTreeSet<&str> = tracked.iter().map(String::as_str).collect();
    if let Some(ov) = overlay {
        candidate_paths.extend(ov.contents.keys().map(String::as_str));
        candidate_paths.retain(|path| !ov.deleted.contains(*path));
    }
    let candidates: Vec<(&str, Language)> = candidate_paths
        .into_iter()
        .filter_map(|path| {
            let lang = Language::from_path(path)?;
            is_ui_product_file(path).then_some((path, lang))
        })
        .collect();

    let results = parallel_flat_map(&candidates, 16, |(path, language), out| {
        let Some(source) = read_repo_file(repo_root, path, overlay) else {
            return;
        };
        let source_str = source.as_ref();
        let canonical_entries = check_mounts.then(|| canonical_index.get(*path)).flatten();
        let mount_candidates: Vec<(usize, usize, &str)> = if check_mounts && !is_barrel_file(path) {
            manifest
                .parts
                .iter()
                .enumerate()
                .flat_map(|(part_idx, part)| {
                    part.platforms
                        .iter()
                        .enumerate()
                        .filter_map(move |(plat_idx, spec)| {
                            (spec
                                .search_roots
                                .iter()
                                .any(|root| matches_prefix(path, root))
                                && !is_excluded_for_platform(path, spec)
                                && source_str.contains(spec.symbol.as_str()))
                            .then_some((part_idx, plat_idx, spec.symbol.as_str()))
                        })
                })
                .collect()
        } else {
            Vec::new()
        };
        let active_suffixes: Vec<String> = if !is_barrel_file(path) {
            manifest
                .parts
                .iter()
                .filter(|part| {
                    !part
                        .platforms
                        .iter()
                        .any(|spec| is_excluded_for_platform(path, spec))
                })
                .flat_map(|part| part.forbidden_suffixes.iter().cloned())
                .filter(|suffix| source_str.contains(suffix.as_str()))
                .collect()
        } else {
            Vec::new()
        };

        if canonical_entries.is_none() && mount_candidates.is_empty() && active_suffixes.is_empty()
        {
            return;
        }

        let lexed = lex_source(*language, &source);
        let mut canonical = Vec::new();
        if let Some(entries) = canonical_entries {
            for &(part_idx, plat_idx) in entries {
                let symbol = manifest.parts[part_idx].platforms[plat_idx].symbol.as_str();
                let state = if has_canonical_symbol_declaration_lexed(*language, &lexed, symbol) {
                    CanonicalPartState::Declared
                } else {
                    CanonicalPartState::MissingDeclaration
                };
                canonical.push(((part_idx, plat_idx), state));
            }
        }
        let mut mounted = Vec::new();
        for (part_idx, plat_idx, symbol) in mount_candidates {
            if has_live_mount_call_lexed(*language, &lexed, symbol) {
                mounted.push((part_idx, plat_idx));
            }
        }
        let mut dup_entry = None;
        if !active_suffixes.is_empty() {
            let (count, first_line) =
                count_duplicate_declarations_lexed(*language, &lexed, &active_suffixes);
            if count > 0 {
                dup_entry = Some(((*path).to_string(), DsDuplicateUse { count, first_line }));
            }
        }
        if !canonical.is_empty() || !mounted.is_empty() || dup_entry.is_some() {
            out.push((canonical, mounted, dup_entry));
        }
    });

    let mut duplicates = BTreeMap::new();
    let mut mounted_keys = BTreeSet::new();
    let mut canonical_states = BTreeMap::new();
    for (canonical, mounted, dup_entry) in results {
        canonical_states.extend(canonical);
        mounted_keys.extend(mounted);
        if let Some((path, entry)) = dup_entry {
            duplicates.insert(path, entry);
        }
    }

    if check_mounts {
        for (part_idx, part) in manifest.parts.iter().enumerate() {
            for (plat_idx, spec) in part.platforms.iter().enumerate() {
                if canonical_states.contains_key(&(part_idx, plat_idx)) {
                    continue;
                }
                let state = if !repo_file_exists(repo_root, &spec.canonical_path, overlay) {
                    CanonicalPartState::MissingFile
                } else if let (Some(lang), Some(source)) = (
                    Language::from_path(&spec.canonical_path),
                    read_repo_file(repo_root, &spec.canonical_path, overlay),
                ) {
                    if has_canonical_symbol_declaration(lang, &source, &spec.symbol) {
                        CanonicalPartState::Declared
                    } else {
                        CanonicalPartState::MissingDeclaration
                    }
                } else {
                    CanonicalPartState::MissingDeclaration
                };
                canonical_states.insert((part_idx, plat_idx), state);
            }
        }
    }

    ScanSummary {
        duplicates,
        mounted_keys,
        canonical_states,
    }
}

fn list_violation(line: usize, message: String) -> Violation {
    Violation {
        rule: DS_SHARED_PARTS_RULE,
        path: DS_SHARED_PARTS_LIST.to_string(),
        line,
        message,
    }
}

fn manifest_violation(message: String) -> Violation {
    Violation {
        rule: DS_SHARED_PARTS_RULE,
        path: DS_SHARED_PARTS_MANIFEST.to_string(),
        line: 1,
        message,
    }
}

fn mount_violation(path: String, message: String) -> Violation {
    Violation {
        rule: DS_PART_MOUNTED_RULE,
        path,
        line: 1,
        message,
    }
}

fn parse_entry(raw: &str) -> Option<(&str, usize)> {
    let (path, count) = raw.trim().rsplit_once(' ')?;
    let count: usize = count.parse().ok()?;
    (count > 0 && !path.trim().is_empty()).then_some((path.trim(), count))
}

pub fn check_ds_shared_parts_state(
    duplicates: &BTreeMap<String, DsDuplicateUse>,
    list: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(list_violation(
            1,
            format!(
                "missing {DS_SHARED_PARTS_LIST}; lower its counts instead of deleting it (ADR-0008)"
            ),
        ));
        return;
    };
    let mut listed: BTreeMap<&str, usize> = BTreeMap::new();
    for (index, raw) in list.lines().enumerate() {
        let line = index + 1;
        if raw.trim().is_empty() {
            continue;
        }
        let Some((path, count)) = parse_entry(raw) else {
            violations.push(list_violation(
                line,
                format!("malformed entry `{raw}`; expected `<path> <count>`"),
            ));
            continue;
        };
        if listed.insert(path, count).is_some() {
            violations.push(list_violation(line, format!("duplicate entry `{path}`")));
            continue;
        }
        let actual = duplicates.get(path).map_or(0, |found| found.count);
        if actual < count {
            violations.push(list_violation(
                line,
                format!(
                    "`{path}` now has {actual} duplicate DS declaration(s), not {count}; lower or remove this line so the list shrinks (ADR-0008)"
                ),
            ));
        }
    }
    for (path, found) in duplicates {
        let allowed = listed.get(path.as_str()).copied().unwrap_or(0);
        if found.count > allowed {
            violations.push(Violation {
                rule: DS_SHARED_PARTS_RULE,
                path: path.clone(),
                line: found.first_line,
                message: format!(
                    "found {} duplicate DS component declaration(s) outside canonical module, {allowed} allowed; {REMEDY}. {DS_SHARED_PARTS_LIST} may only shrink",
                    found.count
                ),
            });
        }
    }
}

pub fn check_ds_parts_mounted_state(
    manifest: &DsSharedPartsManifest,
    canonical_states: &BTreeMap<(usize, usize), CanonicalPartState>,
    mounted_keys: &BTreeSet<(usize, usize)>,
    violations: &mut Vec<Violation>,
) {
    for (part_idx, part) in manifest.parts.iter().enumerate() {
        for (plat_idx, spec) in part.platforms.iter().enumerate() {
            match canonical_states
                .get(&(part_idx, plat_idx))
                .copied()
                .unwrap_or(CanonicalPartState::MissingFile)
            {
                CanonicalPartState::MissingFile => {
                    violations.push(mount_violation(
                        spec.canonical_path.clone(),
                        format!(
                            "canonical DS part `{}` ({}, `{}`) declared in {DS_SHARED_PARTS_MANIFEST} does not exist (ADR-0008)",
                            part.id, spec.platform, spec.symbol
                        ),
                    ));
                    continue;
                }
                CanonicalPartState::MissingDeclaration => {
                    violations.push(mount_violation(
                        spec.canonical_path.clone(),
                        format!(
                            "canonical DS part `{}` ({}, `{}`) is not declared in non-test code of `{}` (ADR-0008)",
                            part.id, spec.platform, spec.symbol, spec.canonical_path
                        ),
                    ));
                    continue;
                }
                CanonicalPartState::Declared => {}
            }
            if !mounted_keys.contains(&(part_idx, plat_idx)) {
                violations.push(mount_violation(
                    spec.canonical_path.clone(),
                    format!(
                        "canonical DS part `{}` ({}, `{}`) is not mounted by any non-test feature/screen caller outside its design-system directory (ADR-0008)",
                        part.id, spec.platform, spec.symbol
                    ),
                ));
            }
        }
    }
}

pub(crate) fn check_ds_shared_parts_repo_with_tracked(
    repo_root: &Path,
    tracked: &[String],
    force_check_mounts: bool,
    diff_ctx: Option<&DsDiffContext>,
    violations: &mut Vec<Violation>,
) {
    if is_disabled() {
        return;
    }
    let overlay = diff_ctx.and_then(|ctx| ctx.overlay.as_ref());
    let manifest_exists = repo_file_exists(repo_root, DS_SHARED_PARTS_MANIFEST, overlay);
    let list_exists = repo_file_exists(repo_root, DS_SHARED_PARTS_LIST, overlay);
    let rule_source_exists = repo_root.join(DS_SHARED_PARTS_RULE_SOURCE).is_file();
    if !force_check_mounts && !manifest_exists && !list_exists && !rule_source_exists {
        return;
    }
    let Some(raw_manifest) = read_repo_file(repo_root, DS_SHARED_PARTS_MANIFEST, overlay) else {
        violations.push(mount_violation(
            DS_SHARED_PARTS_MANIFEST.to_string(),
            format!("missing {DS_SHARED_PARTS_MANIFEST} while DS shared-parts guard is enabled (ADR-0008)"),
        ));
        return;
    };
    let manifest = match parse_shared_parts_manifest(&raw_manifest) {
        Ok(manifest) => manifest,
        Err(err) => {
            violations.push(mount_violation(DS_SHARED_PARTS_MANIFEST.to_string(), err));
            return;
        }
    };
    let check_mounts =
        force_check_mounts || diff_ctx.is_some_and(|ctx| ctx.should_check_mounts(&manifest));
    let summary = scan_repo_files(repo_root, tracked, &manifest, check_mounts, overlay);
    if check_mounts {
        check_ds_parts_mounted_state(
            &manifest,
            &summary.canonical_states,
            &summary.mounted_keys,
            violations,
        );
    }
    let list = read_repo_file(repo_root, DS_SHARED_PARTS_LIST, overlay);
    check_ds_shared_parts_state(&summary.duplicates, list.as_deref(), violations);
}

fn removed_entries(file_diff: &FileDiff) -> BTreeMap<&str, usize> {
    file_diff
        .hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .filter_map(|line| match line {
            HunkLine::Removed { text } => parse_entry(text),
            _ => None,
        })
        .collect()
}

fn path_before_rename<'a>(file_diffs: &'a [FileDiff], path: &'a str) -> &'a str {
    file_diffs
        .iter()
        .filter(|diff| diff.status == FileStatus::Renamed)
        .find(|diff| diff.new_path.as_deref() == Some(path))
        .and_then(|diff| diff.old_path.as_deref())
        .unwrap_or(path)
}

pub fn check_ds_shared_parts_list_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    if is_disabled() {
        return;
    }
    let bootstrap = file_diffs.iter().any(|diff| {
        diff.status == FileStatus::Added
            && diff.new_path.as_deref() == Some(DS_SHARED_PARTS_RULE_SOURCE)
    });
    for file_diff in file_diffs.iter().filter(|diff| {
        [&diff.old_path, &diff.new_path]
            .into_iter()
            .any(|path| path.as_deref() == Some(DS_SHARED_PARTS_LIST))
    }) {
        if file_diff.is_binary
            || matches!(file_diff.status, FileStatus::Deleted | FileStatus::Renamed)
            || (file_diff.status == FileStatus::Added && !bootstrap)
        {
            violations.push(list_violation(
                1,
                format!(
                    "{DS_SHARED_PARTS_LIST} may only be edited as text to lower or remove lines; it may not be deleted, renamed, replaced by a binary, or created without {DS_SHARED_PARTS_RULE_SOURCE} (ADR-0008)"
                ),
            ));
            continue;
        }
        if file_diff.status != FileStatus::Modified {
            continue;
        }
        let removed = removed_entries(file_diff);
        for (line, text) in file_diff.added_lines() {
            let shrinks = parse_entry(text).is_some_and(|(path, count)| {
                let before = path_before_rename(file_diffs, path);
                let limit = removed.get(before).copied().unwrap_or(0);
                count < limit || (before != path && count == limit)
            });
            if !shrinks {
                violations.push(list_violation(
                    line,
                    format!("added line `{text}` grows {DS_SHARED_PARTS_LIST}; {REMEDY}"),
                ));
            }
        }
    }
}

struct RawPlatformSpec {
    is_valid_object: bool,
    canonical_path: String,
    symbol: String,
    search_roots: Vec<String>,
    exclude_prefixes: Vec<String>,
}

struct RawPartEntry {
    forbidden_suffixes: Vec<String>,
    platforms: BTreeMap<String, RawPlatformSpec>,
}

struct RawRegistry {
    parts: BTreeMap<String, RawPartEntry>,
    duplicate_ids: Vec<String>,
}

fn read_opt_string_vec(
    obj: &serde_json::Map<String, Value>,
    key: &str,
) -> Result<Vec<String>, String> {
    let Some(val) = obj.get(key) else {
        return Ok(Vec::new());
    };
    let arr = val
        .as_array()
        .ok_or_else(|| format!("field `{key}` must be an array of strings"))?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item
            .as_str()
            .ok_or_else(|| format!("field `{key}` must contain only strings"))?;
        out.push(s.to_string());
    }
    Ok(out)
}

fn parse_raw_registry(raw: &str) -> Result<RawRegistry, String> {
    let root: Value = serde_json::from_str(raw)
        .map_err(|err| format!("failed to parse {DS_SHARED_PARTS_MANIFEST}: {err}"))?;
    let root_obj = root
        .as_object()
        .ok_or_else(|| format!("{DS_SHARED_PARTS_MANIFEST} root must be an object"))?;
    let parts_arr = root_obj
        .get("parts")
        .and_then(Value::as_array)
        .ok_or_else(|| format!("{DS_SHARED_PARTS_MANIFEST} missing `parts` array"))?;
    if parts_arr.is_empty() {
        return Err(format!(
            "{DS_SHARED_PARTS_MANIFEST} `parts` must not be empty"
        ));
    }
    let mut parts = BTreeMap::new();
    let mut duplicate_ids = Vec::new();
    for entry in parts_arr {
        let obj = entry
            .as_object()
            .ok_or_else(|| "each entry in `parts` must be an object".to_string())?;
        let id = parse_non_empty_str(obj, "id")?;
        let forbidden_suffixes = read_opt_string_vec(obj, "forbidden_suffixes")?;
        let mut platforms = BTreeMap::new();
        if let Some(p_obj) = obj.get("platforms").and_then(Value::as_object) {
            for (platform, pval) in p_obj {
                let spec = match pval.as_object() {
                    Some(sobj) => RawPlatformSpec {
                        is_valid_object: !sobj.is_empty(),
                        canonical_path: sobj
                            .get("canonical_path")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        symbol: sobj
                            .get("symbol")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string(),
                        search_roots: read_opt_string_vec(sobj, "search_roots")?,
                        exclude_prefixes: read_opt_string_vec(sobj, "exclude_prefixes")?,
                    },
                    None => RawPlatformSpec {
                        is_valid_object: false,
                        canonical_path: String::new(),
                        symbol: String::new(),
                        search_roots: Vec::new(),
                        exclude_prefixes: Vec::new(),
                    },
                };
                platforms.insert(platform.clone(), spec);
            }
        }
        if parts.contains_key(&id) {
            duplicate_ids.push(id);
            continue;
        }
        parts.insert(
            id,
            RawPartEntry {
                forbidden_suffixes,
                platforms,
            },
        );
    }
    Ok(RawRegistry {
        parts,
        duplicate_ids,
    })
}

fn is_valid_registry_path(raw: &str) -> bool {
    !raw.is_empty()
        && raw.trim() == raw
        && !raw.trim_end_matches('/').is_empty()
        && !raw.split('/').any(|seg| seg == "..")
}

fn paths_overlap(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    let b = b.trim_end_matches('/');
    if a.is_empty() || b.is_empty() {
        return false;
    }
    matches_prefix(a, b) || matches_prefix(b, a)
}

fn exclude_prefix_is_subsumed(candidate: &str, base_prefixes: &[String]) -> bool {
    if !is_valid_registry_path(candidate) {
        return false;
    }
    base_prefixes
        .iter()
        .any(|old| is_valid_registry_path(old) && matches_prefix(candidate, old))
}

fn path_allowed_for_base_platform(path: &str, base_spec: &RawPlatformSpec) -> bool {
    exclude_prefix_is_subsumed(path, &base_spec.exclude_prefixes)
        || (is_valid_registry_path(&base_spec.canonical_path) && path == base_spec.canonical_path)
}

pub fn check_ds_shared_parts_manifest_diff(
    base_raw: Option<&str>,
    current_raw: &str,
    violations: &mut Vec<Violation>,
) {
    let current = match parse_raw_registry(current_raw) {
        Ok(reg) => reg,
        Err(err) => {
            violations.push(manifest_violation(err));
            return;
        }
    };
    for dup_id in &current.duplicate_ids {
        violations.push(manifest_violation(format!(
            "duplicate shared part id `{dup_id}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
        )));
    }
    let Some(base_str) = base_raw else {
        for (id, cur_part) in &current.parts {
            for (platform, cur_spec) in &cur_part.platforms {
                for prefix in &cur_spec.exclude_prefixes {
                    if !is_valid_registry_path(prefix) {
                        violations.push(manifest_violation(format!(
                            "shared part `{id}.{platform}` has invalid `exclude_prefixes` entry `{prefix}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                        )));
                    }
                }
            }
        }
        return;
    };
    let base = match parse_raw_registry(base_str) {
        Ok(reg) => reg,
        Err(err) => {
            violations.push(manifest_violation(format!(
                "failed to parse base {DS_SHARED_PARTS_MANIFEST}: {err} (ADR-0008)"
            )));
            return;
        }
    };

    for (id, cur_part) in &current.parts {
        if base.parts.contains_key(id) {
            continue;
        }
        for (platform, cur_spec) in &cur_part.platforms {
            for prefix in &cur_spec.exclude_prefixes {
                if !is_valid_registry_path(prefix) {
                    violations.push(manifest_violation(format!(
                        "new shared part `{id}.{platform}` has invalid `exclude_prefixes` entry `{prefix}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                    )));
                }
            }
        }
    }

    for (id, base_part) in &base.parts {
        let Some(cur_part) = current.parts.get(id) else {
            violations.push(manifest_violation(format!(
                "shared part `{id}` was removed from {DS_SHARED_PARTS_MANIFEST}; registry may only grow or strengthen (ADR-0008)"
            )));
            continue;
        };
        let cur_suffixes: BTreeSet<&str> = cur_part
            .forbidden_suffixes
            .iter()
            .map(String::as_str)
            .collect();
        for suffix in &base_part.forbidden_suffixes {
            if !cur_suffixes.contains(suffix.as_str()) {
                violations.push(manifest_violation(format!(
                    "shared part `{id}` removed `forbidden_suffixes` entry `{suffix}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                )));
            }
        }
        for (platform, base_spec) in &base_part.platforms {
            let Some(cur_spec) = cur_part.platforms.get(platform) else {
                violations.push(manifest_violation(format!(
                    "platform `{platform}` mapping for shared part `{id}` was removed from {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                )));
                continue;
            };
            if !cur_spec.is_valid_object {
                violations.push(manifest_violation(format!(
                    "platform `{platform}` mapping for shared part `{id}` must be a non-empty object in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                )));
                continue;
            }
            if !base_spec.canonical_path.is_empty()
                && cur_spec.canonical_path != base_spec.canonical_path
            {
                violations.push(manifest_violation(format!(
                    "shared part `{id}.{platform}` changed `canonical_path` from `{}` to `{}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)",
                    base_spec.canonical_path, cur_spec.canonical_path
                )));
            } else if cur_spec.canonical_path.trim().is_empty() {
                violations.push(manifest_violation(format!(
                    "shared part `{id}.{platform}` must have a non-empty `canonical_path` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                )));
            }
            if !base_spec.symbol.is_empty() && cur_spec.symbol != base_spec.symbol {
                violations.push(manifest_violation(format!(
                    "shared part `{id}.{platform}` changed `symbol` from `{}` to `{}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)",
                    base_spec.symbol, cur_spec.symbol
                )));
            } else if cur_spec.symbol.trim().is_empty() {
                violations.push(manifest_violation(format!(
                    "shared part `{id}.{platform}` must have a non-empty `symbol` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                )));
            }
            let cur_roots: BTreeSet<&str> =
                cur_spec.search_roots.iter().map(String::as_str).collect();
            for root in &base_spec.search_roots {
                if !cur_roots.contains(root.as_str()) {
                    violations.push(manifest_violation(format!(
                        "shared part `{id}.{platform}` removed `search_roots` entry `{root}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                    )));
                }
            }
            for prefix in &cur_spec.exclude_prefixes {
                if !exclude_prefix_is_subsumed(prefix, &base_spec.exclude_prefixes) {
                    violations.push(manifest_violation(format!(
                        "shared part `{id}.{platform}` expanded `exclude_prefixes` with `{prefix}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                    )));
                }
            }
        }
        for (platform, cur_spec) in &cur_part.platforms {
            if base_part.platforms.contains_key(platform) {
                continue;
            }
            if !cur_spec.is_valid_object {
                violations.push(manifest_violation(format!(
                    "new platform `{platform}` mapping for shared part `{id}` must be a non-empty object in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                )));
                continue;
            }
            if !is_valid_registry_path(&cur_spec.canonical_path) {
                violations.push(manifest_violation(format!(
                    "new platform `{platform}` for shared part `{id}` has invalid `canonical_path` `{}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)",
                    cur_spec.canonical_path
                )));
            } else {
                for (base_plat, base_spec) in &base_part.platforms {
                    if base_spec
                        .search_roots
                        .iter()
                        .any(|root| paths_overlap(&cur_spec.canonical_path, root))
                        && !path_allowed_for_base_platform(&cur_spec.canonical_path, base_spec)
                    {
                        violations.push(manifest_violation(format!(
                            "new platform `{id}.{platform}` `canonical_path` `{}` overlaps existing platform `{id}.{base_plat}` search_roots in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)",
                            cur_spec.canonical_path
                        )));
                    }
                }
            }
            for prefix in &cur_spec.exclude_prefixes {
                if !is_valid_registry_path(prefix) {
                    violations.push(manifest_violation(format!(
                        "new platform `{id}.{platform}` has invalid `exclude_prefixes` entry `{prefix}` in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                    )));
                    continue;
                }
                for (base_plat, base_spec) in &base_part.platforms {
                    if base_spec
                        .search_roots
                        .iter()
                        .any(|root| paths_overlap(prefix, root))
                        && !path_allowed_for_base_platform(prefix, base_spec)
                    {
                        violations.push(manifest_violation(format!(
                            "new platform `{id}.{platform}` `exclude_prefixes` entry `{prefix}` overlaps existing platform `{id}.{base_plat}` search_roots in {DS_SHARED_PARTS_MANIFEST} (ADR-0008)"
                        )));
                    }
                }
            }
        }
    }
}

pub fn check_ds_shared_parts_manifest_shrink_only(
    repo_root: &Path,
    file_diffs: &[FileDiff],
    source: &DiffSource,
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    if is_disabled() {
        return Ok(());
    }
    if !matches!(source, DiffSource::Staged | DiffSource::Base(_)) {
        return Ok(());
    }
    let Some(manifest_diff) = file_diffs.iter().find(|diff| {
        [diff.old_path.as_deref(), diff.new_path.as_deref()]
            .into_iter()
            .any(|path| path == Some(DS_SHARED_PARTS_MANIFEST))
    }) else {
        return Ok(());
    };
    if !repo_root.join(".git").exists() {
        return Ok(());
    }
    if manifest_diff.is_binary
        || matches!(
            manifest_diff.status,
            FileStatus::Deleted | FileStatus::Renamed
        )
    {
        violations.push(manifest_violation(format!(
            "{DS_SHARED_PARTS_MANIFEST} may not be deleted, renamed, or replaced by a binary (ADR-0008)"
        )));
        return Ok(());
    }
    let manifest_paths = [DS_SHARED_PARTS_MANIFEST.to_string()];
    let (base_ref, current_raw) = match source {
        DiffSource::Staged => {
            let staged = load_git_batch_blobs_map_lossy(repo_root, "", &manifest_paths)
                .remove(DS_SHARED_PARTS_MANIFEST);
            ("HEAD".to_string(), staged)
        }
        DiffSource::Base(git_ref) => {
            validate_git_ref_arg(git_ref, "--base")?;
            let merge_base = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "merge-base",
                    git_ref.as_str(),
                    "HEAD",
                ],
            )?
            .trim()
            .to_string();
            if merge_base.is_empty() {
                return Err(format!(
                    "git merge-base returned empty output for {git_ref}"
                ));
            }
            let wt = fs::read_to_string(repo_root.join(DS_SHARED_PARTS_MANIFEST)).ok();
            (merge_base, wt)
        }
        _ => return Ok(()),
    };
    let Some(cur_text) = current_raw else {
        violations.push(manifest_violation(format!(
            "missing {DS_SHARED_PARTS_MANIFEST} while DS shared-parts guard is enabled (ADR-0008)"
        )));
        return Ok(());
    };
    let base_raw = load_git_batch_blobs_map_lossy(repo_root, &base_ref, &manifest_paths)
        .remove(DS_SHARED_PARTS_MANIFEST);
    if manifest_diff.status != FileStatus::Added && base_raw.is_none() {
        violations.push(manifest_violation(format!(
            "failed to load base {DS_SHARED_PARTS_MANIFEST} from `{base_ref}` while DS shared-parts guard is enabled (ADR-0008)"
        )));
        return Ok(());
    }
    check_ds_shared_parts_manifest_diff(base_raw.as_deref(), &cur_text, violations);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse_unified_diff;
    use crate::lint_diff_text;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_dir(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-adr-lint-ds-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn write_file(root: &Path, rel: &str, content: &str) {
        let full = root.join(rel);
        fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        fs::write(full, content).expect("write");
    }

    fn sample_manifest_json() -> &'static str {
        r#"{
          "schema": "agentflow.design.shared-parts.v1",
          "parts": [
            {
              "id": "brand_logo",
              "label": "Brand Logo",
              "forbidden_suffixes": ["BrandLogo"],
              "platforms": {
                "web": {
                  "canonical_path": "app/apps/web/src/components/ui/brand-logo.tsx",
                  "symbol": "BrandLogo",
                  "search_roots": ["app/apps/web/src"],
                  "exclude_prefixes": ["app/apps/web/src/components/ui/brand-logo.tsx"]
                }
              }
            }
          ]
        }"#
    }

    fn sample_manifest() -> DsSharedPartsManifest {
        parse_shared_parts_manifest(sample_manifest_json()).expect("parse manifest")
    }

    #[test]
    fn unmounted_ds_part_triggers_violation_and_mounted_passes() {
        let dir = make_temp_dir("unmounted");
        let manifest = sample_manifest();
        write_file(
            &dir,
            "app/apps/web/src/components/ui/brand-logo.tsx",
            "export function BrandLogo() { return null; }\n",
        );
        let tracked = vec!["app/apps/web/src/components/ui/brand-logo.tsx".to_string()];
        let unmounted_scan = scan_repo_files(&dir, &tracked, &manifest, true, None);
        let mut violations = Vec::new();
        check_ds_parts_mounted_state(
            &manifest,
            &unmounted_scan.canonical_states,
            &unmounted_scan.mounted_keys,
            &mut violations,
        );
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].rule, DS_PART_MOUNTED_RULE);

        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "import { BrandLogo } from \"../ui/brand-logo\";\nexport const Header = () => <BrandLogo />;\n",
        );
        let tracked_mounted = vec![
            "app/apps/web/src/components/ui/brand-logo.tsx".to_string(),
            "app/apps/web/src/components/shell/header.tsx".to_string(),
        ];
        let mounted_scan = scan_repo_files(&dir, &tracked_mounted, &manifest, true, None);
        let mut ok_violations = Vec::new();
        check_ds_parts_mounted_state(
            &manifest,
            &mounted_scan.canonical_states,
            &mounted_scan.mounted_keys,
            &mut ok_violations,
        );
        assert!(ok_violations.is_empty(), "{ok_violations:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_canonical_symbol_declaration_triggers_violation() {
        let dir = make_temp_dir("missing-decl");
        let manifest = sample_manifest();
        write_file(
            &dir,
            "app/apps/web/src/components/ui/brand-logo.tsx",
            "export const note = \"BrandLogo\";\nexport function RenamedLogo() { return null; }\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "export const Header = () => <BrandLogo />;\n",
        );
        let tracked = vec![
            "app/apps/web/src/components/ui/brand-logo.tsx".to_string(),
            "app/apps/web/src/components/shell/header.tsx".to_string(),
        ];
        let scan = scan_repo_files(&dir, &tracked, &manifest, true, None);
        let mut violations = Vec::new();
        check_ds_parts_mounted_state(
            &manifest,
            &scan.canonical_states,
            &scan.mounted_keys,
            &mut violations,
        );
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].rule, DS_PART_MOUNTED_RULE);
        assert!(
            violations[0].message.contains("not declared"),
            "{}",
            violations[0].message
        );
        assert!(!has_canonical_symbol_declaration(
            Language::Rust,
            "#[cfg(test)]\nmod tests { fn composer_chrome() {} }\n",
            "composer_chrome"
        ));
        assert!(has_canonical_symbol_declaration(
            Language::Rust,
            "pub(crate) fn\ncomposer_chrome() {}\n",
            "composer_chrome"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_mount_references_do_not_count_as_live_mounts() {
        let ts = Language::TsJs { is_jsx: true };
        assert!(!has_live_mount_call(
            ts,
            "import { BrandLogo } from \"../ui/brand-logo\";\n",
            "BrandLogo"
        ));
        assert!(!has_live_mount_call(
            ts,
            "import {\n  BrandLogo,\n  type BrandLogoProps,\n} from \"../ui/brand-logo\";\n",
            "BrandLogo"
        ));
        assert!(!has_live_mount_call(
            ts,
            "export { BrandLogo } from \"../ui/brand-logo\";\n",
            "BrandLogo"
        ));
        assert!(!has_live_mount_call(
            ts,
            "const text = \"<BrandLogo />\";\n",
            "BrandLogo"
        ));
        assert!(!has_live_mount_call(
            ts,
            "const items: Array<BrandLogo> = [];\n",
            "BrandLogo"
        ));
        assert!(!has_live_mount_call(
            ts,
            "export function BrandLogo() { return null; }\n",
            "BrandLogo"
        ));
        assert!(has_live_mount_call(
            ts,
            "export const Header = () => <BrandLogo size={24} />;\n",
            "BrandLogo"
        ));
        assert!(has_live_mount_call(
            ts,
            "export const Header = () => BrandLogo({ size: 24 });\n",
            "BrandLogo"
        ));

        let comment_rust = format!("{} composer_chrome()\n", "//");
        assert!(!has_live_mount_call(
            Language::Rust,
            &comment_rust,
            "composer_chrome"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "use crate::composer::{\n    composer_chrome,\n};\n",
            "composer_chrome"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "#[cfg(test)]\nmod tests {\n    fn t() { composer_chrome(); }\n}\n",
            "composer_chrome"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "impl NaraAskCard {}\n",
            "NaraAskCard"
        ));
        assert!(has_live_mount_call(
            Language::Rust,
            "fn render() { let _ = composer_chrome(args); }\n",
            "composer_chrome"
        ));
        assert!(has_live_mount_call(
            Language::Rust,
            "fn render() { let _ = NaraAskCard\n{\n}; }\n",
            "NaraAskCard"
        ));

        assert!(!has_live_mount_call(
            Language::Kotlin,
            "import com.agentflow.mobile.core.designsystem.components.BrandLogo\nval s = \"BrandLogo()\"\n",
            "BrandLogo"
        ));
        assert!(has_live_mount_call(
            Language::Kotlin,
            "fun Screen() { BrandLogo(size = 24.dp) }\n",
            "BrandLogo"
        ));
        assert!(has_live_mount_call(
            Language::Swift,
            "var body: some View { BrandLogoView(size: 24) }\n",
            "BrandLogoView"
        ));
        assert!(!has_live_mount_call(
            Language::Swift,
            "struct BrandLogoView: View {}\n",
            "BrandLogoView"
        ));
    }

    #[test]
    fn new_duplicate_outside_ds_module_triggers_shrink_only_rule() {
        let dir = make_temp_dir("dup");
        let manifest = sample_manifest();
        write_file(
            &dir,
            "app/apps/web/src/components/ui/brand-logo.tsx",
            "export function BrandLogo() { return null; }\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/screen/custom-header.tsx",
            "export function CustomBrandLogo() { return null; }\n",
        );
        let tracked = vec![
            "app/apps/web/src/components/ui/brand-logo.tsx".to_string(),
            "app/apps/web/src/components/screen/custom-header.tsx".to_string(),
        ];
        let summary = scan_repo_files(&dir, &tracked, &manifest, false, None);
        let mut violations = Vec::new();
        check_ds_shared_parts_state(&summary.duplicates, Some(""), &mut violations);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].rule, DS_SHARED_PARTS_RULE);
        assert_eq!(
            violations[0].path,
            "app/apps/web/src/components/screen/custom-header.tsx"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn staged_overlay_overrides_working_tree_for_duplicates_and_mounts() {
        let dir = make_temp_dir("staged");
        write_file(&dir, DS_SHARED_PARTS_MANIFEST, sample_manifest_json());
        write_file(&dir, DS_SHARED_PARTS_LIST, "");
        write_file(
            &dir,
            "app/apps/web/src/components/ui/brand-logo.tsx",
            "export function BrandLogo() { return null; }\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "export const Header = () => <BrandLogo />;\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/screen/dup.tsx",
            "export const ok = true;\n",
        );
        let tracked = vec![
            "app/apps/web/src/components/ui/brand-logo.tsx".to_string(),
            "app/apps/web/src/components/shell/header.tsx".to_string(),
            "app/apps/web/src/components/screen/dup.tsx".to_string(),
        ];
        let mut overlay = StagedOverlay::default();
        overlay.contents.insert(
            "app/apps/web/src/components/screen/dup.tsx".to_string(),
            "export let StagedBrandLogo = () => null;\n".to_string(),
        );
        overlay.contents.insert(
            "app/apps/web/src/components/shell/header.tsx".to_string(),
            "export const Header = () => null;\n".to_string(),
        );
        let ctx = DsDiffContext {
            diff_paths: vec!["app/apps/web/src/components/shell/header.tsx".to_string()],
            overlay: Some(overlay),
        };
        let mut violations = Vec::new();
        check_ds_shared_parts_repo_with_tracked(&dir, &tracked, false, Some(&ctx), &mut violations);
        assert!(
            violations.iter().any(|v| v.rule == DS_SHARED_PARTS_RULE
                && v.path == "app/apps/web/src/components/screen/dup.tsx"),
            "{violations:?}"
        );
        assert!(
            violations.iter().any(|v| v.rule == DS_PART_MOUNTED_RULE),
            "{violations:?}"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_manifest_fails_closed_when_rule_source_exists() {
        let dir = make_temp_dir("fail-closed");
        write_file(&dir, DS_SHARED_PARTS_RULE_SOURCE, "pub const X: u8 = 1;\n");
        let mut violations = Vec::new();
        check_ds_shared_parts_repo_with_tracked(&dir, &[], true, None, &mut violations);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].rule, DS_PART_MOUNTED_RULE);
        assert_eq!(violations[0].path, DS_SHARED_PARTS_MANIFEST);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manifest_validation_rejects_empty_sections() {
        let empty_suffixes = r#"{
          "schema": "agentflow.design.shared-parts.v1",
          "parts": [{
            "id": "p",
            "label": "P",
            "forbidden_suffixes": [],
            "platforms": {
              "web": {
                "canonical_path": "a.tsx",
                "symbol": "A",
                "search_roots": ["src"],
                "exclude_prefixes": []
              }
            }
          }]
        }"#;
        assert!(parse_shared_parts_manifest(empty_suffixes).is_err());

        let empty_platforms = r#"{
          "schema": "agentflow.design.shared-parts.v1",
          "parts": [{
            "id": "p",
            "label": "P",
            "forbidden_suffixes": ["Foo"],
            "platforms": {}
          }]
        }"#;
        assert!(parse_shared_parts_manifest(empty_platforms).is_err());

        let empty_roots = r#"{
          "schema": "agentflow.design.shared-parts.v1",
          "parts": [{
            "id": "p",
            "label": "P",
            "forbidden_suffixes": ["Foo"],
            "platforms": {
              "web": {
                "canonical_path": "a.tsx",
                "symbol": "A",
                "search_roots": [],
                "exclude_prefixes": []
              }
            }
          }]
        }"#;
        assert!(parse_shared_parts_manifest(empty_roots).is_err());
    }

    #[test]
    fn ui_product_caller_diff_triggers_mount_check() {
        let manifest = sample_manifest();
        let diff = parse_unified_diff(
            "diff --git a/app/apps/web/src/components/shell/header.tsx b/app/apps/web/src/components/shell/header.tsx\n--- a/app/apps/web/src/components/shell/header.tsx\n+++ b/app/apps/web/src/components/shell/header.tsx\n@@ -1,1 +1,1 @@\n-export const Header = () => <BrandLogo />;\n+export const Header = () => null;\n",
        );
        assert!(should_check_mounts_for_diff(&diff, &manifest));

        let docs_diff = parse_unified_diff(
            "diff --git a/README.md b/README.md\n--- a/README.md\n+++ b/README.md\n@@ -1,1 +1,1 @@\n-a\n+b\n",
        );
        assert!(!should_check_mounts_for_diff(&docs_diff, &manifest));
    }

    #[test]
    fn grandfathered_entry_passes_and_stale_entry_fails() {
        let mut dup = BTreeMap::new();
        dup.insert(
            "app/apps/web/src/components/screen/a.tsx".to_string(),
            DsDuplicateUse {
                count: 1,
                first_line: 3,
            },
        );
        let mut ok = Vec::new();
        check_ds_shared_parts_state(
            &dup,
            Some("app/apps/web/src/components/screen/a.tsx 1\n"),
            &mut ok,
        );
        assert!(ok.is_empty(), "{ok:?}");

        let mut stale = Vec::new();
        check_ds_shared_parts_state(
            &BTreeMap::new(),
            Some("app/apps/web/src/components/screen/a.tsx 1\n"),
            &mut stale,
        );
        assert_eq!(stale.len(), 1);
        assert_eq!(stale[0].rule, DS_SHARED_PARTS_RULE);
        assert_eq!(stale[0].path, DS_SHARED_PARTS_LIST);
    }

    #[test]
    fn kill_switches_disable_guard_cleanly() {
        assert!(!is_disabled_with(|_| None));
        assert!(is_disabled_with(
            |k| (k == DS_GUARD_DISABLE_ENV).then(|| "1".to_string())
        ));
        assert!(is_disabled_with(
            |k| (k == "AFDESK_B_OFF").then(|| "1".to_string())
        ));
        assert!(is_disabled_with(
            |k| (k == "AF_B_OFF").then(|| "1".to_string())
        ));
        assert!(!is_disabled_with(
            |k| (k == "AF_B_OFF").then(|| "0".to_string())
        ));
    }

    #[test]
    fn pending_list_diff_only_shrinks() {
        let list_diff = |body: &str| {
            format!(
                "diff --git a/{DS_SHARED_PARTS_LIST} b/{DS_SHARED_PARTS_LIST}\nindex 1111111..2222222 100644\n--- a/{DS_SHARED_PARTS_LIST}\n+++ b/{DS_SHARED_PARTS_LIST}\n{body}"
            )
        };
        let hits = |diff: &str| {
            lint_diff_text(diff, false)
                .into_iter()
                .filter(|v| v.rule == DS_SHARED_PARTS_RULE)
                .count()
        };
        assert_eq!(hits(&list_diff("@@ -1,1 +1,1 @@\n-a.tsx 2\n+a.tsx 1\n")), 0);
        assert_eq!(hits(&list_diff("@@ -1,2 +1,1 @@\n b.tsx 1\n-a.tsx 1\n")), 0);
        assert_eq!(hits(&list_diff("@@ -1,1 +1,1 @@\n-a.tsx 1\n+a.tsx 2\n")), 1);
        assert_eq!(hits(&list_diff("@@ -1,1 +1,2 @@\n a.tsx 1\n+b.tsx 1\n")), 1);
    }

    #[test]
    fn declarations_handle_multiline_ts_let_scalars_and_kotlin_extensions() {
        let suffixes = vec![
            "AskCard".to_string(),
            "BrandLogo".to_string(),
            "ComposerBar".to_string(),
            "composer_chrome".to_string(),
        ];
        assert_eq!(
            count_duplicate_declarations(
                Language::Rust,
                "fn\ncustom_composer_chrome() {}\nstruct\nMyAskCard;\n#[cfg(test)]\nmod t { fn test_composer_chrome() {} }\n",
                &suffixes,
            )
            .0,
            2
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::TsJs { is_jsx: true },
                "export const CustomBrandLogo = () => null;\nlet AltBrandLogo = (props: Props) => null;\nconst MemoBrandLogo = memo(() => null);\nconst RefBrandLogo = React.forwardRef<HTMLDivElement, Props>((p, r) => null);\nconst FnBrandLogo = function() { return null; };\nexport function\nMultiLineBrandLogo() { return null; }\nconst ShowBrandLogo = false;\nconst MAX_COMPOSER_BAR = 4;\nconst LabelBrandLogo = \"logo\";\nconst AliasBrandLogo = BrandLogo;\nconst brandLogo = <BrandLogo />;\n",
                &suffixes,
            )
            .0,
            6
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::Kotlin,
                "private fun ScreenAskCard() {}\nobject CustomBrandLogo {}\nfun <T> List<T>.GenericAskCard() {}\nfun Modifier?.NullableAskCard() {}\nfun A.B.MultiAskCard() {}\nfun A<B>.C<D>?.CombinedAskCard() {}\nval listener = object : Any {}\nclass Demo {}\n",
                &suffixes,
            )
            .0,
            6
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::Swift,
                "struct\nCustomBrandLogo: View {}\n",
                &suffixes,
            )
            .0,
            1
        );
    }

    fn init_git_repo(dir: &Path) {
        let run = |args: &[&str]| {
            let out = std::process::Command::new("git")
                .current_dir(dir)
                .args(args)
                .output()
                .expect("git");
            assert!(out.status.success(), "git {args:?}: {out:?}");
        };
        run(&["init", "-q"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
    }

    fn git_run(dir: &Path, args: &[&str]) {
        let out = std::process::Command::new("git")
            .current_dir(dir)
            .args(args)
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    #[test]
    fn staged_overlay_is_index_consistent_for_deleted_and_unstaged_files() {
        let dir = make_temp_dir("staged-index");
        init_git_repo(&dir);
        write_file(&dir, DS_SHARED_PARTS_MANIFEST, sample_manifest_json());
        write_file(&dir, DS_SHARED_PARTS_LIST, "");
        write_file(
            &dir,
            "app/apps/web/src/components/ui/brand-logo.tsx",
            "export function BrandLogo() { return null; }\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "export const Header = () => <BrandLogo />;\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/screen/other.tsx",
            "export const v = 1;\n",
        );
        git_run(&dir, &["add", "-A"]);
        git_run(&dir, &["commit", "-q", "-m", "base"]);

        write_file(
            &dir,
            "app/apps/web/src/components/screen/deleted_dup.tsx",
            "export function StagedBrandLogo() { return null; }\n",
        );
        git_run(
            &dir,
            &["add", "app/apps/web/src/components/screen/deleted_dup.tsx"],
        );
        fs::remove_file(dir.join("app/apps/web/src/components/screen/deleted_dup.tsx"))
            .expect("rm staged dup");
        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "export const Header = () => null;\n",
        );

        let diff_text = crate::diff::load_diff_text(&dir, &crate::diff::DiffSource::Staged)
            .expect("load staged diff");
        let file_diffs = parse_unified_diff(&diff_text);
        let contents: Vec<Option<String>> = file_diffs
            .iter()
            .map(|d| crate::diff::load_file_content(&dir, &crate::diff::DiffSource::Staged, d))
            .collect();
        let overlay = StagedOverlay::from_diff(&dir, &file_diffs, &contents);
        let diff_paths = file_diffs
            .iter()
            .flat_map(|d| [d.old_path.as_deref(), d.new_path.as_deref()])
            .flatten()
            .map(ToString::to_string)
            .collect();
        let ctx = DsDiffContext {
            diff_paths,
            overlay: Some(overlay),
        };
        let tracked = crate::rules::tracked_files(&dir).expect("tracked files");
        let mut violations = Vec::new();
        check_ds_shared_parts_repo_with_tracked(&dir, &tracked, true, Some(&ctx), &mut violations);
        assert!(
            violations.iter().any(|v| v.rule == DS_SHARED_PARTS_RULE
                && v.path == "app/apps/web/src/components/screen/deleted_dup.tsx"),
            "{violations:?}"
        );
        assert!(
            !violations.iter().any(|v| v.rule == DS_PART_MOUNTED_RULE),
            "{violations:?}"
        );

        fs::remove_file(dir.join("app/apps/web/src/components/screen/deleted_dup.tsx")).ok();
        git_run(
            &dir,
            &[
                "reset",
                "-q",
                "HEAD",
                "--",
                "app/apps/web/src/components/screen/deleted_dup.tsx",
            ],
        );
        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "export const Header = () => null;\n",
        );
        git_run(
            &dir,
            &["add", "app/apps/web/src/components/shell/header.tsx"],
        );
        git_run(&dir, &["commit", "-q", "-m", "unmount"]);
        write_file(
            &dir,
            "app/apps/web/src/components/shell/header.tsx",
            "export const Header = () => <BrandLogo />;\n",
        );
        write_file(
            &dir,
            "app/apps/web/src/components/screen/other.tsx",
            "export const v = 2;\n",
        );
        git_run(
            &dir,
            &["add", "app/apps/web/src/components/screen/other.tsx"],
        );

        let diff_text2 = crate::diff::load_diff_text(&dir, &crate::diff::DiffSource::Staged)
            .expect("load staged diff 2");
        let file_diffs2 = parse_unified_diff(&diff_text2);
        let contents2: Vec<Option<String>> = file_diffs2
            .iter()
            .map(|d| crate::diff::load_file_content(&dir, &crate::diff::DiffSource::Staged, d))
            .collect();
        let overlay2 = StagedOverlay::from_diff(&dir, &file_diffs2, &contents2);
        let diff_paths2 = file_diffs2
            .iter()
            .flat_map(|d| [d.old_path.as_deref(), d.new_path.as_deref()])
            .flatten()
            .map(ToString::to_string)
            .collect();
        let ctx2 = DsDiffContext {
            diff_paths: diff_paths2,
            overlay: Some(overlay2),
        };
        let tracked2 = crate::rules::tracked_files(&dir).expect("tracked files 2");
        let mut violations2 = Vec::new();
        check_ds_shared_parts_repo_with_tracked(
            &dir,
            &tracked2,
            true,
            Some(&ctx2),
            &mut violations2,
        );
        assert!(
            violations2.iter().any(|v| v.rule == DS_PART_MOUNTED_RULE),
            "{violations2:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_swift_metatypes_kotlin_extensions_and_rust_type_braces() {
        assert!(!has_live_mount_call(
            Language::Swift,
            "let t = BrandLogoView.self\n",
            "BrandLogoView"
        ));
        assert!(!has_live_mount_call(
            Language::Swift,
            "func f(_ t: BrandLogoView.Type) {}\n",
            "BrandLogoView"
        ));
        assert!(has_live_mount_call(
            Language::Swift,
            "let v = BrandLogoView.preview()\n",
            "BrandLogoView"
        ));

        assert!(!has_live_mount_call(
            Language::Kotlin,
            "fun Modifier.BrandLogo(size: Dp) {}\n",
            "BrandLogo"
        ));
        assert!(!has_live_mount_call(
            Language::Kotlin,
            "fun Box<() -> Unit>.MyAskCard() {}\n",
            "MyAskCard"
        ));
        assert!(!has_live_mount_call(
            Language::Kotlin,
            "private fun <T> List<T>\n    .BrandLogo() {}\n",
            "BrandLogo"
        ));
        assert!(has_live_mount_call(
            Language::Kotlin,
            "fun Screen() = BrandLogo(size = 24.dp)\n",
            "BrandLogo"
        ));

        assert!(!has_live_mount_call(
            Language::Rust,
            "fn make() -> NaraAskCard {\n    todo!()\n}\n",
            "NaraAskCard"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "fn make() -> crate::nara::NaraAskCard {\n    todo!()\n}\n",
            "NaraAskCard"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "fn make() -> Result<NaraAskCard> {\n    todo!()\n}\n",
            "NaraAskCard"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "trait Host: NaraAskCard {\n}\n",
            "NaraAskCard"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            "fn make() ->\n    crate::nara::NaraAskCard {\n}\n",
            "NaraAskCard"
        ));
        assert!(has_live_mount_call(
            Language::Rust,
            "fn render() { let _ = crate::ui_components::nara::NaraAskCard { a: 1 }; }\n",
            "NaraAskCard"
        ));
    }

    #[test]
    fn rejects_ts_import_and_export_type_braces_as_canonical_declarations() {
        let ts = Language::TsJs { is_jsx: true };
        assert!(!has_canonical_symbol_declaration(
            ts,
            "export { type BrandLogo } from \"./other\";\n",
            "BrandLogo"
        ));
        assert!(!has_canonical_symbol_declaration(
            ts,
            "import { type BrandLogo } from \"./other\";\n",
            "BrandLogo"
        ));
        assert!(!has_canonical_symbol_declaration(
            ts,
            "import React, { type BrandLogo } from \"./other\";\n",
            "BrandLogo"
        ));
        assert!(!has_canonical_symbol_declaration(
            ts,
            "export {\n  Other,\n  type BrandLogo,\n} from \"./other\";\n",
            "BrandLogo"
        ));
        assert!(has_canonical_symbol_declaration(
            ts,
            "export type BrandLogo = () => null;\n",
            "BrandLogo"
        ));
    }

    #[test]
    fn excludes_indented_single_line_cfg_test_by_byte_span() {
        let src = "    #[cfg(test)] fn probe() { composer_chrome(); }\n";
        assert!(!has_live_mount_call(Language::Rust, src, "composer_chrome"));
        assert!(!has_canonical_symbol_declaration(
            Language::Rust,
            src,
            "probe"
        ));
        assert_eq!(
            count_duplicate_declarations(
                Language::Rust,
                "    #[cfg(test)] fn custom_composer_chrome() {}\n",
                &["composer_chrome".to_string()],
            )
            .0,
            0
        );
        let mixed = "fn prod() {} #[cfg(test)] fn probe() { composer_chrome(); }\n";
        assert!(has_canonical_symbol_declaration(
            Language::Rust,
            mixed,
            "prod"
        ));
        assert!(!has_canonical_symbol_declaration(
            Language::Rust,
            mixed,
            "probe"
        ));
        assert!(!has_live_mount_call(
            Language::Rust,
            mixed,
            "composer_chrome"
        ));
    }

    #[test]
    fn repo_guards_fail_closed_without_manifest_or_rule_source_and_skip_balanced_handles_arrows() {
        let empty = make_temp_dir("empty-guards");
        let mut violations = Vec::new();
        check_ds_shared_parts_repo_with_tracked(&empty, &[], true, None, &mut violations);
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].rule, DS_PART_MOUNTED_RULE);
        assert_eq!(violations[0].path, DS_SHARED_PARTS_MANIFEST);
        let _ = fs::remove_dir_all(&empty);

        let ts = Language::TsJs { is_jsx: true };
        assert_eq!(
            count_duplicate_declarations(
                ts,
                "const MemoBrandLogo = memo<() => void>(() => null);\n",
                &["BrandLogo".to_string()],
            )
            .0,
            1
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::Kotlin,
                "fun Box<() -> Unit>.MyAskCard() {}\n",
                &["AskCard".to_string()],
            )
            .0,
            1
        );
    }
}
