#![forbid(unsafe_code)]

pub mod comments;
pub mod design_values;
pub mod diff;
pub mod lexer;
pub mod manifests;
pub mod rejection_pairing;
pub mod rules;
pub mod text;
pub mod token_baseline;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::diff::{DiffSource, load_diff_text, load_file_content, parse_unified_diff, run_git};
use crate::manifests::check_all_manifests;
use crate::rejection_pairing::check_rejection_test_pairing;
use crate::rules::{RuleContext, check_file_diff};
use crate::token_baseline::check_design_tokens;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Violation {
    pub path: String,
    pub line: usize,
    pub rule: &'static str,
    pub message: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{}] {}:{}: {}",
            self.rule, self.path, self.line, self.message
        )
    }
}

#[derive(Debug, Clone)]
pub struct LintConfig {
    pub repo_root: PathBuf,
    pub diff_source: Option<DiffSource>,
    pub check_manifests: bool,
    pub check_design_tokens: bool,
    pub allow_legacy_ts: bool,
}

pub fn run_lint(config: &LintConfig) -> Result<Vec<Violation>, String> {
    if config.diff_source.is_none() && !config.check_manifests && !config.check_design_tokens {
        return Err("specify one of --staged, --base <ref>, --diff <range>, --diff-file <path>, --check-manifests, or --check-design-tokens".to_string());
    }

    let mut violations = Vec::new();
    let rule_ctx = RuleContext {
        allow_legacy_ts: config.allow_legacy_ts,
    };

    if let Some(source) = &config.diff_source {
        let diff_text = load_diff_text(&config.repo_root, source)?;
        let file_diffs = parse_unified_diff(&diff_text);
        let mut contents = Vec::with_capacity(file_diffs.len());
        for file_diff in &file_diffs {
            let content = load_file_content(&config.repo_root, source, file_diff);
            check_file_diff(file_diff, content.as_deref(), &rule_ctx, &mut violations);
            contents.push(content);
        }
        let loaded_files: Vec<(&crate::diff::FileDiff, Option<&str>)> = file_diffs
            .iter()
            .zip(contents.iter())
            .map(|(diff, content)| (diff, content.as_deref()))
            .collect();
        check_rejection_test_pairing(
            Some((&config.repo_root, source)),
            &loaded_files,
            None,
            &mut violations,
        );
    }

    if config.check_manifests {
        check_all_manifests(&config.repo_root, &mut violations);
    }

    if config.check_design_tokens {
        let ratchet_base =
            design_token_ratchet_base(&config.repo_root, config.diff_source.as_ref())?;
        check_design_tokens(&config.repo_root, ratchet_base.as_deref(), &mut violations)?;
    }

    finalize_violations(&mut violations);
    Ok(violations)
}

fn design_token_ratchet_base(
    repo_root: &Path,
    source: Option<&DiffSource>,
) -> Result<Option<String>, String> {
    match source {
        Some(DiffSource::Staged) => Ok(Some("HEAD".to_string())),
        Some(DiffSource::Base(git_ref)) => {
            let merge_base = run_git(
                repo_root,
                &[
                    "-c",
                    "core.quotepath=false",
                    "merge-base",
                    git_ref.as_str(),
                    "HEAD",
                ],
            )?;
            Ok(Some(merge_base.trim().to_string()))
        }
        Some(DiffSource::Range(_) | DiffSource::DiffFile(_)) | None => Ok(None),
    }
}

pub fn lint_diff_text(diff_text: &str, allow_legacy_ts: bool) -> Vec<Violation> {
    lint_diff_text_with_files(diff_text, &BTreeMap::new(), allow_legacy_ts)
}

pub fn lint_diff_text_with_files(
    diff_text: &str,
    files: &BTreeMap<String, String>,
    allow_legacy_ts: bool,
) -> Vec<Violation> {
    let mut violations = Vec::new();
    let rule_ctx = RuleContext { allow_legacy_ts };
    let file_diffs = parse_unified_diff(diff_text);
    let mut contents = Vec::with_capacity(file_diffs.len());
    for file_diff in &file_diffs {
        let content = file_diff
            .new_path
            .as_deref()
            .and_then(|p| files.get(p).cloned())
            .or_else(|| {
                let synth = file_diff.synthesize_content();
                if synth.is_empty() { None } else { Some(synth) }
            });
        check_file_diff(file_diff, content.as_deref(), &rule_ctx, &mut violations);
        contents.push(content);
    }
    let loaded_files: Vec<(&crate::diff::FileDiff, Option<&str>)> = file_diffs
        .iter()
        .zip(contents.iter())
        .map(|(diff, content)| (diff, content.as_deref()))
        .collect();
    check_rejection_test_pairing(None, &loaded_files, Some(files), &mut violations);
    finalize_violations(&mut violations);
    violations
}

pub fn check_manifests_in_dir(repo_root: &Path) -> Vec<Violation> {
    let mut violations = Vec::new();
    check_all_manifests(repo_root, &mut violations);
    finalize_violations(&mut violations);
    violations
}

fn finalize_violations(violations: &mut Vec<Violation>) {
    violations.sort();
    violations.dedup();
}
