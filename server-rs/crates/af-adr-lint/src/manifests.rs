use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path, PathBuf};

use crate::Violation;
use crate::repo_guards::{RepoGuardRule, walk_dir_skipping};
use crate::text::{first_added_in_span, split_top_level};

const WORKSPACE_MANIFESTS: [&str; 3] = [
    "Cargo.toml",
    "server-rs/Cargo.toml",
    "experiments/desk-gpui/Cargo.toml",
];
const BASELINE_DESK_GPUI_CRATES: [&str; 2] = ["desk-gpui", "desk-protocol"];
const MANIFEST_WALK_SKIP: &[&str] = &[
    "target",
    ".git",
    "node_modules",
    "dist",
    "release",
    "release-test",
    ".stage",
];

#[derive(Debug, Clone, PartialEq, Eq)]
enum TomlVal {
    Str(String),
    Bool(bool),
    Array(Vec<TomlVal>),
    Other(String),
}

#[derive(Debug, Clone)]
struct TomlEntry {
    path: Vec<String>,
    value: TomlVal,
    start_line: usize,
    end_line: usize,
}

#[derive(Debug, Clone)]
struct TomlSectionHeader {
    path: Vec<String>,
    line: usize,
}

#[derive(Debug, Clone)]
struct ParsedToml {
    sections: Vec<TomlSectionHeader>,
    entries: Vec<TomlEntry>,
}

pub fn check_cargo_toml_diff(
    rel_path: &str,
    content: &str,
    added_lines: &BTreeSet<usize>,
    violations: &mut Vec<Violation>,
) {
    let parsed = parse_toml(content);

    for entry in &parsed.entries {
        let Some(line_no) = first_added_in_span(entry.start_line, entry.end_line, added_lines)
        else {
            continue;
        };

        if is_misnested_rust_unsafe_path(&entry.path) {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: rel_path.to_string(),
                line: line_no,
                message: "invalid nested rust.unsafe_code under [lints.rust] or [workspace.lints.rust]; use unsafe_code = \"forbid\" directly or dotted rust.unsafe_code under [lints]/[workspace.lints]".to_string(),
            });
            continue;
        }

        if is_unsafe_code_level_path(&entry.path) {
            let is_forbid = matches!(&entry.value, TomlVal::Str(v) if v == "forbid");
            if !is_forbid {
                violations.push(Violation {
                    rule: "ADR-0001-UNSAFE",
                    path: rel_path.to_string(),
                    line: line_no,
                    message: "Cargo.toml weakens unsafe_code lint; value must be \"forbid\""
                        .to_string(),
                });
            }
            continue;
        }

        if entry.path.as_slice() == ["lints", "workspace"]
            && matches!(entry.value, TomlVal::Bool(false))
        {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: rel_path.to_string(),
                line: line_no,
                message: "Cargo.toml disables [lints] workspace = true".to_string(),
            });
        }
    }

    if is_server_rs_manifest_rel(rel_path) {
        let forbidden = baseline_forbidden_crates();
        let manifest_rel_dir = Path::new(rel_path).parent().unwrap_or(Path::new(""));
        check_manifest_entries_for_forbidden_deps(
            rel_path,
            None,
            manifest_rel_dir,
            &parsed,
            &forbidden,
            Some(added_lines),
            violations,
        );
    }

    for section in &parsed.sections {
        if !added_lines.contains(&section.line) {
            continue;
        }
        let is_unsafe_section = section.path.as_slice() == ["lints", "rust", "unsafe_code"]
            || section.path.as_slice() == ["workspace", "lints", "rust", "unsafe_code"];
        if !is_unsafe_section {
            continue;
        }
        let mut level_path = section.path.clone();
        level_path.push("level".to_string());
        let has_forbid = parsed
            .entries
            .iter()
            .any(|e| e.path == level_path && matches!(&e.value, TomlVal::Str(s) if s == "forbid"));
        if !has_forbid {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: rel_path.to_string(),
                line: section.line,
                message: format!(
                    "[{}] section must set level = \"forbid\"",
                    section.path.join(".")
                ),
            });
        }
    }
}

