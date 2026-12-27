#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;

use af_tamper_verdict::{
    ChangedFile, ChangedFileStatus, TamperInput, TamperInputError, TamperRejection, TamperVerdict,
    require_test_tamper_pass,
};
use serde_json::{Value, json};

const GIT_DIFF_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PATCH_BYTES: usize = 16 * 1024 * 1024;
const MAX_NAME_STATUS_BYTES: usize = 4 * 1024 * 1024;
#[cfg(any(test, feature = "test-support"))]
const MAX_REVPARSE_BYTES: usize = 1024;
pub const MAX_VIOLATIONS_IN_RECEIPT: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitDiff {
    pub unified: String,
    pub changed_files: Vec<ChangedFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitDiffError {
    Transient,
    Failed,
    TooLarge,
    Malformed,
}

#[derive(Debug)]
pub enum TamperOutcome {
    Passed(TamperVerdict),
    Rejected {
        reason: &'static str,
        verdict_sha256: Option<String>,
        violations: Value,
    },
}

pub fn violations_summary(verdict: &TamperVerdict) -> Value {
    let all = verdict.violations();
    json!({
        "total": all.len(),
        "items": all
            .iter()
            .take(MAX_VIOLATIONS_IN_RECEIPT)
            .map(|v| {
                json!({
                    "ruleId": v.rule_id.as_str(),
                    "file": v.file,
                    "line": v.line.to_js_string(),
                })
            })
            .collect::<Vec<_>>(),
    })
}

pub fn evaluate_completion_tamper(
    diff: &CommitDiff,
    base_commit: &str,
    head_commit: &str,
) -> TamperOutcome {
    let input = TamperInput {
        unified_diff: &diff.unified,
        changed_files: &diff.changed_files,
        owner_override: None,
        base_commit: Some(base_commit),
        head_commit: Some(head_commit),
        enforce_lockfile_sync: true,
        max_diff_bytes: None,
    };
    match require_test_tamper_pass(&input) {
        Ok(verdict) => TamperOutcome::Passed(verdict),
        Err(TamperRejection::Violations(verdict)) => TamperOutcome::Rejected {
            reason: "tamper_violations",
            verdict_sha256: Some(verdict.result_sha256().to_string()),
            violations: violations_summary(&verdict),
        },
        Err(TamperRejection::Input(TamperInputError::PatternBudgetExceeded)) => {
            TamperOutcome::Rejected {
                reason: "tamper_pattern_budget_exceeded",
                verdict_sha256: None,
                violations: Value::Null,
            }
        }
        Err(TamperRejection::Input(TamperInputError::InvalidCommit(_))) => {
            TamperOutcome::Rejected {
                reason: "tamper_input_invalid",
                verdict_sha256: None,
                violations: Value::Null,
            }
        }
    }
}

fn parse_name_status(raw: &[u8]) -> Result<Vec<ChangedFile>, GitDiffError> {
    let text = String::from_utf8_lossy(raw);
    let mut tokens = text.split('\0').filter(|t| !t.is_empty());
    let mut files = Vec::new();
    while let Some(code) = tokens.next() {
        let path = tokens.next().ok_or(GitDiffError::Malformed)?;
        let status = match code.as_bytes().first() {
            Some(b'A') => ChangedFileStatus::Added,
            Some(b'M') => ChangedFileStatus::Modified,
            Some(b'D') => ChangedFileStatus::Deleted,
            Some(b'T') => ChangedFileStatus::TypeChanged,
            _ => return Err(GitDiffError::Malformed),
        };
        files.push(ChangedFile {
            path: path.to_string(),
            status,
            previous_path: None,
        });
    }
    Ok(files)
}

const GIT_FIXED_PATH: &str = "/usr/bin:/bin:/usr/local/bin:/opt/homebrew/bin";

static ORIGINAL_PATH: std::sync::OnceLock<Option<std::ffi::OsString>> = std::sync::OnceLock::new();
static GIT_PROGRAM: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

#[cfg(any(test, feature = "test-support"))]
pub fn capture_original_path() {
    ORIGINAL_PATH.get_or_init(|| std::env::var_os("PATH"));
}

#[cfg(unix)]
fn is_executable_file(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
}

#[cfg(not(unix))]
fn is_executable_file(metadata: &std::fs::Metadata) -> bool {
    metadata.is_file()
}

pub fn resolve_git_program(
    fixed_path: &str,
    original_path: Option<&std::ffi::OsStr>,
) -> Option<PathBuf> {
    let fixed = std::env::split_paths(fixed_path);
    let original = original_path
        .map(std::env::split_paths)
        .into_iter()
        .flatten();
    fixed
        .chain(original)
        .map(|dir| dir.join("git"))
        .find(|candidate| candidate.metadata().is_ok_and(|m| is_executable_file(&m)))
}

fn git_program() -> &'static Path {
    GIT_PROGRAM.get_or_init(|| {
        let original = ORIGINAL_PATH.get_or_init(|| std::env::var_os("PATH"));
        resolve_git_program(GIT_FIXED_PATH, original.as_deref())
            .unwrap_or_else(|| PathBuf::from("git"))
    })
}

