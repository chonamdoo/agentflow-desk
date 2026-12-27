use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus, load_git_batch_blobs_map_lossy};
use crate::lexer::{Language, lex_source};
use crate::text::{is_word_start, parallel_flat_map};

pub const STANDALONE_TEST_RULE: &str = "server-standalone-test-shrink-only";
pub const NESTED_CARGO_TEST_RULE: &str = "server-nested-cargo-test-shrink-only";
pub const STANDALONE_TESTS_LIST: &str = "tools/server-standalone-tests-pending.txt";
pub const NESTED_CARGO_TESTS_LIST: &str = "tools/server-nested-cargo-tests-pending.txt";
pub const SERVER_TEST_TIME_RULE_SOURCE: &str =
    "server-rs/crates/af-adr-lint/src/rules/server_test_time.rs";
pub const DISABLE_ENV: &str = "AF_TEST_TIME_GUARD_OFF";
pub const UNSHIP_TRIGGER: &str = "remove server_test_time.rs, both pending lists, and the server-tests.sh slowest/target warning once Cargo/nextest removes per-binary test link overhead and both pending lists stay empty for 3 consecutive months";

const SERVER_CRATE_DIR: &str = "server-rs/crates/af-desk-server";
const SERVER_TESTS_DIR: &str = "server-rs/crates/af-desk-server/tests";
const SERVER_SUITE_ALL: &str = "server-rs/crates/af-desk-server/tests/suite/all.rs";
const SERVER_CARGO_TOML: &str = "server-rs/crates/af-desk-server/Cargo.toml";
const CRATES_ROOT: &str = "server-rs/crates";

fn is_disabled() -> bool {
    [DISABLE_ENV, "AFDESK_B_OFF", "AF_B_OFF"]
        .into_iter()
        .any(|key| env::var(key).as_deref() == Ok("1"))
}

fn parse_entry(raw: &str) -> Option<(&str, &str)> {
    let trimmed = raw.trim();
    let (path, reason) = trimmed.split_once('\t')?;
    let path = path.trim();
    let reason = reason.trim();
    (!path.is_empty() && !reason.is_empty()).then_some((path, reason))
}

fn parse_list_paths(list: &str) -> BTreeSet<String> {
    list.lines()
        .filter_map(|raw| parse_entry(raw).map(|(path, _)| path.to_string()))
        .collect()
}

pub fn parse_suite_merged_names(suite_source: &str) -> BTreeSet<String> {
    let mut merged = BTreeSet::new();
    let mut pending_name: Option<String> = None;
    for raw in suite_source.lines() {
        let line = raw.trim();
        if line.is_empty() {
            pending_name = None;
            continue;
        }
        if let Some(inner) = line
            .strip_prefix("#[path = \"../")
            .and_then(|rest| rest.strip_suffix(".rs\"]"))
        {
            pending_name = if !inner.is_empty() && !inner.contains('/') {
                Some(inner.to_string())
            } else {
                None
            };
            continue;
        }
        if let Some(name) = line
            .strip_prefix("mod ")
            .and_then(|rest| rest.strip_suffix(';'))
        {
            if pending_name.as_deref() == Some(name) {
                merged.insert(name.to_string());
            }
            pending_name = None;
            continue;
        }
        pending_name = None;
    }
    merged
}

