use std::fs;
use std::path::Path;

use af_adr_lint::diff::{FileDiff, FileStatus, HunkLine};
use af_adr_lint::lexer::{Language, lex_source};
use af_adr_lint::rules::is_forbidden_secret_filename;

use crate::adapter::deterministic_violation_fingerprint;
use crate::glob::{matches_any_glob, normalize_posix_path};
use crate::schema::{ArchViolation, RuleConfig, RuleKind};

const SKIP_WALK_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "build",
    "dist",
    ".venv",
    "venv",
    ".gradle",
    ".idea",
    "__pycache__",
];

pub fn evaluate_universal_rule_on_diff(
    rule: &RuleConfig,
    repo_excludes: &[String],
    file_diffs: &[FileDiff],
    file_contents: &dyn Fn(&FileDiff) -> Option<String>,
) -> Vec<ArchViolation> {
    let mut violations = Vec::new();
    for file_diff in file_diffs {
        if file_diff.status == FileStatus::Deleted || file_diff.is_binary {
            continue;
        }
        let Some(raw_path) = file_diff.new_path.as_deref() else {
            continue;
        };
        let rel_path = normalize_posix_path(raw_path);
        if is_excluded(&rel_path, repo_excludes, &rule.exclude_globs) {
            continue;
        }
        if !rule.scope_globs.is_empty() && !matches_any_glob(&rule.scope_globs, &rel_path) {
            continue;
        }

        match rule.kind {
            RuleKind::SecretFileHygiene => {
                if let Some(name) = Path::new(&rel_path).file_name().and_then(|n| n.to_str())
                    && is_forbidden_secret_filename(name)
                {
                    violations.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: rel_path.clone(),
                        line: 1,
                        fingerprint: format!("secret_file:{rel_path}"),
                        message: format!(
                            "secret, certificate, or signing file is forbidden: {name}"
                        ),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
            RuleKind::FrozenPath => {
                if file_diff.status == FileStatus::Added || file_diff.has_added_lines() {
                    let line = file_diff
                        .added_line_numbers()
                        .into_iter()
                        .next()
                        .unwrap_or(1);
                    violations.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: rel_path.clone(),
                        line,
                        fingerprint: format!("frozen_path:{rel_path}"),
                        message: format!(
                            "modifications inside frozen path are forbidden: {rel_path}"
                        ),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
            RuleKind::DiffTokenRatchet => {
                evaluate_diff_token_ratchet_file(
                    rule,
                    &rel_path,
                    file_diff,
                    file_contents(file_diff).as_deref(),
                    &mut violations,
                );
            }
            RuleKind::GraphAdapter | RuleKind::CheckAdapter | RuleKind::AgyTerms => {}
        }
    }
    violations.sort();
    violations.dedup();
    violations
}

pub fn evaluate_universal_rule_on_tree(
    rule: &RuleConfig,
    repo_excludes: &[String],
    root: &Path,
) -> Vec<ArchViolation> {
    let files = collect_repo_files(root, repo_excludes, &rule.exclude_globs);
    let mut violations = Vec::new();
    for rel_path in files {
        if !rule.scope_globs.is_empty() && !matches_any_glob(&rule.scope_globs, &rel_path) {
            continue;
        }
        match rule.kind {
            RuleKind::SecretFileHygiene => {
                if let Some(name) = Path::new(&rel_path).file_name().and_then(|n| n.to_str())
                    && is_forbidden_secret_filename(name)
                {
                    violations.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: rel_path.clone(),
                        line: 1,
                        fingerprint: format!("secret_file:{rel_path}"),
                        message: format!(
                            "secret, certificate, or signing file is forbidden: {name}"
                        ),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
            RuleKind::FrozenPath => {
                violations.push(ArchViolation {
                    rule_id: rule.id.clone(),
                    mode: rule.mode,
                    path: rel_path.clone(),
                    line: 1,
                    fingerprint: format!("frozen_path:{rel_path}"),
                    message: format!("file exists under frozen path: {rel_path}"),
                    baselined: false,
                    related_paths: Vec::new(),
                });
            }
            RuleKind::DiffTokenRatchet => {
                let Ok(content) = fs::read_to_string(root.join(&rel_path)) else {
                    continue;
                };
                evaluate_token_scan_full_file(rule, &rel_path, &content, &mut violations);
            }
            RuleKind::GraphAdapter | RuleKind::CheckAdapter | RuleKind::AgyTerms => {}
        }
    }
    violations.sort();
    violations.dedup();
    violations
}

pub fn collect_repo_files(
    root: &Path,
    repo_excludes: &[String],
    rule_excludes: &[String],
) -> Vec<String> {
    let mut out = Vec::new();
    walk_dir(root, root, repo_excludes, rule_excludes, &mut out);
    out.sort();
    out
}

fn walk_dir(
    root: &Path,
    dir: &Path,
    repo_excludes: &[String],
    rule_excludes: &[String],
    out: &mut Vec<String>,
) {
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
        let Ok(rel) = path.strip_prefix(root) else {
            continue;
        };
        let rel_str = normalize_posix_path(&rel.to_string_lossy());
        if meta.is_dir() {
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if SKIP_WALK_DIRS.contains(&name) {
                continue;
            }
            if is_excluded(&rel_str, repo_excludes, rule_excludes) {
                continue;
            }
            walk_dir(root, &path, repo_excludes, rule_excludes, out);
        } else if meta.is_file() && !is_excluded(&rel_str, repo_excludes, rule_excludes) {
            out.push(normalize_posix_path(&rel_str));
        }
    }
}

pub fn is_excluded(rel_path: &str, repo_excludes: &[String], rule_excludes: &[String]) -> bool {
    matches_any_glob(repo_excludes, rel_path) || matches_any_glob(rule_excludes, rel_path)
}

fn evaluate_diff_token_ratchet_file(
    rule: &RuleConfig,
    rel_path: &str,
    file_diff: &FileDiff,
    content: Option<&str>,
    violations: &mut Vec<ArchViolation>,
) {
    let lang = Language::from_path(rel_path);
    let lexed = content.and_then(|src| lang.map(|l| lex_source(l, src)));

    let mut removed_lines_raw: Vec<&str> = Vec::new();
    for hunk in &file_diff.hunks {
        for line in &hunk.lines {
            if let HunkLine::Removed { text } = line {
                removed_lines_raw.push(text.as_str());
            }
        }
    }
    let removed_code_no_strings = if removed_lines_raw.is_empty() {
        String::new()
    } else {
        let joined = removed_lines_raw.join("\n");
        lang.map(|l| lex_source(l, &joined).code_no_strings)
            .unwrap_or(joined)
    };

    for token in &rule.tokens {
        if token.is_empty() {
            continue;
        }
        let mut added_hits: Vec<usize> = Vec::new();

        for hunk in &file_diff.hunks {
            for line in &hunk.lines {
                if let HunkLine::Added { line_no, text } = line {
                    let searchable = lexed
                        .as_ref()
                        .and_then(|lx| lx.line_view(*line_no))
                        .map(|lv| lv.code_no_strings.as_str())
                        .unwrap_or(text.as_str());
                    let count = searchable.matches(token.as_str()).count();
                    for _ in 0..count {
                        added_hits.push(*line_no);
                    }
                }
            }
        }

        let removed_count = removed_code_no_strings.matches(token.as_str()).count();

        if rule.net_delta {
            if added_hits.len() > removed_count {
                let first_line = added_hits[0];
                violations.push(ArchViolation {
                    rule_id: rule.id.clone(),
                    mode: rule.mode,
                    path: rel_path.to_string(),
                    line: first_line,
                    fingerprint: deterministic_violation_fingerprint(
                        &rule.id,
                        rel_path,
                        &format!("net_delta:{token}"),
                    ),
                    message: format!(
                        "net increase of forbidden token '{}' (+{} / -{})",
                        token,
                        added_hits.len(),
                        removed_count
                    ),
                    baselined: false,
                    related_paths: Vec::new(),
                });
            }
        } else {
            let mut reported_lines = std::collections::BTreeSet::new();
            for line_no in added_hits {
                if reported_lines.insert(line_no) {
                    violations.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: rel_path.to_string(),
                        line: line_no,
                        fingerprint: deterministic_violation_fingerprint(
                            &rule.id,
                            rel_path,
                            &format!("token:{token}:{line_no}"),
                        ),
                        message: format!("added forbidden token '{token}'"),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
        }
    }
}

fn evaluate_token_scan_full_file(
    rule: &RuleConfig,
    rel_path: &str,
    content: &str,
    violations: &mut Vec<ArchViolation>,
) {
    let lexed = Language::from_path(rel_path).map(|l| lex_source(l, content));
    for token in &rule.tokens {
        if token.is_empty() {
            continue;
        }
        if let Some(ref lx) = lexed {
            for lv in &lx.line_views {
                if lv.code_no_strings.contains(token.as_str()) {
                    violations.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: rel_path.to_string(),
                        line: lv.line_no,
                        fingerprint: deterministic_violation_fingerprint(
                            &rule.id,
                            rel_path,
                            &format!("token:{token}:{}", lv.line_no),
                        ),
                        message: format!("forbidden token '{token}' found"),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
        } else {
            for (idx, line) in content.lines().enumerate() {
                if line.contains(token.as_str()) {
                    let line_no = idx + 1;
                    violations.push(ArchViolation {
                        rule_id: rule.id.clone(),
                        mode: rule.mode,
                        path: rel_path.to_string(),
                        line: line_no,
                        fingerprint: deterministic_violation_fingerprint(
                            &rule.id,
                            rel_path,
                            &format!("token:{token}:{line_no}"),
                        ),
                        message: format!("forbidden token '{token}' found"),
                        baselined: false,
                        related_paths: Vec::new(),
                    });
                }
            }
        }
    }
}
