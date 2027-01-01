use std::path::Path;
use std::process::Command;

use crate::Violation;
use crate::diff::{DiffSource, FileDiff, run_git, validate_git_ref_arg};
use crate::rules::check_secret_hygiene;

pub const CORE_WORKSPACE_DIR: &str = "core/";
pub const CORE_LINT_RULE: &str = "core-lint-diff";
const CORE_LINT_SCRIPT: &str = "core/tools/lint-diff.sh";

pub fn is_core_path(path: &str) -> bool {
    path.starts_with(CORE_WORKSPACE_DIR)
}

pub(crate) fn check_core_diffs(
    repo_root: &Path,
    source: &DiffSource,
    core_diffs: &[FileDiff],
    violations: &mut Vec<Violation>,
) -> Result<(), String> {
    if core_diffs.is_empty() {
        return Ok(());
    }
    for diff in core_diffs {
        check_secret_hygiene(diff, violations);
    }
    let target = core_lint_target(repo_root, source)?;
    let output = Command::new("sh")
        .current_dir(repo_root)
        .args([CORE_LINT_SCRIPT, "--repo", "core", &target])
        .output()
        .map_err(|err| format!("failed to execute {CORE_LINT_SCRIPT}: {err}"))?;
    if !output.status.success() {
        violations.push(Violation {
            rule: CORE_LINT_RULE,
            path: CORE_LINT_SCRIPT.to_string(),
            line: 1,
            message: format!(
                "core's own lint failed ({}):\n{}{}",
                output.status,
                String::from_utf8_lossy(&output.stdout),
                String::from_utf8_lossy(&output.stderr)
            ),
        });
    }
    Ok(())
}

fn core_lint_target(repo_root: &Path, source: &DiffSource) -> Result<String, String> {
    match source {
        DiffSource::Staged => Ok("--staged".to_string()),
        DiffSource::DiffFile(_) => Ok("HEAD".to_string()),
        DiffSource::Range(range) => {
            validate_git_ref_arg(range, "--diff")?;
            let Some((start, end)) = range.split_once("..") else {
                return core_base(repo_root, range, "HEAD");
            };
            let (start, end) = match end.strip_prefix('.') {
                Some(end) => (merge_base(repo_root, or_head(start), or_head(end))?, end),
                None => (or_head(start).to_string(), end),
            };
            let end = or_head(end);
            let start = core_base(repo_root, &start, end)?;
            Ok(format!("{start}..{end}"))
        }
        DiffSource::Base(base) => {
            validate_git_ref_arg(base, "--base")?;
            let start = merge_base(repo_root, base, "HEAD")?;
            core_base(repo_root, &start, "HEAD")
        }
    }
}

fn or_head(side: &str) -> &str {
    if side.is_empty() { "HEAD" } else { side }
}

fn merge_base(repo_root: &Path, left: &str, right: &str) -> Result<String, String> {
    let commit = run_git(repo_root, &["merge-base", left, right])?;
    Ok(commit.trim().to_string())
}

fn has_object(repo_root: &Path, object: &str) -> bool {
    run_git(repo_root, &["cat-file", "-e", object]).is_ok()
}

fn has_core_lint(repo_root: &Path, commit: &str) -> bool {
    has_object(repo_root, &format!("{commit}:{CORE_LINT_SCRIPT}"))
}

fn introduces_core(repo_root: &Path, commit: &str) -> bool {
    let parent = format!("{commit}^1");
    has_core_lint(repo_root, commit)
        && has_object(repo_root, &parent)
        && !has_core_lint(repo_root, &parent)
}

fn core_base(repo_root: &Path, start: &str, end: &str) -> Result<String, String> {
    if has_core_lint(repo_root, start) {
        return Ok(start.to_string());
    }
    let range = format!("{start}..{end}");
    let import = "--grep=^git-subtree-dir: core$";
    let imports = run_git(
        repo_root,
        &["log", "--topo-order", "--format=%H", import, &range],
    )?;
    let oldest = imports
        .lines()
        .last()
        .ok_or_else(|| format!("no earlier core tree to compare with in {range}"))?;
    if !introduces_core(repo_root, oldest) {
        return Err(format!(
            "{oldest} does not introduce {CORE_LINT_SCRIPT} on its first parent; \
             refusing to compare core from it in {range}"
        ));
    }
    Ok(oldest.to_string())
}