fn strip_toml_comment(line: &str) -> &str {
    let mut in_double = false;
    let mut in_single = false;
    let mut escaped = false;
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else if ch == '"' {
            in_double = true;
        } else if ch == '\'' {
            in_single = true;
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn extract_quoted_strings(text: &str) -> Vec<String> {
    let mut values = Vec::new();
    let mut chars = text.char_indices();
    while let Some((_, ch)) = chars.next() {
        if ch == '"' {
            let mut value = String::new();
            let mut escaped = false;
            for (_, inner) in chars.by_ref() {
                if escaped {
                    value.push(inner);
                    escaped = false;
                } else if inner == '\\' {
                    escaped = true;
                } else if inner == '"' {
                    values.push(value);
                    break;
                } else {
                    value.push(inner);
                }
            }
        } else if ch == '\'' {
            let mut value = String::new();
            for (_, inner) in chars.by_ref() {
                if inner == '\'' {
                    values.push(value);
                    break;
                }
                value.push(inner);
            }
        }
    }
    values
}

struct DeclaredTest {
    name: Option<String>,
    path: Option<String>,
    required_features: Vec<String>,
    test_enabled: bool,
}

impl DeclaredTest {
    fn new() -> Self {
        Self {
            name: None,
            path: None,
            required_features: Vec::new(),
            test_enabled: true,
        }
    }

    fn is_feature_gated(&self) -> bool {
        self.required_features
            .iter()
            .any(|feature| feature != "test-support")
    }
}

fn parse_declared_tests(cargo_toml: &str) -> Vec<DeclaredTest> {
    let mut declared = Vec::new();
    let mut current: Option<DeclaredTest> = None;
    let mut in_features_array = false;
    let mut features_buf = String::new();

    let flush_features = |target: &mut DeclaredTest, buf: &mut String| {
        if let Some(end) = buf.find(']') {
            target.required_features = extract_quoted_strings(&buf[..end]);
        }
        buf.clear();
    };

    for raw in cargo_toml.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if in_features_array {
            features_buf.push(' ');
            features_buf.push_str(line);
            if line.contains(']') {
                in_features_array = false;
                if let Some(target) = current.as_mut() {
                    flush_features(target, &mut features_buf);
                }
            }
            continue;
        }
        if line.starts_with('[') {
            if let Some(prev) = current.take() {
                declared.push(prev);
            }
            current = (line == "[[test]]").then(DeclaredTest::new);
            continue;
        }
        let Some(target) = current.as_mut() else {
            continue;
        };
        let Some((key, val)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        let val = val.trim();
        match key {
            "name" => {
                target.name = extract_quoted_strings(val).into_iter().next();
            }
            "path" => {
                target.path = extract_quoted_strings(val).into_iter().next();
            }
            "test" => {
                if val == "false" {
                    target.test_enabled = false;
                } else if val == "true" {
                    target.test_enabled = true;
                }
            }
            "required-features" => {
                if let Some(after_open) = val.strip_prefix('[') {
                    if after_open.contains(']') {
                        features_buf.clear();
                        features_buf.push_str(after_open);
                        flush_features(target, &mut features_buf);
                    } else {
                        in_features_array = true;
                        features_buf.clear();
                        features_buf.push_str(after_open);
                    }
                }
            }
            _ => {}
        }
    }
    if let Some(prev) = current {
        declared.push(prev);
    }
    declared
}

pub fn parse_feature_gated_tests(cargo_toml: &str) -> BTreeSet<String> {
    parse_declared_tests(cargo_toml)
        .into_iter()
        .filter(|target| target.is_feature_gated())
        .filter_map(|target| target.name)
        .collect()
}

fn find_command_new_arg_ranges(code_only: &str) -> Vec<(usize, usize, usize)> {
    let bytes = code_only.as_bytes();
    let needle = "Command::new";
    let mut ranges = Vec::new();
    let mut search = 0usize;

    while let Some(offset) = code_only[search..].find(needle) {
        let start = search + offset;
        let after = start + needle.len();
        search = after;
        if !is_word_start(bytes, start) {
            continue;
        }
        let mut cursor = after;
        while let Some(&b) = bytes.get(cursor) {
            if b.is_ascii_whitespace() {
                cursor += 1;
            } else {
                break;
            }
        }
        if bytes.get(cursor) != Some(&b'(') {
            continue;
        }
        let arg_start = cursor + 1;
        let mut depth = 1usize;
        let mut scan = arg_start;
        while scan < bytes.len() && depth > 0 {
            match bytes[scan] {
                b'(' => depth += 1,
                b')' => depth -= 1,
                _ => {}
            }
            if depth > 0 {
                scan += 1;
            }
        }
        if depth == 0 {
            let line = bytes[..start].iter().filter(|&&b| b == b'\n').count() + 1;
            ranges.push((line, arg_start, scan));
        }
    }
    ranges
}

fn code_ends_with_call(code_only: &str, end_byte: usize, call: &str) -> bool {
    let Some(prefix) = code_only.get(..end_byte) else {
        return false;
    };
    let trimmed = prefix.trim_end();
    let Some(before) = trimmed.strip_suffix(call) else {
        return false;
    };
    let Some(prev) = before.chars().next_back() else {
        return true;
    };
    !prev.is_ascii_alphanumeric() && prev != '_'
}

fn is_cargo_env_call_at(code_only: &str, lit_start: usize, value: &str) -> bool {
    if value != "CARGO" {
        return false;
    }
    code_ends_with_call(code_only, lit_start, "env!(")
        || code_ends_with_call(code_only, lit_start, "option_env!(")
        || code_ends_with_call(code_only, lit_start, "var(")
        || code_ends_with_call(code_only, lit_start, "var_os(")
}

fn bound_ident_for_cargo_var(code_only: &str, lit_start: usize) -> Option<String> {
    let prefix = code_only.get(..lit_start)?;
    let stmt_start = prefix.rfind([';', '{', '}']).map_or(0, |idx| idx + 1);
    let stmt = prefix.get(stmt_start..)?;
    let trimmed = stmt.trim_start();
    let rest = trimmed.strip_prefix("let")?;
    let first = rest.chars().next()?;
    if !first.is_whitespace() {
        return None;
    }
    let rest = rest.trim_start();
    let rest = rest.strip_prefix("mut").map_or(rest, |tail| {
        if tail.chars().next().is_some_and(char::is_whitespace) {
            tail.trim_start()
        } else {
            rest
        }
    });
    let ident_end = rest
        .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '_'))
        .unwrap_or(rest.len());
    let ident = rest.get(..ident_end)?;
    if ident.is_empty() || ident == "_" {
        return None;
    }
    let after_ident = rest.get(ident_end..)?.trim_start();
    if after_ident.starts_with('=') || after_ident.starts_with(':') {
        Some(ident.to_string())
    } else {
        None
    }
}

fn command_arg_ident(code_only: &str, arg_start: usize, arg_end: usize) -> Option<&str> {
    let raw = code_only.get(arg_start..arg_end)?.trim();
    let without_ref = raw.trim_start_matches('&').trim_start();
    let without_mut = without_ref
        .strip_prefix("mut")
        .filter(|tail| tail.chars().next().is_some_and(char::is_whitespace))
        .map_or(without_ref, str::trim_start);
    let without_comma = without_mut.strip_suffix(',').unwrap_or(without_mut).trim();
    if without_comma.is_empty() {
        return None;
    }
    without_comma
        .chars()
        .all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
        .then_some(without_comma)
}

