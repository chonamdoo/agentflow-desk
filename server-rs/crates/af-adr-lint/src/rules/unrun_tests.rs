use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use crate::Violation;
use crate::diff::{FileDiff, FileStatus};
use crate::lexer::{Language, lex_source};
use crate::text::parallel_flat_map;
use serde_json::Value;

pub const UNRUN_TESTS_RULE: &str = "unrun-tests-shrink-only";
pub const UNRUN_TESTS_LIST: &str = "tools/ci-unrun-tests-pending.txt";
pub const CI_SCRIPT: &str = "tools/check-adr-ci.sh";
pub const UNRUN_TESTS_RULE_SOURCE: &str = "server-rs/crates/af-adr-lint/src/rules/unrun_tests.rs";

pub const SERVER_MANIFEST: &str = "server-rs/Cargo.toml";
pub const GPUI_MANIFEST: &str = "experiments/desk-gpui/Cargo.toml";
const GPUI_PACKAGES: [&str; 1] = ["desk-protocol"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TargetKind {
    Integration(String),
    Lib,
    Bin(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TestTarget {
    pub manifest: String,
    pub package: String,
    pub kind: TargetKind,
    pub runnable: bool,
    pub required_features: Vec<String>,
    pub features: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CiRun {
    pub manifest: String,
    pub package: String,
    pub tokens: Vec<String>,
}

#[derive(Default)]
struct Cover {
    lib: bool,
    all_bins: bool,
    bins: Vec<String>,
    all_tests: bool,
    tests: Vec<String>,
    no_default_features: bool,
    all_features: bool,
    features: Vec<String>,
}

fn cover_of(tokens: &[String]) -> Cover {
    let mut cover = Cover::default();
    let (head, filtered) = match tokens.iter().position(|t| t == "--") {
        Some(pos) => (&tokens[..pos], pos + 1 < tokens.len()),
        None => (tokens, false),
    };
    if filtered {
        return cover;
    }
    let mut targeted = false;
    let mut iter = head.iter();
    while let Some(token) = iter.next() {
        match token.as_str() {
            "--lib" => {
                cover.lib = true;
                targeted = true;
            }
            "--bins" => {
                cover.all_bins = true;
                targeted = true;
            }
            "--bin" => {
                let Some(name) = iter.next() else {
                    return Cover::default();
                };
                cover.bins.push(name.clone());
                targeted = true;
            }
            "--test" => {
                let Some(name) = iter.next() else {
                    return Cover::default();
                };
                cover.tests.push(name.clone());
                targeted = true;
            }
            "--tests" | "--all-targets" => {
                cover.lib = true;
                cover.all_bins = true;
                cover.all_tests = true;
                targeted = true;
            }
            "--doc" | "--examples" | "--benches" => targeted = true,
            "--example" | "--bench" => {
                if iter.next().is_none() {
                    return Cover::default();
                }
                targeted = true;
            }
            "--features" | "-F" => {
                let Some(list) = iter.next() else {
                    return Cover::default();
                };
                cover.features.extend(
                    list.split([',', ' '])
                        .filter(|f| !f.is_empty())
                        .map(str::to_string),
                );
            }
            "--no-default-features" => cover.no_default_features = true,
            "--all-features" => cover.all_features = true,
            "--locked" | "--offline" | "--frozen" | "--release" | "--quiet" | "-q"
            | "--no-fail-fast" => {}
            _ => return Cover::default(),
        }
    }
    if !targeted {
        cover.lib = true;
        cover.all_bins = true;
        cover.all_tests = true;
    }
    cover
}

fn feature_closure(map: &BTreeMap<String, Vec<String>>, seeds: Vec<String>) -> BTreeSet<String> {
    let mut enabled = BTreeSet::new();
    let mut pending = seeds;
    while let Some(name) = pending.pop() {
        if !enabled.insert(name.clone()) {
            continue;
        }
        for entry in map.get(&name).into_iter().flatten() {
            if !entry.contains('/') && !entry.starts_with("dep:") {
                pending.push(entry.clone());
            }
        }
    }
    enabled
}

fn features_enabled(cover: &Cover, target: &TestTarget) -> bool {
    if cover.all_features {
        return true;
    }
    let mut seeds = cover.features.clone();
    if !cover.no_default_features {
        seeds.push("default".to_string());
    }
    let enabled = feature_closure(&target.features, seeds);
    target
        .required_features
        .iter()
        .all(|feature| enabled.contains(feature))
}

pub fn parse_ci_runs(ssot: &str) -> (Vec<CiRun>, Vec<String>) {
    let mut runs = Vec::new();
    let mut malformed = Vec::new();
    for line in ssot.lines().filter(|l| l.starts_with("TEST|")) {
        let mut parts = line["TEST|".len()..].splitn(3, '|');
        let (Some(manifest), Some(package), Some(scope)) =
            (parts.next(), parts.next(), parts.next())
        else {
            malformed.push(line.to_string());
            continue;
        };
        let Some(flags) = scope.strip_prefix("flags:") else {
            malformed.push(line.to_string());
            continue;
        };
        if manifest.is_empty() || package.is_empty() {
            malformed.push(line.to_string());
            continue;
        }
        runs.push(CiRun {
            manifest: manifest.to_string(),
            package: package.to_string(),
            tokens: flags
                .split('+')
                .filter(|t| !t.is_empty())
                .map(str::to_string)
                .collect(),
        });
    }
    (runs, malformed)
}

pub fn target_is_run(runs: &[CiRun], target: &TestTarget) -> bool {
    target.runnable
        && runs
            .iter()
            .filter(|run| run.manifest == target.manifest && run.package == target.package)
            .any(|run| {
                let cover = cover_of(&run.tokens);
                let selected = match &target.kind {
                    TargetKind::Lib => cover.lib,
                    TargetKind::Bin(name) => cover.all_bins || cover.bins.contains(name),
                    TargetKind::Integration(name) => cover.all_tests || cover.tests.contains(name),
                };
                selected && features_enabled(&cover, target)
            })
}

fn touches_pending_list(file_diff: &FileDiff) -> bool {
    [&file_diff.old_path, &file_diff.new_path]
        .into_iter()
        .any(|path| path.as_deref() == Some(UNRUN_TESTS_LIST))
}

fn introduces_rule(file_diffs: &[FileDiff]) -> bool {
    file_diffs.iter().any(|file_diff| {
        file_diff.status == FileStatus::Added
            && file_diff.new_path.as_deref() == Some(UNRUN_TESTS_RULE_SOURCE)
    })
}

fn list_violation(line: usize, message: String) -> Violation {
    Violation {
        rule: UNRUN_TESTS_RULE,
        path: UNRUN_TESTS_LIST.to_string(),
        line,
        message,
    }
}

fn script_violation(message: String) -> Violation {
    Violation {
        rule: UNRUN_TESTS_RULE,
        path: CI_SCRIPT.to_string(),
        line: 1,
        message,
    }
}

struct NewTargets {
    exact: BTreeSet<String>,
    prefixes: Vec<String>,
}

fn is_autodiscovered_test_path(crate_dir: &str, id: &str) -> bool {
    let Some(rest) = id
        .strip_prefix(crate_dir)
        .and_then(|r| r.strip_prefix("/tests/"))
    else {
        return false;
    };
    match rest.split('/').collect::<Vec<_>>().as_slice() {
        [file] => file.ends_with(".rs"),
        [_, "main.rs"] => true,
        _ => false,
    }
}

fn quoted_value(text: &str, key: &str) -> Option<String> {
    let rest = text
        .trim()
        .strip_prefix(key)?
        .trim_start()
        .strip_prefix('=')?;
    let rest = rest.trim().strip_prefix('"')?;
    Some(rest.split('"').next()?.to_string())
}

fn new_test_entries(crate_dir: &str, file_diff: &FileDiff) -> Vec<String> {
    let mut ids = Vec::new();
    let mut open = false;
    let mut name: Option<String> = None;
    let mut path: Option<String> = None;
    let flush = |name: &mut Option<String>, path: &mut Option<String>, ids: &mut Vec<String>| {
        let id = match (path.take(), name.take()) {
            (Some(path), _) => Some(format!("{crate_dir}/{}", path.trim_start_matches("./"))),
            (None, Some(name)) => Some(format!("{crate_dir}/tests/{name}.rs")),
            (None, None) => None,
        };
        ids.extend(id);
    };
    for (_, text) in file_diff.added_lines() {
        let trimmed = text.trim();
        if trimmed.starts_with('[') {
            if open {
                flush(&mut name, &mut path, &mut ids);
            }
            open = trimmed == "[[test]]";
            continue;
        }
        if !open {
            continue;
        }
        if let Some(value) = quoted_value(trimmed, "name") {
            name = Some(value);
        } else if let Some(value) = quoted_value(trimmed, "path") {
            path = Some(value);
        }
    }
    if open {
        flush(&mut name, &mut path, &mut ids);
    }
    ids.retain(|id| !is_autodiscovered_test_path(crate_dir, id));
    ids
}

impl NewTargets {
    fn from_diffs(file_diffs: &[FileDiff]) -> Self {
        let mut exact = BTreeSet::new();
        let mut prefixes = Vec::new();
        for file_diff in file_diffs {
            let Some(path) = file_diff.new_path.as_deref() else {
                continue;
            };
            let added = file_diff.status == FileStatus::Added;
            if added {
                exact.insert(path.to_string());
            }
            if let Some(crate_dir) = path.strip_suffix("/Cargo.toml") {
                if added {
                    prefixes.push(format!("{crate_dir}#"));
                    prefixes.push(format!("{crate_dir}/"));
                } else {
                    exact.extend(new_test_entries(crate_dir, file_diff));
                }
                continue;
            }
            let Some((crate_dir, in_src)) = path.split_once("/src/") else {
                continue;
            };
            if !path.ends_with(".rs") {
                continue;
            }
            if !added {
                continue;
            }
            let bin_name = in_src.strip_prefix("bin/").and_then(|rest| {
                match rest.split('/').collect::<Vec<_>>().as_slice() {
                    [file] => file.strip_suffix(".rs"),
                    [dir, "main.rs"] => Some(*dir),
                    _ => None,
                }
            });
            if let Some(name) = bin_name {
                exact.insert(format!("{crate_dir}#bin:{name}"));
            }
        }
        Self { exact, prefixes }
    }

    fn admits(&self, id: &str) -> bool {
        self.exact.contains(id)
            || self
                .prefixes
                .iter()
                .any(|prefix| id.starts_with(prefix.as_str()))
    }
}

pub fn check_unrun_tests_list_diff(file_diffs: &[FileDiff], violations: &mut Vec<Violation>) {
    let bootstrap = introduces_rule(file_diffs);
    let new_targets = NewTargets::from_diffs(file_diffs);
    for file_diff in file_diffs.iter().filter(|diff| touches_pending_list(diff)) {
        if file_diff.is_binary {
            violations.push(list_violation(
                1,
                "the unrun-tests pending list changed as a binary diff; it must stay a reviewable text file that only shrinks (ADR-0029 §3.1)".to_string(),
            ));
            continue;
        }
        match file_diff.status {
            FileStatus::Deleted => violations.push(list_violation(
                1,
                "the unrun-tests pending list may not be deleted; remove only the lines of test targets a CI stage now runs (ADR-0029 §3.1)".to_string(),
            )),
            FileStatus::Renamed => violations.push(list_violation(
                1,
                "the unrun-tests pending list may not be renamed or replaced by a rename (ADR-0029 §3.1)".to_string(),
            )),
            FileStatus::Added if !bootstrap => violations.push(list_violation(
                1,
                format!(
                    "the unrun-tests pending list may be created only together with {UNRUN_TESTS_RULE_SOURCE}; recreating it later would let it grow (ADR-0029 §3.1)"
                ),
            )),
            FileStatus::Added => {}
            FileStatus::Modified => {
                for (line, text) in file_diff.added_lines() {
                    if new_targets.admits(text.trim()) {
                        continue;
                    }
                    violations.push(list_violation(
                        line,
                        format!(
                            "added line `{text}` grows the unrun-tests pending list; only a test target this diff newly adds may be listed, so wire the test target into a CI stage in {CI_SCRIPT} instead (ADR-0029 §3.1)"
                        ),
                    ));
                }
            }
        }
    }
}

pub fn check_unrun_tests_state(
    targets: &BTreeMap<String, TestTarget>,
    runs: &[CiRun],
    list: Option<&str>,
    violations: &mut Vec<Violation>,
) {
    let Some(list) = list else {
        violations.push(list_violation(
            1,
            "the unrun-tests pending list is missing; it may not be deleted, only emptied line by line as CI stages run the targets (ADR-0029 §3.1)".to_string(),
        ));
        return;
    };

    let mut listed = BTreeSet::new();
    for (index, raw) in list.lines().enumerate() {
        let id = raw.trim();
        if id.is_empty() {
            continue;
        }
        listed.insert(id);
        match targets.get(id) {
            None => violations.push(list_violation(
                index + 1,
                format!(
                    "listed test target `{id}` no longer exists; remove its line from the unrun-tests pending list (ADR-0029 §3.1)"
                ),
            )),
            Some(target) if target_is_run(runs, target) => violations.push(list_violation(
                index + 1,
                format!(
                    "listed test target `{id}` is now run by a CI stage in {CI_SCRIPT}; remove its line from the unrun-tests pending list (ADR-0029 §3.1)"
                ),
            )),
            Some(_) => {}
        }
    }

    for (id, target) in targets {
        if !listed.contains(id.as_str()) && !target_is_run(runs, target) {
            violations.push(Violation {
                rule: UNRUN_TESTS_RULE,
                path: id.split('#').next().unwrap_or(id).to_string(),
                line: 1,
                message: format!(
                    "test target `{id}` is neither run by a CI stage in {CI_SCRIPT} nor listed in {UNRUN_TESTS_LIST}; wire it into a CI stage (a list line is allowed only in the diff that adds the target) (ADR-0029 §3.1)"
                ),
            });
        }
    }
}

fn attribute_marks_test(inner: &str) -> bool {
    let inner = inner.trim();
    let path_end = inner.find(['(', '=']).unwrap_or(inner.len());
    let path = inner[..path_end].trim();
    if path == "test" || path.ends_with("::test") {
        return true;
    }
    if path != "cfg" {
        return false;
    }
    let mut stack: Vec<String> = Vec::new();
    let mut ident = String::new();
    let mut last_ident = String::new();
    let flush = |ident: &mut String, last: &mut String, stack: &[String]| -> bool {
        let hit = ident == "test" && !stack.iter().any(|name| name == "not");
        if !ident.is_empty() {
            *last = std::mem::take(ident);
        }
        hit
    };
    for ch in inner[path_end..].chars() {
        if ch.is_alphanumeric() || ch == '_' {
            ident.push(ch);
            continue;
        }
        if flush(&mut ident, &mut last_ident, &stack) {
            return true;
        }
        match ch {
            '(' => stack.push(std::mem::take(&mut last_ident)),
            ')' => {
                stack.pop();
            }
            _ => {}
        }
    }
    flush(&mut ident, &mut last_ident, &stack)
}

pub fn has_test_marker(src: &str) -> bool {
    if !src.contains('#') || !src.contains("test") {
        return false;
    }
    let lexed = lex_source(Language::Rust, src);
    let code = lexed.code_no_strings.as_str();
    let bytes = code.as_bytes();
    let mut pos = 0;
    while let Some(offset) = code[pos..].find('#') {
        let hash = pos + offset;
        let mut cursor = hash + 1;
        if bytes.get(cursor) == Some(&b'!') {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'[') {
            pos = hash + 1;
            continue;
        }
        let start = cursor + 1;
        let mut depth = 1usize;
        let mut end = start;
        while end < bytes.len() && depth > 0 {
            match bytes[end] {
                b'[' => depth += 1,
                b']' => depth -= 1,
                _ => {}
            }
            end += 1;
        }
        if depth == 0 && attribute_marks_test(&code[start..end - 1]) {
            return true;
        }
        pos = end.max(hash + 1);
    }
    false
}

fn collect_rs_files(dir: &Path, skip: &dyn Fn(&Path) -> bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() || skip(&path) {
            continue;
        }
        if file_type.is_dir() {
            collect_rs_files(&path, skip, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

fn any_file_has_test_marker(files: &[PathBuf]) -> bool {
    files.iter().any(|path| {
        fs::read_to_string(path)
            .map(|src| has_test_marker(&src))
            .unwrap_or(false)
    })
}

struct MetaTarget {
    name: String,
    kinds: Vec<String>,
    src_path: PathBuf,
    required_features: Vec<String>,
    harness_test: bool,
}

fn string_list(value: Option<&Value>) -> Vec<String> {
    value
        .and_then(Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn feature_map(package: &Value) -> BTreeMap<String, Vec<String>> {
    package
        .get("features")
        .and_then(Value::as_object)
        .map(|features| {
            features
                .iter()
                .map(|(name, entries)| (name.clone(), string_list(Some(entries))))
                .collect()
        })
        .unwrap_or_default()
}

fn relative_id(repo_root: &Path, path: &Path) -> String {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    canonical
        .strip_prefix(repo_root)
        .unwrap_or(&canonical)
        .to_string_lossy()
        .replace('\\', "/")
}

fn is_lib_kind(kind: &str) -> bool {
    matches!(kind, "lib" | "rlib" | "dylib" | "cdylib" | "staticlib")
}

fn collect_package_targets(
    repo_root: &Path,
    manifest: &str,
    package: &Value,
    targets: &mut BTreeMap<String, TestTarget>,
) {
    let Some(package_name) = package.get("name").and_then(Value::as_str) else {
        return;
    };
    let Some(manifest_path) = package.get("manifest_path").and_then(Value::as_str) else {
        return;
    };
    let crate_dir_path = Path::new(manifest_path)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let crate_dir = relative_id(repo_root, &crate_dir_path);
    let features = feature_map(package);
    let meta: Vec<MetaTarget> = package
        .get("targets")
        .and_then(Value::as_array)
        .map(Vec::as_slice)
        .unwrap_or(&[])
        .iter()
        .filter_map(|target| {
            Some(MetaTarget {
                name: target.get("name")?.as_str()?.to_string(),
                kinds: string_list(target.get("kind")),
                src_path: PathBuf::from(target.get("src_path")?.as_str()?),
                required_features: string_list(target.get("required-features")),
                harness_test: target.get("test").and_then(Value::as_bool).unwrap_or(true),
            })
        })
        .collect();

    let bin_roots: Vec<&Path> = meta
        .iter()
        .filter(|t| t.kinds.iter().any(|k| k == "bin"))
        .map(|t| t.src_path.as_path())
        .collect();
    let has_lib = meta.iter().any(|t| t.kinds.iter().any(|k| is_lib_kind(k)));

    for target in &meta {
        let is_bin = target.kinds.iter().any(|k| k == "bin");
        let is_lib = target.kinds.iter().any(|k| is_lib_kind(k));
        let is_test = target.kinds.iter().any(|k| k == "test");
        let src_dir = target.src_path.parent().map(Path::to_path_buf);
        let (id, kind) = if is_test {
            (
                relative_id(repo_root, &target.src_path),
                TargetKind::Integration(target.name.clone()),
            )
        } else if is_lib {
            let Some(dir) = src_dir else { continue };
            let mut files = Vec::new();
            collect_rs_files(
                &dir,
                &|path| bin_roots.contains(&path) || path == dir.join("bin"),
                &mut files,
            );
            if !any_file_has_test_marker(&files) {
                continue;
            }
            (format!("{crate_dir}#lib"), TargetKind::Lib)
        } else if is_bin {
            let Some(dir) = src_dir else { continue };
            let is_main = target.src_path.file_name().is_some_and(|n| n == "main.rs");
            let mut files = Vec::new();
            if is_main && !has_lib {
                collect_rs_files(
                    &dir,
                    &|path| {
                        bin_roots.contains(&path) && path != target.src_path
                            || path == dir.join("bin")
                    },
                    &mut files,
                );
            }
            files.push(target.src_path.clone());
            if !any_file_has_test_marker(&files) {
                continue;
            }
            (
                format!("{crate_dir}#bin:{}", target.name),
                TargetKind::Bin(target.name.clone()),
            )
        } else {
            continue;
        };
        targets.insert(
            id,
            TestTarget {
                manifest: manifest.to_string(),
                package: package_name.to_string(),
                kind,
                runnable: target.harness_test,
                required_features: target.required_features.clone(),
                features: features.clone(),
            },
        );
    }
}

fn cargo_metadata(repo_root: &Path, manifest: &str) -> Result<Value, String> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "metadata",
            "--no-deps",
            "--format-version",
            "1",
            "--offline",
        ])
        .arg("--manifest-path")
        .arg(repo_root.join(manifest))
        .current_dir(repo_root)
        .output()
        .map_err(|err| format!("could not run cargo metadata for {manifest}: {err}"))?;
    if !output.status.success() {
        return Err(format!(
            "cargo metadata failed for {manifest} ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    serde_json::from_slice(&output.stdout)
        .map_err(|err| format!("cargo metadata output for {manifest} is not valid JSON: {err}"))
}

struct AutotestsFalseCrate {
    manifest: String,
    package: String,
    dir: PathBuf,
}

fn has_autotests_false(manifest_path: &Path) -> bool {
    let Ok(src) = fs::read_to_string(manifest_path) else {
        return false;
    };
    let parsed = crate::manifests::parse_toml(&src);
    parsed.entries.iter().any(|entry| {
        entry.path.as_slice() == ["package", "autotests"]
            && matches!(entry.value, crate::manifests::TomlVal::Bool(false))
    })
}

fn extract_path_attr(attrs: &[syn::Attribute]) -> Option<String> {
    for attr in attrs {
        if !attr.path().is_ident("path") {
            continue;
        }
        if let syn::Meta::NameValue(meta) = &attr.meta
            && let syn::Expr::Lit(expr_lit) = &meta.value
            && let syn::Lit::Str(lit_str) = &expr_lit.lit
        {
            return Some(lit_str.value());
        }
    }
    None
}

fn has_cfg_attr(attrs: &[syn::Attribute]) -> bool {
    attrs
        .iter()
        .any(|attr| attr.path().is_ident("cfg") || attr.path().is_ident("cfg_attr"))
}

fn walk_mod_items(
    items: &[syn::Item],
    base_dir: &Path,
    file_dir: &Path,
    is_mod_root: bool,
    skip_cfg: bool,
    out: &mut Vec<(PathBuf, bool)>,
) {
    for item in items {
        let syn::Item::Mod(item_mod) = item else {
            continue;
        };
        if skip_cfg && has_cfg_attr(&item_mod.attrs) {
            continue;
        }
        let path_attr = extract_path_attr(&item_mod.attrs);
        let mod_name = item_mod.ident.to_string();
        if let Some((_, inline_items)) = &item_mod.content {
            let next_base = match &path_attr {
                Some(rel) => base_dir.join(rel),
                None => base_dir.join(&mod_name),
            };
            walk_mod_items(inline_items, &next_base, &next_base, true, skip_cfg, out);
            continue;
        }
        let loaded_via_path_attr = path_attr.is_some();
        let target = match path_attr {
            Some(rel) => {
                let cand = base_dir.join(&rel);
                if cand.is_file() || is_mod_root {
                    cand
                } else {
                    file_dir.join(&rel)
                }
            }
            None => {
                let direct = base_dir.join(format!("{mod_name}.rs"));
                if direct.is_file() {
                    direct
                } else {
                    base_dir.join(&mod_name).join("mod.rs")
                }
            }
        };
        if target.is_file() {
            out.push((target, loaded_via_path_attr));
        }
    }
}

fn collect_transitive_mod_files(root_file: &Path, skip_cfg: bool) -> BTreeSet<PathBuf> {
    let mut visited = BTreeSet::new();
    let mut seen_states = BTreeSet::new();
    let Ok(canon_root) = fs::canonicalize(root_file) else {
        return visited;
    };
    let mut worklist = vec![(canon_root.clone(), true)];
    seen_states.insert((canon_root.clone(), true));
    visited.insert(canon_root);
    while let Some((file, use_parent_as_base)) = worklist.pop() {
        let Ok(src) = fs::read_to_string(&file) else {
            continue;
        };
        if !src.contains("mod") {
            continue;
        }
        let Ok(parsed) = syn::parse_file(&src) else {
            continue;
        };
        let Some(file_dir) = file.parent() else {
            continue;
        };
        let is_mod_root = use_parent_as_base
            || file
                .file_name()
                .is_some_and(|n| n == "mod.rs" || n == "lib.rs" || n == "main.rs");
        let base_dir = if is_mod_root {
            file_dir.to_path_buf()
        } else {
            file.with_extension("")
        };
        let mut children = Vec::new();
        walk_mod_items(
            &parsed.items,
            &base_dir,
            file_dir,
            is_mod_root,
            skip_cfg,
            &mut children,
        );
        for (child, loaded_via_path_attr) in children {
            if let Ok(canon) = fs::canonicalize(&child) {
                visited.insert(canon.clone());
                if seen_states.insert((canon.clone(), loaded_via_path_attr)) {
                    worklist.push((canon, loaded_via_path_attr));
                }
            }
        }
    }
    visited
}

fn collect_autotests_false_candidates(crate_dir: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let tests_dir = crate_dir.join("tests");
    let Ok(entries) = fs::read_dir(&tests_dir) else {
        return out;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_symlink() {
            continue;
        }
        if file_type.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        } else if file_type.is_dir() {
            let main_rs = path.join("main.rs");
            if let Ok(meta) = fs::symlink_metadata(&main_rs)
                && meta.file_type().is_file()
            {
                out.push(main_rs);
            }
        }
    }
    out.sort();
    out
}

fn candidate_has_test_marker(candidate: &Path) -> bool {
    let files: Vec<PathBuf> = collect_transitive_mod_files(candidate, false)
        .into_iter()
        .collect();
    if !files.is_empty() && any_file_has_test_marker(&files) {
        return true;
    }
    fs::read_to_string(candidate)
        .map(|src| has_test_marker(&src))
        .unwrap_or(false)
}

fn check_autotests_false_orphans(
    repo_root: &Path,
    crates: &[AutotestsFalseCrate],
    targets: &BTreeMap<String, TestTarget>,
    runs: &[CiRun],
    violations: &mut Vec<Violation>,
) {
    let found = parallel_flat_map(crates, 1, |krate, out| {
        let mut covered = BTreeSet::new();
        for (id, target) in targets {
            if target.manifest != krate.manifest
                || target.package != krate.package
                || !matches!(target.kind, TargetKind::Integration(_))
                || !target_is_run(runs, target)
            {
                continue;
            }
            let root_file = repo_root.join(id);
            covered.extend(collect_transitive_mod_files(&root_file, true));
        }
        let uncovered: Vec<(PathBuf, String)> = collect_autotests_false_candidates(&krate.dir)
            .into_iter()
            .filter_map(|candidate| {
                let canon = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
                if covered.contains(&canon) {
                    return None;
                }
                let rel = relative_id(repo_root, &candidate);
                if targets.contains_key(&rel) {
                    return None;
                }
                Some((candidate, rel))
            })
            .collect();
        let orphan_rels = parallel_flat_map(&uncovered, 8, |(candidate, rel), inner| {
            if candidate_has_test_marker(candidate) {
                inner.push(rel.clone());
            }
        });
        for rel in orphan_rels {
            out.push(Violation {
                rule: UNRUN_TESTS_RULE,
                path: rel.clone(),
                line: 1,
                message: format!(
                    "test file `{rel}` in crate `{}` (with `autotests = false`) is neither an active CI-run `[[test]]` target nor included by one via `mod`/`#[path]`; wire it into `tests/suite/all.rs` or add a CI-run `[[test]]` entry (ADR-0029 §3.1)",
                    krate.package
                ),
            });
        }
    });
    violations.extend(found);
}

fn enumerate_test_targets_with_crates(
    repo_root: &Path,
) -> Result<(BTreeMap<String, TestTarget>, Vec<AutotestsFalseCrate>), String> {
    let manifests: [(&str, Option<&[&str]>); 2] = [
        (SERVER_MANIFEST, None),
        (GPUI_MANIFEST, Some(&GPUI_PACKAGES)),
    ];
    type LoadedManifest<'a> = (&'a str, Option<&'a [&'a str]>, Value);
    let loaded: Vec<Result<Option<LoadedManifest<'_>>, String>> = std::thread::scope(|scope| {
        let handles: Vec<_> = manifests
            .into_iter()
            .map(|(manifest, only)| {
                scope.spawn(move || {
                    if !repo_root.join(manifest).is_file() {
                        if manifest == SERVER_MANIFEST {
                            return Err(format!("{SERVER_MANIFEST} is missing"));
                        }
                        return Ok(None);
                    }
                    let metadata = cargo_metadata(repo_root, manifest)?;
                    Ok(Some((manifest, only, metadata)))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|h| {
                h.join()
                    .unwrap_or_else(|_| Err("worker thread panicked".to_string()))
            })
            .collect()
    });
    let mut packages_to_scan: Vec<(&str, &Value)> = Vec::new();
    let mut metadata_list = Vec::new();
    for item in loaded {
        if let Some(entry) = item? {
            metadata_list.push(entry);
        }
    }
    let mut autotests_false_crates = Vec::new();
    for (manifest, only, metadata) in &metadata_list {
        for package in metadata
            .get("packages")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[])
        {
            let name = package.get("name").and_then(Value::as_str).unwrap_or("");
            if only.is_some_and(|names| !names.contains(&name)) {
                continue;
            }
            if let Some(manifest_path) = package.get("manifest_path").and_then(Value::as_str)
                && has_autotests_false(Path::new(manifest_path))
                && let Some(dir) = Path::new(manifest_path).parent()
            {
                autotests_false_crates.push(AutotestsFalseCrate {
                    manifest: (*manifest).to_string(),
                    package: name.to_string(),
                    dir: dir.to_path_buf(),
                });
            }
            packages_to_scan.push((*manifest, package));
        }
    }
    let collected = parallel_flat_map(&packages_to_scan, 4, |(manifest, package), out| {
        let mut local = BTreeMap::new();
        collect_package_targets(repo_root, manifest, package, &mut local);
        out.extend(local);
    });
    let targets = collected.into_iter().collect();
    Ok((targets, autotests_false_crates))
}

pub fn check_unrun_tests_repo(repo_root: &Path, violations: &mut Vec<Violation>) {
    let script_present = repo_root.join(CI_SCRIPT).exists();
    let list_present = repo_root.join(UNRUN_TESTS_LIST).exists();
    if !script_present && !list_present {
        return;
    }
    let root = match fs::canonicalize(repo_root) {
        Ok(root) => root,
        Err(err) => {
            violations.push(script_violation(format!(
                "could not resolve repo root {}: {err}",
                repo_root.display()
            )));
            return;
        }
    };
    if !script_present {
        violations.push(script_violation(format!(
            "{CI_SCRIPT} is missing; the CI-run test set cannot be derived"
        )));
        return;
    }
    if !repo_root.join(SERVER_MANIFEST).exists() {
        violations.push(script_violation(format!(
            "{SERVER_MANIFEST} is missing; the test targets cannot be enumerated"
        )));
        return;
    }
    let (output, enum_res) = std::thread::scope(|scope| {
        let ssot_handle = scope.spawn(|| {
            Command::new("bash")
                .arg(root.join(CI_SCRIPT))
                .arg("--print-ssot")
                .current_dir(&root)
                .output()
        });
        let enum_res = enumerate_test_targets_with_crates(&root);
        let output = ssot_handle.join().unwrap_or_else(|_| {
            Err(std::io::Error::other(
                "worker thread panicked while running --print-ssot",
            ))
        });
        (output, enum_res)
    });
    let ssot = match output {
        Ok(out) if out.status.success() => String::from_utf8_lossy(&out.stdout).into_owned(),
        Ok(out) => {
            violations.push(script_violation(format!(
                "{CI_SCRIPT} --print-ssot failed ({}); the CI-run test set cannot be derived: {}",
                out.status,
                String::from_utf8_lossy(&out.stderr).trim()
            )));
            return;
        }
        Err(err) => {
            violations.push(script_violation(format!(
                "could not run bash {CI_SCRIPT} --print-ssot: {err}"
            )));
            return;
        }
    };
    let (runs, malformed) = parse_ci_runs(&ssot);
    for line in &malformed {
        violations.push(script_violation(format!(
            "malformed TEST declaration in {CI_SCRIPT} --print-ssot: `{line}`"
        )));
    }
    if runs.is_empty() {
        violations.push(script_violation(format!(
            "{CI_SCRIPT} --print-ssot declared no TEST runs; the CI-run test set is empty"
        )));
        return;
    }
    let (targets, autotests_false_crates) = match enum_res {
        Ok(result) => result,
        Err(err) => {
            violations.push(script_violation(err));
            return;
        }
    };
    if targets.is_empty() {
        violations.push(script_violation(
            "no test targets were enumerated; the workspace scan found nothing".to_string(),
        ));
        return;
    }
    let list = fs::read_to_string(root.join(UNRUN_TESTS_LIST)).ok();
    check_unrun_tests_state(&targets, &runs, list.as_deref(), violations);
    check_autotests_false_orphans(&root, &autotests_false_crates, &targets, &runs, violations);
}

#[cfg(test)]
mod tests {
    use super::{
        CiRun, TargetKind, TestTarget, UNRUN_TESTS_LIST, UNRUN_TESTS_RULE, UNRUN_TESTS_RULE_SOURCE,
        check_unrun_tests_state, has_test_marker, parse_ci_runs, target_is_run,
    };
    use crate::{Violation, lint_diff_text};
    use std::collections::BTreeMap;

    const CRATE: &str = "server-rs/crates/af-x";

    fn target(kind: TargetKind) -> TestTarget {
        TestTarget {
            manifest: "server-rs/Cargo.toml".to_string(),
            package: "af-x".to_string(),
            kind,
            runnable: true,
            required_features: Vec::new(),
            features: BTreeMap::new(),
        }
    }

    fn integration(name: &str) -> (String, TestTarget) {
        (
            format!("{CRATE}/tests/{name}.rs"),
            target(TargetKind::Integration(name.to_string())),
        )
    }

    fn lib() -> (String, TestTarget) {
        (format!("{CRATE}#lib"), target(TargetKind::Lib))
    }

    fn run(tokens: &[&str]) -> CiRun {
        CiRun {
            manifest: "server-rs/Cargo.toml".to_string(),
            package: "af-x".to_string(),
            tokens: tokens.iter().map(|t| t.to_string()).collect(),
        }
    }

    fn state_hits(
        targets: Vec<(String, TestTarget)>,
        runs: &[CiRun],
        list: Option<&str>,
    ) -> Vec<Violation> {
        let targets: BTreeMap<_, _> = targets.into_iter().collect();
        let mut violations = Vec::new();
        check_unrun_tests_state(&targets, runs, list, &mut violations);
        violations
    }

    fn diff_hits(diff: &str) -> Vec<usize> {
        lint_diff_text(diff, false)
            .into_iter()
            .filter(|v| v.rule == UNRUN_TESTS_RULE)
            .map(|v| v.line)
            .collect()
    }

    fn modified_diff(body: &str) -> String {
        format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\nindex 1111111..2222222 100644\n--- a/{UNRUN_TESTS_LIST}\n+++ b/{UNRUN_TESTS_LIST}\n{body}"
        )
    }

    fn added_file_diff(path: &str) -> String {
        format!(
            "diff --git a/{path} b/{path}\nnew file mode 100644\n--- /dev/null\n+++ b/{path}\n@@ -0,0 +1,1 @@\n+fn x() {{}}\n"
        )
    }

    #[test]
    fn a_target_neither_run_nor_listed_is_a_violation() {
        let hits = state_hits(
            vec![integration("alpha"), integration("beta")],
            &[run(&["--test", "alpha"])],
            Some(""),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].rule, UNRUN_TESTS_RULE);
        assert!(hits[0].path.ends_with("tests/beta.rs"));
        assert!(hits[0].message.contains("neither run by a CI stage"));
    }

    #[test]
    fn a_listed_target_that_ci_runs_is_stale() {
        let (id, _) = integration("alpha");
        let hits = state_hits(
            vec![integration("alpha")],
            &[run(&["--test", "alpha"])],
            Some(&format!("{id}\n")),
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].line, 1);
        assert!(hits[0].message.contains("is now run by a CI stage"));
    }

    #[test]
    fn a_listed_target_that_no_longer_exists_is_stale() {
        let hits = state_hits(vec![], &[], Some("server-rs/crates/af-x/tests/gone.rs\n"));
        assert_eq!(hits.len(), 1);
        assert!(hits[0].message.contains("no longer exists"));
    }

    #[test]
    fn a_missing_list_is_a_violation() {
        let hits = state_hits(vec![], &[], None);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].message.contains("is missing"));
    }

    #[test]
    fn listed_unrun_targets_and_ci_run_targets_pass() {
        let (listed, _) = integration("beta");
        let hits = state_hits(
            vec![integration("alpha"), integration("beta"), lib()],
            &[run(&["--test", "alpha"]), run(&["--lib"])],
            Some(&format!("{listed}\n")),
        );
        assert!(hits.is_empty());
    }

    fn gated(name: &str) -> (String, TestTarget) {
        let (id, mut gated) = integration(name);
        gated.required_features = vec!["gated".to_string()];
        gated.features = BTreeMap::from([
            ("default".to_string(), vec![]),
            ("gated".to_string(), vec![]),
        ]);
        (id, gated)
    }

    #[test]
    fn a_target_whose_required_features_are_off_is_not_run() {
        let hits = state_hits(vec![gated("alpha")], &[run(&[])], Some(""));
        assert_eq!(hits.len(), 1);
        assert!(hits[0].message.contains("neither run by a CI stage"));
    }

    #[test]
    fn stage_feature_flags_turn_required_features_on_or_off() {
        let (_, target) = gated("alpha");
        assert!(target_is_run(&[run(&["--features", "gated"])], &target));
        assert!(target_is_run(&[run(&["--all-features"])], &target));
        assert!(!target_is_run(&[run(&["--no-default-features"])], &target));
        let (_, mut default_on) = gated("alpha");
        default_on
            .features
            .insert("default".to_string(), vec!["gated".to_string()]);
        assert!(target_is_run(&[run(&[])], &default_on));
        assert!(!target_is_run(
            &[run(&["--no-default-features"])],
            &default_on
        ));
    }

    #[test]
    fn a_target_cargo_does_not_run_is_not_run() {
        let (id, mut skipped) = integration("alpha");
        skipped.runnable = false;
        let hits = state_hits(vec![(id, skipped)], &[run(&[])], Some(""));
        assert_eq!(hits.len(), 1);
    }

    #[test]
    fn unrecognized_or_narrowing_tokens_cover_nothing() {
        let alpha = target(TargetKind::Integration("alpha".to_string()));
        let unit_lib = target(TargetKind::Lib);
        for tokens in [
            vec!["--no-run"],
            vec!["--unknown-flag"],
            vec!["alpha"],
            vec!["--test=alpha"],
            vec!["--lib", "--package=af-x"],
            vec!["--test"],
            vec!["--doc"],
            vec!["--examples"],
            vec!["--benches"],
            vec!["--example", "demo"],
        ] {
            assert!(!target_is_run(&[run(&tokens)], &alpha), "{tokens:?}");
            assert!(!target_is_run(&[run(&tokens)], &unit_lib), "{tokens:?}");
        }
        assert!(target_is_run(
            &[run(&["--locked", "--no-fail-fast", "--tests"])],
            &alpha
        ));
    }

    #[test]
    fn flags_decide_which_targets_ci_runs() {
        let alpha = target(TargetKind::Integration("alpha".to_string()));
        let beta = target(TargetKind::Integration("beta".to_string()));
        let unit_lib = target(TargetKind::Lib);
        let unit_bin = target(TargetKind::Bin("tool".to_string()));

        let lib_bins = [run(&["--lib", "--bins"])];
        assert!(target_is_run(&lib_bins, &unit_lib));
        assert!(target_is_run(&lib_bins, &unit_bin));
        assert!(!target_is_run(&lib_bins, &alpha));

        let tests = [run(&["--tests"])];
        assert!(target_is_run(&tests, &unit_lib));
        assert!(target_is_run(&tests, &unit_bin));
        assert!(target_is_run(&tests, &alpha));

        let one = [run(&["--test", "alpha"])];
        assert!(target_is_run(&one, &alpha));
        assert!(!target_is_run(&one, &beta));
        assert!(!target_is_run(&one, &unit_lib));

        let only_lib = [run(&["--lib"])];
        assert!(target_is_run(&only_lib, &unit_lib));
        assert!(!target_is_run(&only_lib, &unit_bin));

        assert!(target_is_run(&[run(&[])], &alpha));
        assert!(target_is_run(&[run(&[])], &unit_lib));
    }

    #[test]
    fn a_filter_after_double_dash_is_not_full_coverage() {
        let unit_lib = target(TargetKind::Lib);
        let filtered = [run(&["--lib", "--", "some_filter"])];
        assert!(!target_is_run(&filtered, &unit_lib));
        let bare_separator = [run(&["--lib", "--"])];
        assert!(target_is_run(&bare_separator, &unit_lib));
    }

    #[test]
    fn runs_of_other_packages_do_not_cover_a_target() {
        let alpha = target(TargetKind::Integration("alpha".to_string()));
        let other = CiRun {
            manifest: "server-rs/Cargo.toml".to_string(),
            package: "af-y".to_string(),
            tokens: vec![],
        };
        assert!(!target_is_run(&[other], &alpha));
    }

    #[test]
    fn parses_test_declarations_and_reports_malformed_lines() {
        let ssot = "STAGE|1|x|run_stage_1|t|m\nTEST|server-rs/Cargo.toml|af-x|flags:\nTEST|server-rs/Cargo.toml|af-x|flags:--test+alpha\nTEST|server-rs/Cargo.toml|af-x|flags:--lib+--+f\nTEST|bad\nTEST|server-rs/Cargo.toml|af-x|all\n";
        let (runs, malformed) = parse_ci_runs(ssot);
        assert_eq!(runs.len(), 3);
        assert!(runs[0].tokens.is_empty());
        assert_eq!(runs[1].tokens, vec!["--test", "alpha"]);
        assert_eq!(runs[2].tokens, vec!["--lib", "--", "f"]);
        assert_eq!(malformed.len(), 2);
    }

    #[test]
    fn test_markers_come_from_code_not_strings_or_comments() {
        assert!(has_test_marker("#[test]\nfn a() {}\n"));
        assert!(has_test_marker("#[tokio::test]\nasync fn a() {}\n"));
        assert!(has_test_marker(
            "#[tokio::test(flavor = \"multi_thread\")]\nasync fn a() {}\n"
        ));
        assert!(has_test_marker("#[cfg(test)]\nmod tests {}\n"));
        assert!(has_test_marker("#[cfg(all(unix, test))]\nmod tests {}\n"));
        assert!(has_test_marker("#![cfg(test)]\n"));
        assert!(!has_test_marker("const S: &str = \"#[cfg(test)]\";\n"));
        assert!(!has_test_marker("// #[test]\nfn a() {}\n"));
        assert!(!has_test_marker("#[cfg(not(test))]\nfn a() {}\n"));
        assert!(!has_test_marker(
            "#[cfg_attr(test, derive(Debug))]\nstruct A;\n"
        ));
        assert!(!has_test_marker("#[derive(Debug)]\nstruct A;\n"));
    }

    #[test]
    fn growing_the_list_without_a_new_target_is_a_violation() {
        let diff = modified_diff("@@ -1,1 +1,2 @@\n a.rs\n+b.rs\n");
        assert_eq!(diff_hits(&diff), vec![2]);
    }

    #[test]
    fn replacing_a_listed_line_is_a_violation() {
        let diff = modified_diff("@@ -1,2 +1,2 @@\n a.rs\n-b.rs\n+z.rs\n");
        assert_eq!(diff_hits(&diff), vec![2]);
    }

    #[test]
    fn listing_a_target_the_same_diff_adds_is_allowed() {
        let new_test = format!("{CRATE}/tests/fresh.rs");
        let diff = added_file_diff(&new_test)
            + &modified_diff(&format!("@@ -1,1 +1,2 @@\n a.rs\n+{new_test}\n"));
        assert!(diff_hits(&diff).is_empty());
        let other = modified_diff("@@ -1,1 +1,2 @@\n a.rs\n+server-rs/crates/af-x/tests/old.rs\n");
        assert_eq!(diff_hits(&(added_file_diff(&new_test) + &other)), vec![2]);
    }

    fn cargo_diff(body: &str) -> String {
        let manifest = format!("{CRATE}/Cargo.toml");
        format!(
            "diff --git a/{manifest} b/{manifest}\nindex 1111111..2222222 100644\n--- a/{manifest}\n+++ b/{manifest}\n{body}"
        )
    }

    #[test]
    fn gating_an_existing_test_behind_a_test_section_and_listing_it_fails() {
        let gating = cargo_diff(
            "@@ -1,1 +1,5 @@\n a\n+[[test]]\n+name = \"old\"\n+required-features = [\"gated\"]\n",
        );
        let list = modified_diff("@@ -1,1 +1,2 @@\n a.rs\n+server-rs/crates/af-x/tests/old.rs\n");
        assert_eq!(diff_hits(&(gating + &list)), vec![2]);
    }

    #[test]
    fn listing_the_exact_target_of_a_new_custom_path_test_section_is_allowed() {
        let section = cargo_diff(
            "@@ -1,1 +1,4 @@\n a\n+[[test]]\n+name = \"custom\"\n+path = \"checks/custom.rs\"\n",
        );
        let list = modified_diff(&format!(
            "@@ -1,1 +1,3 @@\n a.rs\n+{CRATE}/checks/custom.rs\n+{CRATE}/tests/other.rs\n"
        ));
        assert_eq!(diff_hits(&(section + &list)), vec![3]);
    }

    #[test]
    fn a_new_bin_file_admits_exactly_its_own_unit_target() {
        let list =
            |target: &str| modified_diff(&format!("@@ -1,1 +1,2 @@\n a.rs\n+{CRATE}#{target}\n"));
        let new_bin = added_file_diff(&format!("{CRATE}/src/bin/tool.rs"));
        assert!(diff_hits(&(new_bin.clone() + &list("bin:tool"))).is_empty());
        assert_eq!(diff_hits(&(new_bin.clone() + &list("bin:other"))), vec![2]);
        assert_eq!(diff_hits(&(new_bin + &list("lib"))), vec![2]);
        let dir_bin = added_file_diff(&format!("{CRATE}/src/bin/tool/main.rs"));
        assert!(diff_hits(&(dir_bin + &list("bin:tool"))).is_empty());
        let dummy = added_file_diff(&format!("{CRATE}/src/bin/dummy.rs"));
        assert_eq!(diff_hits(&(dummy + &list("bin:tool"))), vec![2]);
    }

    #[test]
    fn a_first_test_marker_in_an_existing_lib_cannot_be_listed() {
        let manifest = cargo_diff("@@ -1,1 +1,2 @@\n a\n+[lib]\n+test = false\n");
        let lib_edit = format!(
            "diff --git a/{CRATE}/src/lib.rs b/{CRATE}/src/lib.rs\nindex 1111111..2222222 100644\n--- a/{CRATE}/src/lib.rs\n+++ b/{CRATE}/src/lib.rs\n@@ -1,1 +1,3 @@\n pub fn x() {{}}\n+#[test]\n+fn t() {{}}\n"
        );
        let list = modified_diff(&format!("@@ -1,1 +1,2 @@\n a.rs\n+{CRATE}#lib\n"));
        assert_eq!(diff_hits(&(manifest + &lib_edit + &list)), vec![2]);
    }

    #[test]
    fn listing_the_unit_target_of_a_new_crate_is_allowed() {
        let manifest = added_file_diff(&format!("{CRATE}/Cargo.toml"));
        let list = modified_diff(&format!("@@ -1,1 +1,2 @@\n a.rs\n+{CRATE}#lib\n"));
        assert!(diff_hits(&(manifest + &list)).is_empty());
    }

    #[test]
    fn deleting_the_list_is_a_violation() {
        let diff = format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\ndeleted file mode 100644\nindex 1111111..0000000\n--- a/{UNRUN_TESTS_LIST}\n+++ /dev/null\n@@ -1,1 +0,0 @@\n-a.rs\n"
        );
        assert_eq!(diff_hits(&diff), vec![1]);
    }

    #[test]
    fn renaming_the_list_away_or_onto_its_path_is_a_violation() {
        let away = format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/tools/old.txt\nrename from {UNRUN_TESTS_LIST}\nrename to tools/old.txt\n"
        );
        assert_eq!(diff_hits(&away), vec![1]);
        let onto = format!(
            "diff --git a/tools/old.txt b/{UNRUN_TESTS_LIST}\nrename from tools/old.txt\nrename to {UNRUN_TESTS_LIST}\n"
        );
        assert_eq!(diff_hits(&onto), vec![1]);
    }

    #[test]
    fn a_binary_replacement_of_the_list_is_a_violation() {
        let diff = format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\nindex 1111111..2222222 100644\nBinary files a/{UNRUN_TESTS_LIST} and b/{UNRUN_TESTS_LIST} differ\n"
        );
        assert_eq!(diff_hits(&diff), vec![1]);
    }

    #[test]
    fn recreating_the_list_without_the_rule_is_a_violation() {
        let diff = format!(
            "diff --git a/{UNRUN_TESTS_LIST} b/{UNRUN_TESTS_LIST}\nnew file mode 100644\n--- /dev/null\n+++ b/{UNRUN_TESTS_LIST}\n@@ -0,0 +1,1 @@\n+a.rs\n"
        );
        assert_eq!(diff_hits(&diff), vec![1]);
        let with_rule = added_file_diff(UNRUN_TESTS_RULE_SOURCE) + &diff;
        assert!(diff_hits(&with_rule).is_empty());
    }

    #[test]
    fn shrinking_the_list_is_allowed() {
        let diff = modified_diff("@@ -1,3 +1,1 @@\n a.rs\n-b.rs\n-c.rs\n");
        assert!(diff_hits(&diff).is_empty());
    }
}