pub fn check_all_manifests(repo_root: &Path, violations: &mut Vec<Violation>) {
    let mut found_any = false;
    for ws_rel in WORKSPACE_MANIFESTS {
        let ws_path = repo_root.join(ws_rel);
        if !ws_path.is_file() {
            continue;
        }
        found_any = true;
        check_workspace_manifest(repo_root, ws_rel, &ws_path, violations);
    }

    if !found_any {
        violations.push(Violation {
            rule: "ADR-0001-UNSAFE",
            path: "Cargo.toml".to_string(),
            line: 1,
            message: "no workspace Cargo.toml found under repository root".to_string(),
        });
    }

    check_server_rs_no_desk_gpui_deps(repo_root, violations);
}

pub fn check_server_rs_no_desk_gpui_deps(repo_root: &Path, violations: &mut Vec<Violation>) {
    let server_rs_dir = repo_root.join("server-rs");
    if !server_rs_dir.is_dir() {
        return;
    }

    let forbidden = collect_desk_gpui_crates(repo_root);
    let mut files = Vec::new();
    if let Err(err) = walk_dir_skipping(&server_rs_dir, repo_root, MANIFEST_WALK_SKIP, &mut files) {
        violations.push(Violation {
            rule: RepoGuardRule::NoServerRsToDeskGpuiDep.as_str(),
            path: "server-rs/Cargo.toml".to_string(),
            line: 1,
            message: err,
        });
        return;
    }

    for (full_path, rel_path) in files {
        if Path::new(&rel_path).file_name().and_then(|n| n.to_str()) != Some("Cargo.toml") {
            continue;
        }
        let content = match fs::read_to_string(&full_path) {
            Ok(c) => c,
            Err(err) => {
                violations.push(Violation {
                    rule: RepoGuardRule::NoServerRsToDeskGpuiDep.as_str(),
                    path: rel_path,
                    line: 1,
                    message: format!("failed to read Cargo manifest: {err}"),
                });
                continue;
            }
        };
        let parsed = parse_toml(&content);
        let manifest_dir = full_path.parent().unwrap_or(repo_root);
        let manifest_rel_dir = Path::new(&rel_path).parent().unwrap_or(Path::new(""));
        check_manifest_entries_for_forbidden_deps(
            &rel_path,
            Some((repo_root, manifest_dir)),
            manifest_rel_dir,
            &parsed,
            &forbidden,
            None,
            violations,
        );
    }
}

fn is_server_rs_manifest_rel(rel_path: &str) -> bool {
    rel_path == "server-rs/Cargo.toml"
        || (rel_path.starts_with("server-rs/") && rel_path.ends_with("/Cargo.toml"))
}

fn normalize_crate_name(name: &str) -> String {
    name.trim().replace('_', "-")
}

fn baseline_forbidden_crates() -> BTreeSet<String> {
    BASELINE_DESK_GPUI_CRATES
        .iter()
        .map(|s| normalize_crate_name(s))
        .collect()
}

fn collect_desk_gpui_crates(repo_root: &Path) -> BTreeSet<String> {
    let mut forbidden = baseline_forbidden_crates();
    let desk_gpui_root = repo_root.join("experiments/desk-gpui");
    if !desk_gpui_root.is_dir() {
        return forbidden;
    }
    let mut files = Vec::new();
    if walk_dir_skipping(&desk_gpui_root, repo_root, MANIFEST_WALK_SKIP, &mut files).is_err() {
        return forbidden;
    }
    for (full_path, rel_path) in files {
        if Path::new(&rel_path).file_name().and_then(|n| n.to_str()) != Some("Cargo.toml") {
            continue;
        }
        let Ok(content) = fs::read_to_string(&full_path) else {
            continue;
        };
        let parsed = parse_toml(&content);
        for entry in &parsed.entries {
            if entry.path.as_slice() == ["package", "name"]
                && let TomlVal::Str(pkg) = &entry.value
            {
                let norm = normalize_crate_name(pkg);
                if !norm.is_empty() {
                    forbidden.insert(norm);
                }
            }
        }
    }
    forbidden
}

