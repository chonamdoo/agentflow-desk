#![forbid(unsafe_code)]

pub mod comments;
pub mod common_tokens;
pub mod dead_write;
pub mod design_values;
pub mod diff;
pub mod lexer;
pub mod manifests;
pub mod rejection_pairing;
pub mod repo_guards;
pub mod rules;
pub mod spacing_values;
pub mod text;
pub mod token_baseline;
pub mod w7b1_ratchets;
pub mod web_class_extract;
pub mod wiring_inventory;

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};

use crate::comments::collect_comment_findings;
use crate::dead_write::{
    DEAD_WRITE_BASELINE_PATH, DeadWriteFormat, DeadWriteMode, check_dead_write_baseline_diff,
    check_dead_write_baseline_shrink_only, check_dead_writes,
};
use crate::diff::{
    DiffSource, FileStatus, content_matches_added_lines, load_diff_text, load_file_content,
    parse_unified_diff,
};
use crate::lexer::{Language, lex_source};
use crate::manifests::check_all_manifests;
use crate::rejection_pairing::check_rejection_test_pairing;
use crate::repo_guards::{RepoGuardConfig, check_repo_guards};
use crate::rules::{
    RuleContext, SERVER_TEST_SPEED_ENFORCEMENT, apply_server_test_speed_enforcement,
    check_doc_refs_list_diff, check_doc_refs_repo, check_file_diff, check_g1_pending_list,
    check_gallery_pending_list, check_server_test_speed_list_diff, check_server_test_speed_repo,
    check_unrun_tests_list_diff, check_unrun_tests_repo,
};
use crate::token_baseline::check_design_tokens;
use crate::w7b1_ratchets::{
    G1_PENDING_PATH, G1_PENDING_ZERO_RULE, G3_PENDING_PATH, G3_PENDING_ZERO_RULE,
    NOT_BUILT_ZERO_RULE, check_capability_not_built_repo, check_class_ab_and_unship_diff,
    check_g3_pending_diff, check_pending_file_zero, check_vertical_slice_dod,
};

pub use crate::comments::{CommentFinding, CommentLintOutcome, CommentViolationKind};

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
    pub check_repo_guards: bool,
    pub repo_guards_base: Option<String>,
    pub allow_legacy_ts: bool,
    pub check_pending_zero: bool,
    pub check_vertical_slice: bool,
    pub check_dead_writes: bool,
    pub dead_write_mode: DeadWriteMode,
    pub dead_write_format: DeadWriteFormat,
    pub dead_write_baseline: Option<String>,
}

pub fn run_lint(config: &LintConfig) -> Result<Vec<Violation>, String> {
    if config.diff_source.is_none()
        && !config.check_manifests
        && !config.check_design_tokens
        && !config.check_repo_guards
        && !config.check_pending_zero
        && !config.check_dead_writes
    {
        return Err("specify one of --staged, --base <ref>, --diff <range>, --diff-file <path>, --check-manifests, --check-design-tokens, --check-repo-guards, --check-pending-zero, or --check-dead-writes".to_string());
    }

    let mut violations = Vec::new();
    let rule_ctx = RuleContext {
        allow_legacy_ts: config.allow_legacy_ts,
    };
    let mut unrun_tests_checked = false;
    let mut doc_refs_checked = false;
    let mut server_test_speed_checked = false;

    if let Some(source) = &config.diff_source {
        let diff_text = load_diff_text(&config.repo_root, source)?;
        let file_diffs = parse_unified_diff(&diff_text);
        let mut contents = Vec::with_capacity(file_diffs.len());
        for file_diff in &file_diffs {
            let content = load_file_content(&config.repo_root, source, file_diff);
            check_file_diff(file_diff, content.as_deref(), &rule_ctx, &mut violations);
            contents.push(content);
        }
        check_gallery_pending_list(&file_diffs, &mut violations);
        check_unrun_tests_list_diff(&file_diffs, &mut violations);
        check_doc_refs_list_diff(&file_diffs, &mut violations);
        check_server_test_speed_list_diff(&file_diffs, &mut violations);
        if matches!(source, DiffSource::Staged | DiffSource::Base(_)) {
            check_server_test_speed_repo(&config.repo_root, &mut violations);
            server_test_speed_checked = true;
            check_unrun_tests_repo(&config.repo_root, &mut violations);
            unrun_tests_checked = true;
            check_doc_refs_repo(&config.repo_root, &mut violations);
            doc_refs_checked = true;
        }
        check_g1_pending_list(&file_diffs, &mut violations);
        check_g3_pending_diff(&file_diffs, &mut violations);
        check_dead_write_baseline_shrink_only(
            &config.repo_root,
            &file_diffs,
            source,
            &mut violations,
        )?;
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
        check_class_ab_and_unship_diff(&loaded_files, &mut violations);
        if config.check_vertical_slice
            || matches!(
                source,
                DiffSource::Base(_) | DiffSource::Range(_) | DiffSource::DiffFile(_)
            )
        {
            check_vertical_slice_dod(&loaded_files, &mut violations);
        }
        check_pending_file_zero(
            &config.repo_root,
            G3_PENDING_PATH,
            G3_PENDING_ZERO_RULE,
            false,
            &mut violations,
        );
    }

    if config.check_manifests {
        check_all_manifests(&config.repo_root, &mut violations);
        check_capability_not_built_repo(&config.repo_root, NOT_BUILT_ZERO_RULE, &mut violations)?;
        check_pending_file_zero(
            &config.repo_root,
            G3_PENDING_PATH,
            G3_PENDING_ZERO_RULE,
            false,
            &mut violations,
        );
    }

    if config.check_pending_zero {
        if !unrun_tests_checked {
            check_unrun_tests_repo(&config.repo_root, &mut violations);
            unrun_tests_checked = true;
        }
        check_capability_not_built_repo(&config.repo_root, NOT_BUILT_ZERO_RULE, &mut violations)?;
        check_pending_file_zero(
            &config.repo_root,
            G3_PENDING_PATH,
            G3_PENDING_ZERO_RULE,
            true,
            &mut violations,
        );
        check_pending_file_zero(
            &config.repo_root,
            G1_PENDING_PATH,
            G1_PENDING_ZERO_RULE,
            true,
            &mut violations,
        );
    }

    if config.check_design_tokens {
        check_design_tokens(
            &config.repo_root,
            config.diff_source.as_ref(),
            &mut violations,
        )?;
    }

    if config.check_repo_guards {
        if !unrun_tests_checked {
            check_unrun_tests_repo(&config.repo_root, &mut violations);
        }
        if !doc_refs_checked {
            check_doc_refs_repo(&config.repo_root, &mut violations);
        }
        if !server_test_speed_checked {
            check_server_test_speed_repo(&config.repo_root, &mut violations);
        }
        let (base_ref, staged_only) = if let Some(base) = &config.repo_guards_base {
            (base.clone(), false)
        } else if matches!(config.diff_source, Some(DiffSource::Staged)) {
            ("HEAD".to_string(), true)
        } else if let Some(DiffSource::Base(base)) = &config.diff_source {
            (base.clone(), false)
        } else {
            ("main".to_string(), false)
        };
        let guard_cfg = RepoGuardConfig::new(config.repo_root.clone(), base_ref, staged_only);
        check_repo_guards(&guard_cfg, &mut violations)?;
    }

    if config.check_dead_writes {
        let baseline_rel = config
            .dead_write_baseline
            .as_deref()
            .unwrap_or(DEAD_WRITE_BASELINE_PATH);
        let base_ref = match &config.diff_source {
            Some(DiffSource::Base(base)) => Some(base.as_str()),
            Some(DiffSource::Staged) => Some("HEAD"),
            _ => None,
        };
        let report = check_dead_writes(
            &config.repo_root,
            config.dead_write_mode,
            baseline_rel,
            base_ref,
        )?;
        match config.dead_write_format {
            DeadWriteFormat::Json => println!("{}", report.render_json()),
            DeadWriteFormat::Text if config.dead_write_mode == DeadWriteMode::Count => {
                print!("{}", report.render_text());
            }
            DeadWriteFormat::Text => {}
        }
        if config.dead_write_mode == DeadWriteMode::Ratchet {
            violations.extend(report.violations);
        }
    }

    finalize_violations(&mut violations);
    settle_server_test_speed(&mut violations);
    Ok(violations)
}

