use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus, HunkLine, load_git_batch_blobs_map_lossy};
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
        let missing_meta: Vec<String> = [DS_SHARED_PARTS_MANIFEST, DS_SHARED_PARTS_LIST]
            .into_iter()
            .filter(|path| {
                !overlay.contents.contains_key(*path) && !overlay.deleted.contains(*path)
            })
            .map(ToString::to_string)
            .collect();
        if !missing_meta.is_empty() {
            let fetched = load_git_batch_blobs_map_lossy(repo_root, "", &missing_meta);
            for path in missing_meta {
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
    for entry in parts_val {
        let obj = entry
            .as_object()
            .ok_or_else(|| "each entry in `parts` must be an object".to_string())?;
        let id = parse_non_empty_str(obj, "id")?;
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
            depth = depth.saturating_sub(1);
            if depth == 0 {
                return Some(idx + 1);
            }
        }
        idx += 1;
    }
    None
}

fn extract_kotlin_fun_name(bytes: &[u8], start: usize) -> Option<(&str, usize)> {
    let mut idx = skip_ws(bytes, start);
    if bytes.get(idx) == Some(&b'<') {
        idx = skip_balanced(bytes, idx, b'<', b'>')?;
    }
    let (mut last, mut cursor) = read_ident_span(bytes, idx)?;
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
            return Some((last, cursor));
        }
        let (member, next) = read_ident_span(bytes, cursor + 1)?;
        last = member;
        cursor = next;
    }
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

struct NonTestCode {
    text: String,
    line_starts: Vec<usize>,
}

impl NonTestCode {
    fn from_lexed(lexed: &LexedFile) -> Self {
        let mut text = String::new();
        let mut line_starts = Vec::with_capacity(lexed.line_views.len());
        for (idx, view) in lexed.line_views.iter().enumerate() {
            if idx > 0 {
                text.push('\n');
            }
            line_starts.push(text.len());
            if !lexed.is_line_in_test(view.line_no) {
                text.push_str(&view.code_no_strings);
            }
        }
        Self { text, line_starts }
    }

    fn line_of_offset(&self, offset: usize) -> usize {
        self.line_starts.partition_point(|&start| start <= offset)
    }
}

fn find_declared_symbols_with_lines(
    non_test: &NonTestCode,
    language: Language,
    include_extra_types: bool,
) -> Vec<(String, usize)> {
    let code = non_test.text.as_str();
    let bytes = code.as_bytes();
    let mut out = Vec::new();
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
            let end = at + kw.len();
            if !is_word_start(bytes, at) || !is_word_end(bytes, end) {
                continue;
            }
            if at > 0 && matches!(bytes[at - 1], b'.' | b':') {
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

fn matches_mount_syntax(
    language: Language,
    code: &str,
    at: usize,
    symbol_len: usize,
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
            after.starts_with('(')
                || after.starts_with('{')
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
            after.starts_with('(') || after.starts_with('{') || after.starts_with('.')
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
    let non_test_views: Vec<&crate::lexer::LineView> = lexed
        .line_views
        .iter()
        .filter(|view| !lexed.is_line_in_test(view.line_no))
        .collect();
    let mut in_import = false;
    let mut import_depth = 0isize;
    for (idx, view) in non_test_views.iter().enumerate() {
        let code = view.code_no_strings.as_str();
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
        let next_trimmed = non_test_views[idx + 1..]
            .iter()
            .map(|next| next.code_no_strings.trim())
            .find(|line| !line.is_empty());
        let bytes = code.as_bytes();
        let hit = code.match_indices(symbol).any(|(at, _)| {
            is_word_start(bytes, at)
                && is_word_end(bytes, at + symbol.len())
                && matches_mount_syntax(language, code, at, symbol.len(), next_trimmed)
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

    let candidates: Vec<(&String, Language)> = tracked
        .iter()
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
        let canonical_entries = check_mounts
            .then(|| canonical_index.get(path.as_str()))
            .flatten();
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
                dup_entry = Some(((*path).clone(), DsDuplicateUse { count, first_line }));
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
    if !manifest_exists && !list_exists && !rule_source_exists {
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
}