fn extract_dep_ref(path: &[String]) -> Option<(&str, &[String])> {
    let first = path.first().map(String::as_str)?;
    match first {
        "dependencies" | "dev-dependencies" | "build-dependencies" if path.len() >= 2 => {
            Some((path[1].as_str(), &path[2..]))
        }
        "target"
            if path.len() >= 4
                && matches!(
                    path[2].as_str(),
                    "dependencies" | "dev-dependencies" | "build-dependencies"
                ) =>
        {
            Some((path[3].as_str(), &path[4..]))
        }
        "workspace"
            if path.len() >= 3
                && matches!(
                    path[1].as_str(),
                    "dependencies" | "dev-dependencies" | "build-dependencies"
                ) =>
        {
            Some((path[2].as_str(), &path[3..]))
        }
        "patch" if path.len() >= 3 => Some((path[2].as_str(), &path[3..])),
        _ => None,
    }
}

fn normalize_lexical_components(path: &Path) -> Vec<String> {
    let mut stack: Vec<String> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if stack.last().is_some_and(|s| s != "..") {
                    stack.pop();
                } else {
                    stack.push("..".to_string());
                }
            }
            Component::Normal(part) => stack.push(part.to_string_lossy().into_owned()),
            Component::Prefix(_) | Component::RootDir => {}
        }
    }
    stack
}

fn is_forbidden_dep_path(
    repo_root: Option<&Path>,
    manifest_dir: Option<&Path>,
    manifest_rel_dir: &Path,
    raw_dep_path: &str,
) -> bool {
    let dep_path = Path::new(raw_dep_path);
    if !dep_path.is_absolute() {
        let joined_rel = manifest_rel_dir.join(dep_path);
        let comps = normalize_lexical_components(&joined_rel);
        if comps.len() >= 2 && comps[0] == "experiments" && comps[1] == "desk-gpui" {
            return true;
        }
    }
    if let (Some(root), Some(mdir)) = (repo_root, manifest_dir) {
        let forbidden_root = root.join("experiments/desk-gpui");
        let resolved_abs = if dep_path.is_absolute() {
            dep_path.to_path_buf()
        } else {
            mdir.join(dep_path)
        };
        if let (Ok(canon_root), Ok(canon_target)) = (
            fs::canonicalize(&forbidden_root),
            fs::canonicalize(&resolved_abs),
        ) && canon_target.starts_with(&canon_root)
        {
            return true;
        }
        let abs_joined = normalize_lexical_path(&resolved_abs);
        let abs_forbidden = normalize_lexical_path(&forbidden_root);
        if abs_joined.starts_with(&abs_forbidden) {
            return true;
        }
    }
    false
}

fn normalize_lexical_path(path: &Path) -> PathBuf {
    let mut stack: Vec<Component<'_>> = Vec::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if matches!(stack.last(), Some(Component::Normal(_))) {
                    stack.pop();
                } else if !matches!(
                    stack.last(),
                    Some(Component::RootDir | Component::Prefix(_))
                ) {
                    stack.push(comp);
                }
            }
            Component::Prefix(_) | Component::RootDir | Component::Normal(_) => {
                stack.push(comp);
            }
        }
    }
    let mut out = PathBuf::new();
    for comp in stack {
        out.push(comp.as_os_str());
    }
    out
}