pub fn find_nested_cargo_lines(source: &str) -> Vec<usize> {
    if !source.contains("Command::new") {
        return Vec::new();
    }
    let lexed = lex_source(Language::Rust, source);
    let code_only = lexed.code_only.as_str();
    let command_ranges = find_command_new_arg_ranges(lexed.code_no_strings.as_str());
    if command_ranges.is_empty() {
        return Vec::new();
    }

    let mut bound_cargo_idents = BTreeSet::new();
    let mut hit_lines = Vec::new();

    for lit in &lexed.strings {
        if lit.value == "CARGO"
            && is_cargo_env_call_at(code_only, lit.start_byte, &lit.value)
            && let Some(ident) = bound_ident_for_cargo_var(code_only, lit.start_byte)
        {
            bound_cargo_idents.insert(ident);
        }
    }

    for &(cmd_line, arg_start, arg_end) in &command_ranges {
        let Some(arg_text) = code_only.get(arg_start..arg_end) else {
            continue;
        };
        let trimmed_arg = arg_text
            .trim()
            .strip_suffix(',')
            .unwrap_or(arg_text.trim())
            .trim();
        let mut matched = false;
        for lit in &lexed.strings {
            if lit.start_byte < arg_start || lit.end_byte > arg_end {
                continue;
            }
            if lit.value == "cargo" && trimmed_arg == lit.raw.trim() {
                hit_lines.push(lit.start_line);
                matched = true;
                break;
            }
            if lit.value == "CARGO" && is_cargo_env_call_at(code_only, lit.start_byte, &lit.value) {
                hit_lines.push(lit.start_line);
                matched = true;
                break;
            }
        }
        if !matched
            && let Some(ident) = command_arg_ident(code_only, arg_start, arg_end)
            && bound_cargo_idents.contains(ident)
        {
            hit_lines.push(cmd_line);
        }
    }

    hit_lines.sort_unstable();
    hit_lines
}

pub fn find_nested_cargo_line(source: &str) -> Option<usize> {
    find_nested_cargo_lines(source).into_iter().next()
}

enum SourceSnapshot<'a> {
    WorkingTree {
        repo_root: &'a Path,
    },
    GitIndex {
        repo_root: &'a Path,
        files: BTreeSet<String>,
        blobs: BTreeMap<String, String>,
    },
}

fn is_crate_test_rs_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix("server-rs/crates/") else {
        return false;
    };
    if !path.ends_with(".rs") {
        return false;
    }
    let mut parts = rest.splitn(3, '/');
    let _crate_name = parts.next();
    parts.next() == Some("tests")
}