pub fn worktree_root(path: &Path) -> PathBuf {
    let canonical = std::fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
    canonical
        .ancestors()
        .find(|dir| dir.join(".git").exists())
        .map(Path::to_path_buf)
        .unwrap_or(canonical)
}

async fn run_git(repo: &Path, args: &[&str], cap: usize) -> Result<Vec<u8>, GitDiffError> {
    let mut command = crate::git_env::command_tokio_without_git_env(git_program());
    let safe_directory = format!("safe.directory={}", worktree_root(repo).display());
    command
        .arg("-C")
        .arg(repo)
        .args([
            "--no-pager",
            "-c",
            safe_directory.as_str(),
            "-c",
            "core.quotepath=false",
            "-c",
            "diff.context=3",
            "-c",
            "diff.renames=false",
            "-c",
            "diff.ignoreSubmodules=none",
            "-c",
            "diff.submodule=short",
            "-c",
            "diff.suppressBlankEmpty=false",
            "-c",
            "diff.relative=false",
            "-c",
            "diff.external=",
        ])
        .args(args)
        .env_clear()
        .env("PATH", GIT_FIXED_PATH)
        .env("LC_ALL", "C")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_NO_REPLACE_OBJECTS", "1")
        .env("GIT_GRAFT_FILE", "/dev/null")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(|_| GitDiffError::Transient)?;
    let mut stdout = child.stdout.take().ok_or(GitDiffError::Transient)?;
    let read = async {
        let mut buf = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = stdout
                .read(&mut chunk)
                .await
                .map_err(|_| GitDiffError::Transient)?;
            if n == 0 {
                return Ok(buf);
            }
            if buf.len() + n > cap {
                return Err(GitDiffError::TooLarge);
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    };
    let outcome = tokio::time::timeout(GIT_DIFF_TIMEOUT, read).await;
    let buf = match outcome {
        Err(_) => {
            let _ = child.kill().await;
            return Err(GitDiffError::Transient);
        }
        Ok(Err(err)) => {
            let _ = child.kill().await;
            return Err(err);
        }
        Ok(Ok(buf)) => buf,
    };
    let status = child.wait().await.map_err(|_| GitDiffError::Transient)?;
    if !status.success() {
        return Err(GitDiffError::Failed);
    }
    Ok(buf)
}

pub async fn commit_diff(
    repo: &Path,
    base_commit: &str,
    head_commit: &str,
) -> Result<CommitDiff, GitDiffError> {
    let patch = run_git(
        repo,
        &[
            "diff",
            "--text",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--no-renames",
            "--unified=3",
            "--ignore-submodules=none",
            "--submodule=short",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base_commit,
            head_commit,
            "--",
        ],
        MAX_PATCH_BYTES,
    )
    .await?;
    let names = run_git(
        repo,
        &[
            "diff",
            "--name-status",
            "-z",
            "--no-ext-diff",
            "--no-textconv",
            "--no-relative",
            "--no-renames",
            "--ignore-submodules=none",
            base_commit,
            head_commit,
            "--",
        ],
        MAX_NAME_STATUS_BYTES,
    )
    .await?;
    Ok(CommitDiff {
        unified: String::from_utf8_lossy(&patch).into_owned(),
        changed_files: parse_name_status(&names)?,
    })
}

#[cfg(any(test, feature = "test-support"))]
pub async fn resolve_head_commit(repo: &Path) -> Option<String> {
    let out = run_git(
        repo,
        &["rev-parse", "--verify", "HEAD^{commit}"],
        MAX_REVPARSE_BYTES,
    )
    .await
    .ok()?;
    let sha = String::from_utf8(out).ok()?.trim().to_string();
    (sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(sha)
}