fn check_manifest_entries_for_forbidden_deps(
    rel_path: &str,
    abs_dirs: Option<(&Path, &Path)>,
    manifest_rel_dir: &Path,
    parsed: &ParsedToml,
    forbidden_crates: &BTreeSet<String>,
    added_lines: Option<&BTreeSet<usize>>,
    violations: &mut Vec<Violation>,
) {
    let (repo_root, manifest_dir) = match abs_dirs {
        Some((r, m)) => (Some(r), Some(m)),
        None => (None, None),
    };
    let mut reported: BTreeMap<(usize, String), String> = BTreeMap::new();

    for section in &parsed.sections {
        if added_lines.is_some_and(|lines| !lines.contains(&section.line)) {
            continue;
        }
        if let Some((dep_key, rest)) = extract_dep_ref(&section.path)
            && rest.is_empty()
            && forbidden_crates.contains(&normalize_crate_name(dep_key))
        {
            reported.insert(
                (section.line, dep_key.to_string()),
                format!(
                    "server-rs manifest must not depend on experiments/desk-gpui crate '{dep_key}' (section [{}])",
                    section.path.join(".")
                ),
            );
        }
    }

    for entry in &parsed.entries {
        let line_no = match added_lines {
            Some(lines) => {
                let Some(line) = first_added_in_span(entry.start_line, entry.end_line, lines)
                else {
                    continue;
                };
                line
            }
            None => entry.start_line,
        };
        let Some((dep_key, rest)) = extract_dep_ref(&entry.path) else {
            continue;
        };

        if forbidden_crates.contains(&normalize_crate_name(dep_key)) {
            reported
                .entry((line_no, dep_key.to_string()))
                .or_insert_with(|| {
                    format!(
                        "server-rs manifest must not depend on experiments/desk-gpui crate '{dep_key}' ({})",
                        entry.path.join(".")
                    )
                });
        }

        if rest == ["package"]
            && let TomlVal::Str(pkg_name) = &entry.value
            && forbidden_crates.contains(&normalize_crate_name(pkg_name))
        {
            reported.insert(
                (line_no, dep_key.to_string()),
                format!(
                    "server-rs manifest must not alias experiments/desk-gpui crate '{pkg_name}' via {dep_key}.package ({})",
                    entry.path.join(".")
                ),
            );
        }

        if rest == ["path"]
            && let TomlVal::Str(raw_dep_path) = &entry.value
            && is_forbidden_dep_path(repo_root, manifest_dir, manifest_rel_dir, raw_dep_path)
        {
            reported.insert(
                (line_no, dep_key.to_string()),
                format!(
                    "server-rs manifest must not depend on experiments/desk-gpui path '{raw_dep_path}' ({})",
                    entry.path.join(".")
                ),
            );
        }
    }

    for ((line, _dep_key), message) in reported {
        violations.push(Violation {
            rule: RepoGuardRule::NoServerRsToDeskGpuiDep.as_str(),
            path: rel_path.to_string(),
            line,
            message,
        });
    }
}

