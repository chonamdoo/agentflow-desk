use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;

use serde_json::Value;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus, HunkLine};
use crate::lexer::{Language, lex_source};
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
const REMEDY: &str =
    "mount the canonical Design System part from design/tokens/shared-parts.json instead of declaring a duplicate (ADR-0008)";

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

fn is_disabled() -> bool {
    is_disabled_with(|key| env::var(key).ok())
}

pub fn is_disabled_with(get: impl Fn(&str) -> Option<String>) -> bool {
    [DS_GUARD_DISABLE_ENV, "AFDESK_B_OFF", "AF_B_OFF"]
        .into_iter()
        .any(|key| get(key).as_deref() == Some("1"))
}

fn parse_string_array(obj: &serde_json::Map<String, Value>, key: &str) -> Result<Vec<String>, String> {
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
        return Err(format!("{DS_SHARED_PARTS_MANIFEST} `parts` must not be empty"));
    }
    let mut parts = Vec::with_capacity(parts_val.len());
    for entry in parts_val {
        let obj = entry
            .as_object()
            .ok_or_else(|| "each entry in `parts` must be an object".to_string())?;
        let id = parse_non_empty_str(obj, "id")?;
        let label = parse_non_empty_str(obj, "label")?;
        let forbidden_suffixes = parse_string_array(obj, "forbidden_suffixes")?;
        let platforms_obj = obj
            .get("platforms")
            .and_then(Value::as_object)
            .ok_or_else(|| format!("part `{id}` missing `platforms` object"))?;
        let mut platforms = Vec::with_capacity(platforms_obj.len());
        for (platform, pval) in platforms_obj {
            let pobj = pval
                .as_object()
                .ok_or_else(|| format!("part `{id}.{platform}` must be an object"))?;
            let canonical_path = parse_non_empty_str(pobj, "canonical_path")?;
            let symbol = parse_non_empty_str(pobj, "symbol")?;
            let search_roots = parse_string_array(pobj, "search_roots")?;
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

fn contains_word(haystack: &str, needle: &str) -> bool {
    if needle.is_empty() {
        return false;
    }
    let bytes = haystack.as_bytes();
    haystack.match_indices(needle).any(|(at, _)| {
        is_word_start(bytes, at) && is_word_end(bytes, at + needle.len())
    })
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn read_ident(bytes: &[u8], start: usize) -> Option<&str> {
    let mut idx = start;
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    let begin = idx;
    if begin >= bytes.len() || !(bytes[begin].is_ascii_alphabetic() || bytes[begin] == b'_') {
        return None;
    }
    while idx < bytes.len() && is_ident_char(bytes[idx]) {
        idx += 1;
    }
    std::str::from_utf8(&bytes[begin..idx]).ok()
}

fn extract_kotlin_fun_name(bytes: &[u8], start: usize) -> Option<&str> {
    let mut idx = start;
    while idx < bytes.len() && bytes[idx].is_ascii_whitespace() {
        idx += 1;
    }
    if idx < bytes.len() && bytes[idx] == b'<' {
        let mut depth = 0usize;
        while idx < bytes.len() {
            match bytes[idx] {
                b'<' => depth += 1,
                b'>' => {
                    depth = depth.saturating_sub(1);
                    idx += 1;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                _ => {}
            }
            idx += 1;
        }
    }
    let mut last = read_ident(bytes, idx)?;
    let mut cursor = idx;
    while cursor < bytes.len() && bytes[cursor].is_ascii_whitespace() {
        cursor += 1;
    }
    cursor += last.len();
    if cursor < bytes.len() && bytes[cursor] == b'.' {
        if let Some(member) = read_ident(bytes, cursor + 1) {
            last = member;
        }
    }
    Some(last)
}

fn find_declared_symbols(code: &str, language: Language) -> Vec<String> {
    let bytes = code.as_bytes();
    let mut out = Vec::new();
    let keywords: &[(&str, bool)] = match language {
        Language::Rust => &[("fn", false), ("struct", false)],
        Language::TsJs { .. } => &[("function", false), ("class", false), ("const", true)],
        Language::Kotlin => &[("fun", false), ("class", false)],
        Language::Swift => &[("struct", false), ("class", false), ("func", false)],
        Language::Python => return out,
    };
    for &(kw, require_upper_start) in keywords {
        for (at, _) in code.match_indices(kw) {
            let end = at + kw.len();
            if !is_word_start(bytes, at) || !is_word_end(bytes, end) {
                continue;
            }
            let Some(next) = bytes.get(end).copied() else {
                continue;
            };
            if !next.is_ascii_whitespace() {
                continue;
            }
            if at > 0 && bytes[at - 1] == b'.' {
                continue;
            }
            let name = if language == Language::Kotlin && kw == "fun" {
                extract_kotlin_fun_name(bytes, end)
            } else {
                read_ident(bytes, end)
            };
            let Some(name) = name else {
                continue;
            };
            if require_upper_start
                && !name.as_bytes().first().is_some_and(u8::is_ascii_uppercase)
            {
                continue;
            }
            out.push(name.to_string());
        }
    }
    out
}

pub fn count_duplicate_declarations(
    language: Language,
    source: &str,
    forbidden_suffixes: &[String],
) -> (usize, usize) {
    let lexed = lex_source(language, source);
    let mut count = 0usize;
    let mut first_line = 0usize;
    for view in &lexed.line_views {
        if lexed.is_line_in_test(view.line_no) {
            continue;
        }
        for name in find_declared_symbols(&view.code_no_strings, language) {
            if forbidden_suffixes
                .iter()
                .any(|suffix| name.ends_with(suffix.as_str()))
            {
                count += 1;
                first_line = if first_line == 0 {
                    view.line_no
                } else {
                    first_line.min(view.line_no)
                };
            }
        }
    }
    (count, first_line)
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
            .any(|path| is_part_file_path(path, manifest))
    })
}

struct ScanSummary {
    duplicates: BTreeMap<String, DsDuplicateUse>,
    mounted_keys: BTreeSet<(usize, usize)>,
}

fn scan_repo_files(
    repo_root: &Path,
    tracked: &[String],
    manifest: &DsSharedPartsManifest,
    check_mounts: bool,
) -> ScanSummary {
    let candidates: Vec<(&String, Language)> = tracked
        .iter()
        .filter_map(|path| {
            let lang = Language::from_path(path)?;
            is_ui_product_file(path).then_some((path, lang))
        })
        .collect();

    let results = parallel_flat_map(&candidates, 16, |(path, language), out| {
        let Ok(source) = fs::read_to_string(repo_root.join(path)) else {
            return;
        };
        let mut mounted = Vec::new();
        if check_mounts && !is_barrel_file(path) {
            for (part_idx, part) in manifest.parts.iter().enumerate() {
                for (plat_idx, spec) in part.platforms.iter().enumerate() {
                    if spec.search_roots.iter().any(|root| matches_prefix(path, root))
                        && !is_excluded_for_platform(path, spec)
                        && source.contains(spec.symbol.as_str())
                        && contains_word(&source, spec.symbol.as_str())
                    {
                        mounted.push((part_idx, plat_idx));
                    }
                }
            }
        }
        let mut dup_entry = None;
        if !is_barrel_file(path) {
            let active_suffixes: Vec<String> = manifest
                .parts
                .iter()
                .filter(|part| {
                    !part
                        .platforms
                        .iter()
                        .any(|spec| is_excluded_for_platform(path, spec))
                })
                .flat_map(|part| part.forbidden_suffixes.iter().cloned())
                .filter(|suffix| source.contains(suffix.as_str()))
                .collect();
            if !active_suffixes.is_empty() {
                let (count, first_line) =
                    count_duplicate_declarations(*language, &source, &active_suffixes);
                if count > 0 {
                    dup_entry = Some(((*path).clone(), DsDuplicateUse { count, first_line }));
                }
            }
        }
        if !mounted.is_empty() || dup_entry.is_some() {
            out.push((mounted, dup_entry));
        }
    });

    let mut duplicates = BTreeMap::new();
    let mut mounted_keys = BTreeSet::new();
    for (mounted, dup_entry) in results {
        mounted_keys.extend(mounted);
        if let Some((path, entry)) = dup_entry {
            duplicates.insert(path, entry);
        }
    }
    ScanSummary {
        duplicates,
        mounted_keys,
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
    repo_root: &Path,
    manifest: &DsSharedPartsManifest,
    mounted_keys: &BTreeSet<(usize, usize)>,
    violations: &mut Vec<Violation>,
) {
    for (part_idx, part) in manifest.parts.iter().enumerate() {
        for (plat_idx, spec) in part.platforms.iter().enumerate() {
            if !repo_root.join(&spec.canonical_path).is_file() {
                violations.push(mount_violation(
                    spec.canonical_path.clone(),
                    format!(
                        "canonical DS part `{}` ({}, `{}`) declared in {DS_SHARED_PARTS_MANIFEST} does not exist (ADR-0008)",
                        part.id, spec.platform, spec.symbol
                    ),
                ));
                continue;
            }
            if !mounted_keys.contains(&(part_idx, plat_idx)) {
                violations.push(mount_violation(
                    spec.canonical_path.clone(),
                    format!(
                        "canonical DS part `{}` ({}, `{}`) is not referenced by any feature/screen caller outside its design-system directory (ADR-0008)",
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
    check_mounts: bool,
    violations: &mut Vec<Violation>,
) {
    if is_disabled() {
        return;
    }
    let manifest_path = repo_root.join(DS_SHARED_PARTS_MANIFEST);
    let list_path = repo_root.join(DS_SHARED_PARTS_LIST);
    if !manifest_path.exists() && !list_path.exists() {
        return;
    }
    let raw_manifest = match fs::read_to_string(&manifest_path) {
        Ok(raw) => raw,
        Err(err) => {
            violations.push(mount_violation(
                DS_SHARED_PARTS_MANIFEST.to_string(),
                format!("could not read {DS_SHARED_PARTS_MANIFEST}: {err}"),
            ));
            return;
        }
    };
    let manifest = match parse_shared_parts_manifest(&raw_manifest) {
        Ok(manifest) => manifest,
        Err(err) => {
            violations.push(mount_violation(DS_SHARED_PARTS_MANIFEST.to_string(), err));
            return;
        }
    };
    let summary = scan_repo_files(repo_root, tracked, &manifest, check_mounts);
    if check_mounts {
        check_ds_parts_mounted_state(repo_root, &manifest, &summary.mounted_keys, violations);
    }
    let list = fs::read_to_string(&list_path).ok();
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

    fn sample_manifest() -> DsSharedPartsManifest {
        parse_shared_parts_manifest(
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
            }"#,
        )
        .expect("parse manifest")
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
        let unmounted_scan = scan_repo_files(&dir, &tracked, &manifest, true);
        let mut violations = Vec::new();
        check_ds_parts_mounted_state(&dir, &manifest, &unmounted_scan.mounted_keys, &mut violations);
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
        let mounted_scan = scan_repo_files(&dir, &tracked_mounted, &manifest, true);
        let mut ok_violations = Vec::new();
        check_ds_parts_mounted_state(&dir, &manifest, &mounted_scan.mounted_keys, &mut ok_violations);
        assert!(ok_violations.is_empty(), "{ok_violations:?}");
        let _ = fs::remove_dir_all(&dir);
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
        let summary = scan_repo_files(&dir, &tracked, &manifest, false);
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
        assert!(is_disabled_with(|k| (k == DS_GUARD_DISABLE_ENV).then(|| "1".to_string())));
        assert!(is_disabled_with(|k| (k == "AFDESK_B_OFF").then(|| "1".to_string())));
        assert!(is_disabled_with(|k| (k == "AF_B_OFF").then(|| "1".to_string())));
        assert!(!is_disabled_with(|k| (k == "AF_B_OFF").then(|| "0".to_string())));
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
    fn rust_kotlin_swift_and_ts_declarations_are_detected_without_false_positives() {
        let suffixes = vec![
            "AskCard".to_string(),
            "BrandLogo".to_string(),
            "composer_chrome".to_string(),
        ];
        assert_eq!(
            count_duplicate_declarations(
                Language::Rust,
                "fn custom_composer_chrome() {}\nstruct MyAskCard;\n#[cfg(test)]\nmod t { fn test_composer_chrome() {} }\n",
                &suffixes,
            )
            .0,
            2
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::TsJs { is_jsx: true },
                "export const CustomBrandLogo = () => null;\nconst brandLogo = <BrandLogo />;\n",
                &suffixes,
            )
            .0,
            1
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::Kotlin,
                "private fun ScreenAskCard() {}\nclass Demo {}\n",
                &suffixes,
            )
            .0,
            1
        );
        assert_eq!(
            count_duplicate_declarations(
                Language::Swift,
                "struct CustomBrandLogo: View {}\n",
                &suffixes,
            )
            .0,
            1
        );
    }
}
