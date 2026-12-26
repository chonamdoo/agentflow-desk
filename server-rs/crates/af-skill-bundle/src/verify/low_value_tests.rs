use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;
use std::process::Command;

use super::{
    AddedDiffLine, CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN, CheckStatus, SkillComplianceCheck,
    is_test_path,
};
use crate::fs_no_follow::read_regular_file_no_follow;

pub const UNSHIP_TRIGGER: &str = "Remove once the three provider CLIs stop writing source-reading and constant-mirroring tests by themselves: no finding from this check and none from code review for 3 consecutive months. Delete verify/low_value_tests.rs, its mod line and call in verify.rs, CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN with its check_ids_for_skill entries, and its tests in tests/auto_resolve_and_verify.rs.";

const CLASS_B_OFF_ENV: &str = "AFDESK_B_OFF";
const MAX_TEST_SOURCE_BYTES: u64 = 2 * 1024 * 1024;
const SOURCE_EXTENSIONS: [&str; 10] = [
    ".rs", ".ts", ".tsx", ".js", ".jsx", ".kt", ".kts", ".swift", ".py", ".css",
];
const NON_PRODUCT_DIRS: [&str; 4] = ["fixtures", "testdata", "golden", ".agent-flow"];

struct MacroCall<'a> {
    first_line: usize,
    last_line: usize,
    args: &'a str,
}

pub(super) fn run_check(
    skill_slug: &str,
    lines: &[AddedDiffLine],
    workspace_root: Option<&Path>,
) -> (SkillComplianceCheck, bool) {
    let report = |status, evidence| SkillComplianceCheck {
        skill_slug: skill_slug.to_string(),
        check_id: CHECK_NO_LOW_VALUE_TEST_ANTIPATTERN.to_string(),
        status,
        evidence,
    };
    if std::env::var(CLASS_B_OFF_ENV).ok().as_deref() == Some("1") {
        let skipped = report(
            CheckStatus::Disabled,
            vec![format!("Check skipped because {CLASS_B_OFF_ENV}=1")],
        );
        return (skipped, false);
    }

    let mut test_files: BTreeMap<&str, Vec<&AddedDiffLine>> = BTreeMap::new();
    for line in lines {
        if line.path.ends_with(".rs")
            && is_test_path(&line.path)
            && !is_rule_fixture_path(&line.path)
        {
            test_files.entry(&line.path).or_default().push(line);
        }
    }

    let prefix = match workspace_root {
        Some(root) if !test_files.is_empty() => git_prefix(root),
        _ => String::new(),
    };
    let mut findings = Vec::new();
    let mut unjudged = Vec::new();
    for (diff_path, added) in test_files {
        let judged = workspace_root.is_some_and(|root| {
            let Some((rel, source)) = read_matching_source(root, diff_path, &prefix, &added) else {
                return false;
            };
            let added_numbers: BTreeSet<usize> = added.iter().map(|l| l.line_number).collect();
            judge_test_source(
                root,
                &rel,
                diff_path,
                &source,
                &added_numbers,
                &mut findings,
            );
            true
        });
        if !judged {
            unjudged.push(format!(
                "{diff_path}: not judged (workspace file is unavailable or differs from the diff)"
            ));
        }
    }

    let found = !findings.is_empty();
    findings.append(&mut unjudged);
    let status = if findings.is_empty() {
        CheckStatus::Passed
    } else {
        CheckStatus::AdvisoryOnly
    };
    (report(status, findings), found)
}

fn judge_test_source(
    root: &Path,
    rel: &str,
    diff_path: &str,
    source: &str,
    added: &BTreeSet<usize>,
    findings: &mut Vec<String>,
) {
    let cleaned = strip_rust_comments_preserving_newlines(source);
    for call in find_rust_macro_calls(&cleaned, "include_str") {
        let Some(line) = added.range(call.first_line..=call.last_line).next() else {
            continue;
        };
        if include_target(root, rel, call.args)
            .is_some_and(|target| is_product_source(root, rel, &target))
        {
            findings.push(format!(
                "{diff_path}:{line}: source-file include_str! in test belongs in a static linter"
            ));
        }
    }
    for call in find_rust_macro_calls(&cleaned, "assert_eq") {
        if !added.contains(&call.first_line) {
            continue;
        }
        let args = split_top_level_args(call.args);
        let is_mirror = |name: &str, value: &str| {
            is_upper_snake_const_ident(name) && string_literal_value(value).is_some()
        };
        if args.len() >= 2 && (is_mirror(args[0], args[1]) || is_mirror(args[1], args[0])) {
            findings.push(format!(
                "{diff_path}:{}: constant literal self-mirror assert_eq!(CONST, \"...\")",
                call.first_line
            ));
        }
    }
}