fn check_workspace_manifest(
    repo_root: &Path,
    ws_rel: &str,
    ws_path: &Path,
    violations: &mut Vec<Violation>,
) {
    let content = match fs::read_to_string(ws_path) {
        Ok(c) => c,
        Err(err) => {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: ws_rel.to_string(),
                line: 1,
                message: format!("failed to read workspace manifest: {err}"),
            });
            return;
        }
    };

    let parsed = parse_toml(&content);
    validate_no_misnested_or_weak_entries(ws_rel, &parsed, violations);

    let ws_forbids = has_forbid_unsafe(&parsed, &["workspace", "lints", "rust", "unsafe_code"]);
    let ws_dir = ws_path.parent().unwrap_or(repo_root);
    let ws_rel_dir = Path::new(ws_rel).parent().unwrap_or(Path::new(""));
    let members = extract_workspace_members(&parsed);

    let mut any_inherits_ws = false;
    for member in members {
        let member_path = ws_dir.join(&member).join("Cargo.toml");
        let member_rel = join_rel_posix(ws_rel_dir, &format!("{member}/Cargo.toml"));
        let member_content = match fs::read_to_string(&member_path) {
            Ok(c) => c,
            Err(err) => {
                violations.push(Violation {
                    rule: "ADR-0001-UNSAFE",
                    path: member_rel,
                    line: 1,
                    message: format!("failed to read member manifest: {err}"),
                });
                continue;
            }
        };

        let member_parsed = parse_toml(&member_content);
        validate_no_misnested_or_weak_entries(&member_rel, &member_parsed, violations);

        let member_forbids = has_forbid_unsafe(&member_parsed, &["lints", "rust", "unsafe_code"]);
        let member_inherits = has_lints_workspace_true(&member_parsed);
        if member_inherits {
            any_inherits_ws = true;
        }

        let protected = member_forbids || (member_inherits && ws_forbids);
        if !protected {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: member_rel.clone(),
                line: 1,
                message: "crate manifest must enforce unsafe_code = \"forbid\" directly or via [lints] workspace = true with workspace unsafe_code = \"forbid\"".to_string(),
            });
        }

        if member_rel == "crates/af-provider-exec/Cargo.toml" {
            check_zero_external_deps(&member_rel, &member_parsed, violations);
        }
    }

    if any_inherits_ws && !ws_forbids {
        violations.push(Violation {
            rule: "ADR-0001-UNSAFE",
            path: ws_rel.to_string(),
            line: 1,
            message: "workspace manifest must set [workspace.lints.rust] unsafe_code = \"forbid\" for members inheriting workspace lints".to_string(),
        });
    }
}

fn check_zero_external_deps(rel_path: &str, parsed: &ParsedToml, violations: &mut Vec<Violation>) {
    for entry in &parsed.entries {
        let is_dep = entry.path.first().map(String::as_str) == Some("dependencies")
            || entry.path.first().map(String::as_str) == Some("build-dependencies")
            || (entry.path.first().map(String::as_str) == Some("target")
                && entry
                    .path
                    .get(2)
                    .is_some_and(|s| s == "dependencies" || s == "build-dependencies"));
        if is_dep {
            violations.push(Violation {
                rule: "ADR-0006-PROVIDER-EXEC-ZERO-DEPS",
                path: rel_path.to_string(),
                line: entry.start_line,
                message: format!(
                    "af-provider-exec must have zero external dependencies (found {})",
                    entry.path.join(".")
                ),
            });
        }
    }
}

fn validate_no_misnested_or_weak_entries(
    rel_path: &str,
    parsed: &ParsedToml,
    violations: &mut Vec<Violation>,
) {
    for entry in &parsed.entries {
        if is_misnested_rust_unsafe_path(&entry.path) {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: rel_path.to_string(),
                line: entry.start_line,
                message:
                    "invalid nested rust.unsafe_code under [lints.rust] or [workspace.lints.rust]"
                        .to_string(),
            });
        } else if is_unsafe_code_level_path(&entry.path)
            && !matches!(&entry.value, TomlVal::Str(v) if v == "forbid")
        {
            violations.push(Violation {
                rule: "ADR-0001-UNSAFE",
                path: rel_path.to_string(),
                line: entry.start_line,
                message: "Cargo.toml unsafe_code lint must be \"forbid\"".to_string(),
            });
        }
    }
}

fn has_forbid_unsafe(parsed: &ParsedToml, base_path: &[&str]) -> bool {
    let mut level_path: Vec<&str> = base_path.to_vec();
    level_path.push("level");

    let mut found = false;
    for entry in &parsed.entries {
        let entry_refs: Vec<&str> = entry.path.iter().map(String::as_str).collect();
        if entry_refs.as_slice() == base_path || entry_refs.as_slice() == level_path.as_slice() {
            if matches!(&entry.value, TomlVal::Str(s) if s == "forbid") {
                found = true;
            } else {
                return false;
            }
        }
    }
    found
}

fn has_lints_workspace_true(parsed: &ParsedToml) -> bool {
    parsed.entries.iter().any(|entry| {
        entry.path.as_slice() == ["lints", "workspace"]
            && matches!(entry.value, TomlVal::Bool(true))
    })
}