impl<'a> SourceSnapshot<'a> {
    fn open(repo_root: &'a Path, staged_only: bool) -> Result<Self, String> {
        if !staged_only {
            return Ok(Self::WorkingTree { repo_root });
        }
        let output = Command::new("git")
            .arg("-C")
            .arg(repo_root)
            .args(["-c", "core.quotepath=false", "ls-files", "--stage", "-z"])
            .output()
            .map_err(|err| format!("could not run git ls-files --stage: {err}"))?;
        if !output.status.success() {
            return Err(format!(
                "git ls-files --stage failed ({}): {}",
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        let mut files = BTreeSet::new();
        for entry in String::from_utf8_lossy(&output.stdout).split('\0') {
            if let Some((meta, path)) = entry.split_once('\t') {
                let mode = meta.split_whitespace().next().unwrap_or("");
                if matches!(mode, "100644" | "100755") && !path.is_empty() {
                    files.insert(path.replace('\\', "/"));
                }
            }
        }
        let mut batch_paths: Vec<String> = files
            .iter()
            .filter(|path| is_crate_test_rs_path(path))
            .cloned()
            .collect();
        for extra in [
            SERVER_CARGO_TOML,
            STANDALONE_TESTS_LIST,
            NESTED_CARGO_TESTS_LIST,
        ] {
            if files.contains(extra) {
                batch_paths.push(extra.to_string());
            }
        }
        let blobs = load_git_batch_blobs_map_lossy(repo_root, "", &batch_paths);
        Ok(Self::GitIndex {
            repo_root,
            files,
            blobs,
        })
    }

    fn has_dir(&self, rel_dir: &str) -> bool {
        match self {
            Self::WorkingTree { repo_root } => repo_root.join(rel_dir).is_dir(),
            Self::GitIndex { files, .. } => {
                let prefix = format!("{}/", rel_dir.trim_end_matches('/'));
                files.iter().any(|path| path.starts_with(&prefix))
            }
        }
    }

    fn exists_file(&self, rel_path: &str) -> bool {
        match self {
            Self::WorkingTree { repo_root } => repo_root.join(rel_path).is_file(),
            Self::GitIndex { files, .. } => files.contains(rel_path),
        }
    }

    fn read_file(&self, rel_path: &str) -> Option<String> {
        match self {
            Self::WorkingTree { repo_root } => fs::read_to_string(repo_root.join(rel_path)).ok(),
            Self::GitIndex {
                repo_root,
                files,
                blobs,
            } => {
                if !files.contains(rel_path) {
                    return None;
                }
                blobs
                    .get(rel_path)
                    .cloned()
                    .or_else(|| read_git_file(repo_root, "", rel_path))
            }
        }
    }

    fn list_files_under(&self, rel_dir: &str) -> Result<Vec<String>, String> {
        match self {
            Self::WorkingTree { repo_root } => {
                let dir = repo_root.join(rel_dir);
                if !dir.is_dir() {
                    return Ok(Vec::new());
                }
                let mut out = Vec::new();
                collect_rs_under(&dir, repo_root, &mut out);
                out.sort();
                Ok(out)
            }
            Self::GitIndex { files, .. } => {
                let prefix = format!("{}/", rel_dir.trim_end_matches('/'));
                Ok(files
                    .iter()
                    .filter(|path| path.starts_with(&prefix) && path.ends_with(".rs"))
                    .cloned()
                    .collect())
            }
        }
    }

    fn list_crate_test_files(&self) -> Result<Vec<String>, String> {
        match self {
            Self::WorkingTree { repo_root } => {
                let crates_dir = repo_root.join(CRATES_ROOT);
                if !crates_dir.is_dir() {
                    return Ok(Vec::new());
                }
                let mut files = Vec::new();
                let entries = fs::read_dir(&crates_dir)
                    .map_err(|err| format!("could not read {CRATES_ROOT}: {err}"))?;
                for entry in entries.flatten() {
                    let tests_dir = entry.path().join("tests");
                    if tests_dir.is_dir() {
                        collect_rs_under(&tests_dir, repo_root, &mut files);
                    }
                }
                files.sort();
                Ok(files)
            }
            Self::GitIndex { files, .. } => Ok(files
                .iter()
                .filter(|path| is_crate_test_rs_path(path))
                .cloned()
                .collect()),
        }
    }
}

fn collect_rs_under(dir: &Path, repo_root: &Path, out: &mut Vec<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_rs_under(&path, repo_root, out);
        } else if path.extension().is_some_and(|ext| ext == "rs")
            && let Ok(rel) = path.strip_prefix(repo_root)
        {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

fn scan_standalone_server_tests_in(
    snapshot: &SourceSnapshot<'_>,
) -> Result<BTreeSet<String>, String> {
    if !snapshot.has_dir(SERVER_TESTS_DIR) {
        return Ok(BTreeSet::new());
    }
    let suite_src = snapshot
        .read_file(SERVER_SUITE_ALL)
        .ok_or_else(|| format!("could not read {SERVER_SUITE_ALL}"))?;
    let cargo_src = snapshot
        .read_file(SERVER_CARGO_TOML)
        .ok_or_else(|| format!("could not read {SERVER_CARGO_TOML}"))?;
    let merged = parse_suite_merged_names(&suite_src);
    let declared = parse_declared_tests(&cargo_src);
    let gated: BTreeSet<String> = declared
        .iter()
        .filter(|target| target.is_feature_gated())
        .filter_map(|target| target.name.clone())
        .collect();
    let disabled_paths: BTreeSet<String> = declared
        .iter()
        .filter(|target| !target.test_enabled)
        .filter_map(|target| {
            target
                .path
                .as_deref()
                .map(|p| format!("{SERVER_CRATE_DIR}/{}", p.trim_start_matches("./")))
        })
        .collect();
    let disabled_names: BTreeSet<String> = declared
        .iter()
        .filter(|target| !target.test_enabled && target.path.is_none())
        .filter_map(|target| target.name.clone())
        .collect();
    let gated_paths: BTreeSet<String> = declared
        .iter()
        .filter(|target| target.is_feature_gated())
        .filter_map(|target| {
            target
                .path
                .as_deref()
                .map(|p| format!("{SERVER_CRATE_DIR}/{}", p.trim_start_matches("./")))
        })
        .collect();

    let mut standalone = BTreeSet::new();
    let prefix = format!("{SERVER_TESTS_DIR}/");
    for rel in snapshot.list_files_under(SERVER_TESTS_DIR)? {
        let Some(rest) = rel.strip_prefix(&prefix) else {
            continue;
        };
        let parts: Vec<&str> = rest.split('/').collect();
        let target_name = match parts.as_slice() {
            [file] => file.strip_suffix(".rs"),
            [dir, "main.rs"] => Some(*dir),
            _ => None,
        };
        let Some(stem) = target_name else {
            continue;
        };
        if merged.contains(stem)
            || gated.contains(stem)
            || disabled_paths.contains(&rel)
            || disabled_names.contains(stem)
            || gated_paths.contains(&rel)
        {
            continue;
        }
        standalone.insert(rel);
    }

    for target in &declared {
        if !target.test_enabled || target.is_feature_gated() {
            continue;
        }
        let Some(raw_path) = target.path.as_deref() else {
            continue;
        };
        let rel = format!("{SERVER_CRATE_DIR}/{}", raw_path.trim_start_matches("./"));
        if !snapshot.exists_file(&rel) {
            continue;
        }
        if target.name.as_deref().is_some_and(|n| merged.contains(n)) {
            continue;
        }
        standalone.insert(rel);
    }

    Ok(standalone)
}

pub fn scan_standalone_server_tests(repo_root: &Path) -> Result<BTreeSet<String>, String> {
    let snapshot = SourceSnapshot::WorkingTree { repo_root };
    scan_standalone_server_tests_in(&snapshot)
}

fn scan_nested_cargo_tests_in(
    snapshot: &SourceSnapshot<'_>,
) -> Result<BTreeMap<String, Vec<usize>>, String> {
    let files = snapshot.list_crate_test_files()?;
    let found = parallel_flat_map(&files, 16, |rel, out| {
        let Some(source) = snapshot.read_file(rel) else {
            return;
        };
        let lines = find_nested_cargo_lines(&source);
        if !lines.is_empty() {
            out.push((rel.clone(), lines));
        }
    });
    Ok(found.into_iter().collect())
}

pub fn scan_nested_cargo_tests(repo_root: &Path) -> Result<Vec<(String, usize)>, String> {
    let snapshot = SourceSnapshot::WorkingTree { repo_root };
    Ok(scan_nested_cargo_tests_in(&snapshot)?
        .into_iter()
        .filter_map(|(path, lines)| lines.into_iter().next().map(|line| (path, line)))
        .collect())
}

fn check_list_state(
    rule: &'static str,
    list_path: &str,
    list: Option<&str>,
    actual: &[(String, usize)],
    base_entries: Option<&BTreeSet<String>>,
    remedy: &dyn Fn(&str) -> String,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(Violation {
            rule,
            path: list_path.to_string(),
            line: 1,
            message: format!(
                "{list_path} is missing; keep it and only remove stale lines as entries are fixed (Issue #3152)"
            ),
        });
        return;
    };

    let actual_set: BTreeSet<&str> = actual.iter().map(|(path, _)| path.as_str()).collect();
    let mut listed = BTreeSet::new();

    for (index, raw) in list.lines().enumerate() {
        let line = index + 1;
        if raw.trim().is_empty() {
            continue;
        }
        let Some((path, _reason)) = parse_entry(raw) else {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!(
                    "malformed entry `{raw}`; expected `<repo-relative-path>\\t<reason>`"
                ),
            });
            continue;
        };
        if !listed.insert(path) {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!("duplicate entry `{path}`; remove the duplicate line"),
            });
            continue;
        }
        if !actual_set.contains(path) {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!(
                    "stale entry `{path}` no longer violates this rule; remove this line from {list_path} so the list shrinks"
                ),
            });
        }
        if let Some(base) = base_entries
            && !base.contains(path)
        {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line,
                message: format!(
                    "entry `{path}` was not in the base branch copy of {list_path}; this list may only shrink. {}",
                    remedy(path)
                ),
            });
        }
    }

    for (path, line) in actual {
        if !listed.contains(path.as_str()) {
            violations.push(Violation {
                rule,
                path: path.clone(),
                line: *line,
                message: format!("{} ({list_path} may only shrink)", remedy(path)),
            });
        }
    }
}