fn git_prefix(root: &Path) -> String {
    Command::new("git")
        .current_dir(root)
        .args(["-c", "core.quotepath=off", "rev-parse", "--show-prefix"])
        .output()
        .ok()
        .filter(|out| out.status.success())
        .map(|out| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
        .unwrap_or_default()
}

fn read_matching_source(
    root: &Path,
    diff_path: &str,
    prefix: &str,
    added: &[&AddedDiffLine],
) -> Option<(String, String)> {
    let without_prefix = diff_path
        .strip_prefix(prefix)
        .filter(|_| !prefix.is_empty());
    without_prefix
        .into_iter()
        .chain([diff_path])
        .find_map(|rel| {
            let bytes = read_regular_file_no_follow(root, rel, MAX_TEST_SOURCE_BYTES).ok()?;
            let source = String::from_utf8(bytes).ok()?;
            let file_lines: Vec<&str> = source.lines().collect();
            added
                .iter()
                .all(|l| file_lines.get(l.line_number - 1) == Some(&l.content.as_str()))
                .then(|| (rel.to_string(), source))
        })
}

fn is_rule_fixture_path(path: &str) -> bool {
    let norm = path.replace('\\', "/");
    norm.contains(".agent-flow/checks/fixtures/") || norm.contains(".agent-flow/fixtures/")
}

fn parent_dir(rel: &str) -> &str {
    rel.rsplit_once('/').map_or("", |(dir, _)| dir)
}

fn join_relative(base: &str, rel: &str) -> Option<String> {
    if rel.starts_with('/') {
        return None;
    }
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for part in rel.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            other => parts.push(other),
        }
    }
    Some(parts.join("/"))
}

fn crate_root<'a>(root: &Path, mut dir: &'a str) -> Option<&'a str> {
    loop {
        if root.join(dir).join("Cargo.toml").is_file() {
            return Some(dir);
        }
        if dir.is_empty() {
            return None;
        }
        dir = parent_dir(dir);
    }
}

fn include_target(root: &Path, test_rel: &str, args: &str) -> Option<String> {
    let expr = args.trim().trim_end_matches(',').trim_end();
    let test_dir = parent_dir(test_rel);
    if let Some(literal) = string_literal_value(expr) {
        return join_relative(test_dir, literal);
    }
    if !expr.starts_with("concat") {
        return None;
    }
    let concat = find_rust_macro_calls(expr, "concat").into_iter().next()?;
    let mut manifest_dir = None;
    let mut joined = String::new();
    for (index, arg) in split_top_level_args(concat.args).into_iter().enumerate() {
        if let Some(literal) = string_literal_value(arg) {
            joined.push_str(literal);
        } else if index == 0 && arg.split_whitespace().collect::<String>() == MANIFEST_DIR_ENV {
            manifest_dir = Some(crate_root(root, test_dir)?);
        } else {
            return None;
        }
    }
    match manifest_dir {
        Some(dir) => join_relative(dir, joined.trim_start_matches('/')),
        None => join_relative(test_dir, &joined),
    }
}

const MANIFEST_DIR_ENV: &str = "env!(\"CARGO_MANIFEST_DIR\")";

fn is_product_source(root: &Path, test_rel: &str, target: &str) -> bool {
    let lower = target.to_ascii_lowercase();
    let mut dirs: Vec<&str> = lower.split('/').collect();
    dirs.pop();
    SOURCE_EXTENSIONS.iter().any(|ext| lower.ends_with(ext))
        && dirs.contains(&"src")
        && !dirs.iter().any(|dir| NON_PRODUCT_DIRS.contains(dir))
        && !is_test_path(target)
        && parent_dir(target) != parent_dir(test_rel)
        && fs::symlink_metadata(root.join(target)).is_ok_and(|meta| meta.is_file())
}

fn is_upper_snake_const_ident(token: &str) -> bool {
    let trimmed = token.trim();
    let ident = trimmed.rsplit("::").next().unwrap_or(trimmed);
    if trimmed
        .split("::")
        .any(|part| part.is_empty() || !part.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
        || !ident.contains('_')
    {
        return false;
    }
    let mut chars = ident.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    first.is_ascii_uppercase()
        && chars.all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
}

fn string_literal_value(token: &str) -> Option<&str> {
    let t = token.trim();
    if !(t.starts_with('"') || t.starts_with('r')) || literal_end(t, 0) != Some(t.len()) {
        return None;
    }
    t.get(t.find('"')? + 1..t.rfind('"')?)
}

fn follows_identifier(bytes: &[u8], at: usize) -> bool {
    at > 0 && (bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_')
}

fn literal_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if bytes.get(start) == Some(&b'"') {
        return Some(quoted_end(bytes, start));
    }
    match_rust_char_literal_end(src, start).or_else(|| raw_string_end(src, start))
}

fn quoted_end(bytes: &[u8], start: usize) -> usize {
    let mut i = start + 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 2,
            b'"' => return i + 1,
            _ => i += 1,
        }
    }
    bytes.len()
}