fn extract_workspace_members(parsed: &ParsedToml) -> Vec<String> {
    let mut members = Vec::new();
    for entry in &parsed.entries {
        if entry.path.as_slice() == ["workspace", "members"]
            && let TomlVal::Array(items) = &entry.value
        {
            for item in items {
                if let TomlVal::Str(s) = item {
                    members.push(s.clone());
                }
            }
        }
    }
    members
}

fn is_unsafe_code_level_path(path: &[String]) -> bool {
    let refs: Vec<&str> = path.iter().map(String::as_str).collect();
    matches!(
        refs.as_slice(),
        ["lints", "rust", "unsafe_code"]
            | ["lints", "rust", "unsafe_code", "level"]
            | ["workspace", "lints", "rust", "unsafe_code"]
            | ["workspace", "lints", "rust", "unsafe_code", "level"]
    )
}

fn is_misnested_rust_unsafe_path(path: &[String]) -> bool {
    let refs: Vec<&str> = path.iter().map(String::as_str).collect();
    matches!(
        refs.as_slice(),
        ["lints", "rust", "rust", "unsafe_code"]
            | ["lints", "rust", "rust", "unsafe_code", "level"]
            | ["workspace", "lints", "rust", "rust", "unsafe_code"]
            | ["workspace", "lints", "rust", "rust", "unsafe_code", "level"]
    )
}

fn join_rel_posix(dir: &Path, child: &str) -> String {
    let dir_str = dir.to_string_lossy();
    if dir_str.is_empty() {
        child.to_string()
    } else {
        format!("{dir_str}/{child}")
    }
}

fn parse_toml(input: &str) -> ParsedToml {
    let normalized = input.replace("\r\n", "\n");
    let raw_lines: Vec<&str> = normalized.split('\n').collect();
    let mut sections = Vec::new();
    let mut entries = Vec::new();
    let mut current_section: Vec<String> = Vec::new();

    let mut i = 0usize;
    while i < raw_lines.len() {
        let line_no = i + 1;
        let stripped = strip_toml_comment(raw_lines[i]).trim();
        if stripped.is_empty() {
            i += 1;
            continue;
        }

        if stripped.starts_with('[') {
            if let Some(header_path) = parse_section_header(stripped) {
                current_section = header_path.clone();
                if !stripped.starts_with("[[") {
                    sections.push(TomlSectionHeader {
                        path: header_path,
                        line: line_no,
                    });
                }
            }
            i += 1;
            continue;
        }

        if let Some((key_raw, val_first)) = split_key_value(stripped) {
            let key_parts = parse_dotted_key(key_raw);
            if key_parts.is_empty() {
                i += 1;
                continue;
            }

            let mut val_buf = val_first.trim().to_string();
            let start_line = line_no;
            let mut end_line = line_no;

            while needs_more_lines(&val_buf) && i + 1 < raw_lines.len() {
                i += 1;
                end_line = i + 1;
                let next_part = strip_toml_comment(raw_lines[i]).trim();
                if !next_part.is_empty() {
                    val_buf.push(' ');
                    val_buf.push_str(next_part);
                }
            }

            let mut full_path = current_section.clone();
            full_path.extend(key_parts);
            collect_value_entries(
                &full_path,
                val_buf.trim(),
                start_line,
                end_line,
                &mut entries,
            );
        }

        i += 1;
    }

    ParsedToml { sections, entries }
}