fn check_nested_cargo_growth(
    repo_root: &Path,
    comparison_ref: &str,
    list: Option<&str>,
    actual: &BTreeMap<String, Vec<usize>>,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        return;
    };
    let listed = parse_list_paths(list);
    let paths: Vec<String> = actual
        .keys()
        .filter(|path| listed.contains(*path))
        .cloned()
        .collect();
    let base_blobs = load_git_batch_blobs_map_lossy(repo_root, comparison_ref, &paths);
    for (path, lines) in actual {
        if !listed.contains(path) {
            continue;
        }
        let Some(base_src) = base_blobs.get(path) else {
            continue;
        };
        let base_count = find_nested_cargo_lines(base_src).len();
        if lines.len() > base_count {
            let line = lines.last().copied().unwrap_or(1);
            violations.push(Violation {
                rule: NESTED_CARGO_TEST_RULE,
                path: path.clone(),
                line,
                message: format!(
                    "test `{path}` added {} new `cargo` invocation(s) ({} > {} at {comparison_ref}); pass a prebuilt binary via env var + `TEST_BINS` in tools/server-tests.sh or use `env!(\"CARGO_BIN_EXE_<bin>\")`",
                    lines.len() - base_count,
                    lines.len(),
                    base_count
                ),
            });
        }
    }
}

fn read_git_file(repo_root: &Path, git_ref: &str, rel_path: &str) -> Option<String> {
    let spec = format!("{git_ref}:{rel_path}");
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["-c", "core.quotepath=false", "show", &spec])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

fn resolve_comparison_ref(repo_root: &Path, base_ref: &str, staged_only: bool) -> String {
    if staged_only || base_ref == "HEAD" {
        return "HEAD".to_string();
    }
    let output = Command::new("git")
        .arg("-C")
        .arg(repo_root)
        .args(["merge-base", base_ref, "HEAD"])
        .output();
    if let Ok(out) = output
        && out.status.success()
    {
        let sha = String::from_utf8_lossy(&out.stdout).trim().to_string();
        if !sha.is_empty() {
            return sha;
        }
    }
    base_ref.to_string()
}

