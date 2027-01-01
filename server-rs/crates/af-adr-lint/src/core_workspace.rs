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
    let Some(target) = core_lint_target(repo_root, source)? else {
        return Ok(());
    };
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

fn core_lint_target(repo_root: &Path, source: &DiffSource) -> Result<Option<String>, String> {
    match source {
        DiffSource::Staged => Ok(Some("--staged".to_string())),
        DiffSource::Range(range) => {
            validate_git_ref_arg(range, "--diff")?;
            Ok(Some(range.clone()))
        }
        DiffSource::DiffFile(_) => Ok(None),
        DiffSource::Base(base) => {
            validate_git_ref_arg(base, "--base")?;
            let merge_base = run_git(repo_root, &["merge-base", base, "HEAD"])?;
            let merge_base = merge_base.trim();
            let range = format!("{merge_base}..HEAD");
            if run_git(
                repo_root,
                &[
                    "cat-file",
                    "-e",
                    &format!("{merge_base}:{CORE_LINT_SCRIPT}"),
                ],
            )
            .is_ok()
            {
                return Ok(Some(range));
            }
            let imported = run_git(
                repo_root,
                &[
                    "log",
                    "-1",
                    "--format=%H",
                    "--grep=^git-subtree-dir: core$",
                    &range,
                ],
            )?;
            match imported.trim() {
                "" => Err(format!("no earlier core tree to compare with in {range}")),
                commit => Ok(Some(format!("{commit}..HEAD"))),
            }
        }
    }
}