fn collect_value_entries(
    base_path: &[String],
    raw_val: &str,
    start_line: usize,
    end_line: usize,
    out: &mut Vec<TomlEntry>,
) {
    if raw_val.starts_with('{') && raw_val.ends_with('}') && raw_val.len() >= 2 {
        let inner = &raw_val[1..raw_val.len() - 1];
        let mut saw_level = false;
        let before = out.len();
        for item in split_top_level(inner, b',') {
            let item = item.trim();
            if item.is_empty() {
                continue;
            }
            if let Some((k, v)) = split_key_value(item) {
                let child_parts = parse_dotted_key(k);
                if child_parts.as_slice() == ["level"] {
                    saw_level = true;
                }
                let mut child_path = base_path.to_vec();
                child_path.extend(child_parts);
                collect_value_entries(&child_path, v.trim(), start_line, end_line, out);
            }
        }
        if (!saw_level && is_unsafe_code_level_path(base_path)) || out.len() == before {
            out.push(TomlEntry {
                path: base_path.to_vec(),
                value: TomlVal::Other(raw_val.to_string()),
                start_line,
                end_line,
            });
        }
        return;
    }

    let val = parse_toml_value(raw_val);
    out.push(TomlEntry {
        path: base_path.to_vec(),
        value: val,
        start_line,
        end_line,
    });
}

fn parse_toml_value(raw: &str) -> TomlVal {
    let trimmed = raw.trim();
    if trimmed == "true" {
        return TomlVal::Bool(true);
    }
    if trimmed == "false" {
        return TomlVal::Bool(false);
    }
    if let Some(s) = parse_toml_string(trimmed) {
        return TomlVal::Str(s);
    }
    if trimmed.starts_with('[') && trimmed.ends_with(']') && trimmed.len() >= 2 {
        let inner = &trimmed[1..trimmed.len() - 1];
        let items = split_top_level(inner, b',')
            .into_iter()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(parse_toml_value)
            .collect();
        return TomlVal::Array(items);
    }
    TomlVal::Other(trimmed.to_string())
}

fn parse_toml_string(raw: &str) -> Option<String> {
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        let inner = &raw[1..raw.len() - 1];
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('r') => out.push('\r'),
                    Some('t') => out.push('\t'),
                    Some('"') => out.push('"'),
                    Some('\\') => out.push('\\'),
                    Some(other) => out.push(other),
                    None => break,
                }
            } else {
                out.push(c);
            }
        }
        return Some(out);
    }
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        return Some(raw[1..raw.len() - 1].to_string());
    }
    None
}

fn parse_section_header(line: &str) -> Option<Vec<String>> {
    let inner = if let Some(rest) = line.strip_prefix("[[") {
        rest.strip_suffix("]]")?
    } else {
        line.strip_prefix('[')?.strip_suffix(']')?
    };
    let parts = parse_dotted_key(inner);
    if parts.is_empty() { None } else { Some(parts) }
}

fn parse_dotted_key(raw: &str) -> Vec<String> {
    split_top_level(raw, b'.')
        .into_iter()
        .map(str::trim)
        .filter(|seg| !seg.is_empty())
        .map(|seg| parse_toml_string(seg).unwrap_or_else(|| seg.to_string()))
        .collect()
}

fn split_key_value(line: &str) -> Option<(&str, &str)> {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
        } else {
            match b {
                b'"' | b'\'' => quote = Some(b),
                b'=' => return Some((&line[..i], &line[i + 1..])),
                _ => {}
            }
        }
        i += 1;
    }
    None
}

fn needs_more_lines(val: &str) -> bool {
    let bytes = val.as_bytes();
    let mut quote: Option<u8> = None;
    let mut brace_depth = 0usize;
    let mut bracket_depth = 0usize;
    let mut i = 0usize;

    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'{' => brace_depth += 1,
            b'}' => brace_depth = brace_depth.saturating_sub(1),
            b'[' => bracket_depth += 1,
            b']' => bracket_depth = bracket_depth.saturating_sub(1),
            _ => {}
        }
        i += 1;
    }
    brace_depth > 0 || bracket_depth > 0
}

fn strip_toml_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut quote: Option<u8> = None;
    let mut i = 0usize;
    while i < bytes.len() {
        let b = bytes[i];
        if let Some(q) = quote {
            if q == b'"' && b == b'\\' {
                i += 2;
                continue;
            }
            if b == q {
                quote = None;
            }
            i += 1;
            continue;
        }
        match b {
            b'"' | b'\'' => quote = Some(b),
            b'#' => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}
