use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use af_tamper_verdict::{
    ChangedFile, ChangedFileStatus, TamperInput, TamperInputError, TamperRejection, TamperVerdict,
    require_test_tamper_pass,
};
use serde_json::{Value, json};
use tokio::process::Command;

const GIT_DIFF_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_GIT_OUTPUT_BYTES: usize = 80 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommitDiff {
    pub unified: String,
    pub changed_files: Vec<ChangedFile>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GitDiffError {
    Unavailable,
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
    Value::Array(
        verdict
            .violations()
            .iter()
            .map(|v| {
                json!({
                    "ruleId": v.rule_id.as_str(),
                    "file": v.file,
                    "line": v.line.to_js_string(),
                })
            })
            .collect(),
    )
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
        let status = match code {
            "A" => ChangedFileStatus::Added,
            "M" => ChangedFileStatus::Modified,
            "D" => ChangedFileStatus::Deleted,
            "T" => ChangedFileStatus::TypeChanged,
            _ => return Err(GitDiffError::Malformed),
        };
        let path = tokens.next().ok_or(GitDiffError::Malformed)?;
        files.push(ChangedFile {
            path: path.to_string(),
            status,
            previous_path: None,
        });
    }
    Ok(files)
}

async fn run_git(repo: &Path, args: &[&str]) -> Result<Vec<u8>, GitDiffError> {
    let mut command = Command::new("git");
    command
        .arg("-C")
        .arg(repo)
        .args([
            "--no-pager",
            "-c",
            "core.quotepath=false",
            "-c",
            "diff.renames=false",
            "-c",
            "diff.external=",
        ])
        .args(args)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = tokio::time::timeout(GIT_DIFF_TIMEOUT, command.output())
        .await
        .map_err(|_| GitDiffError::Unavailable)?
        .map_err(|_| GitDiffError::Unavailable)?;
    if !output.status.success() || output.stdout.len() > MAX_GIT_OUTPUT_BYTES {
        return Err(GitDiffError::Unavailable);
    }
    Ok(output.stdout)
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
            "--no-renames",
            "--src-prefix=a/",
            "--dst-prefix=b/",
            base_commit,
            head_commit,
            "--",
        ],
    )
    .await?;
    let names = run_git(
        repo,
        &[
            "diff",
            "--name-status",
            "-z",
            "--no-ext-diff",
            "--no-renames",
            base_commit,
            head_commit,
            "--",
        ],
    )
    .await?;
    Ok(CommitDiff {
        unified: String::from_utf8_lossy(&patch).into_owned(),
        changed_files: parse_name_status(&names)?,
    })
}

pub async fn resolve_head_commit(repo: &Path) -> Option<String> {
    let out = run_git(repo, &["rev-parse", "--verify", "HEAD^{commit}"])
        .await
        .ok()?;
    let sha = String::from_utf8(out).ok()?.trim().to_string();
    (sha.len() == 40 && sha.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))).then_some(sha)
}