pub fn check_server_test_time_repo(
    repo_root: &Path,
    base_ref: Option<&str>,
    staged_only: bool,
    violations: &mut Vec<Violation>,
) {
    if is_disabled() {
        return;
    }
    let snapshot = match SourceSnapshot::open(repo_root, staged_only) {
        Ok(snapshot) => snapshot,
        Err(message) => {
            violations.push(Violation {
                rule: STANDALONE_TEST_RULE,
                path: STANDALONE_TESTS_LIST.to_string(),
                line: 1,
                message,
            });
            return;
        }
    };
    let has_rule = snapshot.exists_file(SERVER_TEST_TIME_RULE_SOURCE);
    let has_standalone_list = snapshot.exists_file(STANDALONE_TESTS_LIST);
    let has_cargo_list = snapshot.exists_file(NESTED_CARGO_TESTS_LIST);
    if !has_rule && !has_standalone_list && !has_cargo_list {
        return;
    }
    if !snapshot.has_dir(SERVER_CRATE_DIR) {
        return;
    }

    let comparison_ref = base_ref.map(|base| resolve_comparison_ref(repo_root, base, staged_only));
    let base_lists = comparison_ref
        .as_deref()
        .map(|base| {
            let paths = vec![
                STANDALONE_TESTS_LIST.to_string(),
                NESTED_CARGO_TESTS_LIST.to_string(),
            ];
            load_git_batch_blobs_map_lossy(repo_root, base, &paths)
        })
        .unwrap_or_default();

    match scan_standalone_server_tests_in(&snapshot) {
        Ok(standalone) => {
            let actual: Vec<(String, usize)> = standalone.into_iter().map(|p| (p, 1)).collect();
            let list = snapshot.read_file(STANDALONE_TESTS_LIST);
            let base_entries = base_lists
                .get(STANDALONE_TESTS_LIST)
                .map(|src| parse_list_paths(src));
            check_list_state(
                STANDALONE_TEST_RULE,
                STANDALONE_TESTS_LIST,
                list.as_deref(),
                &actual,
                base_entries.as_ref(),
                &|path| {
                    let stem = Path::new(path)
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("<name>");
                    format!(
                        "standalone server test `{path}` adds a separate test binary; register `#[path = \"../{stem}.rs\"] mod {stem};` in {SERVER_SUITE_ALL} (or add `required-features` in {SERVER_CARGO_TOML} if feature-gated)"
                    )
                },
                violations,
            );
        }
        Err(message) => violations.push(Violation {
            rule: STANDALONE_TEST_RULE,
            path: STANDALONE_TESTS_LIST.to_string(),
            line: 1,
            message,
        }),
    }

    match scan_nested_cargo_tests_in(&snapshot) {
        Ok(actual_map) => {
            let actual: Vec<(String, usize)> = actual_map
                .iter()
                .filter_map(|(path, lines)| lines.first().map(|&line| (path.clone(), line)))
                .collect();
            let list = snapshot.read_file(NESTED_CARGO_TESTS_LIST);
            let base_entries = base_lists
                .get(NESTED_CARGO_TESTS_LIST)
                .map(|src| parse_list_paths(src));
            check_list_state(
                NESTED_CARGO_TEST_RULE,
                NESTED_CARGO_TESTS_LIST,
                list.as_deref(),
                &actual,
                base_entries.as_ref(),
                &|path| {
                    format!(
                        "test `{path}` invokes `cargo` directly; pass a prebuilt binary via env var + `TEST_BINS` in tools/server-tests.sh or use `env!(\"CARGO_BIN_EXE_<bin>\")`"
                    )
                },
                violations,
            );
            if let Some(comp) = comparison_ref.as_deref() {
                check_nested_cargo_growth(
                    repo_root,
                    comp,
                    list.as_deref(),
                    &actual_map,
                    violations,
                );
            }
        }
        Err(message) => violations.push(Violation {
            rule: NESTED_CARGO_TEST_RULE,
            path: NESTED_CARGO_TESTS_LIST.to_string(),
            line: 1,
            message,
        }),
    }
}

fn check_one_list_diff(
    file_diffs: &[FileDiff],
    rule: &'static str,
    list_path: &str,
    bootstrap: bool,
    violations: &mut Vec<Violation>,
) {
    for file_diff in file_diffs.iter().filter(|diff| {
        [&diff.old_path, &diff.new_path]
            .into_iter()
            .any(|path| path.as_deref() == Some(list_path))
    }) {
        if file_diff.is_binary {
            violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!("{list_path} must remain a plain text shrink-only list"),
            });
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!(
                    "{list_path} may not be deleted; only remove stale lines as entries are resolved"
                ),
            }),
            FileStatus::Renamed => violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!("{list_path} may not be renamed or replaced by a rename"),
            }),
            FileStatus::Added if !bootstrap => violations.push(Violation {
                rule,
                path: list_path.to_string(),
                line: 1,
                message: format!(
                    "{list_path} may only be created together with {SERVER_TEST_TIME_RULE_SOURCE}"
                ),
            }),
            FileStatus::Added => {}
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    violations.push(Violation {
                        rule,
                        path: list_path.to_string(),
                        line,
                        message: format!(
                            "added line `{text}` grows {list_path}; this list may only shrink, so fix the test instead"
                        ),
                    });
                }
            }
        }
    }
}