fn settle_server_test_speed(violations: &mut Vec<Violation>) {
    let warnings = apply_server_test_speed_enforcement(SERVER_TEST_SPEED_ENFORCEMENT, violations);
    for warning in &warnings {
        eprintln!("af-adr-lint: warning: {warning}");
    }
    if !warnings.is_empty() {
        eprintln!(
            "af-adr-lint: {} warning(s); they do not fail until SERVER_TEST_SPEED_ENFORCEMENT is Block",
            warnings.len()
        );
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
    check_gallery_pending_list(&file_diffs, &mut violations);
    check_unrun_tests_list_diff(&file_diffs, &mut violations);
    check_doc_refs_list_diff(&file_diffs, &mut violations);
    check_server_test_speed_list_diff(&file_diffs, &mut violations);
    check_g1_pending_list(&file_diffs, &mut violations);
    check_dead_write_baseline_diff(&file_diffs, &mut violations);
    check_g3_pending_diff(&file_diffs, &mut violations);
    let loaded_files: Vec<(&crate::diff::FileDiff, Option<&str>)> = file_diffs
        .iter()
        .zip(contents.iter())
        .map(|(diff, content)| (diff, content.as_deref()))
        .collect();
    check_rejection_test_pairing(None, &loaded_files, Some(files), &mut violations);
    check_class_ab_and_unship_diff(&loaded_files, &mut violations);
    finalize_violations(&mut violations);
    settle_server_test_speed(&mut violations);
    violations
}

pub fn lint_comments_in_diff_with_files(
    diff_text: &str,
    files: &BTreeMap<String, String>,
) -> CommentLintOutcome {
    let file_diffs = parse_unified_diff(diff_text);
    let mut findings = Vec::new();
    let mut used_hunk_fallback = false;
    for file_diff in &file_diffs {
        if matches!(file_diff.status, FileStatus::Deleted) || file_diff.is_binary {
            continue;
        }
        let Some(path) = file_diff.new_path.as_deref() else {
            continue;
        };
        let Some(language) = Language::from_path(path) else {
            continue;
        };
        let added_lines = file_diff.added_line_numbers();
        if added_lines.is_empty() {
            continue;
        }
        if let Some(full) = files
            .get(path)
            .filter(|content| content_matches_added_lines(content, file_diff))
        {
            let lexed = lex_source(language, full);
            collect_comment_findings(path, &lexed, &added_lines, &mut findings);
        } else {
            let Some(compact) = file_diff.synthesize_compact_content() else {
                continue;
            };
            used_hunk_fallback = true;
            let lexed = lex_source(language, &compact.content);
            let start_idx = findings.len();
            collect_comment_findings(path, &lexed, &compact.added_synthetic_lines, &mut findings);
            for finding in &mut findings[start_idx..] {
                if let Some(orig_line) = compact.original_line(finding.line) {
                    finding.line = orig_line;
                }
            }
        }
    }
    findings.sort();
    findings.dedup();
    CommentLintOutcome {
        findings,
        used_hunk_fallback,
    }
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
