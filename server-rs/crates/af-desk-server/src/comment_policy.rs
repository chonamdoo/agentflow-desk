use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Component, Path};

use af_adr_lint::diff::{FileStatus, parse_unified_diff};
use af_adr_lint::lexer::Language;
use af_adr_lint::{CommentFinding, lint_comments_in_diff_with_files};
use af_skill_bundle::fs_no_follow::read_opened_regular_no_follow;
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const MAX_COMMENT_POLICY_FILE_BYTES: u64 = 2 * 1024 * 1024;
pub const MAX_COMMENT_POLICY_TOTAL_BYTES: u64 = 16 * 1024 * 1024;
pub const MAX_COMMENT_POLICY_FULL_FILES: usize = 256;
pub const MAX_COMMENT_POLICY_VIOLATIONS: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentPolicyViolation {
    pub file: String,
    pub line: usize,
    pub kind: String,
    pub rule: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentPolicyReport {
    pub checked: bool,
    pub violations: Vec<CommentPolicyViolation>,
    pub total_count: usize,
    #[serde(default)]
    pub truncated: bool,
    #[serde(default)]
    pub partial_context: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct WorktreeReadLimits {
    pub max_file_bytes: u64,
    pub max_total_bytes: u64,
    pub max_full_files: usize,
    pub max_violations: usize,
}

impl Default for WorktreeReadLimits {
    fn default() -> Self {
        Self {
            max_file_bytes: MAX_COMMENT_POLICY_FILE_BYTES,
            max_total_bytes: MAX_COMMENT_POLICY_TOTAL_BYTES,
            max_full_files: MAX_COMMENT_POLICY_FULL_FILES,
            max_violations: MAX_COMMENT_POLICY_VIOLATIONS,
        }
    }
}

pub async fn check_worktree_diff(
    workdir: &Path,
    diff_text: &str,
    input_truncated: bool,
) -> CommentPolicyReport {
    let workdir_owned = workdir.to_path_buf();
    let diff_owned = diff_text.to_string();
    match tokio::task::spawn_blocking(move || {
        check_worktree_diff_with_limits(
            &workdir_owned,
            &diff_owned,
            input_truncated,
            WorktreeReadLimits::default(),
        )
    })
    .await
    {
        Ok(report) => report,
        Err(_) => CommentPolicyReport {
            checked: true,
            violations: Vec::new(),
            total_count: 0,
            truncated: true,
            partial_context: true,
        },
    }
}

pub fn check_worktree_diff_with_limits(
    workdir: &Path,
    diff_text: &str,
    input_truncated: bool,
    limits: WorktreeReadLimits,
) -> CommentPolicyReport {
    let (files, read_limit_hit) = load_supported_worktree_files(workdir, diff_text, limits);
    let outcome = lint_comments_in_diff_with_files(diff_text, &files);
    build_report(
        outcome.findings,
        outcome.used_hunk_fallback,
        input_truncated || read_limit_hit,
        limits.max_violations,
    )
}

pub fn check_historical_diff(files: &[Value], input_truncated: bool) -> CommentPolicyReport {
    check_historical_diff_with_cap(files, input_truncated, MAX_COMMENT_POLICY_VIOLATIONS)
}

pub fn check_historical_diff_with_cap(
    files: &[Value],
    input_truncated: bool,
    max_violations: usize,
) -> CommentPolicyReport {
    let unified = build_historical_unified_diff(files);
    let outcome = lint_comments_in_diff_with_files(&unified, &BTreeMap::new());
    build_report(
        outcome.findings,
        outcome.used_hunk_fallback,
        input_truncated,
        max_violations,
    )
}

fn build_report(
    findings: Vec<CommentFinding>,
    used_hunk_fallback: bool,
    input_truncated: bool,
    max_violations: usize,
) -> CommentPolicyReport {
    let total_count = findings.len();
    let list_truncated = total_count > max_violations;
    let violations = findings
        .into_iter()
        .take(max_violations)
        .map(|finding| CommentPolicyViolation {
            file: finding.path,
            line: finding.line,
            kind: finding.kind.as_str().to_string(),
            rule: finding.rule.to_string(),
            message: finding.message,
        })
        .collect();
    CommentPolicyReport {
        checked: true,
        violations,
        total_count,
        truncated: input_truncated || list_truncated,
        partial_context: used_hunk_fallback,
    }
}

fn build_historical_unified_diff(files: &[Value]) -> String {
    let mut out = String::new();
    for entry in files {
        if entry["binary"] == true || entry["change"].as_str() == Some("delete") {
            continue;
        }
        let Some(path) = entry["path"].as_str().filter(|p| !p.is_empty()) else {
            continue;
        };
        if Language::from_path(path).is_none() {
            continue;
        }
        let Some(patch) = entry["patch"].as_str().filter(|p| !p.is_empty()) else {
            continue;
        };
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        if patch.starts_with("diff --git ") {
            out.push_str(patch);
        } else if patch.starts_with("--- ") {
            out.push_str(&format!("diff --git a/{path} b/{path}\n"));
            out.push_str(patch);
        } else {
            out.push_str(&format!(
                "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n"
            ));
            out.push_str(patch);
        }
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

enum WorktreeReadError {
    LimitExceeded,
    Unavailable,
}

fn load_supported_worktree_files(
    workdir: &Path,
    diff_text: &str,
    limits: WorktreeReadLimits,
) -> (BTreeMap<String, String>, bool) {
    let Ok(canonical_workdir) = fs::canonicalize(workdir) else {
        return (BTreeMap::new(), false);
    };
    let Ok(root_meta) = fs::symlink_metadata(&canonical_workdir) else {
        return (BTreeMap::new(), false);
    };
    if root_meta.file_type().is_symlink() || !root_meta.file_type().is_dir() {
        return (BTreeMap::new(), false);
    }

    let file_diffs = parse_unified_diff(diff_text);
    let mut files = BTreeMap::new();
    let mut seen_paths = BTreeSet::new();
    let mut read_attempts = 0usize;
    let mut remaining_bytes = limits.max_total_bytes;
    let mut read_limit_hit = false;

    for file_diff in &file_diffs {
        if matches!(file_diff.status, FileStatus::Deleted)
            || file_diff.is_binary
            || !file_diff.has_added_lines()
        {
            continue;
        }
        let Some(path) = file_diff.new_path.as_deref() else {
            continue;
        };
        if Language::from_path(path).is_none() {
            continue;
        }
        if !seen_paths.insert(path.to_string()) {
            continue;
        }
        if read_attempts >= limits.max_full_files {
            read_limit_hit = true;
            break;
        }
        read_attempts += 1;

        match read_safe_worktree_file(
            &canonical_workdir,
            path,
            limits.max_file_bytes,
            remaining_bytes,
        ) {
            Ok(content) => {
                remaining_bytes = remaining_bytes.saturating_sub(content.len() as u64);
                files.insert(path.to_string(), content);
            }
            Err(WorktreeReadError::LimitExceeded) => {
                read_limit_hit = true;
            }
            Err(WorktreeReadError::Unavailable) => {}
        }
    }

    (files, read_limit_hit)
}

fn read_safe_worktree_file(
    canonical_workdir: &Path,
    rel_path: &str,
    max_file_bytes: u64,
    remaining_bytes: u64,
) -> Result<String, WorktreeReadError> {
    if rel_path.is_empty()
        || rel_path.starts_with('/')
        || rel_path.contains('\\')
        || rel_path.contains('\0')
        || rel_path.split('/').any(|seg| {
            seg.is_empty() || seg == "." || seg == ".." || seg.eq_ignore_ascii_case(".git")
        })
    {
        return Err(WorktreeReadError::Unavailable);
    }

    let mut segments = Vec::new();
    for comp in Path::new(rel_path).components() {
        match comp {
            Component::Normal(seg) => {
                let Some(seg_str) = seg.to_str() else {
                    return Err(WorktreeReadError::Unavailable);
                };
                if seg_str.is_empty()
                    || seg_str == "."
                    || seg_str == ".."
                    || seg_str.eq_ignore_ascii_case(".git")
                {
                    return Err(WorktreeReadError::Unavailable);
                }
                segments.push(seg);
            }
            _ => return Err(WorktreeReadError::Unavailable),
        }
    }
    if segments.is_empty() {
        return Err(WorktreeReadError::Unavailable);
    }

    let read_limit = max_file_bytes.min(remaining_bytes);
    let mut cur = canonical_workdir.to_path_buf();
    let last_idx = segments.len() - 1;
    for (idx, seg) in segments.iter().enumerate() {
        cur.push(seg);
        let meta = fs::symlink_metadata(&cur).map_err(|_| WorktreeReadError::Unavailable)?;
        if meta.file_type().is_symlink() {
            return Err(WorktreeReadError::Unavailable);
        }
        if idx < last_idx {
            if !meta.file_type().is_dir() {
                return Err(WorktreeReadError::Unavailable);
            }
        } else {
            if !meta.file_type().is_file() {
                return Err(WorktreeReadError::Unavailable);
            }
            if meta.len() > read_limit {
                return Err(WorktreeReadError::LimitExceeded);
            }
        }
    }

    let bytes = read_opened_regular_no_follow(&cur, read_limit).map_err(|err| {
        if err.code() == "file_too_large" {
            WorktreeReadError::LimitExceeded
        } else {
            WorktreeReadError::Unavailable
        }
    })?;
    String::from_utf8(bytes).map_err(|_| WorktreeReadError::Unavailable)
}