pub fn check_server_test_time_lists_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    if is_disabled() {
        return;
    }
    let bootstrap = file_diffs.iter().any(|diff| {
        diff.status == FileStatus::Added
            && diff.new_path.as_deref() == Some(SERVER_TEST_TIME_RULE_SOURCE)
    });
    check_one_list_diff(
        file_diffs,
        STANDALONE_TEST_RULE,
        STANDALONE_TESTS_LIST,
        bootstrap,
        violations,
    );
    check_one_list_diff(
        file_diffs,
        NESTED_CARGO_TEST_RULE,
        NESTED_CARGO_TESTS_LIST,
        bootstrap,
        violations,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lint_diff_text;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn make_temp_repo(label: &str) -> std::path::PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("time")
            .as_nanos();
        let dir = env::temp_dir().join(format!(
            "af-server-test-time-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        git(&dir, &["init", "-q", "-b", "main"]);
        git(&dir, &["config", "user.email", "t@example.com"]);
        git(&dir, &["config", "user.name", "t"]);
        dir
    }

    fn write_repo_file(root: &Path, rel: &str, content: &str) {
        let full = root.join(rel);
        fs::create_dir_all(full.parent().expect("parent")).expect("mkdir");
        fs::write(full, content).expect("write");
    }

    fn git(root: &Path, args: &[&str]) {
        let status = Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?} failed");
    }

    #[test]
    fn parses_suite_merged_and_multiline_feature_gated_tests() {
        let suite = "#[path = \"../common/codemode.rs\"]\nmod support;\n\n#[path = \"../alpha.rs\"]\nmod alpha;\n#[path = \"../suite/nested.rs\"]\nmod nested;\n#[path = \"../mismatch.rs\"]\nmod other;\n";
        let merged = parse_suite_merged_names(suite);
        assert_eq!(merged, BTreeSet::from(["alpha".to_string()]));

        let cargo_toml = "[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n\n[[test]]\nname = \"gated\"\nrequired-features = [\n    \"extra\", # inline comment\n]\n\n[[test]]\nname = \"test_support_only\"\nrequired-features = [\"test-support\"]\n\n[[test]]\nname = \"empty_feat\"\nrequired-features = []\n";
        let gated = parse_feature_gated_tests(cargo_toml);
        assert_eq!(gated, BTreeSet::from(["gated".to_string()]));
    }

    #[test]
    fn detects_nested_cargo_calls_utf8_comments_and_avoids_false_positives() {
        assert_eq!(
            find_nested_cargo_lines("fn t() { let _ = std::process::Command::new(\"cargo\"); }\n"),
            vec![1]
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() {\n    let _ = \"한글한글한글한글한글한글한글한글한글한글\";\n    let _ = Command::new(/* 한글 주석 */ \"cargo\");\n}\n"
            ),
            vec![3]
        );
        assert_eq!(
            find_nested_cargo_lines("fn t() { let _ = Command::new(env!(\"CARGO\")); }\n"),
            vec![1]
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() { let c = std::env::var(\"CARGO\").unwrap(); Command::new(&c); }\n"
            ),
            vec![1]
        );
        assert_eq!(
            find_nested_cargo_lines("fn t() { let _ = env!(\"CARGO\"); }\n"),
            Vec::<usize>::new()
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() { unsafe { std::env::set_var(\"CARGO\", \"x\"); std::env::remove_var(\"CARGO\"); } let _ = Command::new(\"git\"); }\n"
            ),
            Vec::<usize>::new()
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() { let _ = std::env::var(\"CARGO\"); let _ = Command::new(\"git\"); }\n"
            ),
            Vec::<usize>::new()
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() { let _ = \"cargo test PASS\"; let _ = env!(\"CARGO_BIN_EXE_app\"); let _ = std::env::var_os(\"CARGO_MANIFEST_DIR\"); }\n"
            ),
            Vec::<usize>::new()
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() { let _ = Command::new(\"cargo\"); let _ = Command::new(\"cargo\"); }\n"
            ),
            vec![1, 1]
        );
        assert_eq!(
            find_nested_cargo_lines(
                "fn t() {\n    let _ = Command::new(\"cargo\");\n    let _ = Command::new(\"cargo\");\n}\n"
            ),
            vec![2, 3]
        );
    }

    #[test]
    fn staged_mode_reads_index_and_detects_nested_cargo_growth_and_merge_base() {
        let dir = make_temp_repo("staged-and-base");
        write_repo_file(&dir, SERVER_TEST_TIME_RULE_SOURCE, "pub fn ok() {}\n");
        write_repo_file(&dir, SERVER_SUITE_ALL, "");
        write_repo_file(
            &dir,
            SERVER_CARGO_TOML,
            "[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n",
        );
        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/listed.rs",
            "fn a() { let _ = Command::new(\"cargo\"); }\n",
        );
        write_repo_file(
            &dir,
            STANDALONE_TESTS_LIST,
            "server-rs/crates/af-desk-server/tests/listed.rs\texisting\n",
        );
        write_repo_file(
            &dir,
            NESTED_CARGO_TESTS_LIST,
            "server-rs/crates/af-desk-server/tests/listed.rs\texisting\n",
        );
        git(&dir, &["add", "."]);
        git(&dir, &["commit", "-q", "-m", "base"]);

        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/staged_only.rs",
            "fn s() {}\n",
        );
        git(
            &dir,
            &[
                "add",
                "server-rs/crates/af-desk-server/tests/staged_only.rs",
            ],
        );
        fs::remove_file(dir.join("server-rs/crates/af-desk-server/tests/staged_only.rs"))
            .expect("remove from wt");

        let mut staged_violations = Vec::new();
        check_server_test_time_repo(&dir, Some("HEAD"), true, &mut staged_violations);
        assert!(
            staged_violations
                .iter()
                .any(|v| v.path.ends_with("staged_only.rs")),
            "{staged_violations:?}"
        );

        git(&dir, &["reset", "--hard", "-q", "HEAD"]);
        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/listed.rs",
            "fn a() {\n    let _ = Command::new(\"cargo\");\n    let _ = Command::new(\"cargo\");\n}\n",
        );
        let mut growth_violations = Vec::new();
        check_server_test_time_repo(&dir, Some("main"), false, &mut growth_violations);
        assert!(
            growth_violations
                .iter()
                .any(|v| v.message.contains("added 1 new `cargo` invocation")),
            "{growth_violations:?}"
        );

        git(
            &dir,
            &[
                "checkout",
                "-q",
                "server-rs/crates/af-desk-server/tests/listed.rs",
            ],
        );
        git(&dir, &["checkout", "-q", "-b", "feature"]);
        write_repo_file(&dir, "README.md", "feature\n");
        git(&dir, &["add", "README.md"]);
        git(&dir, &["commit", "-q", "-m", "feature"]);

        git(&dir, &["checkout", "-q", "main"]);
        write_repo_file(&dir, STANDALONE_TESTS_LIST, "");
        git(&dir, &["add", STANDALONE_TESTS_LIST]);
        git(&dir, &["commit", "-q", "-m", "main shrank list"]);

        git(&dir, &["checkout", "-q", "feature"]);
        let mut branch_violations = Vec::new();
        check_server_test_time_repo(&dir, Some("main"), false, &mut branch_violations);
        assert!(
            !branch_violations
                .iter()
                .any(|v| v.message.contains("not in the base branch")),
            "{branch_violations:?}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scans_subdir_main_rs_and_declared_cargo_test_paths() {
        let dir = make_temp_repo("subdir-and-declared");
        write_repo_file(&dir, SERVER_TEST_TIME_RULE_SOURCE, "pub fn ok() {}\n");
        write_repo_file(&dir, SERVER_SUITE_ALL, "");
        write_repo_file(
            &dir,
            SERVER_CARGO_TOML,
            "[[test]]\nname = \"all\"\npath = \"tests/suite/all.rs\"\ntest = false\n\n[[test]]\nname = \"custom\"\npath = 'tests/custom/entry.rs'\n\n[[test]]\nname = \"disabled_no_path\"\ntest = false\n\n[[test]]\nname = \"ts_only\"\nrequired-features = [\"test-support\"]\n",
        );
        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/sub/main.rs",
            "fn a() {}\n",
        );
        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/custom/entry.rs",
            "fn b() {}\n",
        );
        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/disabled_no_path.rs",
            "fn d() {}\n",
        );
        write_repo_file(
            &dir,
            "server-rs/crates/af-desk-server/tests/ts_only.rs",
            "fn c() {}\n",
        );
        let standalone = scan_standalone_server_tests(&dir).expect("scan");
        assert!(standalone.contains("server-rs/crates/af-desk-server/tests/sub/main.rs"));
        assert!(standalone.contains("server-rs/crates/af-desk-server/tests/custom/entry.rs"));
        assert!(standalone.contains("server-rs/crates/af-desk-server/tests/ts_only.rs"));
        assert!(!standalone.contains("server-rs/crates/af-desk-server/tests/disabled_no_path.rs"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reports_new_violations_stale_entries_and_base_growth() {
        let mut violations = Vec::new();
        let actual = vec![
            (
                "server-rs/crates/af-desk-server/tests/new_one.rs".to_string(),
                1,
            ),
            (
                "server-rs/crates/af-desk-server/tests/kept.rs".to_string(),
                1,
            ),
        ];
        let list = "server-rs/crates/af-desk-server/tests/kept.rs\treason\nserver-rs/crates/af-desk-server/tests/stale.rs\treason\n";
        let base = BTreeSet::new();
        check_list_state(
            STANDALONE_TEST_RULE,
            STANDALONE_TESTS_LIST,
            Some(list),
            &actual,
            Some(&base),
            &|p| format!("fix {p}"),
            &mut violations,
        );
        assert!(
            violations.iter().any(|v| v.message.contains("stale entry")),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|v| v.message.contains("not in the base branch")),
            "{violations:?}"
        );
        assert!(
            violations
                .iter()
                .any(|v| v.path.ends_with("new_one.rs") && v.message.contains("fix ")),
            "{violations:?}"
        );
    }

    #[test]
    fn shrink_only_diff_blocks_additions_deletions_renames_and_binary() {
        for list_path in [STANDALONE_TESTS_LIST, NESTED_CARGO_TESTS_LIST] {
            let add_line = format!(
                "diff --git a/{list_path} b/{list_path}\nindex 1111111..2222222 100644\n--- a/{list_path}\n+++ b/{list_path}\n@@ -1,1 +1,2 @@\n a.rs\treason\n+b.rs\treason\n"
            );
            assert!(
                lint_diff_text(&add_line, false)
                    .iter()
                    .any(|v| v.path == list_path),
                "expected violation for {list_path}"
            );

            let remove_line = format!(
                "diff --git a/{list_path} b/{list_path}\nindex 1111111..2222222 100644\n--- a/{list_path}\n+++ b/{list_path}\n@@ -1,2 +1,1 @@\n a.rs\treason\n-b.rs\treason\n"
            );
            assert!(
                !lint_diff_text(&remove_line, false)
                    .iter()
                    .any(|v| v.path == list_path),
                "expected no violation when shrinking {list_path}"
            );

            let deleted = format!(
                "diff --git a/{list_path} b/{list_path}\ndeleted file mode 100644\n--- a/{list_path}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-a.rs\treason\n"
            );
            assert!(
                lint_diff_text(&deleted, false)
                    .iter()
                    .any(|v| v.path == list_path)
            );
        }

        let bootstrap = format!(
            "diff --git a/{SERVER_TEST_TIME_RULE_SOURCE} b/{SERVER_TEST_TIME_RULE_SOURCE}\nnew file mode 100644\n--- /dev/null\n+++ b/{SERVER_TEST_TIME_RULE_SOURCE}\n@@ -0,0 +1,1 @@\n+pub fn ok() {{}}\n\
diff --git a/{STANDALONE_TESTS_LIST} b/{STANDALONE_TESTS_LIST}\nnew file mode 100644\n--- /dev/null\n+++ b/{STANDALONE_TESTS_LIST}\n@@ -0,0 +1,1 @@\n+a.rs\treason\n"
        );
        assert!(
            !lint_diff_text(&bootstrap, false)
                .iter()
                .any(|v| v.path == STANDALONE_TESTS_LIST)
        );
    }
}