fn raw_string_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    if follows_identifier(bytes, start) {
        return None;
    }
    let mut j = match (bytes.get(start), bytes.get(start + 1)) {
        (Some(b'r'), _) => start + 1,
        (Some(b'b' | b'c'), Some(b'r')) => start + 2,
        _ => return None,
    };
    let mut hashes = 0usize;
    while bytes.get(j) == Some(&b'#') {
        hashes += 1;
        j += 1;
    }
    if bytes.get(j) != Some(&b'"') {
        return None;
    }
    let end_delim = format!("\"{}", "#".repeat(hashes));
    Some(
        src[j + 1..]
            .find(&end_delim)
            .map_or(src.len(), |rel| j + 1 + rel + end_delim.len()),
    )
}

fn match_rust_char_literal_end(src: &str, start: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let quote_pos = if bytes.get(start) == Some(&b'\'') {
        start
    } else if bytes.get(start) == Some(&b'b')
        && bytes.get(start + 1) == Some(&b'\'')
        && !follows_identifier(bytes, start)
    {
        start + 1
    } else {
        return None;
    };
    let next = quote_pos + 1;
    let b = *bytes.get(next)?;
    if b == b'\'' || b == b'\n' {
        return None;
    }
    if b == b'\\' {
        let esc = *bytes.get(next + 1)?;
        if esc == b'x' {
            let h1 = *bytes.get(next + 2)?;
            let h2 = *bytes.get(next + 3)?;
            if h1.is_ascii_hexdigit()
                && h2.is_ascii_hexdigit()
                && bytes.get(next + 4) == Some(&b'\'')
            {
                return Some(next + 5);
            }
            return None;
        }
        if esc == b'u' && bytes.get(next + 2) == Some(&b'{') {
            let mut k = next + 3;
            let mut has_hex = false;
            while let Some(&c) = bytes.get(k) {
                if c == b'}' {
                    if has_hex && bytes.get(k + 1) == Some(&b'\'') {
                        return Some(k + 2);
                    }
                    return None;
                }
                if c.is_ascii_hexdigit() {
                    has_hex = true;
                } else if c != b'_' {
                    return None;
                }
                k += 1;
            }
            return None;
        }
        let ch = src.get(next + 1..)?.chars().next()?;
        let close = next + 1 + ch.len_utf8();
        if bytes.get(close) == Some(&b'\'') {
            return Some(close + 1);
        }
        return None;
    }
    let ch = src.get(next..)?.chars().next()?;
    let close = next + ch.len_utf8();
    (bytes.get(close) == Some(&b'\'')).then_some(close + 1)
}

fn strip_rust_comments_preserving_newlines(src: &str) -> String {
    let bytes = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = literal_end(src, i) {
            out.push_str(&src[i..end]);
            i = end;
            continue;
        }
        let b = bytes[i];
        if b == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                out.push(' ');
                i += 1;
            }
            continue;
        }
        if b == b'/' && bytes.get(i + 1) == Some(&b'*') {
            let mut depth = 1usize;
            out.push_str("  ");
            i += 2;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
                    depth += 1;
                    out.push_str("  ");
                    i += 2;
                } else if bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/') {
                    depth -= 1;
                    out.push_str("  ");
                    i += 2;
                } else {
                    let ch = src[i..].chars().next().unwrap_or(' ');
                    out.push(if ch == '\n' { '\n' } else { ' ' });
                    i += ch.len_utf8();
                }
            }
            continue;
        }
        let ch = src[i..].chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn macro_args_span(src: &str, at: usize, name: &str) -> Option<(usize, usize)> {
    if follows_identifier(src.as_bytes(), at) {
        return None;
    }
    let rest = src[at..]
        .strip_prefix(name)?
        .trim_start()
        .strip_prefix('!')?
        .trim_start();
    if !rest.starts_with(['(', '[', '{']) {
        return None;
    }
    let open = src.len() - rest.len();
    let bytes = src.as_bytes();
    let mut depth = 0usize;
    let mut i = open;
    while i < bytes.len() {
        if let Some(end) = literal_end(src, i) {
            i = end;
            continue;
        }
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return Some((open + 1, i));
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn find_rust_macro_calls<'a>(cleaned: &'a str, name: &str) -> Vec<MacroCall<'a>> {
    let line_of = |at: usize| cleaned[..at].matches('\n').count() + 1;
    let mut calls = Vec::new();
    let mut i = 0usize;
    while i < cleaned.len() {
        if let Some(end) = literal_end(cleaned, i) {
            i = end;
            continue;
        }
        if let Some((start, end)) = macro_args_span(cleaned, i, name) {
            calls.push(MacroCall {
                first_line: line_of(i),
                last_line: line_of(end),
                args: &cleaned[start..end],
            });
            i = end + 1;
            continue;
        }
        i += cleaned[i..].chars().next().map_or(1, char::len_utf8);
    }
    calls
}

fn split_top_level_args(expr: &str) -> Vec<&str> {
    let bytes = expr.as_bytes();
    let mut args = Vec::new();
    let mut depth = 0usize;
    let mut start = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = literal_end(expr, i) {
            i = end;
            continue;
        }
        match bytes[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            b',' if depth == 0 => {
                args.push(expr[start..i].trim());
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    let tail = expr[start..].trim();
    if !tail.is_empty() {
        args.push(tail);
    }
    args
}
