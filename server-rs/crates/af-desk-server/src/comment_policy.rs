use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::{ErrorKind, Read};
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};

use af_adr_lint::diff::{FileStatus, parse_unified_diff};
use af_adr_lint::lexer::Language;
use af_adr_lint::{CommentFinding, lint_comments_in_diff_with_files};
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

async fn run_blocking_policy_check<F>(task: F) -> Option<CommentPolicyReport>
where
    F: FnOnce() -> CommentPolicyReport + Send + 'static,
{
    tokio::task::spawn_blocking(task).await.ok()
}

pub async fn check_worktree_diff(
    workdir: &Path,
    diff_text: &str,
    input_truncated: bool,
) -> Option<CommentPolicyReport> {
    let workdir_owned = workdir.to_path_buf();
    let diff_owned = diff_text.to_string();
    run_blocking_policy_check(move || {
        check_worktree_diff_with_limits(
            &workdir_owned,
            &diff_owned,
            input_truncated,
            WorktreeReadLimits::default(),
        )
    })
    .await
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

pub async fn check_historical_diff(
    files: &[Value],
    input_truncated: bool,
) -> Option<CommentPolicyReport> {
    let files_owned = files.to_vec();
    run_blocking_policy_check(move || {
        check_historical_diff_with_cap(&files_owned, input_truncated, MAX_COMMENT_POLICY_VIOLATIONS)
    })
    .await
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

fn sanitize_historical_path(raw: &str) -> String {
    raw.chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .to_string()
}

fn header_is_dev_null(rest: &str) -> bool {
    rest.split('\t').next().unwrap_or(rest).trim() == "/dev/null"
}

fn extract_historical_hunk_body(patch: &str) -> Option<(bool, &str)> {
    let mut old_is_dev_null = false;
    let mut offset = 0usize;
    for segment in patch.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\r', '\n']);
        if line.starts_with("@@ ") {
            return Some((old_is_dev_null, &patch[offset..]));
        }
        if let Some(rest) = line.strip_prefix("--- ") {
            if header_is_dev_null(rest) {
                old_is_dev_null = true;
            }
        } else if let Some(rest) = line.strip_prefix("+++ ") {
            if header_is_dev_null(rest) {
                return None;
            }
        } else if line.starts_with("new file mode ") {
            old_is_dev_null = true;
        } else if line.starts_with("deleted file mode ")
            || line == "GIT binary patch"
            || (line.starts_with("Binary files ") && line.ends_with(" differ"))
        {
            return None;
        }
        offset += segment.len();
    }
    None
}

fn build_historical_unified_diff(files: &[Value]) -> String {
    let mut out = String::new();
    for entry in files {
        if entry["binary"] == true || entry["change"].as_str() == Some("delete") {
            continue;
        }
        let Some(raw_path) = entry["path"].as_str() else {
            continue;
        };
        let path = sanitize_historical_path(raw_path);
        if path.is_empty() || Language::from_path(&path).is_none() {
            continue;
        }
        let Some(patch) = entry["patch"].as_str().filter(|p| !p.is_empty()) else {
            continue;
        };
        let Some((old_is_dev_null, hunk_body)) = extract_historical_hunk_body(patch) else {
            continue;
        };
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("diff --git a/{path} b/{path}\n"));
        if old_is_dev_null {
            out.push_str("--- /dev/null\n");
        } else {
            out.push_str(&format!("--- a/{path}\n"));
        }
        out.push_str(&format!("+++ b/{path}\n"));
        out.push_str(hunk_body);
        if !out.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WorktreeReadError {
    LimitExceeded,
    NotFound,
    Unavailable,
}

fn resolve_git_toplevel(canonical_workdir: &Path) -> Option<PathBuf> {
    let mut cmd = Command::new("git");
    crate::vault::scrub_std_command_env(&mut cmd);
    let output = cmd
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(canonical_workdir)
        .env_remove("GIT_DIR")
        .env_remove("GIT_WORK_TREE")
        .env_remove("GIT_INDEX_FILE")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let raw = String::from_utf8(output.stdout).ok()?;
    let trimmed = raw.trim_end_matches(['\r', '\n']);
    if trimmed.is_empty() {
        return None;
    }
    let canonical_root = fs::canonicalize(trimmed).ok()?;
    let meta = fs::symlink_metadata(&canonical_root).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_dir() {
        return None;
    }
    if !canonical_workdir.starts_with(&canonical_root) {
        return None;
    }
    Some(canonical_root)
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
    let mut primary_root: Option<PathBuf> = None;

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

        let read_root = primary_root.get_or_insert_with(|| {
            resolve_git_toplevel(&canonical_workdir).unwrap_or_else(|| canonical_workdir.clone())
        });
        let primary_result =
            read_safe_worktree_file(read_root, path, limits.max_file_bytes, remaining_bytes);
        let read_result = match primary_result {
            Err(WorktreeReadError::NotFound) if read_root.as_path() != canonical_workdir => {
                read_safe_worktree_file(
                    &canonical_workdir,
                    path,
                    limits.max_file_bytes,
                    remaining_bytes,
                )
            }
            other => other,
        };

        match read_result {
            Ok(content) => {
                remaining_bytes = remaining_bytes.saturating_sub(content.len() as u64);
                files.insert(path.to_string(), content);
            }
            Err(WorktreeReadError::LimitExceeded) => {
                read_limit_hit = true;
            }
            Err(WorktreeReadError::NotFound | WorktreeReadError::Unavailable) => {}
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
        let meta = match fs::symlink_metadata(&cur) {
            Ok(meta) => meta,
            Err(err) if err.kind() == ErrorKind::NotFound => {
                return Err(WorktreeReadError::NotFound);
            }
            Err(_) => return Err(WorktreeReadError::Unavailable),
        };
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

    let bytes = open_and_read_regular_no_follow_nonblock(&cur, read_limit)?;
    String::from_utf8(bytes).map_err(|_| WorktreeReadError::Unavailable)
}

fn open_and_read_regular_no_follow_nonblock(
    path: &Path,
    read_limit: u64,
) -> Result<Vec<u8>, WorktreeReadError> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        opts.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = match opts.open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::NotFound => return Err(WorktreeReadError::NotFound),
        Err(_) => return Err(WorktreeReadError::Unavailable),
    };
    let meta = file
        .metadata()
        .map_err(|_| WorktreeReadError::Unavailable)?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(WorktreeReadError::Unavailable);
    }
    if meta.len() > read_limit {
        return Err(WorktreeReadError::LimitExceeded);
    }
    let mut buf = Vec::new();
    file.take(read_limit.saturating_add(1))
        .read_to_end(&mut buf)
        .map_err(|_| WorktreeReadError::Unavailable)?;
    if buf.len() as u64 > read_limit {
        return Err(WorktreeReadError::LimitExceeded);
    }
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::{Duration, Instant};

    #[tokio::test]
    async fn blocking_join_failure_returns_none_instead_of_fake_clean_report() {
        let result = run_blocking_policy_check(|| -> CommentPolicyReport {
            panic!("simulated blocking task panic");
        })
        .await;
        assert!(result.is_none());
    }

    #[cfg(unix)]
    #[test]
    fn nonblock_open_rejects_fifo_immediately_without_blocking() {
        let dir = std::env::temp_dir().join(format!(
            "af-comment-policy-fifo-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let fifo_path = dir.join("pipe.rs");
        let status = Command::new("mkfifo")
            .arg(&fifo_path)
            .status()
            .expect("run mkfifo");
        assert!(status.success(), "mkfifo failed");

        let started = Instant::now();
        let err = open_and_read_regular_no_follow_nonblock(&fifo_path, 4096)
            .expect_err("FIFO must be rejected by nonblocking open + fstat");
        assert_eq!(err, WorktreeReadError::Unavailable);
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "FIFO open must not block"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn historical_diff_sanitizes_control_char_paths_and_synthetic_headers() {
        let files = vec![
            json!({
                "path": "src/lib.rs\r\n",
                "change": "modify",
                "binary": false,
                "patch": "--- original\n+++ modified\n@@ -1,2 +1,3 @@\n pub fn a() {}\n+// synthetic header comment\n"
            }),
            json!({
                "path": "src/new_mod.rs",
                "change": "add",
                "binary": false,
                "patch": "--- /dev/null\t2026-01-01\n+++ new_file\t2026-01-01\n@@ -0,0 +1,2 @@\n+pub fn b() {\n+    // new synthetic header comment\n+}\n"
            }),
            json!({
                "path": "src/deleted.rs",
                "change": "modify",
                "binary": false,
                "patch": "--- a/src/deleted.rs\n+++ /dev/null\n@@ -1,2 +0,0 @@\n-pub fn gone() {}\n-// old comment\n"
            }),
            json!({
                "path": "src/injected.rs\n+++ b/src/evil.txt",
                "change": "modify",
                "binary": false,
                "patch": "@@ -1,1 +1,2 @@\n pub fn c() {}\n+// injected newline path\n"
            }),
            json!({
                "path": "src/forged.rs\n@@ -1,1 +1,1 @@\n+// forged comment\n+++ b/src/clean.rs",
                "change": "modify",
                "binary": false,
                "patch": "@@ -1,1 +1,2 @@\n pub fn ok() {}\n+pub fn clean() {}\n"
            }),
        ];

        let report = check_historical_diff_with_cap(&files, false, MAX_COMMENT_POLICY_VIOLATIONS);
        assert!(report.checked);
        assert!(report.partial_context);
        assert!(!report.truncated);
        assert_eq!(report.total_count, 2, "{report:?}");
        assert_eq!(report.violations[0].file, "src/lib.rs");
        assert_eq!(report.violations[0].line, 2);
        assert_eq!(report.violations[1].file, "src/new_mod.rs");
        assert_eq!(report.violations[1].line, 2);
    }

    #[tokio::test]
    async fn historical_diff_runs_in_spawn_blocking_and_handles_huge_hunk_lines() {
        let max_line = usize::MAX;
        let files = vec![
            json!({
                "path": "src/huge.rs",
                "change": "modify",
                "binary": false,
                "patch": "@@ -1,1 +50000000,1 @@\n+// huge line comment\n"
            }),
            json!({
                "path": "src/max.rs",
                "change": "modify",
                "binary": false,
                "patch": format!("@@ -1,1 +{max_line},2 @@\n pub fn top() {{}}\n+// max line comment\n")
            }),
        ];
        let started = Instant::now();
        let report = check_historical_diff(&files, false)
            .await
            .expect("historical check report");
        assert!(
            started.elapsed() < Duration::from_secs(2),
            "compact synthesis must stay O(hunk_lines)"
        );
        assert_eq!(report.total_count, 2, "{report:?}");
        assert_eq!(report.violations[0].file, "src/huge.rs");
        assert_eq!(report.violations[0].line, 50_000_000);
        assert_eq!(report.violations[1].file, "src/max.rs");
        assert_eq!(report.violations[1].line, usize::MAX);
    }
}
