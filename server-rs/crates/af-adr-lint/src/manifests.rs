use std::collections::BTreeSet;
use std::fs;
use std::path::Path;

use crate::Violation;

const WORKSPACE_MANIFESTS: [&str; 3] = [
    "Cargo.toml",
    "server-rs/Cargo.toml",
    "experiments/desk-gpui/Cargo.toml",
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
        let Some(line_no) = first_added_in_range(entry.start_line, entry.end_line, added_lines)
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

fn first_added_in_range(
    start_line: usize,
    end_line: usize,
    added_lines: &BTreeSet<usize>,
) -> Option<usize> {
    added_lines.range(start_line..=end_line).next().copied()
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
        if !saw_level && is_unsafe_code_level_path(base_path) {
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

fn split_top_level(input: &str, delim: u8) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut parts = Vec::new();
    let mut start = 0usize;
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
            c if c == delim && brace_depth == 0 && bracket_depth == 0 => {
                parts.push(&input[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&input[start..]);
    parts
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
